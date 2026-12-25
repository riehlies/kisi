//! Names of nets and rails as a user writes them: two nets with the same last part (`/A/VDD`, `/B/VDD`), what
//! `config-check` says about names, and the loads per rail in the gap list.

use kisi_core::commands::{parse_args, run};
use kisi_core::service::{Inputs, Project};
use serde_json::{json, Value};

/// Parts with one pad per net: U4 is on /B/VDD only, U3 on both, U5 on none of them.
const PARTS: &[(&str, &[&str])] = &[
    ("J1", &["+5V", "GND"]),
    ("U1", &["+5V", "SW", "GND"]),
    ("L1", &["SW", "VCORE"]),
    ("U2", &["+5V", "+3V3", "GND"]),
    ("U3", &["+3V3", "VCORE", "/A/VDD", "/B/VDD", "GND"]),
    ("U4", &["/B/VDD", "+3V3", "GND"]),
    ("U5", &["+3V3", "GND"]),
    ("FB1", &["+3V3", "/A/VDD"]),
    ("FB2", &["+3V3", "/B/VDD"]),
    ("FB3", &["+5V", "/B/VDD"]),
    ("U6", &["/D/P1{slash}VDDIO", "GND"]),
];

fn pcb() -> String {
    let mut nets: Vec<&str> = vec![];
    PARTS.iter().flat_map(|p| p.1).for_each(|n| {
        if !nets.contains(n) {
            nets.push(n)
        }
    });
    let mut s = String::from("(kicad_pcb (version 20240108) (generator \"pcbnew\") (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal)) (net 0 \"\")");
    for (i, n) in nets.iter().enumerate() {
        s += &format!(" (net {} \"{n}\")", i + 1);
    }
    for (k, (r, on)) in PARTS.iter().enumerate() {
        s += &format!(
            " (footprint \"X\" (layer \"F.Cu\") (at {} 0) (property \"Reference\" \"{r}\") (property \"Value\" \"x\")",
            5 * k
        );
        for (i, n) in on.iter().enumerate() {
            let id = nets.iter().position(|x| x == n).unwrap() + 1;
            s += &format!(
                " (pad \"{}\" smd rect (at 0 {}) (size 1 1) (layers \"F.Cu\") (net {id} \"{n}\"))",
                i + 1,
                2 * i
            );
        }
        s += ")";
    }
    s + " (gr_rect (start -2 -2) (end 60 20) (stroke (width 0.1) (type solid)) (fill none) (layer \"Edge.Cuts\")))"
}

const BASE: &[(&str, &str, &str)] = &[("J1", "PI_REG", "+5V input"), ("U2", "PI_REG", "+5V > +3V3 ldo")];

fn try_kisi(args: &str, fields: &[(&str, &str, &str)], extra: Value) -> Result<Value, String> {
    let f = |(r, n, v): &(&str, &str, &str)| json!({"ref": r, "name": n, "value": v, "source": {"kind": "design", "note": "x"}});
    let mut c = json!({"kisi_config": 1, "fields": BASE.iter().chain(fields).map(f).collect::<Vec<_>>()});
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    let a: Vec<String> = args.split_whitespace().map(String::from).collect();
    let o = parse_args(&a)?;
    let p = Project::from_texts(Inputs {
        pcb_path: "b.kicad_pcb".into(),
        pcb: pcb(),
        pro: None,
        config: Some(("b.kisi.json".into(), Ok(c.to_string()))),
        stackup: None,
        stackup_preset: None,
        tol: None,
        field: Default::default(),
        variant: None,
        supply: o.supply.clone(),
        files: Default::default(),
    })?;
    run(&o, Some(&p), None)
}

fn kisi(args: &str, fields: &[(&str, &str, &str)], extra: Value) -> Value {
    try_kisi(args, fields, extra).unwrap()
}

fn list(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect()
}

fn power(fields: &[(&str, &str, &str)]) -> Value {
    kisi("power b.kicad_pcb", fields, json!({}))
}

fn check(fields: &[(&str, &str, &str)], extra: Value) -> (Vec<String>, Vec<String>) {
    let v = kisi("config-check b.kicad_pcb", fields, extra);
    assert_eq!(v["ok"], v["errors"].as_array().unwrap().is_empty());
    (list(&v["errors"]), list(&v["warnings"]))
}

/// The pads of the part tell which VDD is meant; both fields' readers and the check agree.
#[test]
fn part_names_the_net() {
    for (reg, load) in [("+3V3 > VDD pass r=0.5", "/B/VDD=100mA"), ("+3V3 > /B/VDD pass r=0.5", "VDD=100mA")] {
        let f = [("FB2", "PI_REG", reg), ("U4", "PI_LOAD", load)];
        let v = power(&f);
        assert!((v["balance"]["input_w"].as_f64().unwrap() - 0.5).abs() < 1e-9, "{reg} {load}: {v}");
        // (the board has no tracks)
        assert!(list(&v["warnings"]).iter().all(|w| w.contains("is not connected")), "{:?}", v["warnings"]);
        assert_eq!(v["supply_paths"]["loads"][0]["rail"], "/B/VDD");
        assert_eq!(check(&f, json!({})), (vec![], vec![]));
    }
    // a load point counts before the part, which is on both
    let f = [("FB2", "PI_REG", "+3V3 > VDD pass r=0"), ("U3", "PI_LOAD", "VDD=1A@FB2")];
    assert_eq!(power(&f)["supply_paths"]["loads"][0]["rail"], "/B/VDD");
    // KiCad's escaped slash as shown in KiCad, or as in the file
    for n in ["P1/VDDIO", "P1{slash}VDDIO"] {
        let v = power(&[("U6", "PI_LOAD", &format!("{n}=1mA"))]);
        assert_eq!(v["supply_paths"]["loads"][0]["rail"], "/D/P1{slash}VDDIO");
    }
}

/// What the part does not decide is an error in the check, a warning in the results, and not used.
#[test]
fn ambiguous_names() {
    for (r, n, v) in [
        ("U3", "PI_LOAD", "VDD=1A, +3V3=1A"),
        ("U5", "PI_LOAD", "VDD=1A, +3V3=1A"),
        ("U3", "PI_TARGET", "VDD=10m"),
        ("U5", "PI_REG", "+3V3 > VDD ldo"),
    ] {
        let f = [(r, n, v), ("FB1", "PI_REG", "+3V3 > /A/VDD pass r=0")];
        let (e, _) = check(&f, json!({}));
        assert!(e.len() == 1 && e[0].starts_with(&format!("{r}: {n}")), "{e:?}");
        assert!(e[0].contains("'VDD' is ambiguous, it fits /A/VDD, /B/VDD"), "{e:?}");
        if n != "PI_TARGET" {
            let p = power(&f);
            assert!(list(&p["warnings"]).contains(&e[0]), "{:?}", p["warnings"]);
            let a = if n == "PI_LOAD" { 3.3 } else { 0.0 };
            assert!((p["balance"]["loads_w"].as_f64().unwrap() - a).abs() < 1e-9);
        }
    }
    let src = [("U3", "PI_SOURCE", "VDD=1.8V")];
    assert!(check(&src, json!({})).0[0].contains("PI_SOURCE 'VDD=1.8V': 'VDD' is ambiguous"));
    // the command line; the full name works
    let f = [("FB2", "PI_REG", "+3V3 > VDD pass r=0.5"), ("U4", "PI_LOAD", "VDD=0.1A")];
    let e = try_kisi("power b.kicad_pcb --pdn VDD", &f, json!({})).unwrap_err();
    assert!(e.contains("--pdn: 'VDD' is ambiguous"), "{e}");
    assert_eq!(kisi("power b.kicad_pcb --pdn /B/VDD", &f, json!({}))["pdn"]["rail"], "/B/VDD");
    assert!(try_kisi("power b.kicad_pcb --pdn VDDX", &f, json!({})).unwrap_err().contains("no net 'VDDX'"));
}

/// `supply` and `--supply`: of two VDD rails the one that the named element feeds.
#[test]
fn supply_choice_by_its_element() {
    let f = [
        ("FB1", "PI_REG", "+3V3 > /A/VDD pass r=0"),
        ("FB2", "PI_REG", "+3V3 > /B/VDD pass r=0"),
        ("FB3", "PI_REG", "+5V > /B/VDD pass r=0"),
        ("U4", "PI_LOAD", "VDD=1A"),
    ];
    let (e, w) = check(&f, json!({"supply": {"VDD": "FB2"}}));
    assert!(e.is_empty() && w.is_empty(), "{e:?} {w:?}");
    let v = kisi("power b.kicad_pcb --supply VDD=FB2", &f, json!({}));
    assert_eq!((v["supply"][0]["rail"].as_str(), v["supply"][0]["active"].as_str()), (Some("/B/VDD"), Some("FB2")));
    let v = kisi("power b.kicad_pcb --supply VDD=X1", &f, json!({}));
    let w = list(&v["warnings"]);
    assert!(w.iter().any(|w| w.contains("'VDD' is ambiguous") && w.contains("choice is not used")), "{w:?}");
    // the hint names the rail so that it can be typed as it stands
    assert!(w.iter().any(|w| w.contains("--supply /B/VDD=FB2")), "{w:?}");
    assert!(check(&f, json!({"supply": {"VDD": "X1"}})).0[0].contains("'VDD' is ambiguous"));
}

/// Names that lead nowhere are errors, entries that only the IR drop misses are warnings; a power on a rail whose
/// voltage stands in another entry is fine.
#[test]
fn check_names() {
    for (r, n, v, want) in [
        (
            "U1",
            "PI_REG",
            "+5V > VCORE@O.9V buck 85% out=L1",
            "no net 'VCORE@O.9V' on the board (a voltage is written NAME@0.9V)",
        ),
        ("U1", "PI_REG", "+5V > VCORE@0.9V buck 85% out=L9", "no part L9 on the board"),
        ("U1", "PI_REG", "+5V > VCORE@0.9V buck 85% in=C9 out=L1", "in=C9: no part C9"),
        ("U3", "PI_LOAD", "+3V4=1A", "no net '+3V4' on the board"),
        ("U3", "PI_TARGET", "+3V4=10m", "no net '+3V4' on the board"),
        ("U4", "PI_TARGET", "VCORE=10m", "U4 has no pad on VCORE"),
    ] {
        let (e, _) = check(&[(r, n, v)], json!({}));
        assert!(e.len() == 1 && e[0].contains(want), "{v}: {e:?}");
    }
    for (r, n, v, want) in [
        ("U1", "PI_REG", "+5V > VCORE@0.9V buck 85%", "U1 has no pad on VCORE"),
        ("U4", "PI_LOAD", "+5V=1A", "U4 has no pad on +5V"),
        ("U4", "PI_LOAD", "+3V3=1A, +3V3=2A", "+3V3 stands twice, both currents count"),
    ] {
        let (e, w) = check(&[(r, n, v)], json!({}));
        assert!(e.is_empty() && w.len() == 1 && w[0].contains(want), "{v}: {e:?} {w:?}");
    }
    // a hint, no error: a ferrite whose type is missing; and what the IR drop leaves out is said above the rails
    let (e, w) = check(&[("FB1", "PI_REG", "+3V3 > /A/VDD")], json!({}));
    assert!(e.is_empty() && w.len() == 1 && w[0].contains("no type given, taken as a buck"), "{e:?} {w:?}");
    let w = list(&power(&[("U4", "PI_LOAD", "+5V=1A")])["warnings"]);
    assert!(w.iter().any(|w| w == "+5V: load U4: no pads on +5V"), "{w:?}");
    let core = ("U1", "PI_REG", "+5V > VCORE@0.9V buck 85% out=L1");
    let f = [core, ("U3", "PI_LOAD", "VCORE=2W")];
    assert_eq!(check(&f, json!({})), (vec![], vec![]));
    assert!((power(&f)["balance"]["loads_w"].as_f64().unwrap() - 2.0).abs() < 1e-9);
    let (e, w) = check(&[], json!({"suply": {"+3V3": "U2"}, "_info": 1}));
    assert!(e.is_empty() && w.len() == 1 && w[0].contains("\"suply\"") && w[0].contains("\"supply\"?"), "{w:?}");
}

/// The gap lists per IC the rails without a load entry, by names that can be typed as they stand; 0 A is an answer.
#[test]
fn loads_per_rail() {
    let regs = [
        ("FB1", "PI_REG", "+3V3 > /A/VDD pass r=0"),
        ("FB2", "PI_REG", "+3V3 > /B/VDD pass r=0"),
        ("U1", "PI_REG", "+5V > VCORE@0.9V buck 85% out=L1"),
    ];
    let gap = |loads: &[(&'static str, &'static str, &'static str)]| -> Value {
        let f: Vec<_> = regs.iter().chain(loads).copied().collect();
        let v = kisi("gaps b.kicad_pcb", &f, json!({}));
        let g = v["gaps"].as_array().unwrap().iter().find(|g| g["id"] == "ic-loads").cloned();
        g.unwrap_or(Value::Null)
    };
    let rails = |g: &Value, r: &str| {
        g["items"]
            .as_array()
            .and_then(|i| i.iter().find(|i| i["ref"] == r))
            .map(|i| list(&i["rails"]))
            .unwrap_or_default()
    };
    let g = gap(&[]);
    assert_eq!(g["priority"], "medium");
    assert_eq!(rails(&g, "U3"), ["+3V3", "/A/VDD", "/B/VDD", "VCORE"]);
    assert_eq!(rails(&g, "U4"), ["+3V3", "/B/VDD"]);
    // one of several rails: still listed, as a hint
    let g = gap(&[
        ("U3", "PI_LOAD", "/A/VDD=1mA, +3V3=0"),
        ("U4", "PI_LOAD", "VDD=1mA"),
        ("U5", "PI_LOAD", "+3V3=1mA"),
        ("U6", "PI_LOAD", "P1/VDDIO=1mA"),
    ]);
    assert_eq!(g["priority"], "low");
    assert_eq!(
        (rails(&g, "U3"), rails(&g, "U4")),
        (vec!["/B/VDD".to_string(), "VCORE".into()], vec!["+3V3".to_string()])
    );
    assert!(rails(&g, "U5").is_empty() && g["items"][0]["partial"] == true);
    let g = gap(&[
        ("U3", "PI_LOAD", "/A/VDD=1mA, +3V3=0, /B/VDD=0A, VCORE=1A"),
        ("U4", "PI_LOAD", "VDD=1mA, +3V3=0A"),
        ("U5", "PI_LOAD", "+3V3=1mA"),
        ("U6", "PI_LOAD", "P1/VDDIO=1mA"),
    ]);
    assert!(g.is_null(), "{g}");
}

/// A bead with an impedance is a gap only when it carries a known current and nothing says how much it stands.
#[test]
fn a_bead_without_its_rated_current() {
    let gap = |series: &str, load: &str| {
        let f = [
            ("FB1", "PI_REG", "+3V3 > /A/VDD pass r=0"),
            ("FB1", "PI_SERIES", series),
            ("FB2", "PI_SERIES", "z100=600"),
            ("FB3", "PI_SERIES", "z100=600"),
            ("U3", "PI_LOAD", load),
        ];
        let v = kisi("gaps b.kicad_pcb", &f, json!({}));
        let g = v["gaps"].as_array().unwrap().iter().find(|g| g["id"] == "bead-ratings").cloned();
        g.map(|g| {
            assert_eq!(g["priority"], "low");
            g["items"].as_array().unwrap().iter().map(|i| (i["ref"].to_string(), i["missing"].to_string())).collect()
        })
        .unwrap_or_else(Vec::<(String, String)>::new)
    };
    let fb1 = vec![("\"FB1\"".to_string(), "\"irated\"".to_string())];
    assert_eq!(gap("z100=600", "/A/VDD=0.1A"), fb1);
    assert!(gap("z100=600", "/A/VDD=0A").is_empty());
    assert!(gap("z100=600 irated=1A", "/A/VDD=0.1A").is_empty());
    assert!(gap("z100=600 z100@0.1A=300", "/A/VDD=0.1A").is_empty());
}
