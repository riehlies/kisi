# kisi – architecture

Goal: parts can be updated one at a time without touching the rest. Every layer has a narrow
interface; data that changes (standards, component values) lives in files, not in code.

```
          ┌──────────────────── front ends ────────────────────┐
  people ►│ viewer kisi.html        CLI kisi.mjs (Node)  kisi  │◄─ agents via skills (claude-plugin/)
          │  └─ WASM: crates/kisi-wasm ─┘ + field solver  (native,│
          │     (one engine)                  workers     formula)│
          └──────────────┬─────────────────────────────────────┘
   <board>.kisi.json ───►│  kisi-core (facade; service: load project, JSON summaries;
   (values + sources)    │             config: board configuration; gaps: what is missing)
              ┌─────────────────┼──────────────────┐
           kisi-si           kisi-pi           kisi-board
  cross-sections, formulas, DC IR drop,        parser .kicad_pcb/.kicad_pro,
  field solver geometry,    power tree,        stackup (+ overrides),
  line models, channel,     PDN impedance      geometry, scene, num (Cx, constants)
  vias, eye, crosstalk,            │
  profiles/verdict            kisi-sparse (faer) ── also the field solver's linear solver
              │
  data/interfaces.json (interface profiles)     third_party/js_2d_fields (Forstén, unmodified)
                                                 └─ web/solver/backend_forsten.js (the only adapter)
```

## Crates (Rust, `crates/`)
| Crate | Contents | depends on |
|---|---|---|
| `kisi-board` | parser, stackup, `StackupOverride`, geometry, `package` (case size of chip parts: footprint name, else pad geometry), viewer scene, `num` | – |
| `kisi-si` | `extract`, `analytic`, `xsgeom`, `rf/{line,channel,mixed,crosstalk,network,timedomain,touchstone_in}` (`mixed`: 4-port pair model and the alignment of a pair's two lines; `network`: N-port networks by modified nodal analysis – chains of 2-ports or coupled pairs, admittances, S-parameter blocks, sources; `timedomain`: step responses with DC point, Gaussian window and causality/settling checks), `lanenet` (a lane as a row of network blocks with the ends: transfer to every receiver, the pair's 4-port, the channel behind a connector – also one N-port file for all lanes of a connector, the other lanes as aggressors), `via` (board → via geometry, coax-section fallback; the return posts – vias and plated pads of plane nets, `plane_posts`; the GND/supply plane pairs in a via's path that no return via bridges, `open_pairs`, for the warning in `check`/`net`), `via_pbm` (physics-based via ladder: r–z Laplace capacitances, parallel-plate impedance with return vias, stubs, pairs, pours on the via's signal layers as coplanar returns; checked against kisi-fdtd; vias coupled through a shared cavity; return groups, option `--via-returns`: a return via shorts only the plane pairs whose two planes it joins, elsewhere a small ladder of its own – floating across a supply plane, capacitive where it ends at one –, capacitors between supply and ground planes nearby; `validation/vias.md`), `via_cavity` (finite plane-pair cavities for the ladder, option `--via-cavity`: region of a plane pair on the board, rectangular modal series, grid of any shape with the exact near field of the vias, edge radiation; identical grids of several vias share one factorisation per frequency, `GridGroup`, filled by a registering pass in `kisi_core::service`; `validation/vias.md`), `eye`, `profile`, `topology` (device-to-device lanes, multi-drop taps; a part's pads as shunts from their cross-section, `pad_shunt_c`), `accuracy` (the level and validated uncertainty of the impedance and the via models, `data/accuracy.json`), `study` (a net class's main cross-section per layer evaluated under other stackups, and its tolerance band from one-at-a-time sensitivities). The line, via and pair models are passive and causal by construction (`rf::line` module notes; `crates/kisi-core/tests/causality.rs` checks every lane of the example boards), `export` (a lane's channel as a circuit: `fit` – passive Foster/Debye fits of R(f), L(f), G(f), C(f); `circuit` – the netlist that kisi evaluates (cascade matrices; scattering matrices by star products for the passivity check beyond the band) and writes as SPICE subcircuits, line sections as RLGC ladders or, `Model::Compact`, as lossless-line cells (`El::Cells`: LC lines with the fitted losses lumped once per cell); `files` – benches for ngspice/Xyce, Touchstone, README; `kicad` – the KiCad project: one symbol per element of the lane subcircuit, or the lane as one symbol) | kisi-board, kisi-sparse |
| `kisi-pi` | `pi` (DC: per layer a raster of copper fractions, tracks narrower than three cells as line conductors, via contacts corrected for the cell size – `docs/models.md`), `tree` (regulator chains, `PI_REG`; a pass element's output rail at its input's voltage minus I·R; the rail setups parents first), `supply` (rails fed by several elements: links and equal regulators share the current, alternative sources are switched – `resolve`, used by `tree`), `quantity` (one reading for the numbers in the fields), `chain` (the supply path of every load: rails behind pass elements solved from the voltage at the element's input pads, `solve_rails`, used by `kisi power` and the viewer's `kisi_pi_solve`; per load the voltage at its pins and the parts of its drop, per LDO the headroom, `paths`), `field_syntax` (net names in the power fields, quoting), `losses` (ground return, losses, power flow; for the viewer the loss map – each layer on the rails' own DC grids in W per mm² of copper, every layer and the parts on one raster by area overlap in W per mm² of board, both without the via barrels' loss (`PiResult::barrels`), which goes per via to the markers, `loss_vias`, with an IPC-2152 capacity estimate; `rail_vias`, the same per
rail, for `kisi power`), `series` (series parts in a supply path as both PDN models take them, a bead at its DC current), `copper` (a net's copper on a layer as pieces with their own rasters, for `pdn_ic`), `isolation` (isolation of the filters in dB, self and transfer impedances, from `pdn_ic`'s solution), `thermal` (steady-state temperature of the board and the parts from the losses on the DC solver's building blocks, `PI_THERMAL`, the IR drop at temperature), `pdn` (Z(f), plane model), `cavity_modal` (rectangular plane pair, double cosine series; loop inductance), `pdn_ic` (AC grid over all layers of the rail domain – the rail and the nets behind series resistors, inductors, ferrites and the tree's pass elements up to the regulators –, PDN seen from every IC, filter resonances, recommendations) | kisi-board, kisi-sparse |
| `kisi-parasitics` | `kisi parasitics`: quasi-static R, L, C of a rectangular board window – `window` (`--loop`, `--net` and the window chosen from the terminals), `region` (the window's copper, zones clipped, terminal pads), `mesh` (kisi-pi's DC raster with barrels and contacts), `electric` (ES finite volumes with open or grounded boundary and local refinement, EQS, FasterCap decks), `magnetic` (MS, MQS with filaments, dense or compressed with GMRES, reduction for SPICE), `spice`, `external` (jobs and reports of FasterCap/fasthenry, run by the front ends), `reference` (an external MQS sweep), `options` (the command's options and the `--accuracy` presets), `accuracy` (`data/accuracy.json`, section `parasitics`); validation `validation/parasitics.md` | kisi-board, kisi-pi, kisi-sparse |
| `kisi-core` | facade with stable paths (`kisi_core::rf`, …), `service` (Project from files or texts, JSON summaries), `commands` (arguments and results of `kisi <command>`, shared by both CLIs), `stackups` (fab stackup templates from `data/stackups.json`: fit to a board, as stackup changes or as the kisi.json `stackup` entry; `active_stackup`, the one path of `--stackup-preset` / `--stackup` and the viewer's active stackup; the study's JSON for `kisi stackups`, `overview --tolerance` and the viewer, with the default tolerances and target windows), `channel_export` (`kisi export` and the viewer's export: lane requests with the check's or the viewer's profile and ends, bus N-port and port map; the tolerance corners – the board with every tolerance at its limit, analysed again, the lane as `<lane>_zlo` / `_zhi` in folders of their own), `par` (the check's rows on scoped threads), `config` (`<board>.kisi.json`), `viacase` (a via of the board as a kisi-fdtd case: the exporter of `kisi-validate via-case` and the field page's 3D view, WASM `kisi_via_case`), `variant` (assembly variants: KiCad 10 overrides, kisi.json rules by sheet/references/BOM, the “must choose” state), `gaps`; with the cargo feature `parasitics` (the CLIs, not the viewer's engine) `kisi_core::parasitics` | the three above, kisi-parasitics (optional) |
| `kisi-wasm` | C ABI for the browser and for `kisi.mjs` (`kisi_cli_*`) | kisi-core |
| `kisi-cli` | `kisi` (JSON commands in `agent.rs`, text output for people), `kisi-validate` (impedance cases; `models`: the via ladder and the plane-cavity model on the 3D reference cases, `validation/fdtd/via_ladder.py`; `via-geom`: diagnostics of one via; `via-case`: a board via as a kisi-fdtd case with its 2×thru fixtures, `kisi_core::viacase`; `cavities`: the plane pairs the channel vias of a board cross and their return groups; `cavity-model`: the ladder with a finite cavity per plane pair on a 3D case, `--returns` with return groups – all `validation/vias.md`; `xs-cases` / `xs-board`: kisi's geometry text and formula values of cross-section descriptions, and the cross-sections of a board with their descriptions, for the CST check `validation/cst_xs` (`validation/cross-sections.md`); `pi-dc`: the DC drop of a board's rails against stored references, `docs/research/pi-quadtree.md`) | kisi-core |
| `kisi-sparse` | sparse solver (real Cholesky/LU, complex LU for the AC grid), also built as a WASM module for the field solver | faer |
| `kisi-fdtd` | 3D FDTD (Yee, non-uniform mesh, conformal metal incl. polygon copper, CPML, lumped ports, S-parameters) for via transitions and board cut-outs; generates the via references (`validation/fdtd`, results in `validation/via_ref`; `validation/vias.md`); native binary and WASM (`fd_run`; with the feature `field-view` `fd_run_volume`, the volume field output of the field page's 3D view, `fd_mesh` and a progress import) | serde |

Rule: front ends only use `kisi-core`. Inside kisi-si/kisi-pi things can be restructured as long as
the facade stays the same. The channel verdict (`kisi_si::profile::judge`) exists exactly once;
viewer (via WASM) and CLI show the same result.

Channel data flow (`kisi_si::topology::lane_eval`, M2): lane hops → per line a cascade (`rf::Build`: lines, vias,
parts, side stubs; stubs that end at a receiver stay separate as taps) → a pair's two lines aligned into a 4-port
(`rf::mixed::align_pair`) → blocks (`lanenet::Block`: the board's cascade, 4-port or tapped line; the channel behind a
connector as a cascade or an S block, with the connector's other lanes as aggressor sources in an N-port file) →
`rf::network` with the ends → transfer to every receiver (and the crosstalk into it) with its DC point →
`rf::timedomain::Step` → eye (crosstalk as worst-case peak distortion). Loss and return loss come from the board's S-parameters (Sdd for pairs).

Channel export (`kisi_si::export`): the same builds as the eye's board block (`topology::lane_builds`, the
terminations next to the receiver left out by `topology::rx_terminations`) → `rf::Sections` (the models, vias,
parts and stubs a cascade is made of, kept by `Build::finish` for stubs) → circuit elements (`export::Composer`:
line sections as RLGC ladders with fitted networks, via ladders, parts, stubs; a pair's aligned elements from
`rf::mixed::align_pair` as single-line elements and modal blocks; the via models' feed corrections applied to the
neighbouring lines) → evaluated against kisi's cascade (`LaneCircuit::fidelity`) and written as text
(`export::circuit::Lib`). Front ends: `kisi export` (files written by the CLIs, `_files` in the result) and
`kisi_export` in WASM (the viewer zips the files). `export::pybert` writes the files for the link simulator PyBERT from
the same builds on a grid of its own (equaliser start values: `data/pybert.json`).

Parallel check: `service::check_plan` lists the rows (lanes, nets without devices) in a fixed order; each row is a
pure function of the project, computed on several engines and put back in that order – native: threads
(`kisi_core::par`, 4 by default, at most the cores, `KISI_THREADS`); Node CLI: worker threads, each with its own WASM
instance and project (`kisi_cli_check_part` → rows by index → `kisi_cli_run` with `check_rows`, the main thread
computes rows too); viewer: Web Workers that replay the engine's state calls (`Engine.replay`, `check-pool.js`) and
run `kisi_check`. Rule for model code: nothing a row computes may depend on what was computed before – caches are
memos of a function of their key (the via model computes from the key-quantised geometry; its caches are shared by
the native threads). `compare_cli.py` (both CLIs) and `check_viewer.py` require the parallel output to be identical
to one thread.

## Viewer (`web/`)
* `index.html` – markup only; `css/kisi.css`; scripts in `src/` in the order of
  `src/manifest.json` (shared scope):
  `engine` (WASM) · `units` (values with SI prefixes for every view: `fmtSI`, `parseSI`, `fieldSI`; tests
  `tools/test_units.mjs`) · `state` · `tolerance` (the manufacturing tolerances in use – defaults < kisi.json < the
  panel's edits – and the fab band's one display form for every view, `zSpread`) · `load` · `geometry` · `draw` (also `drawBoardLabels`: every text on the board – part
  labels of all maps, A/B marks – at a constant screen size, with the overlap rule; checked by `check_viewer.py`) · `charts` · `net-detail` · `si-tabs`
  (impedance view) · `channel` + `lanes` (channel view, interfaces overview) · `variants` (assembly variant card and
  prompt) · `panels` · `interaction` · `field-pool` ·
  `field-cache` · `check-pool` (the channel check's rows in Web Workers with engines of their own) · `crosstalk` (coupling scan with step 2, Couplings card, critical stretches on the map) · `stackups` (the Stackup view, a view button of its own with the option on: other stackups side by side and the tolerance band, `kisi_stackup_study`; the active stackup of all views – `active_stackup` in the analysis request, the engine applies it with `kisi_core::stackups::active_stackup` and keeps the last four analyses by key, `Engine.analyzeKeyed` – and the header indicator; after a switch the computed channel check, IR drop, PDN impedance and temperature are put back from a cache keyed by what each depends on – the last three stackups left, the engine keeping its DC results alongside (`put_stackup`, `kisi_pi_stored`) – or computed again) · `pi-map` (how the power maps are drawn from the solvers' cells: values extended beyond the copper and interpolated, cut at the real copper or the outline, narrow tracks as coloured strokes, isolines – display only) · `pi-dc` · `pi-pdn` · `pi-balance` · `supply` (the card that switches alternative sources, like the variant card) · `pi-loss` (losses map with the via markers, power flow) · `pi-thermal` (temperature step and map) · `views` · `prepare` (the Prepare PCB page: gaps per category from
  `kisi_gaps` in a worker, the draft = the board's kisi.json, kept per board in the browser, forms by entry key (one value inside a field – a rail's current, a key – is read and written by `kisi_core::form`),
  `kisi_config_check`, `kisi_config_subset` for saving one category, `kisi_edits_to_fields` for the views' power
  edits, the checklist with Apply per step and markers that count a step's open items) ·
  `field-views` (the option "Advanced solvers: field views": a "Fields…" column: per cross-section in the Impedance
  tab (`si-tabs`, rows from `net-detail` with the clicked segment from `interaction` marked), per via in the Vias tab,
  both in the path tables (`lanes`, `channel`);
  2D: the cross-section handed to the field page `kisi-advanced.html` next to the file in the fork's link form in the
  URL fragment, with kisi's adaptive mesh and the values of `data/field_views.json`; 3D: the via cut out of the board
  as analysed by `kisi_core::viacase` (WASM `kisi_via_case`, the exporter of `kisi-validate via-case`) handed over by
  `postMessage`; the page's answers by `postMessage`) · `main` (start-up, files, hand-over).
* The field page `kisi-advanced.html` (`tools/advanced_bundle.py`), two views one click apart:
  - 2D: the page of the js_2d_fields fork (pinned in `third_party/js_2d_fields_fork.json`, fetched and patched with
    `web/advanced/fork-patches/` by `tools/fetch_fork.sh`, not vendored) and its modules as one file that runs from
    disk: `web/advanced/runtime.js` serves the embedded files (gzip + base64) to `fetch` and the module worker, the
    modules run as one classic script from a `blob:` URL, kisi-sparse stands in for the original's Eigen solves; with
    the full-wave modules of `tools/build_forsten_fullwave.sh` the release's build, without them a quasi-static build
    (local work, CI). The fork's `handover.js` (patch 0002) loads the handed-over cross-section (and, with
    `solve=1`, solves it; kisi's "Fields…" does not send it), shows the view after the solve and reports each step. Upstream's `third_party/js_2d_fields` is not part of it.
  - 3D (`web/advanced/fdtd/`: classic scripts over the fork's page, its own markup and stylesheet): `kisi_fdtd.wasm`
    (feature `field-view`: `fd_run_volume` with a progress import, `fd_mesh`) in Web Workers from a `blob:` URL, one
    per excited port; `fdtd-case.js` the built-in examples and the run's settings (mesh, pulse, f_loss),
    `fdtd-fields.js` the volume fields and everything derived from them (cut planes, ∫S·dA, the power balance, the
    conductor-loss estimate, `.kvf` files), `fdtd-view.js` the canvas drawing, `fdtd-sparams.js` the S-parameter and
    TDR sub-views (kisi.html's `charts.js` drawLines, bundled into the page with its rules of `kisi.css`; kisi's via
    model `rf::via_s` comes with the hand-over), `fdtd-app.js` the panel and the
    hand-over (a message kept by the page's first script until the panel takes it). Checked by
    `validation/fdtd/check_fields.mjs` (physics) and `tools/check_advanced.py` (the page).
* `tools/bundle.py` turns this into one standalone file `dist/kisi.html`: WASM modules and the field solver
  script (gzip + base64, unpacked at start), fonts (`web/fonts`, OFL), `data/*.json` and, optionally, example
  boards (`tools/fetch_examples.sh`) with their configuration `web/samples/<key>.kisi.json` → `kisi-examples.html`.
  The page loads nothing from the web.
* `web/cli/kisi.mjs` + `tools/bundle_cli.py` → `dist/kisi.mjs`: the same WASM engine and solver bundle
  (`tools/solver_bundle.py`, shared with the viewer) for Node; reads files, runs the field solver in worker
  threads with a disk cache and the rows of `check` in worker threads with engines of their own, everything else
  through `kisi_core::commands`.
* GitHub Pages (release workflow): `web/pages/index.html` (landing page) with `kisi.html`, `kisi-examples.html`,
  `kisi-advanced.html` and `kisi-docs.pdf`; the screenshots in `docs/img/` come from `tools/screenshots.py`.
* Files come in by drag and drop or the file dialog; with the File System Access API (Chromium) the viewer keeps
  the file handles and “Reload” reads them again after saving in KiCad. A page made by the KiCad plugin carries the
  board's files in `KICAD_BOARD` (`index.html`) and loads them the same way (`main.js`, `loadKicadBoard` →
  `handleFiles`), with the "From KiCad" card and the board's folder on the Prepare page's save step.
* Stored in the browser (per viewer): field solver results (IndexedDB), stackup changes, profile changes,
  net class → profile assignment, power settings, lane directions, the chosen assembly variant. The results of the last three boards stay in memory for the session.

## Data (`data/`)
* `<board>.kisi.json` (next to the board, not in this repository) – per-board values with sources, see above.
* `components.json` – parasitics of passives in a channel (per package), reference-designator roles, decoupling
  data for the PDN (ESL/ESR by package, DC-bias derating, assumed ratings, candidate parts) and package thermal
  resistances (θJB, θJC per family and size) for the temperature estimate, with sources.
* `thermal.json` – material constants (copper, laminate, solder mask, air), convection correlations, the via barrels'
  current capacity (IPC-2152 chart fit, for the Losses view's via markers and `kisi power`) and defaults of
  the temperature estimate, with sources.
* `stackups.json` – fab stackup templates (JLCPCB's impedance templates first): copper, dielectrics (thickness, εr,
  tanδ) and solder mask per template, the fab's board thickness tolerance, with sources (`kisi stackups`,
  `--stackup-preset`, the viewer's Prepare PCB).
* `accuracy.json` – typical deviations of kisi's models from its validation per accuracy level (impedance:
  formula kinds, field solver, no plane; via ladder, pairs, coaxial fallback), with the validation tables as sources.
* `interfaces.json` – interface profiles with sources (standard / guideline / kisi guide value; `tx.swing_mv` peak to peak),
  transmitter/receiver, limits, assignment rules (net/class name patterns, `context` for the generation, e.g.
  DDR3). Built into viewer and CLI.
* `netclass_names.json` – how a net class name gives a target impedance (prefixes such as `SE50`, `Diff_100`,
  `ZDIFF=100`, units, interface keywords with their usual impedance and sources; `kisi_si::classname`).
* Example boards' configuration (power tree as PI_REG / PI_LOAD fields with sources): `web/samples/{ts,vna}.kisi.json`.
  `tools/tree_to_fields.py` converts a power tree JSON (`kisi power --tree`) into such fields.

## Field solver
See `UPSTREAM.md`: Forstén's js_2d_fields unmodified as a vendored copy (`third_party/UPSTREAM_REV`), one adapter, updates via
`tools/upstream_update.sh` with a check against the baseline (`tools/validate_field.sh`).

## Board configuration and agents
* `<board>.kisi.json` (`kisi_core::config`): values with sources that the board file lacks – stackup, net class
  targets and profiles, footprint fields (PI_LOAD/PI_SOURCE/PI_REG/PI_THERMAL/…), assembly variants. Laid over the board when
  loading (CLI and viewer); kisi never writes into KiCad files. Precedence: board file < kisi.json < viewer edits /
  CLI options.
* Assembly variants (`kisi_core::variant`): order when loading – board file → variant (KiCad 10 overrides, then the
  kisi.json rules of that name) → kisi.json fields. `kisi_si::topology::forks` finds forks where all alternative
  series parts are fitted. With variants or such forks and no choice, `Project::require_variant` stops the lane
  commands (`commands::needs_variant`) and the viewer asks before computing lanes. The WASM state keeps the board
  as read and rebuilds the analysed board when the viewer switches the variant.
* `kisi_core::gaps`: deterministic list of missing or default data, with where to find it and the kisi.json entry
  (supply rails also from net and pin names; the MPN where the Value field is not a part number). Each gap's
  categories (`views`: impedance, channel, power) come from its `affects` words (`GAP_AFFECTS`, `AFFECT_VIEWS`),
  or from its items where the gap mixes categories; per category whether there is anything to check and whether
  it is ready; `--for` keeps one category. Name-based items can be dismissed with a reason (`gaps.dismissed` in
  kisi.json, checked by `config::check` and `gaps::dismissal_problems`); `config::subset` keeps one category's
  entries. `tree::spec_to_fields` and `pi::setups_to_fields` write a power tree or rail setups as fields (the
  inverse of the field readers; the Prepare page uses them for the Power view's edits).
* Worked example of a `<board>.kisi.json` (power tree with sources, the open gaps): `docs/preparing-a-board.md` with
  the file in `docs/examples/xiao-nrf54lm20a/`.
* Agents use the CLI (`node kisi.mjs <command> <board>` → JSON) following the skills in `claude-plugin/skills/`:
  `kisi-prepare` (gaps → research with sources → kisi.json → `kisi config-check`) and `kisi-si-pi-review`.
  An MCP server existed until 2026-10 and was removed (git history) in favour of this.

## KiCad plugin (`kicad-plugin/`)
An IPC API plugin for KiCad 9/10 (`plugin.json`, Python runtime: KiCad makes the plugin's virtual environment and
installs `requirements.txt`, i.e. kicad-python). One toolbar action in the PCB editor: `kisi_action.py` asks KiCad
for the open board (file name, project folder; unsaved changes where the API can tell – not in KiCad 10) and hands
it to `kisi_kicad.py` (standard library only): take over a `<board>.kisi.json` the viewer downloaded (the user's
Downloads folder: exactly one candidate newer than the board's file, for this board, `kisi config-check` with the
plugin's CLI where Node.js is there; the old file to `analysis/` as a backup), read the saved `.kicad_pcb`,
`.kicad_pro` and `<board>.kisi.json` (created as the viewer's skeleton when missing) with the BOMs and Touchstone
files it names, embed them with the CLI's path and the Node.js status in the viewer page of the same release
(`viewer/kisi.html`, the marker `null; /*@kicad-board*/`), write the page to `analysis/<board>.kisi.html` next to the
board (else the plugin's own folder `kisi_kicad.temp_dir`: `kisi-kicad` in the temporary folder, on Linux in
`~/.cache`) and open it in the browser. `Guard` allows exactly these writes next to the board:
`<board>.kisi.json`, `analysis/<board>.kisi.html`, `analysis/<board>.kisi.json.<time>.bak`. The package also carries
`cli/kisi.mjs` for the agent path (the viewer's agent card shows the command with the installed paths) and
`agent/KISI-AGENT-GUIDE.md`, the preparation for any assistant, generated by `tools/agent_guide.py` from
`kicad-plugin/agent/KISI-AGENT-GUIDE.in.md` and the blocks of the kisi-prepare skill marked `agent-guide:…` (one
source; `--check` in CI and in the package build). A normal action starts `kisi_server.Session` in the external
plugin process and opens its secret entry URL in the default browser. This standard-library-only transport binds
to `127.0.0.1` on an OS-selected port. The page still uses the same embedded-board load path; only its in-memory
payload includes a session token and config revision. The generated offline HTML never includes that token.
The HTTP handler serves no directory and accepts only a fixed config endpoint and heartbeats. Host/Origin and
token checks, request limits and fixed board identity protect the writes. A per-board cross-process lock plus a
SHA-256 revision detects edits by another plugin window; arbitrary external editors do not participate in that
lock. Backups precede atomic replacement, which uses an exclusive temporary file in the destination directory.
The browser validates through the existing Rust engine; the host additionally checks JSON, format and board name.
The process exits after 30 minutes without an authenticated heartbeat. `--no-browser` retains the offline path;
`--no-browser --serve` exercises the real host in tests. The standalone HTML keeps its existing file-picker and
download paths. Problems: stderr (KiCad's alert triangle), an error page, `kisi-kicad.log` in the plugin's own folder.
`tools/build_kicad_pcm.py` packs it with `dist/kisi.html` into `kisi-kicad-<version>.zip` for KiCad's Plugin and
Content Manager (layout and sources: `docs/research/kicad-plugin.md`) and writes the PCM repository entry;
`kicad-plugin/tests` (unit tests, the package against KiCad's vendored schemas) and `tools/check_kicad_plugin.py`
(the package installed as the PCM does, its page in headless Chromium) check it. The workflow
`.github/workflows/local-config.yml` builds the package once and tests the real HTTP/disk save with
`tools/check_kicad_local.py` on Linux (Chromium/Firefox), Windows (Chromium) and macOS (WebKit), plus the Python
transport tests on each OS. These are not tests of a running KiCad GUI or of antivirus policies. Icons from
`kicad-plugin/icons/make_icons.py`.

## Documentation
* User documentation in `docs/` (Markdown, rendered by GitHub, linked from the README and the landing page):
  `getting-started.md`, `preparing-a-board.md`, `reference.md` (fields, kisi.json), `models.md` (models, accuracy,
  validation, estimates), `cli.md`, `parasitics.md` (everything on `kisi parasitics`), `agents.md`; `docs/README.md` is the index. One fact in one place: the README
  is a short entry page, the contributor files (`ARCHITECTURE.md`, `AGENTS.md`, `CONTRIBUTING.md`, `ROADMAP.md`,
  `UPSTREAM.md`) stay at the top level. The skills in `claude-plugin/skills/` repeat what an agent needs, because
  they are read without the repository.
* `docs/research/` – background research and concepts; `docs/examples/` – prepared board configurations.
* Kept in step with the program by `crates/kisi-core/tests/docs.rs` (part of `cargo test`): `docs/cli.md` carries
  `kisi help` verbatim (`KISI_BLESS_DOCS=1 cargo test -p kisi-core --test docs` rewrites it) and names every command
  and option (those of `parasitics` with `kisi help parasitics` in `docs/parasitics.md`); `docs/preparing-a-board.md` names every gap id of `kisi gaps`.
* `tools/docs_pdf.py` renders the pages (its `ORDER`) into `kisi-docs.pdf` with a table of contents – python-markdown
  and the headless Chromium of Playwright – and fails on links to missing files or headings.

## Releases
`.github/workflows/release.yml`: on a tag `v*` tests, field-solver validation, build of `kisi.html`,
`kisi-examples.html`, `kisi.mjs`, `kisi-docs.pdf`, the field page `kisi-advanced.html` (2D full-wave – the job
`fullwave` builds its WebAssembly modules, cached – and the 3D view) with `kisi-advanced.build-info.json` and its
corresponding source in the release notes, and the KiCad plugin `kisi-kicad-<version>.zip` (with the field page) with
its PCM repository entry `kisi-kicad-<version>.metadata.json`, attached to the GitHub release (the skills download `kisi.mjs`
from there), plus the reference pages `kisi-references-3d.html` (3D via cases) and `kisi-references-2d.html`
(cross-sections), each when its cases changed.

## Checks after changes
`cargo test --release` (with the example boards: passivity and causality of every lane) · `tools/validate_field.sh` (field solver against HFSS/baseline) ·
`python3 tools/check_viewer.py dist/kisi-examples.html` (all views, light/dark/phone, no console errors) ·
`python3 tools/compare_cli.py` (Node CLI against the native CLI) · `python3 tools/docs_pdf.py` (documentation PDF
and link check of `docs/`) · `tools/golden.py` (stored results of the example
boards in `validation/golden/` and of the via models on the 3D references; what is validated how: `validation/README.md`) · `tools/ci_checks.py` (values with sources,
Markdown links, CLI options named in the docs, Forstén's solver unchanged, reproducible bundles, bundle sizes).
`.github/workflows/ci.yml` runs them by what changed (`tools/ci_checks.py changes`), everything on main, by hand and
weekly (then also dependency audit and licences, `deny.toml`). Locally only the quick checks for what changed
(`AGENTS.md`); a branch goes to review with a green CI run.
