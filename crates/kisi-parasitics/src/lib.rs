//! kisi-parasitics: quasi-static R, L, C of a small window of a board (`kisi parasitics`).
//!
//! The copper of a rectangular window is put on a square raster per copper layer (`mesh`, the raster of
//! the DC IR-drop solver in `kisi-pi`); on it:
//!
//! * `electric` – the Maxwell capacitance matrix of the selected pads (ES) by finite volumes in the layered
//!   dielectric, open (graded air with a Robin condition, the default) or grounded box, local refinement at
//!   copper edges; the complex admittance with laminate loss (EQS); FasterCap decks (`bem`);
//! * `magnetic` – R and L between port pairs at DC (MS, the sheet branches as a PEEC-like network) and
//!   R(f), L(f) with filaments through the thickness and across the width (MQS, dense or compressed with
//!   GMRES), the reduction to a passive ladder for SPICE;
//! * `spice` – the extracted matrices as a SPICE subcircuit;
//! * `external` – the jobs and reports of external solvers (JKU FasterCap, Rust fasterhenry) run by the
//!   front ends; `reference` – an external MQS sweep to check an export against.
//!
//! The command is `kisi_core::commands` (cargo feature `parasitics`); this crate parses its options
//! (`options::Args`) and returns the result as JSON. Every result is an estimate with an `accuracy` block
//! from `data/accuracy.json` (validation: `validation/parasitics.md`).

mod accuracy;
mod electric;
mod external;
mod magnetic;
mod mesh;
mod options;
pub mod par;
mod reference;
mod region;
mod spice;
mod window;

pub use external::{JobFile, SolverJob};
pub use options::{Accuracy, Args, Boundary, ElectricBackend, FilamentAxis, MqsSolver, PortContact, Stage, ViaContact};
pub use reference::MqsReference;
pub use region::Window;
pub use window::resolve;

use kisi_board::board::Board;
use kisi_board::num::{Cx, C0};
use options::port_pair;
use serde_json::{json, Value};

/// What one window cut showed on the board windows (validation/parasitics.md), for the warning of a cut net.
const WINDOW_MARGIN_NOTE: &str = "0.5 mm more on each side moved the capacitance of a cut node by 8–89 % (40-fold \
     where its plane came in) and the DC resistance of a cut ground return by 13–38 %, nodes and paths wholly \
     inside by less than 1 %";

/// Run `kisi parasitics` on a board: the window's geometry, or the stage's matrices. `format` and `out`
/// are the shared options of the CLI. A result with `_field_solver` asks the front end to run an external
/// solver and to call again with its report in `Args::external_report`.
///
/// Without `--bounds`, and with `--loop` or `--net`, the window and the terminals are found first (`resolve`);
/// a front end that calls several times for one result does that once and passes the resolved options.
pub fn run(board: &Board, args: &Args, format: Option<&str>, out: Option<&str>) -> Result<Value, String> {
    args.validate(format, out)?;
    let mut q = resolve(board, args, format)?;
    if args.resolve_only {
        return Ok(json!({"_resolved": q}));
    }
    let mut v = loop {
        match solve(board, &q, format, out) {
            Err(e)
                if (e.contains(electric::COARSER) || e.contains(mesh::TOO_FINE)) && window::coarser(board, &mut q)? => {
            }
            Err(e) if magnetic::beyond_budget(&e) && window::shrink(&mut q, &e) => {}
            other => break other?,
        }
    };
    if v.get("_field_solver").is_some() {
        return Ok(v);
    }
    if let Some(said) = &q.window {
        v["window"] = said.clone();
    }
    if q.current_loop.is_some() {
        v["loop"] = loop_total(&v);
    }
    Ok(v)
}

/// R and L of the current loop: the same current through all its ports, the sum over their matrix.
fn loop_total(v: &Value) -> Value {
    let sum = |m: &Value| {
        m.as_array()
            .into_iter()
            .flatten()
            .flat_map(|r| r.as_array().into_iter().flatten())
            .filter_map(Value::as_f64)
            .sum::<f64>()
    };
    let mut o = json!({"note": "the current through all ports in series (the sum over their matrix), without the parts that close it"});
    if v.get("r_dc_ohm").is_some() {
        o["r_dc_ohm"] = json!(sum(&v["r_dc_ohm"]));
        o["l_dc_h"] = json!(sum(&v["l_dc_h"]));
    }
    if let (Some(z), Some(f)) = (v["z_rl_ohm"].as_array(), v["frequencies_hz"].as_array()) {
        let part = |m: &Value, k: usize| {
            m.as_array()
                .into_iter()
                .flatten()
                .flat_map(|r| r.as_array().into_iter().flatten())
                .filter_map(|x| x[k].as_f64())
                .sum::<f64>()
        };
        o["r_ohm"] = json!(z.iter().map(|m| part(m, 0)).collect::<Vec<_>>());
        // (no inductance from an impedance at 0 Hz)
        let l =
            |m: &Value, f: &Value| f.as_f64().filter(|&f| f > 0.0).map(|f| part(m, 1) / (std::f64::consts::TAU * f));
        o["l_h"] = json!(z.iter().zip(f).map(|(m, f)| l(m, f)).collect::<Vec<_>>());
    }
    o
}

/// The extraction with a given window and given terminals.
fn solve(board: &Board, q: &Args, format: Option<&str>, out: Option<&str>) -> Result<Value, String> {
    let stage = q.stage();
    let bounds = q.bounds.ok_or(window::NEEDS)?;

    let pairs = q.ports.iter().map(|p| port_pair(p)).collect::<Result<Vec<_>, _>>()?;
    if let Some(reference) = &q.mqs_reference_data {
        reference.validate(&pairs, q.frequencies.as_ref().and_then(|fs| fs.last()).copied().unwrap_or(0.0))?;
    } else if q.mqs_reference.is_some() {
        return Err("MQS reference data was not loaded".into());
    }
    let mut pad_names = q.pads.clone();
    for name in pairs.iter().flat_map(|&(a, b)| [a, b]) {
        if !pad_names.iter().any(|p| p == name) && q.reference_pad.as_deref() != Some(name) {
            pad_names.push(name.into());
        }
    }
    let region = region::prepare(board, bounds, &pad_names, q.reference_pad.as_deref())?;
    let mut warnings: Vec<Value> = board.warnings.iter().map(|w| json!(w)).collect();
    let mut result = json!({
        "stage": stage, "units": "mm", "estimated": true, "stackup": board.stackup(),
    });
    if stage == Stage::Geometry {
        result["region"] = json!(region);
        result["warnings"] = json!(warnings);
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
    let mut selected = q.pads.iter().map(|s| find(s.as_str())).collect::<Result<Vec<_>, _>>()?;
    if let Some(reference) = region.reference_pad.as_ref() {
        if !selected.iter().any(|t| t.name == reference.name) {
            selected.push(reference);
        }
    }
    if selected.len() > 24 {
        return Err("parasitics supports up to 24 selected electric pad labels per solve".into());
    }
    let layered_deck = stage == Stage::Export && format == Some("fastercap-layered");
    let fastercap = layered_deck || (stage == Stage::Export && format == Some("fastercap"));
    let external_cap = q.electric_solver == Some(ElectricBackend::Fastercap);
    let mqs_spice = stage == Stage::Export && format == Some("mqs-spice");
    if fastercap && !pairs.is_empty() {
        return Err("FasterCap exports electric geometry; omit --port".into());
    }
    if (matches!(stage, Stage::Es | Stage::Eqs) || q.eqs_at_hz.is_some() || external_cap) && selected.is_empty() {
        return Err("select at least one electrode with --pad or --reference-pad".into());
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
    let lossy = q.sigma_sm.unwrap_or(0.0) > 0.0 || board.stackup().dielectrics.iter().any(|d| d.loss_tangent > 0.0);
    let fastercap_deck = stage == Stage::Export && matches!(format, Some("fastercap" | "fastercap-layered"));
    let electric = matches!(stage, Stage::Es | Stage::Eqs | Stage::Export) && (!selected.is_empty() || fastercap_deck);
    let mut s = q.settings(extent, lossy && (stage == Stage::Eqs || q.eqs_at_hz.is_some()), electric);
    if layered_deck || external_cap {
        s.boundary = Boundary::Open;
    }
    let plating = q.plating_um.unwrap_or(kisi_pi::pi::PiParams::default().plating_um);
    // the nets that carry port current: their edges and barrels are where the magnetic raster refines
    let interest: std::collections::HashSet<u32> = pairs
        .iter()
        .flat_map(|&(a, b)| [a, b])
        .filter_map(|name| find(name).ok())
        .flat_map(|t| t.pad_indices.iter())
        .filter_map(|&i| region.pads.iter().find(|c| c.source_index == i).map(|c| c.geometry.net))
        .collect();
    // the raster, the ports and the electrodes; without --raster-levels the raster is refined a level further
    // until the window's copper resolves (a barrel or a pad without its own copper cells)
    let preset_levels = s.levels;
    let (mesh, ports, labels) = loop {
        let spec = mesh::RasterSpec {
            cell: s.cell,
            levels: s.levels,
            magnetic_levels: s.magnetic_levels,
            interest: &interest,
        };
        let built =
            mesh::build(&region, board.stackup(), &spec, plating, s.contact == PortContact::Area, s.spread_vias)
                .and_then(|mesh| {
                    let ports = pairs
                        .iter()
                        .map(|&(a, b)| magnetic::Port::from_terminals(&mesh, find(a)?, find(b)?, s.contact))
                        .collect::<Result<Vec<_>, String>>()?;
                    let labels = (!selected.is_empty())
                        .then(|| electric::Electrodes::from_terminals(&mesh, &selected))
                        .transpose()?;
                    Ok((mesh, ports, labels))
                });
        match built {
            Err(e)
                if q.raster_levels.is_none()
                    && e.contains(mesh::FINER)
                    && s.levels < mesh::MAX_AUTO_LEVELS
                    && s.cell / f64::from(1u32 << (s.levels + 1)) >= mesh::MIN_AUTO_CELL_MM =>
            {
                s.levels += 1;
                s.magnetic_levels += 1;
            }
            other => break other?,
        }
    };
    if s.levels > preset_levels {
        warnings.push(json!(format!(
            "the raster was refined to {} levels (finest cell {:.4} mm) to resolve the window's copper",
            s.levels, mesh.fine.cell
        )));
    }

    result["model"] = json!({
        "accuracy": q.accuracy(), "bounds_mm": bounds, "cell_mm": s.cell,
        "raster_levels": s.magnetic_levels, "finest_cell_mm": mesh.fine.cell,
        "copper_cells": mesh.sites.len(), "islands": mesh.islands,
        "via_plating_um": plating, "copper_resistivity_ohm_m": mesh.rho,
        "cut_candidates": region.tracks.iter().filter(|x| x.extends_outside_window).count()
            + region.zones.iter().filter(|x| x.extends_outside_window).count()
            + region.pads.iter().filter(|x| x.extends_outside_window).count()
            + region.vias.iter().filter(|x| x.extends_outside_window).count()
    });
    // copper of an electrode's net (not the reference's) or of a net that carries port current that the window
    // cuts: the result is that of the copper inside the window, and a larger window gives another one
    let terminal_net = |t: &region::Terminal| {
        t.pad_indices.iter().find_map(|&i| region.pads.iter().find(|c| c.source_index == i).map(|c| c.geometry.net))
    };
    let reference_net = region.reference_pad.as_ref().and_then(terminal_net);
    let mut cut_nets: Vec<u32> = selected
        .iter()
        .filter_map(|t| terminal_net(t))
        .filter(|&n| Some(n) != reference_net)
        .chain(interest.iter().copied())
        .filter(|&n| {
            region.tracks.iter().any(|x| x.extends_outside_window && x.geometry.net == n)
                || region.zones.iter().any(|x| x.extends_outside_window && x.geometry.net == n)
                || region.pads.iter().any(|x| x.extends_outside_window && x.geometry.net == n)
                || region.vias.iter().any(|x| x.extends_outside_window && x.geometry.net == n)
        })
        .collect();
    cut_nets.sort_unstable();
    cut_nets.dedup();
    if !cut_nets.is_empty() {
        let names: Vec<&str> =
            cut_nets.iter().map(|&n| board.nets.get(n as usize).map_or("?", |s| s.as_str())).collect();
        result["model"]["cut_nets"] = json!(names);
        let chosen = q.window.as_ref().and_then(|w| window::cut_warning(w, &names.join(", ")));
        warnings.push(json!(chosen.unwrap_or_else(|| format!(
            "the window cuts the copper of {}: the result is that of the copper inside it, and a larger window gives \
             another one (on the board windows of validation/parasitics.md, {WINDOW_MARGIN_NOTE}); draw the window \
             around the whole node or current path where that matters, or leave --bounds out",
            names.join(", ")
        ))));
    }
    if let Some((budget, per_worker)) = q.worker_plan() {
        result["model"]["worker_plan"] = json!({
            "budget_mib": budget, "base_allowance_mib": 80, "per_worker_allowance_mib": per_worker,
            "worker_limit": q.worker_limit(),
        });
        if budget < 80 + per_worker {
            warnings.push(json!("the RAM budget is below the planning allowance for one worker; running serially"));
        }
    }
    if !ports.is_empty() {
        result["ports"] = json!(ports.iter().map(|p| [p.plus, p.minus]).collect::<Vec<_>>());
        result["model"]["port_contact"] = json!(s.contact);
        result["model"]["via_contact"] = json!(if s.spread_vias { "distributed annulus" } else { "centre" });
        result["model"]["magnetic"] = json!(if s.volume {
            "Copper sheet current graph with volume-integrated near partial inductances and explicit returns"
        } else {
            "Copper sheet current graph and regularised partial inductances; explicit copper returns only"
        });
    }
    let to_pairs =
        |a: &[Vec<Cx>]| a.iter().map(|row| row.iter().map(|x| [x.re, x.im]).collect::<Vec<_>>()).collect::<Vec<_>>();
    let mut upper = q.eqs_at_hz.map_or(0.0, |f| 2.0 * f);
    if let Some(freq) = q.frequencies.as_deref() {
        result["frequencies_hz"] = json!(freq);
        upper = upper.max(freq[freq.len() - 1]);
    }
    if upper > 0.0 {
        let er = board.stackup().dielectrics.iter().map(|d| d.epsilon_r).fold(1.0, f64::max);
        if upper * extent.hypot(board.stackup().total_thickness()) * mesh::MM * er.sqrt() > C0 / 10.0 {
            warnings.push(json!(
                "the window exceeds a tenth of the shortest wavelength; the quasi-static model may be inaccurate"
            ));
        }
    }
    if stage == Stage::Eqs || q.eqs_at_hz.is_some() {
        warnings.push(json!("eqs is experimental: its loss part is not checked against an independent solver, and it runs on a coarser electric grid than es (docs/parasitics.md)"));
    }
    let mut capacitance = None;
    let mut eqs_model = None;
    let mut electrodes = None;
    let mut output = None;
    if electric {
        let labels = match labels {
            Some(labels) => labels,
            None => electric::Electrodes::from_terminals(&mesh, &selected)?,
        };
        let mut labels = labels;
        let connected = q.other_nets == Some(options::OtherNets::Connected);
        if connected {
            labels.connect(&mesh, |net| {
                let name = board.net_name(net);
                name.is_empty() || name.starts_with("unconnected-")
            });
        }
        let labels = labels;
        // the electrodes' nets, not the reference's: it is usually the ground all over the window
        let focus: Vec<u32> = region
            .terminals
            .iter()
            .filter(|t| q.pads.iter().any(|p| *p == t.name))
            .flat_map(|t| region.pads.iter().filter(|p| t.pad_indices.contains(&p.source_index)))
            .map(|p| p.geometry.net)
            .collect();
        let adapted = match q.adaptive {
            Some(percent) => {
                // (the reference is the last electrode)
                let driven = (labels.names.len() - usize::from(q.reference_pad.is_some())).max(1);
                Some(electric::adaptive(&mesh, s.air, s.refine + 1, &focus, &labels, driven, 0.01 * percent)?)
            }
            None => None,
        };
        let adaptive = adapted.as_ref().map(|a| {
            let change = a.passes.last().and_then(|p| p.change);
            if !a.settled {
                warnings.push(json!(format!(
                    "--adaptive: the capacitances have not settled within {} %: {}, and the grid cannot be refined further within its limits",
                    q.adaptive.unwrap_or(0.0),
                    change.map_or("there was one pass only".into(), |c| format!("the last pass changed them by {:.1} %", 100.0 * c))
                )));
            }
            let passes = a.passes.iter().map(|p| json!({"voxels": p.voxels, "c_total_f": p.own, "change": p.change}));
            json!({
                "tolerance_percent": q.adaptive, "settled": a.settled, "last_change": change,
                "passes": passes.collect::<Vec<_>>(),
            })
        });
        // a preset's refinement level comes down by one until the grid fits (--refine-xy is kept as given)
        let (field, solved) = loop {
            if let Some(a) = adapted {
                break (a.field, Some((a.c, a.quiet)));
            }
            match electric::Field::new(&mesh, s.air, s.boundary, s.refine, s.refine, &focus, None) {
                Err(e) if q.refine_xy.is_none() && s.refine > 0 && e.contains(electric::COARSER) => {
                    s.refine -= 1;
                    warnings.push(json!(format!(
                        "the electric grid was refined at copper edges to level {} only (larger grids exceed its voxel limit); the accuracy is nearer that of a coarser preset",
                        s.refine
                    )));
                }
                other => break (other?, None),
            }
        };
        result["electrodes"] = json!(labels.names);
        result["physical_reference_pad"] = json!(q.reference_pad);
        result["model"]["electric"] = json!({
            "method": if layered_deck { "Raster conductor and dielectric interface panels" } else if fastercap {
                "Raster conductor surfaces in homogeneous air"
            } else { "Layered finite-volume electric field" },
            "columns": field.size()[0], "z_slabs": field.size()[1], "voxels": field.size()[2], "air_mm": s.air,
            "xy_refinement_level": field.levels,
            "outer_boundary": if fastercap { "infinity" } else if s.boundary == Boundary::Open {
                "open approximation (graded air and monopole Robin boundary)"
            } else { "zero potential on the bounding box" },
            "unselected_islands": if fastercap { "included in conductor deck; set their boundary condition externally" } else if connected {
                "every other net held at 0 V; copper without a net floats"
            } else { "floating, zero net terminal current or charge" }
        });
        if let Some(said) = adaptive {
            result["model"]["electric"]["adaptive"] = said;
        }
        if external_cap {
            let Some(report) = &q.external_report else {
                let deck = field.fastercap_layered(&labels, 1.0)?;
                return Ok(json!({"_field_solver": SolverJob::fastercap(deck.files)}));
            };
            let (c, upstream) = external::capacitance(report, mesh.islands, labels.names.len())?;
            result["model"]["electric"] = json!({
                "method": "JKU FasterCap with layered conductor and dielectric panels",
                "solver": "fastercap", "outer_boundary": "infinity", "xy_refinement_level": field.levels,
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
            if let Some(dir) = out {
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
                warnings.push(json!("the calibrated EQS circuit exceeds 5 % port-scaled error at a checked frequency; see model.eqs_calibration.verification"));
            }
            if fit.relaxation_s.is_some()
                && q.frequencies
                    .as_ref()
                    .is_some_and(|fs| fs.iter().any(|&f| f > 0.0 && !(0.5..=2.0).contains(&(f / frequency))))
            {
                warnings.push(json!("MQS samples extend beyond the checked AC band of the calibrated EQS circuit"));
            }
            eqs_model = Some(fit.network);
        } else {
            let (c, quiet) = match solved {
                Some(s) => s,
                None => field.prepare(&labels).solve_all(electric::Excitation::Static)?,
            };
            let matrix: Vec<Vec<f64>> = c.iter().map(|row| row.iter().map(|x| x.re).collect()).collect();
            if q.check_convergence {
                // the neighbouring refinement level: the coarser one, or the finer one from level 0
                let other = if s.refine > 0 { s.refine - 1 } else { s.refine + 1 };
                let field = electric::Field::new(&mesh, s.air, s.boundary, other, other, &focus, None)?;
                let previous = field.prepare(&labels).solve(electric::Excitation::Static)?;
                let delta: Vec<Vec<_>> = matrix
                    .iter()
                    .zip(&previous)
                    .map(|(row, other)| row.iter().zip(other).map(|(this, other)| this - other.re).collect())
                    .collect();
                result["model"]["electric"]["convergence"] = json!({
                    "other_level": field.levels, "other_voxels": field.size()[2], "c_delta_f": delta,
                });
            }
            if s.boundary == Boundary::Grounded && small_coupling(&matrix) {
                warnings.push(json!("--boundary grounded: the box takes most of the fringing field, so couplings below a tenth of the self capacitance come out far too low (85–90 % on the guard coupon, validation/parasitics.md); use the open boundary"));
            }
            result["c_maxwell_f"] = json!(matrix);
            // (a quiet net's induced charge is negative)
            let far = |i: usize| matrix[i].iter().sum::<f64>() + quiet.iter().map(|row| row[i].re).sum::<f64>();
            result["c_to_environment_f"] = json!((0..matrix.len()).map(far).collect::<Vec<_>>());
            if connected {
                result["couplings"] = couplings(board, &region, &labels, &matrix, &quiet, far);
            }
            capacitance = Some(c);
        }
        electrodes = Some(labels);
    }
    let mut rl_model = None;
    if matches!(stage, Stage::Ms | Stage::Export) && !mqs_spice && !ports.is_empty() {
        let m = magnetic::dc(&mesh, &ports, s.volume)?;
        result["r_dc_ohm"] = json!(m.r);
        result["l_dc_h"] = json!(m.l);
        rl_model = Some(m);
    }
    let layout = magnetic::FilamentLayout {
        depth: s.depth,
        width: s.width,
        strands: q.separate_filaments.then(|| magnetic::StrandGrid {
            axis: usize::from(q.filament_axis == Some(FilamentAxis::Y)),
            length: q.length_filaments.unwrap_or(1),
            graded_edges: q.edge_filaments,
            via_bands: q.via_filaments.unwrap_or(0),
        }),
        surface: q.surface_filaments,
        volume: s.volume,
        far_angle: (q.mqs_solver == Some(MqsSolver::Compressed))
            .then(|| q.mqs_far_angle.unwrap_or(magnetic::AUTO_FAR_ANGLE)),
        auto: q.mqs_solver.is_none(),
        skin: None,
    };
    let mut layout = layout;
    let top = q.skin_at_hz.or_else(|| q.frequencies.as_deref().and_then(|f| f.last()).copied()).unwrap_or(0.0);
    if top > 0.0 && !q.separate_filaments && q.mqs_solver != Some(MqsSolver::Fasterhenry) {
        let delta_mm = (mesh.rho / (std::f64::consts::PI * top * kisi_board::num::MU0)).sqrt() / mesh::MM;
        layout.skin = Some(magnetic::Skin {
            delta_mm,
            depth: q.filaments.is_none() && !q.surface_filaments,
            edge: q.width_filaments.is_none(),
            max_depth: s.max_depth,
            max_edge: s.max_edge,
        });
    }
    let mut used = layout;
    let magnetic_sweep = stage == Stage::Mqs || mqs_spice;
    if magnetic_sweep {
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
        if let Some(skin) = layout.skin {
            result["model"]["filament_layout"] = json!("graded from the skin depth at the highest frequency");
            result["model"]["skin_depth_mm"] = json!(skin.delta_mm);
            result["model"]["filament_caps"] =
                json!({"through_thickness": skin.max_depth, "at_copper_edges": skin.max_edge});
        }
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
        result["model"]["mqs_solver"] = json!("fasterhenry");
        result["model"]["magnetic"] = json!("fasterhenry PEEC on the copper sheet graph with explicit returns");
        result["model"]["mqs_upstream"] = upstream;
        result["z_rl_ohm"] = json!(matrices.iter().map(|m| to_pairs(m)).collect::<Vec<_>>());
    } else if stage == Stage::Mqs {
        let current_port = q.mqs_current_port.map(|n| n - 1);
        let z =
            magnetic::sweep(&mesh, &ports, q.frequencies.as_deref().unwrap(), layout, q.worker_limit(), current_port)?;
        used = z.layout;
        result["model"]["mqs_solver"] = json!(z.stats.solver);
        result["model"]["mqs_coupling"] = json!(z.stats);
        result["z_rl_ohm"] = json!(z.response.iter().map(|m| to_pairs(m)).collect::<Vec<_>>());
        if let Some(currents) = z.currents {
            result["mqs_currents"] = json!(currents);
        }
    }
    if mqs_spice {
        let frequencies = q.frequencies.as_deref().unwrap();
        let m = magnetic::reduce(&mesh, &ports, frequencies, layout, q.mqs_reference_data.as_ref())?;
        used = m.layout;
        result["model"]["mqs_reduction"] = json!({
            "filaments": m.stats.filaments, "loop_modes": m.modes, "mode_limit_reached": m.limited,
            "checked_band_hz": [0.0, frequencies[frequencies.len() - 1]], "verification": m.verification
        });
        result["model"]["mqs_solver"] = json!(m.stats.solver);
        result["model"]["mqs_coupling"] = json!(m.stats);
        if m.verification.iter().any(|p| p.max_port_scaled_error > 0.01) {
            warnings.push(json!("the reduced MQS model exceeds 1 % port-scaled error at a checked frequency; see model.mqs_reduction.verification"));
        }
        if let Some(reference) = m.reference {
            if reference.samples.iter().any(|p| !p.within_tolerance) {
                warnings.push(json!("MQS differs from the external field reference at one or more sampled frequencies; see model.mqs_reference.samples"));
            }
            result["model"]["mqs_reference"] = json!(reference);
        }
        rl_model = Some(m.rl);
    }
    let caps = |l: &magnetic::FilamentLayout| l.skin.map(|s| (s.max_depth, s.max_edge));
    if caps(&used) != caps(&layout) {
        result["model"]["filament_caps"] =
            json!(used.skin.map(|s| json!({"through_thickness": s.max_depth, "at_copper_edges": s.max_edge})));
        warnings.push(json!("the window needs more filaments than the MQS solve's budget: those graded from the skin depth were capped (model.filament_caps); AC resistance is resolved to a lower frequency (accuracy.r_ac)"));
    }
    let layout = used;
    let mut port_islands = vec![false; mesh.islands];
    for p in &ports {
        port_islands[mesh.sites[p.a].island] = true;
    }
    let ac_resolved_hz = magnetic_sweep.then(|| {
        let driven = mesh.edges.iter().copied().filter(|e| {
            let (a, b) = (mesh.sites[e.a], mesh.sites[e.b]);
            a.layer == b.layer && port_islands[a.island]
        });
        accuracy::skin_resolved_hz(layout.outer_slice(driven), mesh.rho)
    });
    if let (Some(limit), Some(f)) = (ac_resolved_hz, q.frequencies.as_deref().and_then(|f| f.last())) {
        if *f > limit {
            warnings.push(json!(format!(
                "AC resistance above {} is not resolved: the outer filaments (through the copper, or across a branch at a copper edge) are larger than the skin depth there; R(f) comes out too low (see accuracy.r_ac)",
                accuracy::hz_text(limit)
            )));
        }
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
        if let Some(path) = out {
            result["_write"] = json!({"path": path, "content": text});
        } else {
            result["netlist"] = json!(text);
        }
    }
    result["accuracy"] = accuracy::block(q.accuracy(), electric, !ports.is_empty(), magnetic_sweep, ac_resolved_hz);
    result["warnings"] = json!(warnings);
    Ok(result)
}

/// Per electrode its capacitance to every net it sees, the strongest first; weaker ones than `LISTED` of its own
/// capacitance are summed.
fn couplings(
    board: &Board,
    region: &region::Region<'_>,
    labels: &electric::Electrodes,
    c: &[Vec<f64>],
    quiet: &[Vec<Cx>],
    far: impl Fn(usize) -> f64,
) -> Value {
    const LISTED: f64 = 1e-3;
    let net_of = |i: usize| {
        let name = &labels.names[i][0];
        let t = region.terminals.iter().chain(&region.reference_pad).find(|t| t.name == name);
        let pad = t.and_then(|t| region.pads.iter().find(|p| t.pad_indices.contains(&p.source_index)));
        pad.map_or("", |p| board.net_name(p.geometry.net))
    };
    let share = |x: f64, own: f64| (x / own * 1e4).round() / 1e4;
    let rows = (0..c.len()).map(|i| {
        let own = c[i][i];
        let electrodes = (0..c.len()).filter(|&j| j != i).map(|j| (net_of(j), Some(&labels.names[j]), -c[i][j]));
        let nets = labels.quiet.iter().zip(quiet).map(|(&n, row)| (board.net_name(n), None, -row[i].re));
        let mut to: Vec<_> = electrodes.chain(nets).collect();
        to.sort_by(|a, b| b.2.total_cmp(&a.2));
        let (listed, rest): (Vec<_>, Vec<_>) = to.into_iter().partition(|x| x.1.is_some() || x.2 >= LISTED * own);
        let to: Vec<Value> = listed
            .into_iter()
            .map(|(net, electrode, x)| {
                let mut v = json!({"net": net, "c_f": x, "share": share(x, own)});
                if let Some(e) = electrode {
                    v["electrode"] = json!(e);
                }
                v
            })
            .collect();
        json!({
            "electrode": labels.names[i], "net": net_of(i), "c_total_f": own, "to": to,
            "others_f": rest.iter().map(|x| x.2).sum::<f64>(), "environment_f": far(i),
        })
    });
    rows.collect()
}

/// Whether a Maxwell matrix has a coupling below a tenth of the smaller self capacitance.
fn small_coupling(c: &[Vec<f64>]) -> bool {
    (0..c.len()).any(|i| (0..i).any(|j| c[i][j].abs() < 0.1 * c[i][i].abs().min(c[j][j].abs())))
}

/// Solve frequency batches on up to `workers` threads, in the order of `frequencies`.
fn frequency_batches<T: Send>(
    frequencies: &[f64],
    workers: usize,
    solve: impl Fn(&[f64]) -> Result<Vec<T>, String> + Sync,
) -> Result<Vec<T>, String> {
    let batches: Vec<_> = frequencies.chunks(frequencies.len().div_ceil(workers.max(1)).max(1)).collect();
    let parts = par::map_capped(workers, batches, solve);
    let mut result = Vec::with_capacity(frequencies.len());
    for part in parts {
        result.extend(part?);
    }
    Ok(result)
}
