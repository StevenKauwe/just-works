//! Water and steam by the industrial formulation of 1997 (IAPWS R7-97(2012), "IF97"): 273.15 to 1073.15 K up to 100 MPa
//! and to 2273.15 K up to 50 MPa, with IAPWS's viscosity (R12-08) and thermal conductivity (R15-11).
//!
//! [`at_tp`], [`at_ph`], [`at_ps`] and [`saturation`] give the published values, per kilogram and from IF97's own
//! reference state (internal energy and entropy are zero in the liquid at the triple point). [`Steam`] is the same as a
//! [`Model`], per mole and from the crate's reference state.
//!
//! IF97 is five equations, each for its own region. Where they meet they differ a little (enthalpies by up to about
//! 0.15 kJ/kg), so an enthalpy or entropy that falls into such a gap gives the state at the edge of it.

mod data;

use super::{BoilingLine, Model, Phase, Props, Want};
use crate::{Compound, Error, P_REF, Result, T_REF};
use std::f64::consts::PI;

/// J/(kg K)
const R_WATER: f64 = 461.526;
/// Critical temperature (K), pressure (Pa) and density (kg/m³).
const T_C: f64 = 647.096;
const P_C: f64 = 22.064e6;
const RHO_C: f64 = 322.0;
/// The range, and where the regions end (K, Pa).
const T_MIN: f64 = 273.15;
const T_13: f64 = 623.15;
const T_25: f64 = 1073.15;
const T_MAX: f64 = 2273.15;
const P_MAX: f64 = 100e6;
const P_MAX_5: f64 = 50e6;

/// Water in one phase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// K and Pa.
    pub t: f64,
    pub p: f64,
    /// m³/kg
    pub v: f64,
    /// J/kg and J/(kg K).
    pub h: f64,
    pub s: f64,
    /// Heat capacities, J/(kg K).
    pub cp: f64,
    pub cv: f64,
    /// m/s
    pub speed_of_sound: f64,
    /// `−(∂v/∂p)/v` at constant temperature, 1/Pa.
    pub compressibility: f64,
}

/// Water at a pressure and an enthalpy or entropy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    One(Point),
    /// Boiling: `quality` is the share of the mass that is vapour.
    Two {
        quality: f64,
        liquid: Point,
        vapor: Point,
    },
}

impl State {
    fn mean(&self, of: fn(&Point) -> f64) -> f64 {
        match self {
            State::One(point) => of(point),
            State::Two {
                quality,
                liquid,
                vapor,
            } => (1.0 - quality) * of(liquid) + quality * of(vapor),
        }
    }

    /// K
    pub fn t(&self) -> f64 {
        self.mean(|p| p.t)
    }
    /// m³/kg
    pub fn v(&self) -> f64 {
        self.mean(|p| p.v)
    }
    /// J/kg
    pub fn h(&self) -> f64 {
        self.mean(|p| p.h)
    }
    /// J/(kg K)
    pub fn s(&self) -> f64 {
        self.mean(|p| p.s)
    }
    /// The share of the mass that is vapour, while there are two phases.
    pub fn quality(&self) -> Option<f64> {
        match self {
            State::One(_) => None,
            State::Two { quality, .. } => Some(*quality),
        }
    }
}

/// Saturation pressure (Pa) at `t` (K): region 4, equation 30.
pub fn saturation_pressure(t: f64) -> Result<f64> {
    if !(T_MIN..=T_C).contains(&t) {
        return Err(Error::OutOfRange(format!(
            "water boils between {T_MIN} and {T_C} K, not at {t:.2} K"
        )));
    }
    Ok(boiling_pressure(t))
}

const REGION_4: [f64; 10] = [
    0.11670521452767e4,
    -0.72421316703206e6,
    -0.17073846940092e2,
    0.12020824702470e5,
    -0.32325550322333e7,
    0.14915108613530e2,
    -0.48232657361591e4,
    0.40511340542057e6,
    -0.23855557567849,
    0.65017534844798e3,
];

fn boiling_pressure(t: f64) -> f64 {
    let n = &REGION_4;
    let x = t + n[8] / (t - n[9]);
    let a = (x + n[0]) * x + n[1];
    let b = (n[2] * x + n[3]) * x + n[4];
    let c = (n[5] * x + n[6]) * x + n[7];
    1e6 * (2.0 * c / (-b + (b * b - 4.0 * a * c).sqrt())).powi(4)
}

/// Saturation temperature (K) at `p` (Pa): region 4, equation 31.
pub fn saturation_temperature(p: f64) -> Result<f64> {
    let (least, most) = (boiling_pressure(T_MIN), boiling_pressure(T_C));
    if !(least..=most).contains(&p) {
        return Err(Error::OutOfRange(format!(
            "water boils between {least:.1} and {most:.4e} Pa, not at {p:.4e} Pa"
        )));
    }
    let n = &REGION_4;
    let y = (p / 1e6).powf(0.25);
    let e = (y + n[2]) * y + n[5];
    let f = (n[0] * y + n[3]) * y + n[6];
    let g = (n[1] * y + n[4]) * y + n[7];
    let d = 2.0 * g / (-f - (f * f - 4.0 * e * g).sqrt());
    let sum = n[9] + d;
    let t = 0.5 * (sum - (sum * sum - 4.0 * (n[8] + n[9] * d)).sqrt());
    Ok(t.clamp(T_MIN, T_C))
}

/// The liquid and the vapour that boil at `t` (K).
pub fn saturation(t: f64) -> Result<(Point, Point)> {
    let p = saturation_pressure(t)?;
    Ok((point(t, p, Phase::Liquid)?, point(t, p, Phase::Vapor)?))
}

/// Water at `t` (K) and `p` (Pa); on the saturation line, the liquid.
pub fn at_tp(t: f64, p: f64) -> Result<Point> {
    point(t, p, stable(t, p))
}

/// Water at `p` (Pa) and the enthalpy `h` (J/kg).
pub fn at_ph(p: f64, h: f64) -> Result<State> {
    invert(p, h, "enthalpy", |a| (a.h, a.cp, R_WATER * a.t), guess_by_h)
}

/// Water at `p` (Pa) and the entropy `s` (J/(kg K)).
pub fn at_ps(p: f64, s: f64) -> Result<State> {
    invert(p, s, "entropy", |a| (a.s, a.cp / a.t, R_WATER), guess_by_s)
}

/// The hottest it goes at `p`.
fn hottest(p: f64) -> f64 {
    if p <= P_MAX_5 { T_MAX } else { T_25 }
}

fn stable(t: f64, p: f64) -> Phase {
    if t < T_C && p >= boiling_pressure(t) {
        Phase::Liquid
    } else {
        Phase::Vapor
    }
}

/// Sums of `n xᴵ yᴶ` over a table: the value, and the derivatives `[by x, by y, xx, xy, yy]`.
fn sums(table: &[(i32, i32, f64)], x: f64, y: f64) -> (f64, [f64; 5]) {
    let mut value = 0.0;
    let mut d = [0.0; 5];
    for &(i, j, n) in table {
        let term = n * x.powi(i) * y.powi(j);
        let (i, j) = (f64::from(i), f64::from(j));
        value += term;
        d[0] += i * term;
        d[1] += j * term;
        d[2] += i * (i - 1.0) * term;
        d[3] += i * j * term;
        d[4] += j * (j - 1.0) * term;
    }
    (
        value,
        [
            d[0] / x,
            d[1] / y,
            d[2] / (x * x),
            d[3] / (x * y),
            d[4] / (y * y),
        ],
    )
}

fn value(table: &[(i32, i32, f64)], x: f64, y: f64) -> f64 {
    table
        .iter()
        .map(|&(i, j, n)| n * x.powi(i) * y.powi(j))
        .sum()
}

/// Water at `t` and `p` in the given phase, stable there or right at its edge.
fn point(t: f64, p: f64, phase: Phase) -> Result<Point> {
    let inside = (T_MIN..=T_MAX).contains(&t) && p > 0.0 && p <= P_MAX && t <= hottest(p);
    if !inside {
        return Err(Error::OutOfRange(format!(
            "IF97 holds from {T_MIN} to {T_25} K up to 100 MPa and to {T_MAX} K up to 50 MPa, not at {t:.2} K and {p:.4e} Pa"
        )));
    }
    if t > T_25 {
        return Ok(steam(t, p, 1000.0, 0.0, &data::IDEAL_5, &data::REGION_5));
    }
    if t <= T_13 && phase == Phase::Liquid {
        return Ok(liquid(t, p));
    }
    if t > T_13 && p > edge_23(t) {
        return dense(t, p, phase);
    }
    Ok(steam(t, p, 540.0, 0.5, &data::IDEAL_2, &data::REGION_2))
}

/// The edge between regions 2 and 3 (equation 5): the pressure at `t`.
fn edge_23(t: f64) -> f64 {
    1e6 * (0.34805185628969e3 + t * (-0.11671859879975e1 + t * 0.10192970039326e-2))
}

/// Region 1 (equation 7).
fn liquid(t: f64, p: f64) -> Point {
    let (pi, tau) = (p / 16.53e6, 1386.0 / t);
    let (g, [x, y, xx, xy, yy]) = sums(&data::REGION_1, 7.1 - pi, tau - 1.222);
    from_gibbs(t, p, pi, tau, [g, -x, y, xx, -xy, yy])
}

/// Regions 2 and 5 (equations 15 and 32): `ln π`, a table of powers of `τ = scale/T`, and one of `π` and `τ − shift`.
fn steam(
    t: f64,
    p: f64,
    scale: f64,
    shift: f64,
    ideal: &[(i32, i32, f64)],
    rest: &[(i32, i32, f64)],
) -> Point {
    let (pi, tau) = (p / 1e6, scale / t);
    let (g0, [_, y0, _, _, yy0]) = sums(ideal, 1.0, tau);
    let (g, [x, y, xx, xy, yy]) = sums(rest, pi, tau - shift);
    let all = [
        pi.ln() + g0 + g,
        1.0 / pi + x,
        y0 + y,
        xx - 1.0 / (pi * pi),
        xy,
        yy0 + yy,
    ];
    from_gibbs(t, p, pi, tau, all)
}

/// From `γ = g/(RT)` and its derivatives by `π` and `τ`: `[γ, π, τ, ππ, πτ, ττ]` (tables 3 and 12).
fn from_gibbs(t: f64, p: f64, pi: f64, tau: f64, [g, x, y, xx, xy, yy]: [f64; 6]) -> Point {
    let v = R_WATER * t / p * pi * x;
    let cp = -tau * tau * yy;
    let mixed = (x - tau * xy).powi(2);
    Point {
        t,
        p,
        v,
        h: R_WATER * t * tau * y,
        s: R_WATER * (tau * y - g),
        cp: R_WATER * cp,
        cv: R_WATER * (cp + mixed / xx),
        speed_of_sound: (R_WATER * t * x * x / (-mixed / cp - xx)).sqrt(),
        compressibility: -pi * xx / (x * p),
    }
}

/// The first row of table 30, which goes with `ln δ`.
const N_3: f64 = 0.10658070028513e1;

/// Region 3 (equation 28) is by density: `p` and `∂p/∂ρ` over `RT`.
fn pressure_3(rho: f64, t: f64) -> (f64, f64) {
    let delta = rho / RHO_C;
    let (_, [d, _, dd, _, _]) = sums(&data::REGION_3, delta, T_C / t);
    (
        rho * (N_3 + delta * d),
        N_3 + delta * (2.0 * d + delta * dd),
    )
}

/// Region 3 at a pressure: the density is searched for in the equation itself. IAPWS's backward equations for it
/// (R5) would be 26 more tables and less exact.
fn dense(t: f64, p: f64, phase: Phase) -> Result<Point> {
    let target = p / (R_WATER * t);
    // Between the turning points of the pressure below the critical temperature the state is not a state: Newton's
    // method comes from outside and does not reach them, for the pressure bends towards it on both sides.
    let single = t >= T_C;
    let from_above = phase == Phase::Liquid;
    let (mut lo, mut hi) = match (single, from_above) {
        (true, _) => (50.0, 800.0),
        (false, true) => (RHO_C, 800.0),
        (false, false) => (50.0, RHO_C),
    };
    let mut rho = if from_above || (single && p > 1.3 * P_C) {
        hi
    } else {
        (1.3 * target).max(lo)
    };
    let mut last = f64::INFINITY;
    for _ in 0..100 {
        let (now, slope) = pressure_3(rho, t);
        let step = (target - now) / slope;
        if slope > 0.0 && step.abs() < 1e-8 * rho {
            return Ok(point_3(t, p, rho + step));
        }
        if slope <= 0.0 {
            // Too far, past a turning point.
            *(if from_above { &mut lo } else { &mut hi }) = rho;
        } else if now < target {
            lo = rho;
        } else {
            hi = rho;
        }
        let next = rho + step;
        let shrinks = step.abs() < 0.9 * std::mem::replace(&mut last, step.abs());
        rho = if slope > 0.0 && next > lo && next < hi && shrinks {
            next
        } else {
            0.5 * (lo + hi)
        };
        if hi - lo < 1e-13 * hi {
            return Ok(point_3(t, p, rho));
        }
    }
    Err(Error::no_convergence(
        format!("the density of water at {t:.4} K and {p:.6e} Pa"),
        (pressure_3(rho, t).0 / target - 1.0).abs(),
    ))
}

fn point_3(t: f64, p: f64, rho: f64) -> Point {
    let (delta, tau) = (rho / RHO_C, T_C / t);
    let (f, [d, y, dd, dy, yy]) = sums(&data::REGION_3, delta, tau);
    // Table 31.
    let z = N_3 + delta * d;
    let by_density = z + delta * (d + delta * dd);
    let by_t = z - delta * tau * dy;
    let cv = -tau * tau * yy;
    Point {
        t,
        p,
        v: 1.0 / rho,
        h: R_WATER * t * (tau * y + z),
        s: R_WATER * (tau * y - f - N_3 * delta.ln()),
        cp: R_WATER * (cv + by_t * by_t / by_density),
        cv: R_WATER * cv,
        speed_of_sound: (R_WATER * t * (by_density + by_t * by_t / cv)).sqrt(),
        compressibility: 1.0 / (rho * R_WATER * t * by_density),
    }
}

/// The temperature at `p` and enthalpy `h` by the backward equations 11 and 22 to 24, good to 0.03 K in regions 1 and 2
/// and only a place to start elsewhere.
fn guess_by_h(p: f64, h: f64, phase: Phase) -> f64 {
    let (pi, x) = (p / 1e6, h / 2e6);
    if phase == Phase::Liquid {
        value(&data::T_PH_1, pi, h / 2.5e6 + 1.0)
    } else if pi <= 4.0 {
        value(&data::T_PH_2A, pi, x - 2.1)
    } else if pi < 0.90584278514723e3 + h * (-0.67955786399241e-3 + h * 0.12809002730136e-9) {
        value(&data::T_PH_2B, pi - 2.0, x - 2.6)
    } else {
        value(&data::T_PH_2C, pi + 25.0, x - 1.8)
    }
}

/// The same by entropy: equations 13 and 25 to 27.
fn guess_by_s(p: f64, s: f64, phase: Phase) -> f64 {
    let pi = p / 1e6;
    if phase == Phase::Liquid {
        value(&data::T_PS_1, pi, s / 1e3 + 2.0)
    } else if pi <= 4.0 {
        value(&data::T_PS_2A, pi.powf(0.25), s / 2e3 - 2.0)
    } else if s >= 5.85e3 {
        value(&data::T_PS_2B, pi, 10.0 - s / 785.3)
    } else {
        value(&data::T_PS_2C, pi, 2.0 - s / 2925.1)
    }
}

/// The state at `p` where a property comes to `target`: `of` gives it, its slope by temperature and its scale.
fn invert(
    p: f64,
    target: f64,
    what: &str,
    of: fn(&Point) -> (f64, f64, f64),
    guess: fn(f64, f64, Phase) -> f64,
) -> Result<State> {
    let miss = |a: &Point| of(a).0 - target;
    // Past the critical pressure there is one branch, which `point` follows from the liquid's side.
    let (mut coldest, mut hottest, mut phase) = (T_MIN, hottest(p), Phase::Liquid);
    if p < boiling_pressure(T_MIN) {
        phase = Phase::Vapor;
    } else if let Ok(t) = saturation_temperature(p) {
        let (liquid, vapor) = (point(t, p, Phase::Liquid)?, point(t, p, Phase::Vapor)?);
        let (below, above) = (miss(&liquid), miss(&vapor));
        if below <= 0.0 && above >= 0.0 && above > below {
            return Ok(State::Two {
                quality: below / (below - above),
                liquid,
                vapor,
            });
        }
        if below > 0.0 {
            hottest = t;
        } else {
            (coldest, phase) = (t, Phase::Vapor);
        }
    }
    let (first, last) = (point(coldest, p, phase)?, point(hottest, p, phase)?);
    if !(miss(&first) <= 0.0 && miss(&last) >= 0.0) {
        return Err(Error::OutOfRange(format!(
            "IF97 has no state with an {what} of {target:.6e} at {p:.4e} Pa"
        )));
    }
    let in_region_1 =
        phase == Phase::Liquid && (hottest <= T_13 || miss(&point(T_13, p, Phase::Liquid)?) >= 0.0);
    let mut t = guess(
        p,
        target,
        if in_region_1 {
            Phase::Liquid
        } else {
            Phase::Vapor
        },
    );
    if !(coldest..=hottest).contains(&t) {
        t = 0.5 * (coldest + hottest);
    }
    let mut last = f64::INFINITY;
    for _ in 0..200 {
        let here = point(t, p, phase)?;
        let (value, slope, scale) = of(&here);
        let step = (target - value) / slope;
        if (target - value).abs() < 1e-10 * scale || hottest - coldest < 4.0 * f64::EPSILON * t {
            return Ok(State::One(here));
        }
        if value < target {
            coldest = t;
        } else {
            hottest = t;
        }
        // Newton's steps must at least halve each time: around the peak of the heat capacity they can go round in circles.
        let next = t + step;
        t = if next > coldest && next < hottest && step.abs() < 0.5 * last {
            next
        } else {
            0.5 * (coldest + hottest)
        };
        last = step.abs();
    }
    Err(Error::no_convergence(
        format!("the temperature for an {what} of {target:.6e} at {p:.4e} Pa"),
        hottest - coldest,
    ))
}

impl Point {
    /// Viscosity, Pa s (R12-08 without its critical enhancement, as recommended for industrial use: it exceeds 2 % only
    /// between 645.91 and 650.77 K at 245.8 to 405.3 kg/m³). Up to 1173.15 K.
    pub fn viscosity(&self) -> Result<f64> {
        if self.t > 1173.15 {
            return Err(Error::OutOfRange(format!(
                "the viscosity of water is known up to 1173.15 K, not at {:.2} K",
                self.t
            )));
        }
        let (t, rho) = (self.t / T_C, 1.0 / (self.v * RHO_C));
        let thin: f64 = (data::VISCOSITY_0.iter().rev()).fold(0.0, |sum, h| sum / t + h);
        let dense = rho * value(&data::VISCOSITY_1, 1.0 / t - 1.0, rho - 1.0);
        Ok(1e-4 * t.sqrt() / thin * dense.exp())
    }

    /// Thermal conductivity, W/(m K) (R15-11, with its critical enhancement). Up to 1173.15 K.
    pub fn conductivity(&self) -> Result<f64> {
        let viscosity = self.viscosity()? / 1e-6;
        let (t, rho) = (self.t / T_C, 1.0 / (self.v * RHO_C));
        let polynomial = |n: &[f64], x: f64| n.iter().rev().fold(0.0, |sum, n| sum * x + n);
        let thin = t.sqrt() / polynomial(&data::CONDUCTIVITY_0, 1.0 / t);
        let rows: [f64; 5] =
            std::array::from_fn(|i| polynomial(&data::CONDUCTIVITY_1[i], rho - 1.0));
        let dense = (rho * polynomial(&rows, 1.0 / t - 1.0)).exp();
        // Near the critical point fluctuations carry heat too: more, the longer they are.
        let far = (data::FAR_FROM_CRITICAL.iter())
            .find(|(up_to, _)| rho <= *up_to)
            .map_or(0.0, |(_, n)| 1.0 / polynomial(n, rho));
        let swing = rho * (rho * self.compressibility * P_C - far * 1.5 / t);
        let y = 0.13 / 0.4 * (swing.max(0.0) / 0.06).powf(0.63 / 1.239);
        let critical = if y < 1.2e-7 {
            0.0
        } else {
            let ratio = self.cv / self.cp;
            let long = (1.0 - ratio) * y.atan() + ratio * y;
            let short = -(-1.0 / (1.0 / y + y * y / (3.0 * rho * rho))).exp_m1();
            let cp = self.cp / 461.51805;
            177.8514 * rho * cp * t / viscosity * 2.0 / (PI * y) * (long - short)
        };
        Ok(1e-3 * (thin * dense + critical))
    }
}

/// Water and steam as a property model. Its ideal gas is IF97's own, moved so that enthalpy and entropy are zero at
/// 298.15 K and 101325 Pa like every other model's: what IF97 gives less 2547.96 kJ/kg and 6.9618 kJ/(kg K).
#[derive(Debug, Clone)]
pub struct Steam {
    water: [Compound; 1],
    /// IF97's enthalpy (J/kg) and entropy (J/(kg K)) of the ideal gas at the crate's reference state.
    h_ref: f64,
    s_ref: f64,
}

/// IF97's enthalpy (J/kg) and entropy (J/(kg K)) of steam as an ideal gas.
fn ideal(t: f64, p: f64) -> (f64, f64) {
    let gas = if t > T_25 {
        steam(t, p, 1000.0, 0.0, &data::IDEAL_5, &[])
    } else {
        steam(t, p, 540.0, 0.5, &data::IDEAL_2, &[])
    };
    (gas.h, gas.s)
}

impl Steam {
    /// `water` must be water; its molar mass turns IF97's kilograms into moles.
    pub fn new(water: Compound) -> Result<Self> {
        if water.cas != "7732-18-5" {
            return Err(Error::input(format!(
                "steam tables are for water, not {}",
                water.name
            )));
        }
        let (h_ref, s_ref) = ideal(T_REF, P_REF);
        Ok(Steam {
            water: [water],
            h_ref,
            s_ref,
        })
    }
}

impl Model for Steam {
    fn name(&self) -> &str {
        "steam"
    }

    fn compounds(&self) -> &[Compound] {
        &self.water
    }

    fn splits_liquids(&self) -> bool {
        false
    }

    fn temperatures(&self, p: f64) -> (f64, f64) {
        (T_MIN, hottest(p))
    }

    fn boiling_line(&self) -> Option<BoilingLine> {
        Some(BoilingLine {
            from: T_MIN,
            to: T_C,
            pressure: boiling_pressure,
        })
    }

    fn gas_constant(&self) -> f64 {
        R_WATER * self.water[0].molar_mass
    }

    /// There is one root everywhere: which phase is stable is the saturation line's to say, not the equations' of the
    /// two sides, which differ from it by some parts in a hundred thousand.
    fn props(
        &self,
        t: f64,
        p: f64,
        _x: &[f64],
        _phase: Phase,
        want: Want,
        out: &mut Props,
    ) -> Result<()> {
        let at = at_tp(t, p)?;
        let (h, s) = ideal(t, p);
        let rt = R_WATER * t;
        let fill = |to: &mut Vec<f64>, value: f64| {
            to.clear();
            to.push(value);
        };
        fill(&mut out.ln_phi, (at.h - h) / rt - (at.s - s) / R_WATER);
        if want >= Want::Slopes {
            fill(&mut out.dt, (h - at.h) / (rt * t));
            fill(&mut out.dp, at.v / rt - 1.0 / p);
        }
        if want >= Want::Hessian {
            fill(&mut out.dn, 0.0);
        }
        out.volume = at.v * self.water[0].molar_mass;
        out.root = Some(if t >= T_C && at.v * RHO_C < 1.0 {
            Phase::Liquid
        } else {
            stable(t, p)
        });
        Ok(())
    }

    fn ideal_gas(&self, t: f64, p: f64, _x: &[f64]) -> Result<(f64, f64)> {
        let (h, s) = ideal(t, p);
        let m = self.water[0].molar_mass;
        Ok((m * (h - self.h_ref), m * (s - self.s_ref)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The release's tables 7, 9, 24 and 29.
    #[test]
    fn backward_equations_match_the_release() {
        use Phase::{Liquid, Vapor};
        let by_h = [
            (Liquid, 3.0, 500.0, 391.798509),
            (Liquid, 80.0, 500.0, 378.108626),
            (Liquid, 80.0, 1500.0, 611.041229),
            (Vapor, 0.001, 3000.0, 534.433241),
            (Vapor, 3.0, 3000.0, 575.373370),
            (Vapor, 3.0, 4000.0, 1010.77577),
            (Vapor, 5.0, 3500.0, 801.299102),
            (Vapor, 5.0, 4000.0, 1015.31583),
            (Vapor, 25.0, 3500.0, 875.279054),
            (Vapor, 40.0, 2700.0, 743.056411),
            (Vapor, 60.0, 2700.0, 791.137067),
            (Vapor, 60.0, 3200.0, 882.756860),
        ];
        let by_s = [
            (Liquid, 3.0, 0.5, 307.842258),
            (Liquid, 80.0, 0.5, 309.979785),
            (Liquid, 80.0, 3.0, 565.899909),
            (Vapor, 0.1, 7.5, 399.517097),
            (Vapor, 0.1, 8.0, 514.127081),
            (Vapor, 2.5, 8.0, 1039.84917),
            (Vapor, 8.0, 6.0, 600.484040),
            (Vapor, 8.0, 7.5, 1064.95556),
            (Vapor, 90.0, 6.0, 1038.01126),
            (Vapor, 20.0, 5.75, 697.992849),
            (Vapor, 80.0, 5.25, 854.011484),
            (Vapor, 80.0, 5.75, 949.017998),
        ];
        for (phase, p, h, t) in by_h {
            let got = guess_by_h(p * 1e6, h * 1e3, phase);
            assert!((got / t - 1.0).abs() < 1e-8, "{p} {h}: {got}, not {t}");
        }
        for (phase, p, s, t) in by_s {
            let got = guess_by_s(p * 1e6, s * 1e3, phase);
            assert!((got / t - 1.0).abs() < 1e-8, "{p} {s}: {got}, not {t}");
        }
    }
}
