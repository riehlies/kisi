//! Shared and switched supplies against hand calculations.

use super::*;
use crate::tree::{read_reg_entry, solve_tree_with, ElemFlow, LoadDef, RailV, TreeResult, TreeSpec};

/// A tree from PI_REG entries (refdes, entry) and loads (net, A or W).
fn tree(regs: &[(&str, &str)], loads: &[(&str, f64, char)]) -> TreeSpec {
    let mut s = TreeSpec::default();
    let add = |s: &mut TreeSpec, n: &str, v: Option<f64>| match s.rails.iter_mut().find(|r| r.net == n) {
        Some(r) if r.voltage == 0.0 => r.voltage = v.unwrap_or(0.0),
        Some(_) => {}
        None => s.rails.push(RailV { net: n.into(), voltage: v.unwrap_or(0.0), ..Default::default() }),
    };
    for (r, e) in regs {
        let (el, vs, bad) = read_reg_entry(r, "", e).unwrap();
        assert!(bad.is_empty(), "{bad:?}");
        for n in el.from.iter().chain([&el.to]) {
            let v = vs.iter().find(|x| x.0 == *n).map(|x| x.1).or_else(|| crate::pi::voltage_from_name(n));
            add(&mut s, n, v);
        }
        s.elements.push(el);
    }
    for (i, (n, x, u)) in loads.iter().enumerate() {
        let power = (*u == 'W').then_some(*x);
        s.loads.push(LoadDef { refdes: format!("L{i}"), net: n.to_string(), current: *x, power, ..Default::default() });
    }
    s
}

fn pick(rail: &str, source: &str) -> SupplyPick {
    SupplyPick { rail: rail.into(), source: source.into(), by: "command line".into() }
}

fn solve(s: &TreeSpec, p: &[SupplyPick]) -> TreeResult {
    let r = solve_tree_with(s, None, p).unwrap();
    // input = loads + losses, whatever feeds
    assert!((r.p_input - r.p_loads - r.p_losses).abs() < 1e-9, "{} {} {}", r.p_input, r.p_loads, r.p_losses);
    assert!(r.elements.iter().all(|e| (e.p_in - e.p_out - e.p_loss).abs() < 1e-9), "{:?}", r.elements);
    r
}

fn el<'a>(r: &'a TreeResult, id: &str) -> &'a ElemFlow {
    r.elements.iter().find(|e| e.id == id).unwrap()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// A voltage that a pass element only carried over is none that somebody gave: with VBAT chosen, VA behind VSYS is
/// 3.7 V, no contradiction to "5 V given". One in the name is.
#[test]
fn carried_voltages_are_not_given() {
    let mk = |out: &str| {
        let nets = ["VBUS", "VBAT", "VSYS", out];
        let part = |r: &str, v: &str, on: [usize; 2]| {
            let pad = |k: usize| {
                format!(
                    r#"(pad "{k}" smd rect (at {k} 0) (size 1 1) (layers "F.Cu") (net {} "{}"))"#,
                    on[k] + 1,
                    nets[on[k]]
                )
            };
            format!(
                r#"(footprint "R" (layer "F.Cu") (at 0 0) (property "Reference" "{r}") (property "PI_REG" "{v}") {} {})"#,
                pad(0),
                pad(1)
            )
        };
        let list: String = nets.iter().enumerate().map(|(i, n)| format!("(net {} \"{n}\")", i + 1)).collect();
        let parts = [
            part("J1", "VBUS@5V input", [0, 0]),
            part("J2", "VBAT@3.7V input", [1, 1]),
            part("D1", "VBUS > VSYS pass r=0", [0, 2]),
            part("D2", "VBAT > VSYS pass r=0", [1, 2]),
            part("FB1", &format!("VSYS > {out} pass r=0"), [2, 3]),
        ];
        let b = crate::load_pcb(&format!(
            r#"(kicad_pcb (version 20241229) (generator "pcbnew") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) (net 0 "") {list} {})"#,
            parts.join(" ")
        ))
        .unwrap();
        let (s, w) = crate::tree::tree_from_fields(&b).unwrap();
        assert!(w.is_empty(), "{w:?}");
        let r = solve_tree_with(&s, Some(&b), &[pick("VSYS", "D2")]).unwrap();
        assert!(r.rails.iter().all(|r| r.net == "VBUS" || near(r.voltage, 3.7)), "{:?}", r.rails);
        r.warnings.iter().filter(|w| w.contains("V given")).count()
    };
    assert_eq!((mk("VA"), mk("VA_5V")), (0, 1));
}

#[test]
fn parallel_links_share_by_conductance() {
    let s = tree(
        &[("J1", "+5V input"), ("R1", "+5V > VDD pass r=0.1"), ("R2", "+5V > VDD pass r=0.3")],
        &[("VDD", 1.0, 'A')],
    );
    let r = solve(&s, &[]);
    assert!(r.warnings.is_empty() && r.supply.is_empty(), "{:?}", r.warnings);
    // 0.1 Ω ∥ 0.3 Ω = 75 mΩ: 0.75 A and 0.25 A, 4.925 V, 56.25 mW and 18.75 mW
    let (a, b) = (el(&r, "R1"), el(&r, "R2"));
    assert!(near(a.i_out, 0.75) && near(b.i_out, 0.25) && near(a.v_out, 4.925), "{a:?} {b:?}");
    assert!(near(a.p_loss, 0.05625) && near(b.p_loss, 0.01875) && near(r.p_input, 5.0));
    assert!(near(a.drop_v.unwrap(), 0.075) && near(b.drop_v.unwrap(), 0.075));
    assert!(a.share_note == "by conductance" && !a.share_estimate && near(a.share.unwrap(), 0.75));
    assert_eq!(r.rails.iter().find(|x| x.net == "VDD").unwrap().feeds, ["R1", "R2"]);
    assert_eq!(r.setups.iter().find(|x| x.net == "VDD").unwrap().sources.len(), 2);
    // no resistance known: equally, an estimate
    let s = tree(
        &[("J1", "+5V input"), ("R1", "+5V > VDD pass"), ("R2", "+5V > VDD pass"), ("R3", "+5V > VDD pass")],
        &[("VDD", 3.0, 'A')],
    );
    let r = solve(&s, &[]);
    assert!(near(el(&r, "R3").i_out, 1.0) && el(&r, "R3").share_estimate);
    assert!(r.warnings.len() == 1 && r.warnings[0].contains("without a resistance"), "{:?}", r.warnings);
}

/// A converter behind two links draws more at the lower voltage: 12 V − I·0.25 Ω, 10 W / 0.9.
#[test]
fn converter_behind_parallel_links() {
    let s = tree(
        &[
            ("J1", "+12V input"),
            ("R1", "+12V > VIN pass r=0.5"),
            ("R2", "+12V > VIN pass r=0.5"),
            ("U1", "VIN > +5V buck 90%"),
        ],
        &[("+5V", 2.0, 'A')],
    );
    let r = solve(&s, &[]);
    let i = (12.0 - (144.0f64 - 10.0 / 0.9).sqrt()) / 0.5;
    assert!(near(el(&r, "J1").i_out, i) && near(el(&r, "U1").v_in, 12.0 - 0.25 * i), "{i}");
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
}

#[test]
fn equal_regulators_share_by_rated_current() {
    let regs = |a: &str, b: &str| {
        let (a, b) = (format!("+12V > +1V0 buck 90% {a}"), format!("+12V > +1V0 buck 90% {b}"));
        tree(&[("J1", "+12V input"), ("U1", &a), ("U2", &b)], &[("+1V0", 8.0, 'A')])
    };
    let r = solve(&regs("6A", "3A"), &[]);
    let (a, b) = (el(&r, "U1"), el(&r, "U2"));
    assert!(near(a.i_out, 16.0 / 3.0) && near(b.i_out, 8.0 / 3.0) && !a.overload && !b.overload);
    assert!(a.share_estimate && a.share_note == "by rated current" && r.warnings.is_empty(), "{:?}", r.warnings);
    // 8 W / 0.9, not twice
    assert!(near(r.p_input, 8.0 / 0.9) && near(a.i_in, 16.0 / 3.0 / 0.9 / 12.0));
    // together not enough: both are over
    let r = solve(&regs("4A", "3A"), &[]);
    assert!(el(&r, "U1").overload && el(&r, "U2").overload);
    let r = solve(&regs("6A", ""), &[]);
    assert!(near(el(&r, "U2").i_out, 4.0) && el(&r, "U2").share_note == "equally");
    // another output voltage: an alternative, not a partner
    let s = tree(
        &[("J1", "+12V input"), ("U1", "+12V > VX@5V buck 90% 5A"), ("U2", "+12V > VX@3.3V buck 90% 5A")],
        &[("VX", 1.0, 'A')],
    );
    let r = solve(&s, &[]);
    assert!(el(&r, "U2").off && near(r.p_input, 5.0 / 0.9) && r.supply.len() == 1);
    let r = solve(&s, &[pick("VX", "U2")]);
    assert!(el(&r, "U1").off && near(r.p_input, 3.3 / 0.9), "{}", r.p_input);
}

/// USB or battery through diodes (the review's t2: 9 W in, 3.9 W out before).
#[test]
fn alternative_sources_are_switched() {
    let regs = [
        ("J1", "VBUS@5V input"),
        ("BT1", "VBAT@4V input"),
        ("D1", "VBUS > VSYS pass r=0.1"),
        ("D2", "VBAT > VSYS pass r=0.1"),
    ];
    let s = tree(&regs, &[("VSYS", 1.0, 'A')]);
    // no choice: the highest voltage, said
    let r = solve(&s, &[]);
    let (d1, d2) = (el(&r, "D1"), el(&r, "D2"));
    assert!(near(d1.i_out, 1.0) && near(d1.p_loss, 0.1) && near(d1.v_out, 4.9) && near(r.p_input, 5.0));
    assert!(d2.off && d2.i_in == 0.0 && d2.p_loss == 0.0 && el(&r, "BT1").i_out == 0.0);
    assert_eq!(r.warnings.len(), 1, "{:?}", r.warnings);
    for w in
        ["VSYS has 2 alternative sources", "D1 (pass from VBUS, 5 V)", "D2 (pass from VBAT, 4 V)", "--supply VSYS=D2"]
    {
        assert!(r.warnings[0].contains(w), "{w}: {}", r.warnings[0]);
    }
    let y = &r.supply[0];
    assert_eq!(
        (y.rail.as_str(), y.active.as_str(), y.chosen_by.as_deref(), y.alternatives.len()),
        ("VSYS", "D1", None, 2)
    );
    // only the source in use is a source of the IR drop, only it loads its rail
    let setup = |r: &TreeResult, n: &str| r.setups.iter().find(|x| x.net == n).cloned();
    assert_eq!(setup(&r, "VSYS").unwrap().sources.iter().map(|x| x.refdes.clone()).collect::<Vec<_>>(), ["D1"]);
    assert!(setup(&r, "VBAT").is_none(), "nothing draws from VBAT");
    // the battery
    let r = solve(&s, &[pick("VSYS", "D2")]);
    assert!(r.warnings.is_empty() && el(&r, "D1").off && near(r.p_input, 4.0) && near(el(&r, "D2").v_out, 3.9));
    assert_eq!(r.supply[0].chosen_by.as_deref(), Some("command line"));
    // a later choice wins; an unknown element and an unknown rail are named, the default stands
    let r = solve(&s, &[pick("VSYS", "D2"), pick("VSYS", "D1")]);
    assert!(near(r.p_input, 5.0) && r.warnings.is_empty());
    let r = solve(&s, &[pick("VSYS", "D9"), pick("VX", "D1")]);
    assert!(near(r.p_input, 5.0) && r.warnings.len() == 3, "{:?}", r.warnings);
    assert!(r.warnings[0].contains("no element feeds this rail") && r.warnings[1].contains("D9 does not feed"));
    // both: the battery's 4 V is below the rail (4.9 V) and gives nothing – as with D1 alone, and said
    let r = solve(&s, &[pick("VSYS", "D1+D2")]);
    let (d1, d2) = (el(&r, "D1"), el(&r, "D2"));
    assert!(near(d1.i_out, 1.0) && d1.share_estimate && near(d1.v_out, 4.9) && near(d1.p_loss, 0.1));
    assert!(near(r.p_input, 5.0) && d2.share == Some(0.0) && !d2.off && d2.p_loss == 0.0);
    assert!(r.warnings.len() == 1 && r.warnings[0].contains("D2 cannot reach this voltage"), "{:?}", r.warnings);
    let v = setup(&r, "VSYS").unwrap();
    assert_eq!((v.sources.len(), v.off.as_slice()), (1, ["D2".to_string()].as_slice()));
    assert_eq!((r.supply[0].active.as_str(), r.supply[0].alternatives.len()), ("D1+D2", 3));
    // a load given as a power draws more from the lower voltage
    let s = tree(&regs, &[("VSYS", 2.0, 'W')]);
    assert!(near(solve(&s, &[]).loads[0].current, 0.4) && near(solve(&s, &[pick("VSYS", "D2")]).loads[0].current, 0.5));
}

/// Different kinds, inputs on the rail itself, equal voltages, a regulator's quiescent current, a chain of choices.
#[test]
fn choices_of_other_kinds() {
    let s = tree(
        &[
            ("J1", "+12V input"),
            ("U1", "+12V > +3V3 ldo iq=5mA"),
            ("U2", "+12V > +3V3 buck 90% iq=1mA"),
            ("J2", "+3V3 input"),
        ],
        &[("+3V3", 1.0, 'A')],
    );
    // equal voltages: the first
    let r = solve(&s, &[]);
    assert!(near(r.p_input, 12.0 * 1.005) && el(&r, "U2").off && el(&r, "J2").off, "{}", r.p_input);
    // the LDO's quiescent current goes with it
    let r = solve(&s, &[pick("+3V3", "U2")]);
    assert!(near(r.p_input, 3.3 / 0.9 + 0.012), "{}", r.p_input);
    let r = solve(&s, &[pick("+3V3", "J2")]);
    assert!(near(r.p_input, 3.3) && el(&r, "J1").i_out == 0.0);
    // the default of the second switch follows the choice of the first
    let s = tree(
        &[
            ("J1", "VA@9V input"),
            ("J2", "VB@5V input"),
            ("J3", "VC@7V input"),
            ("D1", "VA > V1 pass"),
            ("D2", "VB > V1 pass"),
            ("D3", "V1 > V2 pass"),
            ("D4", "VC > V2 pass"),
        ],
        &[("V2", 1.0, 'A')],
    );
    assert!(near(solve(&s, &[]).p_input, 9.0));
    let r = solve(&s, &[pick("V1", "D2")]);
    assert!(near(r.p_input, 7.0) && el(&r, "D3").off && el(&r, "D2").i_out == 0.0 && !el(&r, "D2").off);
}

#[test]
fn choice_texts() {
    assert_eq!(parse_pick("VSYS=D1").unwrap(), ("VSYS".into(), "D1".into()));
    assert_eq!(parse_pick("\"/P/V=1\"=D1+D2").unwrap(), ("/P/V=1".into(), "D1+D2".into()));
    assert!(["VSYS", "=D1", "VSYS=", ""].iter().all(|t| parse_pick(t).is_err()));
    assert_eq!(pick_text("VSYS", "D1"), "VSYS=D1");
    assert_eq!(pick_text("USB 5V", "D1"), "'USB 5V=D1'");
}

/// Unlike sources together: Σ (Vi − V)/Ri = I over the ones above the rail.
#[test]
fn unlike_sources_together() {
    let ok = |src: &[(f64, f64)], i: f64, a: &[f64], v: f64| {
        let (s, x) = share_by_voltage(src, i);
        assert!(near(x, v) && s.iter().zip(a).all(|(s, a)| near(s * i, *a)), "{src:?} {i}: {s:?} {x}");
    };
    // 5.0 and 4.9 V behind 0.1 Ω: 2 A → 4.85 V, 1.5 and 0.5 A; 1 A → the second just does not conduct
    ok(&[(5.0, 0.1), (4.9, 0.1)], 2.0, &[1.5, 0.5], 4.85);
    ok(&[(4.9, 0.1), (5.0, 0.1)], 1.0, &[0.0, 1.0], 4.9);
    // equal voltages: by conductance
    ok(&[(5.0, 0.1), (5.0, 0.3)], 2.0, &[1.5, 0.5], 4.85);
    // a stiff 4.9 V holds the rail, 5.0 V behind 0.1 Ω gives 1 A of 3; above it the stiff one is idle
    ok(&[(5.0, 0.1), (4.9, 0.0)], 3.0, &[1.0, 2.0], 4.9);
    ok(&[(5.0, 0.1), (4.9, 0.0)], 0.5, &[0.5, 0.0], 4.95);
    ok(&[(3.3, 0.0), (3.3, 0.0), (3.2, 0.0)], 2.0, &[1.0, 1.0, 0.0], 3.3);
    assert_eq!(share_by_voltage(&[(4.0, 0.1), (5.0, 0.1)], 0.0), (vec![0.0, 1.0], 5.0));

    // in a tree: two supplies through a cable (0.4 Ω, 0.2 Ω) and a switch (0.1 Ω), a converter as load
    let s = tree(
        &[
            ("J1", "VBUS@5V input"),
            ("J2", "VAUX@4.9V input"),
            ("R1", "VBUS > VB pass r=0.4"),
            ("R2", "VAUX > VA pass r=0.2"),
            ("D1", "VB > VSYS pass r=0.1"),
            ("D2", "VA > VSYS pass r=0.1"),
            ("U1", "VSYS > +3V3 buck 90%"),
        ],
        &[("+3V3", 1.8, 'A'), ("VA", 0.3, 'A')],
    );
    let r = solve(&s, &[pick("VSYS", "D1+D2")]);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let (a, b) = (el(&r, "D1"), el(&r, "D2"));
    // VAUX's branch also feeds 0.3 A at VA: 4.9 − 0.06 V behind 0.3 Ω; I = 6.6 W / V; by bisection
    let i_at = |v: f64| (5.0 - v) / 0.5 + (4.84 - v) / 0.3;
    let (mut lo, mut hi) = (3.0, 4.8);
    for _ in 0..200 {
        let v = 0.5 * (lo + hi);
        if i_at(v) > 3.3 * 1.8 / 0.9 / v {
            lo = v
        } else {
            hi = v
        }
    }
    assert!((a.v_out - lo).abs() < 1e-9 && (a.i_out - (5.0 - lo) / 0.5).abs() < 1e-8, "{} {lo}", a.v_out);
    assert!((b.i_out - (4.84 - lo) / 0.3).abs() < 1e-8 && a.share_note == "by voltage and resistance");
    // negative rails: the magnitudes
    let s = tree(
        &[
            ("J1", "VN1@-5V input"),
            ("J2", "VN2@-4.9V input"),
            ("D1", "VN1 > VN pass r=0.1"),
            ("D2", "VN2 > VN pass r=0.1"),
        ],
        &[("VN", 2.0, 'A')],
    );
    let r = solve(&s, &[pick("VN", "D1+D2")]);
    assert!(near(el(&r, "D1").i_out, 1.5) && near(el(&r, "D1").v_out, -4.85) && r.warnings.is_empty());
}

/// Rails that unlike sources feed together behind each other: the laws that define the solution, on random trees.
#[test]
fn nested_unlike_sources() {
    let mut seed = 7u64;
    let mut rnd = |lo: f64, hi: f64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        lo + (hi - lo) * ((seed >> 33) as f64 / (1u64 << 31) as f64)
    };
    let picks = [pick("VX", "D0+D1"), pick("VZ", "D2+D3")];
    let mut idle = 0;
    for _ in 0..1500 {
        let v: Vec<f64> = (0..3).map(|_| rnd(3.6, 5.0)).collect();
        let r: Vec<f64> = (0..5).map(|_| rnd(0.02, 0.4)).collect();
        let e = [
            format!("VA@{}V input", v[0]),
            format!("VB@{}V input", v[1]),
            format!("VC@{}V input", v[2]),
            format!("VA > VA1 pass r={}", r[0]),
            format!("VA1 > VX pass r={}", r[1]),
            format!("VB > VX pass r={}", r[2]),
            format!("VX > VZ pass r={}", r[3]),
            format!("VC > VZ pass r={}", r[4]),
            "VZ > +1V8 buck 90%".to_string(),
        ];
        let id = ["J1", "J2", "J3", "R0", "D0", "D1", "D2", "D3", "U1"];
        let regs: Vec<(&str, &str)> = id.iter().copied().zip(e.iter().map(|x| x.as_str())).collect();
        let s = tree(&regs, &[("VA1", rnd(0.0, 0.5), 'A'), ("VX", rnd(0.0, 0.5), 'A'), ("+1V8", rnd(0.0, 1.5), 'A')]);
        let t = solve(&s, &picks);
        assert!(!t.warnings.iter().any(|w| w.contains("converge")), "{e:?} {:?}", t.warnings);
        let volt = |n: &str| t.rails.iter().find(|x| x.net == n).unwrap();
        for (d, r) in [("D0", r[1]), ("D1", r[2]), ("D2", r[3]), ("D3", r[4])] {
            let x = el(&t, d);
            let (a, b) = (volt(x.from.as_deref().unwrap()).voltage, volt(&x.to).voltage);
            // conducting: exactly I·R between the rails; idle: its input is not above the rail
            assert!(x.i_out >= 0.0 && if x.i_out > 0.0 { (a - b - x.i_out * r).abs() < 1e-8 } else { a <= b + 1e-8 });
            idle += (x.i_out == 0.0) as usize;
        }
        for (n, a, b) in [("VX", "D0", "D1"), ("VZ", "D2", "D3")] {
            assert!((volt(n).i_total - el(&t, a).i_out - el(&t, b).i_out).abs() < 1e-9);
        }
    }
    assert!(idle > 300, "{idle}");
}
