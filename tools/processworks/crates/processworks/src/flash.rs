//! Phase equilibrium: which phases a mixture forms, how much of each and what they are made of.
//!
//! Every calculation starts from the question whether one phase is stable (the tangent plane test), so it finds
//! a second or a third phase without being told to look for one, liquid or vapour. Splits converge by successive
//! substitution until it slows down, then by Newton's method on the Gibbs energy.

mod heat;

use crate::models::{Phase, Want};
use crate::numeric::{self, root};
use crate::{Compound, Error, Model, Props, Result};
pub use heat::{ph, ph_near, ps};

/// What a phase is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Vapor,
    Liquid,
    /// Only from [`crate::solids`]: the flashes here don't look for solids.
    Solid,
}

/// One phase of an equilibrium.
#[derive(Debug, Clone, PartialEq)]
pub struct PhaseAt {
    pub kind: Kind,
    /// Its share of the moles, 0 to 1.
    pub fraction: f64,
    /// Mole fractions.
    pub x: Vec<f64>,
    /// `ln φᵢ`
    pub ln_phi: Vec<f64>,
    /// J/mol and J/(mol K).
    pub h: f64,
    pub s: f64,
    /// m³/mol
    pub v: f64,
}

/// A mixture at equilibrium: the vapour first, if there is one, then the liquids, lightest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Equilibrium {
    /// K and Pa.
    pub t: f64,
    pub p: f64,
    /// The whole mixture's mole fractions.
    pub z: Vec<f64>,
    pub phases: Vec<PhaseAt>,
}

impl Equilibrium {
    pub fn vapor(&self) -> Option<&PhaseAt> {
        self.phases.iter().find(|p| p.kind == Kind::Vapor)
    }

    pub fn liquids(&self) -> impl Iterator<Item = &PhaseAt> {
        self.phases.iter().filter(|p| p.kind == Kind::Liquid)
    }

    /// Crystals: [`crate::solids`] puts them after the liquids.
    pub fn solids(&self) -> impl Iterator<Item = &PhaseAt> {
        self.phases.iter().filter(|p| p.kind == Kind::Solid)
    }

    /// The share of the moles that is vapour.
    pub fn vapor_fraction(&self) -> f64 {
        self.vapor().map_or(0.0, |v| v.fraction)
    }

    fn sum(&self, f: impl Fn(&PhaseAt) -> f64) -> f64 {
        self.phases.iter().map(|p| p.fraction * f(p)).sum()
    }

    /// Enthalpy (J/mol), entropy (J/(mol K)) and volume (m³/mol) of the whole mixture.
    pub fn h(&self) -> f64 {
        self.sum(|p| p.h)
    }
    pub fn s(&self) -> f64 {
        self.sum(|p| p.s)
    }
    pub fn v(&self) -> f64 {
        self.sum(|p| p.v)
    }
}

/// A phase while it is being worked out.
#[derive(Debug, Clone)]
struct Trial {
    phase: Phase,
    beta: f64,
    x: Vec<f64>,
    props: Props,
}

/// Compositions this close are the same phase.
const SAME: f64 = 1e-5;

/// Equilibrium at `t` (K) and `p` (Pa) of a mixture of mole fractions `z`.
pub fn tp(model: &dyn Model, t: f64, p: f64, z: &[f64]) -> Result<Equilibrium> {
    let z = normalize(model, z)?;
    check_state(t, p)?;
    let phases = split(model, t, p, &z)?;
    finish(model, t, p, z, phases)
}

/// The equilibrium whose phases are already known: each one's root, its share of the moles and its mole fractions.
pub(crate) fn from_phases(
    model: &dyn Model,
    t: f64,
    p: f64,
    z: &[f64],
    phases: Vec<(Phase, f64, Vec<f64>)>,
) -> Result<Equilibrium> {
    let trials = phases
        .into_iter()
        .map(|(phase, beta, x)| Trial {
            phase,
            beta,
            x,
            props: Props::default(),
        })
        .collect();
    finish(model, t, p, z.to_vec(), trials)
}

/// A phase that would form beside those of `e`, or `None` when `e` is stable.
pub(crate) fn missing_phase(
    model: &dyn Model,
    e: &Equilibrium,
) -> Result<Option<(Phase, Vec<f64>)>> {
    let trials: Vec<Trial> = e
        .phases
        .iter()
        .map(|a| Trial {
            phase: match a.kind {
                Kind::Vapor => Phase::Vapor,
                Kind::Liquid | Kind::Solid => Phase::Liquid,
            },
            beta: a.fraction,
            x: a.x.clone(),
            props: Props {
                ln_phi: a.ln_phi.clone(),
                volume: a.v,
                ..Props::default()
            },
        })
        .collect();
    let from = trials.last().expect("an equilibrium has a phase");
    let known = if trials.len() == 1 { &[][..] } else { &trials };
    if trials.len() > 1 && (e.z.len() == 1 || !model.splits_liquids()) {
        return Ok(None);
    }
    Ok(unstable(model, e.t, e.p, from, known, &e.z)?.map(|(_, new)| (new.phase, new.x)))
}

pub(crate) fn check_state(t: f64, p: f64) -> Result<()> {
    if !(t.is_finite() && t > 0.0) {
        return Err(Error::OutOfRange(format!("a temperature of {t} K")));
    }
    if !(p.is_finite() && p > 0.0) {
        return Err(Error::OutOfRange(format!("a pressure of {p} Pa")));
    }
    Ok(())
}

pub(crate) fn normalize(model: &dyn Model, z: &[f64]) -> Result<Vec<f64>> {
    let n = model.compounds().len();
    let sum: f64 = z.iter().sum();
    if z.len() != n {
        return Err(Error::input(format!(
            "{} mole fractions for {n} compounds",
            z.len()
        )));
    }
    if !(sum.is_finite() && sum > 0.0 && z.iter().all(|z| *z >= 0.0)) {
        return Err(Error::input(
            "mole fractions must be zero or more, and not all zero",
        ));
    }
    Ok(z.iter().map(|z| z / sum).collect())
}

fn finish(
    model: &dyn Model,
    t: f64,
    p: f64,
    z: Vec<f64>,
    trials: Vec<Trial>,
) -> Result<Equilibrium> {
    let mut phases = Vec::with_capacity(trials.len());
    for mut trial in trials {
        model.props(t, p, &trial.x, trial.phase, Want::Slopes, &mut trial.props)?;
        let (h, s) = model.heat(t, p, &trial.x, &trial.props)?;
        if !(h.is_finite() && s.is_finite() && trial.props.volume.is_finite()) {
            return Err(Error::OutOfRange(format!(
                "{} breaks down at {t:.2} K and {p:.4e} Pa",
                model.name()
            )));
        }
        phases.push(PhaseAt {
            kind: match trial.props.root.unwrap_or(trial.phase) {
                Phase::Vapor => Kind::Vapor,
                Phase::Liquid => Kind::Liquid,
            },
            fraction: trial.beta,
            v: trial.props.volume,
            ln_phi: trial.props.ln_phi,
            x: trial.x,
            h,
            s,
        });
    }
    let density = |c: &PhaseAt| crate::models::molar_mass(model.compounds(), &c.x) / c.v;
    phases.sort_by(|a, b| density(a).total_cmp(&density(b)));
    // Two dense phases can both look like a gas to the volume rule: only the lightest is the vapour.
    let mut seen = false;
    for phase in &mut phases {
        if phase.kind == Kind::Vapor && std::mem::replace(&mut seen, true) {
            phase.kind = Kind::Liquid;
        }
    }
    phases.sort_by_key(|p| p.kind == Kind::Liquid);
    Ok(Equilibrium { t, p, z, phases })
}

/// `Σ xᵢ (ln xᵢ + ln φᵢ)`: the Gibbs energy of a phase, reduced and up to a constant of the mixture.
fn gibbs(x: &[f64], ln_phi: &[f64]) -> f64 {
    x.iter()
        .zip(ln_phi)
        .filter(|(x, _)| **x > 0.0)
        .map(|(x, f)| x * (x.ln() + f))
        .sum()
}

/// `ln(xᵢ φᵢ)` of the fluid `z` at equilibrium, the same in all its phases (minus infinity for what isn't in it). Unlike
/// [`tp`] it asks nothing of enthalpies, nor whether the model can vouch for the phases.
pub(crate) fn ln_fugacities(model: &dyn Model, t: f64, p: f64, z: &[f64]) -> Result<Vec<f64>> {
    let z = normalize(model, z)?;
    check_state(t, p)?;
    let phases = split(model, t, p, &z)?;
    let one = liquid_of(&phases);
    let ln_f = |(x, ln_phi): (&f64, &f64)| {
        if *x > 0.0 {
            x.ln() + ln_phi
        } else {
            f64::NEG_INFINITY
        }
    };
    Ok(one.x.iter().zip(&one.props.ln_phi).map(ln_f).collect())
}

/// The better of the two roots at composition `x`.
fn best_root(model: &dyn Model, t: f64, p: f64, x: &[f64]) -> Result<Trial> {
    let trial = |phase| -> Result<Trial> {
        let mut props = Props::default();
        model.props(t, p, x, phase, Want::Fugacity, &mut props)?;
        Ok(Trial {
            // With one root, go by what it is: the other name would jump to another root as the composition moves.
            phase: props.root.unwrap_or(phase),
            beta: 1.0,
            x: x.to_vec(),
            props,
        })
    };
    match (trial(Phase::Vapor), trial(Phase::Liquid)) {
        (Ok(v), Ok(l)) => Ok(if gibbs(x, &v.props.ln_phi) < gibbs(x, &l.props.ln_phi) {
            v
        } else {
            l
        }),
        (Ok(one), Err(_)) | (Err(_), Ok(one)) => Ok(one),
        (Err(e), Err(_)) => Err(e),
    }
}

/// The split of a solvent and a salt, which has all of the liquid's salt and none of it in the vapour: the liquid is as
/// strong as lowers the solvent's fugacity to its vapour's.
fn split_brine(model: &dyn Model, t: f64, p: f64, z: &[f64], salt: usize) -> Result<Vec<Trial>> {
    let trial = |phase, beta, salty: f64| -> Result<Trial> {
        let mut x = vec![1.0 - salty; 2];
        x[salt] = salty;
        let mut props = Props::default();
        model.props(t, p, &x, phase, Want::Fugacity, &mut props)?;
        Ok(Trial {
            phase,
            beta,
            x,
            props,
        })
    };
    let solvent = 1 - salt;
    let vapor = trial(Phase::Vapor, 1.0, 0.0)?;
    // By the logarithm of the mole fraction of the solvent, which has no end.
    let over = |ln_x: f64| -> Result<f64> {
        let liquid = trial(Phase::Liquid, 1.0, -ln_x.exp_m1())?;
        Ok(ln_x + liquid.props.ln_phi[solvent] - vapor.props.ln_phi[solvent])
    };
    let all = z[solvent].ln();
    if over(all)? <= 0.0 {
        return Ok(vec![trial(Phase::Liquid, 1.0, z[salt])?]);
    }
    let mut low = all - 0.1;
    while over(low)? > 0.0 {
        low = 2.0 * low - all;
        if low < -40.0 {
            return Err(Error::OutOfRange(format!(
                "at {t:.2} K and {p:.4e} Pa the salt would be left dry"
            )));
        }
    }
    let ln_x = root("the strength of the brine", low, all, 1e-15, over)?;
    let strength = -ln_x.exp_m1();
    let share = z[salt] / strength;
    Ok(vec![
        trial(Phase::Vapor, 1.0 - share, 0.0)?,
        trial(Phase::Liquid, share, strength)?,
    ])
}

fn split(model: &dyn Model, t: f64, p: f64, z: &[f64]) -> Result<Vec<Trial>> {
    if let Some(salt) = model.salt().filter(|i| z[*i] > 0.0) {
        if z[salt] == 1.0 {
            // The vapour's equation would take it for a gas.
            return Err(Error::OutOfRange(format!(
                "at {t:.2} K there is only salt and no water: that is neither a liquid nor a vapour"
            )));
        }
        return split_brine(model, t, p, z, salt);
    }
    let one = best_root(model, t, p, z)?;
    if z.iter().filter(|z| **z > 0.0).count() == 1 {
        return Ok(vec![one]);
    }
    let Some((distance, new)) = unstable(model, t, p, &one, &[], z)? else {
        return Ok(vec![one]);
    };
    let pair = |new: Trial| -> Result<Option<Vec<Trial>>> {
        match two_phases(model, t, p, z, &one, new.clone())? {
            Some(found) => Ok(Some(found)),
            // Substitution may step over the answer. A little of the new phase lowers the Gibbs energy: go down from
            // there.
            None => grown(model, t, p, z, std::slice::from_ref(&one), new),
        }
    };
    let mut most = most_of(&new, z);
    let mut found = pair(new)?;
    if found.is_none() {
        // The search stops at the first phase that would form. That may be a vapour that leads nowhere where the answer
        // is a second liquid, so take the one that lowers the energy most.
        if let Some((_, new)) = unstable(model, t, p, &one, std::slice::from_ref(&one), z)? {
            most = most_of(&new, z);
            found = pair(new)?;
        }
    }
    let Some(mut phases) = found else {
        // Right at a phase boundary, or with only a trace of what it is made of, there is nothing to speak of of the
        // second phase; elsewhere it is an answer that was missed.
        if distance > -1e-6 || most < 10.0 * GONE {
            return Ok(vec![one]);
        }
        return Err(Error::no_convergence(
            format!("the phase split at {t:.2} K and {p:.4e} Pa"),
            distance,
        ));
    };
    if !model.splits_liquids() {
        return Ok(phases);
    }
    // At equilibrium every phase touches the same tangent plane, so testing one tests them all. What comes of a phase
    // that wants in may be fewer phases again, but others, so ask until nothing does. The Gibbs energy falls each time.
    for _ in 0..2 * z.len() {
        let Some((distance, new)) = unstable(model, t, p, liquid_of(&phases), &phases, z)? else {
            return Ok(phases);
        };
        let most = most_of(&new, z);
        let before = energy(&phases);
        // With hardly any of a new phase the energy is the same to every digit, but the phase is there.
        let lower = |found: &Vec<Trial>| {
            let margin = if found.len() > phases.len() {
                1e-13
            } else {
                -1e-13
            };
            energy(found) < before + margin
        };
        let mut more = phases.clone();
        more.push(new.clone());
        let next = match many_phases(model, t, p, z, more) {
            Ok(found) if lower(&found) => found,
            tried => match grown(model, t, p, z, &phases, new)?.filter(lower) {
                Some(found) => found,
                // Too close to call: with or without it the energy is the same to every digit.
                None if distance > -1e-6 || most < 10.0 * GONE => return Ok(phases),
                None => {
                    tried?;
                    break;
                }
            },
        };
        phases = next;
    }
    Err(Error::no_convergence(
        format!("which phases there are at {t:.2} K and {p:.4e} Pa"),
        f64::NAN,
    ))
}

/// The Gibbs energy of the whole, reduced as in [`gibbs`].
fn energy(phases: &[Trial]) -> f64 {
    phases
        .iter()
        .map(|p| p.beta * gibbs(&p.x, &p.props.ln_phi))
        .sum()
}

/// The largest share of the moles `z` that a phase like `new` could have.
fn most_of(new: &Trial, z: &[f64]) -> f64 {
    (0..z.len())
        .filter(|i| new.x[*i] > 0.0)
        .fold(1.0f64, |m, i| m.min(z[i] / new.x[i]))
}

/// The split that Newton's method finds from `phases` with a tenth of what they could give of `new`.
fn grown(
    model: &dyn Model,
    t: f64,
    p: f64,
    z: &[f64],
    phases: &[Trial],
    mut new: Trial,
) -> Result<Option<Vec<Trial>>> {
    new.beta = 0.1 * most_of(&new, z);
    // Every phase gives the same share of what it has of a compound.
    let mut all = phases.to_vec();
    for phase in &mut all {
        let mut sum = 0.0;
        for ((x, z), new_x) in phase.x.iter_mut().zip(z).zip(&new.x) {
            if *z > 0.0 {
                *x *= 1.0 - new.beta * new_x / z;
            }
            sum += *x;
        }
        phase.x.iter_mut().for_each(|x| *x /= sum);
        phase.beta *= sum;
    }
    all.push(new);
    Ok(newton_many(model, t, p, z, &all)?.filter(|found| !fewer(found)))
}

/// One of the liquids, or the first phase if there is none.
fn liquid_of(phases: &[Trial]) -> &Trial {
    phases
        .iter()
        .find(|p| p.phase == Phase::Liquid)
        .unwrap_or(&phases[0])
}

/// The tangent plane test: a phase that would lower the Gibbs energy if some of `from` turned into it, and by how much per
/// mole at first, or `None` if `from` is stable. Phases already in `known` don't count.
fn unstable(
    model: &dyn Model,
    t: f64,
    p: f64,
    from: &Trial,
    known: &[Trial],
    z: &[f64],
) -> Result<Option<(f64, Trial)>> {
    let n = z.len();
    let d: Vec<f64> = (0..n)
        .map(|i| {
            if z[i] > 0.0 {
                from.x[i].max(1e-300).ln() + from.props.ln_phi[i]
            } else {
                f64::NEG_INFINITY
            }
        })
        .collect();
    let mut starts: Vec<(Phase, Vec<f64>)> = Vec::with_capacity(n + 2);
    if known.is_empty() {
        let ln_k: Vec<f64> = model
            .compounds()
            .iter()
            .map(|c| c.wilson_ln_k(t, p))
            .collect();
        let shifted = |sign: f64| {
            (0..n)
                .map(|i| z[i].max(1e-300).ln() + sign * ln_k[i])
                .collect()
        };
        starts.push((Phase::Vapor, shifted(1.0)));
        starts.push((Phase::Liquid, shifted(-1.0)));
    } else {
        // What a vapour over this liquid would be made of if it were an ideal gas. Also where one of the phases passes
        // for a vapour already: a light liquid may.
        starts.push((Phase::Vapor, d.clone()));
    }
    if model.splits_liquids() {
        // Each compound nearly pure: where a second liquid hides.
        for i in (0..n).filter(|i| z[*i] > 0.0) {
            let start = (0..n)
                .map(|j| {
                    if i == j {
                        0.0
                    } else {
                        (0.02 * z[j]).max(1e-300).ln()
                    }
                })
                .collect();
            starts.push((Phase::Liquid, start));
        }
        // And all alike: a liquid of halves between two that are nearly pure.
        starts.push((Phase::Liquid, vec![0.0; n]));
    }
    let mut best: Option<(f64, Trial)> = None;
    for (phase, start) in starts {
        let Some((tpd, trial)) = tangent(model, t, p, &d, phase, start, z)? else {
            continue;
        };
        let distinct = known.iter().chain([from]).all(|k| !same_phase(k, &trial));
        if tpd < -1e-9 && distinct && best.as_ref().is_none_or(|(b, _)| tpd < *b) {
            let certain = known.is_empty() && tpd < -1e-3;
            best = Some((tpd, trial));
            if certain {
                break;
            }
        }
    }
    Ok(best)
}

fn same_phase(a: &Trial, b: &Trial) -> bool {
    a.x.iter().zip(&b.x).all(|(a, b)| (a - b).abs() < SAME)
        && (a.props.volume / b.props.volume).ln().abs() < 1e-3
}

/// Go down to the stationary point of the tangent plane distance from the composition `exp(ln_w)`. Gives the distance
/// and the trial phase there; `None` when it runs back to where it came from or nowhere.
fn tangent(
    model: &dyn Model,
    t: f64,
    p: f64,
    d: &[f64],
    phase: Phase,
    mut ln_w: Vec<f64>,
    z: &[f64],
) -> Result<Option<(f64, Trial)>> {
    let n = z.len();
    let mut trial = Trial {
        phase,
        beta: 0.0,
        x: vec![0.0; n],
        props: Props::default(),
    };
    let mut before: Vec<f64> = Vec::new();
    for iteration in 0..200 {
        let top = (0..n)
            .filter(|i| z[*i] > 0.0)
            .fold(f64::NEG_INFINITY, |m, i| m.max(ln_w[i]));
        let mut sum = 0.0;
        for i in 0..n {
            trial.x[i] = if z[i] > 0.0 {
                (ln_w[i] - top).exp()
            } else {
                0.0
            };
            sum += trial.x[i];
        }
        trial.x.iter_mut().for_each(|x| *x /= sum);
        if model
            .props(t, p, &trial.x, phase, Want::Fugacity, &mut trial.props)
            .is_err()
        {
            return Ok(None);
        }
        let mut change = 0.0f64;
        let step: Vec<f64> = (0..n)
            .map(|i| {
                if z[i] > 0.0 {
                    let step = d[i] - trial.props.ln_phi[i] - ln_w[i];
                    // Traces don't hold up the rest.
                    if trial.x[i] > 1e-12 {
                        change = change.max(step.abs());
                    }
                    step
                } else {
                    0.0
                }
            })
            .collect();
        // Compounds that attract each other (ammonia and water) can make whole steps circle for ever; half ones settle.
        let circling = iteration >= 60;
        let share = if circling { 0.5 } else { 1.0 };
        ln_w.iter_mut()
            .zip(&step)
            .for_each(|(w, s)| *w += share * s);
        if change < 1e-9 {
            break;
        }
        // Every few steps, jump ahead along the slowest direction (dominant eigenvalue).
        if iteration % 5 == 4 && !circling {
            accelerate(&mut ln_w, &step, &before);
        }
        before = step;
    }
    // From the composition itself, not as −ln ΣW, which holds at a stationary point only: where substitution circles
    // instead of settling, that sees phases that are not there.
    let distance: f64 = (0..n)
        .filter(|i| trial.x[*i] > 0.0)
        .map(|i| trial.x[i] * (trial.x[i].ln() + trial.props.ln_phi[i] - d[i]))
        .sum();
    trial.phase = trial.props.root.unwrap_or(phase);
    Ok(distance.is_finite().then_some((distance, trial)))
}

/// Add the rest of the geometric series that successive steps `before` and `step` belong to. Where they swing back and
/// forth instead (very unlike compounds), that is the middle they swing about.
fn accelerate(at: &mut [f64], step: &[f64], before: &[f64]) {
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let l = dot(step, before) / dot(before, before);
    if l.is_finite() && l < 0.98 {
        at.iter_mut()
            .zip(step)
            .for_each(|(a, s)| *a += s * l / (1.0 - l));
    }
}

/// The vapour fraction at which phases with these `ln K` balance (Rachford and Rice). Less than 0 or more than 1 when
/// only one phase would be left; `None` when the `K`s are all on one side of 1.
fn rachford_rice(z: &[f64], ln_k: &[f64]) -> Option<f64> {
    let (mut most, mut least) = (0.0f64, 0.0f64);
    let mut terms: Vec<(f64, f64)> = Vec::with_capacity(z.len());
    for (&z, &ln_k) in z.iter().zip(ln_k) {
        if z > 0.0 {
            let c = ln_k.clamp(-600.0, 600.0).exp_m1();
            most = most.max(c);
            least = least.min(c);
            terms.push((z, c));
        }
    }
    if most <= 0.0 || least >= 0.0 {
        return None;
    }
    let (mut lo, mut hi) = (-1.0 / most, -1.0 / least);
    let mut beta = 0.5f64.clamp(lo + 1e-9 * (hi - lo), hi - 1e-9 * (hi - lo));
    for _ in 0..100 {
        let (mut f, mut df) = (0.0, 0.0);
        for &(z, c) in &terms {
            let q = c / (1.0 + beta * c);
            f += z * q;
            df -= z * q * q;
        }
        if f > 0.0 {
            lo = beta;
        } else {
            hi = beta;
        }
        let mut next = beta - f / df;
        if !(next > lo && next < hi) {
            next = 0.5 * (lo + hi);
        }
        if (next - beta).abs() <= 1e-15 * beta.abs().max(1e-3) {
            return Some(next);
        }
        beta = next;
    }
    Some(beta)
}

/// Split `z` between the phases `one` and `new`; `None` when nothing of one of them is left.
fn two_phases(
    model: &dyn Model,
    t: f64,
    p: f64,
    z: &[f64],
    one: &Trial,
    new: Trial,
) -> Result<Option<Vec<Trial>>> {
    let n = z.len();
    // `a` is the lighter phase of the pair, `b` the denser.
    let (mut a, mut b) = if one.props.volume > new.props.volume {
        (one.clone(), new)
    } else {
        (new, one.clone())
    };
    let ratio = |a: &Trial, b: &Trial, ln_k: &mut Vec<f64>| {
        ln_k.clear();
        ln_k.extend((0..n).map(|i| b.props.ln_phi[i] - a.props.ln_phi[i]));
    };
    let mut ln_k = Vec::new();
    // The trial's own composition says more than its fugacities do.
    ln_k.extend((0..n).map(|i| {
        if z[i] > 0.0 {
            (a.x[i].max(1e-300) / b.x[i].max(1e-300)).ln()
        } else {
            0.0
        }
    }));
    let mut beta = 0.5;
    let mut before: Vec<f64> = Vec::new();
    let mut error = f64::INFINITY;
    let mut fresh = Vec::new();
    // Near a critical point it creeps, but it gets there.
    for iteration in 0..4000 {
        let Some(found) = rachford_rice(z, &ln_k) else {
            return Ok(None);
        };
        // Outside 0 to 1 the split is still a guess: keep both phases in play until it settles.
        beta = found;
        let inside = beta.clamp(1e-12, 1.0 - 1e-12);
        let used = if iteration < 5 { inside } else { beta };
        for i in 0..n {
            let k = ln_k[i].clamp(-600.0, 600.0).exp();
            b.x[i] = z[i] / (1.0 + used * (k - 1.0));
            a.x[i] = b.x[i] * k;
        }
        for phase in [&mut a, &mut b] {
            let sum: f64 = phase.x.iter().sum();
            phase.x.iter_mut().for_each(|x| *x /= sum);
            model.props(
                t,
                p,
                &phase.x,
                phase.phase,
                Want::Fugacity,
                &mut phase.props,
            )?;
        }
        ratio(&a, &b, &mut fresh);
        let step: Vec<f64> = (0..n)
            .map(|i| if z[i] > 0.0 { fresh[i] - ln_k[i] } else { 0.0 })
            .collect();
        error = (0..n)
            .filter(|i| a.x[*i].max(b.x[*i]) > 1e-14)
            .fold(0.0, |m, i| m.max(step[i].abs()));
        ln_k.iter_mut().zip(&step).for_each(|(k, s)| *k += s);
        if error < 1e-11 || same_phase(&a, &b) {
            break;
        }
        // Near a critical point only the last stretch is convex enough for Newton's method, so keep trying.
        if iteration >= 4
            && error < 1.0
            && iteration % if iteration < 60 { 4 } else { 20 } == 0
            && (0.0..=1.0).contains(&beta)
        {
            if let Some(done) = newton(model, t, p, z, &mut a, &mut b, beta)? {
                beta = done;
                error = 0.0;
                break;
            }
            ratio(&a, &b, &mut ln_k);
            before.clear();
            continue;
        }
        if [60, 399].contains(&iteration) && beta > 0.0 && beta < 1.0 {
            // Near a critical point substitution creeps, and Newton's plain step may not go down.
            (a.beta, b.beta) = (beta, 1.0 - beta);
            if let Some(done) = newton_many(model, t, p, z, &[a.clone(), b.clone()])? {
                return Ok((!fewer(&done)).then_some(done));
            }
        }
        if iteration % 5 == 4 && !before.is_empty() {
            accelerate(&mut ln_k, &step, &before);
        }
        before = step;
    }
    if same_phase(&a, &b) || beta <= 0.0 || beta >= 1.0 {
        // One of the phases shrank to nothing: right at a phase boundary.
        return Ok(None);
    }
    if error > 1e-7 {
        return Err(Error::no_convergence(
            format!("the phase split at {t:.2} K and {p:.4e} Pa"),
            error,
        ));
    }
    a.beta = beta;
    b.beta = 1.0 - beta;
    Ok(Some(vec![a, b]))
}

/// Newton's method on the Gibbs energy in the moles of phase `a`, from a point near the answer. `None` (with the
/// phases as they were at the best point) if it can't get there.
fn newton(
    model: &dyn Model,
    t: f64,
    p: f64,
    z: &[f64],
    a: &mut Trial,
    b: &mut Trial,
    beta: f64,
) -> Result<Option<f64>> {
    let active: Vec<usize> = (0..z.len()).filter(|i| z[*i] > 0.0).collect();
    let n = active.len();
    let all = z.len();
    let mut v: Vec<f64> = a.x.iter().map(|y| beta * y).collect();
    let (mut na, mut nb) = (a.clone(), b.clone());
    // Fill both phases for the moles `v` of `a`; gives a's share and the Gibbs energy.
    let fill = |v: &[f64], a: &mut Trial, b: &mut Trial| -> Result<Option<(f64, f64)>> {
        let share: f64 = v.iter().sum();
        if share <= 0.0 || share >= 1.0 || v.iter().zip(z).any(|(v, z)| *v < 0.0 || v > z) {
            return Ok(None);
        }
        for i in 0..all {
            a.x[i] = v[i] / share;
            b.x[i] = (z[i] - v[i]) / (1.0 - share);
        }
        for phase in [&mut *a, &mut *b] {
            if model
                .props(t, p, &phase.x, phase.phase, Want::Hessian, &mut phase.props)
                .is_err()
            {
                return Ok(None);
            }
        }
        let g = share * gibbs(&a.x, &a.props.ln_phi) + (1.0 - share) * gibbs(&b.x, &b.props.ln_phi);
        Ok(Some((share, g)))
    };
    let Some((mut share, mut g)) = fill(&v, &mut na, &mut nb)? else {
        return Ok(None);
    };
    let mut matrix = vec![0.0; n * n];
    let mut step = vec![0.0; n];
    for _ in 0..20 {
        let mut worst = 0.0f64;
        let mut slope = 0.0;
        for (r, &i) in active.iter().enumerate() {
            let (y, x) = (na.x[i], nb.x[i]);
            if y <= 0.0 || x <= 0.0 {
                return Ok(None);
            }
            let gradient = (y / x).ln() + na.props.ln_phi[i] - nb.props.ln_phi[i];
            worst = worst.max(gradient.abs());
            // Scaled by √(xy/z) the matrix is near the identity: no trace compound spoils it.
            let si = (y * x / z[i]).sqrt();
            step[r] = -gradient * si;
            for (c, &j) in active.iter().enumerate() {
                let sj = (na.x[j] * nb.x[j] / z[j]).sqrt();
                let ideal = if i == j { z[i] / (x * y) } else { 0.0 };
                let mixed =
                    (1.0 - share) * na.props.dn[i * all + j] + share * nb.props.dn[i * all + j];
                matrix[r * n + c] = si * sj * (ideal - 1.0 + mixed);
            }
        }
        if worst < 1e-10 {
            (*a, *b) = (na, nb);
            return Ok(Some(share));
        }
        if !numeric::solve(&mut matrix, &mut step) {
            return Ok(None);
        }
        let both = share * (1.0 - share);
        for (r, &i) in active.iter().enumerate() {
            let (y, x) = (na.x[i], nb.x[i]);
            let si = (y * x / z[i]).sqrt();
            let gradient = (y / x).ln() + na.props.ln_phi[i] - nb.props.ln_phi[i];
            step[r] *= si * both;
            slope += step[r] * gradient;
        }
        if slope >= 0.0 {
            return Ok(None);
        }
        // Stay inside the feed, and go down.
        let mut length = 1.0f64;
        for (r, &i) in active.iter().enumerate() {
            let room = if step[r] < 0.0 { -v[i] } else { z[i] - v[i] };
            if step[r].abs() > 0.9 * room.abs() {
                length = length.min(0.9 * room / step[r]);
            }
        }
        let mut moved = false;
        for _ in 0..8 {
            let mut next = v.clone();
            for (r, &i) in active.iter().enumerate() {
                next[i] += length * step[r];
            }
            let (mut ta, mut tb) = (na.clone(), nb.clone());
            if let Some((s, gn)) = fill(&next, &mut ta, &mut tb)?
                && gn <= g + 1e-14 * g.abs().max(1.0)
            {
                (v, share, g, na, nb) = (next, s, gn, ta, tb);
                moved = true;
                break;
            }
            length *= 0.4;
        }
        if !moved {
            return Ok(None);
        }
    }
    Ok(None)
}

/// The share of the moles below which Newton's method takes a phase to be running out.
const GONE: f64 = 1e-10;

/// Whether these are not as many phases as they look: one is gone, or two are the same.
fn fewer(phases: &[Trial]) -> bool {
    (0..phases.len())
        .any(|k| phases[k].beta < GONE || (0..k).any(|j| same_phase(&phases[k], &phases[j])))
}

/// Newton's method on the Gibbs energy of any number of phases, held to going down (Levenberg's damping), so that it
/// also gets there where substitution circles or creeps. It stops when one of them is as good as [`GONE`], and gives
/// `None` if it gets nowhere.
fn newton_many(
    model: &dyn Model,
    t: f64,
    p: f64,
    z: &[f64],
    phases: &[Trial],
) -> Result<Option<Vec<Trial>>> {
    let n = z.len();
    // Fill the phases for the moles `v`, phase by phase; gives the Gibbs energy.
    let fill = |v: &[f64], phases: &mut [Trial]| -> Option<f64> {
        let mut g = 0.0;
        for (phase, v) in phases.iter_mut().zip(v.chunks_exact(n)) {
            phase.beta = v.iter().sum();
            for (x, v) in phase.x.iter_mut().zip(v) {
                *x = v / phase.beta;
            }
            let (x, props) = (&phase.x, &mut phase.props);
            model
                .props(t, p, x, phase.phase, Want::Hessian, props)
                .ok()?;
            g += phase.beta * gibbs(x, &props.ln_phi);
        }
        g.is_finite().then_some(g)
    };
    let mut now = phases.to_vec();
    let mut v: Vec<f64> = phases
        .iter()
        .flat_map(|k| k.x.iter().map(|x| k.beta * x))
        .collect();
    let Some(mut g) = fill(&v, &mut now) else {
        return Ok(None);
    };
    let mut damping = 0.0f64;
    for _ in 0..100 {
        // Each compound is balanced by the phase that has most of it; its moles in the others are the unknowns.
        let most: Vec<usize> = (0..n)
            .map(|i| (0..now.len()).fold(0, |m, k| if v[k * n + i] > v[m * n + i] { k } else { m }))
            .collect();
        let free: Vec<(usize, usize)> = (0..now.len())
            .flat_map(|k| (0..n).map(move |i| (k, i)))
            .filter(|(k, i)| z[*i] > 0.0 && most[*i] != *k)
            .collect();
        if free.iter().any(|(k, i)| v[k * n + i] <= 0.0) {
            return Ok(None);
        }
        let potential = |k: usize, i: usize| now[k].x[i].ln() + now[k].props.ln_phi[i];
        // Scaled by the root of the moles, as in two phases.
        let scale: Vec<f64> = free.iter().map(|(k, i)| v[k * n + i].sqrt()).collect();
        let gradient: Vec<f64> = free
            .iter()
            .map(|&(k, i)| potential(k, i) - potential(most[i], i))
            .collect();
        let worst = free
            .iter()
            .zip(&gradient)
            .filter(|((k, i), _)| now[*k].x[*i] > 1e-14)
            .fold(0.0f64, |m, (_, g)| m.max(g.abs()));
        if worst < 1e-10 {
            return Ok(Some(now));
        }
        // How the potential of `i` in phase `k` rises with the moles of `j` there.
        let rise = |k: usize, i: usize, j: usize| {
            let ideal = if i == j { 1.0 / now[k].x[i] } else { 0.0 };
            (ideal - 1.0 + now[k].props.dn[i * n + j]) / now[k].beta
        };
        let size = free.len();
        let mut hessian = vec![0.0; size * size];
        for (r, &(k, i)) in free.iter().enumerate() {
            for (c, &(l, j)) in free.iter().enumerate() {
                let mut h = 0.0;
                if k == l {
                    h += rise(k, i, j);
                }
                if k == most[j] {
                    h -= rise(k, i, j);
                }
                if most[i] == l {
                    h -= rise(l, i, j);
                }
                if most[i] == most[j] {
                    h += rise(most[i], i, j);
                }
                hessian[r * size + c] = h * scale[r] * scale[c];
            }
        }
        let mut moved = false;
        for _ in 0..30 {
            let mut matrix = hessian.clone();
            (0..size).for_each(|r| matrix[r * size + r] += damping);
            let mut step: Vec<f64> = gradient.iter().zip(&scale).map(|(g, s)| -g * s).collect();
            let solved = numeric::solve(&mut matrix, &mut step);
            step.iter_mut().zip(&scale).for_each(|(d, s)| *d *= s);
            let slope: f64 = step.iter().zip(&gradient).map(|(d, g)| d * g).sum();
            if solved && slope < 0.0 {
                let mut change = vec![0.0; v.len()];
                for (&(k, i), d) in free.iter().zip(&step) {
                    change[k * n + i] += d;
                    change[most[i] * n + i] -= d;
                }
                let length = v.iter().zip(&change).fold(1.0f64, |m, (v, d)| {
                    if *d < 0.0 { m.min(-0.9 * v / d) } else { m }
                });
                let next: Vec<f64> = v.iter().zip(&change).map(|(v, d)| v + length * d).collect();
                let mut then = now.clone();
                if let Some(lower) = fill(&next, &mut then)
                    && lower <= g + 1e-14 * g.abs().max(1.0)
                {
                    (v, g, now) = (next, lower, then);
                    damping = if damping < 1e-3 { 0.0 } else { 0.2 * damping };
                    moved = true;
                    break;
                }
            }
            damping = (5.0 * damping).max(1e-2);
        }
        if !moved {
            return Ok(None);
        }
        if now.iter().any(|k| k.beta < GONE) {
            return Ok(Some(now));
        }
    }
    Ok(None)
}

/// Three phases (or more): successive substitution, with the amounts from the minimum of the convex function
/// `Q(β) = Σ βₖ − Σ zᵢ ln Σ βₖ/φᵢₖ`, and Newton's method now and then from where that has come to.
fn many_phases(
    model: &dyn Model,
    t: f64,
    p: f64,
    z: &[f64],
    mut phases: Vec<Trial>,
) -> Result<Vec<Trial>> {
    let n = z.len();
    let (two, all) = (phases[..2].to_vec(), phases.clone());
    let mut before: Vec<f64> = Vec::new();
    let mut error = f64::INFINITY;
    let mut newton_at = 4;
    // 1/φ up to a factor per compound, as logarithms, so that they can be accelerated.
    let mut ln_f: Vec<Vec<f64>> = phases
        .iter()
        .map(|k| k.props.ln_phi.iter().map(|f| -f).collect())
        .collect();
    // Near a critical point it creeps, but it gets there.
    for iteration in 0..20_000 {
        let Some(betas) = amounts(z, &ln_f) else {
            return Err(Error::no_convergence(
                "the amounts of three phases",
                f64::NAN,
            ));
        };
        let mut e = vec![0.0; n];
        for i in (0..n).filter(|i| z[*i] > 0.0) {
            e[i] = (0..phases.len()).map(|k| betas[k] * ln_f[k][i].exp()).sum();
        }
        let mut step = Vec::with_capacity(n * phases.len());
        error = 0.0;
        for (k, phase) in phases.iter_mut().enumerate() {
            phase.beta = betas[k];
            for i in 0..n {
                phase.x[i] = if z[i] > 0.0 {
                    z[i] * ln_f[k][i].exp() / e[i]
                } else {
                    0.0
                };
            }
            let sum: f64 = phase.x.iter().sum();
            phase.x.iter_mut().for_each(|x| *x /= sum);
            model.props(
                t,
                p,
                &phase.x,
                phase.phase,
                Want::Fugacity,
                &mut phase.props,
            )?;
            for i in 0..n {
                let change = -phase.props.ln_phi[i] - ln_f[k][i];
                if phase.x[i] > 1e-14 && phase.beta > 0.0 {
                    error = change.abs().max(error);
                }
                step.push(if z[i] > 0.0 { change } else { 0.0 });
            }
        }
        // A phase that ran into another, or ran out, is not there.
        let gone = (0..phases.len()).find(|k| {
            (phases[*k].beta <= 0.0 && error < 1e-6)
                || (0..*k).any(|j| same_phase(&phases[*k], &phases[j]))
        });
        if let Some(k) = gone {
            phases.remove(k);
            if phases.len() == 2 {
                return best_pair(model, t, p, z, &all, two);
            }
            ln_f.remove(k);
            before.clear();
            continue;
        }
        if error < 1e-10 {
            return Ok(phases);
        }
        if iteration == newton_at {
            newton_at *= 2;
            if phases.iter().all(|k| k.beta > 1e-9)
                && let Some(done) = newton_many(model, t, p, z, &phases)?
            {
                if !fewer(&done) {
                    return Ok(done);
                }
                // It may have thrown out a phase that a longer way round would keep.
                let pair = best_pair(model, t, p, z, &all, two.clone())?;
                if unstable(model, t, p, liquid_of(&pair), &pair, z)?.is_none() {
                    return Ok(pair);
                }
            }
        }
        let mut flat: Vec<f64> = ln_f.concat();
        flat.iter_mut().zip(&step).for_each(|(f, s)| *f += s);
        if iteration % 5 == 4 && !before.is_empty() {
            accelerate(&mut flat, &step, &before);
        }
        for (f, part) in ln_f.iter_mut().zip(flat.chunks_exact(n)) {
            f.copy_from_slice(part);
        }
        before = step;
    }
    if error < 1e-7 {
        return Ok(phases);
    }
    Err(Error::no_convergence(
        format!("three phases at {t:.2} K and {p:.4e} Pa"),
        error,
    ))
}

/// When three phases turn out to be two: the pair of them with the least Gibbs energy.
fn best_pair(
    model: &dyn Model,
    t: f64,
    p: f64,
    z: &[f64],
    phases: &[Trial],
    two: Vec<Trial>,
) -> Result<Vec<Trial>> {
    let mut best = (energy(&two), two);
    for (i, a) in phases.iter().enumerate() {
        for b in &phases[i + 1..] {
            let found = match two_phases(model, t, p, z, a, b.clone()) {
                Ok(Some(pair)) => Some(pair),
                // Substitution may step over the answer here too.
                _ => match balanced(z, [a, b]) {
                    Some(start) => newton_many(model, t, p, z, &start)?.filter(|f| !fewer(f)),
                    None => None,
                },
            };
            if let Some(pair) = found {
                let g = energy(&pair);
                if g < best.0 - 1e-12 {
                    best = (g, pair);
                }
            }
        }
    }
    Ok(best.1)
}

/// Amounts and compositions that add up to `z` for two phases with the fugacity coefficients of `pair`.
fn balanced(z: &[f64], pair: [&Trial; 2]) -> Option<[Trial; 2]> {
    let ln_k: Vec<f64> = (pair[1].props.ln_phi.iter().zip(&pair[0].props.ln_phi))
        .map(|(b, a)| b - a)
        .collect();
    let beta = rachford_rice(z, &ln_k).filter(|b| *b > 0.0 && *b < 1.0)?;
    let mut out = pair.map(Trial::clone);
    (out[0].beta, out[1].beta) = (beta, 1.0 - beta);
    for (i, (z, ln_k)) in z.iter().zip(&ln_k).enumerate() {
        let k = ln_k.clamp(-600.0, 600.0).exp();
        out[1].x[i] = z / (1.0 + beta * (k - 1.0));
        out[0].x[i] = k * out[1].x[i];
    }
    Some(out)
}

/// The amounts that minimise `Q`, none negative. `Q` is convex, so the right set of phases is the one whose own
/// minimum has no negative amount while every phase left out would raise `Q`; there are few enough sets to try them.
fn amounts(z: &[f64], ln_f: &[Vec<f64>]) -> Option<Vec<f64>> {
    let m = ln_f.len();
    // Per compound: its share of the feed and its 1/φ in each phase, scaled so that nothing overflows (Q changes by a
    // constant, its slopes not at all).
    let rows: Vec<(f64, Vec<f64>)> = (0..z.len())
        .filter(|i| z[*i] > 0.0)
        .map(|i| {
            let top = ln_f.iter().fold(f64::NEG_INFINITY, |t, f| t.max(f[i]));
            (z[i], ln_f.iter().map(|f| (f[i] - top).exp()).collect())
        })
        .collect();
    let mut sets: Vec<Vec<usize>> = (1usize..1 << m)
        .map(|bits| (0..m).filter(|k| bits >> k & 1 == 1).collect())
        .collect();
    sets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let mut best: Option<(f64, Vec<f64>)> = None;
    for set in sets {
        let Some(found) = least(&rows, &set) else {
            continue;
        };
        if found.iter().any(|b| *b < 0.0) {
            continue;
        }
        let mut beta = vec![0.0; m];
        set.iter().zip(&found).for_each(|(k, b)| beta[*k] = *b);
        // How far a phase left out wants in.
        let mut pull = vec![-1.0; m];
        for (z, f) in &rows {
            let e: f64 = beta.iter().zip(f).map(|(b, f)| b * f).sum();
            pull.iter_mut().zip(f).for_each(|(p, f)| *p += z * f / e);
        }
        let worst = pull.iter().fold(0.0f64, |m, p| m.max(*p));
        if worst < 1e-10 {
            return Some(beta);
        }
        if worst.is_finite() && best.as_ref().is_none_or(|(w, _)| worst < *w) {
            best = Some((worst, beta));
        }
    }
    best.map(|(_, beta)| beta)
}

/// Where `Q` over the phases in `set` alone is least, negative amounts allowed as long as every compound's sum stays
/// positive. `None` if it has no minimum there.
fn least(rows: &[(f64, Vec<f64>)], set: &[usize]) -> Option<Vec<f64>> {
    let s = set.len();
    let mut beta = vec![1.0 / s as f64; s];
    let sum =
        |f: &[f64], beta: &[f64]| -> f64 { set.iter().zip(beta).map(|(k, b)| b * f[*k]).sum() };
    let slopes = |beta: &[f64], mut h: Option<&mut Vec<f64>>| {
        let mut g = vec![1.0; s];
        for (z, f) in rows {
            let e = sum(f, beta);
            for (r, &k) in set.iter().enumerate() {
                g[r] -= z * f[k] / e;
                if let Some(h) = h.as_deref_mut() {
                    for (c, &l) in set.iter().enumerate() {
                        h[r * s + c] += z * f[k] * f[l] / (e * e);
                    }
                }
            }
        }
        g
    };
    for _ in 0..100 {
        let mut h = vec![0.0; s * s];
        let g = slopes(&beta, Some(&mut h));
        if g.iter().all(|g| g.abs() < 1e-13) {
            return Some(beta);
        }
        let mut step: Vec<f64> = g.iter().map(|g| -g).collect();
        if !numeric::solve(&mut h, &mut step) {
            return None;
        }
        // Stay where every compound's sum is positive, and stop while Q still falls or nearly does.
        let mut length = rows.iter().fold(1.0f64, |m, (_, f)| {
            let (e, d) = (sum(f, &beta), sum(f, &step));
            if d < 0.0 { m.min(0.95 * e / -d) } else { m }
        });
        let along = |g: &[f64]| -> f64 { g.iter().zip(&step).map(|(g, s)| g * s).sum() };
        let start = along(&g).abs();
        let mut next = beta.clone();
        for _ in 0..40 {
            for r in 0..s {
                next[r] = beta[r] + length * step[r];
            }
            if along(&slopes(&next, None)) <= 0.5 * start {
                break;
            }
            length *= 0.5;
        }
        if next.iter().any(|b| b.abs() > 1e3) {
            return None;
        }
        let still = next.iter().zip(&beta).all(|(a, b)| (a - b).abs() <= 1e-15);
        beta = next;
        if still {
            return Some(beta);
        }
    }
    None
}

/// Which of the two state variables is being looked for.
#[derive(Clone, Copy, PartialEq)]
enum Unknown {
    Temperature,
    Pressure,
}

/// Equilibrium at pressure `p` (Pa) with the share `vapor` of the moles vapour: 0 is the bubble point, 1 the dew point.
pub fn pv(model: &dyn Model, p: f64, vapor: f64, z: &[f64]) -> Result<Equilibrium> {
    at_fraction(model, Unknown::Temperature, p, vapor, z)
}

/// Equilibrium at temperature `t` (K) with the share `vapor` of the moles vapour.
pub fn tv(model: &dyn Model, t: f64, vapor: f64, z: &[f64]) -> Result<Equilibrium> {
    at_fraction(model, Unknown::Pressure, t, vapor, z)
}

/// The pressure at which a pure compound's vapour and liquid balance at `t`.
pub fn saturation_pressure(model: &dyn Model, t: f64) -> Result<f64> {
    if model.compounds().len() != 1 {
        return Err(Error::input("a saturation pressure is for one compound"));
    }
    tv(model, t, 0.0, &[1.0]).map(|e| e.p)
}

fn at_fraction(
    model: &dyn Model,
    unknown: Unknown,
    given: f64,
    vapor: f64,
    z: &[f64],
) -> Result<Equilibrium> {
    let z = normalize(model, z)?;
    check_state(given, given)?;
    if !(0.0..=1.0).contains(&vapor) {
        return Err(Error::input(format!("a vapour fraction of {vapor}")));
    }
    // At high pressures Wilson's K-values may never get there, though the mixture does: then start where it is about
    // critical.
    let (t, p) = match (
        wilson_fraction(model.compounds(), unknown, given, vapor, &z),
        unknown,
    ) {
        (Err(_), Unknown::Temperature) => {
            let critical = model
                .compounds()
                .iter()
                .zip(&z)
                .map(|(c, z)| c.tc * z)
                .sum();
            (critical, given)
        }
        (guess, _) => guess?,
    };
    let mut dense = None;
    if let Some((t, p, phases)) = follow(model, unknown, t, p, vapor, &z)? {
        let found = finish(model, t, p, z.clone(), phases)?;
        if found.vapor().is_some() {
            return Ok(found);
        }
        dense = Some(found);
    }
    let guess = match unknown {
        Unknown::Temperature => t,
        Unknown::Pressure => p,
    };
    match (bracketed(model, unknown, given, vapor, z, guess), dense) {
        // Near a critical point both phases can be so dense that neither passes for a vapour. If nothing else boils,
        // the roomier one is what was asked for.
        (Err(Error::OutOfRange(_)), Some(mut found)) => {
            if let Some(light) = found.phases.iter_mut().max_by(|a, b| a.v.total_cmp(&b.v)) {
                light.kind = Kind::Vapor;
            }
            found.phases.sort_by_key(|p| p.kind == Kind::Liquid);
            Ok(found)
        }
        (other, _) => other,
    }
}

/// The balance of vapour and liquid at the share `beta` of vapour, and its derivative by whatever `slopes` is by.
/// Rising with K at every `beta`; at 0 and 1 the logarithm of the bubble and dew sums, which are nearly straight.
fn balance(z: &[f64], ln_k: &[f64], slopes: &[f64], beta: f64) -> (f64, f64) {
    let (mut f, mut df) = (0.0, 0.0);
    let live = || (0..z.len()).filter(|i| z[*i] > 0.0);
    if beta == 0.0 || beta == 1.0 {
        let sign = if beta == 0.0 { 1.0 } else { -1.0 };
        for i in live() {
            let term = z[i] * (sign * ln_k[i]).min(700.0).exp();
            f += term;
            df += term * slopes[i];
        }
        return (sign * f.ln(), df / f);
    }
    for i in live() {
        let k = ln_k[i].min(600.0).exp();
        let q = 1.0 + beta * (k - 1.0);
        f += z[i] * (k - 1.0) / q;
        df += z[i] * k * slopes[i] / (q * q);
    }
    (f, df)
}

/// A first guess of the state from Wilson's K-values.
fn wilson_fraction(
    compounds: &[Compound],
    unknown: Unknown,
    given: f64,
    beta: f64,
    z: &[f64],
) -> Result<(f64, f64)> {
    let ones = vec![1.0; z.len()];
    let at = |t: f64, p: f64| {
        let ln_k: Vec<f64> = compounds.iter().map(|c| c.wilson_ln_k(t, p)).collect();
        balance(z, &ln_k, &ones, beta).0
    };
    match unknown {
        Unknown::Temperature => {
            // Against 1/T the balance is nearly straight.
            let hottest = compounds.iter().fold(0.0f64, |m, c| m.max(c.tc));
            let t = 1.0
                / root(
                    "a first guess of the temperature",
                    1.0 / (20.0 * hottest),
                    1.0 / (0.02 * hottest),
                    1e-9,
                    |i| Ok(at(1.0 / i, given)),
                )?;
            Ok((t, given))
        }
        Unknown::Pressure => {
            let ln_p = root("a first guess of the pressure", -200.0, 60.0, 1e-6, |l| {
                Ok(at(given, l.exp()))
            })?;
            Ok((given, ln_p.exp()))
        }
    }
}

type Followed = (f64, f64, Vec<Trial>);

/// Solve for the unknown and the compositions together: K-values and their slopes from the model, the unknown from
/// the balance, over and over. `None` when that doesn't end in two different phases.
fn follow(
    model: &dyn Model,
    unknown: Unknown,
    mut t: f64,
    mut p: f64,
    beta: f64,
    z: &[f64],
) -> Result<Option<Followed>> {
    let n = z.len();
    let mut ln_k: Vec<f64> = model
        .compounds()
        .iter()
        .map(|c| c.wilson_ln_k(t, p))
        .collect();
    let blank = |phase, beta| Trial {
        phase,
        beta,
        x: vec![0.0; n],
        props: Props::default(),
    };
    let mut a = blank(Phase::Vapor, beta);
    let mut b = blank(Phase::Liquid, 1.0 - beta);
    let mut slopes = vec![0.0; n];
    let mut before: Vec<f64> = Vec::new();
    for iteration in 0..200 {
        for i in 0..n {
            let k = ln_k[i].clamp(-600.0, 600.0).exp();
            b.x[i] = z[i] / (1.0 + beta * (k - 1.0));
            a.x[i] = b.x[i] * k;
        }
        for phase in [&mut a, &mut b] {
            let sum: f64 = phase.x.iter().sum();
            phase.x.iter_mut().for_each(|x| *x /= sum);
            if model
                .props(t, p, &phase.x, phase.phase, Want::Slopes, &mut phase.props)
                .is_err()
            {
                return Ok(None);
            }
        }
        let fresh: Vec<f64> = (0..n)
            .map(|i| b.props.ln_phi[i] - a.props.ln_phi[i])
            .collect();
        // By 1/T and ln p the K-values are nearly straight.
        for (i, slope) in slopes.iter_mut().enumerate() {
            *slope = match unknown {
                Unknown::Temperature => -(b.props.dt[i] - a.props.dt[i]) * t * t,
                Unknown::Pressure => (b.props.dp[i] - a.props.dp[i]) * p,
            };
        }
        // The same phase twice. At an azeotrope, and for a pure compound, the K-values are 1 too, but the volumes differ.
        if a.props.volume < 1.02 * b.props.volume
            && fresh
                .iter()
                .zip(z)
                .all(|(k, z)| *z == 0.0 || k.abs() < 1e-7)
        {
            return Ok(None);
        }
        // Where the balance holds along those lines.
        let mut u = 0.0;
        let mut now = fresh.clone();
        let mut solved = false;
        for _ in 0..50 {
            let (f, df) = balance(z, &now, &slopes, beta);
            let step = -f / df;
            if !step.is_finite() {
                return Ok(None);
            }
            u += step;
            for i in 0..n {
                now[i] = fresh[i] + slopes[i] * u;
            }
            if f.abs() < 1e-13 {
                solved = true;
                break;
            }
        }
        if !solved && balance(z, &now, &slopes, beta).0.abs() > 1e-9 {
            return Ok(None);
        }
        let limited = match unknown {
            Unknown::Temperature => {
                let whole = 1.0 / t + u;
                let next = if whole > 0.0 { 1.0 / whole } else { 2.0 * t };
                let next = next.clamp(0.8 * t, 1.25 * t);
                let limited = (1.0 / next - 1.0 / t) / u;
                t = next;
                limited
            }
            Unknown::Pressure => {
                let step = u.clamp(-1.0, 1.0);
                p *= step.exp();
                step / u
            }
        };
        if limited < 1.0 && u.abs() > 0.0 {
            for i in 0..n {
                now[i] = fresh[i] + slopes[i] * u * limited;
            }
        }
        let step: Vec<f64> = (0..n)
            .map(|i| if z[i] > 0.0 { now[i] - ln_k[i] } else { 0.0 })
            .collect();
        let error = (0..n)
            .filter(|i| a.x[*i].max(b.x[*i]) > 1e-14)
            .fold(0.0f64, |m, i| m.max(step[i].abs()));
        ln_k = now;
        let moved = match unknown {
            Unknown::Temperature => (u * t).abs(),
            Unknown::Pressure => u.abs(),
        };
        if error < 1e-10 && moved < 1e-11 {
            let distinct = a.props.volume > 1.02 * b.props.volume && !same_phase(&a, &b);
            if !distinct {
                return Ok(None);
            }
            if model.splits_liquids() && !holds(model, t, p, z, &a, &b)? {
                return Ok(None);
            }
            // At a bubble or dew point the first trace of the other phase stays, with none of the moles: its
            // composition is what was asked.
            return Ok(Some((t, p, vec![a, b])));
        }
        if iteration % 6 == 5 && error < 0.3 && !before.is_empty() {
            accelerate(&mut ln_k, &step, &before);
        }
        before = step;
    }
    Ok(None)
}

/// Whether no other phase would form beside these two.
fn holds(model: &dyn Model, t: f64, p: f64, z: &[f64], a: &Trial, b: &Trial) -> Result<bool> {
    if z.iter().filter(|z| **z > 0.0).count() == 1 {
        return Ok(true);
    }
    let known = [a.clone(), b.clone()];
    Ok(unstable(model, t, p, b, &known, z)?.is_none())
}

/// Whether the share `f` of vapour is short of `vapor`: the bubble point is where vapour first shows, the dew point where
/// liquid last does.
fn below(f: f64, vapor: f64) -> bool {
    if vapor == 0.0 { f <= 0.0 } else { f < vapor }
}

/// The slow, sure way: whole equilibria on both sides of the answer, closing in on it.
fn bracketed(
    model: &dyn Model,
    unknown: Unknown,
    given: f64,
    vapor: f64,
    z: Vec<f64>,
    guess: f64,
) -> Result<Equilibrium> {
    let solve = |u: f64| match unknown {
        Unknown::Temperature => tp(model, u, given, &z),
        Unknown::Pressure => tp(model, given, u, &z),
    };
    // More vapour when hotter, or at a lower pressure.
    let sign = if unknown == Unknown::Temperature {
        1.0
    } else {
        -1.0
    };
    let (least, most) = match unknown {
        Unknown::Temperature => model.temperatures(given),
        Unknown::Pressure => (0.0, f64::INFINITY),
    };
    let share = |e: &Equilibrium| e.vapor_fraction();
    let below = |f: f64| below(f, vapor);
    let mut lo = guess.clamp(least, most);
    let mut hi = lo;
    let stretch: f64 = if unknown == Unknown::Temperature {
        1.1
    } else {
        2.0
    };
    let (down, up) = (stretch.powf(-sign), stretch.powf(sign));
    let mut low = solve(lo)?;
    let mut high = low.clone();
    for _ in 0..80 {
        if below(share(&low)) {
            break;
        }
        let next = (lo * down).clamp(least, most);
        if next == lo {
            break;
        }
        (hi, high) = (lo, low);
        lo = next;
        low = solve(lo)?;
    }
    for _ in 0..80 {
        if !below(share(&high)) {
            break;
        }
        let next = (hi * up).clamp(least, most);
        if next == hi {
            break;
        }
        (lo, low) = (hi, high);
        hi = next;
        high = solve(hi)?;
    }
    if !below(share(&low)) || below(share(&high)) {
        return Err(Error::OutOfRange(format!(
            "no state with {vapor} of the moles vapour at {given:.6}"
        )));
    }
    if let Some(found) = closed_in(&solve, vapor, (lo, low), (hi, high))? {
        return Ok(found);
    }
    // What was found is only a change of name. Where the share of vapour doesn't rise all the way with temperature it may
    // be met elsewhere, so look, the nearest first.
    let rung: f64 = if unknown == Unknown::Temperature {
        1.05
    } else {
        1.4
    };
    for way in [rung, 1.0 / rung] {
        let mut last: Option<(f64, Equilibrium)> = None;
        for k in 0..40 {
            let u = (guess * way.powi(k)).clamp(least, most);
            let Ok(e) = solve(u) else {
                last = None;
                continue;
            };
            if let Some(before) = last.replace((u, e.clone()))
                && below(share(&before.1)) != below(share(&e))
            {
                let (low, high) = if below(share(&e)) {
                    ((u, e), before)
                } else {
                    (before, (u, e))
                };
                if let Ok(Some(found)) = closed_in(&solve, vapor, low, high) {
                    return Ok(found);
                }
            }
        }
    }
    Err(Error::OutOfRange(format!(
        "no state with {vapor} of the moles vapour found at {given:.6}; past the critical point nothing boils"
    )))
}

/// Between a place with less than the share `vapor` and one with that or more, where it is met; `None` where a liquid only
/// changes its name to vapour there.
fn closed_in(
    solve: &impl Fn(f64) -> Result<Equilibrium>,
    vapor: f64,
    (mut lo, mut low): (f64, Equilibrium),
    (mut hi, mut high): (f64, Equilibrium),
) -> Result<Option<Equilibrium>> {
    let share = Equilibrium::vapor_fraction;
    for step in 0..200 {
        if (hi / lo - 1.0).abs() < 1e-13 {
            break;
        }
        let (fl, fh) = (share(&low), share(&high));
        let straight = (vapor - fl) / (fh - fl);
        let at = if step % 3 == 2 || !(0.02..=0.98).contains(&straight) {
            0.5
        } else {
            straight
        };
        let mid = lo + (hi - lo) * at;
        let e = solve(mid)?;
        if (share(&e) - vapor).abs() < 1e-10 && vapor > 0.0 && vapor < 1.0 {
            return Ok(Some(e));
        }
        if below(share(&e), vapor) {
            (lo, low) = (mid, e);
        } else {
            (hi, high) = (mid, e);
        }
    }
    // Past the critical point a gas turns into a liquid without boiling, alone or beside another phase: nothing happens
    // there but a change of name.
    let alike = |a: &PhaseAt, b: &PhaseAt| {
        (a.v / b.v).ln().abs() < 1e-3 && a.x.iter().zip(&b.x).all(|(a, b)| (a - b).abs() < SAME)
    };
    let renamed = low.phases.len() == high.phases.len()
        && high
            .vapor()
            .is_some_and(|v| low.liquids().any(|l| alike(v, l)));
    if renamed {
        return Ok(None);
    }
    // It jumps (a pure compound, an azeotrope, three phases): between the two sides, in proportion. At a bubble or dew
    // point the other phase stays, with none of the moles, as in `follow`.
    let trace: Vec<PhaseAt> = match vapor {
        0.0 => high.vapor().into_iter().cloned().collect(),
        1.0 => low.liquids().cloned().collect(),
        _ => Vec::new(),
    };
    let mut e = mixed(low, high, |e| e.vapor_fraction(), vapor);
    for phase in trace {
        if e.phases.iter().all(|p| p.kind != phase.kind) {
            e.phases.push(PhaseAt {
                fraction: 0.0,
                ..phase
            });
        }
    }
    e.phases.sort_by_key(|p| p.kind == Kind::Liquid);
    Ok(Some(e))
}

/// Two equilibria at the same place on either side of a jump, combined so that `of` comes to `target`.
pub(crate) fn mixed(
    low: Equilibrium,
    high: Equilibrium,
    of: impl Fn(&Equilibrium) -> f64,
    target: f64,
) -> Equilibrium {
    let (a, b) = (of(&low), of(&high));
    let w = if a == b {
        0.0
    } else {
        ((target - a) / (b - a)).clamp(0.0, 1.0)
    };
    let mut out = low.clone();
    out.phases.clear();
    for (side, weight) in [(high, w), (low, 1.0 - w)] {
        for mut phase in side.phases {
            phase.fraction *= weight;
            let same = out.phases.iter_mut().find(|q| {
                // There is only one vapour, whatever it is made of on either side.
                q.kind == phase.kind && phase.kind == Kind::Vapor
                    || q.kind == phase.kind
                        && q.x.iter().zip(&phase.x).all(|(a, b)| (a - b).abs() < 1e-4)
                        && (q.v / phase.v).ln().abs() < 1e-3
            });
            match same {
                // They look the same, but near a critical point their enthalpies differ: take each side's share, or the target is missed.
                Some(q) if phase.fraction > 0.0 => {
                    let share = phase.fraction / (q.fraction + phase.fraction);
                    for (q, x) in q.x.iter_mut().zip(&phase.x) {
                        *q += share * (x - *q);
                    }
                    q.h += share * (phase.h - q.h);
                    q.s += share * (phase.s - q.s);
                    q.v += share * (phase.v - q.v);
                    q.fraction += phase.fraction;
                }
                Some(_) => {}
                None => out.phases.push(phase),
            }
        }
    }
    out.phases.retain(|p| p.fraction > 0.0);
    out.phases.sort_by_key(|p| p.kind == Kind::Liquid);
    out
}
