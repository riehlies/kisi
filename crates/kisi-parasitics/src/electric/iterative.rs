//! Preconditioned conjugate gradients for real electric grids beyond the direct-solve budget.

/// The residual relative to the right-hand side at which a solution is accepted: the capacitances of the example
/// boards then stand to 1e-5 (against 1e-11), far below the raster's error.
const RESIDUAL: f64 = 1e-7;
/// The part of the dropped fill that goes to the diagonals. 1 keeps the row sums (and may break down); from 0
/// (IC(0)) to 0.95 the example boards need a fifth fewer steps.
const RELAX: f64 = 0.95;

pub(super) struct RealPcg {
    rows: Vec<usize>,
    cols: Vec<usize>,
    diagonal: Vec<f64>,
    lower: Vec<f64>,
    factor_diagonal: Vec<f64>,
    factor_lower: Vec<f64>,
}

impl RealPcg {
    /// Sum finite-volume stamps and retain the original graph for modified incomplete Cholesky (MIC(0)).
    pub fn new(n: usize, lower: impl Iterator<Item = (usize, usize, f64)>) -> Result<Self, String> {
        let mut diagonal = vec![0.0; n];
        let mut entries = Vec::new();
        for (i, j, v) in lower {
            if i == j {
                diagonal[i] += v;
            } else {
                entries.push((i, j, v));
            }
        }
        entries.sort_by_key(|&(i, j, _)| (i, j));
        let mut rows = vec![0; n + 1];
        let mut cols = Vec::with_capacity(entries.len());
        let mut lower = Vec::with_capacity(entries.len());
        let mut last = None;
        for (i, j, v) in entries {
            if last == Some((i, j)) {
                *lower.last_mut().unwrap() += v;
            } else {
                rows[i + 1] += 1;
                cols.push(j);
                lower.push(v);
                last = Some((i, j));
            }
        }
        for i in 0..n {
            rows[i + 1] += rows[i];
        }

        // column by column: the fill outside the graph is not dropped but, times `RELAX`, taken from the
        // diagonals of its row and column
        let mut starts = vec![0usize; n + 1];
        cols.iter().for_each(|&j| starts[j + 1] += 1);
        for j in 0..n {
            starts[j + 1] += starts[j];
        }
        let mut at = starts.clone();
        let mut below = vec![(0usize, 0usize); cols.len()];
        for i in 0..n {
            for k in rows[i]..rows[i + 1] {
                below[at[cols[k]]] = (i, k);
                at[cols[k]] += 1;
            }
        }
        let mut factor_diagonal = diagonal.clone();
        let mut factor_lower: Vec<f64> = lower.clone();
        for j in 0..n {
            let pivot = factor_diagonal[j];
            if !pivot.is_finite() || pivot <= 0.0 {
                return Err("nonpositive pivot in the electric preconditioner; check mesh and material values".into());
            }
            let root = pivot.sqrt();
            factor_diagonal[j] = root;
            let column = &below[starts[j]..starts[j + 1]];
            for &(_, k) in column {
                factor_lower[k] /= root;
            }
            for (q, &(i, k)) in column.iter().enumerate() {
                let l = factor_lower[k];
                factor_diagonal[i] -= l * l;
                for &(i2, k2) in &column[..q] {
                    let fill = l * factor_lower[k2];
                    // (rows ascend within a column: i2 < i)
                    match cols[rows[i]..rows[i + 1]].binary_search(&i2) {
                        Ok(p) => factor_lower[rows[i] + p] -= fill,
                        Err(_) => {
                            factor_diagonal[i] -= RELAX * fill;
                            factor_diagonal[i2] -= RELAX * fill;
                        }
                    }
                }
            }
        }
        Ok(Self { rows, cols, diagonal, lower, factor_diagonal, factor_lower })
    }

    fn product(&self, x: &[f64], y: &mut [f64]) {
        for ((yi, di), xi) in y.iter_mut().zip(&self.diagonal).zip(x) {
            *yi = di * xi;
        }
        for (i, range) in self.rows.windows(2).enumerate() {
            for k in range[0]..range[1] {
                let j = self.cols[k];
                let a = self.lower[k];
                y[i] += a * x[j];
                y[j] += a * x[i];
            }
        }
    }

    fn precondition(&self, residual: &[f64], z: &mut [f64]) {
        z.copy_from_slice(residual);
        for (i, range) in self.rows.windows(2).enumerate() {
            for k in range[0]..range[1] {
                z[i] -= self.factor_lower[k] * z[self.cols[k]];
            }
            z[i] /= self.factor_diagonal[i];
        }
        for (i, range) in self.rows.windows(2).enumerate().rev() {
            z[i] /= self.factor_diagonal[i];
            for k in range[0]..range[1] {
                z[self.cols[k]] -= self.factor_lower[k] * z[i];
            }
        }
    }

    pub fn solve(&self, rhs: impl Iterator<Item = f64>) -> Result<Vec<f64>, String> {
        let rhs: Vec<_> = rhs.collect();
        let n = rhs.len();
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        let tolerance = RESIDUAL * RESIDUAL * dot(&rhs, &rhs);
        let mut x = vec![0.0; n];
        let mut residual = rhs.clone();
        let mut z = vec![0.0; n];
        let mut direction = vec![0.0; n];
        let mut product = vec![0.0; n];
        let mut previous = 0.0;
        if tolerance == 0.0 {
            return Ok(x);
        }
        for _ in 0..3000 {
            self.precondition(&residual, &mut z);
            let rz = dot(&z, &residual);
            let beta = if previous == 0.0 { 0.0 } else { rz / previous };
            for (p, z) in direction.iter_mut().zip(&z) {
                *p = z + beta * *p;
            }
            self.product(&direction, &mut product);
            let curvature = dot(&direction, &product);
            if !curvature.is_finite() || curvature <= 0.0 {
                break;
            }
            let alpha = rz / curvature;
            for (((x, r), p), ap) in x.iter_mut().zip(&mut residual).zip(&direction).zip(&product) {
                *x += alpha * p;
                *r -= alpha * ap;
            }
            previous = rz;
            if dot(&residual, &residual) <= tolerance {
                // Test the actual residual before accepting convergence, and restart if roundoff accumulated.
                self.product(&x, &mut product);
                for ((r, b), ax) in residual.iter_mut().zip(&rhs).zip(&product) {
                    *r = b - ax;
                }
                if dot(&residual, &residual) <= tolerance {
                    return Ok(x);
                }
                previous = 0.0;
            }
        }
        Err("electric iterative solve did not reach its residual tolerance; choose a coarser --accuracy or a smaller --bounds".into())
    }
}
