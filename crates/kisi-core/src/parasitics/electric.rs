//! Finite-volume Laplace and electroquasistatic solves on one layered grid.

use super::mesh::{Components, Mesh, MM, NONE};
use super::Terminal;
use crate::num::{Cx, EPS0};
use kisi_sparse::ComplexLu;
use std::fmt::Write;

const MAX_VOXELS: usize = 32_000;

#[derive(Clone, Copy)]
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

    /// The finite-volume capacitance is a Dirichlet-to-Neumann map, with floating islands as unknowns.
    pub fn solve(&self, electrodes: &Electrodes, excitation: Excitation) -> Result<Vec<Vec<Cx>>, String> {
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
        let scale = excitation.scale();
        let mut faces = Vec::<(usize, usize, Cx)>::new();
        for z in 0..nz {
            let slab = self.slabs[z];
            for y in 0..ny {
                for x in 0..nx {
                    let a = self.index([x, y, z]);
                    let ma = excitation.medium(self.media(x, y, z));
                    for (axis, (coord, limit)) in [(x, nx), (y, ny), (z, nz)].into_iter().enumerate() {
                        let vertical = axis == 2;
                        let area = self.h * if vertical { self.h } else { slab.height };
                        let distance = 0.5 * if vertical { slab.height } else { self.h };
                        if coord == 0 {
                            faces.push((nodes[a], env, ma.scale(MM * area / distance / scale)));
                        }
                        if coord + 1 == limit {
                            faces.push((nodes[a], env, ma.scale(MM * area / distance / scale)));
                            continue;
                        }
                        let mut q = [x, y, z];
                        q[axis] += 1;
                        let b = self.index(q);
                        if nodes[a] == nodes[b] {
                            continue;
                        }
                        let mb = excitation.medium(self.media(q[0], q[1], q[2]));
                        let db = if vertical { self.slabs[z + 1].height * 0.5 } else { distance };
                        let ya = ma.scale(MM * area / distance / scale);
                        let yb = mb.scale(MM * area / db / scale);
                        let y = match (self.metal[a] != NONE, self.metal[b] != NONE) {
                            (true, false) => yb,
                            (false, true) => ya,
                            _ => series(ya, yb),
                        };
                        faces.push((nodes[a], nodes[b], y));
                    }
                }
            }
        }
        faces.retain(|&(_, _, y)| y.abs() > 0.0);
        dirichlet(last, m, &faces, scale)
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

fn dirichlet(n: usize, m: usize, faces: &[(usize, usize, Cx)], scale: f64) -> Result<Vec<Vec<Cx>>, String> {
    let zero = Cx::new(0.0, 0.0);
    let mut comp = Components::new(n);
    for &(a, b, _) in faces {
        comp.join(a, b);
    }
    let mut anchored = vec![false; n];
    for i in 0..=m {
        anchored[comp.root(i)] = true;
    }
    let mut next = 0;
    let unknown: Vec<_> = (0..n)
        .map(|i| {
            if i <= m || !anchored[comp.root(i)] {
                NONE
            } else {
                next += 1;
                next - 1
            }
        })
        .collect();
    let mut entries = Vec::new();
    for &(a, b, y) in faces {
        for (i, j) in [(unknown[a], unknown[b]), (unknown[b], unknown[a])] {
            if i != NONE {
                entries.push((i, i, y.re, y.im));
                if j != NONE {
                    entries.push((i, j, -y.re, -y.im));
                }
            }
        }
    }
    let lu = (next > 0)
        .then(|| ComplexLu::new(next, &entries))
        .transpose()
        .map_err(|e| format!("electric grid factorisation failed ({e}); check mesh and material values"))?;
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
        let values = lu
            .as_ref()
            .map(|l| l.solve(&[rhs]))
            .transpose()
            .map_err(|e| format!("electric grid solve failed ({e})"))?
            .and_then(|mut x| x.pop())
            .unwrap_or_default();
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
