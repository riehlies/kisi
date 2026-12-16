//! Finite-volume Laplace and electroquasistatic solves on one layered grid.

use super::mesh::{Components, Mesh, MM, NONE};
use super::Terminal;
use crate::num::{Cx, EPS0};
use kisi_sparse::{ComplexLu, ComplexPattern, RealCholesky, SymbolicLu};
use std::fmt::Write;

const MAX_VOXELS: usize = 32_000;

#[derive(Clone, Copy, PartialEq)]
struct Material {
    er: f64,
    loss: f64,
    laminate: bool,
}

const AIR: Material = Material { er: 1.0, loss: 0.0, laminate: false };

#[derive(Clone, Copy)]
struct Slab {
    start: f64,
    height: f64,
    material: Material,
    copper: Option<usize>,
}

pub(super) struct Electrodes {
    /// Each selected electrode may have several pad names on the same copper island.
    pub names: Vec<Vec<String>>,
    /// Electrical node for each island. Selected nodes are numbered first.
    islands: Vec<usize>,
}

impl Electrodes {
    pub fn island_of(&self, electrode: usize) -> usize {
        self.islands.iter().position(|&i| i == electrode).unwrap()
    }

    pub fn from_terminals(mesh: &Mesh<'_>, terminals: &[&Terminal<'_>]) -> Result<Self, String> {
        let mut names: Vec<Vec<String>> = Vec::new();
        let mut islands = vec![NONE; mesh.islands];
        for t in terminals {
            let pads = mesh.contacts(t)?;
            let island = mesh.sites[pads[0]].island;
            if pads.iter().any(|&p| mesh.sites[p].island != island) {
                return Err(format!(
                    "pad '{}' maps to separate copper islands; refine the mesh or select individual pads",
                    t.name
                ));
            }
            if islands[island] == NONE {
                islands[island] = names.len();
                names.push(Vec::new());
            }
            names[islands[island]].push(t.name.to_string());
        }
        for (next, n) in (names.len()..).zip(islands.iter_mut().filter(|n| **n == NONE)) {
            *n = next;
        }
        Ok(Self { names, islands })
    }
}

/// Optional island ownership of each voxel is shared by the PDE and FasterCap reference export.
pub(super) struct Field {
    slabs: Vec<Slab>,
    nx: usize,
    ny: usize,
    border: usize,
    h: f64,
    origin: [f64; 2],
    metal: Vec<usize>,
    stack_nx: usize,
    stack_ny: usize,
}

impl Field {
    pub fn new(mesh: &Mesh<'_>, air_mm: f64) -> Result<Self, String> {
        let h = mesh.grid.cell;
        let border = (air_mm / h).ceil() as usize;
        let nx = mesh.grid.nx.saturating_add(border.saturating_mul(2));
        let ny = mesh.grid.ny.saturating_add(border.saturating_mul(2));
        let mut slabs = Vec::new();
        let mut z = -air_mm - mesh.stack.mask_top.as_ref().map_or(0.0, |m| m.thickness);
        let mut add = |height: f64, material: Material, copper: Option<usize>| -> Result<(), String> {
            if !height.is_finite()
                || height < 0.0
                || !material.er.is_finite()
                || material.er < 1.0
                || !material.loss.is_finite()
                || material.loss < 0.0
            {
                return Err("invalid thickness or permittivity in stackup".into());
            }
            if height == 0.0 {
                return Ok(());
            }
            let n = if copper.is_some() { 1 } else { (height / h).ceil() as usize };
            if nx.saturating_mul(ny).saturating_mul(slabs.len().saturating_add(n)) > MAX_VOXELS {
                return Err(format!(
                    "electric grid exceeds {MAX_VOXELS} voxels; increase --cell-mm or reduce --bounds/--air-mm"
                ));
            }
            let dz = height / n as f64;
            for _ in 0..n {
                slabs.push(Slab { start: z, height: dz, material, copper });
                z += dz;
            }
            Ok(())
        };
        let stack = mesh.stack;
        let laminate = |i: usize| {
            stack.dielectrics.get(i).map_or(AIR, |d| Material { er: d.epsilon_r, loss: d.loss_tangent, laminate: true })
        };
        let mask = |er| Material { er, ..AIR };
        add(air_mm, AIR, None)?;
        if let Some(m) = &stack.mask_top {
            add(m.thickness, mask(m.epsilon_r), None)?;
        }
        for (i, layer) in stack.copper.iter().enumerate() {
            let mat = if i == 0 {
                stack.mask_top.as_ref().map_or(AIR, |m| mask(m.epsilon_r))
            } else if i + 1 == stack.n() {
                stack.mask_bottom.as_ref().map_or(AIR, |m| mask(m.epsilon_r))
            } else {
                laminate(i - 1)
            };
            add(layer.thickness, mat, Some(i))?;
            if let Some(d) = stack.dielectrics.get(i) {
                add(d.thickness, laminate(i), None)?;
            }
        }
        if let Some(m) = &stack.mask_bottom {
            add(m.thickness, mask(m.epsilon_r), None)?;
        }
        add(air_mm, AIR, None)?;

        let mut metal = vec![NONE; nx * ny * slabs.len()];
        let coords = |xy| (xy % mesh.grid.nx + border, xy / mesh.grid.nx + border);
        let mut copper_slabs = vec![0; stack.n()];
        for (k, slab) in slabs.iter().enumerate() {
            if let Some(l) = slab.copper {
                copper_slabs[l] = k;
            }
        }
        for s in &mesh.sites {
            let (x, y) = coords(s.xy);
            metal[(copper_slabs[s.layer] * ny + y) * nx + x] = s.island;
        }
        // A barrel crosses the dielectric slabs at its footprint. Its sheet contacts were resolved on the copper grid.
        for barrel in &mesh.barrels {
            let (a, b) = (mesh.sites[barrel.a], mesh.sites[barrel.b]);
            let (x, y) = coords(a.xy);
            for k in
                copper_slabs[a.layer].min(copper_slabs[b.layer]) + 1..copper_slabs[a.layer].max(copper_slabs[b.layer])
            {
                let v = &mut metal[(k * ny + y) * nx + x];
                if *v != NONE && *v != a.island {
                    return Err(
                        "a plated barrel and another island occupy the same electric voxel; reduce --cell-mm".into()
                    );
                }
                *v = a.island;
            }
        }
        Ok(Self {
            slabs,
            nx,
            ny,
            border,
            h,
            origin: [mesh.grid.x0 - border as f64 * h, mesh.grid.y0 - border as f64 * h],
            metal,
            stack_nx: mesh.grid.nx,
            stack_ny: mesh.grid.ny,
        })
    }

    pub fn size(&self) -> [usize; 3] {
        [self.nx, self.ny, self.slabs.len()]
    }

    fn media(&self, x: usize, y: usize, z: usize) -> Material {
        if (self.border..self.border + self.stack_nx).contains(&x)
            && (self.border..self.border + self.stack_ny).contains(&y)
        {
            self.slabs[z].material
        } else {
            AIR
        }
    }

    fn index(&self, [x, y, z]: [usize; 3]) -> usize {
        (z * self.ny + y) * self.nx + x
    }

    pub fn prepare(&self, electrodes: &Electrodes) -> ElectricSolver {
        let m = electrodes.names.len();
        let env = m;
        let mut last = electrodes.islands.len() + 1;
        let nodes: Vec<_> = self
            .metal
            .iter()
            .map(|&island| {
                if island == NONE {
                    last += 1;
                    last - 1
                } else {
                    let i = electrodes.islands[island];
                    i + usize::from(i >= m)
                }
            })
            .collect();

        let [nx, ny, nz] = self.size();
        let mut faces = Vec::new();
        for z in 0..nz {
            let slab = self.slabs[z];
            for y in 0..ny {
                for x in 0..nx {
                    let a = self.index([x, y, z]);
                    let ma = self.media(x, y, z);
                    for (axis, (coord, limit)) in [(x, nx), (y, ny), (z, nz)].into_iter().enumerate() {
                        let vertical = axis == 2;
                        let area = MM * self.h * if vertical { self.h } else { slab.height };
                        let distance = 0.5 * if vertical { slab.height } else { self.h };
                        let first = HalfFace { material: ma, metric: area / distance };
                        if coord == 0 || coord + 1 == limit {
                            faces.push(Face { a: nodes[a], b: env, first, second: None });
                        }
                        if coord + 1 == limit {
                            continue;
                        }
                        let mut q = [x, y, z];
                        q[axis] += 1;
                        let b = self.index(q);
                        if nodes[a] == nodes[b] {
                            continue;
                        }
                        let mb = self.media(q[0], q[1], q[2]);
                        let db = if vertical { self.slabs[z + 1].height * 0.5 } else { distance };
                        let second = HalfFace { material: mb, metric: area / db };
                        let (first, second) = match (self.metal[a] != NONE, self.metal[b] != NONE) {
                            (true, false) => (second, None),
                            (false, true) => (first, None),
                            _ if ma == mb => (HalfFace { material: ma, metric: area / (distance + db) }, None),
                            _ => (first, Some(second)),
                        };
                        faces.push(Face { a: nodes[a], b: nodes[b], first, second });
                    }
                }
            }
        }
        let unknown: Vec<_> = (0..last).map(|i| if i <= m { NONE } else { i - m - 1 }).collect();
        ElectricSolver { electrodes: m, faces, unknown, factor: None }
    }

    /// Closed conductor panels in an infinite homogeneous medium (air), in FasterCap units (m).
    pub fn fastercap(&self, electrodes: &Electrodes) -> Result<String, String> {
        let mut deck = String::from("0 Kisi raster conductor panels (m); homogeneous air reference\n");
        let size = self.size();
        for z in 0..size[2] {
            for y in 0..size[1] {
                for x in 0..size[0] {
                    let pos = [x, y, z];
                    let island = self.metal[self.index(pos)];
                    if island == NONE {
                        continue;
                    }
                    let name = electrodes.islands[island] + 1;
                    let lo =
                        [self.origin[0] + x as f64 * self.h, self.origin[1] + y as f64 * self.h, self.slabs[z].start];
                    let hi = [lo[0] + self.h, lo[1] + self.h, lo[2] + self.slabs[z].height];
                    for axis in 0..3 {
                        for high in [false, true] {
                            let mut q = pos;
                            let other = if high {
                                q[axis] += 1;
                                (q[axis] < size[axis]).then(|| self.metal[self.index(q)])
                            } else {
                                q[axis].checked_sub(1).map(|p| {
                                    q[axis] = p;
                                    self.metal[self.index(q)]
                                })
                            };
                            if other == Some(island) {
                                continue;
                            }
                            if other.is_some_and(|o| o != NONE) {
                                return Err(
                                    "two raster electrodes share a face in the FasterCap deck; reduce --cell-mm".into(),
                                );
                            }
                            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                            let mut panel = [[0.0; 3]; 4];
                            let mut corners = [(false, false), (true, false), (true, true), (false, true)];
                            if !high {
                                corners.reverse();
                            }
                            for (point, (s, t)) in panel.iter_mut().zip(corners) {
                                point[axis] = if high { hi[axis] } else { lo[axis] };
                                point[u] = if s { hi[u] } else { lo[u] };
                                point[v] = if t { hi[v] } else { lo[v] };
                            }
                            write!(deck, "Q {name}").unwrap();
                            for value in panel.into_iter().flatten() {
                                write!(deck, " {:.12e}", value * MM).unwrap();
                            }
                            deck.push('\n');
                        }
                    }
                }
            }
        }
        Ok(deck)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Excitation {
    Static,
    Ac { frequency: f64, sigma: f64 },
}

impl Excitation {
    fn medium(self, m: Material) -> Cx {
        match self {
            Self::Static => Cx::new(EPS0 * m.er, 0.0),
            Self::Ac { frequency, sigma } => {
                let we = std::f64::consts::TAU * frequency * EPS0 * m.er;
                Cx::new(we * m.loss + if m.laminate { sigma } else { 0.0 }, we)
            }
        }
    }

    fn scale(self) -> f64 {
        match self {
            Self::Static => EPS0,
            Self::Ac { frequency, sigma } => (std::f64::consts::TAU * frequency * EPS0).max(sigma).max(1e-30),
        }
    }
}

fn series(a: Cx, b: Cx) -> Cx {
    if a.abs() == 0.0 || b.abs() == 0.0 {
        Cx::new(0.0, 0.0)
    } else {
        a * b / (a + b)
    }
}

#[derive(Clone, Copy)]
struct HalfFace {
    material: Material,
    metric: f64,
}

struct Face {
    a: usize,
    b: usize,
    first: HalfFace,
    second: Option<HalfFace>,
}

pub(super) type Matrix = Vec<Vec<Cx>>;

pub(super) struct ElectricSolver {
    electrodes: usize,
    faces: Vec<Face>,
    unknown: Vec<usize>,
    factor: Option<FactorPattern>,
}

impl ElectricSolver {
    /// The finite-volume capacitance is a Dirichlet-to-Neumann map, with floating islands as unknowns.
    pub fn solve(&mut self, excitation: Excitation) -> Result<Matrix, String> {
        let m = self.electrodes;
        if matches!(excitation, Excitation::Ac { frequency: 0.0, sigma: 0.0 }) {
            return Ok(vec![vec![Cx::new(0.0, 0.0); m]; m]);
        }
        let scale = excitation.scale();
        let n = self.unknown.len();
        let mut faces: Vec<_> = self
            .faces
            .iter()
            .filter_map(|f| {
                let half = |p: HalfFace| excitation.medium(p.material).scale(p.metric / scale);
                let mut y = half(f.first);
                if let Some(other) = f.second {
                    y = series(y, half(other));
                }
                (y.abs() > 0.0).then_some((f.a, f.b, y))
            })
            .collect();
        if faces.len() == self.faces.len() {
            return dirichlet(m, n - m - 1, &self.unknown, &faces, scale, &mut self.factor);
        }
        // At DC air can disconnect parts of the field. A component with zero or one fixed voltage
        // has no terminal current, and its undetermined voltages need no numerical anchoring.
        let mut comp = Components::new(n);
        for &(a, b, _) in &faces {
            comp.join(a, b);
        }
        let mut anchors = vec![0; n];
        for i in 0..=m {
            anchors[comp.root(i)] += 1;
        }
        faces.retain(|&(a, _, _)| anchors[comp.root(a)] >= 2);
        let mut next = 0;
        let unknown: Vec<_> = (0..n)
            .map(|i| {
                if i <= m || anchors[comp.root(i)] < 2 {
                    NONE
                } else {
                    next += 1;
                    next - 1
                }
            })
            .collect();
        dirichlet(m, next, &unknown, &faces, scale, &mut None)
    }

    pub fn sweep(&mut self, frequencies: &[f64], sigma: f64) -> Result<Vec<Matrix>, String> {
        if sigma == 0.0 {
            if frequencies.iter().all(|&f| f == 0.0) {
                let m = self.electrodes;
                return Ok(vec![vec![vec![Cx::new(0.0, 0.0); m]; m]; frequencies.len()]);
            }
            // With fixed permittivity and loss tangent every admittance scales with frequency.
            let reference = self.solve(Excitation::Ac { frequency: 1.0, sigma })?;
            return Ok(frequencies
                .iter()
                .map(|&f| reference.iter().map(|row| row.iter().map(|v| v.scale(f)).collect()).collect())
                .collect());
        }
        frequencies.iter().map(|&frequency| self.solve(Excitation::Ac { frequency, sigma })).collect()
    }
}

struct FactorPattern {
    pattern: ComplexPattern,
    symbolic: Option<SymbolicLu>,
}

enum GridFactor {
    Empty,
    Real { factor: RealCholesky, imaginary: bool },
    Complex(Box<ComplexLu>),
}

fn grid_factor(
    next: usize,
    unknown: &[usize],
    faces: &[(usize, usize, Cx)],
    factor: &mut Option<FactorPattern>,
) -> Result<GridFactor, String> {
    if next == 0 {
        return Ok(GridFactor::Empty);
    }
    let stamps = || {
        faces.iter().flat_map(|&(a, b, y)| {
            [(unknown[a], unknown[b]), (unknown[b], unknown[a])].into_iter().flat_map(move |(i, j)| {
                [(i != NONE).then_some((i, i, y)), (i != NONE && j != NONE).then_some((i, j, y.scale(-1.0)))]
                    .into_iter()
                    .flatten()
            })
        })
    };
    let failed = |e| format!("electric grid factorisation failed ({e}); check mesh and material values");
    let imaginary = faces.iter().all(|&(_, _, y)| y.re == 0.0);
    if imaginary || faces.iter().all(|&(_, _, y)| y.im == 0.0) {
        // A common j factor cancels from the nodal equations in lossless EQS.
        let lower = stamps().filter(|&(i, j, _)| i >= j).map(|(i, j, y)| (i, j, if imaginary { y.im } else { y.re }));
        let factor = RealCholesky::from_lower(next, lower).map_err(failed)?;
        return Ok(GridFactor::Real { factor, imaginary });
    }
    let mut values = Vec::new();
    let mut positions = factor.is_none().then(Vec::new);
    for (i, j, y) in stamps() {
        values.push((y.re, y.im));
        if let Some(p) = &mut positions {
            p.push((i, j));
        }
    }
    if let Some(positions) = positions {
        let pattern =
            ComplexPattern::new(next, &positions).map_err(|e| format!("invalid electric grid matrix pattern ({e})"))?;
        *factor = Some(FactorPattern { pattern, symbolic: None });
    }
    let factor = factor.as_mut().unwrap();
    let (lu, sym) = factor.pattern.lu(&values, factor.symbolic.take()).map_err(failed)?;
    factor.symbolic = Some(sym);
    Ok(GridFactor::Complex(Box::new(lu)))
}

fn dirichlet(
    m: usize,
    next: usize,
    unknown: &[usize],
    faces: &[(usize, usize, Cx)],
    scale: f64,
    factor: &mut Option<FactorPattern>,
) -> Result<Matrix, String> {
    let zero = Cx::new(0.0, 0.0);
    let lu = grid_factor(next, unknown, faces, factor)?;
    let mut response = vec![vec![zero; m]; m];
    for driven in 0..m {
        let mut rhs = vec![(0.0, 0.0); next];
        for &(a, b, y) in faces {
            let other = if a == driven {
                b
            } else if b == driven {
                a
            } else {
                continue;
            };
            let i = unknown[other];
            if i != NONE {
                rhs[i].0 += y.re;
                rhs[i].1 += y.im;
            }
        }
        let values = match &lu {
            GridFactor::Empty => Ok(Vec::new()),
            GridFactor::Real { factor, imaginary } => factor
                .solve(rhs.into_iter().map(|(re, im)| if *imaginary { im } else { re }))
                .map(|v| v.into_iter().map(|x| (x, 0.0)).collect()),
            GridFactor::Complex(lu) => lu.solve(&[rhs]).map(|mut x| x.pop().unwrap()),
        }
        .map_err(|e| format!("electric grid solve failed ({e})"))?;
        let voltage = |i| {
            if i == driven {
                Cx::new(1.0, 0.0)
            } else if unknown[i] != NONE {
                let (re, im) = values[unknown[i]];
                Cx::new(re, im)
            } else {
                zero
            }
        };
        for &(a, b, y) in faces {
            if a < m || b < m {
                let flux = ((voltage(a) - voltage(b)) * y).scale(scale);
                if a < m {
                    response[a][driven] = response[a][driven] + flux;
                }
                if b < m {
                    response[b][driven] = response[b][driven] - flux;
                }
            }
        }
    }
    // Average the two reciprocal readings to suppress roundoff.
    for i in 0..m {
        for j in 0..i {
            let y = (response[i][j] + response[j][i]).scale(0.5);
            response[i][j] = y;
            response[j][i] = y;
        }
    }
    Ok(response)
}
