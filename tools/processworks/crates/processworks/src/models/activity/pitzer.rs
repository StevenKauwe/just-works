//! One salt in water by Pitzer's equation (J. Phys. Chem. 77, 268, 1973). The salt counts as one compound, whole:
//! that it falls apart into ions is inside its activity coefficient, and it never leaves the liquid.

use super::{Excess, Law, reset};
use crate::T_REF;
use crate::models::{Props, Want};
use crate::{Error, Result};

/// Molar mass of water, kg/mol.
const WATER: f64 = 0.018_015_28;
/// Pitzer's `b`, (kg/mol)^½.
const B: f64 = 1.2;

/// How `β⁽²⁾` fades with the ionic strength, (kg/mol)^½.
const FAR: f64 = 12.0;

/// One of the equation's parameters over temperature, `c0 + c1 (1/T − 1/T₀) + c2 ln(T/T₀) + c3 (T − T₀) + c4 (T² − T₀²) +
/// c5 (1/T² − 1/T₀²)` with `T₀` = 298.15 K: the form PHREEQC has them in.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Parameter(pub [f64; 6]);

impl Parameter {
    /// Its value and derivative by temperature.
    fn at(&self, t: f64) -> (f64, f64) {
        let [c0, c1, c2, c3, c4, c5] = self.0;
        let (now, then) = (1.0 / t, 1.0 / T_REF);
        (
            c0 + c1 * (now - then)
                + c2 * (t / T_REF).ln()
                + c3 * (t - T_REF)
                + c4 * (t * t - T_REF * T_REF)
                + c5 * (now * now - then * then),
            -c1 * now * now + c2 * now + c3 + 2.0 * c4 * t - 2.0 * c5 * now.powi(3),
        )
    }
}

impl From<Law> for Parameter {
    fn from(law: Law) -> Self {
        let b = law.b / crate::R;
        Parameter([law.a + b / T_REF, b, 0.0, 0.0, 0.0, 0.0])
    }
}

/// A salt by its parameters.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Salt {
    /// How many cations and anions it gives, and their charges.
    pub ions: [f64; 2],
    pub charges: [f64; 2],
    /// `β⁽⁰⁾`, `β⁽¹⁾` and `β⁽²⁾` (kg/mol) and `Cᵠ` (kg²/mol²). Only a salt of two ions of charge 2, which associate, needs
    /// `β⁽²⁾`.
    pub beta0: Parameter,
    pub beta1: Parameter,
    pub beta2: Parameter,
    pub c_phi: Parameter,
    /// The molality (mol/kg of water) up to which these hold, or at which the salt comes out.
    pub most: f64,
    /// The temperatures (K) between which they hold.
    pub t_min: f64,
    pub t_max: f64,
}

/// Water with a salt.
#[derive(Debug, Clone)]
pub struct Pitzer {
    salt: Salt,
    /// Which compound is the water and which the salt.
    at: [usize; 2],
}

/// Debye and Hückel's `Aᵠ` for water, (kg/mol)^½, and its derivative by temperature (Chen, Britt, Boston and Evans,
/// AIChE J. 28, 588, 1982): within 0.3% of Pitzer's own table from 0 to 100 °C.
fn debye_huckel(t: f64) -> (f64, f64) {
    const T0: f64 = 273.15;
    let e = ((t - T0) / T0).exp();
    (
        -61.44534 * e + 2.864468 * e * e + 183.5379 * (t / T0).ln() - 0.6820223 * (t - T0)
            + 0.0007875695 * (t * t - T0 * T0)
            + 58.95788 * T0 / t,
        (-61.44534 * e + 2.0 * 2.864468 * e * e) / T0 + 183.5379 / t - 0.6820223
            + 2.0 * 0.0007875695 * t
            - 58.95788 * T0 / (t * t),
    )
}

impl Pitzer {
    /// Water is compound 0 and the salt 1.
    pub fn new(salt: Salt) -> Result<Self> {
        let [cations, anions] = salt.ions;
        let [plus, minus] = salt.charges;
        let whole = |v: f64| v >= 1.0 && v.fract() == 0.0;
        if !(whole(cations) && whole(anions) && whole(plus) && whole(minus))
            || cations * plus != anions * minus
        {
            return Err(Error::input("the ions of a salt must balance"));
        }
        if plus.max(minus) > 2.0 {
            return Err(Error::input(
                "a salt with an ion of charge 3 or more is not described here",
            ));
        }
        if !(salt.t_min > 0.0 && salt.t_min < salt.t_max) {
            return Err(Error::input(
                "a salt needs the temperatures between which it is known",
            ));
        }
        if salt.most.is_nan() || salt.most <= 0.0 {
            return Err(Error::input(
                "a salt needs a molality up to which it is known",
            ));
        }
        Ok(Pitzer { salt, at: [0, 1] })
    }

    /// The same with the salt as compound 0 and water as 1.
    pub fn salt_first(mut self) -> Self {
        self.at = [1, 0];
        self
    }

    /// The excess Gibbs energy over `R T` of a kilogram of water at molality `m`, and its first two derivatives by
    /// `m`. It is linear in the coefficients `[Aᵠ, β⁽⁰⁾, β⁽¹⁾, β⁽²⁾, Cᵠ]`.
    fn energy(&self, m: f64, [a, beta0, beta1, beta2, c_phi]: [f64; 5]) -> [f64; 3] {
        let [cations, anions] = self.salt.ions;
        let [plus, minus] = self.salt.charges;
        // The ionic strength is k m.
        let k = 0.5 * (cations * plus * plus + anions * minus * minus);
        let i = k * m;
        let s = i.sqrt();
        let d = 1.0 + B * s;
        let far = -4.0 * a / B;
        let pairs = 2.0 * cations * anions;
        let triples = pairs * cations * plus * c_phi / (2.0 * (plus * minus).sqrt());
        let mut out = [
            far * i * d.ln() + pairs * beta0 * m * m + triples * m.powi(3),
            far * k * (d.ln() + B * s / (2.0 * d))
                + pairs * 2.0 * beta0 * m
                + 3.0 * triples * m * m,
            far * k * k * B * (1.0 / d + 0.5 / (d * d)) / (2.0 * s)
                + pairs * 2.0 * beta0
                + 6.0 * triples * m,
        ];
        let near = if plus.min(minus) >= 2.0 { 1.4 } else { 2.0 };
        for (beta, alpha) in [(beta1, near), (beta2, FAR)] {
            let x = alpha * s;
            let fade = (-x).exp();
            let e = 1.0 - (1.0 + x) * fade;
            let scale = pairs * beta * 2.0 / (alpha * alpha * k);
            out[0] += scale * m * e;
            out[1] += scale * (e + 0.5 * x * x * fade);
            out[2] += pairs * beta * fade * (2.0 - 0.5 * x);
        }
        out
    }

    /// Where calculations on their way to an answer stop using Pitzer's powers of `m`, which soon go wild: well past
    /// what is known.
    fn end(&self) -> f64 {
        1.5 * self.salt.most
    }

    /// The same, going on straight from the end.
    fn straight(&self, m: f64, coefficients: [f64; 5]) -> [f64; 3] {
        let past = m - self.end();
        if past <= 0.0 {
            return self.energy(m, coefficients);
        }
        let [g, slope, _] = self.energy(self.end(), coefficients);
        [g + slope * past, slope, 0.0]
    }

    /// And there ions and water mix ideally by mole fraction, as they can at any `m`, not by molality.
    fn ideal_past_the_end(&self, m: f64, [g, slope, curve]: [f64; 3]) -> [f64; 3] {
        let nu: f64 = self.salt.ions.iter().sum();
        let end = self.end();
        if m <= end {
            return [g, slope, curve];
        }
        let sum = |m: f64| 1.0 + WATER * nu * m;
        let energy = |m: f64| nu * m - sum(m) * sum(m).ln() / WATER;
        let turn = |m: f64| -nu * sum(m).ln();
        [
            g + energy(m) - energy(end) - turn(end) * (m - end),
            slope + turn(m) - turn(end),
            curve - WATER * nu * nu / sum(m),
        ]
    }

    fn coefficients(&self, t: f64) -> ([f64; 5], [f64; 5]) {
        let Salt {
            beta0,
            beta1,
            beta2,
            c_phi,
            ..
        } = self.salt;
        let all = [
            debye_huckel(t),
            beta0.at(t),
            beta1.at(t),
            beta2.at(t),
            c_phi.at(t),
        ];
        (all.map(|c| c.0), all.map(|c| c.1))
    }

    /// The mean activity coefficient of the ions (molal) and the osmotic coefficient of water at molality `m` and
    /// temperature `t`.
    pub fn coefficients_at(&self, t: f64, m: f64) -> Result<(f64, f64)> {
        self.known(t, m)?;
        let nu: f64 = self.salt.ions.iter().sum();
        let [g, slope, _] = self.energy(m, self.coefficients(t).0);
        Ok(((slope / nu).exp(), 1.0 - (g - m * slope) / (nu * m)))
    }

    fn known(&self, t: f64, m: f64) -> Result<()> {
        let Salt { t_min, t_max, .. } = self.salt;
        if !(t_min..=t_max).contains(&t) {
            return Err(Error::OutOfRange(format!(
                "salt in water at {t:.2} K: it is known from {t_min:.2} to {t_max:.2} K"
            )));
        }
        if m > 0.0 && m <= self.salt.most {
            Ok(())
        } else {
            Err(Error::OutOfRange(format!(
                "{m:.3} mol of salt in a kilogram of water: it is known up to {:.3}",
                self.salt.most
            )))
        }
    }
}

impl Excess for Pitzer {
    fn name(&self) -> &str {
        "pitzer"
    }

    fn size(&self) -> usize {
        2
    }

    fn missing(&self) -> Vec<[usize; 2]> {
        Vec::new()
    }

    fn splits_liquids(&self) -> bool {
        false
    }

    fn salt(&self) -> Option<usize> {
        Some(self.at[1])
    }

    fn check(&self, t: f64, x: &[f64]) -> Result<()> {
        let [water, salt] = self.at.map(|i| x[i]);
        if salt == 0.0 {
            return Ok(());
        }
        self.known(t, salt / (water * WATER))
    }

    fn ln_gamma(&self, t: f64, x: &[f64], want: Want, out: &mut Props) {
        reset(out, 2, want);
        let nu: f64 = self.salt.ions.iter().sum();
        // The logarithm of the salt's own activity has no end at zero: stop at a trace of a trace.
        let [w, s] = self.at;
        let (water, salt) = (x[w], x[s].max(1e-200));
        let m = salt / (water * WATER);
        let (now, by_t) = self.coefficients(t);
        let [g, slope, curve] = self.ideal_past_the_end(m, self.straight(m, now));
        out.ln_phi[w] = WATER * (g - m * slope - nu * m) - water.ln();
        out.ln_phi[s] = nu * m.ln() + slope - salt.ln();
        if want >= Want::Slopes {
            let [g, slope, _] = self.straight(m, by_t);
            out.dt[w] = WATER * (g - m * slope);
            out.dt[s] = slope;
        }
        if want >= Want::Hessian {
            let cross = 1.0 - (nu + m * curve) / water;
            out.dn[3 * w] = 1.0 - 1.0 / water + WATER * m * (nu + m * curve) / water;
            out.dn[1] = cross;
            out.dn[2] = cross;
            out.dn[3 * s] = 1.0 + (nu - 1.0) / salt + curve / (water * WATER);
        }
    }
}
