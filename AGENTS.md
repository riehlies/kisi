# kisi – notes for coding agents and contributors

* Structure, data flow and update rules: `ARCHITECTURE.md`. Field solver upstream: `UPSTREAM.md`.
  Planned work: `ROADMAP.md`. How to contribute: `CONTRIBUTING.md`.
* Language: GUI, documentation, code comments and tool output in English.

## Building
```
cargo build --release                                   # CLI (kisi, kisi-validate)
cargo build --release -p kisi-wasm --features parasitics --target wasm32-wasip1-threads   # kisi.mjs's engine
cargo build --release -p kisi-wasm -p kisi-sparse --target wasm32-unknown-unknown  # the viewer's, without parasitics
python3 tools/bundle.py web/index.html \
  target/wasm32-unknown-unknown/release/kisi_wasm.wasm \
  target/wasm32-unknown-unknown/release/kisi_sparse.wasm dist/kisi.html
sh tools/fetch_examples.sh examples                     # example boards → dist/kisi-examples.html:
python3 tools/bundle.py web/index.html ... dist/kisi-examples.html \
  ts "ThunderScope Rev5.3" examples/Thunderscope_Rev5.3.kicad_pcb examples/Thunderscope_Rev5.3.kicad_pro \
  vna LibreVNA examples/VNA.kicad_pcb examples/VNA.kicad_pro
python3 tools/bundle_cli.py target/wasm32-wasip1-threads/release/kisi_wasm.wasm \
  target/wasm32-unknown-unknown/release/kisi_sparse.wasm dist/kisi.mjs   # Node CLI with field solver and parasitics
sh tools/fetch_fork.sh target/js2d-fork                 # the js_2d_fields fork, pinned, with web/advanced/fork-patches
RUSTFLAGS="-C target-feature=+simd128" CARGO_TARGET_DIR=target/fdtd-simd cargo build --release -p kisi-fdtd --lib \
  --target wasm32-unknown-unknown --features field-view  # kisi-fdtd for the 3D view (own target dir: other RUSTFLAGS)
python3 tools/advanced_bundle.py target/js2d-fork target/wasm32-unknown-unknown/release/kisi_sparse.wasm \
  target/fdtd-simd/wasm32-unknown-unknown/release/kisi_fdtd.wasm dist/kisi-advanced.html  # field page (2D quasi-static + 3D)
bash tools/build_forsten_fullwave.sh target/forsten-fw  # full-wave WASM modules (emsdk, OCCT, gmsh; 30-40 min cold; CI only here)
python3 tools/advanced_bundle.py … dist/kisi-advanced.html --fw target/forsten-fw/dist  # the release's page (2D full-wave + 3D)
python3 validation/fdtd/make_viewer.py validation/via_ref dist/kisi-references-3d.html  # 3D reference cases page
python3 validation/cst_xs/make_viewer.py validation/cst_xs dist/kisi-references-2d.html  # 2D cross-section cases page
python3 tools/docs_pdf.py dist/kisi-docs.pdf             # docs/ as one PDF (pip: markdown playwright pypdf)
python3 tools/screenshots.py dist/kisi-examples.html     # docs/img/ for the README and the landing page (before a release)
python3 tools/build_kicad_pcm.py dist/kisi.html dist/kisi.mjs --advanced dist/kisi-advanced.html  # KiCad plugin → dist/kisi-kicad-<version>.zip + PCM entry (pip: jsonschema)
```
Releases: a tag `v*` runs `.github/workflows/release.yml`; it attaches `kisi.html`, `kisi-examples.html`,
`kisi.mjs`, `kisi-docs.pdf`, the field page `kisi-advanced.html` (2D full-wave – the release builds the WASM modules,
cached – and the 3D via view) with `kisi-advanced.build-info.json` (its corresponding source goes into the release
notes, `.github/release-notes.md.in`; its first part, what is new, is written for each release), the KiCad plugin `kisi-kicad-<version>.zip` (with `kisi-advanced.html`)
with its PCM repository entry `kisi-kicad-<version>.metadata.json` (the merge request to gitlab.com/kicad/addons/metadata
is made by hand) and – each when its cases changed since the previous release – the reference pages
`kisi-references-3d.html` (3D via cases; up to v0.3.1 `kisi-references.html`) and `kisi-references-2d.html`
(cross-sections; built from the committed results, no full-wave build), both built, not kept in the repository, and
publishes the live demo on GitHub Pages (with the field page). The example
boards (ThunderScope CERN-OHL-P-2.0, LibreVNA GPL-3.0) are not in the repository; `tools/fetch_examples.sh` fetches
them at fixed commits and shrinks them; their power trees are `web/samples/{ts,vna}.kisi.json`.

## Checks
Locally, before pushing a branch, run the quick checks for what you changed:
* Rust: `cargo fmt --all` (settings in `rustfmt.toml`); `cargo clippy --release --workspace --all-targets -- -D
  warnings` and, for the wasm crates, `cargo clippy --release -p kisi-wasm -p kisi-sparse --target
  wasm32-unknown-unknown -- -D warnings` (and `-p kisi-wasm --features parasitics --target wasm32-wasip1-threads`, kisi.mjs's engine) (deliberate exceptions: `[workspace.lints]` in `Cargo.toml`, or an `#[allow]`
  with its reason where it stands); `cargo test --release -p <crate>` for the changed crates and the crates that use
  a changed API; the release builds for the bundles must compile. CI fails on a formatting difference or a clippy
  warning. The Rust version is pinned in `rust-toolchain.toml` (rustup uses it locally and in CI); raising it is a
  change of its own, with the new lints fixed in the same commit.
* Viewer (`web/`, `kisi-wasm`): `python3 tools/check_viewer.py dist/kisi-examples.html --quick` (loads the
  boards, all three views, no console errors; `--board`/`--config` for builds without example boards), plus a
  short headless test of the controls you changed.
* Field page (`web/advanced/`, the fork patches, `tools/advanced_bundle.py`, `web/src/field-views.js`, `kisi-fdtd`,
  `kisi_core::viacase`): `python3 tools/check_advanced.py dist/kisi-examples.html dist/kisi-advanced.html` (2D:
  "Fields…" for a segment and a pair, the page's Z0 against kisi's, every view; 3D: a board via, the examples, the
  power balance; light, dark, phone) – locally with the quasi-static build; the full-wave one comes from the
  `fullwave-xs` workflow with `only_advanced` on the branch. The 3D view's physics: `node validation/fdtd/check_fields.mjs
  target/release/kisi-fdtd /tmp/fields` (native kisi-fdtd runs). The fork itself is never changed from here: kisi's
  changes to it are patches (`web/advanced/fork-patches/README.md`).
* CLI or `kisi_core::commands`: `python3 tools/compare_cli.py target/release/kisi dist/kisi.mjs examples`
  (Node CLI with `--formula` against the native `kisi` on both example boards).
* Field solver chain (`web/solver/`, the cross-section geometry, `tools/bundle.py`): `sh tools/validate_field.sh`
  (against HFSS/baseline, needs node).
* KiCad plugin (`kicad-plugin/`, `tools/build_kicad_pcm.py`): `python3 -m unittest discover -s kicad-plugin/tests`
  (pip: jsonschema, optionally kicad-python==0.8.0 for the tests against its classes), then with fresh bundles
  `python3 tools/build_kicad_pcm.py dist/kisi.html dist/kisi.mjs --advanced dist/kisi-advanced.html && python3 tools/check_kicad_plugin.py dist/kisi-kicad-*.zip
  examples/Thunderscope_Rev5.3.kicad_pcb --config web/samples/ts.kisi.json` (the package installed as KiCad's PCM
  does, its page in headless Chromium). No KiCad runs in CI: a change of the plugin's KiCad side needs a test in KiCad.
  The agent guide `kicad-plugin/agent/KISI-AGENT-GUIDE.md` is generated: after editing the kisi-prepare skill's
  `agent-guide:…` blocks or `KISI-AGENT-GUIDE.in.md`, run `python3 tools/agent_guide.py` (`--check` in CI).
* Documentation (`docs/`, `kisi help`, gap ids): `cargo test --release -p kisi-core --test docs` (the help text
  in `docs/cli.md`, every command, option and gap id) and `python3 tools/docs_pdf.py dist/kisi-docs.pdf` (the PDF;
  fails on links to missing files or headings in `docs/`).
* Channel export (`kisi_si::export`, `kisi export`): `python3 validation/channel_export/compare.py target/release/kisi
  examples/Thunderscope_Rev5.3.kicad_pcb --config web/samples/ts.kisi.json --out /tmp/export --lane SYNC_OUT_P --strict`
  (the exported netlist in ngspice against kisi's S-parameters; needs ngspice, numpy, optionally scikit-rf); add
  `--kicad` for the KiCad project (`validation/channel_export/kicad_sheet.py`: wiring, kicad-cli netlist and ERC).
* PyBERT export (`kisi_si::export::pybert`, `data/pybert.json`): `QT_QPA_PLATFORM=offscreen python
  validation/channel_export/pybert_check.py target/release/kisi examples/Thunderscope_Rev5.3.kicad_pcb --config
  web/samples/ts.kisi.json --out /tmp/pybert --lane SYNC_OUT_P --lane PCIe_PET1_P --strict` in a Python 3.10–3.13
  environment with `PipBERT==11.2.0` (the version of `data/pybert.json`; another one: read its source again first,
  `docs/research/pybert-export.md`).
* Model code (`crates/`, `data/`): `python3 tools/golden.py boards target/release/kisi examples` and
  `python3 tools/golden.py vias target/release/kisi` – the stored results of the example boards and kisi's models on
  the 3D via references. An intended change: run them with `--update` and commit `validation/golden/` and
  `validation/fdtd/results/kisi_models.json` with the change, so the review shows what moved; a change of the via
  ladder or the plane-cavity model also `python3 validation/fdtd/via_ladder.py --exe target/release/kisi-validate`
  (commit `results/via_ladder.json` and the `ladder.s2p` / `model.s2p` files it writes).
* Board parser or a change that may crash on unusual boards (`kisi-board`, the outline, the stackup, gaps): the
  corpus run, `python3 tools/corpus.py fetch && python3 tools/corpus.py compare target/release/kisi` (32 open-source
  boards at pinned commits from `data/corpus.json`, about 10 min; `--set robustness` about 200 boards,
  `--only NAME,…` some): crashes, exit codes, run times and summary numbers against `validation/corpus/`;
  an intended change stores them with `--update` (`validation/corpus/README.md`). CI runs it weekly, the robustness set
  monthly, and on a manual run (`-f corpus=robustness|none` chooses the set).

CI (`.github/workflows/ci.yml`) runs the checks that a branch's changes since main can affect
(`tools/ci_checks.py changes`; a ROADMAP edit runs only the Markdown checks and the docs PDF); a push to main, a manual run and the
weekly run do everything, including `kisi.mjs` on Windows; the viewer in Firefox/WebKit runs on a manual and the
weekly run. Before merging a branch
into main, run everything on it: `gh workflow run ci --ref <branch>` (or Actions → ci → Run workflow). Hand a branch
over for review only with a green CI run of its last commit; `main` changes only with green CI.

## Rules
* One verdict logic (`kisi_si::profile::judge`) for viewer and CLI – do not duplicate it; CLI commands live
  once in `kisi_core::commands` (native and Node CLI).
* Values that change (standards, component parasitics) belong in `data/*.json`, with a source.
* Never change Forstén's solver in `third_party/js_2d_fields`; only adapt `web/solver/backend_forsten.js`.
* Mark estimated values as estimates in the UI and in CLI output.
* User documentation lives in `docs/`, one fact in one place; a new command, option, `PI_*` field, kisi.json key
  or gap goes into `docs/cli.md` (`parasitics`: `docs/parasitics.md`), `docs/reference.md` or
  `docs/preparing-a-board.md` in the same change. `kisi help` and the README give every feature the space its use
  deserves: a command with many options names the main ones there and the rest in `kisi help COMMAND`.
* Say what changed that nobody asked for: the commit message and the report to the maintainer name every tolerance
  a test or check loosens, every reference or data value that changes or goes, every file removed and every new rule in
  these notes, each with its reason. A failing check is not made to pass by widening its limit without saying so.
* `ROADMAP.md` lists open work only: what is done leaves it in the same change (the release notes and `docs/` have it).
* Model changes need a comparison against the references (`validation/README.md`, `validation/vias.md`,
  `validation/cross-sections.md`).

## Commits
* Work on a branch and open a pull request; `main` is changed only through reviewed merges.
* Mark AI-assisted commits with a `Co-Authored-By:` trailer.
