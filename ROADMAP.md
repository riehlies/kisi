# kisi – roadmap

Planned and possible work after 0.3.6. What is done is not listed: the releases' notes say what came when, `docs/` what
kisi does today. Within a block the items are roughly in order of priority; "Decide first" marks items that need a
decision before work starts. One rule holds for all of them: `main` always has a clean, mostly self-explanatory build –
new features come with a small, clear UI and without option combinatorics.

## 1. Usability: viewer, CLI, documentation
Goal: humans in the viewer and agents with the CLI both use kisi easily. Boards that are prepared display well; the
effort is in preparing a new design – missing data, definitions and models.
- **Power tree per supply case.** Boards that run from USB or a battery have one tree per case: on the XIAO, VSYS is VBUS
  on USB and VBAT on battery, and while charging the charge current is a load. The source of a rail can be switched
  (`--supply`, the "Supply" card); loads and regulators that exist only in one case cannot be given yet.
- **Report export** from the viewer and the CLIs: a findings list with the place of each finding and jumps to it, the
  printable report (HTML/PDF), tables as CSV, the report as Markdown (KiCad forum request, 2026-11-12). A first version
  is in branch `feat/export-findings-v2`; the design is still open.
- **Prepare PCB, what is left:** profile parameters edited in the Channel view (limits, data rate) are stored per browser –
  kisi.json has no key for them; pads chosen for a source or load are lost when rail setups move into fields; a
  `PI_REG`/`PI_LOAD` of the KiCad file cannot be removed by kisi.json.
- **Assembly variants:** variant-dependent `fields` in kisi.json; a via whose barrel continues into a stub beyond the
  path's layers is counted twice (~0.3 mm on ThunderScope); side stubs in `kisi net` do not add the via they leave
  through; the transmit direction of lanes from an IC to a connector is a guess.
- **Skills on real boards.** Run kisi-prepare and kisi-si-pi-review on more real projects and sharpen the research
  guidance (datasheet sections, typical vs. maximum, efficiency read from curves).
- **KiCad plugin:** a test in KiCad 10 on Linux and macOS (checklist in `docs/research/kicad-plugin.md`), then status
  `stable`; KiCad 9 (untested); the "unsaved changes" notice once KiCad's API reports them.
- **Faster field solver in the CLI:** better scheduling across threads, larger time budgets as presets.
- **Decide first: native binaries** of `kisi` for Windows, macOS and Linux on the release. They have no field solver, so
  they help mainly `kisi parasitics`.
- **Decide first: live link to KiCad** (cross-probing, reload on save), only if the manual "Reload" is not enough. KiCad 10
  can place DRC markers from outside, and its tuning profiles could be read as targets
  (`docs/research/kicad-simulation.md`).

## 2. Solvers, accuracy, validation
Goal: fast models whose accuracy is known – checked against other solvers and against measured test designs. Accuracy
versus run time is a choice per net: formula → 2D field solver → 3D for selected structures, each with an error from the
validation.
- **Measured test board.** Coupons from the reference cases on a fab's standard stackup with 2.92 mm end-launch connectors,
  simulated in kisi-fdtd and CST, measured on a VNA; plan and design in branch `feat/test-board`.
- **Via models** (`validation/vias.md`):
  - vias whose inner-layer exit has a plane on one side only (X exits, B_ts6_L1L3_stub: TDR minimum 7.5–11 % low); four model
    variants did not fix it, it first needs a 3D study of the field inside the antipad opening;
  - the thick-core through via B_ts6_L1L6 (−50 fF); above 12 GHz neither ladder follows the 3D results;
  - `--via-returns`: the floating-plane loss is 1.6 × the 3D on REFINOUT2, which keeps it from the default;
    `--via-cavity` takes 8 × the default's time, and its first board mode comes out 1.6–2.5 % low.
- **3D check against kisi's ladder:** the matched de-embedding in Rust, so that the field page's 3D run and kisi's via
  model compare at the via centre; the same check in the native CLI for larger cut-outs
  ([`docs/research/board-via-3d.md`](docs/research/board-via-3d.md)).
- **Field views:** a 3D view in WebGL if courses ask for it (`docs/research/fdtd-field-view.md`); the fork taking kisi's
  patches over by hand; thick copper in kisi-fdtd (branch `feature/fdtd-thick-copper`, not decided).
- **Accuracy levels** (`docs/research/accuracy-levels.md`): loss (± dB at Nyquist) and return loss with an uncertainty,
  then the eye.
- **Cross-sections and stackups:**
  - more fabs in `data/stackups.json` (Aisler, PCBWay, Eurocircuits – published values only); IPC-2581 import if asked for;
  - an etch factor per stackup or layer, as an effective width w − t/(2·ef), with values from measured cross-sections;
  - a closed form for pairs with coplanar ground on one side only (Zeven about 10 % off, up to 70 % for very narrow gaps);
  - to decide: separate accuracy entries for symmetric and offset striplines, better pair formulas (IPC-2141 Zdiff p90 12 %
    for microstrip, 33 % for tight stripline pairs), the solder-mask formula (reads 1.2 % high).
- **Lines:** dispersion of a microstrip on a thick dielectric (a lossy Lorentz term, see "Small fixes"); the finger pair
  without any plane reads about 15 % low, the finger's tip beyond the contact is no stub yet.
- **Own 2D FEM + MQS solver in Rust:** static P2 FEM for C and L and an MQS solution for the conductor loss; in the
  cross-section study pairs 0.4 → 0.04 %, and a loss reference of its own.
- **Crosstalk:** broadside coupling between layers (detected and listed so far), crossings of plane splits and edges
  (return path), via-to-via coupling through the cavity.
- **PDN:** all rails of an IC at once, regulator models beyond R + L (control loop), the plane cavity, line tracks and
  cut-cell weights in the AC grid as in the DC one (`docs/research/pi-quadtree.md`), a comparison with a measurement or
  a reference tool.
- **Power** (`docs/research/component-models.md`): regulator losses split between IC and inductor (also a second heat source),
  output ripple, inverting and buck-boost converters' inductors; Z(f, I) of more real beads (the curve rests on two
  parts); efficiency curves of the example boards' converters; a measurement of a filter.
- **Temperature, follow-ups** (the steady state is in `kisi thermal` and the viewer, `docs/research/thermal.md`):
  - **Heat sinks**: a heat sink on a part (`theta_sa`, area, or a sink touching several parts), thermal pads to a
    chassis, conduction into mounting holes, card guides and connectors (often a large share on PCIe/M.2 cards).
  - **More convection settings**: a closed enclosure (case surface and material, the coupling of the board to it
    through air gaps and radiation – the LibreVNA's case runs near the touch limit, section 7.4), a vertical board in a
    rack, a fan with a given air speed per side, the ambient inside a device.
  - **Transient simulation**: thermal capacitance on the same matrix (implicit time steps), power profiles and duty
    cycles, the time to reach a temperature.
  - **Export to a 3D thermal solver** (the board's layers, copper fill, vias and the parts' power as a model for an
    open CFD/FEM tool) to design the heat sink there.
  - Smaller: local grid refinement under small hot parts; filled vias and laminate conductivity by material name;
    iterating the electro-thermal step to a fixed point and temperature-dependent IC power (leakage); a comparison
    with IPC-2152 trace heating and a measurement (IR camera) on the test board.
- **Parasitics of a board window** (`kisi parasitics`, `validation/parasitics.md`): `eqs` out of its experimental state (a
  reference with laminate loss, larger grids); the DC resistance of a return through drilled pads (+19 % on the buck coupon);
  terminals at a via or a track end; R(f) on board windows against FastHenry with graded filaments.
- **Whole-board validation** against a commercial tool (e.g. HyperLynx) on the example boards.

## 3. Channel and lane simulation
Goal: fast linear channel models of the whole board, for quick checks with the profiles' linear ends and as good channel
models for sign-off in other tools. Decided 2026-10-25: **IBIS, IBIS-AMI, equalisers (CTLE/FFE/DFE) and transient interface
simulations are out of kisi's scope** ([why](docs/models.md#scope-what-kisi-computes-and-what-it-leaves-to-other-tools)); they
happen in PyBERT, ngspice, Xyce, LTspice or KiCad's simulator with kisi's exported channel.
- **Channel export** (`docs/research/channel-export.md`): crosstalk between the lanes of a bus in the N-port, the channel behind
  a connector as a subcircuit (vector fitting of tabulated data, `docs/research/vector-fitting.md`), reduced via
  ladders (a third of a compact lane's elements), runs in Xyce and Qucs-S.
- **PyBERT export** (`docs/research/pybert-export.md`): a CTLE for PCIe 4 (sources disagree on its lower pole), PCIe 5 and
  USB 3.2 Gen 2.
- **Channel network:** aggressors behind a connector with their own board traces, synchronous aggressors with a known
  phase, crosstalk on the board in the same eye; multi-drop trees through series parts (DDR fly-by with VTT), pairs on
  multi-drop lines; a pair's fork branches and terminations as coupled 4-ports; limits for mode conversion per profile
  (need sources).

## Across the blocks
- **Corpus run** (`validation/corpus/README.md`): a `kisi.json` for the about 16 SI- and PI-rich weekly boards, so that the run
  also guards impedance, channel and power results; replace repositories that disappear; a KiCad 10 test board.
- **Solver updates** with `tools/upstream_update.sh` when js_2d_fields changes (the weekly CI run reports a newer revision).
- **Data:** `data/interfaces.json` (standards) and `data/components.json` (package parasitics) current, with sources.
- **Issues and branches:** answer reported issues; one branch per topic, merged as a whole, few open at a time.

### Small fixes (independent, can be done in parallel)
- **Microstrip dispersion follows the grid's top frequency** (`LineModel::eps_model`, `rf/line.rs`; found 2026-12-24). The
  Lorentz term has its resonance at f_r = max(fp/√G, 2 × f max), its strength is matched to Getsinger at f max and limited
  to ε∞ ≥ 1. Thin microstrip (h 0.1 mm: fp/√G 175 GHz) does not care; the short pieces over a cut-out with a plane 1.42 mm away
  do (f_r 50 / 80 / 120 GHz at f max 25 / 40 / 60). Setting only those back to f max 25 removes 96 % of the difference.
  ThunderScope, f max 40 and 60 against 25: PCIe_PER0_P Sdd21 0.017 / 0.023 dB to 12 GHz (1.5 × Nyquist) and 0.20 / 0.26 dB to 25 GHz, Sdd11 0.012 / 0.016
  and 0.15 / 0.20, eye 0.7195 / 0.7206 / 0.7217; PCIe_PER1_P 0.020 / 0.026 dB and 0.20 / 0.26 dB, Sdd11 0.011 / 0.015 and 0.16 / 0.22, eye 0.706 / 0.698 / 0.698
  (0.707 at all three with the band cut at 25 GHz); REFINOUT2 (70 mm, thin) 0.000 dB and 0.05 / 0.13 dB, S11 0.000 and 0.005 / 0.014, eye 0.660 at all three. Every verdict stays yellow. For the thick piece
  (Z0 97 Ω, ε_eff 2.37) Kirschning-Jansen gives a rise of 0.146 at 15 GHz and 0.295 at 25 GHz; kisi 0.136 / 0.457 with f max 25,
  0.050 / 0.149 with 40, 0.022 / 0.062 with 60 (Getsinger 0.377 / 0.677): f max 25 is closest up to 20 GHz, above 25 GHz the model
  has too little dispersion. Proposal: a resonance that does not depend on the grid, f_r = max(fp/√G, 50 GHz) with a little
  damping (a grid beyond 50 GHz then contains it), matched to Kirschning-Jansen below 25 GHz; it changes little at the default f max.
  Needs golden, the via references and the cross-section comparison
