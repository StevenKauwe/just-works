//! Equilibria at a given enthalpy or entropy.

use super::{
    Equilibrium, Trial, Unknown, at_fraction, check_state, fewer, finish, holds, mixed, normalize,
    tp,
};
use crate::models::{Phase, Want};
use crate::{Error, Model, Props, Result, numeric};

/// What is given besides the pressure.
#[derive(Clone, Copy, PartialEq)]
enum Heat {
    Enthalpy,
    Entropy,
}

impl Heat {
    fn name(self) -> &'static str {
        self.pick("enthalpy", "entropy")
    }

    fn pick<T>(self, h: T, s: T) -> T {
        match self {
            Heat::Enthalpy => h,
            Heat::Entropy => s,
        }
    }

    fn of(self, e: &Equilibrium) -> f64 {
        self.pick(e.h(), e.s())
    }
}

/// Equilibrium at pressure `p` (Pa) and enthalpy `h` (J/mol of mixture).
pub fn ph(model: &dyn Model, p: f64, h: f64, z: &[f64]) -> Result<Equilibrium> {
    let tol = 1e-9 * (h.abs() + 1e3);
    at_heat(model, p, h, z, tol, Heat::Enthalpy, None)
}

/// [`ph`], looking first near the temperature `guess` (K): the same answer, sooner.
pub fn ph_near(model: &dyn Model, p: f64, h: f64, z: &[f64], guess: f64) -> Result<Equilibrium> {
    let tol = 1e-9 * (h.abs() + 1e3);
    at_heat(model, p, h, z, tol, Heat::Enthalpy, Some(guess))
}

/// Equilibrium at pressure `p` (Pa) and entropy `s` (J/(mol K)).
pub fn ps(model: &dyn Model, p: f64, s: f64, z: &[f64]) -> Result<Equilibrium> {
    let tol = 1e-9 * (s.abs() + 10.0);
    at_heat(model, p, s, z, tol, Heat::Entropy, None)
}

fn at_heat(
    model: &dyn Model,
    p: f64,
    target: f64,
    z: &[f64],
    tol: f64,
    heat: Heat,
    guess: Option<f64>,
) -> Result<Equilibrium> {
    let what = heat.name();
    let of = |e: &Equilibrium| heat.of(e);
    if !target.is_finite() {
        return Err(Error::input(format!("an {what} of {target}")));
    }
    let z = normalize(model, z)?;
    check_state(300.0, p)?;
    let solve = |t: f64| tp(model, t, p, &z);
    // Both rise with temperature. Start from the guess or the middle of the ideal gas's range and walk out, about as
    // far as the ideal gas's heat capacity says, and further each time.
    let mean_tc: f64 = model
        .compounds()
        .iter()
        .zip(&z)
        .map(|(c, z)| c.tc * z)
        .sum();
    let (coldest, hottest) = model.temperatures(p);
    let first = guess
        .filter(|t| *t > coldest && *t < hottest)
        .unwrap_or(0.75 * mean_tc)
        .clamp(coldest, hottest);
    // A model may have no answer there (a brine boils dry, a gas model is too cold), so look around, step by step.
    let start = |step: i32| (first * 1.15f64.powi(step)).clamp(coldest, hottest);
    if let Some(boiling) = pure(model, p, &z, target, heat) {
        return Ok(boiling);
    }
    let mut e = solve(start(0)).or_else(|error| {
        (1..12)
            .flat_map(|step| [step, -step])
            .find_map(|step| solve(start(step)).ok())
            .ok_or(error)
    })?;
    // The quick way: from whole equilibria that get closer each time.
    for _ in 0..6 {
        if (target - of(&e)).abs() <= tol {
            return Ok(e);
        }
        let next = match slide(model, &e, target, tol, heat)? {
            Some(Slide::There(found)) => return Ok(found),
            Some(Slide::Towards(t)) => t.clamp(0.7 * e.t, 1.4 * e.t).clamp(coldest, hottest),
            None => break,
        };
        match solve(next) {
            Ok(closer) if (closer.t / e.t - 1.0).abs() > 1e-12 => e = closer,
            _ => break,
        }
    }
    // The sure way: a bracket, closed.
    let mut t = e.t;
    let (mut lo, mut hi): (Option<Equilibrium>, Option<Equilibrium>) = (None, None);
    let (mut factor, mut reach) = (1.15f64, 1.5);
    let mut edge: Option<f64> = None;
    for _ in 0..60 {
        let miss = target - of(&e);
        if miss.abs() <= tol {
            return Ok(e);
        }
        let (h, s) = model.ideal_gas(t, p, &z)?;
        let (h2, s2) = model.ideal_gas(1.001 * t, p, &z)?;
        let slope = heat.pick(h2 - h, s2 - s) / (0.001 * t);
        let step = (reach * miss / slope).abs().max(1e-9 * t);
        let next = if miss > 0.0 {
            lo = Some(e);
            if hi.is_some() {
                break;
            }
            (t + step).min(t * factor).min(hottest)
        } else {
            hi = Some(e);
            if lo.is_some() {
                break;
            }
            (t - step).max(t / factor).max(coldest)
        };
        // Not past where it had no answer before.
        let next = match edge {
            Some(edge) if (next - t) * (next - edge) >= 0.0 && (next - t) * (edge - t) > 0.0 => {
                0.5 * (t + edge)
            }
            _ => next,
        };
        if next == t {
            return Err(Error::OutOfRange(format!(
                "no temperature from {coldest:.0} to {hottest:.0} K, as far as {} goes, gives an {what} of {target:.6e} at \
                 {p:.4e} Pa",
                model.name()
            )));
        }
        let from = std::mem::replace(&mut t, next);
        factor = (factor * 1.1).min(1.5);
        reach *= 2.0;
        e = loop {
            match solve(t) {
                Ok(e) => break e,
                Err(error) if (t / from - 1.0).abs() < 1e-7 => {
                    // The end of the model, or only a gap in it: look on the other side.
                    let way: f64 = if miss > 0.0 { 1.15 } else { 1.0 / 1.15 };
                    let over = (1..12)
                        .map(|k| (from * way.powi(k)).clamp(coldest, hottest))
                        .find_map(|t| solve(t).ok());
                    let Some(over) = over else {
                        return Err(Error::OutOfRange(format!(
                            "no {what} of {target:.6e} at {p:.4e} Pa as far as the model goes: {error}"
                        )));
                    };
                    t = over.t;
                    edge = None;
                    break over;
                }
                // Past where the model has answers: go half as far.
                Err(_) => {
                    edge = Some(t);
                    t = 0.5 * (t + from);
                }
            }
        };
    }
    let (Some(mut lo), Some(mut hi)) = (lo, hi) else {
        return Err(Error::no_convergence(
            format!("the temperature for an {what}"),
            f64::NAN,
        ));
    };
    // Along the line through the last two places, or halfway where that leads out of the bracket or gains little: the
    // curve bends where phases come and go.
    let at = |e: &Equilibrium| (e.t, of(e) - target);
    let (mut old, mut new) = (at(&lo), at(&hi));
    if old.1.abs() < new.1.abs() {
        std::mem::swap(&mut old, &mut new);
    }
    for step in 0..200 {
        if hi.t - lo.t < 1e-10 * hi.t {
            break;
        }
        let straight = new.0 - new.1 * (new.0 - old.0) / (new.1 - old.1);
        let gaining = step == 0 || new.1.abs() < 0.5 * old.1.abs();
        let t = if gaining && straight > lo.t && straight < hi.t {
            straight
        } else {
            0.5 * (lo.t + hi.t)
        };
        let e = solve(t)?;
        (old, new) = (new, at(&e));
        if new.1.abs() <= tol {
            return Ok(e);
        }
        if new.1 < 0.0 {
            lo = e;
        } else {
            hi = e;
        }
    }
    Ok(mixed(lo, hi, of, target))
}

/// A pure compound that boils: at one temperature, with as much vapour as it takes.
fn pure(model: &dyn Model, p: f64, z: &[f64], target: f64, heat: Heat) -> Option<Equilibrium> {
    let i = z.iter().position(|z| *z == 1.0)?;
    if p > 0.98 * model.compounds()[i].pc {
        return None;
    }
    let mut e = at_fraction(model, Unknown::Temperature, p, 0.5, z).ok()?;
    let [vapor, liquid] = &mut e.phases[..] else {
        return None;
    };
    let [v, l] = [&vapor, &liquid].map(|p| heat.pick(p.h, p.s));
    let share = (target - l) / (v - l);
    if share <= 0.0 || share >= 1.0 {
        return None;
    }
    (vapor.fraction, liquid.fraction) = (share, 1.0 - share);
    Some(e)
}

enum Slide {
    There(Equilibrium),
    /// Not with these phases, but nearer to this temperature.
    Towards(f64),
}

/// From the equilibrium `e`, solve for the temperature and the moles of each compound in the vapour together, by
/// Newton's method on the balances of fugacity and heat. `None` when it leads nowhere.
fn slide(
    model: &dyn Model,
    e: &Equilibrium,
    target: f64,
    tol: f64,
    heat: Heat,
) -> Result<Option<Slide>> {
    let (p, z) = (e.p, &e.z);
    let r = model.gas_constant();
    let live: Vec<usize> = (0..z.len()).filter(|i| z[*i] > 0.0).collect();
    let n = live.len();
    let two = match e.phases.len() {
        1 => false,
        2 if n > 1 => true,
        _ => return Ok(None),
    };
    let mut trials: Vec<Trial> = e
        .phases
        .iter()
        .map(|a| Trial {
            phase: match a.kind {
                super::Kind::Vapor => Phase::Vapor,
                super::Kind::Liquid | super::Kind::Solid => Phase::Liquid,
            },
            beta: a.fraction,
            x: a.x.clone(),
            props: Props::default(),
        })
        .collect();
    let mut t = e.t;
    let mut warmer = Props::default();
    let want = if two { Want::Hessian } else { Want::Slopes };
    for _ in 0..12 {
        // The heat, and how it grows with temperature while the phases stay as they are.
        let (mut value, mut capacity) = (0.0, 0.0);
        let dt = 1e-5 * t;
        for a in &mut trials {
            let known = model.props(t, p, &a.x, a.phase, want, &mut a.props);
            if known.is_err()
                || model
                    .props(t + dt, p, &a.x, a.phase, Want::Slopes, &mut warmer)
                    .is_err()
            {
                return Ok(None);
            }
            let now = model.heat(t, p, &a.x, &a.props)?;
            let then = model.heat(t + dt, p, &a.x, &warmer)?;
            value += a.beta * heat.pick(now.0, now.1);
            capacity += a.beta * heat.pick(then.0 - now.0, then.1 - now.1) / dt;
        }
        let miss = target - value;
        let (mut rise, mut worst) = (0.0, 0.0f64);
        // d(moles of the vapour)/dT and the part that brings the phases into balance.
        let (mut by_t, mut settle) = (vec![0.0; n], vec![0.0; n]);
        if let [a, b] = &trials[..] {
            let mut matrix = vec![0.0; n * n];
            let mut carried = vec![0.0; n];
            let scale: Vec<f64> = live
                .iter()
                .map(|&i| (a.x[i] * b.x[i] / z[i]).sqrt())
                .collect();
            for (row, &i) in live.iter().enumerate() {
                let (y, x) = (a.x[i], b.x[i]);
                if y <= 0.0 || x <= 0.0 {
                    return Ok(None);
                }
                let gap = (y / x).ln() + a.props.ln_phi[i] - b.props.ln_phi[i];
                let slope = a.props.dt[i] - b.props.dt[i];
                worst = worst.max(gap.abs());
                // What a mole of it brings along from the liquid to the vapour.
                carried[row] = heat.pick(-r * t * t * slope, -r * (t * slope + gap));
                (settle[row], by_t[row]) = (-gap * scale[row], -slope * scale[row]);
                for (column, &j) in live.iter().enumerate() {
                    let ideal = if i == j { z[i] / (x * y) } else { 0.0 };
                    let at = i * z.len() + j;
                    let mixed = b.beta * a.props.dn[at] + a.beta * b.props.dn[at];
                    matrix[row * n + column] = scale[row] * scale[column] * (ideal - 1.0 + mixed);
                }
            }
            if !numeric::solve(&mut matrix.clone(), &mut settle)
                || !numeric::solve(&mut matrix, &mut by_t)
            {
                return Ok(None);
            }
            for row in 0..n {
                let size = scale[row] * a.beta * b.beta;
                settle[row] *= size;
                by_t[row] *= size;
                rise += carried[row] * settle[row];
                capacity += carried[row] * by_t[row];
            }
        }
        // The heat grows with temperature at any equilibrium.
        if capacity.is_nan() || capacity <= 0.0 {
            return Ok(None);
        }
        let step = (miss - rise) / capacity;
        if miss.abs() <= 0.1 * tol && worst < 1e-10 {
            return arrived(model, t, p, z, trials).map(|e| {
                Some(match e {
                    Some(e) if (heat.of(&e) - target).abs() <= tol => Slide::There(e),
                    _ => Slide::Towards(t),
                })
            });
        }
        let mut step = step.clamp(-0.3 * t, 0.4 * t);
        let [a, b] = &mut trials[..] else {
            t += step;
            // That far away it is likely to be another phase, or to have parted in two.
            if step.abs() > 0.02 * t {
                break;
            }
            continue;
        };
        // Stay inside the feed.
        let mut length = 1.0f64;
        let moves: Vec<f64> = (0..n).map(|k| settle[k] + by_t[k] * step).collect();
        for (&i, &d) in live.iter().zip(&moves) {
            let vapor = a.beta * a.x[i];
            let room = if d < 0.0 { -vapor } else { z[i] - vapor };
            if d.abs() > 0.9 * room.abs() {
                length = length.min(0.9 * room / d);
            }
        }
        if length < 0.1 {
            // One of the phases is running out.
            t += step;
            break;
        }
        step *= length;
        t += step;
        let mut share = 0.0;
        for (&i, &d) in live.iter().zip(&moves) {
            a.x[i] = a.beta * a.x[i] + length * d;
            b.x[i] = z[i] - a.x[i];
            share += a.x[i];
        }
        a.x.iter_mut().for_each(|x| *x /= share);
        b.x.iter_mut().for_each(|x| *x /= 1.0 - share);
        (a.beta, b.beta) = (share, 1.0 - share);
    }
    Ok(Some(Slide::Towards(t)))
}

/// The equilibrium at the end of the way, or `None` if other phases would be there.
fn arrived(
    model: &dyn Model,
    t: f64,
    p: f64,
    z: &[f64],
    trials: Vec<Trial>,
) -> Result<Option<Equilibrium>> {
    let [a, b] = &trials[..] else {
        return tp(model, t, p, z).map(Some);
    };
    if fewer(&trials) || (model.splits_liquids() && !holds(model, t, p, z, a, b)?) {
        return Ok(None);
    }
    finish(model, t, p, z.to_vec(), trials).map(Some)
}
