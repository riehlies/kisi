//! Shared copper raster and connectivity for the electric and magnetic models.

use crate::region::{PadGeometry, Region, Terminal};
use kisi_board::board::Stackup;
use kisi_board::geom::{clip_ring, P};
use kisi_pi::pi::{capsule, fill_fraction, Grid, PiParams};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::TAU;

pub(super) const MM: f64 = 1e-3;
const MAX_PLANE_CELLS: usize = 96_000;
pub(super) const NONE: usize = usize::MAX;
/// The advice in every error that a finer raster can resolve (`run` halves an automatic cell on it).
pub(super) const FINER: &str = "reduce --cell-mm";
/// The smallest cell the automatic refinement goes to (mm).
pub(super) const MIN_AUTO_CELL_MM: f64 = 0.02;
pub(super) type CopperShapes = BTreeMap<(usize, u32), Vec<Vec<P>>>;

#[derive(Clone, Copy)]
pub(super) struct Site {
    pub layer: usize,
    pub xy: usize,
    pub net: u32,
    pub fill: f64,
    pub island: usize,
}

#[derive(Clone, Copy)]
pub(super) struct Edge {
    pub a: usize,
    pub b: usize,
    pub width: f64,
    pub thickness: f64,
    /// Copper cross section in mm². For a barrel this is the annular area.
    pub area: f64,
}

pub(super) struct Mesh<'a> {
    pub grid: Grid,
    pub stack: &'a Stackup,
    /// Distance from the top surface to the copper layer midplane (mm).
    pub z: Vec<f64>,
    pub sites: Vec<Site>,
    pub edges: Vec<Edge>,
    pub barrels: Vec<Edge>,
    pub barrel_centres: Vec<P>,
    pub islands: usize,
    pub rho: f64,
    pad_contacts: HashMap<usize, Vec<usize>>,
    pub pad_areas: HashMap<usize, Vec<(usize, f64)>>,
    pub copper_shapes: CopperShapes,
}

impl Mesh<'_> {
    pub fn xy(&self, xy: usize) -> P {
        self.grid.center(xy % self.grid.nx, xy / self.grid.nx)
    }

    pub fn point(&self, node: usize) -> [f64; 3] {
        let s = self.sites[node];
        let [x, y] = self.xy(s.xy);
        [x, y, self.z[s.layer]]
    }

    /// The centre contact of each physical pad instance, with no merging across islands.
    pub fn contacts(&self, terminal: &Terminal<'_>) -> Result<Vec<usize>, String> {
        terminal
            .pad_indices
            .iter()
            .map(|&i| {
                self.pad_contacts.get(&i).and_then(|sites| sites.first().copied()).ok_or_else(|| {
                    format!("pad '{}' has no resolved copper contact; reduce --cell-mm or move --bounds", terminal.name)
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

struct Drill {
    at: P,
    xy: usize,
    net: u32,
    diameter: f64,
    layers: Vec<usize>,
}

struct Contact {
    site: usize,
    area: Vec<(usize, f64)>,
}

fn disk(at: P, r: f64) -> Vec<P> {
    (0..24)
        .map(|i| {
            let (s, c) = (i as f64 * TAU / 24.0).sin_cos();
            [at[0] + r * c, at[1] + r * s]
        })
        .collect()
}

fn closest_contacts(
    grid: &Grid,
    cells: &[usize],
    sites: &[Site],
    pad: &PadGeometry<'_>,
    collect_area: bool,
) -> Vec<Contact> {
    let nxy = grid.nx * grid.ny;
    let refs: Vec<_> = pad.polygons.iter().map(Vec::as_slice).collect();
    let mut weights = vec![0.0; nxy];
    fill_fraction(grid, &refs, 4, &mut weights);
    let mut result = Vec::new();
    for &layer in pad.layers {
        let candidates = &cells[layer as usize * nxy..(layer as usize + 1) * nxy];
        let cells = weights.iter().enumerate().filter_map(|(xy, &w)| {
            let i = candidates[xy];
            (w > 0.0 && i != NONE && sites[i].net == pad.net).then_some((i, f64::from(w)))
        });
        // the cell that holds the pad's centre (where a via in the pad has its barrel), else the nearest
        let own = grid
            .cell_of(pad.at)
            .map(|(i, j)| candidates[i + grid.nx * j])
            .filter(|&i| i != NONE && sites[i].net == pad.net && weights[sites[i].xy] > 0.0);
        let nearest = own.map(|i| (i, 1.0)).or_else(|| {
            cells.clone().min_by(|&(a, _), &(b, _)| {
                let distance = |i: usize| {
                    let xy = sites[i].xy;
                    let [x, y] = grid.center(xy % grid.nx, xy / grid.nx);
                    (x - pad.at[0]).powi(2) + (y - pad.at[1]).powi(2)
                };
                distance(a).total_cmp(&distance(b))
            })
        });
        if let Some((i, _)) = nearest {
            result.push(Contact { site: i, area: if collect_area { cells.collect() } else { Vec::new() } });
        }
    }
    result.sort_unstable_by_key(|contact| sites[contact.site].layer);
    result
}

pub(super) fn build<'a>(
    region: &Region<'_>,
    stack: &'a Stackup,
    h: f64,
    plating_um: f64,
    area_contacts: bool,
    keep_shapes: bool,
    spread_vias: bool,
) -> Result<Mesh<'a>, String> {
    let [x0, y0, x1, y1] = region.bounds.0;
    let nx = ((x1 - x0) / h).ceil() as usize;
    let ny = ((y1 - y0) / h).ceil() as usize;
    let layers = stack.copper.len();
    let nxy = nx.saturating_mul(ny);
    if nxy.saturating_mul(layers) > MAX_PLANE_CELLS || nxy == 0 {
        return Err(format!(
            "copper raster exceeds {MAX_PLANE_CELLS} cells or is empty; increase --cell-mm or reduce --bounds"
        ));
    }
    let grid = Grid { x0, y0, cell: h, nx, ny };
    let cell_of = |at: P| {
        if at[0] < x0 || at[0] >= x1 || at[1] < y0 || at[1] >= y1 {
            None
        } else {
            grid.cell_of(at).map(|(i, j)| i + nx * j)
        }
    };

    let mut z = Vec::with_capacity(layers);
    let mut top = 0.0;
    for (i, layer) in stack.copper.iter().enumerate() {
        if !layer.thickness.is_finite() || layer.thickness <= 0.0 {
            return Err(format!("invalid copper thickness on layer {}", layer.name));
        }
        z.push(top + layer.thickness * 0.5);
        top += layer.thickness + stack.dielectrics.get(i).map_or(0.0, |d| d.thickness);
    }
    let mut shapes = CopperShapes::new();
    let mut add = |layer, net, poly: Vec<P>| {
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

    let mut drills = Vec::new();
    for c in &region.vias {
        let v = c.geometry;
        let Some(xy) = cell_of(v.at) else { continue };
        if v.backdrill.is_some() {
            return Err("parasitics raster does not yet support backdrilled vias in the extraction window".into());
        }
        if !(v.drill > 0.0 && v.size > v.drill) {
            return Err("invalid via drill/diameter in the extraction window".into());
        }
        let ls: Vec<_> = (v.from as usize..=v.to as usize).collect();
        for &l in &ls {
            let end = l == v.from as usize || l == v.to as usize;
            if v.remove_unused.is_none() || (end && v.remove_unused == Some(true)) {
                add(l, v.net, disk(v.at, v.size * 0.5));
            }
        }
        drills.push(Drill { at: v.at, xy, net: v.net, diameter: v.drill, layers: ls });
    }

    let mut cells = vec![NONE; nxy * layers];
    let mut sites: Vec<Site> = Vec::new();
    let mut fill = vec![0.0; nxy];
    for (&(layer, net), polys) in &shapes {
        fill.fill(0.0);
        let refs: Vec<_> = polys.iter().map(Vec::as_slice).collect();
        fill_fraction(&grid, &refs, 4, &mut fill);
        for (xy, &f) in fill.iter().enumerate().filter(|&(_, &f)| f > 0.0) {
            let slot = &mut cells[layer * nxy + xy];
            if *slot != NONE {
                let [x, y] = grid.center(xy % nx, xy / nx);
                let other = sites[*slot].net;
                return Err(format!(
                    "nets '{}' (#{other}) and '{}' (#{net}) occupy one raster cell near {x:.4},{y:.4} mm on {}; reduce --cell-mm",
                    region.nets.get(other as usize).map_or("", String::as_str),
                    region.nets.get(net as usize).map_or("", String::as_str),
                    stack.copper[layer].name
                ));
            }
            *slot = sites.len();
            sites.push(Site { layer, xy, net, fill: f.into(), island: 0 });
        }
    }
    if sites.is_empty() {
        return Err("no copper resolved in --bounds; reduce --cell-mm or select another window".into());
    }

    let mut edges = Vec::new();
    for (a, s) in sites.iter().enumerate() {
        let base = s.layer * nxy + s.xy;
        let right = (s.xy % nx + 1 < nx).then(|| cells[base + 1]);
        let down = (s.xy / nx + 1 < ny).then(|| cells[base + nx]);
        for b in [right, down].into_iter().flatten().filter(|&b| b != NONE && sites[b].net == s.net) {
            let width = h * 2.0 * s.fill * sites[b].fill / (s.fill + sites[b].fill);
            let thickness = stack.copper[s.layer].thickness;
            edges.push(Edge { a, b, width, thickness, area: width * thickness });
        }
    }

    let requested: HashSet<_> =
        region.terminals.iter().chain(&region.reference_pad).flat_map(|t| t.pad_indices.iter().copied()).collect();
    let mut pad_contacts = HashMap::new();
    let mut pad_areas = HashMap::new();
    let mut barrels = Vec::new();
    let mut barrel_centres = Vec::new();
    let plating = plating_um * 1e-3;
    let mut sheet = spread_vias.then(|| {
        let mut sheet = Components::new(sites.len());
        for e in &edges {
            sheet.join(e.a, e.b);
        }
        sheet
    });
    let mut add_barrel = |a, b, d: f64, at: P| {
        let e = Edge { a, b, width: d, thickness: plating, area: std::f64::consts::PI * plating * (d + plating) };
        barrels.push(e);
        barrel_centres.push(at);
        let Some(sheet) = &mut sheet else {
            edges.push(e);
            return;
        };
        // Sample equal-area portions of the plated annulus. Retain one vertical branch per
        // XY cell with copper on both contacted layers, preserving the total barrel area.
        let endpoints = [sites[a].layer, sites[b].layer];
        let net = sites[a].net;
        let (source, target) = (sheet.root(a), sheet.root(b));
        let mut weights = BTreeMap::<(usize, usize), usize>::new();
        let ri = d / 2.0;
        let ro = ri + plating;
        for band in [0.25, 0.75] {
            let radius = (ri * ri + band * (ro * ro - ri * ri)).sqrt();
            for k in 0..96 {
                let (s, c) = (TAU * (k as f64 + 0.5) / 96.0).sin_cos();
                let p = [at[0] + radius * c, at[1] + radius * s];
                if let Some(xy) = cell_of(p) {
                    let [from, to] = endpoints.map(|layer| cells[layer * nxy + xy]);
                    if from != NONE
                        && to != NONE
                        && sites[from].net == net
                        && sites[to].net == net
                        && sheet.root(from) == source
                        && sheet.root(to) == target
                    {
                        *weights.entry((from, to)).or_default() += 1;
                    }
                }
            }
        }
        if weights.is_empty() {
            edges.push(e);
        } else {
            let total = weights.values().sum::<usize>() as f64;
            edges.extend(weights.into_iter().map(|((a, b), count)| Edge {
                a,
                b,
                area: e.area * count as f64 / total,
                ..e
            }));
        }
    };
    for drill in drills {
        let contacts: Vec<_> = drill
            .layers
            .iter()
            .filter_map(|&l| {
                let i = cells[l * nxy + drill.xy];
                (i != NONE && sites[i].net == drill.net).then_some(i)
            })
            .collect();
        if contacts.len() < 2 && drill.layers.len() > 1 {
            return Err(
                "via barrel has fewer than two resolved layer contacts; reduce --cell-mm or move --bounds".into()
            );
        }
        for p in contacts.windows(2) {
            add_barrel(p[0], p[1], drill.diameter, drill.at);
        }
    }
    for c in &region.pads {
        let p = &c.geometry;
        if p.drill > 0.0 && !p.plated {
            continue;
        }
        if !p.plated && !requested.contains(&c.source_index) {
            continue;
        }
        let collect = area_contacts && requested.contains(&c.source_index) && p.drill == 0.0;
        let contacts = closest_contacts(&grid, &cells, &sites, p, collect);
        if p.plated && p.drill > 0.0 {
            for q in contacts.windows(2) {
                add_barrel(q[0].site, q[1].site, p.drill, p.at);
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

    let mut components = Components::new(sites.len());
    for e in edges.iter().chain(&barrels) {
        components.join(e.a, e.b);
    }
    let mut islands = BTreeMap::new();
    for (i, site) in sites.iter_mut().enumerate() {
        let next = islands.len();
        site.island = *islands.entry(components.root(i)).or_insert(next);
    }
    Ok(Mesh {
        grid,
        stack,
        z,
        sites,
        edges,
        barrels,
        barrel_centres,
        islands: islands.len(),
        rho: PiParams::default().rho,
        pad_contacts,
        pad_areas,
        copper_shapes: if keep_shapes { shapes } else { CopperShapes::new() },
    })
}
