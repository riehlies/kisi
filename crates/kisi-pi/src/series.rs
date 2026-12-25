//! Series parts in a supply path (resistor, inductor, ferrite bead, pass element) as every PDN model takes them:
//! R + jωL, a bead with its lossy part Lp ∥ Rp ∥ Cp, and what the DC current leaves of a bead.
//!
//! A bead's Lp and Rp fall with the DC current, Cp stays. In this order: the part's own points (PI_SERIES
//! `z100@0.5A=35`, |Z| at 100 MHz at that current), kisi's curve over I / I_rated (`irated=`; data/components.json,
//! `series.bead.dc_bias` – an estimate with a band), else no derating, which is said.

use crate::board::Footprint;
use crate::num::Cx;
use crate::pdn_ic::{bead_z100, parse_resistance, read_pi_series, si, SeriesData, SeriesField};
use crate::pi::RailSetup;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// No link in the PDN is below this (Ω).
pub(crate) const R_MIN: f64 = 1e-4;

/// A bead's Lp and Rp over its DC current (data/components.json): Lp/Lp0 = 1/(1 + (x/x0)^n) with x = I/I_rated,
/// Rp/Rp0 = (Lp/Lp0)^rp_exp.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct BiasCurve {
    x0: f64,
    n: f64,
    /// the band: (x/x0)^n multiplied and divided by this
    band: f64,
    rp_exp: f64,
}

impl BiasCurve {
    /// Lp/Lp0 at x = I/I_rated; `band` 1: typical, above 1 a part that loses more, below 1 less.
    fn lp(&self, x: f64, band: f64) -> f64 {
        if x <= 0.0 {
            return 1.0;
        }
        1.0 / (1.0 + band * (x / self.x0).powf(self.n))
    }
}

/// R + jωL in series with Lp ∥ Rp ∥ Cp (`rp` or `lp` 0: without it).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct SeriesZ {
    pub r: f64,
    pub l: f64,
    pub rp: f64,
    pub lp: f64,
    pub cp: f64,
}

impl SeriesZ {
    pub fn z(&self, f: f64) -> Cx {
        let w = 2.0 * PI * f;
        let z = Cx::new(self.r.max(R_MIN), w * self.l);
        if self.rp > 0.0 && self.lp > 0.0 {
            return z + Cx::new(1.0 / self.rp, w * self.cp - 1.0 / (w * self.lp)).inv();
        }
        z
    }
    /// With Lp at the share `k` of its value without current.
    fn at(&self, k: f64, rp_exp: f64) -> SeriesZ {
        SeriesZ { lp: self.lp * k, rp: self.rp * k.powf(rp_exp), ..*self }
    }
    /// The share of Lp at which |Z| at 100 MHz is `z` (at most 1: a current does not raise it).
    fn share_for(&self, z: f64, rp_exp: f64) -> f64 {
        let at = |k: f64| self.at(k, rp_exp).z(1e8).abs();
        // Lp in resonance with Cp at 100 MHz: |Z| falls with Lp from there on
        let w = 2.0 * PI * 1e8;
        let top = if self.cp > 0.0 { (1.0 / (w * w * self.cp * self.lp)).min(1.0) } else { 1.0 };
        if z >= at(top) {
            return top;
        }
        let (mut lo, mut hi) = (1e-6f64, top);
        for _ in 0..60 {
            let mid = (lo * hi).sqrt();
            if at(mid) < z {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hi
    }
}

/// What the DC current does to a bead, as the PDN takes it.
#[derive(Debug, Clone, Serialize)]
pub struct BeadBias {
    /// DC current through the bead (A); None: not known
    pub current: Option<f64>,
    pub irated: Option<f64>,
    /// current / irated
    pub share: Option<f64>,
    /// |Z| at 100 MHz without current (Ω), and the band of the derated one (kisi's curve only)
    pub z100_unbiased: f64,
    pub z100_band: Option<[f64; 2]>,
    pub lp_unbiased: f64,
    /// "PI_SERIES z100@", "curve", or "none": not derated
    pub source: &'static str,
    /// kisi's curve: an estimate
    pub estimate: bool,
    /// what the derating rests on, or why there is none
    pub note: String,
}

/// A series part as modelled.
#[derive(Debug, Clone)]
pub struct SeriesModel {
    /// at its DC current
    pub z: SeriesZ,
    /// without current, and at the band's ends [more, less] of kisi's curve; all as `z` for a part that is no bead
    pub unbiased: SeriesZ,
    pub band: [SeriesZ; 2],
    /// "PI_SERIES", "PI_REG pass", "value" or "estimate"
    pub source: &'static str,
    pub bias: Option<BeadBias>,
}

/// The DC current through part `fi_at` = [part at net a, part at net b] between two nets, from the rails' setups
/// (the power tree's, or the ones made from PI_LOAD / PI_SOURCE): what it draws from the one rail, else what it
/// delivers to the other. None: no setup knows it.
pub(crate) fn dc_current<'a>(
    setups: impl Iterator<Item = &'a RailSetup> + Clone,
    at: [&str; 2],
    on: &dyn Fn(&RailSetup) -> bool,
) -> Option<f64> {
    let rails = setups.filter(|s| !s.ground && on(s));
    let drawn: Vec<f64> = rails
        .clone()
        .flat_map(|s| s.loads.iter().filter(|l| at.contains(&l.refdes.as_str())).map(|l| l.current.abs()))
        .collect();
    if !drawn.is_empty() {
        return Some(drawn.iter().fold(0.0, |a: f64, &x| a.max(x)));
    }
    rails
        .flat_map(|s| {
            let total: f64 = s.loads.iter().map(|l| l.current).sum();
            let one = s.sources.len() == 1;
            s.sources
                .iter()
                .filter(|x| at.contains(&x.refdes.as_str()))
                .filter_map(move |x| x.share.or(one.then_some(1.0)).map(|k| (k * total).abs()))
        })
        .next()
}

/// The DC current through a part between two nets of the rails `setups` (`dc_current`).
pub fn part_current(board: &crate::board::Board, setups: &[RailSetup], fi: u32) -> Option<f64> {
    let nets: Vec<u32> = board.pads.iter().filter(|q| q.fp == fi && q.net != 0).map(|q| q.net).collect();
    let r = board.footprints[fi as usize].reference.as_str();
    let on = |s: &RailSetup| crate::pi::find_net(board, &s.net).is_some_and(|n| nets.contains(&n));
    dc_current(setups.iter(), [r, r], &on)
}

impl SeriesModel {
    /// The model of part `f` (package `pkg` with the body inductance `esl`), its pass stage's resistance `pass_r`
    /// and its DC current `i`; and the unreadable keys of its field.
    pub(crate) fn of(
        data: &SeriesData,
        f: &Footprint,
        kind: &str,
        pkg: &str,
        esl: f64,
        pass_r: Option<f64>,
        i: Option<f64>,
    ) -> (SeriesModel, Vec<String>) {
        let (fd, bad) = f.prop("PI_SERIES").map(read_pi_series).unwrap_or_default();
        let bad = bad.into_iter().map(|e| format!("{}: {e}", f.reference)).collect();
        let r_src = |other: &'static str| match (fd.r, pass_r) {
            (Some(_), _) => "PI_SERIES",
            (None, Some(_)) => "PI_REG pass",
            _ => other,
        };
        let plain = |r: f64, l: f64, source: &'static str| {
            let z = SeriesZ { r, l, ..Default::default() };
            SeriesModel { z, unbiased: z, band: [z; 2], source, bias: None }
        };
        let m = match kind {
            "resistor" => {
                let r = fd.r.or(pass_r).or_else(|| parse_resistance(&f.value)).unwrap_or(0.0);
                plain(r.max(data.zero_ohm), fd.l.unwrap_or(esl), r_src("value"))
            }
            // load switch, fuse, diode, MOSFET, jumper: the tree's resistance
            "pass" => plain(fd.r.or(pass_r).unwrap_or(0.0).max(data.zero_ohm), fd.l.unwrap_or(esl), r_src("estimate")),
            "inductor" => {
                let l = fd.l.or_else(|| si(&f.value)).unwrap_or(1e-6);
                let source = if fd.l.is_some() { "PI_SERIES" } else { r_src("value") };
                plain(fd.r.or(pass_r).unwrap_or_else(|| data.dcr(pkg)), l, source)
            }
            _ => Self::bead(data, f, &fd, esl, pass_r, i),
        };
        (m, bad)
    }

    fn bead(
        data: &SeriesData,
        f: &Footprint,
        fd: &SeriesField,
        esl: f64,
        pass_r: Option<f64>,
        i: Option<f64>,
    ) -> SeriesModel {
        let b = &data.bead;
        let z_val = bead_z100(&f.value);
        let z100 = fd.z100.or(z_val).unwrap_or(b.z100_ohm);
        let rp = fd.rp.unwrap_or(b.rp_factor * z100);
        let cp = fd.cp.unwrap_or(b.cp_pf * 1e-12);
        let lp = fd.lp.unwrap_or_else(|| crate::pdn_ic::bead_lp(z100, rp, cp));
        let z0 = SeriesZ { r: fd.r.or(pass_r).unwrap_or(b.rdc_ohm), l: esl, rp, lp, cp };
        let source = if fd.z100.is_some() || fd.lp.is_some() {
            "PI_SERIES"
        } else if z_val.is_some() {
            "value"
        } else {
            "estimate"
        };
        let abs100 = |z: &SeriesZ| z.z(1e8).abs();
        let c = &b.dc_bias;
        let share = i.zip(fd.irated).map(|(i, r)| i / r);
        let mut bias = BeadBias {
            current: i,
            irated: fd.irated,
            share,
            z100_unbiased: abs100(&z0),
            z100_band: None,
            lp_unbiased: lp,
            source: "none",
            estimate: false,
            note: String::new(),
        };
        let (mut z, mut band) = (z0, [z0; 2]);
        match (i, share) {
            (None, _) => {
                bias.note = "its DC current is not known (no power tree or load behind it): without DC bias".into()
            }
            (Some(i), _) if i <= 0.0 => bias.note = "no DC current".into(),
            (Some(i), _) if !fd.z100_at.is_empty() => {
                bias.source = "PI_SERIES z100@";
                // over the current, linear in ln|Z| from the value without current
                let mut pts = vec![(0.0, z100)];
                pts.extend(fd.z100_at.iter().copied().filter(|p| p.0 > 0.0));
                let last = pts[pts.len() - 1];
                let want = match pts.windows(2).find(|w| i <= w[1].0) {
                    Some(w) => {
                        let t = (i - w[0].0) / (w[1].0 - w[0].0).max(1e-12);
                        w[0].1 * (w[1].1 / w[0].1).powf(t)
                    }
                    None => last.1,
                };
                bias.note = if i > last.0 {
                    format!("above the last point ({} A): its value is held, the impedance is lower", round3(last.0))
                } else {
                    "from the part's own points".into()
                };
                z = z0.at(z0.share_for(want, c.rp_exp), c.rp_exp);
                band = [z; 2];
            }
            (Some(_), Some(x)) => {
                (bias.source, bias.estimate) = ("curve", true);
                let at = |k: f64| z0.at(c.lp(x, k), c.rp_exp);
                (z, band) = (at(1.0), [at(c.band), at(1.0 / c.band)]);
                bias.z100_band = Some([abs100(&band[0]), abs100(&band[1])]);
                bias.note = format!(
                    "{:.0} % of its rated current: Lp at {:.0} % by kisi's curve (estimate; two parts published)",
                    100.0 * x,
                    100.0 * c.lp(x, 1.0)
                );
            }
            (Some(_), None) => {
                bias.note =
                    "no irated= and no z100@<A>= in PI_SERIES: without DC bias, its impedance is too high".into()
            }
        }
        SeriesModel { z, unbiased: z0, band, source, bias: Some(bias) }
    }
}

/// The warning for the beads that carry current but have no data for the derating.
pub(crate) fn not_derated_text<'a>(beads: impl Iterator<Item = (&'a str, &'a BeadBias)>) -> Option<String> {
    let mut who: Vec<String> = beads
        .filter(|(_, b)| b.source == "none" && b.current.is_some_and(|i| i > 0.0))
        .map(|(r, b)| format!("{r} ({} A)", round3(b.current.unwrap_or(0.0))))
        .collect();
    who.dedup();
    (!who.is_empty()).then(|| {
        format!(
            "ferrite beads under DC current without rated current: {} – the PDN uses their impedance without DC bias, which is too high; give PI_SERIES irated= (kisi's curve, an estimate) or z100@<A>= from the datasheet",
            who.join(", ")
        )
    })
}

fn round3(x: f64) -> f64 {
    if x == 0.0 {
        return 0.0;
    }
    let k = 10f64.powi(2 - x.abs().log10().floor() as i32);
    (x * k).round() / k
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(value: &str, field: &str, i: Option<f64>) -> SeriesModel {
        let f = Footprint {
            lib: "Inductor_SMD:L_0402_1005Metric".into(),
            reference: "FB1".into(),
            value: value.into(),
            at: [0.0, 0.0],
            props: [("PI_SERIES".to_string(), field.to_string())].into_iter().collect(),
            dnp: false,
            exclude_from_bom: false,
            sheet: String::new(),
            variants: Vec::new(),
        };
        let (m, bad) = SeriesModel::of(&SeriesData::builtin(), &f, "bead", "0402", 0.0, None, i);
        assert!(bad.is_empty(), "{bad:?}");
        m
    }
    fn z100(m: &SeriesModel) -> f64 {
        m.z.z(1e8).abs()
    }

    /// The curve against the numbers published in text: Analog Dialogue 50-1 (TDK MPZ1608S101A 100 Ω, 3 A;
    /// Würth 742 792 510 70 Ω, 6 A), Würth ANP041 (742 792 245 51 at its rated current), Weir (above 30–40 %).
    #[test]
    fn bias_curve_against_published_numbers() {
        let c = SeriesData::builtin().bead.dc_bias;
        // used for the curve: inductance at 20 % (0.15 and 0.30) and "up to 90 %" less at 50 %
        assert!((c.lp(0.2, 1.0) - (0.15f64 * 0.30).sqrt()).abs() < 0.01, "{}", c.lp(0.2, 1.0));
        assert!((c.lp(0.5, 1.0) - 0.10).abs() < 0.005, "{}", c.lp(0.5, 1.0));
        // not used: |Z| at 100 MHz at 50 %: inside the band, the typical one between the two parts
        for (z0, ir, want) in [(100.0, 3.0, 10.0), (70.0, 6.0, 15.0)] {
            let m = part("x", &format!("z100={z0} rdc=0 irated={ir}"), Some(ir / 2.0));
            let [lo, hi] = m.bias.as_ref().unwrap().z100_band.unwrap();
            eprintln!("{z0} Ω at 50 %: {:.1} Ω ({lo:.1} … {hi:.1}), published {want}", z100(&m));
            assert!(lo < want && want < hi, "{lo} {hi}");
        }
        // low-frequency impedance "up to 90 %" lower at the rated current, its peak 40 % lower
        assert!(c.lp(1.0, 1.0 / c.band) > 0.10 && (0.1f64.powf(c.rp_exp) - 0.6).abs() < 0.01);
        // half the inductance or less above 30–40 %, also at the band's upper end
        assert!(c.lp(0.3, 1.0 / c.band) < 0.5);
        assert!(c.lp(0.0, 1.0) == 1.0 && c.lp(0.01, 1.0) > 0.8);
    }

    #[test]
    fn where_the_derating_comes_from() {
        // without a rated current, without a known one, without any: as it is, and said
        for (f, i) in [("z100=600", Some(0.1)), ("z100=600 irated=0.5A", None), ("z100=600 irated=0.5A", Some(0.0))] {
            let m = part("x", f, i);
            assert!(m.z == m.unbiased && m.bias.as_ref().unwrap().source == "none", "{f}");
            assert!((z100(&m) - 600.0).abs() < 1.0);
        }
        let b = part("x", "z100=600", Some(0.1)).bias.unwrap();
        assert!(not_derated_text([("FB1", &b)].into_iter()).unwrap().contains("FB1 (0.1 A)"));
        assert!(not_derated_text([("FB1", &part("x", "irated=1", Some(0.1)).bias.unwrap())].into_iter()).is_none());
        // the part's own points win over the curve; between them in ln|Z|, beyond the last held and said
        let f = "z100=600 irated=0.5A rdc=0 z100@0.2A=150 z100@0.4A=60";
        for (i, want) in [(0.2, 150.0), (0.4, 60.0), (0.3, (150.0f64 * 60.0).sqrt()), (0.1, 300.0), (0.5, 60.0)] {
            let m = part("x", f, Some(i));
            let b = m.bias.as_ref().unwrap();
            assert!((z100(&m) / want - 1.0).abs() < 1e-3, "{i}: {} vs {want}", z100(&m));
            assert!(b.source == "PI_SERIES z100@" && !b.estimate && b.note.contains("held") == (i > 0.4));
            // Cp stays, Rp falls less than Lp
            assert!(m.z.cp == m.unbiased.cp && m.z.rp / m.unbiased.rp > m.z.lp / m.unbiased.lp);
        }
        // more current, less impedance
        let zs: Vec<f64> = (0..11).map(|k| z100(&part("x", "z100=120 irated=2", Some(0.2 * k as f64)))).collect();
        assert!(zs.windows(2).all(|w| w[1] < w[0]), "{zs:?}");
    }
}
