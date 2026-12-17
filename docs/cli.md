# CLI reference

kisi has two command lines with the same commands, arguments and JSON results (both run
`kisi_core::commands`):

- **`kisi.mjs`** – one file for Node.js ≥ 18, attached to every
  [release](https://github.com/riehlies/kisi/releases/latest). It contains the viewer's engine and the 2D field
  solver.
- **`kisi`** – a native build (`cargo install --path crates/kisi-cli`) with formula impedances only (no field
  solver); useful for CI and development.

```sh
curl -fsSLO https://github.com/riehlies/kisi/releases/latest/download/kisi.mjs
node kisi.mjs help
```

`node kisi.mjs <command> <board.kicad_pcb> [options]` prints JSON on stdout. Every result states the models and
assumptions it used; progress (field solver, check rows) goes to stderr. An error prints `{"error": "…"}` and
exits with code 1. The board's `.kicad_pro` and `<board>.kisi.json` next to it are read automatically.

## `kisi help`
The text below is the output of `kisi help`. A test (`cargo test -p kisi-core`) fails when it differs from the
program; `KISI_BLESS_DOCS=1 cargo test -p kisi-core docs_cli` writes the current text here.

<!-- BEGIN kisi help (generated from kisi_core::commands::HELP) -->
```text
kisi <command> <board.kicad_pcb> [options] – JSON on stdout

  overview         stackup, impedance per net class (share within ±5 %, worst nets)
                   [--tolerance (the option fab stackups & tolerances: the band per class and worst
                   net, and per class, layer and tolerance)]
  interfaces       buses and device-to-device lanes with profiles   [--class CLASS=PROFILE]…
  net <NET>        one net: impedance along the path, loss, TDR, vias, crosstalk;
                   differential pairs also as 4-port (mixed mode, skew)
                   [--rise-ps 35] [--roughness smooth|hvlp|standard] [--s2p FILE | --s4p FILE (Touchstone)]
  check            channel check of all lanes against interface profiles
                   [--class CLASS=PROFILE]… [--nets A,B] [--all] [--max 30]
  crosstalk        coupling scan (NEXT/FEXT from neighbouring tracks) of all nets with a target,
                   critical from 1 %; kisi.mjs refines the critical couplings with the field solver
                   [--nets A,B] [--all (all rows, not only critical)] [--max 30] [--rise-ps 35]
  profiles [ID]    interface profiles (no board needed)
  power            regulator chain, DC IR drop per rail and ground return, losses, power flow
                                                          [--tree tree.json] [--pdn RAIL]
  thermal          temperature estimate from the power analysis: board temperature per layer, hot
                   spots, junction temperature per part (PI_THERMAL or package defaults), copper
                   temperature and IR drop at temperature per rail
                   [--tree tree.json] [--ambient °C (25)] [--h W/m²K per side] [--airflow m/s] [--vertical]
  report           write analysis/kisi.json next to the board   [--out FILE]
  export           a lane or a whole bus for circuit and RF simulators: SPICE subcircuits (RLGC
                   ladders, kisi's via model, parts, stubs; pairs coupled) with test benches for
                   ngspice, Xyce and LTspice, Touchstone (.s2p/.s4p, a bus as one N-port with port
                   map) and a KiCad project with the profile's linear ends
                   --lane NAME | --bus NAME
                   [--format lib,spice,xyce,ltspice,touchstone,kicad (default all; lib: the
                   subcircuits alone, spice: with the ngspice decks)]
                   [--kicad-style detailed|compact (one symbol per element, default; or the lane
                   as one symbol)] [--model compact|ladder (lines as lossless-line cells, LC
                   lines with the fitted losses lumped once per cell, default; or ladder: RLGC
                   ladders, 2 to 5 x more elements)] [--fmax GHZ|profile (top frequency of the
                   lines and the Touchstone grid; default as the check, 25 GHz; profile: 5 x
                   Nyquist or 0.5/t_r of the profile's edge, the higher)]
                   [--fmin GHZ (grid start and step; default fmax/500)]
                   [--out DIR (default analysis/export/<name> next to the board)]
                   [--corners (also the tolerance corners: the lane at low and high impedance,
                   every fab tolerance at its limit, in folders zlo/ and zhi/; turns the option
                   fab stackups & tolerances on)] [--class CLASS=PROFILE]
  parasitics       prepare a PCB region and pad terminals for parasitic extraction
                   --bounds XMIN,YMIN,XMAX,YMAX (mm) [--pad REF.PAD]… [--reference-pad REF.PAD]
                   [--stage geometry|es|ms|export|mqs|eqs] [--port PLUS,MINUS]…
                   [--cell-mm MM] [--air-mm MM] [--plating-um UM] [--filaments N]
                   [--boundary grounded|open] [--electric-solver finite-volume|fastercap]
                   [--refine-xy N] [--check-convergence]
                   [--port-contact point|area] [--width-filaments N] [--surface-filaments]
                   [--separate-filaments [--filament-axis x|y] [--length-filaments N]]
                   [--edge-filaments] [--via-filaments N]
                   [--mqs-current-port N] [--mqs-reference FILE]
                   [--volume-inductance] [--spread-vias]
                   [--mqs-solver dense|compressed|fasterhenry] [--mqs-far-angle RADIAL_RATIO]
                   [--frequencies HZ,…] [--sigma-sm S_PER_M] [--eqs-at HZ]
                   [--workers N] [--ram-budget-mib MIB]
                   [--format spice|mqs-spice|fastercap|fastercap-layered] [--out PATH]
  gaps             what the analyses miss, where to find it, how to write it into <board>.kisi.json;
                   per category (impedance, channel, power) whether there is anything to check and
                   whether it is ready                           [--for impedance|channel|power]
  config-check     check <board>.kisi.json (format, ranges, references, sources, variants)
  config-template  a <board>.kisi.json skeleton with this board's dielectrics, net classes and
                   assembly variants
  stackups [BOARD] fab stackup templates (data/stackups.json); with a board: which fit it (copper
                   layers, thickness) and the impedance per net class and layer under the board's
                   stackup and each fitting template, side by side
                   [--preset ID,… (these only, with their kisi.json stackup entry)] [--tolerance]

common options: --pro FILE (default: board.kicad_pro), --config FILE (default: board.kisi.json
next to the board), --no-config, --stackup FILE (stackup changes, as in the viewer),
--stackup-preset ID (a fab stackup template from `kisi stackups` instead of the board's values),
--tolerance / --tol thickness=10,er=5,copper=10,width=0.02mm (the option fab stackups & tolerances,
off by default, also on with a kisi.json "tolerances" entry: the fab tolerance band of the
impedances in net, check, overview and the exports; --tol: tolerances in %, width in mm or %),
--variant NAME (assembly variant: a KiCad 10 variant of the board or one of the kisi.json
"variants"; "default" = the board file as it is). Boards with variants – or with forks where
all alternative parts are fitted – need one for interfaces, check and report (else they stop and
list the variants); "variant" in <board>.kisi.json chooses one for every run.
--via-cavity (net, check, report; experimental, off by default): the plane pairs of the via models
as finite cavities – board edges, stitching vias, capacitors between supply and ground planes –
instead of infinite plates (validation/vias.md); slower.
--via-returns (net, check, report; experimental, off by default): return groups per plane pair in
the via models – a return via shorts only the pairs whose two planes it joins, crosses supply
planes as a floating return, capacitors between supply and ground planes nearby close a pair
(validation/vias.md).
field solver (kisi.mjs only; overview, net, check, crosstalk, report, stackups): used by default for the
cross-sections of nets with a target, results cached on disk; --formula (no field solver),
--field-time S (time budget for new solves, default 120), --field-all (all cross-sections, not
only targets), --field-xt (also the coupling cross-sections of critical crosstalk victims, NEXT or FEXT from 1 %;
net: always all of the net's)

kisi – a side project by David Riehl, started as a visualisation tool for the course Advanced PCB Design
at TU Darmstadt. GPL-3.0-only, https://github.com/riehlies/kisi
A quick design check: results are estimates, without any warranty of correctness.
```
<!-- END kisi help -->

## Commands

### `overview`
Stackup (with `assumed` for values that are KiCad defaults) and, per net class with a target impedance, the share
of routed length within ±5 % and the worst nets. `config` says which kisi.json was used. Runs the field solver.

With the option "fab stackups & tolerances" on (`--tolerance`, `--tol`, or a kisi.json `tolerances` entry) the
classes carry the **fab tolerance band**: `tolerance_band` (the share of the class's length per band status) and for
each worst net `z_tol_rss_ohm`, `z_tol_wc_ohm` (RSS and worst case of the band), `window_pct` and `z_tol_status`
(`inside`, `band_leaves` – nominal inside, the RSS band not –, `nominal_outside`); `tolerances` lists the tolerances
used, where each comes from (`from`: default, kisi.json, `--tol`), which are kisi's `estimates`, and their sources
([models](models.md#impedance)).

`--tolerance` also adds `tolerance`: per net class and layer (`rows`, the class's most used cross-section there) the
band per tolerance – `sensitivities` (per varied quantity: `kind` thickness, er, copper or width, `what`,
`nominal`, `delta`, `dz_ohm` = ΔZ at +tolerance), `by_kind_ohm`, `worst_case` and `rss` (`plus_minus_ohm`,
`min_ohm`, `max_ohm`, deviations in %, `in_window`), `worst_case_in_window`, the target window (`window_pct`,
`window_source`), `band_status` with a `hint`, and `level`: `kisi.mjs` also solves the perturbed cross-sections
(cached) and then uses the field solver's differences; `method` says how. The band is information; no verdict
changes.

### `interfaces`
Buses and device-to-device lanes: pins, series parts, terminations, branches, side stubs (`stubs`: unused pads),
the guessed transmit direction and the interface profile of each class (`--class CLASS=PROFILE` to try another).
Needs an assembly variant on boards that have them (see below).

### `net`
One net (`kisi net <board> <NET>`): its path (start, end, branches), impedance segments along it (layer, length,
Z), loss, TDR extremes, vias (antipad, stub resonance, return path) and crosstalk from its neighbours;
differential pairs also as a 4-port (mixed mode, skew). `--rise-ps` sets the edge (default 35 ps),
`--roughness smooth|hvlp|standard` the copper roughness preset; `--s2p FILE` writes the channel's S-parameters,
`--s4p FILE` the pair's single-ended 4-port as Touchstone. Runs the field solver for the net's cross-sections.
`accuracy`: the level and typical uncertainty of the impedance and the via models (as in `check`);
with the option on, `impedance_band`: the fab tolerance band of the mean impedance (`z_ohm`, `z_tol_rss_ohm`,
`z_tol_wc_ohm`, `window_pct`, `z_tol_status`, as in `overview`).

### `check`
Channel check of all lanes against their interface profiles: loss, return loss, skew, via stubs and the eye;
nets with a target but no devices on their own. Only yellow and red rows are printed (`--all` for green too,
`--nets A,B` to restrict, `--max N` rows, default 30). `--class CLASS=PROFILE` overrides a profile (better: put it
into kisi.json). Rows are computed on several threads (below); the result is the same as on one thread. Needs an
assembly variant on boards that have them. Runs the field solver. With the option on, every row has
`impedance_band` (the fab tolerance band of the lane's mean impedance, as in `net`). Every row has `accuracy`:
`impedance` (`level` formula / field solver / mixed, `uncertainty_pct` – the typical deviation from kisi's
validation, length-weighted over the lane's nets –, `field_share`) and `vias` (`model` ladder / ladder (pair) /
coax / mixed, `tdr_error_pct` median and p90), from `data/accuracy.json` ([models](models.md#accuracy-levels)).

### `crosstalk`
Coupling scan of all nets with a target: NEXT and FEXT from the neighbouring tracks, critical from 1 % of the
aggressor swing, with the worst aggressor per victim (`--nets A,B`, `--all` for every row, `--max`, `--rise-ps`).
`kisi.mjs` refines the critical couplings with the field solver; `source: formula` values are estimates.

### `power`
Regulator chain and budget (from `PI_REG`/`PI_LOAD` fields, kisi.json or `--tree FILE`), DC IR drop per rail and
in the ground return (`ground_return`: `max_offset_mv` adds to the drop of the parts' rails), `losses` (heat per
part, copper loss per rail and layer) and `flow` (power from the inputs through the regulators to the loads).
`--pdn RAIL` adds the impedance Z(f) of one rail against its target. Regulators flagged `efficiency_estimate` use
kisi's default of 85 %.

Every rail (and the ground return) has `vias`: the vias and plated holes that carry at least 1 µA – `count` (vias),
`plated_holes`, `over_capacity` and `plated_holes_over_capacity` (current above the capacity estimate),
`barrel_loss_mw` (their barrels' I²R, part of the rail's copper loss), `most_loaded` (the via with the highest
current against its estimate) and `highest_current`: the 10 with the most current (`omitted`: the rest), each with
`at` (mm), `from`/`to` (the outermost layers its current flows between), `drill_mm`, `plated_hole`,
`plating_area_mm2` (π·(d − t)·t), `current_a` (the largest of its barrel steps), `loss_mw`, `j_a_mm2` (current
density in the plating), `capacity_a`, `current_per_capacity` and `over_capacity`. `capacity_a` is an **estimate**
(the IPC-2152 chart at ΔT 10 K for the plating, [models](models.md#power)); `via_capacity` in the result
says so, with the temperature rise and the plating thickness assumed. A via over its estimate is a warning of its
rail; a plated hole over it is only counted (a soldered lead carries most of its current).

### `thermal`
Steady-state temperature estimate from the losses of `power`: board temperature per layer and hot spots; per part
(`parts[]`) the junction temperature against Tj max and the case top, with `data_source` (PI_THERMAL or package
defaults); heat through the vias and under each hot part, with `parts_hints` where thermal vias look short; per
rail the copper temperature and the IR drop at that temperature. `--ambient` (°C, default 25), `--airflow` (m/s),
`--vertical` (a vertical board), `--h` (surface coefficient per side in W/m²K, replaces the convection
correlations, e.g. for the inside of a closed case). See [Models and limits](models.md#temperature-estimate).

### `report`
Everything into `analysis/kisi.json` next to the board (`--out FILE` elsewhere); prints a summary. For file-based
review tools and later sessions. Needs an assembly variant on boards that have them. Runs the field solver.

### `export`
A lane (`--lane NAME`, a net of the lane) or a whole bus (`--bus NAME`, as `kisi interfaces` names it, e.g.
`"P1 ↔ U18"`) for circuit and RF simulators: the board channel as the check models it, as SPICE subcircuits with test
benches for ngspice, Xyce and LTspice, Touchstone files (a bus also as one N-port with its port map) and a KiCad
project with the interface profile's linear ends. `--format` chooses the files (comma-separated, default all):
`lib` the subcircuit library alone, `spice` with the ngspice bench and S-parameter deck, `xyce`, `ltspice` (bench,
and for a single-ended lane a `.net` S-parameter deck), `touchstone`, `kicad`. `--kicad-style detailed` (default:
one symbol per element – lines, coupled runs, vias, parts with their value as a parameter, pads, stubs) or `compact`
(the lane as one symbol). `--model compact` (default) writes line sections as lossless-line cells: lossless LC
lines carry the delay and the fitted loss networks are lumped once per cell instead of in every section – passive
by construction, 2–5 × fewer elements at 25 GHz and a PRBS bench 7–17 × faster in ngspice and LTspice;
`--model ladder` writes them as RLGC ladders with the losses in every section. `--fmax GHZ` sets the top frequency of the ladders or cells and of the Touchstone grid (default:
the check's 25 GHz), `--fmax profile` uses 5 × Nyquist of the lane's interface profile, or 0.5 / t_r of the
profile's 10–90 % edge where that is higher (a 100 MHz reference clock with 300 ps edges: 1.7 GHz)
(at least 1.25 × the bit rate either way; a bus takes the highest of its lanes, so its N-port has one grid);
`--fmin GHZ` the grid's start and step (default f max / 500, at most 10000 points). `--out DIR` the folder (default
`analysis/export/<name>` next to the board). The JSON lists the files, the frequency grid, the bench ends, how
closely the circuit follows kisi's own S-parameters, the element counts and notes. Needs an assembly variant on
boards that have them. See [Models and limits](models.md#channel-export).

Every file starts with kisi's comment block – kisi's version, the board, the lane – and names the **stackup
used** in two lines: copper layers, thickness and where the values come from (`board file`, `kisi.json`, `preset
<id>`, `--stackup file`, in the viewer `viewer edit`), then the layers' thicknesses, εr and tanδ (at 1 GHz, where
kisi's Djordjevic-Sarkar models start). With the option "fab stackups & tolerances" on, the tolerances (estimates
marked) and the band of the lanes' net classes follow. The syntax per file: `*` lines in the SPICE libraries and
decks (after their title line), `!` lines in Touchstone files; the README ends with a "Stackup" section, layer by
layer with the source of each value, and the KiCad sheet has its first line as a title-block comment. The same
lines head the Touchstone files of `net --s2p` / `--s4p` and the viewer's; `stackup_used` in the result (and in
`report`) holds it with the source of each value.

**Tolerance corners** (`--corners`; turns the option "fab stackups & tolerances" on, as `--tolerance`): besides the
nominal files, the lane at a **low-impedance** and a **high-impedance corner** – every tolerance of the set
(`--tol`, kisi.json `tolerances`, else kisi's defaults, estimates) at its limit at once: thinner dielectrics, higher
εr, thicker copper and wider tracks (gaps narrower by as much) for `zlo`, the opposite for `zhi`, on every layer and
track (pads and vias as they are; no etch factor). A worst case, wider than the RSS band. Each corner is in a folder
of its own, `zlo/` and `zhi/`, with the SPICE library, decks and Touchstone file of the formats chosen (no KiCad
project), the lane named `<lane>_zlo` / `<lane>_zhi` – files `SYNC_OUT_P_zlo.s4p`, `SYNC_OUT_P_zlo.lib` with the
subcircuit `SYNC_OUT_P_zlo_lane` –, so that the three variants load side by side. A comment line in each corner file
says what it changes; the README lists the three variants with the mean impedance of the lane's nets and the
insertion loss at Nyquist, and the JSON has them per lane under `corners` (with `z_mean_ohm`, `il_nyq_db`). The
corners are analysed with the same field results as the board; with the Node CLI the field solver also solves
the corners' cross-sections along the exported lanes (`--formula` leaves both at the formula level). Without
`--corners` an export writes the nominal files only.

### `parasitics`

Estimate local PCB parasitics from the active stackup and a rectangular window in KiCad coordinates (mm,
Y down). Include physical return copper and the neighboring conductors in the window. Results are quasistatic
estimates for electrically short windows. Keep the ports fixed and vary the window and mesh to check convergence.

```sh
kisi parasitics board.kicad_pcb --bounds 10,20,16,24 --stage es --pad U1.2 --reference-pad C1.2
kisi parasitics board.kicad_pcb --bounds 10,20,16,24 --stage ms --port U1.2,R1.1
kisi parasitics board.kicad_pcb --bounds 10,20,16,24 --stage export --port U1.2,R1.1 --pad U1.2 --out board.lib
kisi parasitics board.kicad_pcb --bounds 10,20,16,24 --stage mqs --port U1.2,R1.1 --frequencies 0,1e6,1e7
kisi parasitics board.kicad_pcb --bounds 10,20,16,24 --stage export --format mqs-spice \
  --port U1.2,R1.1 --pad U1.2 --frequencies 1e5,1e6,1e7 --eqs-at 1e6 --out board-ac.lib
kisi parasitics board.kicad_pcb --bounds 10,20,16,24 --stage eqs --pad U1.2 --reference-pad C1.2 --frequencies 0,1e3,1e6
```

| Stage | Result and boundary conditions |
|---|---|
| `geometry` (default) | Board primitives and pad labels for inspecting the input. Zone rings are clipped with even–odd fill. Tracks, vias and pads carry the original geometry. `extends_outside_window` flags candidate bounds that cross the window. |
| `es` | `c_maxwell_f` and `c_to_environment_f`, in F. A layered finite-volume Laplace solve charges each selected electrode in turn. Unselected copper islands float with zero net charge. The computational box is the electric environment reference. |
| `ms` | `r_dc_ohm` and `l_dc_h`, in port order. DC current flows between the pads of each oriented pair. A partial-inductance projection uses this current distribution and the actual copper branches, including the selected return paths. |
| `export` | A static SPICE `.subckt kisi_parasitics` by default, with the input pad names reported in `pin_order`. Use `--pad` for the capacitive part and `--port` for the RL part. Connect the optional `env` pin to the circuit's environment reference. The coupled series model uses resistors, ideal controlled sources and inductors. The alternative `--format fastercap` writes conductor panels in metres for a homogeneous air reference. With `--out` the file is written to that path, otherwise the text is under `netlist`. |
| `mqs` | `z_rl_ohm` indexed by frequency, row port and column port. The complex solve accounts for inductive current redistribution, including coupling among the specified paths. `--filaments` controls the subdivision through the copper thickness. |
| `eqs` | `y_e_s` indexed by frequency, row electrode and column electrode. The electric grid solves conduction and displacement currents with the stackup permittivities and loss tangents. Use `--sigma-sm` for an assumed laminate DC conductivity. At zero frequency the output is a conductance matrix. |

Complex entries are `[real, imaginary]`. `--pad REF.PAD` selects an equipotential copper island and
`--reference-pad REF.PAD` labels an additional physical electrode. Multiple labels on one island share a matrix
row. The reference pad's coupling is available as an ordinary row. `--port PLUS,MINUS` selects a pair of physical
pad contacts joined by copper inside the window. Specify the forward and return paths of a circuit as separate
pairs when the component models close the external loop. In a combined SPICE model, choose one capacitive pad per
island and put that pad at a port endpoint when the island has an RL model. The exported RL pairs on an island
must form a tree.

`--port-contact area` distributes terminal current over the covered raster cells on each pad's topmost contacted
copper layer, weighted by overlap area. The reported voltage uses the same weights, preserving port power and
reciprocity. The default `point` uses the resolved contact nearest the pad centre. Use area injection to model
distributed package contacts, and match the reference's injection geometry when comparing port impedances.

The raster uses KiCad tracks, filled zones, pad polygons and plated connections. Grid resolution limits the gaps
and narrow tracks it can resolve. The electric field uses a finite air box around a rectangular laminate window,
voxelised conductor surfaces, and approximate barrel footprints. `--boundary open` uses graded air cells and a
monopole Robin condition at the outer faces, approximating the field at infinity. It uses smaller vertical cells
in the dielectric stack and keeps the selected XY copper raster. Vary both `--air-mm` and `--cell-mm` to check
convergence for small capacitive couplings. The default grounded boundary keeps the box at zero potential.
`--refine-xy` subdivides the rows and columns around copper boundaries and resamples partially filled
copper cells from the original polygons. It also refines the near-board vertical spacing. Galvanic islands
and barrel footprints come from the base raster. `--check-convergence` runs the preceding refinement level
and reports the signed Maxwell matrix change from that level in `model.electric.convergence.c_delta_f`.
The grounded electric grid has a 32,000-voxel limit. Open-boundary grids can use up to 400,000 voxels with a sparse iterative solve for
real systems and lossless EQS. Complex electric systems still have a 32,000-unknown limit.
The magnetic field uses regularised filament integrals and one current channel per via barrel. Vary
`--cell-mm`, `--filaments` and `--width-filaments` to check magnetic convergence. By default the through-thickness
and width subdivisions share the parent raster nodes at branch ends. With `--separate-filaments`, planar copper
has independent current and potential degrees of freedom in the subdivided volume, with resistive links across
width and depth. The strands meet at the externally excited raster sites and at via barrel contacts.
`--length-filaments` divides each raster step along the dominant trace direction selected by `--filament-axis`.
Use `--edge-filaments` to grade the width channels toward exposed transverse copper edges. Cross-section
boundaries stay fixed along a raster row. `--via-filaments N` divides each plated barrel into 16 azimuthal
sectors and N radial bands of equal area. Each sector connects independently to the nearest resolved strand
on each contacted sheet. The inductance kernel uses equivalent-area rectangular channels for the sectors.
This keeps the barrel volume and area while leaving the planar contact accuracy dependent on the raster.
Use `--volume-inductance` for convergence studies with small cross sections. For the MQS sweep,
`--mqs-current-port N` returns the branch endpoints and box dimensions in mm, branch resistance in Ω and complex
currents in A for a 1 A drive at port N with the other ports open. The sign follows each branch from `a_mm` to
`b_mm`, with pairs ordered as real and imaginary parts. Estimated via plating defaults
to the existing PI value of 25 µm. Backdrilled vias require a separate model. The CLI reports a mesh-budget error
for larger systems. The FasterCap panel deck provides a homogeneous reference geometry. The layered solver
results, MQS sweeps and EQS sweeps are returned directly as JSON.

`--format fastercap-layered` writes an open-space `stackup.lst` and companion `.qui` panels in metres.
It exports the same raster geometry and real stackup permittivities used by the ES model. The list
includes the dielectric-air and dielectric-dielectric interfaces, including the sides of the finite
laminate window. Conductor surfaces are assigned the local permittivity. Use `--refine-xy` to refine
the panel geometry and `--out DIR` to write the files, or read the files from the JSON `files` array.
`conductor_order` gives the numeric IDs in matrix order. Selected `electrodes` are listed first.
All exported conductors appear in the raw Maxwell matrix. To leave an electrode floating, eliminate it
by setting its total charge to zero. Run the independent solver from the deck directory.

The native and Node CLIs can run installed field solvers. Both use the same copper mesh and
terminal labels as the built-in models. Install [JKU FasterCap](https://github.com/iic-jku/FasterCap/releases)
with JSON report support (6.4 or newer) and [2AMLogic fasterhenry](https://github.com/2AMLogic/fasterhenry)
with the current JSON schema (tested with 0.2). The executables are found on `PATH`. Set
`KISI_FASTERCAP` or `KISI_FASTERHENRY` to select a specific executable.

- `--electric-solver fastercap` solves open ES or the static electric part of a SPICE export.
  Kisi sends the layered panel geometry, reads the full-precision Maxwell matrix in F and
  eliminates unselected floating conductors at zero total charge. The report retains the
  upstream build and numerical diagnostics. Kisi controls the initial panels with
  `--refine-xy` and uses FasterCap without additional adaptive subdivision. It normalizes
  the capacitances to the physical length scale after the solve. Run individual
  `--refine-xy` levels to check the sensitivity of small capacitances.
- `--mqs-solver fasterhenry` solves the frequencies in `--frequencies` on Kisi's copper sheet
  graph. Kisi projects the upstream point-pair response onto the selected point or area
  contacts, retaining the current injection weights and the port orientation. The upstream
  kernel uses equivalent-area square barrels. `--spread-vias`, `--filaments`,
  `--width-filaments`, `--edge-filaments` and `--surface-filaments` control this mesh.
  The upstream ratios are 2 across exposed branches for edge grading and 2 through
  the thickness for surface grading. `--workers` sets the upstream Rayon thread count. The current
  broadband MQS SPICE export uses Kisi's internal field and reduced-order model, with the
  upstream frequency sweep available as a reference.

`--volume-inductance` integrates the longitudinal interaction of nearby parallel current channels and
averages over their rectangular cross sections. The approximation uses equivalent-area square barrels
and centreline quadrature for distant interactions.

`--spread-vias` partitions the conducting annulus of a via or plated pad among the raster cells that have
copper on both contact layers, keeping the total conducting area. Each resolved portion has a vertical
branch. This is a magnetic option. The electric field keeps the original barrel footprint.

`--mqs-solver compressed` uses exact near entries and a symmetric second-order approximation for well-separated
clusters in a current-conserving iterative solve. It supports up to 4,096 filaments, subject to the near-pair
budget and frequency convergence. Use `--mqs-far-angle 0` to keep all retained pairs exact for a comparison
within the memory budget. The default dense path supports up to 650 filaments. Both paths can build an MQS SPICE
subcircuit and report its fit against their own field operator at the checked frequencies.

Use `--mqs-reference FILE` with `--stage export --format mqs-spice` to compare the unreduced magnetic field
against independently supplied impedance samples. The JSON file supplies `source` (one line), `ports`
(pairs of pad names in CLI order and polarity), `relative_tolerance` (e.g. `0.08`), `frequencies_hz`
(1 to 32 increasing samples inside the SPICE fit band), and `z_rl_ohm` (one square complex matrix per
frequency, each entry a `[real, imaginary]` pair). Use the same geometry, materials and current drive as the
extraction. The result lists compared frequencies, their span and per-sample errors in `model.mqs_reference`.
Resistance and reactance errors use their corresponding reference diagonal entries for port scaling.
The tolerance applies to both components. The report represents checks at discrete frequencies.
The subcircuit includes the reference name and the number of passing samples.

With `--format mqs-spice`, the exported RL branches represent both port currents and induced loop currents.
Give an ascending list of sample frequencies. The reduction projects the resistance and partial-inductance
matrices into a basis of DC port currents and MQS loop-current snapshots. The subcircuit uses resistors,
inductors and ideal current/voltage transformations. It is checked against the full MQS solution at DC,
the sample frequencies and intermediate points. `model.mqs_reduction.verification` lists the absolute error
and the error scaled by the geometric mean of the two driving-point impedances. The JSON warns if a checked
error exceeds 1%. Results outside the checked frequency band need their own verification.

Either SPICE format accepts `--eqs-at HZ` to replace the capacitive part with a passive RC model calibrated
to the EQS matrix at that frequency and to its DC conductance. `--sigma-sm` sets the assumed laminate
conductivity. This is a one-pole dielectric model with accuracy centred on the calibration frequency.
`model.eqs_calibration.verification` also compares it with EQS at half and twice that frequency. For an
electric-only subcircuit, use `--format spice` with `--pad` and `--eqs-at`. The external `env` pin is the
electric reference in both formats.

Run the independent ngspice readback with
`python3 validation/parasitics/compare_spice.py target/release/kisi`. See the
[reference coupons and resource benchmarks](../validation/parasitics/README.md) for field accuracy and memory measurements.

### `gaps`
Missing or default data: each gap has `id`, `priority` (high, medium, low), `area`, `issue`, `affects`, `views`
(the analysis categories it matters for: impedance, channel, power – the temperature estimate is part of power),
`where_to_find`, `write` (where it goes in `<board>.kisi.json`, with an example) and `items` (layers, classes,
parts with their MPN; `"dismissable": true` on items found only by a name; items of gaps that mix categories
carry their own `views` – a dielectric with only a default tanδ matters for the channel, not the impedance – and
the gap's `views` are then those of its items; capacitors in `cap-ratings` carry their `package` and, where the
part's own fields give part of the rating – a dielectric without a rated voltage –, a `suggest`ed PI_CAP value). `views` in the result says per
category whether there is anything to check (`applicable`, `why`) and its `state`: `ready` (no open high or medium
gap), `open`, or `nothing to check`. `--for impedance|channel|power` keeps the gaps of one category.
`dismissed` lists the items left out because `gaps.dismissed` in kisi.json dismisses them, with the reason (and
`not_applied` for items that are not reported). See [Preparing a board](preparing-a-board.md#the-gap-list). Fast,
no field solver.

### `config-check`
Checks `<board>.kisi.json` against the board: format, ranges, references, sources, field syntax kisi cannot read,
variants and the files they name, dismissed gaps. Prints `ok`, `errors`, `warnings`, the number of entries, and
`messages` – every error and warning with the categories (`views`) of the entry it is about.

### `config-template`
A `<board>.kisi.json` skeleton with this board's dielectric indices, net classes and suggested assembly variants
(from forks where all alternative parts are fitted). Keep only the entries you fill in.

### `stackups`
The fab stackup templates of kisi's library (`data/stackups.json`, first JLCPCB's impedance templates): per template
the fab, the template's name in the fab's order form, layers, nominal and pressed thickness, copper per layer
(`copper_um`), per dielectric kind, material, thickness (mm), εr, tanδ and a `note` on where εr and tanδ come from
(tanδ is an assumption where the fab publishes none), the solder mask and the `sources`. With a board
(`kisi stackups <board>`): `board` (copper layers, thickness from its stackup) and per template `fit` – `ok`, or the
`problem`: a different copper layer count, or a board thickness outside the fab's tolerance of the template's
nominal thickness (JLCPCB: ±10 %); `fitting` lists the ids that fit; and `comparison`: the impedance per net class
and layer under the board's stackup (column `board`, with its `source`) and under each fitting template side by
side – `columns` (id, label, source, thickness, dielectrics, copper), `rows` with per column a `cell` (`z_ohm`,
`dev_pct` from the target, `in_window`, `level` and `uncertainty_pct` as in [accuracy levels](models.md#accuracy-levels)).
`--tolerance` adds the band of the board's stackup to each row (as in `overview --tolerance`); for a template's
band, lay it over the board with `--stackup-preset ID`. `tolerance_defaults` are the default tolerances with their
sources. `kisi.mjs` runs the field solver for the rows' cross-sections under every stackup (on ThunderScope 120
cross-sections with the band, about 75 s on two cores the first time, then from the cache). `--preset ID,…` keeps those templates and adds
each one's `kisi_json`: the `stackup` entry for `<board>.kisi.json` with its sources
([reference](reference.md#board-configuration-boardkisijson)). `--stackup-preset ID` applies a template for one run
(any command).

### `profiles`
The interface profiles (`kisi profiles`), or one in full (`kisi profiles pcie3`). No board needed.

### `help`
The text above. `kisi.mjs` also accepts `--version`.

## Options
| Option | Commands | Meaning |
|---|---|---|
| `--pro FILE` | all with a board | the project file (default: `<board>.kicad_pro`) |
| `--config FILE` | all with a board | the board configuration (default: `<board>.kisi.json` next to the board) |
| `--no-config` | all with a board | ignore `<board>.kisi.json` |
| `--stackup FILE` | all with a board | stackup changes as the viewer stores them ([format](reference.md#other-input-files)) |
| `--stackup-preset ID` | all with a board | a fab stackup template (`kisi stackups`) instead of the board's stackup values: thickness, εr and tanδ per dielectric, copper and solder mask; an error when it does not fit the board (layer count, thickness) |
| `--preset ID,…` | `stackups` | only these templates, each with its `stackup` entry for kisi.json |
| `--tol SPEC` | all with a board | turns the option "fab stackups & tolerances" on with these tolerances: `thickness=10,er=5,copper=10,width=0.02mm` (%, width in mm or `width=20%`); keys left out: kisi.json `tolerances`, else kisi's defaults |
| `--tolerance` | all with a board | turns the option on (kisi.json's or the default tolerances); `overview`, `stackups`: also the band per net class, layer and tolerance (`tolerance`, `comparison` rows) |
| `--variant NAME` | all with a board | assembly variant: a KiCad 10 variant, one of the kisi.json `variants`, or `default` |
| `--class CLASS=PROFILE` | `interfaces`, `check` | interface profile of a net class (repeatable) |
| `--nets A,B` | `check`, `crosstalk` | only these nets |
| `--all` | `check`, `crosstalk` | all rows, not only the yellow/red or critical ones |
| `--max N` | `check`, `crosstalk` | at most N rows (default 30) |
| `--rise-ps PS` | `net`, `check`, `crosstalk` | edge rise time (default 35 ps) |
| `--roughness R` | `net`, `check`, `crosstalk` | copper roughness preset: `smooth`, `hvlp`, `standard` |
| `--s2p FILE` | `net` | write the channel's S-parameters (Touchstone) |
| `--s4p FILE` | `net` | write a pair's single-ended 4-port (Touchstone) |
| `--tree FILE` | `power`, `thermal` | power tree as JSON instead of the fields ([format](reference.md#other-input-files)) |
| `--pdn RAIL` | `power` | add Z(f) of this rail |
| `--ambient °C` | `thermal` | ambient temperature (default 25) |
| `--airflow m/s` | `thermal` | forced air flow over the board |
| `--vertical` | `thermal` | the board stands vertically (natural convection) |
| `--h W/m²K` | `thermal` | surface coefficient per side instead of the convection correlations |
| `--via-cavity` | `net`, `check`, `report` | experimental: the via models' plane pairs as finite cavities (board edges, stitching vias, decoupling capacitors – estimated parasitics); slower |
| `--via-returns` | `net`, `check`, `report` | experimental: return groups per plane pair in the via models (a return via shorts only the pairs it joins; capacitors close supply/ground pairs) |
| `--out PATH` | `report`, `export`, `parasitics --stage export` | for parasitics, the output file or directory for a layered deck; for other commands, where to write the report (default `analysis/kisi.json` next to the board) or the export's folder (default `analysis/export/<name>`) |
| `--lane NAME` | `export` | the lane to export (a net of it) |
| `--bus NAME` | `export` | the bus to export, all its lanes (as `kisi interfaces` names it) |
| `--format LIST` | `export`, `parasitics --stage export` | for parasitics, `spice`, `mqs-spice`, `fastercap` or `fastercap-layered`; for channel export, `lib`, `spice`, `xyce`, `ltspice`, `touchstone`, `kicad` (comma-separated; default all) |
| `--fmax GHZ` | `export` | top frequency of the compact model's cells (or the ladders) and the Touchstone grid (default 25 GHz, at least 1.25 × the bit rate); `profile`: 5 × Nyquist of the lane's profile or 0.5 / t_r of its edge, the higher |
| `--fmin GHZ` | `export` | start and step of the frequency grid (default f max / 500) |
| `--kicad-style STYLE` | `export` | `detailed` (one symbol per element, default) or `compact` (the lane as one symbol) |
| `--model MODEL` | `export` | line sections as `compact` (lossless-line cells: LC lines with the fitted losses lumped once per cell, default) or `ladder` (RLGC ladders) |
| `--corners` | `export` | also the low- and high-impedance tolerance corners (folders `zlo/`, `zhi/`); turns the option "fab stackups & tolerances" on ([export](#export)) |
| `--bounds XMIN,YMIN,XMAX,YMAX` | `parasitics` | extraction window in KiCad board coordinates (mm) |
| `--pad REF.PAD` | `parasitics` | label a terminal at a footprint pad (repeatable) |
| `--reference-pad REF.PAD` | `parasitics` | label the physical reference pad |
| `--stage STAGE` | `parasitics` | `geometry`, `es`, `ms`, `export`, `mqs` or `eqs` |
| `--port PLUS,MINUS` | `parasitics` | orient a galvanic pad pair (repeatable) |
| `--port-contact point\|area` | `parasitics` with `--port` | magnetic pad current injection, default `point` |
| `--cell-mm MM` | `parasitics` | copper raster pitch (default: window length / 16, bounded to 0.10–0.50 mm) |
| `--air-mm MM` | `parasitics` | electric-box padding (default: quarter of the longest window side and at least two cells for `grounded`, or twice the longest side and at least eight cells for `open`) |
| `--boundary grounded\|open` | `parasitics` ES, EQS or SPICE export | electric outer boundary, default `grounded`. `open` approximates free space outside the local laminate window |
| `--electric-solver finite-volume\|fastercap` | `parasitics` ES or SPICE export | built-in layered finite volume (default) or installed JKU FasterCap for open electrostatics |
| `--refine-xy N` | `parasitics` with `--boundary open` | locally split the rows and columns around copper boundaries into `2^N` cells per base interval, levels 1–3 |
| `--check-convergence` | `parasitics` ES with `--refine-xy` | report the change in each capacitance against the preceding refinement level |
| `--plating-um UM` | `parasitics` | via and plated-pad barrel thickness (default 25 µm, estimated) |
| `--filaments N` | parasitics MQS sweep or export | through-thickness current channels per in-plane branch, 1–12 (default 3) |
| `--width-filaments N` | parasitics MQS sweep or export | current channels across the width of each in-plane branch, 1–12 (default 1). Multiplies the thickness channel count |
| `--surface-filaments` | parasitics MQS sweep or export | grade the through-thickness channels toward the copper surfaces. Cross-sectional areas and DC resistances follow their actual thicknesses |
| `--separate-filaments` | parasitics MQS sweep or export | resolve independent filament nodes inside planar copper, with width and depth connections |
| `--filament-axis x\|y` | `--separate-filaments` | board axis along which to subdivide length (default `x`); width subdivision uses the other board axis |
| `--length-filaments N` | `--separate-filaments` | segments per raster step along the selected axis, 1–12 (default 1) |
| `--edge-filaments` | `--separate-filaments` or `--mqs-solver fasterhenry` | grade width channels at exposed transverse copper edges, requires at least two width channels |
| `--via-filaments N` | `--separate-filaments` | connect sectors of the plated barrel directly to sheet strands, 1–4 radial bands |
| `--mqs-current-port N` | parasitics MQS sweep | include branch currents for the one-based port index |
| `--mqs-reference FILE` | `--stage export --format mqs-spice` | compare the unreduced magnetic solution against external impedance samples from a JSON file |
| `--volume-inductance` | parasitics with `--port` | approximate near-field partial inductance with rectangular volume integration |
| `--spread-vias` | parasitics with `--port` | distribute plated-annulus area over adjacent resolved copper cells for the magnetic solve |
| `--mqs-solver dense\|compressed\|fasterhenry` | parasitics MQS sweep or export | dense direct solve (default), compressed far-field iterative solve, or installed Rust fasterhenry for MQS sweeps |
| `--mqs-far-angle RADIAL_RATIO` | compressed MQS | maximum combined cluster radius divided by centre distance for far approximation, from 0 through 0.4 (default 0.25) |
| `--frequencies HZ,…` | parasitics MQS or EQS sweep, MQS export | ascending list of up to 32 frequencies in Hz, including optional DC |
| `--workers N` | parasitics MQS or EQS sweep | maximum concurrent frequency workers (default 1). Each needs its own numeric factor. Node workers also keep separate WASM memory and board state |
| `--ram-budget-mib MIB` | parasitics MQS or EQS sweep | estimate the worker cap from this budget, optionally further limited by `--workers`. JSON includes the planning allowances and warns when only a serial run can be attempted. This is a planning estimate |
| `--sigma-sm S_PER_M` | parasitics EQS sweep or calibrated SPICE export | assumed DC conductivity of the laminate (default zero) |
| `--eqs-at HZ` | parasitics SPICE export | calibrate the passive RC part at this positive frequency while preserving DC leakage |
| `--for VIEW` | `gaps` | only the gaps of one category: `impedance`, `channel` or `power` |
| `--formula` | field-solver commands | no field solver (formula impedances) |
| `--field-time S` | field-solver commands | time budget for new solves, default 120 s |
| `--field-all` | field-solver commands | all cross-sections, not only those of nets with a target |
| `--field-xt` | field-solver commands | also the coupling cross-sections of critical crosstalk victims |

## Assembly variants
`--variant NAME` (over `"variant"` in `<board>.kisi.json`) chooses which parts are fitted. When a board has
variants – or forks where all alternative series parts are fitted – and none is chosen, `interfaces`, `check` and
`report` stop with the list of variants (exit code 1) and `gaps` reports it; `power` and `thermal` warn and count
the parts as in the board file; the other commands do not depend on the fitted parts. `variant` in the output
says which one was analysed. How variants are defined: [reference](reference.md#variants).

## Field solver
`overview`, `net`, `check`, `crosstalk` and `report` run the 2D field solver (`kisi.mjs` only) for the
cross-sections of nets with a target, the most routed length first, in worker threads, and stop starting new
solves after `--field-time` seconds (default 120). The first run on a board can take minutes; results are cached
in `~/.cache/kisi/field-cache.json` (`$XDG_CACHE_HOME/kisi`, Windows `%LOCALAPPDATA%\kisi`, or `$KISI_CACHE`), so
later runs are fast and the coverage grows. `field_solver` in the output shows the coverage
(`target_length_coverage_pct`); formula values fill the rest. `--formula` skips the solver; the native `kisi`
always uses formulas and says so in `field_solver_note`.

## Threads
`check` (and the check in `report` of the native build) computes its rows on up to 4 threads, fewer on machines
with fewer cores; `KISI_THREADS=n` sets the number (1: no extra threads). The viewer's check uses Web Workers the
same way. The result is identical to one thread.

## Exit codes
`0` success; `1` an error (unknown command or option, unreadable file, a lane command without a chosen variant),
with `{"error": …}` on stdout; the native `kisi` without arguments prints the help to stderr and exits with `2`.
