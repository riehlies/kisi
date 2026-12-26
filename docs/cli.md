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
                                                          [--tree tree.json] [--pdn RAIL [--pdn-from REF (noise source of the filters: an IC)]]
  thermal          temperature estimate from the power analysis: board temperature per layer, hot
                   spots, junction temperature per part (PI_THERMAL or package defaults), copper
                   temperature and IR drop at temperature per rail
                   [--tree tree.json] [--ambient °C (25)] [--h W/m²K per side] [--airflow m/s] [--vertical]
  report           write analysis/kisi.json next to the board   [--out FILE]
  export           a lane or a whole bus for circuit and RF simulators: SPICE subcircuits (RLGC
                   ladders, kisi's via model, parts, stubs; pairs coupled) with test benches for
                   ngspice, Xyce and LTspice, Touchstone (.s2p/.s4p, a bus as one N-port with port
                   map) and a KiCad project with the profile's linear ends; for the link simulator
                   PyBERT a Touchstone file and a configuration
                   --lane NAME | --bus NAME
                   [--format lib,spice,xyce,ltspice,touchstone,kicad (default all these; lib: the
                   subcircuits alone, spice: with the ngspice decks) and pybert (only on request)]
                   [--pybert-ends cascade|config (the pins' capacitances in PyBERT's Touchstone
                   file, with all reflections, default; or in its configuration, for IBIS models)]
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
  parasitics       quasi-static R, L, C of a small board window (estimates; not in the viewer)
                   --loop REF,REF[,REF…] (R and L of the current loop through these parts) |
                   --net NET… (capacitance of a net's copper) | [--pad REF.PAD]… [--port PLUS,MINUS]…
                   [--reference-pad REF.PAD] [--bounds XMIN,YMIN,XMAX,YMAX (mm; default: chosen from
                   the terminals)] [--stage geometry|es|ms|mqs|eqs|export (default: ms with --loop,
                   mqs with --frequencies too, es with --net, else geometry:
                   the window's copper; es: capacitance matrix of the pads; ms: R and L at DC between
                   the ports; mqs: R(f), L(f); eqs (experimental): admittance with laminate loss;
                   export: a SPICE subcircuit or a FasterCap deck)] [--frequencies HZ,… (mqs, eqs, mqs-spice)]
                   [--accuracy fast|standard|fine (default standard)] [--boundary open|grounded
                   (default open)] [--format spice|mqs-spice|fastercap|fastercap-layered] [--out PATH]
                   expert (docs/cli.md): [--cell-mm MM] [--raster-levels 0-6] [--air-mm MM]
                   [--refine-xy 0-4] [--check-convergence] [--adaptive PERCENT]
                   [--plating-um UM] [--filaments N]
                   [--width-filaments N] [--surface-filaments] [--separate-filaments]
                   [--filament-axis x|y] [--length-filaments N] [--edge-filaments] [--via-filaments N]
                   [--port-contact point|area] [--volume-inductance] [--via-contact centre|annulus]
                   [--mqs-solver dense|compressed|fasterhenry] [--mqs-far-angle RATIO]
                   [--mqs-current-port N] [--mqs-reference FILE] [--electric-solver
                   finite-volume|fastercap] [--other-nets connected|floating] [--sigma-sm S_PER_M] [--eqs-at HZ] [--workers N]
                   [--ram-budget-mib MIB]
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
--supply RAIL=ID (power, thermal, report, gaps; repeatable): which source feeds a rail that has
alternatives, e.g. VSYS=D1 for USB or battery; VSYS=D1+D2: both. Without a choice the one with the
highest voltage at the rail, with a warning; "supply" in <board>.kisi.json chooses for every run.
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
in the ground return (`ground_return`: `max_offset_mv` against the supply input), `losses` (heat per
part, copper loss per rail and layer) and `flow` (power from the inputs through the regulators to the loads).
`--pdn RAIL` adds the impedance Z(f) of one rail against its target. Regulators flagged `efficiency_estimate` use
kisi's default of 85 %; `efficiency_from_curve`: read from an `eff=` curve at this load, with an
`efficiency_note` where the load lies outside it. A pass element whose resistance comes from `PI_SERIES` shows
`r_ohm` and `r_from`. `balance.ratings` (where a limit is given): per limit `ref`, `element`, `key` (`ilim`, `isw`,
`irated`, `isat`, `irms`, `p`), `limit`, `value` (A or W), `status` (`ok`, `note`: a bead above 20 % of its rated
current, `over`: also a warning, `not checked`) and `text`; where the inductor's ripple
is in the value also `basis` (`peak`, `rms`) and `ripple_a` (peak to peak). Elements that feed one rail together
have their `share` of its current and a `share_note` (by conductance, by rated current or equally, with
"(estimate)" where it is one). `supply` (only with such rails): per rail with alternative sources the one in use
(`active`), who chose it (`chosen_by`: `kisi.json`, `command line` or the default, the highest voltage) and the
`alternatives` with their voltage; the others are in the balance with `off` and without current or loss
([Alternative sources](#alternative-sources)). `pdn.per_ic.regulator_models` gives each regulator
output as modelled: `zout_ohm`, `lout_nh`, and whether each is an estimate.

`pdn.per_ic.series_parts[]` are the parts between the domain's nets as modelled; a bead's `lp_nh`, `rp_ohm` and
`z_100mhz_ohm` hold at its DC current. Its `dc_bias`: `current_a` (null: not known), `rated_a`, `current_per_rated`,
`z_100mhz_without_ohm`, `z_100mhz_band_ohm`, `source` (`PI_SERIES z100@`, `curve` – kisi's, with `estimate: true` – or
`none`: not derated) and a `note`. `ics[]` has the highest Z(f) up to the target's upper end, `z_peak_ohm`, and without DC
bias `z_peak_without_dc_bias_ohm`.
`pdn.per_ic.filters[]`: per net behind series parts (`to_net`, `series_parts`) from the nearest regulator or, with
`--pdn-from`, from another IC (`from`, `from_net`, `from_kind`), in full for one IC, `to`: the one whose Z(f) is highest
against its target (`target_ohm`; `peak`: `hz`, `z22_ohm`). `other_ics[]`: the same net's other ICs with their target and
peak. `rows[]` at the decades from 10 kHz to 100 MHz and at the regulator's `fsw=` with two harmonics (`at`): `z22_ohm` (the
IC's own impedance), `isolation_db` (how much smaller a noise voltage at `from` arrives at the IC) and `isolation_back_db`
(from the IC at `from`; below 0 dB the filter amplifies), `z11_ohm` and `z21_ohm` (transfer impedance, = z12);
`z21_below_floor`: the model gave less than a real board reaches, the guide floor stands there and the isolations are
upper bounds; where derated beads move them, `z22_band_ohm`, `z21_band_ohm`, `isolation_band_db`,
`isolation_back_band_db` and `without_dc_bias`. `lowest_isolation` where `isolation_db` falls below 0 dB; `notes`;
nothing above `filters_valid_to_hz` is believable
([models](models.md#power)).

`rails[].voltage` is the source voltage a rail is solved from: the regulator's output, or for a rail behind a pass
element the DC voltage at the element's input pads minus I·R (rails are solved parents first,
[models](models.md#power)). `supply_paths` (with a power tree): `loads[]` – per load `ref`, `rail`, `current_a`,
`source` (the regulator or input at the head of its path) and `v_source`, `v_pins` (the worst DC voltage at its
pins over the whole path), `drop_mv` and `parts` (in path order: `copper` – a rail's drop from its source to the
next part, `pass` – a pass element's I·R; each `name` and `drop_mv`); `elements[]` – per regulator and pass
element its input `rail`, `v_rail` (the tree's voltage), `v_pins` (at its input pads) and, for an LDO,
`headroom_v` (input at the pads minus output) with the verdict `headroom`: `ok`, `too little` (a warning, with
`shortfall_v`) or `no dropout data`; `dropout_v` is the dropout at this load (`PI_REG` `dropout=`, scaled linearly).
`drop_mv` and `v_pins` are without the ground return; `drop_incl_ground_mv` adds the ground between the regulator (or
input) that sets the voltage and the load ([models](models.md#power)), null for a part without ground pads. A rail that several sources feed together lists
them in `rails[].sources` (`ref`, `current_a`, `tree_a`: its current in the power tree, `v`: the voltage at its pads),
with a `split_note` where the copper changes the split.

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
project with the interface profile's linear ends. `--format` chooses the files (comma-separated, default all of these; `pybert` below):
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

**PyBERT** (`--format pybert`, only on request, not part of `all`): a Touchstone file in PyBERT's port order and a ready
configuration for the link simulator PyBERT 11.2.0 – on PyPI the package `PipBERT`; the one named `PyBERT` is another project.

```sh
kisi export board.kicad_pcb --lane PCIe_PET1_P --format pybert --out pet1
pip install "PipBERT==11.2.0"                       # Python 3.10 to 3.13
cd pet1 && pybert sim PCIe_PET1_P_pybert.yaml        # or pybert -c …; without a display QT_QPA_PLATFORM=offscreen
```

`<lane>_pybert.yaml` has the bit rate, a matched source and load and every equaliser off, which compares with
kisi's eye; for PCIe and USB 3.2 `<lane>_pybert_eq.yaml` adds equaliser **start values** from public documents (named in
the file; `data/pybert.json`) – not a device's setting, and made for long channels. Other interfaces have none, and the
file says so. Noise and jitter are 0: set those of your devices. Refused, with the reason: the PCIe reference clock,
1000BASE-T and bit rates below 0.1 Gbit/s; next to other formats the lane's other files are written and
`pybert.not_written` has the reason. PyBERT's files have their own frequency grid, whatever `--fmin` and `--fmax` are. Run
PyBERT in the lane's folder: it looks for the Touchstone file in the working directory. The JSON has the values under
`lanes[].pybert`.

The ends of the interface profile are in the Touchstone file `<lane>_pybert_pins.s4p` (the board channel with the pin
capacitances and the source's resistance in cascade), not in `cout` and `cin`: PyBERT ignores S11 and S22 of a file, so a
capacitance in its configuration loses its reflections with the channel (on a ThunderScope PCIe lane 2.7 dB at Nyquist, an
eye of 0.63 instead of 0.51 of the swing). `<lane>_pybert_board.s4p` is the board channel alone. `--pybert-ends config` writes
only that one, with the ends in the configuration (`rs`, `cout`, `rin`, `cin`). Use it with IBIS or IBIS-AMI models in PyBERT –
they bring their own capacitance and resistance, so a file that has the pins already would count them twice – and to change
the capacitances in PyBERT's window; PyBERT then leaves out those reflections. [Models and limits](models.md#channel-export).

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
Quasi-static R, L and C of a small rectangular window of the board, for circuit simulation of the copper around a
few parts – a switching loop, a guarded high-impedance node, a filter section (CLI only, not in the viewer). Every
result is an estimate (`estimated: true`) with an `accuracy` block: typical deviations by quantity and accuracy
preset from the validation ([Models and limits](models.md#parasitic-extraction)). The window is meant for a few millimetres up to about
20 mm: the copper raster has at most 400 000 cells over all layers, and the window must be well below a tenth of
the wavelength at the highest frequency (else a warning). It is not a full-board or full-wave solver.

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

**Parts and nets.** `--loop A,B` finds the two nets both parts are on and makes a port along each, between the pads
nearest to each other: out over the supply, back over the ground. With three or more parts, neighbours in the list
(and the last with the first) share one net each. `loop` in the result is the loop's R and L – the current through all
ports in series, without the parts that close it. `--net NET` makes every piece of the net's copper that has a pad an
electrode, takes the nearest ground pad as the reference unless `--reference-pad` names one, and lists the capacitance
to every other net (`couplings`). `window` in the result
says which pads were taken and which others there were (`other_pads_on_the_net`); choose differently with `--port`
and `--pad`. Where the choice is not clear, kisi stops and says why.

**The window.** Without `--bounds`, kisi chooses it from the terminals:
* For capacitance: the electrodes' whole copper, followed through tracks, vias, pads and zones, and around it twice its
  distance to the nearest plane, at least 1 and at most 3 mm (3 mm on a two-layer board of usual thickness). The raster
  follows the copper too: its lines lie on the longest edges, with a whole number of cells across the narrowest track
  or pad (8 of the finest, fewer where the grid gets too large and at `--accuracy fast`). Of copper too large for a window (24 mm) only the part within 4 mm of the pad is taken, with a warning.
* For R and L: it starts 1 mm around the ports' pads and doubles that margin until a fast solution at DC changes by
  less than 5 % (for `--loop` the loop's R and L, else every port's own). The smaller of the last two windows is used;
  `window.change_at_twice_the_margin` is its measured error, `window.steps` lists every step. If 24 mm is reached
  first, or a larger window is beyond the budget of the high-frequency solution, `window.settled` is false and a warning
  names the error.

The search takes a few seconds to half a minute; to repeat a run, pass `model.bounds_mm` as `--bounds`.

**What a window cuts is missing.** Copper outside the window does not exist for the solve: where the window cuts a
plane, a pour or a track of an electrode's net or of a net that carries port current, the result is that of the
copper inside it, and a larger window gives another one (the result warns and names the nets). On the board
windows of the validation, 0.5 mm more on each side moved the capacitance of a cut node by 8–89 % (40-fold where
the node's plane came into the window) and the DC resistance of a cut ground return by 13–38 %; nodes and paths
wholly inside the window moved by less than 1 %. With `--bounds`, draw the window around the whole node or current
path where that matters, or read the result as that of the window.

**Terminals.** `--pad REF.PAD` makes the copper island under a pad an electrode of the capacitance matrix (several
pads on one island share a row); `--reference-pad REF.PAD` adds one more,
named as the circuit's reference. `--port PLUS,MINUS` is a galvanic pair: current enters at the first pad and
leaves at the second, on one copper island. A loop closed by parts outside the window (a capacitor, a switch) is
given as several ports along it – the forward and the return path – and the parts close it in the circuit.

**The other nets.** Where kisi chooses the window or the electrodes, every other net in the window counts as connected: it
is held at 0 V (quiet), pieces of a net that the window separates belong together, and `couplings` lists per electrode
its whole capacitance (`c_total_f`), the capacitance to each net, the strongest first with its share, and to the
environment. In a SPICE export these nets are part of the pin `env`; name a net with `--net` to give it a pin of its
own. Only copper without a net floats. A small neighbour on a high impedance follows the node instead of staying quiet:
then its coupling loads the node less than listed. With `--bounds` and `--pad` given by hand, other copper floats, as in
0.3.5; `--other-nets connected|floating` chooses either way.

**Stages** (`--stage`):

| Stage | Result |
|---|---|
| `geometry` | `region`: the tracks, vias, pads and zones in the window (zones clipped to it, `extends_outside_window` on what crosses its edge) and the pads found for the terminals. No solve. |
| `es` | `c_maxwell_f` (Maxwell capacitance matrix, F, rows in the order of `electrodes`) and `c_to_environment_f` (each row's sum: the capacitance to the far field or the box) |
| `ms` | `r_dc_ohm`, `l_dc_h`: resistance and inductance matrices of the ports at DC (port order as given) |
| `mqs` | `z_rl_ohm`: per frequency of `--frequencies` the port impedance matrix R(f) + jωL(f) |
| `eqs` | **experimental:** `y_e_s`: per frequency the electrodes' admittance matrix with the laminate's loss tangent and `--sigma-sm`. Not checked against an independent solver, on a coarser grid than `es` and for small windows only ([limits](models.md#parasitic-extraction)) |
| `export` | `--format spice` (default): a SPICE subcircuit `kisi_parasitics` with the capacitance matrix of the pads and the R–L network of the ports at DC, pins in `pin_order` (the last, `env`, is the far field); `mqs-spice`: the ports' R(f), L(f) over `--frequencies` as a reduced passive R–L network, checked against the full solution (`model.mqs_reduction.verification`); `fastercap` / `fastercap-layered`: the electric geometry as a FasterCap deck (homogeneous air, or with the dielectric interfaces). `--out PATH` writes the file (a folder for `fastercap-layered`), else it is in `netlist` / `files`. |

Complex numbers are `[re, im]`; matrices are rows of columns. `model` says how the result was computed (raster
cell, copper cells, islands, electric grid and boundary, filaments, solver, contacts) and `warnings` what limits
it. `stackup_used` as in the other commands.

**Accuracy.** `--accuracy fast|standard|fine` (default `standard`) chooses the raster cell, its local refinement
(of the electric grid at copper edges, of the magnetic raster along the ports' copper) and the filaments of the
magnetic solve together; `fine` takes several times
longer. `--boundary open` (default) puts the window in open space (graded air around it, a Robin condition at the
outer faces); `--boundary grounded` encloses it in a grounded box a little larger than the window, which takes
most of the fringing field: small couplings (below a tenth of the self capacitance) then come out far too low, and
the result warns. AC resistance needs filaments finer than the skin depth: they are graded from it at the highest
frequency, `accuracy.r_ac.resolved_to_hz` is the frequency up to which they resolve it, and above it the result warns
that R(f) is too low.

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

#### Expert options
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

### `gaps`
Missing or default data: each gap has `id`, `priority` (high, medium, low), `area`, `issue`, `affects`, `views`
(the analysis categories it matters for: impedance, channel, power – the temperature estimate is part of power),
`where_to_find`, `write` (where it goes in `<board>.kisi.json`, with an example) and `items` (layers, classes,
parts with their MPN; `"dismissable": true` on items found only by a name; items of gaps that mix categories
carry their own `views` – a dielectric with only a default tanδ matters for the channel, not the impedance – and
the gap's `views` are then those of its items; capacitors in `cap-ratings` carry their `package` and, where the
part's own fields give part of the rating – a dielectric without a rated voltage –, a `suggest`ed PI_CAP value; ICs in
`ic-loads` list the `rails` without a load entry, `partial` where others have one). `supply` lists every rail with
alternative sources, the `active` one and who chose it (`chosen_by`). `views` in the result says per
category whether there is anything to check (`applicable`, `why`) and its `state`: `ready` (no open high or medium
gap), `open`, or `nothing to check`. `--for impedance|channel|power` keeps the gaps of one category.
`dismissed` lists the items left out because `gaps.dismissed` in kisi.json dismisses them, with the reason (and
`not_applied` for items that are not reported). See [Preparing a board](preparing-a-board.md#the-gap-list). Fast,
no field solver.

### `config-check`
Checks `<board>.kisi.json` against the board: format, ranges, references, sources, field syntax kisi cannot read,
names – nets and parts (`in=`, `out=`, `@`) the board does not have, a net name that fits several nets –, variants and
the files they name, dismissed gaps. Warnings do not stop anything: a load or a regulator on a rail on which its part
has no pad (it counts in the budget, not in the IR drop), an unknown top-level key. Prints `ok`, `errors`, `warnings`, the number of entries, and
`messages` – every error and warning with the categories (`views`) of the entry it is about.

### `config-template`
A `<board>.kisi.json` skeleton with this board's dielectric indices, net classes and suggested assembly variants
(from forks where all alternative parts are fitted). Keep only the entries you fill in: as written, every entry is an
error in `config-check` until it has a value and a source.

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
The interface profiles (`kisi profiles`), or one in full (`kisi profiles pcie3`). No board needed. `tx.swing_mv` is the
peak-to-peak swing at the receiver: a pair's differential peak-to-peak voltage (twice \|VOD\|), a single-ended line's high
minus low. The exported test benches drive ± half of it (`bench_ends.amplitude_v`).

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
| `--supply RAIL=ID` | `power`, `thermal`, `report`, `gaps` | which source feeds a rail that has alternatives (repeatable): `VSYS=D1`, or `VSYS=D1+D2` for several together ([Alternative sources](#alternative-sources)) |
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
| `--pdn-from REF` | `power` | with `--pdn`: the IC taken as the noise source of the filters (default: the nearest regulator) |
| `--ambient °C` | `thermal` | ambient temperature (default 25) |
| `--airflow m/s` | `thermal` | forced air flow over the board |
| `--vertical` | `thermal` | the board stands vertically (natural convection) |
| `--h W/m²K` | `thermal` | surface coefficient per side instead of the convection correlations |
| `--via-cavity` | `net`, `check`, `report` | experimental: the via models' plane pairs as finite cavities (board edges, stitching vias, decoupling capacitors – estimated parasitics); slower |
| `--via-returns` | `net`, `check`, `report` | experimental: return groups per plane pair in the via models (a return via shorts only the pairs it joins; capacitors close supply/ground pairs) |
| `--out FILE` | `report`, `export`, `parasitics` | where to write the report (default `analysis/kisi.json` next to the board), the export's folder (default `analysis/export/<name>`) or the parasitics export |
| `--lane NAME` | `export` | the lane to export (a net of it) |
| `--bus NAME` | `export` | the bus to export, all its lanes (as `kisi interfaces` names it) |
| `--format LIST` | `export`, `parasitics` | `export`: `lib`, `spice`, `xyce`, `ltspice`, `touchstone`, `kicad` (comma-separated; default all); `parasitics`: `spice`, `mqs-spice`, `fastercap`, `fastercap-layered` |
| `--bounds`, `--pad`, … | `parasitics` | the options of [`parasitics`](#parasitics) |
| `--fmax GHZ` | `export` | top frequency of the compact model's cells (or the ladders) and the Touchstone grid (default 25 GHz, at least 1.25 × the bit rate); `profile`: 5 × Nyquist of the lane's profile or 0.5 / t_r of its edge, the higher |
| `--fmin GHZ` | `export` | start and step of the frequency grid (default f max / 500) |
| `--pybert-ends cascade\|config` | `export` | with `--format pybert`: the profile's ends in the Touchstone file (default) or in PyBERT's configuration |
| `--kicad-style STYLE` | `export` | `detailed` (one symbol per element, default) or `compact` (the lane as one symbol) |
| `--model MODEL` | `export` | line sections as `compact` (lossless-line cells: LC lines with the fitted losses lumped once per cell, default) or `ladder` (RLGC ladders) |
| `--corners` | `export` | also the low- and high-impedance tolerance corners (folders `zlo/`, `zhi/`); turns the option "fab stackups & tolerances" on ([export](#export)) |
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

## Alternative sources
A rail with several sources – USB or battery through diodes or load switches, a buck or an LDO, two supply inputs –
is fed by one of them, the others are off: no current, no loss, no quiescent current. `--supply VSYS=D1` (over
`"supply": {"VSYS": "D1"}` in `<board>.kisi.json`) names the element: its id, as in `balance.elements`; the rail in
the board's spelling or its last part. `D1+D2` lets several feed together, each as far as
its voltage and resistance allow. Without a choice the source with the
highest voltage at the rail feeds it (the first of equals), `power` and `thermal` warn and name the alternatives, and `gaps` reports
`supply-choice`. Run the supply cases one after the other to compare them:

```sh
node kisi.mjs power board.kicad_pcb --supply VSYS=D1    # USB
node kisi.mjs power board.kicad_pcb --supply VSYS=D2    # battery
```

An assembly variant acts first: a source that is not fitted is no alternative. An unknown rail or element is a
warning, in `config-check` an error. What shares the current instead: [models](models.md#power).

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

`parasitics` uses the same number of threads within one solution, in the native build and in `kisi.mjs` (Node
workers on one shared memory): per electrode for capacitance, over the pairs of current filaments for R and L. The
result does not depend on their number; two threads take 5–15 % more memory than one.

## Exit codes
`0` success; `1` an error (unknown command or option, unreadable file, a lane command without a chosen variant),
with `{"error": …}` on stdout; the native `kisi` without arguments prints the help to stderr and exits with `2`.
