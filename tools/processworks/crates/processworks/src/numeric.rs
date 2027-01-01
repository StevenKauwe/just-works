//! The few numerical methods everything shares.

use crate::{Error, Result};

/// Solve the `n` by `n` system `a x = b` in place (row by row; `b` becomes `x`), by elimination with partial pivoting.
/// `false` when the matrix is singular.
pub fn solve(a: &mut [f64], b: &mut [f64]) -> bool {
    let n = b.len();
    debug_assert_eq!(a.len(), n * n);
    for k in 0..n {
        let pivot = (k..n).fold(k, |best, i| {
            if a[i * n + k].abs() > a[best * n + k].abs() {
                i
            } else {
                best
            }
        });
        let top = a[pivot * n + k];
        if top == 0.0 || !top.is_finite() {
            return false;
        }
        if pivot != k {
            for j in 0..n {
                a.swap(k * n + j, pivot * n + j);
            }
            b.swap(k, pivot);
        }
        let (upper, lower) = a.split_at_mut((k + 1) * n);
        let row = &upper[k * n + k + 1..(k + 1) * n];
        let (head, tail) = b.split_at_mut(k + 1);
        for (line, y) in lower.chunks_exact_mut(n).zip(tail) {
            let f = line[k] / top;
            if f != 0.0 {
                for (v, u) in line[k + 1..].iter_mut().zip(row) {
                    *v -= f * u;
                }
                *y -= f * head[k];
            }
        }
    }
    for k in (0..n).rev() {
        let sum: f64 = (k + 1..n).map(|j| a[k * n + j] * b[j]).sum();
        b[k] = (b[k] - sum) / a[k * n + k];
    }
    b.iter().all(|x| x.is_finite())
}

/// Point `k` of a sequence that fills the unit cube evenly: `k` read backwards in a different prime base along each
/// axis (Halton 1960).
pub fn halton(k: usize, n: usize) -> Vec<f64> {
    let mut primes: Vec<usize> = Vec::with_capacity(n);
    let mut p = 2;
    while primes.len() < n {
        if primes.iter().all(|q| p % q != 0) {
            primes.push(p);
        }
        p += 1;
    }
    primes
        .iter()
        .map(|&base| {
            let (mut k, mut x, mut digit) = (k, 0.0, 1.0);
            while k > 0 {
                digit /= base as f64;
                x += digit * (k % base) as f64;
                k /= base;
            }
            x
        })
        .collect()
}

/// [`solve`] for a symmetric matrix, by Cholesky's method. `false` when it is not positive definite.
pub fn solve_convex(a: &mut [f64], b: &mut [f64]) -> bool {
    let n = b.len();
    for i in 0..n {
        for j in 0..=i {
            let sum: f64 = (0..j).map(|k| a[i * n + k] * a[j * n + k]).sum();
            let left = a[i * n + j] - sum;
            if j < i {
                a[i * n + j] = left / a[j * n + j];
            } else if left > 0.0 {
                a[i * n + i] = left.sqrt();
            } else {
                return false;
            }
        }
        let sum: f64 = (0..i).map(|k| a[i * n + k] * b[k]).sum();
        b[i] = (b[i] - sum) / a[i * n + i];
    }
    for i in (0..n).rev() {
        let sum: f64 = (i + 1..n).map(|k| a[k * n + i] * b[k]).sum();
        b[i] = (b[i] - sum) / a[i * n + i];
    }
    b.iter().all(|x| x.is_finite())
}

/// The root of `f` between `a` and `b`, where it changes sign, to within `tol` (Brent's method).
pub fn root(
    what: &str,
    mut a: f64,
    mut b: f64,
    tol: f64,
    mut f: impl FnMut(f64) -> Result<f64>,
) -> Result<f64> {
    let (mut fa, mut fb) = (f(a)?, f(b)?);
    if fa == 0.0 {
        return Ok(a);
    }
    if fb == 0.0 {
        return Ok(b);
    }
    if fa.signum() == fb.signum() || !fa.is_finite() || !fb.is_finite() {
        return Err(Error::no_convergence(
            format!("{what}: no root between {a:.6} and {b:.6}"),
            fa.abs().min(fb.abs()),
        ));
    }
    let (mut c, mut fc) = (a, fa);
    let mut d = b - a;
    let mut e = d;
    for _ in 0..200 {
        if fb.signum() == fc.signum() {
            (c, fc) = (a, fa);
            d = b - a;
            e = d;
        }
        if fc.abs() < fb.abs() {
            (a, b, c) = (b, c, b);
            (fa, fb, fc) = (fb, fc, fb);
        }
        let tol1 = 2.0 * f64::EPSILON * b.abs() + 0.5 * tol;
        let m = 0.5 * (c - b);
        if m.abs() <= tol1 || fb == 0.0 {
            return Ok(b);
        }
        if e.abs() >= tol1 && fa.abs() > fb.abs() {
            let s = fb / fa;
            let (mut p, mut q) = if a == c {
                (2.0 * m * s, 1.0 - s)
            } else {
                let (q, r) = (fa / fc, fb / fc);
                (
                    s * (2.0 * m * q * (q - r) - (b - a) * (r - 1.0)),
                    (q - 1.0) * (r - 1.0) * (s - 1.0),
                )
            };
            if p > 0.0 {
                q = -q;
            }
            p = p.abs();
            if 2.0 * p < (3.0 * m * q - (tol1 * q).abs()).min((e * q).abs()) {
                e = d;
                d = p / q;
            } else {
                d = m;
                e = m;
            }
        } else {
            d = m;
            e = m;
        }
        (a, fa) = (b, fb);
        b += if d.abs() > tol1 { d } else { tol1.copysign(m) };
        fb = f(b)?;
    }
    Err(Error::no_convergence(what, fb.abs()))
}

/// `∫ f` from `a` to `b` by Gauss and Legendre's rule with 8 points on each of 4 panels.
pub fn gauss(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    const X: [f64; 4] = [
        0.183_434_642_495_649_8,
        0.525_532_409_916_329,
        0.796_666_477_413_626_7,
        0.960_289_856_497_536_3,
    ];
    const W: [f64; 4] = [
        0.362_683_783_378_362,
        0.313_706_645_877_887_3,
        0.222_381_034_453_374_48,
        0.101_228_536_290_376_26,
    ];
    let h = (b - a) / 8.0;
    (0..4)
        .map(|k| {
            let mid = a + h * f64::from(2 * k + 1);
            X.iter()
                .zip(W)
                .map(|(x, w)| w * (f(mid - h * x) + f(mid + h * x)))
                .sum::<f64>()
        })
        .sum::<f64>()
        * h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solves_a_system_that_needs_pivoting() {
        let mut a = [0.0, 2.0, 1.0, 1.0, 1.0, 1.0, 2.0, 1.0, -1.0];
        let mut b = [7.0, 6.0, 1.0];
        assert!(solve(&mut a, &mut b));
        for (x, want) in b.iter().zip([1.0, 2.0, 3.0]) {
            assert!((x - want).abs() < 1e-14);
        }
        assert!(!solve(&mut [1.0, 2.0, 2.0, 4.0], &mut [1.0, 1.0]));
    }

    #[test]
    fn solves_where_the_matrix_is_that_of_a_valley() {
        let mut a = [4.0, 2.0, 1.0, 2.0, 5.0, 3.0, 1.0, 3.0, 6.0];
        let mut b = [11.0, 21.0, 25.0];
        assert!(solve_convex(&mut a, &mut b));
        for (x, want) in b.iter().zip([1.0, 2.0, 3.0]) {
            assert!((x - want).abs() < 1e-14);
        }
        // A saddle.
        assert!(!solve_convex(&mut [1.0, 2.0, 2.0, 1.0], &mut [1.0, 1.0]));
    }

    #[test]
    fn finds_roots_and_refuses_an_interval_without_one() {
        let r = root("cos", 1.0, 2.0, 1e-14, |x| Ok(x.cos())).unwrap();
        assert!((r - std::f64::consts::FRAC_PI_2).abs() < 1e-13);
        assert!(root("none", 0.0, 1.0, 1e-12, |x| Ok(x + 1.0)).is_err());
    }

    #[test]
    fn integrates() {
        assert!((gauss(0.0, 1.0, f64::exp) - (1f64.exp() - 1.0)).abs() < 1e-15);
    }
}
