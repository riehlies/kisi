//! Static RLC multiport export. Coupled inductance is realised with ideal transformers.

use super::electric::Electrodes;
use super::magnetic::{Port, Static};
use super::mesh::{Components, Mesh};
use crate::export::circuit::num;
use crate::num::Cx;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

pub(super) fn netlist(
    mesh: &Mesh<'_>,
    electric: Option<(&Electrodes, &[Vec<Cx>])>,
    ports: &[Port<'_>],
    magnetic: Option<&Static>,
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
            return Err("two exported RL pins share a copper cell; reduce --cell-mm".into());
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
    let mut text = String::from("* Kisi PCB parasitics (static quasistatic estimate)\n");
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

    if let Some((e, c)) = electric {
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

    if let Some(m) = magnetic {
        // If L = T T^T, drive one unit inductor per column of T with sum(T_ik I_i).
        // Each ideal transformer reflects T_ik V_k into its port's series voltage.
        let t = inductance_factors(&m.l)?;
        for (i, p) in ports.iter().enumerate() {
            let mut end = format!("rs{i}");
            writeln!(text, "Vs{i} {} {end} 0", pin(p.plus)).unwrap();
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
            writeln!(text, "Ve{i} {end} {} 0", pin(p.minus)).unwrap();
        }
        for k in 0..ports.len() {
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

fn inductance_factors(l: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, String> {
    let n = l.len();
    let mut t = vec![vec![0.0; n]; n];
    let tol = (0..n).map(|i| l[i][i]).fold(0.0, f64::max) * 1e-12;
    for i in 0..n {
        for j in 0..=i {
            let q = l[i][j] - (0..j).map(|k| t[i][k] * t[j][k]).sum::<f64>();
            t[i][j] = if i == j && q > tol {
                q.sqrt()
            } else if i > j && t[j][j] > 0.0 {
                q / t[j][j]
            } else if q.abs() <= tol {
                0.0
            } else {
                return Err("port inductance matrix is not positive semidefinite".into());
            };
        }
    }
    Ok(t)
}
