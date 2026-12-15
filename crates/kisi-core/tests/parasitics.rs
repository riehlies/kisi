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

fn project() -> Project {
    Project::from_texts(Inputs {
        pcb_path: "amp.kicad_pcb".into(),
        pcb: PCB.into(),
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
