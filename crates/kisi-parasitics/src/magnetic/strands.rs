//! Copper volume graph with independently resolved longitudinal, width and depth nodes.

use super::{slices, Components, Filament, FilamentLayout, Mesh, Port, Slice, NONE};
use std::collections::BTreeMap;
use std::f64::consts::TAU;

// Layer, transverse coarse row, longitudinal station. Every coarse cell centre stays on a station.
type Key = (usize, usize, usize);
type Row = (usize, usize, u32, usize);
const VIA_SECTORS: usize = 16;

fn width_slices(count: usize, edges: [bool; 2]) -> Vec<Slice> {
    let weights: Vec<_> = (0..count)
        .map(|w| {
            let left = if edges[0] { w } else { count };
            let right = if edges[1] { count - 1 - w } else { count };
            (1 << left.min(right).min(4)) as f64
        })
        .collect();
    let total: f64 = weights.iter().sum();
    let mut edge = -0.5;
    weights
        .into_iter()
        .map(|w| {
            let fraction = w / total;
            let centre = edge + 0.5 * fraction;
            edge += fraction;
            Slice { centre, fraction }
        })
        .collect()
}

struct Column {
    site: Option<usize>,
    anchor: usize,
    net: u32,
    island: usize,
    fill: f64,
    next_node: usize,
    tied: bool,
}

impl Column {
    fn node(&self, slot: usize) -> usize {
        match self.site {
            Some(site) if self.tied || slot == 0 => site,
            Some(_) => self.next_node + slot - 1,
            None => self.next_node + slot,
        }
    }
}

pub(super) fn build(
    mesh: &Mesh<'_>,
    ports: &[Port<'_>],
    layout: FilamentLayout,
    settings: super::StrandGrid,
    limit: usize,
) -> Result<(Vec<Filament>, Vec<usize>, usize), String> {
    if !mesh.uniform() {
        return Err("--separate-filaments needs the uniform raster (--raster-levels 0)".into());
    }
    let h = mesh.fine.cell;
    let length = settings.length;
    let width = layout.width;
    let at = |i: usize| {
        let s = mesh.sites[i];
        let l = mesh.leaves[s.leaf];
        let xy = [l.i as usize, l.j as usize];
        (s.layer, xy[1 - settings.axis], xy[settings.axis] * length)
    };
    let mut tied = vec![false; mesh.sites.len()];
    for port in ports {
        for &(i, _) in &port.injection {
            tied[i] = true;
        }
    }
    let barrels = mesh.edges.iter().filter(|e| mesh.sites[e.a].layer != mesh.sites[e.b].layer);
    if settings.via_bands == 0 {
        for e in barrels.clone() {
            tied[e.a] = true;
            tied[e.b] = true;
        }
    }
    let mut columns = BTreeMap::new();
    let longitudinal = mesh
        .edges
        .iter()
        .filter(|e| {
            let ((layer, row, _), (other_layer, other_row, _)) = (at(e.a), at(e.b));
            layer == other_layer && row == other_row
        })
        .count();
    if longitudinal * length * width * layout.depth > limit {
        return Err(format!("separate MQS needs more than {limit} branches; reduce the window or subdivision counts"));
    }
    for (i, site) in mesh.sites.iter().enumerate() {
        let previous = columns.insert(
            at(i),
            Column {
                site: Some(i),
                anchor: i,
                net: site.net,
                island: site.island,
                fill: site.fill,
                next_node: 0,
                tied: tied[i],
            },
        );
        if previous.is_some() {
            return Err("two nets share a raster cell; --separate-filaments needs a smaller --cell-mm".into());
        }
    }
    for e in &mesh.edges {
        let ((layer, row, a), (other_layer, other_row, b)) = (at(e.a), at(e.b));
        if layer != other_layer || row != other_row {
            continue;
        }
        debug_assert_eq!(b - a, length);
        let (left, right) = (mesh.sites[e.a], mesh.sites[e.b]);
        for k in 1..length {
            let t = k as f64 / length as f64;
            columns.insert(
                (layer, row, a + k),
                Column {
                    site: None,
                    anchor: e.a,
                    net: left.net,
                    island: left.island,
                    fill: left.fill * (1.0 - t) + right.fill * t,
                    next_node: 0,
                    tied: false,
                },
            );
        }
    }
    let slices: Vec<_> = slices(layout.depth, layout.surface).collect();
    let slots = width * slices.len();
    let mut nodes = mesh.sites.len();
    for col in columns.values_mut() {
        col.next_node = nodes;
        if !col.tied {
            nodes += slots - usize::from(col.site.is_some());
        }
    }
    let mut branches = Vec::new();
    let mut add = |b: Filament| -> Result<(), String> {
        if branches.len() == limit {
            return Err(format!(
                "separate MQS needs more than {limit} branches; reduce the window or subdivision counts"
            ));
        }
        branches.push(b);
        Ok(())
    };
    let dl = h / length as f64;
    let neighbour = |col: &Column, key: Key| columns.get(&key).filter(|c| c.net == col.net && c.island == col.island);
    let row_id = |(layer, row, _): Key, col: &Column| (layer, row, col.net, col.island);
    let mut exposed = BTreeMap::<Row, [bool; 2]>::new();
    if settings.graded_edges {
        // Use the same lateral boundaries along each raster row, so longitudinal
        // filaments stay straight at the transitions between exposed and interior cells.
        for (&key @ (layer, row, station), col) in &columns {
            let sides = exposed.entry(row_id(key, col)).or_default();
            sides[0] |= row.checked_sub(1).is_none_or(|r| neighbour(col, (layer, r, station)).is_none());
            sides[1] |= neighbour(col, (layer, row + 1, station)).is_none();
        }
    }
    let graded: BTreeMap<_, _> = exposed.into_iter().map(|(row, edges)| (row, width_slices(width, edges))).collect();
    let uniform = width_slices(width, [false; 2]);
    let across_slices = |key, col: &Column| graded.get(&row_id(key, col)).unwrap_or(&uniform);
    let axial_control = |col: &Column, (layer, row, station): Key| {
        let ahead = neighbour(col, (layer, row, station + 1)).is_some();
        let behind = station.checked_sub(1).is_some_and(|s| neighbour(col, (layer, row, s)).is_some());
        let count = usize::from(ahead) + usize::from(behind);
        if count == 0 {
            h
        } else {
            dl * 0.5 * count as f64
        }
    };
    let position = |(layer, row, station): Key, w: Slice, z: Slice| {
        let base = [mesh.fine.x0, mesh.fine.y0];
        let mut p = [0.0; 3];
        p[settings.axis] = base[settings.axis] + dl * station as f64 + 0.5 * h;
        p[1 - settings.axis] = base[1 - settings.axis] + h * (row as f64 + 0.5 + w.centre);
        p[2] = mesh.z[layer] + mesh.stack.copper[layer].thickness * z.centre;
        p
    };
    for (&key, col) in &columns {
        let (layer, row, station) = key;
        let along_key = (layer, row, station + 1);
        let across_key = (layer, row + 1, station);
        let along = neighbour(col, along_key);
        let across = neighbour(col, across_key);
        let lx = axial_control(col, key);
        let thickness = mesh.stack.copper[layer].thickness;
        let lateral = across_slices(key, col);
        for (z, &slice) in slices.iter().enumerate() {
            let dz = thickness * slice.fraction;
            for (w, &section) in lateral.iter().enumerate() {
                let dw = h * section.fraction;
                let a = col.node(z * width + w);
                let p = position(key, section, slice);
                let mut connect = |to: &Column, at: Key, j: usize, k: usize, transverse: [f64; 2]| {
                    let b = to.node(k * width + j);
                    if a == b {
                        return Ok(()); // A physical contact plane is equipotential.
                    }
                    add(Filament::segment(
                        a,
                        b,
                        p,
                        position(at, across_slices(at, to)[j], slices[k]),
                        transverse,
                        mesh.rho,
                    ))
                };
                if let Some(other) = along {
                    let fill = 2.0 * col.fill * other.fill / (col.fill + other.fill);
                    connect(other, along_key, w, z, [dw * fill, dz])?;
                }
                if w + 1 < width {
                    connect(col, key, w + 1, z, [lx * col.fill, dz])?;
                } else if let Some(other) = across {
                    let right = axial_control(other, across_key) * other.fill;
                    let left = lx * col.fill;
                    let conductive = 2.0 * left * right / (left + right);
                    connect(other, across_key, 0, z, [conductive, dz])?;
                }
                if z + 1 < slices.len() {
                    let mut area = [lx * col.fill, dw];
                    if settings.axis == 1 {
                        area.swap(0, 1);
                    }
                    connect(col, key, w, z + 1, area)?;
                }
            }
        }
    }
    if settings.via_bands == 0 {
        for e in barrels {
            add(Filament::new(mesh, *e, Slice::WHOLE, Slice::WHOLE))?;
        }
    } else {
        let mut sheet = Components::new(mesh.sites.len());
        for e in mesh.edges.iter().filter(|e| mesh.sites[e.a].layer == mesh.sites[e.b].layer) {
            sheet.join(e.a, e.b);
        }
        let sheet: Vec<_> = (0..mesh.sites.len()).map(|i| sheet.root(i)).collect();
        let depth =
            slices.iter().enumerate().min_by(|(_, a), (_, b)| a.centre.abs().total_cmp(&b.centre.abs())).unwrap().0;
        let contact_node = |site, point: [f64; 2]| {
            let key @ (layer, row, station) = at(site);
            let col = &columns[&key];
            let mut closest = (f64::INFINITY, site);
            // Pick the closest resolved strand next to the barrel in this copper sheet.
            for r in row.saturating_sub(1)..=row + 1 {
                for s in station.saturating_sub(length)..=station + length {
                    let near = (layer, r, s);
                    if let Some(other) = neighbour(col, near).filter(|c| sheet[c.anchor] == sheet[site]) {
                        for (w, &slice) in across_slices(near, other).iter().enumerate() {
                            let [x, y, _] = position(near, slice, slices[depth]);
                            let distance = (x - point[0]).powi(2) + (y - point[1]).powi(2);
                            if distance < closest.0 {
                                closest = (distance, other.node(depth * width + w));
                            }
                        }
                    }
                }
            }
            closest.1
        };
        for (barrel, &[x, y]) in mesh.barrels.iter().zip(&mesh.barrel_centres) {
            let [z0, z1] = [barrel.a, barrel.b].map(|i| mesh.z[mesh.sites[i].layer]);
            let ri = barrel.width * 0.5;
            let ro = ri + barrel.thickness;
            let side = (barrel.area / (VIA_SECTORS * settings.via_bands) as f64).sqrt();
            for band in 0..settings.via_bands {
                let f = (band as f64 + 0.5) / settings.via_bands as f64;
                let radius = (ri * ri + f * (ro * ro - ri * ri)).sqrt();
                for sector in 0..VIA_SECTORS {
                    let (s, c) = (TAU * (sector as f64 + 0.5) / VIA_SECTORS as f64).sin_cos();
                    let point = [x + radius * c, y + radius * s];
                    let [a, b] = [barrel.a, barrel.b].map(|i| contact_node(i, point));
                    add(Filament::segment(
                        a,
                        b,
                        [point[0], point[1], z0],
                        [point[0], point[1], z1],
                        [side; 2],
                        mesh.rho,
                    ))?;
                }
            }
        }
    }
    // Gauge only the electrically used nodes, including synthetic nodes of separate strands.
    let mut components = Components::new(nodes);
    let mut used = vec![false; nodes];
    for b in &branches {
        components.join(b.a, b.b);
        used[b.a] = true;
        used[b.b] = true;
    }
    for port in ports {
        let island = components.root(port.a);
        if port.injection.iter().any(|&(i, _)| !used[i] || components.root(i) != island) {
            return Err(format!("separate MQS has a disconnected contact on port {},{}", port.plus, port.minus));
        }
    }
    let mut n = 0;
    let indices = used
        .into_iter()
        .enumerate()
        .map(|(i, active)| {
            if !active || components.root(i) == i {
                NONE
            } else {
                n += 1;
                n - 1
            }
        })
        .collect();
    Ok((branches, indices, n))
}
