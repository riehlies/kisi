//! 3D FDTD (Yee scheme) for via transitions and small cut-outs of a PCB.
//!
//! A case (`Case`, JSON) describes a box: dielectric layers of the board, dielectric blocks (solder
//! mask, part bodies), copper sheets (traces, planes with round or slot-shaped antipads, pads,
//! polygon copper such as zone fills cut out of a board) of zero thickness or with their
//! thickness `t`, vias as solid cylinders and lumped ports. The mesh is rectilinear and
//! non-uniform (`make_mesh`). Dielectric loss is a conductivity fixed at `f_loss`.
//!
//! * Metal: conformal (Dey–Mittra) on round boundaries – the H update of every face that touches a
//!   partially free edge uses the free edge lengths and an effective face area – or staircased
//!   (`"conformal": false`, as openEMS). Thick copper is metal between its two faces; its side
//!   walls are treated like any other boundary (conformal on round and polygon edges).
//! * Time step: a fraction (`courant`) of the Courant limit of the smallest cells. With conformal
//!   faces a Gershgorin bound and then the largest eigenvalue of the update (power iteration)
//!   lower it where the shrunken faces need it.
//! * Boundary: convolutional PML (Roden & Gedney, CFS) in `pml_cells` cells outside the domain;
//!   whatever touches the domain boundary continues through it (infinite planes). A matched loss
//!   in the PML (`pml_loss`) keeps it stable where metal continues through it. Options: a first-order
//!   absorbing boundary on the domain faces (`"mur"`, a matched resistive sheet) and PEC.
//! * Every port is excited in turn with a Gaussian pulse up to `fmax`; voltages and currents at
//!   the ports give the S-parameters.
//!
//! Before a run, `Case::validate` checks a case (the command line and the WebAssembly interface
//! call it). Environment variables for debugging: `KISI_FDTD_DEBUG` prints the time-step guard and
//! the stability number, `KISI_FDTD_MAXLOC=N` the largest |E| and |H| per component and where they
//! are every N steps (where a run that grows starts to grow).
//!
//! Validation: `validation/vias.md` (every reference case also in openEMS and CST; the analytic cavity,
//! the lumped R–L–C, thick copper, the boundaries' stability and the operator's symmetry in the unit
//! tests below).

use serde::{Deserialize, Serialize};

pub const C0: f64 = 299_792_458.0;
pub const MU0: f64 = 4e-7 * std::f64::consts::PI;
pub const EPS0: f64 = 1.0 / (MU0 * C0 * C0);

// --- case --------------------------------------------------------------------------------

/// Dielectric slab between z0 and z1 (mm), inside `Case::board`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Layer {
    pub z0: f64,
    pub z1: f64,
    pub er: f64,
    #[serde(default)]
    pub tand: f64,
}

/// Copper at height z: a rectangle with holes (antipads). A hole is a circle [cx, cy, r] or a slot
/// [x0, y0, x1, y1, r] (all points within r of the segment).
///
/// `polys` (optional): polygon copper, e.g. a zone fill taken from a board. The rings
/// [[x, y], …] combine by the even-odd rule (outlines and their holes, or one fractured
/// outline as KiCad stores fills); the sheet is metal inside `rect` where the rings say so,
/// minus `holes`. Polygon edges are treated conformally like the round boundaries, and add no
/// mesh lines of their own (`MeshSpec::refine` can ask for fine cells).
///
/// `t` (optional, mm): the copper's thickness; the sheet is metal from z − t/2 to z + t/2, its
/// holes cut through all of it, and via pads at this height (`Via::pads`) take the largest
/// thickness of the sheets there. The mesh puts lines on both faces, with cells no larger than
/// t between them (a thin `t` makes thin cells and a short time step). Ports and lumped elements
/// end on the faces, not inside the copper (`Case::validate`), and the dielectric beside the
/// copper between its faces is whatever layer or block covers that height. 0 (default): a sheet
/// of zero thickness.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Sheet {
    pub z: f64,
    pub rect: [f64; 4],
    #[serde(default, skip_serializing_if = "is_zero")]
    pub t: f64,
    #[serde(default)]
    pub holes: Vec<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub polys: Vec<Vec<[f64; 2]>>,
}
fn is_zero(x: &f64) -> bool {
    *x == 0.0
}

/// A dielectric block (solder mask, a part body, a resin-filled gap): εr and tanδ from z0 to z1
/// (mm) inside `rect` [x0, y0, x1, y1] and, with `polys`, inside the even-odd rings as for
/// `Sheet::polys`. A block takes the place of the layers there, also outside `Case::board`; where
/// blocks overlap, the first in the list counts. The mesh puts lines on its two faces in z with the
/// cell `cell` (mm) there; 0: the smaller of `dfine` and its height. Its outline adds no lines.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    pub z0: f64,
    pub z1: f64,
    pub er: f64,
    #[serde(default)]
    pub tand: f64,
    pub rect: [f64; 4],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub polys: Vec<Vec<[f64; 2]>>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cell: f64,
}

/// segment and radius of a hole
fn hole_seg(h: &[f64]) -> (f64, f64, f64, f64, f64) {
    if h.len() >= 5 {
        (h[0], h[1], h[2], h[3], h[4])
    } else {
        (h[0], h[1], h[0], h[1], h[2])
    }
}

/// distance from (x, y) to the segment (x0, y0)–(x1, y1)
fn seg_dist(x: f64, y: f64, x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 { (((x - x0) * dx + (y - y0) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (x - x0 - t * dx).hypot(y - y0 - t * dy)
}

/// Solid cylinder along z (via barrel); `pads`: circular pads (radius) at these heights.
/// `outer`: metal outside the radius instead (a cylindrical wall, for cavity tests).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Via {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    pub z0: f64,
    pub z1: f64,
    #[serde(default)]
    pub pad_r: f64,
    #[serde(default)]
    pub pads: Vec<f64>,
    #[serde(default)]
    pub outer: bool,
    /// cell size near this via (mm); default the case's `dfine` (stitching vias can be coarser)
    #[serde(default)]
    pub dmesh: f64,
}

/// Lumped port along z at x, over y0..y1, from z0 (reference) to z1 (signal) – across a trace
/// that runs along x. With `x1`: at y = y0, over x..x1, across a trace that runs along y.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Port {
    pub x: f64,
    pub y0: f64,
    pub y1: f64,
    pub z0: f64,
    pub z1: f64,
    #[serde(default = "r50")]
    pub r: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x1: Option<f64>,
}
fn r50() -> f64 {
    50.0
}

/// Lumped series R–L–C along z at x over y0..y1 between z0 and z1 (a capacitor with its ESR and
/// ESL, a resistor, a short). `l` = 0: no inductance, `c` = 0: no capacitor (a short in series).
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Lumped {
    pub x: f64,
    pub y0: f64,
    pub y1: f64,
    pub z0: f64,
    pub z1: f64,
    #[serde(default)]
    pub r: f64,
    #[serde(default)]
    pub l: f64,
    #[serde(default)]
    pub c: f64,
}

/// Field monitor: the plane normal to `axis` ("x", "y" or "z") nearest to `pos` (mm); the DFT of
/// the E components `comps` (0 = x, 1 = y, 2 = z) at `freqs`.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Monitor {
    pub axis: String,
    pub pos: f64,
    pub freqs: Vec<f64>,
    #[serde(default = "all_comps")]
    pub comps: Vec<usize>,
}
fn all_comps() -> Vec<usize> {
    vec![0, 1, 2]
}

/// DFT of one E component in a monitor plane, per volt of the incident wave at the excited port
/// (V/m per V): values on the mesh nodes u × v (row-major, v fastest), u, v the in-plane axes.
#[derive(Debug, Clone, Serialize)]
pub struct FieldPlane {
    pub axis: String,
    pub pos: f64,
    pub freq: f64,
    pub comp: usize,
    pub u: Vec<f64>,
    pub v: Vec<f64>,
    pub re: Vec<f32>,
    pub im: Vec<f32>,
}

/// Volume field output for the 3D field view of `kisi-advanced.html` (`docs/research/fdtd-field-view.md`,
/// `docs/reference.md` "Field views"): a running DFT of all six field components at `freqs` on every
/// `stride`-th mesh line of the domain (the PML left out), sampled every `every` time steps.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VolumeSpec {
    pub freqs: Vec<f64>,
    #[serde(default = "one")]
    pub stride: usize,
    /// sampling interval in time steps; 0: automatic, six samples per period of `fmax` (the
    /// excitation has no content above about 1.5·fmax, so the sampled DFT does not alias)
    #[serde(default)]
    pub every: usize,
}

/// Result of `simulate_volume`: phasors (peak values) for 1 W incident at the excited port, on the
/// sampled mesh nodes (i, j, k; k fastest) with the Yee offsets of each component: Ex at
/// (x_i+½, y_j, z_k), Ey (x_i, y_j+½, z_k), Ez (x_i, y_j, z_k+½), Hx (x_i, y_j+½, z_k+½),
/// Hy (x_i+½, y_j, z_k+½), Hz (x_i+½, y_j+½, z_k), "+½" meaning the next line of the full mesh.
/// E and H refer to the same instant (H's half step is in its DFT kernel).
#[derive(Debug, Clone)]
pub struct VolumeField {
    pub freqs: Vec<f64>,
    pub every: usize,
    pub stride: usize,
    pub dt: f64,
    /// mesh lines of the sampled nodes and the following line of the full mesh (mm)
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub z: Vec<f64>,
    pub x1: Vec<f64>,
    pub y1: Vec<f64>,
    pub z1: Vec<f64>,
    /// [freq · 6 + comp] (Ex, Ey, Ez, Hx, Hy, Hz), V/m and A/m
    pub re: Vec<Vec<f32>>,
    pub im: Vec<Vec<f32>>,
    /// per E edge: free fraction (0 metal … 255 free), relative permittivity, conductivity (S/m)
    pub free: [Vec<u8>; 3],
    pub epsr: [Vec<f32>; 3],
    pub sigma: [Vec<f32>; 3],
}

impl VolumeField {
    /// One binary blob: a JSON header (u32 length first) and the arrays it lists, each at an
    /// offset that is a multiple of 4 (little endian).
    pub fn to_bytes(&self, extra: serde_json::Value) -> Vec<u8> {
        let n = self.x.len() * self.y.len() * self.z.len();
        let mut arrays = Vec::new();
        let mut off = 0usize;
        let mut add = |name: String, dtype: &str, bytes: usize| {
            arrays.push(serde_json::json!({ "name": name, "dtype": dtype, "offset": off, "len": n }));
            off += bytes.div_ceil(4) * 4;
        };
        let comps = ["Ex", "Ey", "Ez", "Hx", "Hy", "Hz"];
        for q in 0..self.re.len() {
            add(format!("{}_{}_re", comps[q % 6], q / 6), "f32", 4 * n);
            add(format!("{}_{}_im", comps[q % 6], q / 6), "f32", 4 * n);
        }
        for a in 0..3 {
            add(format!("free{a}"), "u8", n);
        }
        for a in 0..3 {
            add(format!("epsr{a}"), "f32", 4 * n);
        }
        for a in 0..3 {
            add(format!("sigma{a}"), "f32", 4 * n);
        }
        let head = serde_json::json!({
            "freqs": self.freqs, "every": self.every, "stride": self.stride, "dt": self.dt,
            "x": self.x, "y": self.y, "z": self.z, "x1": self.x1, "y1": self.y1, "z1": self.z1,
            "arrays": arrays, "extra": extra,
        })
        .to_string();
        let hl = head.len().div_ceil(4) * 4;
        let mut out = Vec::with_capacity(4 + hl + off);
        out.extend_from_slice(&(hl as u32).to_le_bytes());
        out.extend_from_slice(head.as_bytes());
        out.resize(4 + hl, b' ');
        let pad = |o: &mut Vec<u8>| o.resize(o.len().div_ceil(4) * 4, 0);
        for q in 0..self.re.len() {
            for v in [&self.re[q], &self.im[q]] {
                v.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes()));
            }
        }
        for a in 0..3 {
            out.extend_from_slice(&self.free[a]);
            pad(&mut out);
        }
        for v in self.epsr.iter().chain(self.sigma.iter()) {
            v.iter().for_each(|x| out.extend_from_slice(&x.to_le_bytes()));
        }
        out
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MeshSpec {
    /// largest cell (mm); default λ/20 in the densest dielectric at fmax
    #[serde(default)]
    pub dmax: f64,
    /// cell at metal edges, vias and ports (mm)
    pub dfine: f64,
    #[serde(default = "ratio")]
    pub ratio: f64,
    /// thirds rule at the long edges of traces (lines Δ/3 inside, 2Δ/3 outside)
    #[serde(default)]
    pub thirds: bool,
    /// boxes [x0, y0, x1, y1, cell] (mm) with mesh lines at most `cell` apart in x over x0..x1
    /// and in y over y0..y1 (diagonal traces, polygon antipads)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refine: Vec<[f64; 5]>,
}
fn ratio() -> f64 {
    1.4
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Case {
    pub name: String,
    /// simulation box [x0, y0, z0, x1, y1, z1] (mm)
    pub domain: [f64; 6],
    /// extent of the dielectric layers [x0, y0, x1, y1] (mm)
    pub board: [f64; 4],
    pub layers: Vec<Layer>,
    #[serde(default)]
    pub sheets: Vec<Sheet>,
    #[serde(default)]
    pub vias: Vec<Via>,
    /// dielectric blocks over the layers (`Block`)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocks: Vec<Block>,
    pub ports: Vec<Port>,
    #[serde(default)]
    pub lumped: Vec<Lumped>,
    /// field monitors, recorded during the first excitation only
    #[serde(default)]
    pub monitors: Vec<Monitor>,
    pub fmax: f64,
    /// frequency where tanδ gives the conductivity (Hz); default fmax/2
    #[serde(default)]
    pub f_loss: f64,
    pub mesh: MeshSpec,
    /// stop when the field energy fell this far below its maximum (dB)
    #[serde(default = "end_db")]
    pub end_db: f64,
    #[serde(default = "max_steps")]
    pub max_steps: usize,
    /// ports to excite (default: all)
    #[serde(default)]
    pub excite: Option<Vec<usize>>,
    /// frequency points of the result
    #[serde(default = "nf")]
    pub nf: usize,
    /// threads for the field updates (native; 1 in the browser)
    #[serde(default = "one")]
    pub threads: usize,
    /// outer boundary: "pml" (convolutional PML in `pml_cells` cells outside the domain), "mur"
    /// (a first-order absorbing boundary on the domain faces: each face a resistive sheet matched
    /// to the medium there, E_t = η·H_t × n; the name is kept from Mur's condition it replaced) or
    /// "pec"
    #[serde(default = "pml")]
    pub boundary: String,
    #[serde(default = "pml_cells")]
    pub pml_cells: usize,
    /// loss in the PML that keeps it stable where metal continues through it (`PmlLoss`): its σ as a
    /// fraction of the stretching's σ; 0: none (the plain CPML)
    #[serde(default = "pml_loss")]
    pub pml_loss: f64,
    /// conformal metal (Dey–Mittra) on round vias, pads and antipads; false: staircase
    #[serde(default = "yes")]
    pub conformal: bool,
    /// fraction of the Courant limit for the time step (default 0.95 conformal, 0.99 staircase)
    #[serde(default)]
    pub courant: f64,
    /// conformal treatment also for polygon edges (default); false: polygons staircased
    #[serde(default = "yes")]
    pub conformal_polys: bool,
}
fn one() -> usize {
    1
}
fn yes() -> bool {
    true
}
fn pml() -> String {
    "pml".into()
}
fn pml_cells() -> usize {
    8
}
fn pml_loss() -> f64 {
    0.1
}
fn end_db() -> f64 {
    -50.0
}
fn max_steps() -> usize {
    400_000
}
fn nf() -> usize {
    201
}

impl Case {
    /// Checks of the input before a run: sizes and materials in range, a known boundary, and ports
    /// and lumped elements that do not end inside thick copper (they belong on its faces).
    pub fn validate(&self) -> std::result::Result<(), String> {
        let d = &self.domain;
        if !(d[0] < d[3] && d[1] < d[4] && d[2] < d[5]) {
            return Err(format!("domain {d:?}: x0 < x1, y0 < y1, z0 < z1 needed"));
        }
        if !(self.mesh.dfine > 0.0 && self.fmax > 0.0) {
            return Err("mesh.dfine and fmax must be positive".into());
        }
        if !["pml", "mur", "pec"].contains(&self.boundary.as_str()) {
            return Err(format!("boundary \"{}\": \"pml\", \"mur\" or \"pec\"", self.boundary));
        }
        if !(self.pml_loss.is_finite() && (0.0..=1.0).contains(&self.pml_loss)) {
            return Err(format!("pml_loss {}: between 0 and 1", self.pml_loss));
        }
        let rect_ok = |r: &[f64; 4]| r.iter().all(|v| v.is_finite()) && r[0] <= r[2] && r[1] <= r[3];
        let rings_ok = |p: &[Vec<[f64; 2]>]| {
            p.iter().all(|r| r.len() >= 3 && r.iter().all(|q| q[0].is_finite() && q[1].is_finite()))
        };
        for (i, sh) in self.sheets.iter().enumerate() {
            if !(sh.t.is_finite() && sh.t >= 0.0 && sh.t < d[5] - d[2]) {
                return Err(format!(
                    "sheet {i}: thickness t {} (mm) must be 0 or positive and below the domain height",
                    sh.t
                ));
            }
            if !rect_ok(&sh.rect) || !rings_ok(&sh.polys) {
                return Err(format!(
                    "sheet {i}: rect [x0, y0, x1, y1] with x0 <= x1, y0 <= y1 and rings of 3 or more points"
                ));
            }
        }
        for (i, b) in self.blocks.iter().enumerate() {
            if !(b.z0.is_finite() && b.z1.is_finite() && b.z0 < b.z1) {
                return Err(format!("block {i}: z0 {} < z1 {} needed", b.z0, b.z1));
            }
            if !(b.er.is_finite() && b.er >= 1.0 && b.tand.is_finite() && b.tand >= 0.0) {
                return Err(format!("block {i}: er {} (>= 1) and tand {} (>= 0)", b.er, b.tand));
            }
            if !(b.cell.is_finite() && b.cell >= 0.0) || !rect_ok(&b.rect) || !rings_ok(&b.polys) {
                return Err(format!("block {i}: cell >= 0, rect [x0, y0, x1, y1] and rings of 3 or more points"));
            }
        }
        if self.ports.is_empty() {
            return Err("no ports".into());
        }
        if self.sheets.iter().any(|s| s.t > 0.0) {
            // ports and lumped elements run along z between two conductors: no point strictly
            // between their ends may lie in copper
            let geo = Geo::new(self);
            let mut cols: Vec<(String, f64, f64, f64, f64)> = Vec::new();
            for (i, p) in self.ports.iter().enumerate() {
                let (xa, xb, ya, yb) = match p.x1 {
                    None => (p.x, p.x, p.y0, p.y1),
                    Some(x1) => (p.x.min(x1), p.x.max(x1), p.y0, p.y0),
                };
                for k in 0..5 {
                    let f = k as f64 / 4.0;
                    cols.push((format!("port {i}"), xa + f * (xb - xa), ya + f * (yb - ya), p.z0, p.z1));
                }
            }
            for (i, l) in self.lumped.iter().enumerate() {
                for k in 0..5 {
                    let f = k as f64 / 4.0;
                    cols.push((format!("lumped element {i}"), l.x, l.y0 + f * (l.y1 - l.y0), l.z0, l.z1));
                }
            }
            for (what, x, y, za, zb) in cols {
                let (z0, z1) = (za.min(zb), za.max(zb));
                for k in 1..32 {
                    let z = z0 + (z1 - z0) * k as f64 / 32.0;
                    if geo.metal(x, y, z) {
                        return Err(format!(
                            "{what} at ({x}, {y}) runs through copper at z = {z:.4} mm: with thick copper its ends z0, z1 go on the copper faces (z ± t/2)"
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

// --- mesh --------------------------------------------------------------------------------

/// Mesh lines in mm, sorted.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mesh {
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub z: Vec<f64>,
}

/// Lines between fixed lines (position, cell size there, soft), growing by `ratio` towards the
/// middle of each gap, at most `dmax`. Hard lines closer than 0.6 × their smaller cell size merge
/// (to their mean; equal values keep the exact value). Soft lines (circle extremes with conformal
/// metal: they only ask for fine cells there) go into any line within 0.9 cells and take its
/// position. A remainder of at least half a cell becomes a cell of its own and the gap is
/// rescaled, so no sliver cell sets the time step.
fn grade(fixed: &mut [(f64, f64, bool)], dmax: f64, ratio: f64) -> Vec<f64> {
    fixed.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (lo, hi) = (fixed[0].0, fixed[fixed.len() - 1].0);
    // group: (first, last, sum of hard, count of hard, sum of soft, count of soft, cell)
    let mut groups: Vec<(f64, f64, f64, usize, f64, usize, f64)> = Vec::new();
    for &(x, cell, soft) in fixed.iter() {
        let join = match groups.last() {
            Some(g) => {
                let thr = if soft || g.3 == 0 { 0.9 } else { 0.6 } * g.6.min(cell);
                x - g.0 < thr
            }
            None => false,
        };
        if join {
            let g = groups.last_mut().unwrap();
            g.1 = x;
            if soft {
                g.4 += x;
                g.5 += 1;
            } else {
                g.2 += x;
                g.3 += 1;
            }
            g.6 = g.6.min(cell);
        } else if soft {
            groups.push((x, x, 0.0, 0, x, 1, cell));
        } else {
            groups.push((x, x, x, 1, 0.0, 0, cell));
        }
    }
    let n = groups.len();
    let f: Vec<(f64, f64)> = groups
        .iter()
        .enumerate()
        .map(|(i, g)| {
            let v = if i == 0 {
                lo
            } else if i == n - 1 {
                hi
            } else if g.3 > 0 {
                // hard lines decide; a cluster of equal values keeps the exact value
                let m = g.2 / g.3 as f64;
                let first_hard =
                    fixed.iter().find(|x| !x.2 && x.0 >= g.0 - 1e-12 && x.0 <= g.1 + 1e-12).map(|x| x.0).unwrap_or(m);
                if (m - first_hard).abs() < 1e-9 {
                    first_hard
                } else {
                    m
                }
            } else {
                g.4 / g.5 as f64
            };
            (v, g.6)
        })
        .collect();
    let mut out = vec![f[0].0];
    for w in f.windows(2) {
        let (a, b) = (w[0].0, w[1].0);
        let len = b - a;
        if len <= 1e-12 {
            continue;
        }
        let (mut sl, mut sr) = (w[0].1.min(dmax), w[1].1.min(dmax));
        let (mut left, mut right) = (Vec::new(), Vec::new());
        let mut covered = 0.0;
        while covered + sl.min(sr) < len {
            if sl <= sr {
                left.push(sl);
                covered += sl;
                sl = (sl * ratio).min(dmax);
            } else {
                right.push(sr);
                covered += sr;
                sr = (sr * ratio).min(dmax);
            }
        }
        let rem = len - covered;
        let mut cells: Vec<f64> = left;
        if rem > 0.5 * sl.min(sr) || cells.len() + right.len() == 0 {
            // a full cell instead of the sliver; the rescaling below shrinks all cells evenly
            cells.push(if cells.len() + right.len() == 0 { rem } else { sl.min(sr) });
        }
        cells.extend(right.iter().rev());
        let sum: f64 = cells.iter().sum();
        let mut x = a;
        for c in &cells[..cells.len() - 1] {
            x += c * len / sum;
            out.push(x);
        }
        out.push(b);
    }
    // Clusters of nearby features (board cut-outs: trace edges with the thirds rule, polygon
    // refinement, pads) can still leave a sliver between two merged groups, and one sliver sets
    // the time step of the whole run. Lines closer than 0.7 × the finest requested cell merge
    // (the references have no cell below 0.84 · dfine, so they are unchanged).
    let min_gap = 0.7 * fixed.iter().map(|x| x.1).fold(f64::INFINITY, f64::min);
    let mut i = 1;
    while i < out.len() {
        if out[i] - out[i - 1] < min_gap && out.len() > 2 {
            if i == out.len() - 1 {
                out.remove(i - 1);
            } else if i == 1 {
                out.remove(i);
            } else {
                out[i - 1] = 0.5 * (out[i - 1] + out[i]);
                out.remove(i);
            }
        } else {
            i += 1;
        }
    }
    out
}

pub fn make_mesh(c: &Case) -> Mesh {
    let d = &c.domain;
    let er_max = c.layers.iter().map(|l| l.er).fold(1.0, f64::max);
    let dmax = if c.mesh.dmax > 0.0 { c.mesh.dmax } else { C0 / c.fmax / er_max.sqrt() / 20.0 * 1e3 };
    let fine = c.mesh.dfine;
    let mut fx: Vec<(f64, f64, bool)> =
        vec![(d[0], dmax, false), (d[3], dmax, false), (c.board[0], fine, false), (c.board[2], fine, false)];
    let mut fy: Vec<(f64, f64, bool)> =
        vec![(d[1], dmax, false), (d[4], dmax, false), (c.board[1], fine, false), (c.board[3], fine, false)];
    let mut fz: Vec<(f64, f64, bool)> = vec![(d[2], dmax, false), (d[5], dmax, false)];
    for l in &c.layers {
        fz.push((l.z0, fine, false));
        fz.push((l.z1, fine, false));
    }
    let on_board_edge = |v: f64, lo: f64, hi: f64| (v - lo).abs() < 1e-9 || (v - hi).abs() < 1e-9;
    for b in &c.blocks {
        let cell = if b.cell > 0.0 { b.cell } else { fine.min(b.z1 - b.z0) };
        fz.push((b.z0, cell, false));
        fz.push((b.z1, cell, false));
    }
    for s in &c.sheets {
        if s.t > 0.0 {
            // thick copper: lines on its two faces (cell no larger than the thickness, so they stay apart)
            fz.push((s.z - s.t / 2.0, fine.min(s.t), false));
            fz.push((s.z + s.t / 2.0, fine.min(s.t), false));
        } else {
            fz.push((s.z, fine, false));
        }
        // polygon copper adds no lines of its own (its rect is only a bounding box)
        let along_y = s.rect[3] - s.rect[1] > s.rect[2] - s.rect[0]
            && !on_board_edge(s.rect[0], c.board[0], c.board[2])
            && !on_board_edge(s.rect[2], c.board[0], c.board[2]);
        if !s.polys.is_empty() {
        } else if c.mesh.thirds && along_y {
            // a trace along y: the thirds rule on its long edges in x
            fy.push((s.rect[1], fine, false));
            fy.push((s.rect[3], fine, false));
            fx.push((s.rect[0] + fine / 3.0, fine, false));
            fx.push((s.rect[0] - 2.0 * fine / 3.0, fine, false));
            fx.push((s.rect[2] - fine / 3.0, fine, false));
            fx.push((s.rect[2] + 2.0 * fine / 3.0, fine, false));
        } else if c.mesh.thirds
            && !on_board_edge(s.rect[1], c.board[1], c.board[3])
            && !on_board_edge(s.rect[3], c.board[1], c.board[3])
        {
            // thirds rule on the long edges (the traces run along x): a line Δ/3 inside and 2Δ/3
            // outside the edge, so the staircased strip has its true electrical width
            fx.push((s.rect[0], fine, false));
            fx.push((s.rect[2], fine, false));
            fy.push((s.rect[1] + fine / 3.0, fine, false));
            fy.push((s.rect[1] - 2.0 * fine / 3.0, fine, false));
            fy.push((s.rect[3] - fine / 3.0, fine, false));
            fy.push((s.rect[3] + 2.0 * fine / 3.0, fine, false));
        } else {
            fx.push((s.rect[0], fine, false));
            fx.push((s.rect[2], fine, false));
            fy.push((s.rect[1], fine, false));
            fy.push((s.rect[3], fine, false));
        }
        for h in &s.holes {
            let (x0, y0, x1, y1, r) = hole_seg(h);
            for dd in [-r, 0.0, r] {
                let soft = c.conformal && dd != 0.0;
                fx.push((x0 + dd, fine, soft));
                fy.push((y0 + dd, fine, soft));
                fx.push((x1 + dd, fine, soft));
                fy.push((y1 + dd, fine, soft));
            }
        }
    }
    for v in &c.vias {
        let cell = if v.dmesh > 0.0 { v.dmesh } else { fine };
        // conformal: the circle needs no lines of its own, only its centre
        let offs: &[f64] = if c.conformal && v.dmesh > 0.0 { &[0.0] } else { &[0.0, -1.0, 1.0, -2.0, 2.0] };
        for &k in offs {
            let dd = match k as i32 {
                -1 => -v.r,
                1 => v.r,
                -2 => -v.pad_r,
                2 => v.pad_r,
                _ => 0.0,
            };
            let soft = c.conformal && dd != 0.0;
            fx.push((v.x + dd, cell, soft));
            fy.push((v.y + dd, cell, soft));
        }
        fz.push((v.z0, fine, false));
        fz.push((v.z1, fine, false));
    }
    for p in &c.ports {
        match p.x1 {
            None => {
                fx.push((p.x, fine, false));
                if !c.mesh.thirds {
                    fy.push((p.y0, fine, false));
                    fy.push((p.y1, fine, false));
                }
            }
            Some(x1) => {
                fy.push((p.y0, fine, false));
                if !c.mesh.thirds {
                    fx.push((p.x, fine, false));
                    fx.push((x1, fine, false));
                }
            }
        }
        fz.push((p.z0, fine, false));
        fz.push((p.z1, fine, false));
    }
    // refinement boxes: soft lines every `cell` (they give way to the geometry's own lines)
    for r in &c.mesh.refine {
        let cell = r[4].max(1e-3);
        for (v, lo, hi) in [(&mut fx, r[0], r[2]), (&mut fy, r[1], r[3])] {
            let n = ((hi - lo) / cell).ceil().max(1.0) as usize;
            for k in 0..=n {
                v.push((lo + (hi - lo) * k as f64 / n as f64, cell, true));
            }
        }
    }
    let clip = |v: &mut Vec<(f64, f64, bool)>, lo: f64, hi: f64| v.retain(|x| x.0 >= lo - 1e-9 && x.0 <= hi + 1e-9);
    clip(&mut fx, d[0], d[3]);
    clip(&mut fy, d[1], d[4]);
    clip(&mut fz, d[2], d[5]);
    let mut m = Mesh {
        x: grade(&mut fx, dmax, c.mesh.ratio),
        y: grade(&mut fy, dmax, c.mesh.ratio),
        z: grade(&mut fz, dmax, c.mesh.ratio),
    };
    if c.boundary == "pml" {
        // PML cells outside the domain, as wide as the outermost cell
        for v in [&mut m.x, &mut m.y, &mut m.z] {
            let (d0, d1) = (v[1] - v[0], v[v.len() - 1] - v[v.len() - 2]);
            let (a, b) = (v[0], v[v.len() - 1]);
            let mut lo: Vec<f64> = (1..=c.pml_cells).rev().map(|k| a - k as f64 * d0).collect();
            lo.extend(v.iter());
            lo.extend((1..=c.pml_cells).map(|k| b + k as f64 * d1));
            *v = lo;
        }
    }
    m
}

// --- simulation --------------------------------------------------------------------------

struct Grid {
    nx: usize,
    ny: usize,
    nz: usize,
    // primary spacings (m), length n-1, and dual spacings (m), length n (ends: half cells)
    dx: Vec<f64>,
    dy: Vec<f64>,
    dz: Vec<f64>,
    dxd: Vec<f64>,
    dyd: Vec<f64>,
    dzd: Vec<f64>,
}

impl Grid {
    fn new(m: &Mesh) -> Self {
        let prim = |v: &[f64]| v.windows(2).map(|w| (w[1] - w[0]) * 1e-3).collect::<Vec<f64>>();
        let dual = |p: &[f64]| {
            let n = p.len() + 1;
            (0..n)
                .map(|i| {
                    let a = if i > 0 { p[i - 1] } else { 0.0 };
                    let b = if i < p.len() { p[i] } else { 0.0 };
                    0.5 * (a + b)
                })
                .collect::<Vec<f64>>()
        };
        let (dx, dy, dz) = (prim(&m.x), prim(&m.y), prim(&m.z));
        Grid { nx: m.x.len(), ny: m.y.len(), nz: m.z.len(), dxd: dual(&dx), dyd: dual(&dy), dzd: dual(&dz), dx, dy, dz }
    }
    #[inline]
    fn id(&self, i: usize, j: usize, k: usize) -> usize {
        (i * self.ny + j) * self.nz + k
    }
}

/// Per-port result of one excitation run.
#[derive(Debug, Clone, Serialize)]
pub struct RunResult {
    pub excited: usize,
    pub steps: usize,
    pub dt: f64,
    pub seconds: f64,
    /// `S[i] = b_i / a_excited` over `freq`, as (re, im)
    pub s: Vec<Vec<(f64, f64)>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldPlane>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Result {
    pub name: String,
    pub mesh: Mesh,
    pub cells: usize,
    pub freq: Vec<f64>,
    pub runs: Vec<RunResult>,
}

fn gauss(t: f64, f0: f64, fc: f64) -> f64 {
    // openEMS' Gaussian excitation: modulated, centred at 9 / (2π fc)
    let t0 = 9.0 / (2.0 * std::f64::consts::PI * fc);
    let s = 3.0 / (2.0 * std::f64::consts::PI * fc);
    (2.0 * std::f64::consts::PI * f0 * (t - t0)).cos() * (-((t - t0) / s).powi(2)).exp()
}

struct PortEdges {
    /// (index of Ez, Δz m, dual area m², ε)
    edges: Vec<(usize, f64, f64, f64)>,
    /// +1: signal above the reference, -1: below
    s: f64,
    nser: usize,
    npar: usize,
    r: f64,
}

/// A round boundary where metal starts or ends: segment (x0, y0)–(x1, y1) (a point for a circle),
/// radius, z0, z1; z0 == z1 for one in a sheet plane.
type Circle = (f64, f64, f64, f64, f64, f64, f64);

/// Polygon copper of one sheet (even-odd rings): the edges, sorted into horizontal bands for
/// the point test and into square cells for the search of nearby boundaries.
struct PolyIdx {
    /// x0, y0, x1, y1
    edges: Vec<[f64; 4]>,
    y0: f64,
    band: f64,
    bands: Vec<Vec<u32>>,
    x0: f64,
    cell: f64,
    nx: usize,
    ny: usize,
    cells: Vec<Vec<u32>>,
}

impl PolyIdx {
    fn new(rings: &[Vec<[f64; 2]>]) -> Self {
        let mut edges = Vec::new();
        for r in rings {
            let n = r.len();
            for k in 0..n {
                let (a, b) = (r[k], r[(k + 1) % n]);
                if a != b {
                    edges.push([a[0], a[1], b[0], b[1]]);
                }
            }
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for e in &edges {
            x0 = x0.min(e[0]).min(e[2]);
            x1 = x1.max(e[0]).max(e[2]);
            y0 = y0.min(e[1]).min(e[3]);
            y1 = y1.max(e[1]).max(e[3]);
        }
        if edges.is_empty() {
            (x0, y0, x1, y1) = (0.0, 0.0, 1.0, 1.0);
        }
        let band = ((y1 - y0) / 4000.0).max(0.01);
        let nb = ((y1 - y0) / band).ceil() as usize + 1;
        let mut bands = vec![Vec::new(); nb];
        let cell = 0.1;
        let nx = ((x1 - x0) / cell).ceil() as usize + 1;
        let ny = ((y1 - y0) / cell).ceil() as usize + 1;
        let mut cells = vec![Vec::new(); nx * ny];
        for (i, e) in edges.iter().enumerate() {
            let (ylo, yhi) = (e[1].min(e[3]), e[1].max(e[3]));
            if yhi > ylo {
                for b in &mut bands[((ylo - y0) / band) as usize..=(((yhi - y0) / band) as usize).min(nb - 1)] {
                    b.push(i as u32);
                }
            }
            let (cx0, cx1) =
                (((e[0].min(e[2]) - x0) / cell) as usize, (((e[0].max(e[2]) - x0) / cell) as usize).min(nx - 1));
            let (cy0, cy1) = (((ylo - y0) / cell) as usize, (((yhi - y0) / cell) as usize).min(ny - 1));
            for cy in cy0..=cy1 {
                for cx in cx0..=cx1 {
                    cells[cy * nx + cx].push(i as u32);
                }
            }
        }
        PolyIdx { edges, y0, band, bands, x0, cell, nx, ny, cells }
    }
    /// even-odd test (crossings of a ray towards +x)
    fn inside(&self, x: f64, y: f64) -> bool {
        let b = (y - self.y0) / self.band;
        if b < 0.0 || b as usize >= self.bands.len() {
            return false;
        }
        let mut odd = false;
        for &i in &self.bands[b as usize] {
            let e = &self.edges[i as usize];
            if (e[1] > y) != (e[3] > y) && e[0] + (y - e[1]) * (e[2] - e[0]) / (e[3] - e[1]) > x {
                odd = !odd;
            }
        }
        odd
    }
    /// does an edge pass within `reach` of (x, y)?
    fn near(&self, x: f64, y: f64, reach: f64) -> bool {
        let cl = |v: f64, n: usize| -> usize { (v.max(0.0) as usize).min(n - 1) };
        let (cx0, cx1) =
            (cl((x - reach - self.x0) / self.cell, self.nx), cl((x + reach - self.x0) / self.cell, self.nx));
        let (cy0, cy1) =
            (cl((y - reach - self.y0) / self.cell, self.ny), cl((y + reach - self.y0) / self.cell, self.ny));
        for cy in cy0..=cy1 {
            for cx in cx0..=cx1 {
                for &i in &self.cells[cy * self.nx + cx] {
                    let e = &self.edges[i as usize];
                    if seg_dist(x, y, e[0], e[1], e[2], e[3]) < reach {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// Uniform grid over the boxes [x0, y0, x1, y1] of some items (circles, sheets, vias): the
/// candidates near a point, a superset of the items whose box (grown by the reach) contains it.
struct BoxIdx {
    x0: f64,
    y0: f64,
    cell: f64,
    nx: usize,
    ny: usize,
    cells: Vec<Vec<u32>>,
}

impl BoxIdx {
    fn new(boxes: &[[f64; 4]]) -> Self {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for b in boxes {
            x0 = x0.min(b[0]);
            y0 = y0.min(b[1]);
            x1 = x1.max(b[2]);
            y1 = y1.max(b[3]);
        }
        if boxes.is_empty() {
            (x0, y0, x1, y1) = (0.0, 0.0, 1.0, 1.0);
        }
        // about 64 k cells, none smaller than 0.05 mm
        let cell = (((x1 - x0) * (y1 - y0)) / 65536.0).sqrt().max(0.05);
        let nx = ((x1 - x0) / cell).floor() as usize + 1;
        let ny = ((y1 - y0) / cell).floor() as usize + 1;
        let mut idx = BoxIdx { x0, y0, cell, nx, ny, cells: vec![Vec::new(); nx * ny] };
        for (i, b) in boxes.iter().enumerate() {
            let (cx0, cx1, cy0, cy1) = idx.span(b[0], b[2], b[1], b[3]);
            for cy in cy0..=cy1 {
                for cx in cx0..=cx1 {
                    idx.cells[cy * nx + cx].push(i as u32);
                }
            }
        }
        idx
    }
    fn span(&self, xa: f64, xb: f64, ya: f64, yb: f64) -> (usize, usize, usize, usize) {
        let c = |v: f64, o: f64, n: usize| (((v - o) / self.cell).floor().max(0.0) as usize).min(n - 1);
        (c(xa, self.x0, self.nx), c(xb, self.x0, self.nx), c(ya, self.y0, self.ny), c(yb, self.y0, self.ny))
    }
    /// items whose box, grown by `reach`, may contain (x, y) (an item can appear more than once)
    fn near(&self, x: f64, y: f64, reach: f64) -> impl Iterator<Item = usize> + '_ {
        let (cx0, cx1, cy0, cy1) = self.span(x - reach, x + reach, y - reach, y + reach);
        (cy0..=cy1).flat_map(move |cy| {
            (cx0..=cx1).flat_map(move |cx| self.cells[cy * self.nx + cx].iter().map(|&i| i as usize))
        })
    }
}

/// Geometry tests of a case. Points outside the domain (in the PML) are clamped to it, so
/// whatever touches the domain boundary continues straight through the PML.
struct Geo<'a> {
    c: &'a Case,
    circles: Vec<Circle>,
    /// sheets grouped by height: (z, sheet indices, largest thickness)
    zgroups: Vec<(f64, Vec<usize>, f64)>,
    /// polygon index per sheet (None: a plain rectangle)
    polys: Vec<Option<PolyIdx>>,
    /// polygon index per dielectric block (None: the whole rect)
    bpolys: Vec<Option<PolyIdx>>,
    /// search grids: circles, the sheets of each group (indices into the group), the vias other
    /// than `outer` ones (indices into `solid`)
    cidx: BoxIdx,
    gidx: Vec<BoxIdx>,
    vidx: BoxIdx,
    solid: Vec<usize>,
    /// vias with `outer` (metal outside the radius): always tested
    outer: Vec<usize>,
}

impl<'a> Geo<'a> {
    fn new(c: &'a Case) -> Self {
        let mut circles = Vec::new();
        for s in &c.sheets {
            for h in &s.holes {
                let (x0, y0, x1, y1, r) = hole_seg(h);
                circles.push((x0, y0, x1, y1, r, s.z - s.t / 2.0, s.z + s.t / 2.0));
            }
        }
        let mut zgroups: Vec<(f64, Vec<usize>, f64)> = Vec::new();
        for (i, s) in c.sheets.iter().enumerate() {
            match zgroups.iter_mut().find(|g| (g.0 - s.z).abs() < 1e-9) {
                Some(g) => {
                    g.1.push(i);
                    g.2 = g.2.max(s.t);
                }
                None => zgroups.push((s.z, vec![i], s.t)),
            }
        }
        let pad_t = |pz: f64| zgroups.iter().find(|g| (g.0 - pz).abs() < 1e-9).map(|g| g.2).unwrap_or(0.0);
        for v in &c.vias {
            circles.push((v.x, v.y, v.x, v.y, v.r, v.z0, v.z1));
            if !v.outer {
                for &pz in &v.pads {
                    let t = pad_t(pz);
                    circles.push((v.x, v.y, v.x, v.y, v.pad_r, pz - t / 2.0, pz + t / 2.0));
                }
            }
        }
        let polys = c.sheets.iter().map(|s| (!s.polys.is_empty()).then(|| PolyIdx::new(&s.polys))).collect();
        let bpolys = c.blocks.iter().map(|b| (!b.polys.is_empty()).then(|| PolyIdx::new(&b.polys))).collect();
        let cidx = BoxIdx::new(
            &circles
                .iter()
                .map(|&(x0, y0, x1, y1, r, ..)| [x0.min(x1) - r, y0.min(y1) - r, x0.max(x1) + r, y0.max(y1) + r])
                .collect::<Vec<_>>(),
        );
        let gidx =
            zgroups.iter().map(|g| BoxIdx::new(&g.1.iter().map(|&i| c.sheets[i].rect).collect::<Vec<_>>())).collect();
        let (outer, solid): (Vec<usize>, Vec<usize>) = (0..c.vias.len()).partition(|&i| c.vias[i].outer);
        let vb = |v: &Via| {
            let r = v.r.max(v.pad_r);
            [v.x - r, v.y - r, v.x + r, v.y + r]
        };
        let vidx = BoxIdx::new(&solid.iter().map(|&i| vb(&c.vias[i])).collect::<Vec<_>>());
        Geo { c, circles, zgroups, polys, bpolys, cidx, gidx, vidx, solid, outer }
    }
    /// thickness of the copper at height z of a sheet group (0: none or zero thickness)
    fn group_t(&self, z: f64) -> f64 {
        self.zgroups.iter().find(|g| (g.0 - z).abs() < 1e-9).map(|g| g.2).unwrap_or(0.0)
    }
    fn clamp(&self, x: f64, y: f64, z: f64) -> (f64, f64, f64) {
        let d = &self.c.domain;
        (x.clamp(d[0], d[3]), y.clamp(d[1], d[4]), z.clamp(d[2], d[5]))
    }
    fn metal(&self, x: f64, y: f64, z: f64) -> bool {
        let (x, y, z) = self.clamp(x, y, z);
        let c = self.c;
        let sheet =
            self.zgroups.iter().zip(&self.gidx).filter(|(g, _)| (g.0 - z).abs() <= g.2 / 2.0 + 1e-9).any(|(g, gi)| {
                gi.near(x, y, 1e-9).any(|q| {
                    let i = g.1[q];
                    let s = &c.sheets[i];
                    (s.z - z).abs() <= s.t / 2.0 + 1e-9
                        && x >= s.rect[0] - 1e-9
                        && x <= s.rect[2] + 1e-9
                        && y >= s.rect[1] - 1e-9
                        && y <= s.rect[3] + 1e-9
                        && self.polys[i].as_ref().is_none_or(|p| p.inside(x, y))
                        && !s.holes.iter().any(|h| {
                            let (x0, y0, x1, y1, r) = hole_seg(h);
                            seg_dist(x, y, x0, y0, x1, y1) < r - 1e-9
                        })
                })
            });
        sheet
            || self.vidx.near(x, y, 1e-9).map(|q| self.solid[q]).chain(self.outer.iter().copied()).any(|vi| {
                let v = &c.vias[vi];
                let (dx, dy) = (x - v.x, y - v.y);
                let d2 = dx * dx + dy * dy;
                let inz = z >= v.z0 - 1e-9 && z <= v.z1 + 1e-9;
                if v.outer {
                    inz && d2.sqrt() >= v.r - 1e-9
                } else {
                    let rm = v.r.max(v.pad_r) + 1e-9;
                    d2 <= rm * rm
                        && ((inz && d2.sqrt() <= v.r + 1e-9)
                            || (v.pads.iter().any(|&pz| (pz - z).abs() <= self.group_t(pz) / 2.0 + 1e-9)
                                && d2.sqrt() <= v.pad_r + 1e-9))
                }
            })
    }
    /// relative permittivity and conductivity at a point (dielectric loss at f_loss)
    fn mat(&self, x: f64, y: f64, z: f64, f_loss: f64) -> (f64, f64) {
        let (x, y, z) = self.clamp(x, y, z);
        let c = self.c;
        for (b, p) in c.blocks.iter().zip(&self.bpolys) {
            if z >= b.z0
                && z <= b.z1
                && x >= b.rect[0]
                && x <= b.rect[2]
                && y >= b.rect[1]
                && y <= b.rect[3]
                && p.as_ref().is_none_or(|p| p.inside(x, y))
            {
                return (b.er, 2.0 * std::f64::consts::PI * f_loss * EPS0 * b.er * b.tand);
            }
        }
        if x >= c.board[0] && x <= c.board[2] && y >= c.board[1] && y <= c.board[3] {
            for l in &c.layers {
                if z >= l.z0 && z <= l.z1 {
                    return (l.er, 2.0 * std::f64::consts::PI * f_loss * EPS0 * l.er * l.tand);
                }
            }
        }
        (1.0, 0.0)
    }
    /// does a circle boundary pass within `reach` of (x, y) at height z (z range for faces)?
    fn near_circle(&self, x: f64, y: f64, z0: f64, z1: f64, reach: f64) -> bool {
        self.cidx.near(x, y, reach).any(|ci| {
            let (x0, y0, x1, y1, r, a, b) = self.circles[ci];
            let zok = if a == b {
                z0 <= a + 1e-9 && z1 >= a - 1e-9 && (z1 - z0) < 1e-9
            } else {
                z1 >= a - 1e-9 && z0 <= b + 1e-9
            };
            zok && (seg_dist(x, y, x0, y0, x1, y1) - r).abs() < reach
        }) || (self.c.conformal_polys
            && (z1 - z0) < 1e-9
            && self.zgroups.iter().filter(|g| (g.0 - z0).abs() <= g.2 / 2.0 + 1e-9).any(|g| {
                g.1.iter().any(|&i| {
                    (self.c.sheets[i].z - z0).abs() <= self.c.sheets[i].t / 2.0 + 1e-9
                        && self.polys[i].as_ref().is_some_and(|p| p.near(x, y, reach))
                })
            }))
    }
    /// free (non-metal) fraction of the segment p0 → p1
    fn free_len(&self, p0: [f64; 3], p1: [f64; 3]) -> f64 {
        const N: usize = 64;
        let mut free = 0;
        for s in 0..N {
            let t = (s as f64 + 0.5) / N as f64;
            if !self.metal(p0[0] + t * (p1[0] - p0[0]), p0[1] + t * (p1[1] - p0[1]), p0[2] + t * (p1[2] - p0[2])) {
                free += 1;
            }
        }
        free as f64 / N as f64
    }
    /// free fraction of the axis-aligned face spanned by p0, p0 + u, p0 + v
    fn free_area(&self, p0: [f64; 3], u: [f64; 3], v: [f64; 3]) -> f64 {
        const N: usize = 24;
        let mut free = 0;
        for a in 0..N {
            for b in 0..N {
                let (s, t) = ((a as f64 + 0.5) / N as f64, (b as f64 + 0.5) / N as f64);
                if !self.metal(p0[0] + s * u[0] + t * v[0], p0[1] + s * u[1] + t * v[1], p0[2] + s * u[2] + t * v[2]) {
                    free += 1;
                }
            }
        }
        free as f64 / (N * N) as f64
    }
}

/// Convolutional PML (Roden & Gedney, CFS): coefficients per axis at the nodes (E-type
/// derivatives) and at the cell centres (H-type), and the auxiliary fields ψ of the twelve
/// (field component, derivative axis) pairs.
struct Cpml {
    /// per axis: (node, b, c) for E updates and (cell, b, c) for H updates, only where σ > 0
    e: [Vec<(usize, f32, f32)>; 3],
    h: [Vec<(usize, f32, f32)>; 3],
    /// ψ of E[comp] / H[comp] for the derivative along axis a: [comp][slot] with slot 0/1
    pe: [[Vec<f32>; 2]; 3],
    ph: [[Vec<f32>; 2]; 3],
    /// σ of the stretching per axis at the nodes and at the cell centres (S/m, 0 outside the PML)
    sn: [Vec<f64>; 3],
    sc: [Vec<f64>; 3],
}

/// (derivative axis, source component, sign) of the curl terms of component c:
/// (curl F)_c = Σ sign · ∂F_src/∂axis
const CURL: [[(usize, usize, f32); 2]; 3] =
    [[(1, 2, 1.0), (2, 1, -1.0)], [(2, 0, 1.0), (0, 2, -1.0)], [(0, 1, 1.0), (1, 0, -1.0)]];

/// index ranges of a component along each axis: E (edges, interior) or H (faces)
fn ranges(g: &Grid, comp: usize, is_e: bool) -> [(usize, usize); 3] {
    let n = [g.nx, g.ny, g.nz];
    let mut r = [(0, 0); 3];
    for d in 0..3 {
        r[d] = if is_e {
            if d == comp {
                (0, n[d] - 1)
            } else {
                (1, n[d] - 1)
            }
        } else if d == comp {
            (0, n[d])
        } else {
            (0, n[d] - 1)
        };
    }
    r
}

impl Cpml {
    fn new(
        g: &Grid,
        m: &Mesh,
        ncell: usize,
        dt: f64,
        fmax: f64,
        kappa_max: f64,
    ) -> (Self, [Vec<f64>; 3], [Vec<f64>; 3]) {
        let order = 3.0;
        let lines = [&m.x, &m.y, &m.z];
        let mut e: [Vec<(usize, f32, f32)>; 3] = Default::default();
        let mut h: [Vec<(usize, f32, f32)>; 3] = Default::default();
        // κ at the nodes and the cell centres (scales the inverse spacings of the main update)
        let mut ke: [Vec<f64>; 3] = Default::default();
        let mut kh: [Vec<f64>; 3] = Default::default();
        let mut sn: [Vec<f64>; 3] = Default::default();
        let mut sc: [Vec<f64>; 3] = Default::default();
        let eta0 = (MU0 / EPS0).sqrt();
        let alpha_max = 2.0 * std::f64::consts::PI * EPS0 * fmax / 20.0;
        for a in 0..3 {
            let v = lines[a];
            let n = v.len();
            let (lo, hi) = (v[ncell], v[n - 1 - ncell]);
            let (dlo, dhi) = (lo - v[0], v[n - 1] - hi);
            let sig_lo = 0.8 * (order + 1.0) / (eta0 * dlo / ncell as f64 * 1e-3);
            let sig_hi = 0.8 * (order + 1.0) / (eta0 * dhi / ncell as f64 * 1e-3);
            let coef = |x: f64| -> Option<(f64, f32, f32, f64)> {
                let (rho, smax) = if x < lo - 1e-12 {
                    ((lo - x) / dlo, sig_lo)
                } else if x > hi + 1e-12 {
                    ((x - hi) / dhi, sig_hi)
                } else {
                    return None;
                };
                let sig = smax * rho.powf(order);
                let kap = 1.0 + (kappa_max - 1.0) * rho.powf(order);
                let alp = alpha_max * (1.0 - rho);
                let b = (-(sig / kap + alp) * dt / EPS0).exp();
                let c = sig * (b - 1.0) / (sig * kap + kap * kap * alp);
                Some((kap, b as f32, c as f32, sig))
            };
            ke[a] = vec![1.0; n];
            kh[a] = vec![1.0; n - 1];
            sn[a] = (0..n).map(|i| coef(v[i]).map_or(0.0, |x| x.3)).collect();
            sc[a] = (0..n - 1).map(|i| coef(0.5 * (v[i] + v[i + 1])).map_or(0.0, |x| x.3)).collect();
            for i in 1..n - 1 {
                if let Some((k, b, c, _)) = coef(v[i]) {
                    ke[a][i] = k;
                    e[a].push((i, b, c));
                }
            }
            for i in 0..n - 1 {
                if let Some((k, b, c, _)) = coef(0.5 * (v[i] + v[i + 1])) {
                    kh[a][i] = k;
                    h[a].push((i, b, c));
                }
            }
        }
        let size = |comp: usize, a: usize, is_e: bool, list: &Vec<(usize, f32, f32)>| -> usize {
            let r = ranges(g, comp, is_e);
            (0..3)
                .map(|d| {
                    if d == a {
                        list.iter().filter(|x| x.0 >= r[d].0 && x.0 < r[d].1).count()
                    } else {
                        r[d].1 - r[d].0
                    }
                })
                .product()
        };
        let mut pe: [[Vec<f32>; 2]; 3] = Default::default();
        let mut ph: [[Vec<f32>; 2]; 3] = Default::default();
        for c in 0..3 {
            for (s, &(a, _, _)) in CURL[c].iter().enumerate() {
                pe[c][s] = vec![0.0; size(c, a, true, &e[a])];
                ph[c][s] = vec![0.0; size(c, a, false, &h[a])];
            }
        }
        (Cpml { e, h, pe, ph, sn, sc }, ke, kh)
    }
}

/// ψ update and correction for one (component, slot) pair. E: f += sign·cb·ψ with
/// ψ = bψ + c·(src[n] − src[n−1])/Δdual; H: f −= hc·sign·ψ with ψ = bψ + c·(src[n+1] − src[n])/Δ.
/// ψ is stored in the loop order i, j, k with the PML axis restricted to its nodes.
fn cpml_pass(
    g: &Grid,
    comp: usize,
    a: usize,
    sign: f32,
    is_e: bool,
    list: &[(usize, f32, f32)],
    psi: &mut [f32],
    f: &mut [f32],
    src: &[f32],
    cb: Option<&[f32]>,
    hc: f32,
    inv: &[f32],
) {
    let r = ranges(g, comp, is_e);
    let st = [g.ny * g.nz, g.nz, 1][a];
    let sel: Vec<(usize, f32, f32)> = list.iter().cloned().filter(|x| x.0 >= r[a].0 && x.0 < r[a].1).collect();
    let id = |i: usize, j: usize, k: usize| (i * g.ny + j) * g.nz + k;
    let mut p = 0;
    if a == 2 {
        for i in r[0].0..r[0].1 {
            for j in r[1].0..r[1].1 {
                let base = id(i, j, 0);
                for &(k, b, c) in &sel {
                    let x = base + k;
                    if is_e {
                        let d = (src[x] - src[x - st]) * inv[k];
                        psi[p] = b * psi[p] + c * d;
                        f[x] += sign * cb.unwrap()[x] * psi[p];
                    } else {
                        let d = (src[x + st] - src[x]) * inv[k];
                        psi[p] = b * psi[p] + c * d;
                        f[x] -= hc * sign * psi[p];
                    }
                    p += 1;
                }
            }
        }
        return;
    }
    let (k0, nk) = (r[2].0, r[2].1 - r[2].0);
    let full = |d: usize| -> Vec<(usize, f32, f32)> { (r[d].0..r[d].1).map(|i| (i, 0.0, 0.0)).collect() };
    let (li, lj) = if a == 0 { (sel, full(1)) } else { (full(0), sel) };
    let hs = hc * sign;
    for &(i, bi, ci) in &li {
        for &(j, bj, cj) in &lj {
            let (b, c, n) = if a == 0 { (bi, ci, i) } else { (bj, cj, j) };
            let w = c * inv[n];
            let x = id(i, j, k0);
            let ps = &mut psi[p..p + nk];
            p += nk;
            let fr = &mut f[x..x + nk];
            let s0 = &src[x..x + nk];
            if is_e {
                let s1 = &src[x - st..x - st + nk];
                let cr = &cb.unwrap()[x..x + nk];
                for k in 0..nk {
                    ps[k] = b * ps[k] + w * (s0[k] - s1[k]);
                    fr[k] += sign * cr[k] * ps[k];
                }
            } else {
                let s1 = &src[x + st..x + st + nk];
                for k in 0..nk {
                    ps[k] = b * ps[k] + w * (s1[k] - s0[k]);
                    fr[k] -= hs * ps[k];
                }
            }
        }
    }
}

/// The coefficients of a run: grid, time step, per E edge ca/cb (E ← ca·E + cb·curl H, 0 at metal),
/// relative permittivity, free fraction and conductivity, the conformal face corrections and the
/// absorbing-boundary edges.
struct Setup {
    g: Grid,
    dt: f64,
    ca: [Vec<f32>; 3],
    cb: [Vec<f32>; 3],
    epsr: [Vec<f32>; 3],
    free: [Vec<f32>; 3],
    sig: [Vec<f32>; 3],
    /// conformal faces: (normal, index, terms (E component, index, weight 1/m) added to H/hc)
    conf: Vec<(usize, usize, [(usize, usize, f32); 4])>,
    bedges: Vec<BEdge>,
}

fn setup(c: &Case, m: &Mesh, threads: usize) -> Setup {
    let g = Grid::new(m);
    let (nx, ny, nz) = (g.nx, g.ny, g.nz);
    let n = nx * ny * nz;
    let geo = Geo::new(c);
    let dmin = |v: &[f64]| v.iter().cloned().fold(f64::INFINITY, f64::min);
    let courant = if c.courant > 0.0 {
        c.courant
    } else if c.conformal {
        0.95
    } else {
        0.99
    };
    // Courant limit of the smallest cells; conformal faces can lower it further (guard below)
    let dt0 =
        courant / (C0 * (1.0 / dmin(&g.dx).powi(2) + 1.0 / dmin(&g.dy).powi(2) + 1.0 / dmin(&g.dz).powi(2)).sqrt());
    let f_loss = if c.f_loss > 0.0 { c.f_loss } else { c.fmax / 2.0 };
    let cx = |i: usize| 0.5 * (m.x[i] + m.x[i + 1]);
    let cy = |j: usize| 0.5 * (m.y[j] + m.y[j + 1]);
    let cz = |k: usize| 0.5 * (m.z[k] + m.z[k + 1]);
    // average of the cells around an edge, weighted by the dual area each one contributes
    let avg = |pts: &[(f64, f64, f64, f64)]| -> (f64, f64) {
        let (mut e, mut s, mut w) = (0.0, 0.0, 0.0);
        for &(x, y, z, a) in pts {
            let (er, sg) = geo.mat(x, y, z, f_loss);
            e += er * a;
            s += sg * a;
            w += a;
        }
        if w > 0.0 {
            (e / w, s / w)
        } else {
            (1.0, 0.0)
        }
    };
    let lines = [&m.x, &m.y, &m.z];
    // conformal metal only inside the domain: in the PML the geometry is the domain face
    // extruded (staircase there), since the CPML terms use the full-cell spacings. A partial edge
    // must lie strictly inside (not on a domain face): every face that contains it is then inside
    // as well and gets the conformal update (a partial edge on the boundary, next to a regular PML
    // face, made a coarse board cut-out grow without bound).
    let dom = c.domain;
    let in_dom = |p: [f64; 3]| (0..3).all(|a| p[a] >= dom[a] - 1e-9 && p[a] <= dom[a + 3] + 1e-9);
    let strictly_in = |p: [f64; 3]| (0..3).all(|a| p[a] > dom[a] + 1e-9 && p[a] < dom[a + 3] - 1e-9);
    // free fraction of every edge: 0 metal, 1 free; partial only near a circle in conformal mode
    let edge_free = |comp: usize, i: usize, j: usize, k: usize| -> f64 {
        let p0 = [m.x[i], m.y[j], m.z[k]];
        let mut p1 = p0;
        let idx = [i, j, k];
        p1[comp] = lines[comp][idx[comp] + 1];
        let mid = [0.5 * (p0[0] + p1[0]), 0.5 * (p0[1] + p1[1]), 0.5 * (p0[2] + p1[2])];
        if c.conformal
            && comp < 2
            && strictly_in(p0)
            && strictly_in(p1)
            && geo.near_circle(mid[0], mid[1], mid[2], mid[2], p1[comp] - p0[comp])
        {
            let f = geo.free_len(p0, p1);
            if f < 0.02 {
                0.0
            } else if f > 0.98 {
                1.0
            } else {
                f
            }
        } else if geo.metal(mid[0], mid[1], mid[2]) {
            0.0
        } else {
            1.0
        }
    };
    // coefficients
    let mut ca = [vec![0f32; n], vec![0f32; n], vec![0f32; n]];
    let mut cb = [vec![0f32; n], vec![0f32; n], vec![0f32; n]];
    let mut epsr = [vec![1f32; n], vec![1f32; n], vec![1f32; n]];
    let mut free = [vec![0f32; n], vec![0f32; n], vec![0f32; n]];
    let mut sig = [vec![0f32; n], vec![0f32; n], vec![0f32; n]];
    let coef_dt = |er: f64, sg: f64, dt: f64| -> (f32, f32) {
        let eps = EPS0 * er;
        let a = sg * dt / (2.0 * eps);
        (((1.0 - a) / (1.0 + a)) as f32, ((dt / eps) / (1.0 + a)) as f32)
    };
    let coef = |er: f64, sg: f64| coef_dt(er, sg, dt0);
    for i in 0..nx {
        for j in 0..ny {
            for k in 0..nz {
                let id = g.id(i, j, k);
                // Ex: edge (i..i+1, j, k)
                if i + 1 < nx && j > 0 && j + 1 < ny && k > 0 && k + 1 < nz {
                    let fr = edge_free(0, i, j, k);
                    free[0][id] = fr as f32;
                    if fr > 0.0 {
                        let xm = cx(i);
                        let (y, z) = (m.y[j], m.z[k]);
                        let pts = [
                            (xm, cy(j - 1), cz(k - 1), g.dy[j - 1] * g.dz[k - 1]),
                            (xm, cy(j), cz(k - 1), g.dy[j] * g.dz[k - 1]),
                            (xm, cy(j - 1), cz(k), g.dy[j - 1] * g.dz[k]),
                            (xm, cy(j), cz(k), g.dy[j] * g.dz[k]),
                        ];
                        let _ = (y, z);
                        let (er, sg) = avg(&pts);
                        let (a, b) = coef(er, sg);
                        ca[0][id] = a;
                        cb[0][id] = b;
                        epsr[0][id] = er as f32;
                        sig[0][id] = sg as f32;
                    }
                }
                if j + 1 < ny && i > 0 && i + 1 < nx && k > 0 && k + 1 < nz {
                    let fr = edge_free(1, i, j, k);
                    free[1][id] = fr as f32;
                    if fr > 0.0 {
                        let ym = cy(j);
                        let pts = [
                            (cx(i - 1), ym, cz(k - 1), g.dx[i - 1] * g.dz[k - 1]),
                            (cx(i), ym, cz(k - 1), g.dx[i] * g.dz[k - 1]),
                            (cx(i - 1), ym, cz(k), g.dx[i - 1] * g.dz[k]),
                            (cx(i), ym, cz(k), g.dx[i] * g.dz[k]),
                        ];
                        let (er, sg) = avg(&pts);
                        let (a, b) = coef(er, sg);
                        ca[1][id] = a;
                        cb[1][id] = b;
                        epsr[1][id] = er as f32;
                        sig[1][id] = sg as f32;
                    }
                }
                if k + 1 < nz && i > 0 && i + 1 < nx && j > 0 && j + 1 < ny {
                    let fr = edge_free(2, i, j, k);
                    free[2][id] = fr as f32;
                    if fr > 0.0 {
                        let zm = cz(k);
                        let pts = [
                            (cx(i - 1), cy(j - 1), zm, g.dx[i - 1] * g.dy[j - 1]),
                            (cx(i), cy(j - 1), zm, g.dx[i] * g.dy[j - 1]),
                            (cx(i - 1), cy(j), zm, g.dx[i - 1] * g.dy[j]),
                            (cx(i), cy(j), zm, g.dx[i] * g.dy[j]),
                        ];
                        let (er, sg) = avg(&pts);
                        let (a, b) = coef(er, sg);
                        ca[2][id] = a;
                        cb[2][id] = b;
                        epsr[2][id] = er as f32;
                        sig[2][id] = sg as f32;
                    }
                }
            }
        }
    }
    // boundary "mur": a first-order absorbing boundary on the domain faces. Every tangential E edge
    // on a face is updated with its part of the dual cell inside the domain (the missing H outside
    // is 0) and a conductance 1/(η·Δdual) per face it lies on: the face is a matched resistive sheet
    // (E_t = η·H_t × n, Silver–Müller). The update stays a lossy Yee scheme, so it cannot add energy
    // (Mur's condition on E, used before, can: it pumps energy into evanescent fields at the wall).
    // These edges are metal or free by their midpoint, and conformal faces on a domain face use that.
    let mut bedges: Vec<BEdge> = Vec::new();
    if c.boundary == "mur" {
        let n3 = [nx, ny, nz];
        let dual = [&g.dxd, &g.dyd, &g.dzd];
        let prim = [&g.dx, &g.dy, &g.dz];
        let st = [ny * nz, nz, 1];
        for comp in 0..3 {
            let (u, v) = match comp {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            for i in 0..nx {
                for j in 0..ny {
                    for k in 0..nz {
                        let idx = [i, j, k];
                        let on = |a: usize| idx[a] == 0 || idx[a] + 1 == n3[a];
                        if idx[comp] + 1 >= n3[comp] || (!on(u) && !on(v)) {
                            continue;
                        }
                        let id = g.id(i, j, k);
                        let mut mid = [m.x[i], m.y[j], m.z[k]];
                        mid[comp] = 0.5 * (lines[comp][idx[comp]] + lines[comp][idx[comp] + 1]);
                        if geo.metal(mid[0], mid[1], mid[2]) {
                            continue;
                        }
                        free[comp][id] = 1.0;
                        // material: the cells around the edge inside the domain, by area
                        let (mut e_, mut s_, mut w_) = (0.0, 0.0, 0.0);
                        for du in [-1i64, 0] {
                            for dv in [-1i64, 0] {
                                let (iu, iv) = (idx[u] as i64 + du, idx[v] as i64 + dv);
                                if iu < 0 || iv < 0 || iu as usize + 1 >= n3[u] || iv as usize + 1 >= n3[v] {
                                    continue;
                                }
                                let (iu, iv) = (iu as usize, iv as usize);
                                let mut q = mid;
                                q[u] = 0.5 * (lines[u][iu] + lines[u][iu + 1]);
                                q[v] = 0.5 * (lines[v][iv] + lines[v][iv + 1]);
                                let a = prim[u][iu] * prim[v][iv];
                                let (er, sg) = geo.mat(q[0], q[1], q[2], f_loss);
                                e_ += er * a;
                                s_ += sg * a;
                                w_ += a;
                            }
                        }
                        let (er, sg) = (e_ / w_, s_ / w_);
                        let eta = (MU0 / (EPS0 * er)).sqrt();
                        let sb: f64 = [u, v].iter().filter(|&&a| on(a)).map(|&a| 1.0 / (eta * dual[a][idx[a]])).sum();
                        // curl terms: H on the faces at ±½ along each in-plane axis (0 outside)
                        let mut hs = [(0u8, 0usize, 0f32); 4];
                        for (t, &(a, src, sign)) in CURL[comp].iter().enumerate() {
                            let w = sign as f64 / dual[a][idx[a]];
                            if idx[a] + 1 < n3[a] {
                                hs[2 * t] = (src as u8, id, w as f32);
                            }
                            if idx[a] > 0 {
                                hs[2 * t + 1] = (src as u8, id - st[a], -w as f32);
                            }
                        }
                        epsr[comp][id] = er as f32;
                        sig[comp][id] = sg as f32;
                        bedges.push(BEdge { comp: comp as u8, id, sigma: sg + sb, ca: 0.0, cb: 0.0, h: hs });
                    }
                }
            }
        }
    }
    // conformal faces (Dey–Mittra): H −= Δt/μ · Σ ±E·l_free / A_eff on every face that has a
    // partially free edge or is cut by a round boundary. The regular update has run with the full
    // lengths; the correction adds the difference. Every face touching a partial edge must use its
    // free length: then the update operator is similar to a symmetric positive semidefinite one
    // (real eigenvalues, stable). A_eff ≥ A · (weighted free fraction of the edges) keeps the
    // face's local frequency at most that of the full cell.
    let mut conf: Vec<(usize, usize, [(usize, usize, f32); 4])> = Vec::new();
    // sum of the conformal edge weights per face (1/m), for the time-step guard
    let mut conf_sum: std::collections::HashMap<(usize, usize), f64> = std::collections::HashMap::new();
    if c.conformal && (!geo.circles.is_empty() || geo.polys.iter().any(|p| p.is_some())) {
        let (sy, sx) = (nz, ny * nz);
        let st = [sx, sy, 1];
        let n3 = [nx, ny, nz];
        // faces to treat: mark[comp][id] (face normal to comp at its lower corner id)
        let mut mark = [vec![false; n], vec![false; n], vec![false; n]];
        for a in 0..3 {
            for id in 0..n {
                let f = free[a][id];
                if f > 0.0 && f < 1.0 {
                    let idx = [id / sx, (id / sy) % ny, id % nz];
                    for b in 0..3 {
                        if b == a {
                            continue;
                        }
                        // faces normal to b containing the edge: their other in-plane axis c
                        let cax = 3 - a - b;
                        mark[b][id] = true;
                        if idx[cax] > 0 {
                            mark[b][id - st[cax]] = true;
                        }
                    }
                }
            }
        }
        for i in 0..nx {
            for j in 0..ny {
                for k in 0..nz {
                    let id = g.id(i, j, k);
                    let idx = [i, j, k];
                    for comp in 0..3 {
                        // face normal to comp, spanned by axes u, v (u < v)
                        let (u, v) = match comp {
                            0 => (1, 2),
                            1 => (0, 2),
                            _ => (0, 1),
                        };
                        if idx[u] + 1 >= n3[u] || idx[v] + 1 >= n3[v] {
                            continue;
                        }
                        let p0 = [m.x[i], m.y[j], m.z[k]];
                        let (du, dv) =
                            (lines[u][idx[u] + 1] - lines[u][idx[u]], lines[v][idx[v] + 1] - lines[v][idx[v]]);
                        let mut far = p0;
                        far[u] += du;
                        far[v] += dv;
                        if !in_dom(p0) || !in_dom(far) {
                            continue;
                        }
                        if !mark[comp][id] {
                            let mut ctr = p0;
                            ctr[u] += 0.5 * du;
                            ctr[v] += 0.5 * dv;
                            let (z0, z1) = if comp == 2 { (p0[2], p0[2]) } else { (p0[2], p0[2] + dv) };
                            if !geo.near_circle(ctr[0], ctr[1], z0, z1, du.hypot(dv)) {
                                continue;
                            }
                        }
                        // edges: along u at v = 0 / dv, along v at u = 0 / du
                        let (e_u0, e_u1, e_v0, e_v1) = (id, id + st[v], id, id + st[u]);
                        let (fu0, fu1, fv0, fv1) =
                            (free[u][e_u0] as f64, free[u][e_u1] as f64, free[v][e_v0] as f64, free[v][e_v1] as f64);
                        if fu0 + fu1 + fv0 + fv1 == 0.0 {
                            continue;
                        }
                        let mut uu = [0.0; 3];
                        let mut vv = [0.0; 3];
                        uu[u] = du;
                        vv[v] = dv;
                        let af = geo.free_area(p0, uu, vv);
                        // weights 1/Δperp²: edges along u have the perpendicular extent dv
                        let (wu, wv) = (1.0 / (dv * dv), 1.0 / (du * du));
                        let ratio = (wu * (fu0 + fu1) + wv * (fv0 + fv1)) / (2.0 * wu + 2.0 * wv);
                        let a_eff = af.max(ratio);
                        if fu0 == 1.0 && fu1 == 1.0 && fv0 == 1.0 && fv1 == 1.0 && a_eff > 0.999 {
                            continue;
                        }
                        // (curl E)_comp = Σ sign·∂E_src/∂axis; regular weight of an edge 1/Δperp,
                        // conformal l_free / A_eff; the correction adds hc·sign·(regular − conformal)
                        let mut terms = [(0usize, 0usize, 0f32); 4];
                        let mut t = 0;
                        let a_full = du * dv * 1e-6;
                        let mut wsum = 0.0;
                        for &(_, srcc, sign) in &CURL[comp] {
                            let (dperp, lfull, f0, f1, i0, i1) =
                                if srcc == u { (dv, du, fu0, fu1, e_u0, e_u1) } else { (du, dv, fv0, fv1, e_v0, e_v1) };
                            let wstd = 1.0 / (dperp * 1e-3);
                            let w0 = lfull * 1e-3 * f0 / (a_full * a_eff);
                            let w1 = lfull * 1e-3 * f1 / (a_full * a_eff);
                            wsum += w0 + w1;
                            terms[t] = (srcc, i0, (-(sign as f64) * (wstd - w0)) as f32);
                            terms[t + 1] = (srcc, i1, ((sign as f64) * (wstd - w1)) as f32);
                            t += 2;
                        }
                        conf.push((comp, id, terms));
                        conf_sum.insert((comp, id), wsum);
                    }
                }
            }
        }
    }
    // Time-step guard: Gershgorin bound of the E-field operator ε⁻¹·C_H·μ⁻¹·C_E (rows of the free
    // and partial edges; metal edges stay 0). A_eff keeps a conformal face's own frequency at that
    // of a full cell, but an edge between several shrunken faces can still exceed the Courant limit
    // of the regular cells (found on a coarse board cut-out: a GND via of 2 cells' diameter inside a
    // pour). If the largest row sum next to conformal faces exceeds the largest regular one, the
    // time step shrinks by the square root of the ratio. Regular meshes are not touched.
    let dt = {
        let (sy, sx) = (nz, ny * nz);
        let st = [sx, sy, 1];
        let n3 = [nx, ny, nz];
        let dual = [&g.dxd, &g.dyd, &g.dzd];
        let prim = [&g.dx, &g.dy, &g.dz];
        let face_sum = |b: usize, idf: usize, idx: [usize; 3]| -> (f64, bool) {
            if let Some(&w) = conf_sum.get(&(b, idf)) {
                return (w, true);
            }
            let (u, v) = match b {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            if idx[u] + 1 >= n3[u] || idx[v] + 1 >= n3[v] {
                return (0.0, false);
            }
            let (wu, wv) = (1.0 / prim[v][idx[v]], 1.0 / prim[u][idx[u]]);
            let fr = |a: usize, i: usize| if free[a][i] > 0.0 { 1.0 } else { 0.0 };
            (wu * (fr(u, idf) + fr(u, idf + st[v])) + wv * (fr(v, idf) + fr(v, idf + st[u])), false)
        };
        let (mut g_reg, mut g_conf) = (0.0f64, 0.0f64);
        if !conf_sum.is_empty() {
            for a in 0..3 {
                for id in 0..n {
                    // rows of the edges of the regular update (not the absorbing boundary's)
                    if cb[a][id] <= 0.0 {
                        continue;
                    }
                    let idx = [id / sx, (id / sy) % ny, id % nz];
                    let (mut gsum, mut touched) = (0.0, false);
                    for b in 0..3 {
                        if b == a {
                            continue;
                        }
                        let cax = 3 - a - b;
                        let wh = 1.0 / dual[cax][idx[cax]];
                        let (s1, t1) = face_sum(b, id, idx);
                        let (s2, t2) = if idx[cax] > 0 {
                            let mut i2 = idx;
                            i2[cax] -= 1;
                            face_sum(b, id - st[cax], i2)
                        } else {
                            (0.0, false)
                        };
                        gsum += wh * (s1 + s2);
                        touched |= t1 || t2;
                    }
                    let gv = gsum / epsr[a][id] as f64;
                    if touched {
                        g_conf = g_conf.max(gv);
                    } else {
                        g_reg = g_reg.max(gv);
                    }
                }
            }
        }
        let scale = if g_reg > 0.0 && g_conf > g_reg { (g_reg / g_conf).sqrt() } else { 1.0 };
        if std::env::var("KISI_FDTD_DEBUG").is_ok() {
            eprintln!("dt guard: regular {g_reg:.4e}, next to conformal faces {g_conf:.4e}, time step × {scale:.4}");
        }
        if scale < 1.0 {
            let dt = dt0 * scale;
            for a in 0..3 {
                for id in 0..n {
                    if cb[a][id] > 0.0 {
                        let (x, y) = coef_dt(epsr[a][id] as f64, sig[a][id] as f64, dt);
                        ca[a][id] = x;
                        cb[a][id] = y;
                    }
                }
            }
            dt
        } else {
            dt0
        }
    };
    // The guard above compares Gershgorin bounds, which is not a proof: the largest eigenvalue of
    // the actual update (power iteration) sets the time step if it asks for a smaller one.
    let dt = if conf.is_empty() {
        dt
    } else {
        let (nu, at) = stability_number(&g, threads, &cb, &free, &conf, (dt / MU0) as f32);
        let target = courant.min(0.97);
        if std::env::var("KISI_FDTD_DEBUG").is_ok() {
            let (i, j, k) = (at.1 / (ny * nz), (at.1 / nz) % ny, at.1 % nz);
            eprintln!(
                "stability number {nu:.4} (at most {target}); eigenvector largest at E{} ({:.4}, {:.4}, {:.4}) mm",
                ["x", "y", "z"][at.0],
                m.x[i],
                m.y[j],
                m.z[k]
            );
        }
        if nu > target {
            let dt1 = dt * target / nu;
            for a in 0..3 {
                for id in 0..n {
                    if cb[a][id] > 0.0 {
                        let (x, y) = coef_dt(epsr[a][id] as f64, sig[a][id] as f64, dt1);
                        ca[a][id] = x;
                        cb[a][id] = y;
                    }
                }
            }
            dt1
        } else {
            dt
        }
    };
    for b in &mut bedges {
        (b.ca, b.cb) = coef_dt(epsr[b.comp as usize][b.id] as f64, b.sigma, dt);
    }
    Setup { g, dt, ca, cb, epsr, free, sig, conf, bedges }
}

/// One run with port `ex` excited; returns V(t), I(t) for all ports.
fn run(
    c: &Case,
    m: &Mesh,
    ex: usize,
    record: bool,
    vol: Option<&VolumeSpec>,
    on_progress: &mut dyn FnMut(usize, f64),
) -> (f64, usize, Vec<Vec<f64>>, Vec<Vec<f64>>, Vec<f64>, Vec<FieldPlane>, Option<VolumeField>) {
    let threads = if cfg!(target_arch = "wasm32") { 1 } else { c.threads.max(1) };
    let Setup { g, dt, mut ca, mut cb, epsr, free, sig, conf, bedges } = setup(c, m, threads);
    let (nx, ny, nz) = (g.nx, g.ny, g.nz);
    let n = nx * ny * nz;
    let lines = [&m.x, &m.y, &m.z];
    // volume output: the sampled nodes (domain only), the material there, empty accumulators
    let mut volume = vol.map(|v| {
        let p = if c.boundary == "pml" { c.pml_cells } else { 0 };
        let st = v.stride.max(1);
        let pick = |n: usize| (p..n - p).step_by(st).collect::<Vec<usize>>();
        let (ix, jy, kz) = (pick(nx), pick(ny), pick(nz));
        let at = |l: &[f64], i: &[usize]| i.iter().map(|&q| l[q]).collect::<Vec<f64>>();
        let next = |l: &[f64], i: &[usize]| i.iter().map(|&q| l[(q + 1).min(l.len() - 1)]).collect::<Vec<f64>>();
        let mut ids = Vec::with_capacity(ix.len() * jy.len() * kz.len());
        for &i in &ix {
            for &j in &jy {
                for &k in &kz {
                    ids.push(g.id(i, j, k));
                }
            }
        }
        let every = if v.every > 0 { v.every } else { ((1.0 / (6.0 * c.fmax * dt)).floor() as usize).max(1) };
        let ns = ids.len();
        let nq = 6 * v.freqs.len();
        let vf = VolumeField {
            freqs: v.freqs.clone(),
            every,
            stride: st,
            dt,
            x: at(&m.x, &ix),
            y: at(&m.y, &jy),
            z: at(&m.z, &kz),
            x1: next(&m.x, &ix),
            y1: next(&m.y, &jy),
            z1: next(&m.z, &kz),
            re: vec![vec![0f32; ns]; nq],
            im: vec![vec![0f32; ns]; nq],
            free: std::array::from_fn(|a| ids.iter().map(|&q| (free[a][q] * 255.0).round() as u8).collect()),
            epsr: std::array::from_fn(|a| ids.iter().map(|&q| epsr[a][q]).collect()),
            sigma: std::array::from_fn(|a| ids.iter().map(|&q| sig[a][q]).collect()),
        };
        (ids, vf)
    });
    drop(free);
    drop(sig);
    // ports: Ez edges, lumped resistor (and source) per edge
    let near =
        |v: &[f64], x: f64| v.iter().enumerate().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).unwrap().0;
    let ports: Vec<PortEdges> = c
        .ports
        .iter()
        .map(|p| {
            // a strip of Ez columns: along y at x (default) or along x at y0 (`x1` given)
            let (i0, i1, j0, j1) = match p.x1 {
                None => (near(&m.x, p.x), near(&m.x, p.x), near(&m.y, p.y0), near(&m.y, p.y1)),
                Some(x1) => (near(&m.x, p.x.min(x1)), near(&m.x, p.x.max(x1)), near(&m.y, p.y0), near(&m.y, p.y0)),
            };
            let (k0, k1) = (near(&m.z, p.z0.min(p.z1)), near(&m.z, p.z0.max(p.z1)));
            let (nser, npar) = (k1 - k0, (i1 - i0 + 1) * (j1 - j0 + 1));
            let mut edges = Vec::new();
            for i in i0..=i1 {
                for j in j0..=j1 {
                    for k in k0..k1 {
                        let id = g.id(i, j, k);
                        edges.push((id, g.dz[k], g.dxd[i] * g.dyd[j], EPS0 * epsr[2][id] as f64));
                    }
                }
            }
            PortEdges { edges, s: if p.z1 >= p.z0 { 1.0 } else { -1.0 }, nser, npar, r: p.r }
        })
        .collect();
    // lumped elements: Ez edges with a series R–L–C each (R, L scaled by npar/nser, C by nser/npar);
    // state per edge: current I and charge q
    struct LumpEdge {
        id: usize,
        dz: f64,
        a: f64,
        eps: f64,
        r: f64,
        l: f64,
        inv_c: f64,
        i: f64,
        q: f64,
    }
    let mut lumps: Vec<LumpEdge> = Vec::new();
    for el in &c.lumped {
        let i = near(&m.x, el.x);
        let (j0, j1) = (near(&m.y, el.y0), near(&m.y, el.y1));
        let (k0, k1) = (near(&m.z, el.z0.min(el.z1)), near(&m.z, el.z0.max(el.z1)));
        let (nser, npar) = ((k1 - k0).max(1) as f64, (j1 - j0 + 1) as f64);
        for j in j0..=j1 {
            for k in k0..k1 {
                let id = g.id(i, j, k);
                lumps.push(LumpEdge {
                    id,
                    dz: g.dz[k],
                    a: g.dxd[i] * g.dyd[j],
                    eps: EPS0 * epsr[2][id] as f64,
                    r: el.r * npar / nser,
                    l: el.l * npar / nser,
                    inv_c: if el.c > 0.0 { 1.0 / (el.c * nser / npar) } else { 0.0 },
                    i: 0.0,
                    q: 0.0,
                });
                ca[2][id] = 0.0;
                cb[2][id] = 0.0;
            }
        }
    }
    // port edges: their own update (ca, cb set to 0 here, handled below)
    for p in &ports {
        for &(id, ..) in &p.edges {
            ca[2][id] = 0.0;
            cb[2][id] = 0.0;
        }
    }
    let mut e = [vec![0f32; n], vec![0f32; n], vec![0f32; n]];
    let mut h = [vec![0f32; n], vec![0f32; n], vec![0f32; n]];
    let inv = |v: &[f64]| v.iter().map(|x| (1.0 / x) as f32).collect::<Vec<f32>>();
    // raw inverse spacings (ψ terms and the ports) and, in the PML, the ones divided by κ
    let raw_p = [inv(&g.dx), inv(&g.dy), inv(&g.dz)];
    let raw_d = [inv(&g.dxd), inv(&g.dyd), inv(&g.dzd)];
    let (idxd, idyd) = (raw_d[0].clone(), raw_d[1].clone());
    let mut kp = raw_p.clone();
    let mut kd = raw_d.clone();
    let mut cpml = None;
    let mut ploss = None;
    if c.boundary == "pml" {
        let (p, ke, kh) = Cpml::new(&g, m, c.pml_cells, dt, c.fmax, 1.0);
        for a in 0..3 {
            for (i, x) in kp[a].iter_mut().enumerate() {
                *x /= kh[a][i] as f32;
            }
            for (i, x) in kd[a].iter_mut().enumerate() {
                *x /= ke[a][i] as f32;
            }
        }
        if c.pml_loss > 0.0 {
            ploss = Some(PmlLoss::new(&g, &p, c.pml_loss, dt, c.fmax));
        }
        cpml = Some(p);
    }
    let hc = (dt / MU0) as f32;
    let fc = c.fmax / 2.0;
    let f0 = c.fmax / 2.0;
    let mut vs: Vec<Vec<f64>> = vec![Vec::new(); ports.len()];
    let mut is: Vec<Vec<f64>> = vec![Vec::new(); ports.len()];
    let mut exc = Vec::new();
    let t_pulse = 2.0 * 9.0 / (2.0 * std::f64::consts::PI * fc);
    let mut emax = 0.0f64;
    let mut steps = 0;
    let (sy, sx) = (nz, ny * nz);
    // KISI_FDTD_MAXLOC=N: print the largest |E| and |H| per component and where it is, every N steps
    let dbg_every: usize = std::env::var("KISI_FDTD_MAXLOC").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    // field monitors: (plane index along the axis, axis, accumulators per (comp, freq))
    let mut mons: Vec<(usize, usize, Vec<FieldPlane>)> = Vec::new();
    if record {
        for mo in &c.monitors {
            let a = match mo.axis.as_str() {
                "x" => 0,
                "y" => 1,
                _ => 2,
            };
            let idx = near(lines[a], mo.pos);
            let (u, v) = match a {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            let mut planes = Vec::new();
            for &f in &mo.freqs {
                for &comp in &mo.comps {
                    let nn = lines[u].len() * lines[v].len();
                    planes.push(FieldPlane {
                        axis: mo.axis.clone(),
                        pos: lines[a][idx],
                        freq: f,
                        comp,
                        u: lines[u].clone(),
                        v: lines[v].clone(),
                        re: vec![0.0; nn],
                        im: vec![0.0; nn],
                    });
                }
            }
            mons.push((idx, a, planes));
        }
    }
    for step in 0..c.max_steps {
        let t = step as f64 * dt;
        // --- H update
        par_update(&g, threads, &mut h, |hs, i0, i1| update_h(&g, hs, i0, i1, &e, hc, &kp[0], &kp[1], &kp[2]));
        if let Some(p) = cpml.as_mut() {
            for comp in 0..3 {
                for (slot, &(a, src, sign)) in CURL[comp].iter().enumerate() {
                    cpml_pass(
                        &g,
                        comp,
                        a,
                        sign,
                        false,
                        &p.h[a],
                        &mut p.ph[comp][slot],
                        &mut h[comp],
                        &e[src],
                        None,
                        hc,
                        &raw_p[a],
                    );
                }
            }
        }
        if let Some(pl) = ploss.as_mut() {
            pl.apply_h(&g, &mut h);
        }
        for (comp, id, terms) in &conf {
            let mut s = 0.0;
            for &(ec, eid, w) in terms {
                s += w * e[ec][eid];
            }
            h[*comp][*id] += hc * s;
        }
        // --- E update (interior); the port edges keep their old value for their own update
        let saved: Vec<Vec<f32>> = ports.iter().map(|p| p.edges.iter().map(|x| e[2][x.0]).collect()).collect();
        let saved_l: Vec<f32> = lumps.iter().map(|x| e[2][x.id]).collect();
        par_update(&g, threads, &mut e, |es, i0, i1| update_e(&g, es, i0, i1, &h, &ca, &cb, &kd[0], &kd[1], &kd[2]));
        if let Some(p) = cpml.as_mut() {
            for comp in 0..3 {
                for (slot, &(a, src, sign)) in CURL[comp].iter().enumerate() {
                    cpml_pass(
                        &g,
                        comp,
                        a,
                        sign,
                        true,
                        &p.e[a],
                        &mut p.pe[comp][slot],
                        &mut e[comp],
                        &h[src],
                        Some(&cb[comp]),
                        hc,
                        &raw_d[a],
                    );
                }
            }
        }
        if let Some(pl) = ploss.as_mut() {
            pl.apply_e(&g, &mut e);
        }
        // --- lumped ports
        let src = gauss(t + dt, f0, fc);
        exc.push(src);
        for (pi, p) in ports.iter().enumerate() {
            // nser edges in series per column, npar columns in parallel: R_edge·nser/npar = R
            let re = p.r * p.npar as f64 / p.nser as f64;
            let vse = if pi == ex { src / p.nser as f64 } else { 0.0 };
            let (mut v, mut cur) = (0.0, 0.0);
            for (n_e, &(id, dz, a, eps)) in p.edges.iter().enumerate() {
                let i_ = id / sx;
                let j_ = (id / sy) % ny;
                let curl = ((h[1][id] - h[1][id - sx]) * idxd[i_] - (h[0][id] - h[0][id - sy]) * idyd[j_]) as f64;
                let g1 = eps / dt;
                let g2 = dz / (2.0 * re * a);
                let old = saved[pi][n_e] as f64;
                // source in series with the resistor, from the reference to the signal side:
                // J_z = (s·Vs + E·Δz) / (R·A), V = −s·ΣE·Δz, current into the network s·J_z·A
                let sv = p.s * vse;
                let new = (old * (g1 - g2) + curl - sv / (re * a)) / (g1 + g2);
                e[2][id] = new as f32;
                v += -p.s * new * dz;
                cur += p.s * (sv + 0.5 * (new + old) * dz) / re;
            }
            vs[pi].push(v / p.npar as f64);
            is[pi].push(cur / p.nser as f64);
        }
        // --- lumped R–L–C (trapezoidal, implicit in E, I, q): with Ī = (Iⁿ⁺¹ + Iⁿ)/2,
        // L(Iⁿ⁺¹ − Iⁿ)/Δt + R·Ī + (qⁿ + Δt·Ī/2)/C = Δz(Eⁿ⁺¹ + Eⁿ)/2, ε(Eⁿ⁺¹ − Eⁿ)/Δt = curl H − Ī/A
        for (n_e, el) in lumps.iter_mut().enumerate() {
            let id = el.id;
            let i_ = id / sx;
            let j_ = (id / sy) % ny;
            let curl = ((h[1][id] - h[1][id - sx]) * idxd[i_] - (h[0][id] - h[0][id - sy]) * idyd[j_]) as f64;
            let old = saved_l[n_e] as f64;
            let den = 2.0 * el.l / dt + el.r + dt * el.inv_c / 2.0 + el.dz * dt / (2.0 * el.eps * el.a);
            let ib =
                (el.dz * old + el.dz * dt * curl / (2.0 * el.eps) + 2.0 * el.l * el.i / dt - el.q * el.inv_c) / den;
            e[2][id] = (old + dt / el.eps * (curl - ib / el.a)) as f32;
            el.i = 2.0 * ib - el.i;
            el.q += dt * ib;
        }
        // --- absorbing boundary faces
        for b in &bedges {
            let mut cu = 0f32;
            for &(src, hid, w) in &b.h {
                cu += w * h[src as usize][hid];
            }
            let f = &mut e[b.comp as usize][b.id];
            *f = b.ca * *f + b.cb * cu;
        }
        steps = step + 1;
        // --- field monitors (E at t = (step + 1)·Δt)
        for (idx, a, planes) in mons.iter_mut() {
            let tt = (step as f64 + 1.0) * dt;
            for fp in planes.iter_mut() {
                let w = 2.0 * std::f64::consts::PI * fp.freq * tt;
                let (cr, ci) = (w.cos() as f32, -w.sin() as f32);
                let ec = &e[fp.comp];
                let nv = fp.v.len();
                let nu = fp.u.len();
                for iu in 0..nu {
                    for iv in 0..nv {
                        let id = match *a {
                            0 => g.id(*idx, iu, iv),
                            1 => g.id(iu, *idx, iv),
                            _ => g.id(iu, iv, *idx),
                        };
                        let x = ec[id];
                        let q = iu * nv + iv;
                        fp.re[q] += x * cr;
                        fp.im[q] += x * ci;
                    }
                }
            }
        }
        // --- volume DFT: E at (step + 1)·Δt, H at (step + ½)·Δt
        if let Some((ids, vf)) = volume.as_mut() {
            if (step + 1) % vf.every == 0 {
                for (fi, &f) in vf.freqs.iter().enumerate() {
                    for comp in 0..6 {
                        let tt = (step as f64 + if comp < 3 { 1.0 } else { 0.5 }) * dt;
                        let w = 2.0 * std::f64::consts::PI * f * tt;
                        let (cr, ci) = (w.cos() as f32, -w.sin() as f32);
                        let src = if comp < 3 { &e[comp] } else { &h[comp - 3] };
                        let (re, im) = (&mut vf.re[fi * 6 + comp], &mut vf.im[fi * 6 + comp]);
                        for (q, &id) in ids.iter().enumerate() {
                            let x = src[id];
                            re[q] += x * cr;
                            im[q] += x * ci;
                        }
                    }
                }
            }
        }
        if dbg_every > 0 && step % dbg_every == 0 {
            for (comp, f) in e.iter().chain(h.iter()).enumerate() {
                let (id, v) =
                    f.iter().enumerate().fold((0, 0f32), |b, (q, x)| if x.abs() > b.1 { (q, x.abs()) } else { b });
                let (i, j, k) = (id / sx, (id / sy) % ny, id % nz);
                eprintln!(
                    "step {step} {}{} max {v:.3e} at ({i}, {j}, {k}) = ({:.4}, {:.4}, {:.4}) mm",
                    if comp < 3 { "E" } else { "H" },
                    ["x", "y", "z"][comp % 3],
                    m.x[i.min(nx - 1)],
                    m.y[j.min(ny - 1)],
                    m.z[k.min(nz - 1)]
                );
            }
        }
        // --- energy check
        if step % 200 == 0 {
            // field energy ~ Σ ε E² + μ0 H² (without the cell volumes; only the decay matters)
            let mut en = 0.0f64;
            for c3 in 0..3 {
                en += e[c3].iter().zip(&epsr[c3]).map(|(x, r)| EPS0 * (*r as f64) * (*x as f64).powi(2)).sum::<f64>();
                en += h[c3].iter().map(|x| MU0 * (*x as f64).powi(2)).sum::<f64>();
            }
            if !en.is_finite() {
                break;
            }
            emax = emax.max(en);
            on_progress(step, if emax > 0.0 { 10.0 * (en / emax).max(1e-30).log10() } else { 0.0 });
            if t > t_pulse && emax > 0.0 && 10.0 * (en / emax).max(1e-30).log10() < c.end_db {
                break;
            }
        }
    }
    let fields: Vec<FieldPlane> = mons.into_iter().flat_map(|m| m.2).collect();
    (dt, steps, vs, is, exc, fields, volume.map(|v| v.1))
}

/// Largest eigenvalue of one leapfrog step's E-to-E operator, by power iteration: the field
/// update is stable while ν = Δt·√λmax / 2 ≤ 1 (ν equals the Courant fraction on a regular grid).
/// `cb` holds Δt/ε of the free edges (0: metal and the domain faces), `hc` = Δt/μ0. The norm is
/// the electric energy (weights A*·L_free/cb), in which the operator is symmetric. Returns ν and
/// where the eigenvector is largest (component, index).
fn stability_number(
    g: &Grid,
    threads: usize,
    cb: &[Vec<f32>; 3],
    free: &[Vec<f32>; 3],
    conf: &[(usize, usize, [(usize, usize, f32); 4])],
    hc: f32,
) -> (f64, (usize, usize)) {
    let n = g.nx * g.ny * g.nz;
    let inv = |v: &[f64]| v.iter().map(|x| (1.0 / x) as f32).collect::<Vec<f32>>();
    let (ip, id) = ([inv(&g.dx), inv(&g.dy), inv(&g.dz)], [inv(&g.dxd), inv(&g.dyd), inv(&g.dzd)]);
    // energy weights of the edges
    let mut w = [vec![0f32; n], vec![0f32; n], vec![0f32; n]];
    for i in 0..g.nx {
        for j in 0..g.ny {
            for k in 0..g.nz {
                let q = g.id(i, j, k);
                let (lx, ly, lz) = (
                    g.dx.get(i).copied().unwrap_or(0.0),
                    g.dy.get(j).copied().unwrap_or(0.0),
                    g.dz.get(k).copied().unwrap_or(0.0),
                );
                let dims = [(lx, g.dyd[j] * g.dzd[k]), (ly, g.dxd[i] * g.dzd[k]), (lz, g.dxd[i] * g.dyd[j])];
                for a in 0..3 {
                    if cb[a][q] > 0.0 {
                        w[a][q] = (dims[a].1 * dims[a].0 * free[a][q] as f64 / cb[a][q] as f64) as f32;
                    }
                }
            }
        }
    }
    let norm = |f: &[Vec<f32>; 3]| -> f64 {
        let mut s = 0.0f64;
        for a in 0..3 {
            s += f[a].iter().zip(&w[a]).map(|(x, w)| (*w as f64) * (*x as f64) * (*x as f64)).sum::<f64>();
        }
        s.sqrt()
    };
    // a deterministic start vector on the free edges
    let mut e = [vec![0f32; n], vec![0f32; n], vec![0f32; n]];
    let mut h = [vec![0f32; n], vec![0f32; n], vec![0f32; n]];
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    for a in 0..3 {
        for q in 0..n {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            if w[a][q] > 0.0 {
                e[a][q] = ((seed >> 40) as f32 / (1u64 << 24) as f32) - 0.5;
            }
        }
    }
    let s0 = norm(&e);
    e.iter_mut().for_each(|v| v.iter_mut().for_each(|x| *x /= s0 as f32));
    let (mut ratio, mut hist) = (0.0f64, Vec::new());
    for it in 0..400 {
        h.iter_mut().for_each(|v| v.fill(0.0));
        par_update(g, threads, &mut h, |hs, i0, i1| update_h(g, hs, i0, i1, &e, hc, &ip[0], &ip[1], &ip[2]));
        for (comp, q, terms) in conf {
            let mut s = 0.0;
            for &(ec, eid, wt) in terms {
                s += wt * e[ec][eid];
            }
            h[*comp][*q] += hc * s;
        }
        // E ← cb·curl H on a zeroed E (so the ca argument does not matter); metal and the domain
        // faces stay 0 (cb = 0 there)
        e.iter_mut().for_each(|v| v.fill(0.0));
        par_update(g, threads, &mut e, |es, i0, i1| update_e(g, es, i0, i1, &h, cb, cb, &id[0], &id[1], &id[2]));
        let s = norm(&e);
        ratio = s;
        hist.push(s);
        e.iter_mut().for_each(|v| v.iter_mut().for_each(|x| *x /= s as f32));
        if it >= 40 && (hist[it] - hist[it - 20]).abs() < 1e-5 * hist[it] {
            break;
        }
    }
    let mut at = (0, 0);
    let mut best = 0.0f64;
    for a in 0..3 {
        for q in 0..n {
            let v = w[a][q] as f64 * (e[a][q] as f64).powi(2);
            if v > best {
                best = v;
                at = (a, q);
            }
        }
    }
    (ratio.sqrt() / 2.0, at)
}

/// Loss in the PML that stabilises it (`Case::pml_loss`). A stretched-coordinate PML amplifies
/// waves whose phase and group velocity point in opposite directions across it; the metal that
/// continues through the PML (thick copper, cut vias and pads, a board edge) forms waveguides that
/// can carry such modes, far above fmax, and a mode of that kind grew without bound in board
/// cut-outs. Here E and H in the PML relax towards their low-passed values: J = σ·(E − Ē) and
/// J* = σ*·(H − H̄), Ē and H̄ the fields through a first-order low-pass at 3·fmax, σ a fraction of
/// the stretching's σ and σ*/μ0 = σ/ε (each E and H edge loses the same fraction per step). Above
/// the cut-off this is a matched conductive loss that damps every mode; in the band it acts as an
/// equal, nearly lossless increase of ε and μ, which changes neither the impedance nor, therefore,
/// the reflection of the PML. A passive medium, so it adds no energy itself.
struct PmlLoss {
    /// per field (0..3 E, 3..6 H) and axis: the loss coefficient a = σΔt/(2ε) along that axis at
    /// the component's positions (E_c and H_c: cell centres resp. nodes along axis c)
    a: [[Vec<f32>; 3]; 6],
    /// per field: the runs of z indices where the z profile is positive (rows outside the x/y shell)
    kz: [Vec<(usize, usize)>; 6],
    /// low-pass step 1 − exp(−2π f_c Δt)
    r: f32,
    /// the low-passed fields, in the order the loops visit the shell
    bar: [Vec<f32>; 6],
}

impl PmlLoss {
    fn new(g: &Grid, p: &Cpml, frac: f64, dt: f64, fmax: f64) -> Self {
        let f = frac * dt / (2.0 * EPS0);
        let n3 = [g.nx, g.ny, g.nz];
        // at a node of axis b (len n) or a cell centre (len n − 1, padded with 0)
        let node = |b: usize| -> Vec<f32> { p.sn[b].iter().map(|s| (s * f) as f32).collect() };
        let cell = |b: usize| -> Vec<f32> {
            let mut v: Vec<f32> = p.sc[b].iter().map(|s| (s * f) as f32).collect();
            v.resize(n3[b], 0.0);
            v
        };
        let a: [[Vec<f32>; 3]; 6] = std::array::from_fn(|q| {
            let (c, is_e) = (q % 3, q < 3);
            std::array::from_fn(|b| if (b == c) == is_e { cell(b) } else { node(b) })
        });
        let kz: [Vec<(usize, usize)>; 6] = std::array::from_fn(|q| {
            let mut runs: Vec<(usize, usize)> = Vec::new();
            for k in (0..g.nz).filter(|&k| a[q][2][k] > 0.0) {
                match runs.last_mut() {
                    Some(r) if r.1 == k => r.1 = k + 1,
                    _ => runs.push((k, k + 1)),
                }
            }
            runs
        });
        let r = (1.0 - (-dt * 2.0 * std::f64::consts::PI * 3.0 * fmax).exp()) as f32;
        let mut pl = PmlLoss { a, kz, r, bar: Default::default() };
        for q in 0..6 {
            let mut count = 0;
            pl.rows(g, q, |_, _, k0, k1| count += k1 - k0);
            pl.bar[q] = vec![0.0; count];
        }
        pl
    }
    /// the rows of field q in the shell, in a fixed order: f(index of k = 0, a along x + y, k0, k1)
    fn rows(&self, g: &Grid, q: usize, mut f: impl FnMut(usize, f32, usize, usize)) {
        let a = &self.a[q];
        for i in 0..g.nx {
            for j in 0..g.ny {
                let base = a[0][i] + a[1][j];
                let b = g.id(i, j, 0);
                if base > 0.0 {
                    f(b, base, 0, g.nz);
                } else {
                    for &(k0, k1) in &self.kz[q] {
                        f(b, base, k0, k1);
                    }
                }
            }
        }
    }
    /// F ← ((1 − a)·F + 2a·F̄)/(1 + a), F̄ ← F̄ + r·(F − F̄) on field q (a field that stays 0, as
    /// at metal and the outer PEC, stays 0)
    fn apply(&mut self, g: &Grid, q: usize, f: &mut [f32]) {
        let r = self.r;
        let mut bar = std::mem::take(&mut self.bar[q]);
        let az = std::mem::take(&mut self.a[q][2]);
        let mut p = 0;
        self.rows(g, q, |b, base, k0, k1| {
            let n = k1 - k0;
            let (fr, br, ar) = (&mut f[b + k0..b + k1], &mut bar[p..p + n], &az[k0..k1]);
            for k in 0..n {
                let c = base + ar[k];
                let v = ((1.0 - c) * fr[k] + 2.0 * c * br[k]) / (1.0 + c);
                fr[k] = v;
                br[k] += r * (v - br[k]);
            }
            p += n;
        });
        self.a[q][2] = az;
        self.bar[q] = bar;
    }
    fn apply_e(&mut self, g: &Grid, e: &mut [Vec<f32>; 3]) {
        for (c, f) in e.iter_mut().enumerate() {
            self.apply(g, c, f);
        }
    }
    fn apply_h(&mut self, g: &Grid, h: &mut [Vec<f32>; 3]) {
        for (c, f) in h.iter_mut().enumerate() {
            self.apply(g, 3 + c, f);
        }
    }
}

/// Split the three field arrays into slabs of whole i-planes and update them on `threads`
/// threads (scoped; the other field is only read).
fn par_update<F>(g: &Grid, threads: usize, f3: &mut [Vec<f32>; 3], f: F)
where
    F: Fn([&mut [f32]; 3], usize, usize) + Sync,
{
    let sx = g.ny * g.nz;
    let t = threads.clamp(1, g.nx);
    let [a, b, c] = f3;
    if t == 1 {
        f([&mut a[..], &mut b[..], &mut c[..]], 0, g.nx);
        return;
    }
    let bounds: Vec<usize> = (0..=t).map(|k| k * g.nx / t).collect();
    let (mut ra, mut rb, mut rc) = (&mut a[..], &mut b[..], &mut c[..]);
    let mut parts = Vec::new();
    for k in 0..t {
        let len = (bounds[k + 1] - bounds[k]) * sx;
        let (pa, qa) = ra.split_at_mut(len);
        let (pb, qb) = rb.split_at_mut(len);
        let (pc, qc) = rc.split_at_mut(len);
        parts.push(([pa, pb, pc], bounds[k], bounds[k + 1]));
        ra = qa;
        rb = qb;
        rc = qc;
    }
    std::thread::scope(|s| {
        for (sl, i0, i1) in parts {
            let f = &f;
            s.spawn(move || f(sl, i0, i1));
        }
    });
}

/// H from the curl of E on every face of the primary grid (row slices along z for vectorising).
fn update_h(
    g: &Grid,
    h: [&mut [f32]; 3],
    i0: usize,
    i1: usize,
    e: &[Vec<f32>; 3],
    hc: f32,
    idx: &[f32],
    idy: &[f32],
    idz: &[f32],
) {
    let (nx, ny, nz) = (g.nx, g.ny, g.nz);
    let (sy, sx) = (nz, ny * nz);
    let [hx, hy, hz] = h;
    let [ex, ey, ez] = e;
    let off = i0 * sx;
    for i in i0..i1 {
        for j in 0..ny {
            let b = g.id(i, j, 0);
            let o = b - off;
            let (ix, iy) = (if i + 1 < nx { idx[i] } else { 0.0 }, if j + 1 < ny { idy[j] } else { 0.0 });
            if i + 1 < nx && j + 1 < ny {
                // Hz(i+½, j+½, k)
                let (hzr, eyr, eyx, exr, exy) = (
                    &mut hz[o..o + nz],
                    &ey[b..b + nz],
                    &ey[b + sx..b + sx + nz],
                    &ex[b..b + nz],
                    &ex[b + sy..b + sy + nz],
                );
                for k in 0..nz {
                    hzr[k] -= hc * ((eyx[k] - eyr[k]) * ix - (exy[k] - exr[k]) * iy);
                }
            }
            if j + 1 < ny {
                // Hx(i, j+½, k+½)
                let (hxr, ezr, ezy, eyr) =
                    (&mut hx[o..o + nz], &ez[b..b + nz], &ez[b + sy..b + sy + nz], &ey[b..b + nz]);
                for k in 0..nz - 1 {
                    hxr[k] -= hc * ((ezy[k] - ezr[k]) * iy - (eyr[k + 1] - eyr[k]) * idz[k]);
                }
            }
            if i + 1 < nx {
                // Hy(i+½, j, k+½)
                let (hyr, exr, ezr, ezx) =
                    (&mut hy[o..o + nz], &ex[b..b + nz], &ez[b..b + nz], &ez[b + sx..b + sx + nz]);
                for k in 0..nz - 1 {
                    hyr[k] -= hc * ((exr[k + 1] - exr[k]) * idz[k] - (ezx[k] - ezr[k]) * ix);
                }
            }
        }
    }
}

/// E from the curl of H on the interior edges (ports and boundaries are updated separately).
fn update_e(
    g: &Grid,
    e: [&mut [f32]; 3],
    i0: usize,
    i1: usize,
    h: &[Vec<f32>; 3],
    ca: &[Vec<f32>; 3],
    cb: &[Vec<f32>; 3],
    idxd: &[f32],
    idyd: &[f32],
    idzd: &[f32],
) {
    let (nx, ny, nz) = (g.nx, g.ny, g.nz);
    let (sy, sx) = (nz, ny * nz);
    let [ex, ey, ez] = e;
    let [hx, hy, hz] = h;
    let off = i0 * sx;
    for i in i0..i1 {
        for j in 0..ny {
            let b = g.id(i, j, 0);
            let o = b - off;
            if i + 1 < nx && j > 0 && j + 1 < ny {
                let iy = idyd[j];
                let (er, a, c, hzr, hzm, hyr) = (
                    &mut ex[o..o + nz],
                    &ca[0][b..b + nz],
                    &cb[0][b..b + nz],
                    &hz[b..b + nz],
                    &hz[b - sy..b - sy + nz],
                    &hy[b..b + nz],
                );
                for k in 1..nz - 1 {
                    let curl = (hzr[k] - hzm[k]) * iy - (hyr[k] - hyr[k - 1]) * idzd[k];
                    er[k] = a[k] * er[k] + c[k] * curl;
                }
            }
            if j + 1 < ny && i > 0 && i + 1 < nx {
                let ix = idxd[i];
                let (er, a, c, hxr, hzr, hzm) = (
                    &mut ey[o..o + nz],
                    &ca[1][b..b + nz],
                    &cb[1][b..b + nz],
                    &hx[b..b + nz],
                    &hz[b..b + nz],
                    &hz[b - sx..b - sx + nz],
                );
                for k in 1..nz - 1 {
                    let curl = (hxr[k] - hxr[k - 1]) * idzd[k] - (hzr[k] - hzm[k]) * ix;
                    er[k] = a[k] * er[k] + c[k] * curl;
                }
            }
            if i > 0 && i + 1 < nx && j > 0 && j + 1 < ny {
                let (ix, iy) = (idxd[i], idyd[j]);
                let (er, a, c, hyr, hym, hxr, hxm) = (
                    &mut ez[o..o + nz],
                    &ca[2][b..b + nz],
                    &cb[2][b..b + nz],
                    &hy[b..b + nz],
                    &hy[b - sx..b - sx + nz],
                    &hx[b..b + nz],
                    &hx[b - sy..b - sy + nz],
                );
                for k in 0..nz - 1 {
                    let curl = (hyr[k] - hym[k]) * ix - (hxr[k] - hxm[k]) * iy;
                    er[k] = a[k] * er[k] + c[k] * curl;
                }
            }
        }
    }
}

/// A tangential E edge on a face of the domain (absorbing boundary): E ← ca·E + cb·Σ w·H.
struct BEdge {
    comp: u8,
    id: usize,
    /// conductivity of the dielectric and of the boundary sheet (S/m)
    sigma: f64,
    ca: f32,
    cb: f32,
    h: [(u8, usize, f32); 4],
}

fn dft(x: &[f64], dt: f64, f: f64, t_off: f64) -> (f64, f64) {
    let w = 2.0 * std::f64::consts::PI * f;
    let (mut re, mut im) = (0.0, 0.0);
    for (n, v) in x.iter().enumerate() {
        let t = (n as f64 + 1.0) * dt + t_off;
        re += v * (w * t).cos();
        im -= v * (w * t).sin();
    }
    (re * dt, im * dt)
}

/// Run every excitation and return the S-parameters.
pub fn simulate(c: &Case, mesh: Option<Mesh>, on_progress: &mut dyn FnMut(usize, usize, f64)) -> Result {
    let m = mesh.unwrap_or_else(|| make_mesh(c));
    let freq: Vec<f64> = (0..c.nf).map(|i| c.fmax * (i as f64 + 1.0) / c.nf as f64).collect();
    let exc_list = c.excite.clone().unwrap_or_else(|| (0..c.ports.len()).collect());
    let mut runs = Vec::new();
    for &ex in &exc_list {
        let record = !c.monitors.is_empty() && ex == exc_list[0];
        runs.push(excite(c, &m, &freq, ex, record, None, on_progress).0);
    }
    Result { name: c.name.clone(), cells: m.x.len() * m.y.len() * m.z.len(), mesh: m, freq, runs }
}

/// One excitation: S column, monitor planes and (with `vol`) the volume fields, all per incident wave.
fn excite(
    c: &Case,
    m: &Mesh,
    freq: &[f64],
    ex: usize,
    record: bool,
    vol: Option<&VolumeSpec>,
    on_progress: &mut dyn FnMut(usize, usize, f64),
) -> (RunResult, Option<VolumeField>) {
    let t0 = now();
    let (dt, steps, vs, is, _, mut fields, mut volume) =
        run(c, m, ex, record, vol, &mut |s, db| on_progress(ex, s, db));
    let secs = now() - t0;
    let mut s = Vec::new();
    let wave = |pi: usize, f: f64| -> ((f64, f64), (f64, f64)) {
        let (v, i) = (dft(&vs[pi], dt, f, 0.0), dft(&is[pi], dt, f, -0.5 * dt));
        let zr = c.ports[pi].r;
        let k = 1.0 / (2.0 * zr.sqrt());
        (((v.0 + zr * i.0) * k, (v.1 + zr * i.1) * k), ((v.0 - zr * i.0) * k, (v.1 - zr * i.1) * k))
    };
    for pi in 0..c.ports.len() {
        let row: Vec<(f64, f64)> = freq
            .iter()
            .map(|&f| {
                let (a, _) = wave(ex, f);
                let (_, b) = wave(pi, f);
                let den = a.0 * a.0 + a.1 * a.1;
                ((b.0 * a.0 + b.1 * a.1) / den, (b.1 * a.0 - b.0 * a.1) / den)
            })
            .collect();
        s.push(row);
    }
    // fields per volt of the incident wave: DFT·Δt / (a·√Z)
    for fp in fields.iter_mut() {
        let (a, _) = wave(ex, fp.freq);
        let zr = c.ports[ex].r.sqrt();
        let (ar, ai) = (a.0 * zr, a.1 * zr);
        let den = ar * ar + ai * ai;
        for q in 0..fp.re.len() {
            let (xr, xi) = (fp.re[q] as f64 * dt, fp.im[q] as f64 * dt);
            fp.re[q] = ((xr * ar + xi * ai) / den) as f32;
            fp.im[q] = ((xi * ar - xr * ai) / den) as f32;
        }
    }
    // volume: peak phasors for 1 W incident (½|a|² = 1 W): DFT·Δt·every·√2 / a
    if let Some(vf) = volume.as_mut() {
        let w = dt * vf.every as f64 * std::f64::consts::SQRT_2;
        for (fi, &f) in vf.freqs.clone().iter().enumerate() {
            let (a, _) = wave(ex, f);
            let den = a.0 * a.0 + a.1 * a.1;
            for comp in 0..6 {
                let q = fi * 6 + comp;
                for (xr, xi) in vf.re[q].iter_mut().zip(vf.im[q].iter_mut()) {
                    let (r, i) = (*xr as f64 * w, *xi as f64 * w);
                    *xr = ((r * a.0 + i * a.1) / den) as f32;
                    *xi = ((i * a.0 - r * a.1) / den) as f32;
                }
            }
        }
    }
    (RunResult { excited: ex, steps, dt, seconds: secs, s, fields }, volume)
}

/// One excitation of port `ex` with the volume field output of `vol` (the 3D field view); the S column of that excitation on the case's `nf` points.
pub fn simulate_volume(
    c: &Case,
    mesh: Option<Mesh>,
    ex: usize,
    vol: &VolumeSpec,
    on_progress: &mut dyn FnMut(usize, usize, f64),
) -> (Result, VolumeField) {
    let m = mesh.unwrap_or_else(|| make_mesh(c));
    let freq: Vec<f64> = (0..c.nf).map(|i| c.fmax * (i as f64 + 1.0) / c.nf as f64).collect();
    let (run, v) = excite(c, &m, &freq, ex, false, Some(vol), on_progress);
    let r = Result { name: c.name.clone(), cells: m.x.len() * m.y.len() * m.z.len(), mesh: m, freq, runs: vec![run] };
    (r, v.expect("volume requested"))
}

/// Header fields of a volume blob: the run's S column (on the case's frequency points) and size.
pub fn volume_header(r: &Result) -> serde_json::Value {
    let run = &r.runs[0];
    serde_json::json!({ "name": r.name, "cells": r.cells, "freq": r.freq, "s": run.s, "excited": run.excited,
        "steps": run.steps, "dt": run.dt, "seconds": run.seconds })
}

#[cfg(not(target_arch = "wasm32"))]
fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}
#[cfg(target_arch = "wasm32")]
fn now() -> f64 {
    0.0
}

// --- wasm interface (feasibility: one run per call) --------------------------------------
#[cfg(target_arch = "wasm32")]
mod wasm {
    use std::cell::RefCell;
    thread_local! {
        static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }
    #[no_mangle]
    pub extern "C" fn fd_alloc(n: usize) -> *mut u8 {
        let mut v = Vec::<u8>::with_capacity(n.max(1));
        let p = v.as_mut_ptr();
        std::mem::forget(v);
        p
    }
    #[no_mangle]
    pub extern "C" fn fd_free(p: *mut u8, n: usize) {
        unsafe { drop(Vec::from_raw_parts(p, 0, n.max(1))) }
    }
    #[no_mangle]
    pub extern "C" fn fd_out_ptr() -> *const u8 {
        OUT.with(|o| o.borrow().as_ptr())
    }
    #[no_mangle]
    pub extern "C" fn fd_out_len() -> usize {
        OUT.with(|o| o.borrow().len())
    }
    /// Input: {"case": Case, "mesh": Mesh | null}. Output: Result (JSON) or {"error"}.
    #[no_mangle]
    pub extern "C" fn fd_run(p: *const u8, n: usize) -> i32 {
        let txt = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p, n) }).into_owned();
        let res = (|| -> std::result::Result<String, String> {
            let v: serde_json::Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
            let case: super::Case = serde_json::from_value(v["case"].clone()).map_err(|e| e.to_string())?;
            case.validate()?;
            let mesh: Option<super::Mesh> = serde_json::from_value(v["mesh"].clone()).ok();
            let r = super::simulate(&case, mesh, &mut |_, _, _| {});
            Ok(serde_json::to_string(&r).unwrap())
        })();
        let (code, s) = match res {
            Ok(s) => (0, s),
            Err(e) => (1, serde_json::json!({ "error": e }).to_string()),
        };
        OUT.with(|o| *o.borrow_mut() = s.into_bytes());
        code
    }
    /// The 3D field view: input {"case", "mesh" | null, "volume": VolumeSpec, "port"}; output the
    /// binary blob of `VolumeField::to_bytes` (the S column in its header) or {"error"} (JSON).
    #[no_mangle]
    pub extern "C" fn fd_run_volume(p: *const u8, n: usize) -> i32 {
        let txt = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p, n) }).into_owned();
        let res = (|| -> std::result::Result<Vec<u8>, String> {
            let v: serde_json::Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
            let case: super::Case = serde_json::from_value(v["case"].clone()).map_err(|e| e.to_string())?;
            case.validate()?;
            let mesh: Option<super::Mesh> = serde_json::from_value(v["mesh"].clone()).ok();
            let spec: super::VolumeSpec = serde_json::from_value(v["volume"].clone()).map_err(|e| e.to_string())?;
            let port = v["port"].as_u64().unwrap_or(0) as usize;
            drop(txt);
            let (r, vf) = super::simulate_volume(&case, mesh, port, &spec, &mut |_, _s, _db| {
                #[cfg(feature = "field-view")]
                // SAFETY: an imported JS function taking two numbers, no memory access
                unsafe {
                    fd_progress(_s as u32, _db)
                }
            });
            Ok(vf.to_bytes(super::volume_header(&r)))
        })();
        let (code, s) = match res {
            Ok(b) => (0, b),
            Err(e) => (1, serde_json::json!({ "error": e }).to_string().into_bytes()),
        };
        OUT.with(|o| *o.borrow_mut() = s);
        code
    }
    #[cfg(feature = "field-view")]
    #[link(wasm_import_module = "env")]
    extern "C" {
        /// progress of `fd_run_volume` (every 200 steps): time step and field energy below its maximum (dB)
        fn fd_progress(step: u32, energy_db: f64);
    }
    /// The 3D field view's estimate before a run: input {"case"}; output the mesh lines of `make_mesh` (JSON, PML included) or {"error"}.
    #[cfg(feature = "field-view")]
    #[no_mangle]
    pub extern "C" fn fd_mesh(p: *const u8, n: usize) -> i32 {
        let txt = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p, n) }).into_owned();
        let res = (|| -> std::result::Result<String, String> {
            let v: serde_json::Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
            let case: super::Case = serde_json::from_value(v["case"].clone()).map_err(|e| e.to_string())?;
            case.validate()?;
            Ok(serde_json::to_string(&super::make_mesh(&case)).unwrap())
        })();
        let (code, s) = match res {
            Ok(s) => (0, s),
            Err(e) => (1, serde_json::json!({ "error": e }).to_string()),
        };
        OUT.with(|o| *o.borrow_mut() = s.into_bytes());
        code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 6 mm microstrip, 50 Ω ports: low reflection, small loss, |S11|² + |S21|² ≤ 1.
    #[test]
    fn short_microstrip() {
        let w = 0.35;
        let c: Case = serde_json::from_value(serde_json::json!({
            "name": "t", "domain": [-4.0, -2.5, -1.0, 4.0, 2.5, 2.2], "board": [-3.5, -2.0, 3.5, 2.0],
            "layers": [{"z0": 0.0, "z1": 0.2, "er": 4.3, "tand": 0.0}],
            "sheets": [{"z": 0.0, "rect": [-3.5, -2.0, 3.5, 2.0]}, {"z": 0.2, "rect": [-3.0, -w / 2.0, 3.0, w / 2.0]}],
            "ports": [{"x": -3.0, "y0": -w / 2.0, "y1": w / 2.0, "z0": 0.0, "z1": 0.2}, {"x": 3.0, "y0": -w / 2.0, "y1": w / 2.0, "z0": 0.0, "z1": 0.2}],
            "fmax": 10e9, "mesh": {"dfine": 0.05}, "end_db": -35, "max_steps": 20000, "excite": [0], "nf": 20
        }))
        .unwrap();
        let r = simulate(&c, None, &mut |_, _, _| {});
        let s = &r.runs[0].s;
        let db = |x: (f64, f64)| 20.0 * x.0.hypot(x.1).log10();
        for k in [1, 9, 19] {
            let (s11, s21) = (db(s[0][k]), db(s[1][k]));
            eprintln!("{:.1} GHz: S11 {s11:.1} dB, S21 {s21:.2} dB", r.freq[k] / 1e9);
            assert!(s11 < -12.0 && s21 > -0.6 && s21 < 0.05, "{s11} {s21}");
        }
    }

    /// The same microstrip as `short_microstrip`, turned to run along y (ports with `x1`) and with
    /// the ground plane as a polygon sheet (a fractured outline with a far-away square hole):
    /// S equals the rectangle case.
    #[test]
    fn polygon_plane_and_y_ports() {
        let w = 0.35;
        let base = serde_json::json!({
            "name": "t", "domain": [-4.0, -2.5, -1.0, 4.0, 2.5, 2.2], "board": [-3.5, -2.0, 3.5, 2.0],
            "layers": [{"z0": 0.0, "z1": 0.2, "er": 4.3, "tand": 0.0}],
            "sheets": [{"z": 0.0, "rect": [-3.5, -2.0, 3.5, 2.0]}, {"z": 0.2, "rect": [-3.0, -w / 2.0, 3.0, w / 2.0]}],
            "ports": [{"x": -3.0, "y0": -w / 2.0, "y1": w / 2.0, "z0": 0.0, "z1": 0.2}, {"x": 3.0, "y0": -w / 2.0, "y1": w / 2.0, "z0": 0.0, "z1": 0.2}],
            "fmax": 10e9, "mesh": {"dfine": 0.05, "thirds": true}, "end_db": -35, "max_steps": 20000, "excite": [0], "nf": 20
        });
        let c0: Case = serde_json::from_value(base.clone()).unwrap();
        // turned by 90°: x → y, y → −x
        let mut t = base.clone();
        t["domain"] = serde_json::json!([-2.5, -4.0, -1.0, 2.5, 4.0, 2.2]);
        t["board"] = serde_json::json!([-2.0, -3.5, 2.0, 3.5]);
        // plane: a fractured outline reaching beyond the rect, its hole outside the rect, and a
        // second ring with a hole of its own (even-odd), so the copper inside the rect is solid
        let ring = vec![
            [-2.0, -3.5],
            [2.4, -3.5],
            [2.4, 0.0],
            [2.2, 0.0],
            [2.2, 0.4],
            [2.3, 0.4],
            [2.3, 0.0],
            [2.4, 0.0],
            [2.4, 3.5],
            [-2.0, 3.5],
        ];
        let r2 = vec![[2.05, -1.0], [2.35, -1.0], [2.35, -0.5], [2.05, -0.5]];
        t["sheets"] = serde_json::json!([{"z": 0.0, "rect": [-2.0, -3.5, 2.0, 3.5], "polys": [ring, r2]}, {"z": 0.2, "rect": [-w / 2.0, -3.0, w / 2.0, 3.0]}]);
        t["ports"] = serde_json::json!([{"x": -w / 2.0, "x1": w / 2.0, "y0": -3.0, "y1": -3.0, "z0": 0.0, "z1": 0.2}, {"x": -w / 2.0, "x1": w / 2.0, "y0": 3.0, "y1": 3.0, "z0": 0.0, "z1": 0.2}]);
        let c1: Case = serde_json::from_value(t).unwrap();
        let (r0, r1) = (simulate(&c0, None, &mut |_, _, _| {}), simulate(&c1, None, &mut |_, _, _| {}));
        assert_eq!(r0.cells, r1.cells);
        for k in [1, 9, 19] {
            for i in 0..2 {
                let (a, b) = (r0.runs[0].s[i][k], r1.runs[0].s[i][k]);
                assert!((a.0 - b.0).abs() < 2e-3 && (a.1 - b.1).abs() < 2e-3, "S{}1 at {k}: {a:?} {b:?}", i + 1);
            }
        }
    }

    /// Clustered feature lines leave no cell below 0.7 · dfine: one sliver would set the time
    /// step of the whole run.
    #[test]
    fn no_sliver_cells() {
        let fine = 0.035;
        // three soft lines (refinement of polygon traces in the ThunderScope M.2 cut-out): the
        // first two join a group, its mean lands 0.018 mm from the third
        let mut fixed: Vec<(f64, f64, bool)> = vec![
            (-1.0, 0.17, false),
            (1.0, 0.17, false),
            (-0.1625, fine, true),
            (-0.1315, fine, true),
            (-0.129, fine, true),
        ];
        let v = grade(&mut fixed, 0.17, 1.4);
        let dmin = v.windows(2).map(|w| w[1] - w[0]).fold(f64::INFINITY, f64::min);
        assert!(dmin >= 0.7 * fine - 1e-12, "smallest cell {dmin}");
    }

    /// A trace (polygon copper) of another net that runs out of the window into the PML, as in
    /// a board cut-out: the run decays. Smoke test of the rule that partial edges lie strictly
    /// inside the domain (with partial edges in the PML or on the domain faces, next to regular
    /// faces, the ThunderScope M.2 cut-out and a coarse mesh of REFINOUT2,
    /// a quick-mesh copy of the board case BV_ts_refinout2, grew without bound).
    #[test]
    fn trace_into_pml_stable() {
        let mut cap: Vec<[f64; 2]> = Vec::new();
        for (cy, a0) in [(-2.4f64, 0.0f64), (0.5, std::f64::consts::PI)] {
            for k in 0..=8 {
                let t = a0 + std::f64::consts::PI * k as f64 / 8.0;
                cap.push([0.3 + 0.095 * t.cos(), cy - 0.095 * t.sin()]);
            }
        }
        let c: Case = serde_json::from_value(serde_json::json!({
            "name": "pml", "domain": [-1.5, -1.5, -0.6, 1.5, 1.5, 0.8], "board": [-1.5, -1.5, 1.5, 1.5],
            "layers": [{"z0": 0.0, "z1": 0.2, "er": 4.0}],
            "sheets": [{"z": 0.0, "rect": [-1.5, -1.5, 1.5, 1.5]}, {"z": 0.2, "rect": [0.0, -2.6, 0.6, 0.7], "polys": [cap]}],
            "ports": [{"x": 0.2, "x1": 0.4, "y0": 0.4, "y1": 0.4, "z0": 0.0, "z1": 0.2}],
            "fmax": 30e9, "mesh": {"dfine": 0.05, "dmax": 0.1}, "end_db": -300, "max_steps": 6001, "nf": 4
        }))
        .unwrap();
        let mut last = 0.0;
        simulate(&c, None, &mut |_, s, db| {
            if s > 3000 {
                last = db
            }
        });
        assert!(last < -30.0, "energy {last} dB");
    }

    /// A lone pad (a disc in a plane) with conformal metal: the energy must decay, not grow
    /// (every face touching a partially free edge needs its free length).
    #[test]
    fn conformal_pad_stable() {
        let c: Case = serde_json::from_value(serde_json::json!({
            "name": "pad", "domain": [-1.5, -1.5, 0.0, 1.5, 1.5, 1.0], "board": [-1.5, -1.5, 1.5, 1.5],
            "layers": [{"z0": 0.0, "z1": 1.0, "er": 4.0}],
            "vias": [{"x": 0.0, "y": 0.0, "r": 0.0, "z0": 0.5, "z1": 0.5, "pad_r": 0.33, "pads": [0.5]}],
            "ports": [{"x": 1.0, "y0": 0.0, "y1": 0.0, "z0": 0.0, "z1": 0.5}],
            "fmax": 30e9, "mesh": {"dfine": 0.05, "dmax": 0.1}, "boundary": "pec", "end_db": -300, "max_steps": 12001, "nf": 4
        }))
        .unwrap();
        let mut last = 0.0;
        simulate(&c, None, &mut |_, s, db| {
            if s > 4000 {
                last = db
            }
        });
        assert!(last < -20.0, "energy {last} dB");
    }

    /// Cylindrical cavity R = 3 mm, εr 4, 0.1 mm cells, conformal wall: TM010 within 0.2 % of
    /// the analytic 2.404826·c / (2π R √εr) = 19.124 GHz.
    #[test]
    fn cavity_resonance_conformal() {
        let m = 3.4;
        let c: Case = serde_json::from_value(serde_json::json!({
            "name": "cav", "domain": [-m, -m, 0.0, m, m, 0.5], "board": [-m, -m, m, m],
            "layers": [{"z0": 0.0, "z1": 0.5, "er": 4.0, "tand": 0.03}],
            "sheets": [{"z": 0.0, "rect": [-m, -m, m, m]}, {"z": 0.5, "rect": [-m, -m, m, m]}],
            "vias": [{"x": 0.0, "y": 0.0, "r": 3.0, "z0": 0.0, "z1": 0.5, "outer": true}],
            "ports": [{"x": 1.5, "y0": 0.0, "y1": 0.0, "z0": 0.0, "z1": 0.5}],
            "fmax": 30e9, "mesh": {"dfine": 0.1, "dmax": 0.1}, "boundary": "pec", "end_db": -60, "max_steps": 60000, "nf": 3000
        }))
        .unwrap();
        let r = simulate(&c, None, &mut |_, _, _| {});
        let re: Vec<f64> = r.runs[0].s[0]
            .iter()
            .map(|&(a, b)| {
                // Z = 50 (1 + S) / (1 − S)
                let (nr, ni, dr, di) = (1.0 + a, b, 1.0 - a, -b);
                50.0 * (nr * dr + ni * di) / (dr * dr + di * di)
            })
            .collect();
        let (lo, hi) = (r.freq.iter().position(|&f| f > 17e9).unwrap(), r.freq.iter().position(|&f| f > 21e9).unwrap());
        let k = (lo..hi).max_by(|&a, &b| re[a].total_cmp(&re[b])).unwrap();
        let fa = 2.404826 * C0 / (2.0 * std::f64::consts::PI * 3e-3 * 2.0);
        let err = (r.freq[k] / fa - 1.0).abs();
        eprintln!("cavity {:.3} GHz, analytic {:.3} GHz", r.freq[k] / 1e9, fa / 1e9);
        assert!(err < 0.002, "{err}");
    }

    /// Port at a 1 mm microstrip, a series 10 Ω + 1 nH + 1 pF to ground at its end: the series
    /// resonance with the line's own 0.35 nH lies at 1/(2π√(1.35 nH · 1 pF)) = 4.33 GHz, Re Z ≈ 10 Ω.
    #[test]
    fn lumped_rlc() {
        let w = 0.35;
        let c: Case = serde_json::from_value(serde_json::json!({
            "name": "rlc", "domain": [-1.5, -1.5, -0.5, 1.5, 1.5, 1.2], "board": [-1.5, -1.5, 1.5, 1.5],
            "layers": [{"z0": 0.0, "z1": 0.2, "er": 4.3}],
            "sheets": [{"z": 0.0, "rect": [-1.5, -1.5, 1.5, 1.5]}, {"z": 0.2, "rect": [-0.5, -w / 2.0, 0.5, w / 2.0]}],
            "ports": [{"x": -0.5, "y0": -w / 2.0, "y1": w / 2.0, "z0": 0.0, "z1": 0.2}],
            "lumped": [{"x": 0.5, "y0": -w / 2.0, "y1": w / 2.0, "z0": 0.0, "z1": 0.2, "r": 10.0, "l": 1e-9, "c": 1e-12}],
            "fmax": 15e9, "mesh": {"dfine": 0.05}, "end_db": -50, "max_steps": 100000, "nf": 300
        }))
        .unwrap();
        let r = simulate(&c, None, &mut |_, _, _| {});
        let z: Vec<(f64, f64)> = r.runs[0].s[0]
            .iter()
            .map(|&(a, b)| {
                let (nr, ni, dr, di) = (1.0 + a, b, 1.0 - a, -b);
                let d = dr * dr + di * di;
                (50.0 * (nr * dr + ni * di) / d, 50.0 * (ni * dr - nr * di) / d)
            })
            .collect();
        // first sign change of Im Z from − to +
        let k = (1..z.len()).find(|&k| z[k - 1].1 < 0.0 && z[k].1 >= 0.0).unwrap();
        eprintln!("series resonance {:.3} GHz, Re {:.2} Ω", r.freq[k] / 1e9, z[k].0);
        assert!((r.freq[k] / 4.33e9 - 1.0).abs() < 0.03 && (z[k].0 - 10.0).abs() < 1.5);
    }

    /// Volume output: on the lossless microstrip of `short_microstrip`, the
    /// Poynting flux through the plane x = 0 equals the power the port delivers, 1 − |S11|², and the
    /// sampled DFT (automatic interval) equals the one of every step.
    #[test]
    fn volume_power_flux() {
        let w = 0.35;
        let c: Case = serde_json::from_value(serde_json::json!({
            "name": "t", "domain": [-4.0, -2.5, -1.0, 4.0, 2.5, 2.2], "board": [-3.5, -2.0, 3.5, 2.0],
            "layers": [{"z0": 0.0, "z1": 0.2, "er": 4.3, "tand": 0.0}],
            "sheets": [{"z": 0.0, "rect": [-3.5, -2.0, 3.5, 2.0]}, {"z": 0.2, "rect": [-3.0, -w / 2.0, 3.0, w / 2.0]}],
            "ports": [{"x": -3.0, "y0": -w / 2.0, "y1": w / 2.0, "z0": 0.0, "z1": 0.2}, {"x": 3.0, "y0": -w / 2.0, "y1": w / 2.0, "z0": 0.0, "z1": 0.2}],
            "fmax": 10e9, "mesh": {"dfine": 0.05}, "end_db": -35, "max_steps": 20000, "nf": 20
        }))
        .unwrap();
        let spec = |every: usize| VolumeSpec { freqs: vec![5e9], stride: 1, every };
        let (r, v) = simulate_volume(&c, None, 0, &spec(0), &mut |_, _, _| {});
        let (_, v1) = simulate_volume(&c, None, 0, &spec(1), &mut |_, _, _| {});
        assert!(v.every > 10 && v1.every == 1);
        let (ny, nz) = (v.y.len(), v.z.len());
        let id = |i: usize, j: usize, k: usize| (i * ny + j) * nz + k;
        let i = v.x.iter().enumerate().min_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
        let cx = |q: usize, n: usize| (v.re[q][n] as f64, v.im[q][n] as f64);
        // H at x_i: mean of the two half cells; ½ Re(a · conj(b))
        let hm = |q: usize, j: usize, k: usize| {
            let (a, b) = (cx(q, id(i - 1, j, k)), cx(q, id(i, j, k)));
            (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1))
        };
        let re = |a: (f64, f64), b: (f64, f64)| 0.5 * (a.0 * b.0 + a.1 * b.1);
        let dual = |l: &[f64], l1: &[f64], k: usize| 0.5 * ((l1[k] - l[k]) + if k > 0 { l[k] - l[k - 1] } else { 0.0 });
        let mut p = 0.0;
        for j in 1..ny - 1 {
            for k in 1..nz - 1 {
                let (dy, dz) = ((v.y1[j] - v.y[j]) * 1e-3, (v.z1[k] - v.z[k]) * 1e-3);
                let (dyd, dzd) = (dual(&v.y, &v.y1, j) * 1e-3, dual(&v.z, &v.z1, k) * 1e-3);
                p += re(cx(1, id(i, j, k)), hm(5, j, k)) * dy * dzd; // Ey Hz*
                p -= re(cx(2, id(i, j, k)), hm(4, j, k)) * dyd * dz; // Ez Hy*
            }
        }
        let k5 = r.freq.iter().position(|&f| (f - 5e9).abs() < 1.0).unwrap();
        let s11 = r.runs[0].s[0][k5];
        let pin = 1.0 - (s11.0 * s11.0 + s11.1 * s11.1);
        eprintln!("flux at x = 0: {p:.4} W, 1 - |S11|² = {pin:.4} W");
        assert!((p / pin - 1.0).abs() < 0.02, "{p} {pin}");
        let (mut num, mut den) = (0.0f64, 0.0f64);
        for q in 0..6 {
            for n in 0..v.re[q].len() {
                let (a, b) = (cx(q, n), (v1.re[q][n] as f64, v1.im[q][n] as f64));
                num += (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2);
                den += b.0 * b.0 + b.1 * b.1;
            }
        }
        assert!((num / den).sqrt() < 1e-3, "sampled DFT off by {}", (num / den).sqrt());
    }

    /// Energy (dB below its maximum, every 200 steps) of a run of the first port: (step, dB).
    fn energy_history(c: &Case, mesh: Option<Mesh>) -> (Result, Vec<(usize, f64)>) {
        let mut hist = Vec::new();
        let r = simulate(c, mesh, &mut |_, s, db| hist.push((s, db)));
        (r, hist)
    }

    /// The largest energy over the last 40 % of a run and the last value (dB), the pulse long
    /// over: a run that grows again shows it in both.
    fn tail(hist: &[(usize, f64)]) -> (f64, f64) {
        let from = hist.last().map_or(0, |x| x.0) * 3 / 5;
        let late = hist.iter().filter(|x| x.0 >= from).map(|x| x.1).fold(f64::NEG_INFINITY, f64::max);
        (late, hist.last().map_or(0.0, |x| x.1))
    }

    fn power(r: &Result, k: usize) -> f64 {
        let s = &r.runs[0].s;
        (0..s.len()).map(|i| s[i][k].0 * s[i][k].0 + s[i][k].1 * s[i][k].1).sum()
    }

    /// Thick copper against zero thickness on the microstrip of `short_microstrip` (35 µm on the
    /// trace and the plane, the faces where the zero-thickness sheets were): the line's impedance
    /// and effective permittivity, from S of the 6 mm line, both drop by a few percent
    /// (Hammerstad–Jensen with Wheeler's thickness correction: −4.8 % and −3.8 % at these sizes;
    /// the 50 µm mesh, one cell through the copper, gives about half). The lossless thick line
    /// keeps |S11|² + |S21|² = 1.
    #[test]
    fn thick_microstrip_trend() {
        let w = 0.35;
        let line = |t: f64| -> (f64, f64, f64) {
            let c: Case = serde_json::from_value(serde_json::json!({
                "name": "t", "domain": [-4.0, -2.5, -1.0, 4.0, 2.5, 2.2], "board": [-3.5, -2.0, 3.5, 2.0],
                "layers": [{"z0": 0.0, "z1": 0.2, "er": 4.3, "tand": 0.0}],
                "sheets": [{"z": -t / 2.0, "t": t, "rect": [-3.5, -2.0, 3.5, 2.0]}, {"z": 0.2 + t / 2.0, "t": t, "rect": [-3.0, -w / 2.0, 3.0, w / 2.0]}],
                "ports": [{"x": -3.0, "y0": -w / 2.0, "y1": w / 2.0, "z0": 0.0, "z1": 0.2}, {"x": 3.0, "y0": -w / 2.0, "y1": w / 2.0, "z0": 0.0, "z1": 0.2}],
                "fmax": 10e9, "mesh": {"dfine": 0.05}, "end_db": -35, "max_steps": 20000, "excite": [0], "nf": 20, "threads": 2
            }))
            .unwrap();
            c.validate().unwrap();
            let r = simulate(&c, None, &mut |_, _, _| {});
            // the line between the ports from S (ABCD of a uniform line): Zc and β at 5 GHz
            let k = 9;
            let (s11, s21) = (r.runs[0].s[0][k], r.runs[0].s[1][k]);
            let cm = |a: (f64, f64), b: (f64, f64)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
            let cd = |a: (f64, f64), b: (f64, f64)| {
                let d = b.0 * b.0 + b.1 * b.1;
                ((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)
            };
            let csqrt = |a: (f64, f64)| {
                let (m, ph) = (a.0.hypot(a.1).sqrt(), a.1.atan2(a.0) / 2.0);
                (m * ph.cos(), m * ph.sin())
            };
            let (p, q) =
                (cm((1.0 + s11.0, s11.1), (1.0 + s11.0, s11.1)), cm((1.0 - s11.0, -s11.1), (1.0 - s11.0, -s11.1)));
            let s2 = cm(s21, s21);
            let z = csqrt(cd((p.0 - s2.0, p.1 - s2.1), (q.0 - s2.0, q.1 - s2.1)));
            let s11sq = cm(s11, s11);
            let ch = cd((1.0 - s11sq.0 + s2.0, -s11sq.1 + s2.1), (2.0 * s21.0, 2.0 * s21.1));
            // βl = arccos of the real part (the line is short and nearly lossless)
            let beta = ch.0.clamp(-1.0, 1.0).acos() / 6e-3;
            let eeff = (beta * C0 / (2.0 * std::f64::consts::PI * r.freq[k])).powi(2);
            (50.0 * z.0, eeff, power(&r, k))
        };
        let ((z0, e0, _), (z1, e1, p1)) = (line(0.0), line(0.035));
        eprintln!("Zc {z0:.2} → {z1:.2} Ω, εeff {e0:.3} → {e1:.3}, |S11|² + |S21|² {p1:.4}");
        assert!(z1 / z0 > 0.95 && z1 / z0 < 0.99, "Zc {z0} {z1}");
        assert!(e1 / e0 > 0.95 && e1 / e0 < 0.99, "εeff {e0} {e1}");
        assert!((p1 - 1.0).abs() < 2e-3, "{p1}");
    }

    /// A via between thick traces on two layers through a thick plane, with a solder-mask block
    /// over the top copper, lossless.
    fn thick_via(conformal: bool, boundary: &str, steps: usize) -> Case {
        serde_json::from_value(serde_json::json!({
            "name": "thick via", "domain": [-0.9, -0.9, -0.4, 0.9, 0.9, 0.8], "board": [-0.9, -0.9, 0.9, 0.9],
            "layers": [{"z0": 0.0175, "z1": 0.2, "er": 3.6}, {"z0": 0.2, "z1": 0.3825, "er": 3.6}],
            "blocks": [{"z0": 0.3825, "z1": 0.43, "er": 3.3, "rect": [-0.9, -0.9, 0.9, 0.9], "cell": 0.0125}],
            "sheets": [{"z": 0.0, "t": 0.035, "rect": [-0.8, -0.08, 0.0, 0.08]},
                       {"z": 0.2, "t": 0.018, "rect": [-0.9, -0.9, 0.9, 0.9], "holes": [[0.0, 0.0, 0.3]]},
                       {"z": 0.4, "t": 0.035, "rect": [0.0, -0.08, 0.8, 0.08]}],
            "vias": [{"x": 0.0, "y": 0.0, "r": 0.1, "z0": -0.0175, "z1": 0.4175, "pad_r": 0.2, "pads": [0.0, 0.4]}],
            "ports": [{"x": -0.7, "y0": -0.08, "y1": 0.08, "z0": 0.191, "z1": 0.0175}, {"x": 0.7, "y0": -0.08, "y1": 0.08, "z0": 0.209, "z1": 0.3825}],
            "fmax": 20e9, "mesh": {"dfine": 0.05}, "end_db": -300, "max_steps": steps, "excite": [0], "nf": 20,
            "conformal": conformal, "conformal_polys": conformal, "boundary": boundary
        }))
        .unwrap()
    }

    /// The thick via in every combination of conformal or staircased metal and PML or the
    /// absorbing boundary: the energy decays and does not come back, and the lossless transition
    /// passes no more power than it gets (some leaves into the boundary).
    fn thick_via_stable(conformal: bool, boundary: &str) {
        let c = thick_via(conformal, boundary, 15001);
        c.validate().unwrap();
        let (r, hist) = energy_history(&c, None);
        let (late, last) = tail(&hist);
        let p: Vec<f64> = [1, 4, 9, 19].iter().map(|&k| power(&r, k)).collect();
        eprintln!("conformal {conformal}, {boundary}: energy at most {late:.1} dB over the last 40 %, {last:.1} dB at the end; |S11|² + |S21|² {p:.3?}");
        assert!(late < -40.0 && last < -50.0, "{late} {last}");
        assert!(p.iter().all(|&x| x < 1.003 && x > 0.8), "{p:?}");
    }
    #[test]
    fn thick_via_conformal_pml() {
        thick_via_stable(true, "pml");
    }
    #[test]
    fn thick_via_conformal_mur() {
        thick_via_stable(true, "mur");
    }
    #[test]
    fn thick_via_staircase_pml() {
        thick_via_stable(false, "pml");
    }
    #[test]
    fn thick_via_staircase_mur() {
        thick_via_stable(false, "mur");
    }

    /// A board in air under the absorbing boundary (a plane, a pad and a trace on the bottom, the
    /// board 0.2 mm short of the domain faces): Mur's first-order condition on E, used for "mur"
    /// before, made this run grow from about step 12000 (it feeds evanescent fields at the faces);
    /// the resistive sheet only absorbs.
    #[test]
    fn absorbing_boundary_board_in_air() {
        let c: Case = serde_json::from_value(serde_json::json!({
            "name": "board in air", "domain": [0.0, -3.0, -0.6, 3.0, 4.0, 0.8], "board": [0.2, -2.8, 2.8, 3.8],
            "layers": [{"z0": 0.0, "z1": 0.1, "er": 3.2, "tand": 0.02}, {"z0": 0.1, "z1": 0.38, "er": 3.6, "tand": 0.02}],
            "sheets": [{"z": 0.0, "rect": [1.35, -1.47, 1.65, 0.07]}, {"z": 0.0, "rect": [1.4, 0.02, 1.6, 3.5]},
                       {"z": 0.1, "rect": [0.2, -2.8, 2.8, 3.8]}],
            "ports": [{"x": 1.35, "x1": 1.65, "y0": 0.02, "y1": 0.02, "z0": 0.0, "z1": 0.1, "r": 42.5},
                      {"x": 1.4, "x1": 1.6, "y0": 3.4, "y1": 3.4, "z0": 0.0, "z1": 0.1, "r": 42.5}],
            "fmax": 20e9, "mesh": {"dfine": 0.025}, "end_db": -300, "max_steps": 18001, "excite": [0], "nf": 4,
            "boundary": "mur", "conformal": false, "conformal_polys": false
        }))
        .unwrap();
        let (_, hist) = energy_history(&c, None);
        let (late, last) = tail(&hist);
        eprintln!("energy at most {late:.1} dB over the last 40 %, {last:.1} dB at the end");
        assert!(late < -40.0 && last < -65.0, "{late} {last}");
    }

    /// Regression cases cut from the ThunderScope lane (`tests/data`, a CERN-OHL-P-2.0 board): with
    /// the plain CPML (`"pml_loss": 0`) both grow without bound from about step 8000 – a mode of
    /// the metal that continues through the PML (a via cut by the domain face in the first, thick
    /// inner-layer copper at the face in the second), which the stretching amplifies.
    fn lane_case(name: &str, steps: usize) -> Case {
        let text = match name {
            "edge_via" => include_str!("../tests/data/lane_edge_via.json"),
            _ => include_str!("../tests/data/lane_thick_edge.json"),
        };
        let mut c: Case = serde_json::from_str(text).unwrap();
        (c.max_steps, c.end_db, c.nf, c.excite) = (steps, -300.0, 4, Some(vec![0]));
        c
    }
    #[test]
    fn lane_edge_via_pml() {
        let c = lane_case("edge_via", 14001);
        c.validate().unwrap();
        let (_, hist) = energy_history(&c, None);
        let (late, last) = tail(&hist);
        eprintln!("energy at most {late:.1} dB over the last 40 %, {last:.1} dB at the end");
        assert!(late < -40.0 && last < -60.0, "{late} {last}");
    }
    #[test]
    fn lane_thick_edge_pml() {
        let c = lane_case("thick_edge", 14001);
        c.validate().unwrap();
        let mesh: Mesh = serde_json::from_str(include_str!("../tests/data/lane_thick_edge.mesh.json")).unwrap();
        let (_, hist) = energy_history(&c, Some(mesh));
        let (late, last) = tail(&hist);
        eprintln!("energy at most {late:.1} dB over the last 40 %, {last:.1} dB at the end");
        assert!(late < -30.0 && last < -45.0, "{late} {last}");
    }
    /// The first lane case under the absorbing boundary (the via cut by the domain face puts
    /// conformal faces on it, see `update_operator_symmetric`): it decays as well.
    #[test]
    fn lane_edge_via_mur() {
        let mut c = lane_case("edge_via", 12001);
        c.boundary = "mur".into();
        let (_, hist) = energy_history(&c, None);
        let (late, last) = tail(&hist);
        eprintln!("energy at most {late:.1} dB over the last 40 %, {last:.1} dB at the end");
        assert!(late < -40.0 && last < -55.0, "{late} {last}");
    }

    /// The update is a symmetric (energy-conserving) operator: for every H face f and its edges e,
    /// W_e·C_ef = −V_f·D_fe with one V_f per face, C the E update's curl (interior edges and the
    /// absorbing boundary's), D the H update's (regular and conformal), W_e = A*_e·L_e. Checked
    /// through the actual update functions on unit vectors, on the faces whose edges all lie in
    /// `xy` (x0, y0, x1, y1). Returns (faces checked, inconsistent ones).
    fn check_symmetric(c: &Case, m: &Mesh, xy: [f64; 4]) -> (usize, usize) {
        let su = setup(c, m, 1);
        let g = &su.g;
        let n = g.nx * g.ny * g.nz;
        let bset: std::collections::HashSet<(usize, usize)> =
            su.bedges.iter().map(|b| (b.comp as usize, b.id)).collect();
        let live = |a: usize, q: usize| su.cb[a][q] > 0.0 || bset.contains(&(a, q));
        let inside = |q: usize| {
            let (x, y) = (m.x[q / (g.ny * g.nz)], m.y[(q / g.nz) % g.ny]);
            x >= xy[0] && x <= xy[2] && y >= xy[1] && y <= xy[3]
        };
        let inv = |v: &[f64]| v.iter().map(|x| (1.0 / x) as f32).collect::<Vec<f32>>();
        let (ip, id) = ([inv(&g.dx), inv(&g.dy), inv(&g.dz)], [inv(&g.dxd), inv(&g.dyd), inv(&g.dzd)]);
        let unit: [Vec<f32>; 3] =
            std::array::from_fn(|a| (0..n).map(|q| if su.cb[a][q] > 0.0 { 1.0 } else { 0.0 }).collect());
        let zero3 = || [vec![0f32; n], vec![0f32; n], vec![0f32; n]];
        type Pairs = std::collections::HashMap<((usize, usize), (usize, usize)), f64>;
        // D: H from a unit E edge
        let (mut d, mut cols): (Pairs, std::collections::HashSet<(usize, usize)>) = Default::default();
        for a in 0..3 {
            for q in (0..n).filter(|&q| live(a, q) && inside(q)) {
                cols.insert((a, q));
                let (mut e, mut h) = (zero3(), zero3());
                e[a][q] = 1.0;
                par_update(g, 1, &mut h, |hs, i0, i1| update_h(g, hs, i0, i1, &e, 1.0, &ip[0], &ip[1], &ip[2]));
                for (comp, idf, terms) in &su.conf {
                    h[*comp][*idf] += terms.iter().map(|&(ec, eid, w)| w * e[ec][eid]).sum::<f32>();
                }
                for b in 0..3 {
                    for f in (0..n).filter(|&f| h[b][f] != 0.0) {
                        d.insert(((b, f), (a, q)), -h[b][f] as f64);
                    }
                }
            }
        }
        // C: the E update's curl from a unit H face
        let faces: std::collections::HashSet<(usize, usize)> = d.keys().map(|k| k.0).collect();
        let mut cm: Pairs = Default::default();
        for &(b, f) in &faces {
            let (mut e, mut h) = (zero3(), zero3());
            h[b][f] = 1.0;
            par_update(g, 1, &mut e, |es, i0, i1| update_e(g, es, i0, i1, &h, &unit, &unit, &id[0], &id[1], &id[2]));
            for be in &su.bedges {
                e[be.comp as usize][be.id] = be.h.iter().map(|&(src, hid, w)| w * h[src as usize][hid]).sum();
            }
            for a in 0..3 {
                for q in (0..n).filter(|&q| e[a][q] != 0.0) {
                    cm.insert(((a, q), (b, f)), e[a][q] as f64);
                }
            }
        }
        let w = |a: usize, q: usize| -> f64 {
            let (i, j, k) = (q / (g.ny * g.nz), (q / g.nz) % g.ny, q % g.nz);
            let l = [g.dx.get(i), g.dy.get(j), g.dz.get(k)][a].copied().unwrap_or(0.0);
            let ad = [g.dyd[j] * g.dzd[k], g.dxd[i] * g.dzd[k], g.dxd[i] * g.dyd[j]][a];
            ad * l * su.free[a][q] as f64
        };
        let (mut checked, mut bad) = (0, 0);
        for &(b, f) in &faces {
            let readers: Vec<(usize, usize)> = cm.keys().filter(|k| k.1 == (b, f)).map(|k| k.0).collect();
            if readers.iter().any(|e| !cols.contains(e)) {
                continue; // an edge of this face lies outside the box
            }
            checked += 1;
            let mut v: Option<f64> = None;
            for (&(_, (a, q)), &dv) in d.iter().filter(|x| (x.0).0 == (b, f)) {
                let r = w(a, q) * cm.get(&((a, q), (b, f))).copied().unwrap_or(0.0) / dv;
                match v {
                    None => v = Some(r),
                    Some(v0) if (r / v0 - 1.0).abs() > 1e-3 => bad += 1,
                    _ => {}
                }
            }
            // and no E edge reads a face whose update ignores it
            bad += readers.iter().filter(|&&e| !d.contains_key(&((b, f), e))).count();
        }
        (checked, bad)
    }
    /// The symmetry on thick copper with conformal pads and antipads (the thick via, its centre,
    /// PML) and on conformal faces that lie on a domain face of the absorbing boundary (the lane's
    /// via cut by the domain face; taking the boundary's edges there for metal, as the update did,
    /// broke it).
    #[test]
    fn update_operator_symmetric() {
        let mut c = thick_via(true, "pml", 1);
        c.mesh.dfine = 0.1;
        let (checked, bad) = check_symmetric(&c, &make_mesh(&c), [-0.45, -0.45, 0.45, 0.45]);
        eprintln!("thick via: {checked} faces checked, {bad} inconsistent");
        assert!(checked > 1000 && bad == 0);
        let mut c = lane_case("edge_via", 1);
        c.boundary = "mur".into();
        let su_conf = setup(&c, &make_mesh(&c), 1).conf.len();
        let d = c.domain;
        let (checked, bad) = check_symmetric(&c, &make_mesh(&c), [d[0], d[1], d[0] + 0.15, d[4]]);
        eprintln!("lane via at the domain face: {checked} faces checked ({su_conf} conformal in the case), {bad} inconsistent");
        assert!(checked > 1000 && bad == 0);
    }

    /// The stability number of an empty box of cubic cells is the Courant fraction (the power
    /// iteration finds the grid's highest mode).
    #[test]
    fn stability_number_uniform_box() {
        let c: Case = serde_json::from_value(serde_json::json!({
            "name": "box", "domain": [0.0, 0.0, 0.0, 2.0, 2.0, 2.0], "board": [0.0, 0.0, 2.0, 2.0], "layers": [],
            "ports": [{"x": 1.0, "y0": 1.0, "y1": 1.0, "z0": 0.5, "z1": 1.0}],
            "fmax": 10e9, "mesh": {"dfine": 0.1, "dmax": 0.1}, "boundary": "pec", "conformal": false, "max_steps": 1, "nf": 2
        }))
        .unwrap();
        let m = make_mesh(&c);
        let su = setup(&c, &m, 1);
        let (nu, _) = stability_number(&su.g, 1, &su.cb, &su.free, &su.conf, (su.dt / MU0) as f32);
        eprintln!("stability number {nu:.4}");
        assert!(nu > 0.97 && nu <= 0.99 + 1e-6, "{nu}");
    }

    /// Input checks: thickness and blocks in range, ports not through copper.
    #[test]
    fn validate_inputs() {
        let ok = thick_via(true, "pml", 1);
        assert!(ok.validate().is_ok());
        let mut c = ok.clone();
        c.sheets[1].t = -0.01;
        assert!(c.validate().unwrap_err().contains("thickness"));
        let mut c = ok.clone();
        c.blocks[0].z1 = c.blocks[0].z0;
        assert!(c.validate().unwrap_err().contains("block 0"));
        let mut c = ok.clone();
        c.boundary = "open".into();
        assert!(c.validate().is_err());
        // a port from the plane's mid-plane: its lower end lies inside the 18 µm copper
        let mut c = ok.clone();
        c.ports[1].z0 = 0.2;
        assert!(c.validate().unwrap_err().contains("port 1"));
        // the same with zero-thickness copper is fine
        c.sheets.iter_mut().for_each(|s| s.t = 0.0);
        assert!(c.validate().is_ok());
    }
}
