//! Solve on the current-conserving branch subspace with a compressed magnetic operator.

use super::{far::Coupling, krylov, Filament, NONE};
use kisi_board::num::Cx;
use kisi_sparse::RealCholesky;

const ZERO: Cx = Cx::new(0.0, 0.0);

pub(super) struct Compressed {
    coupling: Coupling,
    graph: RealCholesky,
    weights: Vec<f64>,
    n: usize,
    /// the far-field ratio it was built with
    pub angle: f64,
}

impl Compressed {
    pub fn new(f: &[Filament], ids: &[usize], n: usize, volume: bool, angle: f64) -> Result<Self, String> {
        let weights: Vec<_> = f.iter().map(|e| e.r.sqrt()).collect();
        // W = B R^-1/2, where B is the reduced node-branch incidence matrix.
        let stamps = f.iter().flat_map(|e| {
            let (a, b) = (ids[e.a], ids[e.b]);
            let g = 1.0 / e.r;
            [(a, a, g), (b, b, g), (a.max(b), a.min(b), -g)].into_iter().filter(|&(i, j, _)| i != NONE && j != NONE)
        });
        let graph = RealCholesky::from_lower(n, stamps)
            .map_err(|e| format!("compressed MQS graph factorisation failed ({e})"))?;
        let coupling = Coupling::new(f, &weights, volume, angle)?;
        Ok(Self { coupling, graph, weights, n, angle })
    }

    pub fn counts(&self) -> (usize, usize) {
        self.coupling.counts()
    }

    fn node_solve(&self, rhs: &[Cx]) -> Result<Vec<Cx>, String> {
        let failed = |e| format!("compressed MQS graph solve failed ({e})");
        let re = self.graph.solve(rhs.iter().map(|v| v.re)).map_err(failed)?;
        let im = self.graph.solve(rhs.iter().map(|v| v.im)).map_err(failed)?;
        Ok(re.into_iter().zip(im).map(|(r, i)| Cx::new(r, i)).collect())
    }

    fn divergence(&self, f: &[Filament], ids: &[usize], currents: &[Cx]) -> Vec<Cx> {
        let mut rhs = vec![ZERO; self.n];
        for ((branch, &i), w) in f.iter().zip(currents).zip(&self.weights) {
            let i = i.scale(w.recip());
            for (node, sign) in [(branch.a, 1.0), (branch.b, -1.0)] {
                let j = ids[node];
                if j != NONE {
                    rhs[j] = rhs[j] + i.scale(sign);
                }
            }
        }
        rhs
    }

    fn gradient(&self, f: &[Filament], ids: &[usize], voltages: &[Cx]) -> Vec<Cx> {
        let at = |i| if ids[i] == NONE { ZERO } else { voltages[ids[i]] };
        f.iter().zip(&self.weights).map(|(e, w)| (at(e.a) - at(e.b)).scale(w.recip())).collect()
    }

    fn project(&self, f: &[Filament], ids: &[usize], current: &mut [Cx]) -> Result<(), String> {
        let v = self.node_solve(&self.divergence(f, ids, current))?;
        for (i, corrected) in current.iter_mut().zip(self.gradient(f, ids, &v)) {
            *i = *i - corrected;
        }
        Ok(())
    }

    pub fn flux(&self, f: &[Filament], i: &[f64]) -> Vec<f64> {
        let input: Vec<_> = i.iter().zip(&self.weights).map(|(i, r)| Cx::new(i * r, 0.0)).collect();
        let mut flux = vec![ZERO; f.len()];
        self.coupling.apply(f, &input, &mut flux);
        flux.into_iter().zip(&self.weights).map(|(v, r)| v.re * r).collect()
    }

    pub fn excite(
        &self,
        f: &[Filament],
        ids: &[usize],
        rhs: &[Vec<(f64, f64)>],
        frequency: f64,
    ) -> Result<Vec<Vec<(f64, f64)>>, String> {
        let omega = std::f64::consts::TAU * frequency;
        let jomega = Cx::new(0.0, omega);
        rhs.iter()
            .map(|column| {
                let injection: Vec<_> = column[f.len()..].iter().map(|&(x, y)| Cx::new(-x, -y)).collect();
                let bias = self.node_solve(&injection)?;
                let mut current = self.gradient(f, ids, &bias);
                let mut volts = bias;
                if omega > 0.0 {
                    let mut rhs = vec![ZERO; f.len()];
                    self.coupling.apply(f, &current, &mut rhs);
                    self.project(f, ids, &mut rhs)?;
                    rhs.iter_mut().for_each(|v| *v = Cx::new(0.0, -omega) * *v);
                    // On the nullspace z = R^1/2 i, solve (I + jω P K P) δz = -jω P K z_dc.
                    let mut delta = krylov::solve(&rhs, |x| {
                        let mut y = vec![ZERO; f.len()];
                        self.coupling.apply(f, x, &mut y);
                        self.project(f, ids, &mut y)?;
                        for (v, &x) in y.iter_mut().zip(x) {
                            *v = x + jomega * *v;
                        }
                        Ok(y)
                    })
                    .map_err(|e| format!("{e} at {frequency} Hz"))?;
                    self.project(f, ids, &mut delta)?;
                    current.iter_mut().zip(delta).for_each(|(x, d)| *x = *x + d);
                    let mut branch_voltage = vec![ZERO; f.len()];
                    self.coupling.apply(f, &current, &mut branch_voltage);
                    branch_voltage.iter_mut().zip(&current).for_each(|(v, &x)| *v = x + jomega * *v);
                    volts = self.node_solve(&self.divergence(f, ids, &branch_voltage))?;
                }
                Ok(current
                    .into_iter()
                    .zip(&self.weights)
                    .map(|(v, w)| (v.re / w, v.im / w))
                    .chain(volts.into_iter().map(|v| (v.re, v.im)))
                    .collect())
            })
            .collect()
    }
}
