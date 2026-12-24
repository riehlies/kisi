//! Interface profiles (data/interfaces.json) and the judgement of a channel
//! against a profile's limits. Shared by the viewer (through WASM) and the CLI
//! so every front end shows the same verdict.

use crate::eye::EndModel;
use serde::{Deserialize, Serialize};

/// The profile file shipped with kisi (can be replaced at run time).
pub const BUILTIN_JSON: &str = include_str!("../../../data/interfaces.json");

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub eye_h_red: Option<f64>,
    pub eye_h_yellow: Option<f64>,
    pub eye_w_min_ui: Option<f64>,
    pub skew_ps: Option<f64>,
    pub rl_min_db: Option<f64>,
    pub stub_factor: Option<f64>,
    pub il_board_db: Option<f64>,
}

impl Limits {
    /// `self` with every unset value taken from `base`
    pub fn or(&self, base: &Limits) -> Limits {
        Limits {
            eye_h_red: self.eye_h_red.or(base.eye_h_red),
            eye_h_yellow: self.eye_h_yellow.or(base.eye_h_yellow),
            eye_w_min_ui: self.eye_w_min_ui.or(base.eye_w_min_ui),
            skew_ps: self.skew_ps.or(base.skew_ps),
            rl_min_db: self.rl_min_db.or(base.rl_min_db),
            stub_factor: self.stub_factor.or(base.stub_factor),
            il_board_db: self.il_board_db.or(base.il_board_db),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub kind: String,
    pub text: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TxSpec {
    /// peak-to-peak swing at the receiver's termination (open circuit for a high-impedance receiver):
    /// a pair's differential peak-to-peak voltage, a single-ended line's high minus low
    pub swing_mv: f64,
    pub r: f64,
    pub c_pf: f64,
    pub l_nh: f64,
    pub rise_ps: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub family: String,
    pub rate_gbps: f64,
    /// "diff" or "se"
    pub signal: String,
    pub z: f64,
    pub z_tol_pct: f64,
    pub tx: TxSpec,
    pub rx: EndModel,
    pub limits: Limits,
    #[serde(rename = "match")]
    pub match_: Vec<String>,
    /// the `match` rules apply only when one of these also matches the full net name (with its
    /// sheet path) or the class name, e.g. "DDR3" for the DDR3 profiles; empty: always
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<String>,
    pub sources: Vec<Source>,
    pub il_total: Option<serde_json::Value>,
    /// the standard's eye mask; none: `EyeMask::of` makes one of the limits
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eye_mask: Option<EyeMask>,
}

/// An eye mask: a convex area in the middle of the eye that no waveform may enter. Shown on
/// request, not part of the verdict.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EyeMask {
    /// corners in order: (UI from the middle of the opening, fraction of the swing from the threshold)
    pub points: Vec<[f64; 2]>,
    pub name: String,
    pub source: Source,
}

impl EyeMask {
    /// The profile's mask, else a box of its limits (a kisi guide value): the height that is red
    /// below it, and the smallest width.
    pub fn of(p: &Profile, l: &Limits) -> EyeMask {
        p.eye_mask.clone().filter(|m| m.points.len() > 2).unwrap_or_else(|| {
            let (w, h) = (l.eye_w_min_ui.unwrap_or(0.5) / 2.0, l.eye_h_red.unwrap_or(0.4) / 2.0);
            EyeMask {
                points: vec![[-w, h], [w, h], [w, -h], [-w, -h]],
                name: "box of kisi's limits".into(),
                source: Source {
                    kind: "kisi".into(),
                    text: "Smallest eye width × the eye height that is red below it; a guide value, not a mask of the standard.".into(),
                    url: None,
                },
            }
        })
    }
    /// Lower and upper edge at `t` (UI from the middle), None beside the mask.
    fn at(&self, t: f64) -> Option<(f64, f64)> {
        let n = self.points.len();
        let mut r: Option<(f64, f64)> = None;
        for i in 0..n {
            let ([t0, v0], [t1, v1]) = (self.points[i], self.points[(i + 1) % n]);
            // a corner reached by rounding belongs to the mask
            if t < t0.min(t1) - 1e-9 || t > t0.max(t1) + 1e-9 {
                continue;
            }
            let ends = if t0 == t1 { [v0, v1] } else { [v0 + (v1 - v0) * (t - t0) / (t1 - t0); 2] };
            for v in ends {
                r = Some(r.map_or((v, v), |(a, b)| (a.min(v), b.max(v))));
            }
        }
        r
    }
    /// Smallest vertical distance of the waveforms from the mask (fraction of the swing; negative:
    /// inside it). `inner`: lowest one and highest zero over one UI (`eye::Eye::inner`).
    pub fn margin(&self, inner: &[[f64; 2]], threshold: f64) -> Option<f64> {
        let n = inner.len().checked_sub(1).filter(|&n| n > 0)?;
        let t_of = |c: f64| c / n as f64 - 0.5;
        // the samples, and the mask's corners between them
        let mut cs: Vec<f64> = (0..=n).map(|c| c as f64).collect();
        cs.extend(self.points.iter().map(|p| (p[0] + 0.5) * n as f64).filter(|c| (0.0..=n as f64).contains(c)));
        cs.iter()
            .filter_map(|&c| {
                let (lo, hi) = self.at(t_of(c))?;
                let i = (c as usize).min(n - 1);
                let v = |k: usize| inner[i][k] + (inner[i + 1][k] - inner[i][k]) * (c - i as f64) - threshold;
                Some((v(0) - hi).min(lo - v(1)))
            })
            .min_by(f64::total_cmp)
    }
}

impl Profile {
    pub fn tx_model(&self) -> EndModel {
        EndModel { r: self.tx.r, c_pf: self.tx.c_pf, l_nh: self.tx.l_nh }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Defaults {
    pub limits: Limits,
    pub sources: Vec<Source>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Profiles {
    pub version: u32,
    pub defaults: Defaults,
    pub profiles: Vec<Profile>,
    /// the profiles' name rules compiled once (index of the profile, rule), in their order, and
    /// their context rules per profile
    #[serde(skip)]
    rules: std::sync::OnceLock<(Vec<(usize, regex_lite::Regex)>, Vec<Vec<regex_lite::Regex>>)>,
}

impl Profiles {
    pub fn builtin() -> Profiles {
        serde_json::from_str(BUILTIN_JSON).expect("data/interfaces.json")
    }
    pub fn get(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }
    /// Effective limits of a profile (profile values over the defaults).
    pub fn limits(&self, p: &Profile) -> Limits {
        p.limits.or(&self.defaults.limits)
    }
    /// Automatic assignment: first profile whose rule matches the net name
    /// (without sheet path), then the class name; else generic by target. A profile with
    /// `context` rules takes part only when one of them matches the full net name or the class name.
    pub fn auto(&self, net_name: &str, class_name: &str, diff: bool) -> &str {
        let short = net_name.rsplit('/').next().unwrap_or(net_name);
        // rules that do not compile match nothing
        let re = |m: &String| regex_lite::RegexBuilder::new(m).case_insensitive(true).build().ok();
        let (rules, context) = self.rules.get_or_init(|| {
            (
                self.profiles
                    .iter()
                    .enumerate()
                    .flat_map(|(i, p)| p.match_.iter().filter_map(move |m| Some((i, re(m)?))))
                    .collect(),
                self.profiles.iter().map(|p| p.context.iter().filter_map(re).collect()).collect(),
            )
        });
        let in_context = |i: usize| {
            self.profiles[i].context.is_empty()
                || context[i].iter().any(|c| c.is_match(net_name) || c.is_match(class_name))
        };
        for s in [short, class_name] {
            if let Some((i, _)) = rules.iter().find(|(i, re)| re.is_match(s) && in_context(*i)) {
                return &self.profiles[*i].id;
            }
        }
        if diff {
            "diff100"
        } else {
            "se50"
        }
    }
}

/// Measured values of one channel (any field may be missing).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Metrics {
    pub z_mean: Option<f64>,
    pub z_min: Option<f64>,
    pub z_max: Option<f64>,
    pub il_nyq_db: Option<f64>,
    pub rl_db: Option<f64>,
    pub eye_h: Option<f64>,
    pub eye_w_ui: Option<f64>,
    pub skew_ps: Option<f64>,
    pub skew_uncertain: bool,
    pub stub_ghz: Option<f64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Red,
    Yellow,
    Green,
}

/// One criterion: value with its limits (lo ≤ value ≤ hi; `red_below` for the eye).
#[derive(Debug, Clone, Serialize)]
pub struct Criterion {
    pub key: &'static str,
    pub status: Status,
    pub value: Option<f64>,
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    pub red_below: Option<f64>,
    pub note: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Verdict {
    pub status: Status,
    pub criteria: Vec<Criterion>,
}

pub fn judge(m: &Metrics, p: &Profile, l: &Limits) -> Verdict {
    let nyq = p.rate_gbps / 2.0;
    let ui = 1000.0 / p.rate_gbps.max(1e-6);
    let mut c = Vec::new();
    let mut add =
        |key, status, value, lo, hi, red_below, note| c.push(Criterion { key, status, value, lo, hi, red_below, note });
    if m.error.is_some() {
        add("error", Status::Red, None, None, None, None, None);
    }
    if let Some(z) = m.z_mean {
        let (lo, hi) = (p.z * (1.0 - p.z_tol_pct / 100.0), p.z * (1.0 + p.z_tol_pct / 100.0));
        add(
            "z",
            if z < lo || z > hi { Status::Yellow } else { Status::Green },
            Some(z),
            Some(lo),
            Some(hi),
            None,
            Some("mean along the line from the impedance analysis"),
        );
    }
    if let Some(h) = m.eye_h {
        let (red, yel) = (l.eye_h_red.unwrap_or(0.4), l.eye_h_yellow.unwrap_or(0.65));
        let st = if h < red {
            Status::Red
        } else if h < yel {
            Status::Yellow
        } else {
            Status::Green
        };
        add("eye_h", st, Some(h), Some(yel), None, Some(red), None);
    }
    if let Some(w) = m.eye_w_ui {
        let lo = l.eye_w_min_ui.unwrap_or(0.5);
        add("eye_w", if w < lo { Status::Yellow } else { Status::Green }, Some(w), Some(lo), None, None, None);
    }
    if let Some(il) = m.il_nyq_db {
        add(
            "il",
            if l.il_board_db.is_some_and(|b| il < b) { Status::Yellow } else { Status::Green },
            Some(il),
            l.il_board_db,
            None,
            None,
            None,
        );
    }
    if let Some(rl) = m.rl_db {
        let lo = l.rl_min_db.unwrap_or(10.0);
        add("rl", if rl < lo { Status::Yellow } else { Status::Green }, Some(rl), Some(lo), None, None, None);
    }
    if let Some(s) = m.skew_ps {
        let hi = l.skew_ps.unwrap_or(0.05 * ui);
        let bad = !m.skew_uncertain && s.abs() > hi;
        add(
            "skew",
            if bad { Status::Yellow } else { Status::Green },
            Some(s.abs()),
            None,
            Some(hi),
            None,
            if m.skew_uncertain { Some("path branches or is split by components") } else { None },
        );
    }
    if let Some(f) = m.stub_ghz {
        let lo = l.stub_factor.unwrap_or(2.0) * nyq;
        add("stub", if f < lo { Status::Yellow } else { Status::Green }, Some(f), Some(lo), None, None, None);
    }
    let status = c.iter().map(|x| x.status).min().unwrap_or(Status::Green);
    Verdict { status, criteria: c }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A triangular eye (levels ±(0.5 − |t|)) against a box and a hexagon: the corners decide.
    #[test]
    fn eye_mask_margin() {
        let inner: Vec<[f64; 2]> = (0..=32)
            .map(|c| {
                let h = 0.5 - (c as f64 / 32.0 - 0.5).abs();
                [0.5 + h, 0.5 - h]
            })
            .collect();
        let p = Profiles::builtin();
        // the box of the limits: 0.5 UI wide, ±0.2; the eye has ±0.25 at its corners
        let se = p.get("se50").unwrap();
        let m = EyeMask::of(se, &p.limits(se));
        assert_eq!(m.source.kind, "kisi");
        assert!((m.margin(&inner, 0.5).unwrap() - 0.05).abs() < 1e-12);
        // USB 2.0: ±0.375 at ±0.125 UI, the eye has exactly that there; 0 V at ±0.425 UI
        let usb = p.get("usb2").unwrap();
        let m = EyeMask::of(usb, &p.limits(usb));
        assert!(m.source.kind != "kisi" && m.points.len() == 6);
        assert!(m.margin(&inner, 0.5).unwrap().abs() < 1e-12);
        // a corner between two samples is seen; a closed eye is inside
        let spike = EyeMask { points: vec![[-0.01, 0.0], [0.01, 0.0], [0.01, 0.6]], ..Default::default() };
        assert!((spike.margin(&inner, 0.5).unwrap() - (0.49 - 0.6)).abs() < 1e-12);
        assert!(m.margin(&[[0.4, 0.6]; 33], 0.5).unwrap() < 0.0);
        assert!(m.margin(&[], 0.5).is_none());
        // the masks shipped: convex round order, inside one UI, with a source
        for q in p.profiles.iter().filter_map(|q| q.eye_mask.as_ref()) {
            assert!(!q.source.text.is_empty() && !q.name.is_empty());
            let k = q.points.len();
            let turn = |i: usize| {
                let (a, b, c) = (q.points[i], q.points[(i + 1) % k], q.points[(i + 2) % k]);
                (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
            };
            assert!((0..k).all(|i| turn(i) < 0.0) && q.points.iter().all(|x| x[0].abs() <= 0.5));
        }
    }

    #[test]
    fn builtin_profiles_load_and_match() {
        let ps = Profiles::builtin();
        assert!(ps.profiles.len() > 15);
        assert_eq!(ps.auto("/TS-PCIe Components/PCIe_PET0_P", "PCIe", true), "pcie4");
        assert_eq!(ps.auto("PCIe_REFCLK_P", "PCIe", true), "pcie_refclk");
        assert_eq!(ps.auto("/FPGA/USRIO_3_P", "LVDS_USRIO", true), "lvds");
        assert_eq!(ps.auto("FOO", "Default", false), "se50");
        // the viewer's profile selection shows the names: longer ones scroll a phone screen sideways
        for p in &ps.profiles {
            assert!(p.name.chars().count() <= 36, "profile name too long for the viewer on a phone: {}", p.name);
        }
        // DDR (butterstick in the kicad-happy corpus: DDR3L address nets were "ddr4_dq"): the
        // generation from the sheet path or class name, address/command apart from data
        assert_eq!(ps.auto("/FPGA-DDR3L/A0", "", false), "ddr3_ca");
        assert_eq!(ps.auto("/FPGA-DDR3L/BA2", "", false), "ddr3_ca");
        assert_eq!(ps.auto("/FPGA-DDR3L/DQ7", "", false), "ddr3_dq");
        assert_eq!(ps.auto("/FPGA-DDR3L/LDQS_P", "", true), "ddr3_clk");
        assert_eq!(ps.auto("/FPGA-DDR3L/CK_P", "", true), "ddr3_clk");
        assert_eq!(ps.auto("A3", "DDR3", false), "ddr3_ca");
        assert_eq!(ps.auto("/DDR4/A3", "", false), "ddr4_ca");
        assert_eq!(ps.auto("/Memory/BG1", "", false), "ddr4_ca");
        assert_eq!(ps.auto("/DDR4/DQ12", "", false), "ddr4_dq");
        assert_eq!(ps.auto("DDR4_DQS0_P", "", true), "ddr4_clk");
        assert_eq!(ps.auto("DDR4_A5", "", false), "ddr4_ca");
        // an address bus without a memory context, a PDM microphone line: no DDR profile
        assert_eq!(ps.auto("/CPU/A12", "", false), "se50");
        assert_eq!(ps.auto("/PDM0", "", false), "se50");
        let p = ps.get("pcie4").unwrap();
        let l = ps.limits(p);
        assert_eq!(l.skew_ps, Some(5.0));
        assert_eq!(l.eye_h_red, Some(0.4));
    }

    #[test]
    fn verdict() {
        let ps = Profiles::builtin();
        let p = ps.get("pcie4").unwrap();
        let l = ps.limits(p);
        let m = Metrics { eye_h: Some(0.3), z_mean: Some(86.0), ..Default::default() };
        assert_eq!(judge(&m, p, &l).status, Status::Red);
        let m = Metrics { eye_h: Some(0.8), z_mean: Some(86.0), skew_ps: Some(7.0), ..Default::default() };
        assert_eq!(judge(&m, p, &l).status, Status::Yellow);
        let m = Metrics {
            eye_h: Some(0.8),
            z_mean: Some(86.0),
            skew_ps: Some(7.0),
            skew_uncertain: true,
            ..Default::default()
        };
        assert_eq!(judge(&m, p, &l).status, Status::Green);
    }
}
