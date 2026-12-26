//! Isolation of the filters in a rail domain, in dB: how much smaller a noise voltage is on the other side of the
//! series parts, in both directions between the regulator, or another IC, before them (port 1) and an IC behind
//! them (port 2), from the same AC grid and the same solution as the PDN per IC (`pdn_ic`).
//!
//! Every port is a place against ground at the same place, with everything connected as on the board, the
//! regulators with their output impedance included. A noise voltage that stands at port 1 arrives at port 2 by
//! |Z11/Z21| smaller, one at port 2 arrives at port 1 by |Z22/Z12| smaller, whatever source makes it. Z21 = Z12
//! alone (noise voltage per ampere into the other side) also falls with the impedance of the rails themselves, so
//! it says less about the filter. Ground is the ideal reference and nothing couples past the series parts: where
//! Z21 is below a guide floor (`Floor`, an estimate) the isolation is taken with the floor, its upper bound.

use crate::num::Cx;
use crate::series::SeriesModel;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::f64::consts::PI;

/// What the transfer impedance of a real board does not fall below (data/components.json, `transfer_floor`).
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Floor {
    r_ohm: f64,
    l_h: f64,
    f_max_hz: f64,
}

impl Floor {
    pub fn z(&self, f: f64) -> f64 {
        self.r_ohm.hypot(2.0 * PI * f * self.l_h)
    }
}

/// Impedance matrix of the ports (and of the derated beads, across their two pads) at one frequency: as modelled,
/// with the beads without DC bias, and with them at the two ends of the derating's band.
pub(crate) struct Mats {
    pub m: usize,
    pub used: Vec<Cx>,
    /// None without derated beads
    pub other: Option<[Vec<Cx>; 3]>,
}

impl Mats {
    /// `beads[k]` is probe `first + k`: a change Δy of its admittance changes Z by −Z·d·Δy/(1 + Δy·dᵀZd)·dᵀZ.
    pub fn new(m: usize, used: Vec<Cx>, first: usize, beads: &[&SeriesModel], f: f64) -> Mats {
        let with = |pick: &dyn Fn(&SeriesModel) -> Cx| {
            let mut z = used.clone();
            for (k, b) in beads.iter().enumerate() {
                let p = first + k;
                let dy = pick(b).inv() - b.z.z(f).inv();
                let q = dy * (Cx::new(1.0, 0.0) + dy * z[p * m + p]).inv();
                let (col, row): (Vec<Cx>, Vec<Cx>) = (0..m).map(|i| (z[i * m + p], z[p * m + i])).unzip();
                for i in 0..m {
                    for j in 0..m {
                        z[i * m + j] = z[i * m + j] - col[i] * q * row[j];
                    }
                }
            }
            z
        };
        let other = (!beads.is_empty())
            .then(|| [with(&|b| b.unbiased.z(f)), with(&|b| b.band[0].z(f)), with(&|b| b.band[1].z(f))]);
        Mats { m, used, other }
    }
    pub fn z(&self, i: usize, j: usize) -> Cx {
        self.used[i * self.m + j]
    }
    pub fn unbiased(&self, i: usize, j: usize) -> Cx {
        self.other.as_ref().map_or(self.z(i, j), |o| o[0][i * self.m + j])
    }
    /// smallest and largest value of `of(z)` over the band, the typical one included; `z(i, j)`: |Z|
    fn band(&self, of: &dyn Fn(&dyn Fn(usize, usize) -> f64) -> f64) -> [f64; 2] {
        let on = |m: &[Cx]| of(&|i, j| m[i * self.m + j].abs());
        let mut v = [on(&self.used); 2];
        for o in self.other.iter().flat_map(|o| &o[1..]) {
            let x = on(o);
            v = [v[0].min(x), v[1].max(x)];
        }
        v
    }
}

/// A place of the domain: an IC's supply pins or a regulator's output.
pub(crate) struct Place {
    pub label: String,
    pub refdes: String,
    pub net: String,
    /// index of its net in the domain
    pub ni: usize,
    /// index of its probe in `Mats`
    pub probe: usize,
    pub current: f64,
    /// a regulator's switching frequency (Hz)
    pub fsw: Option<f64>,
}

/// Values at one frequency. Impedances in Ω, isolations in dB (negative: the filter amplifies).
#[derive(Debug, Clone, Serialize)]
pub struct IsolationRow {
    pub hz: f64,
    /// "" or what the frequency is ("U20 fsw", "2 × fsw")
    pub label: String,
    pub z11: f64,
    pub z22: f64,
    pub z21: f64,
    /// from port 1 to the IC, |Z11/Z21|, and back from the IC to port 1, |Z22/Z12|
    pub iso_db: f64,
    pub iso_back_db: f64,
    /// |Z21| is below the floor: the floor is given, and the isolations are upper bounds
    pub below_floor: bool,
    /// with the beads without DC bias, and over the derating's band [lowest, highest]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub biased: Option<RowBias>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RowBias {
    pub z22_unbiased: f64,
    pub z21_unbiased: f64,
    pub unbiased_below_floor: bool,
    pub iso_unbiased_db: f64,
    pub iso_back_unbiased_db: f64,
    pub z22_band: [f64; 2],
    pub z21_band: [f64; 2],
    pub iso_band_db: [f64; 2],
    pub iso_back_band_db: [f64; 2],
}

/// The series parts between port 1 (`from`) and the IC `to` as a filter.
#[derive(Debug, Clone, Serialize)]
pub struct Isolation {
    pub from: String,
    pub from_ref: String,
    pub from_net: String,
    /// "regulator" or "ic"
    pub kind: &'static str,
    /// label of the IC (`PortResult::label`)
    pub to: String,
    pub to_net: String,
    /// series parts on the way
    pub parts: Vec<String>,
    /// |Z11| and |Z21| (at least `IcPdnResult::transfer_floor`) over `IcPdnResult::freq`; Z22 is the IC's own Z(f)
    pub z11: Vec<f32>,
    pub z21: Vec<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub z21_unbiased: Option<Vec<f32>>,
    /// isolation in dB over `freq`: [to the IC, back from it], and with the beads without DC bias
    pub iso_db: [Vec<f32>; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iso_unbiased_db: Option<[Vec<f32>; 2]>,
    /// nothing here is believable above this (Hz)
    pub f_max: f64,
    pub rows: Vec<IsolationRow>,
    /// isolation to the IC below 0 dB: where it is lowest, and by how much a ripple grows there (Hz, dB)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gain: Option<(f64, f64)>,
    pub notes: Vec<String>,
    /// largest |Z12 − Z21| / |Z21| of the sweep
    #[serde(skip)]
    pub reciprocity: f64,
}

/// V(IC)/V(port 1) from here on is a gain (0.5 dB: rounding and the grid aside).
const GAIN: f64 = 1.06;

fn db(x: f64) -> f64 {
    20.0 * x.max(1e-12).log10()
}

/// The shortest chain of series parts (index into `links`) from net `a` to net `b`.
fn path(links: &[(usize, usize)], nets: usize, a: usize, b: usize) -> Option<Vec<usize>> {
    let mut prev: Vec<Option<(usize, usize)>> = vec![None; nets];
    let mut q = VecDeque::from([a]);
    while let Some(u) = q.pop_front() {
        if u == b {
            let mut out = Vec::new();
            let mut n = b;
            while n != a {
                let (k, p) = prev[n]?;
                out.push(k);
                n = p;
            }
            out.reverse();
            return Some(out);
        }
        for (k, &(x, y)) in links.iter().enumerate() {
            let v = if x == u {
                y
            } else if y == u {
                x
            } else {
                continue;
            };
            if v != a && prev[v].is_none() {
                prev[v] = Some((k, u));
                q.push_back(v);
            }
        }
    }
    None
}

/// Everything `isolations` needs of the solved domain.
pub(crate) struct Domain<'a> {
    pub ics: &'a [Place],
    pub regulators: &'a [Place],
    /// (net, net) and name per series part
    pub links: &'a [(usize, usize)],
    pub names: &'a [String],
    pub nets: usize,
    pub freq: &'a [f64],
    pub mats: &'a [std::rc::Rc<Mats>],
    pub floor: &'a Floor,
    /// a part listed first as port 1
    pub from: Option<&'a str>,
}

/// The filters in front of every IC: from its nearest regulator, and from the ICs on other nets.
pub(crate) fn isolations(
    d: &Domain,
    eval: &mut dyn FnMut(f64) -> Result<std::rc::Rc<Mats>, String>,
) -> Result<Vec<Isolation>, String> {
    let mut out = Vec::new();
    let mut tops: Vec<(usize, f64)> = Vec::new(); // maxima of V(IC)/V(port 1): (sweep point, refined Hz)
    for ic in d.ics {
        let way = |p: &Place| path(d.links, d.nets, p.ni, ic.ni).filter(|w| !w.is_empty());
        let reg = d.regulators.iter().filter_map(|r| Some((r, path(d.links, d.nets, r.ni, ic.ni)?)));
        // (a regulator on the IC's own net: no filter in between)
        let reg = reg.min_by_key(|x| x.1.len()).filter(|x| !x.1.is_empty());
        let mut agg: Vec<(&Place, Vec<usize>)> =
            d.ics.iter().filter(|p| p.probe != ic.probe).filter_map(|p| Some((p, way(p)?))).collect();
        agg.sort_by(|a, b| {
            let first = |p: &Place| d.from == Some(p.refdes.as_str());
            first(b.0).cmp(&first(a.0)).then(b.0.current.total_cmp(&a.0.current))
        });
        for (from, way, kind) in
            reg.into_iter().map(|(r, w)| (r, w, "regulator")).chain(agg.into_iter().map(|(p, w)| (p, w, "ic")))
        {
            out.push(one(d, from, ic, &way, kind, &mut tops, eval)?);
        }
    }
    Ok(out)
}

fn one(
    d: &Domain,
    from: &Place,
    ic: &Place,
    way: &[usize],
    kind: &'static str,
    tops: &mut Vec<(usize, f64)>,
    eval: &mut dyn FnMut(f64) -> Result<std::rc::Rc<Mats>, String>,
) -> Result<Isolation, String> {
    let (p, q) = (from.probe, ic.probe);
    let f_max = d.floor.f_max_hz;
    let lim = |z: f64, f: f64| z.max(d.floor.z(f));
    let zip = || d.freq.iter().zip(d.mats);
    let biased = d.mats.iter().any(|m| m.other.is_some());
    let ratio = |m: &Mats| m.z(q, p).abs() / m.z(p, p).abs();
    // the isolation away from port `a`
    let iso = |own: f64, z21: f64, f: f64| db(own / lim(z21, f));
    // the lowest isolation to the IC, refined between the sweep's points when it may be a gain
    let n = d.freq.partition_point(|&f| f <= f_max);
    let mut gain = None;
    if let Some(k) = (1..n.saturating_sub(1)).max_by(|&a, &b| ratio(&d.mats[a]).total_cmp(&ratio(&d.mats[b]))) {
        if ratio(&d.mats[k]) > 0.7 && d.freq[k] > 0.0 {
            let f = match tops.iter().find(|t| t.0 == k) {
                Some(t) => t.1,
                None => {
                    let (mut a, mut b) = (d.freq[k - 1].ln(), d.freq[k + 1].ln());
                    for _ in 0..7 {
                        let (x, y) = (a + (b - a) / 3.0, b - (b - a) / 3.0);
                        if ratio(&*eval(x.exp())?) < ratio(&*eval(y.exp())?) {
                            a = x;
                        } else {
                            b = y;
                        }
                    }
                    let f = (0.5 * (a + b)).exp();
                    tops.push((k, f));
                    f
                }
            };
            let top = ratio(&*eval(f)?).max(ratio(&d.mats[k]));
            gain = (top > GAIN).then(|| (f, db(top)));
        }
    }
    // the decades, and the switching frequency with its first harmonics
    let fsw = Some(from).filter(|r| r.fsw.is_some()).or_else(|| {
        let near = d.regulators.iter().filter_map(|r| Some((r, path(d.links, d.nets, r.ni, from.ni)?.len())));
        near.filter(|x| x.0.fsw.is_some()).min_by_key(|x| x.1).map(|x| x.0)
    });
    let mut at: Vec<(f64, String)> = [1e4, 1e5, 1e6, 1e7, 1e8].map(|f| (f, String::new())).into();
    if let Some((r, f)) = fsw.and_then(|r| Some((r, r.fsw?))) {
        at.push((f, format!("{} fsw", r.refdes)));
        at.extend([2.0, 3.0].map(|k| (k * f, format!("{k} × fsw"))));
    }
    at.retain(|x| x.0 <= f_max * 1.001 && x.0 >= d.freq[0]);
    at.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut rows = Vec::new();
    for (f, label) in at {
        let m = eval(f)?;
        let (z11, z21) = (m.z(p, p).abs(), m.z(q, p).abs());
        rows.push(IsolationRow {
            hz: f,
            label,
            z11,
            z22: m.z(q, q).abs(),
            z21: lim(z21, f),
            iso_db: iso(z11, z21, f),
            iso_back_db: iso(m.z(q, q).abs(), z21, f),
            below_floor: z21 < d.floor.z(f),
            biased: m.other.is_some().then(|| RowBias {
                z22_unbiased: m.unbiased(q, q).abs(),
                unbiased_below_floor: m.unbiased(q, p).abs() < d.floor.z(f),
                z21_unbiased: lim(m.unbiased(q, p).abs(), f),
                iso_unbiased_db: iso(m.unbiased(p, p).abs(), m.unbiased(q, p).abs(), f),
                iso_back_unbiased_db: iso(m.unbiased(q, q).abs(), m.unbiased(q, p).abs(), f),
                z22_band: m.band(&|z| z(q, q)),
                z21_band: m.band(&|z| lim(z(q, p), f)),
                iso_band_db: m.band(&|z| iso(z(p, p), z(q, p), f)),
                iso_back_band_db: m.band(&|z| iso(z(q, q), z(q, p), f)),
            }),
        });
    }
    let mut notes = Vec::new();
    if let Some((f, g)) = gain {
        notes.push(format!(
            "isolation below 0 dB: a ripple at {} near {} reaches {} {g:.1} dB larger (resonance of the filter with its capacitors; a damping resistor in series with a bulk capacitor lowers it)",
            from.label, hz(f), ic.label
        ));
    }
    if let Some(r) = rows.iter().find(|r| r.label.ends_with(" fsw") && !r.label.contains('×') && r.iso_db < 0.0) {
        notes.push(format!(
            "{} ({}) lies in that resonance: its ripple is amplified by {:.1} dB, not filtered",
            r.label,
            hz(r.hz),
            -r.iso_db
        ));
    }
    let recip = |m: &std::rc::Rc<Mats>| (m.z(p, q) - m.z(q, p)).abs() / m.z(q, p).abs().max(1e-30);
    Ok(Isolation {
        from: from.label.clone(),
        from_ref: from.refdes.clone(),
        from_net: from.net.clone(),
        kind,
        to: ic.label.clone(),
        to_net: ic.net.clone(),
        parts: way.iter().map(|&k| d.names[k].clone()).collect(),
        z11: d.mats.iter().map(|m| m.z(p, p).abs() as f32).collect(),
        z21: zip().map(|(&f, m)| lim(m.z(q, p).abs(), f) as f32).collect(),
        z21_unbiased: biased.then(|| zip().map(|(&f, m)| lim(m.unbiased(q, p).abs(), f) as f32).collect()),
        iso_db: [p, q].map(|a| zip().map(|(&f, m)| iso(m.z(a, a).abs(), m.z(q, p).abs(), f) as f32).collect()),
        iso_unbiased_db: biased.then(|| {
            [p, q].map(|a| zip().map(|(&f, m)| iso(m.unbiased(a, a).abs(), m.unbiased(q, p).abs(), f) as f32).collect())
        }),
        f_max,
        rows,
        gain,
        notes,
        reciprocity: d.mats.iter().map(recip).fold(0.0, f64::max),
    })
}

/// "2.4 MHz", "180 kHz"
pub(crate) fn hz(f: f64) -> String {
    let (v, u) = if f >= 1e6 { (f / 1e6, "MHz") } else { (f / 1e3, "kHz") };
    let s = if v >= 100.0 {
        format!("{v:.0}")
    } else if v >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    };
    format!("{} {u}", if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    /// Every IC on the other side of the filter is a port 1, however many there are (once only the twelve with the
    /// largest currents were, without a word).
    #[test]
    fn every_other_ic_is_a_source() {
        let n_ics = 20;
        let place = |k: usize, ni: usize| Place {
            label: format!("U{k}"),
            refdes: format!("U{k}"),
            net: format!("N{ni}"),
            ni,
            probe: k,
            current: k as f64 * 0.01,
            fsw: None,
        };
        // U0 behind the filter on net 1, the others before it on net 0
        let ics: Vec<Place> = (0..n_ics).map(|k| place(k, usize::from(k == 0))).collect();
        let m = n_ics;
        let mut z = vec![Cx::new(0.0, 0.0); m * m];
        for i in 0..m {
            for j in 0..m {
                z[i * m + j] = Cx::new(if i == j { 1.0 } else { 0.1 }, 0.0);
            }
        }
        let freq = [1e3, 1e4, 1e5];
        let mats: Vec<Rc<Mats>> = freq.iter().map(|_| Rc::new(Mats { m, used: z.clone(), other: None })).collect();
        let floor = Floor { r_ohm: 1e-6, l_h: 1e-12, f_max_hz: 1e8 };
        let d = Domain {
            ics: &ics,
            regulators: &[],
            links: &[(0, 1)],
            names: &["FB1".to_string()],
            nets: 2,
            freq: &freq,
            mats: &mats,
            floor: &floor,
            from: None,
        };
        let same = mats[0].clone();
        let out = isolations(&d, &mut |_| Ok(same.clone())).unwrap();
        let to_u0: Vec<&Isolation> = out.iter().filter(|x| x.to == "U0").collect();
        assert_eq!(to_u0.len(), n_ics - 1);
        // the largest current first
        assert_eq!(to_u0[0].from, format!("U{}", n_ics - 1));
        // and each IC before the filter has U0 as its source
        assert!((1..n_ics).all(|k| out.iter().filter(|x| x.to == format!("U{k}")).count() == 1));
    }
}
