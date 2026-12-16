//! Project a copper current graph onto physical pad pairs. MQS solves for current redistribution.

use super::mesh::{Components, Edge, Mesh, MM, NONE};
use super::Terminal;
use crate::num::{Cx, MU0};
use kisi_sparse::{ComplexLu, ComplexPattern, SymbolicLu};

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

pub(super) struct RlMatrix {
    pub r: Vec<Vec<f64>>,
    pub l: Vec<Vec<f64>>,
}

pub(super) fn dc(mesh: &Mesh<'_>, ports: &[Port<'_>]) -> Result<RlMatrix, String> {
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
    Ok(RlMatrix { r, l })
}

type Matrix = Vec<Vec<Cx>>;

struct Mqs {
    filaments: Vec<Filament>,
    inductance: Vec<(usize, usize, f64)>,
    pattern: ComplexPattern,
    values: Vec<(f64, f64)>,
    fixed: usize,
    indices: Vec<usize>,
    rhs: Vec<Vec<(f64, f64)>>,
    symbolic: Option<SymbolicLu>,
}

impl Mqs {
    fn new(mesh: &Mesh<'_>, ports: &[Port<'_>], layers: usize) -> Result<Self, String> {
        let f: Vec<_> = filaments(mesh, layers).take(MAX_MQS_FILAMENTS + 1).collect();
        let nf = f.len();
        if nf > MAX_MQS_FILAMENTS {
            return Err(format!("MQS needs more than {MAX_MQS_FILAMENTS} filaments; increase --cell-mm, reduce --bounds or use fewer --filaments"));
        }
        let (indices, nv) = voltage_indices(mesh, None);
        let size = nf + nv;
        let mut inductance = Vec::with_capacity(nf * nf / 2 + nf);
        let mut positions = Vec::with_capacity(nf * nf + 4 * nf);
        let mut values = Vec::with_capacity(positions.capacity());
        for (i, a) in f.iter().enumerate() {
            for (j, b) in f[..=i].iter().enumerate() {
                let value = a.partial_l(b);
                if value != 0.0 || i == j {
                    inductance.push((i, j, value));
                }
            }
            for (node, sign) in [(a.a, -1.0), (a.b, 1.0)] {
                if indices[node] != NONE {
                    let j = nf + indices[node];
                    positions.extend([(i, j), (j, i)]);
                    values.extend([(sign, 0.0), (sign, 0.0)]);
                }
            }
        }
        let fixed = values.len();
        for &(i, j, _) in &inductance {
            positions.push((i, j));
            values.push((if i == j { f[i].r } else { 0.0 }, 0.0));
            if i != j {
                positions.push((j, i));
                values.push((0.0, 0.0));
            }
        }
        let pattern = ComplexPattern::new(size, &positions).map_err(|e| format!("invalid MQS matrix pattern ({e})"))?;
        let rhs = ports.iter().map(|p| source(size, &indices, p, nf, -1.0)).collect();
        Ok(Self { filaments: f, inductance, pattern, values, fixed, indices, rhs, symbolic: None })
    }

    fn excite(&mut self, frequency: f64) -> Result<Vec<Vec<(f64, f64)>>, String> {
        let omega = std::f64::consts::TAU * frequency;
        let mut k = self.fixed;
        for &(i, j, lp) in &self.inductance {
            let x = omega * lp;
            self.values[k].1 = x;
            k += 1;
            if i != j {
                self.values[k].1 = x;
                k += 1;
            }
        }
        let (lu, sym) = self
            .pattern
            .lu(&self.values, self.symbolic.take())
            .map_err(|e| format!("MQS factorisation failed at {frequency} Hz ({e})"))?;
        self.symbolic = Some(sym);
        lu.solve(&self.rhs).map_err(|e| format!("MQS solve failed at {frequency} Hz ({e})"))
    }

    fn port_response(&self, ports: &[Port<'_>], columns: &[Vec<(f64, f64)>]) -> Matrix {
        ports
            .iter()
            .map(|p| {
                columns
                    .iter()
                    .map(|v| {
                        let at = |i| {
                            if self.indices[i] == NONE {
                                Cx::new(0.0, 0.0)
                            } else {
                                let (re, im) = v[self.filaments.len() + self.indices[i]];
                                Cx::new(re, im)
                            }
                        };
                        at(p.a) - at(p.b)
                    })
                    .collect()
            })
            .collect()
    }
}

pub(super) fn sweep(
    mesh: &Mesh<'_>,
    ports: &[Port<'_>],
    frequencies: &[f64],
    layers: usize,
) -> Result<Vec<Matrix>, String> {
    let mut system = Mqs::new(mesh, ports, layers)?;
    frequencies
        .iter()
        .map(|&f| {
            let currents = system.excite(f)?;
            Ok(system.port_response(ports, &currents))
        })
        .collect()
}

/// Roundoff correction for current snapshots. The forest fixes the port/loop divergence without
/// altering any chord current, so adding a projected mode cannot inject current at a pad.
struct CurrentForest {
    order: Vec<(usize, usize, usize)>,
    nodes: usize,
}

impl CurrentForest {
    fn new(branches: &[Filament], nodes: usize) -> Self {
        let mut components = Components::new(nodes);
        let mut tree = vec![Vec::new(); nodes];
        for (e, f) in branches.iter().enumerate() {
            if components.join(f.a, f.b) {
                tree[f.a].push((f.b, e));
                tree[f.b].push((f.a, e));
            }
        }
        let mut order = Vec::new();
        let mut seen = vec![false; nodes];
        for root in 0..nodes {
            if std::mem::replace(&mut seen[root], true) {
                continue;
            }
            let mut queue = vec![root];
            while let Some(p) = queue.pop() {
                for &(c, e) in &tree[p] {
                    if !std::mem::replace(&mut seen[c], true) {
                        order.push((p, c, e));
                        queue.push(c);
                    }
                }
            }
        }
        Self { order, nodes }
    }

    fn balance(&self, branches: &[Filament], current: &mut [f64], port: Option<&Port<'_>>) {
        let mut residual = vec![0.0; self.nodes];
        if let Some(p) = port {
            residual[p.a] = -1.0;
            residual[p.b] = 1.0;
        }
        for (f, &i) in branches.iter().zip(current.iter()) {
            residual[f.a] += i;
            residual[f.b] -= i;
        }
        for &(parent, child, edge) in self.order.iter().rev() {
            let sign = if branches[edge].a == child { 1.0 } else { -1.0 };
            current[edge] -= sign * residual[child];
            residual[parent] += residual[child];
        }
    }
}

pub(super) struct Reduced {
    pub rl: RlMatrix,
    pub modes: usize,
    pub filaments: usize,
    pub limited: bool,
    pub verification: Vec<Check>,
}

#[derive(serde::Serialize)]
pub(super) struct Check {
    pub frequency_hz: f64,
    pub sampled: bool,
    pub max_absolute_error_ohm: f64,
    pub max_port_scaled_error: f64,
}

const MAX_LOOP_MODES: usize = 64;

fn inner(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn append_loop(basis: &mut Vec<Vec<f64>>, mut mode: Vec<f64>, tolerance: f64) -> bool {
    // Reorthogonalise in the resistance norm. Modes are already whitened by sqrt(R).
    for _ in 0..2 {
        for v in basis.iter() {
            let a = inner(&mode, v);
            for (x, y) in mode.iter_mut().zip(v) {
                *x -= a * y;
            }
        }
    }
    let norm = inner(&mode, &mode).sqrt();
    if norm <= tolerance {
        return false;
    }
    if basis.len() == MAX_LOOP_MODES {
        return true;
    }
    mode.iter_mut().for_each(|v| *v /= norm);
    basis.push(mode);
    false
}

fn project(system: &Mqs, dc: Vec<Vec<f64>>, loops: Vec<Vec<f64>>, weights: &[f64]) -> RlMatrix {
    let np = dc.len();
    let mut basis = dc;
    basis.extend(loops);
    let dim = basis.len();
    let mut r = vec![vec![0.0; dim]; dim];
    for i in 0..np {
        for j in 0..=i {
            let rij = inner(&basis[i], &basis[j]);
            r[i][j] = rij;
            r[j][i] = rij;
        }
    }
    // DC minimises R-energy, and the loops were made orthonormal in that norm.
    for i in np..dim {
        r[i][i] = 1.0;
    }
    for v in &mut basis {
        for (x, w) in v.iter_mut().zip(weights) {
            *x /= w;
        }
    }
    let mut l = vec![vec![0.0; dim]; dim];
    for (j, currents) in basis.iter().enumerate() {
        let mut flux = vec![0.0; weights.len()];
        for &(a, b, value) in &system.inductance {
            flux[a] += value * currents[b];
            if a != b {
                flux[b] += value * currents[a];
            }
        }
        for i in 0..=j {
            let lij = inner(&basis[i], &flux);
            l[i][j] = lij;
            l[j][i] = lij;
        }
    }
    RlMatrix { r, l }
}

pub(super) fn reduce(
    mesh: &Mesh<'_>,
    ports: &[Port<'_>],
    frequencies: &[f64],
    layers: usize,
) -> Result<Reduced, String> {
    let mut system = Mqs::new(mesh, ports, layers)?;
    let nf = system.filaments.len();
    let weights: Vec<f64> = system.filaments.iter().map(|f| f.r.sqrt()).collect();
    let forest = CurrentForest::new(&system.filaments, mesh.sites.len());
    let at_dc = system.excite(0.0)?;
    let dc: Vec<Vec<f64>> = at_dc
        .iter()
        .zip(ports)
        .map(|(column, p)| {
            let mut i: Vec<_> = column[..nf].iter().map(|p| p.0).collect();
            forest.balance(&system.filaments, &mut i, Some(p));
            i.iter_mut().zip(&weights).for_each(|(x, w)| *x *= w);
            i
        })
        .collect();

    let mut loops = Vec::new();
    let mut limited = false;
    let mut references = vec![(0.0, true, system.port_response(ports, &at_dc))];
    for &f in frequencies.iter().filter(|&&f| f > 0.0) {
        let sample = system.excite(f)?;
        for (currents, bias) in sample.iter().zip(&dc) {
            let tolerance = 1e-10 * inner(bias, bias).sqrt();
            for real in [true, false] {
                let mut mode = currents[..nf]
                    .iter()
                    .zip(bias)
                    .zip(&weights)
                    .map(|((&(re, im), dc), w)| if real { re - dc / w } else { im })
                    .collect::<Vec<_>>();
                forest.balance(&system.filaments, &mut mode, None);
                mode.iter_mut().zip(&weights).for_each(|(x, w)| *x *= w);
                limited |= append_loop(&mut loops, mode, tolerance);
            }
        }
        references.push((f, true, system.port_response(ports, &sample)));
    }

    let modes = loops.len();
    let rl = project(&system, dc, loops, &weights);
    // Check the projected network at sampled and intermediate frequencies against the full solve.
    let mut previous = 0.0_f64;
    for &f in frequencies.iter().filter(|&&f| f > 0.0) {
        let middle = if previous == 0.0 { f * 0.5 } else { (previous.ln() * 0.5 + f.ln() * 0.5).exp() };
        if middle > previous && middle < f {
            let sample = system.excite(middle)?;
            references.push((middle, false, system.port_response(ports, &sample)));
        }
        previous = f;
    }
    references.sort_by(|a, b| a.0.total_cmp(&b.0));
    let verification = references
        .into_iter()
        .map(|(frequency_hz, sampled, reference)| {
            let approx = rl.response(ports.len(), frequency_hz)?;
            let mut max_absolute_error_ohm: f64 = 0.0;
            let mut max_port_scaled_error: f64 = 0.0;
            for i in 0..ports.len() {
                for j in 0..ports.len() {
                    let diff = (reference[i][j] - approx[i][j]).abs();
                    let scale = reference[i][i].abs().sqrt() * reference[j][j].abs().sqrt();
                    max_absolute_error_ohm = max_absolute_error_ohm.max(diff);
                    max_port_scaled_error = max_port_scaled_error.max(diff / scale.max(f64::MIN_POSITIVE));
                }
            }
            Ok(Check { frequency_hz, sampled, max_absolute_error_ohm, max_port_scaled_error })
        })
        .collect::<Result<_, String>>()?;
    Ok(Reduced { rl, modes, filaments: nf, limited, verification })
}

impl RlMatrix {
    /// Impedance of the exposed series branches with the internal loop voltages set to zero.
    fn response(&self, ports: usize, frequency: f64) -> Result<Matrix, String> {
        let nf = self.r.len() - ports;
        let omega = std::f64::consts::TAU * frequency;
        let z = |i: usize, j: usize| Cx::new(self.r[i][j], omega * self.l[i][j]);
        let mut result: Matrix = (0..ports).map(|i| (0..ports).map(|j| z(i, j)).collect()).collect();
        if nf == 0 {
            return Ok(result);
        }
        let matrix: Vec<_> = (0..nf)
            .flat_map(|i| {
                (0..nf).map(move |j| {
                    let v = z(ports + i, ports + j);
                    (i, j, v.re, v.im)
                })
            })
            .collect();
        let rhs: Vec<_> = (0..ports)
            .map(|j| {
                (0..nf)
                    .map(|i| {
                        let v = z(ports + i, j);
                        (-v.re, -v.im)
                    })
                    .collect()
            })
            .collect();
        let currents = ComplexLu::new(nf, &matrix)
            .and_then(|lu| lu.solve(&rhs))
            .map_err(|e| format!("reduced MQS verification failed at {frequency} Hz ({e})"))?;
        for i in 0..ports {
            for j in 0..ports {
                for (k, &(re, im)) in currents[j].iter().enumerate() {
                    result[i][j] = result[i][j] + z(i, ports + k) * Cx::new(re, im);
                }
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorted_loop_impedance_matches_analytic_result() {
        let r = 0.02;
        let rl = 0.04;
        let l = 4e-9;
        let ll = 2e-9;
        let m = -1.5e-9;
        let network = RlMatrix { r: vec![vec![r, 0.0], vec![0.0, rl]], l: vec![vec![l, m], vec![m, ll]] };
        let dc = network.response(1, 0.0).unwrap();
        assert_eq!(dc[0][0], Cx::new(r, 0.0));
        for frequency in [1e5, 1e6, 1e7, 1e8, 1e9] {
            let omega = std::f64::consts::TAU * frequency;
            let response = network.response(1, frequency).unwrap()[0][0];
            let delta = Cx::new(omega.powi(2) * m.powi(2), 0.0) / Cx::new(rl, omega * ll);
            assert!((response - (Cx::new(r, omega * l) + delta)).abs() < 1e-12);
            assert!(response.re > r);
            assert!(response.im > 0.0 && response.im < omega * l);
        }
    }
}
