# Component models for PI (and SI where it touches) – proposal

Status: steps 1–4 are implemented (1–3: 23 December 2026: one DC resistance and rating checks; dropout, current limit
and efficiency curve; output R and L per regulator – [reference](../reference.md#pi_reg-in-detail),
[models](../models.md#power)); step 4 on 24 December 2026; steps 5–9 are a proposal. The table and the gaps below describe kisi before these
steps. It builds on the fix of issue #4 (pass elements in the DC path, on `main`). Numbers from outside
kisi carry a source [n] (list at the end); numbers from kisi name the file they live in.

## What kisi had before steps 1–3
| Part | DC (IR drop, tree) | PDN Z(f) | Data and fields |
|---|---|---|---|
| Capacitor | – | C, ESR, ESL per package, DC-bias derating of class II (two retention curves), mounting: the loop from the IC through planes and vias to the pads (`pdn_ic`), 0.4 nH assumed for recommended parts | `data/components.json` `decoupling` (`esl_nh` 0.2–1.5 nH by case, ESR = k·(C_ref/C)^0.4, `dc_bias`, `rated_v`, `rating_fields`); `PI_CAP` (`c`, `esr`, `esl`, `rated`, `c@V`, dielectric); rated voltage and dielectric also from Value/Description |
| Resistor | `PI_REG … pass r=` (since issue #4: I·R and cascade) | R ≤ `r_max_ohm` in the rail domain | `PI_SERIES r=` |
| Inductor, ferrite | `pass r=` | inductor L + DCR by case; bead Rdc + (Lp ∥ Rp ∥ Cp) fitted to Z at 100 MHz | `series.bead`, `inductor_dcr_ohm`; `PI_SERIES` (`dcr`, `l`, `z100`, `rp`, `lp`, `cp`) |
| Regulator | efficiency (one number, 85 % default, marked), iq, imax, the LDO headroom (new) | one ideal source with 2 mΩ + 20 nH for every regulator (`PdnParams::vrm_r/vrm_l`) | `PI_REG` |
| Thermal | heat from the tree | – | `PI_THERMAL`, `thermal.families` |

Gaps that change results (the regulator and `r=` ones are closed by steps 1–3): the bead's Z(f) does not drop with DC current; one VRM model for all regulators; one
efficiency at any load; no dropout; class II capacitance does not see temperature or aging; the pass element's
`r=` and `PI_SERIES rdc=` are two places for one value; no way to use a vendor's model file.

## Capacitors
- **ESR/ESL/C(f):** keep the three-element model as the default (it is what the PDN needs to place
  resonances). Vendor S-parameters are measured on a fixture with pads and vias de-embedded – "the capacitor
  itself" [1] – so kisi's own mounting model stays the same with a vendor model; this must be said wherever a
  model file replaces the estimate.
- **DC bias and temperature:** the retention curves stay the fallback. Add a temperature factor for class II
  (X5R/X7R: ±15 % over the code's temperature range, EIA-198 class II codes) at the board temperature from step 3, as a band (min/typ)
  rather than one value; X7S/X6S/Y5V wider. Vendor DC-bias data are measured at 25 °C, 1 kHz, held 60 s [1], so
  bias and temperature multiply.
- **Aging:** class II loses about 1–3 % per decade hour unbiased; under sustained DC bias some parts lose far more
  (> 7 %/decade at 40 % of rated voltage in one comparison of 0603 100 nF parts) [2]. Proposal: an `age=` option
  (default off) that applies the vendor rate over a service time; the default stays as today, with a note.
- **Mounting inductance:** today an assumed 0.4 nH for recommended parts plus the path from the IC. Published
  tables give 0.9–2.5 nH for 0402/0603 depending on via position and trace (side vias lowest, thin trace to a
  via highest) [3]. kisi can do better than a table: the pad-and-via loop is exactly what the parasitic
  extraction (`kisi parasitics`) computes for a small window – run it once per
  footprint × via pattern × stackup and cache the L as a per-board table; the via models (`via_pbm` ladder,
  plane cavity) give the via-to-plane part. Validate against the extraction and a few datasheet SRFs.
- **Where data goes:** per part in a field (`PI_CAP`), per family in `data/components.json`, a vendor file by
  path (below). Vendor sources: Murata SimSurfing (S-parameters, DC-bias, temperature, ripple and AC-voltage
  curves) [1], TDK (Touchstone, simple and precise SPICE, a DC-bias SPICE model for HSPICE/LTspice/PSpice) [4],
  KEMET K-SIM (S-parameters and SPICE with bias and temperature) [5].

## Resistors
- **DCR** is the value; the tolerance (`tol=1%`) gives a band on the DC drop (min/max next to typical, as for
  the capacitor bands).
- **Power and pulse rating:** the tree knows I, so I²R against the rating (`p=0.25W`, derated over temperature
  from step 3) is a cheap check – most useful for shunts and 0 Ω links in supply paths. Pulse rating needs a
  waveform: out of scope.
- **Current-sense shunts:** solder and pad layout add resistance that a two-terminal measurement sees: 0.144 mΩ of
  solder gave 22.8 % error on a 0.5 mΩ shunt at 20 A; Kelvin footprints reach < 1 % [6]. kisi already solves the
  copper: a `kelvin=3,4` key naming the sense pads lets the DC solver report the voltage between the sense pads
  against I·R – a direct check of the footprint. Parasitic L of a shunt matters for switching current sensing;
  take it from the extraction rather than a typical number.

## Inductors and ferrite beads
- **DC bias:** a bead's impedance collapses with current: at 50 % of rated current the 100 MHz impedance fell from
  100 Ω to 10 Ω (TDK MPZ1608S101A) and the inductance by up to 90 % [7]. kisi knows the DC current through every
  pass element now; scale Lp (and Rp) with I/I_rated by a curve in `data/components.json` (from vendor Z(f, I)
  data, e.g. [7]) when `irated=` is given, and warn above about 20 % of rated current, the guideline in [7].
- **Resonance with the decoupling:** a bead plus capacitor peaks when the LC resonance lies below the bead's
  crossover; 10 dB gain at 2.5 MHz in the example, worse at light load [7]. `pdn_ic` already reports filter
  resonances – it should use the biased bead and name the switching frequency of the regulator in front.
- **Power inductors:** DCR (DC drop, I²R), `isat=` and `irms=` against the tree's current (warning), L(I) as a
  two-point curve for the PDN. SRF only as a check of the data (`srf=`).
- **DC drop:** the DCR is the `pass r=` of issue #4 – one value; see the schema.

## Regulators
- **Static:** `dropout=` (V at `imax`, scaled linearly with current – a datasheet's dropout is usually given at
  full load) turns today's headroom report into a verdict; `eff=` as a curve over load (`eff=80%@10mA,92%@1A`,
  interpolated in log I) instead of one number; `ilim=` (current limit) against the tree's current; load and line
  regulation (`reg_load=0.5%`, `reg_line=0.1%/V`) as a band on the output voltage that the supply path then
  carries to the loads; `iq=` stays.
- **Dynamic (PDN):** per regulator instead of the global 2 mΩ/20 nH: a two-element R-L (`zout=2m lout=20n`) as the
  default, optionally a three-branch behavioural model of the loop (low-frequency R, a peak at the loop's
  crossover, the output capacitor above it) as used in [8] (1.36 mΩ at low frequency, peak 215 mΩ at 129 kHz in
  its example). PSRR of LDOs (`psrr=60dB@10k,30dB@1M`) only for a ripple-transfer estimate from a switcher in front
  – useful, but it needs the switcher's ripple, so later.
- **Data:** from datasheets through the kisi-prepare skill (it already fills efficiency, iq and imax with
  sources); a curve is the same work as a number when the plot is read once.

## Fields in KiCad: one schema
Rationalise around three ideas: **one field per role**, **keys with units**, **a model reference per part**.
Back-compatible: every current form stays valid; new keys are optional.

| Field | Keys (units; range) | Replaces / note |
|---|---|---|
| `PI_REG` | as today + `dropout=` (V), `eff=` curve, `ilim=` (A), `reg_load=` (%), `reg_line=` (%/V), `zout=` (Ω), `lout=` (H) | – |
| `PI_CAP` | as today + `tc=` (X7R…, or `±15%`), `age=` (%/decade), `tol=` (%) | – |
| `PI_SERIES` | `r=`/`dcr=` (Ω; 0–10), `l=` (H), `z100=` (Ω), `rp/lp/cp`, `irated=`, `isat=`, `irms=` (A), `tol=` (%), `p=` (W), `kelvin=` (pads) | the DC `r` of a `pass` stage defaults to `PI_SERIES r` (one place for one value; a `pass r=` still wins) |
| `PI_MODEL` | `file=` (path relative to the project; `.s2p`/`.snp`, `.lib`/`.sp`), `name=` (subcircuit), `pins=` (order), `bias=` (V or A the file was made at) | new: a vendor model per part |

**KiCad's own fields:** KiCad's simulator reads `Sim.Device`, `Sim.Type`, `Sim.Pins`, `Sim.Params`,
`Sim.Library`, `Sim.Name` [9]. kisi should read them before asking for its own: `Sim.Device=C` with `Sim.Params`
`c=… esr=…` (or a `SUBCKT` from `Sim.Library`/`Sim.Name`) is the same information as `PI_CAP`/`PI_MODEL`, and
a project that already simulates in KiCad then needs nothing new. Order of precedence: `PI_*` (kisi's, with a
source) > `Sim.*` > Value/Description > `data/` estimate; every value names where it came from, estimates marked.
kisi does not write `Sim.*` fields (it never writes KiCad files); `kisi export` keeps writing its own symbols.
A Touchstone file has no KiCad field and no ngspice element [9], so `PI_MODEL file=` is needed for S-parameters.

**Examples**
- MLCC: `PI_CAP c=10u esr=4m esl=0.3n rated=6.3V X5R c@3.3V=4.1u tol=10%` or `PI_MODEL file=models/GRM188R60J106ME47.s2p bias=0V`
- Shunt: `PI_SERIES r=5m tol=1% p=1W kelvin=3,4`
- Ferrite: `PI_SERIES z100=120 rdc=0.095 irated=1A` (with `PI_REG +3V3 > VDD_UWB pass` the DC drop takes 0.095 Ω)
- Power inductor: `PI_SERIES l=2.2u dcr=30m isat=3.2A irms=2.5A`
- LDO: `PI_REG +5V > +3V3 ldo iq=50u 500mA dropout=0.25V zout=5m lout=50n`
- Buck: `PI_REG +12V > +3V3 buck eff=78%@20mA,91%@0.5A,88%@2A 3A ilim=4A reg_load=0.5% out=L3`

## Phasing
| Step | Value | Effort | Changes results? | Validation |
|---|---|---|---|---|
| 1. (done) `pass` DC r from `PI_SERIES` (one value); `irated/isat/irms/p` checks against the tree's current | warnings where parts are overloaded | 1 day | no numbers, new warnings | unit tests, golden |
| 2. (done, with the inductor's peak current and the voltage side of buck and boost; dropout, DC resistances and ratings of the example boards' power trees from datasheets and distributor data, except the 1.8 V NCP702's dropout; the converters' efficiency curves, graphs in the datasheets, are still open) LDO `dropout=`; `ilim=`; efficiency curve | turns the new headroom into a verdict; losses at real load | 2 days | losses, heat, temperatures where a curve is given | datasheet curves of 3–4 regulators on the example boards |
| 3. (done as R + L; no three-branch model, no datasheet comparison yet) Per-regulator `zout/lout` in the PDN | removes one global assumption from every Z(f) | 1–2 days | Z(f) below ~1 MHz | datasheet Zout plots, [8]-style three-branch case |
| 4. (done: Lp and Rp over I/I_rated from the numbers published in text – two parts, an estimate with a band –, `z100@<A>=` for the part's own points; with it the filters' transfer impedance. No vendor Z(f, I) data and no measurement yet: vendor curves are images or simulation tools) Bead Z under DC bias | filter resonances and attenuation as built | 2–3 days | Z(f) of rails behind beads | the published points not used for the curve ([7], Würth ANP041, Weir); a VNA measurement if available |
| 5. Read KiCad `Sim.*` fields | no double entry for simulating projects | 2 days | only where fields exist | corpus boards with Sim fields |
| 6. `PI_MODEL` Touchstone/SPICE per part | vendor accuracy where it matters (bulk caps, beads) | 1 week (Touchstone first; SPICE subcircuits need a small AC solver for R/L/C/K netlists) | Z(f) where used | the vendor's own curves; passivity check of the file |
| 7. Mounting inductance from the parasitic extraction | replaces the 0.4 nH assumption by the board's geometry | 1–2 weeks, after the extraction's board windows are validated | the per-IC PDN, capacitor ranking | extraction vs. FastHenry coupons (exists), vs. [3] tables |
| 8. Temperature and aging bands for class II | honest min/typ bands | 2 days | bands, not the typical | vendor curves [1], [2] |
| 9. Load/line regulation bands; LDO PSRR | output tolerance through the path; ripple estimate | 3–4 days | bands | datasheets |

Most value for least effort: 1, 2 and 3 (about a week together) – they use data the kisi-prepare skill already
reads and fix the two crudest assumptions (one efficiency, one VRM). Step 4 is the most likely to change a
design decision (beads in front of PLL and ADC rails). Steps 6 and 7 are the larger investments; 7 should wait
for the extraction's second validation layer. Every step that moves numbers updates `validation/golden` with the
change, so the review shows what moved.

## Sources
1. Murata, SimSurfing – measuring conditions of the MLCC data (S-parameters de-embedded to the part; DC bias,
   temperature, ripple and AC-voltage characteristics; EIA ranges). https://ds.murata.com/simsurfing_data/pdf/en-us/mlcc/sim_mlcc_measuringcond_e.pdf
2. Vishay, "Time-Dependent Capacitance Drift of X7R MLCCs Exposed to a Constant DC Bias Voltage" (white paper;
   aging 1–3 %/decade, > 7 %/decade under 40 % bias for competitors' 0603 100 nF parts). https://www.vishay.com/docs/45263/timedepcapdrix7rmlccexptoconstdcbiasvolt.pdf
3. Intel, PDN design guidelines – mounting inductance (table by footprint, via position, via length; units not
   stated on the page, values 0.5–3.49). https://www.intel.com/content/www/us/en/docs/programmable/683073/current/mounting-inductance.html
4. TDK, S-parameter & equivalent circuit models for MLCCs (Touchstone; simple and precise SPICE; DC-bias model for
   HSPICE, LTspice, PSpice). https://product.tdk.com/en/technicalsupport/tvcl/general/mlcc.html
5. KEMET, K-SIM simulation tool and SPICE models. https://www.kemet.com/en/us/design-analysis-tools.html
6. Analog Devices, "Optimize High-Current Sensing Accuracy by Improving Pad Layout of Low-Value Shunt Resistors",
   Analog Dialogue 46-2. https://www.analog.com/en/resources/analog-dialogue/articles/optimize-high-current-sensing-accuracy.html
7. Analog Devices, "Ferrite Beads Demystified", Analog Dialogue 50-1 (DC bias, equivalent circuit, LC peaking).
   https://www.analog.com/en/resources/analog-dialogue/articles/ferrite-beads-demystified.html
8. Texas Instruments, SLVA988 (power supply output impedance; three-branch model). https://www.ti.com/lit/pdf/slva988
9. kisi research note [KiCad's simulator, KIBIS and kisi](kicad-simulation.md) (KiCad's `Sim.*` fields; ngspice
   has no Touchstone element).
