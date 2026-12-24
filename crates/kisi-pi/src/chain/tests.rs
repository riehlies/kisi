use super::*;
use crate::tree::{solve_tree, tree_from_fields};

/// A two-layer board with parts in a row on F.Cu, joined by 1 mm tracks: `nets` named 1…, `parts` as
/// (reference, x, fields, pads (dx, net index)), `tracks` as (x0, x1, net index) along y = 0.
fn board(
    nets: &[&str],
    parts: &[(&str, f64, &[(&str, &str)], &[(f64, usize)])],
    tracks: &[(f64, f64, usize)],
) -> Board {
    let mut s = String::from(
        r#"(kicad_pcb (version 20241229) (generator "pcbnew")
  (general (thickness 1.6))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
  (setup (stackup
    (layer "F.Cu" (type "copper") (thickness 0.035))
    (layer "dielectric 1" (type "core") (thickness 1.5) (material "FR4") (epsilon_r 4.5) (loss_tangent 0.02))
    (layer "B.Cu" (type "copper") (thickness 0.035))))
  (net 0 "")"#,
    );
    let q = |t: &str| t.replace('"', "\\\"");
    for (i, n) in nets.iter().enumerate() {
        s += &format!(" (net {} \"{}\")", i + 1, q(n));
    }
    for (r, x, props, pads) in parts {
        s += &format!("\n  (footprint \"P\" (layer \"F.Cu\") (at {x} 0) (property \"Reference\" \"{r}\") (property \"Value\" \"x\")");
        for (k, v) in props.iter() {
            s += &format!(" (property \"{k}\" \"{}\")", q(v));
        }
        for (j, (dx, n)) in pads.iter().enumerate() {
            s += &format!(
                " (pad \"{}\" smd rect (at {dx} 0) (size 1 1) (layers \"F.Cu\") (net {n} \"{}\"))",
                j + 1,
                q(nets[n - 1])
            );
        }
        s += ")";
    }
    for (x0, x1, n) in tracks {
        s += &format!("\n  (segment (start {x0} 0) (end {x1} 0) (width 1) (layer \"F.Cu\") (net {n}))");
    }
    s += ")\n";
    crate::load_pcb(&s).unwrap()
}

struct Run {
    tree: TreeResult,
    solved: Vec<(RailSetup, Result<PiResult, String>)>,
    paths: Paths,
}

fn run(b: &Board) -> Run {
    let (spec, w) = tree_from_fields(b).unwrap();
    assert!(w.is_empty(), "{w:?}");
    let tree = solve_tree(&spec, Some(b)).unwrap();
    let solved = solve_rails(b, Some(&tree), &tree.setups, &PiParams::default());
    let paths = paths(&tree, &|n| solved.iter().find(|x| x.0.net == n).and_then(|x| x.1.as_ref().ok()));
    Run { tree, solved, paths }
}

impl Run {
    fn path(&self, r: &str) -> &LoadPath {
        self.paths.loads.iter().find(|l| l.refdes == r).unwrap()
    }
    fn elem(&self, id: &str) -> &ElemFlow {
        self.tree.elements.iter().find(|e| e.id == id).unwrap()
    }
}

/// The parts of a path add up to its drop, and the pins sit at the source voltage minus that drop.
fn check_sum(p: &LoadPath) -> Vec<f64> {
    let parts: Vec<f64> = p.parts.iter().map(|x| x.drop_v.unwrap()).collect();
    let sum: f64 = parts.iter().sum();
    assert!((p.drop_v.unwrap() - sum).abs() < 1e-9, "{p:?}");
    assert!((p.v_pins.unwrap() - (p.v_source - sum)).abs() < 1e-9, "{p:?}");
    parts
}

const UWB: &str = "/UWB communication/VDD_UWB";

/// Issue #4: 3.3 V → copper (4.36 mV) → FB501 (95 mΩ) → copper (3.86 mV) → U501 at 500 mA. Before the fix
/// kisi drew 507.2 mA into FB501 (its I²R as extra input current) and solved VDD_UWB from 3.3 V: 3.2961 V at
/// U501. Over the whole path it is 3.3 − 4.36 − 47.5 − 3.86 mV = 3.2443 V.
#[test]
fn issue_4_ferrite_in_the_path() {
    // track lengths that give the issue's copper drops at 0.5 A (1 mm wide, 35 µm)
    let (l1, l2) = (18.21, 16.16);
    let fb = l1 + 1.0;
    let b = board(
        &["+3V3", UWB],
        &[
            ("J1", 0.0, &[("PI_REG", "+3V3 input")], &[(0.0, 1)]),
            ("FB501", fb, &[("PI_REG", "+3V3 > \"/UWB communication/VDD_UWB\" pass r=0.095")], &[(-1.0, 1), (1.0, 2)]),
            ("U501", fb + 1.0 + l2, &[("PI_LOAD", "\"/UWB communication/VDD_UWB\"=500mA")], &[(0.0, 2)]),
        ],
        &[(0.0, l1, 1), (fb + 1.0, fb + 1.0 + l2, 2)],
    );
    let r = run(&b);
    let fb501 = r.elem("FB501");
    assert_eq!((fb501.i_in, fb501.i_out), (0.5, 0.5));
    assert!((fb501.p_loss - 0.5 * 0.5 * 0.095).abs() < 1e-12);
    // the rail behind it: 3.3 − 47.5 mV in the tree, and solved from the voltage at FB501's input pad
    assert!((r.tree.rails.iter().find(|x| x.net == UWB).unwrap().voltage - 3.2525).abs() < 1e-12);
    let p = r.path("U501");
    assert_eq!((p.source.as_str(), p.v_source), ("J1", 3.3));
    assert_eq!(
        p.parts.iter().map(|x| (x.kind, x.name.as_str())).collect::<Vec<_>>(),
        vec![("copper", "+3V3"), ("pass", "FB501"), ("copper", UWB)]
    );
    let d = check_sum(p);
    assert!((d[0] - 4.36e-3).abs() < 0.05e-3 && (d[2] - 3.86e-3).abs() < 0.05e-3, "{d:?}");
    assert!((d[1] - 47.5e-3).abs() < 1e-12);
    assert!((p.v_pins.unwrap() - 3.2443).abs() < 0.1e-3, "{}", p.v_pins.unwrap());
    let uwb = r.solved.iter().find(|x| x.0.net == UWB).unwrap();
    assert!((uwb.0.voltage - (3.3 - d[0] - d[1])).abs() < 1e-9);
    // the IR-drop result itself: U501's lowest voltage is the path's
    let u501 = uwb.1.as_ref().unwrap().loads.iter().find(|l| l.refdes == "U501").unwrap();
    assert!((u501.v_min.unwrap() - p.v_pins.unwrap()).abs() < 1e-12);
    // power balance stays exact, the ferrite's I²R once
    assert!((r.tree.p_input - r.tree.p_loads - r.tree.p_losses).abs() < 1e-12);
    assert!((r.tree.p_input - 3.3 * 0.5).abs() < 1e-12);
    assert!(r.paths.warnings.is_empty(), "{:?}", r.paths.warnings);
}

/// Two links in parallel (0.1 Ω and 0.3 Ω, 1 A): the rail starts at the mean of the voltages at their input pads,
/// weighted by their currents, minus 75 mV; the path names both and adds up.
#[test]
fn parallel_links_in_the_path() {
    let b = board(
        &["+5V", "VDD"],
        &[
            ("J1", 0.0, &[("PI_REG", "+5V input")], &[(0.0, 1)]),
            ("R1", 21.0, &[("PI_REG", "+5V > VDD pass r=0.1")], &[(-1.0, 1), (19.0, 2)]),
            ("R2", 31.0, &[("PI_REG", "+5V > VDD pass r=0.3")], &[(-1.0, 1), (19.0, 2)]),
            ("U1", 70.0, &[("PI_LOAD", "VDD=1A")], &[(0.0, 2)]),
        ],
        &[(0.0, 30.0, 1), (40.0, 70.0, 2)],
    );
    let r = run(&b);
    assert_eq!((r.elem("R1").i_out, r.elem("R2").i_out), (0.75, 0.25));
    let rail = |n: &str| r.solved.iter().find(|x| x.0.net == n).unwrap();
    // 0.4914 mΩ per mm of track: 20 mm at 1 A, 10 mm more at 0.25 A
    let (v1, v2) = (5.0 - 20.0 * 0.4914e-3, 5.0 - 22.5 * 0.4914e-3);
    let want = 0.75 * v1 + 0.25 * v2 - 0.075;
    let vdd = rail("VDD");
    assert!((vdd.0.voltage - want).abs() < 0.3e-3, "{} {want}", vdd.0.voltage);
    assert_eq!(vdd.0.sources.len(), 2);
    let p = r.path("U1");
    assert_eq!(p.parts[1].name, "R1+R2");
    let d = check_sum(p);
    assert!((d[1] - 0.075).abs() < 1e-12, "{d:?}");
}

/// Issue #4 with the ferrite's resistance in one place: `pass` without r= takes PI_SERIES rdc=, the same
/// 3.2443 V; a `pass r=` wins, two different values are a warning that names both; the ratings.
#[test]
fn pass_resistance_from_pi_series() {
    let (l1, l2) = (18.21, 16.16);
    let fb = l1 + 1.0;
    let mk = |pass: &str, series: &str, i: &str| {
        let reg = format!("+3V3 > \"{UWB}\" pass{pass}");
        let load = format!("\"{UWB}\"={i}");
        board(
            &["+3V3", UWB],
            &[
                ("J1", 0.0, &[("PI_REG", "+3V3 input")], &[(0.0, 1)]),
                ("FB501", fb, &[("PI_REG", reg.as_str()), ("PI_SERIES", series)], &[(-1.0, 1), (1.0, 2)]),
                ("U501", fb + 1.0 + l2, &[("PI_LOAD", load.as_str())], &[(0.0, 2)]),
            ],
            &[(0.0, l1, 1), (fb + 1.0, fb + 1.0 + l2, 2)],
        )
    };
    let r = run(&mk("", "z100=120 rdc=0.095 irated=2A p=0.1W", "500mA"));
    let e = r.elem("FB501");
    assert_eq!((e.r, e.r_from), (0.095, Some("PI_SERIES")));
    assert!((r.path("U501").v_pins.unwrap() - 3.2443).abs() < 0.1e-3);
    // 25 % of the rated current: a note on the bead's impedance, no warning; 23.75 mW of 100 mW
    let st = |r: &Run| r.tree.ratings.iter().map(|x| (x.key, x.status)).collect::<Vec<_>>();
    assert_eq!(st(&r), vec![("irated", "note"), ("p", "ok")]);
    assert!(r.tree.ratings[0].text.contains("not derated") && r.tree.warnings.is_empty());
    assert!((r.tree.ratings[1].value.unwrap() - 0.02375).abs() < 1e-12);
    // overload: warnings
    let r = run(&mk("", "rdc=0.095 irated=0.4A isat=0.6 irms=0.45 p=20mW", "500mA"));
    assert_eq!(st(&r), vec![("irated", "over"), ("isat", "ok"), ("irms", "over"), ("p", "over")]);
    assert_eq!(r.tree.warnings.len(), 3, "{:?}", r.tree.warnings);
    // both values: pass r= wins; the same value is no contradiction
    let r = run(&mk(" r=0.1", "rdc=0.095", "500mA"));
    assert_eq!((r.elem("FB501").r, r.elem("FB501").r_from), (0.1, Some("PI_REG")));
    assert!(
        r.tree.warnings.len() == 1 && r.tree.warnings[0].contains("0.1 Ω") && r.tree.warnings[0].contains("0.095 Ω")
    );
    assert!(run(&mk(" r=95m", "rdc=0.095", "500mA")).tree.warnings.is_empty());
    // an explicit 0 wins too
    let r = run(&mk(" r=0", "rdc=0.095", "500mA"));
    assert_eq!((r.elem("FB501").r, r.tree.warnings.len()), (0.0, 1));
    // no resistance anywhere: 0 Ω as before, a power rating cannot be checked
    let r = run(&mk("", "p=0.1W", "500mA"));
    assert_eq!((r.elem("FB501").r, r.elem("FB501").r_from, st(&r)), (0.0, None, vec![("p", "not checked")]));
}

/// The inductor of a buck (`out=`): its ratings against the output current.
#[test]
fn inductor_ratings() {
    let b = board(
        &["+5V", "SW", "+1V8"],
        &[
            ("J1", 0.0, &[("PI_REG", "+5V input")], &[(0.0, 1)]),
            ("U1", 11.0, &[("PI_REG", "+5V > +1V8 buck 90% 3A ilim=2.5A out=L1")], &[(-1.0, 1), (1.0, 2)]),
            ("L1", 20.0, &[("PI_SERIES", "l=2.2u dcr=30m isat=3.2A irms=1.5A p=0.1W")], &[(-1.0, 2), (1.0, 3)]),
            ("U2", 31.0, &[("PI_LOAD", "+1V8=2A")], &[(0.0, 3)]),
        ],
        &[(0.0, 10.0, 1), (12.0, 19.0, 2), (21.0, 31.0, 3)],
    );
    let r = run(&b);
    let st: Vec<_> = r.tree.ratings.iter().map(|x| (x.refdes.as_str(), x.id.as_str(), x.key, x.status)).collect();
    assert_eq!(
        st,
        vec![
            ("U1", "U1", "ilim", "ok"),
            ("L1", "U1", "isat", "ok"),
            ("L1", "U1", "irms", "over"),
            ("L1", "U1", "p", "over")
        ]
    );
    assert!((r.tree.ratings[3].value.unwrap() - 4.0 * 0.03).abs() < 1e-12);
}

/// Two ferrites in a row: each rail starts at the voltage at the next element's input pad minus its I·R.
#[test]
fn chain_of_two_ferrites() {
    let b = board(
        &["+3V3", "VA", "VB"],
        &[
            ("J1", 0.0, &[("PI_REG", "+3V3 input")], &[(0.0, 1)]),
            ("FB1", 11.0, &[("PI_REG", "+3V3 > VA pass r=0.1")], &[(-1.0, 1), (1.0, 2)]),
            ("U1", 20.0, &[("PI_LOAD", "VA=100mA")], &[(0.0, 2)]),
            ("FB2", 31.0, &[("PI_REG", "VA > VB pass r=0.2")], &[(-1.0, 2), (1.0, 3)]),
            ("U2", 42.0, &[("PI_LOAD", "VB=200mA")], &[(0.0, 3)]),
        ],
        &[(0.0, 10.0, 1), (12.0, 30.0, 2), (32.0, 42.0, 3)],
    );
    let r = run(&b);
    // FB1 carries U1 and FB2: 0.3 A
    assert!((r.elem("FB1").i_in - 0.3).abs() < 1e-12 && (r.elem("FB2").i_in - 0.2).abs() < 1e-12);
    let p = r.path("U2");
    assert_eq!(
        p.parts.iter().map(|x| (x.kind, x.name.as_str())).collect::<Vec<_>>(),
        vec![("copper", "+3V3"), ("pass", "FB1"), ("copper", "VA"), ("pass", "FB2"), ("copper", "VB")]
    );
    let d = check_sum(p);
    assert!((d[1] - 0.03).abs() < 1e-12 && (d[3] - 0.04).abs() < 1e-12);
    assert!(d.iter().all(|x| *x > 0.0));
    // VB starts where FB2's input pad sits minus 40 mV
    let va = r.solved.iter().find(|x| x.0.net == "VA").unwrap().1.as_ref().unwrap();
    let vb = r.solved.iter().find(|x| x.0.net == "VB").unwrap();
    assert!((vb.0.voltage - (pins_v(va, &["FB2".into()]).unwrap() - 0.04)).abs() < 1e-12);
    // U1 on VA: two parts of copper, one ferrite
    assert_eq!(check_sum(r.path("U1")).len(), 3);
    let fb2 = r.paths.elements.iter().find(|e| e.id == "FB2").unwrap();
    assert!((fb2.v_pins.unwrap() - (3.3 - d[0] - d[1] - d[2])).abs() < 1e-9);
}

/// A ferrite feeding an LDO: the LDO's input sees the cascaded voltage (headroom), its output starts the
/// path again; a headroom below zero is a warning. With `dropout=` (at the rated 500 mA, scaled to the
/// 300 mA load) the headroom at the cascaded input voltage gets a verdict.
#[test]
fn ferrite_feeding_an_ldo() {
    let mk = |r_fb: &str, ldo: &str| {
        let ldo = format!("LDO_IN > +3V0 ldo iq=1mA{ldo}");
        let reg = format!("+3V3 > LDO_IN pass r={r_fb}");
        board(
            &["+3V3", "LDO_IN", "+3V0"],
            &[
                ("J1", 0.0, &[("PI_REG", "+3V3 input")], &[(0.0, 1)]),
                ("FB1", 11.0, &[("PI_REG", reg.as_str())], &[(-1.0, 1), (1.0, 2)]),
                ("U2", 21.0, &[("PI_REG", ldo.as_str())], &[(-1.0, 2), (1.0, 3)]),
                ("U3", 32.0, &[("PI_LOAD", "+3V0=300mA")], &[(0.0, 3)]),
            ],
            &[(0.0, 10.0, 1), (12.0, 20.0, 2), (22.0, 32.0, 3)],
        )
    };
    let r = run(&mk("0.5", ""));
    let fb = r.elem("FB1");
    assert!((fb.i_in - 0.301).abs() < 1e-12 && (fb.drop_v.unwrap() - 0.1505).abs() < 1e-12);
    let u2 = r.paths.elements.iter().find(|e| e.id == "U2").unwrap();
    assert_eq!((u2.rail.as_str(), u2.kind.as_str()), ("LDO_IN", "ldo"));
    let cu1 = r.path("U3"); // the LDO starts the path again
    assert_eq!((cu1.source.as_str(), cu1.v_source, cu1.parts.len()), ("U2", 3.0, 1));
    check_sum(cu1);
    let v_in = u2.v_pins.unwrap();
    assert!(v_in < 3.3 - 0.1505 && v_in > 3.3 - 0.1505 - 0.02, "{v_in}");
    assert!((u2.headroom_v.unwrap() - (v_in - 3.0)).abs() < 1e-12);
    assert!(r.paths.warnings.is_empty());
    assert_eq!((u2.verdict, u2.dropout_v, u2.shortfall_v), (Some("no dropout data"), None, None));
    let h = u2.headroom_v.unwrap(); // about 0.14 V
    let ldo = |r: &Run| r.paths.elements.iter().find(|e| e.id == "U2").unwrap().clone();
    // 0.2 V at 500 mA: 0.12 V at 300 mA, enough
    let r = run(&mk("0.5", " 500mA dropout=0.2V"));
    let u2 = ldo(&r);
    assert_eq!((u2.verdict, u2.shortfall_v), (Some("ok"), None));
    assert!((u2.dropout_v.unwrap() - 0.12).abs() < 1e-12 && r.paths.warnings.is_empty());
    // 0.3 V at 500 mA: 0.18 V at 300 mA; the tree's voltages (without copper) do not decide it, the pads do
    let r = run(&mk("0.5", " 500mA dropout=300mV"));
    let u2 = ldo(&r);
    assert_eq!(u2.verdict, Some("too little"));
    assert!((u2.shortfall_v.unwrap() - (0.18 - h)).abs() < 1e-9, "{u2:?}");
    assert!(r.paths.warnings.len() == 1 && r.paths.warnings[0].contains("too little"), "{:?}", r.paths.warnings);
    // without the rated current the dropout is not scaled, and the warning says so
    let r = run(&mk("0.5", " dropout=0.2"));
    assert_eq!((ldo(&r).verdict, ldo(&r).dropout_v), (Some("too little"), Some(0.2)));
    assert!(r.paths.warnings[0].contains("not scaled"));
    // 1 Ω: 0.301 V across the ferrite leaves the LDO below its output
    let r = run(&mk("1", ""));
    let u2 = r.paths.elements.iter().find(|e| e.id == "U2").unwrap();
    assert!(u2.headroom_v.unwrap() < 0.0);
    assert_eq!((u2.verdict, u2.shortfall_v), (Some("too little"), Some(-u2.headroom_v.unwrap())));
    assert!(r.paths.warnings.iter().any(|w| w.starts_with("U2 (LDO)")), "{:?}", r.paths.warnings);
}

/// The inductor's ripple (`fsw=` with PI_SERIES `l=`): peak against `isat=` and the switch's `isw=`, RMS against
/// `irms=` and `p=`. Buck 5 V → 1.8 V: 1.8·(1 − 0.36)/(1 µH · 2 MHz) = 0.576 A; boost 3 V → 5 V: 3·0.4/(1 µH · 1 MHz) = 1.2 A.
#[test]
fn inductor_ripple() {
    let mk = |vin: &str, vout: &str, reg: &str, coil: &str, load: &str| {
        let (i, r, l) = (format!("{vin} input"), format!("{vin} > {vout} {reg}"), format!("VO={load}"));
        board(
            &["VI", "SW", "VO"],
            &[
                ("J1", 0.0, &[("PI_REG", i.as_str())], &[(0.0, 1)]),
                ("U1", 11.0, &[("PI_REG", r.as_str())], &[(-1.0, 1), (1.0, 2)]),
                ("L1", 20.0, &[("PI_SERIES", coil)], &[(-1.0, 2), (1.0, 3)]),
                ("U2", 31.0, &[("PI_LOAD", l.as_str())], &[(0.0, 3)]),
            ],
            &[(0.0, 10.0, 1), (12.0, 19.0, 2), (21.0, 31.0, 3)],
        )
    };
    let get = |r: &Run, k: &str| {
        let x = r.tree.ratings.iter().find(|x| x.key == k).unwrap_or_else(|| panic!("{k}: {:?}", r.tree.warnings));
        (x.value, x.basis, x.status)
    };
    let near = |v: Option<f64>, w: f64| assert!((v.unwrap() - w).abs() < 1e-9, "{v:?} {w}");
    let coil = "l=1u dcr=30m isat=2.2A irms=2.5A p=1W";
    let r = run(&mk("VI@5V", "VO@1.8V", "buck 90% 3A fsw=2MHz isw=2.7A out=L1", coil, "2A"));
    let (v, b, s) = get(&r, "isat"); // 2 A mean is within 2.2 A, the peak is not
    near(v, 2.288);
    assert_eq!((b, s), ("peak", "over"));
    assert!(r.tree.warnings.iter().any(|w| w.contains("L1: a peak of 2.288 A")));
    let (v, b, s) = get(&r, "isw");
    near(v, 2.288);
    assert_eq!((b, s), ("peak", "ok"));
    let rms = (4.0f64 + 0.576 * 0.576 / 12.0).sqrt();
    near(get(&r, "irms").0, rms);
    near(get(&r, "p").0, rms * rms * 0.03);
    // boost: the inductor carries the input current without the quiescent current
    let r = run(&mk("VI@3V", "VO@5V", "boost 100% iq=1mA fsw=1MHz isw=3A in=L1", coil, "2A"));
    let (v, _, s) = get(&r, "isw");
    near(v, 2.0 * 5.0 / 3.0 + 0.6);
    assert_eq!(s, "over");
    // no frequency or no inductance: not checked, unless the mean current alone is too high
    for (reg, coil, miss) in [
        ("buck 90% isw=2.7A out=L1", "l=1u", "fsw="),
        ("buck 90% isw=2.7A fsw=2M out=L1", "r=30m", "PI_SERIES l="),
        ("buck 90% isw=2.7A fsw=2M", "l=1u", "out= (the inductor)"),
    ] {
        let r = run(&mk("VI@5V", "VO@1.8V", reg, coil, "2A"));
        assert_eq!(get(&r, "isw"), (None, "dc", "not checked"));
        assert!(r.tree.ratings.iter().any(|x| x.text.contains(miss)), "{miss}");
    }
    let r = run(&mk("VI@5V", "VO@1.8V", "buck 90% isw=1.5A out=L1", "l=1u", "2A"));
    assert_eq!((get(&r, "isw").0, get(&r, "isw").2), (Some(2.0), "over"));
    // the converter's side: a buck from below, a boost from above
    let side = |r: &Run| r.paths.warnings.iter().any(|w| w.contains("cannot regulate this"));
    assert!(!side(&run(&mk("VI@5V", "VO@1.8V", "buck", "l=1u", "2A"))));
    assert!(side(&run(&mk("VI@3V", "VO@3.3V", "buck", "l=1u", "2A"))));
    assert!(side(&run(&mk("VI@5V", "VO@3.3V", "boost", "l=1u", "2A"))));
    assert!(!side(&run(&mk("VI@3V", "VO@5V", "boost", "l=1u", "2A"))));
}

/// A part in two channels is judged in each; the inductor of an inverter is not "ok" on its output current alone;
/// an LDO that would change the sign gets no headroom verdict.
#[test]
fn ratings_per_channel_and_inverter() {
    let mk = |reg: &str, load: &str| {
        board(
            &["+5V", "VA", "VB"],
            &[
                ("J1", 0.0, &[("PI_REG", "+5V input")], &[(0.0, 1)]),
                ("RN1", 11.0, &[("PI_REG", reg), ("PI_SERIES", "irated=1A isat=1.2A")], &[(-1.0, 1), (1.0, 2)]),
                ("L1", 20.0, &[("PI_SERIES", "l=10u dcr=50m isat=1.2A")], &[(-1.0, 2), (1.0, 3)]),
                ("U2", 31.0, &[("PI_LOAD", load)], &[(0.0, 2), (0.5, 3)]),
            ],
            &[(0.0, 10.0, 1), (12.0, 19.0, 2), (21.0, 31.0, 3)],
        )
    };
    let r = run(&mk("+5V > VA pass r=0.01; +5V > VB pass r=0.01", "VA=0.1A, VB=3A"));
    let st: Vec<_> = r.tree.ratings.iter().filter(|x| x.key == "irated").map(|x| (x.id.as_str(), x.status)).collect();
    assert_eq!(st, vec![("RN1.1", "ok"), ("RN1.2", "over")]);
    let inv = |i: &str| run(&mk("+5V > VB@-12V inverter 85% out=L1", i));
    let isat = |r: &Run| r.tree.ratings.iter().find(|x| x.refdes == "L1").map(|x| (x.status, x.text.clone())).unwrap();
    let (s, t) = isat(&inv("VB=1A"));
    assert!(s == "not checked" && t.contains("carries more"), "{t}");
    assert_eq!(isat(&inv("VB=1.5A")).0, "over"); // already the output current is too high
    let r = run(&mk("+5V > VA@-3.3V ldo 1A dropout=0.3V", "VA=0.5A"));
    let e = r.paths.elements.iter().find(|e| e.kind == "ldo").unwrap();
    assert!(e.headroom_v.is_none() && e.verdict.is_none());
    assert!(r.paths.warnings.iter().any(|w| w.contains("different signs")));
}
