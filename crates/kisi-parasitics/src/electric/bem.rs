//! Export the interfaces of the electric mesh as an open-space FastCap/FasterCap list.

use super::{panel, Electrodes, Field, NONE};
use crate::external::JobFile;
use std::{collections::BTreeMap, fmt::Write};

pub(crate) struct Deck {
    pub files: Vec<JobFile>,
    pub conductor_order: Vec<usize>,
    pub conductor_panels: usize,
    pub dielectric_panels: usize,
}

#[derive(Clone, Copy, PartialEq)]
struct Medium {
    electrode: usize,
    er: u64,
}

impl Field {
    pub fn fastercap_layered(&self, electrodes: &Electrodes, scale: f64) -> Result<Deck, String> {
        let nc = self.columns.len();
        let medium = |v: usize| {
            let metal = self.metal[v];
            let electrode = if metal == NONE { NONE } else { electrodes.islands[metal] + 1 };
            let er = if self.columns[v % nc].stack { self.slabs[v / nc].material.er } else { 1.0 };
            Medium { electrode, er: er.to_bits() }
        };
        let mut conductors = BTreeMap::<(usize, u64), String>::new();
        let mut dielectrics = BTreeMap::<(usize, u64, u64, u64), String>::new();
        let (mut conductor_panels, mut dielectric_panels) = (0, 0);
        let mut error = None;
        // Every material object is padded with air; each interior face is visited once.
        self.faces(|face| {
            let Some(b) = face.b else { return };
            let (a, b) = (medium(face.a), medium(b));
            let (lo, hi) = (face.lo, face.hi);
            let axis = face.axis;
            match (a.electrode, b.electrode) {
                (NONE, NONE) if a.er != b.er => {
                    let group = dielectrics.entry((axis, lo[axis].to_bits(), a.er, b.er)).or_default();
                    panel(group, 1, axis, lo, hi, true, scale);
                    dielectric_panels += 1;
                }
                (NONE, id) | (id, NONE) if id != NONE => {
                    let high = a.electrode == id;
                    let er = if high { b.er } else { a.er };
                    let group = conductors.entry((id, er)).or_default();
                    panel(group, id, axis, lo, hi, high, scale);
                    conductor_panels += 1;
                }
                (i, j) if i != j => {
                    error = Some(format!(
                        "two raster electrodes share a face in the FasterCap deck; {}",
                        crate::mesh::FINER
                    ));
                }
                _ => {}
            }
        });
        if let Some(e) = error {
            return Err(e);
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
        for ((axis, plane, inside, outside), panels) in dielectrics {
            let path = format!("dielectric-{}.qui", files.len() + 1);
            let plane = f64::from_bits(plane);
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
