//! The supply path of every load: the DC voltage from its regulator (or supply input) through the rails' copper
//! and the pass elements (ferrites, shunts, load switches, 0 Ω links) to the load's pins.
//!
//! A rail fed by a pass element starts at the DC voltage solved at the element's input pads on the rail before
//! it, minus I·R; a regulator sets its output voltage again (its input still sees the cascaded voltage: the
//! headroom of an LDO). `tree::solve_tree` sorts the rail setups parents first, so `solve_rails` cascades chains
//! of pass elements. The ground return is not part of the path. What it adds (`drop_gnd_v`) is the ground's offset at
//! the part against the one at the regulator or input that sets the voltage: a regulator holds its output against its
//! own ground pads (`losses::ground_setups` keeps them in the solution also where no current returns there).

use crate::board::Board;
use crate::pi::{Feed, PiParams, PiResult, RailSetup};
use crate::tree::{ElemFlow, TreeResult};
use serde::Serialize;

/// The pass elements that feed a rail: several where links share its current; empty when a regulator or an input
/// does (or helps).
pub fn pass_feeds<'t>(tree: &'t TreeResult, net: &str) -> Vec<&'t ElemFlow> {
    let on: Vec<&ElemFlow> = tree.elements.iter().filter(|e| e.to == net && !e.off && e.share != Some(0.0)).collect();
    if on.iter().all(|e| e.kind == "pass" && e.from.is_some()) {
        on
    } else {
        vec![]
    }
}

/// The voltage at the input pads of the pass elements `f` that feed a rail, on their solved input rail `r` (its
/// source voltage where none of their pads is connected): of several the mean, weighted by their currents.
fn input_v(r: &PiResult, f: &[&ElemFlow]) -> f64 {
    let v = |e: &ElemFlow| pins_v(r, std::slice::from_ref(&e.in_at)).unwrap_or(r.voltage);
    let i: f64 = f.iter().map(|e| e.i_out).sum();
    if i > 0.0 {
        f.iter().map(|e| v(e) * e.i_out / i).sum()
    } else {
        f.first().map_or(r.voltage, |e| v(e))
    }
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

/// The source voltage of a rail fed by pass elements: the solved voltage at their input pads minus I·R (at their
/// input rail's source voltage when the pads are not connected). Elements from different rails: the lowest. None
/// for other rails and before the input rail is solved – the tree's voltage then stands.
pub fn source_voltage<'r>(tree: &TreeResult, net: &str, solved: &dyn Fn(&str) -> Option<&'r PiResult>) -> Option<f64> {
    let feeds = pass_feeds(tree, net);
    let mut froms: Vec<&str> = feeds.iter().filter_map(|e| e.from.as_deref()).collect();
    froms.dedup();
    let mut out: Option<f64> = None;
    for n in froms {
        let f: Vec<&ElemFlow> = feeds.iter().copied().filter(|e| e.from.as_deref() == Some(n)).collect();
        let vin = input_v(solved(n)?, &f);
        // links of one rail drop the same I·R
        let v = vin - vin.signum() * f.iter().filter_map(|e| e.drop_v).fold(0.0, f64::max);
        out = Some(out.filter(|o| o.abs() <= v.abs()).unwrap_or(v));
    }
    out
}

/// Resistance that stands for none (Ω): two links of 0 Ω share through the copper alone.
const R_LINK_MIN: f64 = 1e-6;

/// The resistance of the pass elements before a rail (Ω), up to the regulators and inputs that hold their voltage.
fn r_before(tree: &TreeResult, net: &str, depth: usize) -> f64 {
    let on: Vec<&ElemFlow> = tree.elements.iter().filter(|e| e.to == net && !e.off && e.share != Some(0.0)).collect();
    let (true, true) = (depth > 0, on.iter().all(|e| e.kind == "pass")) else { return 0.0 };
    let r = |e: &&ElemFlow| e.r + e.from.as_ref().map_or(0.0, |f| r_before(tree, f, depth - 1));
    match on[..] {
        [] => 0.0,
        [e] => r(&e),
        _ => 1.0 / on.iter().map(|e| 1.0 / r(e).max(R_LINK_MIN)).sum::<f64>(),
    }
}

/// How several sources feed the rail of `setup` together (None: one source).
///
/// * Regulators that share by their rating or equally keep the tree's shares: their real split follows from their
///   control, not from the rail's copper.
/// * Links, and unlike sources that were named together, are voltages behind resistances. A link's voltage is that at
///   its input pads without the current of these links; its resistance r and what the copper of its input rail (from
///   unit currents at the pads) and the links before that rail add. So the copper on both sides and the links find
///   their split together. An input or regulator among them holds the voltage it sets.
pub fn feed<'r>(
    board: &Board,
    tree: &TreeResult,
    setup: &RailSetup,
    solved: &dyn Fn(&str) -> Option<&'r PiResult>,
    params: &PiParams,
) -> Option<Feed> {
    let src = &setup.sources;
    if src.len() < 2 || setup.ground {
        return None;
    }
    if src.iter().any(|s| s.pass.is_none() && s.v_set.is_none()) {
        return Some(Feed::Shares(src.iter().map(|s| s.share).collect::<Option<Vec<f64>>>()?));
    }
    let total: f64 = tree.rails.iter().find(|r| r.net == setup.net)?.i_total;
    let i0: Vec<f64> = src.iter().map(|s| s.share.unwrap_or(0.0) * total).collect();
    let mut z: Vec<Vec<f64>> = vec![vec![0.0; src.len()]; src.len()];
    for (k, s) in src.iter().enumerate() {
        z[k][k] = s.pass.as_ref().and_then(|p| p.r).unwrap_or(0.0).max(R_LINK_MIN);
    }
    let mut from: Vec<&str> = src.iter().filter_map(|s| s.pass.as_ref()).map(|p| p.from.as_str()).collect();
    from.dedup();
    for n in from {
        let on: Vec<(usize, &str)> = src
            .iter()
            .enumerate()
            .filter_map(|(k, s)| s.pass.as_ref().filter(|p| p.from == n).map(|p| (k, p.at.as_str())))
            .collect();
        let up = r_before(tree, n, tree.elements.len());
        let parent = tree.setups.iter().find(|s| s.net == n).filter(|_| solved(n).is_some());
        for &(j, at) in &on {
            // 1 A at the pads of link j: what the pads of the others fall by
            let probe = parent.and_then(|s| {
                let load = |(_, r): &(usize, &str)| crate::pi::LoadSpec {
                    refdes: r.to_string(),
                    current: if *r == at { 1.0 } else { 0.0 },
                    ..Default::default()
                };
                let mut loads: Vec<crate::pi::LoadSpec> = Vec::new();
                for l in on.iter().map(load) {
                    if !loads.iter().any(|x| x.refdes == l.refdes) {
                        loads.push(l);
                    }
                }
                crate::pi::solve_rail(board, &RailSetup { voltage: 1e3, loads, feed: None, ..s.clone() }, params).ok()
            });
            for &(k, at) in &on {
                let cu = probe.as_ref().and_then(|r| pins_v(r, &[at.to_string()])).map_or(0.0, |v| 1e3 - v);
                z[k][j] += cu + up;
            }
        }
    }
    // equal both ways (reciprocity; the lowest voltage of several pads breaks it a little)
    for a in 0..src.len() {
        for b in 0..a {
            let m = 0.5 * (z[a][b] + z[b][a]);
            (z[a][b], z[b][a]) = (m, m);
        }
    }
    let v = src
        .iter()
        .enumerate()
        .map(|(k, s)| match &s.pass {
            None => s.v_set.unwrap_or(0.0),
            Some(p) => {
                let e = tree.elements.iter().find(|e| e.refdes == p.refdes && e.to == setup.net);
                let at = solved(&p.from).map(|r| pins_v(r, std::slice::from_ref(&p.at)).unwrap_or(r.voltage));
                let own = z[k][k] - p.r.unwrap_or(0.0).max(R_LINK_MIN);
                let before: f64 = (0..src.len()).map(|j| if j == k { own } else { z[k][j] } * i0[j]).sum();
                at.or(e.map(|e| e.v_in)).unwrap_or(0.0).abs() + before
            }
        })
        .collect();
    Some(Feed::Links { v, z })
}

/// Set the source voltage and the feed of a rail from the rails solved before it.
pub fn prepare<'r>(
    board: &Board,
    tree: &TreeResult,
    setup: &mut RailSetup,
    solved: &dyn Fn(&str) -> Option<&'r PiResult>,
    params: &PiParams,
) {
    if setup.ground {
        return;
    }
    if let Some(v) = source_voltage(tree, &setup.net, solved) {
        setup.voltage = v;
    }
    setup.feed = feed(board, tree, setup, solved, params);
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
        if let Some(t) = tree {
            let found = |n: &str| out.iter().find(|x| x.0.net == n).and_then(|x| x.1.as_ref().ok());
            prepare(board, t, &mut s, &found, params);
        }
        let r = crate::pi::solve_rail(board, &s, params);
        if let Ok(r) = &r {
            s.voltage = r.voltage;
        }
        out.push((s, r));
    }
    out
}

/// One part of a load's drop along its supply path.
#[derive(Debug, Clone, Serialize)]
pub struct PathPart {
    /// "copper": a rail's DC drop from its source to the next part of the path; "pass": a pass element's I·R
    pub kind: &'static str,
    /// the rail (copper) or the element id (pass; "R1+R2" for links that share)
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
    /// `drop_v` and the ground between the source and the load: what is missing between the load's own pins; None
    /// without a ground return at both
    pub drop_gnd_v: Option<f64>,
    /// the parts of `drop_v` from the head down: copper per rail, each pass element
    pub parts: Vec<PathPart>,
}

/// The input of a regulator or pass element at its pads.
#[derive(Debug, Clone, Serialize)]
pub struct ElemInput {
    pub id: String,
    /// the part whose pads take the input current
    pub in_at: String,
    pub kind: String,
    /// the input rail and its voltage in the tree
    pub rail: String,
    pub v_rail: f64,
    /// the worst DC voltage at the input pads (the rail's copper and the pass elements before it included)
    pub v_pins: Option<f64>,
    /// a regulator's input: its drop from the source before it with the ground between them (`LoadPath::drop_gnd_v`)
    pub drop_gnd_v: Option<f64>,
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

/// Rails from `net` up to the first one not fed by a pass element, each with the pass elements that take current from
/// it towards `net`.
fn up<'t>(tree: &'t TreeResult, net: &str) -> Vec<(String, Vec<&'t ElemFlow>)> {
    let mut chain: Vec<(String, Vec<&ElemFlow>)> = vec![(net.to_string(), vec![])];
    let mut net = net.to_string();
    loop {
        // of links from different rails the path follows the first one's
        let f = pass_feeds(tree, &net);
        let Some(from) = f.first().and_then(|e| e.from.clone()) else { break };
        if chain.len() > tree.elements.len() {
            break;
        }
        net = from;
        chain.push((net.clone(), f.into_iter().filter(|e| e.from.as_deref() == Some(&net)).collect()));
    }
    chain
}

/// The ground's offset (V, against the supply input) at a part, from the solved ground nets: `pick` its value on one of
/// them, of several the largest or, with `low`, the lowest. A ground net joined to another one counts from there.
fn ground_at(
    grounds: &[&PiResult],
    refdes: &str,
    low: bool,
    pick: &dyn Fn(&crate::pi::LoadResult) -> Option<f64>,
    depth: usize,
) -> Option<f64> {
    let own = grounds.iter().filter_map(|g| {
        let base = g.sources.first().map_or(0.0, |s| {
            let joined = if s.refdes == refdes || depth == 0 {
                None
            } else {
                ground_at(grounds, &s.refdes, low, &|l| l.v_mean, depth - 1)
            };
            joined.unwrap_or(0.0)
        });
        let at = g.loads.iter().find(|l| l.refdes == refdes).and_then(pick);
        at.map(|v| v + base)
    });
    let worst = own.reduce(|a, b| if low { a.min(b) } else { a.max(b) });
    // the reference itself
    worst.or_else(|| grounds.iter().any(|g| g.sources.iter().any(|s| s.refdes == refdes)).then_some(0.0))
}

/// The supply path of every load of the tree and the input of every element, from the solved rails (with the
/// source voltages of `solve_rails`) and ground nets.
pub fn paths<'r>(tree: &TreeResult, solved: &dyn Fn(&str) -> Option<&'r PiResult>, grounds: &[&PiResult]) -> Paths {
    let rail_v = |n: &str| tree.rails.iter().find(|r| r.net == n).map(|r| r.voltage);
    // the voltage at the head of a path (unlike sources together: where the copper lets them hold the rail)
    let head_v = |n: &str| {
        let shared = solved(n).filter(|r| matches!(r.feed, Some(Feed::Links { .. })));
        shared.map(|r| r.voltage).or(rail_v(n))
    };
    // `drop` from the source of the rail `head` to a part, and the ground between them
    let with_ground = |head: &str, v_source: f64, refdes: &str, drop: Option<f64>| -> Option<f64> {
        let on: Vec<&ElemFlow> =
            tree.elements.iter().filter(|e| e.to == head && !e.off && e.share != Some(0.0)).collect();
        let sum: f64 = on.iter().map(|e| e.i_out).sum();
        let at: Vec<f64> =
            on.iter().map(|e| ground_at(grounds, &e.refdes, false, &|l| l.v_mean, 4)).collect::<Option<Vec<f64>>>()?;
        let g0 = match at[..] {
            [] => return None,
            [g] => g,
            _ if sum > 0.0 => on.iter().zip(&at).map(|(e, g)| g * e.i_out / sum).sum(),
            _ => at[0],
        };
        let low = v_source < 0.0;
        let g = ground_at(grounds, refdes, low, &|l| if low { l.v_min } else { l.v_max }, 4)?;
        Some(drop? + if low { g0 - g } else { g - g0 })
    };
    let mut out = Paths::default();
    for l in &tree.loads {
        let chain = up(tree, &l.net);
        let head = chain.last().map(|c| c.0.clone()).unwrap_or_default();
        let source = tree.rails.iter().find(|r| r.net == head).and_then(|r| r.fed_by.clone()).unwrap_or_default();
        let v_source = head_v(&head).unwrap_or(0.0);
        // from the head down: the copper of each rail to the next part's pads, then that part
        let mut parts = Vec::new();
        for (i, (rail, next)) in chain.iter().enumerate().rev() {
            let at = |r: &PiResult| match next.as_slice() {
                [] => pins_v(r, &l.at),
                f => f.iter().any(|e| pins_v(r, std::slice::from_ref(&e.in_at)).is_some()).then(|| input_v(r, f)),
            };
            let cu = solved(rail).and_then(|r| at(r).map(|v| drop(r.voltage, v)));
            parts.push(PathPart { kind: "copper", name: rail.clone(), drop_v: cu });
            if !next.is_empty() {
                let name = next.iter().map(|e| e.id.as_str()).collect::<Vec<_>>().join("+");
                // links that share: what is left between the pads before and after them
                let after = solved(&chain[i - 1].0).filter(|a| matches!(a.feed, Some(Feed::Links { .. })));
                let several = after.zip(solved(rail)).map(|(a, r)| drop(input_v(r, next), a.voltage));
                parts.push(PathPart { kind: "pass", name, drop_v: several.or(next[0].drop_v) });
            }
        }
        let v_pins = solved(&l.net).and_then(|r| pins_v(r, &l.at));
        let drop_v = v_pins.map(|v| drop(v_source, v));
        out.loads.push(LoadPath {
            refdes: l.refdes.clone(),
            net: l.net.clone(),
            current: l.current,
            source,
            v_source,
            v_pins,
            drop_v,
            drop_gnd_v: with_ground(&head, v_source, &l.refdes, drop_v),
            parts,
        });
    }
    for e in tree.elements.iter().filter(|e| e.kind != "input" && !e.off) {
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
        let drop_gnd_v = (e.kind != "pass")
            .then(|| {
                let head = up(tree, &from).pop()?.0;
                let v0 = head_v(&head)?;
                with_ground(&head, v0, &e.refdes, v_pins.map(|v| drop(v0, v)))
            })
            .flatten();
        out.elements.push(ElemInput {
            in_at: e.in_at.clone(),
            drop_gnd_v,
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
