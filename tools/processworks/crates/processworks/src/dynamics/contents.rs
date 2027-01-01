//! What is inside a vessel: the equilibrium of a mixture whose internal energy and volume are known (or whose
//! temperature and volume, or pressure and enthalpy), which is what the balances of a vessel give.
//!
//! All phases, the temperature and the pressure are solved together by Newton's method, from the last answer when
//! there is one. The unknowns are `ln K` of every compound and the share of every phase but one, `ln T` and `ln p`,
//! which works for a boiling pure compound too, where temperature and pressure alone don't say how much has boiled.
//! A test of its stability (the tangent plane's) then says whether a phase is missing. With nothing to start from, nested searches in
//! temperature and pressure find a start: at a given temperature the volume falls with pressure, and at a given
//! volume the internal energy rises with temperature, always (Michelsen, *Fluid Phase Equilibria* 158, 1999, 617).

use crate::flash::{self, Equilibrium, Kind};
use crate::models::{BoilingLine, Phase, Want};
use crate::{Error, Model, Props, R, Result, numeric};
use std::cell::RefCell;

/// The two things known about a mixture, per mole: J/mol, m³/mol, K, Pa.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Known {
    EnergyVolume { u: f64, v: f64 },
    TemperatureVolume { t: f64, v: f64 },
    PressureEnthalpy { p: f64, h: f64 },
    TemperaturePressure { t: f64, p: f64 },
}

impl Known {
    fn said(self) -> String {
        match self {
            Known::EnergyVolume { u, v } => {
                format!("the state with an internal energy of {u:.6e} J/mol in {v:.6e} m3/mol")
            }
            Known::TemperatureVolume { t, v } => format!("the state at {t:.2} K in {v:.6e} m3/mol"),
            Known::PressureEnthalpy { p, h } => {
                format!("the state at {p:.4e} Pa with an enthalpy of {h:.6e} J/mol")
            }
            Known::TemperaturePressure { t, p } => format!("the state at {t:.2} K and {p:.4e} Pa"),
        }
    }
}

/// Internal energy, J/mol of mixture.
pub fn energy(e: &Equilibrium) -> f64 {
    e.h() - e.p * e.v()
}

/// The equilibrium of the mixture `z` (mole fractions) with these two properties. `near` is an answer close by, such
/// as the one a moment before: it makes this many times faster and doesn't change the result.
pub fn solve(
    model: &dyn Model,
    known: Known,
    z: &[f64],
    near: Option<&Equilibrium>,
) -> Result<Equilibrium> {
    check(model, known, z)?;
    if let Some(line) = model.boiling_line() {
        return along(model, &line, known, z, near);
    }
    if let Some(near) = near
        && let Some(found) = settle(model, known, z, start(near))?
    {
        return Ok(found);
    }
    let mut width = 1e-3;
    let mut full = false;
    let mut closest = None;
    for _ in 0..3 {
        let found = search(model, known, z, width)?;
        full = rigid(model, &found)?;
        let rough = merged(start(&found));
        // A phase too many leaves no way to converge: then without each in turn, the least first.
        let several = if rough.phases.len() > 1 {
            rough.phases.len()
        } else {
            0
        };
        let mut tries = vec![rough.clone()];
        tries.extend((0..several).map(|k| {
            let mut fewer = rough.clone();
            fewer.phases.sort_by(|a, b| a.1.total_cmp(&b.1));
            fewer.phases.remove(k);
            fewer
        }));
        for guess in tries {
            if let Some(found) = settle(model, known, z, guess)? {
                return Ok(found);
            }
        }
        width *= 1e-3;
        closest = Some(found);
    }
    if full {
        return Err(Error::OutOfRange(format!(
            "it is full of liquid, which the model {} can't compress: that takes an equation of state",
            model.name()
        )));
    }
    // At a critical point the phases are too much alike for Newton's method, but what the last search closed in on is
    // as good as an answer when it has what was asked for.
    if let (Known::EnergyVolume { u, v }, Some(e)) = (known, closest)
        && (energy(&e) - u).abs() < 1e-7 * R * e.t
        && (e.v() / v - 1.0).abs() < 1e-7
    {
        return Ok(e);
    }
    Err(Error::no_convergence(known.said(), f64::NAN))
}

/// Whether it is all liquid whose volume the pressure doesn't change, as in an activity coefficient model.
pub(super) fn rigid(model: &dyn Model, e: &Equilibrium) -> Result<bool> {
    let mut props = Props::default();
    for a in e.phases.iter().filter(|a| a.fraction > 0.0) {
        if a.kind == Kind::Vapor {
            return Ok(false);
        }
        let more = 1.01 * e.p + 1e3;
        model.props(e.t, more, &a.x, Phase::Liquid, Want::Fugacity, &mut props)?;
        if props.volume != a.v {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The same for a pure compound whose phases meet on a given line: one unknown, the temperature, while it boils.
fn along(
    model: &dyn Model,
    line: &BoilingLine,
    known: Known,
    z: &[f64],
    near: Option<&Equilibrium>,
) -> Result<Equilibrium> {
    let v = match known {
        Known::TemperaturePressure { .. } | Known::PressureEnthalpy { .. } => {
            return search(model, known, z, 0.0);
        }
        Known::TemperatureVolume { v, .. } | Known::EnergyVolume { v, .. } => v,
    };
    // Outside the line the one phase there is can't be the wrong one.
    let mut guess = near.filter(|e| e.phases.len() == 1).map(start);
    if let Some(guess) = guess.take()
        && let Some(found) = settle(model, known, z, guess)?
    {
        return Ok(found);
    }
    // Both phases at `t`, shared out so that they take up `v`: a share below 0 or above 1 when there is only one.
    let boiling = |t: f64| -> Result<Equilibrium> {
        let p = (line.pressure)(t);
        let one =
            |p: f64, phase| flash::from_phases(model, t, p, z, vec![(phase, 0.5, z.to_vec())]);
        let mut e = one(p * (1.0 - 1e-13), Phase::Vapor)?;
        e.phases.extend(one(p, Phase::Liquid)?.phases);
        e.p = p;
        let share = (v - e.phases[1].v) / (e.phases[0].v - e.phases[1].v);
        (e.phases[0].fraction, e.phases[1].fraction) = (share, 1.0 - share);
        Ok(e)
    };
    let there = |e: &Equilibrium| (0.0..=1.0).contains(&e.phases[0].fraction);
    let edge = match known {
        Known::EnergyVolume { u, .. } => {
            // Its energy rises with temperature until one phase is gone.
            let (mut low, mut high) = (boiling(line.from)?, None);
            let (mut a, mut b) = (line.from, line.to);
            let mut t = near.map_or(0.5 * (a + b), |e| e.t);
            let mut gap = f64::INFINITY;
            if there(&low) && energy(&low) <= u {
                while b - a > 1e-14 * b {
                    if !(t > a && t < b) {
                        t = 0.5 * (a + b);
                        if !(t > a && t < b) {
                            break;
                        }
                    }
                    let e = boiling(t)?;
                    let both = there(&e);
                    let miss = energy(&e) - u;
                    if both && miss.abs() < 1e-13 * (R * t).max(u.abs()) {
                        return Ok(e);
                    }
                    if both && miss < 0.0 {
                        (a, low) = (t, e);
                    } else {
                        (b, high) = (t, both.then_some(miss));
                    }
                    // A straight line between the two, a little past the root so that both ends close in.
                    let halves = b - a > 0.5 * gap;
                    gap = b - a;
                    t = match high {
                        Some(over) if !halves => {
                            let under = u - energy(&low);
                            a + gap * (under / (under + over)).clamp(1e-3, 0.999)
                        }
                        _ => 0.5 * (a + b),
                    };
                }
                if high.is_some() {
                    return Ok(low);
                }
            } else if low.phases[0].fraction < 0.0 {
                // A pressed liquid: about as warm as the one that boils with this energy.
                let warmth = |t: f64| -> Result<f64> {
                    let e = boiling(t)?;
                    let liquid = &e.phases[1];
                    Ok(liquid.h - e.p * liquid.v - u)
                };
                while b - a > 0.1 {
                    t = 0.5 * (a + b);
                    if warmth(t)? < 0.0 { a = t } else { b = t }
                }
                low = boiling(a)?;
                low.phases[0].fraction = 0.0;
            }
            low
        }
        Known::TemperatureVolume { t, .. } if t < line.to => {
            let e = boiling(t.max(line.from))?;
            if there(&e) {
                return Ok(e);
            }
            e
        }
        _ => boiling(line.to * (1.0 - 1e-9))?,
    };
    let phase = if edge.phases[0].fraction > 0.5 {
        Phase::Vapor
    } else {
        Phase::Liquid
    };
    let guess = Guess {
        t: edge.t,
        p: edge.p,
        phases: vec![(phase, 1.0, z.to_vec())],
    };
    match settle(model, known, z, guess)? {
        Some(found) => Ok(found),
        // In a gap between two of the model's equations: the edge of it.
        None => search(model, known, z, 1e-9),
    }
}

fn check(model: &dyn Model, known: Known, z: &[f64]) -> Result<()> {
    let n = model.compounds().len();
    if z.len() != n {
        return Err(Error::input(format!(
            "{} mole fractions for {n} compounds",
            z.len()
        )));
    }
    let sum: f64 = z.iter().sum();
    if !(z.iter().all(|z| *z >= 0.0) && (sum - 1.0).abs() < 1e-9) {
        return Err(Error::input(
            "mole fractions must be zero or more and add up to 1",
        ));
    }
    let (sign, positive) = match known {
        Known::EnergyVolume { u, v } => (u, [v, v]),
        Known::TemperatureVolume { t, v } => (0.0, [t, v]),
        Known::PressureEnthalpy { p, h } => (h, [p, p]),
        Known::TemperaturePressure { t, p } => (0.0, [t, p]),
    };
    if sign.is_finite() && positive.iter().all(|x| x.is_finite() && *x > 0.0) {
        Ok(())
    } else {
        Err(Error::OutOfRange(format!(
            "{} does not exist",
            known.said()
        )))
    }
}

/// Phases as Newton's method takes them: root, share of the moles, mole fractions.
#[derive(Clone)]
struct Guess {
    t: f64,
    p: f64,
    phases: Vec<(Phase, f64, Vec<f64>)>,
}

fn start(e: &Equilibrium) -> Guess {
    Guess {
        t: e.t,
        p: e.p,
        phases: e
            .phases
            .iter()
            .map(|a| {
                let phase = match a.kind {
                    Kind::Vapor => Phase::Vapor,
                    Kind::Liquid | Kind::Solid => Phase::Liquid,
                };
                (phase, a.fraction, a.x.clone())
            })
            .collect(),
    }
}

/// The same with phases that are nearly alike made one: a rough answer can hold a phase twice, once from either side of
/// where it was looked for.
fn merged(mut guess: Guess) -> Guess {
    let mut phases: Vec<(Phase, f64, Vec<f64>)> = Vec::with_capacity(guess.phases.len());
    for (phase, share, x) in guess.phases {
        let alike = |a: &&mut (Phase, f64, Vec<f64>)| {
            a.0 == phase && a.2.iter().zip(&x).all(|(a, b)| (a - b).abs() < 0.03)
        };
        match phases.iter_mut().find(alike) {
            Some(a) => a.1 += share,
            None => phases.push((phase, share, x)),
        }
    }
    guess.phases = phases;
    guess
}

/// Newton's method from `guess`, dropping phases that run out and adding those that are missing until neither
/// happens. `None` when that leads nowhere.
fn settle(
    model: &dyn Model,
    known: Known,
    z: &[f64],
    mut guess: Guess,
) -> Result<Option<Equilibrium>> {
    for _ in 0..8 {
        if !SCRATCH.with_borrow_mut(|s| newton(model, known, z, &mut guess, s))? {
            return Ok(None);
        }
        let least = (0..guess.phases.len())
            .min_by(|a, b| guess.phases[*a].1.total_cmp(&guess.phases[*b].1))
            .expect("there is a phase");
        if guess.phases[least].1 <= 0.0 {
            guess.phases.remove(least);
            let left: f64 = guess.phases.iter().map(|a| a.1).sum();
            guess.phases.iter_mut().for_each(|a| a.1 /= left);
            continue;
        }
        let (_, hottest) = model.temperatures(guess.p);
        if guess.t > hottest {
            return Err(Error::OutOfRange(format!(
                "it gets hotter than the {hottest:.0} K the model goes up to"
            )));
        }
        let phases = guess.phases.clone();
        let found = flash::from_phases(model, guess.t, guess.p, z, phases)?;
        let Some((phase, x)) = flash::missing_phase(model, &found)? else {
            // A liquid that only grows with temperature can be made to fill any volume by heating it under a pressure
            // that makes the energy right: a solution, but not of a vessel that is drained.
            let by_volume = matches!(
                known,
                Known::EnergyVolume { .. } | Known::TemperatureVolume { .. }
            );
            return Ok(if by_volume && rigid(model, &found)? {
                None
            } else {
                Some(found)
            });
        };
        guess = start(&found);
        guess.phases.iter_mut().for_each(|a| a.1 *= 0.99);
        guess.phases.push((phase, 0.01, x));
    }
    Ok(None)
}

#[derive(Default)]
struct Scratch {
    props: Vec<Props>,
    shifted: Props,
    slopes: Vec<[f64; 4]>,
    matrix: Vec<f64>,
    step: Vec<f64>,
    x: Vec<f64>,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

/// Solve for everything at once with the phases of `guess`; a share may come out negative, which says that this phase
/// isn't there. `false` when it doesn't converge.
fn newton(
    model: &dyn Model,
    known: Known,
    z: &[f64],
    guess: &mut Guess,
    s: &mut Scratch,
) -> Result<bool> {
    let n = z.len();
    let live: Vec<usize> = (0..n).filter(|i| z[*i] > 0.0).collect();
    let m = live.len();
    // The largest phase comes last: the others are measured against it.
    guess.phases.sort_by(|a, b| a.1.total_cmp(&b.1));
    let f = guess.phases.len();
    let last = f - 1;
    let size = last * (m + 1) + 2;
    let (at_t, at_p) = (size - 2, size - 1);
    let ln_k_at = |k: usize, c: usize| k * (m + 1) + c;
    let beta_at = |k: usize| k * (m + 1) + m;
    s.props.resize_with(f.max(s.props.len()), Props::default);
    s.slopes.resize(f, [0.0; 4]);
    let mut ln_k = vec![0.0; last * m];
    let mut beta = vec![0.0; f];
    for k in 0..last {
        beta[k] = guess.phases[k].1;
        for (c, &i) in live.iter().enumerate() {
            let ratio = guess.phases[k].2[i].max(1e-300) / guess.phases[last].2[i].max(1e-300);
            ln_k[k * m + c] = ratio.ln();
        }
    }
    // The guess may hold a compound that isn't there any more.
    for (_, _, x) in &mut guess.phases {
        x.iter_mut()
            .zip(z)
            .filter(|(_, z)| **z == 0.0)
            .for_each(|(x, _)| *x = 0.0);
    }
    let (mut t, mut p) = (guess.t, guess.p);
    let mut q = vec![0.0; m];
    let mut partial_v = vec![0.0; m];
    let mut partial_h = vec![0.0; m];
    let mut ideal = vec![0.0; m];
    let mut previous = f64::INFINITY;
    for iteration in 0..40 {
        for (c, &i) in live.iter().enumerate() {
            q[c] = 1.0
                + (0..last)
                    .map(|k| beta[k] * ln_k[k * m + c].min(600.0).exp_m1())
                    .sum::<f64>();
            if q[c] <= 0.0 {
                return Ok(false);
            }
            for (k, phase) in guess.phases.iter_mut().enumerate() {
                let ratio = if k == last {
                    1.0
                } else {
                    ln_k[k * m + c].min(600.0).exp()
                };
                phase.2[i] = ratio * z[i] / q[c];
            }
            s.x.clear();
            s.x.resize(n, 0.0);
            s.x[i] = 1.0;
            ideal[c] = model.ideal_gas(t, p, &s.x)?.0;
        }
        beta[last] = 1.0 - beta[..last].iter().sum::<f64>();
        s.matrix.clear();
        s.matrix.resize(size * size, 0.0);
        s.step.clear();
        s.step.resize(size, 0.0);
        let (mut volume, mut enthalpy) = (0.0, 0.0);
        let (mut volume_t, mut volume_p, mut heat_t, mut heat_p) = (0.0, 0.0, 0.0, 0.0);
        // The rows of volume and enthalpy by the composition unknowns, kept in the last two rows for now.
        for k in 0..f {
            let (phase, _, x) = &guess.phases[k];
            let total: f64 = x.iter().sum();
            s.x.clear();
            s.x.extend(x.iter().map(|x| x / total));
            let want = if f > 1 { Want::Hessian } else { Want::Slopes };
            if model
                .props(t, p, &s.x, *phase, want, &mut s.props[k])
                .is_err()
            {
                return Ok(false);
            }
            let props = &s.props[k];
            let v = props.volume;
            let h = model.heat(t, p, &s.x, props)?.0;
            let amount = beta[k] * total;
            volume += amount * v;
            enthalpy += amount * h;
            // How volume and enthalpy move with ln T and ln p, by differences; from close by they are still good.
            if previous >= 1e-2 {
                let mut slopes = [0.0; 4];
                for (j, (by_t, by_p)) in [(1e-5, 0.0), (0.0, 1e-4)].into_iter().enumerate() {
                    let (t, p) = (t * (1.0 + by_t), p * (1.0 + by_p));
                    let moved = &mut s.shifted;
                    if model
                        .props(t, p, &s.x, *phase, Want::Slopes, moved)
                        .is_err()
                    {
                        return Ok(false);
                    }
                    slopes[j] = (moved.volume - v) / (by_t + by_p);
                    slopes[2 + j] = (model.heat(t, p, &s.x, moved)?.0 - h) / (by_t + by_p);
                }
                s.slopes[k] = slopes;
            }
            let [v_t, v_p, h_t, h_p] = s.slopes[k].map(|x| amount * x);
            volume_t += v_t;
            volume_p += v_p;
            heat_t += h_t;
            heat_p += h_p;
            if f == 1 {
                continue;
            }
            let props = &s.props[k];
            // A volume translation is not in the fugacities: spread it evenly.
            let mean: f64 = live
                .iter()
                .map(|&i| s.x[i] * R * t * (props.dp[i] + 1.0 / p))
                .sum();
            for (c, &i) in live.iter().enumerate() {
                partial_v[c] = R * t * (props.dp[i] + 1.0 / p) + v - mean;
                partial_h[c] = ideal[c] - R * t * t * props.dt[i];
            }
            let sign = if k == last { -1.0 } else { 1.0 };
            for l in 0..last {
                // By the share of l, every compound moves; by its ln K only that compound does.
                for (c, &i) in live.iter().enumerate() {
                    let ratio = ln_k[l * m + c].min(600.0).exp();
                    let own = if k == l { 1.0 } else { 0.0 };
                    let by_k = x[i] * (own - beta[l] * ratio / q[c]);
                    let by_beta = -x[i] * (ratio - 1.0) / q[c];
                    let d_share = own - if k == last { 1.0 } else { 0.0 };
                    for (by, column) in [(by_k, ln_k_at(l, c)), (by_beta, beta_at(l))] {
                        let rows = if k == last { 0..last } else { k..k + 1 };
                        for r in rows {
                            for (d, &j) in live.iter().enumerate() {
                                s.matrix[ln_k_at(r, d) * size + column] +=
                                    sign * props.dn[j * n + i] * by / total;
                            }
                            s.matrix[beta_at(r) * size + column] += sign * by;
                        }
                        s.matrix[at_t * size + column] += beta[k] * by * partial_v[c];
                        s.matrix[at_p * size + column] += beta[k] * by * partial_h[c];
                    }
                    s.matrix[at_t * size + beta_at(l)] += d_share * x[i] * partial_v[c];
                    s.matrix[at_p * size + beta_at(l)] += d_share * x[i] * partial_h[c];
                }
            }
            let rows = if k == last { 0..last } else { k..k + 1 };
            for r in rows {
                for (d, &j) in live.iter().enumerate() {
                    let row = ln_k_at(r, d);
                    s.matrix[row * size + at_t] += sign * props.dt[j] * t;
                    s.matrix[row * size + at_p] += sign * props.dp[j] * p;
                    s.step[row] -= sign * props.ln_phi[j];
                }
                s.step[beta_at(r)] -= sign * total;
            }
        }
        for k in 0..last {
            for c in 0..m {
                let row = ln_k_at(k, c);
                s.matrix[row * size + row] += 1.0;
                s.step[row] -= ln_k[k * m + c];
            }
        }
        // The two rows of what is known.
        let rt = R * t;
        let (volume_row, heat_row) = s.matrix[at_t * size..].split_at_mut(size);
        volume_row[at_t] = volume_t;
        volume_row[at_p] = volume_p;
        heat_row[at_t] = heat_t;
        heat_row[at_p] = heat_p;
        let only = |row: &mut [f64], at: usize| {
            row.fill(0.0);
            row[at] = 1.0;
        };
        let (first, second) = match known {
            Known::EnergyVolume { u, v } => {
                for (h, dv) in heat_row.iter_mut().zip(&*volume_row) {
                    *h = (*h - p * dv) / rt;
                }
                heat_row[at_p] -= p * volume / rt;
                volume_row.iter_mut().for_each(|x| *x /= v);
                (1.0 - volume / v, (u - (enthalpy - p * volume)) / rt)
            }
            Known::TemperatureVolume { t: want, v } => {
                volume_row.iter_mut().for_each(|x| *x /= v);
                only(heat_row, at_t);
                (1.0 - volume / v, (want / t).ln())
            }
            Known::PressureEnthalpy { p: want, h } => {
                heat_row.iter_mut().for_each(|x| *x /= rt);
                only(volume_row, at_p);
                ((want / p).ln(), (h - enthalpy) / rt)
            }
            Known::TemperaturePressure { t: a, p: b } => {
                only(volume_row, at_p);
                only(heat_row, at_t);
                ((b / p).ln(), (a / t).ln())
            }
        };
        s.step[at_t] = first;
        s.step[at_p] = second;
        let residual = s.step.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        if !residual.is_finite() || !numeric::solve(&mut s.matrix, &mut s.step) {
            return Ok(false);
        }
        // Not further at once than the slopes can be trusted.
        let mut length = 1.0f64;
        for (j, step) in s.step.iter().enumerate() {
            let most = if j == at_t {
                0.15
            } else if j == at_p {
                1.0
            } else if j % (m + 1) == m {
                0.4
            } else {
                1.5
            };
            length = length.min(most / step.abs());
        }
        for (k, share) in beta[..last].iter_mut().enumerate() {
            *share += length * s.step[beta_at(k)];
            for c in 0..m {
                ln_k[k * m + c] += length * s.step[ln_k_at(k, c)];
            }
        }
        t *= (length * s.step[at_t]).exp();
        p *= (length * s.step[at_p]).exp();
        let moved = s.step.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        // Rounding leaves the volume of a liquid, and with it the pressure, a little unsure: stop when the steps do.
        if moved < 1e-11 || (iteration > 2 && moved < 1e-7 && moved > 0.5 * previous) {
            beta[last] = 1.0 - beta[..last].iter().sum::<f64>();
            for (phase, share) in guess.phases.iter_mut().zip(&beta) {
                let total: f64 = phase.2.iter().sum();
                phase.2.iter_mut().for_each(|x| *x /= total);
                phase.1 = *share;
            }
            (guess.t, guess.p) = (t, p);
            return Ok(true);
        }
        previous = moved;
    }
    Ok(false)
}

/// A rough answer from nowhere, to within about `width` of the temperature.
fn search(model: &dyn Model, known: Known, z: &[f64], width: f64) -> Result<Equilibrium> {
    let (u, v) = match known {
        Known::TemperaturePressure { t, p } => return flash::tp(model, t, p, z),
        Known::PressureEnthalpy { p, h } => return flash::ph(model, p, h, z),
        Known::TemperatureVolume { t, v } => return at_volume(model, t, v, z, None, width),
        Known::EnergyVolume { u, v } => (u, v),
    };
    let compounds = model.compounds();
    let mut t = 0.75 * compounds.iter().zip(z).map(|(c, z)| c.tc * z).sum::<f64>();
    let (mut low, mut high): (Option<Equilibrium>, Option<Equilibrium>) = (None, None);
    let mut factor = 1.2f64;
    let mut last = f64::INFINITY;
    // The nearest temperatures at which the model has no such mixture: a liquid that only fits when colder, say.
    let (mut cold, mut hot) = (0.0f64, f64::INFINITY);
    let mut why = None;
    for step in 0..200 {
        let near = low.as_ref().or(high.as_ref()).map(|e| e.p);
        let e = match at_volume(model, t, v, z, near, width) {
            Ok(e) => e,
            Err(e) => {
                let known = match (&low, &high) {
                    (None, Some(b)) => {
                        cold = t;
                        Some(b.t)
                    }
                    (Some(a), _) => {
                        hot = t;
                        Some(a.t)
                    }
                    (None, None) => {
                        hot = t;
                        None
                    }
                };
                why = Some(e);
                match known {
                    Some(known) if (known / t - 1.0).abs() < 1e-9 => break,
                    Some(known) => t = 0.5 * (t + known),
                    None => t /= factor,
                }
                if t < 1.0 {
                    break;
                }
                continue;
            }
        };
        let miss = energy(&e) - u;
        if miss.abs() < width * R * t {
            return Ok(e);
        }
        if miss < 0.0 {
            low = Some(e);
        } else {
            high = Some(e);
        }
        match (&low, &high) {
            (Some(a), Some(b)) => {
                let gap = b.t - a.t;
                if gap < 1e-3 * width * b.t {
                    return Ok(if step % 2 == 0 { a.clone() } else { b.clone() });
                }
                let (fa, fb) = (energy(a) - u, energy(b) - u);
                let straight = (-fa / (fb - fa)).clamp(0.02, 0.98);
                t = a.t + gap * if gap > 0.5 * last { 0.5 } else { straight };
                last = gap;
            }
            _ => {
                let next = t * if miss < 0.0 { factor } else { 1.0 / factor };
                // Not to where it was seen to fail, but halfway.
                t = if next >= hot {
                    0.5 * (t + hot)
                } else if next <= cold {
                    0.5 * (t + cold)
                } else {
                    next
                };
                factor = (factor * 1.1).min(1.5);
                if !(1.0..2e4).contains(&t) {
                    break;
                }
            }
        }
    }
    if let Some(why) = why {
        return Err(why);
    }
    Err(Error::OutOfRange(format!(
        "no temperature gives an internal energy of {u:.6e} J/mol in {v:.6e} m3/mol"
    )))
}

/// The mixture at `t` that takes up `v`, by its pressure.
fn at_volume(
    model: &dyn Model,
    t: f64,
    v: f64,
    z: &[f64],
    near: Option<f64>,
    width: f64,
) -> Result<Equilibrium> {
    let mut ln_p = near.unwrap_or((R * t / v).min(1e6)).ln();
    let (mut roomy, mut tight): (Option<Equilibrium>, Option<Equilibrium>) = (None, None);
    let mut stride = 0.7;
    let mut last = f64::INFINITY;
    for _ in 0..200 {
        // Right where a third phase appears a split can fail to converge; a little to the side it does.
        let aside = if last.is_finite() { 0.01 * last } else { 0.03 };
        let e = flash::tp(model, t, ln_p.exp(), z)
            .or_else(|_| flash::tp(model, t, (ln_p + aside).exp(), z))
            .or_else(|_| flash::tp(model, t, (ln_p - aside).exp(), z));
        let e = match (e, &roomy, &tight) {
            (Ok(e), ..) => e,
            // Closed in on such a place: some of both sides is close enough to go on from.
            (Err(_), Some(a), Some(b)) if last < 0.1 => {
                return Ok(flash::mixed(b.clone(), a.clone(), Equilibrium::v, v));
            }
            // A stride past the pressures the model goes up to: a shorter one.
            (Err(_), Some(a), None) if ln_p - a.p.ln() > 1e-6 => {
                stride = 0.4 * (ln_p - a.p.ln());
                ln_p = a.p.ln() + stride;
                continue;
            }
            (Err(e), ..) => return Err(e),
        };
        let miss = (e.v() / v).ln();
        if miss.abs() < 0.01 * width {
            return Ok(e);
        }
        if miss > 0.0 {
            roomy = Some(e);
        } else {
            tight = Some(e);
        }
        if let (Some(a), Some(b)) = (&roomy, &tight) {
            let gap = (b.p / a.p).ln();
            if gap < 1e-9 {
                // It boils at one pressure: some of both sides.
                return Ok(flash::mixed(b.clone(), a.clone(), Equilibrium::v, v));
            }
            let (fa, fb) = ((a.v() / v).ln(), (b.v() / v).ln());
            let straight = (fa / (fa - fb)).clamp(0.02, 0.98);
            ln_p = a.p.ln() + gap * if gap > 0.5 * last { 0.5 } else { straight };
            last = gap;
        } else {
            ln_p += if miss > 0.0 { stride } else { -stride };
            stride *= 1.3;
            if ln_p > 25.0 {
                return Err(Error::OutOfRange(format!(
                    "at {t:.2} K the mixture doesn't fit into {v:.4e} m3/mol: too much liquid for the volume"
                )));
            }
            if ln_p < -300.0 {
                break;
            }
        }
    }
    Err(Error::no_convergence(
        format!("the pressure at {t:.2} K and {v:.4e} m3/mol"),
        f64::NAN,
    ))
}
