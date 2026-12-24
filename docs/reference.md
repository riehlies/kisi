# Field and `kisi.json` reference

Everything kisi reads besides the copper: names and fields in the KiCad project, the board configuration
`<board>.kisi.json`, and the other files the CLI and the viewer accept. How to fill these in step by step is in
[Preparing a board](preparing-a-board.md); the commands are in the [CLI reference](cli.md).

## What kisi reads from the KiCad project
- **Board file** `.kicad_pcb` (KiCad 6 to 10): copper, zones, vias, footprints with their fields, the
  stackup, DNP and "exclude from BOM" attributes, the sheet of every part and – KiCad 10 – the assembly variants
  (variant list and per-part overrides: DNP, BOM, field values). kisi never writes into KiCad files.
  - **KiCad 5 and older** are refused – a file version before 20211014 (the version KiCad 6.0 writes) or
    footprints written as `(module …)` – with one message in the CLI, the Node CLI, the viewer and the KiCad
    plugin: *This board file is from KiCad 5 or older (version N). kisi supports KiCad 6 and newer: open it in
    KiCad 6 or newer and save it.* The pre-releases of KiCad 6 (5.99) count as KiCad 5 here.
  - **Copper layers** are those of the board's layer list (`(layers …)`), in the order of the stackup. A stackup
    that lists the layer stack more than once (seen in KiCad 8 and 10 files) is read up to the first repeated
    layer; a stackup copper layer the board does not have is left out (the dielectrics around it merged); when
    the stackup lacks one of the board's copper layers, kisi uses its default stackup. Each case is a warning in
    `kisi overview` (`warnings`) and in the viewer.
  - **Board outline** (for `thermal`): the Edge.Cuts drawings on the board and in footprints – lines, arcs,
    rectangles, circles, polygons, curves – joined where their ends meet (within 0.01 mm, then 0.1 mm with a
    warning); a drawing repeated exactly is ignored. Nested loops are cut-outs, and a board inside a cut-out (a
    panel's frame) counts again. Several separate outlines – a panel, or boards drawn side by side – are computed
    together as one board area (warning); heat crosses between them only where they touch. Where the loops enclose
    no area or leave copper outside, the bounding box of the copper is the board (warning).
- **Project file** `.kicad_pro` next to the board (same stem): the net classes and which nets belong to them.
  Without it, no net class has a target impedance unless `<board>.kisi.json` gives one.

### Target impedance from net class names
Without a target in `<board>.kisi.json`, kisi reads one from the class name. A number between 20 and 200 counts
when
- a unit follows it: `Z`, `R`, `Ohm` or `Ω` – `50Z`, `FE_50Z_INPUT`, `USB_90R`, `Diff100ohm`;
- a prefix stands right before it (one `_`, `-`, `=` or space between allowed): single-ended `SE`, `S`, `ZSE`,
  `ZS`, `ZSINGLE`, `SINGLE` – `SE50`, `SE_50`, `S50`, `ZSINGLE=50`; differential `DIFF`, `DIF`, `DE`, `ZD`,
  `ZDIFF` – `Diff_100`, `diff90`, `ZDIFF=100`; or `Z` – `Z85_PCIe`. Prefixes of one or two letters must
  stand alone (`S50`, not `BUS50`);
- or, with neither, a kind word follows it: `100_DIFF`, `50_SE`.

With a unit or a `Z` prefix the target is differential when the name contains `Diff` or `DP` (`90Z_Diff`,
`FE_100Z_Diff`), or when it is 80 Ω or more and the name contains `USB`, `LVDS` or `PCI`. A name with a
single-ended and a differential value, such as `SE55DE100`, gives the differential target (100 Ω, what the
pairs are judged on) and names the single-ended value in the source; two different values of one kind
(`SE50_SE60`) give no target. Such targets show "class name" as their source (in `kisi overview` and the
viewer's class list): what the designer named the class, not an estimate. Without a number, interface keywords
give an assumed target, marked "interface assumption":

| Keyword in the class name | Target |
|---|---|
| `USB` | 90 Ω differential |
| `PCIE`, `PCI_E` | 85 Ω differential |
| `LVDS`, `HDMI`, `TMDS`, `SATA`, `MDI`, `ETH` | 100 Ω differential |
| `RF` | 50 Ω single-ended |

The prefixes, units, keywords and their values are in `data/netclass_names.json` (with sources); boards that
use other names can be added there. A class only gets a target for nets that belong to it: kisi reads the
assignments of the project file (`netclass_assignments`, `netclass_patterns`); a class whose nets are assigned
only in the schematic stays empty for kisi – `net_classes.<class>.nets` in `<board>.kisi.json` fills it.

`net_classes` in `<board>.kisi.json` gives or overrides the target of an existing class. With `nets` it also gives
nets to a class – names or patterns with `*` and `?`, matched against the full net name and its last part, like
KiCad's net class patterns – and defines the class if the project has none of that name: nets that sit in
"Default" get a target without a change in KiCad, e.g.
`"QSPI": {"nets": ["*QSPI_*"], "target_ohm": 50, "diff": false, "profile": "se50", "source": {…}}`. `config-check`
reports a pattern that matches no net and a net given to two classes.

### Interface profile
The channel check judges every lane against an interface profile (transmitter, receiver, limits) from
`data/interfaces.json`. kisi assigns one automatically – by net name first, then by class name, the first
matching rule of the file; a profile with `context` rules (the DDR3 ones: `DDR3` in the sheet path, net or class
name; DDR4 address/command: `DDR`, `DRAM` or `MEM`) only where its context matches, so that `/FPGA-DDR3L/A0` is
DDR3 address/command (`ddr3_ca`) and an address bus `/CPU/A0` no memory line at all – unless `net_classes.<class>.profile` in `<board>.kisi.json`, the viewer's choice or
`--class CLASS=PROFILE` sets one. `kisi profiles` lists the profiles; every value in the file carries its source
(standard, vendor guideline, or a kisi guide value).

### Part numbers
Where the Value field does not show the part number (`100n`, a manufacturer name), kisi takes the first non-empty
MPN field – `MPN`, `Manufacturer Part Number`, `MFR PN`, `Mfg Part Number`, … (case, spaces and punctuation
ignored) – and shows it in `kisi gaps`, `kisi interfaces` and the power tree, so that the datasheet can be found.

### Supply rails
A net is a supply rail when its name carries a voltage (`+3V3`, `1V8`, `-5V`; not signal names such as
`PG_1V0`), when a power field names it, or – for `kisi gaps` – when its name or a pin name on it looks like a
supply (`VBUS`, `VSYS`, `VBAT`, `VCC…`, `VDD…`, `VIN…`, `VIO`, …). A rail without a voltage in its name needs one:
`NAME@<V>V` in a `PI_REG` entry (below).

## Footprint fields
Fields on the symbol, copied to the footprint by "Update PCB from schematic" – or written into
`<board>.kisi.json` (`fields`, below) when the KiCad files should stay untouched. Field names are not
case-sensitive. The power fields of a part that is not fitted (DNP, or left out by the assembly variant) are not
used: it feeds, passes and draws nothing. A warning names them.

| Field | Example | Meaning |
|---|---|---|
| `PI_REG` | `+12V input` | supply input (a connector): source of the power tree and of the IR drop |
| | `+12V > +5V buck 90% 3A out=L3` | switching regulator: efficiency, rated output current, the part that carries the output |
| | `+12V > +3V3 buck eff=78%@20mA,91%@0.5A,88%@2A 3A ilim=4A` | efficiency as a curve over the load, output current limit |
| | `+5V > +1V8 buck 88% 2A fsw=2.4MHz isw=2.7A out=L1` | switching frequency and the switch's current limit, for the inductor's peak current |
| | `+5V > +3V3 ldo iq=2mA 1A dropout=0.25V` | linear regulator with its quiescent (ground) current and its dropout voltage at the rated current |
| | `+5V > +3V3 ldo 1A zout=5m lout=50n` | output resistance (Ω) and inductance (H) of a regulator for the PDN |
| | `+3V3 > +3V3A pass r=0.05` | ferrite, 0 Ω link, load switch or shunt with its series resistance (Ω): its output rail takes the input's voltage minus I·R. Without `r=` the part's `PI_SERIES`; with neither 0 Ω and a warning (`r=0`: meant) |
| | `+5V > VCORE@0.9V buck 85% id=U4A` | rail without a voltage in its name; one IC with several channels: entries separated by `;`, each with its own `id=` |
| | `+3V3 > "/Sensors/IMU VDD" pass r=0.5` | net name with spaces (hierarchical name) in double quotes, also `"/Power/VDD CORE"@0.9V` |
| `PI_LOAD` | `+1V0=2.5A, +1V8=300mA` or `+1V0=2W` | load current (or power) per rail; a plain number is A. `+1V8=0A`: no current there (a pin that only monitors the rail) |
| | `+5V=60mA@L32/L33` | current that enters the board at other parts' pads (e.g. the inductors of an output stage); the IC still returns it into ground |
| | `"/Sensors/IMU VDD"=0.9mA` | net name with spaces in double quotes |
| `PI_SOURCE` | `+3V3` or `+3V3=3.3V` | source pads for the IR drop when there is no regulator chain (several separated by `,` or `;`) |
| `PI_CAP` | `esr=5m esl=0.45n rated=6.3V X5R c@3.3V=2.1u` | decoupling capacitor data for the PDN from its datasheet; replaces the package estimates and the DC-bias curve |
| `PI_SERIES` | `z100=600 rdc=0.15 irated=1A z100@0.5A=80` · `l=2.2u dcr=50m isat=3.2A irms=2.5A` · `r=10m p=0.25W` | ferrite bead, inductor or resistor in a supply path: its model for the PDN per IC (replaces the typical values), the DC resistance of its `pass` stage, and its ratings |
| `PI_TARGET` | `VCCINT=10m fmax=50M` or `15mOhm` | target impedance of an IC for a rail and the band it applies to (default: from the IC's own current step) |
| `PI_THERMAL` | `theta_jb=17.4 theta_jc=53.6 psi_jt=1.1 tj_max=125` | thermal data from the datasheet's Thermal Information table (K/W, °C) for the temperature estimate |

### `PI_REG` in detail
One entry per regulator channel: `INPUT > OUTPUT kind [values]`, or `OUTPUT input` for a supply input. `>` may
also be written `->` or `→`.
- **kind:** `input`, `buck`, `boost`, `buck-boost`, `sepic`, `inverter`, `ldo`, `pass`. Without a kind, an entry
  with an input rail is a `buck`, one without is an `input`; a D, FB, R, F, Q or L without one gets a hint, as it is
  probably a `pass`.
- **values:** efficiency `90%` (or `eff=0.9`) – without one, a switching regulator gets kisi's default of 85 %,
  marked as an estimate everywhere; rated output current `3A`, `500mA` (or `imax=`); `iq=1mA` quiescent current
  drawn from the input; `r=10m` series resistance of a pass element (Ω) – it passes its output current through and
  drops I·R ([supply path](models.md#power)). Without `r=` the stage takes the DC resistance of the part's
  `PI_SERIES` (`r=`, `rdc=`, `dcr=`), so the value stands in one place; an `r=` wins in the power tree and the IR
  drop, the PDN takes `PI_SERIES` first, and two different values are a warning. `out=L3` / `in=…` the part whose pads
  carry the output / input current (an inductor or diode), if not the regulator itself; `id=U4A` a unique id when
  one part has several channels; `part=…` a part name for the lists.
- **efficiency curve:** `eff=78%@20mA,91%@0.5A,88%@2A` – efficiency at output currents, without spaces and with a
  decimal point; interpolated in log I, the end values held outside the curve (the result says so). A datasheet's
  curve usually includes the quiescent current: leave `iq=` out then.
- **limits:** `ilim=4A` the output current limit, checked against the tree's output current. `dropout=0.25V` (LDO)
  the dropout voltage at the rated output current; kisi scales it linearly with the load – an approximation – and
  compares it with the headroom at the input pads. Without a rated current it is not scaled.
- **inductor current** (buck, boost): `fsw=2.4MHz` the switching frequency and `isw=2.7A` the current limit of the
  switch (the datasheet's minimum). With `out=` (buck) or `in=` (boost) naming the inductor and its `PI_SERIES l=`,
  kisi adds the ripple: the peak goes against `isw=` and the inductor's `isat=`, the RMS value against `irms=` and
  `p=` ([how](models.md#power)). Without them `isat=` and `irms=` are compared with the DC current.
- **PDN:** `zout=5m` (Ω) and `lout=50n` (H), the series R and L of the regulator's output; each one not given stays
  at kisi's default of 2 mΩ and 20 nH, marked as an estimate.
- **voltages:** from the net name (`+3V3`, `1V8`, `-5V`), else `NAME@<V>V` (`VCORE@0.9V`, `VCORE@900mV`) wherever the rail appears. A `-` is a sign
  only at the start of the name's last part: `-5V` and `/PWR/-5V` are negative, `USB-5V` is +5 V. A rail is one net
  in every spelling (`VCORE`, `/P/VCORE`); two different voltages for it are a warning, the one of the entry that
  feeds the rail is used. Alternative sources of one rail may give it different voltages (`VUSB > VSYS@5V buck …`,
  `VBAT > VSYS@3.8V pass`): the one in use counts ([`supply`](#supply)).

### `PI_CAP`, `PI_SERIES`, `PI_TARGET`, `PI_THERMAL` keys
| Field | Keys |
|---|---|
| `PI_CAP` | `c=` capacitance, `esr=`, `esl=`, `rated=` (also `v=`, `vr=`) rated voltage, `c@<V>=` capacitance at a DC bias (several allowed), a dielectric word (`X5R`, `X7R`, `C0G`, …) |
| `PI_SERIES` | `r=` (also `dcr=`, `rdc=`) DC resistance, `l=` inductance, `z100=` bead impedance at 100 MHz, `z100@<A>=` the same at a DC current (several allowed; before kisi's curve over `irated=`, [models](models.md#power)), or the parallel model `rp=`, `lp=`, `cp=`; ratings, checked against the power tree's DC current (an inductor's `isat=`, `irms=` and `p=` with its ripple where `fsw=` is given): `irated=` rated, `isat=` saturation, `irms=` RMS current (A), `p=` power rating (W, against I²R) |
| `PI_TARGET` | `RAIL=<Ω>` per rail (several separated by `;` or `,`), or a bare value for any rail; `fmax=` upper end of the band (default 100 MHz), after a space or a comma. A rail the board does not have, or on which the part has no pad, is reported and kisi's own target stands |
| `PI_THERMAL` | `theta_jb=`, `theta_jc=` (JEDEC two-resistor model; `theta_jc=` alone counts too, with the package's default θJB – an estimate, named in `data_source`), `psi_jb=` when there is no θJB (`theta_jc=` is not used with it), `psi_jt=` for the case top, `theta_ja=` only as a fallback (it describes the JEDEC test board; kisi combines it with the package's default θJB and the temperature of this board, an estimate), `tj_max=`, `p=0.2W` the heat that stays in the part (replaces the power tree's value, e.g. for a connector that passes power on) |

Values take SI prefixes (`5m`, `0.45n`, `2.2u`, `50M`); resistances also `4R7`, `2k2`, `4M7`, `10mR`, `1m5`: `M` is mega,
`m` is milli – in the Value field of a resistor too. A decimal comma reads as a point (`+5V=1,5A`), except in an
efficiency curve. A value that is no number or out of its range (an efficiency above 100 %, a negative current or
resistance, …) is ignored: a warning names the part, the field, the text and what is used instead, and
`kisi config-check` counts it as an error.

### Capacitor ratings from the parts' fields
The DC-bias derating of a class II capacitor (X5R, X7R, …) needs its rated voltage. Many libraries carry it, and
the dielectric, in fields of their own; kisi reads these, so such capacitors need no `PI_CAP`. Each of the two
values comes from the first of:
1. `PI_CAP` (`rated=`, a dielectric word) – a `PI_CAP` in `<board>.kisi.json` replaces one in the board file;
2. a rating field of the part, in this order – rated voltage: `Voltage Rating`, `Rated Voltage`, `Voltage Rated`,
   `Voltage - Rated`, `Voltage Rating DC`, `Rated Voltage DC`, `Voltage`, `Characteristic`; dielectric:
   `Dielectric`, `Dielectric Material`, `Dielectric Type`, `Temperature Coefficient`, `Temp Coefficient`, `Tempco`,
   `TC`, `Characteristic`. Names compare without case, spaces and punctuation (`VOLTAGE RATING`, `Voltage_Rating`);
   the list, with the libraries it was taken from, is `decoupling.rating_fields` in `data/components.json`;
3. the Value text (`10u 6.3V X5R`, `100n/16V/X7R`, `4u7 6V3`);
4. the `Description` field (`SMD CAP Ceramic 100nF-10V-10%-X5R;0201`, `0.1 µF ±10% 16V Ceramic Capacitor X7R`);
5. none: for a class II (or unknown) dielectric the smallest standard rating ≥ 1.8 × the rail voltage is assumed –
   an estimate, marked as such; a capacitor of 100 nF or more is then listed in the `cap-ratings` gap.

A rated-voltage field may read `16V`, `16 V`, `6.3V`, `6V3`, `6,3 V`, `16VDC`, `1kV` or a bare `16` (1 V … 20 kV);
a dielectric field `X5R`, `C0G/NP0`, `NP0`, `X7R-25V`, `Polymer`, `Tantalum`. A field kisi cannot read (`n/a`, a
temperature range, two different values such as `X5R/X7R`) is passed over. The PDN results name where each value
came from (`rated_from`, `dielectric_from`: `PI_CAP`, `field <name>`, `value`, `assumed`); the viewer shows it on a
capacitor's row in the PDN table. A field of this list given in `<board>.kisi.json` `fields` is read the same way.

### Net names in fields
Net names are written as in KiCad, or as the last part of a hierarchical name (`IMU_VDD` for
`/Sensors/IMU_VDD`). Where several nets have that last part (`/MCU/VDD` and `/RF/VDD`), `VDD` is the one on which the
part of the entry has a pad – with `out=`, `in=` or a load point `@L1` first that part's; in `supply` the one that the
named element feeds. If that leaves none or several, the name is ambiguous: `kisi config-check` reports an error with
the nets it fits, the power results warn, and the entry is not used. The full name always works. This holds for every net
name kisi reads, also on the command line (`--supply`, `--pdn`, `kisi net`). A name with spaces or one of `; , = @ >` goes in double
quotes (`PI_REG`, `PI_LOAD`, `PI_SOURCE`, `PI_TARGET`); inside `<board>.kisi.json` the quotes are escaped as `\"`.

## Board configuration `<board>.kisi.json`
Values the board file lacks or holds only as KiCad defaults, each with its source. The file sits next to the
board with the same stem (`board.kicad_pcb` → `board.kisi.json`); CLI and viewer lay it over the board when they
load it. `kisi config-template <board>` writes a skeleton with this board's dielectrics, net classes and assembly
variants; `kisi config-check <board>` checks it (the viewer runs the same check when the file is dropped).

```json
{
  "kisi_config": 1,
  "board": "board.kicad_pcb",
  "stackup": {
    "dielectrics": [{"index": 0, "epsilon_r": 3.65, "loss_tangent": 0.0095,
                     "source": {"kind": "datasheet", "document": "Isola FR408HR", "page": "2", "note": "10 GHz, typical"}}],
    "copper": [{"index": 1, "thickness": 0.0152, "source": {"kind": "datasheet", "document": "fab stackup report"}}],
    "solder_mask": {"epsilon_r": 3.8, "source": {"kind": "assumption", "note": "typical LPI mask"}}
  },
  "tolerances": {"dielectric_thickness_pct": 8, "width_mm": 0.015, "source": {"kind": "datasheet", "document": "fab's impedance control spec"}},
  "net_classes": {"PCIe": {"target_ohm": 85, "diff": true, "profile": "pcie3", "source": {"kind": "standard", "document": "PCIe CEM 3.0"}}},
  "connector_ends": {"P1": {"model": "profile", "rest_loss_db": 6, "source": {"kind": "estimate", "note": "1 m cable"}}},
  "fields": [{"ref": "U5", "name": "PI_LOAD", "value": "+1V0=2.5A", "source": {"kind": "datasheet", "url": "…", "note": "maximum"}}],
  "variant": "TS-PCIe",
  "variants": {
    "TS-PCIe": {"description": "PCIe card", "not_fitted_sheets": ["/TS-USB4 Components/"], "fitted": ["C101", "C102", "C128"],
                "source": {"kind": "design", "document": "TS-PCIe_MP_BOM.csv"}},
    "TS-USB4": {"bom": "TS-USB4_MP_BOM.csv", "bom_exceptions": ["TP*"], "source": {"kind": "design", "document": "TS-USB4_MP_BOM.csv"}}
  },
  "notes": ["what was assumed and why"]
}
```

| Key | Content |
|---|---|
| `kisi_config` | format version, must be `1` |
| `board` | the board file it was written for; a different board is an error in `config-check` |
| `stackup` | `dielectrics`: per dielectric (`index` 0 = the layer below F.Cu) `material`, `epsilon_r` (1 … 20), `loss_tangent` (0 … 0.2), `thickness` (mm); `copper`: per copper layer (`index` 0 = F.Cu) the finished `thickness` (mm, 0.002 … 0.5); `solder_mask`: `epsilon_r`, `thickness` (mm, both sides). A [fab stackup template](#fab-stackup-templates) writes all of them |
| `tolerances` | turns the option "Fab stackups & tolerances" on (off without it) and holds the board's manufacturing tolerances for the impedance band (± around the nominal values): `dielectric_thickness_pct`, `er_pct`, `copper_pct` (0 … 50), the trace width as `width_mm` (0 … 0.5) or `width_pct` (wins when both are given); keys left out keep kisi's defaults (`data/stackups.json`), so `{"source": …}` alone turns it on with them; one `source` for the entry. `--tol` and the viewer's edits go on top ([models](models.md#impedance)) |
| `net_classes` | per net class: `target_ohm` (10 … 200; differential when `diff` is true), `diff`, `profile` (an id from `kisi profiles`), `nets` (names or patterns given to this class; defines a class the project does not have) |
| `connector_ends` | per connector where lanes leave the board: what sits there and the channel behind it (below) |
| `fields` | footprint fields laid over the board: `ref`, `name` (`PI_*`, or a [capacitor rating field](#capacitor-ratings-from-the-parts-fields)), `value` |
| `variant` | the assembly variant to analyse: a KiCad 10 variant of the board, one of `variants`, or `default` (the board file as it is) |
| `variants` | assembly variants for boards without KiCad 10 variants, or on top of one of the same name (below) |
| `supply` | which source feeds a rail that has alternatives, rail → element id: `{"VSYS": "D1"}` (below) |
| `gaps` | `dismissed`: items of name-based gaps that do not apply, with a reason (below) |
| `notes` | free text: what was assumed and why |

A key that kisi does not know is a warning in `config-check` (`suply`: meant `supply`?) and has no effect; keys that
start with `_` or `$` are yours.

Every value needs a `source`: `kind` plus at least one of `document`, `url`, `note` (`page` optional). Kinds:
`datasheet`, `standard`, `application_note`, `measurement`, `simulation`, `design` (the project's own BOM,
position or schematic files), `estimate`, `assumption`. Values of kind `estimate` or `assumption` are reported as
such. Say in the `note` whether a value is typical or maximum and at which condition.

**Precedence:** board file < `<board>.kisi.json` < edits in the viewer / `--class`, `--variant`, `--supply`,
`--stackup-preset` and `--stackup` (in this order) on the command line.

### Fab stackup templates
`data/stackups.json` holds fab stackups with their sources – first JLCPCB's impedance templates (JLC04161H-7628,
JLC04161H-3313, JLC06161H-7628, JLC06161H-3313, JLC08161H-2116, JLC08201H-7628): per copper layer the finished
copper thickness, per dielectric kind, material, pressed thickness, εr and tanδ, and the solder mask (thickness and
εr as the fab's impedance calculator takes them). The thicknesses come from the fab's template data, the prepreg εr
from its capabilities page; the core εr is a secondary source with a second published value (`epsilon_r_alt`), and
tanδ is an assumption (JLCPCB publishes none) – each dielectric's `note` says which. A template fits a board with
the same number of copper layers whose stackup (when it is in the board file) is within the fab's board thickness
tolerance of the template's nominal thickness (±10 % at JLCPCB); applied, it replaces every dielectric, copper and
mask value. `kisi stackups` lists them, `--stackup-preset ID` applies one for a run, `kisi stackups <board> --preset
ID` prints its `stackup` entry for kisi.json (the form the viewer's "use for the board" writes too), and the viewer's Stackup view makes one the stackup of all views ("Use in all views", a what-if kept in the browser) and writes it into the draft
([Preparing a board](preparing-a-board.md#fab-stackups-and-tolerances-option)). The entry, shortened:

```json
"stackup": {
  "copper": [{"index": 0, "thickness": 0.035, "source": {"kind": "datasheet", "document": "JLCPCB impedance template JLC06161H-7628 (kisi stackup preset jlc6_7628)", "url": "https://jlcpcb.com/capabilities/pcb-capabilities"}}, …],
  "dielectrics": [{"index": 0, "material": "…", "thickness": …, "epsilon_r": …, "loss_tangent": 0.02, "source": {…}}, …],
  "solder_mask": {"epsilon_r": …, "thickness": …, "source": {…}}
}
```

With it in the kisi.json the board's own stackup is the template's – the same numbers as `--stackup-preset ID`
without it, and as the viewer's what-if. Check that the template still exists in the fab's order form before
ordering. More fabs: a template with its own sources in `data/stackups.json`.

### `connector_ends`
A lane from a device to a connector is judged on the board share – loss, return loss, skew (a lane from connector
to connector as well, without an eye). Its eye needs to know what sits at the connector:

```json
"connector_ends": {
  "P1": {"model": "profile" | "matched" | "high_impedance" | "custom",
         "r_ohm": 50, "c_pf": 1.5, "l_nh": 0.5,
         "rest_loss_db": 6, "rest_delay_ps": 500,
         "touchstone": {"file": "cable.s4p", "port_order": "1-3,2-4", "flip": false},
         "source": {"kind": "estimate", "note": "…"}}
}
```
- `model`: the termination when the connector receives, the driver when it sends – the profile's (`profile`,
  default), `matched`, `high_impedance` (with `c_pf`), or `custom` (`r_ohm` per line, 0 = high impedance, with
  `c_pf`, `l_nh`).
- The channel behind the connector: a lossy line with `rest_loss_db` (loss at the profile's Nyquist frequency,
  positive dB) and `rest_delay_ps` (default 500), or a Touchstone file. With either, the eye covers the whole
  channel and is judged; without, the eye covers the board share only and is information.
- `touchstone`: `file` (path relative to the kisi.json; in the viewer, drop the file with the board); `.s2p` for
  single-ended lanes or on each line of a pair, `.s4p` for a pair with its mode conversion (`port_order`
  `"1-3,2-4"` – P 1→3, N 2→4, the default – or `"1-2,3-4"`); port 1 at the connector unless `flip`.
- One file for all lanes of the connector (`.sNp`): `"ports": {"A16": [1, 9], "A17": [2, 10], …}` gives per
  connector pin the file's port at the connector and at the far end. The other lanes in the file are aggressors
  in each lane's eye – worst case, entering at the connector without their board traces (conservative); their
  directions are the guessed lane directions.

In the viewer the same settings are in the interface's card of the channel overview.

### `supply`
A rail that several elements feed is either shared or switched ([models](models.md#power)): links between the same
two rails and equal regulators share its current; different sources – USB or battery, a buck or an LDO, two
`input` entries – are alternatives, of which one feeds the rail and the others are off:

```json
"supply": {"VSYS": "D1", "+3V3": "U4A"}
```
- the key is the rail, in the board's spelling or its last part (`VSYS` for `/Power/VSYS`; [names](#net-names-in-fields)); the value the id of the
  element that feeds it: the part, `U4A` from `id=`, or `U4.2` for the second entry of a part without ids. A part
  names all its elements on that rail;
- `"D1+D2"`: these feed together – links and equal regulators share as always, anything else by voltage and
  resistance (an estimate): a source below the rail's voltage gives nothing, with a warning;
- without an entry the source with the highest voltage at the rail feeds it, with a warning and the gap
  `supply-choice`. `--supply` and the card "Supply" in the viewer's Power view win over the file.

### `variants`
Which parts are fitted, per variant. Rules apply in this order, later ones win:
1. the board file (DNP, and the KiCad 10 variant of the same name),
2. `bom`: a CSV next to the kisi.json with a "Reference" or "Designator" column – parts not in it are not fitted,
   except parts marked "exclude from BOM" in KiCad and `bom_exceptions` (gold fingers, test points),
3. `fitted_sheets` / `not_fitted_sheets`: a sheet covers its sub-sheets, the most specific one wins,
4. `fitted` / `not_fitted`: references, `*` and `?` allowed.

A part that is not fitted connects nothing; its pads stay as copper and become stubs on the lanes, and nets that
only connect parts not fitted are not checked. When a board has variants – or forks where all alternative series
parts are fitted – and none is chosen, the lane commands stop with the list (CLI) or ask (viewer); see
[Getting started](getting-started.md#assembly-variants). In the viewer, drop the BOMs together with the board and
the kisi.json.

### `gaps.dismissed`
Some gaps are guesses from names: nets that look like an interface by their name (`nets-without-target`) and rails
found only by their name (`rails-without-voltage`, items with `"dismissable": true`). Items that are not what the
name suggests can be dismissed, with a reason:
```json
"gaps": {"dismissed": [
  {"gap": "nets-without-target", "items": ["/FPGA/QSPI_DQ0", "/FPGA/QSPI_DQ1"],
   "reason": "QSPI configuration flash at 50 MHz, short lines – no impedance control needed",
   "source": {"kind": "design", "note": "optional"}}
]}
```
`kisi gaps` leaves dismissed items out (a gap whose items are all dismissed is gone) and lists them under
`dismissed` with the reason, so a review still sees them. `config-check` requires one of the name-based gaps, a
reason and nets that exist; an item the gap reports but not as a name-based guess (a rail found by a pin name)
cannot be dismissed, and an item the gap no longer reports is a warning. Other gaps are filled or fixed, not
dismissed.

## Other input files
| File | Used by | Format |
|---|---|---|
| `--stackup FILE` | all commands | stackup changes as the viewer stores them: `{"dielectrics": [{"index", "epsilon_r", "loss_tangent", "thickness", "material"}], "mask_epsilon_r", "copper": [{"index", "thickness"}], "mask_thickness"}` – the same as `stackup` in kisi.json, without sources |
| `--tree FILE` | `power`, `thermal` | a power tree as JSON instead of the `PI_REG`/`PI_LOAD` fields: `{"rails": [{"net", "voltage"}], "elements": [{"refdes", "id", "kind", "from", "to", "eff", "iq", "r", "imax", "in_ref", "out_ref"}], "loads": [{"refdes", "net", "current", "basis", "note", "at"}]}`; `tools/tree_to_fields.py` turns it into kisi.json fields |
| BOM (CSV) | `variants.*.bom` | a "Reference", "Designator" or "Ref" column (references separated by commas or spaces) |
| Touchstone (`.s2p`, `.s4p`, `.sNp`) | `connector_ends.*.touchstone` | Touchstone 1.x and 2.x |

## Output files
- `kisi report` writes everything into `analysis/kisi.json` next to the board (`--out` elsewhere), for
  file-based review tools and later sessions; `stackup_used` holds the stackup the analyses used with the source of
  every value.
- `kisi net … --s2p FILE` / `--s4p FILE` write the channel's S-parameters as Touchstone.
- `kisi export` writes a lane or a bus into `analysis/export/<name>` next to the board (`--out` elsewhere): the
  subcircuit library, test benches and S-parameter decks for ngspice, Xyce and LTspice, Touchstone files, a KiCad
  project and a README, with `--format pybert` the Touchstone files and configuration(s) `<lane>_pybert…` for PyBERT; the viewer's "Export…" gives the same files as a zip, as its export settings choose
  ([CLI reference](cli.md#export)). Every exported file – and every Touchstone file of `kisi net` and the viewer –
  names the stackup it was computed with in a short comment (the README layer by layer, with the source of each
  value).
- The viewer exports Touchstone files per net and writes `<board>.kisi.json` from its Prepare PCB page
  ([Preparing a board](preparing-a-board.md#in-the-viewer-prepare-pcb)); its other edits stay in the browser.

## Field views
The viewer's option *Advanced solvers: field views* (field solver → Solver options; on by default, turned off it
stays off in that browser) adds a column of "Fields…" buttons to three tables:
- **a cross-section (2D):** the net's *Impedance* tab – one button per cross-section row; the table shows the six
  longest and, marked, the clicked segment's (kept in even when it is not among them);
- **a via (3D):** the net's *Vias* tab – one button per via;
- **both:** the path table of a lane or a channel (channel view) – a line row's cross-section (a row that merges
  pieces of several cross-sections takes the longest one's, its button says so) and each via; the column is named
  *2D*, *3D* or, with both, *Fields*.

A status line under the table follows the hand-over. A cross-section without a solvable geometry gets no button.

Both open the field page **`kisi-advanced.html`** in a second window (reused: the next segment or via goes to the same
window without a reload). The page holds two views, one click apart (*2D cross-section* / *3D via*); a cross-section
opens on its power flow S (|E| in the quasi-static build), the page's view tabs show the others:

| View | Solver | What it shows |
|---|---|---|
| 2D cross-section | the field views of the fork [riehlies/js_2d_fields](https://github.com/riehlies/js_2d_fields) of Henrik Forstén's js_2d_fields, full-wave (FEM, gmsh) | potential, \|E\|, \|H\| with field lines, current density J, power flow S with the 50 / 90 / 99 % lines and the ∫S dA check, losses split into signal conductor, ground and dielectric |
| 3D via | kisi's 3D FDTD solver kisi-fdtd, in Web Workers of the page | a cut plane x / y / z moved through the via: \|E\|, \|H\| (magnitude or a component, arrows, log or linear), the power flow S = ½Re(E×H\*), the loss density; the phase animated (the instantaneous fields over one period); a small 3D sketch of where the plane is; ∫S dA through the plane; the power balance (incident, reflected, transmitted, dielectric loss per layer, radiated into the boundary, the conductor-loss estimate); the outgoing waves of every port and, for a pair, Sdd11, Sdd21, Scd21, Scc21 |

![The 2D view: |E| and its field lines in the cross-section of a PCIe pair on the ThunderScope, odd mode at the lane's Nyquist frequency](img/fields-2d.png)

![The 3D view: a via of the ThunderScope cut out of the board and run in the browser, |E| on a cut plane, the power balance beside it](img/fields-3d.png)

**Where the page comes from.** The release carries `kisi-advanced.html` (about 9.5 MB; GitHub Pages serves it next to
the viewers, the KiCad plugin carries it, [Getting started](getting-started.md#the-files-of-a-release)). Put it next to
`kisi.html`. "Fields…" looks for it there: from disk the page that answers decides (one that does not answer within a
few seconds counts as missing); over http(s) the viewer asks the server first. When it is not there, the viewer says so
in one line. The browser must allow the viewer's pop-up window. The page loads nothing from the web; opened on its
own it starts with the 2D page and offers the built-in 3D examples.

**"Fields…" loads, it does not solve.** The page opens (or the open window is reused) with the case in place – the
geometry, its layers, the frequency and the mesh filled in from the hand-over – and says so in one line: *Case
loaded – check the settings, then Solve* (2D) or *… then Run* (3D, the cells, memory and time estimate beside it);
Solve or Run has the keyboard focus. The viewer's status line says the same. The next "Fields…" replaces the loaded
case and does not start anything either. A run already going on goes on: in 3D it finishes the case it started with
(its fields are shown, its result reported to the viewer as that hand-over's) and Run is available again after it;
in 2D the page's own solve finishes on the geometry it started with.

**What goes along with a segment** (in the URL fragment, which never reaches a server; values with their sources in
`data/field_views.json`):
- the cross-section's geometry as kisi's field solver solves it (layer, widths, gaps, planes and their cut-outs,
  solder mask) – with the active stackup, also a what-if one of the option "Fab stackups & tolerances", which the
  title names;
- kisi's adaptive mesh: kisi's tolerance (1 %) as the page's energy and parameter tolerance, kisi's initial grid
  (10 cells), node cap (60 k) and one converged pass – the page's Solver Settings show them. The same cross-section
  at the same frequency then gives kisi's impedance (the quasi-static solve within the page's 0.01 Ω rounding;
  with the page's own settings it was 0.16–0.3 % off). kisi's impedances are at 1 GHz; the page solves at the
  frequency below, so its value moves with the dielectric's dispersion (a 500 MHz Nyquist frequency: about −0.2 %),
  and the full-wave solve differs from the quasi-static one by its physics (the ThunderScope's microstrip at 500 MHz +0.1 %, a PCIe pair at 8 GHz +1 % against kisi's 1 GHz value);
- the frequency: the Nyquist frequency of the net's interface profile (the one the channel check uses; the generic
  profiles: 1 Gbit/s → 500 MHz), 1 GHz when the net has none – the title says which;
- the excitation (peak values): a single trace 1 V; a pair 1 V between the conductors (odd mode, ±0.5 V) with the
  pair's mode switch on *Differential*, 1 V common mode (even mode, +1 V on both) on *Common mode*;
- the copper: 5.8·10⁷ S/m and the roughness preset of the channel settings as the page's RMS roughness (smooth 0,
  HVLP 0.27 µm, standard ED 0.66 µm: fitted to kisi's Huray presets, **estimates**, marked so in the title);
- kisi's light or dark theme; the page follows it (opened alone it follows the browser's preference).

**What goes along with a via**: the via cut out of the board as analysed (assembly variant, kisi.json, active stackup)
by kisi's exporter – the one of the 3D references, `kisi-validate via-case` ([validation/vias.md](../validation/vias.md)):
the real zone fills, pads, tracks and vias around it, kisi's layer heights, a pair's partner via; a keep box of
±1.2 mm in which the feeds are taken as routed, then straight 2.5 mm feeds to lumped 50 Ω ports, a 1.5 mm margin.
- A trace leaves the keep box where it crosses its edge; a pair's two traces by the same edge, and the trace's
  reference plane must have copper under the port at the end of the straight extension. When a trace leaves at a
  corner or along an edge, the two by different edges, or the port would float, the exporter tries a keep box of ±1.0
  and ±1.5 mm and the rotations 0° and 45°, then takes the first cut as it is (a floating port is then a warning in
  the notes); the page's notes say what it used.
- Tracks of the net whose ends do not meet but whose copper overlaps (closer than half the narrower width, away from
  a pad – KiCad connects them) are followed as one trace; the notes name the gap.
- **Pad ports**: a trace that ends inside the keep box at a pad of its net (a BGA fan-out, a via next to a capacitor)
  ends there in the case – the routed trace and the pad as on the board, and on that side a lumped 50 Ω port from the
  pad to the nearest plane under or over it (the trace's reference plane first). That port is the device side: no
  feed line, nothing de-embedded, no 2×thru fixture; its name carries the pad ("3 P out (pad U18.D11)"), the page's
  list of approximations says so. The other copper of a pad-port layer stays as on the board in the whole window.
- When a via cannot be cut out the viewer says why in one line: its trace ends inside the keep box at no pad, at a
  through-hole pad or at another via of the net, branches there, has no plane where it leaves the box (or under the
  pad), or the via joins tracks on more than two layers and is on no channel that tells which two.

`tools/golden.py viacase` counts what it can cut out on the example boards (`validation/golden/viacase.json`): 269 of
272 signal vias on ThunderScope, 381 of 397 on LibreVNA (before the pad ports and the edge rules 83 and 162). The
page lists what the cut-out approximates (zero-thickness copper, no solder mask, the window's edge, …). The frequency
is chosen as for a segment and offered beside the page's presets (5, 10, 20, 30 GHz; any other can be typed in; several
per run). The page fills in the mesh chosen for it – *coarse* (0.07 mm at metal) for a single via,
*standard* (0.05 mm) for a pair, the next finer one while the cell is more than half the narrowest signal trace (a
0.127 mm BGA fan-out gets *standard*: on *coarse* its diagonal trace fell apart into cells that do not touch and the
via reflected everything); *fine* (0.035 mm) is the 3D references' mesh – and shows the cells, the memory and
the time it expects; the run starts with *Run*. A run can be cancelled. Phones and tablets are warned (they may stop a page that
needs much memory); no limit is enforced.

**S-parameters and TDR of a 3D run.** Next to *Fields* the 3D view has two sub-views, drawn with kisi.html's own
chart (the Loss and TDR tabs' style; the pair's *Differential* / *Common mode* switch as there):
- *S-parameters*: from the time-domain runs, so broadband from DC to the run's pulse top (10 GHz or a little above the
  highest field frequency) – |S21| = |S12| insertion loss, |S11| return loss at port 1, |S22| dashed when the far
  port was excited too (the columns of the other ports come from reciprocity, Sij = Sji); a pair in mixed mode, ports
  1, 2 at the in side: Sdd21, Sdd11, Sdd22 and Scd21 (mode conversion) or Scc21, Scc11, Scc22 at 100 / 25 Ω. The
  marks row gives |S21| at the net's loss marks and the field frequency (also a line on the chart). *Export
  S-parameters (Touchstone)* writes the .s2p / .s4p of the cut-out (50 Ω at every port) once every port was excited.
- *TDR*: Z (Zdiff, Zcommon) from the step response of S11 (Sdd11, Scc11) seen from port 1, with the rise time of
  kisi's TDR setting (35 ps by default; the built-in examples 35 ps) – the formula of kisi's TDR; the net's target
  ±5 % as a band; Z min / max of the via region (round trip τ/2 … 1.5τ, τ the one-way delay from S21's phase). The
  x axis is the round-trip time (ps), not a position.
- **kisi's via model** for the same via, dotted: kisi.html hands it over with the case – the via as kisi's channel
  models it (ladder or coax sections, `rf::via_s`) between kisi's line models of the cut-out's feed lengths (the
  routed trace in the keep box plus the extension; a pad-port side up to the pad), 50 Ω per line, for a pair the
  differential (odd) mode only. The built-in examples have no kisi model (the page says so).
- The 3D curves are those of the cut-out with its lumped 50 Ω ports (pad ports where they apply) and its feed lines,
  **not de-embedded**. The dielectric loss is right at f_loss only: the solver holds the conductivity of tanδ there,
  so below f_loss the loss comes out too high, above it too low – an **estimate** away from f_loss (choose the field
  frequencies around the band of interest).

**How the 3D fields are scaled and what is an estimate:**
- the fields are peak phasors for a **1 V peak incident wave** at each driven port into its 50 Ω (10 mW per port); a
  pair's odd and even mode are (F₁ ∓ F₂)/√2 of the two single-port runs, the same 10 mW;
- metal is a perfect conductor in the solver: the **conductor loss is an estimate** from the tangential H at the
  metal surfaces (½Rs\|Ht\|², smooth copper, σ from `data/thermal.json`), not in the S-parameters; current crowding
  at trace edges is not resolved;
- the dielectric loss is exact at f_loss, the geometric mean of the run's frequencies (one frequency: exact); at
  another frequency of the same run its value scaled with f/f_loss is an **estimate**;
- the time, steps and memory before a run are **estimates** (the time from this device's last run);
- the S-parameters are those of the cut-out with its feeds and lumped ports, not de-embedded (the 3D references
  de-embed theirs, [validation/vias.md](../validation/vias.md));
- fields within a cell of a metal edge are not resolved (edge singularities).

The physics of the 3D view is checked against native kisi-fdtd runs (port voltages against S, the power through cut
planes against the S-parameters, the power balance, odd + even = port 1 + port 2, the animation's period mean,
the stored `.kvf` files; `validation/fdtd/check_fields.mjs`), the page in the browser by `tools/check_advanced.py`.
A run's fields can be saved as `.kvf` (f16, gzip) and loaded again; the case as kisi-fdtd JSON
(`kisi-fdtd case.json --volume out.bin` runs it natively, the page loads the blobs).

The page is GPL-3.0 with its third-party notices (Plotly, gmsh, OpenCASCADE, Eigen, Spectra, Emscripten; kisi-sparse
and kisi-fdtd are kisi's) and the build's versions in its About tab and in `kisi-advanced.build-info.json`; the release
notes name its corresponding source.
