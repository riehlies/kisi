# kisi – roadmap

Planned and possible work after 0.3.5, in three development blocks plus work across them. Within a block the items
are roughly in order of priority; each says why it matters, "Decide first" marks items that need a decision before
work starts. One rule holds for all of them: `main` always has a clean, mostly self-explanatory build – new features
come with a small, clear UI and without option combinatorics.

In 0.3.5: the power tree with pass elements that drop I·R, component data (ratings, dropout, efficiency curves,
output impedance, inductor peak current), rails with several sources and a switch between them, the PI part after two
independent reviews, and `kisi parasitics` on the command line.

In 0.3.4 (details in the items below): the field views of a segment (2D, full-wave) and of a via (3D, kisi-fdtd in
the browser) in the field page `kisi-advanced.html`, with the 3D run's S-parameters and TDR next to kisi's via model;
the via current capacity in `kisi power` and the Losses view; the via models at the refined 3D references and the
reference page de-embedded with the matched 2×-thru; the validation documentation rewritten (`validation/README.md`);
js_2d_fields at upstream b5ea9eb.

Block 1 comes first: better solvers and channel models help little while the inputs (stackup, targets, loads,
models) are missing or wrong, and the setup effort is the main risk of block 3. Block 2 runs alongside, because
validation depends on measurements that take time.

## 1. Usability: GUI, CLI, documentation
Goal: humans in the viewer and agents with the CLI can both use kisi easily. Well-prepared boards already display
well; the challenge is preparing a new design for a meaningful analysis – missing data, definitions and models.
- **Documentation structure** (first step, decided 2026-10-24) – **done:** a short README and the user
  documentation in `docs/` (getting started, preparing a board with the XIAO nRF54LM20A as the worked example, field
  and `kisi.json` reference, models and limits, CLI reference, agents), linked from the README and the landing page;
  `tools/docs_pdf.py` renders it into `kisi-docs.pdf`, which CI builds (and uses as a link check) and the release
  attaches; `crates/kisi-core/tests/docs.rs` keeps `docs/cli.md` (the `kisi help` text, every command and option)
  and the gap ids in step with the code. The repository was checked for stale statements and plans. Next: each
  feature updates its page in the same change (rule in `AGENTS.md`); the maintainer's coordinating session keeps
  the overview of the docs when branches are merged.
- **Board preparation in the viewer** (decided 2026-10-24: shared core plus a "Prepare" step; a mockup first). One
  core for humans and agents: `kisi gaps` already says what is missing, where to find it and where it goes in
  `kisi.json`. The "Prepare" step lists the gaps and lets the simple values be entered directly (laminate εr/tanδ,
  net class targets and profiles, regulators and loads, thermal data), checked by the same code as `config-check`,
  and exports `<board>.kisi.json`. Research-heavy values (datasheets) stay with the agent path (skill
  kisi-prepare). No second logic in the viewer. **Done, released in 0.3.0** (mockup v3 approved, then implemented): the core
  (gap categories from `affects`, "nothing to check" per category, readiness, `kisi gaps --for`, `gaps.dismissed`
  for name-based gaps, `config::subset`, check messages with categories), the WASM exports, and the viewer's
  "Prepare PCB" page (tabs, forms for laminate, net classes, variant, regulators, loads, beads and thermal data,
  dismissals, one draft, live check, save everything or one category next to the board, the agent prompt per tab,
  readiness dots), then made fully functional: every entry of a loaded kisi.json in editable forms (keys without a
  form kept, load and save unchanged gives the same file), the draft per board kept in the browser with Discard,
  forms for capacitor data (by part number, with the parts' own rating fields as a suggestion), connector ends
  (Touchstone file and ports) and variant definitions, the views' stackup, target, profile, connector-end and
  power edits moved into the draft (power through the core's tree/setup → fields conversion), categories per
  gap item from the core, stale dismissals with remove; `check_viewer.py` runs the acceptance on the bare
  ThunderScope (its kisi.json entered through the forms, saved, reloaded). After the maintainer's review the page
  became a checklist (a marker per step, one line of what it needs, Apply through the core with a check mark or
  what is still missing, the next step opens, progress and "Ready for …" per tab, saving as the last step; the
  marker counts a step's open items), the readiness dots on the view buttons are gone, kisi.json can give nets a
  class of their own (`net_classes.<name>.nets`), and the example boards carry a complete kisi.json.
  Still open, with the reason: profile parameters edited in the Channel view (limits, data rate) are stored per
  browser – kisi.json has no key for them; lane direction swaps and path flips are display choices, not board data;
  pads chosen for a source or load in rail setups are lost when the setups move into fields (fields name parts, not
  pads – the page says so); a `PI_REG`/`PI_LOAD` from the KiCad file cannot be removed by kisi.json (the page names
  it); the forms do not parse field values themselves (the core's check reports what it cannot read); no
  step-by-step undo (per gap for dismissals, "Discard draft" for all); values from datasheets or curves stay on the
  agent path, by design.
- **Capacitor ratings from part fields** – **done:** the rated voltage and dielectric come from PI_CAP, then the
  parts' rating fields (`Voltage Rating`, `Dielectric`, `Temperature Coefficient`, … – the names, surveyed on the
  example boards, the XIAO and the JLC/LCSC library, in `data/components.json`), then the Value text, then the
  description; the PDN names the source of each value, `kisi gaps` lists only capacitors still without a rating,
  and the viewer's capacitor form suggests what the fields give in part. The XIAO and ThunderScope need no
  `PI_CAP` for it any more (ThunderScope's 256 entries removed from its kisi.json, results unchanged). Released in
  0.3.2.
- **Power tree per supply case.** Boards that run from USB or a battery (a PMIC power path) have one tree per case:
  on the XIAO, VSYS is VBUS on USB and VBAT on battery, and the debugger is supplied only on USB; while charging, the
  battery charge current is a load on VSYS. Today one tree has to stand for all cases.
- **Assembly variants, follow-ups:** variant-dependent `fields` in kisi.json (e.g. the TS-USB4 power tree from
  the M.2 connector); a via whose barrel continues into a stub beyond the path's layers is counted twice (its own
  stub and the side stub's via, ~0.3 mm on ThunderScope); side stubs in the net channel (`kisi net`) do not add
  the via they leave through yet; the transmit direction of lanes from an IC to a connector is a guess.
- **Skills on real boards.** Run kisi-prepare and kisi-si-pi-review on a few more real projects and sharpen the
  research guidance (datasheet sections, typical vs. maximum, efficiency read from curves).
- **Report export** from the viewer and the CLIs: a findings list with the place of each finding (layer,
  coordinates, part) and jumps to it in the viewer, the printable report (HTML/PDF), the tables as CSV, the results
  as JSON and the report as Markdown too, for automation pipelines that store it with their outputs (KiCad forum
  request, 2026-11-12). In development; the design is still open.
- **Smaller downloads:** separate WASM builds for viewer and CLI (the viewer does not need the CLI commands).
- **Faster field solver in the CLI:** better scheduling across threads, optional larger time budget presets.
- **KiCad plugin** (decided 2026-10-26: IPC API plugin, no local server; revised 2026-11-05 for saving) –
  **released in 0.3.1:** a toolbar button
  in KiCad 10's PCB editor opens the saved board with its `<board>.kisi.json` in a copy of the viewer
  (`analysis/<board>.kisi.html`), the package carries the CLI and the agent guide (`docs/getting-started.md`,
  design note `docs/research/kicad-plugin.md`). Tested in KiCad 10 on Windows; the entry for KiCad's Plugin and
  Content Manager (status `testing`, KiCad 10.0) is under review. In 0.3.2: the Linux and macOS paths reviewed
  (the plugin's folder, browser start, Node.js locations, Downloads folder) and the package's `install_size` as
  KiCad's repository validator counts it. In 0.3.3: "Save kisi.json" on the Prepare PCB page writes
  `<board>.kisi.json` directly next to the board through a temporary loopback host of the plugin (per board,
  token-protected, revision check, backups in `analysis/`; `kisi_server.py`, workflow `local-config.yml` saves from
  Chromium, Firefox and WebKit on Linux, Windows and macOS), the early error replies read the request body first
  and a briefly locked file (Windows) is retried. In 0.3.4: the package carries the field page `kisi-advanced.html`,
  written next to the viewer's copy in `analysis/` and served by the loopback host. Open: a test in KiCad 10 on Linux
  and macOS (checklist in the design note; their code paths are reviewed and unit-tested), then status `stable`; KiCad 9
  (untested); the "unsaved changes" notice once KiCad's API reports them (`GetDocumentModifiedState`, KiCad's
  development branch – the plugin uses it when kicad-python has it).
- **Decide first: live link to KiCad** (cross-probing, reload on save). Needs a local helper process; only worth it if
  the manual “Reload” is not enough. KiCad 10 can place DRC markers from outside, and KiCad 10's tuning profiles
  (target impedance, delay per layer in the `.kicad_pro`) could be read as targets (`docs/research/kicad-simulation.md`).

## 2. Solvers, accuracy, validation
Goal: fast models whose accuracy is known – checked against other solvers and against measured test designs, with a
3D re-check of single parts where it matters. The trade-off accuracy vs. run time becomes a choice per net, not a
principle: accuracy levels formula → 2D field solver → 3D for selected structures, each with an error from the
validation, and every result says which level it used and how uncertain it is.
- **Measured test board.** Coupons from the reference cases on JLCPCB / Aisler standard stackups with screw-on
  end-launch connectors, simulated in kisi-fdtd and CST, measured on Keysight ENA / PNA-X / PNA; plan
  (`validation/test_board.md`) and coupons v2 in branch `feat/test-board` (waiting for the RF group's advice on the
  measurement).
- **Vias and planes in 3D** (merged into `main` at 98af58d with Blocks 1–6): Block 2 `feat/via-3d-board` (board via →
  kisi-fdtd exporter, matched de-embedding), Block 3 `feat/board-resonances` (finite plane cavities
  and via-to-via coupling, option `--via-cavity`), Block 4 `feat/return-groups` (return vias
  per plane pair and decoupling capacitors as returns, option `--via-returns`); the current state of all of them in
  `validation/vias.md`, the study reports in the git history (`git show 3e4d835:validation/fdtd/BOARD_VIAS.md`,
  `BOARD_RESONANCES.md`, `BOARD_RETURNS.md`). Block 5 on the
  same branch: done – a warning in the default path for channel vias across a GND/supply pair no via bridges
  (`check`, `net`, the viewer's details; none on the example boards); the pours on the via's signal layers as
  coplanar returns in the ladder (the default; M.2 pair phase 24° → 2°); two corrections of the comparisons (board
  vias at the via centre, the TDR of the validation scripts – the long-stub TDR maxima were this);
  `--via-cavity` / `--via-returns` reassessed and kept off. Block 6: done – the REFINOUT2 excess loss above 12 GHz was an open return cage: plated pads of
  plane nets (connector pins) are return posts now, the nearest 12 (12–20 GHz 0.41 → 0.02 dB against 3D, loss at
  20 GHz 16 → 7 %, 3D 9 %); the cavity option shares its factorisations per region
  (ThunderScope 105 → 57 s on one thread, results reproducible). Next:
  - the return groups' floating-plane loss is 1.6× the 3D on REFINOUT2 (0.29 dB off at 12–20 GHz) – what keeps
    them from the default; the cavity option is still 8× the default (per-via fill masks);
  - deferred, documented as a known limit (`docs/models.md`, Vias): the X exits without a plane on one side and
    B_ts6_L1L3_stub (TDR minimum 7.5–11 % low in kisi-fdtd and openEMS with the matched de-embedding; the ladder
    9–37 fF too capacitive and 50–88 pH short on every L1→L3 via; four model variants
    were tried and not kept, `git show 3e4d835:validation/fdtd/TESTS.md` section 19; what it needs first is a 3D study of the field inside the antipad opening);
  - the thick-core through via B_ts6_L1L6 (−50 fF); the s8 stripline fixture leaves ±4 % in the inner exits' TDR
    (|S11| ≠ |S22| by 0.045);
  - above 12 GHz neither ladder follows the 3D results, and the first board mode comes out 1.6–2.5 % low;
  - **a 3D check in the viewer** (export a selected via or structure, run kisi-fdtd in a worker, compare with the
    ladder at the via centre; design note [`docs/research/board-via-3d.md`](docs/research/board-via-3d.md)) – first
    step released in 0.3.4: the via cut out by the exporter in WebAssembly (pad ports, 650+ of 669 signal vias on
    the example boards), run in the field page's workers, its S-parameters and TDR next to kisi's via model, both
    with the cut-out's feeds and lumped ports; next: the matched de-embedding in Rust, so that the two compare at
    the via centre;
  - the ladder in WebAssembly is about 2 × slower than native.
- **3D references cross-checked** (done, released in 0.3.2): every one of the 106 reference cases also in openEMS
  and in CST Studio Suite (`validation/vias.md`); the cross-check found the
  inner-layer exits and the board vias with an inner exit not mesh-converged, and they were recomputed on a refined
  mesh (kisi-fdtd − CST within ±0.07 ps on 16 of 17 cases, before +1.0 … +2.3 ps). The stripline feed trim followed
  (`feat/via-model-b`): the stripline feed is kept up to 2/3 of the pad radius from the via
  centre, the stripline exits' delay error +1.26 → +0.02 ps, `data/accuracy.json` at the refined references (2.46 /
  5.53 %, pairs 10.95 / 13.71 %), the stored ladders regenerated. Then (`feat/via-model-c`) the
  via references scored with the matched de-embedding: the pairs' "7–10 % high" was their first-order de-embedding
  (now 1.5 / 3.3 % median / p90 against kisi-fdtd, `data/accuracy.json` pairs 4.0 / 5.7 %), the s8 L1→L3 exits are
  within −4 … +0.5 %. The validation was then cleaned up to its current state (`validation/README.md`; the test log
  and the Python prototype of the ladder in the git history). The stripline feed trim, the matched de-embedding and
  the cleaned-up validation were released in 0.3.4.
- **Causal and passive models** (`feat/accuracy`, done): the via pairs' modes and the plane-pair matrix passive by
  construction, Djordjevic-Sarkar everywhere, the causal Huray roughness with its inductance, microstrip
  dispersion below a resonance; every example lane passive and causal in a test
  (`crates/kisi-core/tests/causality.rs`). Next: a microstrip on a thick dielectric (Getsinger corner inside the band) loses its mid-band
  dispersion – a lossy Lorentz term (surface-wave leakage) would follow it.
- **Pads and gold fingers without a reference plane** (`feat/accuracy`, done): pads and fingers from their own
  cross-section, a part's pads as shunts from it, copper without a plane on its coplanar return; five 3D
  cases (group P, `validation/vias.md`). Next: the finger pair without any plane reads ~15 % low (the coplanar estimate);
  the finger's tip beyond the contact as a stub; a 3D case with the 0402 body (the ESL estimate).
- **Accuracy levels** (`feat/accuracy`, first version): the impedance (formula / field solver, with the
  validated uncertainty) and the via models carry their level in `check`, `net` and the viewer
  (`data/accuracy.json`, design note `docs/research/accuracy-levels.md`). Next: loss (± dB at Nyquist from
  lines and vias) and return loss (a range from the impedance uncertainty), then the eye; the 3D level per
  selected structure with the viewer's 3D check.
- **Cross-section formulas and etch** (done, released in 0.3.2): the 2D validation (`validation/cst_xs`, 620 cases
  against CST, the full-wave backend of js_2d_fields, kisi's field solver and formulas; page
  `kisi-references-2d.html`) set the field solver's uncertainty to 1 % and brought formulas for coplanar lines
  (grounded CPW, stripline with coplanar ground, the coupled grounded CPW; single lines with coplanar copper
  4.9 → 1.1 % median). Next:
  - **the fab's stackup** (done, released in 0.3.3, first version; user feedback: the biggest impedance error in
    production is usually the fab's prepreg choice, not the formula): `data/stackups.json` with JLCPCB's impedance
    templates (4, 6, 8 layers) and their sources, `kisi stackups`, `--stackup-preset`, the viewer's Stackup view (a view button of its own with the
    option on: the board's stackup next to templates or edited copies; "Use in all views" makes one the stackup of
    every view – impedance, channel, power, exports – as `--stackup-preset` does on the command line, checked by
    `tools/compare_viewer_cli.py`, the views' results kept per stackup so that switching back is instant; "use for
    the board" writes a template into the Prepare PCB draft, copper and mask
    thickness in kisi.json too), the stackup in every export's header. Settled: JLC's core εr 4.6 stays, with
    `epsilon_r_alt` from the NP-155F datasheet kept beside it. Next: more fabs (Aisler,
    PCBWay, Eurocircuits – each with published values only), IPC-2581 import if asked for, the measured
    cross-sections of the test board (JLC) against the templates;
  - **sensitivity of the impedance** (done, released in 0.3.3): per net class and layer the band for
    dielectric thickness, εr, copper and a symmetric width tolerance (one-at-a-time central differences at the
    nominal value's solver level, worst case and RSS) against the window, `overview --tolerance`, the viewer
    panel; one option "Fab stackups & tolerances", off by default (viewer switch, kisi.json `tolerances`,
    `--tolerance`/`--tol`): on, the band in every view and output (net, lane, tooltip, the map's Tolerance mode,
    `net`, `check`, `overview`, exports), the export with the stackup chosen in the Compare view and, on request
    (`--corners`, the viewer's export settings), the low- and high-impedance tolerance corners. Settled: the band
    is information only (no verdict uses it), and the default width tolerance is ±0.02 mm (JLC's example);
  - **etch factor** (still open; the tolerance band uses a symmetric width tolerance) per stackup or layer in
    `kisi.json`, applied as an effective width w − t/(2·ef) (the FDM
    backend takes no trapezoids; CST: within ±2.2 % for microstrips and pairs, −2 … −4 % for striplines, against
    −2 … −11 % today), with values from the test board's measured cross-sections (JLC) once they exist;
  - a closed form for pairs with coplanar ground on one side only (today the mean of two symmetric pairs: Zeven
    about 10 % off, up to +70 % for very narrow gaps under mask; `validation/cst_xs/fit_coplanar.py`);
  - proposals from the same comparison, not yet decided: the accuracy entries for striplines split into
    symmetric (0.2 %, p90 0.4 %) and offset (2 %, p90 9 %), the cut-out entry (`formula_rough_pct` 25 % against a
    measured median 18 %, p90 60 %), the pair formulas (IPC-2141 Zdiff p90 12 % for microstrip, 33 % for tight
    stripline pairs); the microstrip solder-mask formula reads 1.2 % high.
- **Advanced: 3D check with kisi-fdtd.** On demand, a 3D FDTD run of a selected via or transition with the
  user's geometry and stackup – the case cut out of the board as for the board-via references – compared with
  kisi's fast model (S-parameters, TDR). First in the native CLI (all cores), then in the viewer as an optional
  Web Worker per port (`kisi_fdtd.wasm` ≈ 370 KB, 130 KB gzipped, already has `fd_run`); a cell limit with a
  run-time estimate up front and progress; small via cut-outs (< ~1 M cells) in the browser, board-sized ones in
  the CLI (the viewer's 3D check under "Vias and planes in 3D" above is its first step). js_2d_fields' full-wave
  backend stays out of kisi's own impedance path (gmsh + OCCT in WebAssembly ≈ 12.5 MB, little gain over the FDM
  path): a validation tool, and the solver of the field page kisi-advanced.html.
- **Field views of a selected segment or via.** Click a line segment or a via on the board and look at its fields
  in detail – why a segment comes out at its impedance, where its current and losses sit, what a via's antipad and
  return path do. Wanted for teaching (Advanced PCB Design) and for design reviews.
  **Done, released in 0.3.4** (option "Advanced solvers: field views", on by default; `docs/reference.md` "Field
  views"; design notes `docs/research/advanced-solvers.md`, `docs/research/fdtd-field-view.md`), one file
  `kisi-advanced.html` with two views one click apart, on the release, GitHub Pages and in the KiCad plugin:
  - **2D, a line segment:** the segment's cross-section in the field views of the fork
    [riehlies/js_2d_fields](https://github.com/riehlies/js_2d_fields) – potential, |E|, |H| with field lines, current
    density J, power flow S with the 50 / 90 / 99 % lines and the ∫S dA check, losses split into signal conductor,
    ground and dielectric (full-wave) – with kisi's adaptive mesh, so the quasi-static solve gives kisi's impedance;
    kisi's changes to the fork as patches (`web/advanced/fork-patches/`).
  - **3D, a via:** the via cut out of the board by kisi's exporter (`kisi_core::viacase`, as for the board-via
    references) and run by kisi-fdtd in Web Workers with volume field output at chosen frequencies: |E|, |H|, the
    Poynting vector and the loss density (conductor loss as an estimate) on a cut plane moved through x, y, z, the
    phase animated, the power balance, the ports' waves and mixed-mode S, the run's S-parameters and TDR next to
    kisi's via model; "Fields…" loads the case, Run starts it; the parametric single via and pair as built-in
    examples.
  - Open: the fork taking the patches over by hand; a 3D view in WebGL (conductors, the cut plane in 3D, streamlines
    of S; three.js ≈ 141 KB gzip, `docs/research/fdtd-field-view.md` option b-lean) if courses ask for it; the 3D check
    against kisi's ladder (de-embedded S-parameters and TDR, the matched de-embedding in Rust) – the item above, which
    the exporter in WebAssembly and the solver in workers now serve; how the page is split later (2D and 3D, sizes).
- **Own 2D FEM + MQS solver in Rust** (an alternative to the full-wave backend): static P2 FEM for C and L plus an
  MQS solution for the conductor loss; from validation/cst_xs: pairs 0.4 → 0.04 % (the FDM's bias at narrow gaps),
  and a loss reference of its own (full-wave and the MQS check agree within 1 %, CST's lossy metal 4–23 % low).
- **Parasitic extraction of a board window** (`kisi parasitics`, released in 0.3.5): R, L and C of a small rectangular window –
  the copper around a few parts, a few millimetres to about 20 mm – for circuit simulation, local and quasi-static: not full-board, not full-wave. CLI only (the
  crate `kisi-parasitics` behind the cargo feature `parasitics`; the viewer's engine stays without it). Done: the
  crate and command, open boundary and `--accuracy` presets, the coupons against FastCap 2.0 and FastHenry 3.0.1
  built from source; an adaptive raster that solves real windows; AC resistance from the skin depth with the
  volume kernel; six windows of ThunderScope and LibreVNA against decks from a separate reader of the board, the
  IR-drop solver and the via ladder (C within 8 %, DC R within 10 %, L within 5 % at `standard`), a warning where
  the window cuts a terminal's copper, the corpus smoke run, run time against FastCap and FastHenry at equal accuracy
  (`validation/parasitics.md`); after 0.3.5 the window chosen from the terminals, `--loop` and `--net`. Next:
  - a larger MQS budget: at high frequency the U20 loop's window stops at 2 mm of margin (5 % off at DC) where DC
    settles at 4 mm;
  - `eqs` out of its experimental state: a reference with laminate loss, a board window, a grid beyond 32 000
    unknowns;
  - the DC resistance of a return through drilled pads (+19 % on the buck coupon: where kisi's port current and
    barrel meet a pad whose annulus is far below the finest cell);
  - terminals at a via or a track end (`--port` takes pads only: the RF via's L cannot be asked for);
  - AC resistance on real windows: the graded filaments exceed the MQS budget there and are capped (the U20 window
    resolves it to 0.2 MHz); a check of R(f) on a board window against FastHenry with graded filaments.
- **Crosstalk:** broadside coupling between layers (detected and listed so far), crossings of plane splits and
  edges (return path), via-to-via coupling through the cavity.
- **PDN:** per-IC grid for all rails at once, regulator models beyond R + L (R and L per
  regulator are in: `zout=`, `lout=`; next the control-loop output impedance), the
  cavity model in the PDN, comparison with a measurement or a reference tool.
  Next for its AC grid (`pdn_ic`; via contacts and the 45° track fix are in since 0.3.3): the
  DC drop's line tracks (a track narrower than the cell as a line conductor; needs the track's copper area per cell
  for the plane capacitance and joins at the ends as shorts) and cut-cell weights, then a check of a track-fed rail
  against a refined grid as in `docs/research/pi-quadtree.md`.
- **DC voltage drop** (done, released in 0.3.3): the fixes `docs/research/pi-quadtree.md` recommended, in the
  default solver – cut cells weighted by their copper fraction, tracks narrower than three cells as line
  conductors, via contacts with the Peaceman correction, the 45° track fix (against the experiment's references,
  21 rails on 7 boards: error of the largest drop median 6.9 → 1.0 %, max 28 → 10 %; `kisi-validate pi-dc`); the
  power maps (voltage drop, current density, losses, temperature) interpolated and clipped to the copper, narrow
  tracks as strokes, isolines for the voltage drop and arrows for the current direction (display only).
- **Power:** via current capacity (released in 0.3.4) – in the viewer's Losses view (via markers) and in `kisi power`
  (per rail the vias with the most current against an IPC-2152 estimate, a warning above it);
  component data, steps 1–3 of `docs/research/component-models.md` (released in 0.3.5): one DC resistance per pass part
  (`PI_SERIES`), rating checks, LDO dropout, current limit, efficiency curves; step 4: beads under
  their DC current and the filters' isolation in dB against the IC's own Z(f) (after 0.3.5); still open there: the
  efficiency curves of the example boards' converters, Z(f, I) of real beads (the curve rests on two parts), a
  measurement of a filter;
  next: split of regulator losses between IC and inductor (also a second heat source in the temperature estimate).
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
- **Whole-board validation** against a commercial tool (e.g. HyperLynx) on the example boards.

## 3. Channel and lane simulation
Goal: fast linear channel models of the whole board – lines, vias, parts and lanes as ABCD/S networks in the
frequency domain – for quick checks with the profiles' linear ends, and as good channel models for sign-off in
other tools. Decided 2026-10-25: **IBIS, IBIS-AMI, equalisers (CTLE/FFE/DFE) and transient interface simulations
(DDR flows, overshoot/ringback with buffers, long patterns) are out of kisi's scope.** Non-linear and time-domain
sign-off happens in tools made for it (PyBERT, ngspice/Xyce/LTspice with IBIS, KiCad's simulator) with kisi's
exported channel. Why: kisi's speed comes from linear frequency-domain networks (a lane in about 0.15 s); modified
nodal analysis with Newton-Raphson over the whole channel means large matrices and minutes per lane (the SPICE
export shows it). Background: `docs/models.md` (scope, why kisi is fast); the earlier staged concept
`docs/research/channel-simulation-ibis.md` is kept as background (M0 and M2 shipped; M1, M3–M6 not pursued).
- **Export of device-to-device connections to circuit and RF simulators** (decided 2026-10-24). Steps 1 and 2 are
  done (`kisi export`, “Export…” in the viewer's lane detail and bus card with the export settings – files and
  frequency range; `kisi_si::export`; report `docs/research/channel-export.md`): the lane's board channel as SPICE
  subcircuits (RLGC ladders with fitted R(f)/G(f) networks, kisi's via model, parts, stubs; pairs with modal coupled
  blocks), test benches for ngspice, Xyce and LTspice with the profile's linear ends, a KiCad project (one symbol per
  lane element, KiCad 7 format, checked with kicad-cli and its ERC; IBIS ends can be added there by the user), and
  Touchstone per lane and as one N-port of a bus. Checked in ngspice against kisi's S-parameters on ThunderScope's
  LVDS lane and the whole PCIe bus (`validation/channel_export/compare.py`, also in CI), and in LTspice on the
  maintainer's PC (single line within 0.07 %, LVDS pair within 0.33 %). Next:
  - **reduced models** (step 3, branch `feat/vector-fit`): researched (`docs/research/vector-fitting.md`: vector
    fitting and its variants, delayed and characteristic line models, passivity enforcement, what ngspice, Xyce and
    LTspice implement) and implemented as `--model compact` and "Lines in the SPICE netlist" in the viewer's export
    settings: lossless-line cells – LC lines carry the delay, the ladder's fitted loss networks are lumped once per
    cell, equal consecutive sections merged; passive and causal by construction (checked to 10 × f max). Results
    in `docs/research/channel-export.md` section 7. LTspice 26 on the maintainer's PC follows ngspice
    within 1 mV (0.3 %) in 61 s (ladder 938 s). The default since 2026-10-25 (maintainer's decision; `--model
    ladder` stays as an option). Next: the vias (now about a third of a compact lane's elements) could get a reduced ladder too; vector
    fitting with delays and passivity enforcement stays for tabulated data (a Touchstone block behind a
    connector);
  - the top frequency from the interface profile (`--fmax profile`: 5 × Nyquist, or 0.5 / t_r of the profile's edge
    where that is higher) stays an option; the default remains 25 GHz (decided 2026-10-25: a file valid over the
    whole band);
  - crosstalk between the lanes of a bus in the N-port (the coupling scan's sections as coupled blocks), the
    channel behind a connector (a Touchstone block as a subcircuit);
  - **PyBERT** (done, 2026-12-24: `--format pybert`, `docs/research/pybert-export.md`): a Touchstone file and a
    configuration per lane, equaliser start values from public sources, checked with PyBERT 11.2.0 in CI; the review
    skill hands lanes to PyBERT's MCP server; the pins' capacitances are in the Touchstone file, so that PyBERT has all
    reflections. Open: a CTLE for PCIe 4 (its lower pole: sources disagree), PCIe 5 and USB 3.2 Gen 2;
  - Xyce and Qucs-S/Qucsator runs of the exported files (not available in the development environment so far).
- **Channel network, M2 follow-ups** (`kisi_si::rf::network`, `rf::timedomain`, `lanenet`):
  - N-port files behind a connector: the aggressors' own board traces and transmitters (today the victim's
    profile, without their traces – conservative), synchronous aggressors with a known phase instead of the worst
    phase, crosstalk on the board between the lanes (the coupling scan) in the same eye;
  - multi-drop trees through series parts (DDR fly-by with VTT terminations), pairs on multi-drop lines;
  - a pair's fork branches (board as it is, variant `default`) and terminations across a pair as coupled 4-port
    elements (today per line; the common mode is terminated per line, centre-tapped);
  - judge the mode conversion (Scd21 is information; limits per profile need sources) and a receiver setting
    "across" vs. "centre-tapped" termination for the common mode.
- Branch `feat/ibis-parser` (IBIS parser, linearised IBIS ends) is not merged and not continued (out of scope).

## Across the blocks
- **Reference boards** with a prepared `kisi.json`: tutorial (block 1), regression test (all blocks) and
  validation (block 2). Today: ThunderScope, LibreVNA, XIAO nRF54LM20A (`docs/examples/`).
- **Corpus run** (`data/corpus.json`, `tools/corpus.py`, `validation/corpus/`): 32 open-source boards weekly in CI
  and about 200 more monthly and by hand (its KiCad 5 and older boards are refused, the expected outcome), without a
  `kisi.json` – parser robustness, crashes, run times and drift of the summary numbers (in 0.3.2, with the parser
  fixes it found: repeated stackups, panel and repeated outlines, net class names such as `SE50`/`Diff_100`, DDR3
  profiles, KiCad 6 as the minimum). Next: a `kisi.json` for the about 16 SI- and PI-rich weekly boards (net-class
  targets and profiles, laminate, power tree; kisi-prepare), so that the weekly run also guards impedance, channel and power results;
  re-select from the harness list now and then (repositories disappear: two of the 200 already).

## Maintenance
- **Issues and small fixes:** check the reported GitHub issues regularly, answer or label them, and keep a list of
  small, independent fixes ("Small fixes" below) that can be done in parallel to the blocks.
- **Branches:** keep the number of open branches small – one branch per topic, merged as a whole when the topic is
  ready; preliminary work for one topic stays on one branch.
- Solver updates with `tools/upstream_update.sh` when js_2d_fields changes (validation decides; the weekly CI run
  reports a newer upstream revision).
- **CI:** the checks run by what changed (`tools/ci_checks.py changes`); stored results of the example boards and the
  via references (`tools/golden.py`) catch unintended model changes; the docs PDF and the channel export in ngspice
  run in their groups (the KiCad project check `compare.py --kicad` locally only: the KiCad PPA download stalled
  too often in CI; package installs go through `tools/ci_install.sh` with retries, a mirror fallback and a cache); the Rust code is formatted (`cargo fmt --check`) and clippy-clean
  (`-D warnings`, native and wasm) on every push that touches it, with the Rust version pinned in
  `rust-toolchain.toml` (raised on purpose, not by a new stable release); the corpus run weekly (weekly set), monthly
  (robustness set, the 1st) and on a manual run (`tools/corpus.py`; a repository that cannot be fetched is reported,
  not failed). Next: parse a KiCad 10 test board.
- Keep `data/interfaces.json` (standards) and `data/components.json` (package parasitics) current, with sources.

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
