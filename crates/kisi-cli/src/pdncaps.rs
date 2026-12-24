//! `kisi-validate pdn-caps <board.kicad_pcb> [config.json]`: every capacitor flag and connection warning of the PDN per
//! IC, one JSON line per supply net with a capacitor and an IC, for `validation/pdn_copper/compare.py`. Boards without
//! power data get a load of 10 mA at every IC, capacitors without a field 1 µF: only the connections count here.

use kisi_core::{pdn::PdnParams, pdn_ic::pdn_ic, pi, service};
use std::path::Path;

pub fn run(args: &[String]) {
    let die = |e: String| -> ! {
        eprintln!("pdn-caps: {e}");
        std::process::exit(2)
    };
    let config = args.get(1).map(Path::new);
    let mut p = service::Project::load_with(Path::new(&args[0]), None, None, config, None).unwrap_or_else(|e| die(e));
    // a capacitor with an unreadable value counts here too
    for f in p.board.footprints.iter_mut().filter(|f| f.reference.starts_with('C') && f.prop("PI_CAP").is_none()) {
        f.props.push(("PI_CAP".into(), "c=1u".into()));
    }
    let b = &p.board;
    let given = service::power_run(&p, None).map(|r| r.setups).unwrap_or_default();
    let made = pi::power_nets(b).into_iter().filter(|n| !n.ground).map(|n| {
        let mut ics: Vec<&str> = (b.pads.iter().filter(|q| b.net_name(q.net) == n.name))
            .map(|q| b.footprints[q.fp as usize].reference.as_str())
            .filter(|r| r.starts_with('U') || r.starts_with("IC"))
            .collect();
        ics.sort_unstable();
        ics.dedup();
        let load = |r: &str| pi::LoadSpec { refdes: r.into(), current: 0.01, pads: vec![], origin: "field".into() };
        pi::RailSetup {
            net: n.name.clone(),
            voltage: 1.0,
            loads: ics.into_iter().map(load).collect(),
            ..Default::default()
        }
    });
    let nets: Vec<pi::RailSetup> = if given.is_empty() { made.collect() } else { given.clone() };
    let prm = PdnParams { ic_npts: 20, fmax: 1e6, ..Default::default() };
    for s in nets.iter().filter(|s| !s.ground && !s.loads.is_empty()) {
        let t = std::time::Instant::now();
        let r = match pdn_ic(b, s, &given, &prm) {
            Ok(r) => r,
            Err(e) => {
                println!("{}", serde_json::json!({"net": s.net, "error": e}));
                continue;
            }
        };
        let flags = |c: &kisi_core::pdn_ic::CapResult| -> Vec<String> {
            let on = |f: &&String| f.contains("connected") || f.contains("copper");
            c.flags.iter().filter(on).cloned().collect()
        };
        let caps: Vec<_> = (r.caps.iter().map(|c| (c, flags(c))).filter(|x| !x.1.is_empty()))
            .map(|(c, f)| serde_json::json!({"ref": c.refdes, "net": c.net, "at": c.at, "flags": f}))
            .collect();
        let warnings: Vec<&String> =
            r.warnings.iter().filter(|w| w.contains("supply pins") || w.contains("AC grid")).collect();
        println!(
            "{}",
            serde_json::json!({"net": r.net, "caps": r.caps.len(), "nodes": r.nodes, "cell_mm": r.cell_mm, "s": t.elapsed().as_secs_f64(),
                "ics": r.ports.iter().map(|p| (&p.refdes, &p.net)).collect::<Vec<_>>(), "flagged": caps, "warnings": warnings})
        );
    }
}
