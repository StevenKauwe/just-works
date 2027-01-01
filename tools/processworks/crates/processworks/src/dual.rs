//! Numbers that carry their first and second derivatives along (forward-mode differentiation), so that a formula
//! written once gives exact slopes and curvatures.

use std::ops::{Add, Mul, Sub};

/// A value with its gradient `d` and its Hessian `h` in `N` variables.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dual<const N: usize> {
    pub v: f64,
    pub d: [f64; N],
    pub h: [[f64; N]; N],
}

impl<const N: usize> Dual<N> {
    pub fn constant(v: f64) -> Self {
        Dual {
            v,
            d: [0.0; N],
            h: [[0.0; N]; N],
        }
    }

    /// The variable number `i`, at the value `v`.
    pub fn variable(i: usize, v: f64) -> Self {
        let mut x = Self::constant(v);
        x.d[i] = 1.0;
        x
    }

    /// `f` of this number, from the value of `f` and of its first two derivatives here.
    #[inline(always)]
    pub fn chain(self, f: f64, f1: f64, f2: f64) -> Self {
        let mut out = Self::constant(f);
        for a in 0..N {
            out.d[a] = f1 * self.d[a];
            for b in 0..N {
                out.h[a][b] = f1 * self.h[a][b] + f2 * self.d[a] * self.d[b];
            }
        }
        out
    }

    #[inline(always)]
    pub fn recip(self) -> Self {
        let r = 1.0 / self.v;
        self.chain(r, -r * r, 2.0 * r * r * r)
    }

    #[inline(always)]
    pub fn ln(self) -> Self {
        let r = 1.0 / self.v;
        self.chain(self.v.ln(), r, -r * r)
    }

    /// `Σ cₖ xᵏ`
    #[inline(always)]
    pub fn polynomial(self, c: &[f64]) -> Self {
        let (mut f, mut f1, mut half_f2) = (0.0, 0.0, 0.0);
        for c in c.iter().rev() {
            half_f2 = half_f2 * self.v + f1;
            f1 = f1 * self.v + f;
            f = f * self.v + c;
        }
        self.chain(f, f1, 2.0 * half_f2)
    }
}

impl<const N: usize> Add for Dual<N> {
    type Output = Self;
    #[inline(always)]
    fn add(mut self, o: Self) -> Self {
        self.v += o.v;
        for a in 0..N {
            self.d[a] += o.d[a];
            for b in 0..N {
                self.h[a][b] += o.h[a][b];
            }
        }
        self
    }
}

impl<const N: usize> Sub for Dual<N> {
    type Output = Self;
    #[inline(always)]
    fn sub(self, o: Self) -> Self {
        self + o * -1.0
    }
}

impl<const N: usize> Mul for Dual<N> {
    type Output = Self;
    #[inline(always)]
    fn mul(self, o: Self) -> Self {
        let mut out = Self::constant(self.v * o.v);
        for a in 0..N {
            out.d[a] = self.v * o.d[a] + o.v * self.d[a];
            for b in 0..N {
                out.h[a][b] = self.v * o.h[a][b]
                    + o.v * self.h[a][b]
                    + self.d[a] * o.d[b]
                    + o.d[a] * self.d[b];
            }
        }
        out
    }
}

impl<const N: usize> Add<f64> for Dual<N> {
    type Output = Self;
    #[inline(always)]
    fn add(mut self, o: f64) -> Self {
        self.v += o;
        self
    }
}

impl<const N: usize> Mul<f64> for Dual<N> {
    type Output = Self;
    #[inline(always)]
    fn mul(mut self, o: f64) -> Self {
        self.v *= o;
        for a in 0..N {
            self.d[a] *= o;
            for b in 0..N {
                self.h[a][b] *= o;
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `x² / (1 + y) + ln(x y)` at x = 1.5, y = 0.4, against its derivatives by hand.
    #[test]
    fn derivatives_are_exact() {
        let (x, y) = (1.5, 0.4);
        let (u, w) = (Dual::<2>::variable(0, x), Dual::<2>::variable(1, y));
        let f = u.polynomial(&[0.0, 0.0, 1.0]) * (w + 1.0).recip() + (u * w).ln();
        let q = 1.0 + y;
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-14, "{a} {b}");
        near(f.v, x * x / q + (x * y).ln());
        near(f.d[0], 2.0 * x / q + 1.0 / x);
        near(f.d[1], -x * x / (q * q) + 1.0 / y);
        near(f.h[0][0], 2.0 / q - 1.0 / (x * x));
        near(f.h[0][1], -2.0 * x / (q * q));
        near(f.h[1][0], f.h[0][1]);
        near(f.h[1][1], 2.0 * x * x / (q * q * q) - 1.0 / (y * y));
    }
}
