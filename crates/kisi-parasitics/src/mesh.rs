//! Shared copper raster and connectivity for the electric and magnetic models.
//!
//! The window's copper is put on an adaptive raster: square base cells (the preset's cell) split as a
//! quadtree per copper layer, down to `levels` halvings, where the copper needs it – where two nets share a
//! cell, along the edges of the nets that carry port current, and around their plated barrels –, with
//! neighbouring leaves differing by one level at most. Planes and large fills keep their base cells away
//! from those places. Every leaf holds one site per net with copper in it (its copper fraction and copper
//! centroid), so nets closer than the finest cell stay apart instead of forcing a finer raster everywhere.
//! The copper fractions come from the polygons on the finest grid (summed-area tables per layer and net), so
//! a leaf's fraction is exact to the finest cell whatever its size. `levels` 0 is the uniform raster.

use crate::region::{PadGeometry, Region, Terminal};
use kisi_board::board::Stackup;
use kisi_board::geom::{clip_ring, P};
use kisi_pi::pi::{capsule, fill_fraction, Grid, PiParams};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::TAU;

pub(super) const MM: f64 = 1e-3;
pub(super) const NONE: usize = usize::MAX;
/// Cells of the finest grid per copper layer.
const MAX_FINE_CELLS: usize = 4_000_000;
/// Copper sites (leaves times nets) of the whole raster.
const MAX_SITES: usize = 400_000;
/// In the errors of both limits (`run` coarsens a raster it chose itself).
pub(super) const TOO_FINE: &str = "exceeds the limit of";
/// The advice in every error that a finer raster can resolve (`run` refines an automatic raster on it).
pub(super) const FINER: &str = "a finer raster may resolve it (--accuracy fine, or --raster-levels)";
/// The deepest automatic refinement (halvings of the base cell).
pub(super) const MAX_AUTO_LEVELS: u32 = 6;
/// The smallest finest cell the automatic refinement goes to (mm).
pub(super) const MIN_AUTO_CELL_MM: f64 = 0.005;
pub(super) type CopperShapes = BTreeMap<(usize, u32), Vec<Vec<P>>>;
const EMPTY: f64 = 1e-9;

/// A quadtree leaf: its lower left cell on the finest grid and its side in finest cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Leaf {
    pub i: u32,
    pub j: u32,
    pub span: u32,
}

impl Leaf {
    fn children(self) -> [Leaf; 4] {
        let s = self.span / 2;
        [(0, 0), (s, 0), (0, s), (s, s)].map(|(di, dj)| Leaf { i: self.i + di, j: self.j + dj, span: s })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Site {
    pub layer: usize,
    /// index into `Mesh::leaves`
    pub leaf: usize,
    pub net: u32,
    /// copper fraction of the leaf (0 … 1]
    pub fill: f64,
    /// centroid of the leaf's copper of this net (mm)
    pub centroid: P,
    pub island: usize,
    /// a face node of the magnetic graph (between a leaf and two of half its size), at `centroid`
    pub virtual_node: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Edge {
    pub a: usize,
    pub b: usize,
    pub width: f64,
    pub thickness: f64,
    /// Copper cross section in mm². For a barrel this is the annular area.
    pub area: f64,
    /// The branch's current channel (mm): axis-parallel, at the copper's lateral centroid; for a barrel the
    /// vertical between its layers' midplanes.
    pub from: [f64; 3],
    pub to: [f64; 3],
    /// a sheet branch's sides without copper of its net beyond them: on the right and left of `from` → `to`
    /// (the sides the filaments across the width slice towards: −½ and +½)
    pub exposed: [bool; 2],
}

/// The copper of one net on one layer on the finest grid: a summed-area table over its bounding box.
pub(super) struct Coverage {
    pub layer: usize,
    pub net: u32,
    i0: usize,
    j0: usize,
    ni: usize,
    nj: usize,
    sat: Vec<f64>,
}

impl Coverage {
    fn new(fine: &Grid, layer: usize, net: u32, polygons: &[Vec<P>]) -> Option<Self> {
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in polygons.iter().flatten() {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let origin = [fine.x0, fine.y0];
        let limit = [fine.nx, fine.ny];
        let range: [(usize, usize); 2] = std::array::from_fn(|k| {
            let a = ((lo[k] - origin[k]) / fine.cell).floor().max(0.0) as usize;
            let b = (((hi[k] - origin[k]) / fine.cell).ceil().max(0.0) as usize).min(limit[k]);
            (a.min(limit[k]), b)
        });
        let [(i0, i1), (j0, j1)] = range;
        if i0 >= i1 || j0 >= j1 {
            return None;
        }
        let (ni, nj) = (i1 - i0, j1 - j0);
        let sub = Grid {
            x0: fine.x0 + i0 as f64 * fine.cell,
            y0: fine.y0 + j0 as f64 * fine.cell,
            cell: fine.cell,
            nx: ni,
            ny: nj,
        };
        let refs: Vec<_> = polygons.iter().map(Vec::as_slice).collect();
        let mut w = vec![0.0f32; ni * nj];
        fill_fraction(&sub, &refs, 4, &mut w);
        if w.iter().all(|&f| f == 0.0) {
            return None;
        }
        let mut sat = vec![0.0; (ni + 1) * (nj + 1)];
        for j in 0..nj {
            let mut row = 0.0;
            for i in 0..ni {
                row += f64::from(w[j * ni + i]);
                sat[(j + 1) * (ni + 1) + i + 1] = sat[j * (ni + 1) + i + 1] + row;
            }
        }
        Some(Self { layer, net, i0, j0, ni, nj, sat })
    }

    /// The copper in the rectangle of finest cells [ia, ib) × [ja, jb), in finest-cell areas.
    pub fn rect(&self, ia: usize, ja: usize, ib: usize, jb: usize) -> f64 {
        let clamp = |v: usize, o: usize, n: usize| v.saturating_sub(o).min(n);
        let (a, b) = (clamp(ia, self.i0, self.ni), clamp(ib, self.i0, self.ni));
        let (c, d) = (clamp(ja, self.j0, self.nj), clamp(jb, self.j0, self.nj));
        if a >= b || c >= d {
            return 0.0;
        }
        let w = self.ni + 1;
        self.sat[d * w + b] - self.sat[c * w + b] - self.sat[d * w + a] + self.sat[c * w + a]
    }

    pub fn sum(&self, l: Leaf) -> f64 {
        let (i, j, s) = (l.i as usize, l.j as usize, l.span as usize);
        self.rect(i, j, i + s, j + s)
    }
}

/// A place where the raster is refined to `size` (mm): a plated barrel of a net that carries port current.
struct Disc {
    layers: (usize, usize),
    at: P,
    radius: f64,
    size: f64,
}

/// How the raster is built: the base cell, its halvings, and the nets whose edges are refined.
pub(super) struct RasterSpec<'n> {
    pub cell: f64,
    /// halvings of the base cell on the finest grid
    pub levels: u32,
    /// halvings where the magnetic model refines (separation of nets, the edges of `interest`, barrels)
    pub magnetic_levels: u32,
    /// nets whose copper edges and barrels are refined (the nets of the ports)
    pub interest: &'n HashSet<u32>,
}

pub(super) struct Mesh<'a> {
    /// the finest grid over the raster's region (the window rounded up to whole base cells)
    pub fine: Grid,
    /// finest cells per base cell
    pub base_span: usize,
    pub stack: &'a Stackup,
    /// Distance from the top surface to the copper layer midplane (mm).
    pub z: Vec<f64>,
    pub leaves: Vec<Leaf>,
    /// the sites of leaf k are `leaf_sites[k]..leaf_sites[k + 1]`
    leaf_sites: Vec<usize>,
    /// per copper layer and finest cell: the leaf that holds it
    owner: Vec<Vec<u32>>,
    pub coverage: Vec<Coverage>,
    pub sites: Vec<Site>,
    pub edges: Vec<Edge>,
    pub barrels: Vec<Edge>,
    pub barrel_centres: Vec<P>,
    pub islands: usize,
    pub rho: f64,
    pad_contacts: HashMap<usize, Vec<usize>>,
    pub pad_areas: HashMap<usize, Vec<(usize, f64)>>,
}

impl Mesh<'_> {
    pub fn leaf_centre(&self, l: Leaf) -> P {
        let h = self.fine.cell;
        let half = 0.5 * f64::from(l.span);
        [self.fine.x0 + (f64::from(l.i) + half) * h, self.fine.y0 + (f64::from(l.j) + half) * h]
    }

    pub fn centre(&self, site: usize) -> P {
        let s = &self.sites[site];
        if s.virtual_node {
            s.centroid
        } else {
            self.leaf_centre(self.leaves[s.leaf])
        }
    }

    pub fn point(&self, node: usize) -> [f64; 3] {
        let [x, y] = self.centre(node);
        [x, y, self.z[self.sites[node].layer]]
    }

    /// The base cell (mm).
    pub fn base_cell(&self) -> f64 {
        self.fine.cell * self.base_span as f64
    }

    /// Whether every leaf is a base cell (the uniform raster of `--raster-levels 0`).
    pub fn uniform(&self) -> bool {
        self.base_span == 1
    }

    pub fn sites_of(&self, leaf: usize) -> std::ops::Range<usize> {
        self.leaf_sites[leaf]..self.leaf_sites[leaf + 1]
    }

    /// The leaf of `layer` that holds the finest cell (i, j).
    pub fn leaf_at(&self, layer: usize, i: usize, j: usize) -> usize {
        self.owner[layer][j * self.fine.nx + i] as usize
    }

    /// The site of `net` on `layer` at a point of the raster.
    pub fn site_at(&self, layer: usize, p: P, net: u32) -> Option<usize> {
        let (i, j) = fine_cell(&self.fine, p)?;
        self.sites_of(self.leaf_at(layer, i, j)).find(|&s| self.sites[s].net == net)
    }

    /// Whether a site lies at its copper's edge: partly filled, or next to a leaf without its net.
    pub fn exposed(&self, site: usize) -> bool {
        let s = self.sites[site];
        if s.fill < 1.0 - EMPTY || s.virtual_node {
            return true;
        }
        let l = self.leaves[s.leaf];
        (0..4).any(|d| {
            let n = side(&self.owner[s.layer], self.fine.nx, self.fine.ny, l, d);
            n.is_empty() || n.iter().any(|&(k, _)| !self.sites_of(k as usize).any(|t| self.sites[t].net == s.net))
        })
    }

    /// The centre contact of each physical pad instance, with no merging across islands.
    pub fn contacts(&self, terminal: &Terminal<'_>) -> Result<Vec<usize>, String> {
        terminal
            .pad_indices
            .iter()
            .map(|&i| {
                self.pad_contacts.get(&i).and_then(|sites| sites.first().copied()).ok_or_else(|| {
                    format!("pad '{}' has no copper on the raster; {FINER}, or move --bounds", terminal.name)
                })
            })
            .collect()
    }
}

pub(super) struct Components(Vec<usize>);

impl Components {
    pub fn new(n: usize) -> Self {
        Self((0..n).collect())
    }

    pub fn root(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    /// Returns whether the edge links two previously separate components.
    pub fn join(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.root(a), self.root(b));
        if a == b {
            return false;
        }
        self.0[a.max(b)] = a.min(b);
        true
    }
}

fn fine_cell(g: &Grid, p: P) -> Option<(usize, usize)> {
    g.cell_of(p)
}

fn disk(at: P, r: f64) -> Vec<P> {
    (0..24)
        .map(|i| {
            let (s, c) = (i as f64 * TAU / 24.0).sin_cos();
            [at[0] + r * c, at[1] + r * s]
        })
        .collect()
}

/// A quadtree over the finest grid of one layer: leaves and, per finest cell, the leaf holding it.
pub(super) struct Tree {
    pub leaves: Vec<Leaf>,
    pub owner: Vec<u32>,
}

/// The neighbouring leaves across one side of `l` (direction 0 −x, 1 +x, 2 −y, 3 +y) with the length they
/// share with it (finest cells), in order along the side.
pub(super) fn side(owner: &[u32], nx: usize, ny: usize, l: Leaf, dir: usize) -> Vec<(u32, u32)> {
    let (i, j, s) = (l.i as usize, l.j as usize, l.span as usize);
    let cells: Box<dyn Iterator<Item = (usize, usize)>> = match dir {
        0 if i > 0 => Box::new((j..j + s).map(move |y| (i - 1, y))),
        1 if i + s < nx => Box::new((j..j + s).map(move |y| (i + s, y))),
        2 if j > 0 => Box::new((i..i + s).map(move |x| (x, j - 1))),
        3 if j + s < ny => Box::new((i..i + s).map(move |x| (x, j + s))),
        _ => return Vec::new(),
    };
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (x, y) in cells {
        let k = owner[y * nx + x];
        match out.last_mut() {
            Some((last, n)) if *last == k => *n += 1,
            _ => out.push((k, 1)),
        }
    }
    out
}

impl Tree {
    /// Split the base cells (`base` finest cells each) while `split` asks for it, down to `min` finest
    /// cells, then until neighbouring leaves differ by one level at most.
    pub fn build(nx: usize, ny: usize, roots: &[Leaf], min: u32, split: impl Fn(Leaf) -> bool) -> Self {
        let mut stack: Vec<Leaf> = roots.to_vec();
        let mut leaves = Vec::new();
        while let Some(l) = stack.pop() {
            if l.span > min && split(l) {
                stack.extend(l.children());
            } else {
                leaves.push(l);
            }
        }
        let mut owner = vec![u32::MAX; nx * ny];
        let paint = |owner: &mut [u32], l: Leaf, k: usize| {
            for y in l.j as usize..(l.j + l.span) as usize {
                let row = y * nx;
                owner[row + l.i as usize..row + (l.i + l.span) as usize].fill(k as u32);
            }
        };
        for (k, &l) in leaves.iter().enumerate() {
            paint(&mut owner, l, k);
        }
        // 2:1 balance: a leaf with a neighbour of less than half its side is split
        let mut alive = vec![true; leaves.len()];
        let mut work: Vec<usize> = (0..leaves.len()).collect();
        while let Some(k) = work.pop() {
            if !alive[k] {
                continue;
            }
            let l = leaves[k];
            if l.span < 4 {
                continue;
            }
            let neighbours: Vec<u32> = (0..4).flat_map(|d| side(&owner, nx, ny, l, d)).map(|(n, _)| n).collect();
            if !neighbours.iter().any(|&n| leaves[n as usize].span < l.span / 2) {
                continue;
            }
            alive[k] = false;
            for c in l.children() {
                let index = leaves.len();
                leaves.push(c);
                alive.push(true);
                paint(&mut owner, c, index);
                work.push(index);
            }
            work.extend(neighbours.into_iter().map(|n| n as usize).filter(|&n| leaves[n].span > l.span));
        }
        // renumber the live leaves
        let mut index = vec![u32::MAX; leaves.len()];
        let mut kept = Vec::with_capacity(leaves.len());
        for (k, l) in leaves.into_iter().enumerate() {
            if alive[k] {
                index[k] = kept.len() as u32;
                kept.push(l);
            }
        }
        for o in &mut owner {
            *o = index[*o as usize];
        }
        Self { leaves: kept, owner }
    }
}

struct Drill {
    at: P,
    net: u32,
    diameter: f64,
    layers: Vec<usize>,
}

struct Contact {
    site: usize,
    area: Vec<(usize, f64)>,
}

/// The site of each pad layer closest to the pad's centre, and (`collect_area`) the sites under the pad with
/// the copper area they share with it.
fn closest_contacts(mesh: &Mesh<'_>, pad: &PadGeometry<'_>, collect_area: bool) -> Vec<Contact> {
    let mut result = Vec::new();
    let polygons: Vec<Vec<P>> = pad.polygons.clone();
    let Some(cover) = Coverage::new(&mesh.fine, 0, pad.net, &polygons) else { return result };
    for &layer in pad.layers {
        let layer = layer as usize;
        if layer >= mesh.owner.len() {
            continue;
        }
        let mut weights = BTreeMap::<usize, f64>::new();
        for j in cover.j0..cover.j0 + cover.nj {
            for i in cover.i0..cover.i0 + cover.ni {
                let w = cover.rect(i, j, i + 1, j + 1);
                if w <= 0.0 {
                    continue;
                }
                let leaf = mesh.leaf_at(layer, i, j);
                if let Some(s) = mesh.sites_of(leaf).find(|&s| mesh.sites[s].net == pad.net) {
                    *weights.entry(s).or_default() += w;
                }
            }
        }
        // the site that holds the pad's centre (where a via in the pad has its barrel), else the nearest
        let own = mesh.site_at(layer, pad.at, pad.net).filter(|s| weights.contains_key(s));
        let nearest = own.or_else(|| {
            weights.keys().copied().min_by(|&a, &b| {
                let distance = |s: usize| {
                    let [x, y] = mesh.centre(s);
                    (x - pad.at[0]).powi(2) + (y - pad.at[1]).powi(2)
                };
                distance(a).total_cmp(&distance(b))
            })
        });
        if let Some(site) = nearest {
            result.push(Contact { site, area: if collect_area { weights.into_iter().collect() } else { Vec::new() } });
        }
    }
    result.sort_unstable_by_key(|contact| mesh.sites[contact.site].layer);
    result
}

/// The window's copper per (layer, net), clipped to the window.
pub(super) fn copper_shapes(region: &Region<'_>, layers: usize) -> CopperShapes {
    let mut shapes = CopperShapes::new();
    let mut add = |layer: usize, net, poly: Vec<P>| {
        if layer >= layers {
            return;
        }
        let p = clip_ring(&poly, region.bounds.0);
        if p.len() >= 3 {
            shapes.entry((layer, net)).or_default().push(p);
        }
    };
    for c in &region.zones {
        let zz = &c.geometry;
        add(zz.layer as usize, zz.net, zz.points.to_vec());
    }
    for c in &region.tracks {
        let t = c.geometry;
        add(t.layer as usize, t.net, capsule(t));
    }
    for c in &region.pads {
        let p = &c.geometry;
        if p.drill > 0.0 && !p.plated {
            continue;
        }
        for &l in p.layers {
            for poly in &p.polygons {
                add(l as usize, p.net, poly.clone());
            }
        }
    }
    for c in &region.vias {
        let v = c.geometry;
        for l in v.from as usize..=v.to as usize {
            let end = l == v.from as usize || l == v.to as usize;
            if v.remove_unused.is_none() || (end && v.remove_unused == Some(true)) {
                add(l, v.net, disk(v.at, v.size * 0.5));
            }
        }
    }
    shapes
}

pub(super) fn build<'a>(
    region: &Region<'_>,
    stack: &'a Stackup,
    spec: &RasterSpec<'_>,
    plating_um: f64,
    area_contacts: bool,
    spread_vias: bool,
) -> Result<Mesh<'a>, String> {
    let [x0, y0, x1, y1] = region.bounds.0;
    let h = spec.cell;
    let nx = ((x1 - x0) / h).ceil() as usize;
    let ny = ((y1 - y0) / h).ceil() as usize;
    let layers = stack.copper.len();
    let base_span = 1usize << spec.levels;
    let (nxf, nyf) = (nx.saturating_mul(base_span), ny.saturating_mul(base_span));
    if nxf.saturating_mul(nyf) > MAX_FINE_CELLS || nx * ny == 0 {
        return Err(format!(
            "the finest raster ({:.4} mm) of this window {TOO_FINE} {MAX_FINE_CELLS} cells per layer or is empty; choose a smaller --bounds, a coarser --accuracy or fewer --raster-levels",
            h / base_span as f64
        ));
    }
    let fine = Grid { x0, y0, cell: h / base_span as f64, nx: nxf, ny: nyf };

    let mut z = Vec::with_capacity(layers);
    let mut top = 0.0;
    for (i, layer) in stack.copper.iter().enumerate() {
        if !layer.thickness.is_finite() || layer.thickness <= 0.0 {
            return Err(format!("invalid copper thickness on layer {}", layer.name));
        }
        z.push(top + layer.thickness * 0.5);
        top += layer.thickness + stack.dielectrics.get(i).map_or(0.0, |d| d.thickness);
    }

    let shapes = copper_shapes(region, layers);
    let coverage: Vec<Coverage> =
        shapes.iter().filter_map(|(&(layer, net), polys)| Coverage::new(&fine, layer, net, polys)).collect();
    let mut layer_groups = vec![Vec::new(); layers];
    for (g, c) in coverage.iter().enumerate() {
        layer_groups[c.layer].push(g);
    }

    let plating = plating_um * 1e-3;
    let mut drills = Vec::new();
    let mut discs = Vec::new();
    for c in &region.vias {
        let v = c.geometry;
        if v.at[0] < x0 || v.at[0] >= x1 || v.at[1] < y0 || v.at[1] >= y1 {
            continue;
        }
        if v.backdrill.is_some() {
            return Err("parasitics raster does not yet support backdrilled vias in the extraction window".into());
        }
        if !(v.drill > 0.0 && v.size > v.drill) {
            return Err("invalid via drill/diameter in the extraction window".into());
        }
        let ls: Vec<_> = (v.from as usize..=(v.to as usize).min(layers - 1)).collect();
        if spec.interest.contains(&v.net) {
            let r = 0.5 * v.drill + plating;
            discs.push(Disc { layers: (v.from as usize, v.to as usize), at: v.at, radius: r, size: 0.5 * v.drill });
        }
        drills.push(Drill { at: v.at, net: v.net, diameter: v.drill, layers: ls });
    }
    for c in &region.pads {
        let p = &c.geometry;
        if p.plated && p.drill > 0.0 && spec.interest.contains(&p.net) {
            let (lo, hi) = p.layers.iter().fold((usize::MAX, 0), |(a, b), &l| (a.min(l as usize), b.max(l as usize)));
            let r = 0.5 * p.drill + plating;
            discs.push(Disc { layers: (lo, hi), at: p.at, radius: r, size: 0.5 * p.drill });
        }
    }

    // the quadtree of each layer
    let roots: Vec<Leaf> = (0..ny)
        .flat_map(|j| (0..nx).map(move |i| (i, j)))
        .map(|(i, j)| Leaf { i: (i * base_span) as u32, j: (j * base_span) as u32, span: base_span as u32 })
        .collect();
    let min_span = 1u32 << (spec.levels - spec.magnetic_levels.min(spec.levels));
    let mut leaves = Vec::new();
    let mut owner = Vec::with_capacity(layers);
    let mut leaf_sites = vec![0];
    let mut sites: Vec<Site> = Vec::new();
    for layer in 0..layers {
        let groups = &layer_groups[layer];
        let layer_discs: Vec<&Disc> = discs.iter().filter(|d| (d.layers.0..=d.layers.1).contains(&layer)).collect();
        let split = |l: Leaf| {
            let area = f64::from(l.span).powi(2);
            let mut present = 0;
            let mut partial = false;
            for &g in groups {
                let c = &coverage[g];
                let s = c.sum(l);
                if s > EMPTY * area {
                    present += 1;
                    partial |= s < (1.0 - EMPTY) * area && spec.interest.contains(&c.net);
                }
            }
            if present > 1 || partial {
                return true;
            }
            let size = f64::from(l.span) * fine.cell;
            let [cx, cy] = [
                fine.x0 + (f64::from(l.i) + 0.5 * f64::from(l.span)) * fine.cell,
                fine.y0 + (f64::from(l.j) + 0.5 * f64::from(l.span)) * fine.cell,
            ];
            layer_discs.iter().any(|d| {
                size > d.size
                    && (cx - d.at[0]).abs() <= 0.5 * size + d.radius
                    && (cy - d.at[1]).abs() <= 0.5 * size + d.radius
            })
        };
        let tree = Tree::build(nxf, nyf, &roots, min_span, split);
        let offset = leaves.len();
        for &l in &tree.leaves {
            let area = f64::from(l.span).powi(2);
            for &g in groups {
                let c = &coverage[g];
                let s = c.sum(l);
                if s <= EMPTY * area {
                    continue;
                }
                let fill = (s / area).min(1.0);
                sites.push(Site {
                    layer,
                    leaf: leaves.len(),
                    net: c.net,
                    fill,
                    centroid: centroid(&fine, c, l, fill),
                    island: 0,
                    virtual_node: false,
                });
            }
            if sites.len() > MAX_SITES {
                return Err(format!(
                    "the raster of this window {TOO_FINE} {MAX_SITES} copper cells; choose a smaller --bounds or a coarser --accuracy"
                ));
            }
            leaves.push(l);
            leaf_sites.push(sites.len());
        }
        owner.push(tree.owner.into_iter().map(|k| k + offset as u32).collect::<Vec<_>>());
    }
    if sites.is_empty() {
        return Err("no copper in --bounds; select another window".into());
    }

    let mut mesh = Mesh {
        fine,
        base_span,
        stack,
        z,
        leaves,
        leaf_sites,
        owner,
        coverage,
        sites,
        edges: Vec::new(),
        barrels: Vec::new(),
        barrel_centres: Vec::new(),
        islands: 0,
        rho: PiParams::default().rho,
        pad_contacts: HashMap::new(),
        pad_areas: HashMap::new(),
    };
    mesh.edges = lateral_edges(&mut mesh);

    let requested: HashSet<_> =
        region.terminals.iter().chain(&region.reference_pad).flat_map(|t| t.pad_indices.iter().copied()).collect();
    let mut sheet = spread_vias.then(|| {
        let mut sheet = Components::new(mesh.sites.len());
        for e in &mesh.edges {
            sheet.join(e.a, e.b);
        }
        sheet
    });
    let mut new_edges = Vec::new();
    let mut barrels = Vec::new();
    let mut barrel_centres = Vec::new();
    let mut add_barrel = |mesh: &Mesh<'_>, a: usize, b: usize, d: f64, at: P| {
        let [za, zb] = [a, b].map(|s| mesh.z[mesh.sites[s].layer]);
        let e = Edge {
            a,
            b,
            width: d,
            thickness: plating,
            area: std::f64::consts::PI * plating * (d + plating),
            from: [at[0], at[1], za],
            to: [at[0], at[1], zb],
            exposed: [false; 2],
        };
        barrels.push(e);
        barrel_centres.push(at);
        let Some(sheet) = &mut sheet else {
            new_edges.push(e);
            return;
        };
        // Sample equal-area portions of the plated annulus. Retain one vertical branch per pair of sites
        // with copper on both contacted layers, preserving the total barrel area.
        let endpoints = [mesh.sites[a].layer, mesh.sites[b].layer];
        let net = mesh.sites[a].net;
        let (source, target) = (sheet.root(a), sheet.root(b));
        let mut weights = BTreeMap::<(usize, usize), (usize, P)>::new();
        let ri = d / 2.0;
        let ro = ri + plating;
        for band in [0.25, 0.75] {
            let radius = (ri * ri + band * (ro * ro - ri * ri)).sqrt();
            for k in 0..96 {
                let (s, c) = (TAU * (k as f64 + 0.5) / 96.0).sin_cos();
                let p = [at[0] + radius * c, at[1] + radius * s];
                let [Some(from), Some(to)] = endpoints.map(|layer| mesh.site_at(layer, p, net)) else { continue };
                if sheet.root(from) == source && sheet.root(to) == target {
                    let w = weights.entry((from, to)).or_insert((0, [0.0; 2]));
                    w.0 += 1;
                    w.1[0] += p[0];
                    w.1[1] += p[1];
                }
            }
        }
        if weights.is_empty() {
            new_edges.push(e);
        } else {
            let total = weights.values().map(|w| w.0).sum::<usize>() as f64;
            new_edges.extend(weights.into_iter().map(|((a, b), (count, sum))| {
                let [x, y] = sum.map(|v| v / count as f64);
                Edge { a, b, area: e.area * count as f64 / total, from: [x, y, e.from[2]], to: [x, y, e.to[2]], ..e }
            }));
        }
    };
    for drill in drills {
        let contacts: Vec<_> = drill.layers.iter().filter_map(|&l| mesh.site_at(l, drill.at, drill.net)).collect();
        if contacts.len() < 2 && drill.layers.len() > 1 {
            return Err(format!("a via barrel has fewer than two layers with copper on the raster; {FINER}"));
        }
        for p in contacts.windows(2) {
            add_barrel(&mesh, p[0], p[1], drill.diameter, drill.at);
        }
    }
    let mut pad_contacts = HashMap::new();
    let mut pad_areas = HashMap::new();
    for c in &region.pads {
        let p = &c.geometry;
        if p.drill > 0.0 && !p.plated {
            continue;
        }
        if !p.plated && !requested.contains(&c.source_index) {
            continue;
        }
        let collect = area_contacts && requested.contains(&c.source_index) && p.drill == 0.0;
        let contacts = closest_contacts(&mesh, p, collect);
        if p.plated && p.drill > 0.0 {
            for q in contacts.windows(2) {
                add_barrel(&mesh, q[0].site, q[1].site, p.drill, p.at);
            }
        }
        let mut contacts = contacts.into_iter();
        if let Some(Contact { site, area }) = contacts.next() {
            if collect {
                pad_areas.insert(c.source_index, area);
            }
            pad_contacts.insert(c.source_index, std::iter::once(site).chain(contacts.map(|c| c.site)).collect());
        }
    }
    mesh.edges.extend(new_edges);
    mesh.barrels = barrels;
    mesh.barrel_centres = barrel_centres;
    mesh.pad_contacts = pad_contacts;
    mesh.pad_areas = pad_areas;

    let mut components = Components::new(mesh.sites.len());
    for e in mesh.edges.iter().chain(&mesh.barrels) {
        components.join(e.a, e.b);
    }
    let mut islands = BTreeMap::new();
    for i in 0..mesh.sites.len() {
        let next = islands.len();
        mesh.sites[i].island = *islands.entry(components.root(i)).or_insert(next);
    }
    mesh.islands = islands.len();
    Ok(mesh)
}

/// The copper centroid of a site: the leaf's centre when it is full; for a partial finest cell the side its
/// copper lies on from its neighbours' copper (an edge through the cell); else the mean of its finest cells.
fn centroid(fine: &Grid, c: &Coverage, l: Leaf, fill: f64) -> P {
    let h = fine.cell;
    let (i, j, s) = (l.i as usize, l.j as usize, l.span as usize);
    let centre = [fine.x0 + (i as f64 + 0.5 * s as f64) * h, fine.y0 + (j as f64 + 0.5 * s as f64) * h];
    if fill >= 1.0 - EMPTY {
        return centre;
    }
    if s == 1 {
        let at = |di: isize, dj: isize| {
            let (x, y) = (i as isize + di, j as isize + dj);
            if x < 0 || y < 0 || x as usize >= fine.nx || y as usize >= fine.ny {
                return 0.0;
            }
            c.rect(x as usize, y as usize, x as usize + 1, y as usize + 1)
        };
        let shift = |low: f64, high: f64| {
            if high > low + 0.25 {
                0.5 * (1.0 - fill) * h
            } else if low > high + 0.25 {
                -0.5 * (1.0 - fill) * h
            } else {
                0.0
            }
        };
        return [centre[0] + shift(at(-1, 0), at(1, 0)), centre[1] + shift(at(0, -1), at(0, 1))];
    }
    let (mut sum, mut sx, mut sy) = (0.0, 0.0, 0.0);
    for y in j..j + s {
        for x in i..i + s {
            let w = c.rect(x, y, x + 1, y + 1);
            sum += w;
            sx += w * (x as f64 + 0.5);
            sy += w * (y as f64 + 0.5);
        }
    }
    if sum <= 0.0 {
        return centre;
    }
    [fine.x0 + sx / sum * h, fine.y0 + sy / sum * h]
}

/// The sheet branches between neighbouring sites of one net on one layer: a branch's conductance is that of
/// the two half cells in series, each with its copper fraction across the shared side; its current channel
/// lies at the copper's centroid across that side.
///
/// Where a leaf B meets two leaves s1, s2 of half its size across one side, two-point branches B–s1 and B–s2
/// would add a path s1 → B → s2 beside the branch s1–s2, and a current along that side would cross B without
/// a filament. Instead B joins a node at the middle of the side (a face node m, on the line of s1's and
/// s2's centres), and s1 and s2 join m: B–m carries the flux across the side, s1–m–s2 the current along
/// it, each as the half cells it stands for. The raster is then exact for a uniform current in either
/// direction, and every current has its filament.
fn lateral_edges(mesh: &mut Mesh<'_>) -> Vec<Edge> {
    let h = mesh.fine.cell;
    let (nx, ny) = (mesh.fine.nx, mesh.fine.ny);
    let mut edges: Vec<Edge> = Vec::new();
    let mut faces = HashSet::new();
    let mut virtual_sites = Vec::new();
    // the face nodes, from the larger leaf of each 2:1 side
    for (k, &l) in mesh.leaves.iter().enumerate() {
        let sites = mesh.sites_of(k);
        if sites.is_empty() || l.span < 2 {
            continue;
        }
        let layer = mesh.sites[sites.start].layer;
        let thickness = mesh.stack.copper[layer].thickness;
        let zc = mesh.z[layer];
        let cb = mesh.leaf_centre(l);
        let big = f64::from(l.span) * h;
        for dir in 0..4 {
            let n = side(&mesh.owner[layer], nx, ny, l, dir);
            let [(n1, _), (n2, _)] = n[..] else { continue };
            let (n1, n2) = (n1 as usize, n2 as usize);
            let axis = dir / 2;
            let t = 1 - axis;
            let c1 = mesh.leaf_centre(mesh.leaves[n1]);
            let c2 = mesh.leaf_centre(mesh.leaves[n2]);
            for b in sites.clone() {
                let sb = mesh.sites[b];
                let of = |leaf: usize| mesh.sites_of(leaf).find(|&s| mesh.sites[s].net == sb.net);
                let (Some(s1), Some(s2)) = (of(n1), of(n2)) else { continue };
                let (f1, f2) = (mesh.sites[s1].fill, mesh.sites[s2].fill);
                for (p, q) in [(s1, s2), (b, s1), (b, s2)] {
                    faces.insert((p.min(q), p.max(q)));
                }
                // the face node: across the side at the small leaves' centres, along it at B's centre
                let mut at = [0.0; 2];
                at[axis] = c1[axis];
                at[t] = cb[t];
                let m = mesh.sites.len() + virtual_sites.len();
                virtual_sites.push(Site { centroid: at, fill: 0.5 * (f1 + f2), virtual_node: true, ..sb });
                // B–m: B's half cell (width `big`) in series with the small half cells (width big/2 each)
                let g = series(2.0 * sb.fill, 2.0 * (f1 + f2));
                let length = (c1[axis] - cb[axis]).abs();
                let width = g * length;
                let (c1t, c2t) = (mesh.sites[s1].centroid[t], mesh.sites[s2].centroid[t]);
                let lateral = (sb.centroid[t] * sb.fill + 0.5 * (c1t * f1 + c2t * f2)) / (sb.fill + 0.5 * (f1 + f2));
                let lo = cb[t] - 0.5 * big;
                let lateral = clamp_channel(lateral, lo, lo + big, width);
                let mut from = [0.0, 0.0, zc];
                let mut to = [0.0, 0.0, zc];
                from[axis] = cb[axis];
                to[axis] = at[axis];
                from[t] = lateral;
                to[t] = lateral;
                edges.push(Edge {
                    a: b,
                    b: m,
                    width,
                    thickness,
                    area: width * thickness,
                    from,
                    to,
                    exposed: [false; 2],
                });
                // m–s1 and m–s2: the half cells of s1 and s2 along the side
                for (s, c) in [(s1, c1), (s2, c2)] {
                    let site = mesh.sites[s];
                    let half = 0.25 * big;
                    let width = 2.0 * site.fill * half;
                    let lo = c[axis] - half;
                    let lateral = clamp_channel(site.centroid[axis], lo, lo + 2.0 * half, width);
                    let mut from = [0.0, 0.0, zc];
                    let mut to = [0.0, 0.0, zc];
                    from[t] = at[t];
                    to[t] = c[t];
                    from[axis] = lateral;
                    to[axis] = lateral;
                    edges.push(Edge {
                        a: m,
                        b: s,
                        width,
                        thickness,
                        area: width * thickness,
                        from,
                        to,
                        exposed: [false; 2],
                    });
                }
            }
        }
    }
    // the branches between leaves of one size, and between a small leaf and a large one alone on its side
    for (k, &l) in mesh.leaves.iter().enumerate() {
        let sites = mesh.sites_of(k);
        if sites.is_empty() {
            continue;
        }
        let layer = mesh.sites[sites.start].layer;
        let thickness = mesh.stack.copper[layer].thickness;
        let zc = mesh.z[layer];
        let ca = mesh.leaf_centre(l);
        for dir in 0..4 {
            let axis = dir / 2;
            let n = side(&mesh.owner[layer], nx, ny, l, dir);
            let other = match n[..] {
                [(other, _)] => other as usize,
                _ => continue,
            };
            let o = mesh.leaves[other];
            // each pair once: from the lower of two equal leaves, from the smaller against a larger one
            if o.span < l.span || (o.span == l.span && dir % 2 == 0) {
                continue;
            }
            let cb = mesh.leaf_centre(o);
            let (la, lb) = (f64::from(l.span) * h, f64::from(o.span) * h);
            let length = 0.5 * (la + lb);
            let t = 1 - axis;
            // the shared side: all of the smaller leaf's
            let (lo, hi) = (ca[t] - 0.5 * la, ca[t] + 0.5 * la);
            for a in sites.clone() {
                let sa = mesh.sites[a];
                for b in mesh.sites_of(other) {
                    let sb = mesh.sites[b];
                    if sb.net != sa.net || faces.contains(&(a.min(b), a.max(b))) {
                        continue;
                    }
                    let g = la / (0.5 * la / sa.fill + 0.5 * lb / sb.fill);
                    let width = g * length;
                    let lateral = (sa.centroid[t] * la + sb.centroid[t] * lb) / (la + lb);
                    let lateral = clamp_channel(lateral, lo, hi, width);
                    let mut from = [0.0, 0.0, zc];
                    let mut to = [0.0, 0.0, zc];
                    from[axis] = ca[axis];
                    to[axis] = cb[axis];
                    from[t] = lateral;
                    to[t] = lateral;
                    edges.push(Edge { a, b, width, thickness, area: width * thickness, from, to, exposed: [false; 2] });
                }
            }
        }
    }
    mesh.sites.extend(virtual_sites);
    mark_exposed(mesh, &mut edges);
    edges
}

/// Whether the copper of a sheet branch's net ends at either side of its current channel: less than half
/// of a finest cell's band just beyond the channel's side holds copper of the net (beyond the raster's region
/// the copper continues).
fn mark_exposed(mesh: &Mesh<'_>, edges: &mut [Edge]) {
    let groups: HashMap<(usize, u32), &Coverage> = mesh.coverage.iter().map(|c| ((c.layer, c.net), c)).collect();
    let h = mesh.fine.cell;
    let origin = [mesh.fine.x0, mesh.fine.y0];
    let limit = [mesh.fine.nx, mesh.fine.ny];
    for e in edges.iter_mut() {
        let s = mesh.sites[e.a];
        let Some(c) = groups.get(&(s.layer, s.net)) else { continue };
        let axis = usize::from(e.from[0] == e.to[0]);
        let t = 1 - axis;
        let (a0, a1) = (e.from[axis].min(e.to[axis]), e.from[axis].max(e.to[axis]));
        let cell = |v: f64, k: usize| ((v - origin[k]) / h).floor();
        let (i0, i1) = (cell(a0, axis).max(0.0) as usize, (cell(a1, axis).max(0.0) as usize + 1).min(limit[axis]));
        let band = |side: f64| {
            let edge = e.from[t] + side * 0.5 * e.width;
            let j = cell(edge + side * 0.5 * h, t);
            if j < 0.0 || j as usize >= limit[t] || i0 >= i1 {
                return false;
            }
            let j = j as usize;
            let copper = if axis == 0 { c.rect(i0, j, i1, j + 1) } else { c.rect(j, i0, j + 1, i1) };
            copper < 0.5 * (i1 - i0) as f64
        };
        let (low, high) = (band(-1.0), band(1.0));
        // the filaments' +½ side lies to the left of from → to: +t for a branch along +x, −t along +y
        let positive = if axis == 0 { e.to[0] > e.from[0] } else { e.to[1] < e.from[1] };
        e.exposed = if positive { [low, high] } else { [high, low] };
    }
}

fn series(a: f64, b: f64) -> f64 {
    if a <= 0.0 || b <= 0.0 {
        0.0
    } else {
        a * b / (a + b)
    }
}

/// The lateral position of a current channel of `width` within `lo..hi`.
fn clamp_channel(at: f64, lo: f64, hi: f64, width: f64) -> f64 {
    if width >= hi - lo {
        0.5 * (lo + hi)
    } else {
        at.clamp(lo + 0.5 * width, hi - 0.5 * width)
    }
}
