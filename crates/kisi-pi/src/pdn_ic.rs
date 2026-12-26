//! PDN seen from every IC (PI-AC, second version).
//!
//! The rail copper on all layers is rasterised (as for the DC drop) into an AC grid: every
//! cell carries its capacitance to the nearest ground copper above and below, neighbouring
//! cells are joined by the plane-pair inductance μ0·d per square plus the sheet resistance of
//! rail and return, vias join the layers with their barrel inductance. Ground is the ideal
//! reference. Decoupling capacitors (ESR, ESL, ground-side mounting, DC-bias-derated C) and
//! the regulators (R + L) are shunts at their pads; every load IC is a port with its rail
//! pins shorted together (pin group).
//!
//! Results per IC: Z(f), the effective loop inductance of every capacitor seen from the IC
//! (path through the plane and vias + mounting + ESL) with a ranking, a target impedance
//! from the IC's own current step (or PI_TARGET), anti-resonances and recommendations
//! (value, package, count, placement radius). Design check, not a signoff PDN simulation.

use crate::board::{Board, Pad};
use crate::copper::{self, Piece, Shape};
use crate::geom::{self, BBox, P};
use crate::isolation::{self, Isolation};
use crate::num::{Cx, EPS0, MU0};
use crate::pdn::{parse_cap, PdnParams};
use crate::pi::{fill_polygon, find_net, is_ground_name, pad_cells, Grid, RailSetup};
use crate::quantity::{in_range, problem, Range};
pub use crate::quantity::{parse_resistance, si};
use crate::series::{BeadBias, SeriesModel, SeriesZ};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::f64::consts::PI;

const COMPONENTS_JSON: &str = include_str!("../../../data/components.json");
const RHO: f64 = 1.72e-8;
/// pin-group short and regulator connection (Ω)
const R_SHORT: f64 = 1e-4;

// --- data (data/components.json, "decoupling") ---------------------------------------------

#[derive(Debug, Clone, Deserialize)]
struct EsrModel {
    k_ohm: f64,
    c_ref_f: f64,
    exp: f64,
    min_ohm: f64,
    max_ohm: f64,
    min_bulk_ohm: f64,
}
#[derive(Debug, Clone, Deserialize)]
struct Bias {
    high_cv: Vec<(f64, f64)>,
    standard: Vec<(f64, f64)>,
    high_cv_from_f: BTreeMap<String, f64>,
}
#[derive(Debug, Clone, Deserialize)]
struct Rated {
    series: Vec<f64>,
    margin: f64,
}
#[derive(Debug, Clone, Deserialize)]
struct Cand {
    value: String,
    package: String,
}
#[derive(Debug, Clone, Deserialize)]
struct Mount {
    value: f64,
}
/// Footprint fields that give a capacitor's rated voltage and dielectric (data/components.json,
/// "decoupling.rating_fields"), each list in its order of precedence.
#[derive(Debug, Clone, Deserialize)]
pub struct RatingFields {
    pub rated_voltage: Vec<String>,
    pub dielectric: Vec<String>,
    pub free_text: Vec<String>,
}
#[derive(Debug, Clone, Deserialize)]
pub struct DecapData {
    esl_nh: BTreeMap<String, f64>,
    esr: EsrModel,
    mount_nh: Mount,
    dc_bias: Bias,
    rated_v: Rated,
    pub rating_fields: RatingFields,
    candidates: Vec<Cand>,
}
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct BeadData {
    pub z100_ohm: f64,
    pub rdc_ohm: f64,
    pub rp_factor: f64,
    pub cp_pf: f64,
    pub dc_bias: crate::series::BiasCurve,
}
/// Series parts in a supply path (data/components.json, "series").
#[derive(Debug, Clone, Deserialize)]
pub struct SeriesData {
    r_max_ohm: f64,
    pub(crate) zero_ohm: f64,
    max_nets: usize,
    pub(crate) bead: BeadData,
    inductor_dcr_ohm: BTreeMap<String, f64>,
    pub(crate) transfer_floor: crate::isolation::Floor,
}
#[derive(Deserialize)]
struct Wrap {
    decoupling: DecapData,
    series: SeriesData,
}

impl SeriesData {
    pub fn builtin() -> Self {
        serde_json::from_str::<Wrap>(COMPONENTS_JSON).expect("data/components.json: series").series
    }
    /// typical DC resistance of a chip inductor by case size (Ω)
    pub(crate) fn dcr(&self, pkg: &str) -> f64 {
        self.inductor_dcr_ohm.get(pkg).or_else(|| self.inductor_dcr_ohm.get("large")).copied().unwrap_or(0.05)
    }
}

fn interp(curve: &[(f64, f64)], x: f64) -> f64 {
    if curve.is_empty() {
        return 1.0;
    }
    if x <= curve[0].0 {
        return curve[0].1;
    }
    for w in curve.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if x <= x1 {
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0).max(1e-12);
        }
    }
    // beyond the rated voltage: continue the last slope, at least 10 %
    let n = curve.len();
    let ((x0, y0), (x1, y1)) = (curve[n - 2], curve[n - 1]);
    (y1 + (y1 - y0) / (x1 - x0).max(1e-12) * (x - x1)).max(0.1)
}

impl DecapData {
    pub fn builtin() -> Self {
        serde_json::from_str::<Wrap>(COMPONENTS_JSON).expect("data/components.json: decoupling").decoupling
    }
    pub(crate) fn esl(&self, pkg: &str) -> f64 {
        self.esl_nh.get(pkg).or_else(|| self.esl_nh.get("large")).copied().unwrap_or(1.5) * 1e-9
    }
    fn esr(&self, pkg: &str, c: f64, dielectric: &str) -> f64 {
        let e = &self.esr;
        let mut r = (e.k_ohm * (e.c_ref_f / c).powf(e.exp)).clamp(e.min_ohm, e.max_ohm);
        if is_bulk(dielectric) || (c >= 47e-6 && pkg == "large") {
            r = r.max(e.min_bulk_ohm);
        }
        r
    }
    /// A class II dielectric (DC-bias derating applies); an unknown one counts as class II from 1 nF on.
    pub fn class2(dielectric: &str, c: f64) -> bool {
        match dielectric {
            "" => c >= 1e-9, // unknown: class II from 1 nF on (assumption)
            d => matches!(d, "X5R" | "X7R" | "X6S" | "X7S" | "X8R" | "X7T" | "X6T" | "Y5V" | "Z5U"),
        }
    }
    /// C(V)/C(0) of a class II MLCC at `v` with rated voltage `vr`.
    fn retention(&self, pkg: &str, c: f64, v: f64, vr: f64, dielectric: &str) -> f64 {
        if !Self::class2(dielectric, c) || vr <= 0.0 {
            return 1.0;
        }
        let from = self
            .dc_bias
            .high_cv_from_f
            .get(pkg)
            .or_else(|| self.dc_bias.high_cv_from_f.get("large"))
            .copied()
            .unwrap_or(1e-5);
        let curve = if c >= from * 0.999 { &self.dc_bias.high_cv } else { &self.dc_bias.standard };
        interp(curve, v.abs() / vr)
    }
    fn rated_assumed(&self, v: f64) -> f64 {
        let need = v.abs() * self.rated_v.margin;
        self.rated_v
            .series
            .iter()
            .copied()
            .find(|&r| r >= need)
            .unwrap_or(*self.rated_v.series.last().unwrap_or(&100.0))
    }
}

fn is_bulk(d: &str) -> bool {
    matches!(d, "POLYMER" | "TANTALUM" | "ELECTROLYTIC")
}

// --- parsing ---------------------------------------------------------------------------------

/// Rated voltage and dielectric from a value text such as "10uF 6.3V X5R" or "100n/16V/X7R".
pub fn value_details(value: &str) -> (Option<f64>, String) {
    let up = value.to_ascii_uppercase();
    let mut rated = None;
    let mut diel = String::new();
    for tok in up.split(|c: char| c.is_whitespace() || c == '/' || c == '_' || c == ',' || c == ';') {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        for d in ["X5R", "X7R", "X6S", "X7S", "X8R", "X7T", "X6T", "Y5V", "Z5U", "C0G", "NP0", "COG", "NPO"] {
            if t == d {
                diel = match d {
                    "COG" | "NPO" | "NP0" => "C0G".into(),
                    x => x.into(),
                };
            }
        }
        if t.contains("POLY") {
            diel = "POLYMER".into();
        } else if t.starts_with("TANT") {
            diel = "TANTALUM".into();
        }
        // "6.3V", "6V3", "16V"
        if let Some(n) = t.strip_suffix('V') {
            if let Ok(v) = n.parse::<f64>() {
                rated = Some(v);
            }
        } else if let Some((a, b)) = t.split_once('V') {
            if !a.is_empty()
                && a.chars().all(|c| c.is_ascii_digit())
                && !b.is_empty()
                && b.chars().all(|c| c.is_ascii_digit())
            {
                rated = format!("{a}.{b}").parse().ok();
            }
        }
    }
    (rated, diel)
}

// --- rated voltage and dielectric from the part's own fields --------------------------------

/// Field names compare without case, spaces and punctuation: "VOLTAGE RATING" = "Voltage_Rating".
fn field_key(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

impl RatingFields {
    /// One of the rating fields (the names compare as in `cap_rating`).
    pub fn contains(&self, name: &str) -> bool {
        let k = field_key(name);
        self.rated_voltage.iter().chain(&self.dielectric).chain(&self.free_text).any(|n| field_key(n) == k)
    }
}

/// A rated voltage in a token: "16V", "6.3V", "16VDC", "1KV", "6V3"; with `bare`, also "16".
fn volt_token(t: &str, bare: bool) -> Option<f64> {
    let t = t.strip_suffix("DC").unwrap_or(t);
    let (num, mult) = if let Some(n) = t.strip_suffix("KV") {
        (n.to_string(), 1e3)
    } else if let Some(n) = t.strip_suffix('V') {
        (n.to_string(), 1.0)
    } else if let Some((a, b)) = t.split_once('V') {
        // "6V3"
        if a.is_empty() || b.is_empty() || !a.chars().chain(b.chars()).all(|c| c.is_ascii_digit()) {
            return None;
        }
        (format!("{a}.{b}"), 1.0)
    } else if bare {
        (t.to_string(), 1.0)
    } else {
        return None;
    };
    if num.is_empty() || !num.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    num.parse::<f64>().ok().map(|v| v * mult)
}

/// Rated voltage from a rating field: "16V", "16 V", "6.3V", "6V3", "6,3 V", "16VDC", "50 V (DC)", "1 kV",
/// a bare "16", or one voltage among other words ("X7R-25V"). None for anything else, for two different
/// voltages and outside 1 V … 20 kV.
pub fn parse_rated_field(s: &str) -> Option<f64> {
    let up = s.trim().to_uppercase().replace(',', ".");
    let compact: String = up.chars().filter(|c| !c.is_whitespace() && !matches!(c, '(' | ')')).collect();
    let v = volt_token(&compact, true).or_else(|| {
        let mut found: Option<f64> = None;
        let tokens = up.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.')).filter(|t| !t.is_empty());
        let toks: Vec<&str> = tokens.collect();
        let mut i = 0;
        while i < toks.len() {
            // "16 V" / "16 VDC" as two tokens
            let joined = match toks.get(i + 1) {
                Some(&n) if matches!(n, "V" | "VDC" | "KV") => {
                    i += 1;
                    format!("{}{n}", toks[i - 1])
                }
                _ => toks[i].to_string(),
            };
            if let Some(v) = volt_token(&joined, false) {
                if found.is_some_and(|f| (f - v).abs() > 1e-9) {
                    return None;
                }
                found = Some(v);
            }
            i += 1;
        }
        found
    })?;
    (1.0..=20e3).contains(&v).then_some(v)
}

/// Dielectric from a dielectric field: "X5R", "x7r", "C0G/NP0", "C0G (NP0)", "NP0", "X7R-25V", "Polymer",
/// "Tantalum", "Aluminum Electrolytic". None when the field names none or two different ones ("X5R/X7R").
pub fn parse_dielectric_field(s: &str) -> Option<String> {
    let up = s.to_uppercase();
    let mut found: Vec<&str> = Vec::new();
    for t in up.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()) {
        let d = match t {
            "X5R" | "X7R" | "X6S" | "X7S" | "X8R" | "X7T" | "X6T" | "Y5V" | "Z5U" => t,
            "C0G" | "COG" | "NP0" | "NPO" => "C0G",
            _ if t.starts_with("POLY") => "POLYMER",
            _ if t.starts_with("TANT") => "TANTALUM",
            "ELECTROLYTIC" | "ALUMINUM" | "ALUMINIUM" => "ELECTROLYTIC",
            _ => continue,
        };
        if !found.contains(&d) {
            found.push(d);
        }
    }
    // an aluminium polymer capacitor is a polymer one
    if found.contains(&"POLYMER") {
        found.retain(|d| *d != "ELECTROLYTIC");
    }
    match found.as_slice() {
        [d] => Some((*d).to_string()),
        _ => None,
    }
}

/// A capacitor's rated voltage and dielectric with where each came from: "PI_CAP", "field <name as on
/// the part>", "value" (the Value text), or None when nothing gives it (the PDN then assumes a rating
/// for class II parts – an estimate).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct CapRating {
    pub rated_v: Option<f64>,
    pub rated_from: Option<String>,
    pub dielectric: Option<String>,
    pub dielectric_from: Option<String>,
    /// capacitance points at a DC bias from PI_CAP (then no rating is needed for the derating)
    pub has_bias_points: bool,
}

impl CapRating {
    /// The PDN model will assume a rated voltage: class II (or unknown) dielectric, no rating, no
    /// capacitance-at-bias points.
    pub fn rating_assumed(&self, c: f64) -> bool {
        self.rated_v.is_none()
            && !self.has_bias_points
            && DecapData::class2(self.dielectric.as_deref().unwrap_or(""), c)
    }
}

/// Rated voltage and dielectric of a capacitor, each from the first that gives it: PI_CAP (already
/// parsed, `pi_cap`), the rating fields of data/components.json in their order, the Value text, the
/// free-text fields (Description). One logic for the PDN, `kisi gaps` and the viewer.
pub fn cap_rating(f: &crate::board::Footprint, pi_cap: Option<&CapField>, names: &RatingFields) -> CapRating {
    let mut r = CapRating { has_bias_points: pi_cap.is_some_and(|x| !x.c_at.is_empty()), ..Default::default() };
    if let Some(x) = pi_cap {
        if let Some(v) = x.rated {
            r.rated_v = Some(v);
            r.rated_from = Some("PI_CAP".into());
        }
        if let Some(d) = &x.dielectric {
            r.dielectric = Some(d.clone());
            r.dielectric_from = Some("PI_CAP".into());
        }
    }
    let field = |want: &str| -> Option<(&str, &str)> {
        let k = field_key(want);
        f.props.iter().find(|(n, v)| field_key(n) == k && !v.trim().is_empty()).map(|(n, v)| (n.as_str(), v.as_str()))
    };
    if r.rated_v.is_none() {
        if let Some((n, v)) =
            names.rated_voltage.iter().filter_map(|w| field(w)).find_map(|(n, v)| parse_rated_field(v).map(|x| (n, x)))
        {
            r.rated_v = Some(v);
            r.rated_from = Some(format!("field {n}"));
        }
    }
    if r.dielectric.is_none() {
        if let Some((n, d)) = names
            .dielectric
            .iter()
            .filter_map(|w| field(w))
            .find_map(|(n, v)| parse_dielectric_field(v).map(|x| (n, x)))
        {
            r.dielectric = Some(d);
            r.dielectric_from = Some(format!("field {n}"));
        }
    }
    let (vt, dt) = value_details(&f.value);
    if r.rated_v.is_none() && vt.is_some() {
        r.rated_v = vt;
        r.rated_from = Some("value".into());
    }
    if r.dielectric.is_none() && !dt.is_empty() {
        r.dielectric = Some(dt);
        r.dielectric_from = Some("value".into());
    }
    for w in &names.free_text {
        if r.rated_v.is_some() && r.dielectric.is_some() {
            break;
        }
        let Some((n, v)) = field(w) else { continue };
        // "SMD CAP Ceramic 100nF-10V-10%-X5R;0201"
        let (vt, dt) = value_details(&v.replace('-', " "));
        if r.rated_v.is_none() {
            if let Some(v) = vt.filter(|v| (1.0..=20e3).contains(v)) {
                r.rated_v = Some(v);
                r.rated_from = Some(format!("field {n}"));
            }
        }
        if r.dielectric.is_none() && !dt.is_empty() {
            r.dielectric = Some(dt);
            r.dielectric_from = Some(format!("field {n}"));
        }
    }
    r
}

/// Capacitor data from a PI_CAP field: "esr=5m esl=0.45n rated=6.3V X5R c@3.3V=2.1u c=10u".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CapField {
    pub c: Option<f64>,
    pub esr: Option<f64>,
    pub esl: Option<f64>,
    pub rated: Option<f64>,
    pub dielectric: Option<String>,
    /// capacitance at a DC bias: (V, F)
    pub c_at: Vec<(f64, f64)>,
}

/// Read a PI_CAP field: what it gives, and a line per key that is not readable (ignored).
pub fn read_pi_cap(s: &str) -> (CapField, Vec<String>) {
    let mut f = CapField::default();
    let mut bad = Vec::new();
    for tok in crate::field_syntax::values(s) {
        let Some((k, v)) = tok.split_once('=') else {
            let (_, d) = value_details(&tok);
            if d.is_empty() {
                bad.push(problem(&format!("PI_CAP: cannot read '{tok}'"), "no such key"));
            } else {
                f.dielectric = Some(d);
            }
            continue;
        };
        let kl = k.to_ascii_lowercase();
        let (slot, range, instead) = match kl.as_str() {
            "esr" => (&mut f.esr, Range::NotNegative, "the package's typical ESR (an estimate)"),
            "esl" => (&mut f.esl, Range::NotNegative, "the package's typical ESL (an estimate)"),
            "rated" | "v" | "vr" => {
                (&mut f.rated, Range::Positive, "a rating field of the part, its Value or an assumed rating")
            }
            "c" => (&mut f.c, Range::Positive, "the Value field"),
            _ if kl.starts_with("c@") => {
                let at = in_range(&format!("PI_CAP {k}"), &k[2..], si(&k[2..]), Range::NotNegative);
                match (at, in_range(&format!("PI_CAP {k}"), v, si(v), Range::Positive)) {
                    (Ok(a), Ok(c)) => f.c_at.push((a, c)),
                    (Err(e), _) | (_, Err(e)) => bad.push(problem(&e, "the other bias points or the derating curve")),
                }
                continue;
            }
            _ => {
                bad.push(problem(&format!("PI_CAP: cannot read '{tok}'"), "no such key"));
                continue;
            }
        };
        match in_range(&format!("PI_CAP {kl}"), v, si(v), range) {
            Ok(x) => *slot = Some(x),
            Err(e) => bad.push(problem(&e, instead)),
        }
    }
    f.c_at.sort_by(|a, b| a.0.total_cmp(&b.0));
    (f, bad)
}

/// `read_pi_cap`, an unreadable key being an error (`kisi config-check`).
pub fn parse_pi_cap(s: &str) -> Result<CapField, String> {
    let (f, bad) = read_pi_cap(s);
    bad.into_iter().next().map_or(Ok(f), Err)
}

/// Impedance of a ferrite bead at 100 MHz from its value: "600R@100MHz", "120 Ohm @ 100 MHz",
/// or a Murata BLM part number ("BLM18PG221SN1": 22·10¹ = 220 Ω).
pub fn bead_z100(v: &str) -> Option<f64> {
    if let Some((a, _)) = v.split_once('@') {
        return parse_resistance(a);
    }
    let u = v.trim().to_ascii_uppercase();
    if u.starts_with("BLM") {
        let d: Vec<u32> = u.chars().skip(7).take(3).filter_map(|c| c.to_digit(10)).collect();
        if d.len() == 3 {
            return Some((d[0] * 10 + d[1]) as f64 * 10f64.powi(d[2] as i32));
        }
    }
    None
}

/// Lp of the bead model Lp ∥ Rp ∥ Cp whose impedance at 100 MHz is `z`: 1/z² = 1/Rp² + (1/ωLp − ωCp)². (An Rp
/// given at or below z: Lp resonates with Cp, the impedance is Rp.)
pub(crate) fn bead_lp(z: f64, rp: f64, cp: f64) -> f64 {
    let w = 2.0 * PI * 1e8;
    1.0 / (w * (w * cp + (1.0 / (z * z) - 1.0 / (rp * rp)).max(0.0).sqrt()))
}

/// Whether a part is a ferrite bead: FB…, or L… with a bead's value, or a PI_SERIES z100=.
pub fn is_bead(f: &crate::board::Footprint, s: &SeriesField) -> bool {
    let pre: String = f.reference.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let up = f.value.to_ascii_uppercase();
    pre.eq_ignore_ascii_case("FB")
        || s.z100.is_some()
        || !s.z100_at.is_empty()
        || (pre.eq_ignore_ascii_case("L")
            && (up.contains("FERRITE") || up.contains("BEAD") || bead_z100(&f.value).is_some()))
}

/// What a pass element of the power tree is for the PDN.
pub(crate) fn pass_kind(f: &crate::board::Footprint) -> &'static str {
    let field = f.prop("PI_SERIES").map(|v| read_pi_series(v).0).unwrap_or_default();
    let pre: String = f.reference.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    match pre.to_ascii_uppercase().as_str() {
        "R" | "RN" => "resistor",
        _ if is_bead(f, &field) => "bead",
        "L" => "inductor",
        _ => "pass",
    }
}

/// Series part data from a PI_SERIES field: "dcr=50m l=2.2u", "z100=600 rdc=0.15", "r=10m",
/// "rdc=0.1 lp=1u rp=800 cp=1p", a bead under DC current "z100@0.5A=35"; ratings (checked in the power tree): "irated=1A isat=3.2A irms=2.5A p=0.25W".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeriesField {
    pub r: Option<f64>,
    pub l: Option<f64>,
    pub z100: Option<f64>,
    /// a bead's |Z| at 100 MHz at a DC current: (A, Ω)
    pub z100_at: Vec<(f64, f64)>,
    pub rp: Option<f64>,
    pub lp: Option<f64>,
    pub cp: Option<f64>,
    /// rated, saturation and RMS current (A), power rating (W)
    pub irated: Option<f64>,
    pub isat: Option<f64>,
    pub irms: Option<f64>,
    pub p: Option<f64>,
}

/// Read a PI_SERIES field: what it gives, and a line per key that is not readable (ignored).
pub fn read_pi_series(s: &str) -> (SeriesField, Vec<String>) {
    let mut f = SeriesField::default();
    let mut bad = Vec::new();
    for tok in crate::field_syntax::values(s) {
        let Some((k, v)) = tok.split_once('=') else {
            bad.push(problem(&format!("PI_SERIES: cannot read '{tok}'"), "no such key"));
            continue;
        };
        let kl = k.to_ascii_lowercase();
        let ohms = || parse_resistance(v).or_else(|| si(v));
        let typical = "the part's Value or the typical value of its kind (an estimate)";
        let (slot, x, range, instead) = match kl.as_str() {
            "r" | "dcr" | "rdc" => (&mut f.r, ohms(), Range::NotNegative, typical),
            "l" => (&mut f.l, si(v), Range::NotNegative, typical),
            "z100" => (&mut f.z100, ohms(), Range::Positive, typical),
            "rp" => (&mut f.rp, ohms(), Range::Positive, typical),
            "lp" => (&mut f.lp, si(v), Range::Positive, typical),
            "cp" => (&mut f.cp, si(v), Range::NotNegative, typical),
            "irated" => (&mut f.irated, si(v), Range::Positive, "this limit is not checked"),
            "isat" => (&mut f.isat, si(v), Range::Positive, "this limit is not checked"),
            "irms" => (&mut f.irms, si(v), Range::Positive, "this limit is not checked"),
            "p" => (&mut f.p, si(v.trim_end_matches(['W', 'w'])), Range::Positive, "this limit is not checked"),
            _ if kl.starts_with("z100@") => {
                let at = in_range(&format!("PI_SERIES {k}"), &k[5..], si(&k[5..]), Range::NotNegative);
                match (at, in_range(&format!("PI_SERIES {k}"), v, ohms(), Range::Positive)) {
                    (Ok(a), Ok(z)) => f.z100_at.push((a, z)),
                    (Err(e), _) | (_, Err(e)) => bad.push(problem(&e, "the other points or the curve over irated=")),
                }
                continue;
            }
            _ => {
                bad.push(problem(&format!("PI_SERIES: cannot read '{tok}'"), "no such key"));
                continue;
            }
        };
        match in_range(&format!("PI_SERIES {kl}"), v, x, range) {
            Ok(x) => *slot = Some(x),
            Err(e) => bad.push(problem(&e, instead)),
        }
    }
    f.z100_at.sort_by(|a, b| a.0.total_cmp(&b.0));
    (f, bad)
}

/// `read_pi_series`, an unreadable key being an error (`kisi config-check`).
pub fn parse_pi_series(s: &str) -> Result<SeriesField, String> {
    let (f, bad) = read_pi_series(s);
    bad.into_iter().next().map_or(Ok(f), Err)
}

/// One entry of a PI_TARGET field: the rail as written (None: any rail), Z (Ω) and fmax (Hz) if given.
struct TargetEntry {
    text: String,
    rail: Option<String>,
    z: f64,
    fmax: Option<f64>,
}

/// The entries of a PI_TARGET field, and a line per entry that is not readable. Entries are separated as in PI_LOAD;
/// `fmax=` (either case) follows after a space or a comma, spaces around `=` and before a unit do not count.
fn target_entries(s: &str) -> (Vec<TargetEntry>, Vec<String>) {
    use crate::field_syntax as fs;
    let (mut out, mut bad): (Vec<TargetEntry>, Vec<String>) = (Vec::new(), Vec::new());
    for item in fs::items(s) {
        let tight = fs::tight(item);
        let (mut rail, mut z, mut fmax) = (None, None, None);
        for tok in fs::tokens(&tight) {
            match fs::rsplit_once_unquoted(tok, '=') {
                Some((k, v)) if k.eq_ignore_ascii_case("fmax") => fmax = Some(v),
                Some((n, v)) => (rail, z) = (Some(fs::unquote(n)), Some(v)),
                None => z = Some(tok),
            }
        }
        let fm = fmax.map(|v| in_range("PI_TARGET fmax", v, si(v), Range::Positive)).transpose();
        let fm = fm.unwrap_or_else(|e| {
            bad.push(problem(&e, "the target applies up to 100 MHz"));
            None
        });
        match (z, out.last_mut()) {
            (Some(z), _) => match in_range("PI_TARGET", z, parse_resistance(z).or_else(|| si(z)), Range::Positive) {
                Ok(x) => out.push(TargetEntry { text: item.to_string(), rail, z: x, fmax: fm }),
                Err(e) => bad.push(problem(&e, OWN_TARGET)),
            },
            // "+1V0=10m, fmax=50M": of the entry before it
            (None, Some(l)) if fmax.is_some() => l.fmax = fm.or(l.fmax),
            _ => bad.push(problem(&format!("PI_TARGET '{item}' without a value (form NET=10m)"), OWN_TARGET)),
        }
    }
    (out, bad)
}

/// What stands in for a target that is not used.
const OWN_TARGET: &str = "kisi's target from the IC's own current step";

/// The targets of a part's PI_TARGET field: (net, None: any rail; Ω; fmax in Hz if given), and a line per entry that
/// is not used: not readable, a rail the board does not have or on which the part has no pad.
#[allow(clippy::type_complexity)]
pub fn read_pi_target(
    board: &Board,
    fp: &crate::board::Footprint,
) -> (Vec<(Option<u32>, f64, Option<f64>)>, Vec<String>) {
    let (entries, mut bad) = target_entries(fp.prop("PI_TARGET").unwrap_or(""));
    let mut out = Vec::new();
    for t in entries {
        let net = match &t.rail {
            None => None,
            Some(n) => match crate::pi::resolve_net(board, n, &[&fp.reference]) {
                Ok(id) if crate::pi::on_net(board, &fp.reference, id) => Some(id),
                Ok(id) => {
                    let why = format!("PI_TARGET '{}': {} has no pad on {}", t.text, fp.reference, board.net_name(id));
                    bad.push(problem(&why, OWN_TARGET));
                    continue;
                }
                Err(e) => {
                    bad.push(problem(&format!("PI_TARGET '{}': {e}", t.text), OWN_TARGET));
                    continue;
                }
            },
        };
        out.push((net, t.z, t.fmax));
    }
    (out, bad.into_iter().map(|b| format!("{}: {b}", fp.reference)).collect())
}

// --- results -------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct CapResult {
    pub refdes: String,
    /// net of the capacitor's supply pad
    pub net: String,
    pub value: String,
    pub package: String,
    pub at: P,
    /// footprint outline from its pads: [x0, y0, x1, y1] (mm)
    pub bbox: [f64; 4],
    pub layer: u16,
    /// nominal and effective (DC-bias derated) capacitance (F)
    pub c_nom: f64,
    pub c_eff: f64,
    pub dielectric: String,
    /// where the dielectric came from: "PI_CAP", "field <name>", "value" or "" (unknown)
    pub dielectric_from: String,
    pub rated_v: Option<f64>,
    pub rated_assumed: bool,
    /// where the rated voltage came from: "PI_CAP", "field <name>", "value", "assumed" (an estimate) or ""
    pub rated_from: String,
    pub esr: f64,
    pub esl: f64,
    /// ground-side mounting inductance: pad → via → ground (H)
    pub l_gnd: f64,
    /// "PI_CAP" (kisi.json / field) or "estimate"
    pub source: String,
    /// smallest path inductance to any IC (H) and that IC
    pub l_path_min: Option<f64>,
    pub nearest_ic: Option<String>,
    pub flags: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CapLink {
    /// index into `IcPdnResult::caps`
    pub cap: usize,
    pub refdes: String,
    /// loop inductance IC → plane / vias → capacitor pad (H), without the capacitor itself
    pub l_path: f64,
    pub r_path: f64,
    /// l_path + ground-side mounting + ESL (H)
    pub l_total: f64,
    /// series resonance of the capacitor with l_total (Hz)
    pub srf_hz: f64,
    pub dist_mm: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Peak {
    pub f: f64,
    pub z: f64,
    pub above_target: bool,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Recommendation {
    pub f_lo: f64,
    pub f_hi: f64,
    pub z_max: f64,
    pub value: String,
    pub package: String,
    pub count: usize,
    /// place within this distance of the IC (mm)
    pub radius_mm: f64,
    /// inductance per capacitor allowed at that radius (H)
    pub l_each: f64,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PortResult {
    pub refdes: String,
    /// net of the IC's supply pins (the rail or a net behind series parts)
    pub net: String,
    /// refdes, with the net when the IC draws from several nets of the domain
    pub label: String,
    pub at: P,
    /// footprint outline from its pads: [x0, y0, x1, y1] (mm)
    pub bbox: [f64; 4],
    pub current: f64,
    pub pins: usize,
    pub z: Vec<f64>,
    /// |Z| with the beads without DC bias (None: no derated bead in the domain)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z_unbiased: Option<Vec<f64>>,
    pub target: Option<f64>,
    pub target_source: String,
    /// upper end of the band the target applies to (Hz)
    pub f_max: f64,
    pub above: Vec<(f64, f64)>,
    pub caps: Vec<CapLink>,
    pub peaks: Vec<Peak>,
    pub recommendations: Vec<Recommendation>,
    /// fit of the path inductance over distance: l_path ≈ a + b·ln(r / 1 mm) (H)
    pub spread_fit: Option<(f64, f64)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IcPdnResult {
    pub net: String,
    pub voltage: f64,
    pub freq: Vec<f64>,
    pub ports: Vec<PortResult>,
    pub caps: Vec<CapResult>,
    pub cell_mm: f64,
    pub layers: Vec<u16>,
    pub nodes: usize,
    pub regulators: Vec<String>,
    /// how each regulator output is modelled (R + L)
    pub vrm: Vec<crate::pdn::VrmModel>,
    /// nets of the rail domain: the rail and the nets behind series parts, up to the regulators
    pub domain: Vec<DomainNet>,
    /// series parts inside the domain
    pub series: Vec<SeriesResult>,
    /// the series parts in front of the ICs as filters: isolation in both directions, self and transfer impedances
    pub isolation: Vec<Isolation>,
    /// what |Z21| is not shown below, over `freq` (Ω; a guide value, an estimate)
    pub transfer_floor: Vec<f32>,
    /// where the domain stops (switch nodes, size limit)
    pub boundary: Vec<String>,
    pub warnings: Vec<String>,
    /// the AC grid's elements (`PdnParams::network`), for checks with another solver
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<Network>,
}

/// The network behind a result: nodes 0..n against ground, `links` between two of them, `shunts` to ground.
#[derive(Debug, Clone, Serialize)]
pub struct Network {
    pub n: usize,
    pub links: Vec<(usize, usize, Link)>,
    pub shunts: Vec<(usize, Shunt)>,
    /// label and node of the ICs and of the regulators' outputs
    pub ics: Vec<(String, usize)>,
    pub regulators: Vec<(String, usize)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DomainNet {
    pub net: String,
    pub voltage: f64,
    pub caps: usize,
    pub c_total: f64,
    pub ics: Vec<String>,
    pub regulators: Vec<String>,
}

/// A resistor, inductor, ferrite bead or other pass element between two nets of the domain.
#[derive(Debug, Clone, Serialize)]
pub struct SeriesResult {
    pub refdes: String,
    pub value: String,
    /// "resistor", "inductor", "bead", or "pass": another pass element of the power tree (load switch, fuse, …)
    pub kind: &'static str,
    pub package: String,
    pub at: P,
    /// footprint outline from its pads: [x0, y0, x1, y1] (mm)
    pub bbox: [f64; 4],
    pub from: String,
    pub to: String,
    /// series resistance (Ω) and inductance (H)
    pub r: f64,
    pub l: f64,
    /// bead: parallel R (Ω), L (H), C (F) of the lossy part
    pub rp: Option<f64>,
    pub lp: Option<f64>,
    pub cp: Option<f64>,
    /// |Z| at 100 MHz (Ω), a bead's at its DC current
    pub z100: f64,
    /// "PI_SERIES", "PI_REG pass", "value" or "estimate"
    pub source: String,
    /// bead: its DC current and what it does to `lp`, `rp` and `z100`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bias: Option<BeadBias>,
}

impl SeriesResult {
    /// inductance below the bead's peak (H): what resonates with the capacitors behind it
    fn l_low(&self) -> f64 {
        self.l + self.lp.unwrap_or(0.0)
    }
}

// --- model -----------------------------------------------------------------------------------

/// Branch between two nodes of the AC grid.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    /// plane / trace: sheet resistance of `t_m` copper (rail and return), μ0·d per square, ÷ width factor
    Sheet { t_m: f64, d_m: f64, wf: f64 },
    /// via barrel: L (H), R (Ω)
    Via { l: f64, r: f64 },
    /// pin-group short / regulator tap
    Short,
    /// series part
    Series(SeriesZ),
}

/// Shunt from a node to the ground reference.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shunt {
    /// plane capacitance of a cell (F) with dielectric loss
    Plane { c: f64, tand: f64 },
    /// capacitor: ESR, total series L, C
    Cap { r: f64, l: f64, c: f64 },
    /// regulator: R + L
    Vrm { r: f64, l: f64 },
}

impl Link {
    fn y(&self, f: f64) -> Cx {
        let w = 2.0 * PI * f;
        match *self {
            Link::Sheet { t_m, d_m, wf } => {
                let rs = (RHO / t_m).max((PI * f * MU0 * RHO).sqrt());
                Cx::new(2.0 * rs / wf, w * MU0 * d_m / wf).inv()
            }
            Link::Via { l, r } => Cx::new(r, w * l).inv(),
            Link::Short => Cx::new(1.0 / R_SHORT, 0.0),
            Link::Series(z) => z.z(f).inv(),
        }
    }
}

impl Shunt {
    fn y(&self, f: f64) -> Cx {
        let w = 2.0 * PI * f;
        match *self {
            Shunt::Plane { c, tand } => Cx::new(w * c * tand, w * c),
            Shunt::Cap { r, l, c } => Cx::new(r, w * l - 1.0 / (w * c)).inv(),
            Shunt::Vrm { r, l } => Cx::new(r, w * l).inv(),
        }
    }
}

struct Model {
    n: usize,
    links: Vec<(usize, usize, Link)>,
    shunts: Vec<(usize, Shunt)>,
}

impl Model {
    /// Admittance matrix at f; `plane`, `caps`, `vrm` include those shunts; `ground` adds a
    /// near-ideal tie to the reference at these nodes.
    fn triplets(&self, f: f64, plane: bool, others: bool, ground: &[usize]) -> Vec<(usize, usize, f64, f64)> {
        let mut t = Vec::with_capacity(self.links.len() * 4 + self.shunts.len() + ground.len());
        for &(a, b, l) in &self.links {
            let y = l.y(f);
            t.push((a, a, y.re, y.im));
            t.push((b, b, y.re, y.im));
            t.push((a, b, -y.re, -y.im));
            t.push((b, a, -y.re, -y.im));
        }
        for &(i, s) in &self.shunts {
            let keep = match s {
                Shunt::Plane { .. } => plane,
                _ => others,
            };
            if keep {
                let y = s.y(f);
                t.push((i, i, y.re, y.im));
            }
        }
        for &g in ground {
            t.push((g, g, 1e9, 0.0));
        }
        t
    }
}

fn polygon_area(p: &[P]) -> f64 {
    let n = p.len();
    let mut a = 0.0;
    for i in 0..n {
        a += p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1];
    }
    (a / 2.0).abs()
}

fn fmt_c(c: f64) -> String {
    let (v, u) = if c >= 1e-6 {
        (c * 1e6, "µF")
    } else if c >= 1e-9 {
        (c * 1e9, "nF")
    } else {
        (c * 1e12, "pF")
    };
    format!(
        "{}{}",
        if v >= 10.0 {
            format!("{v:.0}")
        } else {
            format!("{v:.2}").trim_end_matches('0').trim_end_matches('.').to_string()
        },
        u
    )
}

/// A decoupling capacitor as every PDN model takes it (the lumped one and the one per IC): PI_CAP, the part's
/// rating fields, the Value text and the package's typical values, derated to the net's DC voltage.
pub struct CapModel {
    pub c_nom: f64,
    /// at the net's voltage: datasheet points from PI_CAP, else the derating curve of its class
    pub c_eff: f64,
    pub esr: f64,
    pub esl: f64,
    pub pkg: &'static str,
    pub dielectric: String,
    pub rating: CapRating,
    pub rated_v: Option<f64>,
    pub rated_assumed: bool,
    /// the part has a PI_CAP field
    pub from_field: bool,
}

/// The pads of a decoupling capacitor between a rail and ground (`cap_pads`).
pub struct CapPads<'a> {
    /// the supply and the ground pad closest to each other: package, pitch and mounting are taken from them
    pub rail: &'a Pad,
    pub gnd: &'a Pad,
    /// all pads on `rail`'s net
    pub rails: Vec<&'a Pad>,
    /// a feedthrough capacitor's other supply net (its in and out pads lie on two nets)
    pub through: Option<u32>,
}

/// How the copper pads of a part decouple the rails `on`: two pads, several per side (polymer and electrolytic
/// parts, low-inductance MLCCs) or a three-terminal capacitor with its through path in one net or two. Pads without
/// a net – mechanical ones – do not count. A capacitor of its own per net pair (an array) is an error text; None:
/// no capacitor between such a rail and ground.
pub fn cap_pads<'a>(
    f: &crate::board::Footprint,
    pads: &[&'a Pad],
    on: &dyn Fn(u32) -> bool,
    is_gnd: &dyn Fn(u32) -> bool,
) -> Option<Result<CapPads<'a>, String>> {
    // connectors (CN1, CON1) and arrays (CA1) have more pads, too: with more than two a C and its number is a capacitor,
    // another name (CIN1, COUT2) with three or four pads and a capacitance as its value, a connector's or an array's aside
    let number = f.reference.get(1..).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()));
    let name: String = f.reference.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let by_value = pads.len() <= 4
        && !["CN", "CON", "CONN", "CA"].contains(&name.to_uppercase().as_str())
        && crate::pdn::parse_cap(&f.value).is_some();
    if f.dnp || !f.reference.starts_with('C') || pads.len() > 2 && !number && !by_value {
        return None;
    }
    let (gnd, sup): (Vec<&Pad>, Vec<&Pad>) = pads.iter().copied().filter(|p| p.net != 0).partition(|p| is_gnd(p.net));
    let mut nets: Vec<u32> = sup.iter().map(|p| p.net).collect();
    nets.sort_unstable();
    nets.dedup();
    if gnd.is_empty() || !nets.iter().any(|n| on(*n)) {
        return None;
    }
    if nets.len() > 2 {
        return Some(Err(format!(
            "{} ({}): {} nets and ground – a capacitor array is not in the PDN",
            f.reference,
            f.value,
            nets.len()
        )));
    }
    let d = |p: &(&Pad, &Pad)| geom::len(geom::sub(p.0.at, p.1.at));
    let (rail, g) = sup
        .iter()
        .filter(|p| on(p.net))
        .flat_map(|p| gnd.iter().map(move |g| (*p, *g)))
        .min_by(|a, b| d(a).total_cmp(&d(b)))?;
    Some(Ok(CapPads {
        rail,
        gnd: g,
        rails: sup.iter().copied().filter(|p| p.net == rail.net).collect(),
        through: nets.iter().copied().find(|n| *n != rail.net),
    }))
}

impl CapModel {
    /// The model of capacitor `f` with its supply and ground pads at `v` volts, and the unreadable keys of its
    /// field; None without a readable capacitance.
    pub fn of(
        data: &DecapData,
        f: &crate::board::Footprint,
        pr: &Pad,
        pg: &Pad,
        v: f64,
    ) -> (Option<Self>, Vec<String>) {
        let (field, bad) = f.prop("PI_CAP").map(read_pi_cap).map_or((None, vec![]), |(x, b)| (Some(x), b));
        let bad = bad.into_iter().map(|e| format!("{}: {e}", f.reference)).collect();
        let Some(c_nom) = field.as_ref().and_then(|x| x.c).or_else(|| parse_cap(&f.value)) else {
            return (None, bad);
        };
        let pkg = crate::package::chip_package(&f.lib, pr, pg);
        // PI_CAP > the part's rating fields > the Value text > its description (cap_rating)
        let rating = cap_rating(f, field.as_ref(), &data.rating_fields);
        let dielectric = rating.dielectric.clone().unwrap_or_default();
        let assumed = rating.rated_v.is_none() && DecapData::class2(&dielectric, c_nom);
        let rated_v = rating.rated_v.or(assumed.then(|| data.rated_assumed(v)));
        let c_eff = match field.as_ref().filter(|x| !x.c_at.is_empty()) {
            Some(x) => {
                let mut pts = vec![(0.0, c_nom)];
                pts.extend(x.c_at.iter().copied());
                pts.sort_by(|a, b| a.0.total_cmp(&b.0));
                let r: Vec<(f64, f64)> = pts.iter().map(|&(v, c)| (v, c / c_nom)).collect();
                c_nom * interp(&r, v.abs()).max(0.05)
            }
            None => c_nom * data.retention(pkg, c_nom, v, rated_v.unwrap_or(0.0), &dielectric),
        };
        let m = CapModel {
            c_nom,
            c_eff,
            esr: field.as_ref().and_then(|x| x.esr).unwrap_or_else(|| data.esr(pkg, c_nom, &dielectric)),
            esl: field.as_ref().and_then(|x| x.esl).unwrap_or_else(|| data.esl(pkg)),
            pkg,
            dielectric,
            rating,
            rated_v,
            rated_assumed: assumed,
            from_field: field.is_some(),
        };
        (Some(m), bad)
    }
}

/// The warning for `n` capacitors with an assumed rated voltage.
pub fn assumed_rating_text(n: usize, data: &DecapData) -> Option<String> {
    (n > 0).then(|| format!("{n} class II capacitors without rated voltage: the smallest standard rating ≥ {:.1} × the net voltage assumed for the DC-bias derating – an estimate (add it to a rating field such as Voltage Rating, the value or PI_CAP)", data.rated_v.margin))
}

/// The local maxima of a sweep up to `f_hi` that stand 10 % above their valleys (indices).
fn maxima(freq: &[f64], z: &[f64], f_hi: f64) -> Vec<usize> {
    let peak = |i: usize| {
        let valley = |it: &mut dyn Iterator<Item = f64>| it.take_while(|&v| v <= z[i]).fold(z[i], f64::min);
        z[i] > z[i - 1]
            && z[i] >= z[i + 1]
            && z[i] >= 1.1 * valley(&mut z[..i].iter().rev().copied()).max(valley(&mut z[i + 1..].iter().copied()))
    };
    (1..freq.len().saturating_sub(1)).filter(|&i| freq[i] <= f_hi && peak(i)).collect()
}

/// Where the maximum at point `i` of a sweep really lies: near an anti-resonance 1/|Z|² is a parabola over the
/// frequency, here through the point and its neighbours. None: at the point already (its height within 0.5 %).
fn vertex(freq: &[f64], z: &[f64], i: usize) -> Option<f64> {
    let x = |k: usize| (freq[k] / freq[i]).ln();
    let y = |k: usize| z[k].powi(-2);
    let (xa, xb, ya, yb) = (x(i - 1), x(i + 1), y(i - 1) - y(i), y(i + 1) - y(i));
    // y = p·x² + q·x + y(i)
    let p = (ya / xa - yb / xb) / (xa - xb);
    let q = ya / xa - p * xa;
    let v = (-q / (2.0 * p)).clamp(0.9 * xa, 0.9 * xb);
    let gain = -(p * v + q) * v / y(i); // 1/|Z|² falls by this share
    (p > 0.0 && v.is_finite() && v.abs() > 1e-6 && gain > 0.01).then(|| freq[i] * v.exp())
}

/// Refine a sweep of several curves around their maxima, so that an anti-resonance of high Q between two of its
/// points is seen at its height: `eval(f)` gives every curve at `f`. `freq` stays sorted.
pub(crate) fn refine_peaks(
    freq: &mut Vec<f64>,
    z: &mut [Vec<Cx>],
    f_hi: f64,
    eval: &mut dyn FnMut(f64) -> Result<Vec<Cx>, String>,
) -> Result<(), String> {
    // the peaks themselves, then two rounds of points on their flanks (the band above a target, the curve)
    for round in 0..10 {
        let flanks = round >= 8;
        let mut new = Vec::new();
        for c in z.iter() {
            let c: Vec<f64> = c.iter().map(|x| x.abs()).collect();
            for i in maxima(freq, &c, f_hi) {
                if flanks {
                    let mid = |a: f64, b: f64| (b / a > 1.02).then(|| (a * b).sqrt());
                    new.extend(mid(freq[i - 1], freq[i]).into_iter().chain(mid(freq[i], freq[i + 1])));
                } else {
                    new.extend(vertex(freq, &c, i));
                }
            }
        }
        new.sort_by(f64::total_cmp);
        // ports of one rail see the same resonance: one point for all of them
        new.dedup_by(|a, b| *a / *b < 1.0 + 1e-4);
        for f in new {
            let i = freq.partition_point(|&x| x < f);
            if freq.get(i) == Some(&f) {
                continue;
            }
            let v = eval(f)?;
            freq.insert(i, f);
            for (c, v) in z.iter_mut().zip(v) {
                c.insert(i, v);
            }
        }
    }
    Ok(())
}

/// Copper that the board joins and the AC grid does not.
const GRID_LIMIT: &str = "limit of kisi's AC grid, not of the board: the grid has lost copper";

/// A plated barrel of the domain: index in `Board::vias` or `Board::pads`.
#[derive(Clone, Copy)]
enum Hole {
    Via(usize),
    Pad(usize),
}

/// One net's copper on one layer: its pieces with the nodes of their cells (u32::MAX: none), and the piece that a
/// pad or a via (index in the board) belongs to.
#[derive(Default)]
struct Copper {
    pieces: Vec<(Piece, Vec<u32>)>,
    of_pad: HashMap<usize, usize>,
    of_via: HashMap<usize, usize>,
}

impl Copper {
    fn of(board: &Board, g: &Grid, net: u32, l: usize) -> Copper {
        let on = |a: u16, b: u16| (a.min(b) as usize..=a.max(b) as usize).contains(&l);
        let mut shapes: Vec<Shape> = Vec::new();
        for z in board.zones.iter().filter(|z| z.net == net && z.layer as usize == l && z.pts.len() > 2) {
            shapes.push(Shape { polys: vec![z.pts.as_slice().into()], at: None });
        }
        for t in board.tracks.iter().filter(|t| t.net == net && !t.pad && t.layer as usize == l) {
            shapes.push(Shape { polys: vec![crate::pi::capsule(t).into()], at: Some(t.a) });
        }
        let (mut of_pad, mut of_via) = (HashMap::new(), HashMap::new());
        for (k, q) in board.pads.iter().enumerate().filter(|(_, q)| q.net == net && q.layers.contains(&(l as u16))) {
            of_pad.insert(k, shapes.len());
            let polys = crate::board::pad_polygons(q).into_iter().map(Into::into).collect();
            shapes.push(Shape { polys, at: Some(q.at) });
        }
        let rings = shapes.len();
        for (k, v) in board.vias.iter().enumerate().filter(|(_, v)| v.net == net && on(v.from, v.to)) {
            // a ring that may be left out where nothing connects counts as its barrel
            let r = if v.remove_unused.is_some() { v.drill } else { v.size.max(v.drill) } / 2.0;
            of_via.insert(k, shapes.len());
            shapes.push(Shape { polys: vec![copper::ring(v.at, r).into()], at: Some(v.at) });
        }
        let of = copper::pieces_of(&shapes);
        let n = of.iter().max().map_or(0, |x| x + 1);
        let mut parts: Vec<Vec<&Shape>> = vec![Vec::new(); n];
        let mut more = vec![false; n]; // more than the rings of vias
        for (k, (s, &p)) in shapes.iter().zip(&of).enumerate() {
            parts[p].push(s);
            more[p] |= k < rings;
        }
        // (a ring alone on a layer is no copper of the rail there)
        let id: Vec<Option<usize>> =
            more.iter().scan(0, |n, &m| Some(m.then(|| std::mem::replace(n, *n + 1)))).collect();
        let pieces = parts
            .iter()
            .zip(&more)
            .filter(|x| *x.1)
            .map(|(s, _)| {
                let p = copper::raster(g, s);
                let nodes = vec![u32::MAX; p.cu.len()];
                (p, nodes)
            })
            .collect();
        let piece = |m: HashMap<usize, usize>| m.into_iter().filter_map(|(k, s)| Some((k, id[of[s]]?))).collect();
        Copper { pieces, of_pad: piece(of_pad), of_via: piece(of_via) }
    }

    /// The node of piece `p` in the grid's cell (i, j).
    fn node(&self, p: usize, i: usize, j: usize) -> Option<u32> {
        let (piece, nodes) = &self.pieces[p];
        piece.index(i, j).map(|k| nodes[k]).filter(|n| *n != u32::MAX)
    }
}

/// The parts of `model` that hang together: for every node the lowest node of its part; `pieces`: nodes that are one
/// piece of copper on the board, whatever the grid's links say.
fn connected(n: usize, links: &[(usize, usize, Link)], pieces: &[std::ops::Range<usize>]) -> Vec<usize> {
    let mut uf: Vec<usize> = (0..n).collect();
    fn root(uf: &mut [usize], mut x: usize) -> usize {
        while uf[x] != x {
            uf[x] = uf[uf[x]];
            x = uf[x];
        }
        x
    }
    let copper = pieces.iter().flat_map(|r| r.clone().skip(1).map(|k| (r.start, k)));
    for (a, b) in links.iter().map(|l| (l.0, l.1)).chain(copper) {
        let (x, y) = (root(&mut uf, a), root(&mut uf, b));
        uf[x.max(y)] = x.min(y);
    }
    (0..n).map(|k| root(&mut uf, k)).collect()
}

/// A candidate for a series part of the rail domain.
#[derive(Clone, Copy)]
struct SeriesCand {
    fi: u32,
    a: u32,
    b: u32,
    /// the parts whose pads touch `a` and `b` (the part itself, or `in=` / `out=`)
    at: [u32; 2],
    kind: &'static str,
    /// its resistance in the power tree
    r: Option<f64>,
    /// a pass element of the power tree
    tree: bool,
}

/// PDN of `setup` seen from every load IC.
pub fn pdn_ic(board: &Board, setup: &RailSetup, others: &[RailSetup], p: &PdnParams) -> Result<IcPdnResult, String> {
    let data = DecapData::builtin();
    let sdata = SeriesData::builtin();
    let su = board.stackup();
    let ncu = su.n();
    let net = crate::pi::resolve_net(board, &setup.net, &[])?;
    let vrail0 = setup.voltage.abs();
    let mut warnings: Vec<String> = Vec::new();
    let is_gnd = |n: u32| n != 0 && is_ground_name(board.net_name(n));

    // --- rail domain: the rail and the nets behind series parts (resistors up to r_max_ohm,
    // inductors, ferrite beads), up to the regulators. A net at a regulator pin without a rail of
    // its own and without a capacitor to ground (a switch node) ends the domain.
    let setups: Vec<&RailSetup> = std::iter::once(setup).chain(others.iter().filter(|s| s.net != setup.net)).collect();
    let setup_of =
        |n: u32| -> Option<&RailSetup> { setups.iter().copied().find(|s| find_net(board, &s.net) == Some(n)) };
    let mut fp_all: HashMap<u32, Vec<&Pad>> = HashMap::new();
    for pd in board.pads.iter().filter(|q| !q.layers.is_empty()) {
        fp_all.entry(pd.fp).or_default().push(pd);
    }
    // outline of a footprint from all its pads (for the board highlight)
    let fp_bbox = |fi: u32| -> [f64; 4] {
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for q in board.pads.iter().filter(|q| q.fp == fi) {
            let h = 0.5 * q.size[0].max(q.size[1]);
            b = [b[0].min(q.at[0] - h), b[1].min(q.at[1] - h), b[2].max(q.at[0] + h), b[3].max(q.at[1] + h)];
        }
        if b[0].is_finite() {
            b
        } else {
            let a = board.footprints[fi as usize].at;
            [a[0] - 0.5, a[1] - 0.5, a[0] + 0.5, a[1] + 0.5]
        }
    };
    let prefix = |r: &str| r.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_uppercase();
    // candidates: the pass elements of the power tree, then the two-pad parts between two nets
    let mut cands: Vec<SeriesCand> = Vec::new();
    let fp_of = |r: &str| board.footprints.iter().position(|f| f.reference == r && !f.dnp).map(|i| i as u32);
    for (s, src) in setups.iter().flat_map(|s| s.sources.iter().map(move |x| (*s, x))) {
        let Some(ps) = &src.pass else { continue };
        let (Some(a), Some(b)) = (find_net(board, &ps.from), find_net(board, &s.net)) else { continue };
        let (Some(fi), Some(fa), Some(fb)) = (fp_of(&ps.refdes), fp_of(&ps.at), fp_of(&src.refdes)) else { continue };
        if a == b || is_gnd(a) || is_gnd(b) {
            continue;
        }
        let f = &board.footprints[fi as usize];
        let kind = pass_kind(f);
        cands.push(SeriesCand { fi, a, b, at: [fa, fb], kind, r: ps.r, tree: true });
    }
    let is_off = |r: &str, a: u32, b: u32| {
        setups.iter().any(|s| s.off.iter().any(|o| o == r) && find_net(board, &s.net).is_some_and(|n| n == a || n == b))
    };
    let n_tree = cands.len();
    for (fi, f) in board.footprints.iter().enumerate() {
        if f.dnp {
            continue;
        }
        let Some(pads) = fp_all.get(&(fi as u32)) else { continue };
        if pads.len() != 2 {
            continue;
        }
        let (a, b) = (pads[0].net, pads[1].net);
        if a == 0 || b == 0 || a == b || is_gnd(a) || is_gnd(b) || is_off(&f.reference, a, b) {
            continue;
        }
        if cands[..n_tree].iter().any(|c| c.fi == fi as u32 && [(a, b), (b, a)].contains(&(c.a, c.b))) {
            continue;
        }
        let field = f.prop("PI_SERIES").map(|v| read_pi_series(v).0).unwrap_or_default();
        let kind = match prefix(&f.reference).as_str() {
            "R" => match field.r.or_else(|| parse_resistance(&f.value)) {
                Some(r) if r <= sdata.r_max_ohm => "resistor",
                _ => continue,
            },
            "FB" => "bead",
            "L" => {
                let up = f.value.to_ascii_uppercase();
                if up.contains("FERRITE") || up.contains("BEAD") || bead_z100(&f.value).is_some() {
                    "bead"
                } else if si(&f.value).is_some() || field.l.is_some() {
                    "inductor"
                } else {
                    "bead"
                }
            }
            _ => continue,
        };
        let fi = fi as u32;
        cands.push(SeriesCand { fi, a, b, at: [fi, fi], kind, r: None, tree: false });
    }
    cands.sort_by_key(|c| c.fi); // the board's order
                                 // regulators: a part that only passes a rail on is none, a PMIC with a load switch is one
    let feeds = |r: &str| setups.iter().any(|s| s.sources.iter().any(|x| x.refdes == r && x.pass.is_none()));
    let cand_fp: std::collections::HashSet<u32> =
        cands.iter().filter(|c| !c.tree || !feeds(&board.footprints[c.fi as usize].reference)).map(|c| c.fi).collect();
    let reg_fp: Vec<bool> = board
        .footprints
        .iter()
        .enumerate()
        .map(|(fi, f)| {
            !cand_fp.contains(&(fi as u32))
                && !f.dnp
                && (f.prop("PI_REG").is_some()
                    || f.prop("PI_SOURCE").is_some()
                    || setups.iter().any(|s| s.sources.iter().any(|x| x.refdes == f.reference)))
        })
        .collect();
    let has_cap = |n: u32| -> bool {
        fp_all.iter().any(|(fi, pads)| {
            let f = &board.footprints[*fi as usize];
            matches!(cap_pads(f, pads, &|x| x == n, &|x| is_gnd(x)), Some(Ok(_)))
        })
    };
    let mut dom: Vec<u32> = vec![net];
    let mut parts: Vec<&SeriesCand> = Vec::new();
    let mut boundary: Vec<String> = Vec::new();
    let mut qi = 0;
    while qi < dom.len() {
        let u = dom[qi];
        qi += 1;
        for c in &cands {
            let SeriesCand { fi, a, b, kind, .. } = *c;
            if (a != u && b != u) || parts.iter().any(|x| std::ptr::eq(*x, c)) {
                continue;
            }
            let v = if a == u { b } else { a };
            if !dom.contains(&v) {
                // switch node: at a regulator pin, no rail of its own and no capacitor to ground
                if setup_of(v).is_none() && !has_cap(v) {
                    if let Some(q) = board.pads.iter().find(|q| q.net == v && reg_fp[q.fp as usize]) {
                        let note = format!(
                            "{} ({kind}) ends at {}: switch node or pin of the regulator {}",
                            board.footprints[fi as usize].reference,
                            board.net_name(v),
                            board.footprints[q.fp as usize].reference
                        );
                        if !boundary.contains(&note) {
                            boundary.push(note);
                        }
                        continue;
                    }
                }
                if dom.len() >= sdata.max_nets {
                    boundary.push(format!(
                        "domain limited to {} nets: {} not followed",
                        sdata.max_nets,
                        board.net_name(v)
                    ));
                    continue;
                }
                dom.push(v);
            }
            parts.push(c);
        }
    }
    let nd = dom.len();
    let dom_idx: HashMap<u32, usize> = dom.iter().enumerate().map(|(i, &n)| (n, i)).collect();
    let volt: Vec<f64> = dom
        .iter()
        .map(|&n| {
            setup_of(n)
                .map(|s| s.voltage.abs())
                .filter(|v| *v > 0.0)
                .or_else(|| crate::pi::voltage_from_name(board.net_name(n)).map(f64::abs))
                .unwrap_or(vrail0)
        })
        .collect();

    // copper of the domain
    let mut bb = BBox::empty();
    let mut used = vec![false; ncu];
    let mut used_n = vec![vec![false; ncu]; nd];
    let mut cu_area = 0.0;
    for z in board.zones.iter() {
        let Some(&ni) = dom_idx.get(&z.net) else { continue };
        bb.add(z.bbox.min);
        bb.add(z.bbox.max);
        used[z.layer as usize] = true;
        used_n[ni][z.layer as usize] = true;
        cu_area += polygon_area(&z.pts);
    }
    for t in board.tracks.iter().filter(|t| !t.pad) {
        let Some(&ni) = dom_idx.get(&t.net) else { continue };
        for q in [t.a, t.b] {
            bb.add([q[0] - t.width, q[1] - t.width]);
            bb.add([q[0] + t.width, q[1] + t.width]);
        }
        used[t.layer as usize] = true;
        used_n[ni][t.layer as usize] = true;
        cu_area += geom::len(geom::sub(t.b, t.a)) * t.width;
    }
    for pd in board.pads.iter() {
        let Some(&ni) = dom_idx.get(&pd.net) else { continue };
        let r = pd.size[0].max(pd.size[1]);
        bb.add([pd.at[0] - r, pd.at[1] - r]);
        bb.add([pd.at[0] + r, pd.at[1] + r]);
        for &l in &pd.layers {
            used[l as usize] = true;
            used_n[ni][l as usize] = true;
        }
        cu_area += pd.size[0] * pd.size[1] * pd.layers.len() as f64;
    }
    if !bb.is_valid() {
        return Err(format!("{}: no copper found", setup.net));
    }
    let layers: Vec<usize> = (0..ncu).filter(|&l| used[l]).collect();
    let raw = (cu_area / p.ic_cells.max(500) as f64).sqrt();
    let cell = [0.1, 0.15, 0.2, 0.25, 0.3, 0.4, 0.5, 0.6, 0.75, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0]
        .into_iter()
        .find(|&v| v >= raw)
        .unwrap_or(raw);
    let cell = p.ic_cell.filter(|c| *c > 0.0).unwrap_or(cell);
    let g = Grid {
        x0: bb.min[0] - cell,
        y0: bb.min[1] - cell,
        cell,
        nx: (((bb.max[0] - bb.min[0]) / cell).ceil() as usize) + 2,
        ny: (((bb.max[1] - bb.min[1]) / cell).ceil() as usize) + 2,
    };
    let per = g.nx * g.ny;
    let n_lay: usize = used_n.iter().map(|u| u.iter().filter(|x| **x).count()).sum();
    if per * (n_lay + ncu) > 40_000_000 {
        return Err(format!("{}: grid too large", setup.net));
    }
    // the domain's copper per net and layer: pieces that touch are one, separate ones stay separate (`copper`)
    let mut coppers: Vec<Vec<Copper>> = Vec::with_capacity(nd);
    for (ni, &dn) in dom.iter().enumerate() {
        coppers.push(
            (0..ncu).map(|l| if used_n[ni][l] { Copper::of(board, &g, dn, l) } else { Copper::default() }).collect(),
        );
    }
    let mut gw: Vec<Vec<bool>> = vec![vec![false; per]; ncu];
    let mut gnd_any = vec![false; ncu];
    for z in board.zones.iter().filter(|z| is_gnd(z.net)) {
        let mut tmp = vec![0f32; per];
        if fill_polygon(&g, &z.pts, &mut tmp) > 0 {
            gnd_any[z.layer as usize] = true;
            for (k, v) in tmp.iter().enumerate() {
                if *v > 0.0 {
                    gw[z.layer as usize][k] = true;
                }
            }
        }
    }
    if !gnd_any.iter().any(|x| *x) {
        warnings.push("no ground copper (plane or pour) under the rail: plane capacitance and inductance from the nearest layer, rough".into());
    }
    // nearest ground layer above / below a cell: (layer, distance mm)
    let ref_of = |l: usize, k: usize| -> (Option<(usize, f64)>, Option<(usize, f64)>) {
        let up = (0..l).rev().find(|&j| gw[j][k]).map(|j| (j, su.gap_between(l, j)));
        let dn = (l + 1..ncu).find(|&j| gw[j][k]).map(|j| (j, su.gap_between(l, j)));
        (up, dn)
    };
    let fallback_ref = |l: usize| -> (usize, f64) {
        (0..ncu)
            .filter(|&j| j != l && gnd_any[j])
            .map(|j| (j, su.gap_between(l, j)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((if l == 0 { ncu - 1 } else { 0 }, su.gap_between(l, if l == 0 { ncu - 1 } else { 0 }).max(0.1)))
    };
    let tand_between = |a: usize, b: usize| -> f64 {
        let (a, b) = (a.min(b), a.max(b));
        if b == a {
            return 0.02;
        }
        su.dielectrics[a..b].iter().map(|d| d.loss_tangent).sum::<f64>() / (b - a) as f64
    };

    // nodes: the copper cells of every piece: (net, layer, cell, copper fraction)
    let mut node_pos: Vec<(usize, usize, usize, f32)> = Vec::new();
    // the first node of every piece: what is one piece of copper on the board
    let mut piece_nodes: Vec<std::ops::Range<usize>> = Vec::new();
    for (ni, by_layer) in coppers.iter_mut().enumerate() {
        for (l, c) in by_layer.iter_mut().enumerate() {
            for (p, nodes) in &mut c.pieces {
                let first = node_pos.len();
                for (k, &cu) in p.cu.iter().enumerate().filter(|x| *x.1 > 0.0) {
                    nodes[k] = node_pos.len() as u32;
                    node_pos.push((ni, l, (p.j0 + k / p.nx) * g.nx + p.i0 + k % p.nx, cu));
                }
                piece_nodes.push(first..node_pos.len());
            }
        }
    }
    let coppers = coppers;
    let ncell = node_pos.len();
    let mut model = Model { n: ncell, links: Vec::new(), shunts: Vec::new() };
    let mut d_eff = vec![0.0f64; ncell];
    let mut no_ref = 0usize;
    let a_cell = (cell * 1e-3).powi(2);
    for (i, &(_, l, k, cu)) in node_pos.iter().enumerate() {
        let (up, dn) = ref_of(l, k);
        let refs: Vec<(usize, f64)> = match (up, dn) {
            (None, None) => {
                no_ref += 1;
                vec![fallback_ref(l)]
            }
            (a, b) => [a, b].into_iter().flatten().collect(),
        };
        let mut c = 0.0;
        let mut inv_d = 0.0;
        let mut tand = 0.0;
        for &(j, d) in &refs {
            let d = d.max(0.01);
            let cj = EPS0 * su.er_between(l, j) * a_cell * cu as f64 / (d * 1e-3);
            tand += tand_between(l, j) * cj;
            c += cj;
            inv_d += 1.0 / d;
        }
        d_eff[i] = 1.0 / inv_d;
        model.shunts.push((i, Shunt::Plane { c, tand: if c > 0.0 { tand / c } else { 0.02 } }));
    }
    if no_ref > 0 && no_ref * 10 > ncell {
        warnings.push(format!(
            "{}% of the rail copper has no ground copper above or below: nearest ground layer used",
            no_ref * 100 / ncell
        ));
    }
    // vias and plated holes of the domain nets: their contact on a layer is the cell at the hole in the piece of
    // copper that the ring touches; None: no copper of the net at it there
    let mut holes: Vec<(usize, P, f64, u16, u16, Hole)> = Vec::new();
    for (k, v) in board.vias.iter().enumerate() {
        if let Some(&ni) = dom_idx.get(&v.net) {
            holes.push((ni, v.at, v.drill, v.from, v.to, Hole::Via(k)));
        }
    }
    for (k, q) in board.pads.iter().enumerate().filter(|(_, q)| q.drill > 0.0 && q.layers.len() > 1) {
        if let Some(&ni) = dom_idx.get(&q.net) {
            let (a, b) = (*q.layers.iter().min().unwrap(), *q.layers.iter().max().unwrap());
            holes.push((ni, q.at, q.drill, a, b, Hole::Pad(k)));
        }
    }
    let contact = |ni: usize, l: usize, at: P, h: Hole| -> Option<(usize, u32)> {
        let c = &coppers[ni][l];
        let p = match h {
            Hole::Via(k) => c.of_via.get(&k),
            Hole::Pad(k) => c.of_pad.get(&k),
        };
        let (p, (i, j)) = (*p?, g.cell_of(at)?);
        c.node(p, i, j).map(|n| (p, n))
    };
    // the barrel's contact as in the DC solver (`pi`): Peaceman's factor on the contact cell's sheet links
    // (R and L spread from the barrel alike), a barrel larger than 0.7 cell as a disc of shorted cells
    let mut pfac = vec![1f32; ncell];
    for &(ni, at, drill, from, to, h) in &holes {
        let r = drill / 2.0;
        for l in (from as usize..=(to as usize).min(ncu - 1)).filter(|&l| used_n[ni][l]) {
            let Some((p, n)) = contact(ni, l, at, h) else { continue };
            if r < 0.7 * cell {
                pfac[n as usize] = crate::pi::combine(pfac[n as usize], crate::pi::peaceman_factor(r, cell));
            } else {
                for k in g.near(at, r + 0.35 * cell) {
                    if let Some(m) = coppers[ni][l].node(p, k % g.nx, k / g.nx).filter(|m| *m != n) {
                        model.links.push((n as usize, m as usize, Link::Short));
                    }
                }
            }
        }
    }
    // in-layer links: the copper on the faces between the cells of a piece
    for by_layer in &coppers {
        for (l, c) in by_layer.iter().enumerate() {
            let t_m = su.copper[l].thickness * 1e-3;
            for (p, nodes) in &c.pieces {
                for (side, d) in [(0, 1), (1, p.nx)] {
                    for (k, &share) in p.faces[side].iter().enumerate().filter(|x| *x.1 > 0.0) {
                        let (na, nb) = (nodes[k] as usize, nodes[k + d] as usize);
                        let f = crate::pi::combine(pfac[na], pfac[nb]);
                        let full = p.cu[k] >= 1.0 && p.cu[k + d] >= 1.0;
                        let wf = share as f64 * if f != 1.0 && full { f as f64 } else { 1.0 };
                        let d_m = 0.5 * (d_eff[na] + d_eff[nb]) * 1e-3;
                        model.links.push((na, nb, Link::Sheet { t_m, d_m, wf }));
                    }
                }
            }
        }
    }
    // vias and plated holes of the domain nets
    let gnd_vias: Vec<P> = board
        .vias
        .iter()
        .filter(|v| is_gnd(v.net))
        .map(|v| v.at)
        .chain(board.pads.iter().filter(|q| is_gnd(q.net) && q.drill > 0.0).map(|q| q.at))
        .collect();
    let near_gnd_via = |at: P| -> Option<f64> {
        gnd_vias.iter().map(|q| geom::len(geom::sub(*q, at))).filter(|&d| d < 3.0).min_by(|a, b| a.total_cmp(b))
    };
    for &(ni, at, drill, from, to, h) in &holes {
        let on: Vec<(usize, u32)> = (0..ncu)
            .filter(|&l| used_n[ni][l] && l as u16 >= from && l as u16 <= to)
            .filter_map(|l| contact(ni, l, at, h).map(|(_, n)| (l, n)))
            .collect();
        let r = (drill / 2.0).max(0.05);
        let s = near_gnd_via(at).unwrap_or(1.5).min(3.0).max(2.0 * r + 0.1);
        for pair in on.windows(2) {
            let h = su.gap_between(pair[0].0, pair[1].0).max(0.01) * 1e-3;
            let l = MU0 * h / (2.0 * PI) * (s / r).ln().max(0.2);
            let rv = RHO * h / (PI * drill * 1e-3 * 25e-6);
            model.links.push((pair[0].1 as usize, pair[1].1 as usize, Link::Via { l, r: rv }));
        }
    }

    // footprints → pads on the domain nets
    let mut fp_pads: HashMap<u32, Vec<&Pad>> = HashMap::new();
    for pd in board.pads.iter().filter(|q| dom_idx.contains_key(&q.net)) {
        fp_pads.entry(pd.fp).or_default().push(pd);
    }
    let fp_by_ref: HashMap<&str, u32> =
        board.footprints.iter().enumerate().map(|(i, f)| (f.reference.as_str(), i as u32)).collect();
    let pad_index: HashMap<*const Pad, usize> =
        board.pads.iter().enumerate().map(|(k, q)| (std::ptr::from_ref(q), k)).collect();
    let pad_nodes = |pd: &Pad| -> Vec<usize> {
        let mut out = Vec::new();
        let Some(&ni) = dom_idx.get(&pd.net) else { return out };
        for &l in &pd.layers {
            if !used_n[ni][l as usize] {
                continue;
            }
            let c = &coppers[ni][l as usize];
            let Some(&p) = pad_index.get(&std::ptr::from_ref(pd)).and_then(|k| c.of_pad.get(k)) else { continue };
            let n = out.len();
            out.extend(pad_cells(&g, pd).into_iter().filter_map(|k| c.node(p, k % g.nx, k / g.nx)).map(|n| n as usize));
            if out.len() == n {
                // (a pad whose raster misses its copper: the node at its centre, `copper::Shape::at`)
                out.extend(g.cell_of(pd.at).and_then(|(i, j)| c.node(p, i, j)).map(|n| n as usize));
            }
        }
        out.sort();
        out.dedup();
        out
    };
    // a port node joined to a set of pad nodes
    let add_group = |model: &mut Model, nodes: &[usize]| -> usize {
        let id = model.n;
        model.n += 1;
        for &k in nodes {
            model.links.push((id, k, Link::Short));
        }
        id
    };
    let one_node = |model: &mut Model, nodes: &[usize]| -> Option<usize> {
        match nodes {
            [] => None,
            [x] => Some(*x),
            _ => Some(add_group(model, nodes)),
        }
    };

    // series parts inside the domain
    let mut series: Vec<SeriesResult> = Vec::new();
    let mut series_ni: Vec<(usize, usize)> = Vec::new();
    // beads that their DC current derates: (nodes, model)
    let mut biased: Vec<(usize, usize, SeriesModel)> = Vec::new();
    // (part, net) where a series part of the model feeds the net: no regulator there
    let mut linked: Vec<(u32, u32)> = Vec::new();
    for c in &parts {
        let SeriesCand { fi, a, b, kind, .. } = **c;
        let f = &board.footprints[fi as usize];
        // its pads on either net (a load switch has several, and pins of its own besides)
        let on = |fp: u32, n: u32| -> Vec<&Pad> {
            fp_all.get(&fp).map(|v| v.iter().copied().filter(|q| q.net == n).collect()).unwrap_or_default()
        };
        let pads = [on(c.at[0], a), on(c.at[1], b)];
        let (Some(p0), Some(p1)) = (pads[0].first().copied(), pads[1].first().copied()) else {
            warnings.push(format!("{}: no pads on both of its rails, not connected", f.reference));
            continue;
        };
        let pkg = crate::package::chip_package(&f.lib, p0, p1);
        // DC resistance of its pass stage: the tree's, else as written in PI_REG (a rail without loads)
        let pass_r = c.r.or_else(|| {
            let v = f.prop("PI_REG").filter(|v| !c.tree && v.contains("pass"))?;
            v.split_whitespace().find_map(|t| t.strip_prefix("r=")).and_then(parse_resistance)
        });
        let refs = c.at.map(|x| board.footprints[x as usize].reference.as_str());
        let i_dc = crate::series::dc_current(setups.iter().copied(), refs, &|s| {
            find_net(board, &s.net).is_some_and(|n| n == a || n == b)
        });
        let (sm, bad) = SeriesModel::of(&sdata, f, kind, pkg, data.esl(pkg), pass_r, i_dc);
        warnings.extend(bad);
        let (ia, ib) = (dom_idx[&a], dom_idx[&b]);
        let (ia, ib, pa, pb) = if ia <= ib { (ia, ib, &pads[0], &pads[1]) } else { (ib, ia, &pads[1], &pads[0]) };
        let bead = sm.bias.is_some();
        let sr = SeriesResult {
            refdes: f.reference.clone(),
            value: f.value.clone(),
            kind,
            package: pkg.into(),
            at: [(p0.at[0] + p1.at[0]) / 2.0, (p0.at[1] + p1.at[1]) / 2.0],
            bbox: fp_bbox(fi),
            from: board.net_name(dom[ia]).to_string(),
            to: board.net_name(dom[ib]).to_string(),
            r: sm.z.r,
            l: sm.z.l,
            rp: bead.then_some(sm.z.rp),
            lp: bead.then_some(sm.z.lp),
            cp: bead.then_some(sm.z.cp),
            z100: sm.z.z(1e8).abs(),
            source: sm.source.into(),
            bias: sm.bias.clone(),
        };
        let nodes = |v: &[&Pad]| -> Vec<usize> { v.iter().flat_map(|q| pad_nodes(q)).collect() };
        let (na, nb) = (nodes(pa), nodes(pb));
        let (Some(na), Some(nb)) = (one_node(&mut model, &na), one_node(&mut model, &nb)) else {
            warnings.push(format!("{}: no copper at its pads, not connected", f.reference));
            continue;
        };
        model.links.push((na, nb, Link::Series(sm.z)));
        if sm.z != sm.unbiased {
            biased.push((na, nb, sm));
        }
        series.push(sr);
        series_ni.push((ia, ib));
        linked.push((c.at[1], b));
        if !c.tree {
            linked.push((fi, a));
        }
    }

    // regulators: the sources of the domain nets that are not series parts inside the domain
    let mut regulators = Vec::new();
    let mut vrm = Vec::new();
    let mut reg_by_net: Vec<Vec<String>> = vec![Vec::new(); nd];
    let mut reg_places: Vec<(isolation::Place, usize)> = Vec::new(); // with their node
    for (ni, &dn) in dom.iter().enumerate() {
        let Some(s) = setup_of(dn) else { continue };
        for src in &s.sources {
            let Some(&fi) = fp_by_ref.get(src.refdes.as_str()) else { continue };
            if linked.contains(&(fi, dn)) {
                continue;
            }
            let pads: Vec<&Pad> = fp_pads
                .get(&fi)
                .map(|v| {
                    v.iter()
                        .copied()
                        .filter(|q| q.net == dn && (src.pads.is_empty() || src.pads.contains(&q.number)))
                        .collect()
                })
                .unwrap_or_default();
            let nodes: Vec<usize> = pads.iter().flat_map(|q| pad_nodes(q)).collect();
            if nodes.is_empty() {
                continue;
            }
            let id = add_group(&mut model, &nodes);
            let m = p.vrm(src, board.net_name(dn));
            model.shunts.push((id, Shunt::Vrm { r: m.r, l: m.l }));
            vrm.push(m);
            let place = isolation::Place {
                label: src.refdes.clone(),
                refdes: src.refdes.clone(),
                net: board.net_name(dn).to_string(),
                ni,
                probe: 0,
                current: 0.0,
                fsw: src.fsw,
            };
            reg_places.push((place, id));
            if !regulators.contains(&src.refdes) {
                regulators.push(src.refdes.clone());
            }
            reg_by_net[ni].push(src.refdes.clone());
        }
    }
    if regulators.is_empty() {
        warnings
            .push("no regulator / source in the rail domain: the low-frequency end is open (capacitors only)".into());
    }

    warnings.extend(crate::series::not_derated_text(
        series.iter().filter_map(|s| Some((s.refdes.as_str(), s.bias.as_ref()?))),
    ));

    // load ICs (ports): one per component and net, currents summed
    // ports are the ICs: load points on series parts (resistors, beads, inductors), connectors,
    // diodes and test points are passed through, not decoupled
    let passive = |r: &str| {
        let p: String = r.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_uppercase();
        matches!(
            p.as_str(),
            "R" | "RN" | "FB" | "L" | "F" | "J" | "P" | "CN" | "X" | "TP" | "D" | "SW" | "K" | "BT" | "C"
        )
    };
    let mut loads: Vec<(String, usize, f64)> = Vec::new();
    for (ni, &dn) in dom.iter().enumerate() {
        let Some(s) = setup_of(dn) else { continue };
        // (a load switch or another pass element only hands its current on)
        for l in s.loads.iter().filter(|l| !passive(&l.refdes) && l.origin != "pass-through") {
            match loads.iter_mut().find(|x| x.0 == l.refdes && x.1 == ni) {
                Some(x) => x.2 += l.current.abs(),
                None => loads.push((l.refdes.clone(), ni, l.current.abs())),
            }
        }
    }
    struct Port {
        refdes: String,
        fi: u32,
        ni: usize,
        node: usize,
        at: P,
        current: f64,
        pins: usize,
        target: Option<(f64, Option<f64>, String)>,
    }
    let mut ports: Vec<Port> = Vec::new();
    for (refdes, ni, current) in &loads {
        let Some(&fi) = fp_by_ref.get(refdes.as_str()) else { continue };
        let dn = dom[*ni];
        let pads: Vec<&Pad> =
            fp_pads.get(&fi).map(|v| v.iter().copied().filter(|q| q.net == dn).collect()).unwrap_or_default();
        let nodes: Vec<usize> = pads.iter().flat_map(|q| pad_nodes(q)).collect();
        if nodes.is_empty() {
            continue;
        }
        let at = [
            pads.iter().map(|q| q.at[0]).sum::<f64>() / pads.len() as f64,
            pads.iter().map(|q| q.at[1]).sum::<f64>() / pads.len() as f64,
        ];
        let fp = &board.footprints[fi as usize];
        let (targets, bad) = read_pi_target(board, fp);
        // (once per part, also with several rails here)
        warnings.extend(bad.into_iter().filter(|_| !ports.iter().any(|p| p.fi == fi)));
        let target = targets.iter().find(|t| t.0.is_none_or(|n| n == dn)).map(|&(_, z, fm)| {
            let src = crate::tree::field_source(fp, "PI_TARGET")
                .map(|(k, n)| format!("PI_TARGET ({k}{}{n})", if n.is_empty() { "" } else { ", " }))
                .unwrap_or_else(|| "PI_TARGET".into());
            (z, fm, src)
        });
        let id = add_group(&mut model, &nodes);
        ports.push(Port {
            refdes: refdes.clone(),
            fi,
            ni: *ni,
            node: id,
            at,
            current: *current,
            pins: pads.len(),
            target,
        });
    }
    if ports.is_empty() {
        return Err(format!("{}: no load IC in the rail domain (its loads are series parts, connectors or missing PI_LOAD): nothing to decouple here", setup.net));
    }

    // decoupling capacitors
    let mut caps: Vec<CapResult> = Vec::new();
    let mut cap_node: Vec<usize> = Vec::new();
    let mut cap_ni: Vec<usize> = Vec::new();
    let mut unparsed = 0;
    let mut assumed_rating = 0;
    let gnd_via_of = |pd: &Pad| -> Option<(f64, f64)> {
        board
            .vias
            .iter()
            .filter(|v| v.net == pd.net)
            .map(|v| (geom::len(geom::sub(v.at, pd.at)), v.drill))
            .filter(|x| x.0 < 2.0)
            .min_by(|x, y| x.0.total_cmp(&y.0))
    };
    for (fi, f) in board.footprints.iter().enumerate() {
        let all = fp_all.get(&(fi as u32)).map_or(&[][..], |v| v.as_slice());
        let CapPads { rail: pr, gnd: pg, rails, through } =
            match cap_pads(f, all, &|n| dom_idx.contains_key(&n), &|n| is_gnd(n)) {
                Some(Ok(c)) => c,
                Some(Err(e)) => {
                    warnings.push(e);
                    continue;
                }
                None => continue,
            };
        if let Some(t) = through.filter(|_| !cands.iter().any(|c| c.fi == fi as u32)) {
            let (a, b) = (board.net_name(pr.net), board.net_name(t));
            let supply = setup_of(t).is_some()
                || crate::pi::supply_name_hint(b)
                || (crate::pi::voltage_from_name(b).is_some() && !crate::pi::signal_name(b));
            warnings.push(if !supply {
                format!(
                    "{}: its other net {b} is no supply by its name: taken as a capacitor from {a} to ground; if {b} is the filtered side of a three-terminal part, say so with PI_REG ({a} > {b} pass r=…)",
                    f.reference
                )
            } else {
                format!(
                "{}: a three-terminal capacitor between {a} and {b}; its through path is no link in the PDN and the power tree until its PI_REG says so ({a} > {b} pass r=…, or the other way round)",
                f.reference
            )});
        }
        let ni = dom_idx[&pr.net];
        let vrail = volt[ni];
        let (cm, bad) = CapModel::of(&data, f, pr, pg, vrail);
        warnings.extend(bad);
        let Some(CapModel { c_nom, c_eff, esr, esl, pkg, dielectric, rating, rated_v, rated_assumed, from_field }) = cm
        else {
            unparsed += 1;
            continue;
        };
        let pitch = geom::len(geom::sub(pr.at, pg.at));
        assumed_rating += rated_assumed as usize;
        let rated_from = match (&rating.rated_from, rated_assumed) {
            (Some(s), _) => s.clone(),
            (None, true) => "assumed".into(),
            (None, false) => String::new(),
        };
        // ground side: pad → via trace, via down to the nearest ground copper
        let pl = pg.layers[0] as usize;
        let k_pg = g.cell_of(pg.at).map(|(i, j)| j * g.nx + i);
        let h_g = match k_pg {
            Some(k) if gw[pl][k] => 0.0,
            Some(k) => {
                let (up, dn) = ref_of(pl, k);
                [up, dn].into_iter().flatten().map(|x| x.1).fold(f64::INFINITY, f64::min)
            }
            None => f64::INFINITY,
        };
        let h_g = if h_g.is_finite() { h_g } else { fallback_ref(pl).1 };
        let gv = gnd_via_of(pg);
        let mut l_gnd = 0.0;
        if h_g > 0.0 {
            let r = gv.map_or(0.15, |v| (v.1 / 2.0).max(0.05));
            let s = pitch.max(0.5).max(2.0 * r + 0.1);
            l_gnd += MU0 * h_g * 1e-3 / (2.0 * PI) * (s / r).ln().max(0.2);
            l_gnd += match gv {
                Some((d, _)) => 0.4e-9 * d,
                None => 1.0e-9, // no via next to the pad: longer path, rough
            };
        }
        let mut nodes: Vec<usize> = rails.iter().flat_map(|p| pad_nodes(p)).collect();
        if rails.len() > 1 {
            nodes.sort_unstable();
            nodes.dedup();
        }
        let Some(&node) = nodes.first() else { continue };
        let node = if nodes.len() > 1 { add_group(&mut model, &nodes) } else { node };
        model.shunts.push((node, Shunt::Cap { r: esr, l: esl + l_gnd, c: c_eff }));
        let mut flags = Vec::new();
        if c_eff < 0.5 * c_nom {
            flags.push(format!(
                "DC bias: {:.0} % of the nominal value at {:.2} V{}",
                100.0 * c_eff / c_nom,
                vrail,
                if rated_assumed { " (rating assumed)" } else { "" }
            ));
        }
        cap_node.push(node);
        cap_ni.push(ni);
        caps.push(CapResult {
            refdes: f.reference.clone(),
            net: board.net_name(pr.net).to_string(),
            value: f.value.clone(),
            package: pkg.into(),
            at: [(pr.at[0] + pg.at[0]) / 2.0, (pr.at[1] + pg.at[1]) / 2.0],
            bbox: fp_bbox(fi as u32),
            layer: pr.layers[0],
            c_nom,
            c_eff,
            dielectric,
            dielectric_from: rating.dielectric_from.unwrap_or_default(),
            rated_v,
            rated_assumed,
            rated_from,
            esr,
            esl,
            l_gnd,
            source: if from_field { "PI_CAP".into() } else { "estimate".into() },
            l_path_min: None,
            nearest_ic: None,
            flags,
        });
    }
    if unparsed > 0 {
        warnings.push(format!("{unparsed} capacitors with unreadable value skipped"));
    }
    warnings.extend(assumed_rating_text(assumed_rating, &data));
    if caps.is_empty() {
        warnings.push("no decoupling capacitors found between the rail domain and ground".into());
    }

    // --- Z(f) at every port ---
    let nf = p.ic_npts.max(20);
    let mut freq: Vec<f64> =
        (0..nf).map(|i| p.fmin.max(1e3) * (p.fmax / p.fmin.max(1e3)).powf(i as f64 / (nf - 1) as f64)).collect();
    let n = model.n;
    // probes: the ICs, the regulators' outputs, and the derated beads across their pads (a bead without its DC
    // bias is a change of one branch: no second solution of the grid)
    let np = ports.len();
    let mut probes: Vec<(usize, Option<usize>)> = ports.iter().map(|pt| (pt.node, None)).collect();
    for (k, r) in reg_places.iter_mut().enumerate() {
        r.0.probe = np + k;
        probes.push((r.1, None));
    }
    let first_bead = probes.len();
    probes.extend(biased.iter().map(|&(a, b, _)| (a, Some(b))));
    let beads: Vec<&SeriesModel> = biased.iter().map(|b| &b.2).collect();
    let m = probes.len();
    let rhs: Vec<Vec<(f64, f64)>> = probes
        .iter()
        .map(|&(a, b)| {
            let mut v = vec![(0.0, 0.0); n];
            v[a] = (1.0, 0.0);
            if let Some(b) = b {
                v[b] = (-1.0, 0.0);
            }
            v
        })
        .collect();
    let mut sym = None;
    let mut mats: BTreeMap<u64, std::rc::Rc<isolation::Mats>> = BTreeMap::new(); // by the frequency's bits
    let mut solve = |f: f64| -> Result<std::rc::Rc<isolation::Mats>, String> {
        if let Some(x) = mats.get(&f.to_bits()) {
            return Ok(x.clone());
        }
        let (lu, s) = kisi_sparse::ComplexLu::with_symbolic(n, &model.triplets(f, true, true, &[]), sym.take())
            .map_err(|e| format!("AC grid: solver error {e}"))?;
        sym = Some(s);
        let x = lu.solve(&rhs).map_err(|e| format!("AC grid: solver error {e}"))?;
        let mut z = Vec::with_capacity(m * m);
        for &(a, b) in &probes {
            for col in &x {
                let v = Cx::new(col[a].0, col[a].1);
                z.push(b.map_or(v, |b| v - Cx::new(col[b].0, col[b].1)));
            }
        }
        let r = std::rc::Rc::new(isolation::Mats::new(m, z, first_bead, &beads, f));
        mats.insert(f.to_bits(), r.clone());
        Ok(r)
    };
    // every IC's Z(f), then the same without DC bias
    let mut at = |f: f64| -> Result<Vec<Cx>, String> {
        let x = solve(f)?;
        let unbiased = (0..np).filter(|_| x.other.is_some()).map(|k| x.unbiased(k, k));
        Ok((0..np).map(|k| x.z(k, k)).chain(unbiased).collect())
    };
    let mut zcx: Vec<Vec<Cx>> = vec![Vec::with_capacity(nf); if beads.is_empty() { np } else { 2 * np }];
    for &f in &freq {
        for (c, z) in zcx.iter_mut().zip(at(f)?) {
            c.push(z);
        }
    }
    // the anti-resonances at their height, in the band the targets apply to
    let f_hi = ports.iter().filter_map(|pt| pt.target.as_ref()?.1).fold(crate::pdn::F_BOARD, f64::max);
    refine_peaks(&mut freq, &mut zcx, f_hi, &mut at)?;
    let nf = freq.len();
    let zs: Vec<Vec<f64>> = zcx.iter().map(|c| c.iter().map(|z| z.abs()).collect()).collect();

    // --- path inductance capacitor ↔ IC (inductive network, ground tied once per island) ---
    let f_l = 10e6;
    let wl = 2.0 * PI * f_l;
    let mut comp = vec![usize::MAX; n];
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(a, b, _) in &model.links {
        adj[a].push(b);
        adj[b].push(a);
    }
    let mut roots = Vec::new();
    for s in 0..n {
        if comp[s] != usize::MAX {
            continue;
        }
        comp[s] = roots.len();
        let mut q = VecDeque::from([s]);
        while let Some(u) = q.pop_front() {
            for &v in &adj[u] {
                if comp[v] == usize::MAX {
                    comp[v] = roots.len();
                    q.push_back(v);
                }
            }
        }
        roots.push(s);
    }
    // the same on the board: a piece of copper is one, whatever the grid made of it
    let board_comp = connected(n, &model.links, &piece_nodes);
    // ICs whose pins are not joined to a capacitor or regulator through the copper
    {
        let fed: std::collections::HashSet<usize> =
            model.shunts.iter().filter(|(_, sh)| !matches!(sh, Shunt::Plane { .. })).map(|(i, _)| comp[*i]).collect();
        let size = |c: usize| comp.iter().filter(|&&x| x == c).count();
        for pt in &ports {
            if !fed.contains(&comp[pt.node]) {
                let on = pt.refdes.as_str();
                let net = board.net_name(dom[pt.ni]);
                // on the board joined to one of them? Then the grid has lost the copper in between
                let lost = model
                    .shunts
                    .iter()
                    .any(|(i, sh)| !matches!(sh, Shunt::Plane { .. }) && board_comp[*i] == board_comp[pt.node]);
                warnings.push(if lost {
                    format!("{on} on {net}: {GRID_LIMIT} between its supply pins and the capacitors and regulators; its Z(f) is not valid")
                } else {
                    format!("{on} on {net}: no copper of the domain joins its supply pins to a capacitor or regulator ({} grid nodes hang together there): check the connection", size(comp[pt.node]))
                });
            }
        }
    }
    let lu = kisi_sparse::ComplexLu::new(n, &model.triplets(f_l, false, false, &roots))
        .map_err(|e| format!("AC grid: solver error {e}"))?;
    // G at the port and capacitor nodes, in batches
    let mut probe: Vec<usize> = ports.iter().map(|pt| pt.node).collect();
    probe.extend(cap_node.iter().copied());
    let mut gm: Vec<Vec<Cx>> = Vec::with_capacity(probe.len()); // gm[i][j] = V at probe j for 1 A into probe i
    for chunk in probe.chunks(32) {
        let b: Vec<Vec<(f64, f64)>> = chunk
            .iter()
            .map(|&node| {
                let mut v = vec![(0.0, 0.0); n];
                v[node] = (1.0, 0.0);
                v
            })
            .collect();
        let x = lu.solve(&b).map_err(|e| format!("AC grid: solver error {e}"))?;
        for col in x {
            gm.push(probe.iter().map(|&j| Cx::new(col[j].0, col[j].1)).collect());
        }
    }
    let mut out_ports = Vec::new();
    // capacitance per net (for the filter resonances of series inductors and beads)
    let mut c_net = vec![0.0f64; nd];
    for (ci, c) in caps.iter().enumerate() {
        c_net[cap_ni[ci]] += c.c_eff;
    }
    for (pi_, pt) in ports.iter().enumerate() {
        let vrail = volt[pt.ni];
        let mut links = Vec::new();
        for (ci, cap) in caps.iter().enumerate() {
            if cap_ni[ci] != pt.ni || comp[cap_node[ci]] != comp[pt.node] {
                continue;
            }
            let (a, b) = (pi_, np + ci);
            let z2 = gm[a][a] + gm[b][b] - gm[a][b] - gm[b][a];
            let l_path = (z2.im / wl).max(0.0);
            let l_total = l_path + cap.l_gnd + cap.esl;
            links.push(CapLink {
                cap: ci,
                refdes: cap.refdes.clone(),
                l_path,
                r_path: z2.re.max(0.0),
                l_total,
                srf_hz: 1.0 / (2.0 * PI * (l_total * cap.c_eff).sqrt()),
                dist_mm: geom::len(geom::sub(cap.at, pt.at)),
            });
        }
        links.sort_by(|x, y| x.l_total.total_cmp(&y.l_total));
        // spreading fit l_path = a + b·ln(r)
        let pts: Vec<(f64, f64)> = links.iter().map(|l| (l.dist_mm.max(0.5).ln(), l.l_path)).collect();
        let spread_fit = if pts.len() >= 3 {
            let m = pts.len() as f64;
            let (sx, sy) = (pts.iter().map(|q| q.0).sum::<f64>(), pts.iter().map(|q| q.1).sum::<f64>());
            let sxx = pts.iter().map(|q| q.0 * q.0).sum::<f64>();
            let sxy = pts.iter().map(|q| q.0 * q.1).sum::<f64>();
            let den = m * sxx - sx * sx;
            if den.abs() > 1e-12 {
                let b = ((m * sxy - sx * sy) / den).max(20e-12);
                Some(((sy - b * sx) / m, b))
            } else {
                None
            }
        } else {
            None
        };
        // target
        let (target, target_source, f_max) = match &pt.target {
            Some((z, fm, src)) => (Some(*z), src.clone(), fm.unwrap_or(crate::pdn::F_BOARD)),
            None if pt.current > 0.0 && vrail > 0.0 => (
                Some(vrail * p.ripple / (p.step * pt.current)),
                format!(
                    "{:.0} % ripple at a {:.0} % step of {:.0} mA (estimate)",
                    p.ripple * 100.0,
                    p.step * 100.0,
                    pt.current * 1e3
                ),
                crate::pdn::F_BOARD,
            ),
            None => (None, "no load current".into(), crate::pdn::F_BOARD),
        };
        let z = &zs[pi_];
        let mut above = Vec::new();
        if let Some(t) = target {
            let mut start: Option<usize> = None;
            for i in 0..nf {
                let bad = z[i] > t && freq[i] <= f_max;
                match (bad, start) {
                    (true, None) => start = Some(i),
                    (false, Some(s0)) => {
                        above.push((freq[s0], freq[i - 1]));
                        start = None;
                    }
                    _ => {}
                }
            }
            if let Some(s0) = start {
                above.push((freq[s0], freq.iter().copied().rfind(|&f| f <= f_max).unwrap_or(freq[nf - 1])));
            }
        }
        // anti-resonances: local maxima with a prominence of ≥ 1.5 below f_max
        let mut peaks = Vec::new();
        for i in 1..nf - 1 {
            if freq[i] > f_max || !(z[i] > z[i - 1] && z[i] >= z[i + 1]) {
                continue;
            }
            // prominence against the deepest valley on either side, up to a higher point
            let valley = |it: &mut dyn Iterator<Item = f64>| it.take_while(|&v| v <= z[i]).fold(z[i], f64::min);
            let left = valley(&mut z[..i].iter().rev().copied());
            let right = valley(&mut z[i + 1..].iter().copied());
            if z[i] < 1.5 * left.max(right) {
                continue;
            }
            // capacitors resonating just below (inductive there) and above (still capacitive)
            let below = links.iter().filter(|l| l.srf_hz < freq[i]).max_by(|a, b| a.srf_hz.total_cmp(&b.srf_hz));
            let over = links.iter().filter(|l| l.srf_hz > freq[i]).min_by(|a, b| a.srf_hz.total_cmp(&b.srf_hz));
            let name = |l: &CapLink| {
                format!("{} {} (series resonance {:.1} MHz)", l.refdes, fmt_c(caps[l.cap].c_eff), l.srf_hz / 1e6)
            };
            let note = match (below, over) {
                (Some(a), Some(b)) => format!("between {} and {}", name(a), name(b)),
                (Some(a), None) => format!(
                    "inductance of the decoupling against the plane capacitance; highest series resonance: {}",
                    name(a)
                ),
                (None, Some(b)) => {
                    format!("regulator inductance against the capacitors; lowest series resonance: {}", name(b))
                }
                _ => "regulator against the plane capacitance".into(),
            };
            // an inductor or bead next to this net resonating with its capacitors (LC filter)
            let mut note = note;
            let off = |sr: &SeriesResult| {
                (freq[i] * 2.0 * PI * (sr.l_low() * c_net[pt.ni]).sqrt()).ln().abs()
                // from its LC resonance
            };
            let near = series
                .iter()
                .zip(&series_ni)
                .filter(|(sr, ends)| {
                    !matches!(sr.kind, "resistor" | "pass")
                        && (ends.0 == pt.ni || ends.1 == pt.ni)
                        && c_net[pt.ni] > 0.0
                })
                .map(|x| x.0)
                .min_by(|a, b| off(a).total_cmp(&off(b)));
            if let Some(sr) = near.filter(|s| off(s) < 1.6f64.ln()) {
                note = format!(
                    "filter resonance of {} ({}, {:.2} µH below its peak) with the {} on this net; {note}",
                    sr.refdes,
                    sr.kind,
                    sr.l_low() * 1e6,
                    fmt_c(c_net[pt.ni])
                );
                if let Some((r, fsw)) = reg_places.iter().find_map(|r| Some((&r.0.refdes, r.0.fsw?))) {
                    note = format!("{note}; the regulator in front ({r}) switches at {}", isolation::hz(fsw));
                }
            }
            peaks.push(Peak { f: freq[i], z: z[i], above_target: target.is_some_and(|t| z[i] > t), note });
        }
        // recommendations per band above the target
        let mut recs = Vec::new();
        if let Some(t) = target {
            let d_plane = d_eff.iter().copied().fold(0.0, f64::max).max(0.05);
            let l_sp = |r: f64| -> f64 {
                match spread_fit {
                    Some((a, b)) => (a + b * r.max(0.5).ln()).max(0.0),
                    None => MU0 * d_plane * 1e-3 / PI * (r / 0.15).max(1.0).ln(),
                }
            };
            // greedy: add the part that lowers the worst point most, one at a time, with the parts
            // seen at the IC in parallel to the computed Z (their own path at r_place); then the
            // largest distance each group may have without losing the result
            let ra = data.rated_assumed(vrail);
            let mount = data.mount_nh.value * 1e-9;
            let cands: Vec<(f64, &str, f64, f64, f64)> = data
                .candidates
                .iter()
                .filter_map(|cd| {
                    let c0 = parse_cap(&cd.value)?;
                    let pkg = cd.package.as_str();
                    Some((
                        c0,
                        pkg,
                        c0 * data.retention(pkg, c0, vrail, ra, ""),
                        data.esr(pkg, c0, ""),
                        data.esl(pkg) + mount,
                    ))
                })
                .collect();
            let band: Vec<usize> = (0..nf).filter(|&i| freq[i] <= f_max).collect();
            let y_part = |k: usize, i: usize, r_mm: f64| -> Cx {
                let (_, _, c, r, l) = cands[k];
                let w = 2.0 * PI * freq[i];
                Cx::new(r, w * (l + l_sp(r_mm)) - 1.0 / (w * c)).inv()
            };
            let r_place = 3.0; // mm: a placement next to the IC
            let z0: &Vec<Cx> = &zcx[pi_];
            let eval = |groups: &[(usize, usize, f64)]| -> Vec<f64> {
                band.iter()
                    .map(|&i| {
                        let mut y = z0[i].inv();
                        for &(k, n, r_mm) in groups {
                            y = y + y_part(k, i, r_mm).scale(n as f64);
                        }
                        y.inv().abs()
                    })
                    .collect()
            };
            let mut groups: Vec<(usize, usize, f64)> = Vec::new(); // (candidate, count, radius)
            let mut cur = eval(&groups);
            let mut parts = 0;
            while parts < 48 {
                let (wi, worst) = cur.iter().enumerate().fold((0, 0.0), |a, (i, &v)| if v > a.1 { (i, v) } else { a });
                if worst <= t {
                    break;
                }
                let mut best: Option<(usize, f64)> = None;
                for k in 0..cands.len() {
                    let mut g2 = groups.clone();
                    match g2.iter_mut().find(|g| g.0 == k) {
                        Some(g) => g.1 += 1,
                        None => g2.push((k, 1, r_place)),
                    }
                    let i = band[wi];
                    let mut y = z0[i].inv();
                    for &(kk, n, r_mm) in &g2 {
                        y = y + y_part(kk, i, r_mm).scale(n as f64);
                    }
                    let v = y.inv().abs();
                    if best.is_none_or(|b| v < b.1 - 1e-12) {
                        best = Some((k, v));
                    }
                }
                let Some((k, v)) = best else { break };
                if v >= worst * 0.999 {
                    break; // no part helps at this point any more
                }
                match groups.iter_mut().find(|g| g.0 == k) {
                    Some(g) => g.1 += 1,
                    None => groups.push((k, 1, r_place)),
                }
                parts += 1;
                cur = eval(&groups);
            }
            let reached = cur.iter().copied().fold(0.0, f64::max);
            // radius per group: as far as possible while the worst point stays within 5 %
            let limit = reached.max(t) * 1.05;
            for gi in 0..groups.len() {
                let (mut lo, mut hi) = (r_place, 50.0);
                let ok = |r: f64, groups: &Vec<(usize, usize, f64)>| {
                    let mut g2 = groups.clone();
                    g2[gi].2 = r;
                    eval(&g2).iter().copied().fold(0.0, f64::max) <= limit
                };
                if ok(hi, &groups) {
                    lo = hi;
                } else {
                    for _ in 0..12 {
                        let mid = 0.5 * (lo + hi);
                        if ok(mid, &groups) {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                }
                groups[gi].2 = lo;
            }
            groups.sort_by(|a, b| cands[b.0].0.total_cmp(&cands[a.0].0));
            for &(k, n, r_mm) in &groups {
                let (c0, pkg, c, _, l) = cands[k];
                let srf = 1.0 / (2.0 * PI * ((l + l_sp(r_mm)) * c).sqrt());
                let worst_in = |lo: f64, hi: f64| {
                    band.iter()
                        .zip(&cur)
                        .filter(|(&i, _)| freq[i] >= lo && freq[i] <= hi)
                        .map(|(_, &v)| v)
                        .fold(0.0, f64::max)
                };
                let (fa, fb) = ((srf / 3.0).max(freq[0]), (srf * 3.0).min(f_max));
                recs.push(Recommendation {
                    f_lo: fa,
                    f_hi: fb,
                    z_max: worst_in(fa, fb),
                    value: fmt_c(c0),
                    package: pkg.into(),
                    count: n,
                    radius_mm: r_mm,
                    l_each: l + l_sp(r_mm),
                    note: format!("{} effective each at {:.1} V (DC bias, rating {:.1} V assumed), series resonance {:.1} MHz at that distance", fmt_c(c), vrail, ra, srf / 1e6),
                });
            }
            if reached > t {
                let bad: Vec<f64> = band.iter().zip(&cur).filter(|(_, &v)| v > t).map(|(&i, _)| freq[i]).collect();
                let (fa, fb) = (bad[0], *bad.last().unwrap());
                recs.push(Recommendation {
                    f_lo: fa,
                    f_hi: fb,
                    z_max: reached,
                    value: String::new(),
                    package: String::new(),
                    count: 0,
                    radius_mm: 0.0,
                    l_each: 0.0,
                    note: if fb < 1e6 {
                        format!("still {:.1} mΩ above the target after {parts} parts: bulk capacitance (polymer / electrolytic) or the regulator's control loop covers this range", (reached - t) * 1e3)
                    } else {
                        format!("still {:.1} mΩ above the target after {parts} parts: plane capacitance, package / die capacitance, or check the target (current step)", (reached - t) * 1e3)
                    },
                });
            }
        }
        out_ports.push(PortResult {
            refdes: pt.refdes.clone(),
            net: board.net_name(dom[pt.ni]).to_string(),
            label: pt.refdes.clone(),
            at: pt.at,
            bbox: fp_bbox(pt.fi),
            current: pt.current,
            pins: pt.pins,
            z: zs[pi_].clone(),
            z_unbiased: zs.get(np + pi_).cloned(),
            target,
            target_source,
            f_max,
            above,
            caps: links,
            peaks,
            recommendations: recs,
            spread_fit,
        });
    }
    // capacitor flags: nearest IC, far from every IC (high-frequency parts whose path is more than
    // twice their own ESL + mounting and more than twice the best path on this rail), not connected
    // the same IC on several nets of the domain: label with the net
    for i in 0..out_ports.len() {
        if out_ports.iter().filter(|x| x.refdes == out_ports[i].refdes).count() > 1 {
            let short = out_ports[i].net.rsplit('/').next().unwrap_or("").to_string();
            out_ports[i].label = format!("{} ({short})", out_ports[i].refdes);
        }
    }
    // the filters in front of the ICs
    let ics: Vec<isolation::Place> = ports
        .iter()
        .zip(&out_ports)
        .enumerate()
        .map(|(k, (pt, o))| isolation::Place {
            label: o.label.clone(),
            refdes: o.refdes.clone(),
            net: o.net.clone(),
            ni: pt.ni,
            probe: k,
            current: pt.current,
            fsw: None,
        })
        .collect();
    let reg_nodes: Vec<(String, usize)> = reg_places.iter().map(|r| (r.0.refdes.clone(), r.1)).collect();
    let regs: Vec<isolation::Place> = reg_places.into_iter().map(|r| r.0).collect();
    let names: Vec<String> = series.iter().map(|s| s.refdes.clone()).collect();
    let at_freq = freq.iter().map(|&f| solve(f)).collect::<Result<Vec<_>, _>>()?;
    let dom_iso = isolation::Domain {
        ics: &ics,
        regulators: &regs,
        links: &series_ni,
        names: &names,
        nets: nd,
        freq: &freq,
        mats: &at_freq,
        floor: &sdata.transfer_floor,
        from: p.from.as_deref(),
    };
    let at_freq_floor: Vec<f32> = freq.iter().map(|&f| sdata.transfer_floor.z(f) as f32).collect();
    let isolation = isolation::isolations(&dom_iso, &mut solve)?;
    let best_path: HashMap<String, f64> = out_ports
        .iter()
        .map(|pt| (pt.label.clone(), pt.caps.iter().map(|l| l.l_path).fold(f64::INFINITY, f64::min)))
        .collect();
    for (ci, cap) in caps.iter_mut().enumerate() {
        let best = out_ports
            .iter()
            .filter_map(|pt| pt.caps.iter().find(|l| l.cap == ci).map(|l| (l.l_path, pt.label.clone())))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((l, ic)) => {
                let own = cap.esl + cap.l_gnd;
                let ref_l = best_path.get(&ic).copied().unwrap_or(0.0);
                if cap.c_eff < 1e-6 && l > 2.0 * own && l > 2.0 * ref_l && l > 0.5e-9 {
                    cap.flags.push(format!(
                        "far from every IC: path inductance {:.2} nH to {ic} (best capacitor at that IC {:.2} nH, own ESL + mounting {:.2} nH); its series resonance drops to {:.1} MHz",
                        l * 1e9,
                        ref_l * 1e9,
                        own * 1e9,
                        1.0 / (2.0 * PI * ((l + own) * cap.c_eff).sqrt()) / 1e6
                    ));
                }
                cap.l_path_min = Some(l);
                cap.nearest_ic = Some(ic);
            }
            // no IC on its net: a filter capacitor (e.g. at a regulator output before a bead)
            None if out_ports.iter().any(|pt| pt.net == cap.net) => {
                let on = |pt: &&Port| pt.ni == cap_ni[ci] && board_comp[pt.node] == board_comp[cap_node[ci]];
                if let Some(pt) = ports.iter().find(on) {
                    let t = format!("{GRID_LIMIT} between it and {}: it is missing in the result", pt.refdes);
                    warnings.push(format!("{}: {t}", cap.refdes));
                    cap.flags.push(t);
                } else {
                    cap.flags.push(
                        "on copper of its own: no pour, track, via or series part joins it to a load IC of this net"
                            .into(),
                    );
                }
            }
            None => {}
        }
    }
    Ok(IcPdnResult {
        net: board.net_name(net).to_string(),
        voltage: setup.voltage,
        freq,
        ports: out_ports,
        caps,
        cell_mm: cell,
        layers: layers.iter().map(|&l| l as u16).collect(),
        nodes: n,
        regulators,
        vrm,
        domain: dom
            .iter()
            .enumerate()
            .map(|(ni, &dn)| DomainNet {
                net: board.net_name(dn).to_string(),
                voltage: volt[ni],
                caps: cap_ni.iter().filter(|&&x| x == ni).count(),
                c_total: c_net[ni],
                ics: ports.iter().filter(|pt| pt.ni == ni).map(|pt| pt.refdes.clone()).collect(),
                regulators: reg_by_net[ni].clone(),
            })
            .collect(),
        series,
        isolation,
        transfer_floor: at_freq_floor,
        boundary,
        warnings,
        network: p.network.then(|| Network {
            n,
            links: model.links.clone(),
            shunts: model.shunts.clone(),
            ics: ics.iter().zip(&ports).map(|(i, pt)| (i.label.clone(), pt.node)).collect(),
            regulators: reg_nodes,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_fields() {
        // the target for a rail by its written name
        let target = |s: &str, net: &str| {
            let (e, bad) = target_entries(s);
            assert!(bad.is_empty(), "{bad:?}");
            e.into_iter().find(|t| t.rail.as_deref().is_none_or(|r| r == net)).map(|t| (t.z, t.fmax))
        };
        let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() <= 1e-9 * b.abs());
        assert!(near(si("5m"), 5e-3));
        assert!(near(si("0.45nH"), 0.45e-9));
        assert!(near(si("6.3V"), 6.3));
        assert!(near(si("50MHz"), 50e6));
        assert!((si("10mOhm").unwrap() - 0.01).abs() < 1e-12);
        let f = parse_pi_cap("esr=5m esl=0.45n rated=6.3V X5R c@3.3V=2.1u").unwrap();
        assert!(near(f.esr, 5e-3) && near(f.esl, 0.45e-9) && near(f.rated, 6.3));
        assert_eq!(f.dielectric.as_deref(), Some("X5R"));
        assert!(f.c_at.len() == 1 && near(Some(f.c_at[0].0), 3.3) && near(Some(f.c_at[0].1), 2.1e-6));
        assert!(parse_pi_cap("foo").is_err());
        let t = target("VCCINT=10m fmax=50M; +3V3=30m", "+3V3").unwrap();
        assert!(near(Some(t.0), 0.03) && t.1.is_none());
        for t in [
            "VCCINT=10m fmax=50M",
            "VCCINT=10m, fmax=50M",
            "VCCINT=10m;FMAX=50M",
            "VCCINT = 10 mOhm FMax = 50 MHz",
            "+3V3=1m, VCCINT = 10m , fmax=50M",
            "10m, fmax=50M",
        ] {
            let x = target(t, "VCCINT").unwrap();
            assert!(near(Some(x.0), 0.01) && near(x.1, 50e6), "{t}: {x:?}");
        }
        for bad in ["0", "-5m", "nan", "x", "VCCINT=0", "VCCINT=5m fmax=0", "fmax=5M", "VCCINT="] {
            assert_eq!(target_entries(bad).1.len(), 1, "{bad}");
        }
        assert!(near(target("VCCINT=1,5m, +3V3=2m", "VCCINT").map(|t| t.0), 1.5e-3));
        // an unreadable key is ignored, the others stand
        let (f, bad) = read_pi_cap("esr=nan esl=-1u c=0 c@3.3V=2,1u rated=6.3V X5R foo");
        assert_eq!((f.esr, f.esl, f.c, f.rated, f.dielectric.as_deref()), (None, None, None, Some(6.3), Some("X5R")));
        assert!(f.c_at.len() == 1 && (f.c_at[0].1 - 2.1e-6).abs() < 1e-18);
        assert_eq!(bad.len(), 4, "{bad:?}");
        assert_eq!(bad[0], "PI_CAP esr 'nan' not readable – ignored: the package's typical ESR (an estimate)");
        let (f, bad) = read_pi_series("z100=0 rdc=-1 l=nan irated=1A");
        assert!(f == SeriesField { irated: Some(1.0), ..Default::default() } && bad.len() == 3, "{f:?} {bad:?}");
        assert!(near(target("15mOhm", "X").map(|t| t.0), 0.015));
        assert!(target("VCCINT=10m", "+3V3").is_none());
        let t = target("\"/P/VDD CORE\"=5m fmax=20M, +3V3=30m", "/P/VDD CORE").unwrap();
        assert!(near(Some(t.0), 0.005) && near(t.1, 20e6));
        assert_eq!(value_details("10uF 6.3V X5R"), (Some(6.3), "X5R".into()));
        assert_eq!(value_details("100n/16V/X7R"), (Some(16.0), "X7R".into()));
        assert_eq!(value_details("4u7 6V3"), (Some(6.3), String::new()));
    }

    #[test]
    fn derating() {
        let d = DecapData::builtin();
        // 10 µF 0805 6.3 V at 3.3 V: high-CV curve, 52 % of rating → about 0.68 (data: 0.68–0.88)
        let r = d.retention("0805", 10e-6, 3.3, 6.3, "X5R");
        assert!(r > 0.6 && r < 0.75, "{r}");
        assert_eq!(d.retention("0402", 100e-12, 3.3, 50.0, "C0G"), 1.0);
        assert!(d.retention("0402", 100e-9, 3.3, 16.0, "X7R") > 0.9);
        assert_eq!(d.rated_assumed(3.3), 6.3);
        assert_eq!(d.rated_assumed(1.0), 4.0);
    }

    #[test]
    fn rating_field_values() {
        for (s, v) in [
            ("16V", 16.0),
            ("16 V", 16.0),
            ("6.3V", 6.3),
            ("6,3 V", 6.3),
            ("6V3", 6.3),
            ("16VDC", 16.0),
            ("16 Vdc", 16.0),
            ("50 V (DC)", 50.0),
            ("1kV", 1000.0),
            ("1 kV", 1000.0),
            ("25", 25.0),
            ("X7R-25V", 25.0),
            ("25V X7R", 25.0),
            ("2.5V", 2.5),
        ] {
            assert_eq!(parse_rated_field(s), Some(v), "{s}");
        }
        for s in
            ["", "-", "N/A", "~", "16A", "100nF", "0V", "16V/25V", "-55°C to 85°C", "X7R", "100kV", "abc V", "1.2.3V"]
        {
            assert_eq!(parse_rated_field(s), None, "{s}");
        }
        for (s, d) in [
            ("X5R", "X5R"),
            ("x7r", "X7R"),
            ("C0G/NP0", "C0G"),
            ("C0G (NP0)", "C0G"),
            ("NPO", "C0G"),
            ("X7R-25V", "X7R"),
            ("Polymer", "POLYMER"),
            ("Aluminum Polymer", "POLYMER"),
            ("Tantalum", "TANTALUM"),
            ("Aluminum Electrolytic", "ELECTROLYTIC"),
        ] {
            assert_eq!(parse_dielectric_field(s).as_deref(), Some(d), "{s}");
        }
        for s in ["", "Ceramic", "X5R/X7R", "-55°C to 85°C", "Class II"] {
            assert_eq!(parse_dielectric_field(s), None, "{s}");
        }
    }

    #[test]
    fn rating_precedence() {
        let names = DecapData::builtin().rating_fields;
        let fp = |value: &str, props: &[(&str, &str)]| crate::board::Footprint {
            lib: "Capacitor_SMD:C_0402_1005Metric".into(),
            reference: "C1".into(),
            value: value.into(),
            at: [0.0, 0.0],
            props: props.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            dnp: false,
            exclude_from_bom: false,
            sheet: String::new(),
            variants: Vec::new(),
        };
        let from = |r: &CapRating| (r.rated_v, r.rated_from.clone(), r.dielectric.clone(), r.dielectric_from.clone());
        let s = |x: &str| Some(x.to_string());
        // XIAO: Voltage Rating and Dielectric; its Temperature field (a range) is not a dielectric
        let f = fp("100nF", &[("Voltage Rating", "10V"), ("Dielectric", "X5R"), ("Temperature", "-55°C to 85°C")]);
        assert_eq!(
            from(&cap_rating(&f, None, &names)),
            (Some(10.0), s("field Voltage Rating"), s("X5R"), s("field Dielectric"))
        );
        // ThunderScope: names in capitals; the dielectric from its Digi-Key description
        let f = fp(
            "1uF",
            &[("VOLTAGE RATING", "25V"), ("Description", "1 µF ±10% 25V Ceramic Capacitor X5R 0402 (1005 Metric)")],
        );
        assert_eq!(
            from(&cap_rating(&f, None, &names)),
            (Some(25.0), s("field VOLTAGE RATING"), s("X5R"), s("field Description"))
        );
        // PI_CAP first, then the fields, then the value text, then the description – per value
        let f = fp("10u 6.3V X5R", &[("Voltage_Rating", "10V"), ("Description", "CAP 10uF-16V-X7R")]);
        let pc = parse_pi_cap("rated=16V").unwrap();
        assert_eq!(from(&cap_rating(&f, Some(&pc), &names)), (Some(16.0), s("PI_CAP"), s("X5R"), s("value")));
        assert_eq!(from(&cap_rating(&f, None, &names)), (Some(10.0), s("field Voltage_Rating"), s("X5R"), s("value")));
        let f = fp("10uF", &[("Description", "SMD CAP Ceramic 10uF-6.3V-20%-X5R;0402")]);
        assert_eq!(
            from(&cap_rating(&f, None, &names)),
            (Some(6.3), s("field Description"), s("X5R"), s("field Description"))
        );
        // LibreVNA: "Characteristic" with 6V3; a field that cannot be read is passed over
        let f = fp("1uF", &[("Voltage", "n/a"), ("Characteristic", "6V3")]);
        assert_eq!(from(&cap_rating(&f, None, &names)).0, Some(6.3));
        // nothing: the PDN assumes a rating for a class II part, not for C0G or with bias points
        let r = cap_rating(&fp("1uF", &[]), None, &names);
        assert!(r.rated_v.is_none() && r.rating_assumed(1e-6));
        assert!(!cap_rating(&fp("1uF C0G", &[]), None, &names).rating_assumed(1e-6));
        let pc = parse_pi_cap("c@3.3V=0.6u").unwrap();
        assert!(!cap_rating(&fp("1uF", &[]), Some(&pc), &names).rating_assumed(1e-6));
    }
}

#[cfg(test)]
mod grid_tests {
    use super::*;
    use crate::pi::{LoadSpec, PassSpec, SourceSpec};

    /// VCC pour on F.Cu over a GND plane (In1, 0.2 mm), 100 × 60 mm; U1 in the middle, C1 5 mm
    /// and C2 20 mm away, regulator U2 at the edge.
    fn board(extra: &str) -> Board {
        let cap = |r: &str, x: f64, v: &str| {
            format!(
                r#"(footprint "C" (layer "F.Cu") (at {x} 30) (property "Reference" "{r}") (property "Value" "{v}")
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.6) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.6) (layers "F.Cu") (net 2 "GND")))
  (via (at {} 30) (size 0.45) (drill 0.2) (layers "F.Cu" "B.Cu") (net 2))"#,
                x + 0.9
            )
        };
        let pcb = format!(
            r#"(kicad_pcb (version 20240108) (generator "pcbnew")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (1 "In1.Cu" signal) (31 "B.Cu" signal))
  (setup (stackup
    (layer "F.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 1" (type "prepreg") (thickness 0.2) (material "FR4") (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "In1.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 2" (type "core") (thickness 1.2) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02))
    (layer "B.Cu" (type "copper") (thickness 0.035))))
  (net 0 "") (net 1 "+3V3") (net 2 "GND")
  (footprint "U" (layer "F.Cu") (at 50 30) (property "Reference" "U1") (property "Value" "FPGA") (property "PI_LOAD" "+3V3=1A") {extra}
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "+3V3")))
  (footprint "U" (layer "F.Cu") (at 2 30) (property "Reference" "U2") (property "Value" "REG") (property "PI_SOURCE" "+3V3=3.3V")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "+3V3")))
  {}
  {}
  (zone (net 1) (net_name "+3V3") (layer "F.Cu") (filled_polygon (layer "F.Cu") (pts (xy -50 -30) (xy 150 -30) (xy 150 90) (xy -50 90))))
  (zone (net 2) (net_name "GND") (layer "In1.Cu") (filled_polygon (layer "In1.Cu") (pts (xy -50 -30) (xy 150 -30) (xy 150 90) (xy -50 90)))))
"#,
            cap("C1", 55.0, "10uF 6.3V X5R"),
            cap("C2", 70.0, "100nF 16V X7R")
        );
        crate::load_pcb(&pcb).unwrap()
    }

    fn setup() -> RailSetup {
        RailSetup {
            net: "+3V3".into(),
            voltage: 3.3,
            sources: vec![SourceSpec { refdes: "U2".into(), pads: vec![], ..Default::default() }],
            loads: vec![LoadSpec { refdes: "U1".into(), current: 1.0, pads: vec![], origin: "field".into() }],
            ..Default::default()
        }
    }

    /// `zout=` / `lout=` of the regulator replace the 2 mΩ / 20 nH: at 1 kHz the rail sees its R more, the
    /// defaults stay and are marked as estimates.
    #[test]
    fn regulator_output_impedance() {
        let b = board("");
        let p = PdnParams { ic_cells: 2000, ..Default::default() };
        let mut s = setup();
        let r0 = pdn_ic(&b, &s, &[], &p).unwrap();
        assert_eq!((r0.vrm[0].r, r0.vrm[0].l, r0.vrm[0].r_estimate, r0.vrm[0].l_estimate), (2e-3, 20e-9, true, true));
        s.sources[0].zout = Some(50e-3);
        let r1 = pdn_ic(&b, &s, &[], &p).unwrap();
        assert_eq!((r1.vrm[0].r, r1.vrm[0].l_estimate, r1.vrm[0].r_estimate), (50e-3, true, false));
        let dz = r1.ports[0].z[0] - r0.ports[0].z[0];
        assert!((dz - 48e-3).abs() < 1e-3, "{dz}");
        // the lumped model: |R + jωL| at 1 kHz without the capacitors (0.06 S at most)
        s.sources[0].lout = Some(2e-6);
        let l = crate::pdn::pdn(&b, &s, &p).unwrap();
        let want = 50e-3f64.hypot(2.0 * PI * l.freq[0] * 2e-6);
        assert!((l.z_bare[0] - want).abs() < 1e-3 * want, "{} vs {want}", l.z_bare[0]);
        assert_eq!((l.vrm[0].refdes.as_str(), l.vrm[0].l, l.vrm[0].l_estimate), ("U2", 2e-6, false));
        // each rail keeps its own: the values travel from the PI_REG entry through the tree to the rail's source
        let spec = crate::tree::TreeSpec {
            rails: vec![
                crate::tree::RailV { net: "A".into(), voltage: 5.0, ..Default::default() },
                crate::tree::RailV { net: "B".into(), voltage: 3.3, ..Default::default() },
            ],
            elements: vec![
                crate::tree::parse_reg_entry("J1", "", "A input").unwrap().0,
                crate::tree::parse_reg_entry("U1", "", "A > B ldo zout=5m lout=50n").unwrap().0,
            ],
            loads: vec![crate::tree::LoadDef {
                refdes: "U2".into(),
                net: "B".into(),
                current: 0.1,
                ..Default::default()
            }],
            ..Default::default()
        };
        let t = crate::tree::solve_tree(&spec, None).unwrap();
        let src = |n: &str| t.setups.iter().find(|s| s.net == n).unwrap().sources[0].clone();
        assert_eq!((src("A").zout, src("A").lout), (None, None));
        let m = p.vrm(&src("B"), "B");
        assert!((m.r - 5e-3).abs() < 1e-15 && (m.l - 50e-9).abs() < 1e-20 && !m.r_estimate);
    }

    #[test]
    fn plane_inductance_and_ranking() {
        let b = board("");
        let r = pdn_ic(&b, &setup(), &[], &PdnParams { ic_cells: 40000, ..Default::default() }).unwrap();
        let pt = &r.ports[0];
        let l1 = pt.caps.iter().find(|l| l.refdes == "C1").unwrap();
        let l2 = pt.caps.iter().find(|l| l.refdes == "C2").unwrap();
        eprintln!(
            "cell {} mm, nodes {}, C1 {:.1} pH at {:.1} mm, C2 {:.1} pH at {:.1} mm",
            r.cell_mm,
            r.nodes,
            l1.l_path * 1e12,
            l1.dist_mm,
            l2.l_path * 1e12,
            l2.dist_mm
        );
        // plane pair: ΔL = μ0·d/π·ln(D2/D1) for points far from the edges (8 % above it on this grid;
        // on the 100 × 60 mm plane the open edges add another 20 %)
        let dl = MU0 * 0.2e-3 / PI * (l2.dist_mm / l1.dist_mm).ln();
        assert!(((l2.l_path - l1.l_path) - dl).abs() < 0.15 * dl, "ΔL {} vs {}", l2.l_path - l1.l_path, dl);
        assert_eq!(pt.caps[0].refdes, "C1", "nearest first");
        // derating: 10 µF 0805? pitch 1 mm → 0402, high CV at 3.3 V of 6.3 V
        let c1 = &r.caps[pt.caps[0].cap];
        assert!(c1.c_eff < 0.75 * c1.c_nom && !c1.rated_assumed, "{c1:?}");
        // Z at 1 kHz ≈ regulator R (2 mΩ) + plane; target 3.3·3 %/(0.5·1 A) = 0.198 Ω
        assert!((pt.target.unwrap() - 0.198).abs() < 1e-6);
        assert!(pt.z[0] < 0.01, "{}", pt.z[0]);
        // a tight target gives a recommendation
        let b2 = board(r#"(property "PI_TARGET" "+3V3=5m fmax=100M")"#);
        let r2 = pdn_ic(&b2, &setup(), &[], &PdnParams::default()).unwrap();
        let p2 = &r2.ports[0];
        assert!(p2.target_source.starts_with("PI_TARGET"));
        assert!(!p2.above.is_empty() && !p2.recommendations.is_empty(), "{:?}", p2.above);
        // either case and spaces read the same; a rail the board or the part does not have is said, not passed over
        let run = |t: &str| {
            pdn_ic(&board(&format!(r#"(property "PI_TARGET" "{t}")"#)), &setup(), &[], &PdnParams::default()).unwrap()
        };
        let r3 = run("+3v3 = 5m, FMAX=100M");
        assert_eq!((r3.ports[0].target, r3.ports[0].f_max), (p2.target, p2.f_max));
        for (t, why) in [("+3V4=5m", "no net '+3V4'"), ("GND=5m", "U1 has no pad on GND"), ("+3V3=x", "not readable")] {
            let r = run(t);
            assert!(!r.ports[0].target_source.starts_with("PI_TARGET"), "{t}");
            assert!(
                r.warnings.iter().any(|w| w.contains(why) && w.contains("own current step")),
                "{t}: {:?}",
                r.warnings
            );
        }
        for rc in &p2.recommendations {
            eprintln!(
                "{:.2}-{:.2} MHz: {} × {} {} within {:.1} mm ({})",
                rc.f_lo / 1e6,
                rc.f_hi / 1e6,
                rc.count,
                rc.value,
                rc.package,
                rc.radius_mm,
                rc.note
            );
        }
        for pk in &p2.peaks {
            eprintln!("peak {:.2} MHz {:.1} mΩ: {}", pk.f / 1e6, pk.z * 1e3, pk.note);
        }
    }

    /// Two vias (0.3 mm drill) 19.5 mm apart in a +3V3 pour over a GND plane (0.2 mm), the IC's and the
    /// capacitor's pads on B.Cu: the path inductance is the two barrels' links plus the pour's spreading
    /// inductance between two discs of the barrel radius, μ0·d per square × the sheet's resistance per Ω/□
    /// (images for the edges). The contact correction keeps it at any cell (without it the barrels are 0.198 cell
    /// discs: −2 % at 1.25 mm, +4 % at 0.3 mm).
    #[test]
    fn via_contacts_in_a_plane() {
        let pcb = r#"(kicad_pcb (version 20240108) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (1 "In1.Cu" signal) (31 "B.Cu" signal))
  (setup (stackup
    (layer "F.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 1" (type "prepreg") (thickness 0.2) (material "FR4") (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "In1.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 2" (type "core") (thickness 1.2) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02))
    (layer "B.Cu" (type "copper") (thickness 0.035))))
  (net 0 "") (net 1 "+3V3") (net 2 "GND")
  (footprint "U" (layer "B.Cu") (at 10 15) (property "Reference" "U1") (property "Value" "FPGA") (property "PI_LOAD" "+3V3=1A")
    (pad "1" smd rect (at 0 0) (size 0.4 0.4) (layers "B.Cu") (net 1 "+3V3")))
  (footprint "U" (layer "F.Cu") (at 2 3) (property "Reference" "U2") (property "Value" "REG") (property "PI_SOURCE" "+3V3=3.3V")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "+3V3")))
  (footprint "C" (layer "B.Cu") (at 30 15) (property "Reference" "C1") (property "Value" "10uF 6.3V X5R")
    (pad "1" smd rect (at -0.5 0) (size 0.4 0.4) (layers "B.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 0.5 0) (size 0.4 0.4) (layers "B.Cu") (net 2 "GND")))
  (via (at 10 15) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1))
  (via (at 29.5 15) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1))
  (zone (net 1) (net_name "+3V3") (layer "F.Cu") (filled_polygon (layer "F.Cu") (pts (xy 0 0) (xy 40 0) (xy 40 30) (xy 0 30))))
  (zone (net 2) (net_name "GND") (layer "In1.Cu") (filled_polygon (layer "In1.Cu") (pts (xy 0 0) (xy 40 0) (xy 40 30) (xy 0 30)))))"#;
        let b = crate::load_pcb(pcb).unwrap();
        let s = RailSetup {
            net: "+3V3".into(),
            voltage: 3.3,
            sources: vec![SourceSpec { refdes: "U2".into(), pads: vec![], ..Default::default() }],
            loads: vec![LoadSpec { refdes: "U1".into(), current: 1.0, pads: vec![], origin: "field".into() }],
            ..Default::default()
        };
        let l_via = MU0 * 1.435e-3 / (2.0 * PI) * (1.5f64 / 0.15).ln();
        let expect = 2.0 * l_via + MU0 * 0.2e-3 * crate::pi::sheet_pair(40.0, 30.0, 10.0, 29.5, 15.0, 0.15);
        for cells in [1200, 4800, 19200] {
            let r = pdn_ic(&b, &s, &[], &PdnParams { ic_cells: cells, ..Default::default() }).unwrap();
            let l = r.ports[0].caps.iter().find(|l| l.refdes == "C1").unwrap().l_path;
            let e = l / expect - 1.0;
            eprintln!("cell {} mm: {:.1} pH vs {:.1} pH ({:+.2} %)", r.cell_mm, l * 1e12, expect * 1e12, e * 100.0);
            assert!(e.abs() < 0.015, "cell {} mm: {:+.2} %", r.cell_mm, e * 100.0);
        }
    }

    /// +3V3 (regulator U2, switch node SW through L1) feeds +3V3A through the ferrite FB1; the
    /// load U1 and its capacitors sit on +3V3A.
    fn filtered(bead_value: &str) -> Board {
        let cap = |r: &str, x: f64, v: &str, net: (u32, &str)| {
            format!(
                r#"(footprint "C" (layer "F.Cu") (at {x} 30) (property "Reference" "{r}") (property "Value" "{v}")
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.6) (layers "F.Cu") (net {} "{}"))
    (pad "2" smd rect (at 0.5 0) (size 0.5 0.6) (layers "F.Cu") (net 2 "GND")))
  (via (at {} 30) (size 0.45) (drill 0.2) (layers "F.Cu" "B.Cu") (net 2))"#,
                net.0,
                net.1,
                x + 0.9
            )
        };
        let pcb = format!(
            r#"(kicad_pcb (version 20240108) (generator "pcbnew")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (1 "In1.Cu" signal) (31 "B.Cu" signal))
  (setup (stackup
    (layer "F.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 1" (type "prepreg") (thickness 0.2) (material "FR4") (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "In1.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 2" (type "core") (thickness 1.2) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02))
    (layer "B.Cu" (type "copper") (thickness 0.035))))
  (net 0 "") (net 1 "+3V3") (net 2 "GND") (net 3 "+3V3A") (net 4 "SW")
  (footprint "U" (layer "F.Cu") (at 70 30) (property "Reference" "U1") (property "Value" "ADC")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 3 "+3V3A")))
  (footprint "U" (layer "F.Cu") (at 2 30) (property "Reference" "U2") (property "Value" "REG") (property "PI_REG" "x")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 0 -3) (size 1 1) (layers "F.Cu") (net 4 "SW")))
  (footprint "L" (layer "F.Cu") (at 6 27) (property "Reference" "L1") (property "Value" "2.2uH")
    (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu") (net 4 "SW"))
    (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu") (net 1 "+3V3")))
  (footprint "L" (layer "F.Cu") (at 42.5 30) (property "Reference" "FB1") (property "Value" "{bead_value}")
    (pad "1" smd rect (at -0.8 0) (size 0.8 0.9) (layers "F.Cu") (net 1 "+3V3"))
    (pad "2" smd rect (at 0.8 0) (size 0.8 0.9) (layers "F.Cu") (net 3 "+3V3A")))
  {}
  {}
  {}
  (zone (net 1) (net_name "+3V3") (layer "F.Cu") (filled_polygon (layer "F.Cu") (pts (xy -20 10) (xy 41.5 10) (xy 41.5 50) (xy -20 50))))
  (zone (net 3) (net_name "+3V3A") (layer "F.Cu") (filled_polygon (layer "F.Cu") (pts (xy 43.5 10) (xy 100 10) (xy 100 50) (xy 43.5 50))))
  (zone (net 2) (net_name "GND") (layer "In1.Cu") (filled_polygon (layer "In1.Cu") (pts (xy -20 10) (xy 100 10) (xy 100 50) (xy -20 50)))))
"#,
            cap("C10", 10.0, "22uF 10V X5R", (1, "+3V3")),
            cap("C1", 74.0, "1uF 10V X7R", (3, "+3V3A")),
            cap("C2", 66.0, "100nF 16V X7R", (3, "+3V3A"))
        );
        crate::load_pcb(&pcb).unwrap()
    }

    fn rails() -> (RailSetup, RailSetup) {
        let main = RailSetup {
            net: "+3V3".into(),
            voltage: 3.3,
            sources: vec![SourceSpec { refdes: "U2".into(), pads: vec!["1".into()], ..Default::default() }],
            ..Default::default()
        };
        let filt = RailSetup {
            net: "+3V3A".into(),
            voltage: 3.3,
            sources: vec![SourceSpec { refdes: "FB1".into(), pads: vec![], ..Default::default() }],
            loads: vec![LoadSpec { refdes: "U1".into(), current: 0.2, pads: vec![], origin: "field".into() }],
            ..Default::default()
        };
        (main, filt)
    }

    /// An anti-resonance of high Q (1.3 µH ∥ 1 µF, 5 mΩ: 139.6 kHz, Z = L/(R·C) = 260 Ω) between the points of a
    /// sweep with ten points per decade.
    #[test]
    fn peaks_are_refined() {
        let z = |f: f64| {
            let w = 2.0 * PI * f;
            (Cx::new(2.5e-3, w * 1.3e-6).inv() + Cx::new(2.5e-3, -1.0 / (w * 1e-6)).inv()).inv()
        };
        let mut freq: Vec<f64> = (0..61).map(|i| 1e3 * 10f64.powf(i as f64 / 10.0)).collect();
        let mut c = vec![freq.iter().map(|&f| z(f)).collect::<Vec<_>>()];
        let top = |c: &[Cx]| c.iter().map(|z| z.abs()).fold(0.0, f64::max);
        assert!(top(&c[0]) < 40.0, "{}", top(&c[0]));
        refine_peaks(&mut freq, &mut c, 1e8, &mut |f| Ok(vec![z(f)])).unwrap();
        assert!((top(&c[0]) / 260.0 - 1.0).abs() < 0.01, "{}", top(&c[0]));
        assert!(freq.windows(2).all(|w| w[0] < w[1]) && freq.len() < 80, "{}", freq.len());
        // a smooth curve needs nothing
        let n = freq.len();
        let mut c = vec![freq.iter().map(|&f| Cx::new(1e-3, 1e-6 * f)).collect::<Vec<_>>()];
        refine_peaks(&mut freq, &mut c, 1e8, &mut |_| panic!("no maximum")).unwrap();
        assert_eq!(freq.len(), n);
    }

    /// The filter of `filtered` as a two-port: reciprocal, passive, against the ladder regulator ∥ C10 – bead –
    /// C1 ∥ C2 where the copper does not count; the bead without its DC bias is the same as a bead that has none.
    #[test]
    fn filter_impedances() {
        let mut b = filtered("600R@100MHz");
        let fb = b.footprints.iter().position(|f| f.reference == "FB1").unwrap();
        let (mut main, filt) = rails();
        main.sources[0].fsw = Some(400e3);
        main.loads = vec![LoadSpec { refdes: "FB1".into(), current: 0.2, pads: vec![], origin: "pass-through".into() }];
        let all = [main, filt.clone()];
        let p = PdnParams { ic_npts: 61, ..Default::default() };
        // no rated current: not derated, and said
        let plain = pdn_ic(&b, &filt, &all, &p).unwrap();
        assert!(plain.ports[0].z_unbiased.is_none() && plain.isolation[0].z21_unbiased.is_none());
        assert!(plain.warnings.iter().any(|w| w.contains("FB1 (0.2 A)")), "{:?}", plain.warnings);
        b.footprints[fb].props.push(("PI_SERIES".into(), "irated=0.5A".into()));
        let r = pdn_ic(&b, &filt, &all, &p).unwrap();
        let (s, i) = (&r.series[0], &r.isolation[0]);
        let bias = s.bias.as_ref().unwrap();
        assert!(bias.current == Some(0.2) && bias.source == "curve" && s.z100 < 0.25 * bias.z100_unbiased, "{s:?}");
        assert_eq!((i.from.as_str(), i.kind, i.to.as_str()), ("U2", "regulator", "U1"));
        assert!(i.parts == ["FB1"] && r.isolation.len() == 1 && i.reciprocity < 1e-6, "{}", i.reciprocity);
        // without its bias: the run without a rated current
        for (row, q) in i.rows.iter().zip(&plain.isolation[0].rows) {
            let u = row.biased.as_ref().unwrap();
            assert!((u.z22_unbiased / q.z22 - 1.0).abs() < 1e-6 && (u.z21_unbiased / q.z21 - 1.0).abs() < 1e-6);
            assert!(u.z21_band[0] <= row.z21 && row.z21 <= u.z21_band[1]);
            assert!(
                (u.iso_unbiased_db - q.iso_db).abs() < 1e-5 && (u.iso_back_unbiased_db - q.iso_back_db).abs() < 1e-5
            );
            assert!(u.iso_band_db[0] <= row.iso_db && row.iso_db <= u.iso_band_db[1]);
            assert!(u.iso_back_band_db[0] <= row.iso_back_db && row.iso_back_db <= u.iso_back_band_db[1]);
        }
        let cap = |n: &str| r.caps.iter().find(|c| c.refdes == n).unwrap();
        let y = |c: &CapResult, w: f64| Cx::new(c.esr, w * (c.esl + c.l_gnd) - 1.0 / (w * c.c_eff)).inv();
        for row in i.rows.iter().filter(|x| x.hz < 2e6) {
            let w = 2.0 * PI * row.hz;
            let y1 = Cx::new(2e-3, w * 20e-9).inv() + y(cap("C10"), w);
            let y2 = y(cap("C1"), w) + y(cap("C2"), w);
            let zb = SeriesZ { r: s.r, l: s.l, rp: s.rp.unwrap(), lp: s.lp.unwrap(), cp: s.cp.unwrap() }.z(row.hz);
            let sum = zb + y1.inv() + y2.inv();
            let (z21, z22) = (y1.inv() * y2.inv() * sum.inv(), ((zb + y1.inv()).inv() + y2).inv());
            assert!((row.z22 / z22.abs() - 1.0).abs() < 0.05, "{}: Z22 {} vs {}", row.hz, row.z22, z22.abs());
            if !row.below_floor {
                assert!((row.z21 / z21.abs() - 1.0).abs() < 0.1, "{}: Z21 {} vs {}", row.hz, row.z21, z21.abs());
                // a divider in either direction: 1 + Zb·Y of the side the noise arrives at
                let one = Cx::new(1.0, 0.0);
                for (got, y) in [(row.iso_db, y2), (row.iso_back_db, y1)] {
                    let want = 20.0 * (one + zb * y).abs().log10();
                    assert!((got - want).abs() < 0.8, "{}: isolation {got:.2} dB, divider {want:.2} dB", row.hz);
                }
            }
        }
        // the switching frequency and its harmonics are rows of their own
        let at: Vec<&str> = i.rows.iter().map(|r| r.label.as_str()).filter(|l| !l.is_empty()).collect();
        assert_eq!(at, ["U2 fsw", "2 × fsw", "3 × fsw"]);
        // Lp · (C1 + C2) resonates: a ripple there arrives larger, and the derated bead moves it up
        let (f, g) = i.gain.unwrap();
        let (f0, _) = plain.isolation[0].gain.unwrap();
        eprintln!("gain {g:.1} dB at {f:.0} Hz, without DC bias at {f0:.0} Hz");
        assert!(g > 3.0 && f > 1.5 * f0 && i.notes[0].contains("below 0 dB"));
    }

    /// Mats: a change of one branch against the matrix solved anew (three nodes, two beads), and passivity.
    #[test]
    fn branch_changes_without_a_second_solution() {
        use crate::isolation::Mats;
        let f = 3e6;
        let z = |r: f64, l: f64| SeriesZ { r, l, rp: 900.0, lp: l, cp: 0.5e-12 };
        let model = |z: SeriesZ, u: SeriesZ| SeriesModel { z, unbiased: u, band: [z, u], source: "value", bias: None };
        let beads = [model(z(0.1, 1e-7), z(0.1, 1e-6)), model(z(0.3, 2e-7), z(0.3, 9e-7))];
        // node 0 – bead – node 1 – bead – node 2, a shunt at each
        let solve = |b: [SeriesZ; 2]| -> Vec<Cx> {
            let sh = [Cx::new(0.02, 0.4), Cx::new(0.01, -0.5), Cx::new(0.02, -0.05)].map(Cx::inv);
            let y = b.map(|b| b.z(f).inv());
            let o = Cx::new(0.0, 0.0);
            let a =
                [[sh[0] + y[0], o - y[0], o], [o - y[0], sh[1] + y[0] + y[1], o - y[1]], [o, o - y[1], sh[2] + y[1]]];
            let mut t = Vec::new();
            for (i, r) in a.iter().enumerate() {
                t.extend(r.iter().enumerate().map(|(j, v)| (i, j, v.re, v.im)));
            }
            let probes: [[f64; 3]; 5] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [1., -1., 0.], [0., 1., -1.]];
            let rhs: Vec<Vec<(f64, f64)>> = probes.iter().map(|p| p.iter().map(|&x| (x, 0.0)).collect()).collect();
            let x = kisi_sparse::ComplexLu::new(3, &t).unwrap().solve(&rhs).unwrap();
            let dot = |p: &[f64; 3], c: &[(f64, f64)]| {
                p.iter().zip(c).fold(Cx::new(0.0, 0.0), |s, (k, v)| s + Cx::new(k * v.0, k * v.1))
            };
            probes.iter().flat_map(|p| x.iter().map(move |c| dot(p, c))).collect()
        };
        let m = Mats::new(5, solve([beads[0].z, beads[1].z]), 3, &[&beads[0], &beads[1]], f);
        let want = solve([beads[0].unbiased, beads[1].unbiased]);
        for i in 0..3 {
            for j in 0..3 {
                let (a, b) = (m.unbiased(i, j), want[i * 5 + j]);
                assert!((a - b).abs() < 1e-9 * b.abs().max(1e-3), "{i}{j}: {a:?} {b:?}");
            }
        }
        // real part positive semidefinite (2 × 2 of the outer nodes), reciprocal
        assert!((m.z(0, 2) - m.z(2, 0)).abs() < 1e-12);
        assert!(m.z(0, 0).re > 0.0 && m.z(0, 0).re * m.z(2, 2).re >= m.z(0, 2).re.powi(2));
    }

    /// Two pours of +3V3 over the GND plane, U1 on the left one, C1 on the right one, joined as `between` says.
    fn two_pours(between: &str) -> (Board, RailSetup) {
        let pour = |pts: &str| {
            format!(r#"(zone (net 1) (net_name "+3V3") (layer "F.Cu") (filled_polygon (layer "F.Cu") (pts {pts})))"#)
        };
        let copper = match between {
            // a neck 0.14 mm wide and 0.3 mm long, off the cells' centres and faces
            "neck" => pour("(xy 0 0) (xy 10 0) (xy 10 5.03) (xy 10.3 5.03) (xy 10.3 0) (xy 20 0) (xy 20 10) (xy 10.3 10) (xy 10.3 5.17) (xy 10 5.17) (xy 10 10) (xy 0 10)"),
            // a clearance of 0.1 mm
            "gap" => format!("{}{}", pour("(xy 0 0) (xy 10 0) (xy 10 10) (xy 0 10)"), pour("(xy 10.1 0) (xy 20 0) (xy 20 10) (xy 10.1 10)")),
            _ => unreachable!(),
        };
        let pcb = format!(
            r#"(kicad_pcb (version 20240108) (generator "pcbnew") (layers (0 "F.Cu" signal) (1 "In1.Cu" signal) (31 "B.Cu" signal))
  (setup (stackup (layer "F.Cu" (type "copper") (thickness 0.035)) (layer "dielectric 1" (type "prepreg") (thickness 0.2) (material "FR4") (epsilon_r 4.3) (loss_tangent 0.02))
    (layer "In1.Cu" (type "copper") (thickness 0.035)) (layer "dielectric 2" (type "core") (thickness 1.2) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02)) (layer "B.Cu" (type "copper") (thickness 0.035))))
  (net 0 "") (net 1 "+3V3") (net 2 "GND")
  (footprint "U" (layer "F.Cu") (at 5 5) (property "Reference" "U1") (property "Value" "x") (pad "1" smd rect (at 0 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "+3V3")))
  (footprint "C" (layer "F.Cu") (at 15 5) (property "Reference" "C1") (property "Value" "10uF 6.3V X5R")
    (pad "1" smd rect (at -0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 1 "+3V3")) (pad "2" smd rect (at 0.5 0) (size 0.5 0.5) (layers "F.Cu") (net 2 "GND")))
  {copper}
  (zone (net 2) (net_name "GND") (layer "In1.Cu") (filled_polygon (layer "In1.Cu") (pts (xy 0 0) (xy 20 0) (xy 20 10) (xy 0 10)))))"#
        );
        let s = RailSetup {
            net: "+3V3".into(),
            voltage: 3.3,
            loads: vec![LoadSpec { refdes: "U1".into(), current: 0.1, pads: vec![], origin: "field".into() }],
            ..Default::default()
        };
        (crate::load_pcb(&pcb).unwrap(), s)
    }

    /// Copper that is one piece on the board stays one in the grid, also over a neck narrower than a cell, which
    /// carries its own width; copper on either side of a clearance narrower than a cell stays separate.
    #[test]
    fn necks_and_clearances_below_a_cell() {
        let (b, s) = two_pours("neck");
        let run = |b: &Board, cell: f64| {
            let p = PdnParams { ic_cell: Some(cell), ic_npts: 20, fmax: 1e6, ..Default::default() };
            pdn_ic(b, &s, &[], &p).unwrap()
        };
        let l = |r: &IcPdnResult| r.ports[0].caps.iter().find(|l| l.refdes == "C1").map(|l| l.l_path);
        let want = l(&run(&b, 0.05)).unwrap(); // (1.3 % below 0.025 mm)
        for cell in [0.1, 0.15, 0.2, 0.3, 0.6, 1.0] {
            let r = run(&b, cell);
            let e = l(&r).expect("C1 joined over the neck") / want - 1.0;
            eprintln!(
                "cell {cell} mm: {:.0} pH ({:+.1} %; at 0.05 mm {:.0} pH)",
                l(&r).unwrap() * 1e12,
                100.0 * e,
                want * 1e12
            );
            assert!(e.abs() < if cell < 0.5 { 0.12 } else { 0.7 }, "cell {cell} mm: {:+.1} %", 100.0 * e);
            assert!(r.caps[0].flags.iter().all(|f| !f.contains("copper")), "{:?}", r.caps[0].flags);
        }
        let (b, _) = two_pours("gap");
        for cell in [0.1, 0.3, 1.0] {
            let r = run(&b, cell);
            assert!(l(&r).is_none(), "cell {cell} mm bridges the clearance");
            assert!(r.caps[0].flags[0].starts_with("on copper of its own"), "{:?}", r.caps[0].flags);
            assert!(r.warnings.iter().any(|w| w.contains("U1 on +3V3: no copper of the domain")), "{:?}", r.warnings);
        }
    }

    /// A plated hole of more than 2.9 mm (a mounting hole on the rail) is a barrel like others.
    #[test]
    fn a_large_plated_hole() {
        let (mut b, s) = two_pours("neck");
        let k = b.pads.iter().position(|q| q.net == 1).unwrap();
        let mut hole = b.pads[k].clone();
        (hole.size, hole.drill, hole.layers) = ([4.0, 4.0], 3.2, vec![0, 1, 2]);
        b.pads.push(hole);
        assert!(pdn_ic(&b, &s, &[], &PdnParams { ic_npts: 20, ..Default::default() }).is_ok());
    }

    /// Copper that the grid's links lose is told from copper that is separate on the board.
    #[test]
    fn a_piece_is_one_whatever_the_grid_made_of_it() {
        // nodes 0–2 are one piece, its link 1–2 missing; 3–4 another piece; 5 a group node on 3
        let links = [(0, 1, Link::Short), (3, 4, Link::Short), (5, 3, Link::Short)];
        assert_eq!(connected(6, &links, &[]), [0, 0, 2, 3, 3, 3]);
        assert_eq!(connected(6, &links, &[0..3, 3..5]), [0, 0, 0, 3, 3, 3]);
    }

    /// A load switch, a fuse or a diode in the tree is a series part with the tree's resistance: the regulator with
    /// its zout= and lout= feeds the rail through it. Against the ladder regulator ∥ C10 → R → C1 ∥ C2 (where the
    /// parts' own inductances do not count). An alternative source that is off is open.
    #[test]
    fn pass_elements_are_series_parts() {
        let b = filtered("FERRITE");
        // the same part between the rails as something kisi knows no model for
        let mut named = b.clone();
        let fb = named.footprints.iter().position(|f| f.reference == "FB1").unwrap();
        named.footprints[fb].reference = "U9".into();
        let (mut main, mut filt) = rails();
        (main.sources[0].zout, main.sources[0].lout) = (Some(0.01), Some(100e-9));
        let pass = PassSpec { refdes: "U9".into(), from: "+3V3".into(), at: "U9".into(), r: Some(0.2) };
        filt.sources = vec![SourceSpec { refdes: "U9".into(), pass: Some(pass), ..Default::default() }];
        let p = PdnParams { ic_npts: 121, ..Default::default() };
        let r = pdn_ic(&named, &filt, &[main.clone(), filt.clone()], &p).unwrap();
        assert_eq!(r.regulators, ["U2"]);
        assert!(r.vrm.len() == 1 && r.vrm[0].r == 0.01 && r.vrm[0].l == 100e-9, "{:?}", r.vrm);
        // on its input rail it only hands the current on: no IC with a target of its own
        let sw = crate::pi::LoadSpec { refdes: "U9".into(), current: 1.0, origin: "pass-through".into(), pads: vec![] };
        let mut before = main.clone();
        before.loads.push(sw);
        let q = pdn_ic(&named, &filt, &[before, filt.clone()], &p).unwrap();
        assert!(q.ports.len() == r.ports.len() && q.ports.iter().all(|x| x.refdes != "U9"));
        let s = &r.series[0];
        assert!(s.kind == "pass" && s.r == 0.2 && s.source == "PI_REG pass" && r.domain.len() == 2, "{s:?}");
        let cap = |n: &str| r.caps.iter().find(|c| c.refdes == n).unwrap();
        let y = |c: &CapResult, w: f64| Cx::new(c.esr, w * (c.esl + c.l_gnd) - 1.0 / (w * c.c_eff)).inv();
        // The ladder with the copper of the pours. The regulator's loop (100 nH ∥ C10, 120 kHz, 13 mΩ of its own)
        // gets the spreading resistance between U2 and C10 by hand: two 0.5 mm contacts 8 mm apart in two sheets of
        // 35 µm, 2·ρ/(π t)·ln(8/0.5) = 0.87 mΩ; without it the grid's peak is 4.4 % lower than the ladder's. The rest
        // of the copper, between C10 and U1, is what the grid has more than the ladder at 1 kHz.
        let ladder = |f: f64, r_reg: f64, r_rest: f64| {
            let w = 2.0 * PI * f;
            let up = (Cx::new(0.01 + r_reg, w * 100e-9).inv() + y(cap("C10"), w)).inv();
            ((up + Cx::new(0.2 + r_rest, w * s.l)).inv() + y(cap("C1"), w) + y(cap("C2"), w)).inv().abs()
        };
        let r_reg = 2.0 * 1.72e-8 / (PI * 35e-6) * (8.0f64 / 0.5).ln();
        let r_rest = r.ports[0].z[0] - ladder(r.freq[0], 0.0, 0.0) - r_reg;
        // the copper between C10 and U1 by sheet resistance: 0.49 mΩ per square, some squares there and back
        assert!(r.freq[0] <= 1e3 && (1e-3..8e-3).contains(&r_rest), "{r_rest}");
        for (i, &f) in r.freq.iter().enumerate().filter(|(_, f)| **f < 1e6) {
            let z = ladder(f, r_reg, r_rest);
            assert!((r.ports[0].z[i] / z - 1.0).abs() < 0.02, "{f:.0} Hz: {} against {z}", r.ports[0].z[i]);
        }
        // off: no way to the regulator
        filt.sources = vec![SourceSpec { refdes: "C1".into(), ..Default::default() }];
        filt.off = vec!["FB1".into()];
        let r = pdn_ic(&b, &filt, &[main, filt.clone()], &p).unwrap();
        assert!(r.series.is_empty() && r.domain.len() == 1, "{:?}", r.series);
    }

    #[test]
    fn series_parts_up_to_the_regulator() {
        assert_eq!(parse_resistance("4R7"), Some(4.7));
        assert_eq!(parse_resistance("0R"), Some(0.0));
        assert_eq!(parse_resistance("2k2"), Some(2200.0));
        assert_eq!(parse_resistance("10mR"), Some(0.01));
        assert_eq!(parse_resistance("FERRITE"), None);
        // M is mega, m is milli
        for (t, r) in [
            ("1M", 1e6),
            ("4M7", 4.7e6),
            ("10M", 1e7),
            ("1.5MOhm", 1.5e6),
            ("1m5", 1.5e-3),
            ("10m", 0.01),
            ("10mOhm", 0.01),
            ("10 mΩ", 0.01),
            ("2K2", 2200.0),
            ("0.1", 0.1),
            ("R05", 0.05),
            ("0 Ohm", 0.0),
            ("49.9R", 49.9),
        ] {
            let x = parse_resistance(t).unwrap_or(f64::NAN);
            assert!((x - r).abs() <= 1e-12 * r, "{t}: {x}");
        }
        for t in ["nan", "inf", "R", "m", "1.5k2", "10mRx", "", "k"] {
            assert_eq!(parse_resistance(t), None, "{t}");
        }
        assert_eq!(bead_z100("1K@100MHz"), Some(1000.0));
        assert_eq!(bead_z100("BLM18ΩΩΩΩ"), None, "no byte slicing inside a character");
        assert_eq!(bead_z100("600R@100MHz"), Some(600.0));
        assert_eq!(bead_z100("BLM18PG221SN1"), Some(220.0));
        assert_eq!(parse_pi_series("z100=600 rdc=0.15").unwrap().z100, Some(600.0));
        // ratings, checked in the power tree
        let s = parse_pi_series("l=2.2u dcr=30m irated=500mA isat=3.2A irms=2.5 p=0.25W").unwrap();
        assert_eq!((s.irated, s.isat, s.irms, s.p), (Some(0.5), Some(3.2), Some(2.5), Some(0.25)));
        assert!((parse_pi_series("p=100mW").unwrap().p.unwrap() - 0.1).abs() < 1e-15);
        for bad in ["irated=x", "isat=-1A", "irms=0", "p=", "p=0W", "irated=inf", "irated"] {
            assert!(parse_pi_series(bad).is_err(), "{bad}");
        }
        let (main, filt) = rails();
        let b = filtered("FERRITE");
        let r = pdn_ic(&b, &filt, &[main.clone(), filt.clone()], &PdnParams::default()).unwrap();
        // domain: +3V3A, then +3V3 through FB1; SW is a switch node (pin of U2, no rail)
        assert_eq!(r.domain.iter().map(|d| d.net.as_str()).collect::<Vec<_>>(), ["+3V3A", "+3V3"]);
        assert!(r.boundary.iter().any(|x| x.contains("L1") && x.contains("SW")), "{:?}", r.boundary);
        assert_eq!(r.regulators, ["U2"], "FB1 is a series part, not the source");
        let fb = &r.series[0];
        assert!(
            fb.refdes == "FB1" && fb.kind == "bead" && fb.source == "estimate" && (fb.z100 - 220.0).abs() < 1.0,
            "{fb:?}"
        );
        // the regulator is reached through the bead: low impedance at 1 kHz (bead Rdc + regulator)
        let pt = &r.ports[0];
        assert_eq!((pt.refdes.as_str(), pt.net.as_str()), ("U1", "+3V3A"));
        assert!(pt.z[0] < 0.2, "Z(1 kHz) {}", pt.z[0]);
        // only the capacitors of its own net are ranked; the LC resonance of the bead is named
        assert!(pt.caps.iter().all(|l| l.refdes != "C10"));
        let lc = pt.peaks.iter().find(|k| k.note.contains("FB1")).unwrap_or_else(|| panic!("{:?}", pt.peaks));
        eprintln!("filter resonance {:.0} kHz {:.2} Ω: {}", lc.f / 1e3, lc.z, lc.note);
        assert!(lc.f > 100e3 && lc.f < 1e6);
        // without the other rails the domain still follows FB1, but has no regulator
        let r0 = pdn_ic(&b, &filt, &[], &PdnParams::default()).unwrap();
        assert_eq!(r0.domain.len(), 2);
        // from the main rail: the IC behind the bead is a port too
        let rm = pdn_ic(&b, &main, &[main.clone(), filt.clone()], &PdnParams::default()).unwrap();
        assert!(rm.ports.iter().any(|x| x.refdes == "U1" && x.net == "+3V3A"));
        // a rated bead: impedance from the value
        let r6 = pdn_ic(&filtered("600R@100MHz"), &filt, &[main, filt.clone()], &PdnParams::default()).unwrap();
        assert!(r6.series[0].source == "value" && (r6.series[0].z100 - 600.0).abs() < 2.0, "{:?}", r6.series[0]);
    }
}
