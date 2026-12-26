//! The options of `kisi parasitics`: parsed once here for both CLIs (`kisi_core::commands` passes the
//! flags it does not know itself), checked against each other, and the accuracy presets.
//!
//! The everyday options are the window, the terminals, the stage, the frequencies, `--accuracy` and
//! `--boundary`. The others are expert options (docs/parasitics.md, "Expert options"): they override what a
//! preset chose and are kept for the validation and for studies of one setting.

use crate::region::Window;
use crate::MqsReference;
use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// The options of one `kisi parasitics` run (also sent from the Node CLI to the engine as JSON).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Args {
    pub bounds: Option<Window>,
    pub pads: Vec<String>,
    pub reference_pad: Option<String>,
    pub ports: Vec<String>,
    /// `--loop`: the parts along a current loop, and `--net`: nets as electrodes (`window::resolve` makes ports and
    /// pads of them)
    pub current_loop: Option<String>,
    pub nets: Vec<String>,
    /// `--other-nets`: copper that is no electrode is held at 0 V, net by net, and its coupling listed, or floats.
    pub other_nets: Option<OtherNets>,
    pub stage: Option<Stage>,
    pub frequencies: Option<Vec<f64>>,
    pub accuracy: Option<Accuracy>,
    pub boundary: Option<Boundary>,
    // expert options
    pub cell_mm: Option<f64>,
    pub air_mm: Option<f64>,
    pub refine_xy: Option<u8>,
    pub raster_levels: Option<u32>,
    pub check_convergence: bool,
    /// `--adaptive`: refine the electric grid by its field until the capacitances change by less (percent).
    pub adaptive: Option<f64>,
    pub plating_um: Option<f64>,
    pub filaments: Option<usize>,
    pub width_filaments: Option<usize>,
    pub surface_filaments: bool,
    pub separate_filaments: bool,
    pub filament_axis: Option<FilamentAxis>,
    pub length_filaments: Option<usize>,
    pub edge_filaments: bool,
    pub via_filaments: Option<usize>,
    pub port_contact: Option<PortContact>,
    pub volume_inductance: bool,
    pub via_contact: Option<ViaContact>,
    pub mqs_solver: Option<MqsSolver>,
    pub mqs_far_angle: Option<f64>,
    pub mqs_current_port: Option<usize>,
    pub mqs_reference: Option<String>,
    pub electric_solver: Option<ElectricBackend>,
    pub sigma_sm: Option<f64>,
    pub eqs_at_hz: Option<f64>,
    pub workers: Option<usize>,
    pub ram_budget_mib: Option<usize>,
    /// Filled by the front ends: the file of `--mqs-reference`, the report of an external solver run, and –
    /// for a batch of a sweep split over workers – the sweep's highest frequency, which grades the filaments.
    pub mqs_reference_data: Option<MqsReference>,
    pub skin_at_hz: Option<f64>,
    pub external_report: Option<serde_json::Value>,
    /// Filled by `window::resolve`: how the window and the terminals were found (`window` of the result).
    pub window: Option<serde_json::Value>,
    /// Only `window::resolve`: the result is the resolved options (`_resolved`), for a sweep split over workers.
    pub resolve_only: bool,
}

macro_rules! choice {
    ($name:ident, $flag:literal, $case:literal, { $($variant:ident = $text:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = $case)]
        pub enum $name { $($variant),+ }

        impl FromStr for $name {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, String> {
                match s {
                    $($text => Ok(Self::$variant),)+
                    _ => Err(format!("{} must be {}", $flag, [$($text),+].join(", "))),
                }
            }
        }
    };
}

choice!(Stage, "--stage", "lowercase", {
    Geometry = "geometry", Es = "es", Ms = "ms", Mqs = "mqs", Eqs = "eqs", Export = "export"
});
choice!(Accuracy, "--accuracy", "lowercase", { Fast = "fast", Standard = "standard", Fine = "fine" });
choice!(Boundary, "--boundary", "lowercase", { Open = "open", Grounded = "grounded" });
choice!(OtherNets, "--other-nets", "lowercase", { Connected = "connected", Floating = "floating" });
choice!(PortContact, "--port-contact", "lowercase", { Point = "point", Area = "area" });
choice!(ViaContact, "--via-contact", "lowercase", { Centre = "centre", Annulus = "annulus" });
choice!(MqsSolver, "--mqs-solver", "lowercase", { Dense = "dense", Compressed = "compressed", Fasterhenry = "fasterhenry" });
choice!(ElectricBackend, "--electric-solver", "kebab-case", { FiniteVolume = "finite-volume", Fastercap = "fastercap" });
choice!(FilamentAxis, "--filament-axis", "lowercase", { X = "x", Y = "y" });

fn number<T: FromStr>(flag: &str, s: &str, what: &str) -> Result<T, String> {
    s.trim().parse().map_err(|_| format!("{flag} needs {what}"))
}

impl Args {
    /// Take one command-line option. `value` reads the option's value (the next argument); returns
    /// false for an option that is not one of `parasitics`.
    pub fn set(&mut self, flag: &str, value: impl FnOnce() -> Result<String, String>) -> Result<bool, String> {
        let real = |s: String| number::<f64>(flag, &s, "a number");
        let int = |s: String| number::<usize>(flag, &s, "an integer");
        match flag {
            "--bounds" => self.bounds = Some(value()?.parse()?),
            "--pad" => self.pads.push(value()?),
            "--reference-pad" => self.reference_pad = Some(value()?),
            "--port" => self.ports.push(value()?),
            "--loop" => self.current_loop = Some(value()?),
            "--net" => self.nets.push(value()?),
            "--other-nets" => self.other_nets = Some(value()?.parse()?),
            "--stage" => self.stage = Some(value()?.parse()?),
            "--frequencies" => {
                self.frequencies = Some(value()?.split(',').map(|s| real(s.to_string())).collect::<Result<_, _>>()?)
            }
            "--accuracy" => self.accuracy = Some(value()?.parse()?),
            "--boundary" => self.boundary = Some(value()?.parse()?),
            "--cell-mm" => self.cell_mm = Some(real(value()?)?),
            "--air-mm" => self.air_mm = Some(real(value()?)?),
            "--refine-xy" => self.refine_xy = Some(number(flag, &value()?, "an integer from 0 through 4")?),
            "--raster-levels" => self.raster_levels = Some(number(flag, &value()?, "an integer from 0 through 6")?),
            "--check-convergence" => self.check_convergence = true,
            "--adaptive" => self.adaptive = Some(real(value()?)?),
            "--plating-um" => self.plating_um = Some(real(value()?)?),
            "--filaments" => self.filaments = Some(int(value()?)?),
            "--width-filaments" => self.width_filaments = Some(int(value()?)?),
            "--surface-filaments" => self.surface_filaments = true,
            "--separate-filaments" => self.separate_filaments = true,
            "--filament-axis" => self.filament_axis = Some(value()?.parse()?),
            "--length-filaments" => self.length_filaments = Some(int(value()?)?),
            "--edge-filaments" => self.edge_filaments = true,
            "--via-filaments" => self.via_filaments = Some(int(value()?)?),
            "--port-contact" => self.port_contact = Some(value()?.parse()?),
            "--volume-inductance" => self.volume_inductance = true,
            "--via-contact" => self.via_contact = Some(value()?.parse()?),
            "--mqs-solver" => self.mqs_solver = Some(value()?.parse()?),
            "--mqs-far-angle" => self.mqs_far_angle = Some(real(value()?)?),
            "--mqs-current-port" => self.mqs_current_port = Some(int(value()?)?),
            "--mqs-reference" => self.mqs_reference = Some(value()?),
            "--electric-solver" => self.electric_solver = Some(value()?.parse()?),
            "--sigma-sm" => self.sigma_sm = Some(real(value()?)?),
            "--eqs-at" => self.eqs_at_hz = Some(real(value()?)?),
            "--workers" => self.workers = Some(int(value()?)?),
            "--ram-budget-mib" => self.ram_budget_mib = Some(int(value()?)?),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Whether any option of `parasitics` was given (they belong to that command only).
    pub fn given(&self) -> bool {
        let defaults = serde_json::to_value(Self::default()).unwrap_or_default();
        serde_json::to_value(self).is_ok_and(|v| v != defaults)
    }

    /// `--stage`, or what `--loop` and `--net` are for.
    pub fn stage(&self) -> Stage {
        self.stage.unwrap_or(match (&self.current_loop, &self.frequencies) {
            (Some(_), Some(_)) => Stage::Mqs,
            (Some(_), None) => Stage::Ms,
            _ if !self.nets.is_empty() => Stage::Es,
            _ => Stage::Geometry,
        })
    }

    /// Whether the window or terminals are still to be found on the board (`window::resolve`).
    pub fn needs_window(&self) -> bool {
        self.window.is_none() && (self.bounds.is_none() || self.current_loop.is_some() || !self.nets.is_empty())
    }

    pub fn accuracy(&self) -> Accuracy {
        self.accuracy.unwrap_or(Accuracy::Standard)
    }

    /// The outer boundary of the electric field box: open unless asked otherwise (a grounded box close to
    /// the copper takes most of the fringing field and makes small couplings far too low).
    pub fn boundary(&self) -> Boundary {
        self.boundary.unwrap_or(Boundary::Open)
    }

    /// The options against each other and their ranges; `format` and `out` are the shared options.
    pub fn validate(&self, format: Option<&str>, out: Option<&str>) -> Result<(), String> {
        let stage = self.stage();
        let any_port = !self.ports.is_empty() || self.current_loop.is_some();
        if self.bounds.is_none() && !any_port && self.nets.is_empty() && self.pads.is_empty() {
            return Err(crate::window::NEEDS.into());
        }
        if self.window.is_none() && self.current_loop.is_some() && !self.ports.is_empty() {
            return Err("give the current path either by --loop or by --port".into());
        }
        if !self.nets.is_empty() && !matches!(stage, Stage::Geometry | Stage::Es | Stage::Eqs | Stage::Export) {
            return Err("--net makes electrodes: it requires --stage geometry, es, eqs or export".into());
        }
        let mqs_spice = stage == Stage::Export && format == Some("mqs-spice");
        let layered_deck = stage == Stage::Export && format == Some("fastercap-layered");
        let bem_deck = matches!(format, Some("fastercap" | "fastercap-layered"));
        let eqs_spice = stage == Stage::Export && !bem_deck && self.eqs_at_hz.is_some();
        let external_cap = self.electric_solver == Some(ElectricBackend::Fastercap);
        let external_mqs = self.mqs_solver == Some(MqsSolver::Fasterhenry);
        let electric = matches!(stage, Stage::Es | Stage::Eqs | Stage::Export);
        let sweep = matches!(stage, Stage::Mqs | Stage::Eqs) || mqs_spice;
        let grounded = self.boundary == Some(Boundary::Grounded);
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
            return Err("--boundary requires --stage es, eqs or a SPICE export; FasterCap decks are open".into());
        }
        if self.electric_solver.is_some() && (!electric || bem_deck) {
            return Err("--electric-solver applies to ES, EQS and SPICE export".into());
        }
        if external_cap
            && (stage == Stage::Eqs || eqs_spice || grounded || self.air_mm.is_some() || self.check_convergence)
        {
            return Err("FasterCap needs open electrostatics without --air-mm or --check-convergence".into());
        }
        if external_mqs
            && (stage != Stage::Mqs
                || self.separate_filaments
                || self.volume_inductance
                || self.mqs_current_port.is_some()
                || self.ram_budget_mib.is_some())
        {
            return Err("--mqs-solver fasterhenry applies to --stage mqs with its own filament and coupling model; omit --separate-filaments, --volume-inductance, --mqs-current-port and --ram-budget-mib".into());
        }
        if self.refine_xy.is_some_and(|n| n > 4) {
            return Err("--refine-xy needs an integer from 0 through 4".into());
        }
        if self.raster_levels.is_some_and(|n| n > 6) {
            return Err("--raster-levels needs an integer from 0 through 6".into());
        }
        if self.refine_xy.is_some_and(|n| n > 0) && grounded {
            return Err("--refine-xy needs the open boundary".into());
        }
        if layered_deck && self.air_mm.is_some() {
            return Err("--air-mm applies to a finite field box; fastercap-layered uses infinity".into());
        }
        if self.check_convergence && stage != Stage::Es {
            return Err("--check-convergence requires --stage es".into());
        }
        if let Some(p) = self.adaptive {
            if !(0.1..=20.0).contains(&p) {
                return Err("--adaptive needs a percentage from 0.1 to 20".into());
            }
            if stage != Stage::Es || grounded || self.check_convergence {
                return Err("--adaptive requires --stage es with the open boundary, without --check-convergence".into());
            }
            if self.electric_solver == Some(ElectricBackend::Fastercap)
                || matches!(format, Some("fastercap" | "fastercap-layered"))
            {
                return Err("--adaptive needs kisi's own electric solver".into());
            }
        }
        if self.check_convergence && grounded {
            return Err("--check-convergence compares refinement levels of the open boundary".into());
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
        let magnetic_sweep = stage == Stage::Mqs || mqs_spice;
        if (self.filaments.is_some() || self.width_filaments.is_some() || self.surface_filaments) && !magnetic_sweep {
            return Err("--filaments, --width-filaments and --surface-filaments require --stage mqs or --stage export --format mqs-spice".into());
        }
        if !matches!(stage, Stage::Ms | Stage::Mqs | Stage::Export) && any_port {
            return Err("--port and --loop require --stage ms, mqs or export".into());
        }
        if self.separate_filaments && !magnetic_sweep {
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
        if self.edge_filaments && self.width_filaments.is_some_and(|n| n < 2) {
            return Err("--edge-filaments requires at least two --width-filaments".into());
        }
        if self.via_filaments.is_some_and(|n| !(1..=4).contains(&n)) {
            return Err("--via-filaments needs an integer from 1 through 4".into());
        }
        if self.via_contact.is_some() && self.via_filaments.is_some() {
            return Err("select either --via-contact or --via-filaments".into());
        }
        if self.length_filaments.is_some_and(|n| !(1..=12).contains(&n)) {
            return Err("--length-filaments needs an integer from 1 through 12".into());
        }
        if self.mqs_current_port.is_some_and(|n| {
            stage != Stage::Mqs
                || !(1..=self.ports.len().max(if self.current_loop.is_some() { 24 } else { 0 })).contains(&n)
        }) {
            return Err("--mqs-current-port requires --stage mqs and the one-based index of a --port".into());
        }
        if (self.mqs_reference.is_some() || self.mqs_reference_data.is_some()) && !mqs_spice {
            return Err("--mqs-reference requires --stage export --format mqs-spice".into());
        }
        if !any_port {
            for (given, flag) in [
                (self.port_contact.is_some(), "--port-contact"),
                (self.volume_inductance, "--volume-inductance"),
                (self.via_contact.is_some(), "--via-contact"),
            ] {
                if given {
                    return Err(format!("{flag} requires at least one --port PLUS,MINUS"));
                }
            }
        }
        if self.mqs_solver.is_some() && !magnetic_sweep {
            return Err("--mqs-solver requires --stage mqs or --stage export --format mqs-spice".into());
        }
        if let Some(angle) = self.mqs_far_angle {
            if self.mqs_solver != Some(MqsSolver::Compressed) {
                return Err("--mqs-far-angle requires --mqs-solver compressed".into());
            }
            if !(0.0..=0.7).contains(&angle) {
                return Err("--mqs-far-angle needs a number from 0 through 0.7".into());
            }
        }
        if self.workers == Some(0) {
            return Err("--workers needs a positive integer".into());
        }
        if self.ram_budget_mib == Some(0) {
            return Err("--ram-budget-mib needs a positive integer".into());
        }
        if (self.workers.is_some() || self.ram_budget_mib.is_some()) && !matches!(stage, Stage::Mqs | Stage::Eqs) {
            return Err("--workers and --ram-budget-mib require --stage mqs or eqs".into());
        }
        if stage == Stage::Geometry
            && (self.cell_mm.is_some()
                || self.plating_um.is_some()
                || self.accuracy.is_some()
                || self.raster_levels.is_some())
        {
            return Err(
                "--accuracy, --cell-mm, --raster-levels and --plating-um require a solver or export stage".into()
            );
        }
        for (name, value) in [("--cell-mm", self.cell_mm), ("--air-mm", self.air_mm), ("--plating-um", self.plating_um)]
        {
            if value.is_some_and(|x| !x.is_finite() || x <= 0.0) {
                return Err(format!("{name} needs a positive finite number"));
            }
        }
        if self.other_nets.is_some() && !matches!(stage, Stage::Es | Stage::Eqs | Stage::Export) {
            return Err("--other-nets requires --stage es, eqs or export".into());
        }
        if self.other_nets == Some(OtherNets::Connected)
            && (self.electric_solver == Some(ElectricBackend::Fastercap)
                || matches!(format, Some("fastercap" | "fastercap-layered")))
        {
            return Err("--other-nets connected needs kisi's own electric solver".into());
        }
        if self.sigma_sm.is_some_and(|s| !s.is_finite() || s < 0.0) {
            return Err("--sigma-sm needs a nonnegative finite conductivity in S/m".into());
        }
        for (name, value) in [("--filaments", self.filaments), ("--width-filaments", self.width_filaments)] {
            if value.is_some_and(|n| !(1..=12).contains(&n)) {
                return Err(format!("{name} needs an integer from 1 through 12"));
            }
        }
        if sweep != self.frequencies.is_some() {
            return Err(
                "--frequencies is required by --stage mqs, --stage eqs and --format mqs-spice, and applies only there"
                    .into(),
            );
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
        if mqs_spice && !any_port {
            return Err("--format mqs-spice requires at least one --port PLUS,MINUS".into());
        }
        if self.ports.len() > 24 {
            return Err("parasitics supports up to 24 port pairs per solve".into());
        }
        Ok(())
    }

    /// Check the options (`validate`) and plan the frequency workers within `--ram-budget-mib`.
    pub fn finish(&mut self, format: Option<&str>, out: Option<&str>) -> Result<(), String> {
        self.validate(format, out)?;
        if self.ram_budget_mib.is_some() {
            self.workers = Some(self.worker_limit());
        }
        Ok(())
    }

    /// Planning allowance of one frequency worker (MiB): its factorisation, board copy and WASM memory, from
    /// the resource measurements of the reference cases.
    fn worker_memory_mib(&self) -> usize {
        match self.stage {
            Some(Stage::Eqs) => 1280,
            _ if self.mqs_solver == Some(MqsSolver::Compressed) => 256,
            _ => 192,
        }
    }

    /// The number of frequency workers: `--workers`, capped by `--ram-budget-mib` and the frequency count.
    pub fn worker_limit(&self) -> usize {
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

    pub(crate) fn worker_plan(&self) -> Option<(usize, usize)> {
        self.ram_budget_mib.map(|b| (b, self.worker_memory_mib()))
    }

    /// The settings of a run: the preset's values, each overridden by its expert option.
    /// `complex`: the electric solve is the lossy EQS one (complex and direct, at most 32 000 unknowns), which
    /// is not refined unless `--refine-xy` asks for it.
    /// `electric`: the run solves the electric field (its refinement sets the raster's depth too).
    pub(crate) fn settings(&self, extent_mm: f64, complex: bool, electric: bool) -> Settings {
        let p = Preset::of(self.accuracy());
        let cell = self.cell_mm.unwrap_or((extent_mm / p.cells_per_extent).clamp(p.min_cell_mm, 0.5));
        let boundary = self.boundary();
        let refine = match boundary {
            Boundary::Grounded => 0,
            _ if complex => self.refine_xy.unwrap_or(0),
            _ => self.refine_xy.unwrap_or(p.refine_xy),
        };
        // --separate-filaments works on the uniform raster
        let magnetic = self.raster_levels.unwrap_or(if self.separate_filaments { 0 } else { p.raster_levels });
        let electric_levels = if electric {
            u32::from(refine) + u32::from(self.check_convergence) + u32::from(self.adaptive.is_some())
        } else {
            0
        };
        Settings {
            cell,
            levels: magnetic.max(electric_levels),
            magnetic_levels: magnetic,
            boundary,
            air: self.air_mm.unwrap_or(match boundary {
                Boundary::Grounded => (extent_mm * 0.25).max(cell * 2.0),
                Boundary::Open => (extent_mm * 2.0).max(cell * 8.0),
            }),
            refine,
            depth: self.filaments.unwrap_or(p.filaments),
            max_depth: p.max_depth,
            max_edge: p.max_edge,
            volume: self.volume_inductance || p.volume,
            width: self.width_filaments.unwrap_or(p.width_filaments),
            contact: self.port_contact.unwrap_or(p.port_contact),
            // a barrel joins the sheet over its plated annulus (with ports; sectors with --via-filaments)
            spread_vias: !self.ports.is_empty()
                && self.via_filaments.is_none()
                && self.via_contact.unwrap_or(ViaContact::Annulus) == ViaContact::Annulus,
        }
    }
}

/// What `--accuracy` chooses; every value has its expert option.
struct Preset {
    /// the raster cell: the window's larger side over this, between `min_cell_mm` and 0.5 mm (`--cell-mm`)
    cells_per_extent: f64,
    min_cell_mm: f64,
    /// local XY refinement of the open electric grid at copper edges (`--refine-xy`)
    refine_xy: u8,
    /// halvings of the base cell where the magnetic raster refines (`--raster-levels`)
    raster_levels: u32,
    /// the most filaments the skin depth grades through the copper and across a branch at a copper edge
    max_depth: usize,
    max_edge: usize,
    /// partial inductances of near filaments integrated over their cross-sections (`--volume-inductance`)
    volume: bool,
    /// filaments through the copper thickness and across a branch's width (`--filaments`, `--width-filaments`)
    filaments: usize,
    width_filaments: usize,
    port_contact: PortContact,
}

impl Preset {
    fn of(a: Accuracy) -> Self {
        // from the coupons (validation/parasitics.md): unrefined, copper that does not fall on the raster's
        // lines is up to 20 % off; one level halves that, two bring the couplings to about 5 %
        let (cells_per_extent, min_cell_mm, refine_xy, raster_levels, width_filaments, max_depth, max_edge) = match a {
            Accuracy::Fast => (16.0, 0.1, 2, 1, 1, 3, 2),
            Accuracy::Standard => (16.0, 0.1, 3, 2, 2, 6, 6),
            Accuracy::Fine => (24.0, 0.05, 4, 2, 4, 8, 8),
        };
        // the regularised line kernel softens the coupling of filaments closer than their own size, which
        // hides most of the skin and proximity effect (the strips' R at 100 MHz −40 % at `standard`; with the
        // volume kernel −0.6 %, validation/parasitics.md)
        let volume = a != Accuracy::Fast;
        Preset {
            cells_per_extent,
            min_cell_mm,
            refine_xy,
            raster_levels,
            max_depth,
            max_edge,
            volume,
            filaments: 3,
            width_filaments,
            port_contact: PortContact::Area,
        }
    }
}

/// The resolved settings of a run.
pub(crate) struct Settings {
    /// the base cell (mm)
    pub cell: f64,
    /// halvings of the base cell on the finest grid, and where the magnetic raster refines
    pub levels: u32,
    pub magnetic_levels: u32,
    pub boundary: Boundary,
    pub air: f64,
    pub refine: u8,
    pub depth: usize,
    pub width: usize,
    pub max_depth: usize,
    pub max_edge: usize,
    pub volume: bool,
    pub contact: PortContact,
    pub spread_vias: bool,
}

/// `PLUS,MINUS` of a `--port`.
pub(crate) fn port_pair(s: &str) -> Result<(&str, &str), String> {
    let bad = || format!("--port '{s}' needs two distinct pad names in PLUS,MINUS order");
    let (a, b) = s.split_once(',').ok_or_else(bad)?;
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() || b.is_empty() || a == b || b.contains(',') {
        return Err(bad());
    }
    Ok((a, b))
}
