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
    let paths = paths(&tree, &|n| solved.iter().find(|x| x.0.net == n).and_then(|x| x.1.as_ref().ok()), &[]);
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

/// Resistance of the tracks here (Ω per mm: 1 mm wide, 35 µm).
const RT: f64 = 1.72e-8 / 35e-6 / 1e-3 * 1e-3;

fn sources(r: &Run, net: &str) -> Vec<(String, f64, f64, f64)> {
    let x = r.solved.iter().find(|x| x.0.net == net).unwrap().1.as_ref().unwrap();
    x.sources.iter().map(|s| (s.refdes.clone(), s.current, s.tree_a.unwrap(), s.v.unwrap())).collect()
}

/// Two links in parallel (0.1 Ω and 0.3 Ω, 1 A) between two tracks: the copper before and after them is in the two
/// branches too; the path names both and adds up.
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
    // the tree goes by the links alone
    assert_eq!((r.elem("R1").i_out, r.elem("R2").i_out), (0.75, 0.25));
    // R1 and 10 mm of VDD, 10 mm of +5V and R2: one current divider (the tracks reach to the pads' middles, their
    // spreading is left out here)
    let i1 = (0.3 + 10.0 * RT) / (0.4 + 20.0 * RT);
    let s = sources(&r, "VDD");
    assert!(
        (s[0].1 - i1).abs() < 1e-3 && (s[0].1 + s[1].1 - 1.0).abs() < 1e-6 && (s[0].2 - 0.75).abs() < 1e-9,
        "{s:?} {i1}"
    );
    let p = r.path("U1");
    let want = 5.0 - 20.0 * RT - i1 * (0.1 + 10.0 * RT) - 20.0 * RT;
    assert!((p.v_pins.unwrap() - want).abs() < 1e-3, "{} {want}", p.v_pins.unwrap());
    assert_eq!(p.parts[1].name, "R1+R2");
    check_sum(p);
}

/// Two 0.1 Ω links 80 mm apart with the load beside one of them: the copper between them is in the far one's branch.
/// Links alone would share 1 A and 1 A; by hand it is 1.156 A and 0.844 A.
#[test]
fn links_apart_share_with_the_copper() {
    let run_v = |rail: &str, r: &str| {
        let (input, link) = (format!("{rail} input"), format!("{rail} > VX pass r={r}"));
        run(&board(
            &[rail, "VX"],
            &[
                ("J1", 5.0, &[("PI_REG", input.as_str())], &[(0.0, 1)]),
                ("R1", 5.0, &[("PI_REG", link.as_str())], &[(0.0, 1), (5.0, 2)]),
                ("R2", 5.0, &[("PI_REG", link.as_str())], &[(0.0, 1), (85.0, 2)]),
                ("U5", 12.0, &[("PI_LOAD", "VX=2A")], &[(0.0, 2)]),
            ],
            &[(10.0, 90.0, 2)],
        ))
    };
    let rc = 80.0 * RT;
    for (rail, sign) in [("+5V", 1.0), ("-5V", -1.0)] {
        let r = run_v(rail, "0.1");
        // both links start at the connector; from R1's pad to the load 2 mm, from R2's 78 mm
        let i1 = 2.0 * (0.1 + 78.0 * RT) / (0.2 + rc);
        assert!((i1 - 1.156).abs() < 1e-3);
        let s = sources(&r, "VX");
        assert!((s[0].1 - i1).abs() < 4e-3 && (s[1].1 - (2.0 - i1)).abs() < 4e-3, "{s:?}");
        assert!((s[0].3 * sign - (5.0 - 0.1 * i1)).abs() < 0.5e-3, "{s:?}");
        assert!((r.path("U5").v_pins.unwrap() * sign - (5.0 - (0.1 + 2.0 * RT) * i1)).abs() < 1e-3);
        let vx = r.solved.iter().find(|x| x.0.net == "VX").unwrap();
        let x = vx.1.as_ref().unwrap();
        // I²R of both tracks
        let loss = i1 * i1 * 2.0 * RT + (2.0 - i1) * (2.0 - i1) * 78.0 * RT;
        assert!((x.power_loss_w - loss).abs() < 0.05 * loss, "{} {loss}", x.power_loss_w);
        assert!(x.split_note.contains("R1 1.1") && x.split_note.contains("R1 1.000 A"), "{}", x.split_note);
        assert_eq!(vx.0.voltage, x.voltage);
        check_sum_signed(r.path("U5"), sign);
    }
    // without a resistance the copper alone shares: the load's 2 mm against 78 mm
    let s = sources(&run_v("+5V", "0"), "VX");
    assert!(s[0].1 > 1.85 && (s[0].1 + s[1].1 - 2.0).abs() < 1e-6, "{s:?}");
}

/// `check_sum` for a rail of either sign.
fn check_sum_signed(p: &LoadPath, sign: f64) {
    let sum: f64 = p.parts.iter().map(|x| x.drop_v.unwrap()).sum();
    assert!(
        (p.drop_v.unwrap() - sum).abs() < 1e-9 && (p.v_pins.unwrap() - sign * (p.v_source.abs() - sum)).abs() < 1e-9,
        "{p:?}"
    );
}

/// Two bucks of 3 A and 1 A at the ends of a track, 2 A in the middle: they give 1.5 A and 0.5 A as in the tree, so the
/// drop on U1's side is 1.5 A · 40 mm, and U2's output stands below 1.8 V. On two pieces of copper each feeds its own.
#[test]
fn regulators_keep_their_shares() {
    let mk = |gap: bool| {
        let tracks: &[(f64, f64, usize)] =
            if gap { &[(0.0, 9.0, 1), (11.0, 51.0, 2)] } else { &[(0.0, 9.0, 1), (11.0, 91.0, 2)] };
        run(&board(
            &["+5V", "+1V8"],
            &[
                ("J1", 0.0, &[("PI_REG", "+5V input")], &[(0.0, 1)]),
                ("U1", 10.0, &[("PI_REG", "+5V > +1V8 buck 90% 3A")], &[(-1.0, 1), (1.0, 2)]),
                ("U2", 5.0, &[("PI_REG", "+5V > +1V8 buck 90% 1A")], &[(0.0, 1), (86.0, 2)]),
                ("U5", 51.0, &[("PI_LOAD", "+1V8=2A")], &[(0.0, 2)]),
            ],
            tracks,
        ))
    };
    let r = mk(false);
    let s = sources(&r, "+1V8");
    let drop = |i: f64| i * 40.0 * RT;
    assert!((s[0].1 - 1.5).abs() < 1e-9 && (s[1].1 - 0.5).abs() < 1e-9, "{s:?}");
    assert_eq!((r.elem("U1").i_out, r.elem("U2").i_out), (1.5, 0.5));
    let v = r.path("U5").v_pins.unwrap();
    assert!((1.8 - v - drop(1.5)).abs() < 0.6e-3, "{v}");
    assert!(s[0].3 == 1.8 && (s[1].3 - v - drop(0.5)).abs() < 0.6e-3, "{s:?}");
    let x = r.solved.iter().find(|x| x.0.net == "+1V8").unwrap().1.as_ref().unwrap();
    assert!(x.voltage == 1.8 && x.split_note.is_empty(), "{}", x.split_note);
    let loss = (1.5 * 1.5 + 0.5 * 0.5) * 40.0 * RT;
    assert!((x.power_loss_w - loss).abs() < 0.03 * loss);
    check_sum(r.path("U5"));
    let r = mk(true);
    let x = r.solved.iter().find(|x| x.0.net == "+1V8").unwrap().1.as_ref().unwrap();
    assert!((x.sources[0].current - 2.0).abs() < 1e-6 && x.warnings.iter().any(|w| w.contains("no copper joins")));
}

/// Unlike sources named together (5 V and 4.95 V through 0.1 Ω each, 60 mm apart, 1.5 A beside the second): voltages
/// behind resistances, with the copper between them; and one more link before them on the first one's side.
#[test]
fn unlike_sources_with_copper() {
    let b = board(
        &["VIN", "VBUS", "VBAT", "VSYS"],
        &[
            ("J1", 0.0, &[("PI_REG", "VIN@5V input")], &[(0.0, 1)]),
            ("F1", 0.0, &[("PI_REG", "VIN > VBUS pass r=0.05")], &[(0.0, 1), (10.0, 2)]),
            ("J2", 90.0, &[("PI_REG", "VBAT@4.95V input")], &[(0.0, 3)]),
            ("D1", 20.0, &[("PI_REG", "VBUS > VSYS pass r=0.1")], &[(0.0, 2), (2.0, 4)]),
            ("D2", 82.0, &[("PI_REG", "VBAT > VSYS pass r=0.1")], &[(8.0, 3), (0.0, 4)]),
            ("U1", 82.0, &[("PI_LOAD", "VSYS=1.5A")], &[(0.0, 4)]),
        ],
        &[(10.0, 20.0, 2), (22.0, 82.0, 4)],
    );
    let (spec, _) = tree_from_fields(&b).unwrap();
    let pick = crate::supply::SupplyPick { rail: "VSYS".into(), source: "D1+D2".into(), by: "command line".into() };
    let tree = crate::tree::solve_tree_with(&spec, Some(&b), &[pick]).unwrap();
    let solved = solve_rails(&b, Some(&tree), &tree.setups, &PiParams::default());
    let paths = paths(&tree, &|n| solved.iter().find(|x| x.0.net == n).and_then(|x| x.1.as_ref().ok()), &[]);
    let r = Run { tree, solved, paths };
    // F1, 10 mm, D1 and 60 mm on the one side, D2 on the other
    let (r1, r2) = (0.15 + 70.0 * RT, 0.1);
    let v = (5.0 / r1 + 4.95 / r2 - 1.5) / (1.0 / r1 + 1.0 / r2);
    let s = sources(&r, "VSYS");
    assert!((s[0].1 - (5.0 - v) / r1).abs() < 4e-3 && (s[1].1 - (4.95 - v) / r2).abs() < 4e-3, "{s:?} {v}");
    assert!((r.path("U1").v_pins.unwrap() - v).abs() < 0.5e-3);
    // the tree has no copper: 5 V behind 150 mΩ against 4.95 V behind 100 mΩ
    let v0 = (5.0 / 0.15 + 4.95 / 0.1 - 1.5) / (1.0 / 0.15 + 1.0 / 0.1);
    assert!((s[0].2 - (5.0 - v0) / 0.15).abs() < 1e-9 && (s[0].2 - s[0].1) > 0.05, "{s:?}");
    check_sum(r.path("U1"));
}

/// What the ground adds counts from the regulator's own ground pads. An LDO 94 mm from the connector and 6 mm before its
/// load: 11 mm of track, not 106; and a negative rail, whose return lowers the ground at the load.
#[test]
fn drop_with_the_ground_between() {
    // the parts stand along y = 0; their ground pads take the same track as a net of its own
    let mk = |rails: [&str; 3], reg: &str, x: [f64; 2], load: &str| {
        let input = format!("{} input", rails[0]);
        let b = board(
            &[rails[0], rails[1], rails[2]],
            &[
                ("J1", 0.0, &[("PI_REG", input.as_str())], &[(0.0, 1), (0.0, 3)]),
                ("U1", x[0], &[("PI_REG", reg)], &[(-1.0, 1), (1.0, 2), (0.0, 3)]),
                ("U5", x[1], &[("PI_LOAD", load)], &[(0.0, 2), (0.0, 3)]),
            ],
            &[(0.0, x[0] - 1.0, 1), (x[0] + 1.0, x[1], 2), (0.0, x[1], 3)],
        );
        let (spec, _) = tree_from_fields(&b).unwrap();
        let tree = solve_tree(&spec, Some(&b)).unwrap();
        let mut res: Vec<PiResult> = solve_rails(&b, Some(&tree), &tree.setups, &PiParams::default())
            .into_iter()
            .map(|x| x.1.unwrap())
            .collect();
        let (gs, w) = crate::losses::ground_setups(&b, &tree);
        assert!(gs.len() == 1 && w.is_empty(), "{w:?}");
        res.push(crate::pi::solve_rail(&b, &gs[0], &PiParams::default()).unwrap());
        let g: Vec<&PiResult> = res.iter().filter(|r| r.ground).collect();
        (paths(&tree, &|n| res.iter().find(|r| r.net == n), &g), g[0].max_drop_mv.unwrap())
    };
    let near = |a: Option<f64>, b: f64| assert!((a.unwrap() - b).abs() < 0.8e-3, "{a:?} {b}");
    let (p, max) = mk(["+5V", "+3V3", "GND"], "+5V > +3V3 ldo", [100.0, 106.0], "+3V3=1A");
    near(p.loads[0].drop_v, 5.0 * RT);
    near(p.loads[0].drop_gnd_v, 11.0 * RT);
    // the LDO's own input against the connector: there and back; the offset at the load is as before
    near(p.elements[0].drop_gnd_v, (99.0 + 100.0) * RT);
    near(Some(max * 1e-3), 106.0 * RT);
    // −5 V at 0.5 A, 80 mm from the inverter: 79 mm of rail and 80 mm of ground
    let (p, _) = mk(["+5V", "-5V", "GND"], "+5V > -5V inverter 100%", [10.0, 90.0], "-5V=0.5A");
    near(p.loads[0].drop_v, 0.5 * 79.0 * RT);
    near(p.loads[0].drop_gnd_v, 0.5 * (79.0 + 80.0) * RT);
}

/// A link only delivers: one whose voltage lies below its pads gives nothing, the other all.
#[test]
fn a_link_blocks() {
    let b = board(
        &["VX"],
        &[("R1", 0.0, &[], &[(0.0, 1)]), ("R2", 40.0, &[], &[(0.0, 1)]), ("U1", 20.0, &[], &[(0.0, 1)])],
        &[(0.0, 40.0, 1)],
    );
    let src = |r: &str| crate::pi::SourceSpec { refdes: r.into(), ..Default::default() };
    let s = RailSetup {
        net: "VX".into(),
        voltage: 5.0,
        sources: vec![src("R1"), src("R2")],
        loads: vec![crate::pi::LoadSpec { refdes: "U1".into(), current: 1.0, ..Default::default() }],
        feed: Some(Feed::Links { v: vec![5.0, 4.8], z: vec![vec![0.1, 0.0], vec![0.0, 0.1]] }),
        ..Default::default()
    };
    let r = crate::pi::solve_rail(&b, &s, &PiParams::default()).unwrap();
    let i: Vec<f64> = r.sources.iter().map(|s| s.current).collect();
    assert!((i[0] - 1.0).abs() < 1e-6 && i[1] == 0.0, "{i:?}");
    assert!((r.voltage - 4.9).abs() < 1e-6 && (r.loads[0].v_min.unwrap() - (4.9 - 20.0 * RT)).abs() < 1e-3);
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
    assert!(r.tree.ratings[0].text.contains("derates it by kisi's curve (estimate)") && r.tree.warnings.is_empty());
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
    // the coil's own limit against the same current, without iq
    near(get(&r, "isat").0, v.unwrap());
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
