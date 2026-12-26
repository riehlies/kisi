# Parasitics of a board window

`kisi parasitics` computes R, L and C of a small rectangular window of the board, for circuit simulation of the copper
around a few parts: a switching loop, a guarded high-impedance node, a filter section. It is a command of `kisi.mjs`
and the native `kisi`, not part of the viewer. Every result is an estimate (`estimated: true`) with an `accuracy` block.

It is local and quasi-static, for windows of a few millimetres up to about 20 mm (R and L at high
frequency: up to about 15 mm on a dense board): no full-board extraction, no wave
propagation (a warning when the window is not well below a tenth of the wavelength).

The examples write `kisi` for either command line (`node kisi.mjs`).

```sh
kisi parasitics board.kicad_pcb --loop C1,U1                          # R and L of the input loop at DC
kisi parasitics board.kicad_pcb --loop C1,U1 --frequencies 0,1e6     # and at 1 MHz
kisi parasitics board.kicad_pcb --net SW                              # capacitance of the switch node
kisi parasitics board.kicad_pcb --bounds 10,20,16,24                  # what a window holds
kisi parasitics board.kicad_pcb --stage es --pad U1.2 --pad C3.1 --reference-pad C3.2
kisi parasitics board.kicad_pcb --bounds 10,20,16,24 --stage mqs --port C1.1,U1.3 --port U1.5,C1.2 \
  --frequencies 0,1e5,1e6,1e7
kisi parasitics board.kicad_pcb --bounds 10,20,16,24 --stage export --pad U1.2 --port C1.1,U1.3 --out loop.lib
```

## Terminals
### Parts and nets
`--loop A,B` finds the two nets both parts are on and makes a port along each, between the pads
nearest to each other: out over the supply, back over the ground. With three or more parts, neighbours in the list
(and the last with the first) share one net each. `loop` in the result is the loop's R and L – the current through all
ports in series, without the parts that close it. `--net NET` makes every piece of the net's copper that has a pad an
electrode, takes the nearest ground pad as the reference unless `--reference-pad` names one, and lists the capacitance
to every other net (`couplings`). `window` in the result
says which pads were taken and which others there were (`other_pads_on_the_net`); choose differently with `--port`
and `--pad`. Where the choice is not clear, kisi stops and says why.

### Pads and ports
`--pad REF.PAD` makes the copper island under a pad an electrode of the capacitance matrix (several
pads on one island share a row); `--reference-pad REF.PAD` adds one more,
named as the circuit's reference. `--port PLUS,MINUS` is a galvanic pair: current enters at the first pad and
leaves at the second, on one copper island. A loop closed by parts outside the window (a capacitor, a switch) is
given as several ports along it – the forward and the return path – and the parts close it in the circuit.

### The other nets
Where kisi chooses the window or the electrodes, every other net in the window counts as connected: it
is held at 0 V (quiet), pieces of a net that the window separates belong together, and `couplings` lists per electrode
its whole capacitance (`c_total_f`), the capacitance to each net, the strongest first with its share, and to the
environment. In a SPICE export these nets are part of the pin `env`; name a net with `--net` to give it a pin of its
own. Only copper without a net floats. A small neighbour on a high impedance follows the node instead of staying quiet:
then its coupling loads the node less than listed. With `--bounds` and `--pad` given by hand, other copper floats;
`--other-nets connected|floating` chooses either way.

## The window
Without `--bounds`, kisi chooses it from the terminals:
* For capacitance: the electrodes' whole copper, followed through tracks, vias, pads and zones, and around it twice its
  distance to the nearest plane, at least 1 and at most 3 mm (3 mm on a two-layer board of usual thickness). The raster
  follows the copper too: its lines lie on the longest edges, with a whole number of cells across the narrowest track
  or pad (8 of the finest, fewer where the grid gets too large and at `--accuracy fast`). Of copper too large for a window (24 mm) only the part within 4 mm of the pad is taken, with a warning.
* For R and L: it starts 1 mm around the ports' pads and doubles that margin until a fast solution at DC changes by
  less than 5 % (for `--loop` the loop's R and L, else every port's own). The smaller of the last two windows is used;
  `window.change_at_twice_the_margin` is its measured error, `window.steps` lists every step. If 24 mm is reached
  first, or a larger window is beyond the budget of the high-frequency solution, `window.settled` is false and a warning
  names the error. In a plane the current spreads out like that of a dipole, so what lies outside counts less with every
  step.

The search takes a few seconds to half a minute; to repeat a run, pass `model.bounds_mm` as `--bounds`.

**What a window cuts is missing.** Copper outside the window does not exist for the solve: where the window cuts a
plane, a pour or a track of an electrode's net or of a net that carries port current, the result is that of the
copper inside it, and a larger window gives another one (the result warns and names the nets). On the board
windows of the validation, 0.5 mm more on each side moved the capacitance of a cut node by 8–89 % (40-fold where
the node's plane came into the window) and the DC resistance of a cut ground return by 13–38 %; nodes and paths
wholly inside the window moved by less than 1 %. With `--bounds`, draw the window around the whole node or current
path where that matters, or read the result as that of the window.

## Stages
`--stage` chooses the result:

| Stage | Result |
|---|---|
| `geometry` | `region`: the tracks, vias, pads and zones in the window (zones clipped to it, `extends_outside_window` on what crosses its edge) and the pads found for the terminals. No solve. |
| `es` | `c_maxwell_f` (Maxwell capacitance matrix, F, rows in the order of `electrodes`) and `c_to_environment_f` (each row's sum: the capacitance to the far field or the box) |
| `ms` | `r_dc_ohm`, `l_dc_h`: resistance and inductance matrices of the ports at DC (port order as given) |
| `mqs` | `z_rl_ohm`: per frequency of `--frequencies` the port impedance matrix R(f) + jωL(f) |
| `eqs` | **experimental:** `y_e_s`: per frequency the electrodes' admittance matrix with the laminate's loss tangent and `--sigma-sm`. Not checked against an independent solver, on a coarser grid than `es` and for small windows only ([accuracy](#accuracy)) |
| `export` | `--format spice` (default): a SPICE subcircuit `kisi_parasitics` with the capacitance matrix of the pads and the R–L network of the ports at DC, pins in `pin_order` (the last, `env`, is the far field); `mqs-spice`: the ports' R(f), L(f) over `--frequencies` as a reduced passive R–L network, checked against the full solution (`model.mqs_reduction.verification`); `fastercap` / `fastercap-layered`: the electric geometry as a FasterCap deck (homogeneous air, or with the dielectric interfaces). `--out PATH` writes the file (a folder for `fastercap-layered`), else it is in `netlist` / `files`. |

Complex numbers are `[re, im]`; matrices are rows of columns. `model` says how the result was computed (raster
cell, copper cells, islands, electric grid and boundary, filaments, solver, contacts) and `warnings` what limits
it. `stackup_used` as in the other commands.

## Accuracy
Every result is an estimate with an `accuracy` block from `data/accuracy.json`. On the coupons and six windows of
the example boards ([validation/parasitics.md](../validation/parasitics.md): FastCap 2.0, FastHenry 3.0.1 and
kisi's DC IR-drop solver on decks built by a separate reader of the board, analytic values) the typical deviations
are:

| Quantity | fast | standard (default) | fine |
|---|---|---|---|
| capacitance, self and large couplings | 8 % | 8 % | 6 % |
| small couplings (below a tenth of the self capacitance), where they are resolved | 20 % | 20 % | 25 % |
| DC resistance | 12 % | 10 % | 12 % |
| inductance (DC; at `standard` also 1 MHz) | 12 % | 5 % | 5 % |
| AC resistance, up to `accuracy.r_ac.resolved_to_hz` | 15 % | 10 % | 15 % |

`--accuracy fast|standard|fine` (default `standard`) chooses the raster cell, its local refinement
(of the electric grid at copper edges, of the magnetic raster along the ports' copper) and the filaments of the
magnetic solve together; `fine` takes several times
longer. `--boundary open` (default) puts the window in open space (graded air around it, a Robin condition at the
outer faces); `--boundary grounded` encloses it in a grounded box a little larger than the window, which takes
most of the fringing field: small couplings (below a tenth of the self capacitance) then come out far too low, and
the result warns. AC resistance needs filaments finer than the skin depth: they are graded from it at the highest
frequency, `accuracy.r_ac.resolved_to_hz` is the frequency up to which they resolve it, and above it the result warns
that R(f) is too low.

**R and L hold for kisi's port contact:** the current spread over an SMD pad by area (`--port-contact area`). On
the short paths of a hot loop, where the current enters a pad matters as much as the copper: on the board
windows, a soldered (equipotential) terminal gives 12–33 % less R and 14–50 % less L, a point contact at the pad's
centre 27–123 % more R and 1–29 % more L (FastHenry on the same copper).

Not usable as they come: **small couplings of a few fF and less next to large nodes** (neither kisi nor the
reference resolves them: FastCap's own two rasters differ by 18–255 % there); **AC resistance above** the frequency
the result reports (the filaments no longer resolve the skin depth; R comes out far too low, with a warning – on the
coupons that frequency is about 0.7 MHz at `fast`, 60–110 MHz at `standard`, about 100 MHz at `fine`; on a window
of planes that exceeds the MQS budget much lower); **small couplings with a grounded box** (`--boundary grounded`:
85 % low on the guard coupon, with a warning; on the board windows it moves self capacitances by −4 … −18 %).
Capacitance tends to come out low on the coupons (up to 6 %; the finite volumes under-resolve the charge at copper
edges), within ±8 % on the board windows. Where the raster falls on the copper moves it by −4.8 … +4.4 % at
`standard` (with where an edge lies inside the finest cell it jumps between about −0.5 and −4.6 %), −2.7 … +0.3 % at
`fine` and −11 … +1 % at `fast` ([validation](../validation/parasitics.md#copper-edges-and-adaptive-refinement)). The DC resistance of a loop returning through plated pads is about 10 %
high (the coupon's buck loop: its return through two drilled pads +19 %). The solvers' sizes (copper raster
400 000 cells over all layers, electric grid 3 000 000 voxels, 200 000 DC branches, 400 000 filaments with 100 million near pairs) set the largest window. On the
ThunderScope (six layers, at `standard`, two cores) capacitance and the DC values solve up to 25 mm (7 and 9 s), R and L at
1 MHz up to 15 mm (55 s, 1.5 GB); above that the command says which limit and what to reduce.

**EQS is experimental.** `accuracy` covers ES, MS and MQS. For the admittance with laminate loss only kisi's own
checks exist: without loss it equals ES on the same grid, and a conducting laminate adds its leakage at DC. A
comparison with an independent solver and with board windows is missing. Its solve is direct and limited to 32 000
unknowns, so it runs without the refinement at copper edges and refuses larger windows. The result carries a warning.

**What is outside the model:** wave propagation and radiation (the window must stay small against the wavelength;
above a tenth of it the result warns), magnetic materials such as ferrite cores, and bodies that are not on the board
(shield cans, connectors). For a via or a cross-section at high frequency use the
[field views](reference.md#field-views).

## Options
| Option | Meaning |
|---|---|
| `--loop REF,REF[,…]` | the ports along the current loop through these parts, in the order of the current (instead of `--port`) |
| `--net NET` | the pieces of a net's copper as electrodes (repeatable; the last part of a hierarchical name is enough) |
| `--other-nets connected\|floating` | copper that is no electrode: each net held at 0 V and listed, or floating (see above) |
| `--bounds XMIN,YMIN,XMAX,YMAX` | the window in board coordinates (mm, KiCad's, y down; default: chosen from the terminals) |
| `--pad REF.PAD` | an electrode (repeatable) |
| `--reference-pad REF.PAD` | the reference electrode |
| `--port PLUS,MINUS` | a galvanic port pair (repeatable, up to 24) |
| `--stage STAGE` | `geometry`, `es`, `ms`, `mqs`, `eqs`, `export` (default: `ms` with `--loop`, with `--frequencies` too `mqs`; `es` with `--net`; else `geometry`) |
| `--frequencies HZ,…` | 1–32 ascending frequencies for `mqs`, `eqs` and `--format mqs-spice` |
| `--accuracy LEVEL` | `fast`, `standard` (default), `fine` |
| `--boundary open\|grounded` | the electric outer boundary (default `open`) |

### Expert options
For validation and studies of one setting; each overrides what `--accuracy` chose.

| Option | Meaning |
|---|---|
| `--cell-mm MM` | the copper raster's base cell (default: the window's longer side / 16, 0.1–0.5 mm; `fine` / 24, 0.05–0.5 mm) |
| `--raster-levels N` | 0–6 halvings of the base cell where the magnetic raster refines – where two nets share a cell, along the edges of the nets that carry port current and around their barrels (default `fast` 1, `standard` and `fine` 2; 0: the uniform raster, which `--separate-filaments` needs). Not given, it grows by one level, with a warning, until every pad and barrel has copper cells of its own |
| `--air-mm MM` | air around the window (default: open 2 × the longer side, grounded ¼ of it) |
| `--refine-xy N` | 0–4 halvings of the base cell in the open electric grid at copper edges (default `fast` 2, `standard` 3, `fine` 4; one level less – with a warning – where the grid would exceed 3 000 000 voxels; 0 for the lossy EQS solve, which is direct and complex and limited to 32 000 unknowns) |
| `--adaptive PERCENT` | `es`: refine the electric grid where its field shows the largest error and solve again, until no capacitance changes by more than this part of its electrode's whole one, twice in a row (0.1–20; `model.electric.adaptive` lists the passes). Takes up to about ten times as long as a plain run; its result tells what the grid still costs, not the errors of the stackup's data |
| `--check-convergence` | `es`: also solve the neighbouring refinement level and report the change of every entry, `model.electric.convergence.c_delta_f` |
| `--plating-um UM` | via plating (default 25 µm, as the DC IR drop) |
| `--filaments N` | filaments through the copper thickness (1–12; default: graded towards both faces from the skin depth at the highest frequency, 3 up to `fast` 3, `standard` 6, `fine` 8) |
| `--width-filaments N` | filaments across a branch (1–12; default: one, and at an exposed copper edge graded towards it from the skin depth, `fast` 1–2, `standard` 2–6, `fine` 4–8). Where a window's filaments exceed the MQS budget the graded counts are capped (3 and 2) with a warning |
| `--surface-filaments` | grade the filaments through the thickness towards the copper faces |
| `--separate-filaments` | filaments with their own nodes, joined only at terminals and barrels (instead of sharing the raster nodes) |
| `--filament-axis x\|y` | with `--separate-filaments`: the direction of the dominant current |
| `--length-filaments N` | with `--separate-filaments`: segments per raster step along that axis (1–12) |
| `--edge-filaments` | grade the width filaments towards exposed copper edges |
| `--via-filaments N` | with `--separate-filaments`: each barrel as 16 sectors in N radial bands (1–4) |
| `--port-contact point\|area` | port current into the pad's centre cell or spread over the pad's copper (default `area`; drilled pads always at the centre) |
| `--via-contact centre\|annulus` | a via barrel joins the copper sheet at its centre cell or over its plated annulus (default `annulus`) |
| `--volume-inductance` | partial inductances of nearby parallel branches integrated over their cross-sections instead of the regularised line kernel (default at `standard` and `fine`; the line kernel hides most of the skin and proximity effect) |
| `--mqs-solver dense\|compressed\|fasterhenry` | the MQS operator: dense (up to 650 filaments), compressed far field with GMRES (up to 400 000 filaments and 100 million near pairs, 1.2 GB), or an installed fasterhenry; default dense, compressed above 650 filaments |
| `--mqs-far-angle RATIO` | the compressed operator's far-field ratio (0–0.7, default 0.25, widened to 0.7 where the near pairs exceed their budget; 0: every pair exact) |
| `--mqs-current-port N` | `mqs`: the branch currents for 1 A into port N (`mqs_currents`) |
| `--mqs-reference FILE` | `--format mqs-spice`: compare the MQS solution with an external impedance sweep (JSON: `source`, `ports`, `relative_tolerance`, `frequencies_hz`, `z_rl_ohm`) in `model.mqs_reference` |
| `--electric-solver finite-volume\|fastercap` | `es` and the electric part of an export by an installed JKU FasterCap (6.4 or newer, `KISI_FASTERCAP`) on the layered deck instead of kisi's finite volumes |
| `--sigma-sm S_PER_M` | laminate conductivity for `eqs` and `--eqs-at` (default 0) |
| `--eqs-at HZ` | `export`: the capacitive part as a passive R–C network fitted to the (experimental) EQS admittance at this frequency (checked at half and twice it) |
| `--workers N` | `mqs`, `eqs`: frequency batches on N threads, each solving on its own (default 1: one frequency after the other, each on all threads) |
| `--ram-budget-mib MIB` | caps `--workers` by a memory allowance per worker |

External solvers (`--electric-solver fastercap`, `--mqs-solver fasterhenry`) run from `PATH` or from
`KISI_FASTERCAP` / `KISI_FASTERHENRY`, in a temporary folder; the result keeps their version and diagnostics.

## How it computes
- **Copper:** the window's tracks, zones (clipped to it), pads and vias on an adaptive square raster per copper
  layer: base cells of about a sixteenth of the window, split as a quadtree where the copper needs it – where two
  nets share a cell, along the edges of the copper that carries port current, around its barrels – with
  neighbouring cells one level apart at most. Every cell holds the copper fraction and centroid of each net in it
  (nets closer than the finest cell stay apart); planes and large fills keep their base cells. Via barrels with
  their plated annulus (25 µm by default).
- **Capacitance (ES):** the Maxwell matrix of the selected pads by finite volumes in the layered dielectric – the
  laminate only inside the window, air around it –, by default with an open boundary (graded air and a Robin
  condition at the outer faces); the grid's columns form a quadtree refined at copper edges, coarser with the distance from the electrodes' nets (an edge
  is refined to a cell's size within ten of its sides), its layers are graded towards the copper; where copper covers
  part of a column, its edge has its true place in the path to the next column and its true area above and below;
  `--adaptive` refines by the field instead; copper not selected is held at 0 V net by net and its
  coupling listed, or floats (`--other-nets`).
- **Resistance and inductance (MS, MQS):** the copper as a network of sheet branches (PEEC-like) with partial
  inductances (integrated over the filaments' cross-sections where they are near, at `standard` and `fine`), each
  branch at its copper's centroid; at DC and per frequency with filaments graded from the skin depth at the highest
  frequency – through the thickness towards both faces, across a branch towards an exposed copper edge – on the
  copper that carries port current (one per branch on copper that only carries induced currents); port current
  spread over SMD pads. Where a cell meets two of half its size, the branches meet at a
  node in the middle of that side, so that the raster stays exact for a uniform current in either direction. With
  laminate loss: the admittance (EQS, experimental).
- **Export:** a SPICE subcircuit (capacitance matrix and R–L network; the frequency-dependent R–L as a reduced
  passive network checked against the full solution), or the geometry as a FasterCap deck.

## Run time and threads
Seconds to a few minutes per window; the comparison with FastCap and FastHenry at equal accuracy is in
[validation/parasitics.md](../validation/parasitics.md#performance).

One solution runs on up to 4 threads (`KISI_THREADS=n`, [as in `check`](cli.md#threads)), in `kisi.mjs` as Node workers
on one shared memory: per electrode for capacitance, over the pairs of current filaments for R and L. The
result does not depend on their number; two threads take 5–15 % more memory than one.

## `kisi help parasitics`
Generated like the text in the [CLI reference](cli.md#kisi-help).

<!-- BEGIN kisi help parasitics (generated from kisi_core::commands::HELP_PARASITICS) -->
```text
kisi parasitics <board.kicad_pcb> [options] – JSON on stdout

quasi-static R, L and C of a small board window (estimates; not in the viewer)

terminals
  --loop REF,REF[,REF…]         R and L of the current loop through these parts
  --net NET                     capacitance of a net's copper (repeatable)
  --pad REF.PAD                 an electrode (repeatable); --reference-pad REF.PAD: the reference
  --port PLUS,MINUS             a pair of pads the current runs between (repeatable)
  --other-nets connected|floating
window and accuracy
  --bounds XMIN,YMIN,XMAX,YMAX  mm; default: chosen from the terminals
  --accuracy fast|standard|fine default standard
  --boundary open|grounded      default open
result
  --stage geometry|es|ms|mqs|eqs|export
                                geometry: the window's copper; es: capacitance matrix; ms: R and L at DC;
                                mqs: R(f), L(f); eqs (experimental): admittance with laminate loss;
                                export: a SPICE subcircuit or a FasterCap deck. Default: ms with --loop,
                                mqs with --frequencies too, es with --net, else geometry
  --frequencies HZ,…            for mqs, eqs and mqs-spice
  --format spice|mqs-spice|fastercap|fastercap-layered   --out PATH
expert options (docs/parasitics.md)
  [--cell-mm MM] [--raster-levels 0-6] [--air-mm MM] [--refine-xy 0-4] [--check-convergence]
  [--adaptive PERCENT] [--plating-um UM] [--filaments N] [--width-filaments N] [--surface-filaments]
  [--separate-filaments] [--filament-axis x|y] [--length-filaments N] [--edge-filaments]
  [--via-filaments N] [--port-contact point|area] [--volume-inductance] [--via-contact centre|annulus]
  [--mqs-solver dense|compressed|fasterhenry] [--mqs-far-angle RATIO] [--mqs-current-port N]
  [--mqs-reference FILE] [--electric-solver finite-volume|fastercap] [--sigma-sm S_PER_M] [--eqs-at HZ]
  [--workers N] [--ram-budget-mib MIB]

common options (--pro, --config, --stackup, --stackup-preset, --variant …): kisi help
```
<!-- END kisi help parasitics -->
