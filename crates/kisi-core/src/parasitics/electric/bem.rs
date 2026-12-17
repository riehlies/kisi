//! Export the interfaces of the electric mesh as an open-space FastCap/FasterCap list.

use super::{Electrodes, Field, NONE};
use crate::parasitics::external::JobFile;
use std::{collections::BTreeMap, fmt::Write};

pub(crate) struct Deck {
    pub files: Vec<JobFile>,
    pub conductor_order: Vec<usize>,
    pub conductor_panels: usize,
    pub dielectric_panels: usize,
}

#[derive(Clone, Copy)]
struct Medium {
    electrode: usize,
    er: u64,
}

fn append_panel(file: &mut String, id: usize, axis: usize, lo: [f64; 3], hi: [f64; 3], high: bool, scale: f64) {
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

impl Field {
    pub fn fastercap_layered(&self, electrodes: &Electrodes, scale: f64) -> Result<Deck, String> {
        let size = self.size();
        let medium = |p: [usize; 3]| {
            let [x, y, z] = p;
            let metal = self.metal[self.index(p)];
            let electrode = if metal == NONE { NONE } else { electrodes.islands[metal] + 1 };
            let er = if self.media(x, y, 1) == 1 { self.slabs[z].material.er } else { 1.0 };
            Medium { electrode, er: er.to_bits() }
        };
        let limits = |[x, y, z]: [usize; 3]| {
            [
                [self.xy[0].edges[x], self.xy[1].edges[y], self.slabs[z].start],
                [self.xy[0].edges[x + 1], self.xy[1].edges[y + 1], self.slabs[z].start + self.slabs[z].height],
            ]
        };
        let mut conductors = BTreeMap::<(usize, u64), String>::new();
        let mut dielectrics = BTreeMap::<(usize, usize, u64, u64), String>::new();
        let (mut conductor_panels, mut dielectric_panels) = (0, 0);
        // Every material object is padded with air; each interior face is visited once.
        for z in 0..size[2] {
            for y in 0..size[1] {
                for x in 0..size[0] {
                    let p = [x, y, z];
                    let a = medium(p);
                    for axis in 0..3 {
                        let face = p[axis] + 1;
                        if face == size[axis] {
                            continue;
                        }
                        let mut q = p;
                        q[axis] = face;
                        let b = medium(q);
                        let [mut lo, hi] = limits(p);
                        lo[axis] = hi[axis];
                        match (a.electrode, b.electrode) {
                            (NONE, NONE) if a.er != b.er => {
                                let group = dielectrics.entry((axis, face, a.er, b.er)).or_default();
                                append_panel(group, 1, axis, lo, hi, true, scale);
                                dielectric_panels += 1;
                            }
                            (NONE, id) | (id, NONE) if id != NONE => {
                                let high = a.electrode == id;
                                let er = if high { b.er } else { a.er };
                                let group = conductors.entry((id, er)).or_default();
                                append_panel(group, id, axis, lo, hi, high, scale);
                                conductor_panels += 1;
                            }
                            (i, j) if i != j => {
                                return Err(
                                    "two raster electrodes share a face in the FasterCap deck; reduce --cell-mm".into(),
                                );
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        if conductors.is_empty() {
            return Err("layered FasterCap export needs at least one resolved conductor".into());
        }
        let mut files = Vec::new();
        let mut list = format!("* Kisi layered capacitance reference, {scale:e} input units per millimetre\n");
        let mut conductor_order = Vec::new();
        let mut groups = conductors.into_iter().peekable();
        while let Some(((id, er), panels)) = groups.next() {
            if conductor_order.last() != Some(&id) {
                conductor_order.push(id);
            }
            let path = format!("conductor-{}.qui", files.len() + 1);
            let more = if groups.peek().is_some_and(|((next, _), _)| *next == id) { " +" } else { "" };
            writeln!(list, "C {path} {} 0 0 0{more}", f64::from_bits(er)).unwrap();
            files.push(JobFile { path, content: format!("0 Kisi electrode {id}\n{panels}") });
        }
        for ((axis, face, inside, outside), panels) in dielectrics {
            let path = format!("dielectric-{}.qui", files.len() + 1);
            let plane = if axis == 2 { self.slabs[face].start } else { self.xy[axis].edges[face] };
            let mut reference = [0.0; 3];
            reference[axis] = (plane + 1.0) * scale;
            let [x, y, z] = reference;
            writeln!(
                list,
                "D {path} {} {} 0 0 0 {x:.12e} {y:.12e} {z:.12e}",
                f64::from_bits(outside),
                f64::from_bits(inside)
            )
            .unwrap();
            files.push(JobFile { path, content: format!("0 Kisi dielectric interface\n{panels}") });
        }
        files.insert(0, JobFile { path: "stackup.lst".into(), content: list });
        Ok(Deck { files, conductor_order, conductor_panels, dielectric_panels })
    }
}
