//! Project a copper current graph onto physical pad pairs. MQS solves for current redistribution.

use super::mesh::{Edge, Mesh, MM, NONE};
use super::Terminal;
use crate::num::{Cx, MU0};
use kisi_sparse::{ComplexLu, SymbolicLu};

const MAX_MS_BRANCHES: usize = 2_500;
const MAX_MQS_FILAMENTS: usize = 650;

pub(super) struct Port<'a> {
    pub plus: &'a str,
    pub minus: &'a str,
    pub a: usize,
    pub b: usize,
}

impl<'a> Port<'a> {
    pub fn from_terminals(mesh: &Mesh<'_>, a: &Terminal<'a>, b: &Terminal<'a>) -> Result<Self, String> {
        let single = |t: &Terminal<'_>| {
            let v = mesh.contacts(t)?;
            if v.len() != 1 {
                return Err(format!("RL terminal '{}' needs one physical pad instance", t.name));
            }
            Ok(v[0])
        };
        let (i, j) = (single(a)?, single(b)?);
        if i == j {
            return Err(format!("port {},{} has one raster contact; reduce --cell-mm", a.name, b.name));
        }
        if mesh.sites[i].island != mesh.sites[j].island {
            return Err(format!("port {},{} has no galvanic path inside --bounds", a.name, b.name));
        }
        Ok(Self { plus: a.name, minus: b.name, a: i, b: j })
    }
}

/// A straight current channel with Gaussian points for the regularised Neumann integral.
#[derive(Clone, Copy)]
struct Filament {
    a: usize,
    b: usize,
    r: f64,
    dl: [f64; 3],
    pos: [[f64; 3]; 3],
    radius2: f64,
}

impl Filament {
    fn new(mesh: &Mesh<'_>, edge: Edge, index: usize, layers: usize) -> Self {
        let (mut a, mut b) = (mesh.point(edge.a), mesh.point(edge.b));
        let dz = edge.thickness * ((index as f64 + 0.5) / layers as f64 - 0.5);
        a[2] += dz;
        b[2] += dz;
        let dl: [f64; 3] = std::array::from_fn(|i| (b[i] - a[i]) * MM);
        let length = dot(dl, dl).sqrt();
        let k = (3.0f64 / 5.0).sqrt();
        let pos = [-k, 0.0, k].map(|s| std::array::from_fn(|i| a[i] * MM + (0.5 + 0.5 * s) * dl[i]));
        let radius = (edge.width + edge.thickness / layers as f64) * MM * 0.20;
        Self {
            a: edge.a,
            b: edge.b,
            r: mesh.rho * length * layers as f64 / (edge.area * MM * MM),
            dl,
            pos,
            radius2: radius * radius,
        }
    }

    fn partial_l(&self, b: &Self) -> f64 {
        let dot = dot(self.dl, b.dl);
        if dot == 0.0 {
            return 0.0;
        }
        let weights = [5.0 / 18.0, 4.0 / 9.0, 5.0 / 18.0];
        let mut sum = 0.0;
        for (i, a) in self.pos.iter().enumerate() {
            for (j, bpos) in b.pos.iter().enumerate() {
                let r2 = (a[0] - bpos[0]).powi(2) + (a[1] - bpos[1]).powi(2) + (a[2] - bpos[2]).powi(2);
                sum += weights[i] * weights[j] / (r2 + self.radius2 + b.radius2).sqrt();
            }
        }
        MU0 / (4.0 * std::f64::consts::PI) * dot * sum
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

fn filaments<'a>(mesh: &'a Mesh<'_>, layers: usize) -> impl Iterator<Item = Filament> + 'a {
    mesh.edges.iter().flat_map(move |&e| {
        let n = if mesh.sites[e.a].layer == mesh.sites[e.b].layer { layers } else { 1 };
        (0..n).map(move |i| Filament::new(mesh, e, i, n))
    })
}

/// Remove one voltage gauge per floating galvanic component. All components still carry currents.
fn voltage_indices(mesh: &Mesh<'_>, active: Option<&[bool]>) -> (Vec<usize>, usize) {
    let mut seen = vec![false; mesh.islands];
    let mut next = 0;
    let ids = mesh
        .sites
        .iter()
        .map(|s| {
            if active.is_some_and(|a| !a[s.island]) || !std::mem::replace(&mut seen[s.island], true) {
                NONE
            } else {
                next += 1;
                next - 1
            }
        })
        .collect();
    (ids, next)
}

fn source(n: usize, index: &[usize], p: &Port<'_>, offset: usize, sign: f64) -> Vec<(f64, f64)> {
    let mut b = vec![(0.0, 0.0); n];
    for (node, i) in [(p.a, sign), (p.b, -sign)] {
        if index[node] != NONE {
            b[offset + index[node]].0 += i;
        }
    }
    b
}

pub(super) struct Static {
    pub r: Vec<Vec<f64>>,
    pub l: Vec<Vec<f64>>,
}

pub(super) fn dc(mesh: &Mesh<'_>, ports: &[Port<'_>]) -> Result<Static, String> {
    let mut active = vec![false; mesh.islands];
    for p in ports {
        active[mesh.sites[p.a].island] = true;
    }
    // At DC an unexcited galvanic island carries zero current. MQS keeps all islands for eddy currents.
    let f: Vec<_> = mesh
        .edges
        .iter()
        .copied()
        .filter(|e| active[mesh.sites[e.a].island])
        .take(MAX_MS_BRANCHES + 1)
        .map(|e| Filament::new(mesh, e, 0, 1))
        .collect();
    if f.len() > MAX_MS_BRANCHES {
        return Err(format!("MS branch count exceeds {MAX_MS_BRANCHES}; increase --cell-mm or reduce --bounds"));
    }
    let (indices, n) = voltage_indices(mesh, Some(&active));
    let mut stamps = Vec::new();
    for b in &f {
        for (a, c) in [(indices[b.a], indices[b.b]), (indices[b.b], indices[b.a])] {
            if a != NONE {
                stamps.push((a, a, 1.0 / b.r, 0.0));
                if c != NONE {
                    stamps.push((a, c, -1.0 / b.r, 0.0));
                }
            }
        }
    }
    let lu = ComplexLu::new(n, &stamps).map_err(|e| format!("DC copper conductance factorisation failed ({e})"))?;
    let rhs: Vec<_> = ports.iter().map(|p| source(n, &indices, p, 0, 1.0)).collect();
    let v = lu.solve(&rhs).map_err(|e| format!("DC copper solve failed ({e})"))?;
    let u: Vec<Vec<f64>> = v
        .iter()
        .map(|column| {
            let voltage = |i: usize| if indices[i] == NONE { 0.0 } else { column[indices[i]].0 };
            f.iter().map(|b| (voltage(b.a) - voltage(b.b)) / b.r).collect()
        })
        .collect();

    // Project pair contributions directly onto the port matrix without storing a branch matrix.
    let p = ports.len();
    let mut l = vec![vec![0.0; p]; p];
    let mut r = l.clone();
    let mut lu = vec![vec![0.0; f.len()]; p];
    for (i, a) in f.iter().enumerate() {
        for (j, b) in f[..=i].iter().enumerate() {
            let value = a.partial_l(b);
            for k in 0..p {
                lu[k][i] += value * u[k][j];
                if i != j {
                    lu[k][j] += value * u[k][i];
                }
            }
        }
    }
    for i in 0..p {
        for j in 0..=i {
            let rij = f.iter().enumerate().map(|(k, b)| u[i][k] * b.r * u[j][k]).sum();
            let lij = u[i].iter().zip(&lu[j]).map(|(a, b)| a * b).sum();
            r[i][j] = rij;
            r[j][i] = rij;
            l[i][j] = lij;
            l[j][i] = lij;
        }
    }
    Ok(Static { r, l })
}

pub(super) fn sweep(
    mesh: &Mesh<'_>,
    ports: &[Port<'_>],
    frequencies: &[f64],
    layers: usize,
) -> Result<Vec<Vec<Vec<Cx>>>, String> {
    let f: Vec<_> = filaments(mesh, layers).take(MAX_MQS_FILAMENTS + 1).collect();
    let nf = f.len();
    if nf > MAX_MQS_FILAMENTS {
        return Err(format!("MQS needs more than {MAX_MQS_FILAMENTS} filaments; increase --cell-mm, reduce --bounds or use fewer --filaments"));
    }
    let (indices, nv) = voltage_indices(mesh, None);
    let n = nf + nv;
    let mut l = Vec::with_capacity(nf * nf / 2 + nf);
    let mut stamps = Vec::with_capacity(nf * nf + 4 * nf);
    for (i, a) in f.iter().enumerate() {
        for (j, b) in f[..=i].iter().enumerate() {
            let lvalue = a.partial_l(b);
            if lvalue != 0.0 || i == j {
                l.push((i, j, lvalue));
            }
        }
        for (node, sign) in [(a.a, -1.0), (a.b, 1.0)] {
            if indices[node] != NONE {
                let j = nf + indices[node];
                stamps.push((i, j, sign, 0.0));
                stamps.push((j, i, sign, 0.0));
            }
        }
    }
    let fixed = stamps.len();
    let rhs: Vec<_> = ports.iter().map(|p| source(n, &indices, p, nf, -1.0)).collect();
    let mut symbolic: Option<SymbolicLu> = None;
    frequencies
        .iter()
        .map(|&frequency| {
            stamps.truncate(fixed);
            let omega = std::f64::consts::TAU * frequency;
            for &(i, j, lp) in &l {
                let loss = if i == j { f[i].r } else { 0.0 };
                stamps.push((i, j, loss, omega * lp));
                if i != j {
                    stamps.push((j, i, 0.0, omega * lp));
                }
            }
            let (lu, sym) = ComplexLu::with_symbolic(n, &stamps, symbolic.take())
                .map_err(|e| format!("MQS factorisation failed at {frequency} Hz ({e})"))?;
            symbolic = Some(sym);
            let columns = lu.solve(&rhs).map_err(|e| format!("MQS solve failed at {frequency} Hz ({e})"))?;
            let rows: Vec<_> = ports
                .iter()
                .map(|p| {
                    columns
                        .iter()
                        .map(|v| {
                            let at = |i| {
                                if indices[i] == NONE {
                                    Cx::new(0.0, 0.0)
                                } else {
                                    let (re, im) = v[nf + indices[i]];
                                    Cx::new(re, im)
                                }
                            };
                            at(p.a) - at(p.b)
                        })
                        .collect()
                })
                .collect();
            Ok(rows)
        })
        .collect()
}
