//! Bounded-memory restarted GMRES for the complex, projected MQS equations.

use kisi_board::num::Cx;

const ZERO: Cx = Cx::new(0.0, 0.0);
const ONE: Cx = Cx::new(1.0, 0.0);
const RESTART: usize = 40;
const CYCLES: usize = 24;

fn adjoint(a: Cx) -> Cx {
    Cx::new(a.re, -a.im)
}

fn dot(a: &[Cx], b: &[Cx]) -> Cx {
    a.iter().zip(b).fold(ZERO, |sum, (&u, &v)| sum + adjoint(u) * v)
}

fn norm(v: &[Cx]) -> f64 {
    dot(v, v).re.sqrt()
}

fn rotate(c: f64, s: Cx, a: Cx, b: Cx) -> (Cx, Cx) {
    (a.scale(c) + s * b, b.scale(c) - adjoint(s) * a)
}

pub(super) fn solve(b: &[Cx], mut apply: impl FnMut(&[Cx]) -> Result<Vec<Cx>, String>) -> Result<Vec<Cx>, String> {
    let mut x = vec![ZERO; b.len()];
    let target = 2e-9 * norm(b);
    if target == 0.0 {
        return Ok(x);
    }
    let mut residual = b.to_vec();
    let mut error = norm(&residual);
    for _ in 0..CYCLES {
        let mut basis = vec![residual.iter().map(|r| r.scale(error.recip())).collect::<Vec<_>>()];
        let mut columns = Vec::<Vec<Cx>>::new();
        let mut rotations = Vec::<(f64, Cx)>::new();
        let mut g = vec![ZERO; RESTART + 1];
        g[0] = Cx::new(error, 0.0);
        for j in 0..RESTART.min(b.len()) {
            let mut v = apply(&basis[j])?;
            let mut column = vec![ZERO; j + 2];
            // Reorthogonalise to retain the accuracy of the residual in low-loss loops.
            for _ in 0..2 {
                for (i, q) in basis.iter().enumerate() {
                    let scale = dot(q, &v);
                    column[i] = column[i] + scale;
                    for (x, &y) in v.iter_mut().zip(q) {
                        *x = *x - y * scale;
                    }
                }
            }
            let remainder = norm(&v);
            column[j + 1] = Cx::new(remainder, 0.0);
            for (i, &(c, s)) in rotations.iter().enumerate() {
                (column[i], column[i + 1]) = rotate(c, s, column[i], column[i + 1]);
            }
            let a = column[j];
            let len = a.abs().hypot(remainder);
            if !len.is_finite() || len == 0.0 {
                return Err("compressed MQS Krylov iteration broke down".into());
            }
            let phase = if a.abs() == 0.0 { ONE } else { a.scale(a.abs().recip()) };
            let rotation = (a.abs() / len, phase.scale(remainder / len));
            column[j] = phase.scale(len);
            (g[j], g[j + 1]) = rotate(rotation.0, rotation.1, g[j], g[j + 1]);
            columns.push(column);
            rotations.push(rotation);
            if g[j + 1].abs() <= target || remainder == 0.0 {
                break;
            }
            basis.push(v.into_iter().map(|x| x.scale(remainder.recip())).collect());
        }
        for j in (0..columns.len()).rev() {
            g[j] = g[j] / columns[j][j];
            for i in 0..j {
                g[i] = g[i] - columns[j][i] * g[j];
            }
        }
        for (q, &s) in basis.iter().zip(&g[..columns.len()]) {
            for (x, &v) in x.iter_mut().zip(q) {
                *x = *x + v * s;
            }
        }
        residual = b.iter().zip(apply(&x)?).map(|(&b, y)| b - y).collect();
        error = norm(&residual);
        if error <= target {
            return Ok(x);
        }
        if !error.is_finite() {
            break;
        }
    }
    Err(format!("compressed MQS residual {:.3e} did not reach tolerance {:.3e}", error, target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converges_for_shifted_real_symmetric_operator() {
        let a = [Cx::new(1.0, 2.0), Cx::new(1.0, 5.0)];
        let b = [Cx::new(1.0, 1.0), Cx::new(-1.0, 3.0)];
        let x = solve(&b, |v| Ok(a.iter().zip(v).map(|(&a, &v)| a * v).collect())).unwrap();
        for (i, &v) in x.iter().enumerate() {
            assert!((a[i] * v - b[i]).abs() < 1e-10);
        }
    }
}
