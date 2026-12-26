//! Neumann integration for parallel rectangular current channels in the near field.

/// Channels this many times their transverse size apart are averaged with two points per interval instead of four:
/// R and L of the coupons move by at most 2e-5 up to 1 MHz and 2e-4 (R) at 100 MHz.
const TWO_POINT_SIZES: f64 = 2.0;

/// The transverse difference of two uniform intervals has a piecewise-linear density.
/// Integrating that density avoids coincident source and target quadrature points at self terms.
fn transverse(a: f64, b: f64, offset: f64, coarse: bool) -> impl Iterator<Item = (f64, f64)> {
    let support = (a + b) * 0.5;
    let plateau = (a - b).abs() * 0.5;
    let mut breaks = [-support, -plateau, plateau, support, (-offset).clamp(-support, support)];
    breaks.sort_by(f64::total_cmp);
    // Four-point Gauss-Legendre on each smooth interval. Splitting at zero separation
    // also resolves the integrable logarithmic singularity of the longitudinal integral.
    // Two points do for channels well apart (`coarse`).
    const FOUR: [(f64, f64); 4] = [
        (-0.8611363115940526, 0.34785484513745385),
        (-0.3399810435848563, 0.6521451548625461),
        (0.3399810435848563, 0.6521451548625461),
        (0.8611363115940526, 0.34785484513745385),
    ];
    const TWO: [(f64, f64); 2] = [(-0.5773502691896257, 1.0), (0.5773502691896257, 1.0)];
    let points: &'static [(f64, f64)] = if coarse { &TWO } else { &FOUR };
    std::array::from_fn::<_, 4, _>(|i| (breaks[i], breaks[i + 1]))
        .into_iter()
        .filter(move |&(lo, hi)| hi - lo > 16.0 * f64::EPSILON * support)
        .flat_map(move |(lo, hi)| {
            let mid = 0.5 * (hi + lo);
            let half = 0.5 * (hi - lo);
            points.iter().map(move |&(node, weight)| {
                let x = mid + half * node;
                let density = (support - x.abs()).min(a.min(b)) / (a * b);
                (offset + x, half * weight * density)
            })
        })
}

/// Integrate `1/r` over the two longitudinal lengths and average over the transverse areas.
/// All dimensions and centre offsets are in metres. The result is a length in metres.
pub(super) fn parallel(a: [f64; 3], b: [f64; 3], separation: [f64; 3], axis: usize) -> f64 {
    let u = (axis + 1) % 3;
    let v = (axis + 2) % 3;
    let outer = 0.5 * (a[axis] + b[axis]);
    let inner = 0.5 * (a[axis] - b[axis]);
    let z = separation[axis];
    let rounding = 16.0 * f64::EPSILON * (a[u] + b[u] + a[v] + b[v]);
    let floor = rounding * rounding;
    // x asinh(x / d) - hypot(x, d), as |x| (ln(|x| + r) - ln d) - r with r = hypot(x, d)
    let ends = [(z + outer).abs(), (z - outer).abs(), (z + inner).abs(), (z - inner).abs()];
    let along = ends[0] + ends[1] - ends[2] - ends[3];
    let longitudinal = |d2: f64| {
        let d2 = d2.max(floor);
        let primitive = |x: f64| {
            let r = (x * x + d2).sqrt();
            x * (x + r).ln() - r
        };
        primitive(ends[0]) + primitive(ends[1]) - primitive(ends[2]) - primitive(ends[3]) - along * 0.5 * d2.ln()
    };
    let gap = (z.abs() - outer).max(0.0);
    let size = 0.5 * (a[u] + b[u] + a[v] + b[v]);
    let coarse = separation[u].powi(2) + separation[v].powi(2) + gap * gap > (TWO_POINT_SIZES * size).powi(2);
    let mut ys = [(0.0, 0.0); 16];
    let mut count = 0;
    for (i, sample) in transverse(a[v], b[v], separation[v].abs(), coarse).enumerate() {
        ys[i] = sample;
        count += 1;
    }
    transverse(a[u], b[u], separation[u].abs(), coarse)
        .map(|(x, wx)| ys[..count].iter().map(|&(y, wy)| wx * wy * longitudinal(x * x + y * y)).sum::<f64>())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finite_self_inductance_and_thin_limit() {
        let length = 2e-3;
        let strip = [length, 0.1e-3, 0.035e-3];
        let self_term = parallel(strip, strip, [0.0; 3], 0);
        let mutual = parallel(strip, strip, [0.0, 0.2e-3, 0.0], 0);
        assert!(self_term.is_finite() && self_term > mutual && mutual > 0.0);
        let thin = [length, 1e-8, 1e-8];
        let d = 0.7e-3;
        let value = parallel(thin, thin, [0.0, d, 0.0], 0);
        let reference = 2.0 * (length * (length / d).asinh() + d - length.hypot(d));
        assert!((value / reference - 1.0).abs() < 1e-8);
        let other = [length * 0.7, 0.025e-3, 0.05e-3];
        let d = [0.25e-3, 0.10e-3, 0.01e-3];
        let ab = parallel(strip, other, d, 0);
        let ba = parallel(other, strip, d.map(|x| -x), 0);
        assert!((ab / ba - 1.0).abs() < 1e-12);
    }
}
