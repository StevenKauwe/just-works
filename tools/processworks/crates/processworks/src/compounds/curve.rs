//! Properties over temperature.

use crate::{T_REF, numeric::gauss};

/// A property over temperature, in SI units and per mole, with its derivative and integrals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    pub form: Form,
    /// The temperatures it was fitted over, K. Outside them the curve goes on as its tangent at the end does. A form
    /// that ends at the critical temperature is used up to there, and keeps that value above; Aly and Lee's levels off
    /// at both ends and is used everywhere.
    pub t_min: f64,
    pub t_max: f64,
}

/// The equations curves come in. Constants are already in SI. The DIPPR numbers are those of the Design Institute for
/// Physical Properties, which most tables use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Form {
    /// `c0 + c1 T + c2 T² + c3 T³ + c4 T⁴`
    Polynomial([f64; 5]),
    /// Aly and Lee's ideal-gas heat capacity (DIPPR 107): `a + b ((c/T)/sinh(c/T))² + d ((e/T)/cosh(e/T))²`
    AlyLee([f64; 5]),
    /// `exp(a + b/T + c ln T + d T^e)` (DIPPR 101)
    Exponential([f64; 5]),
    /// `exp(a − b/(T + c))` (Antoine)
    Antoine([f64; 3]),
    /// Wagner's vapour pressure, `ln(p/pc) = (a τ + b τ^1.5 + c τ^2.5 + d τ^5)/Tr`: `[a, b, c, d, tc, pc]`
    Wagner([f64; 6]),
    /// `a / b^(1 + (1 − T/c)^d)` (DIPPR 105, liquid density), where `c` is the critical temperature
    Rackett([f64; 4]),
    /// `c0 + c1 τ^0.35 + c2 τ^(2/3) + c3 τ + c4 τ^(4/3)` (DIPPR 116, liquid density): `[c0, c1, c2, c3, c4, tc]`
    Density([f64; 6]),
    /// `a (1 − Tr)^(b + c Tr + d Tr² + e Tr³)` (DIPPR 106, heat of vaporisation): `[a, b, c, d, e, tc]`
    Watson([f64; 6]),
    /// `a T^b / (1 + c/T + d/T²)` (DIPPR 102, vapour transport)
    Power([f64; 4]),
    /// `a + exp(b/T + c + d T + e T²)` (liquid conductivity)
    OffsetExponential([f64; 5]),
}

impl Curve {
    pub fn new(form: Form, t_min: f64, t_max: f64) -> Self {
        Curve { form, t_min, t_max }
    }

    /// The value at `t`.
    pub fn at(&self, t: f64) -> f64 {
        let c = self.inside(t);
        let v = self.form.at(c);
        if c == t {
            v
        } else if self.form.is_exponential() {
            // ln y against 1/T is nearly straight for these, so go on along it.
            v * (self.steepness(c) * (1.0 / t - 1.0 / c)).exp()
        } else {
            v + self.form.slope(c) * (t - c)
        }
    }

    /// The derivative by temperature at `t`.
    pub fn slope(&self, t: f64) -> f64 {
        let c = self.inside(t);
        if c != t && self.form.is_exponential() {
            -self.at(t) * self.steepness(c) / (t * t)
        } else {
            self.form.slope(c)
        }
    }

    /// `∫ y dT` from `a` to `b`.
    pub fn integral(&self, a: f64, b: f64) -> f64 {
        self.primitive(b) - self.primitive(a)
    }

    /// `∫ y/T dT` from `a` to `b`.
    pub fn integral_over_t(&self, a: f64, b: f64) -> f64 {
        self.primitive_over_t(b) - self.primitive_over_t(a)
    }

    /// The temperature nearest to `t` where the form itself is used.
    fn inside(&self, t: f64) -> f64 {
        if let Form::AlyLee(_) = self.form {
            return t;
        }
        let end = self.form.critical_temperature().unwrap_or(self.t_max);
        t.max(self.t_min).min(end)
    }

    /// `d ln y / d(1/T)` at `t`.
    fn steepness(&self, t: f64) -> f64 {
        -t * t * self.form.slope(t) / self.form.at(t)
    }

    fn primitive(&self, t: f64) -> f64 {
        let c = self.inside(t);
        let base = self.form.primitive(c, self.t_min);
        if c != t && self.form.is_exponential() {
            return base + gauss(c, t, |t| self.at(t));
        }
        let d = t - c;
        base + self.form.at(c) * d + 0.5 * self.form.slope(c) * d * d
    }

    fn primitive_over_t(&self, t: f64) -> f64 {
        let c = self.inside(t);
        let base = self.form.primitive_over_t(c, self.t_min);
        if c == t {
            return base;
        }
        if self.form.is_exponential() {
            return base + gauss(c, t, |t| self.at(t) / t);
        }
        let (y, s) = (self.form.at(c), self.form.slope(c));
        base + (y - s * c) * (t / c).ln() + s * (t - c)
    }
}

impl Form {
    fn is_exponential(&self) -> bool {
        matches!(
            self,
            Form::Exponential(_) | Form::Antoine(_) | Form::Wagner(_)
        )
    }

    /// Where a property that only the liquid has comes to its end.
    fn critical_temperature(&self) -> Option<f64> {
        match *self {
            Form::Rackett([_, _, tc, _]) | Form::Density([.., tc]) | Form::Watson([.., tc]) => {
                Some(tc)
            }
            _ => None,
        }
    }

    fn at(&self, t: f64) -> f64 {
        match *self {
            Form::Polynomial([a, b, c, d, e]) => a + t * (b + t * (c + t * (d + t * e))),
            Form::AlyLee([a, b, c, d, e]) => {
                let (u, w) = (c / t, e / t);
                a + b * (u / u.sinh()).powi(2) + d * (w / w.cosh()).powi(2)
            }
            Form::Exponential([a, b, c, d, e]) => {
                let last = if d == 0.0 { 0.0 } else { d * t.powf(e) };
                (a + b / t + c * t.ln() + last).exp()
            }
            Form::Antoine([a, b, c]) => (a - b / (t + c)).exp(),
            Form::Wagner([a, b, c, d, tc, pc]) => {
                let tr = t / tc;
                let x = (1.0 - tr).max(0.0);
                let sum = a * x + b * x.powf(1.5) + c * x.powf(2.5) + d * x.powi(5);
                pc * (sum / tr).exp()
            }
            Form::Rackett([a, b, c, d]) => a / b.powf(1.0 + (1.0 - t / c).max(0.0).powf(d)),
            Form::Density([a, b, c, d, e, tc]) => {
                let x = (1.0 - t / tc).max(0.0);
                let third = x.cbrt();
                a + b * x.powf(0.35) + c * third * third + x * (d + e * third)
            }
            Form::Watson([a, b, c, d, e, tc]) => {
                let tr = t / tc;
                if tr >= 1.0 {
                    0.0
                } else {
                    a * (1.0 - tr).powf(b + tr * (c + tr * (d + tr * e)))
                }
            }
            Form::Power([a, b, c, d]) => a * t.powf(b) / (1.0 + c / t + d / (t * t)),
            Form::OffsetExponential([a, b, c, d, e]) => a + (b / t + c + t * (d + t * e)).exp(),
        }
    }

    /// The derivative. Zero from the critical temperature on for the properties that end there.
    fn slope(&self, t: f64) -> f64 {
        if self.critical_temperature().is_some_and(|tc| t >= tc) {
            return 0.0;
        }
        match *self {
            Form::Polynomial([_, b, c, d, e]) => b + t * (2.0 * c + t * (3.0 * d + t * 4.0 * e)),
            Form::AlyLee([_, b, c, d, e]) => {
                let (u, w) = (c / t, e / t);
                2.0 / t
                    * (b * (u / u.sinh()).powi(2) * (u / u.tanh() - 1.0)
                        + d * (w / w.cosh()).powi(2) * (w * w.tanh() - 1.0))
            }
            Form::Exponential([_, b, c, d, e]) => {
                let last = if d == 0.0 {
                    0.0
                } else {
                    d * e * t.powf(e - 1.0)
                };
                self.at(t) * (-b / (t * t) + c / t + last)
            }
            Form::Antoine([_, b, c]) => self.at(t) * b / (t + c).powi(2),
            Form::Wagner([a, b, c, d, tc, _]) => {
                let tr = t / tc;
                let x = (1.0 - tr).max(0.0);
                let sum = a * x + b * x.powf(1.5) + c * x.powf(2.5) + d * x.powi(5);
                let by_x = a + 1.5 * b * x.sqrt() + 2.5 * c * x.powf(1.5) + 5.0 * d * x.powi(4);
                -self.at(t) * (by_x * tr + sum) / (tc * tr * tr)
            }
            Form::Rackett([_, b, c, d]) => {
                self.at(t) * b.ln() * d * (1.0 - t / c).powf(d - 1.0) / c
            }
            Form::Density([_, b, c, d, e, tc]) => {
                let x = 1.0 - t / tc;
                let third = x.cbrt();
                -(0.35 * b * x.powf(-0.65) + 2.0 / 3.0 * c / third + d + 4.0 / 3.0 * e * third) / tc
            }
            Form::Watson([_, b, c, d, e, tc]) => {
                let tr = t / tc;
                let power = b + tr * (c + tr * (d + tr * e));
                let by_tr = c + tr * (2.0 * d + tr * 3.0 * e);
                self.at(t) * (by_tr * (1.0 - tr).ln() - power / (1.0 - tr)) / tc
            }
            Form::Power([_, b, c, d]) => {
                let below = 1.0 + c / t + d / (t * t);
                self.at(t) * (b + (c / t + 2.0 * d / (t * t)) / below) / t
            }
            Form::OffsetExponential([a, b, _, d, e]) => {
                (self.at(t) - a) * (-b / (t * t) + d + 2.0 * e * t)
            }
        }
    }

    /// `∫ y dT`, from `origin` where there is no closed form.
    fn primitive(&self, t: f64, origin: f64) -> f64 {
        match *self {
            Form::Polynomial([a, b, c, d, e]) => {
                t * (a + t * (b / 2.0 + t * (c / 3.0 + t * (d / 4.0 + t * e / 5.0))))
            }
            Form::AlyLee([a, b, c, d, e]) => {
                a * t + b * c / (c / t).tanh() - d * e * (e / t).tanh()
            }
            _ => gauss(origin, t, |t| self.at(t)),
        }
    }

    /// `∫ y/T dT`, likewise.
    fn primitive_over_t(&self, t: f64, origin: f64) -> f64 {
        match *self {
            Form::Polynomial([a, b, c, d, e]) => {
                a * (t / T_REF).ln() + t * (b + t * (c / 2.0 + t * (d / 3.0 + t * e / 4.0)))
            }
            Form::AlyLee([a, b, c, d, e]) => {
                let (u, w) = (c / t, e / t);
                a * (t / T_REF).ln() + b * (u / u.tanh() - ln_sinh(u))
                    - d * (w * w.tanh() - ln_cosh(w))
            }
            _ => gauss(origin, t, |t| self.at(t) / t),
        }
    }
}

fn ln_sinh(x: f64) -> f64 {
    x + (-(-2.0 * x).exp_m1() / 2.0).ln()
}

fn ln_cosh(x: f64) -> f64 {
    x + ((1.0 + (-2.0 * x).exp()) / 2.0).ln()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORMS: [Form; 10] = [
        Form::Polynomial([30.0, 0.05, -2e-5, 3e-9, -1e-13]),
        Form::AlyLee([33.363e0, 26.79, 2610.5, 8.896, 1169.0]),
        Form::Exponential([73.649, -7258.2, -7.3037, 4.1653e-6, 2.0]),
        Form::Antoine([23.2, 3816.4, -46.1]),
        Form::Wagner([-7.86, 1.84, -11.8, -1.2, 647.1, 22.06e6]),
        Form::Rackett([1000.0, 0.26, 647.1, 0.28]),
        Form::Density([17874.0, 35618.0, 19655.0, -9131.0, -31367.0, 647.1]),
        Form::Watson([5.2e4, 0.32, -0.21, 0.26, 0.1, 647.1]),
        Form::Power([6e-3, 0.85, 71.5, -2162.0]),
        Form::OffsetExponential([0.11, -161.6, 0.83, -0.0114, 6.08e-6]),
    ];

    #[test]
    fn slopes_and_integrals_match_differences_inside_and_outside_the_fit() {
        for form in FORMS {
            let c = Curve::new(form, 300.0, 500.0);
            for t in [250.0, 299.0, 350.0, 480.0, 560.0, 700.0] {
                let h = 2e-5 * t;
                let close = |a: f64, b: f64, what| {
                    assert!(
                        (a - b).abs() < 1e-6 * a.abs().max(b.abs()) + 1e-12,
                        "{form:?} {what} at {t}: {a} {b}"
                    )
                };
                close(c.slope(t), (c.at(t + h) - c.at(t - h)) / (2.0 * h), "slope");
                close(c.integral(t - h, t + h) / (2.0 * h), c.at(t), "integral");
                close(
                    c.integral_over_t(t - h, t + h) / (2.0 * h),
                    c.at(t) / t,
                    "integral over T",
                );
            }
            // Nothing jumps at the ends of the fit.
            for t in [300.0, 500.0] {
                assert!((c.at(t - 1e-9) / c.at(t + 1e-9) - 1.0).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn what_ends_at_the_critical_temperature_stays_there() {
        for form in FORMS {
            if let Some(tc) = form.critical_temperature() {
                let c = Curve::new(form, 300.0, tc);
                assert_eq!(c.at(tc), c.at(2.0 * tc));
                assert_eq!((c.slope(tc), c.slope(2.0 * tc)), (0.0, 0.0));
            }
        }
    }
}
