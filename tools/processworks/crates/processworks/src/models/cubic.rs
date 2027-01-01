//! Cubic equations of state: Peng and Robinson (1976 and 1978), Soave, Redlich and Kwong, and Stryjek and Vera's
//! second revision, with van der Waals mixing and Péneloux's volume translation. All derivatives are in closed form.

use super::helmholtz::Derivatives;
use super::{Model, Phase, Props, Want};
use crate::{Compound, Error, R, Result};
use std::cell::RefCell;

/// How attraction falls with temperature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Peng and Robinson 1976.
    Pr,
    /// Peng and Robinson 1978: better for heavy compounds.
    Pr78,
    /// Stryjek and Vera 1986: κ₁, κ₂ and κ₃ fitted per compound, for polar ones.
    Prsv2,
    /// Soave 1972.
    Srk,
}

/// The `√α` below which it fades out.
const FADES: f64 = 0.05;

/// `[κ₁, κ₂, κ₃]` of one compound.
pub type Prsv2 = [f64; 3];

#[derive(Debug, Clone)]
pub struct Cubic {
    kind: Kind,
    compounds: Vec<Compound>,
    /// `a` at the critical point, the slope of `√α`, and `b`.
    a_c: Vec<f64>,
    kappa: Vec<f64>,
    polar: Vec<Prsv2>,
    b: Vec<f64>,
    /// Volume translation, m³/mol.
    shift: Vec<f64>,
    /// `1 − kᵢⱼ`, row by row.
    mix: Vec<f64>,
    delta: [f64; 2],
}

#[derive(Default)]
struct Scratch {
    root_a: Vec<f64>,
    /// `½ d ln aᵢ/dT`
    slope: Vec<f64>,
    d_i: Vec<f64>,
    d_it: Vec<f64>,
    derivatives: Derivatives,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

impl Cubic {
    /// The equation for `compounds`, with every interaction zero.
    pub fn new(kind: Kind, compounds: Vec<Compound>) -> Result<Self> {
        if compounds.is_empty() {
            return Err(Error::input("a model needs at least one compound"));
        }
        let s = std::f64::consts::SQRT_2;
        let (delta, omega_a, omega_b) = match kind {
            Kind::Srk => (
                [1.0, 0.0],
                0.427_480_233_540_341_5,
                0.086_640_349_964_957_72,
            ),
            _ => (
                [1.0 + s, 1.0 - s],
                0.457_235_528_921_382_2,
                0.077_796_073_903_888_46,
            ),
        };
        let kappa = |w: f64| match kind {
            Kind::Pr78 if w > 0.491 => 0.379642 + w * (1.48503 + w * (-0.164423 + w * 0.016666)),
            Kind::Pr | Kind::Pr78 => 0.37464 + w * (1.54226 - w * 0.26992),
            Kind::Prsv2 => 0.378893 + w * (1.4897153 + w * (-0.17131848 + w * 0.0196554)),
            Kind::Srk => 0.480 + w * (1.574 - w * 0.176),
        };
        let n = compounds.len();
        Ok(Cubic {
            kind,
            a_c: compounds
                .iter()
                .map(|c| omega_a * (R * c.tc).powi(2) / c.pc)
                .collect(),
            kappa: compounds.iter().map(|c| kappa(c.omega)).collect(),
            polar: vec![[0.0; 3]; n],
            b: compounds
                .iter()
                .map(|c| omega_b * R * c.tc / c.pc)
                .collect(),
            shift: vec![0.0; n],
            mix: vec![1.0; n * n],
            delta,
            compounds,
        })
    }

    /// Set the interaction `kᵢⱼ` of a pair.
    pub fn set_interaction(&mut self, i: usize, j: usize, k: f64) {
        let n = self.compounds.len();
        if i != j {
            self.mix[i * n + j] = 1.0 - k;
            self.mix[j * n + i] = 1.0 - k;
        }
    }

    /// Set a compound's fitted constants for [`Kind::Prsv2`].
    pub fn set_polar(&mut self, i: usize, constants: Prsv2) {
        self.polar[i] = constants;
    }

    /// Translate volumes so that each compound's saturated liquid at 0.7 Tc has its measured density, where there is
    /// a measurement. Equilibrium doesn't change; densities do.
    pub fn match_densities(&mut self) -> Result<()> {
        for i in 0..self.compounds.len() {
            let c = &self.compounds[i];
            let Some(density) = c.liquid_density else {
                continue;
            };
            let t = (0.7 * c.tc).max(c.tm.unwrap_or(0.0));
            let pure = Cubic {
                polar: vec![self.polar[i]],
                ..Cubic::new(self.kind, vec![c.clone()])?
            };
            let p = crate::flash::saturation_pressure(&pure, t)?;
            let mut props = Props::default();
            pure.props(t, p, &[1.0], Phase::Liquid, Want::Fugacity, &mut props)?;
            self.shift[i] = props.volume - 1.0 / density.at(t);
        }
        Ok(())
    }

    /// `√α` and its derivative by temperature.
    fn root_alpha(&self, i: usize, t: f64) -> (f64, f64) {
        let tc = self.compounds[i].tc;
        let r = (t / tc).sqrt();
        let dr = 0.5 / (r * tc);
        let (mut k, mut dk) = (self.kappa[i], 0.0);
        if self.kind == Kind::Prsv2 {
            let [k1, k2, k3] = self.polar[i];
            let tr = r * r;
            // κ₁ holds below the critical point; above it the published advice is κ₀ alone. From one to the other in a
            // tenth of the critical temperature, for a jump in κ is one in the enthalpy, with no state in between.
            if tr < 1.0 && (k1, k2) != (0.0, 0.0) {
                let inner = k1 + k2 * (k3 - tr) * (1.0 - r);
                k += inner * (1.0 + r) * (0.7 - tr);
                let d_inner = -k2 * (2.0 * r * (1.0 - r) + (k3 - tr));
                dk = (d_inner * (1.0 + r) * (0.7 - tr)
                    + inner * ((0.7 - tr) - 2.0 * r * (1.0 + r)))
                    * dr;
            } else if tr >= 1.0 {
                let rest = -0.6 * k1 * (-10.0 * (tr - 1.0)).exp();
                k += rest;
                dk = -10.0 * rest / tc;
            }
        }
        let root = 1.0 + k * (1.0 - r);
        let slope = dk * (1.0 - r) - k * dr;
        // Far above the critical point (1030 K for nitrogen in Soave's form) this would go through zero: let it fade
        // out instead. Not cut off, for a corner here is a jump in a mixture's enthalpy, with no state in between.
        if root < FADES {
            let faded = FADES * (root / FADES - 1.0).max(-600.0).exp();
            (faded, slope * faded / FADES)
        } else {
            (root, slope)
        }
    }

    /// The compressibilities of the smallest and largest admissible roots.
    fn roots(&self, a: f64, b: f64) -> Option<(f64, f64)> {
        let [d1, d2] = self.delta;
        let (sum, product) = (d1 + d2, d1 * d2);
        let c2 = (sum - 1.0) * b - 1.0;
        let c1 = a + product * b * b - sum * b * (b + 1.0);
        let c0 = -(a * b + product * b * b * (b + 1.0));
        // Two steps of Newton's method take out what cancellation left.
        let polish = |mut z: f64| {
            for _ in 0..2 {
                let f = ((z + c2) * z + c1) * z + c0;
                let d = (3.0 * z + 2.0 * c2) * z + c1;
                if d != 0.0 && (f / d).abs() < 0.1 * z.abs() {
                    z -= f / d;
                }
            }
            z
        };
        let z = polish(cubic_roots(c2, c1, c0).into_iter().fold(0.0, f64::max));
        // The other two from their product and sum: at a low pressure the liquid's root is as small as the pressure,
        // and lost in the rounding of the largest.
        let product = -c0 / z;
        let half = 0.5
            * if product < z * z {
                (c1 - product) / z
            } else {
                -c2 - z
            };
        let square = half * half - product;
        let mut roots = [z; 3];
        if square >= 0.0 {
            let far = half + square.sqrt().copysign(half);
            roots = [z, polish(far), polish(product / far)];
        }
        let mut admissible = roots.into_iter().filter(|z| *z > b);
        let first = admissible.next()?;
        Some(admissible.fold((first, first), |(lo, hi), z| (lo.min(z), hi.max(z))))
    }
}

/// The real roots of `z³ + c2 z² + c1 z + c0`; a single one three times over.
fn cubic_roots(c2: f64, c1: f64, c0: f64) -> [f64; 3] {
    let shift = c2 / 3.0;
    let q = shift * shift - c1 / 3.0;
    let r = shift * (shift * shift - c1 / 2.0) + c0 / 2.0;
    if r * r < q * q * q {
        let theta = (r / q.powf(1.5)).clamp(-1.0, 1.0).acos();
        let scale = -2.0 * q.sqrt();
        let turn = std::f64::consts::TAU / 3.0;
        [0.0, turn, -turn].map(|by| scale * (theta / 3.0 + by).cos() - shift)
    } else {
        let s = -(r.abs() + (r * r - q * q * q).sqrt()).cbrt().copysign(r);
        let z = s + if s == 0.0 { 0.0 } else { q / s } - shift;
        [z; 3]
    }
}

impl Model for Cubic {
    fn name(&self) -> &str {
        match self.kind {
            Kind::Pr => "pr",
            Kind::Pr78 => "pr78",
            Kind::Prsv2 => "prsv2",
            Kind::Srk => "srk",
        }
    }

    fn compounds(&self) -> &[Compound] {
        &self.compounds
    }

    fn props(
        &self,
        t: f64,
        p: f64,
        x: &[f64],
        phase: Phase,
        want: Want,
        out: &mut Props,
    ) -> Result<()> {
        SCRATCH.with_borrow_mut(|s| self.fill(t, p, x, phase, want, out, s))
    }
}

impl Cubic {
    #[allow(clippy::too_many_arguments)]
    fn fill(
        &self,
        t: f64,
        p: f64,
        x: &[f64],
        phase: Phase,
        want: Want,
        out: &mut Props,
        s: &mut Scratch,
    ) -> Result<()> {
        let n = self.compounds.len();
        debug_assert_eq!(x.len(), n);
        s.root_a.clear();
        s.slope.clear();
        for i in 0..n {
            let (root, slope) = self.root_alpha(i, t);
            s.root_a.push(self.a_c[i].sqrt() * root);
            s.slope.push(slope / root);
        }
        s.d_i.clear();
        s.d_it.clear();
        let (mut d, mut d_t, mut b) = (0.0, 0.0, 0.0);
        for i in 0..n {
            let (mut sum, mut sum_t) = (0.0, 0.0);
            let row = &self.mix[i * n..(i + 1) * n];
            for ((&x, &m), (&ra, &sl)) in x.iter().zip(row).zip(s.root_a.iter().zip(&s.slope)) {
                let term = x * m * ra;
                sum += term;
                sum_t += term * sl;
            }
            let d_i = 2.0 * s.root_a[i] * sum;
            let d_it = d_i * s.slope[i] + 2.0 * s.root_a[i] * sum_t;
            s.d_i.push(d_i);
            s.d_it.push(d_it);
            d += 0.5 * x[i] * d_i;
            d_t += 0.5 * x[i] * d_it;
            b += x[i] * self.b[i];
        }
        let rt = R * t;
        let Some((small, large)) = self.roots(d * p / (rt * rt), b * p / rt) else {
            return Err(Error::OutOfRange(format!(
                "{} has no volume at {t:.2} K and {p:.4e} Pa",
                self.name()
            )));
        };
        let z = match phase {
            Phase::Vapor => large,
            Phase::Liquid => small,
        };
        let v = z * rt / p;
        out.root = Some(if large - small > 1e-9 {
            phase
        } else if v > 3.9 * b {
            // One root: a gas if it is roomier than the equation's own critical volume (3.9 b).
            Phase::Vapor
        } else {
            Phase::Liquid
        });
        out.volume = v - x.iter().zip(&self.shift).map(|(x, c)| x * c).sum::<f64>();

        // F = −ln(1 − b/V) − D/T f(V, B), and its derivatives at n = 1.
        let [d1, d2] = self.delta;
        let (u1, u2) = (v + d1 * b, v + d2 * b);
        let scale = 1.0 / (R * b * (d1 - d2));
        let f = scale * (u1 / u2).ln();
        let f_v = -1.0 / (R * u1 * u2);
        let f_b = -(f + v * f_v) / b;
        let g_v = 1.0 / (v - b) - 1.0 / v;
        let der = &mut s.derivatives;
        let f1_b = 1.0 / (v - b) - d * f_b / t;
        der.v = -g_v - d * f_v / t;
        der.n.clear();
        let ln = -(1.0 - b / v).ln();
        for i in 0..n {
            der.n.push(ln + f1_b * self.b[i] - f / t * s.d_i[i]);
        }
        if want >= Want::Slopes {
            let f_vv = scale * (1.0 / (u2 * u2) - 1.0 / (u1 * u1));
            let f_bv = -(2.0 * f_v + v * f_vv) / b;
            let t2 = t * t;
            der.vv = 1.0 / (v - b).powi(2) - 1.0 / (v * v) - d * f_vv / t;
            der.tv = d * f_v / t2 - f_v * d_t / t;
            let bv = -1.0 / (v - b).powi(2) - d * f_bv / t;
            let bt = d * f_b / t2 - f_b * d_t / t;
            der.nv.clear();
            der.nt.clear();
            for i in 0..n {
                der.nv.push(-g_v + bv * self.b[i] - f_v / t * s.d_i[i]);
                der.nt
                    .push(bt * self.b[i] + f / t2 * s.d_i[i] - f / t * s.d_it[i]);
            }
            if want >= Want::Hessian {
                let f_bb = -(2.0 * f_b + v * f_bv) / b;
                let n_b = 1.0 / (v - b);
                let bb = 1.0 / (v - b).powi(2) - d * f_bb / t;
                der.nn.clear();
                for i in 0..n {
                    for j in 0..n {
                        let a_ij = s.root_a[i] * s.root_a[j] * self.mix[i * n + j];
                        der.nn.push(
                            n_b * (self.b[i] + self.b[j]) + bb * self.b[i] * self.b[j]
                                - f_b / t * (self.b[i] * s.d_i[j] + self.b[j] * s.d_i[i])
                                - 2.0 * f / t * a_ij,
                        );
                    }
                }
            }
        }
        der.fill(t, p, v, want, out);
        Ok(())
    }
}
