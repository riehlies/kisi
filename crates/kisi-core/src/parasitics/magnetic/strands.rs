//! Copper volume graph with independently resolved longitudinal, width and depth nodes.

use super::{slices, Components, Filament, FilamentLayout, Mesh, Port, Slice, NONE};
use std::collections::BTreeMap;

// Layer, transverse coarse row, longitudinal station. Every coarse cell centre stays on a station.
type Key = (usize, usize, usize);

struct Column {
    site: Option<usize>,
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
    let h = mesh.grid.cell;
    let length = settings.length;
    let width = layout.width;
    let at = |i: usize| {
        let s = mesh.sites[i];
        let xy = [s.xy % mesh.grid.nx, s.xy / mesh.grid.nx];
        (s.layer, xy[1 - settings.axis], xy[settings.axis] * length)
    };
    let mut tied = vec![false; mesh.sites.len()];
    for port in ports {
        for &(i, _) in &port.injection {
            tied[i] = true;
        }
    }
    let barrels = mesh.edges.iter().filter(|e| mesh.sites[e.a].layer != mesh.sites[e.b].layer);
    for e in barrels.clone() {
        tied[e.a] = true;
        tied[e.b] = true;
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
        columns.insert(
            at(i),
            Column { site: Some(i), net: site.net, island: site.island, fill: site.fill, next_node: 0, tied: tied[i] },
        );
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
    let dw = h / width as f64;
    let neighbour = |col: &Column, key: Key| columns.get(&key).filter(|c| c.net == col.net && c.island == col.island);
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
    let position = |(layer, row, station): Key, w: usize, z: Slice| {
        let base = [mesh.grid.x0, mesh.grid.y0];
        let mut p = [0.0; 3];
        p[settings.axis] = base[settings.axis] + dl * station as f64 + 0.5 * h;
        p[1 - settings.axis] = base[1 - settings.axis] + h * row as f64 + (w as f64 + 0.5) * dw;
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
        for (z, &slice) in slices.iter().enumerate() {
            let dz = thickness * slice.fraction;
            for w in 0..width {
                let a = col.node(z * width + w);
                let p = position(key, w, slice);
                let mut connect = |to: &Column, at: Key, j: usize, k: usize, transverse: [f64; 2]| {
                    let b = to.node(k * width + j);
                    if a == b {
                        return Ok(()); // A physical contact plane is equipotential.
                    }
                    add(Filament::segment(a, b, p, position(at, j, slices[k]), transverse, mesh.rho))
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
    for e in barrels {
        add(Filament::new(mesh, *e, Slice::WHOLE, Slice::WHOLE))?;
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
