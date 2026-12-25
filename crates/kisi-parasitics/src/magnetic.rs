//! Project a copper current graph onto physical pad pairs. MQS solves for current redistribution.

use crate::mesh::{Components, Edge, Mesh, MM, NONE};
use crate::options::PortContact;
use crate::region::Terminal;
use kisi_board::num::{Cx, MU0};
use kisi_sparse::{ComplexLu, ComplexPattern, SymbolicLu};

mod compressed;
mod far;
mod krylov;
mod strands;
mod volume;

/// Branches of the DC (MS) solve: the conductance graph is sparse; up to `DENSE_MS_BRANCHES` the partial
/// inductances are summed pair by pair, above it through the compressed operator (`far`).
const MAX_MS_BRANCHES: usize = 200_000;
const DENSE_MS_BRANCHES: usize = 3_000;
const MAX_MQS_FILAMENTS: usize = 650;
/// The far-field ratio of the compressed operator when it is chosen automatically (`--mqs-far-angle`).
pub(super) const AUTO_FAR_ANGLE: f64 = 0.25;
/// With the volume kernel: pairs nearer than this many times their longest side are integrated over their
/// cross-sections, farther ones take the line kernel.
const VOLUME_RANGE: f64 = 2.0;
/// The far-field ratio the automatic choice widens to on large windows.
const WIDE_FAR_ANGLE: f64 = 0.7;
const MAX_COMPRESSED_FILAMENTS: usize = 400_000;

pub(super) struct Port<'a> {
    pub plus: &'a str,
    pub minus: &'a str,
    pub a: usize,
    pub b: usize,
    pub(super) injection: Vec<(usize, f64)>,
}

impl<'a> Port<'a> {
    pub fn from_terminals(
        mesh: &Mesh<'_>,
        a: &Terminal<'a>,
        b: &Terminal<'a>,
        contact: PortContact,
    ) -> Result<Self, String> {
        let single = |t: &Terminal<'_>| {
            let v = mesh.contacts(t)?;
            if v.len() != 1 {
                return Err(format!("RL terminal '{}' needs one physical pad instance", t.name));
            }
            Ok(v[0])
        };
        let (i, j) = (single(a)?, single(b)?);
        if i == j {
            return Err(format!("port {},{} has one raster contact; {}", a.name, b.name, crate::mesh::FINER));
        }
        if mesh.sites[i].island != mesh.sites[j].island {
            return Err(format!("port {},{} has no galvanic path inside --bounds", a.name, b.name));
        }
        let mut injection = vec![(i, 1.0), (j, -1.0)];
        // area contact: the current spread over an SMD pad's copper; a drilled pad keeps its centre contact,
        // where the barrel is (mesh::build collects no area for it)
        let area = |t: &Terminal<'_>| mesh.pad_areas.get(&t.pad_indices[0]).filter(|_| contact == PortContact::Area);
        if let (Some(positive), Some(negative)) = (area(a), area(b)) {
            if positive.iter().any(|&(node, _)| negative.iter().any(|&(other, _)| node == other)) {
                return Err(format!("RL port pad areas overlap on the raster; {}", crate::mesh::FINER));
            }
        }
        if area(a).is_some() || area(b).is_some() {
            injection.clear();
            for (p, node, sign) in [(a, i, 1.0), (b, j, -1.0)] {
                let Some(area) = area(p) else {
                    injection.push((node, sign));
                    continue;
                };
                if area.iter().any(|&(node, _)| mesh.sites[node].island != mesh.sites[i].island) {
                    return Err(format!(
                        "RL terminal '{}' spans separate copper islands; {}",
                        p.name,
                        crate::mesh::FINER
                    ));
                }
                let total: f64 = area.iter().map(|(_, weight)| weight).sum();
                injection.extend(area.iter().map(|&(node, weight)| (node, sign * weight / total)));
            }
        }
        Ok(Self { plus: a.name, minus: b.name, a: i, b: j, injection })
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
    dimensions: [f64; 3],
}

impl Filament {
    fn segment(a: usize, b: usize, p: [f64; 3], q: [f64; 3], transverse: [f64; 2], rho: f64) -> Self {
        let dl: [f64; 3] = std::array::from_fn(|i| (q[i] - p[i]) * MM);
        let [w, t] = transverse.map(|d| d * MM);
        let (axis, length) = dl.iter().copied().enumerate().find(|&(_, d)| d != 0.0).unwrap();
        let length = length.abs();
        let dimensions = match axis {
            0 => [length, w, t],
            1 => [w, length, t],
            _ => [w, t, length],
        };
        let k = (3.0f64 / 5.0).sqrt();
        let pos = [-k, 0.0, k].map(|s| std::array::from_fn(|i| p[i] * MM + (0.5 + 0.5 * s) * dl[i]));
        Self { a, b, r: rho * length / (w * t), dl, pos, radius2: ((w + t) * 0.20).powi(2), dimensions }
    }

    fn new(mesh: &Mesh<'_>, edge: Edge, depth: Slice, lateral: Slice) -> Self {
        let (mut a, mut b) = (edge.from, edge.to);
        if lateral.centre != 0.0 {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let scale = edge.width * lateral.centre / dx.hypot(dy);
            for point in [&mut a, &mut b] {
                point[0] -= scale * dy;
                point[1] += scale * dx;
            }
        }
        let dz = edge.thickness * depth.centre;
        a[2] += dz;
        b[2] += dz;
        let dl: [f64; 3] = std::array::from_fn(|i| (b[i] - a[i]) * MM);
        let length = dot(dl, dl).sqrt();
        let k = (3.0f64 / 5.0).sqrt();
        let pos = [-k, 0.0, k].map(|s| std::array::from_fn(|i| a[i] * MM + (0.5 + 0.5 * s) * dl[i]));
        let width = edge.width * lateral.fraction * MM;
        let thickness = edge.thickness * depth.fraction * MM;
        let radius = (width + thickness) * 0.20;
        let dimensions = if dl[0] != 0.0 {
            [length, width, thickness]
        } else if dl[1] != 0.0 {
            [width, length, thickness]
        } else {
            let side = edge.area.sqrt() * MM;
            [side, side, length]
        };
        Self {
            a: edge.a,
            b: edge.b,
            r: mesh.rho * length / (edge.area * depth.fraction * lateral.fraction * MM * MM),
            dl,
            pos,
            radius2: radius * radius,
            dimensions,
        }
    }

    fn partial_l(&self, b: &Self, volume: bool) -> f64 {
        let axial = dot(self.dl, b.dl);
        if axial == 0.0 {
            return 0.0;
        }
        let prefactor = MU0 / (4.0 * std::f64::consts::PI);
        if volume {
            let d = std::array::from_fn(|i| self.pos[1][i] - b.pos[1][i]);
            let scale = self.dimensions.into_iter().chain(b.dimensions).fold(0.0, f64::max);
            if dot(d, d) < (VOLUME_RANGE * scale).powi(2) {
                let axis = self.dl.iter().position(|&x| x != 0.0).unwrap();
                return prefactor * axial.signum() * volume::parallel(self.dimensions, b.dimensions, d, axis);
            }
        }
        let soften = if volume { 0.0 } else { self.radius2 + b.radius2 };
        let weights = [5.0 / 18.0, 4.0 / 9.0, 5.0 / 18.0];
        let mut sum = 0.0;
        for (i, a) in self.pos.iter().enumerate() {
            for (j, bpos) in b.pos.iter().enumerate() {
                let r2 = (a[0] - bpos[0]).powi(2) + (a[1] - bpos[1]).powi(2) + (a[2] - bpos[2]).powi(2);
                sum += weights[i] * weights[j] / (r2 + soften).sqrt();
            }
        }
        prefactor * axial * sum
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

#[derive(Clone, Copy)]
struct Slice {
    centre: f64,
    fraction: f64,
}

impl Slice {
    const WHOLE: Self = Self { centre: 0.0, fraction: 1.0 };
}

#[derive(Clone, Copy)]
pub(super) struct FilamentLayout {
    pub depth: usize,
    pub width: usize,
    pub surface: bool,
    pub volume: bool,
    pub far_angle: Option<f64>,
    /// no solver chosen: dense up to its filament limit, compressed (far angle 0.25) above it
    pub auto: bool,
    pub strands: Option<StrandGrid>,
    /// the filaments from the skin depth at the highest frequency (`Skin`), where no count was given
    pub skin: Option<Skin>,
}

/// Filaments graded from the skin depth δ at the highest frequency: through the copper towards both faces
/// (`depth` … `max_depth` filaments, the outer ones no thicker than δ where the cap allows), and across
/// a branch towards an exposed copper edge (`width` … `max_edge`, the edge one no wider than δ).
#[derive(Clone, Copy)]
pub(super) struct Skin {
    pub delta_mm: f64,
    pub depth: bool,
    pub edge: bool,
    pub max_depth: usize,
    pub max_edge: usize,
}

impl FilamentLayout {
    /// The slices through the thickness and across the width of a sheet branch.
    fn sheet(&self, e: &Edge) -> (Vec<Slice>, Vec<Slice>) {
        let mut depth = (self.depth, if self.surface { Grading::Both } else { Grading::None });
        // from the skin depth, a branch away from copper edges has one filament across: the raster's cells
        // carry the current's distribution across the sheet
        let mut width = (if self.skin.is_some_and(|s| s.edge) { 1 } else { self.width }, Grading::None);
        if let Some(skin) = self.skin {
            let d = skin.delta_mm;
            if skin.depth && e.thickness > d {
                // symmetric cosine grading: the outer slice is about t·π²/(4n²)
                let n = (0.5 * std::f64::consts::PI * (e.thickness / d).sqrt()).ceil() as usize;
                depth = (n.clamp(self.depth, skin.max_depth.max(self.depth)), Grading::Both);
            }
            let grading = match e.exposed {
                [true, true] => Grading::Both,
                [true, false] => Grading::Low,
                [false, true] => Grading::High,
                [false, false] => Grading::None,
            };
            if skin.edge && grading != Grading::None && e.width > d {
                // one-sided cosine: the edge slice is about w·π²/(8n²); both sides as through the thickness
                let k = if grading == Grading::Both { 0.5 } else { 1.0 / 8f64.sqrt() };
                let n = (k * std::f64::consts::PI * (e.width / d).sqrt()).ceil() as usize;
                width = (n.clamp(self.width, skin.max_edge.max(self.width)), grading);
            }
        }
        (graded(depth.0, depth.1).collect(), graded(width.0, width.1).collect())
    }

    /// The largest outer slice of the sheet branches in `edges` (mm): through the thickness, and across the
    /// width at an exposed copper edge (else of the branch).
    pub fn outer_slice(&self, edges: impl Iterator<Item = Edge>) -> f64 {
        edges.fold(0.0, |worst, e| {
            let (z, w) = self.sheet(&e);
            let outer = |s: &[Slice], [low, high]: [bool; 2]| {
                let (a, b) = (s[0].fraction, s[s.len() - 1].fraction);
                match (low, high) {
                    (true, true) => a.max(b),
                    (true, false) => a,
                    (false, true) => b,
                    _ => 0.0,
                }
            };
            worst.max(outer(&z, [true; 2]) * e.thickness).max(outer(&w, e.exposed) * e.width)
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Grading {
    None,
    /// finer towards the slice at −0.5 (the low lateral side), the high one, or both
    Low,
    High,
    Both,
}

fn graded(n: usize, grading: Grading) -> impl Iterator<Item = Slice> {
    let edge = move |i: usize| {
        let t = i as f64 / n as f64;
        let h = std::f64::consts::FRAC_PI_2;
        match grading {
            Grading::None => t,
            Grading::Both => 0.5 - 0.5 * (std::f64::consts::PI * t).cos(),
            Grading::Low => 1.0 - (h * t).cos(),
            Grading::High => (h * t).sin(),
        }
    };
    (0..n).map(move |i| {
        let (start, end) = (edge(i), edge(i + 1));
        Slice { centre: (start + end) / 2.0 - 0.5, fraction: end - start }
    })
}

#[derive(Clone, Copy)]
pub(super) struct StrandGrid {
    pub axis: usize,
    pub length: usize,
    pub graded_edges: bool,
    pub via_bands: usize,
}

fn slices(n: usize, surface: bool) -> impl Iterator<Item = Slice> {
    let edge = move |i: usize| {
        let t = i as f64 / n as f64;
        if surface {
            0.5 - 0.5 * (std::f64::consts::PI * t).cos()
        } else {
            t
        }
    };
    (0..n).map(move |i| {
        let (start, end) = (edge(i), edge(i + 1));
        Slice { centre: (start + end) / 2.0 - 0.5, fraction: end - start }
    })
}

/// The filaments of every branch: `layout.depth` × `layout.width` on the sheet branches of islands that carry
/// port current (`driven`), one on the others – they carry only induced currents, whose distribution
/// across the sheet the raster resolves – and on barrels.
fn filaments<'a>(
    mesh: &'a Mesh<'_>,
    layout: FilamentLayout,
    driven: &'a [bool],
) -> impl Iterator<Item = Filament> + 'a {
    mesh.edges.iter().flat_map(move |&e| {
        let planar = mesh.sites[e.a].layer == mesh.sites[e.b].layer && driven[mesh.sites[e.a].island];
        let (depth, width) = if planar { layout.sheet(&e) } else { (vec![Slice::WHOLE], vec![Slice::WHOLE]) };
        depth.into_iter().flat_map(move |z| width.clone().into_iter().map(move |xy| Filament::new(mesh, e, z, xy)))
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
    for &(node, i) in &p.injection {
        if index[node] != NONE {
            b[offset + index[node]].0 += sign * i;
        }
    }
    b
}

pub(super) struct RlMatrix {
    pub r: Vec<Vec<f64>>,
    pub l: Vec<Vec<f64>>,
}

pub(super) fn dc(mesh: &Mesh<'_>, ports: &[Port<'_>], volume: bool) -> Result<RlMatrix, String> {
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
        .map(|e| Filament::new(mesh, e, Slice::WHOLE, Slice::WHOLE))
        .collect();
    if f.len() > MAX_MS_BRANCHES {
        return Err(format!(
            "the DC (MS) solve of this window needs more than {MAX_MS_BRANCHES} copper branches; choose a smaller --bounds or a coarser --accuracy"
        ));
    }
    let (indices, n) = voltage_indices(mesh, Some(&active));
    let mut stamps = Vec::new();
    for b in &f {
        for (a, c) in [(indices[b.a], indices[b.b]), (indices[b.b], indices[b.a])] {
            if a != NONE {
                stamps.push((a, a, 1.0 / b.r));
                if c != NONE && a >= c {
                    stamps.push((a, c, -1.0 / b.r));
                }
            }
        }
    }
    let graph = kisi_sparse::RealCholesky::from_lower(n, stamps)
        .map_err(|e| format!("DC copper conductance factorisation failed ({e})"))?;
    let u: Vec<Vec<f64>> = ports
        .iter()
        .map(|p| {
            let rhs = source(n, &indices, p, 0, 1.0).into_iter().map(|v| v.0);
            let v = graph.solve(rhs).map_err(|e| format!("DC copper solve failed ({e})"))?;
            let voltage = |i: usize| if indices[i] == NONE { 0.0 } else { v[indices[i]] };
            Ok(f.iter().map(|b| (voltage(b.a) - voltage(b.b)) / b.r).collect())
        })
        .collect::<Result<_, String>>()?;

    // Project the partial inductances onto the ports' DC currents: pair by pair for small graphs, else
    // with the hierarchical far-field operator of the MQS solve.
    let p = ports.len();
    let mut l = vec![vec![0.0; p]; p];
    let mut r = l.clone();
    let flux: Vec<Vec<f64>> = if f.len() <= DENSE_MS_BRANCHES {
        let mut lu = vec![vec![0.0; f.len()]; p];
        for (i, a) in f.iter().enumerate() {
            for (j, b) in f[..=i].iter().enumerate() {
                let value = a.partial_l(b, volume);
                for k in 0..p {
                    lu[k][i] += value * u[k][j];
                    if i != j {
                        lu[k][j] += value * u[k][i];
                    }
                }
            }
        }
        lu
    } else {
        far::Coupling::product(&f, volume, AUTO_FAR_ANGLE, u.clone())?
    };
    for i in 0..p {
        for j in 0..=i {
            let rij = f.iter().enumerate().map(|(k, b)| u[i][k] * b.r * u[j][k]).sum();
            let lij = u[i].iter().zip(&flux[j]).map(|(a, b)| a * b).sum();
            r[i][j] = rij;
            r[j][i] = rij;
            l[i][j] = lij;
            l[j][i] = lij;
        }
    }
    Ok(RlMatrix { r, l })
}

pub(super) type Matrix = Vec<Vec<Cx>>;

struct Mqs {
    /// the layout of the filaments (as asked, or capped to fit the near-pair budget)
    layout: FilamentLayout,
    filaments: Vec<Filament>,
    operator: Operator,
    indices: Vec<usize>,
    rhs: Vec<Vec<(f64, f64)>>,
}

enum Operator {
    Dense(Dense),
    Compressed(Box<compressed::Compressed>),
}

struct Dense {
    inductance: Vec<(usize, usize, f64)>,
    pattern: ComplexPattern,
    incidence: Vec<(f64, f64)>,
}

#[derive(Default)]
struct MqsFactor {
    values: Vec<(f64, f64)>,
    symbolic: Option<SymbolicLu>,
}

#[derive(serde::Serialize)]
pub(super) struct MqsStats {
    pub solver: &'static str,
    pub filaments: usize,
    pub near_pairs: usize,
    pub far_blocks: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub far_angle: Option<f64>,
}

impl Dense {
    fn new(filaments: &[Filament], indices: &[usize], nv: usize, volume: bool) -> Result<Self, String> {
        let nf = filaments.len();
        let size = nf + nv;
        let mut inductance = Vec::with_capacity(nf * nf / 2 + nf);
        let mut positions = Vec::with_capacity(nf * nf + 4 * nf);
        let mut incidence = Vec::with_capacity(4 * nf);
        for (i, a) in filaments.iter().enumerate() {
            for (j, b) in filaments[..=i].iter().enumerate() {
                let value = a.partial_l(b, volume);
                if value != 0.0 || i == j {
                    inductance.push((i, j, value));
                }
            }
            for (node, sign) in [(a.a, -1.0), (a.b, 1.0)] {
                if indices[node] != NONE {
                    let j = nf + indices[node];
                    positions.extend([(i, j), (j, i)]);
                    incidence.extend([(sign, 0.0), (sign, 0.0)]);
                }
            }
        }
        for &(i, j, _) in &inductance {
            positions.push((i, j));
            if i != j {
                positions.push((j, i));
            }
        }
        let pattern = ComplexPattern::new(size, &positions).map_err(|e| format!("invalid MQS matrix pattern ({e})"))?;
        Ok(Self { inductance, pattern, incidence })
    }

    fn excite(
        &self,
        filaments: &[Filament],
        rhs: &[Vec<(f64, f64)>],
        frequency: f64,
        factor: &mut MqsFactor,
    ) -> Result<Vec<Vec<(f64, f64)>>, String> {
        if factor.values.is_empty() {
            factor.values.reserve_exact(self.incidence.len() + 2 * self.inductance.len() - filaments.len());
            factor.values.extend_from_slice(&self.incidence);
            for &(i, j, _) in &self.inductance {
                factor.values.push((if i == j { filaments[i].r } else { 0.0 }, 0.0));
                if i != j {
                    factor.values.push((0.0, 0.0));
                }
            }
        }
        let omega = std::f64::consts::TAU * frequency;
        let mut k = self.incidence.len();
        for &(i, j, lp) in &self.inductance {
            let x = omega * lp;
            factor.values[k].1 = x;
            k += 1;
            if i != j {
                factor.values[k].1 = x;
                k += 1;
            }
        }
        let (lu, sym) = self
            .pattern
            .lu(&factor.values, factor.symbolic.take())
            .map_err(|e| format!("MQS factorisation failed at {frequency} Hz ({e})"))?;
        factor.symbolic = Some(sym);
        lu.solve(rhs).map_err(|e| format!("MQS solve failed at {frequency} Hz ({e})"))
    }
}

/// Whether an MQS solution failed because the window has too many filaments.
pub fn beyond_budget(error: &str) -> bool {
    error.contains(far::BUDGET) || error.starts_with("MQS needs more than")
}

impl Mqs {
    /// The system; where the near pairs exceed their budget, filaments graded from the skin depth are
    /// capped further (at most 3 through the copper and 2 across an edge branch), then left to the preset.
    fn new(mesh: &Mesh<'_>, ports: &[Port<'_>], mut layout: FilamentLayout) -> Result<Self, String> {
        loop {
            match Self::with_layout(mesh, ports, layout) {
                Err(e) if e.contains(far::BUDGET) && layout.skin.is_some() => {
                    let skin = layout.skin.unwrap();
                    layout.skin = (skin.max_depth > 3 || skin.max_edge > 2).then_some(Skin {
                        max_depth: skin.max_depth.min(3),
                        max_edge: skin.max_edge.min(2),
                        ..skin
                    });
                }
                other => return other,
            }
        }
    }

    fn with_layout(mesh: &Mesh<'_>, ports: &[Port<'_>], layout: FilamentLayout) -> Result<Self, String> {
        let cap = if layout.far_angle.is_some() || layout.auto { MAX_COMPRESSED_FILAMENTS } else { MAX_MQS_FILAMENTS };
        let (f, indices, nv) = if let Some(grid) = layout.strands {
            strands::build(mesh, ports, layout, grid, cap)?
        } else {
            let mut driven = vec![false; mesh.islands];
            for p in ports {
                driven[mesh.sites[p.a].island] = true;
            }
            let f: Vec<_> = filaments(mesh, layout, &driven).take(cap + 1).collect();
            if f.len() > cap {
                return Err(format!("MQS needs more than {cap} filaments; use --mqs-solver compressed or reduce the window or filament count"));
            }
            let (indices, nv) = voltage_indices(mesh, None);
            (f, indices, nv)
        };
        let nf = f.len();
        let rhs = ports.iter().map(|p| source(nf + nv, &indices, p, nf, -1.0)).collect();
        let far_angle = layout.far_angle.or((layout.auto && nf > MAX_MQS_FILAMENTS).then_some(AUTO_FAR_ANGLE));
        let operator = if let Some(mut angle) = far_angle {
            // automatic: a wider far field when the near pairs exceed their budget at the default angle
            let built = loop {
                match compressed::Compressed::new(&f, &indices, nv, layout.volume, angle) {
                    Err(e) if layout.auto && angle < WIDE_FAR_ANGLE && e.contains(far::BUDGET) => {
                        angle = WIDE_FAR_ANGLE
                    }
                    other => break other?,
                }
            };
            Operator::Compressed(Box::new(built))
        } else {
            Operator::Dense(Dense::new(&f, &indices, nv, layout.volume)?)
        };
        Ok(Self { filaments: f, operator, indices, rhs, layout })
    }

    fn excite(&self, frequency: f64, factor: &mut MqsFactor) -> Result<Vec<Vec<(f64, f64)>>, String> {
        match &self.operator {
            Operator::Dense(s) => s.excite(&self.filaments, &self.rhs, frequency, factor),
            Operator::Compressed(s) => s.excite(&self.filaments, &self.indices, &self.rhs, frequency),
        }
    }

    fn flux(&self, currents: &[f64]) -> Vec<f64> {
        match &self.operator {
            Operator::Dense(s) => {
                let mut flux = vec![0.0; currents.len()];
                for &(a, b, value) in &s.inductance {
                    flux[a] += value * currents[b];
                    if a != b {
                        flux[b] += value * currents[a];
                    }
                }
                flux
            }
            Operator::Compressed(s) => s.flux(&self.filaments, currents),
        }
    }

    fn stats(&self) -> MqsStats {
        let (solver, (near_pairs, far_blocks)) = match &self.operator {
            Operator::Dense(s) => ("dense", (s.inductance.len(), 0)),
            Operator::Compressed(s) => ("compressed", s.counts()),
        };
        let far_angle = match &self.operator {
            Operator::Compressed(s) => Some(s.angle),
            Operator::Dense(_) => None,
        };
        MqsStats { solver, filaments: self.filaments.len(), near_pairs, far_blocks, far_angle }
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
                        // Use the transpose of the injection map for the power-conjugate port voltage.
                        p.injection
                            .iter()
                            .fold(Cx::new(0.0, 0.0), |value, &(node, weight)| value + at(node).scale(weight))
                    })
                    .collect()
            })
            .collect()
    }
}

pub(super) struct Sweep {
    pub layout: FilamentLayout,
    pub response: Vec<Matrix>,
    pub stats: MqsStats,
    pub currents: Option<CurrentTrace>,
}

#[derive(serde::Serialize)]
pub(super) struct CurrentTrace {
    port: usize,
    branches: Vec<CurrentBranch>,
    currents_a: Vec<Vec<(f64, f64)>>,
}

#[derive(serde::Serialize)]
struct CurrentBranch {
    a_mm: [f64; 3],
    b_mm: [f64; 3],
    size_mm: [f64; 3],
    r_ohm: f64,
}

impl From<&Filament> for CurrentBranch {
    fn from(f: &Filament) -> Self {
        Self {
            a_mm: std::array::from_fn(|i| (f.pos[1][i] - 0.5 * f.dl[i]) / MM),
            b_mm: std::array::from_fn(|i| (f.pos[1][i] + 0.5 * f.dl[i]) / MM),
            size_mm: f.dimensions.map(|d| d / MM),
            r_ohm: f.r,
        }
    }
}

pub(super) fn sweep(
    mesh: &Mesh<'_>,
    ports: &[Port<'_>],
    frequencies: &[f64],
    layout: FilamentLayout,
    workers: usize,
    current_port: Option<usize>,
) -> Result<Sweep, String> {
    let system = Mqs::new(mesh, ports, layout)?;
    let rows = crate::frequency_batches(frequencies, workers, |batch| {
        let mut factor = MqsFactor::default();
        batch
            .iter()
            .map(|&f| {
                let currents = system.excite(f, &mut factor)?;
                let trace = current_port.map(|port| currents[port][..system.filaments.len()].to_vec());
                Ok((system.port_response(ports, &currents), trace))
            })
            .collect()
    })?;
    let (response, traces): (_, Vec<_>) = rows.into_iter().unzip();
    let currents = current_port.map(|port| CurrentTrace {
        port: port + 1,
        branches: system.filaments.iter().map(CurrentBranch::from).collect(),
        currents_a: traces.into_iter().flatten().collect(),
    });
    Ok(Sweep { layout: system.layout, response, stats: system.stats(), currents })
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
            for &(node, weight) in &p.injection {
                residual[node] -= weight;
            }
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

pub(super) struct Reduced<'a> {
    pub layout: FilamentLayout,
    pub rl: RlMatrix,
    pub modes: usize,
    pub stats: MqsStats,
    pub limited: bool,
    pub verification: Vec<Check>,
    pub reference: Option<crate::reference::ReferenceReport<'a>>,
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
        let flux = system.flux(currents);
        for i in 0..=j {
            let lij = inner(&basis[i], &flux);
            l[i][j] = lij;
            l[j][i] = lij;
        }
    }
    RlMatrix { r, l }
}

pub(super) fn reduce<'a>(
    mesh: &Mesh<'_>,
    ports: &[Port<'_>],
    frequencies: &[f64],
    layout: FilamentLayout,
    field_reference: Option<&'a crate::MqsReference>,
) -> Result<Reduced<'a>, String> {
    let system = Mqs::new(mesh, ports, layout)?;
    let mut factor = MqsFactor::default();
    let nf = system.filaments.len();
    let weights: Vec<f64> = system.filaments.iter().map(|f| f.r.sqrt()).collect();
    let forest = CurrentForest::new(&system.filaments, system.indices.len());
    let at_dc = system.excite(0.0, &mut factor)?;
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
        let sample = system.excite(f, &mut factor)?;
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
            let sample = system.excite(middle, &mut factor)?;
            references.push((middle, false, system.port_response(ports, &sample)));
        }
        previous = f;
    }
    references.sort_by(|a, b| a.0.total_cmp(&b.0));
    let reference = field_reference
        .map(|field| {
            field.compare(|f| {
                if let Ok(i) = references.binary_search_by(|row| row.0.total_cmp(&f)) {
                    return Ok(references[i].2.clone());
                }
                let currents = system.excite(f, &mut factor)?;
                Ok(system.port_response(ports, &currents))
            })
        })
        .transpose()?;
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
    Ok(Reduced { layout: system.layout, rl, modes, stats: system.stats(), limited, verification, reference })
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
