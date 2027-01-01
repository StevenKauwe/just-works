//! Differential equations along a unit, stiff ones too.

use crate::{Error, Result, numeric};

/// Steps of the linearly implicit Euler method in each row of the extrapolation.
const ROWS: [usize; 4] = [1, 2, 3, 4];

/// Take `y` from `from` to `to` along `dy/dx = f(x, y)`.
///
/// Extrapolated linearly implicit Euler steps (Deuflhard, Hairer and Zugck 1987; Hairer and Wanner, *Solving Ordinary
/// Differential Equations II*, IV.9), of order four with a third-order one to tell the error: stable however stiff the
/// equations are, and content with an approximate Jacobian. Errors stay below about `tol` times `scale` per step.
/// Where `f` fails it goes on in smaller steps, and gives up with that failure when they get too small. `seen` is
/// told every point it stops at.
pub(super) fn integrate(
    from: f64,
    to: f64,
    y: &mut Vec<f64>,
    scale: &[f64],
    tol: f64,
    mut f: impl FnMut(f64, &[f64], &mut [f64]) -> Result<()>,
    mut seen: impl FnMut(f64, &[f64]),
) -> Result<()> {
    let n = y.len();
    let length = to - from;
    let (mut x, mut h) = (from, 1e-3 * length);
    let mut slope = vec![0.0; n];
    let mut jacobian = vec![0.0; n * n];
    f(x, y, &mut slope)?;
    seen(x, y);
    for _ in 0..20_000 {
        if to - x <= 1e-14 * length.abs() {
            return Ok(());
        }
        h = h.min(to - x);
        // A sliver left over at the end would only cost.
        if to - x - h < 1e-3 * h {
            h = to - x;
        }
        let mut shifted = y.clone();
        let mut moved = vec![0.0; n];
        for j in 0..n {
            let d = 1e-7 * scale[j].max(y[j].abs());
            // Inwards from zero first; the other way where that fails.
            let mut step = if y[j] > 0.0 { -d } else { d };
            shifted[j] = y[j] + step;
            if f(x, &shifted, &mut moved).is_err() {
                step = -step;
                shifted[j] = y[j] + step;
                f(x, &shifted, &mut moved)?;
            }
            shifted[j] = y[j];
            for i in 0..n {
                jacobian[i * n + j] = (moved[i] - slope[i]) / step;
            }
        }
        // The same Jacobian serves until a step is accepted.
        let mut refused = None;
        loop {
            match step(x, h, y, &slope, &jacobian, &mut f) {
                Ok((next, coarse)) => {
                    let error = (0..n).fold(0.0f64, |m, i| {
                        let size = scale[i].max(y[i].abs()).max(next[i].abs());
                        m.max((next[i] - coarse[i]).abs() / (tol * size))
                    });
                    let factor = (0.85 * error.max(1e-8).powf(-0.25)).clamp(0.2, 5.0);
                    if error <= 1.0 {
                        match f(x + h, &next, &mut slope) {
                            Ok(()) => {
                                x += h;
                                *y = next;
                                seen(x, y);
                                h *= factor;
                                break;
                            }
                            Err(e) => {
                                refused = Some(e);
                                h *= 0.5;
                            }
                        }
                    } else {
                        // Too far, or not a number at all.
                        h *= if error.is_finite() {
                            factor.min(0.9)
                        } else {
                            0.2
                        };
                    }
                }
                Err(e) => {
                    refused = Some(e);
                    h *= 0.3;
                }
            }
            // Slopes can be all but infinite at the very start, but nowhere else.
            if h < 1e-12 * (x - from) || h < 1e-60 * length {
                return Err(refused.unwrap_or_else(|| {
                    Error::no_convergence(
                        format!(
                            "the way along the unit, {:.4}% of it,",
                            100.0 * (x - from) / length
                        ),
                        h / length,
                    )
                }));
            }
        }
    }
    Err(Error::no_convergence(
        "the way along the unit, in 20000 steps,",
        (to - x) / length,
    ))
}

/// One step of `h`: the result and the one of the order below.
fn step(
    x: f64,
    h: f64,
    y: &[f64],
    slope: &[f64],
    jacobian: &[f64],
    f: &mut impl FnMut(f64, &[f64], &mut [f64]) -> Result<()>,
) -> Result<(Vec<f64>, Vec<f64>)> {
    let n = y.len();
    let mut above: Vec<Vec<f64>> = Vec::new();
    let mut matrix = vec![0.0; n * n];
    for (j, &count) in ROWS.iter().enumerate() {
        let part = h / count as f64;
        let mut at = y.to_vec();
        let mut d = vec![0.0; n];
        for k in 0..count {
            if k == 0 && count == 1 {
                d.copy_from_slice(slope);
            } else {
                f(x + part * k as f64, &at, &mut d)?;
            }
            for (i, m) in matrix.iter_mut().enumerate() {
                *m = f64::from(i % (n + 1) == 0) - part * jacobian[i];
            }
            d.iter_mut().for_each(|d| *d *= part);
            if !numeric::solve(&mut matrix, &mut d) {
                return Err(Error::no_convergence("a step along the unit", f64::NAN));
            }
            at.iter_mut().zip(&d).for_each(|(a, d)| *a += d);
        }
        // Aitken and Neville's scheme on the powers of the step.
        let mut row = vec![at];
        for k in 0..j {
            let ratio = count as f64 / ROWS[j - k - 1] as f64;
            let next = row[k]
                .iter()
                .zip(&above[k])
                .map(|(a, b)| a + (a - b) / (ratio - 1.0))
                .collect();
            row.push(next);
        }
        above = row;
    }
    let best = above.pop().expect("four columns");
    Ok((best, above.pop().expect("four columns")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solves_robertsons_stiff_reactions() {
        // Hairer and Wanner's reference solution at 1e11 is out of reach of a plain check; at 40 it is
        // 0.7158270688, 0.9185534765e-5, 0.2841637457 (Hindmarsh, LSODE's example problem).
        let mut y = vec![1.0, 0.0, 0.0];
        let mut steps = 0;
        let rates = |_: f64, y: &[f64], d: &mut [f64]| {
            d[0] = -0.04 * y[0] + 1e4 * y[1] * y[2];
            d[2] = 3e7 * y[1] * y[1];
            d[1] = -d[0] - d[2];
            Ok(())
        };
        let scale = [1.0, 1e-4, 1.0];
        integrate(0.0, 40.0, &mut y, &scale, 1e-7, rates, |_, _| steps += 1).unwrap();
        for (y, want) in y
            .iter()
            .zip([0.715_827_068_8, 0.918_553_476_5e-5, 0.284_163_745_7])
        {
            assert!((y / want - 1.0).abs() < 1e-6, "{y} {want}");
        }
        assert!(steps < 150, "{steps}");
    }

    #[test]
    fn gives_up_with_the_reason() {
        let mut y = vec![1.0];
        let f = |_: f64, y: &[f64], d: &mut [f64]| {
            if y[0] <= 0.0 {
                return Err(Error::OutOfRange("empty".into()));
            }
            d[0] = -1.0 / y[0];
            Ok(())
        };
        let e = integrate(0.0, 1.0, &mut y, &[1.0], 1e-6, f, |_, _| {});
        assert!(e.is_err());
    }
}
