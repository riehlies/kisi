//! The supply path of every load: the DC voltage from its regulator (or supply input) through the rails' copper
//! and the pass elements (ferrites, shunts, load switches, 0 Ω links) to the load's pins.
//!
//! A rail fed by a pass element starts at the DC voltage solved at the element's input pads on the rail before
//! it, minus I·R; a regulator sets its output voltage again (its input still sees the cascaded voltage: the
//! headroom of an LDO). `tree::solve_tree` sorts the rail setups parents first, so `solve_rails` cascades chains
//! of pass elements. The ground return is not part of the path: its offset at a part (the ground-return
//! solution, `losses::ground_setups`) adds to the drops here.

use crate::board::Board;
use crate::pi::{PiParams, PiResult, RailSetup};
use crate::tree::{ElemFlow, TreeResult};
use serde::Serialize;

/// The pass element that feeds a rail, if any.
pub fn pass_feed<'t>(tree: &'t TreeResult, net: &str) -> Option<&'t ElemFlow> {
    let id = tree.rails.iter().find(|r| r.net == net)?.fed_by.as_deref()?;
    tree.elements.iter().find(|e| e.id == id && e.kind == "pass" && e.from.is_some())
}

/// The worst DC voltage at the pads of some parts on a solved rail: the one closest to 0 V (the lowest on a
/// positive rail). None if none of them is connected.
pub fn pins_v(r: &PiResult, refs: &[String]) -> Option<f64> {
    let neg = r.voltage < 0.0;
    r.loads
        .iter()
        .filter(|l| refs.contains(&l.refdes))
        .filter_map(|l| if neg { l.v_max } else { l.v_min })
        .reduce(|a, b| if a.abs() <= b.abs() { a } else { b })
}

/// `|a| − |b|`: a drop as a magnitude (negative rails too).
fn drop(a: f64, b: f64) -> f64 {
    a.abs() - b.abs()
}

/// The source voltage of a rail fed by a pass element: the solved voltage at the element's input pads minus
/// I·R (at its input rail's source voltage when its input pads are not connected). None for other rails and
/// before the input rail is solved – the tree's voltage then stands.
pub fn source_voltage<'r>(tree: &TreeResult, net: &str, solved: &dyn Fn(&str) -> Option<&'r PiResult>) -> Option<f64> {
    let e = pass_feed(tree, net)?;
    let r = solved(e.from.as_deref()?)?;
    let vin = pins_v(r, std::slice::from_ref(&e.in_at)).unwrap_or(r.voltage);
    Some(vin - vin.signum() * e.drop_v.unwrap_or(0.0))
}

/// Solve rail setups in their order (`TreeResult::setups` is parents first); a rail fed by a pass element
/// starts at `source_voltage`. Returns every setup as solved (with its source voltage) and its result.
pub fn solve_rails(
    board: &Board,
    tree: Option<&TreeResult>,
    setups: &[RailSetup],
    params: &PiParams,
) -> Vec<(RailSetup, Result<PiResult, String>)> {
    let mut out: Vec<(RailSetup, Result<PiResult, String>)> = Vec::with_capacity(setups.len());
    for s in setups {
        let mut s = s.clone();
        if let Some(t) = tree.filter(|_| !s.ground) {
            let found = |n: &str| out.iter().find(|x| x.0.net == n).and_then(|x| x.1.as_ref().ok());
            if let Some(v) = source_voltage(t, &s.net, &found) {
                s.voltage = v;
            }
        }
        let r = crate::pi::solve_rail(board, &s, params);
        out.push((s, r));
    }
    out
}

/// One part of a load's drop along its supply path.
#[derive(Debug, Clone, Serialize)]
pub struct PathPart {
    /// "copper": a rail's DC drop from its source to the next part of the path; "pass": a pass element's I·R
    pub kind: &'static str,
    /// the rail (copper) or the element id (pass)
    pub name: String,
    /// V (magnitude); None where the rail is not solved or the next part's pads are not connected
    pub drop_v: Option<f64>,
}

/// A load's supply path: from the regulator or input at its head to the load's pins.
#[derive(Debug, Clone, Serialize)]
pub struct LoadPath {
    pub refdes: String,
    pub net: String,
    pub current: f64,
    /// the element at the head of the path (regulator or input; empty if no element feeds it)
    pub source: String,
    /// the voltage it sets (the head rail's voltage in the tree)
    pub v_source: f64,
    /// the worst DC voltage at the load's pins (its load points), over the whole path
    pub v_pins: Option<f64>,
    /// `v_source` − `v_pins` (magnitude)
    pub drop_v: Option<f64>,
    /// the parts of `drop_v` from the head down: copper per rail, each pass element
    pub parts: Vec<PathPart>,
}

/// The input of a regulator or pass element at its pads.
#[derive(Debug, Clone, Serialize)]
pub struct ElemInput {
    pub id: String,
    pub kind: String,
    /// the input rail and its voltage in the tree
    pub rail: String,
    pub v_rail: f64,
    /// the worst DC voltage at the input pads (the rail's copper and the pass elements before it included)
    pub v_pins: Option<f64>,
    /// LDO: the input at its pads minus its output voltage
    pub headroom_v: Option<f64>,
    /// LDO: its dropout voltage at this load (PI_REG `dropout=`, `ElemFlow::dropout_v`)
    pub dropout_v: Option<f64>,
    /// LDO: the headroom against the dropout (`headroom_verdict`): "ok", "too little", "no dropout data"
    pub verdict: Option<&'static str>,
    /// "too little": what is missing (V; without dropout data at least the voltage below the output)
    pub shortfall_v: Option<f64>,
}

/// An LDO's headroom against its dropout voltage at the load: the verdict and, for too little, the shortfall
/// (V). Without dropout data only an input at or below the output is a verdict.
pub fn headroom_verdict(headroom_v: f64, dropout_v: Option<f64>) -> (&'static str, Option<f64>) {
    let short = dropout_v.unwrap_or(0.0) - headroom_v;
    match dropout_v {
        _ if headroom_v <= 0.0 => ("too little", Some(short)),
        None => ("no dropout data", None),
        Some(_) if short > 0.0 => ("too little", Some(short)),
        Some(_) => ("ok", None),
    }
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Paths {
    pub loads: Vec<LoadPath>,
    pub elements: Vec<ElemInput>,
    pub warnings: Vec<String>,
}

/// The supply path of every load of the tree and the input of every element, from the solved rails (with the
/// source voltages of `solve_rails`).
pub fn paths<'r>(tree: &TreeResult, solved: &dyn Fn(&str) -> Option<&'r PiResult>) -> Paths {
    let rail_v = |n: &str| tree.rails.iter().find(|r| r.net == n).map(|r| r.voltage);
    let mut out = Paths::default();
    for l in &tree.loads {
        // rails from the load's up to the first one not fed by a pass element, each with the pass element that
        // takes current from it towards the load
        let mut chain: Vec<(String, Option<&ElemFlow>)> = vec![(l.net.clone(), None)];
        let mut net = l.net.clone();
        while let Some(e) = pass_feed(tree, &net) {
            if chain.len() > tree.elements.len() {
                break;
            }
            net = e.from.clone().unwrap_or_default();
            chain.push((net.clone(), Some(e)));
        }
        let head = chain.last().map(|c| c.0.clone()).unwrap_or_default();
        let source = tree.rails.iter().find(|r| r.net == head).and_then(|r| r.fed_by.clone()).unwrap_or_default();
        let v_source = rail_v(&head).unwrap_or(0.0);
        // from the head down: the copper of each rail to the next part's pads, then that part
        let mut parts = Vec::new();
        for (rail, next) in chain.iter().rev() {
            let refs = match next {
                None => l.at.clone(),
                Some(e) => vec![e.in_at.clone()],
            };
            let cu = solved(rail).and_then(|r| pins_v(r, &refs).map(|v| drop(r.voltage, v)));
            parts.push(PathPart { kind: "copper", name: rail.clone(), drop_v: cu });
            if let Some(e) = *next {
                parts.push(PathPart { kind: "pass", name: e.id.clone(), drop_v: e.drop_v });
            }
        }
        let v_pins = solved(&l.net).and_then(|r| pins_v(r, &l.at));
        out.loads.push(LoadPath {
            refdes: l.refdes.clone(),
            net: l.net.clone(),
            current: l.current,
            source,
            v_source,
            v_pins,
            drop_v: v_pins.map(|v| drop(v_source, v)),
            parts,
        });
    }
    for e in tree.elements.iter().filter(|e| e.kind != "input") {
        let Some(from) = e.from.clone() else { continue };
        let v_pins = solved(&from).and_then(|r| pins_v(r, std::slice::from_ref(&e.in_at)));
        // an LDO cannot change the sign: no headroom to judge
        let sign = e.kind != "ldo" || v_pins.is_none_or(|v| v * e.v_out >= 0.0);
        if !sign {
            out.warnings.push(format!(
                "{} (LDO): input {:.4} V and output {} V have different signs – check the voltages and the kind",
                e.id,
                v_pins.unwrap_or(0.0),
                crate::tree::field_num(e.v_out)
            ));
        }
        let headroom_v = (e.kind == "ldo" && sign).then(|| v_pins.map(|v| drop(v, e.v_out))).flatten();
        if let Some(h) = headroom_v.filter(|h| *h <= 0.0) {
            out.warnings.push(format!(
                "{} (LDO): {:.4} V at its input pads is {:.1} mV below its output {} V – no regulation",
                e.id,
                v_pins.unwrap_or(0.0),
                -h * 1e3,
                crate::tree::field_num(e.v_out)
            ));
        }
        // a buck needs its input above its output, a boost below; other signs or kinds are not judged
        let vin = v_pins.unwrap_or(e.v_in);
        let wrong_side = vin * e.v_out > 0.0
            && match e.kind.as_str() {
                "buck" => vin.abs() <= e.v_out.abs(),
                "boost" => vin.abs() >= e.v_out.abs(),
                _ => false,
            };
        if wrong_side {
            out.warnings.push(format!(
                "{} ({}): {:.4} V at its input pads is not {} its output {} V – a {} cannot regulate this; check the voltages and the kind",
                e.id,
                e.kind,
                vin,
                if e.kind == "buck" { "above" } else { "below" },
                crate::tree::field_num(e.v_out),
                e.kind
            ));
        }
        let dropout_v = e.dropout_v;
        let (verdict, shortfall_v) = headroom_v.map(|h| headroom_verdict(h, dropout_v)).unzip();
        let shortfall_v = shortfall_v.flatten();
        if let (Some(h), Some(d), Some(s)) = (headroom_v.filter(|h| *h > 0.0), dropout_v, shortfall_v) {
            out.warnings.push(format!(
                "{} (LDO): headroom {:.1} mV at its input pads, dropout {:.1} mV at {:.3} A{} – {:.1} mV too little, no regulation",
                e.id,
                h * 1e3,
                d * 1e3,
                e.i_out,
                if e.dropout_unscaled { " (not scaled: no rated current)" } else { "" },
                s * 1e3
            ));
        }
        out.elements.push(ElemInput {
            id: e.id.clone(),
            kind: e.kind.clone(),
            v_rail: rail_v(&from).unwrap_or(e.v_in),
            rail: from,
            v_pins,
            headroom_v,
            dropout_v,
            verdict,
            shortfall_v,
        });
    }
    out
}

#[cfg(test)]
mod tests;
