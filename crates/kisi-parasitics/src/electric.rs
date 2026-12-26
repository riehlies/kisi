//! Finite-volume Laplace and electroquasistatic solves on one layered grid.

mod iterative;
use crate::mesh::{Components, Leaf, Mesh, MM, NONE};
use crate::options::Boundary;
use crate::region::Terminal;
use iterative::RealPcg;
use kisi_board::geom::P;
use kisi_board::num::{Cx, EPS0};
use kisi_sparse::{ComplexLu, ComplexPattern, RealCholesky, SymbolicLu};
use std::fmt::Write;

mod bem;

const MAX_DIRECT: usize = 32_000;
const MAX_OPEN: usize = 3_000_000;
/// The advice of the grid-size error (`run` lowers a preset's refinement level on it).
pub(super) const COARSER: &str = "choose a smaller --bounds, a coarser --accuracy or a smaller --air-mm";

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
    /// Electrical node for each island. Selected nodes are numbered first, then the nets in `quiet`.
    islands: Vec<usize>,
    /// Nets held at 0 V whose charge is read (`connect`); empty: unselected copper floats.
    pub quiet: Vec<u32>,
    /// Number of electrical nodes.
    nodes: usize,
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
                    "pad '{}' maps to separate copper islands; {}, or select individual pads",
                    t.name,
                    crate::mesh::FINER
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
        Ok(Self { names, nodes: islands.len(), islands, quiet: Vec::new() })
    }

    /// The other copper as the board connects it: pieces of a net with one electrode belong to that electrode
    /// (they are joined outside the window), every other net is held at 0 V. Copper without a net (`floats`)
    /// and further pieces of a net with several electrodes keep floating.
    pub fn connect(&mut self, mesh: &Mesh<'_>, floats: impl Fn(u32) -> bool) {
        let m = self.names.len();
        let mut net = vec![0; mesh.islands];
        for s in &mesh.sites {
            net[s.island] = s.net;
        }
        let mut own: std::collections::BTreeMap<u32, Vec<usize>> = Default::default();
        for (island, &node) in self.islands.iter().enumerate().filter(|(_, &node)| node < m) {
            let v = own.entry(net[island]).or_default();
            if !v.contains(&node) {
                v.push(node);
            }
        }
        self.quiet = net.iter().copied().filter(|n| !own.contains_key(n) && !floats(*n)).collect();
        self.quiet.sort_unstable();
        self.quiet.dedup();
        let mut next = m + self.quiet.len();
        for (island, node) in self.islands.iter_mut().enumerate().filter(|(_, node)| **node >= m) {
            *node = match (own.get(&net[island]).map(Vec::as_slice), self.quiet.binary_search(&net[island])) {
                (Some(&[one]), _) if !floats(net[island]) => one,
                (_, Ok(k)) => m + k,
                _ => {
                    next += 1;
                    next - 1
                }
            };
        }
        self.nodes = next;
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

/// Cell heights of a dielectric slab: `first` at both faces (where the copper is), growing by `GROWTH`
/// towards the middle, at most `largest`.
fn graded_slab(height: f64, first: f64, largest: f64) -> Vec<f64> {
    let mut half = Vec::new();
    let (mut sum, mut d) = (0.0, first.min(height));
    while sum + d < 0.5 * height - 1e-12 {
        half.push(d);
        sum += d;
        d = (d * GROWTH).min(largest);
    }
    // the middle cell takes the rest (between the two graded halves)
    let middle = height - 2.0 * sum;
    let mut cells = half.clone();
    if middle > 1e-12 * height {
        if middle > largest * 1.5 {
            let n = (middle / largest).ceil() as usize;
            cells.extend(std::iter::repeat_n(middle / n as f64, n));
        } else {
            cells.push(middle);
        }
    }
    cells.extend(half.iter().rev());
    cells
}

/// The number of graded air cells from `first` to `padding` that grow by `GROWTH` at most.
fn air_cells(padding: f64, first: f64) -> usize {
    let n = (1.0 + padding * (GROWTH - 1.0) / first).ln() / GROWTH.ln();
    (n.ceil() as usize).clamp(8, 48)
}

/// Growth of graded cells in z (dielectrics) and xy (air around the window).
const GROWTH: f64 = 1.5;
/// The thinnest z cell next to copper, as a fraction of the finest xy cell of the electric grid.
const Z_ASPECT: f64 = 0.25;
/// Copper edges are refined to a cell's size within this many of its sides from the electrodes' nets. Farther edges
/// see little of the field: on the example boards the whole capacitance changes by less than 0.01 %, couplings
/// by up to 0.1 %, with up to two thirds fewer voxels.
const REFINED_SIDES: f64 = 10.0;

/// One column of the electric grid: a quadtree leaf over the window and the air around it, in the grid's
/// finest cells from `Field::origin`.
#[derive(Clone, Copy)]
struct Column {
    i: u32,
    j: u32,
    span: u32,
    /// inside the raster's region (the stackup's dielectrics), else air
    stack: bool,
}

/// Two columns sharing a side: `a` below `b` along `axis`, the shared side over grid lines `lo..hi` across it.
#[derive(Clone, Copy)]
struct Adjacent {
    a: u32,
    b: u32,
    axis: u8,
    lo: u32,
    hi: u32,
}

/// Optional island ownership of each voxel is shared by the PDE and FasterCap reference export.
pub(super) struct Field {
    slabs: Vec<Slab>,
    columns: Vec<Column>,
    adjacent: Vec<Adjacent>,
    /// per adjacency between two small columns of a 2:1 side: the large column and the conductance (per
    /// unit height, in units of the medium) its face gives up
    compensation: Vec<Vec<(u32, f64)>>,
    /// sides of columns on the outer boundary of the grid: (column, axis, on its high side)
    exterior: Vec<(u32, u8, bool)>,
    centre: [f64; 3],
    origin: P,
    /// the finest cell (mm)
    h: f64,
    boundary: Boundary,
    /// per voxel (`z * columns + column`): the copper island, or NONE
    metal: Vec<usize>,
    /// halvings of the base cell at copper edges
    pub levels: u8,
}

impl Field {
    /// `focus`: the nets whose capacitance is wanted; copper edges far from them stay coarser (empty: none do).
    pub fn new(mesh: &Mesh<'_>, air_mm: f64, boundary: Boundary, levels: u8, focus: &[u32]) -> Result<Self, String> {
        let open = boundary == Boundary::Open;
        let base_span = mesh.base_span;
        let levels = levels.min(base_span.trailing_zeros() as u8);
        // the electric grid's unit: its finest cell, `unit` cells of the raster's finest grid
        let unit = base_span >> levels;
        let h = mesh.fine.cell * unit as f64;
        let base = (base_span / unit) as u32;
        let (rx, ry) = (mesh.fine.nx / unit, mesh.fine.ny / unit);
        let max_voxels = if open { MAX_OPEN } else { MAX_DIRECT };
        let budget = || format!("electric grid exceeds {max_voxels} voxels; {}", COARSER);
        // the air around the window: open – graded columns up to 8 base cells; grounded – base cells
        let root = if open { base * 8 } else { base };
        let air_units = (air_mm / h).ceil() as usize;
        let pad = air_units.div_ceil(root as usize) * root as usize;
        let [nx, ny] = [rx, ry].map(|n| (n + 2 * pad).div_ceil(root as usize) * root as usize);
        if nx.saturating_mul(ny) > 64_000_000 {
            return Err(budget());
        }
        let origin = [mesh.fine.x0 - pad as f64 * h, mesh.fine.y0 - pad as f64 * h];
        let inside = |l: Leaf| {
            let (i, j, s) = (l.i as usize, l.j as usize, l.span as usize);
            i + s > pad && i < pad + rx && j + s > pad && j < pad + ry
        };
        let groups: Vec<Vec<&crate::mesh::Coverage>> =
            (0..mesh.stack.n()).map(|l| mesh.coverage.iter().filter(|c| c.layer == l).collect()).collect();
        // fine-grid rectangle of an electric leaf, clamped to the raster (None outside it)
        let fine_rect = |i: isize, j: isize, s: isize| {
            let lo = |v: isize, n: usize| ((v - pad as isize).max(0) as usize * unit).min(n * unit);
            let (ia, ja) = (lo(i, rx), lo(j, ry));
            let (ib, jb) = (lo(i + s, rx), lo(j + s, ry));
            (ia < ib && ja < jb).then_some((ia, ja, ib, jb))
        };
        let plating = mesh.barrels.first().map_or(0.0, |b| b.thickness);
        let barrels: Vec<(P, f64)> =
            mesh.barrels.iter().zip(&mesh.barrel_centres).map(|(b, &at)| (at, 0.5 * b.width + plating)).collect();
        let split = |l: Leaf| {
            if !inside(l) {
                return false;
            }
            if l.span > base {
                return true;
            }
            if !focus.is_empty() {
                let reach = (f64::from(l.span) * REFINED_SIDES) as isize;
                let near = fine_rect(l.i as isize - reach, l.j as isize - reach, l.span as isize + 2 * reach);
                let near = near.is_some_and(|(ia, ja, ib, jb)| {
                    groups.iter().flatten().any(|c| focus.contains(&c.net) && c.rect(ia, ja, ib, jb) > 0.0)
                });
                if !near {
                    return false;
                }
            }
            // copper edges in the leaf or within half its side
            let half = (l.span / 2) as isize;
            if let Some((ia, ja, ib, jb)) =
                fine_rect(l.i as isize - half, l.j as isize - half, l.span as isize + 2 * half)
            {
                let area = ((ib - ia) * (jb - ja)) as f64;
                for layer in &groups {
                    let mut present = 0;
                    for c in layer {
                        let s = c.rect(ia, ja, ib, jb);
                        if s > 1e-9 * area {
                            present += 1;
                            if present > 1 || s < (1.0 - 1e-9) * area {
                                return true;
                            }
                        }
                    }
                }
            }
            let size = f64::from(l.span) * h;
            let [cx, cy] = [
                origin[0] + (f64::from(l.i) + 0.5 * f64::from(l.span)) * h,
                origin[1] + (f64::from(l.j) + 0.5 * f64::from(l.span)) * h,
            ];
            barrels.iter().any(|&(at, r)| {
                size > r && (cx - at[0]).abs() <= 0.5 * size + r && (cy - at[1]).abs() <= 0.5 * size + r
            })
        };
        let roots: Vec<Leaf> = (0..ny / root as usize)
            .flat_map(|j| (0..nx / root as usize).map(move |i| (i, j)))
            .map(|(i, j)| Leaf { i: i as u32 * root, j: j as u32 * root, span: root })
            .collect();
        let tree = crate::mesh::Tree::build(nx, ny, &roots, 1, split);
        let columns: Vec<Column> =
            tree.leaves.iter().map(|&l| Column { i: l.i, j: l.j, span: l.span, stack: inside(l) }).collect();
        let mut adjacent = Vec::new();
        let mut exterior = Vec::new();
        for (k, &l) in tree.leaves.iter().enumerate() {
            for dir in 0..4 {
                let (axis, high) = (dir / 2, dir % 2 == 1);
                let sides = crate::mesh::side(&tree.owner, nx, ny, l, dir);
                if sides.is_empty() {
                    exterior.push((k as u32, axis as u8, high));
                    continue;
                }
                if !high {
                    continue;
                }
                let start = if axis == 0 { l.j } else { l.i };
                let mut along = start;
                for (n, shared) in sides {
                    adjacent.push(Adjacent { a: k as u32, b: n, axis: axis as u8, lo: along, hi: along + shared });
                    along += shared;
                }
            }
        }
        // 2:1 sides: the face between the two small columns gives up the path through the large one
        // (as the magnetic raster's face nodes, mesh::lateral_edges): B–s1 and B–s2 in series, per unit height
        let index: std::collections::HashMap<(u32, u32), usize> =
            adjacent.iter().enumerate().map(|(k, a)| ((a.a, a.b), k)).collect();
        let mut compensation = vec![Vec::new(); adjacent.len()];
        for (k, &l) in tree.leaves.iter().enumerate() {
            for dir in 0..4 {
                let sides = crate::mesh::side(&tree.owner, nx, ny, l, dir);
                let [(n1, _), (n2, _)] = sides[..] else { continue };
                // n1 lies below n2 along the side
                if let Some(&face) = index.get(&(n1, n2)) {
                    // each small column shares half of B's side at 3/4 of B's side from its centre
                    let g = 0.5 / 0.75;
                    compensation[face].push((k as u32, 0.5 * g));
                }
            }
        }

        // z: graded air, the mask, copper slabs and the dielectrics graded towards the copper
        let first = if open { h * Z_ASPECT } else { h };
        let air_z = if open {
            graded_air(air_mm, first, air_cells(air_mm, first))
        } else {
            vec![air_mm / air_units.max(1) as f64; air_units.max(1)]
        };
        let mut slabs = Vec::new();
        let mut z = -air_mm - mesh.stack.mask_top.as_ref().map_or(0.0, |m| m.thickness);
        let ncol = columns.len();
        let mut add = |cells: Vec<f64>, material: Material, copper: Option<usize>| -> Result<(), String> {
            if !material.er.is_finite() || material.er < 1.0 || !material.loss.is_finite() || material.loss < 0.0 {
                return Err("invalid thickness or permittivity in stackup".into());
            }
            for dz in cells {
                if !dz.is_finite() || dz < 0.0 {
                    return Err("invalid thickness or permittivity in stackup".into());
                }
                if dz == 0.0 {
                    continue;
                }
                if ncol.saturating_mul(slabs.len() + 1) > max_voxels {
                    return Err(budget());
                }
                slabs.push(Slab { start: z, height: dz, material, copper });
                z += dz;
            }
            Ok(())
        };
        let stack = mesh.stack;
        let largest = if open { mesh.base_cell() } else { h };
        let cells = |height: f64| {
            if open {
                graded_slab(height, first, largest)
            } else {
                let n = (height / h).ceil().max(1.0) as usize;
                vec![height / n as f64; n]
            }
        };
        let laminate = |i: usize| {
            stack.dielectrics.get(i).map_or(AIR, |d| Material { er: d.epsilon_r, loss: d.loss_tangent, laminate: true })
        };
        let mask = |er| Material { er, ..AIR };
        add(air_z.iter().rev().copied().collect(), AIR, None)?;
        if let Some(m) = &stack.mask_top {
            add(cells(m.thickness), mask(m.epsilon_r), None)?;
        }
        for (i, layer) in stack.copper.iter().enumerate() {
            let mat = if i == 0 {
                stack.mask_top.as_ref().map_or(AIR, |m| mask(m.epsilon_r))
            } else if i + 1 == stack.n() {
                stack.mask_bottom.as_ref().map_or(AIR, |m| mask(m.epsilon_r))
            } else {
                laminate(i - 1)
            };
            if !layer.thickness.is_finite() || layer.thickness <= 0.0 {
                return Err("invalid thickness or permittivity in stackup".into());
            }
            add(vec![layer.thickness], mat, Some(i))?;
            if let Some(d) = stack.dielectrics.get(i) {
                add(cells(d.thickness), laminate(i), None)?;
            }
        }
        if let Some(m) = &stack.mask_bottom {
            add(cells(m.thickness), mask(m.epsilon_r), None)?;
        }
        add(air_z, AIR, None)?;

        // copper: the net with the most copper in a column, where it covers half of it, on its island
        let mut metal = vec![NONE; ncol * slabs.len()];
        let mut copper_slabs = vec![0; stack.n()];
        for (k, slab) in slabs.iter().enumerate() {
            if let Some(l) = slab.copper {
                copper_slabs[l] = k;
            }
        }
        for (c, &l) in tree.leaves.iter().enumerate() {
            let Some((ia, ja, ib, jb)) = fine_rect(l.i as isize, l.j as isize, l.span as isize).filter(|_| inside(l))
            else {
                continue;
            };
            let area = ((ib - ia) * (jb - ja)) as f64;
            for (layer, groups) in groups.iter().enumerate() {
                let best = groups
                    .iter()
                    .map(|g| (g.rect(ia, ja, ib, jb), g.net))
                    .max_by(|a, b| a.0.total_cmp(&b.0))
                    .filter(|&(s, _)| s >= 0.5 * area);
                let Some((_, net)) = best else { continue };
                let island = island_in(mesh, layer, net, (ia, ja, ib, jb));
                if let Some(island) = island {
                    metal[copper_slabs[layer] * ncol + c] = island;
                }
            }
        }
        // plated barrels: the columns within the barrel, at least the one holding its centre
        for (barrel, &(at, r)) in mesh.barrels.iter().zip(&barrels) {
            let (a, b) = (mesh.sites[barrel.a], mesh.sites[barrel.b]);
            let (za, zb) = (copper_slabs[a.layer], copper_slabs[b.layer]);
            let corner = |c: &Column| {
                [c.i, c.j]
                    .map(|k| f64::from(k) * h)
                    .map(|v| v)
                    .into_iter()
                    .zip(origin)
                    .map(|(v, o)| v + o)
                    .collect::<Vec<_>>()
            };
            let holds = |c: &Column| {
                let (p, s) = (corner(c), f64::from(c.span) * h);
                at[0] >= p[0] && at[0] < p[0] + s && at[1] >= p[1] && at[1] < p[1] + s
            };
            let within = |c: &Column| {
                let (p, s) = (corner(c), f64::from(c.span) * h);
                (p[0] + 0.5 * s - at[0]).hypot(p[1] + 0.5 * s - at[1]) <= r
            };
            for (k, _) in columns.iter().enumerate().filter(|(_, c)| holds(c) || within(c)) {
                for z in za.min(zb) + 1..za.max(zb) {
                    let v = &mut metal[z * ncol + k];
                    if *v != NONE && *v != a.island {
                        return Err(format!(
                            "a plated barrel and another island occupy the same electric voxel; {}",
                            crate::mesh::FINER
                        ));
                    }
                    *v = a.island;
                }
            }
        }
        let [x1, y1] = [origin[0] + nx as f64 * h, origin[1] + ny as f64 * h];
        let last = slabs.last().unwrap();
        let centre =
            [0.5 * (origin[0] + x1), 0.5 * (origin[1] + y1), 0.5 * (slabs[0].start + last.start + last.height)];
        Ok(Self { slabs, columns, adjacent, compensation, exterior, centre, origin, h, boundary, metal, levels })
    }

    /// Columns, z slabs and voxels.
    pub fn size(&self) -> [usize; 3] {
        let (c, z) = (self.columns.len(), self.slabs.len());
        [c, z, c * z]
    }

    /// The coordinate of grid line `k` along `axis` (mm).
    fn x(&self, k: u32, axis: usize) -> f64 {
        self.origin[axis] + f64::from(k) * self.h
    }

    fn material_of(&self, column: usize, material: usize) -> usize {
        if self.columns[column].stack {
            material
        } else {
            0
        }
    }

    /// Every face of the grid once: `f(a, b, axis, a_low, lo, hi)` – the voxel `a`, the voxel across the face
    /// (None on the outer boundary), whether the face is on `a`'s high side, and the face's rectangle (mm;
    /// `lo[axis] == hi[axis]`); `widths` are the extents of `a` and `b` along `axis`.
    fn faces(&self, mut f: impl FnMut(FaceRef)) {
        let nc = self.columns.len();
        let nz = self.slabs.len();
        for z in 0..nz {
            let slab = self.slabs[z];
            let (z0, z1) = (slab.start, slab.start + slab.height);
            for (k, c) in self.columns.iter().enumerate() {
                let v = z * nc + k;
                let lo = [self.x(c.i, 0), self.x(c.j, 1), z1];
                let hi = [self.x(c.i + c.span, 0), self.x(c.j + c.span, 1), z1];
                if z + 1 < nz {
                    let next = self.slabs[z + 1].height;
                    f(FaceRef {
                        a: v,
                        b: Some(v + nc),
                        axis: 2,
                        high: true,
                        lo,
                        hi,
                        widths: [slab.height, next],
                        adjacency: None,
                    });
                } else {
                    f(FaceRef {
                        a: v,
                        b: None,
                        axis: 2,
                        high: true,
                        lo,
                        hi,
                        widths: [slab.height, 0.0],
                        adjacency: None,
                    });
                }
                if z == 0 {
                    let (mut lo, mut hi) = (lo, hi);
                    lo[2] = z0;
                    hi[2] = z0;
                    f(FaceRef {
                        a: v,
                        b: None,
                        axis: 2,
                        high: false,
                        lo,
                        hi,
                        widths: [slab.height, 0.0],
                        adjacency: None,
                    });
                }
            }
            for (k, adj) in self.adjacent.iter().enumerate() {
                let (a, b) = (&self.columns[adj.a as usize], &self.columns[adj.b as usize]);
                let axis = adj.axis as usize;
                let plane = self.x([a.i, a.j][axis] + a.span, axis);
                let mut lo = [0.0; 3];
                let mut hi = [0.0; 3];
                lo[axis] = plane;
                hi[axis] = plane;
                lo[1 - axis] = self.x(adj.lo, 1 - axis);
                hi[1 - axis] = self.x(adj.hi, 1 - axis);
                lo[2] = z0;
                hi[2] = z1;
                let (va, vb) = (z * nc + adj.a as usize, z * nc + adj.b as usize);
                let widths = [a.span, b.span].map(|s| f64::from(s) * self.h);
                f(FaceRef { a: va, b: Some(vb), axis, high: true, lo, hi, widths, adjacency: Some(k) });
            }
            for &(k, axis, high) in &self.exterior {
                let c = &self.columns[k as usize];
                let axis = axis as usize;
                let plane = self.x([c.i, c.j][axis] + if high { c.span } else { 0 }, axis);
                let mut lo = [self.x(c.i, 0), self.x(c.j, 1), z0];
                let mut hi = [self.x(c.i + c.span, 0), self.x(c.j + c.span, 1), z1];
                lo[axis] = plane;
                hi[axis] = plane;
                let widths = [f64::from(c.span) * self.h, 0.0];
                f(FaceRef { a: z * nc + k as usize, b: None, axis, high, lo, hi, widths, adjacency: None });
            }
        }
    }

    fn voxel_material(&self, v: usize, ids: &[usize]) -> usize {
        let nc = self.columns.len();
        self.material_of(v % nc, ids[v / nc])
    }

    pub fn prepare(&self, electrodes: &Electrodes) -> ElectricSolver {
        let m = electrodes.names.len();
        let env = m;
        let mut last = electrodes.nodes + 1;
        let fixed = m + 1 + electrodes.quiet.len();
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
        let mut faces = Vec::with_capacity(3 * self.metal.len());
        self.faces(|face| {
            let axis = face.axis;
            let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
            let area = MM * (face.hi[u] - face.lo[u]) * (face.hi[w] - face.lo[w]);
            let a = face.a;
            let ma = self.voxel_material(a, &material_ids);
            let distance = 0.5 * face.widths[0];
            let first = HalfFace { material: ma, metric: area / distance };
            let Some(b) = face.b else {
                let mut exterior_length = 0.0;
                if self.boundary == Boundary::Open {
                    // Match the normal derivative of a decaying 1/r field on the outer face.
                    let mut radial: [f64; 3] =
                        std::array::from_fn(|k| 0.5 * (face.lo[k] + face.hi[k]) - self.centre[k]);
                    radial[axis] = radial[axis].abs().max(1e-12);
                    exterior_length = radial.iter().map(|r| r * r).sum::<f64>() / radial[axis];
                }
                let first = HalfFace { material: ma, metric: area / (distance + exterior_length) };
                faces.push(Face { a: nodes[a], b: env, first, second: None });
                return;
            };
            if nodes[a] == nodes[b] {
                return;
            }
            let mb = self.voxel_material(b, &material_ids);
            let db = 0.5 * face.widths[1];
            let second = HalfFace { material: mb, metric: area / db };
            let (first, second) = match (self.metal[a] != NONE, self.metal[b] != NONE) {
                (true, false) => (second, None),
                (false, true) => (first, None),
                _ if ma == mb => {
                    let mut metric = area / (distance + db);
                    let height = face.hi[2] - face.lo[2];
                    let nc = self.columns.len();
                    for &(big, g) in face.adjacency.map_or(&[][..], |k| &self.compensation[k][..]) {
                        let v = (a / nc) * nc + big as usize;
                        if self.metal[v] == NONE && self.voxel_material(v, &material_ids) == ma {
                            metric = (metric - MM * height * g).max(0.1 * metric);
                        }
                    }
                    (HalfFace { material: ma, metric }, None)
                }
                _ => (first, Some(second)),
            };
            faces.push(Face { a: nodes[a], b: nodes[b], first, second });
        });
        let unknown: Vec<_> = (0..last).map(|i| if i < fixed { NONE } else { i - fixed }).collect();
        let grid = ElectricGrid { electrodes: m, fixed, faces, unknown, materials };
        ElectricSolver { grid, factor: None }
    }

    /// Closed conductor panels in an infinite homogeneous medium (air), in FasterCap units (m).
    pub fn fastercap(&self, electrodes: &Electrodes) -> Result<String, String> {
        let mut deck = String::from("0 Kisi raster conductor panels (m); homogeneous air reference\n");
        let mut error = None;
        self.faces(|face| {
            let ia = self.metal[face.a];
            let ib = face.b.map_or(NONE, |b| self.metal[b]);
            if ia == ib {
                return;
            }
            if ia != NONE && ib != NONE {
                error =
                    Some(format!("two raster electrodes share a face in the FasterCap deck; {}", crate::mesh::FINER));
                return;
            }
            let (island, high) = if ia != NONE { (ia, face.high) } else { (ib, !face.high) };
            let name = electrodes.islands[island] + 1;
            panel(&mut deck, name, face.axis, face.lo, face.hi, high, MM);
        });
        match error {
            Some(e) => Err(e),
            None => Ok(deck),
        }
    }
}

/// One face of the electric grid (`Field::faces`).
struct FaceRef {
    a: usize,
    b: Option<usize>,
    axis: usize,
    high: bool,
    lo: [f64; 3],
    hi: [f64; 3],
    widths: [f64; 2],
    /// the lateral adjacency it belongs to
    adjacency: Option<usize>,
}

/// A FastCap quadrilateral on the plane `lo[axis]`, its normal along +axis when `high`.
pub(super) fn panel(file: &mut String, id: usize, axis: usize, lo: [f64; 3], hi: [f64; 3], high: bool, scale: f64) {
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut corners = [(false, false), (true, false), (true, true), (false, true)];
    if !high {
        corners.reverse();
    }
    write!(file, "Q {id}").unwrap();
    for (s, t) in corners {
        let mut p = lo;
        if s {
            p[u] = hi[u];
        }
        if t {
            p[v] = hi[v];
        }
        for value in p {
            write!(file, " {:.12e}", value * scale).unwrap();
        }
    }
    file.push('\n');
}

/// The island of `net` on `layer` within a rectangle of the raster's finest grid: at its centre if there,
/// else the first site of the net found in it.
fn island_in(mesh: &Mesh<'_>, layer: usize, net: u32, (ia, ja, ib, jb): (usize, usize, usize, usize)) -> Option<usize> {
    let find = |i: usize, j: usize| {
        mesh.sites_of(mesh.leaf_at(layer, i, j)).find(|&s| mesh.sites[s].net == net).map(|s| mesh.sites[s].island)
    };
    find((ia + ib) / 2, (ja + jb) / 2).or_else(|| {
        let mut j = ja;
        while j < jb {
            let mut i = ia;
            while i < ib {
                if let Some(island) = find(i, j) {
                    return Some(island);
                }
                i += mesh.leaves[mesh.leaf_at(layer, i, j)].span as usize
                    - (i - mesh.leaves[mesh.leaf_at(layer, i, j)].i as usize);
            }
            j += 1;
        }
        None
    })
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
    /// nodes of fixed voltage: the electrodes, the environment, the quiet nets
    fixed: usize,
    faces: Vec<Face>,
    unknown: Vec<usize>,
    materials: Vec<Material>,
}

impl ElectricGrid {
    /// The finite-volume capacitance is a Dirichlet-to-Neumann map, with floating islands as unknowns.
    /// The rows are the electrodes and then the quiet nets; the columns the driven electrodes.
    fn solve(&self, excitation: Excitation, factor: &mut Option<FactorPattern>) -> Result<Matrix, String> {
        let (m, fixed) = (self.electrodes, self.fixed);
        if matches!(excitation, Excitation::Ac { frequency: 0.0, sigma: 0.0 }) {
            return Ok(vec![vec![Cx::new(0.0, 0.0); m]; fixed - 1]);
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
        // islands without a voxel of their own (copper below the electric grid's resolution) have no face
        let mut touched = vec![false; n];
        for &(a, b, _) in &faces {
            touched[a] = true;
            touched[b] = true;
        }
        if (0..m).any(|i| !touched[i]) {
            return Err(format!("a selected electrode has no copper on the electric grid; {}", crate::mesh::FINER));
        }
        if faces.len() == self.faces.len() && touched.iter().all(|&t| t) {
            return dirichlet((m, fixed), n - fixed, &self.unknown, &faces, scale, factor);
        }
        // At DC air can disconnect parts of the field. A component with zero or one fixed voltage
        // has no terminal current, and its undetermined voltages need no numerical anchoring.
        let mut comp = Components::new(n);
        for &(a, b, _) in &faces {
            comp.join(a, b);
        }
        let mut anchors = vec![0; n];
        for i in 0..fixed {
            anchors[comp.root(i)] += 1;
        }
        faces.retain(|&(a, _, _)| anchors[comp.root(a)] >= 2);
        let mut next = 0;
        let unknown: Vec<_> = (0..n)
            .map(|i| {
                if i < fixed || anchors[comp.root(i)] < 2 {
                    NONE
                } else {
                    next += 1;
                    next - 1
                }
            })
            .collect();
        dirichlet((m, fixed), next, &unknown, &faces, scale, &mut None)
    }
}

impl ElectricSolver {
    pub fn solve(&mut self, excitation: Excitation) -> Result<Matrix, String> {
        Ok(self.solve_all(excitation)?.0)
    }

    /// The electrodes' matrix, and per quiet net the current (charge) each driven electrode induces in it.
    pub fn solve_all(&mut self, excitation: Excitation) -> Result<(Matrix, Matrix), String> {
        let mut rows = self.grid.solve(excitation, &mut self.factor)?;
        let quiet = rows.split_off(self.grid.electrodes);
        Ok((rows, quiet))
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
            let one = |&frequency: &f64| {
                let mut rows = self.grid.solve(Excitation::Ac { frequency, sigma }, &mut factor)?;
                rows.truncate(self.grid.electrodes);
                Ok(rows)
            };
            batch.iter().map(one).collect()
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
    (m, fixed): (usize, usize),
    next: usize,
    unknown: &[usize],
    faces: &[(usize, usize, Cx)],
    scale: f64,
    factor: &mut Option<FactorPattern>,
) -> Result<Matrix, String> {
    let zero = Cx::new(0.0, 0.0);
    let lu = grid_factor(next, unknown, faces, factor)?;
    // a fixed node's row: the electrodes, then (after the environment, node m) the quiet nets
    let row = |i: usize| (i != m && i < fixed).then_some(if i < m { i } else { i - 1 });
    let columns = crate::par::map((0..m).collect(), |driven| -> Result<Vec<Cx>, String> {
        let mut response = vec![zero; fixed - 1];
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
            if row(a).is_some() || row(b).is_some() {
                let flux = ((voltage(a) - voltage(b)) * y).scale(scale);
                if let Some(a) = row(a) {
                    response[a] = response[a] + flux;
                }
                if let Some(b) = row(b) {
                    response[b] = response[b] - flux;
                }
            }
        }
        Ok(response)
    });
    let columns = columns.into_iter().collect::<Result<Vec<_>, _>>()?;
    let mut response: Matrix = (0..fixed - 1).map(|i| columns.iter().map(|c| c[i]).collect()).collect();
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
