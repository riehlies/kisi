//! Finite-volume Laplace and electroquasistatic solves on one layered grid.

mod iterative;
use crate::mesh::{Components, Mesh, Site, MM, NONE};
use crate::options::Boundary;
use crate::region::Terminal;
use iterative::RealPcg;
use kisi_board::num::{Cx, EPS0};
use kisi_pi::pi::{fill_fraction, Grid};
use kisi_sparse::{ComplexLu, ComplexPattern, RealCholesky, SymbolicLu};
use std::fmt::Write;

mod bem;

const MAX_DIRECT: usize = 32_000;
const MAX_OPEN: usize = 400_000;
/// The advice of the grid-size error (`run` lowers a preset's refinement level on it).
pub(super) const COARSER: &str = "increase --cell-mm or reduce --bounds/--air-mm";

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

/// Outward air cell widths, starting at the board. The growth factor is selected to
/// span the requested padding while keeping the first cell small near the copper.
fn graded_air(padding: f64, first: f64, count: usize) -> Vec<f64> {
    let first = first.min(padding / count as f64);
    let widths = |growth: f64| {
        (0..count).scan(first, move |w, _| {
            let current = *w;
            *w *= growth;
            Some(current)
        })
    };
    let (mut lo, mut hi) = (1.0, padding / first);
    for _ in 0..48 {
        let mid = 0.5 * (lo + hi);
        if widths(mid).sum::<f64>() < padding {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let mut result: Vec<_> = widths(lo).collect();
    let scale = padding / result.iter().sum::<f64>();
    result.iter_mut().for_each(|d| *d *= scale);
    result
}

struct Axis {
    edges: Vec<f64>,
    widths: Vec<f64>,
}

impl Axis {
    fn new(origin: f64, widths: Vec<f64>) -> Self {
        let mut edges = Vec::with_capacity(widths.len() + 1);
        edges.push(origin);
        for &d in &widths {
            edges.push(edges.last().unwrap() + d);
        }
        Self { edges, widths }
    }

    fn centre(&self, i: usize) -> f64 {
        self.edges[i] + 0.5 * self.widths[i]
    }
}

/// Split the two coarse columns (or rows) adjoining each resolved copper edge.
/// Keep a tensor grid so the same conservative face flux is used on either side.
fn xy_refinement(mesh: &Mesh<'_>, levels: u8) -> [Vec<usize>; 2] {
    let [nx, ny] = [mesh.grid.nx, mesh.grid.ny];
    let mut splits = [vec![1; nx], vec![1; ny]];
    if levels == 0 {
        return splits;
    }
    let mut occupied = vec![NONE; nx * ny * mesh.stack.n()];
    for (i, site) in mesh.sites.iter().enumerate() {
        occupied[site.layer * nx * ny + site.xy] = i;
    }
    let count = 1 << levels;
    for site in &mesh.sites {
        let i = site.layer * nx * ny + site.xy;
        let coords = [site.xy % nx, site.xy / nx];
        for (axis, (step, n)) in [(1, nx), (nx, ny)].into_iter().enumerate() {
            let coord = coords[axis];
            for neighbour in [coord.checked_sub(1), (coord + 1 < n).then_some(coord + 1)] {
                let other = neighbour.map_or(NONE, |j| occupied[i - coord * step + j * step]);
                if other == NONE || mesh.sites[other].island != site.island || site.fill < 1.0 {
                    splits[axis][coord] = count;
                    if let Some(j) = neighbour {
                        splits[axis][j] = count;
                    }
                }
            }
        }
    }
    splits
}

/// Re-sample cut copper cells from the original KiCad polygons while retaining their galvanic island.
fn cut_copper(mesh: &Mesh<'_>, site: &Site, count: usize) -> Vec<f32> {
    let h = mesh.grid.cell;
    let grid = Grid {
        x0: mesh.grid.x0 + (site.xy % mesh.grid.nx) as f64 * h,
        y0: mesh.grid.y0 + (site.xy / mesh.grid.nx) as f64 * h,
        cell: h / count as f64,
        nx: count,
        ny: count,
    };
    let polygons: Vec<_> = mesh.copper_shapes[&(site.layer, site.net)].iter().map(Vec::as_slice).collect();
    let mut fill = vec![0.0; count * count];
    fill_fraction(&grid, &polygons, 4, &mut fill);
    // Preserve a contact for very narrow features already resolved by the coarse topology.
    if fill.iter().all(|&f| f < 0.5) {
        let largest = fill.iter_mut().max_by(|a, b| a.total_cmp(b)).unwrap();
        *largest = 0.5;
    }
    fill
}

/// Optional island ownership of each voxel is shared by the PDE and FasterCap reference export.
pub(super) struct Field {
    slabs: Vec<Slab>,
    xy: [Axis; 2],
    border: usize,
    boundary: Boundary,
    metal: Vec<usize>,
    stack_nx: usize,
    stack_ny: usize,
}

impl Field {
    pub fn new(mesh: &Mesh<'_>, air_mm: f64, boundary: Boundary, levels: u8) -> Result<Self, String> {
        let h = mesh.grid.cell;
        let open = boundary == Boundary::Open;
        let max_voxels = if open { MAX_OPEN } else { MAX_DIRECT };
        let border = if open { 7 } else { (air_mm / h).ceil() as usize };
        let splits = xy_refinement(mesh, levels);
        let stack_size = [splits[0].iter().sum::<usize>(), splits[1].iter().sum::<usize>()];
        let [nx, ny] = stack_size.map(|n| n.saturating_add(border.saturating_mul(2)));
        let budget = || format!("electric grid exceeds {max_voxels} voxels; {}", COARSER);
        if nx.saturating_mul(ny) > max_voxels {
            return Err(budget());
        }
        let air_xy = if open { graded_air(air_mm, h, border) } else { vec![h; border] };
        let pad_xy = air_xy.iter().sum::<f64>();
        let xy = std::array::from_fn(|axis| {
            let origin = [mesh.grid.x0, mesh.grid.y0][axis];
            let core = splits[axis].iter().flat_map(|&n| std::iter::repeat_n(h / n as f64, n));
            let widths = air_xy.iter().rev().copied().chain(core).chain(air_xy.iter().copied());
            Axis::new(origin - pad_xy, widths.collect())
        });
        let air_z = if open {
            graded_air(air_mm, h / (4 << levels) as f64, 8)
        } else {
            let n = (air_mm / h).ceil() as usize;
            if nx.saturating_mul(ny).saturating_mul(n) > max_voxels {
                return Err(budget());
            }
            vec![air_mm / n as f64; n]
        };
        let mut slabs = Vec::new();
        let mut z = -air_mm - mesh.stack.mask_top.as_ref().map_or(0.0, |m| m.thickness);
        let mut add = |height: f64, material: Material, copper: Option<usize>, n: usize| -> Result<(), String> {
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
            if nx.saturating_mul(ny).saturating_mul(slabs.len().saturating_add(n)) > max_voxels {
                return Err(budget());
            }
            let dz = height / n as f64;
            for _ in 0..n {
                slabs.push(Slab { start: z, height: dz, material, copper });
                z += dz;
            }
            Ok(())
        };
        let stack = mesh.stack;
        let subdivisions = |height: f64| (height / if open { h / (4 << levels) as f64 } else { h }).ceil() as usize;
        let laminate = |i: usize| {
            stack.dielectrics.get(i).map_or(AIR, |d| Material { er: d.epsilon_r, loss: d.loss_tangent, laminate: true })
        };
        let mask = |er| Material { er, ..AIR };
        if open {
            for &dz in air_z.iter().rev() {
                add(dz, AIR, None, 1)?;
            }
        } else {
            add(air_mm, AIR, None, air_z.len())?;
        }
        if let Some(m) = &stack.mask_top {
            add(m.thickness, mask(m.epsilon_r), None, subdivisions(m.thickness))?;
        }
        for (i, layer) in stack.copper.iter().enumerate() {
            let mat = if i == 0 {
                stack.mask_top.as_ref().map_or(AIR, |m| mask(m.epsilon_r))
            } else if i + 1 == stack.n() {
                stack.mask_bottom.as_ref().map_or(AIR, |m| mask(m.epsilon_r))
            } else {
                laminate(i - 1)
            };
            add(layer.thickness, mat, Some(i), 1)?;
            if let Some(d) = stack.dielectrics.get(i) {
                add(d.thickness, laminate(i), None, subdivisions(d.thickness))?;
            }
        }
        if let Some(m) = &stack.mask_bottom {
            add(m.thickness, mask(m.epsilon_r), None, subdivisions(m.thickness))?;
        }
        if open {
            for dz in air_z {
                add(dz, AIR, None, 1)?;
            }
        } else {
            add(air_mm, AIR, None, air_z.len())?;
        }

        let mut metal = vec![NONE; nx * ny * slabs.len()];
        let starts = splits.each_ref().map(|counts| {
            let mut offsets = vec![border];
            for &n in counts {
                offsets.push(offsets.last().unwrap() + n);
            }
            offsets
        });
        let coords = |xy| {
            let [x, y] = [xy % mesh.grid.nx, xy / mesh.grid.nx];
            [starts[0][x]..starts[0][x + 1], starts[1][y]..starts[1][y + 1]]
        };
        let mut copper_slabs = vec![0; stack.n()];
        for (k, slab) in slabs.iter().enumerate() {
            if let Some(l) = slab.copper {
                copper_slabs[l] = k;
            }
        }
        let barrel_cells: std::collections::BTreeSet<_> =
            mesh.barrels.iter().flat_map(|e| [e.a, e.b].map(|i| (mesh.sites[i].layer, mesh.sites[i].xy))).collect();
        for s in &mesh.sites {
            let [xs, ys] = coords(s.xy);
            let cut = levels > 0 && s.fill < 1.0 && !barrel_cells.contains(&(s.layer, s.xy));
            let fill = cut.then(|| cut_copper(mesh, s, xs.len()));
            for (j, y) in ys.enumerate() {
                for (i, x) in xs.clone().enumerate() {
                    if fill.as_ref().is_none_or(|f| f[j * xs.len() + i] >= 0.5) {
                        metal[(copper_slabs[s.layer] * ny + y) * nx + x] = s.island;
                    }
                }
            }
        }
        // Keep the existing barrel footprint and connections under XY subdivision.
        for barrel in &mesh.barrels {
            let (a, b) = (mesh.sites[barrel.a], mesh.sites[barrel.b]);
            let [xs, ys] = coords(a.xy);
            for k in
                copper_slabs[a.layer].min(copper_slabs[b.layer]) + 1..copper_slabs[a.layer].max(copper_slabs[b.layer])
            {
                for y in ys.clone() {
                    for x in xs.clone() {
                        let v = &mut metal[(k * ny + y) * nx + x];
                        if *v != NONE && *v != a.island {
                            return Err(
                                "a plated barrel and another island occupy the same electric voxel; reduce --cell-mm"
                                    .into(),
                            );
                        }
                        *v = a.island;
                    }
                }
            }
        }
        Ok(Self { slabs, xy, border, boundary, metal, stack_nx: stack_size[0], stack_ny: stack_size[1] })
    }

    pub fn size(&self) -> [usize; 3] {
        [self.xy[0].widths.len(), self.xy[1].widths.len(), self.slabs.len()]
    }

    fn media(&self, x: usize, y: usize, material: usize) -> usize {
        if (self.border..self.border + self.stack_nx).contains(&x)
            && (self.border..self.border + self.stack_ny).contains(&y)
        {
            material
        } else {
            0
        }
    }

    fn index(&self, [x, y, z]: [usize; 3]) -> usize {
        let [nx, ny, _] = self.size();
        (z * ny + y) * nx + x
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
        let last_slab = self.slabs.last().unwrap();
        let midpoint = [
            (self.xy[0].edges[0] + self.xy[0].edges[nx]) / 2.0,
            (self.xy[1].edges[0] + self.xy[1].edges[ny]) / 2.0,
            (self.slabs[0].start + last_slab.start + last_slab.height) / 2.0,
        ];
        let mut materials = vec![AIR];
        let material_ids: Vec<_> = self
            .slabs
            .iter()
            .map(|slab| {
                if let Some(i) = materials.iter().position(|&m| m == slab.material) {
                    i
                } else {
                    materials.push(slab.material);
                    materials.len() - 1
                }
            })
            .collect();
        let capacity = 3 * self.metal.len() + nx * ny + nx * nz + ny * nz;
        let mut faces = Vec::with_capacity(capacity);
        for z in 0..nz {
            let slab = self.slabs[z];
            for y in 0..ny {
                for x in 0..nx {
                    let a = self.index([x, y, z]);
                    let ma = self.media(x, y, material_ids[z]);
                    let widths = [self.xy[0].widths[x], self.xy[1].widths[y], slab.height];
                    for (axis, (coord, limit)) in [(x, nx), (y, ny), (z, nz)].into_iter().enumerate() {
                        let area = MM * widths[(axis + 1) % 3] * widths[(axis + 2) % 3];
                        let distance = 0.5 * widths[axis];
                        let first = HalfFace { material: ma, metric: area / distance };
                        for (exterior, sign) in [(coord == 0, -1.0), (coord + 1 == limit, 1.0)] {
                            if exterior {
                                let mut exterior_length = 0.0;
                                if self.boundary == Boundary::Open {
                                    // Match the normal derivative of a decaying 1/r field on the outer face.
                                    let mut radial =
                                        [self.xy[0].centre(x), self.xy[1].centre(y), slab.start + 0.5 * slab.height];
                                    for (r, c) in radial.iter_mut().zip(midpoint) {
                                        *r -= c;
                                    }
                                    radial[axis] += sign * distance;
                                    exterior_length = radial.iter().map(|r| r * r).sum::<f64>() / radial[axis].abs();
                                }
                                let first = HalfFace { material: ma, metric: area / (distance + exterior_length) };
                                faces.push(Face { a: nodes[a], b: env, first, second: None });
                            }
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
                        let mb = self.media(q[0], q[1], material_ids[q[2]]);
                        let db = 0.5 * if axis == 2 { self.slabs[z + 1].height } else { self.xy[axis].widths[q[axis]] };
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
        ElectricSolver { grid: ElectricGrid { electrodes: m, faces, unknown, materials }, factor: None }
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
                    let lo = [self.xy[0].edges[x], self.xy[1].edges[y], self.slabs[z].start];
                    let hi = [self.xy[0].edges[x + 1], self.xy[1].edges[y + 1], lo[2] + self.slabs[z].height];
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
    material: usize,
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
    grid: ElectricGrid,
    factor: Option<FactorPattern>,
}

struct ElectricGrid {
    electrodes: usize,
    faces: Vec<Face>,
    unknown: Vec<usize>,
    materials: Vec<Material>,
}

impl ElectricGrid {
    /// The finite-volume capacitance is a Dirichlet-to-Neumann map, with floating islands as unknowns.
    fn solve(&self, excitation: Excitation, factor: &mut Option<FactorPattern>) -> Result<Matrix, String> {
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
                let half = |p: HalfFace| excitation.medium(self.materials[p.material]).scale(p.metric / scale);
                let mut y = half(f.first);
                if let Some(other) = f.second {
                    y = series(y, half(other));
                }
                (y.abs() > 0.0).then_some((f.a, f.b, y))
            })
            .collect();
        if faces.len() == self.faces.len() {
            return dirichlet(m, n - m - 1, &self.unknown, &faces, scale, factor);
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
}

impl ElectricSolver {
    pub fn solve(&mut self, excitation: Excitation) -> Result<Matrix, String> {
        self.grid.solve(excitation, &mut self.factor)
    }

    pub fn sweep(&mut self, frequencies: &[f64], sigma: f64, workers: usize) -> Result<Vec<Matrix>, String> {
        if sigma == 0.0 {
            if frequencies.iter().all(|&f| f == 0.0) {
                let m = self.grid.electrodes;
                return Ok(vec![vec![vec![Cx::new(0.0, 0.0); m]; m]; frequencies.len()]);
            }
            // With fixed permittivity and loss tangent every admittance scales with frequency.
            let reference = self.solve(Excitation::Ac { frequency: 1.0, sigma })?;
            return Ok(frequencies
                .iter()
                .map(|&f| reference.iter().map(|row| row.iter().map(|v| v.scale(f)).collect()).collect())
                .collect());
        }
        crate::frequency_batches(frequencies, workers, |batch| {
            let mut factor = None;
            batch.iter().map(|&frequency| self.grid.solve(Excitation::Ac { frequency, sigma }, &mut factor)).collect()
        })
    }
}

struct FactorPattern {
    pattern: ComplexPattern,
    symbolic: Option<SymbolicLu>,
}

enum GridFactor {
    Empty,
    Real { factor: RealCholesky, imaginary: bool },
    Iterative { factor: Box<RealPcg>, imaginary: bool },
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
        if next > MAX_DIRECT {
            return Ok(GridFactor::Iterative { factor: Box::new(RealPcg::new(next, lower)?), imaginary });
        }
        let factor = RealCholesky::from_lower(next, lower).map_err(failed)?;
        return Ok(GridFactor::Real { factor, imaginary });
    }
    if next > MAX_DIRECT {
        return Err(format!(
            "the lossy (complex) electric solve exceeds {MAX_DIRECT} unknowns; use --boundary grounded with a small --air-mm, a larger --cell-mm or a smaller --bounds"
        ));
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
                .map(|v| v.into_iter().map(|x| (x, 0.0)).collect())
                .map_err(|e| e.to_string()),
            GridFactor::Iterative { factor, imaginary } => factor
                .solve(rhs.into_iter().map(|(re, im)| if *imaginary { im } else { re }))
                .map(|v| v.into_iter().map(|x| (x, 0.0)).collect()),
            GridFactor::Complex(lu) => lu.solve(&[rhs]).map(|mut x| x.pop().unwrap()).map_err(|e| e.to_string()),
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
