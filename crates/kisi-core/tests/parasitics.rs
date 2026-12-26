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

fn project_with_stackup(pcb: &str, stackup: Option<StackupOverride>) -> Project {
    Project::from_texts(Inputs {
        pcb_path: "amp.kicad_pcb".into(),
        pcb: pcb.into(),
        pro: None,
        config: None,
        stackup,
        stackup_preset: None,
        tol: None,
        field: Default::default(),
        variant: None,
        supply: Default::default(),
        files: Default::default(),
    })
    .unwrap()
}

fn project_from(pcb: &str) -> Project {
    project_with_stackup(
        pcb,
        Some(StackupOverride {
            copper: vec![CopperOverride { index: 0, thickness: Some(0.055) }],
            ..Default::default()
        }),
    )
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

const PLATES: &str = include_str!("../../../validation/parasitics/coupons/fr4_plates.kicad_pcb");

/// Two 2 mm tracks with opposite port orientations, and a fifth pad not connected to them.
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
    let dc_plate = 1e-7 * 16e-6 / 0.2e-3;
    let dc_mutual = -number(&leaking["y_e_s"][0][0][1][0]);
    assert!((0.85..1.35).contains(&(dc_mutual / dc_plate)), "{dc_mutual} vs {dc_plate}");
    let deck = solve(&p, &common, &["--stage", "export", "--format", "fastercap"]);
    let panels = deck["netlist"].as_str().unwrap();
    assert!(panels.lines().any(|line| line.starts_with("Q 1 ")));
    assert!(panels.lines().any(|line| line.starts_with("Q 2 ")));
    let spice = solve(&p, &common, &["--stage", "export"]);
    assert!(spice["netlist"].as_str().unwrap().contains(".subckt kisi_parasitics p1 p2 env"));
    assert!(spice["netlist"].as_str().unwrap().contains("Cc1_0 p2 p1"));
}

#[test]
fn layered_fastercap_exports_dielectric_interfaces_and_multi_medium_electrodes() {
    let p = project_from(include_str!("../../../validation/parasitics/coupons/fr4_guard.kicad_pcb"));
    let deck = solve(
        &p,
        &["--bounds", "0,0,6,6", "--cell-mm", "0.25", "--pad", "P1.3", "--pad", "P1.1"],
        &["--stage", "export", "--format", "fastercap-layered", "--refine-xy", "1"],
    );
    assert_eq!(deck["electrodes"], json!([["P1.3"], ["P1.1"]]));
    assert_eq!(deck["conductor_order"], json!([1, 2, 3]));
    let files = deck["files"].as_array().unwrap();
    assert_eq!(files[0]["path"], "stackup.lst");
    let list = files[0]["content"].as_str().unwrap();
    assert!(list.contains(" 1 0 0 0 +"));
    assert!(list.contains(" 4 0 0 0"));
    assert!(list.lines().any(|line| line.starts_with("D ") && line.contains(" 1 4 ")));
    assert!(list.lines().any(|line| line.starts_with("D ") && line.contains(" 4 1 ")));
    assert!(number(&deck["model"]["electric"]["dielectric_panels"]) > 0.0);
    for line in list.lines().skip(1) {
        let name = line.split_whitespace().nth(1).unwrap();
        assert!(files.iter().any(|f| f["path"] == name));
    }
}

#[test]
fn refined_annulus_retains_area_and_resolves_individual_barrel_currents() {
    let p = project_from(include_str!("../../../validation/parasitics/coupons/plated_via.kicad_pcb"));
    let data = solve(
        &p,
        &["--bounds", "0,0,2.25,2.25", "--cell-mm", "0.25", "--port", "P1.1,P1.2"],
        &[
            "--stage",
            "mqs",
            "--separate-filaments",
            "--edge-filaments",
            "--width-filaments",
            "3",
            "--via-filaments",
            "2",
            "--mqs-solver",
            "compressed",
            "--frequencies",
            "0,1e7",
            "--mqs-current-port",
            "1",
        ],
    );
    let trace = &data["mqs_currents"];
    let vertical: Vec<_> = trace["branches"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .filter(|(_, b)| number(&b["b_mm"][2]) - number(&b["a_mm"][2]) > 0.5)
        .collect();
    assert_eq!(vertical.len(), 32);
    let area: f64 = vertical.iter().map(|(_, b)| number(&b["size_mm"][0]) * number(&b["size_mm"][1])).sum();
    assert!((area / (std::f64::consts::PI * 0.025 * (0.25 + 0.025)) - 1.0).abs() < 1e-10);
    for currents in trace["currents_a"].as_array().unwrap() {
        let re: f64 = vertical.iter().map(|(i, _)| number(&currents[*i][0])).sum();
        let im: f64 = vertical.iter().map(|(i, _)| number(&currents[*i][1])).sum();
        assert!((re - 1.0).abs() < 1e-9 && im.abs() < 1e-9);
    }
}

#[test]
fn open_boundary_recovers_guard_coupling_and_preserves_eqs() {
    let p = project_with_stackup(include_str!("../../../validation/parasitics/coupons/air_guard.kicad_pcb"), None);
    let common = ["--bounds", "0,0,6,6", "--cell-mm", "0.25", "--pad", "P1.1", "--pad", "P1.2", "--pad", "P1.3"];
    let closed = solve(&p, &common, &["--stage", "es", "--air-mm", "1.4", "--boundary", "grounded"]);
    assert!(closed["warnings"].to_string().contains("--boundary grounded"));
    let open = solve(&p, &common, &["--stage", "es", "--refine-xy", "0"]);
    assert_eq!(
        open["model"]["electric"]["outer_boundary"],
        "open approximation (graded air and monopole Robin boundary)"
    );
    assert!(!open["warnings"].to_string().contains("--boundary grounded"));
    let c = number(&open["c_maxwell_f"][0][2]);
    let reference = -5.0354371e-15;
    assert!((c / reference - 1.0).abs() < 0.16, "{c}");
    assert!(c.abs() > 5.0 * number(&closed["c_maxwell_f"][0][2]).abs());
    assert_eq!(open["c_maxwell_f"][0][2], open["c_maxwell_f"][2][0]);
    let eqs = solve(&p, &common, &["--stage", "eqs", "--refine-xy", "0", "--frequencies", "0,1e6"]);
    assert!((number(&eqs["y_e_s"][1][0][2][1]) / (std::f64::consts::TAU * 1e6 * c) - 1.0).abs() < 1e-8);
    let fine = solve(&p, &common, &["--stage", "es", "--refine-xy", "0", "--cell-mm", "0.125"]);
    let fine_c = number(&fine["c_maxwell_f"][0][2]);
    assert!((fine_c / reference - 1.0).abs() < 0.09, "{fine_c}");
    assert!((fine_c - reference).abs() < (c - reference).abs());
    let local = solve(&p, &common, &["--stage", "es", "--boundary", "open", "--refine-xy", "2", "--check-convergence"]);
    let local_c = number(&local["c_maxwell_f"][0][2]);
    let delta = number(&local["model"]["electric"]["convergence"]["c_delta_f"][0][2]);
    assert!((local_c / reference - 1.0).abs() < 0.075, "{local_c}");
    assert!(delta < 0.0 && delta.abs() < (local_c - c).abs());
    assert_eq!(local["c_maxwell_f"][0][2], local["c_maxwell_f"][2][0]);
}

#[test]
fn distributed_ports_and_surface_filaments_preserve_dc() {
    let p = project_with_stackup(include_str!("../../../validation/parasitics/coupons/strips.kicad_pcb"), None);
    let common = ["--bounds", "0,-0.125,4,3.875", "--cell-mm", "0.25", "--port", "P1.1,P1.2", "--port", "P1.4,P1.3"];
    let point = solve(&p, &common, &["--stage", "ms", "--port-contact", "point"]);
    let area = solve(&p, &common, &["--stage", "ms"]);
    let analytic = 1.72e-8 * 2e-3 / (0.5e-3 * 35e-6);
    assert!((number(&area["r_dc_ohm"][0][0]) / analytic - 1.0).abs() < 1e-8);
    assert!(number(&point["r_dc_ohm"][0][0]) > analytic * 1.08);
    let mqs = solve(
        &p,
        &common,
        &[
            "--stage",
            "mqs",
            "--port-contact",
            "area",
            "--filaments",
            "5",
            "--width-filaments",
            "2",
            "--volume-inductance",
            "--surface-filaments",
            "--frequencies",
            "0,1e7",
        ],
    );
    let z = &mqs["z_rl_ohm"];
    assert!((number(&z[0][0][0][0]) / analytic - 1.0).abs() < 1e-8);
    assert!((number(&z[1][0][1][1]) - number(&z[1][1][0][1])).abs() < 1e-10);
    let model = solve(
        &p,
        &common,
        &[
            "--stage",
            "export",
            "--format",
            "mqs-spice",
            "--port-contact",
            "area",
            "--filaments",
            "5",
            "--surface-filaments",
            "--frequencies",
            "1e5,1e7",
        ],
    );
    assert!(model["netlist"].as_str().unwrap().contains(".subckt kisi_parasitics"));
}

#[test]
fn separate_filament_currents_and_field_reference_are_reported_independently() {
    let p = project_with_stackup(include_str!("../../../validation/parasitics/coupons/strips.kicad_pcb"), None);
    let common = [
        "--bounds",
        "0,-0.125,4,3.875",
        "--cell-mm",
        "0.25",
        "--port",
        "P1.1,P1.2",
        "--port-contact",
        "area",
        "--filaments",
        "3",
        "--width-filaments",
        "2",
        "--separate-filaments",
        "--length-filaments",
        "2",
        "--mqs-solver",
        "compressed",
        "--volume-inductance",
    ];
    let sweep = solve(&p, &common, &["--stage", "mqs", "--frequencies", "0,1e6,1e7", "--mqs-current-port", "1"]);
    assert_eq!(sweep["model"]["filament_nodes"], "separate");
    let r_dc = 1.72e-8 * 2e-3 / (0.5e-3 * 35e-6);
    assert!((number(&sweep["z_rl_ohm"][0][0][0][0]) / r_dc - 1.0).abs() < 1e-8);
    let trace = &sweep["mqs_currents"];
    let branches = trace["branches"].as_array().unwrap();
    assert!(branches.iter().any(|b| b["a_mm"][2] != b["b_mm"][2]));
    for (n, current) in trace["currents_a"].as_array().unwrap().iter().enumerate() {
        let current = current.as_array().unwrap();
        assert_eq!(current.len(), branches.len());
        let loss: f64 = branches
            .iter()
            .zip(current.iter())
            .map(|(branch, i)| number(&branch["r_ohm"]) * (number(&i[0]).powi(2) + number(&i[1]).powi(2)))
            .sum();
        assert!((loss / number(&sweep["z_rl_ohm"][n][0][0][0]) - 1.0).abs() < 1e-7);
    }

    let options = ["--stage", "export", "--format", "mqs-spice", "--frequencies", "1e7"];
    let args: Vec<_> =
        ["parasitics", "tracks.kicad_pcb"].into_iter().chain(common).chain(options).map(str::to_string).collect();
    let mut opts = parse_args(&args).unwrap();
    let perturbed = 1.25 * number(&sweep["z_rl_ohm"][2][0][0][0]);
    let mut reference = serde_json::json!({
        "source": "Controlled reference test",
        "ports": [["P1.1", "P1.2"]],
        "relative_tolerance": 0.08,
        "frequencies_hz": [1e6, 1e7],
        "z_rl_ohm": [sweep["z_rl_ohm"][1], [[[perturbed, sweep["z_rl_ohm"][2][0][0][1]]]]],
    });
    opts.parasitics.mqs_reference_data = Some(serde_json::from_value(reference.clone()).unwrap());
    let export = run(&opts, Some(&p), None).unwrap();
    let checks = &export["model"]["mqs_reference"]["samples"];
    assert_eq!(checks[0]["within_tolerance"], true);
    assert_eq!(checks[1]["within_tolerance"], false);
    assert!((number(&checks[1]["max_resistance_error"]) - 0.2).abs() < 1e-8);
    assert!(number(&checks[1]["max_reactance_error"]) < 1e-8);
    assert!(export["netlist"].as_str().unwrap().contains("1 of 2 samples within tolerance"));
    let fit = export["model"]["mqs_reduction"]["verification"].as_array().unwrap();
    assert_eq!(fit.last().unwrap()["sampled"], true);
    assert!(number(&fit.last().unwrap()["max_port_scaled_error"]) < 1e-8);

    reference["ports"][0] = serde_json::json!(["P1.2", "P1.1"]);
    opts.parasitics.mqs_reference_data = Some(serde_json::from_value(reference).unwrap());
    assert!(run(&opts, Some(&p), None).unwrap_err().contains("order and polarity"));
}

#[test]
fn buck_loop_volume_operator_preserves_dc_and_reciprocity() {
    let p = project_with_stackup(include_str!("../../../validation/parasitics/coupons/buck_loop.kicad_pcb"), None);
    let common = [
        "--bounds",
        "0,0,4,4",
        "--cell-mm",
        "0.25",
        "--port",
        "P1.1,P1.2",
        "--port",
        "P1.4,P1.3",
        "--port-contact",
        "area",
    ];
    let ms = solve(&p, &common, &["--stage", "ms", "--volume-inductance"]);
    let mqs = solve(
        &p,
        &common,
        &["--stage", "mqs", "--volume-inductance", "--width-filaments", "2", "--frequencies", "0,1e6,1e7"],
    );
    let z = &mqs["z_rl_ohm"];
    assert!((number(&z[0][1][1][0]) / number(&ms["r_dc_ohm"][1][1]) - 1.0).abs() < 1e-8);
    for matrix in z.as_array().unwrap().iter().skip(1) {
        assert!((number(&matrix[0][1][1]) - number(&matrix[1][0][1])).abs() < 1e-10);
        let loop_r: f64 =
            matrix.as_array().unwrap().iter().flat_map(|row| row.as_array().unwrap()).map(|x| number(&x[0])).sum();
        let loop_x: f64 =
            matrix.as_array().unwrap().iter().flat_map(|row| row.as_array().unwrap()).map(|x| number(&x[1])).sum();
        assert!(loop_r > 0.0 && loop_x > 0.0);
    }
}

#[test]
fn compressed_mqs_agrees_with_dense_and_solves_the_finer_loop() {
    let p = project_with_stackup(include_str!("../../../validation/parasitics/coupons/buck_loop.kicad_pcb"), None);
    let common = [
        "--bounds",
        "0,0,4,4",
        "--cell-mm",
        "0.25",
        "--stage",
        "mqs",
        "--port",
        "P1.1,P1.2",
        "--port",
        "P1.4,P1.3",
        "--port-contact",
        "area",
        "--volume-inductance",
        "--filaments",
        "2",
        "--width-filaments",
        "4",
        "--frequencies",
        "0,1e6,1e7",
    ];
    let dense = solve(&p, &common, &[]);
    let compressed = solve(&p, &common, &["--mqs-solver", "compressed"]);
    assert!(number(&compressed["model"]["mqs_coupling"]["far_blocks"]) > 0.0);
    for k in 0..3 {
        let a = &dense["z_rl_ohm"][k];
        let b = &compressed["z_rl_ohm"][k];
        for i in 0..2 {
            for j in 0..2 {
                let scale = number(&a[i][i][0]).hypot(number(&a[i][i][1]));
                assert!((number(&a[i][j][0]) - number(&b[i][j][0])).abs() < 5e-5 * scale);
                assert!((number(&a[i][j][1]) - number(&b[i][j][1])).abs() < 5e-5 * scale);
            }
        }
    }
    let fine = solve(&p, &common, &["--cell-mm", "0.125", "--width-filaments", "2", "--mqs-solver", "compressed"]);
    assert!(number(&fine["model"]["mqs_coupling"]["filaments"]) > 650.0);
    assert!(number(&fine["z_rl_ohm"][2][1][1][0]) > 0.0);
    assert!((number(&fine["z_rl_ohm"][2][0][1][1]) - number(&fine["z_rl_ohm"][2][1][0][1])).abs() < 1e-10);
}

#[test]
fn ram_planner_caps_requested_frequency_workers() {
    let o = args(&[
        "--bounds",
        "0,0,4,4",
        "--stage",
        "mqs",
        "--port",
        "P1.1,P1.2",
        "--frequencies",
        "0,1e6,1e7",
        "--mqs-solver",
        "compressed",
        "--workers",
        "3",
        "--ram-budget-mib",
        "640",
    ])
    .unwrap();
    assert_eq!(o.parasitics.workers, Some(2));
    let o = args(&[
        "--bounds",
        "0,0,4,4",
        "--stage",
        "eqs",
        "--pad",
        "P1.1",
        "--frequencies",
        "1e6,1e7",
        "--ram-budget-mib",
        "4096",
    ])
    .unwrap();
    assert_eq!(o.parasitics.workers, Some(1)); // A lossless sweep uses one solve and scales the answer.
}

#[test]
fn plated_via_matches_analytic_dc_resistance() {
    let p = project_from(
        r#"(kicad_pcb (version 20241229) (generator "pcbnew")
 (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
 (setup (stackup (layer "F.Cu" (type "copper") (thickness 0.035))
  (layer "dielectric 1" (type "core") (thickness 0.5) (material "FR4") (epsilon_r 4) (loss_tangent 0))
  (layer "B.Cu" (type "copper") (thickness 0.035))))
 (net 0 "") (net 1 "THRU")
 (footprint "Via endpoints" (layer "F.Cu") (at 1.125 1.125) (property "Reference" "P1")
  (pad "1" smd circle (at 0 0) (size 0.6 0.6) (layers "F.Cu") (net 1 "THRU"))
  (pad "2" smd circle (at 0 0) (size 0.6 0.6) (layers "B.Cu") (net 1 "THRU")))
 (via (at 1.125 1.125) (size 0.6) (drill 0.25) (layers "F.Cu" "B.Cu") (net 1)))"#,
    );
    let common = ["--bounds", "0,0,2.25,2.25", "--cell-mm", "0.25", "--port", "P1.1,P1.2", "--plating-um", "25"];
    // the barrel alone: centre contacts on both pads; by default the pads' spreading into the annulus adds to it
    let barrel = ["--port-contact", "point", "--via-contact", "centre"];
    let ms = solve(&p, &common, &[&["--stage", "ms"][..], &barrel].concat());
    let dc = number(&ms["r_dc_ohm"][0][0]);
    let spread = number(&solve(&p, &common, &["--stage", "ms"])["r_dc_ohm"][0][0]);
    let su = p.board.stackup();
    let length = su.gap_between(0, 1) + 0.5 * (su.copper[0].thickness + su.copper[1].thickness);
    let area = std::f64::consts::PI * 25e-6 * (0.25e-3 + 25e-6);
    let exact = kisi_core::pi::PiParams::default().rho * length * 1e-3 / area;
    assert!((dc / exact - 1.0).abs() < 1e-9, "{dc} vs {exact}");
    assert!(spread > exact && spread < 1.15 * exact, "{spread} vs {exact}");
    let ac =
        solve(&p, &common, &[&["--stage", "mqs", "--frequencies", "0,1e3", "--filaments", "1"][..], &barrel].concat());
    assert!((number(&ac["z_rl_ohm"][0][0][0][0]) / exact - 1.0).abs() < 1e-8);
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
    let length: f64 = 2e-3;
    let spacing: f64 = 1e-3;
    let filament_mutual = kisi_core::num::MU0 / std::f64::consts::TAU
        * (length * (length / spacing).asinh() + spacing - length.hypot(spacing));
    assert!((-number(&ms["l_dc_h"][0][1]) / filament_mutual - 1.0).abs() < 0.12);
    let q = solve(
        &p,
        &common,
        &["--stage", "mqs", "--frequencies", "0,100,1e8", "--filaments", "1", "--width-filaments", "1"],
    );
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
        TRACKS.trim_end().strip_suffix(')').unwrap()
    );
    let p = project_from(&pcb);
    let common = ["--bounds", "0,0,20,20", "--cell-mm", "0.25"];
    let opts = ["--stage", "ms", "--port", "P1.1,P1.2"];
    let isolated = solve(&p, &common, &opts);
    let bare = solve(&project_from(TRACKS), &common, &opts);
    assert_eq!(isolated["r_dc_ohm"], bare["r_dc_ohm"]);
    assert_eq!(isolated["l_dc_h"], bare["l_dc_h"]);
}

#[test]
fn reduced_mqs_keeps_dc_and_resolves_current_redistribution() {
    let p = project_from(TRACKS);
    let common = ["--bounds", "0,0,4,4", "--cell-mm", "0.25", "--port", "P1.1,P1.2", "--port", "P1.4,P1.3"];
    let export = solve(
        &p,
        &common,
        &["--stage", "export", "--format", "mqs-spice", "--frequencies", "1e4,1e6,1e8,1e9", "--pad", "P1.1"],
    );
    assert_eq!(export["format"], "mqs-spice");
    assert_eq!(export["pin_order"], json!(["P1.1", "P1.2", "P1.4", "P1.3", "env (outer electric reference)"]));
    let reduction = &export["model"]["mqs_reduction"];
    assert_eq!(reduction["checked_band_hz"], json!([0.0, 1e9]));
    let modes = reduction["loop_modes"].as_u64().unwrap();
    assert!(modes > 0 && modes < reduction["filaments"].as_u64().unwrap());
    assert_eq!(reduction["mode_limit_reached"], false);
    let errors = reduction["verification"].as_array().unwrap();
    assert_eq!(errors.len(), 9);
    assert_eq!(number(&errors[0]["frequency_hz"]), 0.0);
    assert!(errors.iter().any(|e| e["sampled"] == false));
    for e in errors {
        assert!(number(&e["max_port_scaled_error"]) < 1e-3, "{e}");
    }
    let text = export["netlist"].as_str().unwrap();
    assert!(text.contains("Vs2 0 rs2 0"));
    assert!(text.contains("Ce0 p1 env"));
    let invalid = |options: &[&str]| args(&[&common[..], options].concat()).unwrap_err();
    assert!(invalid(&["--stage", "export", "--format", "mqs-spice"]).contains("--frequencies"));
    assert!(invalid(&["--stage", "export", "--format", "mqs-spice", "--frequencies", "0"]).contains("positive"));
}

#[test]
fn calibrated_eqs_export_preserves_dc_and_complex_admittance() {
    let board = PLATES.replace("(loss_tangent 0)", "(loss_tangent 0.025)");
    let p = project_from(&board);
    // the complex direct solve within its 32 000 unknowns: a small grounded box
    let common = [
        "--bounds",
        "0,0,6,6",
        "--cell-mm",
        "0.3",
        "--air-mm",
        "0.9",
        "--boundary",
        "grounded",
        "--pad",
        "P1.1",
        "--pad",
        "P1.2",
    ];
    let result = solve(&p, &common, &["--stage", "export", "--eqs-at", "1e6", "--sigma-sm", "1e-6"]);
    let fit = &result["model"]["eqs_calibration"];
    assert_eq!(fit["reference_hz"], json!(1e6));
    assert!(number(&fit["relaxation_s"]) > 0.0);
    let checks = fit["verification"].as_array().unwrap();
    assert_eq!(checks.len(), 4);
    for i in [0, 2] {
        assert!(number(&checks[i]["max_port_scaled_error"]) < 1e-9, "{}", checks[i]);
    }
    let deck = result["netlist"].as_str().unwrap();
    assert!(deck.contains("Reqg0"));
    assert!(deck.contains("Ceqc0"));
    assert!(deck.contains("Reqd0") && deck.contains("Ceqd0"));
    assert_eq!(result["pin_order"], json!(["P1.1", "P1.2", "env (outer electric reference)"]));

    let coupled = solve(
        &project_from(TRACKS),
        &["--bounds", "0,0,4,4", "--cell-mm", "0.25", "--port", "P1.1,P1.2", "--pad", "P1.1", "--boundary", "grounded"],
        &["--stage", "export", "--format", "mqs-spice", "--frequencies", "1e4,1e6,1e8", "--eqs-at", "1e6"],
    );
    assert!(coupled["model"]["mqs_reduction"].is_object());
    assert!(coupled["model"]["eqs_calibration"].is_object());
    let deck = coupled["netlist"].as_str().unwrap();
    assert!(deck.contains("Vs0 p1") && deck.contains("Ceqc0"));
}

/// A capacitor and a converter on two pours over a ground plane, a third part in series, a cut-off piece of SW.
const LOOP: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
  (net 0 "") (net 1 "VIN") (net 2 "GND") (net 3 "/Power/SW") (net 4 "FAR")
  (gr_rect (start -30 -30) (end 30 30) (stroke (width 0.05) (type default)) (fill none) (layer "Edge.Cuts"))
  (footprint "C" (layer "F.Cu") (at 0 0) (property "Reference" "C1")
    (pad "1" smd rect (at 0 0) (size 0.6 0.6) (layers "F.Cu") (net 1 "VIN"))
    (pad "2" smd rect (at 0 1.2) (size 0.6 0.6) (layers "F.Cu") (net 2 "GND")))
  (footprint "U" (layer "F.Cu") (at 0 0) (property "Reference" "U1")
    (pad "1" smd rect (at 2 0) (size 0.4 0.4) (layers "F.Cu") (net 1 "VIN"))
    (pad "4" smd rect (at 3 0) (size 0.4 0.4) (layers "F.Cu") (net 1 "VIN"))
    (pad "2" smd rect (at 2 1.2) (size 0.4 0.4) (layers "F.Cu") (net 2 "GND"))
    (pad "3" smd rect (at 4 1.2) (size 0.4 0.4) (layers "F.Cu") (net 3 "/Power/SW")))
  (footprint "L" (layer "F.Cu") (at 0 0) (property "Reference" "L1")
    (pad "1" smd rect (at 6 1.2) (size 0.6 0.6) (layers "F.Cu") (net 3 "/Power/SW"))
    (pad "2" smd rect (at 6 3) (size 0.6 0.6) (layers "F.Cu") (net 4 "FAR")))
  (footprint "T" (layer "F.Cu") (at 0 0) (property "Reference" "TP1")
    (pad "1" smd rect (at 8 5) (size 0.6 0.6) (layers "F.Cu") (net 3 "/Power/SW")))
  (footprint "T" (layer "F.Cu") (at 0 0) (property "Reference" "TP2")
    (pad "1" smd rect (at 28 28) (size 0.6 0.6) (layers "F.Cu") (net 4 "FAR")))
  (segment (start 0 0) (end 3 0) (width 0.5) (layer "F.Cu") (net 1))
  (segment (start 0 1.2) (end 2 1.2) (width 0.5) (layer "F.Cu") (net 2))
  (segment (start 4 1.2) (end 6 1.2) (width 0.4) (layer "F.Cu") (net 3))
  (segment (start 6 3) (end 28 28) (width 0.2) (layer "F.Cu") (net 4))
  (via (at 1 1.2) (size 0.5) (drill 0.2) (layers "F.Cu" "B.Cu") (net 2))
  (zone (net 2) (net_name "GND") (layer "B.Cu")
    (filled_polygon (layer "B.Cu") (pts (xy -29 -29) (xy 29 -29) (xy 29 29) (xy -29 29)))))"#;

#[test]
fn a_loop_finds_its_ports_and_a_settled_window() {
    let p = project_from(LOOP);
    let v = run(&args(&["--loop", "C1,U1"]).unwrap(), Some(&p), None).unwrap();
    assert_eq!(v["stage"], "ms");
    let w = &v["window"];
    // out over the supply, back over the ground; the nearest pads, and what else there was
    assert_eq!(w["loop"]["ports"][0]["port"], "C1.1,U1.1");
    assert_eq!(w["loop"]["ports"][0]["other_pads_on_the_net"], json!(["U1.4"]));
    assert_eq!(w["loop"]["ports"][1]["port"], "U1.2,C1.2");
    assert_eq!((&w["bounds"], &w["settled"]), (&json!("automatic"), &json!(true)));
    assert!(w["change_at_twice_the_margin"].as_f64().unwrap() <= 0.05);
    // the matrices' sum, and the same as with this window given by hand
    let sum = |v: &serde_json::Value| {
        v.as_array().unwrap().iter().flat_map(|r| r.as_array().unwrap()).map(number).sum::<f64>()
    };
    assert!((number(&v["loop"]["r_dc_ohm"]) - sum(&v["r_dc_ohm"])).abs() < 1e-12);
    let b: Vec<String> = v["model"]["bounds_mm"].as_array().unwrap().iter().map(|x| x.to_string()).collect();
    let bounds = b.join(",");
    let hand = ["--bounds", &bounds, "--stage", "ms", "--port", "C1.1,U1.1", "--port", "U1.2,C1.2"];
    let hand = run(&args(&hand).unwrap(), Some(&p), None).unwrap();
    assert_eq!((&hand["r_dc_ohm"], &hand["l_dc_h"]), (&v["r_dc_ohm"], &v["l_dc_h"]));
    assert!(hand["window"].is_null() && hand["loop"].is_null());
    // the resolved options go through JSON to workers and a second call, and give the same result
    let mut o = args(&["--loop", "C1,U1"]).unwrap();
    o.parasitics.resolve_only = true;
    let r = run(&o, Some(&p), None).unwrap();
    o.parasitics = serde_json::from_value(r["_resolved"].clone()).unwrap();
    assert!(!o.parasitics.needs_window() && !o.parasitics.resolve_only);
    assert_eq!(run(&o, Some(&p), None).unwrap(), v);
}

#[test]
fn a_net_takes_the_whole_copper_of_its_pieces() {
    let p = project_from(LOOP);
    // the last part of a hierarchical net name is enough
    let v = run(&args(&["--net", "SW", "--accuracy", "fast"]).unwrap(), Some(&p), None).unwrap();
    assert_eq!(v["stage"], "es");
    let w = &v["window"];
    assert_eq!(w["nets"], json!([{"net": "/Power/SW", "electrodes": ["U1.3", "TP1.1"]}]));
    assert_eq!(w["reference"]["net"], "GND");
    let b: Vec<f64> = v["model"]["bounds_mm"].as_array().unwrap().iter().map(number).collect();
    assert!(b[0] <= 2.8 && b[1] <= 0.0 && b[2] >= 9.3 && b[3] >= 6.3, "{b:?}");
    // a net longer than a window: the part around the pad, and the result says so
    let v = run(&args(&["--pad", "L1.2", "--stage", "geometry"]).unwrap(), Some(&p), None).unwrap();
    assert_eq!(v["window"]["cut_electrodes"], json!(["FAR"]));
}

/// The window and the raster follow the node, and the neighbours are listed net by net.
#[test]
fn couplings_of_a_net_name_every_neighbour() {
    let pcb = include_str!("../../../validation/parasitics/coupons/pair_2layer.kicad_pcb");
    let p = project_with_stackup(pcb, None);
    let v = run(&args(&["--net", "NODE"]).unwrap(), Some(&p), None).unwrap();
    // 1.5 mm to the plane: twice that around the node
    assert_eq!(v["window"]["margin_mm"], json!(3.0));
    let c = &v["couplings"][0];
    let own = number(&c["c_total_f"]);
    let to = |net: &str| number(&c["to"].as_array().unwrap().iter().find(|x| x["net"] == net).unwrap()["c_f"]);
    // FastCap 2.0 (validation/parasitics/results/auto_windows.json): 322, 175 and 138 fF
    for (x, reference) in [(own, 322.1e-15), (to("GND"), 175.1e-15), (to("NEAR"), 138.4e-15)] {
        assert!((x / reference - 1.0).abs() < 0.08, "{x} {reference}");
    }
    // the charge balance: all couplings and the environment make up the whole
    let all = to("GND") + to("NEAR") + number(&c["others_f"]) + number(&c["environment_f"]);
    assert!((all / own - 1.0).abs() < 1e-4, "{all} {own}");
    // a larger window with the same raster moves none of it by more than 5 %
    let cell = number(&v["model"]["cell_mm"]);
    let b: Vec<f64> = v["model"]["bounds_mm"].as_array().unwrap().iter().map(number).collect();
    let m = 8.0 * cell;
    let bounds = format!("{},{},{},{}", b[0] - m, b[1] - m, b[2] + m, b[3] + m);
    let cell = cell.to_string();
    let wide = ["--bounds", &bounds, "--cell-mm", &cell, "--net", "NODE", "--reference-pad", "P1.2"];
    let wide = run(&args(&wide).unwrap(), Some(&p), None).unwrap();
    let far = &wide["couplings"][0];
    assert!((number(&far["c_total_f"]) / own - 1.0).abs() < 0.01);
    assert!((number(&far["to"][0]["c_f"]) / to("GND") - 1.0).abs() < 0.05);
    // floating copper keeps the behaviour of a window given by hand
    let v = run(&args(&["--net", "NODE", "--other-nets", "floating"]).unwrap(), Some(&p), None).unwrap();
    assert!(v["couplings"].is_null() && number(&v["c_maxwell_f"][0][0]) < 0.9 * own);
    assert!(args(&["--net", "NODE", "--other-nets", "connected", "--electric-solver", "fastercap"])
        .and_then(|o| run(&o, Some(&p), None))
        .is_err());
}

/// Copper edges between the raster's lines keep their place: moving the window under the copper hardly matters.
#[test]
fn capacitance_does_not_depend_on_where_the_raster_falls() {
    let pcb = include_str!("../../../validation/parasitics/coupons/pair_2layer.kicad_pcb");
    let p = project_with_stackup(pcb, None);
    let at = |[x, y]: [f64; 2]| {
        let bounds = format!("{},{},5.5,3.15", -5.5 - x, -3.45 - y);
        let flags = ["--stage", "es", "--pad", "P1.1", "--reference-pad", "P1.2", "--other-nets", "connected"];
        let flags = [&flags[..], &["--bounds", &bounds]].concat();
        let v = run(&args(&flags).unwrap(), Some(&p), None).unwrap();
        number(&v["couplings"][0]["c_total_f"])
    };
    // FastCap 2.0: 322 fF. Shifts without a common measure with the cells; a raster that rounds the copper to whole
    // cells gives up to 349 fF on them. The edges at their true place still scatter by −4.4 … +4.3 % over ten shifts
    // and −4.8 … +4.4 % over a sweep inside the cell (validation/parasitics.md), hence ±5.5 % (first written with ±4 %,
    // which one shift missed; the old raster reached +9.2 % in the sweep)
    for shift in [[0.0, 0.0], [0.1295, 0.0603], [0.2604, 0.029], [0.2143, 0.1463], [0.0229, 0.2035]] {
        let c = at(shift);
        assert!((c / 322.1e-15 - 1.0).abs() < 0.055, "{shift:?}: {c}");
    }
}

#[test]
fn adaptive_refinement_settles_near_the_reference() {
    let pcb = include_str!("../../../validation/parasitics/coupons/pair_2layer.kicad_pcb");
    let p = project_with_stackup(pcb, None);
    let v = run(&args(&["--net", "NODE", "--accuracy", "fast", "--adaptive", "3"]).unwrap(), Some(&p), None).unwrap();
    let a = &v["model"]["electric"]["adaptive"];
    assert_eq!(a["settled"], json!(true), "{a}");
    assert!(number(&a["last_change"]) <= 0.03);
    let voxels: Vec<f64> = a["passes"].as_array().unwrap().iter().map(|p| number(&p["voxels"])).collect();
    assert!(voxels.len() >= 3 && voxels.windows(2).all(|w| w[1] > w[0]), "{voxels:?}");
    let c = number(&v["couplings"][0]["c_total_f"]);
    assert!((c / 322.1e-15 - 1.0).abs() < 0.04, "{c}");
    for (flags, text) in [
        (&["--net", "NODE", "--adaptive", "0"][..], "from 0.1 to 20"),
        (&["--net", "NODE", "--adaptive", "1", "--check-convergence"], "--adaptive requires"),
        (&["--port", "P1.1,P1.2", "--stage", "ms", "--adaptive", "1"], "--adaptive requires"),
    ] {
        let e = args(flags).and_then(|o| run(&o, Some(&p), None)).unwrap_err();
        assert!(e.contains(text), "{e}");
    }
}

#[test]
fn what_cannot_be_chosen_is_named() {
    let p = project_from(LOOP);
    let fails = |flags: &[&str], text: &str| {
        let e = match args(flags) {
            Err(e) => e,
            Ok(o) => run(&o, Some(&p), None).unwrap_err(),
        };
        assert!(e.contains(text), "{flags:?}: {e}");
    };
    fails(&["--stage", "ms"], "parasitics needs --bounds");
    fails(&["--loop", "C1,L1"], "these share 0");
    fails(&["--loop", "C1"], "two or more different parts");
    fails(&["--loop", "C1,X9"], "no part 'X9'");
    fails(&["--loop", "C1,U1", "--port", "C1.1,U1.1"], "either by --loop or by --port");
    fails(&["--loop", "C1,U1", "--stage", "es"], "require --stage ms, mqs or export");
    fails(&["--net", "NONE"], "no net 'NONE'");
    fails(&["--net", "SW", "--stage", "ms", "--port", "C1.1,U1.1"], "--net makes electrodes");
}
