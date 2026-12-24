//! `kisi-validate pdn-net <board.kicad_pcb> <RAIL> [config.json] [cell mm]`: the PDN per IC of a rail with the elements of its AC
//! grid, as JSON, for a second solver (`validation/pdn_filter/compare.py`).

use kisi_core::{pdn::PdnParams, pdn_ic::pdn_ic, service};
use std::path::Path;

pub fn run(args: &[String]) {
    let die = |e: String| -> ! {
        eprintln!("pdn-net: {e}");
        std::process::exit(2)
    };
    let config = args.get(2).map(Path::new);
    let p = service::Project::load_with(Path::new(&args[0]), None, None, config, None).unwrap_or_else(|e| die(e));
    let run = service::power_run(&p, None).unwrap_or_else(|e| die(e));
    let net = p.board.net_name(p.net_id(&args[1]).unwrap_or_else(|e| die(e)));
    let setup = run.setups.iter().find(|s| s.net == net).unwrap_or_else(|| die(format!("{net}: no source or load")));
    let prm = PdnParams { network: true, ic_cell: args.get(3).and_then(|c| c.parse().ok()), ..Default::default() };
    let r = pdn_ic(&p.board, setup, &run.setups, &prm).unwrap_or_else(|e| die(e));
    println!("{}", serde_json::to_string(&r).unwrap());
}
