# kisi – signal and power integrity checks for KiCad, in the browser

kisi checks a whole KiCad board for signal and power integrity: the impedance of every track, every
high-speed lane against its interface, vias, crosstalk, the power tree, IR drop and the PDN impedance seen from each
IC. It is one HTML file – no installation, the Rust engine runs as WebAssembly in your browser, and the board never
leaves your computer. The same engine runs as a command line and behind a KiCad plugin.

**[Live demo](https://riehlies.github.io/kisi/kisi-examples.html)** with two example boards ·
**[Download](https://github.com/riehlies/kisi/releases/latest)** (`kisi.html`, `kisi.mjs`, KiCad plugin) ·
**[Documentation](docs/README.md)** · **[Website](https://riehlies.github.io/kisi/)**

![kisi on the ThunderScope board: every track coloured by its deviation from the target impedance](docs/img/impedance.png)

**Why kisi:** the whole board at once instead of one net at a time, from the board file alone – a lane takes about
0.15 s, all 71 lanes of the ThunderScope about 11 s on one thread ([why it is fast](docs/models.md#why-kisi-is-small-and-fast)).
Every impedance and via result says which model it used and how far that model typically is from the 3D and 2D
references; assumed values are marked as estimates. That makes kisi a quick first pass in design reviews
and a way to see – down to the fields of a single segment or via – why a board behaves as it does, for teaching.

## What it checks
- **Impedance** of every track against its target from the net class name (`50Z`, `90Z_Diff`): formulas for the
  whole board in a second, a 2D field solver per cross-section on demand; along each net impedance, loss, TDR, vias,
  skew of pairs and crosstalk from the neighbouring tracks.
- **Channels:** buses and lanes from IC to IC or to a connector through series resistors and AC-coupling capacitors,
  judged against interface profiles (PCIe, USB, DDR3/4/5, LVDS, Ethernet, SGMII, RGMII, HDMI, MIPI, …) on loss, return
  loss, skew and a linear eye; pairs as 4-ports, multi-drop lines at every receiver, assembly variants.
- **Vias** as physics-based ladder models (planes, return vias, antipads, stubs, back-drill), checked in 3D.
- **Field views:** "Fields…" on a segment or a via opens the field page – the cross-section's potential, fields,
  current density, power flow and losses (2D, full-wave), or the via cut out of the board and run in 3D FDTD in the
  browser, with its S-parameters and TDR next to kisi's via model ([Field views](docs/reference.md#field-views)).
- **Power:** the regulator chain and power flow from fields on the parts (`PI_REG`, `PI_LOAD`), DC voltage drop per
  rail and layer and in the ground return, via currents against their capacity (an estimate), the PDN impedance seen
  from every IC with its decoupling capacitors ranked by loop inductance, and a temperature estimate of the board and
  its parts.
- **Preparation and export:** "Prepare PCB" lists what the board file lacks and writes `<board>.kisi.json`; a lane or
  a bus exports as SPICE subcircuits with test benches (ngspice, Xyce, LTspice), Touchstone and a KiCad project,
  or with a ready configuration for the link simulator PyBERT.
- **Parasitics** of a small board window (command line only): R, L and C between pads – a buck's
  hot loop, a high-impedance node; the window is chosen from the parts and nets – at DC and over frequency, as matrices or a SPICE subcircuit
  ([`kisi parasitics`](docs/cli.md#parasitics)).

<table>
<tr><td width="50%" valign="top"><img src="docs/img/net.png" width="440" alt="Net detail with the TDR of a differential pair"><br><b>Net detail:</b> impedance along the path, loss, TDR with the vias as physics-based models, skew and crosstalk</td><td width="50%" valign="top"><img src="docs/img/channel.png" width="440" alt="Channel view: interfaces and lanes with their verdicts"><br><b>Channel check:</b> every lane against its interface profile on loss, return loss, skew and a linear eye</td></tr>
<tr><td width="50%" valign="top"><img src="docs/img/fields-2d.png" width="440" alt="Field page: the electric field and its field lines in a differential pair's cross-section"><br><b>2D field view:</b> a segment's cross-section, full-wave, at the lane's Nyquist frequency, with kisi's mesh</td><td width="50%" valign="top"><img src="docs/img/fields-3d.png" width="440" alt="Field page: a via of the board in 3D with a cut plane of the electric field"><br><b>3D field view:</b> a board via in kisi-fdtd in the browser – cut planes of the fields, the power balance, S-parameters and TDR</td></tr>
<tr><td width="50%" valign="top"><img src="docs/img/flow.png" width="440" alt="Power flow from the inputs through the regulators to the loads"><br><b>Power flow:</b> from the supply inputs through every regulator to the loads, with regulator, shunt and copper losses</td><td width="50%" valign="top"><img src="docs/img/power.png" width="440" alt="Voltage drop of a rail and its impedance seen from an IC"><br><b>Voltage drop and PDN:</b> DC drop per layer of a rail, and its impedance seen from an IC with the decoupling ranked</td></tr>
<tr><td width="50%" valign="top"><img src="docs/img/temperature.png" width="440" alt="Temperature estimate of the board with the hottest parts"><br><b>Temperature (estimate):</b> the board per layer from the losses, the hottest parts and the heat through the vias</td><td width="50%" valign="top"><img src="docs/img/prepare.png" width="440" alt="Prepare PCB page: a checklist of what the board lacks per category, with forms for the values"><br><b>Prepare PCB:</b> what the board file lacks per category, with forms for the simple values and the board's kisi.json</td></tr>
</table>

## Quick start
- **Browser:** the [live demo](https://riehlies.github.io/kisi/kisi-examples.html), the
  [empty viewer](https://riehlies.github.io/kisi/kisi.html) for your own board, or `kisi.html` from the
  [latest release](https://github.com/riehlies/kisi/releases/latest), offline (with `kisi-advanced.html` next to it for
  the field views). Drop the `.kicad_pcb` with the `.kicad_pro` (and `<board>.kisi.json` if there is one). KiCad 6 to 10.
- **KiCad:** `kisi-kicad-<version>.zip` from the release, in KiCad's Plugin and Content Manager → *Install from
  File…*: a button in the PCB editor (KiCad 10) opens the board in the viewer and saves its `<board>.kisi.json`
  next to it ([details](docs/getting-started.md#from-kicad-the-plugin)).
- **Command line** for scripts and CI (Node.js ≥ 18, the same engine and field solver; every command prints JSON):
  ```sh
  curl -fsSLO https://github.com/riehlies/kisi/releases/latest/download/kisi.mjs
  node kisi.mjs gaps   board.kicad_pcb     # what the analyses miss
  node kisi.mjs check  board.kicad_pcb     # channel check of all interfaces
  ```
  A native `kisi` builds from this repository with `cargo build --release`.
- **Claude and other assistants:** in Claude Code `/plugin marketplace add riehlies/kisi`, then
  `/plugin install kisi@kisi` – the skills *kisi-prepare* (researches missing data from datasheets into
  `<board>.kisi.json`, with sources) and *kisi-si-pi-review*. Any other assistant gets the same preparation from the
  [agent guide](kicad-plugin/agent/KISI-AGENT-GUIDE.md) ([Using kisi with agents](docs/agents.md)).

## Validation in brief
Each model is checked against independent solvers; the cases and their results are in the repository
([validation/README.md](validation/README.md), summary in [Models and limits](docs/models.md#validation)), and two
pages show every case: `kisi-references-2d.html` and `kisi-references-3d.html` on the
[v0.3.4 release](https://github.com/riehlies/kisi/releases/tag/v0.3.4).

| What | Reference | Agreement |
|---|---|---|
| Impedance, 2D field solver | CST Studio Suite, 620 cross-sections | median 0.18 %, p90 0.47 %, max 1.03 %; pairs' Zdiff 0.48 / 0.80 % |
| Impedance, formulas | the same cases (stripline also in 3D) | microstrip 2 %, with coplanar copper 2 %, pairs 8 %, stripline 11 % (typical, shown beside every result) |
| Vias | 106 3D cases in kisi-fdtd, each also run in openEMS and CST | TDR impedance 2.43 / 5.13 % (29 single vias), Zdiff 4.02 / 5.65 % (12 pairs), median / p90 |
| Plane cavity | the same 3D references | resonances up to 4.5 GHz within 0.8 % |
| 3D field view | native kisi-fdtd runs, 79 checks | power balance closed within 0.8 % of the incident power on the examples |
| Line loss | full-wave FEM | kisi's R about 2 % low, α 1 % |
| DC IR drop | analytic cases; a refined raster on 18 rails of 7 boards | analytic within 1.5 %; largest drop median 0.9 %, max 12 % |
| Channel export | ngspice on the exported circuits | within 0.03–0.34 dB up to 1.5 × Nyquist |
| Parasitics (`standard`) | FastCap 2.0 and FastHenry 3.0.1 on coupons and six board windows | typically within 8 % (C), 10 % (DC R), 5 % (L); 20 % for small couplings |
| Robustness | 32 open-source boards weekly, about 200 monthly | crashes, exit codes, run times and summary numbers against stored results |

Sources: [cross-sections.md](validation/cross-sections.md), [vias.md](validation/vias.md),
[parasitics.md](validation/parasitics.md), [corpus/README.md](validation/corpus/README.md), [research/pi-quadtree.md](docs/research/pi-quadtree.md),
[research/channel-export.md](docs/research/channel-export.md).

## Documentation
- [Getting started](docs/getting-started.md) – release files, the viewer's views, the KiCad plugin, first commands
- [Preparing a board](docs/preparing-a-board.md) – the gap list, `<board>.kisi.json`, a worked example
- [Field and kisi.json reference](docs/reference.md) – net class names, `PI_*` fields, every kisi.json key, field views
- [Models and limits](docs/models.md) – how kisi computes, accuracy, validation, estimates
- [CLI reference](docs/cli.md) – every command and option
- [Using kisi with agents](docs/agents.md) – skills, agent guide, setup

All of it as one PDF: `kisi-docs.pdf` on every [release](https://github.com/riehlies/kisi/releases/latest).

## Limits
- `kisi parasitics` is a quasi-static estimate of a window of a few to about 20 mm: no wave propagation, no magnetic
  materials, no shields or connectors; its `eqs` stage is experimental.
- A linear checker: transmitter and receiver are linear models from the interface profile; IBIS, IBIS-AMI,
  equalisers, jitter and noise are out of scope – for sign-off, export the channel to PyBERT or a circuit simulator
  ([Scope](docs/models.md#scope-what-kisi-computes-and-what-it-leaves-to-other-tools)).
- 2D cross-sections and reduced via and plane models, not a full-board 3D solution; validated against solvers, not
  yet against measurements.
- Values the board file lacks default to estimates, marked as such in the viewer and the CLI output, until
  `<board>.kisi.json` gives them.
- The field views are local cross-checks of one cut-out with its feeds and lumped ports; their S-parameters and TDR
  are not de-embedded.
- GPL-3.0: provided without warranty.

## Related tools
- [js_2d_fields](https://github.com/Ttl/js_2d_fields) – Henrik Forstén's 2D field solver in the browser, used by kisi.
- [KiPI](https://github.com/drewsum/KiPI) – power integrity for KiCad (DC drop, PDN impedance, coupled noise).
- [padne](https://github.com/atx/padne) – DC voltage drop of KiCad boards with the finite element method.
- [openEMS](https://www.openems.de) – open 3D FDTD solver, for the cases where a reduced model is not enough.

## Credits
Field solver: [js_2d_fields](https://github.com/Ttl/js_2d_fields) by Henrik Forstén (GPL-3.0); the 2D field views
use the fork [riehlies/js_2d_fields](https://github.com/riehlies/js_2d_fields), whose third-party licences are in the
field page's About tab.
Example boards in `kisi-examples.html`: [ThunderScope](https://github.com/EEVengers/ThunderScope) Rev5.3 (EEVengers,
hardware under CERN-OHL-P-2.0) and [LibreVNA](https://github.com/jankae/LibreVNA) (Jan Käberich, GPL-3.0), shrunk to
what kisi reads; the licence texts are embedded with them.
Fonts: Barlow, Barlow Semi Condensed and JetBrains Mono (SIL Open Font License 1.1, `web/fonts/`), embedded in the viewer.

## Development
Build, checks and rules: [AGENTS.md](AGENTS.md) · structure: [ARCHITECTURE.md](ARCHITECTURE.md) · contributing:
[CONTRIBUTING.md](CONTRIBUTING.md) · planned work: [ROADMAP.md](ROADMAP.md) · field solver upstream:
[UPSTREAM.md](UPSTREAM.md). Commits made with AI assistance say so in a `Co-Authored-By` line.

## About
kisi started as a visualisation tool for the course *Advanced PCB Design* at TU Darmstadt and grew into a general
SI/PI check for KiCad boards.

Copyright © 2026 David Riehl and kisi contributors. Licence: GPL-3.0-only (`LICENSE`).
