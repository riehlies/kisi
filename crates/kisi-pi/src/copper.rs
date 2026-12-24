//! The copper of one net on one layer as pieces, each rasterised for itself (AC grid, `pdn_ic`).
//!
//! What is one piece on the board is one piece in the grid, and pieces that a clearance separates stay separate,
//! whatever the cell size:
//! * Outlines (zone fills, tracks, pads, via rings) that touch or overlap are one piece – by geometry, not by cells.
//! * Two cells of a piece are joined by the copper on their common face (`pi::face_shares`, as in the DC solver), so a
//!   neck or a slanted edge narrower than a cell carries the width it has there; a cell belongs to several pieces
//!   when copper of several lies in it, with a node for each.
//!
//! Limit: two arms of the same piece in one cell (a slit narrower than the cell) share its node.

use crate::geom::{self, BBox, P};
use crate::pi::{face_shares, fill_fraction, Grid, SLIVER};
use std::collections::HashMap;

/// Outlines closer than this touch (mm): KiCad's fills of one net abut without overlap, its coordinates are nm.
const TOUCH: f64 = 0.002;
/// Side of the buckets for the edges (mm).
const BUCKET: f64 = 0.5;

/// Outlines that belong together (a fill, a track, a pad with its primitives, a ring), each even-odd, and a point in
/// their copper that must have a node (a pad's or a hole's centre).
pub(crate) struct Shape<'a> {
    pub polys: Vec<std::borrow::Cow<'a, [P]>>,
    pub at: Option<P>,
}

/// A piece on its part of the grid: cells `i0 … i0 + nx`, `j0 … j0 + ny`.
pub(crate) struct Piece {
    pub i0: usize,
    pub j0: usize,
    pub nx: usize,
    pub ny: usize,
    /// copper fraction per cell (0: no node)
    pub cu: Vec<f32>,
    /// copper on the faces to the next cell in x and in y (shares of the face)
    pub faces: [Vec<f32>; 2],
}

impl Piece {
    /// Index in `cu` of the grid's cell (i, j), if it lies on this piece's part of the grid.
    pub fn index(&self, i: usize, j: usize) -> Option<usize> {
        let (x, y) = (i.checked_sub(self.i0)?, j.checked_sub(self.j0)?);
        (x < self.nx && y < self.ny).then_some(y * self.nx + x)
    }
}

fn find(uf: &mut [usize], mut x: usize) -> usize {
    while uf[x] != x {
        uf[x] = uf[uf[x]];
        x = uf[x];
    }
    x
}

fn cross(a: P, b: P, c: P) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_seg(p: P, a: P, b: P) -> f64 {
    let d = geom::sub(b, a);
    let t = (geom::dot(geom::sub(p, a), d) / geom::dot(d, d).max(1e-18)).clamp(0.0, 1.0);
    geom::len(geom::sub(p, geom::lerp(a, b, t)))
}

/// Two edges that cross or come within `TOUCH`.
fn edges_touch(a: P, b: P, c: P, d: P) -> bool {
    let (p, q) = (cross(a, b, c), cross(a, b, d));
    let (r, s) = (cross(c, d, a), cross(c, d, b));
    (p * q < 0.0 && r * s < 0.0)
        || point_seg(a, c, d) <= TOUCH
        || point_seg(b, c, d) <= TOUCH
        || point_seg(c, a, b) <= TOUCH
        || point_seg(d, a, b) <= TOUCH
}

fn inside(p: P, poly: &[P]) -> bool {
    let mut on = false;
    for (k, a) in poly.iter().enumerate() {
        let b = poly[(k + 1) % poly.len()];
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]) {
            on = !on;
        }
    }
    on
}

/// The piece of every shape, numbered from 0: shapes whose copper touches are one.
pub(crate) fn pieces_of(shapes: &[Shape]) -> Vec<usize> {
    let mut uf: Vec<usize> = (0..shapes.len()).collect();
    let mut buckets: HashMap<(i64, i64), Vec<(usize, P, P)>> = HashMap::new();
    let b = |x: f64| (x / BUCKET).floor() as i64;
    for (i, s) in shapes.iter().enumerate() {
        for poly in &s.polys {
            for (k, &p) in poly.iter().enumerate() {
                let q = poly[(k + 1) % poly.len()];
                let (l, r) = if p[0] < q[0] { (p, q) } else { (q, p) };
                // column by column, the rows the edge passes there
                for bx in b(l[0] - TOUCH)..=b(r[0] + TOUCH) {
                    let y = |x: f64| {
                        let t = if r[0] - l[0] > 1e-12 { (x - l[0]) / (r[0] - l[0]) } else { 0.0 };
                        l[1] + t.clamp(0.0, 1.0) * (r[1] - l[1])
                    };
                    let (x0, x1) = (bx as f64 * BUCKET - TOUCH, (bx + 1) as f64 * BUCKET + TOUCH);
                    let (u, v) = if r[0] - l[0] > 1e-12 { (y(x0), y(x1)) } else { (l[1], r[1]) };
                    for by in b(u.min(v) - TOUCH)..=b(u.max(v) + TOUCH) {
                        let cell = buckets.entry((bx, by)).or_default();
                        for &(j, c, d) in cell.iter() {
                            let (x, y) = (find(&mut uf, i), find(&mut uf, j));
                            if x != y && edges_touch(p, q, c, d) {
                                uf[x.max(y)] = x.min(y);
                            }
                        }
                        cell.push((i, p, q));
                    }
                }
            }
        }
    }
    // one inside the other without an edge near: a point of the inner one tells
    let bbs: Vec<Vec<BBox>> = shapes.iter().map(|s| s.polys.iter().map(|p| BBox::of(p)).collect()).collect();
    for i in 0..shapes.len() {
        let Some(&p) = shapes[i].polys.first().and_then(|q| q.first()) else { continue };
        for j in (0..shapes.len()).filter(|&j| j != i) {
            for (poly, bb) in shapes[j].polys.iter().zip(&bbs[j]) {
                let within = p[0] > bb.min[0] && p[0] < bb.max[0] && p[1] > bb.min[1] && p[1] < bb.max[1];
                if within && find(&mut uf, i) != find(&mut uf, j) && inside(p, poly) {
                    let (x, y) = (find(&mut uf, i), find(&mut uf, j));
                    uf[x.max(y)] = x.min(y);
                }
            }
        }
    }
    let mut ids: HashMap<usize, usize> = HashMap::new();
    (0..shapes.len())
        .map(|i| {
            let r = find(&mut uf, i);
            let n = ids.len();
            *ids.entry(r).or_insert(n)
        })
        .collect()
}

/// Raster of the piece made of `shapes`.
pub(crate) fn raster(g: &Grid, shapes: &[&Shape]) -> Piece {
    let polys: Vec<&[P]> = shapes.iter().flat_map(|s| s.polys.iter().map(|p| &**p)).collect();
    let mut bb = BBox::empty();
    polys.iter().flat_map(|p| p.iter()).for_each(|&p| bb.add(p));
    shapes.iter().filter_map(|s| s.at).for_each(|p| bb.add(p));
    let on = |x: f64, o: f64, n: usize| (((x - o) / g.cell).floor().max(0.0) as usize).min(n - 1);
    let (i0, j0) = (on(bb.min[0], g.x0, g.nx), on(bb.min[1], g.y0, g.ny));
    let (nx, ny) = (on(bb.max[0], g.x0, g.nx) - i0 + 1, on(bb.max[1], g.y0, g.ny) - j0 + 1);
    let sub = Grid { x0: g.x0 + i0 as f64 * g.cell, y0: g.y0 + j0 as f64 * g.cell, cell: g.cell, nx, ny };
    let mut cu = vec![0f32; nx * ny];
    fill_fraction(&sub, &polys, 4, &mut cu);
    let mut faces = face_shares(&sub, &polys);
    for k in 0..nx * ny {
        for (side, d) in [(0, 1), (1, nx)] {
            // (what is below a thousandth of a face is rounding, no copper)
            if faces[side][k] > 1e-3 {
                for q in [k, k + d] {
                    cu[q] = cu[q].max(SLIVER);
                }
            } else {
                faces[side][k] = 0.0;
            }
        }
    }
    let p = Piece { i0, j0, nx, ny, cu, faces };
    let need: Vec<usize> =
        shapes.iter().filter_map(|s| s.at.and_then(|a| g.cell_of(a)).and_then(|(i, j)| p.index(i, j))).collect();
    let mut p = p;
    for k in need {
        p.cu[k] = p.cu[k].max(SLIVER);
    }
    p
}

/// A circle as an outline.
pub(crate) fn ring(at: P, r: f64) -> Vec<P> {
    (0..16)
        .map(|k| {
            let (s, c) = (k as f64 * std::f64::consts::PI / 8.0).sin_cos();
            [at[0] + r * c, at[1] + r * s]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Shape<'static> {
        Shape { polys: vec![vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]].into()], at: None }
    }

    #[test]
    fn touching_outlines_are_one_piece() {
        // abutting, overlapping, crossing without a vertex inside, nested; 50 µm apart; in a hole
        let s = [
            rect(0.0, 0.0, 1.0, 1.0),
            rect(1.0, 0.0, 2.0, 1.0),
            rect(0.4, -1.0, 0.6, 3.0),
            rect(1.4, 0.4, 1.5, 0.5),
            rect(2.05, 0.0, 3.0, 1.0),
        ];
        assert_eq!(pieces_of(&s), [0, 0, 0, 0, 1]);
        let frame = |gap: f64| Shape {
            // a square with a hole, slit as KiCad writes it
            polys: vec![vec![
                [0.0, 0.0],
                [10.0, 0.0],
                [10.0, 10.0],
                [0.0, 10.0],
                [0.0, 5.0],
                [4.0 - gap, 5.0],
                [4.0 - gap, 6.0 + gap],
                [6.0 + gap, 6.0 + gap],
                [6.0 + gap, 4.0 - gap],
                [4.0 - gap, 4.0 - gap],
                [4.0 - gap, 5.0],
                [0.0, 5.0],
            ]
            .into()],
            at: None,
        };
        assert_eq!(pieces_of(&[frame(0.1), rect(4.0, 4.0, 6.0, 6.0)]), [0, 1]);
        assert_eq!(pieces_of(&[frame(0.0), rect(4.0, 4.0, 6.0, 6.0)]), [0, 0]);
    }
}
