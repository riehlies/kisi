//! Symmetric hierarchical approximation of the parallel-channel inductance operator.

use super::{dot, Filament};
use crate::par;
use kisi_board::num::{Cx, MU0};

const LEAF: usize = 16;
/// Near pairs whose values one block computes, and the blocks an application of the operator is summed in (any
/// number of threads takes the same).
const BLOCK: usize = 1 << 16;
const SUMS: usize = 8;
/// Near pairs of 12 bytes: 1.2 GB, well within the 4 GB of kisi.mjs's engine.
const MAX_NEAR_PAIRS: usize = 100_000_000;
/// The text of the error when the near pairs exceed their budget.
pub(super) const BUDGET: &str = "near-pair budget";
fn over_budget() -> String {
    format!("compressed MQS exceeded its {BUDGET}; reduce the window or filament count")
}
const ZERO: Cx = Cx::new(0.0, 0.0);
const QUADRATIC: [(usize, usize); 6] = [(0, 0), (0, 1), (0, 2), (1, 1), (1, 2), (2, 2)];
type Coefficients = [Cx; 11];

struct Cluster {
    start: usize,
    end: usize,
    centre: [f64; 3],
    radius: f64,
    longest: f64,
    split: Option<[usize; 2]>,
}

struct FarPair {
    a: usize,
    b: usize,
    value: f64,
    slope: [f64; 3],
    curvature: [[f64; 3]; 3],
    soft: f64,
}

impl FarPair {
    fn add(&self, source: &Coefficients, target: &mut Coefficients, sign: f64) {
        let mut constant = source[0].scale(self.value) + source[10].scale(self.soft);
        for (i, &g) in self.slope.iter().enumerate() {
            constant = constant - source[1 + i].scale(sign * g);
            let mut linear = source[0].scale(sign * g);
            for (j, p) in source[1..4].iter().enumerate() {
                linear = linear - p.scale(self.curvature[i][j]);
            }
            target[1 + i] = target[1 + i] + linear;
        }
        for (i, &(a, b)) in QUADRATIC.iter().enumerate() {
            let h = self.curvature[a][b] * if a == b { 0.5 } else { 1.0 };
            constant = constant + source[4 + i].scale(h);
            target[4 + i] = target[4 + i] + source[0].scale(h);
        }
        target[0] = target[0] + constant;
        target[10] = target[10] + source[0].scale(self.soft);
    }
}

/// A near pair; its value in single precision (the operator is applied in GMRES to a 1e-6 tolerance).
struct NearPair {
    a: u32,
    b: u32,
    value: f32,
}

pub(super) struct Coupling {
    order: Vec<usize>,
    clusters: Vec<Cluster>,
    near: Vec<NearPair>,
    far: Vec<FarPair>,
    active: Vec<usize>,
    scale: Vec<f64>,
    volume: bool,
    /// near pairs applied at once to these real vectors instead of being stored (`Coupling::product`)
    stream: Option<(Vec<Vec<f64>>, Vec<Vec<f64>>)>,
    /// the pairs of `stream` still to be computed
    pending: Vec<(u32, u32)>,
    /// with the volume kernel: the far field starts this many times the longest filament side apart (4; 2 at
    /// the wide far-field ratio of large windows)
    separation: f64,
}

impl Coupling {
    /// The operator applied once to real vectors (the DC currents of the ports): its near pairs are summed
    /// as they are found, so their number is not bounded by the stored operator's budget.
    pub fn product(f: &[Filament], volume: bool, angle: f64, inputs: Vec<Vec<f64>>) -> Result<Vec<Vec<f64>>, String> {
        let ones = vec![1.0; f.len()];
        let outputs = vec![vec![0.0; f.len()]; inputs.len()];
        let coupling = Self::build(f, &ones, volume, angle, Some((inputs, outputs)))?;
        let (inputs, mut outputs) = coupling.stream.clone().unwrap();
        let mut far = vec![ZERO; f.len()];
        for (input, output) in inputs.iter().zip(&mut outputs) {
            let x: Vec<_> = input.iter().map(|&v| Cx::new(v, 0.0)).collect();
            coupling.apply(f, &x, &mut far);
            for (o, v) in output.iter_mut().zip(&far) {
                *o += v.re;
            }
        }
        Ok(outputs)
    }

    pub fn new(f: &[Filament], weights: &[f64], volume: bool, angle: f64) -> Result<Self, String> {
        Self::build(f, weights, volume, angle, None)
    }

    fn build(
        f: &[Filament],
        weights: &[f64],
        volume: bool,
        angle: f64,
        stream: Option<(Vec<Vec<f64>>, Vec<Vec<f64>>)>,
    ) -> Result<Self, String> {
        let oblique: Vec<_> = f.iter().map(|c| c.dl.iter().filter(|&&d| d != 0.0).count() > 1).collect();
        let groups: [Vec<usize>; 3] = std::array::from_fn(|axis| {
            f.iter().enumerate().filter(|(i, c)| !oblique[*i] && c.dl[axis] != 0.0).map(|(i, _)| i).collect()
        });
        let mut result = Self {
            order: Vec::new(),
            clusters: Vec::new(),
            near: Vec::new(),
            far: Vec::new(),
            active: Vec::new(),
            scale: f.iter().zip(weights).map(|(c, r)| c.dl.iter().sum::<f64>() / r).collect(),
            volume,
            stream,
            pending: Vec::new(),
            separation: if angle > 0.3 { 2.0 } else { 4.0 },
        };
        let mut roots = Vec::new();
        for ids in groups.into_iter().filter(|ids| !ids.is_empty()) {
            let start = result.order.len();
            result.order.extend(ids);
            let root = result.cluster(f, start, result.order.len());
            roots.push(root);
        }
        // counted before any is computed: a layout beyond the budget is known at once
        if result.stream.is_none() {
            let near: usize = roots.iter().map(|&r| result.near_count(angle, r, r)).sum();
            if near > MAX_NEAR_PAIRS {
                return Err(over_budget());
            }
            result.near.reserve(near);
        }
        for root in roots {
            result.pairs(f, angle, root, root)?;
        }
        for i in (0..f.len()).filter(|&i| oblique[i]) {
            for j in (0..f.len()).filter(|&j| !oblique[j] || j <= i) {
                if dot(f[i].dl, f[j].dl) != 0.0 {
                    result.push_near(f, i, j)?;
                }
            }
        }
        result.flush(f);
        let volume = result.volume;
        par::map(result.near.chunks_mut(BLOCK).collect(), |block: &mut [NearPair]| {
            for p in block {
                let (i, j) = (p.a as usize, p.b as usize);
                p.value = (f[i].partial_l(&f[j], volume) / (weights[i] * weights[j])) as f32;
            }
        });
        let mut active = vec![false; result.clusters.len()];
        for p in &result.far {
            active[p.a] = true;
            active[p.b] = true;
        }
        result.active = active.into_iter().enumerate().filter_map(|(i, active)| active.then_some(i)).collect();
        Ok(result)
    }

    fn cluster(&mut self, f: &[Filament], start: usize, end: usize) -> usize {
        let mut lower = [f64::INFINITY; 3];
        let mut upper = [f64::NEG_INFINITY; 3];
        let mut longest: f64 = 0.0;
        for &i in &self.order[start..end] {
            for j in 0..3 {
                lower[j] = lower[j].min(f[i].pos[1][j]);
                upper[j] = upper[j].max(f[i].pos[1][j]);
                longest = longest.max(f[i].dimensions[j]);
            }
        }
        let centre = std::array::from_fn(|j| 0.5 * (lower[j] + upper[j]));
        let radius = self.order[start..end]
            .iter()
            .map(|&i| {
                let offset = std::array::from_fn(|j| (f[i].pos[1][j] - centre[j]).abs() + 0.5 * f[i].dimensions[j]);
                dot(offset, offset).sqrt()
            })
            .fold(0.0, f64::max);
        let split = if end - start > LEAF {
            let axis = (0..3).max_by(|&a, &b| (upper[a] - lower[a]).total_cmp(&(upper[b] - lower[b]))).unwrap();
            self.order[start..end]
                .sort_unstable_by(|&a, &b| f[a].pos[1][axis].total_cmp(&f[b].pos[1][axis]).then(a.cmp(&b)));
            let middle = (start + end) / 2;
            Some([self.cluster(f, start, middle), self.cluster(f, middle, end)])
        } else {
            None
        };
        let i = self.clusters.len();
        self.clusters.push(Cluster { start, end, centre, radius, longest, split });
        i
    }

    /// Whether two clusters are a far pair.
    fn is_far(&self, angle: f64, a: usize, b: usize) -> bool {
        let (x, y) = (&self.clusters[a], &self.clusters[b]);
        let d = std::array::from_fn(|j| x.centre[j] - y.centre[j]);
        let dist = dot(d, d).sqrt();
        let extent = x.radius + y.radius;
        a != b && extent < angle * dist && (!self.volume || dist - extent > self.separation * x.longest.max(y.longest))
    }

    /// The near pairs `pairs` will find.
    fn near_count(&self, angle: f64, a: usize, b: usize) -> usize {
        let (x, y) = (&self.clusters[a], &self.clusters[b]);
        let n = |c: &Cluster| c.end - c.start;
        if self.is_far(angle, a, b) {
            0
        } else if let Some([l, r]) = x.split.filter(|_| a == b) {
            self.near_count(angle, l, l) + self.near_count(angle, l, r) + self.near_count(angle, r, r)
        } else if let Some([l, r]) = x.split.filter(|_| y.split.is_none() || x.radius >= y.radius) {
            self.near_count(angle, l, b) + self.near_count(angle, r, b)
        } else if let Some([l, r]) = y.split {
            self.near_count(angle, a, l) + self.near_count(angle, a, r)
        } else if a == b {
            n(x) * (n(x) + 1) / 2
        } else {
            n(x) * n(y)
        }
    }

    fn pairs(&mut self, f: &[Filament], angle: f64, a: usize, b: usize) -> Result<(), String> {
        let x = &self.clusters[a];
        let y = &self.clusters[b];
        let d = std::array::from_fn(|j| x.centre[j] - y.centre[j]);
        let dist = dot(d, d).sqrt();
        if self.is_far(angle, a, b) {
            let k = MU0 / (4.0 * std::f64::consts::PI * dist);
            let u = d.map(|p| p / dist);
            let slope = u.map(|p| -k * p / dist);
            let curvature = std::array::from_fn(|i| {
                std::array::from_fn(|j| k * (3.0 * u[i] * u[j] - if i == j { 1.0 } else { 0.0 }) / (dist * dist))
            });
            self.far.push(FarPair { a, b, value: k, slope, curvature, soft: -0.5 * k / (dist * dist) });
        } else if let Some([l, r]) = x.split.filter(|_| a == b) {
            self.pairs(f, angle, l, l)?;
            self.pairs(f, angle, l, r)?;
            self.pairs(f, angle, r, r)?;
        } else if let Some([l, r]) = x.split.filter(|_| y.split.is_none() || x.radius >= y.radius) {
            self.pairs(f, angle, l, b)?;
            self.pairs(f, angle, r, b)?;
        } else if let Some([l, r]) = y.split {
            self.pairs(f, angle, a, l)?;
            self.pairs(f, angle, a, r)?;
        } else {
            let (start, end) = (y.start, y.end);
            for ia in x.start..x.end {
                let i = self.order[ia];
                let end = if a == b { ia + 1 } else { end };
                for j in start..end {
                    self.push_near(f, i, self.order[j])?;
                }
            }
        }
        Ok(())
    }

    fn push_near(&mut self, f: &[Filament], i: usize, j: usize) -> Result<(), String> {
        if self.stream.is_some() {
            self.pending.push((i as u32, j as u32));
            if self.pending.len() == 16 * BLOCK {
                self.flush(f);
            }
            return Ok(());
        }
        if self.near.len() == MAX_NEAR_PAIRS {
            return Err(over_budget());
        }
        // (`build` computes the values, all at once)
        self.near.push(NearPair { a: i as u32, b: j as u32, value: 0.0 });
        Ok(())
    }

    /// Apply the pending pairs of `stream`.
    fn flush(&mut self, f: &[Filament]) {
        let Some((inputs, outputs)) = &mut self.stream else { return };
        let volume = self.volume;
        let values = par::map(self.pending.chunks(BLOCK).collect(), |block: &[(u32, u32)]| {
            block.iter().map(|&(i, j)| f[i as usize].partial_l(&f[j as usize], volume)).collect::<Vec<_>>()
        });
        for (&(i, j), value) in self.pending.iter().zip(values.into_iter().flatten()) {
            let (i, j) = (i as usize, j as usize);
            for (input, output) in inputs.iter().zip(outputs.iter_mut()) {
                output[i] += value * input[j];
                if i != j {
                    output[j] += value * input[i];
                }
            }
        }
        self.pending.clear();
    }

    fn features(&self, f: &Filament, i: usize, c: &Cluster) -> [f64; 11] {
        let d: [f64; 3] = std::array::from_fn(|j| f.pos[1][j] - c.centre[j]);
        let mut result = [1.0; 11];
        result[1..4].copy_from_slice(&d);
        for (k, &(a, b)) in QUADRATIC.iter().enumerate() {
            // Gauss points along the centreline have the exact second moment of the line.
            result[4 + k] = d[a] * d[b] + f.dl[a] * f.dl[b] / 12.0;
        }
        result[10] = if self.volume { 0.0 } else { f.radius2 };
        result.map(|v| v * self.scale[i])
    }

    pub fn counts(&self) -> (usize, usize) {
        (self.near.len(), self.far.len())
    }

    pub fn apply(&self, f: &[Filament], input: &[Cx], output: &mut [Cx]) {
        output.fill(ZERO);
        let size = self.near.len().div_ceil(SUMS).max(1);
        let sums = par::map(self.near.chunks(size).collect(), |block: &[NearPair]| {
            let mut sum = vec![ZERO; output.len()];
            for p in block {
                let (i, j) = (p.a as usize, p.b as usize);
                sum[i] = sum[i] + input[j].scale(f64::from(p.value));
                if i != j {
                    sum[j] = sum[j] + input[i].scale(f64::from(p.value));
                }
            }
            sum
        });
        for sum in sums {
            for (o, s) in output.iter_mut().zip(sum) {
                *o = *o + s;
            }
        }
        let mut moments = vec![[ZERO; 11]; self.clusters.len()];
        let mut local = vec![[ZERO; 11]; self.clusters.len()];
        for &n in &self.active {
            let c = &self.clusters[n];
            for &i in &self.order[c.start..c.end] {
                for (m, weight) in moments[n].iter_mut().zip(self.features(&f[i], i, c)) {
                    *m = *m + input[i].scale(weight);
                }
            }
        }
        for p in &self.far {
            p.add(&moments[p.b], &mut local[p.a], 1.0);
            p.add(&moments[p.a], &mut local[p.b], -1.0);
        }
        for &n in &self.active {
            let c = &self.clusters[n];
            for &i in &self.order[c.start..c.end] {
                let increment = local[n].iter().zip(self.features(&f[i], i, c)).fold(ZERO, |v, (x, w)| v + x.scale(w));
                output[i] = output[i] + increment;
            }
        }
    }
}
