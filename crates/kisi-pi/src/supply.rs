//! A rail fed by several elements: which ones share its current, and which are alternatives.
//!
//! * Links (pass elements between the same two rails) share the current by their conductance; without any
//!   resistance equally (an estimate).
//! * Regulators of one kind from one input rail to one output voltage share it by their rated current, equally
//!   when one has none (an estimate: the real split follows their output voltages and load lines).
//! * Several named together (`D1+D2`) that are neither: each feeds what its voltage and resistance let it
//!   (`share_by_voltage`); one below the rail feeds nothing – it is taken to block, like a diode.
//! * Different sources – USB or battery, a buck or an LDO, two supply inputs – are alternatives like the assembly
//!   variants: one of them feeds the rail, the others are off (no current, no loss, no quiescent current). The
//!   choice comes from `<board>.kisi.json` (`"supply": {"VSYS": "D1"}`), the command line (`--supply VSYS=D1`) or
//!   the viewer; `D1+D2` names several that feed together. Without a choice the source with the highest voltage
//!   at the rail feeds it (what a diode-OR does; the first of equals), with a warning.

use crate::board::Board;
use crate::quantity::Range;
use crate::tree::{elem_id, field_num, ElemSpec};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// A choice of the source of a rail: the element's id, or several joined with `+`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SupplyPick {
    pub rail: String,
    pub source: String,
    /// "kisi.json", "command line" or "viewer"
    pub by: String,
}

/// One of the sources a rail can be fed from.
#[derive(Debug, Clone, Serialize)]
pub struct SupplyOption {
    /// what the choice names: "D1", or "R1+R2" for elements that share
    pub id: String,
    pub kind: String,
    pub part: String,
    pub from: Option<String>,
    /// the voltage it gives the rail without a load (V)
    pub voltage: f64,
}

/// A rail with alternative sources and the one in use.
#[derive(Debug, Clone, Serialize)]
pub struct RailSupply {
    pub rail: String,
    pub active: String,
    pub alternatives: Vec<SupplyOption>,
    /// who chose: "kisi.json", "command line", "viewer"; None: nobody, the highest voltage
    pub chosen_by: Option<String>,
}

/// An element with its input and output rail in the board's spelling.
pub(crate) type Elem = (ElemSpec, Option<String>, String);

/// How the feeding elements work together (`resolve`).
#[derive(Debug, Default)]
pub(crate) struct Feeds {
    /// share of its rail's current per element (0: off)
    pub share: Vec<f64>,
    pub off: Vec<bool>,
    /// how the share came about and whether it is an estimate; None for a rail's only source
    pub note: Vec<Option<(String, bool)>>,
    pub rails: Vec<RailSupply>,
    /// rails that unlike elements feed together: their elements; the tree finds the shares (`share_by_voltage`)
    pub mixed: Vec<(String, Vec<usize>)>,
    /// the rails' voltages without a load
    pub nominal: HashMap<String, f64>,
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * a.abs().max(b.abs())
}

/// The name of a set of elements in a choice: "R1+R2".
fn label(elems: &[Elem], set: &[usize]) -> String {
    set.iter().map(|&i| elem_id(&elems[i].0)).collect::<Vec<_>>().join("+")
}

/// The voltage an element gives its rail without a load: a pass element its input's, the others the one written
/// at their output, else the rail's (0: unknown).
fn feed_voltage(e: &Elem, given: &HashMap<String, f64>, now: &HashMap<String, f64>) -> f64 {
    let at = |m: &HashMap<String, f64>, n: &String| m.get(n).copied().filter(|v| *v != 0.0);
    let own = || e.0.v_out.or_else(|| at(given, &e.2)).unwrap_or(0.0);
    match &e.1 {
        Some(f) if e.0.kind == "pass" => at(now, f).unwrap_or_else(own),
        _ => own(),
    }
}

/// The elements in `set` feed one rail together: links between the same rails, or regulators of one kind from one
/// rail to one voltage.
fn together(a: &Elem, b: &Elem, given: &HashMap<String, f64>) -> bool {
    let v = |e: &Elem| feed_voltage(e, given, given);
    a.0.kind == b.0.kind && a.0.kind != "input" && a.1 == b.1 && (a.0.kind == "pass" || same(v(a), v(b)))
}

/// One rail fed by several unlike sources, each an open-circuit voltage `v` (V, magnitude) behind a resistance
/// `r` (Ω) that only delivers current: the shares of the rail's current `i` (A) and the rail's voltage. The sources
/// without a resistance hold the rail at the highest of their voltages, equal ones share equally; the others give
/// (v − rail)/r. Without a current the highest source counts.
pub(crate) fn share_by_voltage(src: &[(f64, f64)], i: f64) -> (Vec<f64>, f64) {
    let top = src.iter().fold(0.0, |a: f64, s| a.max(s.0));
    let stiff = src.iter().filter(|s| s.1 <= 0.0).fold(0.0, |a: f64, s| a.max(s.0));
    let first = |v: f64| src.iter().position(|s| same(s.0, v)).unwrap_or(0);
    if i <= 0.0 || top <= 0.0 {
        let k = first(top);
        return ((0..src.len()).map(|j| if j == k { 1.0 } else { 0.0 }).collect(), top);
    }
    // the rail without the stiff sources: from the highest source down, as many as conduct there
    let mut soft: Vec<(f64, f64)> = src.iter().copied().filter(|s| s.1 > 0.0 && s.0 > 0.0).collect();
    soft.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut g, mut gv, mut v) = (0.0, 0.0, f64::NEG_INFINITY);
    for s in &soft {
        if s.0 <= v {
            break;
        }
        g += 1.0 / s.1;
        gv += s.0 / s.1;
        v = (gv - i) / g;
    }
    let v = if stiff > 0.0 { v.max(stiff) } else { v };
    let mut a: Vec<f64> = src.iter().map(|s| if s.1 > 0.0 { ((s.0 - v) / s.1).max(0.0) } else { 0.0 }).collect();
    let rest = (i - a.iter().sum::<f64>()).max(0.0);
    let hold: Vec<usize> = (0..src.len()).filter(|&j| src[j].1 <= 0.0 && stiff > 0.0 && same(src[j].0, v)).collect();
    for &j in &hold {
        a[j] = rest / hold.len() as f64;
    }
    let sum: f64 = a.iter().sum();
    (a.iter().map(|x| x / sum).collect(), v)
}

/// The shares of the elements that feed one rail together, and how they came about (with "an estimate" or not).
fn shares(elems: &[Elem], set: &[usize], given: &HashMap<String, f64>) -> (Vec<f64>, Option<(String, bool)>) {
    let n = set.len() as f64;
    if set.len() < 2 {
        return (vec![1.0; set.len()], None);
    }
    let like = set[1..].iter().all(|&i| together(&elems[set[0]], &elems[i], given));
    let weights: Option<(Vec<f64>, &str, bool)> = if like && elems[set[0]].0.kind == "pass" {
        let r: Vec<f64> = set.iter().map(|&i| elems[i].0.r).collect();
        match r.iter().filter(|r| **r <= 0.0).count() {
            0 => Some((r.iter().map(|r| 1.0 / r).collect(), "by conductance", false)),
            z if z == r.len() => None,
            _ => Some((
                r.iter().map(|r| if *r <= 0.0 { 1.0 } else { 0.0 }).collect(),
                "through the links without a resistance",
                true,
            )),
        }
    } else if like {
        let i: Option<Vec<f64>> = set.iter().map(|&i| elems[i].0.imax.filter(|x| Range::Positive.holds(*x))).collect();
        i.map(|w| (w, "by rated current", true))
    } else {
        None
    };
    match weights {
        Some((w, how, est)) => {
            let sum: f64 = w.iter().sum();
            (w.iter().map(|x| x / sum).collect(), Some((how.to_string(), est)))
        }
        None => (vec![1.0 / n; set.len()], Some(("equally".into(), true))),
    }
}

/// The rails' voltages without a load, from the ones given and the feeding elements: a pass element carries its
/// input's voltage on; where several feed together the lowest counts, of the unlike ones on the rails `mixed` the
/// highest.
fn nominal(elems: &[Elem], off: &[bool], given: &HashMap<String, f64>, mixed: &[&str]) -> HashMap<String, f64> {
    let mut v = given.clone();
    for _ in 0..elems.len() + 1 {
        let mut next = v.clone();
        let mut low: BTreeMap<&str, f64> = BTreeMap::new();
        for (e, _) in elems.iter().zip(off).filter(|(_, off)| !**off) {
            let x = feed_voltage(e, given, &v);
            let l = low.entry(e.2.as_str()).or_insert(x);
            if (x.abs() < l.abs()) != mixed.contains(&e.2.as_str()) {
                *l = x;
            }
        }
        next.extend(low.into_iter().filter(|x| x.1 != 0.0).map(|(n, x)| (n.to_string(), x)));
        if next == v {
            break;
        }
        v = next;
    }
    v
}

/// The rail of a choice in the board's spelling: of several nets the name fits, the one that the named elements feed.
/// An error: no such net, or still several.
pub(crate) fn pick_rail(board: Option<&Board>, elems: &[Elem], rail: &str, source: &str) -> Result<String, String> {
    let Some(b) = board else { return Ok(rail.to_string()) };
    let c: Vec<&str> = crate::pi::nets_named(b, rail).into_iter().map(|n| b.net_name(n)).collect();
    let words: Vec<&str> = source.split('+').map(str::trim).collect();
    let named = |e: &ElemSpec| words.iter().any(|w| elem_id(e) == *w || e.refdes == *w);
    let fed: Vec<&str> = c.iter().copied().filter(|n| elems.iter().any(|e| e.2 == *n && named(&e.0))).collect();
    match (&c[..], &fed[..]) {
        // (a rail of a tree that the board does not have)
        ([], _) if elems.iter().any(|e| e.2 == rail) => Ok(rail.to_string()),
        ([], _) => Err(format!("no net '{rail}' on the board")),
        ([n], _) | (_, [n]) => Ok(n.to_string()),
        _ => Err(crate::pi::ambiguous(rail, &c)),
    }
}

/// Which elements feed each rail, their shares, and the choice between alternative sources. `given`: the voltages
/// written for the rails; `picks` with the rails in the board's spelling.
pub(crate) fn resolve(
    elems: &[Elem],
    given: &HashMap<String, f64>,
    picks: &[SupplyPick],
    board: Option<&Board>,
    warnings: &mut Vec<String>,
) -> Feeds {
    let mut rails: Vec<(&str, Vec<usize>)> = Vec::new();
    for (i, (_, _, to)) in elems.iter().enumerate() {
        match rails.iter_mut().find(|r| r.0 == to) {
            Some(r) => r.1.push(i),
            None => rails.push((to, vec![i])),
        }
    }
    let pick_of = |rail: &str| picks.iter().rev().find(|p| p.rail == rail);
    for p in picks.iter().filter(|p| !rails.iter().any(|r| r.0 == p.rail)) {
        warnings.push(format!("supply {}={} ({}): no element feeds this rail", p.rail, p.source, p.by));
    }
    let mut off = vec![false; elems.len()];
    let only = |off: &mut Vec<bool>, all: &[usize], on: &[usize]| {
        for &i in all {
            off[i] = !on.contains(&i);
        }
    };
    // groups of elements that share, per rail with several feeds; the choice, or the highest voltage
    struct Alt<'a> {
        rail: &'a str,
        all: Vec<usize>,
        groups: Vec<Vec<usize>>,
        picked: Option<(&'a SupplyPick, Vec<usize>)>,
        now: usize,
    }
    let mut alts: Vec<Alt> = Vec::new();
    for (rail, all) in &rails {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for &i in all {
            match groups.iter_mut().find(|g| together(&elems[g[0]], &elems[i], given)) {
                Some(g) => g.push(i),
                None => groups.push(vec![i]),
            }
        }
        let mut picked = None;
        if let Some(p) = pick_of(rail) {
            // an id names its element, a part all its elements on this rail
            let find = |w: &str| -> Vec<usize> {
                let by = |f: &dyn Fn(&ElemSpec) -> bool| -> Vec<usize> {
                    all.iter().copied().filter(|&i| f(&elems[i].0)).collect()
                };
                let ids = by(&|e| elem_id(e) == w);
                if ids.is_empty() {
                    by(&|e| e.refdes == w)
                } else {
                    ids
                }
            };
            let words: Vec<&str> = p.source.split('+').map(str::trim).filter(|w| !w.is_empty()).collect();
            let mut set: Vec<usize> = words.iter().flat_map(|w| find(w)).collect();
            set.sort_unstable();
            set.dedup();
            let missing: Vec<&str> = words.iter().copied().filter(|w| find(w).is_empty()).collect();
            if missing.is_empty() && !set.is_empty() {
                picked = Some((p, set));
            } else {
                warnings.push(format!(
                    "supply {rail}={} ({}): {} does not feed this rail (or is not fitted) – it has {}; the choice is not used",
                    p.source,
                    p.by,
                    if missing.is_empty() { "nothing named".into() } else { missing.join(", ") },
                    groups.iter().map(|g| label(elems, g)).collect::<Vec<_>>().join(", ")
                ));
            }
        }
        if groups.len() > 1 || picked.is_some() {
            let on = picked.as_ref().map_or(&groups[0], |p| &p.1);
            only(&mut off, all, on);
            alts.push(Alt { rail, all: all.clone(), groups, picked, now: 0 });
        }
    }
    // the highest voltage depends on the rails before it: a few rounds
    let like = |s: &[usize]| s[1..].iter().all(|&i| together(&elems[s[0]], &elems[i], given));
    let mixed: Vec<&str> =
        alts.iter().filter(|a| a.picked.as_ref().is_some_and(|p| !like(&p.1))).map(|a| a.rail).collect();
    let mut v = nominal(elems, &off, given, &mixed);
    for _ in 0..alts.len() + 1 {
        let mut changed = false;
        for a in alts.iter_mut().filter(|a| a.picked.is_none()) {
            let vg: Vec<f64> = a.groups.iter().map(|g| feed_voltage(&elems[g[0]], given, &v).abs()).collect();
            let best = (0..vg.len()).fold(0, |b, i| if vg[i] > vg[b] && !same(vg[i], vg[b]) { i } else { b });
            if best != a.now {
                a.now = best;
                only(&mut off, &a.all, &a.groups[best]);
                changed = true;
            }
        }
        if !changed {
            break;
        }
        v = nominal(elems, &off, given, &mixed);
    }
    let mut f = Feeds { share: vec![1.0; elems.len()], note: vec![None; elems.len()], ..Default::default() };
    for (rail, all) in &rails {
        let on: Vec<usize> = all.iter().copied().filter(|&i| !off[i]).collect();
        let (s, mut note) = shares(elems, &on, given);
        if mixed.contains(rail) {
            note = Some(("by voltage and resistance".into(), true));
            f.mixed.push((rail.to_string(), on.clone()));
        }
        for (&i, s) in on.iter().zip(s) {
            f.share[i] = s;
            f.note[i] = note.clone();
        }
    }
    for i in (0..elems.len()).filter(|&i| off[i]) {
        f.share[i] = 0.0;
    }
    for a in alts.iter().filter(|a| a.all.len() > 1) {
        let on = a.picked.as_ref().map_or(&a.groups[a.now], |p| &p.1);
        // the sources, and the set in use when the choice made one of its own ("D1+D2")
        let own = (!a.groups.contains(on)).then_some(on);
        let alternatives: Vec<SupplyOption> = a
            .groups
            .iter()
            .chain(own)
            .map(|g| {
                let e = &elems[g[0]];
                SupplyOption {
                    id: label(elems, g),
                    kind: e.0.kind.clone(),
                    part: e.0.part.clone(),
                    from: e.1.clone(),
                    voltage: g.iter().map(|&i| feed_voltage(&elems[i], given, &v)).fold(0.0, |a: f64, x| {
                        if x.abs() > a.abs() {
                            x
                        } else {
                            a
                        }
                    }),
                }
            })
            .collect();
        let active = label(elems, on);
        if a.picked.is_none() {
            let list: Vec<String> = alternatives.iter().map(|o| option_text(o, board)).collect();
            let other = alternatives.iter().find(|o| o.id != active).map_or("", |o| o.id.as_str());
            warnings.push(format!(
                "{} has {} alternative sources: {} – {active} feeds it (the highest voltage), the others are off; choose with --supply {}, \"supply\" in <board>.kisi.json or in the viewer",
                a.rail,
                list.len(),
                list.join(", "),
                pick_text(&short(board, a.rail), other)
            ));
        }
        f.rails.push(RailSupply {
            rail: a.rail.to_string(),
            active,
            alternatives,
            chosen_by: a.picked.as_ref().map(|p| p.0.by.clone()),
        });
    }
    f.off = off;
    f.nominal = v;
    f
}

/// A rail as short as the board allows (`pi::short_net`).
fn short(board: Option<&Board>, n: &str) -> String {
    board.map_or_else(|| n.rsplit('/').next().unwrap_or(n).to_string(), |b| crate::pi::short_net(b, n))
}

/// "D1 (pass from VBUS, 5 V)".
pub fn option_text(o: &SupplyOption, board: Option<&Board>) -> String {
    let from = o.from.as_ref().map(|f| format!(" from {}", short(board, f))).unwrap_or_default();
    let v = if o.voltage != 0.0 { format!(", {} V", field_num(o.voltage)) } else { ", voltage unknown".into() };
    format!("{} ({}{from}{v})", o.id, o.kind)
}

/// A choice as the command line takes it: `VSYS=D1`, in quotes where the shell needs them.
pub fn pick_text(rail: &str, source: &str) -> String {
    let t = format!("{}={source}", if rail.contains('=') { format!("\"{rail}\"") } else { rail.to_string() });
    if t.chars()
        .any(|c| c.is_whitespace() || matches!(c, '"' | '$' | '(' | ')' | '{' | '}' | '&' | ';' | '*' | '<' | '>'))
    {
        format!("'{t}'")
    } else {
        t
    }
}

/// Choices (rail → element) of one origin.
pub fn picks(choices: &BTreeMap<String, String>, by: &str) -> Vec<SupplyPick> {
    choices.iter().map(|(r, s)| SupplyPick { rail: r.clone(), source: s.clone(), by: by.into() }).collect()
}

/// What is wrong with the `supply` of a configuration: a rail or an element that does not exist (errors) and a
/// choice without an effect (warnings). `board`: with the configuration's fields; every part counts, also the ones
/// that only another assembly variant fits.
pub fn check(choices: &BTreeMap<String, String>, board: &Board) -> (Vec<String>, Vec<String>) {
    let (mut errors, mut warnings) = (Vec::new(), Vec::new());
    let mut b = board.clone();
    b.footprints.iter_mut().for_each(|f| f.dnp = false);
    let elems = crate::tree::tree_from_fields(&b).map(|t| t.0.elements).unwrap_or_default();
    let elems: Vec<Elem> = elems.into_iter().map(|e| (e.clone(), e.from, e.to)).collect();
    for (rail, source) in choices {
        let what = format!("supply.{rail}");
        let net = match pick_rail(Some(&b), &elems, rail, source) {
            Ok(n) => n,
            Err(e) => {
                errors.push(format!("{what}: {e}"));
                continue;
            }
        };
        let feeds: Vec<&ElemSpec> = elems.iter().filter(|e| e.2 == net).map(|e| &e.0).collect();
        let ids: Vec<String> = feeds.iter().map(|e| elem_id(e)).collect();
        let list =
            if ids.is_empty() { "no PI_REG entry feeds it".into() } else { format!("it has {}", ids.join(", ")) };
        let words: Vec<&str> = source.split('+').map(str::trim).filter(|w| !w.is_empty()).collect();
        if words.is_empty() {
            errors.push(format!("{what}: names no element ({list})"));
        }
        for w in words.iter().filter(|w| !feeds.iter().any(|e| elem_id(e) == **w || e.refdes == **w)) {
            errors.push(format!("{what}: '{w}' does not feed this rail ({list})"));
        }
        if feeds.len() == 1 && !words.is_empty() {
            warnings.push(format!("{what}: the rail has one source only, the choice has no effect"));
        }
    }
    (errors, warnings)
}

/// A choice from the command line, `RAIL=ID` or `RAIL=ID+ID` (a rail name with an `=` in double quotes).
pub fn parse_pick(s: &str) -> Result<(String, String), String> {
    let bad = || format!("--supply {s}: needs RAIL=ID, e.g. VSYS=D1 (or VSYS=D1+D2)");
    let (rail, id) = crate::field_syntax::rsplit_once_unquoted(s, '=').ok_or_else(bad)?;
    let rail = crate::field_syntax::unquote(rail);
    if rail.is_empty() || id.is_empty() {
        return Err(bad());
    }
    Ok((rail, id.to_string()))
}

#[cfg(test)]
mod tests;
