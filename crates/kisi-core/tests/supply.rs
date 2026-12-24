//! Alternative sources of a rail (USB or battery) through the front end: kisi.json `supply`, `--supply`, the
//! warning and the gap without a choice, `config-check`.

use kisi_core::commands::{parse_args, run, Opts};
use kisi_core::service::{Inputs, Project};
use serde_json::{json, Value};

const PCB: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
  (net 0 "") (net 1 "VBUS") (net 2 "VBAT") (net 3 "/PWR/VSYS") (net 4 "GND")
  (footprint "J" (layer "F.Cu") (at 0 0) (property "Reference" "J1") (property "Value" "USB")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "VBUS")) (pad "2" smd rect (at 0 9) (size 1 1) (layers "F.Cu") (net 4 "GND")))
  (footprint "J" (layer "F.Cu") (at 0 4) (property "Reference" "BT1") (property "Value" "cell")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 2 "VBAT")) (pad "2" smd rect (at 2 5) (size 1 1) (layers "F.Cu") (net 4 "GND")))
  (footprint "D" (layer "F.Cu") (at 10 0) (property "Reference" "D1") (property "Value" "PMEG")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "VBUS")) (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 3 "/PWR/VSYS")))
  (footprint "D" (layer "F.Cu") (at 10 4) (property "Reference" "D2") (property "Value" "PMEG")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 2 "VBAT")) (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net 3 "/PWR/VSYS")))
  (footprint "U" (layer "F.Cu") (at 20 0) (property "Reference" "U1") (property "Value" "MCU")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 3 "/PWR/VSYS")) (pad "2" smd rect (at 0 9) (size 1 1) (layers "F.Cu") (net 4 "GND")))
  (segment (start 0 0) (end 10 0) (width 1) (layer "F.Cu") (net 1)) (segment (start 0 4) (end 10 4) (width 1) (layer "F.Cu") (net 2))
  (segment (start 12 0) (end 20 0) (width 1) (layer "F.Cu") (net 3)) (segment (start 12 4) (end 12 0) (width 1) (layer "F.Cu") (net 3))
  (segment (start 0 9) (end 20 9) (width 1) (layer "F.Cu") (net 4))
  (gr_rect (start -2 -2) (end 24 12) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts")))"#;

fn config(extra: Value) -> String {
    let f = |r: &str, n: &str, v: &str| json!({"ref": r, "name": n, "value": v, "source": {"kind": "design", "note": "schematic"}});
    let mut c = json!({"kisi_config": 1, "board": "b.kicad_pcb", "fields": [
        f("J1", "PI_REG", "VBUS@5V input"), f("BT1", "PI_REG", "VBAT@4V input"),
        f("D1", "PI_REG", "VBUS > VSYS pass r=0.1"), f("D2", "PI_REG", "VBAT > VSYS pass r=0.1"), f("U1", "PI_LOAD", "VSYS=1A")]});
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    c.to_string()
}

fn kisi(args: &str, cfg: Value) -> Result<Value, String> {
    let a: Vec<String> = args.split_whitespace().map(String::from).collect();
    let o: Opts = parse_args(&a)?;
    let p = Project::from_texts(Inputs {
        pcb_path: "b.kicad_pcb".into(),
        pcb: PCB.into(),
        pro: None,
        config: Some(("b.kisi.json".into(), Ok(config(cfg)))),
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

fn input_w(v: &Value) -> f64 {
    v["balance"]["input_w"].as_f64().unwrap()
}

#[test]
fn choice_and_precedence() {
    // nobody chose: the higher voltage, with a warning and the alternatives
    let v = kisi("power b.kicad_pcb", json!({})).unwrap();
    assert!((input_w(&v) - 5.0).abs() < 1e-9);
    let w: Vec<&str> = v["warnings"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
    assert!(w.len() == 1 && w[0].contains("--supply VSYS=D2"), "{w:?}");
    let s = &v["supply"][0];
    assert_eq!((s["rail"].as_str(), s["active"].as_str()), (Some("/PWR/VSYS"), Some("D1")));
    assert!(
        s["chosen_by"].as_str().unwrap().starts_with("default") && s["alternatives"].as_array().unwrap().len() == 2
    );
    let d2 = v["balance"]["elements"].as_array().unwrap().iter().find(|e| e["id"] == "D2").unwrap();
    assert!(d2["off"] == true && d2["i_out"] == 0.0 && d2["loss_w"] == 0.0);
    // kisi.json, in the rail's short form; the command line wins over it
    let cfg = json!({"supply": {"VSYS": "D2"}});
    let v = kisi("power b.kicad_pcb", cfg.clone()).unwrap();
    assert!((input_w(&v) - 4.0).abs() < 1e-9 && v["warnings"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(v["supply"][0]["chosen_by"], "kisi.json");
    // the ground return's 0 V is the input in use
    let gnd = v["rails"].as_array().unwrap().iter().find(|r| r["ground_return"] == true).unwrap();
    assert!((gnd["return_a"].as_f64().unwrap() - 1.0).abs() < 1e-9, "{gnd}");
    let v = kisi("power b.kicad_pcb --supply /PWR/VSYS=D1", cfg.clone()).unwrap();
    assert!((input_w(&v) - 5.0).abs() < 1e-9 && v["supply"][0]["chosen_by"] == "command line");
    // the heat follows: D1 drops 0.1 W, the load draws 4.9 W or 3.9 W
    let heat = |a: &str| kisi(a, cfg.clone()).unwrap()["heat_w"]["parts"].as_f64().unwrap();
    assert!(
        (heat("thermal b.kicad_pcb") - 4.0).abs() < 1e-3
            && (heat("thermal b.kicad_pcb --supply VSYS=D1") - 5.0).abs() < 1e-3
    );
    assert_eq!(kisi("report b.kicad_pcb", cfg).unwrap()["power"]["supply"][0]["active"], "D2");
}

/// A power tree that cannot be right: the gap, and the warning of `power` and `thermal`.
#[test]
fn impossible_tree() {
    let f = |r: &str, n: &str, v: &str| json!({"ref": r, "name": n, "value": v});
    let cfg = |r: &str| json!({"fields": [f("J1", "PI_REG", "VBUS@5V input"), f("D1", "PI_REG", &format!("VBUS > VSYS pass r={r}")), f("U1", "PI_LOAD", "VSYS=1A")]});
    let gap = |r: &str| -> Option<Value> {
        let v = kisi("gaps b.kicad_pcb", cfg(r)).unwrap();
        v["gaps"].as_array().unwrap().iter().find(|g| g["id"] == "power-tree-flow").cloned()
    };
    assert!(gap("0.1").is_none());
    let g = gap("10").unwrap();
    assert!(g["items"][0]["text"].as_str().unwrap().contains("lose 10 V, but VBUS has only 5 V"), "{g}");
    for c in ["power", "thermal"] {
        let v = kisi(&format!("{c} b.kicad_pcb"), cfg("1")).unwrap();
        let w = v["warnings"].to_string();
        assert!(w.contains("lose 1 V, 20 % of the 5 V of VBUS"), "{c}: {w}");
    }
}

#[test]
fn gap_and_config_check() {
    let ids = |a: &str, c: Value| -> Vec<String> {
        let v = kisi(a, c).unwrap();
        v["gaps"].as_array().unwrap().iter().map(|g| g["id"].as_str().unwrap().to_string()).collect()
    };
    assert!(ids("gaps b.kicad_pcb", json!({})).contains(&"supply-choice".to_string()));
    assert!(!ids("gaps b.kicad_pcb --supply VSYS=D1", json!({})).contains(&"supply-choice".to_string()));
    assert!(!ids("gaps b.kicad_pcb", json!({"supply": {"VSYS": "D2"}})).contains(&"supply-choice".to_string()));
    let check = |s: Value| kisi("config-check b.kicad_pcb", json!({"supply": s})).unwrap();
    let v = check(json!({"VSYS": "D1+D2"}));
    assert!(v["ok"] == true && v["entries"] == 6, "{v}");
    for (s, want) in [
        (json!({"VSYS": "D9"}), "supply.VSYS: 'D9' does not feed this rail (it has D1, D2)"),
        (json!({"VX": "D1"}), "supply.VX: no net 'VX' on the board"),
        (json!({"GND": "D1"}), "supply.GND: 'D1' does not feed this rail (no PI_REG entry feeds it)"),
        (json!({"VSYS": ""}), "supply.VSYS: names no element (it has D1, D2)"),
    ] {
        let v = check(s);
        assert!(v["ok"] == false && v["errors"][0] == want, "{v}");
        assert_eq!(v["messages"][0]["views"], json!(["power"]));
    }
    // elsewhere an unknown element is a warning, the default stands
    let v = kisi("power b.kicad_pcb", json!({"supply": {"VSYS": "D9"}})).unwrap();
    assert!((input_w(&v) - 5.0).abs() < 1e-9 && v["warnings"][0].as_str().unwrap().contains("D9 does not feed"), "{v}");
    assert!(kisi("power b.kicad_pcb --supply VSYS", json!({})).unwrap_err().contains("needs RAIL=ID"));
    // the template lists the choices
    let t = kisi("config-template b.kicad_pcb", json!({})).unwrap();
    assert_eq!(t["_supply_choices"]["/PWR/VSYS"][0], "D1 (pass from VBUS, 5 V)");
}
