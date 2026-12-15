use kisi_core::board::{CopperOverride, StackupOverride};
use kisi_core::commands::{parse_args, run, Opts};
use kisi_core::service::{Inputs, Project};
use serde_json::json;

const PCB: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
  (net 0 "") (net 1 "IN") (net 2 "GND")
  (gr_rect (start -2 -2) (end 12 10) (stroke (width 0.05) (type default)) (fill none) (layer "Edge.Cuts"))
  (footprint "Amp" (layer "F.Cu") (at 0 0) (property "Reference" "U1")
    (pad "1" smd rect (at 1 1) (size 0.8 0.6) (layers "F.Cu") (net 1 "IN"))
    (pad "1" smd rect (at 1 2) (size 0.8 0.6) (layers "F.Cu") (net 1 "IN"))
    (pad "2" thru_hole circle (at 3 2) (size 1 1) (drill 0.4) (layers "*.Cu") (net 2 "GND"))
    (pad "3" smd rect (at 8 8) (size 0.8 0.6) (layers "F.Cu") (net 1 "IN")))
  (segment (start 1 1) (end 8 1) (width 0.2) (layer "F.Cu") (net 1))
  (segment (start 1 4.1) (end 3 4.1) (width 0.4) (layer "F.Cu") (net 2))
  (segment (start 8 8) (end 9 8) (width 0.2) (layer "F.Cu") (net 1))
  (via (at 0.5 0.5) (size 0.5) (drill 0.2) (layers "F.Cu" "B.Cu") (net 2))
  (zone (net 2) (net_name "GND") (layer "B.Cu")
    (filled_polygon (layer "B.Cu") (pts (xy -1 -1) (xy 10 -1) (xy 10 5) (xy -1 5)))))"#;

fn project_from(pcb: &str) -> Project {
    Project::from_texts(Inputs {
        pcb_path: "amp.kicad_pcb".into(),
        pcb: pcb.into(),
        pro: None,
        config: None,
        stackup: Some(StackupOverride {
            copper: vec![CopperOverride { index: 0, thickness: Some(0.055) }],
            ..Default::default()
        }),
        stackup_preset: None,
        tol: None,
        field: Default::default(),
        variant: None,
        files: Default::default(),
    })
    .unwrap()
}

fn project() -> Project {
    project_from(PCB)
}

fn args(flags: &[&str]) -> Result<Opts, String> {
    parse_args(
        &[&["parasitics", "amp.kicad_pcb"][..], flags].concat().into_iter().map(str::to_string).collect::<Vec<_>>(),
    )
}

#[test]
fn region_preserves_physical_geometry_and_pad_instances() {
    let p = project();
    assert!(p.board.tracks.iter().any(|t| t.pad));
    let opts = args(&["--bounds", "0,0,4,4", "--pad", "U1.1", "--reference-pad", "U1.2"]).unwrap();
    // The Node CLI sends the parsed options back to the same Rust engine as JSON.
    let opts = serde_json::from_value(serde_json::to_value(opts).unwrap()).unwrap();
    let result = run(&opts, Some(&p), None).unwrap();
    assert_eq!(result["stage"], "geometry");
    assert_eq!(result["stackup"]["copper"][0]["thickness"], json!(0.055));
    let r = &result["region"];
    assert_eq!(r["bounds"], json!([0.0, 0.0, 4.0, 4.0]));
    assert_eq!(r["terminals"], json!([{ "name": "U1.1", "pad_indices": [0, 1] }]));
    assert_eq!(r["reference_pad"], json!({ "name": "U1.2", "pad_indices": [2] }));
    assert_eq!(r["pads"].as_array().unwrap().len(), 3);
    assert_eq!(r["pads"][0]["geometry"]["polygons"][0].as_array().unwrap().len(), 4);
    assert_eq!(r["pads"][2]["geometry"]["plated"], true);
    let tracks = r["tracks"].as_array().unwrap();
    assert_eq!(tracks.len(), 2);
    assert!(tracks.iter().all(|t| t["extends_outside_window"] == true));
    assert_eq!(tracks[0]["geometry"]["b"], json!([8.0, 1.0]));
    assert_eq!(tracks[1]["geometry"]["net"], 2);
    assert_eq!(r["vias"][0]["geometry"]["drill"], json!(0.2));
    assert_eq!(r["zones"][0]["geometry"]["layer"], 1);
    assert_eq!(r["zones"][0]["extends_outside_window"], true);
    let zone = r["zones"][0]["geometry"]["points"].as_array().unwrap();
    assert_eq!(zone.len(), 4);
    for point in zone {
        assert!(point.as_array().unwrap().iter().all(|v| (0.0..=4.0).contains(&v.as_f64().unwrap())));
    }
    assert!(!r["outline"].as_array().unwrap().is_empty());
}

#[test]
fn invalid_bounds_and_terminal_labels_fail() {
    for spec in ["0,0,4", "0,0,4,4,9", "0,0,NaN,4", "0,0,inf,4", "4,0,0,4", "0,0,4,0"] {
        assert!(args(&["--bounds", spec]).unwrap_err().contains("--bounds"));
    }
    assert!(args(&[]).unwrap_err().contains("--bounds"));
    let p = project();
    for (flags, message) in [
        (&["--pad", "U1.3"][..], "copper pad 'U1.3' not found"),
        (&["--reference-pad", "U2.1"][..], "copper pad 'U2.1' not found"),
        (&["--pad", "U1.1", "--pad", "U1.1"][..], "duplicate --pad 'U1.1'"),
    ] {
        let opts = args(&[&["--bounds", "0,0,4,4"][..], flags].concat()).unwrap();
        assert!(run(&opts, Some(&p), None).unwrap_err().contains(message));
    }
}

const PLATES: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
 (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
 (setup (stackup (layer "F.Cu" (type "copper") (thickness 0.035))
  (layer "dielectric 1" (type "core") (thickness 0.2) (material "FR4") (epsilon_r 4) (loss_tangent 0))
  (layer "B.Cu" (type "copper") (thickness 0.035))))
 (net 0 "") (net 1 "TOP") (net 2 "BOT")
 (footprint "Plate" (layer "F.Cu") (at 3 3) (property "Reference" "P1")
  (pad "1" smd rect (at 0 0) (size 4 4) (layers "F.Cu") (net 1 "TOP"))
  (pad "2" smd rect (at 0 0) (size 4 4) (layers "B.Cu") (net 2 "BOT"))))"#;

const TRACKS: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
 (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
 (net 0 "") (net 1 "OUT") (net 2 "RETURN")
 (footprint "Endpoints" (layer "F.Cu") (at 0 0) (property "Reference" "P1")
  (pad "1" smd rect (at 1.125 1.125) (size 0.5 0.5) (layers "F.Cu") (net 1 "OUT"))
  (pad "2" smd rect (at 3.125 1.125) (size 0.5 0.5) (layers "F.Cu") (net 1 "OUT"))
  (pad "3" smd rect (at 1.125 2.125) (size 0.5 0.5) (layers "F.Cu") (net 2 "RETURN"))
  (pad "4" smd rect (at 3.125 2.125) (size 0.5 0.5) (layers "F.Cu") (net 2 "RETURN"))
  (pad "5" smd rect (at 0.375 3.375) (size 0.5 0.5) (layers "F.Cu") (net 1 "OUT")))
 (segment (start 1.125 1.125) (end 3.125 1.125) (width 0.5) (layer "F.Cu") (net 1))
 (segment (start 1.125 2.125) (end 3.125 2.125) (width 0.5) (layer "F.Cu") (net 2)))"#;

fn number(x: &serde_json::Value) -> f64 {
    x.as_f64().unwrap()
}

fn solve(p: &Project, common: &[&str], options: &[&str]) -> serde_json::Value {
    let a = args(&[common, options].concat()).unwrap();
    let a = serde_json::from_value(serde_json::to_value(a).unwrap()).unwrap();
    run(&a, Some(p), None).unwrap()
}

#[test]
fn plate_es_eqs_and_fastercap() {
    let p = project_from(PLATES);
    let common =
        ["--bounds", "0,0,6,6", "--cell-mm", "0.25", "--air-mm", "1", "--pad", "P1.1", "--reference-pad", "P1.2"];
    let es = solve(&p, &common, &["--stage", "es"]);
    let c = &es["c_maxwell_f"];
    assert_eq!(es["electrodes"], json!([["P1.1"], ["P1.2"]]));
    assert_eq!(es["physical_reference_pad"], "P1.2");
    let parallel_plate = kisi_core::num::EPS0 * 4.0 * 16e-6 / 0.2e-3;
    let mutual = -number(&c[0][1]);
    assert!((0.85..1.35).contains(&(mutual / parallel_plate)), "{mutual} vs {parallel_plate}");
    assert!(number(&c[0][0]) > mutual);
    assert_eq!(c[0][1], c[1][0]);
    let eqs = solve(&p, &common, &["--stage", "eqs", "--frequencies", "0,1e6"]);
    let y = &eqs["y_e_s"];
    assert_eq!(number(&y[0][0][0][0]), 0.0);
    let ratio = number(&y[1][0][1][1]) / (std::f64::consts::TAU * 1e6 * number(&c[0][1]));
    assert!((ratio - 1.0).abs() < 1e-8, "ES vs lossless EQS: {ratio}");
    let leaking = solve(&p, &common, &["--stage", "eqs", "--frequencies", "0,1e6", "--sigma-sm", "1e-7"]);
    assert!(number(&leaking["y_e_s"][0][0][0][0]) > 0.0);
    assert!(number(&leaking["y_e_s"][0][0][1][0]) < 0.0);
    let deck = solve(&p, &common, &["--stage", "export", "--format", "fastercap"]);
    let panels = deck["netlist"].as_str().unwrap();
    assert!(panels.lines().any(|line| line.starts_with("Q 1 ")));
    assert!(panels.lines().any(|line| line.starts_with("Q 2 ")));
    let spice = solve(&p, &common, &["--stage", "export"]);
    assert!(spice["netlist"].as_str().unwrap().contains(".subckt kisi_parasitics p1 p2 env"));
    assert!(spice["netlist"].as_str().unwrap().contains("Cc1_0 p2 p1"));
}

#[test]
fn oriented_ports_ms_mqs_and_spice_export() {
    let p = project_from(TRACKS);
    let common = ["--bounds", "0,0,4,4", "--cell-mm", "0.25", "--port", "P1.1,P1.2", "--port", "P1.4,P1.3"];
    let ms = solve(&p, &common, &["--stage", "ms"]);
    let r = number(&ms["r_dc_ohm"][0][0]);
    let expected = 1.72e-8 * 2e-3 / (0.5e-3 * 55e-6);
    assert!((r / expected - 1.0).abs() < 0.25, "{r} vs {expected}");
    assert_eq!(number(&ms["r_dc_ohm"][0][1]), 0.0);
    assert!(number(&ms["l_dc_h"][0][0]) > 0.0);
    assert!(number(&ms["l_dc_h"][0][1]) < 0.0);
    let q = solve(&p, &common, &["--stage", "mqs", "--frequencies", "0,100,1e8", "--filaments", "1"]);
    assert!((number(&q["z_rl_ohm"][0][0][0][0]) - r).abs() < 1e-10);
    let low_f_l = number(&q["z_rl_ohm"][1][0][1][1]) / (std::f64::consts::TAU * 100.0);
    assert!((low_f_l / number(&ms["l_dc_h"][0][1]) - 1.0).abs() < 1e-7);
    assert!(number(&q["z_rl_ohm"][2][0][0][0]) > r);
    let export = solve(&p, &common, &["--stage", "export", "--pad", "P1.1"]);
    assert_eq!(export["pin_order"], json!(["P1.1", "P1.2", "P1.4", "P1.3", "env (outer electric reference)"]));
    let netlist = export["netlist"].as_str().unwrap();
    assert!(netlist.contains(".subckt kisi_parasitics p1 p2 p3 p4 env"));
    assert!(netlist.contains("Fl1_0 0 ml0 Vs1 -"));
    let bad = args(&["--bounds", "0,0,4,4", "--cell-mm", "0.25", "--stage", "ms", "--port", "P1.1,P1.5"]).unwrap();
    assert!(run(&bad, Some(&p), None).unwrap_err().contains("no galvanic path"));
}

#[test]
fn ms_excludes_unexcited_islands_from_its_branch_budget() {
    // The isolated plane would exceed the MS limit if its DC-zero branches were counted.
    let pcb = format!(
        "{} (zone (net 2) (net_name \"RETURN\") (layer \"B.Cu\")
        (filled_polygon (layer \"B.Cu\") (pts (xy 0 0) (xy 20 0) (xy 20 20) (xy 0 20)))))",
        TRACKS.strip_suffix(')').unwrap()
    );
    let p = project_from(&pcb);
    let common = ["--bounds", "0,0,20,20", "--cell-mm", "0.25"];
    let opts = ["--stage", "ms", "--port", "P1.1,P1.2"];
    let isolated = solve(&p, &common, &opts);
    let bare = solve(&project_from(TRACKS), &common, &opts);
    assert_eq!(isolated["r_dc_ohm"], bare["r_dc_ohm"]);
    assert_eq!(isolated["l_dc_h"], bare["l_dc_h"]);
}
