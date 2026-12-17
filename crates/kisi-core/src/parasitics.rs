//! PCB input for local parasitic extraction. Coordinates match the board model (mm, y down).

use crate::board::{pad_polygons, Track, Via};
use crate::geom::{clip_ring, BBox, P};
use crate::Board;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::str::FromStr;

mod electric;
mod external;
pub use external::SolverJob;
mod iterative;
mod magnetic;
mod reference;
pub use reference::MqsReference;
mod mesh;
mod spice;
mod volume;

/// A rectangular extraction window in KiCad coordinates, ordered as `[xmin, ymin, xmax, ymax]`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(try_from = "[f64; 4]", into = "[f64; 4]")]
pub struct Window([f64; 4]);

impl TryFrom<[f64; 4]> for Window {
    type Error = String;

    fn try_from(b: [f64; 4]) -> Result<Self, Self::Error> {
        if b.iter().all(|v| v.is_finite()) && b[0] < b[2] && b[1] < b[3] {
            Ok(Self(b))
        } else {
            Err("--bounds needs finite coordinates with xmin < xmax and ymin < ymax".into())
        }
    }
}

impl From<Window> for [f64; 4] {
    fn from(window: Window) -> Self {
        window.0
    }
}

impl FromStr for Window {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || "--bounds needs four comma-separated coordinates in mm (XMIN,YMIN,XMAX,YMAX)".to_string();
        let mut b = [0.0; 4];
        let mut parts = s.split(',');
        for value in &mut b {
            *value = parts.next().ok_or_else(invalid)?.trim().parse().map_err(|_| invalid())?;
        }
        if parts.next().is_some() {
            return Err(invalid());
        }
        Self::try_from(b)
    }
}

impl Window {
    fn candidate<T>(self, source_index: usize, bounds: BBox, margin: f64, geometry: T) -> Option<Candidate<T>> {
        let [xmin, ymin, xmax, ymax] = self.0;
        let [x0, y0] = bounds.min.map(|x| x - margin);
        let [x1, y1] = bounds.max.map(|x| x + margin);
        (bounds.is_valid() && x0 <= xmax && y0 <= ymax && x1 >= xmin && y1 >= ymin).then_some(Candidate {
            source_index,
            extends_outside_window: x0 < xmin || y0 < ymin || x1 > xmax || y1 > ymax,
            geometry,
        })
    }
}

#[derive(Serialize)]
struct Candidate<T> {
    source_index: usize,
    extends_outside_window: bool,
    geometry: T,
}

#[derive(Serialize)]
struct PadGeometry<'a> {
    reference: &'a str,
    number: &'a str,
    at: P,
    polygons: Vec<Vec<P>>,
    layers: &'a [u16],
    net: u32,
    drill: f64,
    plated: bool,
}

#[derive(Serialize)]
struct ZoneGeometry<'a> {
    layer: u16,
    net: u32,
    points: Cow<'a, [P]>,
}

#[derive(Serialize)]
struct Terminal<'a> {
    name: &'a str,
    /// `source_index` of each matching pad instance. Several instances can share a pad number.
    pad_indices: Vec<usize>,
}

/// Local board geometry, with filled zones clipped to the extraction window.
#[derive(Serialize)]
pub(crate) struct Region<'a> {
    bounds: Window,
    nets: &'a [String],
    outline: &'a [Vec<P>],
    tracks: Vec<Candidate<&'a Track>>,
    vias: Vec<Candidate<&'a Via>>,
    pads: Vec<Candidate<PadGeometry<'a>>>,
    zones: Vec<Candidate<ZoneGeometry<'a>>>,
    terminals: Vec<Terminal<'a>>,
    reference_pad: Option<Terminal<'a>>,
}

/// Select geometry independently of net or terminal names, so adjacent conductors remain in the model.
pub(crate) fn prepare<'a>(
    board: &'a Board,
    bounds: Window,
    pad_names: &'a [String],
    reference_pad: Option<&'a str>,
) -> Result<Region<'a>, String> {
    let tracks = board
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| !track.pad)
        .filter_map(|(i, t)| bounds.candidate(i, BBox::of(&[t.a, t.b]), t.width * 0.5, t))
        .collect();
    let vias = board
        .vias
        .iter()
        .enumerate()
        .filter_map(|(i, v)| bounds.candidate(i, BBox::of(&[v.at]), v.size.max(v.drill) * 0.5, v))
        .collect();
    let zones = board
        .zones
        .iter()
        .enumerate()
        .filter_map(|(i, z)| {
            let geometry = ZoneGeometry { layer: z.layer, net: z.net, points: Cow::Borrowed(&z.pts) };
            let mut candidate = bounds.candidate(i, z.bbox, 0.0, geometry)?;
            if candidate.extends_outside_window {
                let [xmin, ymin, xmax, ymax] = bounds.0;
                let mut points = clip_ring(&z.pts, bounds.0);
                // Interpolated intersections can round a few ulps past a window edge.
                for [x, y] in &mut points {
                    *x = x.clamp(xmin, xmax);
                    *y = y.clamp(ymin, ymax);
                }
                candidate.geometry.points = Cow::Owned(points);
            }
            (candidate.geometry.points.len() >= 3).then_some(candidate)
        })
        .collect();
    let pads: Vec<_> = board
        .pads
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let polygons = pad_polygons(p);
            let mut bbox = BBox::empty();
            for point in polygons.iter().flatten() {
                bbox.add(*point);
            }
            if p.drill > 0.0 {
                let r = p.drill * 0.5;
                bbox.add(p.at.map(|x| x - r));
                bbox.add(p.at.map(|x| x + r));
            }
            let geometry = PadGeometry {
                reference: &board.footprints[p.fp as usize].reference,
                number: &p.number,
                at: p.at,
                polygons,
                layers: &p.layers,
                net: p.net,
                drill: p.drill,
                plated: p.plated,
            };
            bounds.candidate(i, bbox, 0.0, geometry)
        })
        .collect();

    let mut pad_indices = HashMap::<String, Vec<usize>>::new();
    for candidate in &pads {
        let p = &candidate.geometry;
        if !p.number.is_empty() && (p.drill == 0.0 || p.plated) {
            pad_indices.entry(format!("{}.{}", p.reference, p.number)).or_default().push(candidate.source_index);
        }
    }
    let terminal = |name| {
        let pad_indices = pad_indices.get(name).ok_or_else(|| format!("copper pad '{name}' not found in --bounds"))?;
        Ok::<_, String>(Terminal { name, pad_indices: pad_indices.clone() })
    };
    let mut seen = HashSet::new();
    let terminals = pad_names
        .iter()
        .map(|name| {
            if !seen.insert(name) {
                return Err(format!("duplicate --pad '{name}'"));
            }
            terminal(name.as_str())
        })
        .collect::<Result<_, _>>()?;
    let reference_pad = reference_pad.map(terminal).transpose()?;

    Ok(Region {
        bounds,
        nets: &board.nets,
        outline: &board.outline,
        tracks,
        vias,
        pads,
        zones,
        terminals,
        reference_pad,
    })
}

/// Shared options specific to the local parasitics command.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SolveOpts {
    pub stage: Option<Stage>,
    pub ports: Vec<String>,
    pub cell_mm: Option<f64>,
    pub air_mm: Option<f64>,
    pub boundary: Option<Boundary>,
    pub electric_solver: Option<ElectricBackend>,
    pub refine_xy: Option<u8>,
    pub check_convergence: bool,
    pub frequencies: Option<Vec<f64>>,
    pub sigma_sm: Option<f64>,
    pub eqs_at_hz: Option<f64>,
    pub plating_um: Option<f64>,
    pub filaments: Option<usize>,
    pub width_filaments: Option<usize>,
    pub separate_filaments: bool,
    pub length_filaments: Option<usize>,
    pub filament_axis: Option<FilamentAxis>,
    pub edge_filaments: bool,
    pub via_filaments: Option<usize>,
    pub mqs_current_port: Option<usize>,
    pub mqs_reference: Option<String>,
    pub mqs_reference_data: Option<MqsReference>,
    pub surface_filaments: bool,
    pub volume_inductance: bool,
    pub spread_vias: bool,
    pub mqs_solver: Option<MqsSolver>,
    pub mqs_far_angle: Option<f64>,
    pub port_contact: Option<PortContact>,
    pub workers: Option<usize>,
    pub ram_budget_mib: Option<usize>,
    pub external_report: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Geometry,
    Es,
    Ms,
    Export,
    Mqs,
    Eqs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Boundary {
    Grounded,
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PortContact {
    Point,
    Area,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MqsSolver {
    Dense,
    Compressed,
    Fasterhenry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ElectricBackend {
    FiniteVolume,
    Fastercap,
}

impl FromStr for ElectricBackend {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "finite-volume" => Ok(Self::FiniteVolume),
            "fastercap" => Ok(Self::Fastercap),
            _ => Err("--electric-solver must be finite-volume or fastercap".into()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilamentAxis {
    X,
    Y,
}

impl FromStr for FilamentAxis {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "x" => Ok(Self::X),
            "y" => Ok(Self::Y),
            _ => Err("--filament-axis must be x or y".into()),
        }
    }
}

impl FromStr for MqsSolver {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "dense" => Ok(Self::Dense),
            "compressed" => Ok(Self::Compressed),
            "fasterhenry" => Ok(Self::Fasterhenry),
            _ => Err("--mqs-solver must be dense, compressed or fasterhenry".into()),
        }
    }
}

impl FromStr for PortContact {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "point" => Ok(Self::Point),
            "area" => Ok(Self::Area),
            _ => Err("--port-contact must be point or area".into()),
        }
    }
}

impl FromStr for Boundary {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "grounded" => Ok(Self::Grounded),
            "open" => Ok(Self::Open),
            _ => Err("--boundary must be grounded or open".into()),
        }
    }
}

impl FromStr for Stage {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "geometry" => Ok(Self::Geometry),
            "es" => Ok(Self::Es),
            "ms" => Ok(Self::Ms),
            "export" => Ok(Self::Export),
            "mqs" => Ok(Self::Mqs),
            "eqs" => Ok(Self::Eqs),
            _ => Err("--stage must be geometry, es, ms, export, mqs or eqs".into()),
        }
    }
}

impl SolveOpts {
    pub(crate) fn specified(&self) -> bool {
        self.stage.is_some()
            || !self.ports.is_empty()
            || self.cell_mm.is_some()
            || self.air_mm.is_some()
            || self.boundary.is_some()
            || self.electric_solver.is_some()
            || self.refine_xy.is_some()
            || self.check_convergence
            || self.frequencies.is_some()
            || self.sigma_sm.is_some()
            || self.eqs_at_hz.is_some()
            || self.plating_um.is_some()
            || self.filaments.is_some()
            || self.width_filaments.is_some()
            || self.separate_filaments
            || self.length_filaments.is_some()
            || self.filament_axis.is_some()
            || self.edge_filaments
            || self.via_filaments.is_some()
            || self.mqs_current_port.is_some()
            || self.mqs_reference.is_some()
            || self.mqs_reference_data.is_some()
            || self.surface_filaments
            || self.volume_inductance
            || self.spread_vias
            || self.mqs_solver.is_some()
            || self.mqs_far_angle.is_some()
            || self.port_contact.is_some()
            || self.workers.is_some()
            || self.ram_budget_mib.is_some()
    }

    pub(crate) fn validate(&self, format: Option<&str>, out: Option<&str>) -> Result<(), String> {
        let stage = self.stage.unwrap_or(Stage::Geometry);
        let mqs_spice = stage == Stage::Export && format == Some("mqs-spice");
        let layered_deck = stage == Stage::Export && format == Some("fastercap-layered");
        let bem_deck = matches!(format, Some("fastercap" | "fastercap-layered"));
        let eqs_spice = stage == Stage::Export && !bem_deck && self.eqs_at_hz.is_some();
        let external_cap = self.electric_solver == Some(ElectricBackend::Fastercap);
        let external_mqs = self.mqs_solver == Some(MqsSolver::Fasterhenry);
        let electric = matches!(stage, Stage::Es | Stage::Eqs | Stage::Export);
        let sweep = matches!(stage, Stage::Mqs | Stage::Eqs) || mqs_spice;
        if (format.is_some() || out.is_some()) && stage != Stage::Export {
            return Err("parasitics --format and --out require --stage export".into());
        }
        if format.is_some_and(|x| !matches!(x, "spice" | "fastercap" | "fastercap-layered" | "mqs-spice")) {
            return Err("parasitics --format must be spice, mqs-spice, fastercap or fastercap-layered".into());
        }
        if self.air_mm.is_some() && !electric {
            return Err("--air-mm requires --stage es, eqs or export".into());
        }
        if self.boundary.is_some() && (!electric || bem_deck) {
            return Err("--boundary requires --stage es, eqs or SPICE export; FasterCap decks are open".into());
        }
        if self.electric_solver.is_some() && (!electric || bem_deck) {
            return Err("--electric-solver applies to ES, EQS and SPICE export".into());
        }
        if external_cap
            && (stage == Stage::Eqs
                || eqs_spice
                || self.boundary == Some(Boundary::Grounded)
                || self.air_mm.is_some()
                || self.check_convergence)
        {
            return Err("FasterCap requires open electrostatics; run each --refine-xy level separately".into());
        }
        if external_mqs
            && (stage != Stage::Mqs
                || self.separate_filaments
                || self.volume_inductance
                || self.mqs_current_port.is_some()
                || self.ram_budget_mib.is_some())
        {
            return Err("fasterhenry applies to MQS sweeps with its own filament and coupling model; omit --separate-filaments, --volume-inductance, --mqs-current-port and --ram-budget-mib".into());
        }
        if self.refine_xy.is_some_and(|n| !(1..=3).contains(&n)) {
            return Err("--refine-xy needs an integer from 1 through 3".into());
        }
        if self.refine_xy.is_some()
            && !layered_deck
            && !external_cap
            && (self.boundary != Some(Boundary::Open) || !electric)
        {
            return Err("--refine-xy requires an open electric solve or --format fastercap-layered".into());
        }
        if layered_deck && self.air_mm.is_some() {
            return Err("--air-mm applies to a finite field box; fastercap-layered uses infinity".into());
        }
        if self.check_convergence && (stage != Stage::Es || self.refine_xy.is_none()) {
            return Err("--check-convergence requires --stage es and --refine-xy".into());
        }
        if self.eqs_at_hz.is_some_and(|f| {
            let omega = std::f64::consts::TAU * f;
            f <= 0.0 || !(2.0 * omega).is_finite() || !omega.recip().is_finite()
        }) {
            return Err("--eqs-at needs a positive finite frequency in Hz".into());
        }
        if self.eqs_at_hz.is_some() && !eqs_spice {
            return Err("--eqs-at requires --stage export with a SPICE format".into());
        }
        if self.sigma_sm.is_some() && stage != Stage::Eqs && !eqs_spice {
            return Err("--sigma-sm requires --stage eqs or --stage export --eqs-at".into());
        }
        if (self.filaments.is_some() || self.width_filaments.is_some() || self.surface_filaments)
            && stage != Stage::Mqs
            && !mqs_spice
        {
            return Err(
                "--filaments, --width-filaments and --surface-filaments require --stage mqs or --stage export --format mqs-spice".into()
            );
        }
        if !matches!(stage, Stage::Ms | Stage::Mqs | Stage::Export) && !self.ports.is_empty() {
            return Err("--port requires --stage ms, mqs or export".into());
        }
        if self.separate_filaments && stage != Stage::Mqs && !mqs_spice {
            return Err("--separate-filaments requires --stage mqs or --stage export --format mqs-spice".into());
        }
        if (self.length_filaments.is_some() || self.filament_axis.is_some()) && !self.separate_filaments {
            return Err("--length-filaments and --filament-axis require --separate-filaments".into());
        }
        if self.edge_filaments && !self.separate_filaments && !external_mqs {
            return Err("--edge-filaments requires --separate-filaments or --mqs-solver fasterhenry".into());
        }
        if self.via_filaments.is_some() && !self.separate_filaments {
            return Err("--via-filaments requires --separate-filaments".into());
        }
        if self.edge_filaments && self.width_filaments.unwrap_or(1) < 2 {
            return Err("--edge-filaments requires at least two --width-filaments".into());
        }
        if self.via_filaments.is_some_and(|n| !(1..=4).contains(&n)) {
            return Err("--via-filaments needs an integer from 1 through 4".into());
        }
        if self.spread_vias && self.via_filaments.is_some() {
            return Err("select either --spread-vias or --via-filaments".into());
        }
        if self.length_filaments.is_some_and(|n| !(1..=12).contains(&n)) {
            return Err("--length-filaments needs an integer from 1 through 12".into());
        }
        if self.mqs_current_port.is_some_and(|n| stage != Stage::Mqs || !(1..=self.ports.len()).contains(&n)) {
            return Err("--mqs-current-port requires --stage mqs and the one-based index of a --port".into());
        }
        if (self.mqs_reference.is_some() || self.mqs_reference_data.is_some()) && !mqs_spice {
            return Err("--mqs-reference requires --stage export --format mqs-spice".into());
        }
        if self.port_contact.is_some() && self.ports.is_empty() {
            return Err("--port-contact requires at least one --port PLUS,MINUS".into());
        }
        if self.volume_inductance && self.ports.is_empty() {
            return Err("--volume-inductance requires at least one --port PLUS,MINUS".into());
        }
        if self.spread_vias && self.ports.is_empty() {
            return Err("--spread-vias requires at least one --port PLUS,MINUS".into());
        }
        if self.mqs_solver.is_some() && stage != Stage::Mqs && !mqs_spice {
            return Err("--mqs-solver requires --stage mqs or --stage export --format mqs-spice".into());
        }
        if let Some(angle) = self.mqs_far_angle {
            if self.mqs_solver != Some(MqsSolver::Compressed) {
                return Err("--mqs-far-angle requires --mqs-solver compressed".into());
            }
            if !(0.0..=0.4).contains(&angle) {
                return Err("--mqs-far-angle needs a number from 0 through 0.4".into());
            }
        }
        if self.workers.is_some_and(|count| count == 0) {
            return Err("--workers needs a positive integer".into());
        }
        if self.ram_budget_mib == Some(0) {
            return Err("--ram-budget-mib needs a positive integer".into());
        }
        if (self.workers.is_some() || self.ram_budget_mib.is_some()) && !matches!(stage, Stage::Mqs | Stage::Eqs) {
            return Err("--workers and --ram-budget-mib require --stage mqs or eqs".into());
        }
        if stage == Stage::Geometry && (self.cell_mm.is_some() || self.plating_um.is_some()) {
            return Err("--cell-mm and --plating-um require a solver or export stage".into());
        }
        for (name, value) in [("--cell-mm", self.cell_mm), ("--air-mm", self.air_mm), ("--plating-um", self.plating_um)]
        {
            if value.is_some_and(|x| !x.is_finite() || x <= 0.0) {
                return Err(format!("{name} needs a positive finite number"));
            }
        }
        if self.sigma_sm.is_some_and(|s| !s.is_finite() || s < 0.0) {
            return Err("--sigma-sm needs a nonnegative finite conductivity in S/m".into());
        }
        if self.filaments.is_some_and(|n| !(1..=12).contains(&n)) {
            return Err("--filaments needs an integer from 1 through 12".into());
        }
        if self.width_filaments.is_some_and(|n| !(1..=12).contains(&n)) {
            return Err("--width-filaments needs an integer from 1 through 12".into());
        }
        if sweep != self.frequencies.is_some() {
            return Err("--frequencies applies to --stage mqs, --stage eqs and --stage export --format mqs-spice and is required there".into());
        }
        if let Some(f) = &self.frequencies {
            if f.is_empty()
                || f.len() > 32
                || f.iter().any(|x| !(std::f64::consts::TAU * x).is_finite() || *x < 0.0)
                || f.windows(2).any(|p| p[0] >= p[1])
            {
                return Err(
                    "--frequencies needs 1 to 32 distinct nonnegative frequencies in ascending order (Hz)".into()
                );
            }
            if mqs_spice && f.last() == Some(&0.0) {
                return Err("--format mqs-spice needs at least one positive --frequencies sample".into());
            }
        }
        if mqs_spice && self.ports.is_empty() {
            return Err("--format mqs-spice requires at least one --port PLUS,MINUS".into());
        }
        if self.ports.len() > 24 {
            return Err("parasitics supports up to 24 port pairs per solve".into());
        }
        Ok(())
    }

    fn worker_memory_mib(&self) -> usize {
        // Planning allowances for a worker's factor, board copy and WASM memory.
        // Allow for sparse fill on a large conductive-EQS grid, using the reference benchmarks.
        match self.stage {
            Some(Stage::Eqs) => 1280,
            _ if self.mqs_solver == Some(MqsSolver::Compressed) => 256,
            _ => 192,
        }
    }

    pub(crate) fn worker_limit(&self) -> usize {
        let Some(budget) = self.ram_budget_mib else { return self.workers.unwrap_or(1) };
        let frequencies = self.frequencies.as_ref().map_or(1, Vec::len);
        if self.stage == Some(Stage::Eqs) && self.sigma_sm.unwrap_or(0.0) == 0.0 {
            return 1;
        }
        (budget.saturating_sub(80) / self.worker_memory_mib())
            .max(1)
            .min(self.workers.unwrap_or(frequencies))
            .min(frequencies)
    }
}

fn frequency_batches<T: Send>(
    frequencies: &[f64],
    workers: usize,
    solve: impl Fn(&[f64]) -> Result<Vec<T>, String> + Sync,
) -> Result<Vec<T>, String> {
    let workers = workers.min(std::thread::available_parallelism().map_or(1, usize::from));
    if workers <= 1 || frequencies.len() <= 1 {
        return solve(frequencies);
    }
    let batches: Vec<_> = frequencies.chunks(frequencies.len().div_ceil(workers)).collect();
    let mut result = Vec::with_capacity(frequencies.len());
    for batch in crate::par::par_map_with(&batches, workers, |batch| solve(batch)) {
        result.extend(batch?);
    }
    Ok(result)
}

fn port_pair(s: &str) -> Result<(&str, &str), String> {
    let bad = || format!("--port '{s}' needs two distinct pad names in PLUS,MINUS order");
    let (a, b) = s.split_once(',').ok_or_else(bad)?;
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() || b.is_empty() || a == b || b.contains(',') {
        return Err(bad());
    }
    Ok((a, b))
}

pub(crate) fn run(pr: &crate::service::Project, o: &crate::commands::Opts) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let q = &o.parasitics;
    q.validate(o.format.as_deref(), o.out.as_deref())?;
    let stage = q.stage.unwrap_or(Stage::Geometry);
    let bounds = o.bounds.ok_or("parasitics needs --bounds XMIN,YMIN,XMAX,YMAX (mm)")?;
    let board = &pr.board;

    let pairs = q.ports.iter().map(|p| port_pair(p)).collect::<Result<Vec<_>, _>>()?;
    if let Some(reference) = &q.mqs_reference_data {
        reference.validate(&pairs, q.frequencies.as_ref().and_then(|fs| fs.last()).copied().unwrap_or(0.0))?;
    } else if q.mqs_reference.is_some() {
        return Err("MQS reference data was not loaded".into());
    }
    let mut pad_names = o.pads.clone();
    for name in pairs.iter().flat_map(|&(a, b)| [a, b]) {
        if !pad_names.iter().any(|p| p == name) && o.reference_pad.as_deref() != Some(name) {
            pad_names.push(name.into());
        }
    }
    let region = prepare(board, bounds, &pad_names, o.reference_pad.as_deref())?;
    let mut result = json!({
        "board": pr.name, "stage": stage, "units": "mm",
        "stackup": board.stackup(), "stackup_used": crate::service::stackup_used(pr), "warnings": board.warnings
    });
    if stage == Stage::Geometry {
        result["region"] = json!(region);
        return Ok(result);
    }

    let find = |name| {
        region
            .terminals
            .iter()
            .chain(&region.reference_pad)
            .find(|t| t.name == name)
            .ok_or_else(|| format!("unknown terminal '{name}'"))
    };
    let mut selected = o.pads.iter().map(|s| find(s.as_str())).collect::<Result<Vec<_>, _>>()?;
    if let Some(reference) = region.reference_pad.as_ref() {
        if !selected.iter().any(|t| t.name == reference.name) {
            selected.push(reference);
        }
    }
    if selected.len() > 24 {
        return Err("parasitics supports up to 24 selected electric pad labels per solve".into());
    }
    let layered_deck = stage == Stage::Export && o.format.as_deref() == Some("fastercap-layered");
    let fastercap = layered_deck || (stage == Stage::Export && o.format.as_deref() == Some("fastercap"));
    let external_cap = q.electric_solver == Some(ElectricBackend::Fastercap);
    let mqs_spice = stage == Stage::Export && o.format.as_deref() == Some("mqs-spice");
    if fastercap && !pairs.is_empty() {
        return Err("FasterCap exports electric geometry; omit --port".into());
    }
    if matches!(stage, Stage::Es | Stage::Eqs) && selected.is_empty() {
        return Err("select at least one electric electrode with --pad or --reference-pad".into());
    }
    if q.eqs_at_hz.is_some() && selected.is_empty() {
        return Err("select at least one --pad or --reference-pad with --eqs-at".into());
    }
    if external_cap && selected.is_empty() {
        return Err("select at least one --pad or --reference-pad with FasterCap".into());
    }
    if matches!(stage, Stage::Ms | Stage::Mqs) && pairs.is_empty() {
        return Err("select at least one galvanic terminal pair with --port PLUS,MINUS".into());
    }
    if stage == Stage::Export && selected.is_empty() && pairs.is_empty() && !fastercap {
        return Err("select at least one --pad, --reference-pad or --port for SPICE export".into());
    }
    let [x0, y0, x1, y1] = bounds.0;
    let extent = (x1 - x0).max(y1 - y0);
    if !extent.is_finite() {
        return Err("extraction window size must be finite".into());
    }
    let cell = q.cell_mm.unwrap_or((extent / 16.0).clamp(0.10, 0.5));
    let boundary = if layered_deck || external_cap { Boundary::Open } else { q.boundary.unwrap_or(Boundary::Grounded) };
    let air = q.air_mm.unwrap_or(match boundary {
        Boundary::Grounded => (extent * 0.25).max(cell * 2.0),
        Boundary::Open => (extent * 2.0).max(cell * 8.0),
    });
    let plating = q.plating_um.unwrap_or(crate::pi::PiParams::default().plating_um);
    let contact = q.port_contact.unwrap_or(PortContact::Point);
    let refinement = q.refine_xy.unwrap_or(0);
    let mesh = mesh::build(
        &region,
        board.stackup(),
        cell,
        plating,
        contact == PortContact::Area,
        refinement > 0,
        q.spread_vias,
    )?;
    let ports = pairs
        .iter()
        .map(|&(a, b)| magnetic::Port::from_terminals(&mesh, find(a)?, find(b)?, contact))
        .collect::<Result<Vec<_>, String>>()?;

    result["model"] = json!({
        "estimated": true, "bounds_mm": bounds, "cell_mm": cell,
        "copper_cells": mesh.sites.len(), "islands": mesh.islands,
        "via_plating_um": plating, "copper_resistivity_ohm_m": mesh.rho,
        "cut_candidates": region.tracks.iter().filter(|x| x.extends_outside_window).count()
            + region.zones.iter().filter(|x| x.extends_outside_window).count()
            + region.pads.iter().filter(|x| x.extends_outside_window).count()
            + region.vias.iter().filter(|x| x.extends_outside_window).count()
    });
    if let Some(budget) = q.ram_budget_mib {
        let per_worker = q.worker_memory_mib();
        result["model"]["worker_plan"] = json!({
            "budget_mib": budget, "base_allowance_mib": 80, "per_worker_allowance_mib": per_worker,
            "worker_limit": q.worker_limit(),
        });
        if budget < 80 + per_worker {
            result["warnings"]
                .as_array_mut()
                .unwrap()
                .push(json!("the RAM budget is below the planning allowance for one worker; running serially"));
        }
    }
    if !ports.is_empty() {
        result["ports"] = json!(ports.iter().map(|p| [p.plus, p.minus]).collect::<Vec<_>>());
        result["model"]["port_contact"] = json!(contact);
        if q.spread_vias {
            result["model"]["via_contact"] = json!("distributed annulus");
        }
        result["model"]["magnetic"] = json!(if q.volume_inductance {
            "Copper sheet current graph with volume-integrated near partial inductances and explicit returns"
        } else {
            "Copper sheet current graph and regularised partial inductances; explicit copper returns only"
        });
    }
    let to_pairs = |a: &[Vec<crate::num::Cx>]| {
        a.iter().map(|row| row.iter().map(|x| [x.re, x.im]).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    let mut upper = q.eqs_at_hz.map_or(0.0, |f| 2.0 * f);
    if let Some(freq) = q.frequencies.as_deref() {
        result["frequencies_hz"] = json!(freq);
        upper = upper.max(freq[freq.len() - 1]);
    }
    if upper > 0.0 {
        let er = board.stackup().dielectrics.iter().map(|d| d.epsilon_r).fold(1.0, f64::max);
        if upper * extent.hypot(board.stackup().total_thickness()) * mesh::MM * er.sqrt() > crate::num::C0 / 10.0 {
            result["warnings"].as_array_mut().unwrap().push(json!("window exceeds a tenth of the shortest estimated wavelength; the quasistatic approximation may be inaccurate"));
        }
    }
    let electric = matches!(stage, Stage::Es | Stage::Eqs | Stage::Export) && (!selected.is_empty() || fastercap);
    let mut capacitance = None;
    let mut eqs_model = None;
    let mut electrodes = None;
    let mut output = None;
    if electric {
        let labels = electric::Electrodes::from_terminals(&mesh, &selected)?;
        let field = electric::Field::new(&mesh, air, boundary, refinement)?;
        result["electrodes"] = json!(labels.names);
        result["physical_reference_pad"] = json!(o.reference_pad);
        result["model"]["electric"] = json!({
            "method": if layered_deck { "Raster conductor and dielectric interface panels" } else if fastercap {
                "Raster conductor surfaces in homogeneous air"
            } else { "Layered finite-volume electric field" },
            "voxels_xyz": field.size(), "air_mm": air,
            "xy_refinement_level": refinement,
            "outer_boundary": if fastercap { "infinity" } else if boundary == Boundary::Open {
                "open approximation (graded air and monopole Robin boundary)"
            } else { "zero potential on the bounding box" },
            "unselected_islands": if fastercap { "included in conductor deck; set their boundary condition externally" } else { "floating, zero net terminal current or charge" }
        });
        if external_cap {
            let Some(report) = &q.external_report else {
                let deck = field.fastercap_layered(&labels, 1.0)?;
                return Ok(json!({"_field_solver": SolverJob::fastercap(deck.files)}));
            };
            let (c, upstream) = external::capacitance(report, mesh.islands, labels.names.len())?;
            result["model"]["electric"] = json!({
                "method": "JKU FasterCap with layered conductor and dielectric panels",
                "solver": "fastercap", "outer_boundary": "infinity", "xy_refinement_level": refinement,
                "unselected_islands": "floating, zero net terminal charge", "upstream": upstream,
            });
            result["c_maxwell_f"] =
                json!(c.iter().map(|row| row.iter().map(|x| x.re).collect::<Vec<_>>()).collect::<Vec<_>>());
            result["c_to_environment_f"] =
                json!(c.iter().map(|row| row.iter().map(|x| x.re).sum::<f64>()).collect::<Vec<_>>());
            capacitance = Some(c);
        } else if layered_deck {
            let deck = field.fastercap_layered(&labels, mesh::MM)?;
            result["format"] = json!("fastercap-layered");
            result["deck"] = json!("stackup.lst");
            result["conductor_order"] = json!(deck.conductor_order);
            let model = result["model"]["electric"].as_object_mut().unwrap();
            model.remove("air_mm");
            model.insert("conductor_panels".into(), json!(deck.conductor_panels));
            model.insert("dielectric_panels".into(), json!(deck.dielectric_panels));
            if let Some(dir) = &o.out {
                result["_files"] = json!({"dir": dir, "files": deck.files});
            } else {
                result["files"] = json!(deck.files);
            }
        } else if fastercap {
            output = Some(("fastercap", field.fastercap(&labels)?));
        } else if stage == Stage::Eqs {
            let sigma = q.sigma_sm.unwrap_or(0.0);
            let y = field.prepare(&labels).sweep(q.frequencies.as_deref().unwrap(), sigma, q.worker_limit())?;
            result["model"]["laminate_conductivity_s_per_m"] = json!(sigma);
            result["y_e_s"] = json!(y.iter().map(|m| to_pairs(m)).collect::<Vec<_>>());
        } else if let Some(frequency) = q.eqs_at_hz {
            let sigma = q.sigma_sm.unwrap_or(0.0);
            let fit = spice::calibrate_eqs(&mut field.prepare(&labels), frequency, sigma)?;
            result["model"]["laminate_conductivity_s_per_m"] = json!(sigma);
            result["model"]["eqs_calibration"] = json!({
                "reference_hz": frequency, "relaxation_s": fit.relaxation_s, "verification": fit.verification
            });
            if fit.verification.iter().any(|p| p.max_port_scaled_error > 0.05) {
                result["warnings"].as_array_mut().unwrap().push(json!("calibrated EQS circuit exceeds 5% port-scaled error at a checked frequency; inspect model.eqs_calibration.verification"));
            }
            if fit.relaxation_s.is_some()
                && q.frequencies
                    .as_ref()
                    .is_some_and(|fs| fs.iter().any(|&f| f > 0.0 && !(0.5..=2.0).contains(&(f / frequency))))
            {
                result["warnings"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("MQS samples extend beyond the checked AC band of the calibrated EQS circuit"));
            }
            eqs_model = Some(fit.network);
        } else {
            let c = field.prepare(&labels).solve(electric::Excitation::Static)?;
            let matrix: Vec<Vec<f64>> = c.iter().map(|row| row.iter().map(|x| x.re).collect()).collect();
            if q.check_convergence {
                let coarse = electric::Field::new(&mesh, air, boundary, refinement - 1)?;
                let previous = coarse.prepare(&labels).solve(electric::Excitation::Static)?;
                let delta: Vec<Vec<_>> = matrix
                    .iter()
                    .zip(&previous)
                    .map(|(row, before)| row.iter().zip(before).map(|(fine, coarse)| fine - coarse.re).collect())
                    .collect();
                result["model"]["electric"]["convergence"] = json!({
                    "previous_voxels_xyz": coarse.size(), "c_delta_f": delta,
                });
            }
            result["c_maxwell_f"] = json!(matrix);
            result["c_to_environment_f"] = json!(matrix.iter().map(|row| row.iter().sum::<f64>()).collect::<Vec<_>>());
            capacitance = Some(c);
        }
        electrodes = Some(labels);
    }
    let mut rl_model = None;
    if matches!(stage, Stage::Ms | Stage::Export) && !mqs_spice && !ports.is_empty() {
        let m = magnetic::dc(&mesh, &ports, q.volume_inductance)?;
        result["r_dc_ohm"] = json!(m.r);
        result["l_dc_h"] = json!(m.l);
        rl_model = Some(m);
    }
    let layout = magnetic::FilamentLayout {
        depth: q.filaments.unwrap_or(3),
        width: q.width_filaments.unwrap_or(1),
        strands: q.separate_filaments.then(|| magnetic::StrandGrid {
            axis: usize::from(q.filament_axis == Some(FilamentAxis::Y)),
            length: q.length_filaments.unwrap_or(1),
            graded_edges: q.edge_filaments,
            via_bands: q.via_filaments.unwrap_or(0),
        }),
        surface: q.surface_filaments,
        volume: q.volume_inductance,
        far_angle: (q.mqs_solver == Some(MqsSolver::Compressed)).then(|| q.mqs_far_angle.unwrap_or(0.25)),
    };
    if stage == Stage::Mqs || mqs_spice {
        if let Some(strands) = layout.strands {
            result["model"]["filament_nodes"] = json!("separate");
            result["model"]["filament_axis"] = json!(q.filament_axis.unwrap_or(FilamentAxis::X));
            result["model"]["length_filaments"] = json!(strands.length);
            if strands.via_bands > 0 {
                result["model"]["via_contact"] = json!("resolved annular sectors");
                result["model"]["via_radial_bands"] = json!(strands.via_bands);
            }
            result["model"]["magnetic"] = json!(if layout.volume {
                "Copper volume current graph with volume-integrated near partial inductances and explicit returns"
            } else {
                "Copper volume current graph and regularised partial inductances; explicit copper returns only"
            });
        } else {
            result["model"]["filaments_per_sheet_branch"] = json!(layout.depth * layout.width);
        }
        result["model"]["filaments_through_thickness"] = json!(layout.depth);
        result["model"]["filaments_across_width"] = json!(layout.width);
        result["model"]["filament_layout"] = json!(if layout.surface { "surface" } else { "uniform" });
        result["model"]["mqs_solver"] = json!(q.mqs_solver.unwrap_or(MqsSolver::Dense));
        if q.edge_filaments {
            result["model"]["filament_edge_grading"] = json!(true);
        }
        if let Some(angle) = layout.far_angle {
            result["model"]["mqs_far_angle"] = json!(angle);
        }
    }
    if q.mqs_solver == Some(MqsSolver::Fasterhenry) {
        let frequencies = q.frequencies.as_deref().unwrap();
        let projected = external::MagneticPorts::new(&mesh, &ports);
        let Some(report) = &q.external_report else {
            let job = projected.job(&mesh, frequencies, layout, q.edge_filaments, q.workers);
            return Ok(json!({"_field_solver": job}));
        };
        let (matrices, upstream) = projected.response(report, frequencies)?;
        result["model"]["magnetic"] = json!("fasterhenry PEEC on the copper sheet graph with explicit returns");
        result["model"]["mqs_upstream"] = upstream;
        result["z_rl_ohm"] = json!(matrices.iter().map(|m| to_pairs(m)).collect::<Vec<_>>());
    } else if stage == Stage::Mqs {
        let current_port = q.mqs_current_port.map(|n| n - 1);
        let z =
            magnetic::sweep(&mesh, &ports, q.frequencies.as_deref().unwrap(), layout, q.worker_limit(), current_port)?;
        result["model"]["mqs_coupling"] = json!(z.stats);
        result["z_rl_ohm"] = json!(z.response.iter().map(|m| to_pairs(m)).collect::<Vec<_>>());
        if let Some(currents) = z.currents {
            result["mqs_currents"] = json!(currents);
        }
    }
    if mqs_spice {
        let frequencies = q.frequencies.as_deref().unwrap();
        let m = magnetic::reduce(&mesh, &ports, frequencies, layout, q.mqs_reference_data.as_ref())?;
        result["model"]["mqs_reduction"] = json!({
            "filaments": m.stats.filaments, "loop_modes": m.modes, "mode_limit_reached": m.limited,
            "checked_band_hz": [0.0, frequencies[frequencies.len() - 1]], "verification": m.verification
        });
        result["model"]["mqs_coupling"] = json!(m.stats);
        if m.verification.iter().any(|p| p.max_port_scaled_error > 0.01) {
            result["warnings"].as_array_mut().unwrap().push(json!("reduced MQS model exceeds 1% port-scaled error at a checked frequency; inspect model.mqs_reduction.verification"));
        }
        if let Some(reference) = m.reference {
            if reference.samples.iter().any(|p| !p.within_tolerance) {
                result["warnings"].as_array_mut().unwrap().push(json!("MQS differs from the external field reference at one or more sampled frequencies; inspect model.mqs_reference.samples"));
            }
            result["model"]["mqs_reference"] = json!(reference);
        }
        rl_model = Some(m.rl);
    }
    if stage == Stage::Export && !fastercap {
        let electric_export = eqs_model
            .as_ref()
            .map(spice::Electric::Eqs)
            .or_else(|| capacitance.as_deref().map(spice::Electric::Maxwell));
        let c = electrodes.as_ref().zip(electric_export);
        let (mut text, pins) = spice::netlist(&mesh, c, &ports, rl_model.as_ref())?;
        if let Some(reference) = result["model"].get("mqs_reference") {
            let samples = reference["samples"].as_array().unwrap();
            let passed = samples.iter().filter(|sample| sample["within_tolerance"] == true).count();
            let comment = format!(
                "* MQS external reference: {} ({} of {} samples within tolerance; see extraction JSON)\n",
                reference["source"].as_str().unwrap(),
                passed,
                samples.len()
            );
            text.insert_str(0, &comment);
        }
        result["subcircuit"] = json!("kisi_parasitics");
        result["pin_order"] = json!(pins);
        output = Some((if mqs_spice { "mqs-spice" } else { "spice" }, text));
    }
    if let Some((kind, text)) = output {
        result["format"] = json!(kind);
        if let Some(path) = &o.out {
            result["_write"] = json!({"path": path, "content": text});
        } else {
            result["netlist"] = json!(text);
        }
    }
    Ok(result)
}
