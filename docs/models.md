# Models and limits

What kisi computes, how, how well it agrees with references, and which numbers are estimates. kisi is a quick
design check: its results are estimates without any warranty of correctness, not a replacement for sign-off
simulation or measurement.

## Scope: what kisi computes and what it leaves to other tools
kisi is a fast linear checker. It computes the board's lines, vias and channels as linear networks in the frequency
domain and judges them against interface profiles with a linear transmitter and receiver: impedance, loss, return
loss, skew, crosstalk estimates and a linear eye for every lane of a board in seconds, plus the DC and PDN analyses
of the power side.

Out of scope, on purpose: IBIS and IBIS-AMI buffer models, equalisers (CTLE, FFE, DFE) and transient simulations
with non-linear drivers (overshoot and ringback with real buffers, DDR timing flows, long patterns). For sign-off,
export the channel ([Channel export](#channel-export)) – as Touchstone files (a lane, or a whole bus as one N-port)
or as SPICE subcircuits – and simulate it with the buffers in a tool made for that: PyBERT, ngspice, Xyce or LTspice
with IBIS models, KiCad's simulator.

## Why kisi is small and fast
- **Linear networks in the frequency domain.** A line is a chain of 2×2 ABCD matrices per frequency (RLGC per
  cross-section), a via a small ladder, a part a few impedances; a lane is the product of these matrices – a few
  hundred multiplications per frequency point. Where a lane branches (a pair as a 4-port, receivers on a
  multi-drop line, an N-port file behind a connector) kisi solves one small linear system per frequency (nodal
  analysis with a handful of nodes). There is no Newton-Raphson iteration and no time stepping: the eye comes from
  the step response of the linear network.
- **Compared with a circuit simulator:** a lane takes kisi about 0.15 s (ThunderScope: 71 lanes in about 11 s on
  one thread, a few seconds on several cores). The same ThunderScope LVDS lane exported as a SPICE ladder has about
  42 000 elements and takes 6–15 minutes in ngspice or LTspice; the compact export (the default, lossless-line cells)
  brings it to about 8 000 elements and one minute, with the same accuracy in the band.
- **2D, not 3D.** Impedances come from formulas (a board in under a second) or from a quasi-static 2D field solver
  per cross-section – only for nets with a target, cached on disk and in the browser; vias, pads and planes use
  reduced models checked against 3D references instead of a full-board 3D solution.
- **Sparse and parallel where it counts.** The DC voltage drop, temperature and PDN grids use sparse solvers
  (`kisi-sparse` on faer); the channel check computes its lanes on several threads (native) or Web Workers
  (viewer) with results identical to one thread.
- **One engine, compiled once.** The models are Rust compiled to WebAssembly: the whole viewer including the field
  solver is one HTML file of about 3 MB that runs offline in a browser, and the same engine runs the Node CLI
  `kisi.mjs`.

## Impedance
kisi computes every track's impedance in two ways:
- **Formulas** – in a second for every track: Hammerstad-Jensen (microstrip), Wheeler (stripline), IPC-2141
  (pairs), and conformal mapping (Ghione & Naldi; Simons) for coplanar lines, i.e. copper of any net on the
  trace's layer within 3 h (at most 2 mm) beside it.
- **2D field solver** – js_2d_fields by Henrik Forstén (GPL-3.0), quasi-static, included unmodified (see
  [UPSTREAM.md](../UPSTREAM.md)), its linear solver in Rust (`crates/kisi-sparse`). Cross-sections are taken
  along every line with its reference planes (also across gaps), coplanar copper and the differential partner.

How close they are, against CST Studio Suite on 620 cross-sections ([Validation](#validation); median / 90th
percentile):

| Line type | Formula | Field solver |
|---|---|---|
| microstrip, symmetric stripline | 0.2 / 0.4 % | within 1 % |
| microstrip with solder mask | 1.2 / 1.8 % | within 1 % |
| with coplanar copper (CPWG, stripline with coplanar ground) | 0.5–0.9 / 1.3–1.7 % | within 1 % |
| offset stripline | 2 / 9 % | within 1 % |
| edge-coupled pair, Zdiff (microstrip / stripline) | 2.7 / 12 % · 4.3 / 33 % | within 1 % |
| over a cut-out in a layer between trace and plane | flagged "rough", 25 % and more | within 1 % |

**Known limits** (details and numbers in [validation/cross-sections.md](../validation/cross-sections.md)):
- **Trace shape:** every trace is a rectangle of the drawn width and full copper thickness; KiCad's stackup has no
  etch factor. Real traces are etched to a trapezoid, so kisi's Z0 comes out about 2–4 % low for 35 µm copper,
  less for thin inner layers.
- **Coplanar formulas:** a pair with coplanar ground on one side only is approximated as the mean of two symmetric
  pairs (Zeven typically 10 % off, up to −47 / +70 % for very narrow gaps under solder mask); the partner is taken
  as wide as the trace; stripline pairs and covered traces with one plane ignore their coplanar copper. The field
  solver is not affected.
- **Pads and gold fingers:** a track inside an SMD pad of its own net has the pad's cross-section, a cut-out in the
  plane included; the rest of a part's pad is a shunt capacitance (without a cross-section, an estimate per
  package from `data/components.json`). Copper with no plane above or below takes its return in the coplanar
  copper and a pair's partner (an estimate); with nothing within 0.5 mm beside it the channel uses 1.5 × the
  target impedance. Against 3D: [validation/vias.md](../validation/vias.md) (group P).

**Fab tolerance band** (the option "Fab stackups & tolerances", off by default). The fab builds every board with
some spread – dielectric thickness, εr, copper thickness, trace width –, and that usually moves the impedance more
than kisi's calculation is off (the [accuracy levels](#accuracy-levels): about 1 % with the field solver, 2–11 %
with formulas; the viewer gives a value's accuracy in its tooltip). With the option on kisi shows the band wherever
it shows an impedance (net, lane, tooltip, the board map's Tolerance mode, `net`/`check`/`overview`); the band and
the accuracy are not added. The band comes from one-at-a-time sensitivities: central
differences ΔZ = (Z(x + δ) − Z(x − δ)) / 2 for each dielectric's thickness and εr inside the cross-section, the trace
layer's copper thickness and the trace width, combined as worst case Σ|ΔZ| and as root sum of squares √ΣΔZ². The
width tolerance is symmetric – every copper edge moves by half of it, so gaps shrink as widths grow – with no etch
factor (trapezoid). Per cross-section kisi takes the formulas' relative differences and scales them to the
cross-section's impedance (field solver or formula), a net's band is the length-weighted mean (the tolerances move
all of its pieces the same way); the per-class table of `--tolerance`, `kisi stackups` and the viewer's “Compare &
tolerances” uses the field solver's differences where it has the perturbed cross-sections. The status compares the
nominal value and the RSS band with the class's window (its interface profile's tolerance, else the fab's ±10 %):
inside, nominal inside but the band leaves, nominal outside. It is a linear estimate around the nominal value, and
information only: no verdict uses it. The tolerances: kisi's defaults (`data/stackups.json`, mostly estimates) <
kisi.json `tolerances` < `--tol` or the viewer's edits ([reference](reference.md#board-configuration-boardkisijson));
the option is on with a kisi.json `tolerances` entry, `--tolerance` or `--tol`, or the viewer's switch.

**Other stackups** (`kisi stackups`, the viewer's Stackup view): per net class and layer kisi takes the
cross-section with the most length (pads left out; a coupled one for a differential target) and evaluates the same
geometry – references, coplanar copper, partner – under other stackups with the formulas or, where it has the
result, the field solver.

## Lines
RLGC per cross-section, passive and causal by construction (the series impedance and the shunt admittance per
metre are positive-real functions of frequency):
- **Conductor:** the DC resistance turning into the skin effect (Wheeler's incremental inductance, or the field
  solve's resistance), R_dc·√(1 + jf/f_c) with its internal inductance, times the causal Huray roughness factor
  (Bracken, DesignCon 2012) – its loss part is Huray's, its inductance part what Kramers-Kronig requires. The
  roughness presets `smooth`, `hvlp`, `standard` are estimates.
- **Dielectric:** one Djordjevic-Sarkar model (a wideband Debye distribution fitted to εr and tanδ at 1 GHz) for
  ε′ and ε″ – in the lines, the via ladders and the coaxial via sections alike.
- **Microstrip dispersion:** a lossless Lorentz term that follows Getsinger's rising εeff below a resonance
  above the band. A passive line cannot follow a rise of εeff with frequency except below a resonance; a
  microstrip on a thick dielectric, whose Getsinger corner lies inside the band (at 50 Ω and 25 GHz from about
  0.4 mm), gets the rise at the top of the band and less below it.

RLGC within 2 % of HFSS.

A channel is a network of N-port elements solved by nodal analysis (`kisi_si::rf::network`): the line's ABCD
cascade, a differential pair as a 4-port (coupled sections from the odd and even mode, via pairs, stubs on both
lines paired up), receivers on side stubs, a Touchstone file behind a connector as an S-parameter block. For a
single line it equals the cascade to numerical precision. TDR comes from S11 (Sdd11 for pairs).

## Vias
A physics-based ladder per via (`kisi_si::via_pbm`): capacitances from an axisymmetric Laplace solve, the plane
pairs as radial lines with the nearby return posts (vias and plated pins of ground and supply planes, the nearest
12 within 3 mm), pads and annular rings, antipads from the zone fills (non-round ones as an equivalent circle),
pours on the via's signal layers as coplanar returns, stubs and back-drill, the junction to the traces; pairs
with their partner. Passive by construction: the plane-pair matrices treat every barrel as a cylinder of
uniform current, and a pair's modes are taken as (Z_PP + Z_NN)/2 ∓ Z_PN (the earlier Z_PP ∓ Z_PN gave via pairs
with returns on one side a negative resistance from a few GHz). Vias that do not cross a plane are coaxial sections. Compared with 3D results of kisi's own
FDTD solver ([Validation](#validation)): via impedance in the TDR median 2.4 %, 90th percentile 5.1 % (single
vias), pairs 4.0 / 5.7 % in Zdiff; delay within 0.21 ps (single vias) and 0.18 ps (pairs, median); pairs within 1.8° phase (median); stub notch within 1.5 % (`validation/fdtd/results/kisi_models.json`; the 3D result and kisi's channel each de-embedded with their 2×thru, every fixture referred to its own line impedance first); the
three board vias with a 3D reference within 0.04–0.37 dB up to 12 GHz. An estimate, not a 3D result: above 12 GHz the ladder follows the 3D results only where its return posts close
the via's cage. Known limit: a via whose inner-layer exit has one plane close and the other far or missing comes out too capacitive – on the three such references (X_s8x4, B_ts6_L1L3_stub, X_s8x2) the TDR minimum is 7.5–11 % low and the via's loss can be overestimated (X_s8x4 −0.4 against −0.1 dB at 20 GHz); no model change tried so far fixed them without moving the other vias ([validation/vias.md](../validation/vias.md)). A via whose path crosses a ground/supply plane pair that no return via bridges gets a warning.
`--via-cavity` (finite plane pairs) and `--via-returns` (return groups per plane pair) are experimental options.

## Parasitic extraction
`kisi parasitics` (CLI only) computes R, L and C of a small rectangular window of the board – the copper around a
few parts, a few millimetres to about 20 mm – for circuit simulation ([CLI](cli.md#parasitics)). It is local and
quasi-static: no full-board extraction, no radiation or resonances of the board (a warning when the window is not
well below a tenth of the wavelength).
- **Window:** given (`--bounds`), or chosen from the terminals: the electrodes' whole copper and twice its
  distance to the nearest plane (1–3 mm) for capacitance; for R
  and L the margin around the ports' pads is doubled until a DC solution changes by less than 5 %. In a plane the
  current spreads out like that of a dipole, so what lies outside counts less with every step.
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

Every result is an estimate with an `accuracy` block from `data/accuracy.json`. On the coupons and six windows of
the example boards ([validation/parasitics.md](../validation/parasitics.md): FastCap 2.0, FastHenry 3.0.1 and
kisi's DC IR-drop solver on decks built by a separate reader of the board, analytic values) the typical deviations
are:

| Quantity | fast | standard (default) | fine |
|---|---|---|---|
| capacitance, self and large couplings | 8 % | 8 % | 6 % |
| small couplings (below a tenth of the self capacitance), where they are resolved | 20 % | 20 % | 20 % |
| DC resistance | 12 % | 10 % | 12 % |
| inductance (DC; at `standard` also 1 MHz) | 12 % | 5 % | 5 % |
| AC resistance, up to `accuracy.r_ac.resolved_to_hz` | 15 % | 10 % | 15 % |

**EQS is experimental.** `accuracy` covers ES, MS and MQS. For the admittance with laminate loss only kisi's own
checks exist: without loss it equals ES on the same grid, and a conducting laminate adds its leakage at DC. A
comparison with an independent solver and with board windows is missing. Its solve is direct and limited to 32 000
unknowns, so it runs without the refinement at copper edges and refuses larger windows. The result carries a warning.

**What is outside the model:** wave propagation and radiation (the window must stay small against the wavelength;
above a tenth of it the result warns), magnetic materials such as ferrite cores, and bodies that are not on the board
(shield cans, connectors). For a via or a cross-section at high frequency use the
[field views](reference.md#field-views).

**Run time:** seconds to a few minutes per window; the comparison with FastCap and FastHenry at equal accuracy is in
[validation/parasitics.md](../validation/parasitics.md#performance).

What these numbers assume:
- **The window is the problem.** Copper outside `--bounds` does not exist for the solve. A node or a current path
  that the window cuts gives the window's value, not the board's (a warning names the nets): on the board windows,
  0.5 mm more on each side moved the capacitance of a cut node by 8–89 % and the DC resistance of a cut ground
  return by 13–38 %, while nodes and paths wholly inside moved by less than 1 %.
- **R and L hold for kisi's port contact:** the current spread over an SMD pad by area (`--port-contact area`). On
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
edges), within ±8 % on the board windows. The DC resistance of a loop returning through plated pads is about 10 %
high (the coupon's buck loop: its return through two drilled pads +19 %). The solvers' sizes (electric grid
3 000 000 voxels, 200 000 DC branches, 400 000 filaments with 100 million near pairs) suit windows of a few to
about 10 mm; above them the command says which limit and what to reduce.

## Lanes and the channel check
- **Lanes:** `kisi_si::topology` follows nets through series resistors and AC-coupling capacitors from device to
  device (or to a connector). Series parts and terminations carry package parasitics from
  `data/components.json` (estimates). The transmit direction is a guess (the termination sits next to the
  receiver) and can be swapped.
- **Stubs:** copper of a lane net that leaves the path is an open side stub – to unused pads and test points, to
  the pads of parts that are not fitted (with their pad capacitance, an estimate), and – when all alternatives of
  a fork are fitted – through the other part to the other device. A stub hangs on the side of a via that matches
  its layer.
- **Multi-drop:** on a line along one path the devices on side stubs are receivers with the profile's receiver
  model; the worst eye counts. Multi-drop trees through series parts are listed, not checked.
- **Eye:** PRBS7 NRZ with the profile's linear transmitter and receiver, from the lane's network (pairs:
  differential drive of the 4-port; ends per line to AC ground, so the common mode sees the same termination).
  No equalisation, jitter or noise. The step response has a DC point (the resistances of the signal band; where
  the channel changes below the lowest frequency – a small coupling capacitor, a choke – that frequency stands
  for DC) and the Gaussian edge as window. Warnings when the band ends inside the edge spectrum (above 35 % left:
  the edge rings by about 2 % and more), when there is response before the signal can arrive (non-causal data,
  time aliasing) or the step has not settled, and when S-parameters are not passive.
  Height: the largest distance between the lowest one and the highest zero over the sampling phases; width: the
  opening at half the DC level around that phase. The viewer draws both where they are measured.
  Its option "Eye mask" (off by default) adds the area no waveform may enter: the standard's mask where
  `data/interfaces.json` has one (USB 2.0), else a box of kisi's limits (eye width × the height that is red
  below it), a guide value. It is no part of the verdict: noise, jitter and the equaliser are not in this eye.
- **At a connector:** the eye uses the end set in `connector_ends` and the channel behind it; without a channel
  behind the connector it covers the board share only and is information, not judged. Lanes from connector to
  connector have no eye (transmitter and receiver are off the board).
- **Verdict:** one function (`kisi_si::profile::judge`) for viewer and CLI. Limits marked "kisi" in the profile
  sources are guide values, not standards. Mode conversion (Scd21) is information, not judged.

## Crosstalk
A coupling scan of every net with a target: NEXT and FEXT from the neighbouring tracks, critical from 1 % of the
aggressor swing (pairs as differential noise, with the common-mode noise beside it). The estimate uses formula
coupling; the field solver refines the critical couplings. Broadside overlaps between layers are detected and
counted, not computed. Several aggressors at once are only combined for the lanes of one N-port file behind a
connector.

## Power
- **DC IR drop:** copper rasterised per layer into square cells (0.05 … 1 mm, automatic) with the copper
  fraction of every cell, neighbouring cells joined by the copper on their common face (a wider track at any angle
  within 0.3 %), tracks narrower than three cells as line conductors along their centre line (their
  resistance at any angle), vias as barrels (25 µm plating) whose contact with a pour is corrected for the cell
  size (Peaceman: a barrel smaller than the cell acts as its true radius, a larger one as an equipotential disc);
  per rail and for the ground return, which is solved like a rail with the supply input as 0 V. Every part
  returns what it draws from the supply rails minus what it feeds into them (a buck converter takes current from
  ground). Largest drop within 0.9 % of a converged reference (median of 18 rails on 7 boards, at most 12 % on a
  motor supply of overlapping wide tracks); see [Validation](#validation).
- **Power tree and losses:** from `PI_REG`/`PI_LOAD`. The power a load draws counts as heat in the part (an
  estimate), regulator losses on the regulator, copper loss is I²R from the DC solutions. A switching regulator
  without an efficiency gets 85 % (an estimate, marked); a curve (`eff=78%@20mA,…`) is read at the converter's own
  output current, linear in log I, its end values held outside. Currents and voltages are iterated until they agree;
  a tree that does not converge (a converter behind too much resistance) is a warning. A pass element (ferrite, shunt, load switch, 0 Ω link)
  passes its current through (input current = output current) and drops I·R: in the tree its output rail sits at
  its input rail's voltage minus I·R, its loss is I²R (once, on the part), and the loads behind it draw their
  power at that lower voltage – so input power = loads + losses stays exact. A voltage given for a pass element's
  output (name or `@V`) gives way to this one; a warning names it when it differs by more than 10 % (not one that a pass element only carried over). What cannot be
  right is named, not corrected: a rail that nothing feeds (its power is missing in the input power), a pass element
  that loses more than 10 % of its input voltage (all of it: an error), a converter on a rail of unknown voltage (no
  input current), more power out than in (an LDO that raises its voltage).
- **Several elements on one rail:** pass elements between the same two rails (parallel links) share its current by
  their conductance – without any resistance equally, an estimate. Regulators of one kind with the same input rail and
  output voltage share it by their rated current, equally if one has none – an estimate, marked as such: the real
  split follows their output voltages, load lines or current sharing. Everything else is an alternative source and
  is switched: exactly one feeds the rail, the others carry no current, lose nothing and draw no quiescent current,
  and nothing flows upstream through them. The choice is `supply` in kisi.json, `--supply` or the viewer
  ([CLI](cli.md#alternative-sources)); by default the source with the highest voltage at the rail, compared without
  load – what a diode-OR does; the forward voltage of a diode is not modelled (give it an `r=`). `D1+D2` lets named
  sources feed together. Unlike ones share by their voltages and resistances: each gives (V_i − V)/R_i, with the
  resistance of the links before it, and V is where the currents add up to the rail's; a regulator holds its voltage
  (R = 0), equal ones share equally. A source below the rail gives nothing and is named: kisi takes every source to
  block, like a diode – a plain link would feed back. The split is an estimate, since tolerances of a few 10 mV
  change it. Loads given
  as a power draw their current at the voltage of the source in use. The ground return's 0 V is an input that carries current.
- **Several sources in the DC solution:** the tree knows no copper. In the IR drop links that share, and unlike
  sources named together, are voltages behind resistances in the rail's linear system: the voltage at a link's input
  pads without the current of these links, and in series the link's own resistance, the copper of its input rail (from
  unit currents at the links' pads) and the links before that rail. So the links and the copper on both sides find
  their split together – as solving both rails at once does, within 1.4 % of the drop in 103 random nets of tracks
  (median 0.12 %). Two
  0.1 Ω links 80 mm apart with a load of 2 A beside one give 1.16 A and 0.84 A, not 1 A each. A link that would take
  current back blocks; a source that gives nothing in the tree stays out. Regulators that share by their rating or
  equally keep the tree's shares as given currents, the highest of their outputs at the rail's voltage: their split
  comes from their control. The rail's voltage, from which its drops count, is the highest at the pads of its sources.
  `rails[].sources` lists each one's current against the tree's; a `split_note` says where they differ. The balance,
  the parts' losses and the rails before the links stay with the tree's currents.
- **Supply path:** the rails are solved parents first. A rail behind a pass element starts at the DC voltage
  solved at the element's input pads on the rail before it, minus I·R, so chains of pass elements cascade; a
  regulator sets its output voltage again. Per load, `kisi power` (`supply_paths`) and the viewer give the
  worst voltage at its pins over the whole path from its regulator or input, the drop, and its parts: the copper
  of every rail on the way and the I·R of every pass element. Per element the input at its pads; for an LDO the
  headroom (input at the pads minus output) against its dropout at that load: `dropout=` at the rated current,
  scaled linearly with the load. This is an approximation (a pass transistor in its resistive region; the dropout
  of a bipolar LDO does not go to zero at light load). Too little headroom is a warning with the shortfall; the
  output voltage is not lowered. A buck whose input at the pads is not above its output, or a boost whose input is
  not below it, is a warning too; the margin a buck needs above its output (switch and inductor resistance, maximum
  duty cycle) is not checked. For an LDO without `dropout=` only an input at or below the output is a warning. The
  drop with the ground (`drop_incl_ground_mv`, "incl. GND" in the viewer) is what a load misses between its supply and
  ground pins: the drop + (g_load − g_source) on a positive rail, the drop − (g_load − g_source) on a negative one, with
  the ground's offset g at the load and at the ground pads of the regulator or input at the head of its path – a
  regulator holds its output against its own ground, so the return before it does not count again. Load currents do not change with the voltage (constant-current loads).
- **Ratings:** `irated=`, `isat=`, `irms=` and `p=` of the parts in the current path (`PI_SERIES` of a pass
  element, or of the `in=` / `out=` part of a regulator, such as its inductor) and a regulator's `ilim=`, against
  the tree's DC current and I²R; above the limit is a warning. For the inductor of a buck or boost
  with `fsw=` and `l=` the ripple is added: ΔI = V_out·(1 − V_out/V_in)/(L·f) for a buck, V_in·(1 − V_in/V_out)/(L·f)
  for a boost; the peak (mean + ΔI/2) goes against `isat=` and the switch's `isw=`, √(I² + ΔI²/12) against `irms=`
  and `p=`. This is the ideal converter in continuous conduction at the tree's voltages: no losses in the duty
  cycle, no tolerance or saturation of L, no load steps or start-up, and not the pulses of a power-save mode at
  light load. A valley current limit given as `isw=` is judged on the safe side. Without this data the ripple is
  not in the current. An inverting, SEPIC or buck-boost converter's inductor, which carries more than the output
  current, is not calculated: its `isat=`, `irms=` and `p=` read "not checked". A ferrite bead above 20 % of its
  rated current gets a note: its impedance falls with DC bias
  ([Analog Devices, Analog Dialogue 50-1](https://www.analog.com/en/resources/analog-dialogue/articles/ferrite-beads-demystified.html)),
  and the PDN derates it (below).
- **Via barrels:** a barrel's loss is the I²R of its plating, cross-section π·(d − t)·t (plating t inside the
  drilled hole d). The temperature takes it as heat on its two contact cells, half each; the losses map leaves it
  out of the layers and the sums (half of it on one cell would read as a power density that grows with 1/cell²)
  and shows the via as a marker with its loss, current and current density in the plating. The current capacity
  beside it (and in `kisi power`, [CLI](cli.md#power)) is an estimate: the IPC-2152 conductor chart (a curve fit,
  `data/thermal.json` `via_current`) for the plating cross-section at a 10 K rise – conservative, as a via runs
  cooler than a trace of the same cross-section. A via's current is the largest of its barrel steps. On
  ThunderScope and LibreVNA the barrels carry 5 % and 2 % of the copper loss; the most loaded vias carry 46 %
  (0.56 A, +VUSB) and 26 % (0.35 A, +5V) of their estimate.
- **PDN:** a lumped model of regulator, plane and capacitors with a plane model above 1 MHz; a regulator output is a
  series R and L, `zout=` and `lout=` of its `PI_REG` or 2 mΩ and 20 nH (an estimate) – no control loop. The lumped
  model puts it at the rail's own source; behind a pass element (ferrite, inductor, load switch) that is a regulator with
  kisi's default output behind the element's impedance (the same model as per IC, a bead at its DC current), with a
  warning that the capacitors before it are missing. The model per IC follows the rail through its
  series parts to the regulator: resistors up to 10 Ω, inductors, ferrites and every `pass` element of the power tree
  – a load switch, fuse, diode, MOSFET or jumper is a series resistance with the tree's `r=`, not a regulator; an
  alternative source that is off is open. Per IC the rail's
  copper on all layers as an AC grid with plane capacitance (via contacts corrected as in the DC drop; copper that is
  one piece on the board is one piece in the grid, a neck narrower than a cell with the width it has on the cells'
  faces, and pieces with a clearance between them stay separate at any cell size), capacitors with ESR/ESL and DC-bias derating
  (estimated per package unless `PI_CAP` gives the data; the rated voltage and the dielectric also from the parts'
  own fields, the Value or the Description – [Capacitor ratings](reference.md#capacitor-ratings-from-the-parts-fields)), ferrites and series parts up to the regulators
  (typical values unless `PI_SERIES` gives them); the lumped model takes the same capacitors. A capacitor may
  have more than two pads: several per side (polymer, electrolytic), pads without a net, or three terminals (in, out,
  ground), counted once with the closest supply and ground pad (named C and a number, or, with three or four pads,
  anything with C whose value is a capacitance, as `CIN1`; a second net that is no supply makes it no three-terminal one) for its mounting – without `PI_CAP esl=` the ESL is
  the estimate of a two-pad part of its size, too high for a three-terminal one. Its through path between two nets
  is a link only as a `pass` element of the power tree (a warning says so). Arrays with a capacitor per net are
  left out and named. The loop inductance of each capacitor to the IC, a target from the IC's current step (or `PI_TARGET`),
  and the anti-resonances: both sweeps add points around their maxima, so that a peak of high Q between two points of
  the logarithmic grid is seen at its height.
- **Ferrite beads under DC current:** a bead is Rdc + (Lp ∥ Rp ∥ Cp). Its DC current is the power tree's, for the chosen
  sources and variant; Lp and Rp fall with it, Cp stays. In this order: the part's own points
  (`PI_SERIES z100@0.5A=35`: |Z| at 100 MHz, between points linear in ln|Z|, beyond the last one held, which is said);
  else kisi's curve over x = I/I_rated (`irated=`), Lp/Lp0 = 1/(1 + (x/0.051)^0.97) and Rp/Rp0 = (Lp/Lp0)^0.222; else no
  derating and a warning that the impedance is too high. **The curve is an estimate from two parts** (Analog Dialogue
  50-1: 15 % and 30 % of the inductance left at 20 % of the rated current, about 10 % at 50 %; Rp from one Würth part whose
  peak falls by 40 % while its low-frequency impedance falls by up to 90 %). Its band – (x/0.051)^0.97 times and divided
  by 2 – is a kisi choice that holds every number found in text or tables: |Z| at 100 MHz of the same two parts at 50 % (10
  and 21 % left; the curve 13 %, band 7 … 23 %) was not used for the curve. The rated current is a thermal limit and says
  little about saturation: another part, above all a signal bead of a few hundred mA, can lie outside the band, and
  nothing published supports the shape below 8 % of the rated current. For a rail that matters take `z100@` from the
  vendor's curves. Filter resonances use the derated bead and name the regulator's `fsw=` when it is known.
- **Filters: isolation against impedance:** a bead or inductor that keeps noise out also raises the impedance the IC
  sees. Per IC behind series parts (resistor, inductor, bead, pass element) kisi gives both over the same frequencies (the
  viewer in the tabs Impedance Z(f) and Isolation of a rail):
  - the IC's own Z(f), Z22, against its target;
  - the isolation in dB, how much smaller a noise voltage is on the other side of the filter: from port 1 to the IC
    |Z11/Z21| (a regulator's ripple, another part's noise), and back from the IC to port 1 |Z22/Z12| (what the IC gives
    to the others). 0 dB is no isolation, 40 dB a hundredth. Below 0 dB the filter amplifies: its resonance with the
    capacitors is not damped enough, which is a note. The regulator's `fsw=` is marked.

  Port 1 is the output of the nearest regulator or, chosen, the supply pins of another IC; port 2 the supply pins of the
  IC; each against ground at its own place. The network is the one of the PDN per IC with everything connected, the
  regulators with their output impedance too. The isolation does not depend on what makes the noise voltage, nor on the
  impedance of the side it stands on: it is the divider of the series part and everything on the far side. The transfer
  impedance Z21 = Z12 (noise voltage per ampere into the other side) is in the JSON output only: it is also low for a rail
  that is merely stiff, with no filter at all. The values are given with the beads at their DC current, over the
  derating's band, and without current.
  **How far to believe it:** up to 100 MHz at most, and only up to an upper bound. The model has ground as an ideal
  reference and no coupling past the series part (between the planes, the capacitors' loops, through shared ground
  copper); a real board has all of it. Z21 below √((10 µΩ)² + (ω·2.7 pH)²) – 20 µΩ at 1 MHz, 1.7 mΩ at 100 MHz, dipole
  estimates for two 1 mm loops 3 mm apart, `data/components.json` `transfer_floor` – is taken as that floor, and the
  isolation is marked "≤" (a tinted range in the plot): expect at most this much there. On the example boards that begins at about 1 to 3 MHz: above that the layout decides, not the
  bead. The bead's Cp (0.5 pF without data) and Rp matter from some 30 MHz on. Checked against an independent nodal
  analysis and ngspice ([validation](../validation/README.md)), not against a measurement.

## Temperature (estimate)
Steady state of the board in air. One sheet per copper layer on a grid over the board outline (copper fill of
every net, laminate in plane 0.8 and through the thickness 0.3 W/m·K, open via barrels), natural or forced
convection (flat-plate correlations) and radiation from both sides. The outline comes from the Edge.Cuts drawings;
a panel or several boards drawn side by side are computed as one board area, with a warning
([What kisi reads](reference.md#what-kisi-reads-from-the-kicad-project)). The heat comes from the copper loss of every cell
and the parts. A part is a junction node with θJB to the board under its pads and θJC to its top (JEDEC two-resistor
model), with values from `PI_THERMAL` or package defaults by family and size (`data/components.json`,
estimates). With only ψJB: Tj = T_board + ψJB·P. With only θJA – a value of the JEDEC test board, no path to this
one ([TI SPRA953](https://www.ti.com/lit/an/spra953d/spra953d.pdf)) – Tj is the higher of T_amb + θJA·P and T_board + θJB·P with the
package's default θJB, an estimate: never below the board under the part. The case top from ψJT or that model. Per via the heat through its barrel; per hot part the split of
its heat into vias, laminate and the pad layer. The IR drop at temperature solves the rails again with
ρ(T) = ρ₂₀(1 + 0.393 %/K·(T − 20 °C)).

Not included: heat sinks, conduction into mounting holes, connectors or card guides, the enclosure (a device in a
closed case runs hotter inside: emulate it with the case temperature as `--ambient` and the inner coupling as
`--h`), the split of a regulator's loss between IC and inductor, transients. Junction temperatures with package
defaults can be off by tens of percent of the rise. Concept, physics and validation:
[research/thermal.md](research/thermal.md).

## Channel export
`kisi export` and "Export…" in the viewer's lane detail and bus card write a lane's board channel – as the check
models it – for circuit and RF simulators:
- **SPICE subcircuit:** line sections fitted as Foster/Debye networks to R(f), L(f), G(f), C(f) – positive
  elements only, so passive and causal – and written as the compact model (default, below) or as RLGC ladders
  (`--model ladder`, 20 sections per wavelength at the top frequency, the fitted networks in every section); vias as
  kisi's via ladder; parts with their estimated parasitics (e.g. an AC-coupling capacitor as R–L–C with its pads);
  open stubs; a pair with both lines and its coupled sections as even/odd chains between ideal mode converters.
- **Compact model** (the default; "Lines in the SPICE netlist" in the viewer's export settings): the same
  fitted networks, but each line section as a few lossless-line cells – a lossless LC ladder (40 sections per
  wavelength, 2 elements each) carries the delay, the rest of the fitted networks is lumped once per cell (at least
  3 cells per delay × top frequency, more for microstrip, whose dispersion is lumped); consecutive sections with
  nearly the same model are merged. Passive and causal by construction, like the ladder, with 2–5 × fewer
  elements and PRBS benches 7–17 × faster in ngspice (23 × at 5 × Nyquist) and about 15 × in LTspice; it follows kisi's S-parameters as closely as the ladder up to the
  top frequency and is not meant for use above it (the cells' lumped losses reflect coherently from about 1.5 × the
  top frequency). The simulators' own line elements (`T`, LTRA) and vector-fitted line models were studied and not
  used: [research/vector-fitting.md](research/vector-fitting.md).
- **Test benches** for ngspice, Xyce and LTspice (PRBS7 between the profile's linear transmitter and receiver, ± half the
  profile's peak-to-peak swing at the receiver, the
  LTspice one with `.meas` results) and S-parameter decks; the netlist is shared, only the decks differ (the
  simulators call analyses differently; LTspice adds a series resistance (1 mΩ) and an implicit parallel damping
  to inductors by default, so the LTspice library sets `Rser=0 Rpar=1e30` on every inductor to match ngspice and
  Xyce).
- **Touchstone** per lane (`.s2p`, `.s4p`) and a bus as one N-port with its port map.
- **PyBERT** (`--format pybert`, "PyBERT" in the viewer's export settings): a Touchstone file and a configuration for the
  link simulator PyBERT 11.2.0 and, for PCIe and USB 3.2, start values for the equaliser from public sources. PyBERT
  simulates; kisi writes the files. The pins' capacitances are in the Touchstone file, in cascade with the channel, because
  PyBERT treats a file as a matched line and would leave out the reflections between them: so its loss at Nyquist is the
  network's within 0.02 dB and its eye within 0.02 of the swing. The board channel alone comes with it, for IBIS(-AMI) models in
  PyBERT. Its edges are vertical, it samples in the middle of the bit, and it has the noise and jitter you enter (kisi writes none).
  Report: [research/pybert-export.md](research/pybert-export.md).
- **Frequency range:** the top frequency (default 25 GHz; `--fmax`, or from the profile: 5 × Nyquist, or 0.5 / t_r of
  its edge where that is higher) sets the cells and ladders and ends the Touchstone grid. A lower top frequency shortens the ladder's
  transients only so far: an 85 mm LVDS pair has 38 k elements at 25 GHz and 23 k at 2.5 GHz, because every
  section, via and part keeps its share. The compact model shrinks with the top frequency: 8.3 k and 3.9 k elements
  for that pair. For long transients `--fmax profile` is the fast choice.
- **KiCad project** (KiCad 7 format, opens in KiCad 7 and later; checked with KiCad 9's ERC): one symbol per
  element, parts with their value as a parameter (change `220n` in KiCad and the parasitics stay), or the lane as one
  symbol.

The terminations next to the receiver act as the receiver's termination and are not in the subcircuit. Not
included: the channel behind a connector, crosstalk between lanes, IBIS ends. kisi's own model is passive and
causal (checked over every lane of the example boards up to 25 GHz), so the fitted circuit can follow it across the
band. Report:
[docs/research/channel-export.md](research/channel-export.md).

## Accuracy levels
Every impedance and via result says which level it used and how far it typically is from kisi's validation
(`data/accuracy.json`, with the sources; design: [research/accuracy-levels.md](research/accuracy-levels.md)):

| Level | Typical deviation |
|---|---|
| 2D field solver | impedance 1 % |
| formula: single microstrip / with coplanar copper / pair / stripline / over a cut-out | 2 / 2 / 8 / 11 / 25 % |
| no plane (coplanar estimate) | 15 % |
| via ladder: single vias / pairs (TDR, median and 90th percentile) | 2.4 and 5.1 % / 4.0 and 5.7 % |
| coaxial via fallback | 8.0 and 25.5 % |

A net or lane takes the length-weighted mean of its cross-sections; the level is “field solver”, “formula” or
“mixed”. The CLI writes it as `accuracy` in every `check` row and in `net`, the viewer as a muted “±x %” next
to the impedance. Verdicts are judged on the values; the uncertainty is shown beside them. Loss, return loss
and the eye do not carry a number yet.

## What is an estimate
kisi marks these as estimates in the viewer and in the CLI output:
- laminate εr/tanδ and thicknesses that are KiCad defaults (`assumed` in `kisi overview`), until
  `<board>.kisi.json` gives them;
- target impedances from interface keywords in class names ("interface assumption");
- copper roughness presets; package parasitics of series parts and terminations; the pad capacitance per
  package where a pad has no cross-section of its own; the coplanar impedance of copper without a reference
  plane;
- the transmit direction of a lane;
- regulator efficiency 85 % where none is given; the heat of a load (all drawn power stays in the part);
- capacitor ESR/ESL and DC-bias derating by package, with an assumed rated voltage where neither `PI_CAP`, a
  rating field of the part, the Value text nor the Description gives one; ferrite and inductor values without `PI_SERIES`;
- thermal resistances by package family and size, Tj max 125 °C, where `PI_THERMAL` gives none;
- the current capacity of a via (IPC-2152 chart at a 10 K rise, 25 µm plating): the Losses view's via markers,
  `kisi power`;
- values in `<board>.kisi.json` whose source kind is `estimate` or `assumption`.

## Validation
Each model is checked against an independent reference; the details, tables and every case are in the linked
documents ([validation/README.md](../validation/README.md) gives the overview) and on the two reference pages attached to the releases (`kisi-references-2d.html`,
`kisi-references-3d.html`).

| What | Reference | Result | Details |
|---|---|---|---|
| Impedance (formulas, field solver) | CST Studio Suite, 2D port modes, open boundary; 620 cross-sections of every line type, the example boards and the test-board coupons | field solver within 1 % (median 0.2 %); formulas see [Impedance](#impedance) | [validation/cross-sections.md](../validation/cross-sections.md) |
| Line loss | full-wave FEM with eddy-current conductor loss (js_2d_fields), checked by an independent finite-difference solution | kisi's line model R about 2 % low | [validation/cross-sections.md](../validation/cross-sections.md) |
| Vias and planes (fast models) | 3D FDTD (`crates/kisi-fdtd`) on 106 cases, itself checked against openEMS and CST | single vias TDR 2.4 / 5.1 %, pairs Zdiff 4.0 / 5.7 % (median / p90), delay 0.2 ps (median) | [validation/vias.md](../validation/vias.md) |
| Field solver chain | HFSS/Ansys cases of Forstén's test suite | impedance within 1.7 %, RLGC within 2 % | `tools/validate_field.sh` |
| Passivity and causality | unit tests and every lane of the example boards | passive to 25 GHz, causal | `crates/kisi-core/tests/causality.rs` |
| DC IR drop | analytic cases (vias in a plane, tracks at any angle, necks, cut cells); kisi's own raster refined uniformly (cell/4 … cell/8, barrels as discs, line tracks) on 18 rails of 7 boards | analytic within 1.5 %; largest drop median 0.9 %, max 12 % (before the corrections 6.9 / 28 % on 21 rails) | [research/pi-quadtree.md](research/pi-quadtree.md) |
| Temperature | analytic cases; JEDEC JESD51-7 θJA | analytic within 0.2 %; θJA +4 … −20 % | – |
| Channel export | ngspice on the exported circuits | S-parameters within 0.03–0.34 dB up to 1.5 × Nyquist | [research/channel-export.md](research/channel-export.md) |
| PyBERT export | PyBERT 11.2.0 on the exported files, against the network solution | loss at Nyquist within 0.02 dB, pulse-response cursors within 1.4 %, eye height within 0.02 of the swing | [research/pybert-export.md](research/pybert-export.md) |

Two things the cross-checks taught: the result of a reference solver depends a lot on its setup (mesh at the metal
edges, boundaries, loss model), and a reference can be wrong too – kisi-fdtd's inner-layer via exits needed a finer
mesh, and CST's 2D lossy-metal loss is a surface-impedance approximation (4–23 % low), so the line loss is judged
against the full-wave result.

**Still open:** measurements. A test board with 2.92 mm connectors is planned (branch `feat/test-board`); until
then, treat the numbers as validated against solvers, not against hardware.

## Limits
- The channel check is a first look: linear transmitter and receiver from the interface profile, no jitter or
  noise, no simulation of several aggressors at once (except the lanes of one N-port file behind a connector). IBIS,
  IBIS-AMI and equalisers are out of kisi's scope ([Scope](#scope-what-kisi-computes-and-what-it-leaves-to-other-tools));
  a sign-off simulation uses the exported channel in a tool made for that ([Channel export](#channel-export)).
- 2D cross-sections and reduced via and plane models instead of a full-board 3D solution; board edges, via-to-via
  coupling and resonances of the whole board are not included.
- Data the board file does not hold (laminate εr/tanδ, load currents, capacitor data) defaults to estimates;
  `kisi gaps` lists what is missing and `<board>.kisi.json` fills it in with sources
  ([Preparing a board](preparing-a-board.md)).
- One supply case per run: a board that runs from USB or a battery is computed for the source in use
  ([`supply`](reference.md#supply)); switch-over, charging and sources that share by control are not modelled.
