//! Power tree: regulator chains, load currents and the power balance.
//!
//! A tree is described by rails (nominal voltages), elements that convert or
//! pass power from one rail to another (input connector, buck, boost, LDO,
//! inverter, pass element such as a shunt or ferrite) and loads (component
//! current on a rail). Solving it from the leaves to the inputs gives the
//! current of every rail and element, the losses of every regulator, the
//! power of every component and, as a by-product, the source/load setup of
//! every rail for the IR-drop solver (`pi::solve_rail`).
//!
//! A pass element (ferrite, shunt, load switch, 0 Ω link) passes its output current through unchanged and
//! drops I·R: its output rail sits at its input rail's voltage minus I·R (the drop of the copper before it
//! joins in `chain`, once the input rail's DC drop is solved); regulators set their output voltage again.
//! Its R is the `r=` of its `pass` stage, else the DC resistance of the part's PI_SERIES field.
//!
//! Limits (`RatingCheck`): the current ratings and the power rating of a part in the current path (PI_SERIES
//! `irated=`, `isat=`, `irms=`, `p=`) and a regulator's current limit (`ilim=`), against the tree's DC currents.

use crate::board::Board;
use crate::pdn_ic::{is_bead, read_pi_series, SeriesField};
use crate::pi::{LoadSpec, PassSpec, RailSetup, SourceSpec};
use crate::quantity::{amps, efficiency, in_range, parse_resistance, problem, si, Range};
use crate::supply::{Elem, RailSupply, SupplyPick};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TreeSpec {
    pub name: String,
    pub note: String,
    pub rails: Vec<RailV>,
    pub elements: Vec<ElemSpec>,
    pub loads: Vec<LoadDef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RailV {
    pub net: String,
    pub voltage: f64,
    /// nobody gave this voltage: a pass element carries it over from the rail before it
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub derived: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ElemSpec {
    /// unique id (defaults to refdes; needed when one IC has several channels)
    pub id: String,
    pub refdes: String,
    /// input | buck | boost | ldo | inverter | pass
    pub kind: String,
    pub from: Option<String>,
    pub to: String,
    /// the voltage given for its output (`NAME@<V>V`): the rail's while this element feeds it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v_out: Option<f64>,
    /// efficiency of switching converters (0..1); `None`: kisi's default `DEFAULT_EFF` (an estimate)
    pub eff: Option<f64>,
    /// efficiency over the output current: (A, 0..1) points, interpolated in log I (`eff_at`); before `eff`
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub eff_curve: Vec<(f64, f64)>,
    /// quiescent / ground current drawn from the input (A)
    pub iq: f64,
    /// series resistance of pass elements (Ω); 0 without `r_given`: the part's PI_SERIES r, if it has one
    pub r: f64,
    /// `r` was given, also when it is 0
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub r_given: bool,
    /// rated output current (A)
    pub imax: Option<f64>,
    /// output current limit (A)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ilim: Option<f64>,
    /// buck, boost: switching frequency (Hz), for the ripple of the inductor's current
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fsw: Option<f64>,
    /// buck, boost: current limit of the switch (A), against the inductor's peak current
    #[serde(skip_serializing_if = "Option::is_none")]
    pub isw: Option<f64>,
    /// LDO: dropout voltage at `imax` (V), scaled linearly with the load current (an approximation)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dropout: Option<f64>,
    /// output impedance for the PDN: series R (Ω) and L (H); `None`: the defaults of `PdnParams` (an estimate)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zout: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lout: Option<f64>,
    /// component whose pads carry the input / output current, if not `refdes`
    /// (e.g. the inductor of a buck converter)
    pub in_ref: Option<String>,
    pub out_ref: Option<String>,
    pub part: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct LoadDef {
    pub refdes: String,
    pub net: String,
    /// A; with `power` the current at the rail's voltage when the fields were read
    pub current: f64,
    /// a load given as a power (W): its current follows the rail's voltage without a load (alternative sources)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power: Option<f64>,
    pub part: String,
    /// "datasheet" or "estimate"
    pub basis: String,
    pub note: String,
    /// components whose pads are the load point, comma separated (default refdes)
    pub at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RailFlow {
    pub net: String,
    pub voltage: f64,
    /// current of loads directly on this rail
    pub i_loads: f64,
    /// current into elements fed by this rail
    pub i_children: f64,
    pub i_total: f64,
    /// the element that feeds the rail, the first of several
    pub fed_by: Option<String>,
    /// all of them when several feed it together
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub feeds: Vec<String>,
    pub depth: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ElemFlow {
    pub id: String,
    pub refdes: String,
    pub kind: String,
    pub part: String,
    pub from: Option<String>,
    pub to: String,
    pub v_in: f64,
    pub v_out: f64,
    pub i_in: f64,
    pub i_out: f64,
    pub p_in: f64,
    pub p_out: f64,
    pub p_loss: f64,
    pub imax: Option<f64>,
    pub overload: bool,
    /// an alternative source that is not in use (`supply`): no current, no loss
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// its share of the rail's current where several elements feed it together, how it came about ("by
    /// conductance", "by rated current", "by voltage and resistance", "equally") and whether it is an estimate
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share: Option<f64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub share_note: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub share_estimate: bool,
    /// series resistance of a pass element (Ω), 0 for the others
    pub r: f64,
    /// where `r` came from: "PI_REG" (the stage's r=), "PI_SERIES"; None: no value (0 Ω) or no pass element
    pub r_from: Option<&'static str>,
    /// I·R of a pass element (V, magnitude), None for the others
    pub drop_v: Option<f64>,
    /// the part whose pads carry the input / output current (`in=` / `out=`, else the element's part)
    pub in_at: String,
    pub out_at: String,
    /// efficiency used for a switching converter (None for inputs, LDOs and pass elements)
    pub eff: Option<f64>,
    /// the efficiency is kisi's default (none given): an estimate
    pub eff_estimate: bool,
    /// `eff` comes from an efficiency curve, at this load
    pub eff_curve: bool,
    /// the load lies outside the curve: its end value is held
    pub eff_note: Option<String>,
    /// LDO: the dropout voltage at this load (V); None: no `dropout=`
    pub dropout_v: Option<f64>,
    /// `dropout=` without a rated current: not scaled with the load
    pub dropout_unscaled: bool,
    pub note: String,
}

/// A limit of a part against the tree's DC current, or – where the ripple is known – the inductor's peak or RMS.
#[derive(Debug, Clone, Serialize)]
pub struct RatingCheck {
    pub refdes: String,
    /// the element of the tree whose current the part carries
    pub id: String,
    /// "ilim", "isw" (PI_REG), "irated", "isat", "irms" (A) or "p" (W) of PI_SERIES
    pub key: &'static str,
    pub limit: f64,
    /// the current (A, see `basis`) or I²R (W); None: not checked (`p=` without a resistance, `isw=` without the
    /// data of the ripple, the inductor of an inverting, SEPIC or buck-boost converter)
    pub value: Option<f64>,
    /// what `value` is made of: "dc", or with the inductor's ripple "peak" or "rms"
    pub basis: &'static str,
    /// the ripple in `value` (A, peak to peak)
    pub ripple: Option<f64>,
    /// "ok", "note" (a bead above `BEAD_BIAS_NOTE` of its rated current), "over" or "not checked"
    pub status: &'static str,
    /// what the status means ("" for ok)
    pub text: String,
}

/// A load of the tree with its load point (`at`: the parts whose pads take its current).
#[derive(Debug, Clone, Serialize)]
pub struct LoadFlow {
    pub refdes: String,
    pub net: String,
    pub current: f64,
    pub at: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CompPower {
    pub refdes: String,
    pub part: String,
    pub consumption: f64,
    pub loss: f64,
    /// (rail, current A, basis) for loads
    pub rails: Vec<(String, f64, String)>,
    pub role: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TreeResult {
    pub name: String,
    pub note: String,
    pub rails: Vec<RailFlow>,
    pub elements: Vec<ElemFlow>,
    /// limits of regulators and series parts, in tree order
    pub ratings: Vec<RatingCheck>,
    pub components: Vec<CompPower>,
    pub p_input: f64,
    pub p_loads: f64,
    pub p_losses: f64,
    /// source/load setup per rail for the IR-drop solver
    pub setups: Vec<RailSetup>,
    /// board spelling of the net of every spec load (same order as `TreeSpec::loads`)
    pub load_nets: Vec<String>,
    /// the loads with their load points (same order as `TreeSpec::loads`)
    pub loads: Vec<LoadFlow>,
    /// rails with alternative sources and the one in use
    pub supply: Vec<RailSupply>,
    /// what cannot be right in this tree (a rail nothing feeds, more volts lost than there are, more power out than
    /// in): its powers and voltages do not hold there. In `warnings` too.
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

/// Share of its input voltage above which the I·R of a pass element is a warning (a guide value: a rail's usual
/// tolerance of 5 % is used up twice).
const PASS_DROP_WARN: f64 = 0.1;

/// Efficiency of a switching converter without a value in its PI_REG field or tree entry: an
/// estimate (typical for small bucks at moderate load), marked as such in CLI and viewer.
pub const DEFAULT_EFF: f64 = 0.85;

/// Share of a ferrite bead's rated current above which its impedance falls noticeably: the guideline of Analog
/// Devices, "Ferrite Beads Demystified", Analog Dialogue 50-1.
pub const BEAD_BIAS_NOTE: f64 = 0.2;

/// Efficiency of a switching converter at the output current `i` (A), and a note when `i` lies outside its
/// curve. Linear in log I between the points, the end values held outside. The values are those given, in
/// (0, 1] by the parser: a low efficiency is not raised, its losses count in full.
pub fn eff_at(e: &ElemSpec, i: f64) -> (f64, Option<String>) {
    let mut c: Vec<(f64, f64)> = e.eff_curve.iter().copied().filter(|p| p.0 > 0.0 && p.1.is_finite()).collect();
    c.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (Some(&lo), Some(&hi)) = (c.first(), c.last()) else {
        return (e.eff.unwrap_or(DEFAULT_EFF), None);
    };
    let held = |p: (f64, f64), side: &str| {
        let t = format!(
            "{} is {side} the efficiency curve ({} … {}): {} % held",
            field_amps(i),
            field_amps(lo.0),
            field_amps(hi.0),
            field_num(100.0 * p.1)
        );
        (p.1, Some(t))
    };
    let (eta, note) = if i < lo.0 {
        held(lo, "below")
    } else if i > hi.0 {
        held(hi, "above")
    } else {
        let k = c.partition_point(|p| p.0 <= i);
        let (a, b) = (c[k - 1], c[k.min(c.len() - 1)]);
        let t = if b.0 > a.0 { (i / a.0).ln() / (b.0 / a.0).ln() } else { 0.0 };
        (a.1 + t * (b.1 - a.1), None)
    };
    (eta, note)
}

/// The part of a buck or boost that carries the inductor's current (`out=` of a buck, `in=` of a boost).
fn inductor_ref(e: &ElemSpec) -> Option<&String> {
    match e.kind.as_str() {
        "buck" => e.out_ref.as_ref(),
        "boost" => e.in_ref.as_ref(),
        _ => None,
    }
    .filter(|r| **r != e.refdes)
}

/// Mean current of a buck's or boost's inductor (A) and, with `fsw=` and the inductance `l` (H), its ripple (A,
/// peak to peak): the ideal converter in continuous conduction, at the tree's voltages. No ripple where the
/// voltages do not fit the kind (`chain` warns).
fn inductor_current(e: &ElemSpec, ef: &ElemFlow, l: Option<f64>) -> Option<(f64, Option<f64>)> {
    let (vi, vo) = (ef.v_in.abs(), ef.v_out.abs());
    let same_sign = ef.v_in * ef.v_out > 0.0;
    let (mean, volt_duty) = match e.kind.as_str() {
        "buck" => (ef.i_out, (same_sign && vi > vo).then(|| vo * (1.0 - vo / vi))),
        "boost" => ((ef.i_in - e.iq).max(0.0), (same_sign && vo > vi).then(|| vi * (1.0 - vi / vo))),
        _ => return None,
    };
    let ripple = match (volt_duty, l.filter(|l| *l > 0.0), e.fsw) {
        (Some(vd), Some(l), Some(f)) => Some(vd / (l * f)),
        _ => None,
    };
    Some((mean, ripple))
}

/// The switch's current limit (`isw=`) against the inductor's peak current; a mean current above it is over
/// also without the ripple's data.
fn check_switch(e: &ElemSpec, ef: &ElemFlow, l: Option<f64>) -> Option<RatingCheck> {
    let limit = e.isw?;
    let (mean, ripple) = inductor_current(e, ef, l)?;
    let peak = ripple.map(|r| mean + r / 2.0);
    let (value, basis) = match peak {
        Some(p) => (Some(p), "peak"),
        None => (Some(mean).filter(|m| *m > limit), "dc"),
    };
    let (status, text) = match value {
        Some(v) if v > limit => (
            "over",
            format!(
                "{}: the inductor's {} current of {v:.3} A is above the switch's current limit of {} A (isw=)",
                ef.id,
                if peak.is_some() { "peak" } else { "mean" },
                field_num(limit)
            ),
        ),
        Some(_) => ("ok", String::new()),
        None => {
            let side = if e.kind == "buck" { "out=" } else { "in=" };
            let mut miss = Vec::new();
            if e.fsw.is_none() {
                miss.push("fsw=".to_string());
            }
            if inductor_ref(e).is_none() {
                miss.push(format!("{side} (the inductor)"));
            } else if l.is_none() {
                miss.push("the inductor's PI_SERIES l=".to_string());
            }
            if miss.is_empty() {
                miss.push(format!("voltages that fit a {}", e.kind));
            }
            ("not checked", format!("{}: isw= not checked, missing: {}", ef.id, miss.join(", ")))
        }
    };
    Some(RatingCheck {
        refdes: e.refdes.clone(),
        id: ef.id.clone(),
        key: "isw",
        limit,
        value,
        basis,
        ripple,
        status,
        text,
    })
}

/// Whether an element kind is a switching converter (efficiency applies).
pub fn is_switching(kind: &str) -> bool {
    !matches!(kind, "input" | "pass" | "ldo")
}

pub fn elem_id(e: &ElemSpec) -> String {
    if e.id.is_empty() {
        e.refdes.clone()
    } else {
        e.id.clone()
    }
}

/// A net name of the spec in the board's spelling (if a board is given), read with the parts it stands with
/// (`pi::resolve_net`); a name the board does not have stays and is noted in `missing`. An error: it fits several.
fn canon(board: Option<&Board>, net: &str, parts: &[&str], missing: &mut Vec<String>) -> Result<String, String> {
    let Some(b) = board else { return Ok(net.to_string()) };
    match crate::pi::resolve_net(b, net, parts) {
        Ok(n) => Ok(b.net_name(n).to_string()),
        Err(_) if crate::pi::nets_named(b, net).is_empty() => {
            if !missing.iter().any(|m| m == net) {
                missing.push(net.to_string());
            }
            Ok(net.to_string())
        }
        Err(e) => Err(e),
    }
}

/// The parts that a comma-separated list of load points names.
fn parts_of(at: &Option<String>) -> Vec<&str> {
    at.as_deref().unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()).collect()
}

/// The limits of every element and of the parts that carry its current (a pass element itself, the `in=` /
/// `out=` parts of the others): one row per element, so a part in several channels is judged in each.
fn check_ratings(
    elems: &[(ElemSpec, Option<String>, String)],
    flows: &[ElemFlow],
    series: &HashMap<String, (SeriesField, bool)>,
) -> Vec<RatingCheck> {
    let mut out: Vec<RatingCheck> = Vec::new();
    for ((e, _, _), ef) in elems.iter().zip(flows).filter(|x| !x.1.off) {
        if let Some(lim) = e.ilim {
            let over = ef.i_out > lim;
            out.push(RatingCheck {
                refdes: e.refdes.clone(),
                id: ef.id.clone(),
                key: "ilim",
                limit: lim,
                value: Some(ef.i_out),
                basis: "dc",
                ripple: None,
                status: if over { "over" } else { "ok" },
                text: if over {
                    format!("{}: {:.3} A is above its current limit of {} A", ef.id, ef.i_out, field_num(lim))
                } else {
                    String::new()
                },
            });
        }
        let coil = inductor_ref(e);
        let coil_l = coil.and_then(|r| series.get(r)).and_then(|(s, _)| s.l);
        out.extend(check_switch(e, ef, coil_l));
        // the ripple counts for the inductor only
        let ripple = inductor_current(e, ef, coil_l).and_then(|(_, r)| r);
        let own = (e.kind == "pass").then_some((&e.refdes, ef.i_out, (e.r > 0.0).then_some(e.r)));
        let other = |r: &'_ Option<String>| r.clone().filter(|r| *r != e.refdes);
        let (inp, outp) = (other(&e.in_ref), other(&e.out_ref));
        let parts = own
            .into_iter()
            .chain(inp.iter().map(|r| (r, ef.i_in, None)))
            .chain(outp.iter().map(|r| (r, ef.i_out, None)));
        for (part, i, r) in parts {
            let Some((s, bead)) = series.get(part) else { continue };
            let rip = ripple.filter(|_| coil == Some(part));
            // the inductor carries the converter's own current, without iq (as `isw=` counts it)
            let i = inductor_current(e, ef, coil_l).filter(|_| coil == Some(part)).map_or(i, |x| x.0);
            let rms = rip.map_or(i, |d| (i * i + d * d / 12.0).sqrt());
            for (key, limit) in [("irated", s.irated), ("isat", s.isat), ("irms", s.irms), ("p", s.p)] {
                let Some(limit) = limit else { continue };
                let value = match key {
                    "p" => r.or(s.r).map(|r| rms * rms * r),
                    "irms" => Some(rms),
                    "isat" => Some(i + rip.unwrap_or(0.0) / 2.0),
                    _ => Some(i),
                };
                let ripple = rip.filter(|_| key != "irated");
                let basis = match (ripple, key) {
                    (None, _) => "dc",
                    (_, "isat") => "peak",
                    _ => "rms",
                };
                // the switched inductor of these kinds carries more than the input or output current
                let more = !matches!(e.kind.as_str(), "pass" | "ldo" | "input" | "buck" | "boost") && key != "irated";
                let value = value.filter(|v| !more || *v > limit);
                let (status, text) = match value {
                    None if more => (
                        "not checked",
                        format!("{part}: {key}= not checked, the inductor of a {} ({}) carries more than its input or output current", e.kind, ef.id),
                    ),
                    None => ("not checked", format!("{part}: p= not checked, its resistance is not known (PI_SERIES r=)")),
                    Some(v) if v > limit => {
                        let what = match key {
                            "p" => "power rating",
                            "isat" => "saturation current",
                            "irms" => "RMS current rating",
                            _ => "rated current",
                        };
                        let u = if key == "p" { "W" } else { "A" };
                        let v_txt = if basis == "peak" { format!("a peak of {v:.3}") } else { format!("{v:.3}") };
                        ("over", format!("{part}: {v_txt} {u} is above its {what} of {} {u} ({key}=)", field_num(limit)))
                    }
                    Some(v) if key == "irated" && *bead && v > BEAD_BIAS_NOTE * limit => (
                        "note",
                        format!(
                            "{part}: {:.0} % of its rated current – above about 20 % a bead's impedance falls noticeably (Analog Devices, Analog Dialogue 50-1); the PDN derates it {}",
                            100.0 * v / limit,
                            if s.z100_at.is_empty() { "by kisi's curve (estimate)" } else { "by its z100@ points" }
                        ),
                    ),
                    Some(_) => ("ok", String::new()),
                };
                out.push(RatingCheck {
                    refdes: part.clone(),
                    id: ef.id.clone(),
                    key,
                    limit,
                    value,
                    basis,
                    ripple,
                    status,
                    text,
                });
            }
        }
    }
    out
}

/// What cannot be right in the flow through one element: a pass element that loses its whole input voltage (or
/// more than `PASS_DROP_WARN` of it), a converter on a rail of unknown voltage, more power out than in.
fn check_flow(e: &ElemFlow) -> Option<String> {
    let v = |x: f64| field_num((x * 1e4).round() / 1e4);
    let w = |x: f64| field_num((x * 1e4).round() / 1e4);
    let from = e.from.as_deref().unwrap_or("");
    if let Some(d) = e.drop_v.filter(|_| e.v_in != 0.0) {
        let share = d / e.v_in.abs();
        let head = format!("{}: {:.3} A through {} Ω lose {} V", e.id, e.i_out, field_num(e.r), v(d));
        if share >= 1.0 {
            return Some(format!(
                "error: {head}, but {from} has only {} V – the voltages and powers behind it are not valid; check r= (10m is 10 mΩ), the load currents and the source",
                v(e.v_in.abs())
            ));
        }
        if share > PASS_DROP_WARN {
            return Some(format!(
                "{head}, {:.0} % of the {} V of {from} – check r= and the load currents",
                share * 100.0,
                v(e.v_in.abs())
            ));
        }
        return None;
    }
    if e.v_in == 0.0 && e.i_out > 0.0 && is_switching(&e.kind) {
        return Some(format!(
            "{}: the voltage of {from} is unknown – no input current for this converter, its input power is missing; write the voltage where the rail appears ({from}@<V>V)",
            e.id
        ));
    }
    if e.v_in != 0.0 && e.p_out - e.p_in > 1e-9 + 1e-6 * e.p_out {
        let why = match e.kind.as_str() {
            "ldo" => format!("a linear regulator cannot make {} V from {} V", v(e.v_out), v(e.v_in)),
            _ => "check its voltages and its efficiency".into(),
        };
        return Some(format!(
            "error: {} ({}) gives {} W and takes {} W – {why}; its loss is set to 0 and the balance does not hold",
            e.id,
            e.kind,
            w(e.p_out),
            w(e.p_in)
        ));
    }
    None
}

/// The numbers of a tree that did not come through the fields' reading (a `--tree` file, the viewer's edits):
/// the same ranges, a value outside is ignored with a warning.
fn check_numbers(spec: &TreeSpec, warnings: &mut Vec<String>) -> TreeSpec {
    let mut s = spec.clone();
    for e in &mut s.elements {
        let id = elem_id(e);
        e.kind = e.kind.trim().to_lowercase();
        if !KINDS.contains(&e.kind.as_str()) {
            let t = format!("type '{}' unknown ({})", e.kind, KINDS.join(", "));
            warnings.push(format!("{id}: {t} – taken as a switching converter"));
        }
        let mut opt = |x: &mut Option<f64>, key: &str, r: Range, instead: &str| {
            if let Some(v) = x.filter(|v| !r.holds(*v)) {
                let why = in_range(key, &v.to_string(), Some(v), r).err().unwrap_or_default();
                warnings.push(format!("{id}: {}", problem(&why, instead)));
                *x = None;
            }
        };
        let limit = "this limit is not checked";
        opt(&mut e.eff, "eff", Range::Share, "kisi's default of 85 % (an estimate)");
        opt(&mut e.imax, "imax", Range::Positive, "no rated current, the load is not checked");
        opt(&mut e.ilim, "ilim", Range::Positive, limit);
        opt(&mut e.isw, "isw", Range::Positive, limit);
        opt(&mut e.fsw, "fsw", Range::Positive, "the inductor's ripple is not added");
        opt(&mut e.dropout, "dropout", Range::NotNegative, "no dropout data, no verdict on the headroom");
        opt(&mut e.zout, "zout", Range::Positive, "kisi's default of 2 mΩ (an estimate)");
        opt(&mut e.lout, "lout", Range::NotNegative, "kisi's default of 20 nH (an estimate)");
        for (x, key) in [(&mut e.iq, "iq"), (&mut e.r, "r")] {
            let mut o = Some(*x);
            opt(&mut o, key, Range::NotNegative, "0");
            *x = o.unwrap_or(0.0);
        }
        let n = e.eff_curve.len();
        e.eff_curve.retain(|p| Range::Positive.holds(p.0) && Range::Share.holds(p.1));
        if e.eff_curve.len() < n {
            warnings
                .push(format!("{id}: {}", problem("points of the efficiency curve out of range", "the others stand")));
        }
    }
    for l in &mut s.loads {
        if !Range::NotNegative.holds(l.current) {
            let why = in_range("load", &format!("{} on {}", l.current, l.net), Some(l.current), Range::NotNegative);
            warnings.push(format!("{}: {}", l.refdes, problem(&why.err().unwrap_or_default(), "0 A")));
            l.current = 0.0;
        }
    }
    s
}

pub fn solve_tree(spec: &TreeSpec, board: Option<&Board>) -> Result<TreeResult, String> {
    solve_tree_with(spec, board, &[])
}

/// `solve_tree` with choices between alternative sources (`supply`; a later one for the same rail wins).
pub fn solve_tree_with(spec: &TreeSpec, board: Option<&Board>, picks: &[SupplyPick]) -> Result<TreeResult, String> {
    let mut warnings = Vec::new();
    let spec = &check_numbers(spec, &mut warnings);
    // canonical net names
    let mut missing = Vec::new();
    let mut elems: Vec<Elem> = Vec::with_capacity(spec.elements.len());
    for e in &spec.elements {
        let mut cn = |n: &str, at: &Option<String>| {
            let parts: Vec<&str> = at.iter().map(String::as_str).chain([e.refdes.as_str()]).collect();
            canon(board, n, &parts, &mut missing).map_err(|x| format!("{}: {x}", elem_id(e)))
        };
        let from = e.from.as_deref().map(|n| cn(n, &e.in_ref)).transpose()?;
        elems.push((e.clone(), from, cn(&e.to, &e.out_ref)?));
    }
    let mut loads: Vec<(LoadDef, String)> = Vec::with_capacity(spec.loads.len());
    for l in &spec.loads {
        let parts: Vec<&str> = parts_of(&l.at).into_iter().chain([l.refdes.as_str()]).collect();
        let net = canon(board, &l.net, &parts, &mut missing).map_err(|x| format!("load {}: {x}", l.refdes))?;
        loads.push((l.clone(), net));
    }
    let mut rails_v: Vec<(String, f64)> = Vec::with_capacity(spec.rails.len());
    for r in &spec.rails {
        let net = canon(board, &r.net, &[], &mut missing).or_else(|x| {
            // the one of them that the elements and loads use
            let b = board.ok_or(x.clone())?;
            let used = |n: &&u32| {
                let n = b.net_name(**n);
                elems.iter().any(|e| e.2 == n || e.1.as_deref() == Some(n)) || loads.iter().any(|l| l.1 == n)
            };
            let c = crate::pi::nets_named(b, &r.net);
            match c.iter().filter(used).collect::<Vec<_>>()[..] {
                [n] => Ok(b.net_name(*n).to_string()),
                _ => Err(format!("rail {x}")),
            }
        })?;
        rails_v.push((net, r.voltage));
    }
    for m in &missing {
        warnings.push(format!("net '{m}' not on the board"));
    }
    // PI_SERIES of the parts in the current path: the DC resistance of a pass stage without r=, the ratings
    let mut series: HashMap<String, (SeriesField, bool)> = HashMap::new();
    for r in elems.iter().flat_map(|(e, _, _)| [Some(&e.refdes), e.in_ref.as_ref(), e.out_ref.as_ref()]).flatten() {
        let fp = board.and_then(|b| b.footprints.iter().find(|f| f.reference == *r));
        let Some((f, v)) = fp.and_then(|f| f.prop("PI_SERIES").map(|v| (f, v))) else { continue };
        if !series.contains_key(r) {
            let (field, bad) = read_pi_series(v);
            warnings.extend(bad.into_iter().map(|e| format!("{r}: {e}")));
            let bead = is_bead(f, &field);
            series.insert(r.clone(), (field, bead));
        }
    }
    let mut r_from: Vec<Option<&'static str>> = vec![None; elems.len()];
    for ((e, _, _), from) in elems.iter_mut().zip(&mut r_from).filter(|((e, _, _), _)| e.kind == "pass") {
        let rs = series.get(&e.refdes).and_then(|s| s.0.r);
        if e.r > 0.0 || e.r_given {
            *from = Some("PI_REG");
            if let Some(rs) = rs.filter(|rs| (rs - e.r).abs() > 1e-6 * rs.max(e.r)) {
                warnings.push(format!(
                    "{}: two DC resistances: {} Ω (PI_REG pass r=) and {} Ω (PI_SERIES); the power tree and the IR drop use {} Ω, the PDN {} Ω",
                    e.refdes,
                    field_num(e.r),
                    field_num(rs),
                    field_num(e.r),
                    field_num(rs)
                ));
            }
        } else if let Some(rs) = rs {
            e.r = rs;
            *from = Some("PI_SERIES");
        }
    }
    let elems = elems;
    let no_r: Vec<String> = elems
        .iter()
        .zip(&r_from)
        .filter(|((e, _, _), from)| e.kind == "pass" && from.is_none())
        .map(|((e, _, _), _)| elem_id(e))
        .collect();
    if !no_r.is_empty() {
        warnings.push(format!(
            "pass elements without a resistance (neither r= in PI_REG nor PI_SERIES): {} – 0 Ω, no voltage drop and no loss; r=0 says that this is meant",
            no_r.join(", ")
        ));
    }

    let derived: Vec<&String> = rails_v.iter().zip(&spec.rails).filter(|x| x.1.derived).map(|x| &x.0 .0).collect();
    // voltages given for the rails (a rail in two spellings: 0 V – unknown – gives way, two voltages are named)
    let mut given: HashMap<String, f64> = HashMap::new();
    for (n, v) in &rails_v {
        let o = given.entry(n.clone()).or_insert(*v);
        if *o == 0.0 {
            *o = *v;
        } else if *v != 0.0 && (*v - *o).abs() > 1e-6 * o.abs() {
            let (a, b) = (field_num(*o), field_num(*v));
            warnings.push(format!("rail {n}: two voltages given, {a} V and {b} V – {a} V is used"));
        }
    }
    // which elements feed each rail and share its current; alternative sources: one feeds, the others are off
    let mut own: Vec<SupplyPick> = Vec::new();
    for p in picks {
        match crate::supply::pick_rail(board, &elems, &p.rail, &p.source) {
            Ok(rail) => own.push(SupplyPick { rail, ..p.clone() }),
            Err(e) => warnings.push(format!("supply {}={} ({}): {e} – the choice is not used", p.rail, p.source, p.by)),
        }
    }
    let mut feeds = crate::supply::resolve(&elems, &given, &own, board, &mut warnings);
    let mixed = std::mem::take(&mut feeds.mixed);
    let mut share = std::mem::take(&mut feeds.share);
    // voltages: a regulator sets its output; a pass element's output rail takes its input's voltage minus I·R
    // (with the currents, below) – a voltage given for it (name, `@V`) only stands when its input has none
    let mut volt = feeds.nominal.clone();
    for (l, net) in &mut loads {
        if let (Some(p), Some(v)) = (l.power, volt.get(net).filter(|v| **v != 0.0)) {
            l.current = p / v.abs();
        }
    }
    let loads = loads;
    // feeding elements per rail, children per rail
    let mut fed: HashMap<String, Vec<usize>> = HashMap::new();
    let mut children: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, (e, from, to)) in elems.iter().enumerate() {
        if from.is_none() && e.kind != "input" {
            return Err(format!("{}: input ('from') missing", elem_id(e)));
        }
        if feeds.off[i] {
            continue;
        }
        fed.entry(to.clone()).or_default().push(i);
        if let Some(f) = from {
            children.entry(f.clone()).or_default().push(i);
        }
    }
    let pass_rails: Vec<(&String, &Vec<usize>)> = {
        let mut v: Vec<_> = fed
            .iter()
            .filter(|(n, f)| f.iter().any(|&i| elems[i].0.kind == "pass") && !mixed.iter().any(|m| m.0 == **n))
            .collect();
        v.sort();
        v
    };
    // pass outputs from their inputs at the rails' currents `cur`; the largest change (V)
    let propagate = |volt: &mut HashMap<String, f64>, cur: &HashMap<String, f64>, share: &[f64]| -> f64 {
        let mut dmax: f64 = 0.0;
        for _ in 0..pass_rails.len() + 1 {
            let mut changed = false;
            for (to, f) in &pass_rails {
                let i_rail = cur.get(*to).copied().unwrap_or(0.0);
                // several feed together: the rail sits at the lowest of their voltages
                let mut v: Option<f64> = None;
                for &i in f.iter() {
                    let (e, from, _) = &elems[i];
                    let x = match from.as_ref().filter(|_| e.kind == "pass") {
                        Some(n) => match volt.get(n).copied().filter(|v| *v != 0.0) {
                            // the magnitude drops (negative rails too)
                            Some(vin) => vin - vin.signum() * i_rail * share[i] * e.r,
                            None => continue,
                        },
                        None => e.v_out.or(given.get(*to).copied()).unwrap_or(0.0),
                    };
                    if v.is_none_or(|v| x * v.signum() < v.abs()) {
                        v = Some(x);
                    }
                }
                let Some(v) = v else { continue };
                let d = volt.get(*to).map_or(f64::INFINITY, |&o| (o - v).abs());
                if d > 1e-15 {
                    volt.insert(to.to_string(), v);
                    dmax = dmax.max(d);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        dmax
    };

    // what a rail's voltage falls by per ampere more: the links before it, and where unlike sources feed it together
    // the ones that give current in parallel
    fn r_before(
        net: &str,
        elems: &[Elem],
        fed: &HashMap<String, Vec<usize>>,
        mixed: &[(String, Vec<usize>)],
        share: &[f64],
        depth: usize,
    ) -> f64 {
        let Some(on) = fed.get(net).filter(|_| depth > 0) else { return 0.0 };
        let r_of = |i: usize| match &elems[i].1 {
            Some(n) if elems[i].0.kind == "pass" => elems[i].0.r + r_before(n, elems, fed, mixed, share, depth - 1),
            _ => 0.0,
        };
        if mixed.iter().any(|m| m.0 == net) {
            let g: f64 = on.iter().filter(|&&i| share[i] > 0.0).map(|&i| 1.0 / r_of(i)).sum();
            return if g > 0.0 { 1.0 / g } else { 0.0 };
        }
        match elems[on[0]].1.as_ref().filter(|_| elems[on[0]].0.kind == "pass") {
            Some(n) => share[on[0]] * elems[on[0]].0.r + r_before(n, elems, fed, mixed, share, depth - 1),
            None => 0.0,
        }
    }
    // rails that unlike sources feed together: the shares and the voltage at the current; the largest change
    let settle = |volt: &mut HashMap<String, f64>, cur: &HashMap<String, f64>, share: &mut [f64], step: f64| -> f64 {
        let mut dmax: f64 = 0.0;
        for (to, on) in &mixed {
            let i_rail = cur.get(to).copied().unwrap_or(0.0);
            let v_now = |volt: &HashMap<String, f64>, i: usize| -> f64 {
                let (e, from, _) = &elems[i];
                match from.as_ref().filter(|_| e.kind == "pass") {
                    Some(n) => volt.get(n).copied().unwrap_or(0.0),
                    None => e.v_out.or(given.get(to).copied()).unwrap_or(0.0),
                }
            };
            let sign = on.iter().map(|&i| v_now(volt, i)).find(|v| *v != 0.0).map_or(1.0, f64::signum);
            // open-circuit voltage and resistance of every source, the links before it included
            let src: Vec<(f64, f64)> = on
                .iter()
                .map(|&i| {
                    let (e, from, _) = &elems[i];
                    let v = (sign * v_now(volt, i)).max(0.0);
                    match from.as_ref().filter(|_| e.kind == "pass" && v > 0.0) {
                        Some(n) => {
                            let r = r_before(n, &elems, &fed, &mixed, share, elems.len());
                            (v + r * share[i] * i_rail, r + e.r)
                        }
                        None => (v, 0.0),
                    }
                })
                .collect();
            let (s, v) = crate::supply::share_by_voltage(&src, i_rail);
            for (&i, x) in on.iter().zip(&s) {
                dmax = dmax.max((share[i] - x).abs());
                share[i] += step * (x - share[i]);
            }
            dmax = dmax.max(volt.insert(to.clone(), sign * v).map_or(f64::INFINITY, |o| (o - sign * v).abs()));
        }
        dmax
    };

    let mut direct: HashMap<String, f64> = HashMap::new();
    for (l, net) in &loads {
        *direct.entry(net.clone()).or_default() += l.current;
    }

    // element input current from its output current
    let i_in_of = |e: &ElemSpec, v_in: f64, v_out: f64, i_out: f64| -> f64 {
        match e.kind.as_str() {
            // a pass element passes its current; its I²R is the difference of the voltages
            "input" | "pass" => i_out,
            "ldo" => i_out + e.iq,
            // (an input rail of unknown voltage: reported by `check_flow`, no current from it)
            _ if v_in == 0.0 => e.iq,
            _ => v_out.abs() * i_out / (eff_at(e, i_out).0 * v_in.abs()) + e.iq,
        }
    };

    // recursive rail current with cycle detection
    fn rail_current(
        net: &str,
        elems: &[(ElemSpec, Option<String>, String)],
        children: &HashMap<String, Vec<usize>>,
        share: &[f64],
        direct: &HashMap<String, f64>,
        volt: &HashMap<String, f64>,
        i_in_of: &dyn Fn(&ElemSpec, f64, f64, f64) -> f64,
        memo: &mut HashMap<String, f64>,
        stack: &mut Vec<String>,
        elem_in: &mut HashMap<usize, f64>,
    ) -> Result<f64, String> {
        if let Some(&v) = memo.get(net) {
            return Ok(v);
        }
        if stack.iter().any(|s| s == net) {
            return Err(format!("loop in the power tree at {net}"));
        }
        stack.push(net.to_string());
        let mut total = direct.get(net).copied().unwrap_or(0.0);
        for &ci in children.get(net).map(|v| v.as_slice()).unwrap_or(&[]) {
            let (e, _, to) = &elems[ci];
            let i_out =
                share[ci] * rail_current(to, elems, children, share, direct, volt, i_in_of, memo, stack, elem_in)?;
            let v_in = volt.get(net).copied().ok_or_else(|| format!("voltage of '{net}' missing"))?;
            let v_out = volt.get(to).copied().ok_or_else(|| format!("voltage of '{to}' missing"))?;
            let i_in = i_in_of(e, v_in, v_out, i_out);
            elem_in.insert(ci, i_in);
            total += i_in;
        }
        stack.pop();
        memo.insert(net.to_string(), total);
        Ok(total)
    }

    let mut memo = HashMap::new();
    let mut elem_in: HashMap<usize, f64> = HashMap::new();
    let mut stack = Vec::new();
    let mut nets: Vec<String> = Vec::new();
    for (e, from, to) in &elems {
        for n in from.iter().chain(std::iter::once(to)) {
            if !nets.contains(n) {
                nets.push(n.clone());
            }
        }
        let _ = e;
    }
    for (_, n) in &loads {
        if !nets.contains(n) {
            nets.push(n.clone());
        }
    }
    let mut problems: Vec<String> = Vec::new();
    for n in nets.iter().filter(|n| !fed.contains_key(*n)) {
        let elements = children.get(n).into_iter().flatten().map(|&i| elem_id(&elems[i].0));
        let mut who: Vec<String> =
            elements.chain(loads.iter().filter(|(_, net)| net == n).map(|(l, _)| l.refdes.clone())).collect();
        who.dedup();
        if who.is_empty() {
            continue; // only elements that are off
        }
        let more = who.len().saturating_sub(5);
        who.truncate(5);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        problems.push(format!(
            "{n} supplies {}{more}, but no element feeds it: its power is missing in the input power and it has no IR drop – name its source (PI_REG, a connector: \"{n} input\")",
            who.join(", ")
        ));
    }
    // a loop can come from the choice between alternative sources
    let looped = |e: String| match feeds.rails.iter().map(|r| format!("{}={}", r.rail, r.active)).collect::<Vec<_>>() {
        s if s.is_empty() || !e.starts_with("loop") => e,
        s => format!(
            "{e} – with the alternative sources {}: choose another one (--supply, \"supply\" in kisi.json)",
            s.join(", ")
        ),
    };
    // currents at the voltages, the pass outputs' voltages at the currents (a switching converter behind a
    // pass element draws more at its lower input voltage, an efficiency curve follows the current): a few rounds
    let mut converged = false;
    for round in 0..500 {
        memo.clear();
        elem_in.clear();
        for n in &nets {
            rail_current(n, &elems, &children, &share, &direct, &volt, &i_in_of, &mut memo, &mut stack, &mut elem_in)
                .map_err(looped)?;
        }
        let d = propagate(&mut volt, &memo, &share);
        if d.max(settle(&mut volt, &memo, &mut share, if round < 60 { 1.0 } else { 0.5 })) < 1e-12 {
            converged = true;
            break;
        }
    }
    if !converged {
        problems.push(
            "the power tree does not converge: a converter behind a pass element draws more than its rail can deliver through the pass resistance, or sources that feed together (supply …=D1+D2) find no common voltage – currents and voltages are not valid".into(),
        );
    }
    for (to, on) in &mixed {
        let idle: Vec<String> = on.iter().filter(|&&i| share[i] == 0.0).map(|&i| elem_id(&elems[i].0)).collect();
        if !idle.is_empty() && memo.get(to).is_some_and(|i| *i > 0.0) {
            warnings.push(format!(
                "{to} ({:.4} V): {} cannot reach this voltage and gives no current – kisi takes it to block (a diode, an ideal diode); a plain link or a synchronous converter would feed back",
                volt.get(to).copied().unwrap_or(0.0),
                idle.join(", ")
            ));
        }
    }
    for (i, (e, from, to)) in elems.iter().enumerate().filter(|(i, x)| x.0.kind == "pass" && !feeds.off[*i]) {
        let (Some(&g), Some(f)) = (given.get(to), from.as_ref()) else { continue };
        // the voltage given for a rail with alternative sources may be the other one's
        if g == 0.0 || share[i] == 0.0 || derived.contains(&to) || feeds.rails.iter().any(|r| r.rail == *to) {
            continue;
        }
        let vin = volt.get(f).copied().filter(|v| *v != 0.0).unwrap_or(g);
        // a nominal that the pass elements before it explain is no contradiction; a wrong kind
        // (`+5V > +3V3 pass` for an LDO) is
        if (g - vin).abs() > 0.1 * vin.abs() + 1e-9 {
            warnings.push(format!(
                "{to}: {} V given, but {} (pass) feeds it from {f} – it takes {f}'s voltage minus I·R ({:.4} V)",
                field_num(g),
                elem_id(e),
                volt.get(to).copied().unwrap_or(vin)
            ));
        }
    }

    let v_of =
        |n: &str| -> Result<f64, String> { volt.get(n).copied().ok_or_else(|| format!("voltage of '{n}' missing")) };
    // element flows
    let mut eflows = Vec::new();
    let mut p_input = 0.0;
    for (i, (e, from, to)) in elems.iter().enumerate() {
        let v_out = v_of(to)?;
        let off = feeds.off[i];
        let i_out = share[i] * memo.get(to).copied().unwrap_or(0.0);
        let (v_in, i_in) = match from {
            Some(f) if off => (v_of(f)?, 0.0),
            Some(f) => (
                v_of(f)?,
                elem_in.get(&i).copied().unwrap_or_else(|| i_in_of(e, v_of(f).unwrap_or(v_out), v_out, i_out)),
            ),
            None => (v_out, i_out),
        };
        let p_out = v_out.abs() * i_out;
        let p_in = if e.kind == "input" { p_out } else { v_in.abs() * i_in };
        // more out than in: reported by `check_flow`
        let p_loss = (p_in - p_out).max(0.0);
        if e.kind == "input" {
            p_input += p_out;
        }
        let overload = e.imax.map(|m| i_out > m).unwrap_or(false);
        if overload {
            warnings.push(format!(
                "{} ({}) delivers {:.2} A, rated {:.2} A",
                elem_id(e),
                e.part,
                i_out,
                e.imax.unwrap()
            ));
        }
        let sw = is_switching(&e.kind);
        let (eff, eff_note) = eff_at(e, i_out);
        eflows.push(ElemFlow {
            id: elem_id(e),
            refdes: e.refdes.clone(),
            kind: e.kind.clone(),
            part: e.part.clone(),
            from: from.clone(),
            to: to.clone(),
            v_in,
            v_out,
            i_in,
            i_out,
            p_in,
            p_out,
            p_loss,
            imax: e.imax,
            overload,
            off,
            share: feeds.note[i].as_ref().map(|_| share[i]),
            share_note: feeds.note[i].as_ref().map(|n| n.0.clone()).unwrap_or_default(),
            share_estimate: feeds.note[i].as_ref().is_some_and(|n| n.1),
            r: if e.kind == "pass" { e.r } else { 0.0 },
            r_from: r_from[i],
            drop_v: (e.kind == "pass").then_some(i_out * e.r),
            in_at: e.in_ref.clone().unwrap_or_else(|| e.refdes.clone()),
            out_at: e.out_ref.clone().unwrap_or_else(|| e.refdes.clone()),
            eff: sw.then_some(eff),
            eff_estimate: sw && e.eff.is_none() && e.eff_curve.is_empty(),
            eff_curve: sw && !e.eff_curve.is_empty(),
            eff_note: eff_note.filter(|_| sw),
            dropout_v: e.dropout.filter(|_| e.kind == "ldo").map(|d| match e.imax {
                Some(m) if m > 0.0 => d * i_out / m,
                _ => d,
            }),
            dropout_unscaled: e.kind == "ldo" && e.dropout.is_some() && !e.imax.is_some_and(|m| m > 0.0),
            note: e.note.clone(),
        });
    }
    problems.extend(eflows.iter().filter(|e| !e.off).filter_map(check_flow));
    warnings.extend(problems.iter().cloned());
    let ratings = check_ratings(&elems, &eflows, &series);
    warnings.extend(ratings.iter().filter(|r| r.status == "over").map(|r| r.text.clone()));
    // rails with depth from the inputs, and from the rails nothing feeds
    let mut depth: HashMap<String, usize> = HashMap::new();
    fn set_depth(
        net: &str,
        d: usize,
        children: &HashMap<String, Vec<usize>>,
        elems: &[(ElemSpec, Option<String>, String)],
        depth: &mut HashMap<String, usize>,
    ) {
        if depth.get(net).is_some_and(|&x| x <= d) {
            return;
        }
        depth.insert(net.to_string(), d);
        for &ci in children.get(net).map(|v| v.as_slice()).unwrap_or(&[]) {
            set_depth(&elems[ci].2, d + 1, children, elems, depth);
        }
    }
    for (_, (e, from, to)) in elems.iter().enumerate().filter(|(i, _)| !feeds.off[*i]) {
        if from.is_none() && e.kind == "input" {
            set_depth(to, 0, &children, &elems, &mut depth);
        }
    }
    for n in nets.iter().filter(|n| !fed.contains_key(*n) && children.contains_key(*n)) {
        set_depth(n, 0, &children, &elems, &mut depth);
    }
    let rails: Vec<RailFlow> = nets
        .iter()
        .map(|n| {
            let il = direct.get(n).copied().unwrap_or(0.0);
            let it = memo.get(n).copied().unwrap_or(0.0);
            RailFlow {
                net: n.clone(),
                voltage: volt.get(n).copied().unwrap_or(0.0),
                i_loads: il,
                i_children: it - il,
                i_total: it,
                fed_by: fed.get(n).map(|f| elem_id(&elems[f[0]].0)),
                feeds: fed
                    .get(n)
                    .filter(|f| f.len() > 1)
                    .map(|f| f.iter().map(|&i| elem_id(&elems[i].0)).collect())
                    .unwrap_or_default(),
                depth: depth.get(n).copied().unwrap_or(99),
            }
        })
        .collect();

    // per component
    let mut comps: Vec<CompPower> = Vec::new();
    let mut idx: HashMap<String, usize> = HashMap::new();
    let mut get = |comps: &mut Vec<CompPower>, r: &str, part: &str, role: &str| -> usize {
        if let Some(&i) = idx.get(r) {
            return i;
        }
        comps.push(CompPower {
            refdes: r.to_string(),
            part: part.to_string(),
            consumption: 0.0,
            loss: 0.0,
            rails: vec![],
            role: role.to_string(),
        });
        idx.insert(r.to_string(), comps.len() - 1);
        comps.len() - 1
    };
    let mut p_loads = 0.0;
    for (l, net) in &loads {
        let p = volt.get(net).copied().unwrap_or(0.0).abs() * l.current;
        p_loads += p;
        let i = get(&mut comps, &l.refdes, &l.part, "load");
        comps[i].consumption += p;
        comps[i].rails.push((net.clone(), l.current, l.basis.clone()));
    }
    let mut p_losses = 0.0;
    for ef in &eflows {
        p_losses += ef.p_loss;
        let role = match ef.kind.as_str() {
            "input" => "input",
            "pass" => "pass-through",
            _ => "regulator",
        };
        let i = get(&mut comps, &ef.refdes, &ef.part, role);
        comps[i].loss += ef.p_loss;
        if comps[i].role == "load" && role != "input" {
            comps[i].role = "load + regulator".into();
        }
    }
    comps.sort_by(|a, b| (b.consumption + b.loss).total_cmp(&(a.consumption + a.loss)));

    // IR-drop setups per rail
    let mut setups: Vec<RailSetup> = Vec::new();
    for n in &nets {
        let Some(f) = fed.get(n) else { continue };
        // one that gives no current (below the rail) is no source of the rail
        let live = f.iter().filter(|&&i| share[i] > 0.0).count();
        let sources = f
            .iter()
            .filter(|&&i| share[i] > 0.0)
            .map(|&i| {
                let e = &elems[i].0;
                let refdes = e.out_ref.clone().unwrap_or_else(|| e.refdes.clone());
                let pass = elems[i].1.as_ref().filter(|_| e.kind == "pass").map(|from| PassSpec {
                    refdes: e.refdes.clone(),
                    from: from.clone(),
                    at: e.in_ref.clone().unwrap_or_else(|| e.refdes.clone()),
                    r: r_from[i].map(|_| e.r),
                });
                let unlike = mixed.iter().any(|m| m.0 == *n) && e.kind != "pass";
                SourceSpec {
                    refdes,
                    pads: vec![],
                    zout: e.zout,
                    lout: e.lout,
                    fsw: e.fsw.filter(|_| is_switching(&e.kind)),
                    pass,
                    share: (live > 1).then_some(share[i]),
                    v_set: unlike.then(|| e.v_out.or(given.get(n).copied()).unwrap_or(0.0).abs()),
                }
            })
            .collect();
        let mut ls: Vec<LoadSpec> = Vec::new();
        let add = |ls: &mut Vec<LoadSpec>, r: &str, i: f64, origin: &str| {
            if let Some(x) = ls.iter_mut().find(|x| x.refdes == r) {
                x.current += i;
            } else {
                ls.push(LoadSpec { refdes: r.to_string(), current: i, pads: vec![], origin: origin.to_string() });
            }
        };
        for (l, net) in loads.iter().filter(|(_, net)| net == n) {
            let _ = net;
            let at = match parts_of(&l.at)[..] {
                [] => vec![l.refdes.as_str()],
                ref a => a.to_vec(),
            };
            for r in &at {
                add(&mut ls, r, l.current / at.len() as f64, if l.basis.is_empty() { "estimate" } else { &l.basis });
            }
        }
        for &ci in children.get(n).map(|v| v.as_slice()).unwrap_or(&[]) {
            let e = &elems[ci].0;
            let r = e.in_ref.clone().unwrap_or_else(|| e.refdes.clone());
            add(
                &mut ls,
                &r,
                elem_in.get(&ci).copied().unwrap_or(0.0),
                if e.kind == "pass" { "pass-through" } else { "regulator" },
            );
        }
        if ls.is_empty() {
            continue;
        }
        setups.push(RailSetup {
            net: n.clone(),
            voltage: volt.get(n).copied().unwrap_or(0.0),
            sources,
            off: (0..elems.len())
                .filter(|&i| (feeds.off[i] || share[i] == 0.0) && elems[i].2 == *n)
                .map(|i| elems[i].0.refdes.clone())
                .collect(),
            loads: ls,
            ground: false,
            feed: None,
        });
    }

    // parents before children: a pass element's output rail needs its input rail solved first (`chain`)
    setups.sort_by_key(|s| depth.get(&s.net).copied().unwrap_or(usize::MAX));
    let load_flows = loads
        .iter()
        .map(|(l, net)| LoadFlow {
            refdes: l.refdes.clone(),
            net: net.clone(),
            current: l.current,
            at: match parts_of(&l.at)[..] {
                [] => vec![l.refdes.clone()],
                ref a => a.iter().map(|r| r.to_string()).collect(),
            },
        })
        .collect();
    Ok(TreeResult {
        name: spec.name.clone(),
        note: spec.note.clone(),
        rails,
        elements: eflows,
        ratings,
        components: comps,
        p_input,
        p_loads,
        p_losses,
        setups,
        load_nets: loads.iter().map(|(_, n)| n.clone()).collect(),
        loads: load_flows,
        supply: feeds.rails,
        problems,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> TreeSpec {
        serde_json::from_str(
            r#"{
            "rails": [{"net":"VIN","voltage":12},{"net":"5V","voltage":5},{"net":"3V3","voltage":3.3},{"net":"-5V","voltage":-5}],
            "elements": [
              {"refdes":"J1","kind":"input","to":"VIN"},
              {"refdes":"R1","kind":"pass","from":"VIN","to":"VIN_R","r":0.01},
              {"refdes":"U1","kind":"buck","from":"VIN_R","to":"5V","eff":0.9,"imax":1.0},
              {"refdes":"U2","kind":"ldo","from":"5V","to":"3V3","iq":0.001},
              {"refdes":"U3","kind":"inverter","from":"5V","to":"-5V","eff":0.8}
            ],
            "loads": [
              {"refdes":"A","net":"3V3","current":0.5},
              {"refdes":"B","net":"5V","current":0.2},
              {"refdes":"C","net":"-5V","current":0.1}
            ]}"#,
        )
        .unwrap()
    }

    #[test]
    fn balance() {
        let r = solve_tree(&spec(), None).unwrap();
        // energy conservation: input = loads + losses
        assert!((r.p_input - r.p_loads - r.p_losses).abs() < 1e-9, "{} vs {} + {}", r.p_input, r.p_loads, r.p_losses);
        // LDO: input current = output + iq
        let u2 = r.elements.iter().find(|e| e.id == "U2").unwrap();
        assert!((u2.i_in - 0.501).abs() < 1e-12);
        assert!((u2.p_loss - (5.0 * 0.501 - 3.3 * 0.5)).abs() < 1e-12);
        // inverter: |V| used
        let u3 = r.elements.iter().find(|e| e.id == "U3").unwrap();
        assert!((u3.p_in - 0.5 / 0.8).abs() < 1e-12);
        // 5 V rail: 0.2 + 0.501 + 0.125 A
        let r5 = r.rails.iter().find(|x| x.net == "5V").unwrap();
        assert!((r5.i_total - (0.2 + 0.501 + 0.125)).abs() < 1e-12);
        assert!(!r.elements.iter().find(|e| e.id == "U1").unwrap().overload);
        // efficiency: given (U1, U3) or kisi's default as an estimate (none here); LDOs have none
        assert!(r.elements.iter().all(|e| !e.eff_estimate));
        assert_eq!(u2.eff, None);
        let mut s2 = spec();
        s2.elements[2].eff = None;
        let r2 = solve_tree(&s2, None).unwrap();
        let u1 = r2.elements.iter().find(|e| e.id == "U1").unwrap();
        assert!(u1.eff_estimate && u1.eff == Some(DEFAULT_EFF));
        // setups: the 5 V rail is fed by U1 and loads B, U2, U3
        let s5 = r.setups.iter().find(|s| s.net == "5V").unwrap();
        assert_eq!(s5.sources[0].refdes, "U1");
        assert_eq!(s5.loads.len(), 3);
        // pass element: its input current passes through, its output is the input's voltage minus I·R, its loss I²R
        let vr = r.rails.iter().find(|x| x.net == "VIN_R").unwrap();
        let r1 = r.elements.iter().find(|e| e.id == "R1").unwrap();
        assert_eq!(r1.i_in, r1.i_out);
        assert!((vr.voltage - (12.0 - 0.01 * vr.i_total)).abs() < 1e-12, "{}", vr.voltage);
        assert!((r1.p_loss - vr.i_total * vr.i_total * 0.01).abs() < 1e-12);
        assert!((r1.drop_v.unwrap() - 0.01 * vr.i_total).abs() < 1e-15);
        // U1 draws its input at the lower voltage
        let u1 = r.elements.iter().find(|e| e.id == "U1").unwrap();
        assert!((u1.i_in - 5.0 * u1.i_out / (0.9 * vr.voltage)).abs() < 1e-12);
        // setups in tree order: VIN before VIN_R before 5V before 3V3
        let pos = |n: &str| r.setups.iter().position(|s| s.net == n).unwrap();
        assert!(pos("VIN") < pos("VIN_R") && pos("VIN_R") < pos("5V") && pos("5V") < pos("3V3"));
    }

    /// A voltage given for a pass element's output gives way to its input's minus I·R, with a warning when it
    /// contradicts it (a pass element where an LDO was meant); a negative rail drops in magnitude.
    #[test]
    fn pass_output_voltage() {
        let s: TreeSpec = serde_json::from_str(
            r#"{"rails": [{"net":"5V","voltage":5},{"net":"3V3","voltage":3.3},{"net":"5VF","voltage":5},{"net":"-5V","voltage":-5}],
            "elements": [{"refdes":"J1","kind":"input","to":"5V"},{"refdes":"FB1","kind":"pass","from":"5V","to":"3V3","r":1},
              {"refdes":"FB2","kind":"pass","from":"5V","to":"5VF","r":1},
              {"refdes":"J2","kind":"input","to":"-5V"},{"refdes":"FB3","kind":"pass","from":"-5V","to":"-5VF","r":1}],
            "loads": [{"refdes":"A","net":"3V3","current":0.1},{"refdes":"B","net":"5VF","current":0.2},{"refdes":"C","net":"-5VF","current":0.1}]}"#,
        )
        .unwrap();
        let r = solve_tree(&s, None).unwrap();
        let v = |n: &str| r.rails.iter().find(|x| x.net == n).unwrap().voltage;
        assert!((v("3V3") - 4.9).abs() < 1e-12 && (v("5VF") - 4.8).abs() < 1e-12 && (v("-5VF") + 4.9).abs() < 1e-12);
        assert_eq!(r.warnings.iter().filter(|w| w.contains("(pass) feeds it")).count(), 1, "{:?}", r.warnings);
        assert!(r.warnings[0].starts_with("3V3: 3.3 V given, but FB1"));
        assert!((r.p_input - r.p_loads - r.p_losses).abs() < 1e-12);
    }

    /// An efficiency curve: linear in log I, the ends held with a note; with a pass element before the converter
    /// the iteration converges and the power balance stays exact.
    #[test]
    fn efficiency_curve() {
        let e = parse_reg_entry("U1", "", "+12V > +5V buck eff=91%@0.5A,78%@20mA,88%@2A 3A").unwrap().0;
        assert_eq!(e.eff_curve, vec![(0.02, 0.78), (0.5, 0.91), (2.0, 0.88)]);
        let at = |i: f64| eff_at(&e, i);
        assert_eq!((at(0.02), at(0.5), at(2.0)), ((0.78, None), (0.91, None), (0.88, None)));
        // the geometric middle of two points: the mean of their values
        assert!((at((0.02f64 * 0.5).sqrt()).0 - 0.845).abs() < 1e-12 && (at(1.0).0 - 0.895).abs() < 1e-12);
        assert!(at(0.001).0 == 0.78 && at(0.001).1.unwrap().contains("below"));
        assert!(at(3.0).0 == 0.88 && at(3.0).1.unwrap().contains("above") && at(0.0).0 == 0.78);
        // a low efficiency stays as given: 2 % from 12 V for 1 V at 1 A takes 50 W, 49 W of it lost
        let low = parse_reg_entry("U5", "", "+12V > +1V buck eff=2%@1mA,10%@1A 3A").unwrap().0;
        assert!((eff_at(&low, 1e-4).0 - 0.02).abs() < 1e-15 && (eff_at(&low, 1e-3f64.sqrt()).0 - 0.06).abs() < 1e-12);
        let mut t = spec();
        t.elements[2].eff = Some(0.02);
        let r = solve_tree(&t, None).unwrap();
        let u1 = r.elements.iter().find(|e| e.id == "U1").unwrap();
        assert!((u1.eff.unwrap() - 0.02).abs() < 1e-15 && (u1.p_in - u1.p_out / 0.02).abs() < 1e-9, "{u1:?}");
        assert!((r.p_input - r.p_loads - r.p_losses).abs() < 1e-9);
        // two converters with curves, each behind a pass element
        let mut s = spec();
        s.elements[1].r = 0.5;
        s.elements[2].eff_curve = e.eff_curve.clone();
        s.elements[4] = parse_reg_entry("U3", "", "5V > -5V inverter eff=60%@10mA,80%@1A").unwrap().0;
        s.elements.push(parse_reg_entry("R2", "", "5V > 5VR pass r=0.3").unwrap().0);
        s.elements.push(parse_reg_entry("U4", "", "5VR > 1V2@1.2V buck eff=70%@50mA,90%@1A").unwrap().0);
        s.rails.push(RailV { net: "1V2".into(), voltage: 1.2, ..Default::default() });
        for i in [1e-4, 0.3, 1.5] {
            s.loads.truncate(3);
            s.loads.push(LoadDef { refdes: "D".into(), net: "1V2".into(), current: i, ..Default::default() });
            let r = solve_tree(&s, None).unwrap();
            assert!(r.warnings.iter().all(|w| !w.contains("converge")), "{:?}", r.warnings);
            assert!((r.p_input - r.p_loads - r.p_losses).abs() < 1e-9, "{i} A");
            let f = |id: &str| r.elements.iter().find(|e| e.id == id).unwrap().clone();
            let (u1, u4, r1) = (f("U1"), f("U4"), f("R1"));
            // consistent: each efficiency is the curve's at the solved current, each input at the solved voltage
            assert!((u1.eff.unwrap() - eff_at(&s.elements[2], u1.i_out).0).abs() < 1e-12 && u1.eff_curve);
            assert!((u1.p_out / u1.p_in - u1.eff.unwrap()).abs() < 1e-9 && !u1.eff_estimate);
            assert!((u4.v_in - (5.0 - 0.3 * u4.i_in)).abs() < 1e-9 && (u1.v_in - (12.0 - 0.5 * r1.i_in)).abs() < 1e-9);
            assert_eq!(u4.eff_note.is_some(), i < 0.05 || i > 1.0);
        }
        // more than the pass resistance lets through: said, not hidden
        s.elements[1].r = 50.0;
        assert!(solve_tree(&s, None).unwrap().warnings.iter().any(|w| w.contains("does not converge")));
    }

    #[test]
    fn overload_and_cycle() {
        let mut s = spec();
        s.loads[1].current = 2.0;
        s.elements[2].ilim = Some(1.5);
        let r = solve_tree(&s, None).unwrap();
        assert!(r.elements.iter().find(|e| e.id == "U1").unwrap().overload);
        assert_eq!((r.ratings[0].key, r.ratings[0].status), ("ilim", "over"));
        assert!(r.warnings.iter().any(|w| w.contains("current limit of 1.5 A")));
        s.elements.push(ElemSpec {
            refdes: "X".into(),
            kind: "pass".into(),
            from: Some("3V3".into()),
            to: "VIN".into(),
            ..Default::default()
        });
        // VIN has the input and X as alternatives: the input's 12 V feed it; X closes a loop only when chosen
        assert!((solve_tree(&s, None).unwrap().p_input - r.p_input).abs() < 1e-9);
        let x = SupplyPick { rail: "VIN".into(), source: "X".into(), by: "viewer".into() };
        let e = solve_tree_with(&s, None, &[x]).unwrap_err();
        assert!(e.contains("loop in the power tree") && e.contains("VIN=X"), "{e}");
        s.elements.remove(0);
        assert!(solve_tree(&s, None).unwrap_err().starts_with("loop in the power tree at"));
    }

    fn tree(rails: &str, elements: &str, loads: &str) -> TreeResult {
        let t = format!(r#"{{"rails": [{rails}], "elements": [{elements}], "loads": [{loads}]}}"#);
        solve_tree(&serde_json::from_str(&t).unwrap(), None).unwrap()
    }

    /// A pass element cannot lose more volts than its input has; above a tenth of them is a warning.
    #[test]
    fn pass_loses_its_input() {
        let run = |r: f64| {
            tree(
                r#"{"net":"A","voltage":5},{"net":"B","voltage":5}"#,
                &format!(
                    r#"{{"refdes":"J1","kind":"input","to":"A"}}, {{"refdes":"R1","kind":"pass","from":"A","to":"B","r":{r}}}"#
                ),
                r#"{"refdes":"U1","net":"B","current":1}"#,
            )
        };
        assert!(run(0.4).problems.is_empty());
        let t = run(1.0);
        assert!(t.problems.len() == 1 && t.problems[0].contains("lose 1 V, 20 % of the 5 V of A"), "{:?}", t.problems);
        let t = run(10.0);
        assert!(t.problems[0].starts_with("error: R1: 1.000 A through 10 Ω lose 10 V, but A has only 5 V"));
        assert_eq!(t.problems, t.warnings);
    }

    /// A type in capitals is the type; an unknown one and a pass element without any resistance are named.
    #[test]
    fn kinds_and_missing_resistance() {
        let run = |kind: &str, r: &str| {
            tree(
                r#"{"net":"A","voltage":5},{"net":"B","voltage":3.3},{"net":"C","voltage":3.3}"#,
                &format!(
                    r#"{{"refdes":"J1","kind":"INPUT","to":"A"}}, {{"refdes":"U1","kind":"{kind}","from":"A","to":"B"}}, {{"refdes":"R1","kind":"pass","from":"B","to":"C"{r}}}"#
                ),
                r#"{"refdes":"U2","net":"C","current":1}"#,
            )
        };
        let t = run("LDO", r#","r":0.1"#);
        assert!((t.p_input - 5.0).abs() < 1e-9 && t.warnings.is_empty(), "{} {:?}", t.p_input, t.warnings);
        let t = run("ldo", "");
        assert!(
            t.warnings.len() == 1 && t.warnings[0].contains("without a resistance") && t.warnings[0].contains("R1")
        );
        assert!(run("bcuk", r#","r":0.1"#).warnings[0].starts_with("U1: type 'bcuk' unknown"));
    }

    /// 1.8 V in, 3.3 V out of an LDO: 1.8 W in, 3.3 W out – no loss of 0 W without a word.
    #[test]
    fn more_out_than_in() {
        let t = tree(
            r#"{"net":"A","voltage":1.8},{"net":"B","voltage":3.3}"#,
            r#"{"refdes":"J1","kind":"input","to":"A"}, {"refdes":"U1","kind":"ldo","from":"A","to":"B"}"#,
            r#"{"refdes":"U2","net":"B","current":1}"#,
        );
        assert!(
            t.problems.len() == 1
                && t.problems[0].starts_with("error: U1 (ldo) gives 3.3 W and takes 1.8 W")
                && t.problems[0].contains("cannot make 3.3 V from 1.8 V"),
            "{:?}",
            t.problems
        );
    }

    /// A rail that nothing feeds is a root of its own and named; a converter on a rail of unknown voltage draws no
    /// 10⁹ A from it.
    #[test]
    fn rail_nothing_feeds() {
        let t = tree(
            r#"{"net":"A","voltage":5},{"net":"B","voltage":3.3}"#,
            r#"{"refdes":"U1","kind":"buck","from":"A","to":"B","eff":0.9}"#,
            r#"{"refdes":"U2","net":"B","current":1}, {"refdes":"U3","net":"A","current":0.1}"#,
        );
        assert!(
            t.problems.len() == 1 && t.problems[0].starts_with("A supplies U1, U3, but no element feeds it"),
            "{:?}",
            t.problems
        );
        assert_eq!(t.rails.iter().map(|r| r.depth).collect::<Vec<_>>(), [0, 1]);
        let t = tree(
            r#"{"net":"A","voltage":0},{"net":"B","voltage":3.3}"#,
            r#"{"refdes":"J1","kind":"input","to":"A"}, {"refdes":"U1","kind":"buck","from":"A","to":"B","eff":0.9}"#,
            r#"{"refdes":"U2","net":"B","current":1}"#,
        );
        assert!(t.elements[1].i_in == 0.0, "{}", t.elements[1].i_in);
        assert!(t.problems.len() == 1 && t.problems[0].contains("the voltage of A is unknown"), "{:?}", t.problems);
    }
}

// --- power tree from KiCad fields (PI_REG + PI_LOAD) -------------------------------------
//
// PI_REG on a regulator / input / pass element, entries separated by ';':
//
//   +12V > +5V buck 90% 3A out=L3        switching converter, efficiency, rated current,
//                                         component that carries the output current
//   +5V > +3V3 ldo iq=2mA 1A             linear regulator with ground current
//   +3V3 > +3V3A pass r=0.1              ferrite / shunt (series resistance in Ω)
//   +5V > -5V inverter 70%
//   +12V input                            input connector (no source rail)
//   +5V > VCORE@0.9V buck 85%            rail without a voltage in its name: @<V>V
//   +5V > +1V8 buck 88% 2A id=U4A        one IC with several channels: unique id
//   +3V3 > "/Sensors/IMU VDD" pass r=0.5  net name with spaces (hierarchical name): in quotes
//
//   +12V > +3V3 buck eff=78%@20mA,91%@0.5A,88%@2A 3A ilim=4A   efficiency curve over the load, current limit
//   +5V > +3V3 ldo 500mA dropout=0.25V zout=5m lout=50n        dropout at the rated current, output R and L (PDN)
//
// '>' may also be written '->' or '→'. Values: 90% / 0.9, 3A / 500mA, iq=1mA,
// r=10m (Ω; without it the part's PI_SERIES r), in=/out=<refdes>, part=<text>. Loads come from PI_LOAD
// (`+1V0=2.5A, +1V8=300mA` or `+1V0=2W`; `NET=60mA@L32/L33`: the current enters the board at
// these parts' pads, e.g. the inductors of an output stage; `"/Sensors/IMU VDD"=1mA` for a name
// with spaces), the rails from all named nets. Quoting: `field_syntax`.

const KINDS: &[&str] = &["input", "buck", "boost", "ldo", "inverter", "pass", "buck-boost", "sepic"];

/// An efficiency curve "78%@20mA,91%@0.5A" → points (A, 0..1), sorted by the current.
fn parse_eff_curve(s: &str) -> Result<Vec<(f64, f64)>, String> {
    let mut c = Vec::new();
    for p in s.split(',') {
        let bad = || format!("eff '{s}' not readable: '{p}' is no efficiency@current (78%@20mA, with a decimal point)");
        let (e, i) = p.split_once('@').ok_or_else(bad)?;
        let x = efficiency(e).filter(|x| Range::Share.holds(*x)).ok_or_else(bad)?;
        c.push((amps(i).filter(|i| Range::Positive.holds(*i)).ok_or_else(bad)?, x));
    }
    c.sort_by(|a, b| a.0.total_cmp(&b.0));
    if c.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(format!("eff '{s}': two values at one current"));
    }
    Ok(c)
}

/// Said of an entry of such a part that names no type; a hint, no error (`config::check`).
pub const KIND_HINT: &str = "no type given, taken as a buck converter";

/// One PI_REG entry → (element, rail voltages given with '@'); an unreadable value is an error.
pub fn parse_reg_entry(refdes: &str, part: &str, entry: &str) -> Result<(ElemSpec, Vec<(String, f64)>), String> {
    let (el, volts, bad) = read_reg_entry(refdes, part, entry)?;
    bad.into_iter().next().map_or(Ok((el, volts)), Err)
}

/// One PI_REG entry → (element, rail voltages given with '@', a line per value or word that is not readable:
/// ignored, with what stands in for it). An error: the entry has no rails to read.
#[allow(clippy::type_complexity)]
pub fn read_reg_entry(
    refdes: &str,
    part: &str,
    entry: &str,
) -> Result<(ElemSpec, Vec<(String, f64)>, Vec<String>), String> {
    use crate::field_syntax as fs;
    let tight = fs::tight(entry);
    let (lhs, rhs) = fs::split_arrow(&tight).unwrap_or(("", &tight));
    if entry.matches('"').count() % 2 == 1 {
        return Err("unbalanced quotes (a net name with spaces goes in \"…\")".into());
    }
    let mut toks = fs::tokens(rhs).into_iter();
    let mut volts = Vec::new();
    let mut bad = Vec::new();
    let mut rail = |t: &str| -> (String, Option<f64>) {
        let (n, v) = fs::rail_token(t);
        if v == Some(0.0) {
            bad.push(problem(
                &format!("{n}@0V is no supply voltage"),
                "the voltage in the name or from the element before",
            ));
        }
        let v = v.filter(|v| *v != 0.0);
        volts.extend(v.map(|x| (n.clone(), x)));
        (n, v)
    };
    let to_tok = toks.next().ok_or("output rail missing")?;
    let (to, v_out) = rail(to_tok);
    let from = (!lhs.is_empty()).then(|| rail(lhs).0);
    let mut el = ElemSpec { refdes: refdes.to_string(), part: part.to_string(), to, from, v_out, ..Default::default() };
    let mut kind = None;
    for t in toks {
        let tl = t.to_ascii_lowercase();
        if KINDS.contains(&tl.as_str()) {
            kind = Some(tl);
            continue;
        }
        // "90%" and "3A" are eff= and imax= without their key
        let (k, v) = match t.split_once('=') {
            Some((k, v)) => (k.to_ascii_lowercase(), v),
            None if t.ends_with('%') => ("eff".to_string(), t),
            None if amps(t).is_some() && t.ends_with(['A', 'a']) => ("imax".to_string(), t),
            None => {
                bad.push(problem(&format!("'{t}' not understood"), "the rest of the entry stands"));
                continue;
            }
        };
        const EFF: &str = "kisi's default of 85 % (an estimate)";
        let (slot, x, range, instead) = match k.as_str() {
            "eff" if v.contains('@') => {
                match parse_eff_curve(v) {
                    Ok(c) => el.eff_curve = c,
                    Err(e) => bad.push(problem(&e, EFF)),
                }
                continue;
            }
            "eff" => (&mut el.eff, efficiency(v), Range::Share, EFF),
            "imax" => (&mut el.imax, amps(v), Range::Positive, "no rated current, the load is not checked"),
            "ilim" => (&mut el.ilim, amps(v), Range::Positive, "this limit is not checked"),
            "isw" => (&mut el.isw, amps(v), Range::Positive, "this limit is not checked"),
            // below 1 kHz: a unit slip ("2.4mhz" reads as milli)
            "fsw" => (&mut el.fsw, si(v).filter(|f| *f >= 1e3), Range::Positive, "the inductor's ripple is not added"),
            "dropout" => (&mut el.dropout, si(v), Range::NotNegative, "no dropout data, no verdict on the headroom"),
            "zout" => (&mut el.zout, parse_resistance(v), Range::Positive, "kisi's default of 2 mΩ (an estimate)"),
            "lout" => (&mut el.lout, si(v), Range::NotNegative, "kisi's default of 20 nH (an estimate)"),
            "iq" | "r" => {
                let (x, instead) = match k.as_str() {
                    "iq" => (amps(v), "0 A"),
                    _ => (parse_resistance(v), "the part's PI_SERIES r=, else 0 Ω"),
                };
                match in_range(&k, v, x, Range::NotNegative) {
                    Ok(x) if k == "iq" => el.iq = x,
                    Ok(x) => (el.r, el.r_given) = (x, true),
                    Err(e) => bad.push(problem(&e, instead)),
                }
                continue;
            }
            "out" => {
                el.out_ref = Some(v.to_string());
                continue;
            }
            "in" => {
                el.in_ref = Some(v.to_string());
                continue;
            }
            "id" => {
                el.id = fs::unquote(v);
                continue;
            }
            "part" => {
                el.part = fs::unquote(v);
                continue;
            }
            _ => {
                bad.push(problem(&format!("unknown key '{k}'"), "the rest of the entry stands"));
                continue;
            }
        };
        match in_range(&k, v, x, range) {
            Ok(x) => *slot = Some(x),
            Err(e) => bad.push(problem(&e, instead)),
        }
    }
    let named = kind.is_some();
    el.kind = kind.unwrap_or_else(|| if el.from.is_none() { "input".into() } else { "buck".into() });
    if el.kind != "input" && el.from.is_none() {
        return Err("input rail missing (form INPUT > OUTPUT type)".into());
    }
    let prefix: String = refdes.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    if !named && el.from.is_some() && ["D", "FB", "R", "F", "Q", "L"].contains(&prefix.to_uppercase().as_str()) {
        bad.push(format!("{KIND_HINT} – a diode, ferrite, fuse, switch, resistor or choke is a 'pass'"));
    }
    Ok((el, volts, bad))
}

/// Source of a field laid over the footprint from `<board>.kisi.json`
/// (property `<FIELD>#source` = "kind\tnote"): (kind, note).
pub fn field_source<'a>(fp: &'a crate::board::Footprint, field: &str) -> Option<(&'a str, &'a str)> {
    let v = fp.prop(&format!("{}#source", field.to_ascii_uppercase()))?;
    Some(v.split_once('\t').unwrap_or((v, "")))
}

/// The document (with page) or url of a field's kisi.json source (property `<FIELD>#document`).
pub fn field_document<'a>(fp: &'a crate::board::Footprint, field: &str) -> Option<&'a str> {
    fp.prop(&format!("{}#document", field.to_ascii_uppercase()))
}

/// The parts not fitted whose power fields are left out: they draw, feed and pass nothing in this assembly.
pub fn skipped_fields(board: &Board, names: &[&str]) -> Option<String> {
    let list: Vec<String> = names
        .iter()
        .filter_map(|n| {
            let refs: Vec<&str> = board
                .footprints
                .iter()
                .filter(|f| f.dnp && f.prop(n).is_some())
                .map(|f| f.reference.as_str())
                .collect();
            let more = if refs.len() > 12 { format!(" … {} more", refs.len() - 12) } else { String::new() };
            (!refs.is_empty()).then(|| format!("{n} of {}{more}", refs[..refs.len().min(12)].join(", ")))
        })
        .collect();
    (!list.is_empty()).then(|| format!("parts not fitted (DNP or the assembly variant): {} left out", list.join("; ")))
}

/// Power tree from PI_REG / PI_LOAD fields of the fitted parts. Returns None if none has a PI_REG field.
pub fn tree_from_fields(board: &Board) -> Option<(TreeSpec, Vec<String>)> {
    if !board.footprints.iter().any(|f| !f.dnp && f.prop("PI_REG").is_some()) {
        return None;
    }
    let from_cfg =
        board.footprints.iter().any(|f| field_source(f, "PI_REG").is_some() || field_source(f, "PI_LOAD").is_some());
    let name = if from_cfg {
        "from kisi.json / KiCad fields (PI_REG, PI_LOAD)"
    } else {
        "from KiCad fields (PI_REG, PI_LOAD)"
    };
    let mut spec = TreeSpec { name: name.into(), ..Default::default() };
    let mut warnings: Vec<String> = skipped_fields(board, &["PI_REG", "PI_LOAD"]).into_iter().collect();
    // voltages given with '@': (net, V, element, as its output); nets are in the board's spelling, so that "VCORE"
    // and "/P/VCORE" are one
    let mut given: Vec<(String, f64, String, bool)> = Vec::new();
    let part = |r: &str| board.footprints.iter().any(|f| f.reference == r);
    for fp in board.footprints.iter().filter(|f| !f.dnp) {
        let Some(v) = fp.prop("PI_REG") else { continue };
        let entries: Vec<&str> = crate::field_syntax::split_unquoted(v, &[';']);
        for (k, entry) in entries.iter().enumerate() {
            let line = |e: String| format!("{}: PI_REG '{entry}': {e}", fp.reference);
            let (mut el, vs, bad) = match read_reg_entry(&fp.reference, &fp.part_label(), entry) {
                Ok(x) => x,
                Err(e) => {
                    warnings.push(line(format!("{e} – the entry is not used")));
                    continue;
                }
            };
            warnings.extend(bad.into_iter().map(line));
            // the pads that carry the current name the rail: out= and in= before the part itself
            let mut net = |n: &str, at: &Option<String>| -> Option<String> {
                let at: Vec<&str> = at.iter().map(String::as_str).collect();
                match crate::pi::field_net(board, n, &fp.reference, &at) {
                    Ok(x) => Some(x),
                    Err(e) if crate::pi::nets_named(board, n).is_empty() => {
                        warnings.push(line(format!("{e} – no IR drop for this rail")));
                        Some(n.to_string())
                    }
                    Err(e) => {
                        warnings.push(line(format!("{e} – the entry is not used")));
                        None
                    }
                }
            };
            let to = net(&el.to, &el.out_ref);
            let from = el.from.as_deref().map(|n| net(n, &el.in_ref));
            let (Some(to), true) = (to, from != Some(None)) else { continue };
            (el.to, el.from) = (to, from.flatten());
            for (r, key) in [(&el.in_ref, "in="), (&el.out_ref, "out=")] {
                if let Some(r) = r.as_ref().filter(|r| !part(r)) {
                    warnings.push(line(format!("{key}{r}: no part {r} on the board – no IR drop through it")));
                }
            }
            if let Some((_, note)) = field_source(fp, "PI_REG") {
                el.note = note.to_string();
            }
            if el.id.is_empty() && entries.len() > 1 {
                el.id = format!("{}.{}", fp.reference, k + 1);
            }
            if el.dropout.is_some() && el.kind != "ldo" {
                warnings.push(format!("{}: PI_REG dropout= applies to an ldo, not to a {}", el.refdes, el.kind));
            }
            if (el.fsw.is_some() || el.isw.is_some()) && !matches!(el.kind.as_str(), "buck" | "boost") {
                warnings.push(format!(
                    "{}: PI_REG fsw= and isw= apply to a buck or a boost, not to a {} – not checked",
                    el.refdes, el.kind
                ));
            }
            let out = el.v_out.is_some() as usize;
            for (k, (_, x)) in vs.into_iter().enumerate() {
                let n = if k < out { Some(&el.to) } else { el.from.as_ref() };
                given.extend(n.map(|n| (n.clone(), x, elem_id(&el), k < out)));
            }
            spec.elements.push(el);
        }
    }
    // the voltage of a rail: from an entry that feeds it, else from one that draws from it, else its name; an
    // entry that contradicts it is named. Two elements that feed one rail may differ (`solve_tree` switches them)
    given.sort_by_key(|g| !g.3);
    let same = |a: f64, b: f64| (a - b).abs() <= 1e-6 * a.abs().max(b.abs());
    let mut volts: HashMap<String, f64> = HashMap::new();
    for (i, (n, x, id, out)) in given.iter().enumerate() {
        volts.entry(n.clone()).or_insert(*x);
        let mut before = given[..i].iter().filter(|g| g.0 == *n).peekable();
        if let Some((_, y, by, _)) = before.peek().copied().filter(|_| !out) {
            if before.all(|g| !same(g.1, *x)) {
                warnings.push(format!(
                    "rail {n}: two voltages given, {} V by {by} and {} V by {id} – {} V is used",
                    field_num(*y),
                    field_num(*x),
                    field_num(*y)
                ));
            }
        }
    }
    let named =
        |volts: &HashMap<String, f64>, n: &str| volts.get(n).copied().or_else(|| crate::pi::voltage_from_name(n));
    // pass elements (ferrite, shunt) carry the input voltage to their output rail
    let mut derived: Vec<String> = Vec::new();
    for _ in 0..spec.elements.len().min(32) {
        let mut changed = false;
        for e in spec.elements.iter().filter(|e| e.kind == "pass") {
            let Some(v) = e.from.as_ref().and_then(|f| named(&volts, f)) else { continue };
            if named(&volts, &e.to).is_none() {
                volts.insert(e.to.clone(), v);
                derived.push(e.to.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for fp in board.footprints.iter().filter(|f| !f.dnp) {
        let (loads, bad) = crate::pi::read_loads(board, fp);
        warnings.extend(bad);
        // basis: the kisi.json source kind (datasheet, estimate, …) or "field" for a KiCad field
        let (basis, note) = field_source(fp, "PI_LOAD").unwrap_or(("field", ""));
        for l in loads {
            let (current, power) = match (l.unit, named(&volts, &l.net)) {
                ('A', _) => (l.value, None),
                (_, Some(x)) if x.abs() > 0.0 => (l.value / x.abs(), Some(l.value)),
                _ => {
                    warnings.push(format!(
                        "{}: power for {} without known voltage – this load is not used",
                        fp.reference, l.net
                    ));
                    continue;
                }
            };
            spec.loads.push(LoadDef {
                refdes: fp.reference.clone(),
                net: l.net,
                current,
                power,
                part: fp.part_label(),
                basis: basis.into(),
                note: note.into(),
                at: (!l.at.is_empty()).then(|| l.at.join(",")),
            });
        }
    }
    // rails: every net named by an element or a load
    let mut names: Vec<String> = Vec::new();
    for e in &spec.elements {
        for n in e.from.iter().chain(std::iter::once(&e.to)) {
            if !names.contains(n) {
                names.push(n.clone());
            }
        }
    }
    for l in &spec.loads {
        if !names.contains(&l.net) {
            names.push(l.net.clone());
        }
    }
    for n in names {
        let v = named(&volts, &n);
        if v.is_none() {
            warnings.push(format!("rail {n}: voltage unknown (put it in the name or write {n}@1.0V)"));
        }
        spec.rails.push(RailV { derived: derived.contains(&n), net: n, voltage: v.unwrap_or(0.0) });
    }
    Some((spec, warnings))
}

/// Entries on a rail on which their part has no pad: they count in the power budget, the IR drop cannot place them.
pub fn pad_notes(board: &Board, spec: &TreeSpec) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // (a net or a part that the board does not have is named by the fields' reading)
    let missing = |r: &str, net: &str| {
        board.footprints.iter().any(|f| f.reference == r)
            && board.nets.iter().position(|n| n == net).is_some_and(|n| !crate::pi::on_net(board, r, n as u32))
    };
    for e in &spec.elements {
        let ends = [(Some(&e.to), &e.out_ref, "out=", "output"), (e.from.as_ref(), &e.in_ref, "in=", "input")];
        for (net, at, key, what) in ends {
            let (Some(net), r) = (net, at.as_ref().unwrap_or(&e.refdes)) else { continue };
            if missing(r, net) {
                out.push(format!(
                    "{}: PI_REG: {r} has no pad on {net} – no IR drop from there; {key}<part> names the part that carries the {what} current (e.g. the inductor)",
                    e.refdes
                ));
            }
        }
    }
    for (i, l) in spec.loads.iter().enumerate() {
        if spec.loads[..i].iter().any(|x| (&x.refdes, &x.net, &x.at) == (&l.refdes, &l.net, &l.at)) {
            out.push(format!("{}: PI_LOAD: {} stands twice, both currents count", l.refdes, l.net));
        }
        let at = parts_of(&l.at);
        for r in if at.is_empty() { vec![l.refdes.as_str()] } else { at } {
            if missing(r, &l.net) {
                out.push(format!(
                    "{}: PI_LOAD: {r} has no pad on {} – its current counts in the power budget, not in the IR drop; check the rail, or name the part at whose pads it enters (NET=1A@L1)",
                    l.refdes, l.net
                ));
            }
        }
    }
    out.dedup();
    out
}

/// A number for a field value: up to six significant digits, no trailing zeros ("91", "0.08").
pub fn field_num(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return "0".into();
    }
    let d = (5 - x.abs().log10().floor() as i32).clamp(0, 12) as usize;
    let s = format!("{x:.d$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// A current for a field value: "3A", "600mA", "12.5uA".
pub fn field_amps(a: f64) -> String {
    let m = a.abs();
    if m >= 1.0 || m == 0.0 {
        format!("{}A", field_num(a))
    } else if m >= 1e-3 {
        format!("{}mA", field_num(a * 1e3))
    } else {
        format!("{}uA", field_num(a * 1e6))
    }
}

/// A power tree as footprint fields (ref, field name, value): one PI_REG per part (its elements
/// separated by ';'), one PI_LOAD per part – the inverse of `tree_from_fields`, so that a tree edited
/// in the viewer can go into `<board>.kisi.json`. A rail gets `@<V>V` where its voltage does not
/// follow from its name or from the element that feeds it.
pub fn spec_to_fields(spec: &TreeSpec) -> Vec<(String, String, String)> {
    use crate::field_syntax::quote_name;
    let volt = |n: &str| spec.rails.iter().find(|r| r.net == n).map(|r| r.voltage).filter(|v| *v != 0.0);
    let named = |n: &str, v: f64| crate::pi::voltage_from_name(n).is_some_and(|x| (x - v).abs() < 1e-9);
    let fed: Vec<&str> = spec.elements.iter().map(|e| e.to.as_str()).collect();
    let rail = |n: &str, out: bool, from: Option<&str>| -> String {
        let q = quote_name(n);
        match volt(n) {
            // a pass element's output takes its input voltage
            Some(v)
                if out
                    && from.is_some_and(|f| volt(f).is_some_and(|x| (x - v).abs() < 1e-9))
                    && spec.elements.iter().any(|e| e.to == n && e.kind == "pass") =>
            {
                q
            }
            Some(v) if !named(n, v) && (out || !fed.contains(&n)) => format!("{q}@{}V", field_num(v)),
            _ => q,
        }
    };
    let mut out: Vec<(String, String, String)> = Vec::new();
    let push = |r: &str, name: &str, v: String, sep: &str, out: &mut Vec<(String, String, String)>| match out
        .iter_mut()
        .find(|x| x.0 == r && x.1 == name)
    {
        Some(x) => x.2 = format!("{}{sep}{v}", x.2),
        None => out.push((r.to_string(), name.to_string(), v)),
    };
    for (k, e) in spec.elements.iter().enumerate() {
        let mut t = match &e.from {
            Some(f) => format!("{} > {}", rail(f, false, None), rail(&e.to, true, Some(f))),
            None => rail(&e.to, true, None),
        };
        // the voltage written at this output (alternative sources may differ)
        if let Some(v) = e.v_out {
            let q = quote_name(&e.to);
            let q = if named(&e.to, v) { q } else { format!("{q}@{}V", field_num(v)) };
            t = e.from.as_ref().map_or(q.clone(), |f| format!("{} > {q}", rail(f, false, None)));
        }
        t.push(' ');
        t.push_str(if e.kind.is_empty() { "buck" } else { &e.kind });
        if !e.eff_curve.is_empty() {
            let c: Vec<String> =
                e.eff_curve.iter().map(|(i, x)| format!("{}%@{}", field_num(x * 100.0), field_amps(*i))).collect();
            t.push_str(&format!(" eff={}", c.join(",")));
        } else if let Some(x) = e.eff {
            t.push_str(&format!(" {}%", field_num(x * 100.0)));
        }
        if let Some(x) = e.imax {
            t.push_str(&format!(" {}", field_amps(x)));
        }
        if e.iq > 0.0 {
            t.push_str(&format!(" iq={}", field_amps(e.iq)));
        }
        if e.r > 0.0 || e.r_given {
            t.push_str(&format!(" r={}", field_num(e.r)));
        }
        if let Some(x) = e.dropout {
            t.push_str(&format!(" dropout={}V", field_num(x)));
        }
        if let Some(x) = e.ilim {
            t.push_str(&format!(" ilim={}", field_amps(x)));
        }
        if let Some(x) = e.fsw {
            t.push_str(&format!(" fsw={}MHz", field_num(x / 1e6)));
        }
        if let Some(x) = e.isw {
            t.push_str(&format!(" isw={}", field_amps(x)));
        }
        if let Some(x) = e.zout {
            t.push_str(&format!(" zout={}", field_num(x)));
        }
        if let Some(x) = e.lout {
            t.push_str(&format!(" lout={}n", field_num(x * 1e9)));
        }
        if let Some(x) = &e.in_ref {
            t.push_str(&format!(" in={x}"));
        }
        if let Some(x) = &e.out_ref {
            t.push_str(&format!(" out={x}"));
        }
        // ids the field reading gives anyway (the part, or part.N for several entries) are left out
        let auto = e.id.is_empty()
            || e.id == e.refdes
            || e.id.strip_prefix(&format!("{}.", e.refdes)).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()));
        if !auto {
            t.push_str(&format!(" id={}", quote_name(&e.id)));
        }
        let _ = k;
        push(&e.refdes, "PI_REG", t, "; ", &mut out);
    }
    for l in &spec.loads {
        let at =
            l.at.as_deref()
                .map(|a| {
                    format!("@{}", a.split(',').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>().join("/"))
                })
                .unwrap_or_default();
        push(
            &l.refdes,
            "PI_LOAD",
            format!(
                "{}={}{at}",
                quote_name(&l.net),
                l.power.map_or(field_amps(l.current), |w| format!("{}W", field_num(w)))
            ),
            ", ",
            &mut out,
        );
    }
    out
}

#[cfg(test)]
mod field_tests {
    use super::*;

    /// A tree written as fields reads back as the same tree.
    #[test]
    fn spec_to_fields_round_trip() {
        let pcb = r#"(kicad_pcb (version 20240108) (generator "pcbnew") (layers (0 "F.Cu" signal) (31 "B.Cu" signal))
  (net 0 "") (net 1 "+12V") (net 2 "VSYS") (net 3 "+3V3") (net 4 "/Power/IMU VDD") (net 5 "VBAT") (net 6 "+1V8") (net 7 "VC") (net 8 "VD") (net 9 "VE")
  (footprint "J" (layer "F.Cu") (at 0 0) (property "Reference" "J1") (property "Value" "x") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "+12V")))
  (footprint "U" (layer "F.Cu") (at 1 0) (property "Reference" "U1") (property "Value" "x") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 2 "VSYS")))
  (footprint "U" (layer "F.Cu") (at 2 0) (property "Reference" "U2") (property "Value" "x") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 3 "+3V3")))
  (footprint "L" (layer "F.Cu") (at 3 0) (property "Reference" "L2") (property "Value" "x") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 3 "+3V3")))
  (footprint "FB" (layer "F.Cu") (at 4 0) (property "Reference" "FB1") (property "Value" "x") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 4 "/Power/IMU VDD")))
  (footprint "U" (layer "F.Cu") (at 5 0) (property "Reference" "U5") (property "Value" "x") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 4 "/Power/IMU VDD")))
  (footprint "U" (layer "F.Cu") (at 6 0) (property "Reference" "U6") (property "Value" "x") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 3 "+3V3"))))"#;
        let mut b = crate::load_pcb(pcb).unwrap();
        let fields = [
            ("J1", "PI_REG", "+12V input; VBAT@3.7V input"),
            ("U1", "PI_REG", "+12V > VSYS@5V buck 91% 3A iq=12.5u; +12V > VC@1V buck eff=78%@20mA,91%@0.5A ilim=4A zout=2.5m lout=22.5n; +12V > VD@11V ldo 1A dropout=0.25V; +12V > VE pass r=0"),
            ("U2", "PI_REG", "VSYS > +3V3 buck 88% 600mA out=L2 id=U2-BUCK; VSYS > +1V8 ldo iq=2mA 150mA"),
            ("FB1", "PI_REG", "+3V3 > \"/Power/IMU VDD\" pass r=0.5"),
            ("U5", "PI_LOAD", "\"/Power/IMU VDD\"=0.9mA"),
            ("U6", "PI_LOAD", "+3V3=120mA, +1V8=2.5mA@U2"),
        ];
        for (r, n, v) in fields {
            b.footprints.iter_mut().find(|f| f.reference == r).unwrap().props.push((n.into(), v.into()));
        }
        let (spec, w) = tree_from_fields(&b).unwrap();
        assert!(w.iter().all(|x| !x.contains("PI_")), "{w:?}");
        let out = spec_to_fields(&spec);
        let mut b2 = crate::load_pcb(pcb).unwrap();
        for (r, n, v) in &out {
            b2.footprints.iter_mut().find(|f| &f.reference == r).unwrap().props.push((n.clone(), v.clone()));
        }
        let (spec2, _) = tree_from_fields(&b2).unwrap();
        // numbers to 12 digits (900uA reads back as 9.000000000000001e-4)
        fn round(v: serde_json::Value) -> serde_json::Value {
            match v {
                serde_json::Value::Number(n) => serde_json::json!(format!("{:.12e}", n.as_f64().unwrap())),
                serde_json::Value::Array(a) => serde_json::Value::Array(a.into_iter().map(round).collect()),
                serde_json::Value::Object(m) => {
                    serde_json::Value::Object(m.into_iter().map(|(k, v)| (k, round(v))).collect())
                }
                x => x,
            }
        }
        let j = |s: &TreeSpec| round(serde_json::to_value((&s.rails, &s.elements, &s.loads)).unwrap()).to_string();
        assert_eq!(j(&spec), j(&spec2), "{out:#?}");
        let get = |r: &str, n: &str| out.iter().find(|x| x.0 == r && x.1 == n).map(|x| x.2.as_str());
        let u1 = get("U1", "PI_REG").unwrap();
        assert!(u1.starts_with("+12V > VSYS@5V buck 91% 3A iq=12.5uA; "));
        assert!(u1.contains("buck eff=78%@20mA,91%@500mA ilim=4A zout=0.0025 lout=22.5n;"), "{u1}");
        assert!(u1.contains("ldo 1A dropout=0.25V;") && u1.ends_with("pass r=0"), "{u1}");
        assert_eq!(get("FB1", "PI_REG"), Some("+3V3 > \"/Power/IMU VDD\" pass r=0.5"));
        assert_eq!(get("U6", "PI_LOAD"), Some("+3V3=120mA, +1V8=2.5mA@U2"));
        assert_eq!(
            (field_num(0.91 * 100.0), field_amps(0.0125e-3), field_num(0.08)),
            ("91".into(), "12.5uA".into(), "0.08".into())
        );
    }

    #[test]
    fn reg_entries() {
        let (e, _) = parse_reg_entry("U3", "TPS62130", "+12V > +5V buck 90% 3A out=L3").unwrap();
        assert_eq!((e.from.as_deref(), e.to.as_str(), e.kind.as_str()), (Some("+12V"), "+5V", "buck"));
        assert!((e.eff.unwrap() - 0.9).abs() < 1e-9 && (e.imax.unwrap() - 3.0).abs() < 1e-9);
        assert_eq!(e.out_ref.as_deref(), Some("L3"));
        let (e, _) = parse_reg_entry("U5", "", "+5V -> +3V3 ldo iq=2mA 500mA").unwrap();
        assert_eq!(e.kind, "ldo");
        assert!((e.iq - 0.002).abs() < 1e-12 && (e.imax.unwrap() - 0.5).abs() < 1e-12);
        let (e, _) = parse_reg_entry("FB1", "", "+3V3 → +3V3A pass r=50m").unwrap();
        assert!((e.r - 0.05).abs() < 1e-12);
        let r = |v: &str| parse_reg_entry("R1", "", &format!("+3V3 > A pass r={v}")).unwrap().0.r;
        assert_eq!((r("1M"), r("4k7"), r("0.1Ohm"), r("0R1")), (1e6, 4700.0, 0.1, 0.1));
        assert!((r("10mR") - 0.01).abs() < 1e-15 && (r("1m5") - 1.5e-3).abs() < 1e-15);
        let (e, _) = parse_reg_entry("J1", "", "+12V input").unwrap();
        assert!(e.from.is_none() && e.kind == "input");
        let (e, v) = parse_reg_entry("U7", "", "+5V > VCORE@0.9V buck 85%").unwrap();
        assert_eq!(e.to, "VCORE");
        assert_eq!(v, vec![("VCORE".to_string(), 0.9)]);
        // net names with spaces in quotes, also with a voltage; the old forms unchanged
        let (e, v) = parse_reg_entry("FB3", "", "IMU&MIC_3V3 > \"/06 Peripherals/IMU_VDD\" pass r=0.5").unwrap();
        assert_eq!(
            (e.from.as_deref(), e.to.as_str(), e.kind.as_str()),
            (Some("IMU&MIC_3V3"), "/06 Peripherals/IMU_VDD", "pass")
        );
        assert!(v.is_empty() && (e.r - 0.5).abs() < 1e-12);
        let (e, v) = parse_reg_entry(
            "U4",
            "",
            "\"/Power/VIN MAIN\"@12V -> \"/Power/VDD CORE\"@0.9V buck 88% id=U4A part=\"TPS 1\"",
        )
        .unwrap();
        assert_eq!(
            (e.from.as_deref(), e.to.as_str(), e.id.as_str(), e.part.as_str()),
            (Some("/Power/VIN MAIN"), "/Power/VDD CORE", "U4A", "TPS 1")
        );
        assert_eq!(v, vec![("/Power/VDD CORE".to_string(), 0.9), ("/Power/VIN MAIN".to_string(), 12.0)]);
        let (e, _) = parse_reg_entry("J1", "", "\"/In/VBUS 1\"@5V input").unwrap();
        assert!(e.from.is_none() && e.to == "/In/VBUS 1" && e.kind == "input");
        assert!(parse_reg_entry("FB3", "", "+3V3 > \"/06 Peripherals/IMU_VDD pass").is_err());
        assert!(parse_reg_entry("U8", "", "+5V > +3V3 ldo foo").is_err());
        // dropout, current limit, output impedance
        let (e, _) =
            parse_reg_entry("U5", "", "+5V > +3V3 ldo 500mA dropout=250mV ilim=0.8A zout=5m lout=50n").unwrap();
        assert_eq!((e.dropout, e.ilim), (Some(0.25), Some(0.8)));
        assert!((e.zout.unwrap() - 5e-3).abs() < 1e-15 && (e.lout.unwrap() - 50e-9).abs() < 1e-20);
        let (e, _) = parse_reg_entry("U5", "", "+5V > +3V3 buck 90% fsw=2.4MHz isw=2.7A out=L1").unwrap();
        assert!((e.fsw.unwrap() - 2.4e6).abs() < 1e-3 && e.isw == Some(2.7));
        let spec = TreeSpec { elements: vec![e], ..Default::default() };
        let f = spec_to_fields(&spec);
        assert!(format!("{f:?}").contains("fsw=2.4MHz isw=2.7A"), "{f:?}");
        // one efficiency in every form
        for v in ["90%", "eff=90%", "eff=0.9", "eff=90", "eff = 90 %"] {
            let (e, _) = parse_reg_entry("U3", "", &format!("+12V > +5V buck {v}")).unwrap();
            assert!((e.eff.unwrap() - 0.9).abs() < 1e-12 && e.eff_curve.is_empty(), "{v}");
        }
        for bad in [
            "dropout=x",
            "fsw=2.4mhz",
            "fsw=x",
            "isw=0",
            "dropout=-1",
            "ilim=0",
            "ilim=",
            "zout=0",
            "zout=-2m",
            "zout=nan",
            "lout=x",
            "eff=90%@",
            "eff=90%@0A",
            "eff=120%@1A",
            "eff=0%@1A",
            "eff=80%@1A,90%",
            "eff=80%@1A,90%@1A",
            "eff=90,5%@1A",
        ] {
            assert!(parse_reg_entry("U5", "", &format!("+5V > +3V3 ldo {bad}")).is_err(), "{bad}");
        }
        assert!(parse_reg_entry("U9", "", "+3V3 ldo").is_err());
        // the lenient reading keeps the element, ignores the value and says what stands in for it
        let read = |e: &str| read_reg_entry("U1", "", e).unwrap();
        let (e, _, bad) = read("+12V > +5V buck eff=9O% imax=1,5.A iq=-1A 2A r=nan foo");
        assert_eq!((e.kind.as_str(), e.eff, e.imax, e.iq, e.r_given), ("buck", None, Some(2.0), 0.0, false));
        assert_eq!(
            bad,
            [
                "eff '9O%' not readable – ignored: kisi's default of 85 % (an estimate)",
                "imax '1,5.A' not readable – ignored: no rated current, the load is not checked",
                "iq '-1A' out of range (0 or above) – ignored: 0 A",
                "r 'nan' not readable – ignored: the part's PI_SERIES r=, else 0 Ω",
                "'foo' not understood – ignored: the rest of the entry stands",
            ]
        );
        // a diode without a type: a hint, for a part of another kind the default as it is
        let hint = |r: &str, e: &str| read_reg_entry(r, "", e).unwrap().2.iter().any(|w| w.starts_with(KIND_HINT));
        assert!(hint("D1", "VBUS > VSYS") && hint("FB3", "+3V3 > +3V3A r=0.1"));
        assert!(!hint("U1", "+5V > +3V3") && !hint("D1", "VBUS > VSYS pass") && !hint("RT9013", "+5V > +3V3 ldo"));
        for (t, n) in [("900%", 1), ("0%", 1), ("100%", 0), ("1,5A", 0), ("imax=0", 1), ("inf%", 1), ("infA", 1)] {
            assert_eq!(read(&format!("+12V > +5V buck {t}")).2.len(), n, "{t}");
        }
    }

    /// Hierarchical net names with spaces, quoted in PI_REG, PI_LOAD and PI_SOURCE: the tree,
    /// its loads and the rail setups find the board's nets.
    #[test]
    fn quoted_net_names() {
        let pcb = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
  (net 0 "") (net 1 "+3V3") (net 2 "/06 Peripherals/IMU_VDD") (net 3 "/P/VDD CORE")
  (footprint "R" (layer "F.Cu") (at 0 0) (property "Reference" "J1") (property "PI_REG" "+3V3 input")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "+3V3")))
  (footprint "R" (layer "F.Cu") (at 5 0) (property "Reference" "FB3")
    (property "PI_REG" "+3V3 > \"/06 Peripherals/IMU_VDD\" pass r=0.5; +3V3 > \"/P/VDD CORE\"@0.9V ldo id=X")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 2 "/06 Peripherals/IMU_VDD")))
  (footprint "R" (layer "F.Cu") (at 10 0) (property "Reference" "U11")
    (property "PI_LOAD" "\"/06 Peripherals/IMU_VDD\"=0.9mA, \"/P/VDD CORE\"=10mA")
    (property "PI_SOURCE" "\"/P/VDD CORE\"=0.9V")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 2 "/06 Peripherals/IMU_VDD"))
    (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 3 "/P/VDD CORE"))))"#;
        let b = crate::load_pcb(pcb).unwrap();
        let (spec, w) = tree_from_fields(&b).unwrap();
        assert!(w.is_empty(), "{w:?}");
        let imu = spec.rails.iter().find(|r| r.net == "/06 Peripherals/IMU_VDD").unwrap();
        assert_eq!(imu.voltage, 3.3);
        assert_eq!(spec.rails.iter().find(|r| r.net == "/P/VDD CORE").unwrap().voltage, 0.9);
        assert_eq!(
            spec.loads.iter().map(|l| (l.net.as_str(), (l.current * 1e6).round())).collect::<Vec<_>>(),
            vec![("/06 Peripherals/IMU_VDD", 900.0), ("/P/VDD CORE", 10000.0)]
        );
        let t = solve_tree(&spec, Some(&b)).unwrap();
        assert!(t.warnings.is_empty(), "{:?}", t.warnings);
        assert!((t.rails.iter().find(|r| r.net == "+3V3").unwrap().i_total - (0.9e-3 + 0.01)).abs() < 1e-6);
        let (rails, w) = crate::pi::rails_from_fields(&b);
        assert!(w.is_empty(), "{w:?}");
        let core = rails.iter().find(|r| r.net == "/P/VDD CORE").unwrap();
        assert_eq!((core.voltage, core.sources.len(), core.loads.len()), (0.9, 1, 1));
        assert_eq!(rails.iter().find(|r| r.net == "/06 Peripherals/IMU_VDD").unwrap().loads[0].refdes, "U11");
    }

    /// A part that is not fitted feeds and draws nothing: its PI fields are left out of the tree and of the
    /// rails without one, and named.
    #[test]
    fn parts_not_fitted() {
        let fp = |r: &str, attr: &str, field: &str| {
            format!(
                r#"(footprint "R" (layer "F.Cu") (at 0 0) (property "Reference" "{r}") {field} (attr smd {attr})
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "+5V")))"#
            )
        };
        let board = |src: &str| {
            let parts = [
                fp("J1", "", &format!(r#"(property "{src}" "{}")"#, if src == "PI_REG" { "+5V input" } else { "+5V" })),
                fp(
                    "J2",
                    "dnp",
                    &format!(r#"(property "{src}" "{}")"#, if src == "PI_REG" { "+5V input" } else { "+5V" }),
                ),
                fp("U3", "dnp", r#"(property "PI_LOAD" "+5V=2A")"#),
                fp("U4", "", r#"(property "PI_LOAD" "+5V=1A")"#),
            ];
            crate::load_pcb(&format!(
                r#"(kicad_pcb (version 20241229) (generator "pcbnew") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) (net 0 "") (net 1 "+5V") {})"#,
                parts.join("\n")
            ))
            .unwrap()
        };
        let b = board("PI_REG");
        let (spec, w) = tree_from_fields(&b).unwrap();
        assert_eq!((spec.elements.len(), spec.loads.len(), spec.loads[0].refdes.as_str()), (1, 1, "U4"));
        assert_eq!(w, ["parts not fitted (DNP or the assembly variant): PI_REG of J2; PI_LOAD of U3 left out"]);
        // 5 V · 1 A, not 3 A
        assert!((solve_tree(&spec, Some(&b)).unwrap().p_input - 5.0).abs() < 1e-12);
        let (rails, w) = crate::pi::rails_from_fields(&board("PI_SOURCE"));
        assert_eq!((rails[0].sources.len(), rails[0].loads.len()), (1, 1));
        assert!(w.len() == 1 && w[0].contains("PI_SOURCE of J2; PI_LOAD of U3"), "{w:?}");
    }

    /// The same ranges for a tree that comes as JSON, and no panic on what the fields can hold.
    #[test]
    fn numbers_out_of_range() {
        let s: TreeSpec = serde_json::from_str(
            r#"{"rails": [{"net":"A","voltage":12},{"net":"B","voltage":5}],
            "elements": [{"refdes":"J1","kind":"input","to":"A"},
              {"refdes":"U1","kind":"buck","from":"A","to":"B","eff":9.0,"imax":0,"iq":-1,"eff_curve":[[1,2.0]]}],
            "loads": [{"refdes":"X","net":"B","current":1},{"refdes":"Y","net":"B","current":-3}]}"#,
        )
        .unwrap();
        let r = solve_tree(&s, None).unwrap();
        assert_eq!(r.warnings.len(), 5, "{:?}", r.warnings);
        let u1 = &r.elements[1];
        assert!(u1.eff_estimate && !u1.overload && (u1.i_in - 5.0 / 0.85 / 12.0).abs() < 1e-12);
        let pcb = |load: &str, reg: &str| {
            crate::load_pcb(&format!(
                r#"(kicad_pcb (version 20241229) (generator "pcbnew") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) (net 0 "") (net 1 "+5V") (net 2 "VA")
  (footprint "R" (layer "F.Cu") (at 0 0) (property "Reference" "J1") (property "PI_REG" "+5V input") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "+5V")))
  (footprint "R" (layer "F.Cu") (at 5 0) (property "Reference" "FB1") (property "PI_REG" "{reg}") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "+5V")) (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 2 "VA")))
  (footprint "R" (layer "F.Cu") (at 10 0) (property "Reference" "U3") (property "PI_LOAD" "{load}") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 2 "VA"))))"#
            ))
            .unwrap()
        };
        for (load, reg, p_in, n) in [
            ("VA=1A", "+5V > VA pass r=nan", 5.0, 1),
            ("VA=1A", "+5V > VA pass r=inf", 5.0, 1),
            ("VA=1A", "+5V > VA pass r=-1", 5.0, 1),
            ("VA=1,5A", "+5V > VA pass", 7.5, 0),
            ("VA=infA", "+5V > VA pass", 0.0, 1),
            ("VA=nan", "+5V > VA pass", 0.0, 1),
            ("VA=-1A", "+5V > VA pass", 0.0, 1),
            ("VA=0,5", "+5V > VA pass", 2.5, 0),
            // a power behind a pass element: at its input's voltage
            ("VA=2.5W", "+5V > VA pass", 2.5, 0),
        ] {
            let b = pcb(load, reg);
            let (s, w) = tree_from_fields(&b).unwrap();
            assert_eq!(w.len(), n, "{load} {reg}: {w:?}");
            let r = solve_tree(&s, Some(&b)).unwrap();
            assert!((r.p_input - p_in).abs() < 1e-9, "{load} {reg}: {}", r.p_input);
        }
    }

    /// "VCORE" and "/P/VCORE" are one net with one voltage; an entry that contradicts it is named, 0 V never
    /// replaces a voltage.
    #[test]
    fn one_net_two_spellings() {
        let pcb = |out: &str, load: &str| {
            let nets = ["+5V", "/P/VCORE", "/P/VB"];
            let part = |r: &str, f: &str, v: &str, n: usize| {
                format!(
                    r#"(footprint "R" (layer "F.Cu") (at {n} 0) (property "Reference" "{r}") (property "{f}" "{v}") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net {n} "{}")))"#,
                    nets[n - 1]
                )
            };
            crate::load_pcb(&format!(
                r#"(kicad_pcb (version 20241229) (generator "pcbnew") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) (net 0 "") (net 1 "+5V") (net 2 "/P/VCORE") (net 3 "/P/VB") {} {} {} {})"#,
                part("J1", "PI_REG", "+5V input", 1),
                part("U1", "PI_REG", &format!("+5V > {out} buck 90%"), 2),
                part("FB1", "PI_REG", load, 3),
                part("U3", "PI_LOAD", "/P/VCORE=2A, VB=0.9W", 3),
            ))
            .unwrap()
        };
        let run = |out: &str, load: &str| {
            let b = pcb(out, load);
            let (s, mut w) = tree_from_fields(&b).unwrap();
            let r = solve_tree(&s, Some(&b)).unwrap();
            w.extend(r.warnings.iter().cloned());
            (r, w)
        };
        let (r, w) = run("VCORE@0.9V", "VCORE > VB pass r=0");
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(r.rails.len(), 3);
        // 2 A and 0.9 W at 0.9 V over 90 %
        assert!((r.p_input - 0.9 * 3.0 / 0.9).abs() < 1e-9 && r.p_loads > 2.69, "{}", r.p_input);
        let (r, w) = run("VCORE@0.9V", "/P/VCORE@0V > VB pass r=0");
        assert!(
            (r.p_input - 3.0).abs() < 1e-9 && w.len() == 1 && w[0].contains("VCORE@0V is no supply voltage"),
            "{w:?}"
        );
        let (r, w) = run("VCORE@0.9V", "/P/VCORE@1V > VB pass r=0");
        assert!((r.p_input - 3.0).abs() < 1e-9, "{}", r.p_input);
        assert_eq!(w, ["rail /P/VCORE: two voltages given, 0.9 V by U1 and 1 V by FB1 – 0.9 V is used"]);
    }
}
