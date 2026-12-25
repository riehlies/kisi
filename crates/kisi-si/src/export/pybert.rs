//! Files for the link simulator PyBERT (PyPI `PipBERT`): the lane's channel as a Touchstone file in
//! PyBERT's port order on a grid that suits its impulse response, and a configuration with the bit
//! rate, the ends and – where a public source has them – start values of the equaliser
//! (`data/pybert.json`). kisi writes files only; it neither contains nor calls PyBERT.
//!
//! What PyBERT 11.2.0 does with them (from its source, `docs/research/pybert-export.md`):
//! * a 4-port is read as lines 1→2 and 3→4, ports 1/3 (P, N) at the transmitter; only Sdd21 is used;
//! * outside the file's frequencies S21 is 0, at 0 Hz too – hence a 0 Hz point;
//! * the ends of its configuration (`rs`, `cout`, `rin`, `cin`) act on S21 as if the channel were a
//!   matched line: S11 and S22 are ignored, so the reflections between the channel and a pin
//!   capacitance are missing.
//!
//! Hence the default (`PybertEnds::Cascade`): the ends are in the Touchstone file – the source's and the
//! pins' networks in cascade with the channel (`matched_ends`) –, and the configuration has a matched
//! source and load, where PyBERT's formula is exact. `PybertEnds::Config` gives the bare board channel
//! and the ends as PyBERT's own fields, for IBIS(-AMI) models and for changing `cin`/`cout` there.

use super::files::{emf_amp, touchstone, BenchEnds, ExportFile, PybertEnds};
use super::{cinv, s2, s4, sdd, sig4};
use crate::board::Board;
use crate::extract::{Analysis, FieldResult};
use crate::eye::EndModel;
use crate::lanenet::M4;
use crate::num::Cx;
use crate::rf::{Abcd, RfParams};
use crate::topology::{ComponentData, Lane, LaneBuilds};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

const DATA: &str = include_str!("../../../../data/pybert.json");

/// Samples per bit (`nspui`, PyBERT's default).
const NSPUI: usize = 32;
/// PyBERT's range of `bit_rate` (Gbit/s).
const RATE: (f64, f64) = (0.1, 250.0);
/// A receiver without termination: PyBERT needs a resistance (Ω).
const R_OPEN: f64 = 1e6;
/// The same in the Touchstone file (per line, Ω): a passive network attenuates by R/z, which the source makes
/// up for; 10 kΩ keep that factor in hundreds and load a 50 Ω source by 0.5 %.
const R_OPEN_FILE: f64 = 1e4;
/// An ideal source in the Touchstone file (per line, Ω).
const R_SRC_MIN: f64 = 0.1;
/// PyBERT's smallest `cout` (pF).
const C_MIN: f64 = 0.001;

#[derive(Debug, Clone, Deserialize)]
struct Data {
    pybert: String,
    no_eq: String,
    profiles: HashMap<String, Entry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Entry {
    refuse: Option<String>,
    note: Option<String>,
    eq: Option<Eq>,
    sources: Vec<crate::profile::Source>,
}

/// Start values of the equaliser.
#[derive(Debug, Clone, Deserialize)]
struct Eq {
    name: String,
    tx_pre: f64,
    tx_post: f64,
    /// lowest pre tap, lowest post tap, step of the optimiser's search
    tx_search: [f64; 3],
    ctle: Option<Ctle>,
    #[serde(default)]
    dfe_taps: usize,
    /// what of the reference receiver is not in the configuration, and why
    missing: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct Ctle {
    pole1_ghz: f64,
    pole2_ghz: f64,
    peak_db: f64,
    peak_max_db: f64,
    peak_step_db: f64,
}

fn data() -> Data {
    serde_json::from_str(DATA).expect("data/pybert.json")
}

/// The PyBERT version the files are written for.
pub fn version() -> String {
    data().pybert
}

/// Can PyBERT simulate this profile at this rate? The reason if not.
pub fn supported(profile: &str, gbps: f64) -> Result<(), String> {
    if let Some(r) = data().profiles.get(profile).and_then(|e| e.refuse.clone()) {
        return Err(format!("no PyBERT export for profile '{profile}': {r}"));
    }
    if !gbps.is_finite() || !(RATE.0..=RATE.1).contains(&gbps) {
        return Err(format!(
            "no PyBERT export for profile '{profile}': its bit rate {} Gbit/s is outside PyBERT's range ({} to {} Gbit/s)",
            sig4(gbps),
            RATE.0,
            RATE.1
        ));
    }
    Ok(())
}

/// Frequency step and top frequency (Hz) for PyBERT. The step: a window 1/step of at least 200 unit
/// intervals (PyBERT keeps at most 100 of the impulse response) and 100 ns. The top: 40 GHz (PyBERT's
/// default) or 5 × Nyquist if higher, but just below half PyBERT's sampling rate (`NSPUI` samples per
/// bit): above it PyBERT stops with an interpolation error, far below it the impulse response of a
/// short lane is cut off at time 0.
pub fn grid(gbps: f64) -> (f64, f64) {
    let mut step = [10.0, 5.0, 2.0, 1.0].into_iter().find(|s| *s <= 5.0 * gbps * (1.0 + 1e-9)).unwrap_or(0.5) * 1e6;
    let top = (2.5 * gbps).max(40.0) * 1e9;
    let half = 0.5 * NSPUI as f64 * gbps * 1e9;
    while top.min(half) / step > 10000.0 {
        step *= 2.0;
    }
    (step, ((top / step - 1e-6).ceil()).min((half / step + 1e-6).floor() - 1.0) * step)
}

/// The lane's cascade matrices at 0 Hz and on the grid.
enum Net {
    Pair(Vec<M4>),
    Line(Vec<Abcd>),
}

struct LaneNet {
    /// 0 Hz first
    freq: Vec<f64>,
    net: Net,
    z_ref: f64,
    odd_mode: bool,
    /// the 0 Hz point is the lowest frequency's value (the channel changes below it)
    dc_low: bool,
}

impl LaneNet {
    /// The board channel's S-matrices with the reference `z` per port, in PyBERT's port order. Rounded to
    /// 1e-9: the last bits depend on the platform's sine and cosine, and the native and the Node CLI write
    /// the same files.
    fn s(&self, z: f64) -> Vec<Vec<Cx>> {
        let mut out: Vec<Vec<Cx>> = match &self.net {
            Net::Pair(t) => t
                .iter()
                .map(|t| {
                    let s = s4(t, z);
                    PAIR.iter().flat_map(|&i| PAIR.iter().map(move |&j| i * 4 + j)).map(|q| s[q]).collect()
                })
                .collect(),
            Net::Line(t) => t.iter().map(|t| s2(t, z)).collect(),
        };
        if self.dc_low {
            out[0] = out[1].iter().map(|x| Cx::new(x.re, 0.0)).collect();
        }
        let q = |x: f64| (x * 1e9).round() / 1e9 + 0.0;
        for x in out.iter_mut().flatten() {
            *x = Cx::new(q(x.re), q(x.im));
        }
        out
    }
}

/// The S-matrix `s` (n ports, reference `z`; odd ports at the transmitter, even ones at the receiver) with the
/// ends `near` and `far` in cascade at every line: S' = A + B·(1 − S·C)⁻¹·S·B, with each end's reflection seen
/// from outside (A) and from the channel (C) and its transmission (B). From the channel's rounded S-matrix, not
/// from its cascade matrix: only sums, products and quotients follow, the same on every platform.
fn with_ends(s: &[Cx], n: usize, near: &Abcd, far: &Abcd, z: f64) -> Vec<Cx> {
    let (o1, b1, c1) = near.s_params(z);
    let (c2, b2, o2) = far.s_params(z);
    let end = |p: usize| if p.is_multiple_of(2) { (o1, b1, c1) } else { (o2, b2, c2) };
    let id = |i: usize, j: usize| Cx::new(if i == j { 1.0 } else { 0.0 }, 0.0);
    let m: Vec<Cx> = (0..n * n).map(|k| id(k / n, k % n) - s[k] * end(k % n).2).collect();
    let mi = cinv(&m, n);
    (0..n * n)
        .map(|k| {
            let (i, j) = (k / n, k % n);
            let t = (0..n).fold(Cx::new(0.0, 0.0), |a, q| a + mi[i * n + q] * s[q * n + j]);
            let r = end(i).1 * t * end(j).1;
            if i == j {
                r + end(i).0
            } else {
                r
            }
        })
        .collect()
}

/// PyBERT's port order in kisi's (P, N at the transmitter, P, N at the receiver).
const PAIR: [usize; 4] = [0, 2, 1, 3];

/// The lane's channel on `rp`'s grid with a 0 Hz point as kisi's eye takes it: resistances only, a
/// coupling capacitor passes (its corner lies orders of magnitude below PyBERT's frequency step; S21 = 0
/// at 0 Hz would subtract the mean over PyBERT's time window instead of a slow droop).
fn lane_net(q: &Req, rp: &RfParams) -> Result<LaneNet, String> {
    let tb = crate::topology::lane_builds(q.board, q.an, q.field, q.lane, q.target, rp, q.reversed, q.cd)?;
    let with = |f: Vec<f64>| std::iter::once(0.0).chain(f).collect::<Vec<f64>>();
    let mut n = match tb.builds {
        LaneBuilds::Pair { bp, bn, z_ref } => {
            let pn = crate::rf::pair_net(q.board, q.an, q.field, q.target, rp, bp, bn);
            let t = std::iter::once(pn.t_dc).chain(pn.t).collect();
            LaneNet { freq: with(pn.freq), net: Net::Pair(t), z_ref, odd_mode: false, dc_low: false }
        }
        LaneBuilds::Single { b, odd } => {
            let ch = b.finish(q.lane.nets[0], q.lane.name.clone(), None, q.target);
            let t = std::iter::once(ch.abcd_dc).chain(ch.abcd).collect();
            LaneNet { freq: with(ch.freq), net: Net::Line(t), z_ref: ch.z_ref, odd_mode: odd, dc_low: false }
        }
    };
    let (dc, low) = match &n.net {
        Net::Pair(t) => (sdd(&s4(&t[0], n.z_ref)).1, sdd(&s4(&t[1], n.z_ref)).1),
        Net::Line(t) => (s2(&t[0], n.z_ref)[2], s2(&t[1], n.z_ref)[2]),
    };
    let (a, b) = (dc.re.abs(), low.abs());
    n.dc_low = !a.is_finite() || (a - b).abs() > 0.1 * a.max(b);
    Ok(n)
}

/// The ends as networks between a matched source and a matched load of `z` (per line): the resistance that
/// turns a source of `z` into the transmitter's – in series where it is higher, to ground where it is
/// lower –, the pins' C and L, and for an open receiver the resistance that leaves a load of `R_OPEN_FILE`.
/// Positive elements only, so the file stays passive.
struct MatchedEnds {
    r_series: f64,
    g_shunt: f64,
    r_load: f64,
    /// what the source's amplitude is multiplied by to give the same voltage at the receiver
    gain: f64,
    tx: EndModel,
    rx: EndModel,
}

fn matched_ends(tx: EndModel, rx: EndModel, z: f64) -> MatchedEnds {
    let rs = tx.r.max(R_SRC_MIN);
    let r_load = if rx.r > 0.0 { rx.r - z } else { R_OPEN_FILE - z };
    let (r_series, g_shunt, k) = if rs >= z { (rs - z, 0.0, 1.0) } else { (0.0, 1.0 / rs - 1.0 / z, z / rs) };
    MatchedEnds { r_series, g_shunt, r_load, gain: k * (z + r_load) / z, tx, rx }
}

impl MatchedEnds {
    fn at(&self, w: f64) -> (Abcd, Abcd) {
        let r = |x: f64| Abcd::series(Cx::new(x, 0.0));
        let c = |pf: f64| Abcd::shunt(Cx::new(0.0, w * pf * 1e-12));
        let l = |nh: f64| Abcd::series(Cx::new(0.0, w * nh * 1e-9));
        let near = r(self.r_series).mul(&Abcd::shunt(Cx::new(self.g_shunt, 0.0)));
        (near.mul(&c(self.tx.c_pf)).mul(&l(self.tx.l_nh)), l(self.rx.l_nh).mul(&c(self.rx.c_pf)).mul(&r(self.r_load)))
    }
}

/// A number for YAML 1.1: always with a decimal point (`1e6` would be read as text).
fn y(x: f64) -> String {
    let r: f64 = format!("{x:.6e}").parse().unwrap_or(x);
    format!("{r:?}")
}

/// The electrical part of a configuration, as PyBERT defines its fields.
#[derive(Debug, Clone, PartialEq)]
struct Ends {
    /// amplitude of the source behind `rs` (V, ±)
    vod: f64,
    rs: f64,
    cout: f64,
    rin: f64,
    cin: f64,
}

fn ends_of(e: &BenchEnds, diff: bool) -> Ends {
    // PyBERT: resistances between the two lines, capacitances per line with two of them in series; a
    // single-ended lane has one capacitance, so that twice its value gives the same load
    let (kr, kc) = if diff { (2.0, 1.0) } else { (1.0, 2.0) };
    Ends {
        vod: emf_amp(e, false),
        rs: kr * e.tx.r.max(0.0),
        cout: (kc * e.tx.c_pf).max(C_MIN),
        rin: if e.rx.r > 0.0 { kr * e.rx.r } else { R_OPEN },
        cin: kc * e.rx.c_pf,
    }
}

/// The configuration's ends when the profile's are in the Touchstone file: a matched source and load.
fn ends_matched(e: &BenchEnds, m: &MatchedEnds, z: f64, diff: bool) -> Ends {
    let k = if diff { 2.0 } else { 1.0 };
    Ends { vod: emf_amp(e, false) * m.gain, rs: k * z, cout: C_MIN, rin: k * z, cin: 0.0 }
}

/// The configuration file: a PyYAML dump of PyBERT's `PyBertCfg`. It names every setting that a
/// simulation of this lane depends on, so that nothing is left over from an earlier configuration in the GUI.
fn config(head: &[String], ts: &str, ver: &str, gbps: f64, grid: (f64, f64), e: &Ends, eq: Option<&Eq>) -> String {
    let mut s = String::new();
    for h in head {
        s.push_str(&format!("# {h}\n"));
    }
    s.push_str("!!python/object:pybert.configuration.PyBertCfg\n");
    let mut kv = |k: &str, v: String| {
        let sep = if v.starts_with('\n') { "" } else { " " };
        s.push_str(&format!("{k}:{sep}{v}\n"))
    };
    kv("date_created", format!("'written by kisi {}'", env!("CARGO_PKG_VERSION")));
    kv("version", format!("'{ver}'"));
    for (k, v) in [
        ("bit_rate", y(gbps).as_str()),
        ("nbits", "25000"),
        ("pattern", "PRBS-7"),
        ("seed", "1"),
        ("nspui", &NSPUI.to_string()),
        ("eye_bits", "10160"),
        ("mod_type", "NRZ"),
        ("f_max", &y(grid.1 / 1e9)),
        ("f_step", &y(grid.0 / 1e6)),
        ("inter_sel", "single"),
        ("ch_file", &format!("'{ts}'")),
        ("ch_files", "[]"),
        ("impulse_length", "0.0"),
        ("renumber", "false"),
        ("lane_sel", "0"),
        ("include_fext", "false"),
        ("use_window", "false"),
        ("tx_sel", "native"),
        ("tx_eq_sel", "Native"),
        ("rx_sel", "native"),
        ("rx_eq_sel", "Native"),
        ("pkg_enable", "false"),
        // the bandwidth of the DFE's summing node is not used (ideal), but PyBERT designs its filter all the same
        // and stops when it is not below half its sampling rate, 16 x the bit rate: its default 12 GHz below 0.75 Gbit/s
        ("sum_ideal", "true"),
        ("sum_bw", &y((8.0 * gbps).min(12.0))),
        ("vod", &y(e.vod)),
        ("rs", &y(e.rs)),
        ("cout", &y(e.cout)),
        ("rin", &y(e.rin)),
        ("cin", &y(e.cin)),
        // kisi knows no noise and no jitter of the devices: none, instead of PyBERT's defaults
        ("rn", "0.0"),
        ("pn_mag", "0.0"),
        ("tx_rj", "0.0"),
        ("tx_dj", "0.0"),
        ("tx_dcd", "0.0"),
        ("tx_sj", "0.0"),
        ("tx_sj_freq", "0.0"),
    ] {
        kv(k, v.to_string());
    }
    // transmitter FFE: taps -3, -2, -1, +1, +2, +3
    let tap = |i: usize| -> (f64, f64) {
        match (eq, i) {
            (Some(q), 2) => (q.tx_pre, q.tx_search[0]),
            (Some(q), 3) => (q.tx_post, q.tx_search[1]),
            _ => (0.0, 0.0),
        }
    };
    let row = |v: &[String]| format!("- [{}]", v.join(", "));
    let taps: Vec<String> = (0..6)
        .map(|i| {
            let (v, lo) = tap(i);
            row(&[(v != 0.0).to_string(), y(v), y(lo), "0.0".into()])
        })
        .collect();
    kv("tx_taps", format!("\n{}", taps.join("\n")));
    let step = eq.map_or(0.025, |q| q.tx_search[2]);
    let tuners: Vec<String> = [-3, -2, -1, 1, 2, 3]
        .iter()
        .enumerate()
        .map(|(i, pos)| {
            let lo = tap(i).1;
            row(&[(lo != 0.0).to_string(), pos.to_string(), y(lo), "0.0".into(), y(step)])
        })
        .collect();
    kv("tx_tap_tuners", format!("\n{}", tuners.join("\n")));
    // receiver FFE: the cursor alone (none of the interfaces' reference receivers has one)
    kv("rx_n_taps", "1".into());
    kv("rx_n_pre", "0".into());
    kv("rx_taps", "\n- [true, 1.0, -1.0, 1.0]".into());
    kv("ctle_sel", "Native".into());
    kv("use_ctle_file", "false".into());
    let ct = eq.and_then(|q| q.ctle.as_ref());
    kv("ctle_enable", ct.is_some().to_string());
    kv("ctle_enable_tune", ct.is_some().to_string());
    if let Some(c) = ct {
        for (k, v) in [
            ("rx_bw", c.pole2_ghz),
            ("peak_freq", c.pole1_ghz),
            ("peak_mag", c.peak_db),
            ("rx_bw_tune", c.pole2_ghz),
            ("peak_freq_tune", c.pole1_ghz),
            ("peak_mag_tune", c.peak_db),
            ("min_mag_tune", c.peak_db),
            ("max_mag_tune", c.peak_max_db),
            ("step_mag_tune", c.peak_step_db),
        ] {
            kv(k, y(v));
        }
    }
    let n = eq.map_or(0, |q| q.dfe_taps);
    // PyBERT's own tap limits (relative to the cursor)
    let dfe: Vec<String> = (0..20)
        .map(|i| {
            let (lo, hi) = match i {
                0 => (-0.2, 0.4),
                1 => (-0.15, 0.15),
                _ => (-0.05, 0.1),
            };
            row(&[(i < n).to_string(), y(lo), y(hi)])
        })
        .collect();
    kv("dfe_tap_tuners", format!("\n{}", dfe.join("\n")));
    kv("rx_use_viterbi", "false".into());
    s
}

/// What the lane's request gives to the PyBERT files.
pub struct Req<'a> {
    pub board: &'a Board,
    pub an: &'a Analysis,
    pub field: &'a HashMap<String, FieldResult>,
    pub lane: &'a Lane,
    pub target: Option<(f64, bool)>,
    pub rp: &'a RfParams,
    pub reversed: bool,
    pub cd: &'a ComponentData,
    pub ends: &'a BenchEnds,
    pub mode: PybertEnds,
    pub board_name: &'a str,
    /// on-board pins of the transmitter's and the receiver's end (`LaneCircuit::port_info`)
    pub port_info: &'a [String],
}

/// The PyBERT files of a lane under `dir`, their summary for the JSON and the README's section.
pub fn lane_files(q: &Req, dir: &str) -> Result<(Vec<ExportFile>, Value, String), String> {
    let (e, gbps) = (q.ends, q.ends.bitrate / 1e9);
    supported(&e.profile, gbps)?;
    let d = data();
    let entry = d.profiles.get(&e.profile).cloned().unwrap_or_default();
    let (step, fmax) = grid(gbps);
    let rp = RfParams { fmax, npts: (fmax / step).round() as usize, ..q.rp.clone() };
    let ls = lane_net(q, &rp)?;
    let pair = matches!(ls.net, Net::Pair(_));
    let diff = pair || ls.odd_mode;
    let casc = q.mode == PybertEnds::Cascade;
    // PyBERT treats the channel as a matched line of the file's reference impedance: with the receiver's
    // termination as the reference, resistive ends are exact
    let z = if e.rx.r > 0.0 { e.rx.r } else { ls.z_ref };
    let n = if pair { 4 } else { 2 };
    let order: &[usize] = if pair { &PAIR } else { &[0, 1] };
    let me = matched_ends(e.tx, e.rx, z);
    let en = if casc { ends_matched(e, &me, z, diff) } else { ends_of(e, diff) };
    let st = super::files::stem(&q.lane.name);
    let bare = format!("{st}_pybert_board.s{n}p");
    let ts = if casc { format!("{st}_pybert_pins.s{n}p") } else { bare.clone() };

    let mut notes: Vec<String> = Vec::new();
    notes.extend(entry.note.iter().map(|t| format!("Profile {}: {t}.", e.profile)));
    if !d.profiles.contains_key(&e.profile) && crate::profile::Profiles::builtin().get(&e.profile).is_none() {
        notes.push(format!("Profile {} is not one of kisi's: taken as NRZ, as in kisi's eye.", e.profile));
    }
    if !casc && (e.tx.l_nh > 0.0 || e.rx.l_nh > 0.0) {
        notes.push(format!("The profile's package inductances ({} nH transmitter, {} nH receiver) are left out: PyBERT's native ends have none.", sig4(e.tx.l_nh), sig4(e.rx.l_nh)));
    }
    if e.rx.r <= 0.0 {
        notes.push(if casc {
            format!("The receiver has no termination: {} kOhm per line in the Touchstone file stand for the open input; they attenuate by {}, which vod makes up for.", sig4(R_OPEN_FILE / 1e3), sig4(R_OPEN_FILE / z))
        } else {
            "The receiver has no termination: rin = 1 MOhm stands for the open input.".into()
        });
    }
    if ls.dc_low {
        notes.push("The 0 Hz point of the Touchstone file is the value at the lowest frequency (the channel changes below it).".into());
    }
    let eq_text = match &entry.eq {
        Some(x) => {
            let mut t = format!("start values: {}", x.name);
            if let Some(m) = &x.missing {
                t.push_str(&format!(" ({m})"));
            }
            t
        }
        None => d.no_eq.clone(),
    };

    let mut c0 = vec![
        format!("kisi {}: S-parameters of lane {} for PyBERT {}", env!("CARGO_PKG_VERSION"), q.lane.name, d.pybert),
        format!("board {}", q.board_name),
    ];
    if pair {
        c0.push("port order of PyBERT (NOT that of kisi's other Touchstone files): 1 -> 2 is the P line, 3 -> 4 the N line, 1 and 3 at the transmitter".into());
    } else if ls.odd_mode {
        c0.push(
            "pair in the odd mode as a differential 2-port, port 1 at the transmitter, port 2 at the receiver".into(),
        );
    } else {
        c0.push("single-ended lane, port 1 at the transmitter, port 2 at the receiver".into());
    }
    for (i, &k) in order.iter().enumerate() {
        if let Some(p) = q.port_info.get(k) {
            c0.push(format!("port {}: {p}", i + 1));
        }
    }
    c0.push(
        "0 Hz: resistances only, a coupling capacitor passes (its corner lies far below the frequency step)".into(),
    );
    let zf = if ls.odd_mode { 2.0 * z } else { z };
    let path = |f: &str| format!("{dir}{f}");
    let mut files = Vec::new();
    // what the file with the ends contains, in words
    let inside = {
        let cl = |m: &EndModel| {
            let l = if m.l_nh > 0.0 { format!(" and {} nH", sig4(m.l_nh)) } else { String::new() };
            format!("{} pF{l}", sig4(m.c_pf))
        };
        let src = if me.r_series > 0.0 {
            format!(", {} ohm in series to make the {} ohm source of the matched one", sig4(me.r_series), sig4(e.tx.r))
        } else if me.g_shunt > 0.0 {
            format!(
                ", {} ohm to ground to make the {} ohm source of the matched one",
                sig4(1.0 / me.g_shunt),
                sig4(e.tx.r.max(R_SRC_MIN))
            )
        } else {
            String::new()
        };
        format!("per line {} at the transmitter's pin{src}, {} at the receiver's pin", cl(&e.tx), cl(&e.rx))
    };
    let board = ls.s(z);
    if casc {
        let mut c = c0.clone();
        c.push(format!("the board channel WITH the ends of profile {} in cascade: {inside}", e.profile));
        c.push(format!("use it between a matched source and load ({} ohm per port) without further capacitances; the board channel alone: {bare}", sig4(z)));
        let s: Vec<Vec<Cx>> = ls
            .freq
            .iter()
            .zip(&board)
            .map(|(&f, s)| {
                let (a, b) = me.at(2.0 * std::f64::consts::PI * f);
                with_ends(s, n, &a, &b, z)
            })
            .collect();
        files.push(ExportFile { path: path(&ts), content: touchstone(&c, &ls.freq, &s, n, zf) });
    }
    c0.push("the board channel alone, without the ends of the interface profile (for IBIS or IBIS-AMI models, which bring their own capacitance)".into());
    files.push(ExportFile { path: path(&bare), content: touchstone(&c0, &ls.freq, &board, n, zf) });

    let head = |what: String| {
        let mut h = vec![
            format!(
                "PyBERT {} configuration (PyPI package PipBERT), written by kisi {}",
                d.pybert,
                env!("CARGO_PKG_VERSION")
            ),
            format!("board {}, lane {}, profile {}: {} Gbit/s NRZ", q.board_name, q.lane.name, e.profile, sig4(gbps)),
            format!("equaliser: {what}"),
            "no noise and no jitter (rn, pn_mag, tx_*): kisi knows none - set those of your devices".into(),
        ];
        if casc {
            h.push(format!("the pins' capacitances are in {ts}, not in cout and cin: {inside}"));
            h.push(format!("so rs and rin are matched and cout, cin as small as PyBERT allows; to change them here or to use IBIS models: ch_file {bare} with rs {}, rin {} (or kisi export --pybert-ends config)", sig4(ends_of(e, diff).rs), sig4(ends_of(e, diff).rin)));
        } else {
            h.push(format!("the ends are in this file, {ts} is the board channel alone; PyBERT leaves out the reflections between them"));
        }
        h.extend(notes.iter().cloned());
        h.push(format!("run it from this folder (PyBERT looks for {ts} in the working directory)"));
        h
    };
    let plain = format!("{st}_pybert.yaml");
    let off = if entry.eq.is_some() {
        format!("off, comparable to kisi's eye ({st}_pybert_eq.yaml has start values)")
    } else {
        eq_text.clone()
    };
    files.push(ExportFile {
        path: path(&plain),
        content: config(&head(off), &ts, &d.pybert, gbps, (step, fmax), &en, None),
    });
    let mut cfgs = vec![path(&plain)];
    if let Some(x) = &entry.eq {
        let f = format!("{st}_pybert_eq.yaml");
        let mut h = head(format!("{eq_text} - not a device's setting; tune it or let PyBERT optimise it"));
        for src in entry.sources.iter().filter(|x| x.kind != "kisi") {
            h.push(format!("source: {}{}", src.text, src.url.as_ref().map(|u| format!(" {u}")).unwrap_or_default()));
        }
        files
            .push(ExportFile { path: path(&f), content: config(&h, &ts, &d.pybert, gbps, (step, fmax), &en, Some(x)) });
        cfgs.push(path(&f));
    }
    let v = json!({
        "pybert_version": d.pybert, "touchstone": path(&ts), "touchstone_board": path(&bare), "configurations": cfgs,
        "ends_in": if casc { "touchstone" } else { "configuration" },
        "bit_rate_gbps": gbps, "modulation": "NRZ", "differential": diff,
        "configuration_ends": {"vod_v": en.vod, "rs_ohm": en.rs, "cout_pf": en.cout, "rin_ohm": en.rin, "cin_pf": en.cin},
        "z_ref_ohm": zf, "f_step_hz": step, "f_max_hz": fmax,
        "equaliser": {"start_values": entry.eq.is_some(), "text": eq_text}, "notes": notes,
    });
    Ok((
        files,
        v,
        readme(
            &d,
            q,
            &ts,
            &bare,
            &inside,
            &plain,
            entry.eq.is_some().then(|| format!("{st}_pybert_eq.yaml")),
            &eq_text,
            &en,
            diff,
            &notes,
        ),
    ))
}

#[allow(clippy::too_many_arguments)] // one caller, everything it says
fn readme(
    d: &Data,
    q: &Req,
    ts: &str,
    bare: &str,
    inside: &str,
    plain: &str,
    eq: Option<String>,
    eq_text: &str,
    en: &Ends,
    diff: bool,
    notes: &[String],
) -> String {
    let e = q.ends;
    let mut s = format!("\n## PyBERT\n\n`{ts}` and `{plain}` are for the link simulator PyBERT, version {v} (the PyPI package is called `PipBERT`; the one called `PyBERT` is something else). Python 3.10 to 3.13:\n\n```sh\npip install \"PipBERT=={v}\"\ncd <this folder>                 # PyBERT looks for {ts} in the working directory\npybert sim {plain}     # without the window; or: pybert -c {plain}\n```\n\n", v = d.pybert);
    s.push_str(&format!(
        "* `{plain}`: {} Gbit/s NRZ, PRBS-7, every equaliser off – comparable to kisi's eye.\n",
        sig4(e.bitrate / 1e9)
    ));
    if let Some(f) = eq {
        s.push_str(&format!("* `{f}`: the same with an equaliser, {eq_text}. Start values from public documents (named in the file), not a device's setting; they are made for long channels and can close the eye of a short board lane. Tune them, or let PyBERT optimise them.\n"));
    } else {
        s.push_str(&format!("* Equaliser: {eq_text}.\n"));
    }
    if q.mode == PybertEnds::Cascade {
        s.push_str(&format!("* **Where the ends are:** `{ts}` is the board channel with the ends of profile `{}` in cascade – {inside}. In the configuration the source and the load are matched (`rs` {} Ω, `rin` {} Ω), `cin` is 0 and `cout` PyBERT's smallest value. PyBERT 11.2.0 ignores the channel's S11 and S22: a capacitance in `cout` or `cin` would lose its reflections with the channel, which costs up to a few dB near Nyquist; in the file they are complete.\n", e.profile, sig4(en.rs), sig4(en.rin)));
        let c = ends_of(e, diff);
        s.push_str(&format!("* `{bare}` is the board channel alone. It is the right file for **IBIS and IBIS-AMI models** in PyBERT (they bring their own capacitance and resistance) and for changing the capacitances in PyBERT's window: set `ch_file` to it, `rs` {}, `cout` {}, `rin` {}, `cin` {}, `vod` {}; `kisi export --pybert-ends config` writes that configuration. PyBERT then leaves out the reflections above.\n", sig4(c.rs), sig4(c.cout), sig4(c.rin), sig4(c.cin), sig4(c.vod)));
        s.push_str(&format!("* The source: `vod` ±{} V, so that the receiver sees ±{} V at DC through a lossless channel, as in the SPICE benches{}.\n", sig4(en.vod), sig4(e.amp), if en.vod > 4.0 * e.amp { " (large, because the file attenuates: a high source resistance or an open receiver between matched ends; only the product counts)" } else { "" }));
    } else {
        s.push_str(&format!("* Ends of profile `{}` in the configuration, `{ts}` is the board channel alone: source ±{} V behind `rs` {} Ω, `cout` {} pF, `rin` {} Ω, `cin` {} pF{}. The source is scaled as in the SPICE benches: ±{} V at the receiver at DC. For IBIS or IBIS-AMI models set those in PyBERT; they replace these values.\n", e.profile, sig4(en.vod), sig4(en.rs), sig4(en.cout), sig4(en.rin), sig4(en.cin), if diff { " (resistances between the lines, capacitances per line)" } else { " (single-ended: PyBERT puts two capacitances in series, so they are twice the pin's)" }, sig4(e.amp)));
        s.push_str(&format!("* PyBERT {} computes the received signal from S21 and the ends as if the channel were a matched line: reflections between the channel (its S11 and S22) and the pin capacitances are missing, so on lanes with strong reflections the loss near Nyquist can be off by a few dB in either direction, and the eye with it. The default (`--pybert-ends cascade`) avoids that.\n", d.pybert));
    }
    s.push_str(&format!("* No noise and no jitter: kisi knows none. Set `rn` and the `tx_*` jitter of your devices; without them the bit error count says little. PyBERT's transmitter has vertical edges: the profile's edge of {} ps is not in the simulation.\n", sig4(e.rise * 1e12)));
    if diff {
        s.push_str("* Port order of the 4-port: 1 → 2 the P line, 3 → 4 the N line (kisi's other Touchstone files: 1, 2 = P, N at the transmitter).\n");
    }
    for n in notes {
        s.push_str(&format!("* {n}\n"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eye::EndModel;

    fn ends(tx: (f64, f64), rx: (f64, f64)) -> BenchEnds {
        BenchEnds {
            profile: "pcie4".into(),
            bitrate: 16e9,
            rise: 18e-12,
            amp: 0.35,
            tx: EndModel { r: tx.0, c_pf: tx.1, l_nh: 0.0 },
            rx: EndModel { r: rx.0, c_pf: rx.1, l_nh: 0.0 },
            notes: vec![],
        }
    }

    #[test]
    fn data_matches_the_profiles() {
        let (d, ps) = (data(), crate::profile::Profiles::builtin());
        for (id, e) in &d.profiles {
            assert!(ps.get(id).is_some(), "data/pybert.json: unknown profile {id}");
            assert!(e.eq.is_none() || e.sources.iter().any(|s| s.url.is_some()), "{id}: start values without a source");
            if let Some(q) = &e.eq {
                assert!(q.tx_pre >= q.tx_search[0] && q.tx_post >= q.tx_search[1] && q.dfe_taps <= 20);
            }
        }
        // every profile is either refused with a reason or within PyBERT's rates
        for p in &ps.profiles {
            let r = supported(&p.id, p.rate_gbps);
            assert_eq!(r.is_err(), ["pcie_refclk", "eth_mdi"].contains(&p.id.as_str()), "{}: {r:?}", p.id);
        }
        assert!(supported("own", 0.012).unwrap_err().contains("outside PyBERT's range"));
    }

    #[test]
    fn ends_per_line_and_single_ended() {
        let d = ends_of(&ends((50.0, 0.5), (50.0, 0.7)), true);
        assert_eq!(d, Ends { vod: 0.7, rs: 100.0, cout: 0.5, rin: 100.0, cin: 0.7 });
        // current-mode driver
        let l = ends_of(&ends((5000.0, 2.0), (50.0, 2.0)), true);
        assert!((l.vod - 35.35).abs() < 1e-9 && l.rs == 10000.0);
        // single-ended, open receiver: the emf is the swing
        let s = ends_of(&ends((20.0, 2.0), (0.0, 3.0)), false);
        assert_eq!(s, Ends { vod: 0.35, rs: 20.0, cout: 4.0, rin: R_OPEN, cin: 6.0 });
    }

    /// The ends as networks: the Thevenin equivalent seen from the pin is the profile's source, whatever its
    /// resistance, with positive elements only; an open receiver leaves 10 kΩ.
    #[test]
    fn matched_ends_are_the_profiles() {
        let end = |r: f64| EndModel { r, c_pf: 0.0, l_nh: 0.0 };
        for (rs, rl, z) in
            [(50.0, 50.0, 50.0), (5000.0, 50.0, 50.0), (34.0, 48.0, 48.0), (20.0, 0.0, 50.0), (0.0, 50.0, 50.0)]
        {
            let m = matched_ends(end(rs), end(rl), z);
            assert!(m.r_series >= 0.0 && m.g_shunt >= 0.0 && m.r_load >= 0.0, "{rs} {rl} {z}");
            // emf·gain behind z, through both networks into z: the receiver's true divider, seen at z
            let (a, b) = m.at(0.0);
            let t = a.mul(&b);
            let v = m.gain / (t.a.re + t.b.re / z + z * (t.c.re + t.d.re / z));
            let (rs, rl) = (rs.max(R_SRC_MIN), if rl > 0.0 { rl } else { R_OPEN_FILE });
            assert!((v - rl / (rl + rs)).abs() < 1e-9, "{rs} {rl} {z}: {v}");
        }
    }

    #[test]
    fn grids() {
        assert_eq!(grid(16.0), (10e6, 40e9));
        assert_eq!(grid(32.0), (10e6, 80e9));
        assert_eq!(grid(1.0), (5e6, 15.995e9));
        assert_eq!(grid(0.48), (2e6, 7.678e9));
        for g in [0.1, 0.25, 1.6, 6.25, 112.0, 250.0] {
            let (s, f) = grid(g);
            assert!(
                f / s <= 10000.5 && (f / s - (f / s).round()).abs() < 1e-6 && f >= 2.5e9 * g * 0.999 && f < 16e9 * g,
                "{g}"
            );
        }
    }

    #[test]
    fn yaml_numbers_and_taps() {
        assert_eq!((y(16.0), y(1e6), y(0.1 + 0.2)), ("16.0".into(), "1000000.0".into(), "0.3".into()));
        let e = ends_of(&ends((50.0, 0.5), (50.0, 0.5)), true);
        let d = data();
        let q = d.profiles["pcie3"].eq.as_ref();
        let c = config(&["x".into()], "L_pybert.s4p", "11.2.0", 16.0, (10e6, 40e9), &e, q);
        assert!(c.starts_with("# x\n!!python/object:pybert.configuration.PyBertCfg\n"));
        assert!(c.contains("tx_taps:\n- [false, 0.0, 0.0, 0.0]\n- [false, 0.0, 0.0, 0.0]\n- [true, -0.125, -0.175, 0.0]\n- [true, -0.125, -0.25, 0.0]\n"));
        assert!(c.contains("ctle_enable: true") && c.contains("dfe_tap_tuners:\n- [true, -0.2, 0.4]\n- [false, "));
        let off = config(&[], "L_pybert.s4p", "11.2.0", 16.0, (10e6, 40e9), &e, None);
        assert!(off.contains("ctle_enable: false") && !off.contains("[true, -0."));
    }
}
