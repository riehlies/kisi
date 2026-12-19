//! The `accuracy` block of every result: typical deviations of the extraction from its validation
//! (`data/accuracy.json`, section `parasitics`; `validation/parasitics.md`), by preset and quantity.

use crate::mesh::Mesh;
use crate::options::Accuracy;
use kisi_board::num::MU0;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::OnceLock;

const ACCURACY_JSON: &str = include_str!("../../../data/accuracy.json");

#[derive(Deserialize)]
struct PerPreset {
    fast: f64,
    standard: f64,
    fine: f64,
}

impl PerPreset {
    fn of(&self, a: Accuracy) -> f64 {
        match a {
            Accuracy::Fast => self.fast,
            Accuracy::Standard => self.standard,
            Accuracy::Fine => self.fine,
        }
    }
}

#[derive(Deserialize)]
struct Table {
    c_pct: PerPreset,
    c_small_coupling_pct: PerPreset,
    r_dc_pct: PerPreset,
    l_pct: PerPreset,
    r_ac_resolved_pct: PerPreset,
}

#[derive(Deserialize)]
struct File {
    parasitics: Table,
}

fn table() -> &'static Table {
    static T: OnceLock<File> = OnceLock::new();
    &T.get_or_init(|| serde_json::from_str(ACCURACY_JSON).expect("data/accuracy.json: parasitics")).parasitics
}

/// The frequency up to which the filaments resolve the skin depth: the largest filament dimension (the
/// thickest copper over the filaments through it, the widest branch over the filaments across it) equals the
/// skin depth δ = √(ρ / (π f μ0)) there. Above it the current crowding at the copper faces and edges is
/// not resolved and R(f) comes out low.
/// The branches counted are those of the islands that carry port current (`islands`).
pub(crate) fn skin_resolved_hz(mesh: &Mesh<'_>, depth: usize, width: usize, rho: f64, islands: &[bool]) -> f64 {
    let planar = mesh.edges.iter().filter(|e| {
        let (a, b) = (mesh.sites[e.a], mesh.sites[e.b]);
        a.layer == b.layer && islands[a.island]
    });
    let (thickest, widest) = planar.fold((0.0, 0.0), |(t, w): (f64, f64), e| (t.max(e.thickness), w.max(e.width)));
    let size = (thickest / depth as f64).max(widest / width as f64) * crate::mesh::MM;
    rho / (std::f64::consts::PI * MU0 * size * size)
}

pub(crate) fn hz_text(f: f64) -> String {
    match f {
        f if f >= 1e9 => format!("{:.3} GHz", f / 1e9),
        f if f >= 1e6 => format!("{:.3} MHz", f / 1e6),
        f if f >= 1e3 => format!("{:.3} kHz", f / 1e3),
        f => format!("{f:.0} Hz"),
    }
}

/// The block for a result: the quantities the stage computed, each with its typical deviation (%).
pub(crate) fn block(
    level: Accuracy,
    electric: bool,
    galvanic: bool,
    sweep: bool,
    ac_resolved_hz: Option<f64>,
) -> Value {
    let t = table();
    let mut b = json!({
        "level": level,
        "note": "typical deviations from kisi's validation (data/accuracy.json, validation/parasitics.md), not bounds",
    });
    if electric {
        b["c_pct"] = json!(t.c_pct.of(level));
        b["c_small_coupling_pct"] = json!(t.c_small_coupling_pct.of(level));
    }
    if galvanic {
        b["r_dc_pct"] = json!(t.r_dc_pct.of(level));
        b["l_pct"] = json!(t.l_pct.of(level));
    }
    if let (true, Some(f)) = (sweep, ac_resolved_hz) {
        b["r_ac"] = json!({
            "pct": t.r_ac_resolved_pct.of(level), "resolved_to_hz": f,
            "note": "R(f) above resolved_to_hz is too low: the filaments do not resolve the skin depth there",
        });
    }
    b
}
