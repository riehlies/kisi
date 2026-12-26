# kisi documentation

| | |
|---|---|
| [Getting started](getting-started.md) | the release files, the viewer's views, the first commands |
| [Preparing a board](preparing-a-board.md) | the gap list, filling `<board>.kisi.json`, the XIAO nRF54LM20A as a worked example |
| [Field and kisi.json reference](reference.md) | net class names, `PI_*` fields, every kisi.json key, other input files |
| [Models and limits](models.md) | how kisi computes, accuracy, validation, what is an estimate |
| [CLI reference](cli.md) | every command and option of `kisi.mjs` and the native `kisi` |
| [Parasitics of a board window](parasitics.md) | `kisi parasitics`: R, L and C of a few parts' copper for circuit simulation |
| [Using kisi with agents](agents.md) | the skills kisi-prepare and kisi-si-pi-review, setup |

The same pages as one PDF, `kisi-docs.pdf`, are attached to every
[release](https://github.com/riehlies/kisi/releases/latest) (built by `tools/docs_pdf.py`).

## Development documentation
Notes for those who work on kisi's models – why a model is as it is, what was tried, how it was checked. They are
not part of `kisi-docs.pdf`.

Research and concepts (`research/`):
- [accuracy-levels.md](research/accuracy-levels.md) – accuracy levels: which result gets a level and an
  uncertainty, where the numbers come from, how CLI and viewer show them.
- [thermal.md](research/thermal.md) – the temperature estimate: concept, physics and validation.
- [pi-quadtree.md](research/pi-quadtree.md) – the DC IR-drop raster: a quadtree experiment against corrected via
  contacts (Peaceman), line tracks and cut cells on analytic cases and 7 boards; the fixes in kisi's default solver.
- [channel-export.md](research/channel-export.md) – the channel export to circuit and RF simulators: files, model,
  verification in ngspice, LTspice and KiCad.
- [pybert-export.md](research/pybert-export.md) – the files for the link simulator PyBERT: what PyBERT does with them (from
  its source), the comparison with kisi's pulse response and eye, PyBERT's MCP server.
- [vector-fitting.md](research/vector-fitting.md) – compact, causal, delay-preserving models for the SPICE export:
  vector fitting, delayed and characteristic line models, passivity, what the SPICE engines implement; why the
  export uses lossless-line cells.
- [component-models.md](research/component-models.md) – component models for the power part (capacitors, inductors, beads,
  regulators): what is built, what is proposed.
- [kicad-simulation.md](research/kicad-simulation.md) – what KiCad's simulator (ngspice, KIBIS) can take from kisi.
- [board-via-3d.md](research/board-via-3d.md) – board vias in 3D: what the exporter (`kisi-validate via-case`)
  approximates, what a 3D run of a board via costs, and what a 3D check in the viewer needs.
- [kicad-plugin.md](research/kicad-plugin.md) – the KiCad plugin: how KiCad installs and runs IPC plugins (with
  sources in KiCad's code), the package layout, what the plugin does, what only a test in KiCad can show.
- [advanced-solvers.md](research/advanced-solvers.md) – the field page's 2D views (the js_2d_fields fork): the
  delivery variants measured, the decisions, kisi's adaptive mesh in the hand-over.
- [fdtd-field-view.md](research/fdtd-field-view.md) – the field page's 3D view of a via (kisi-fdtd in the browser):
  field output, browser limits, cut planes against WebGL, the decisions and what was built.

Validation (`../validation/`):
- [README.md](../validation/README.md) – what kisi is checked against, the current accuracy, the known limits and
  how to rerun each check.
- [vias.md](../validation/vias.md) – the 3D reference cases (kisi-fdtd, checked against openEMS and CST): vias,
  lines, pads, plane pairs and board vias, and kisi's models against them.
- [cross-sections.md](../validation/cross-sections.md) – kisi's 2D impedance chain (geometry text, field solver,
  formulas, line loss) against CST Studio Suite's 2D port modes and the full-wave FEM on 620 cross-sections.
- `channel_export/` – `compare.py` (the export in ngspice against kisi, also in CI), `pybert_check.py` (PyBERT runs the export, also in CI), `kicad_sheet.py`,
  `ltspice.py`, and the studies behind the research notes (`compact_study.py`, `ltspice_microtests.py`).
- `golden/` – stored results of the example boards (`tools/golden.py`); the field-solver baselines
  (`field_baseline.json`, `*.ref.json`).
- [corpus/README.md](../validation/corpus/README.md) – the corpus run: kisi on about 230 open-source KiCad boards
  fetched at pinned commits (`data/corpus.json`, `tools/corpus.py`), stored numbers per board, the weekly CI job.

Board configurations: [examples/](examples/).

For contributors: [ARCHITECTURE.md](../ARCHITECTURE.md) (structure and rules), [CONTRIBUTING.md](../CONTRIBUTING.md),
[AGENTS.md](../AGENTS.md) (build and checks), [ROADMAP.md](../ROADMAP.md), [UPSTREAM.md](../UPSTREAM.md) (the field
solver), [validation/](../validation/README.md) (references, results and how to rerun them).
