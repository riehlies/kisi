//! Static RLC multiport export. Coupled inductance is realised with ideal transformers.

use crate::electric::{ElectricSolver, Electrodes, Matrix};
use crate::magnetic::{Port, RlMatrix};
use crate::mesh::{Components, Mesh};
use kisi_board::num::Cx;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

#[derive(Clone, Copy)]
pub(super) enum Electric<'a> {
    Maxwell(&'a [Vec<Cx>]),
    Eqs(&'a EqsNetwork),
}

pub(super) fn netlist(
    mesh: &Mesh<'_>,
    electric: Option<(&Electrodes, Electric<'_>)>,
    ports: &[Port<'_>],
    magnetic: Option<&RlMatrix>,
) -> Result<(String, Vec<String>), String> {
    let mut pins = Vec::new();
    let mut by_name = HashMap::new();
    let mut add = |name: &str| {
        let n = pins.len() + 1;
        by_name.entry(name.to_string()).or_insert_with(|| {
            pins.push(name.to_string());
            n
        });
    };
    let mut terminal_sites = BTreeMap::new();
    for p in ports {
        add(p.plus);
        add(p.minus);
        terminal_sites.insert(p.plus, p.a);
        terminal_sites.insert(p.minus, p.b);
    }
    if let Some((e, _)) = electric {
        for names in &e.names {
            if names.len() != 1 {
                return Err("select one --pad per electrostatic electrode for SPICE export".into());
            }
            add(&names[0]);
        }
    }

    let mut forest = Components::new(pins.len() + 1);
    let mut island_anchor = HashMap::new();
    for p in ports {
        if !forest.join(by_name[p.plus], by_name[p.minus]) {
            return Err("SPICE export needs independent --port pairs; remove a port from the closed chain".into());
        }
    }
    let mut named_site = HashMap::new();
    for (&name, &site) in &terminal_sites {
        if named_site.insert(site, name).is_some() {
            return Err(format!("two exported RL pins share a copper cell; {}", crate::mesh::FINER));
        }
        let island = mesh.sites[site].island;
        let root = forest.root(by_name[name]);
        if island_anchor.insert(island, root).is_some_and(|earlier| earlier != root) {
            return Err("SPICE export needs a connected set of --port pairs on each RL island".into());
        }
    }
    if let Some((e, _)) = electric {
        for (i, names) in e.names.iter().enumerate() {
            if island_anchor.contains_key(&e.island_of(i)) && !terminal_sites.contains_key(names[0].as_str()) {
                return Err(format!(
                    "capacitive pad '{}' is on an RL island; attach it to a --port endpoint",
                    names[0]
                ));
            }
        }
    }

    let pin = |name: &str| format!("p{}", by_name[name]);
    let mut text = String::from("* Kisi PCB parasitics (quasistatic estimate)\n");
    for name in &pins {
        writeln!(text, "* {} = {}", pin(name), name.replace(['\n', '\r'], " ")).unwrap();
    }
    write!(text, ".subckt kisi_parasitics").unwrap();
    for i in 1..=pins.len() {
        write!(text, " p{i}").unwrap();
    }
    if electric.is_some() {
        write!(text, " env").unwrap();
    }
    text.push('\n');

    if let Some((e, Electric::Maxwell(c))) = electric {
        let tolerance = c.iter().enumerate().map(|(i, row)| row[i].re.abs()).fold(0.0, f64::max) * 1e-9;
        for i in 0..c.len() {
            let a = pin(&e.names[i][0]);
            for j in 0..i {
                let value = -c[i][j].re;
                if value < -tolerance {
                    return Err("non-passive capacitive coupling; refine the electric mesh".into());
                }
                if value > 0.0 {
                    writeln!(text, "Cc{i}_{j} {a} {} {}", pin(&e.names[j][0]), num(value)).unwrap();
                }
            }
            let to_environment = c[i].iter().map(|v| v.re).sum::<f64>();
            if to_environment < -tolerance {
                return Err("negative environment capacitance; refine the electric mesh".into());
            }
            if to_environment > 0.0 {
                writeln!(text, "Ce{i} {a} env {}", num(to_environment)).unwrap();
            }
        }
    }
    if let Some((e, Electric::Eqs(y))) = electric {
        let pins: Vec<_> = e.names.iter().map(|names| pin(&names[0])).collect();
        y.write(&mut text, &pins);
    }

    if let Some(m) = magnetic {
        // If L = T T^T, drive one unit inductor per column of T with sum(T_ik I_i).
        // Each ideal transformer reflects T_ik V_k into its port's series voltage.
        let t = positive_factors(&m.l, "inductance", 0.0)?;
        // Reduced MQS loop coordinates are shorted internal series branches.
        for i in 0..m.r.len() {
            let (plus, minus) = ports.get(i).map_or_else(|| ("0".into(), "0".into()), |p| (pin(p.plus), pin(p.minus)));
            let mut end = format!("rs{i}");
            writeln!(text, "Vs{i} {plus} {end} 0").unwrap();
            let next = format!("r{i}");
            writeln!(text, "Rr{i} {end} {next} {}", num(m.r[i][i])).unwrap();
            end = next;
            for (j, &r) in m.r[i].iter().enumerate() {
                if j != i && r != 0.0 {
                    let next = format!("rm{i}_{j}");
                    writeln!(text, "Hr{i}_{j} {end} {next} Vs{j} {}", num(r)).unwrap();
                    end = next;
                }
            }
            for (k, &turns) in t[i].iter().enumerate().filter(|&(_, &v)| v != 0.0) {
                let next = format!("lm{i}_{k}");
                writeln!(text, "Fl{i}_{k} 0 ml{k} Vs{i} {}", num(turns)).unwrap();
                writeln!(text, "El{i}_{k} {end} {next} ml{k} 0 {}", num(turns)).unwrap();
                end = next;
            }
            writeln!(text, "Ve{i} {end} {minus} 0").unwrap();
        }
        for k in 0..t.len() {
            if t[k][k] > 0.0 {
                writeln!(text, "Ll{k} ml{k} 0 1").unwrap();
            }
        }
    }
    text.push_str(".ends kisi_parasitics\n");
    if electric.is_some() {
        pins.push("env (outer electric reference)".into());
    }
    Ok((text, pins))
}

fn positive_factors(l: &[Vec<f64>], quantity: &str, noise: f64) -> Result<Vec<Vec<f64>>, String> {
    let n = l.len();
    let mut t = vec![vec![0.0; n]; n];
    // Scale to unit diagonal before Cholesky. Internal loop and port coordinates have different units.
    if (0..n).any(|i| !l[i][i].is_finite() || l[i][i] < -noise) {
        return Err(format!("{quantity} matrix has an invalid diagonal"));
    }
    let scale: Vec<_> = (0..n).map(|i| if l[i][i] > noise { l[i][i].sqrt() } else { 0.0 }).collect();
    for i in 0..n {
        for j in 0..=i {
            let (lij, tol) = if scale[i] > 0.0 && scale[j] > 0.0 {
                (l[i][j] / scale[i] / scale[j], 1e-12 + noise / scale[i] / scale[j])
            } else if l[i][j].abs() <= noise {
                (0.0, 1e-12)
            } else {
                return Err(format!("{quantity} matrix couples a zero-energy branch"));
            };
            let q = lij - (0..j).map(|k| t[i][k] * t[j][k]).sum::<f64>();
            t[i][j] = if i == j && q > tol {
                q.sqrt()
            } else if i > j && t[j][j] > 0.0 {
                q / t[j][j]
            } else if q.abs() <= tol {
                0.0
            } else {
                return Err(format!("{quantity} matrix is not positive semidefinite"));
            };
        }
    }
    for (row, s) in t.iter_mut().zip(scale) {
        row.iter_mut().for_each(|v| *v *= s);
    }
    Ok(t)
}

pub(super) struct EqsNetwork {
    g: Vec<Vec<f64>>,
    c: Vec<Vec<f64>>,
    loss: Vec<Vec<f64>>,
    relaxation: Option<(f64, f64)>,
}

pub(super) struct EqsExport {
    pub network: EqsNetwork,
    pub relaxation_s: Option<f64>,
    pub verification: Vec<EqsCheck>,
}

#[derive(serde::Serialize)]
pub(super) struct EqsCheck {
    pub frequency_hz: f64,
    pub max_absolute_error_s: f64,
    pub max_port_scaled_error: f64,
}

pub(super) fn calibrate_eqs(solver: &mut ElectricSolver, frequency: f64, sigma: f64) -> Result<EqsExport, String> {
    let frequencies = [0.0, frequency * 0.5, frequency, frequency * 2.0];
    let y = solver.sweep(&frequencies, sigma, 1)?;
    let network = EqsNetwork::calibrate(&y[0], &y[2], frequency)?;
    let verification = frequencies
        .iter()
        .zip(&y)
        .map(|(&frequency_hz, reference)| {
            let fit = network.response(frequency_hz);
            let mut max_absolute_error_s: f64 = 0.0;
            let mut max_port_scaled_error: f64 = 0.0;
            for (i, row) in reference.iter().enumerate() {
                for (j, &v) in row.iter().enumerate() {
                    let error = (fit[i][j] - v).abs();
                    let scale = reference[i][i].abs().sqrt() * reference[j][j].abs().sqrt();
                    max_absolute_error_s = max_absolute_error_s.max(error);
                    max_port_scaled_error = max_port_scaled_error.max(error / scale.max(f64::MIN_POSITIVE));
                }
            }
            EqsCheck { frequency_hz, max_absolute_error_s, max_port_scaled_error }
        })
        .collect();
    Ok(EqsExport { relaxation_s: network.relaxation.map(|(r, c)| r * c), network, verification })
}

impl EqsNetwork {
    fn calibrate(dc: &Matrix, reference: &Matrix, frequency: f64) -> Result<Self, String> {
        let omega = std::f64::consts::TAU * frequency;
        let real =
            |matrix: &Matrix| matrix.iter().map(|row| row.iter().map(|v| v.re).collect::<Vec<_>>()).collect::<Vec<_>>();
        let rate = |matrix: &[Vec<f64>]| matrix.iter().flatten().map(|v| v.abs()).fold(0.0, f64::max);
        let dc = real(dc);
        let g = positive_factors(&dc, "DC conductance", 1e-13 * rate(&dc))?;
        let loss: Vec<Vec<_>> =
            reference.iter().zip(&dc).map(|(row, dc)| row.iter().zip(dc).map(|(v, g)| v.re - g).collect()).collect();
        let noise = reference.iter().flatten().map(|v| v.re.abs()).fold(rate(&dc), f64::max) * 1e-12;
        let loss_factor = positive_factors(&loss, "EQS loss", noise)?;
        let dissipates = loss_factor.iter().flatten().any(|&v| v != 0.0);
        // A series RC contributes the measured excess conductance at the calibration frequency.
        // Match the remaining susceptance with a capacitor and keep the DC conductance separate.
        let mut wt = 1.0;
        for _ in 0..64 {
            let c: Vec<Vec<_>> = reference
                .iter()
                .zip(&loss)
                .map(|(row, loss)| {
                    row.iter().zip(loss).map(|(v, g)| (v.im - if dissipates { g / wt } else { 0.0 }) / omega).collect()
                })
                .collect();
            if let Ok(c) = positive_factors(&c, "EQS capacitance", rate(&c) * 1e-13) {
                let r = 1.0 / (1.0 + 1.0 / (wt * wt));
                return Ok(Self { g, c, loss: loss_factor, relaxation: dissipates.then_some((r, wt / (omega * r))) });
            }
            wt *= 2.0;
        }
        Err("EQS calibration could not form a passive RC model at --eqs-at".into())
    }

    fn response(&self, frequency: f64) -> Matrix {
        let omega = std::f64::consts::TAU * frequency;
        let d =
            self.relaxation.map_or(Cx::new(0.0, 0.0), |(r, c)| Cx::new(0.0, omega * c) / Cx::new(1.0, omega * c * r));
        (0..self.g.len())
            .map(|i| {
                (0..self.g.len())
                    .map(|j| {
                        let gram = |f: &[Vec<f64>]| f[i].iter().zip(&f[j]).map(|(a, b)| a * b).sum::<f64>();
                        Cx::new(gram(&self.g), omega * gram(&self.c)) + d.scale(gram(&self.loss))
                    })
                    .collect()
            })
            .collect()
    }

    fn write(&self, text: &mut String, pins: &[String]) {
        admittance_modes(text, pins, &self.g, "g", Mode::G);
        admittance_modes(text, pins, &self.c, "c", Mode::C);
        if let Some((r, c)) = self.relaxation {
            admittance_modes(text, pins, &self.loss, "d", Mode::Debye { r, c });
        }
    }
}

#[derive(Clone, Copy)]
enum Mode {
    G,
    C,
    Debye { r: f64, c: f64 },
}

fn admittance_modes(text: &mut String, pins: &[String], factors: &[Vec<f64>], kind: &str, mode: Mode) {
    // Voltage summation and current reflection are transposes, forming an ideal transformer.
    for j in 0..pins.len() {
        let id = format!("eq{kind}{j}");
        let mut sum = "0".to_string();
        for (i, pin) in pins.iter().enumerate() {
            let a = factors[i][j];
            if a != 0.0 {
                let next = format!("{id}_{i}");
                writeln!(text, "E{next} {next} {sum} {pin} env {}", num(a)).unwrap();
                writeln!(text, "F{next} {pin} env V{id} {}", num(a)).unwrap();
                sum = next;
            }
        }
        if sum == "0" {
            continue;
        }
        let load = format!("{id}_load");
        writeln!(text, "V{id} {sum} {load} 0").unwrap();
        match mode {
            Mode::G => writeln!(text, "R{id} {load} 0 1").unwrap(),
            Mode::C => writeln!(text, "C{id} {load} 0 1").unwrap(),
            Mode::Debye { r, c } => {
                let internal = format!("{id}_internal");
                writeln!(text, "R{id} {load} {internal} {}", num(r)).unwrap();
                writeln!(text, "C{id} {internal} 0 {}", num(c)).unwrap();
            }
        }
    }
}

/// A value in SPICE netlists: six significant digits in exponent form (as `kisi export` writes them).
fn num(v: f64) -> String {
    format!("{v:.6e}")
}
