//! Solids beside a fluid: ice, frost, wax-like and other crystals of one compound, and salts with or without water in them.
//!
//! Every solid here is a pure substance of fixed make-up; crystals that take up a second compound (solid solutions, which
//! many isomers and paraffins form) are not described. A solid is there when the fluid can supply what it is made of at a
//! fugacity as high as its own:
//!
//! - One compound: its own liquid, carried on below the melting point, less the Gibbs energy of melting, from the melting
//!   point, the heat of fusion and the step in heat capacity there (`src/data/melting.txt`, made by
//!   `scripts/melting.py`; without a step it is taken as none). It melts straight into the liquid: other crystal forms
//!   below the one that melts are not known here.
//! - A salt: from its solubility product ([`crate::salts`]).
//!
//! Pressure acts through the change of volume on melting, where the density of the solid is known.
//!
//! The Gibbs energy of a solid is the one its equilibria follow from. Its enthalpy goes along the solid's own heat capacity
//! where that is known, which the slope of the Gibbs energy only roughly agrees with, for the fluid's model isn't exact.

use crate::models::activity::LN_SALT_PRESSURE;
use crate::models::{Phase, Want};
use crate::numeric::{root, solve};
use crate::salts::{self, SaltSolid};
use crate::{
    Compound, Equilibrium, Error, Kind, Model, P_REF, PhaseAt, Props, Result, T_REF, flash,
};
use std::collections::HashMap;
use std::sync::OnceLock;

/// How a compound melts at 1 atm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Melting {
    /// K
    pub t: f64,
    /// J/mol
    pub heat: f64,
    /// By how much the liquid's heat capacity is above the solid's, J/(mol K).
    pub step: f64,
    /// Of the solid, mol/m³.
    pub density: Option<f64>,
    /// The solid's heat capacity at the melting point, J/(mol K).
    pub heat_capacity: Option<f64>,
}

/// What the table says about melting the compound with this CAS number.
pub fn melting(cas: &str) -> Option<Melting> {
    static TABLE: OnceLock<HashMap<&'static str, Melting>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let lines = include_str!("data/melting.txt").lines();
        let rows = lines.filter(|l| !l.starts_with('#')).map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            let number = |k: usize| f[k].parse::<f64>().ok();
            let must = |k| number(k).expect("scripts/melting.py writes this file");
            let melting = Melting {
                t: must(1),
                heat: must(2),
                step: number(3).unwrap_or(0.0),
                density: number(4),
                heat_capacity: number(5),
            };
            (f[0].trim_start_matches("CAS "), melting)
        });
        rows.collect()
    });
    table.get(cas).copied()
}

/// A solid that may form in a mixture.
#[derive(Debug, Clone)]
pub struct Solid {
    pub name: String,
    /// How many moles of each of the model's compounds make one of the solid.
    pub of: Vec<f64>,
    what: What,
}

#[derive(Debug, Clone)]
enum What {
    Pure(usize, Melting),
    Salt {
        salt: usize,
        water: usize,
        solid: &'static SaltSolid,
        /// `ln` of the numbers of ions, each to its own power.
        ions: f64,
    },
}

/// A solid at a state, all per mole of the solid's formula: `Σ ν ln f/p` that the fluid must reach, and its slope.
struct Constant {
    ln_k: f64,
    slope: f64,
    volume: f64,
}

impl Solid {
    /// The crystals of compound `i`.
    pub fn pure(model: &dyn Model, i: usize, melting: Melting) -> Result<Self> {
        let compound = &model.compounds()[i];
        let sound = melting.t > 0.0
            && melting.heat > 0.0
            && melting.step >= 0.0
            && melting.density.is_none_or(|d| d > 0.0)
            && [melting.t, melting.heat, melting.step]
                .iter()
                .all(|x| x.is_finite());
        if !sound {
            return Err(Error::input(format!(
                "{} can't melt at {} K with {} J/mol",
                compound.name, melting.t, melting.heat
            )));
        }
        let mut of = vec![0.0; model.compounds().len()];
        of[i] = 1.0;
        Ok(Solid {
            name: compound.name.clone(),
            of,
            what: What::Pure(i, melting),
        })
    }

    /// The compound it is the solid of; for a salt with water in it, the salt.
    pub fn main(&self) -> usize {
        match self.what {
            What::Pure(i, _) => i,
            What::Salt { salt, .. } => salt,
        }
    }

    /// Whether a solid of mole fractions `x` is this one.
    pub(crate) fn makes(&self, x: &[f64]) -> bool {
        let size = self.size();
        self.of
            .iter()
            .zip(x)
            .all(|(nu, x)| (nu / size - x).abs() < 1e-6)
    }

    /// Moles of compounds in a mole of it.
    fn size(&self) -> f64 {
        self.of.iter().sum()
    }

    /// Whether it can be the solid at `t`.
    fn covers(&self, t: f64) -> bool {
        match &self.what {
            What::Pure(..) => true,
            What::Salt { solid, .. } => (solid.t_min..=solid.t_max).contains(&t),
        }
    }

    fn constant(&self, model: &dyn Model, t: f64, p: f64) -> Result<Constant> {
        let r = model.gas_constant();
        let liquid = |i: usize| -> Result<Props> {
            let mut x = vec![0.0; self.of.len()];
            x[i] = 1.0;
            let mut out = Props::default();
            model.props(t, p, &x, Phase::Liquid, Want::Slopes, &mut out)?;
            if out.root == Some(Phase::Vapor) {
                return Err(Error::OutOfRange(format!(
                    "{} has no liquid at {t:.2} K and {p:.4e} Pa, which its solid is worked out from",
                    model.compounds()[i].name
                )));
            }
            Ok(out)
        };
        match &self.what {
            What::Pure(i, m) => {
                let pure = liquid(*i)?;
                let volume = m.density.map_or(pure.volume, |d| 1.0 / d);
                let squeeze = (volume - pure.volume) * (p - P_REF);
                let gibbs =
                    m.heat * (1.0 - t / m.t) - m.step * ((m.t - t) - t * (m.t / t).ln()) - squeeze;
                let heat = m.heat + m.step * (t - m.t) - squeeze;
                Ok(Constant {
                    ln_k: pure.ln_phi[*i] - gibbs / (r * t),
                    slope: pure.dt[*i] + heat / (r * t * t),
                    volume,
                })
            }
            What::Salt {
                water, solid, ions, ..
            } => {
                let (ln_k, slope) = solid.ln_k(t);
                let mut out = Constant {
                    ln_k: ln_k - ions + LN_SALT_PRESSURE - p.ln(),
                    slope,
                    volume: solid.volume,
                };
                if solid.waters > 0.0 {
                    let pure = liquid(*water)?;
                    out.ln_k += solid.waters * pure.ln_phi[*water];
                    out.slope += solid.waters * pure.dt[*water];
                }
                Ok(out)
            }
        }
    }

    /// `amount` moles of compounds of it as a phase of a mixture.
    fn phase(&self, model: &dyn Model, t: f64, p: f64, amount: f64) -> Result<PhaseAt> {
        let r = model.gas_constant();
        let Constant {
            ln_k,
            slope,
            volume,
        } = self.constant(model, t, p)?;
        let size = self.size();
        let sum = |t: f64| -> Result<(f64, f64)> {
            let (mut h, mut s) = (0.0, 0.0);
            for (i, nu) in self.of.iter().enumerate().filter(|(_, nu)| **nu > 0.0) {
                let mut pure = vec![0.0; self.of.len()];
                pure[i] = 1.0;
                let (hi, si) = model.ideal_gas(t, p, &pure)?;
                h += nu * hi;
                s += nu * si;
            }
            Ok((h, s))
        };
        let (gas, gas_s) = sum(t)?;
        let h = match &self.what {
            // From the liquid at the melting point down along the solid's own heat capacity where that is known: a model's
            // liquid may be carried on roughly below it.
            What::Pure(_, m) => match (m.heat_capacity, self.constant(model, m.t, p)) {
                (Some(own), Ok(there)) => {
                    sum(m.t)?.0 - r * m.t * m.t * there.slope + own * (t - m.t)
                }
                _ => gas - r * t * t * slope,
            },
            // The slope of a solubility gives the heat of dissolving near room temperature, but its own slope is too rough
            // for a heat capacity: that is taken from the solid.
            What::Salt { solid, .. } => {
                let there = self.constant(model, T_REF, p)?.slope;
                sum(T_REF)?.0 - r * T_REF * T_REF * there + solid.heat_capacity * (t - T_REF)
            }
        };
        let s = gas_s - r * ln_k + (h - gas) / t;
        let x: Vec<f64> = self.of.iter().map(|nu| nu / size).collect();
        Ok(PhaseAt {
            kind: Kind::Solid,
            fraction: amount,
            // Its fugacity isn't a compound's own where there are several: shared out by moles.
            ln_phi: x
                .iter()
                .map(|x| if *x > 0.0 { ln_k / size - x.ln() } else { 0.0 })
                .collect(),
            x,
            h: h / size,
            s: s / size,
            v: volume / size,
        })
    }
}

/// The solids known for the compounds of `model`, and the places of the compounds without one.
pub fn known(model: &dyn Model) -> Result<(Vec<Solid>, Vec<usize>)> {
    let compounds = model.compounds();
    let (mut solids, mut unknown) = (Vec::new(), Vec::new());
    let water = compounds.iter().position(|c| c.formula == "H2O");
    for (i, c) in compounds.iter().enumerate() {
        if let Some(entry) = salts::entry(c) {
            let Some(water) = water else {
                unknown.push(i);
                continue;
            };
            let ions: f64 = entry.salt.ions.iter().map(|n| n * n.ln()).sum();
            solids.extend(entry.solids.iter().map(|solid| {
                let mut of = vec![0.0; compounds.len()];
                of[i] = 1.0;
                of[water] = solid.waters;
                Solid {
                    name: solid.name.clone(),
                    of,
                    what: What::Salt {
                        salt: i,
                        water,
                        solid,
                        ions,
                    },
                }
            }));
            if entry.solids.is_empty() {
                unknown.push(i);
            }
        } else if let Some(m) = melting(&c.cas).filter(|_| !c.cas.is_empty()) {
            solids.push(Solid::pure(model, i, m)?);
        } else {
            unknown.push(i);
        }
    }
    Ok((solids, unknown))
}

/// How far the fluid `z` is over what `solid` needs at this state: `Σ ν ln f − ln K`, more than zero where it would form.
fn excess(solid: &Solid, fluid: &[f64], ln_k: f64) -> f64 {
    let have = solid.of.iter().zip(fluid).filter(|(nu, _)| **nu > 0.0);
    have.map(|(nu, f)| nu * f).sum::<f64>() - ln_k
}

/// What is left of a mixture that freezes.
enum Left {
    Fluid(Equilibrium),
    /// No fluid at all: it all freezes, into solids that can't all be told where there is more than one compound.
    Nothing(Option<Equilibrium>),
}

/// A share of the moles taken as none.
const NONE: f64 = 1e-10;

/// Equilibrium at `t` and `p` of the mole fractions `z` with any of `solids` that form.
pub fn tp(model: &dyn Model, t: f64, p: f64, z: &[f64], solids: &[Solid]) -> Result<Equilibrium> {
    match settle(model, t, p, z, solids)? {
        Left::Fluid(e) | Left::Nothing(Some(e)) => Ok(e),
        Left::Nothing(None) => Err(frozen(t)),
    }
}

fn frozen(t: f64) -> Error {
    Error::OutOfRange(format!(
        "at {t:.2} K nothing is left liquid: all of it freezes, which is not described for a mixture"
    ))
}

/// What the solids leave of `z`.
fn rest(z: &[f64], there: &[(&Solid, f64, f64)]) -> Vec<f64> {
    let mut left = z.to_vec();
    for (solid, _, n) in there {
        for (left, nu) in left.iter_mut().zip(&solid.of).filter(|(_, nu)| **nu > 0.0) {
            *left -= n * nu;
            if *left < 1e-14 {
                *left = 0.0;
            }
        }
    }
    left
}

/// Newton's method on the amounts of all the solids that are there at once, as long as it gets closer.
fn together(
    model: &dyn Model,
    t: f64,
    p: f64,
    z: &[f64],
    there: &mut [(&Solid, f64, f64)],
) -> Result<()> {
    let active: Vec<usize> = (0..there.len()).filter(|k| there[*k].2 > 0.0).collect();
    let n = active.len();
    // As many solids as compounds leave no fluid but at one temperature: there is nothing for Newton's method to find.
    if n < 2 || n >= z.iter().filter(|z| **z > 0.0).count() {
        return Ok(());
    }
    let off = |there: &[(&Solid, f64, f64)]| -> Option<Vec<f64>> {
        let left = rest(z, there);
        let needed = |(solid, _, _): &(&Solid, f64, f64)| {
            let mut parts = solid.of.iter().zip(&left);
            parts.all(|(nu, l)| *nu == 0.0 || *l > 0.0)
        };
        if !active.iter().all(|k| needed(&there[*k])) {
            return None;
        }
        let fluid = flash::ln_fugacities(model, t, p, &left).ok()?;
        let all = active
            .iter()
            .map(|k| excess(there[*k].0, &fluid, there[*k].1));
        Some(all.collect())
    };
    let size = |r: &[f64]| r.iter().fold(0.0f64, |m, r| m.max(r.abs()));
    let Some(mut now) = off(there) else {
        return Ok(());
    };
    for _ in 0..20 {
        if size(&now) < 1e-13 {
            break;
        }
        let left = rest(z, there);
        let mut jacobian = vec![0.0; n * n];
        let mut trial = there.to_vec();
        for (column, k) in active.iter().enumerate() {
            let scarce = trial[*k]
                .0
                .of
                .iter()
                .zip(&left)
                .filter(|(nu, _)| **nu > 0.0);
            let step = 1e-6 * scarce.fold(f64::INFINITY, |m, (nu, l)| m.min(l / nu));
            trial[*k].2 += step;
            let Some(moved) = off(&trial) else {
                return Ok(());
            };
            trial[*k].2 = there[*k].2;
            for row in 0..n {
                jacobian[row * n + column] = (moved[row] - now[row]) / step;
            }
        }
        let mut change = now.clone();
        if !solve(&mut jacobian, &mut change) {
            break;
        }
        let mut share = 1.0;
        let better = loop {
            for (k, c) in active.iter().zip(&change) {
                trial[*k].2 = there[*k].2 - share * c;
            }
            let sound = active.iter().all(|k| trial[*k].2 > 0.0);
            match sound.then(|| off(&trial)).flatten() {
                Some(r) if size(&r) < size(&now) => break Some(r),
                _ if share < 0.05 => break None,
                _ => share *= 0.5,
            }
        };
        let Some(better) = better else {
            break;
        };
        there.copy_from_slice(&trial);
        now = better;
    }
    Ok(())
}

/// A guess for crystals under a gas alone. A liquid on its way out holds the search up, for the crystals use up the last
/// of it ever more slowly, while next to none of what freezes is left in the gas: from there it is a few steps. Leaves the
/// amounts as they were where that comes to nothing.
fn frosted(
    model: &dyn Model,
    t: f64,
    p: f64,
    z: &[f64],
    there: &mut [(&Solid, f64, f64)],
) -> Result<()> {
    let pure = |solid: &Solid| matches!(solid.what, What::Pure(..));
    let active: Vec<usize> = (0..there.len()).filter(|k| there[*k].2 > 0.0).collect();
    if !active.iter().all(|k| pure(there[*k].0)) {
        return Ok(());
    }
    let mut left = z.to_vec();
    active.iter().for_each(|k| left[there[*k].0.main()] *= 1e-6);
    for _ in 0..100 {
        let fluid = flash::ln_fugacities(model, t, p, &left)?;
        let sum: f64 = left.iter().sum();
        let over: Vec<f64> = active
            .iter()
            .map(|k| excess(there[*k].0, &fluid, there[*k].1))
            .collect();
        let most = active.iter().zip(&over).fold(0.0f64, |most, (k, over)| {
            most.max(over.abs() * left[there[*k].0.main()] / sum)
        });
        if most < 1e-14 {
            for k in &active {
                let i = there[*k].0.main();
                there[*k].2 = z[i] - left[i];
            }
            return Ok(());
        }
        // Where too much is left of everything it may be a trace of liquid, whose fugacities stay as they are while it
        // shrinks: take most of it. The gas takes back what it can hold.
        let least = if over.iter().all(|over| *over > 0.0) {
            10f64.ln()
        } else {
            f64::NEG_INFINITY
        };
        for (k, over) in active.iter().zip(&over) {
            let i = there[*k].0.main();
            // Its fugacity goes with its share of a thin gas.
            left[i] = (left[i] * (-over.max(least)).exp()).min(z[i]);
        }
    }
    Ok(())
}

/// Whether the hydrates that can be there at `t` bind all the water that is left, so that none of it is liquid.
fn bound(model: &dyn Model, t: f64, p: f64, left: &[f64], solids: &[Solid]) -> Result<bool> {
    for solid in solids.iter().filter(|s| s.covers(t)) {
        if let What::Salt {
            salt, water, solid, ..
        } = &solid.what
            && left[*salt] * solid.waters > left[*water]
        {
            let mut pure = vec![0.0; left.len()];
            pure[*water] = 1.0;
            return Ok(flash::tp(model, t, p, &pure)?.vapor().is_none());
        }
    }
    Ok(false)
}

fn settle(model: &dyn Model, t: f64, p: f64, z: &[f64], solids: &[Solid]) -> Result<Left> {
    flash::check_state(t, p)?;
    let z = flash::normalize(model, z)?;
    let mut there: Vec<(&Solid, f64, f64)> = Vec::new();
    for solid in solids {
        // A melting point is far above where a compound that is nearly all vapour could freeze: no need to ask.
        let warm = matches!(solid.what, What::Pure(_, m) if t > 1.2 * m.t);
        if solid.covers(t)
            && !warm
            && solid
                .of
                .iter()
                .zip(&z)
                .all(|(nu, z)| *nu == 0.0 || *z > 0.0)
        {
            there.push((solid, solid.constant(model, t, p)?.ln_k, 0.0));
        }
    }
    let rest = |there: &[(&Solid, f64, f64)]| rest(&z, there);
    // Bring one solid after the other to equilibrium with what the others leave, until none moves. The Gibbs energy falls
    // with every step.
    let mut settled = there.is_empty();
    let present = z.iter().filter(|z| **z > 0.0).count();
    let mut full = 0;
    for round in 0..500 {
        let mut moved = 0.0f64;
        for k in 0..there.len() {
            let (solid, ln_k, before) = there[k];
            there[k].2 = 0.0;
            let without = rest(&there);
            let most = solid
                .of
                .iter()
                .zip(&without)
                .filter(|(nu, _)| **nu > 0.0)
                .fold(f64::INFINITY, |m, (nu, z)| m.min(z / nu));
            if most <= 0.0 {
                moved = moved.max(before);
                continue;
            }
            // By the logarithm of what is left of the scarcest part, in which the excess is nearly straight.
            let over = |u: f64| -> Result<f64> {
                let share = -u.exp_m1();
                let left: Vec<f64> = without
                    .iter()
                    .zip(&solid.of)
                    .map(|(z, nu)| (z - share * most * nu).max(z * 1e-15))
                    .collect();
                Ok(excess(
                    solid,
                    &flash::ln_fugacities(model, t, p, &left)?,
                    ln_k,
                ))
            };
            let least = NONE.ln();
            let alone = without
                .iter()
                .zip(&solid.of)
                .all(|(z, nu)| *z == 0.0 || *nu > 0.0)
                && solid.of.iter().filter(|nu| **nu > 0.0).count() == 1;
            let n = if over(0.0)? <= 0.0 {
                0.0
            } else if alone || over(least)? > 0.0 {
                most
            } else {
                let u = root("how much freezes", least, 0.0, 1e-13, over)?;
                -u.exp_m1() * most
            };
            there[k].2 = n;
            moved = moved.max((n - before).abs());
        }
        let left: f64 = rest(&there).iter().sum();
        if left <= NONE {
            break;
        }
        if moved < 1e-13 || (there.len() == 1 && moved > 0.0) {
            settled = true;
            break;
        }
        // As many solids as compounds leave no fluid but at one temperature, and use up the last of it ever more slowly.
        let solid = there.iter().filter(|(_, _, n)| *n > 0.0).count();
        full = if solid >= present && present > 1 {
            full + 1
        } else {
            0
        };
        if full > 100 {
            return Ok(Left::Nothing(None));
        }
        // Solids that wait for each other creep: go on together.
        together(model, t, p, &z, &mut there)?;
        if round == 10 && solid > 1 {
            frosted(model, t, p, &z, &mut there)?;
        }
    }
    there.retain(|(_, _, n)| *n > 0.0);
    let left = rest(&there);
    let share: f64 = left.iter().sum();
    let mut phases = Vec::new();
    // Two hydrates that share out the last of the water do so ever more slowly: a trace of brine then is none.
    let share = if settled || share > 1e-6 { share } else { 0.0 };
    if share > NONE {
        if !settled {
            return Err(Error::no_convergence(
                format!("which solids there are at {t:.2} K and {p:.4e} Pa"),
                share,
            ));
        }
        let fluid = match flash::tp(model, t, p, &left) {
            Err(Error::OutOfRange(_)) if bound(model, t, p, &left, solids)? => {
                return Ok(Left::Nothing(None));
            }
            fluid => fluid?,
        };
        covered(model, t, &fluid, solids)?;
        phases.extend(fluid.phases.into_iter().map(|a| PhaseAt {
            fraction: a.fraction * share,
            ..a
        }));
    } else if z.iter().filter(|z| **z > 0.0).count() > 1 {
        return Ok(Left::Nothing(None));
    }
    for (solid, _, n) in &there {
        phases.push(solid.phase(model, t, p, n * solid.size())?);
    }
    let e = Equilibrium { t, p, z, phases };
    Ok(if share > NONE {
        Left::Fluid(e)
    } else {
        Left::Nothing(Some(e))
    })
}

/// An error where a salt is so strong in the liquid that a solid that isn't in the table might come out.
fn covered(model: &dyn Model, t: f64, fluid: &Equilibrium, solids: &[Solid]) -> Result<()> {
    for (i, c) in model.compounds().iter().enumerate() {
        let Some(entry) = salts::entry(c) else {
            continue;
        };
        let ours = |s: &&Solid| matches!(s.what, What::Salt { salt, .. } if salt == i);
        if solids.iter().filter(ours).any(|s| s.covers(t)) {
            continue;
        }
        for liquid in fluid.liquids() {
            let water: f64 = 1.0 - liquid.x[i];
            let m = liquid.x[i] / (water * 0.018_015_28);
            if m > entry.unlisted(t) {
                return Err(Error::OutOfRange(format!(
                    "{m:.2} mol of {} in a kilogram of water at {t:.2} K: which solid comes out there is not known here",
                    c.name
                )));
            }
        }
    }
    Ok(())
}

/// What to bring a mixture to at a given pressure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    /// K
    Temperature(f64),
    /// The enthalpy, J/mol.
    Enthalpy(f64),
    /// The share of the moles that is vapour, between 0 and 1.
    VaporFraction(f64),
}

/// Equilibrium with `solids` at `p` where `target` is met, looked for from the temperature `near`.
pub fn reach(
    model: &dyn Model,
    p: f64,
    z: &[f64],
    solids: &[Solid],
    target: Target,
    near: f64,
) -> Result<Equilibrium> {
    let (wanted, of): (f64, fn(&Equilibrium) -> f64) = match target {
        Target::Temperature(t) => return tp(model, t, p, z, solids),
        Target::Enthalpy(h) => (h, Equilibrium::h),
        Target::VaporFraction(f) if f > 0.0 && f < 1.0 => (f, Equilibrium::vapor_fraction),
        Target::VaporFraction(f) => {
            return Err(Error::input(format!(
                "a vapour fraction of {f} beside crystals: it must be between 0 and 1"
            )));
        }
    };
    // Both rise with temperature, and jump where a phase comes or goes all at once.
    let at = |t: f64| -> Result<(f64, Option<Equilibrium>)> {
        Ok(match settle(model, t, p, z, solids)? {
            Left::Fluid(e) | Left::Nothing(Some(e)) => (of(&e) - wanted, Some(e)),
            Left::Nothing(None) => (f64::NEG_INFINITY, None),
        })
    };
    let first = at(near)?;
    let up = first.0 < 0.0;
    let (mut low, mut high) = ((near, first.0, first.1.clone()), (near, first.0, first.1));
    let mut step = 2.0;
    let mut tries = 0;
    loop {
        let from = if up { high.0 } else { low.0 };
        let t = if up {
            from + step
        } else {
            (from - step).max(0.5 * from)
        };
        tries += 1;
        match at(t) {
            Ok((off, e)) => {
                let side = (t, off, e);
                if up {
                    low = std::mem::replace(&mut high, side);
                } else {
                    high = std::mem::replace(&mut low, side);
                }
                if (off < 0.0) != up {
                    break;
                }
                if tries > 200 || !(1.0..1e4).contains(&t) {
                    return Err(Error::OutOfRange(
                        "no temperature gives what is asked".into(),
                    ));
                }
                step *= 1.5;
            }
            // Out of what the model knows: go no further than it lets us.
            Err(e) if step < 1e-7 * from || tries > 200 => return Err(e),
            Err(_) => step *= 0.25,
        }
    }
    // By the chord where it is smooth (Illinois' way, which halves the weight of an end that stays), by halves where that
    // isn't getting there, as at a jump.
    let (mut below, mut above) = (low.1, high.1);
    let mut width = high.0 - low.0;
    let mut slow = 0;
    let mut last = 0.0;
    while high.0 - low.0 > 1e-11 * high.0 {
        let chord = low.0 + (high.0 - low.0) * (below / (below - above));
        let t = if slow < 3 && chord > low.0 && chord < high.0 {
            chord
        } else {
            0.5 * (low.0 + high.0)
        };
        if t <= low.0 || t >= high.0 {
            break;
        }
        let (off, e) = at(t)?;
        if off.abs() < 1e-11 * (1.0 + wanted.abs())
            && let Some(e) = e
        {
            return Ok(e);
        }
        if off < 0.0 {
            low = (t, off, e);
            below = off;
            if last < 0.0 {
                above *= 0.5;
            }
        } else {
            high = (t, off, e);
            above = off;
            if last > 0.0 {
                below *= 0.5;
            }
        }
        last = off;
        let now = high.0 - low.0;
        if now > 0.5 * width {
            slow += 1;
        } else {
            slow = 0;
            width = now;
        }
    }
    let (Some(cold), Some(hot)) = (low.2, high.2) else {
        return Err(frozen(low.0));
    };
    let hot_share = low.1 / (low.1 - high.1);
    Ok(between(cold, &hot, hot_share))
}

/// Two states at one temperature as one: `share` of `b` in `a`. Right where phases come and go, any share is an equilibrium.
fn between(a: Equilibrium, b: &Equilibrium, share: f64) -> Equilibrium {
    let mut out = a;
    out.phases
        .iter_mut()
        .for_each(|p| p.fraction *= 1.0 - share);
    for new in &b.phases {
        let amount = share * new.fraction;
        let same = |p: &&mut PhaseAt| {
            p.kind == new.kind && p.x.iter().zip(&new.x).all(|(a, b)| (a - b).abs() < 1e-4)
        };
        let Some(old) = out.phases.iter_mut().find(same) else {
            out.phases.push(PhaseAt {
                fraction: amount,
                ..new.clone()
            });
            continue;
        };
        let sum = old.fraction + amount;
        if sum <= 0.0 {
            continue;
        }
        let w = amount / sum;
        let mix = |a: &mut f64, b: f64| *a += w * (b - *a);
        old.x.iter_mut().zip(&new.x).for_each(|(a, b)| mix(a, *b));
        old.ln_phi
            .iter_mut()
            .zip(&new.ln_phi)
            .for_each(|(a, b)| mix(a, *b));
        mix(&mut old.h, new.h);
        mix(&mut old.s, new.s);
        mix(&mut old.v, new.v);
        old.fraction = sum;
    }
    out.phases.retain(|p| p.fraction > 0.0);
    out.phases.sort_by_key(|p| match p.kind {
        Kind::Vapor => 0,
        Kind::Liquid => 1,
        Kind::Solid => 2,
    });
    out
}

/// Solutes, and the share of the mass of them and water together up to which ice was checked beside them, with the model
/// `cpa`.
const BESIDE_ICE: [(&str, f64); 3] = [("107-21-1", 0.3), ("111-46-6", 0.3), ("67-56-1", 0.1)];

/// Why `solid` beside a liquid of mole fractions `x` is beyond what was checked against measurements, in words; empty where it
/// isn't. Checked are pure compounds, water with a built-in salt, with glycols or methanol (in the model `cpa`), and
/// m-xylene with p-xylene. Up to 0.5 % of anything else in the liquid is let pass.
pub fn unchecked(model: &dyn Model, x: &[f64], solid: &Solid) -> Vec<String> {
    if model.salt().is_some() {
        return Vec::new();
    }
    let (compounds, main) = (model.compounds(), solid.main());
    let mass = |i: usize| x[i] * compounds[i].molar_mass;
    let others = (0..x.len()).filter(|i| *i != main && x[*i] > 0.005);
    let xylene = |i: usize| ["108-38-3", "106-42-3"].contains(&compounds[i].cas.as_str());
    let mut out = Vec::new();
    for i in others {
        let limit = BESIDE_ICE.iter().find(|s| s.0 == compounds[i].cas);
        let (name, other) = (&solid.name, &compounds[i].name);
        match limit.filter(|_| compounds[main].cas == "7732-18-5") {
            Some(_) if model.name() != "cpa" => {
                out.push(format!(
                    "ice beside {other} was checked with the model cpa only"
                ));
            }
            Some((_, most)) if mass(i) > (most + 1e-3) * (mass(i) + mass(main)) => {
                out.push(format!(
                    "ice beside {other} was checked up to {:.0} % of its mass with the water's",
                    100.0 * most
                ));
            }
            Some(_) => {}
            None if xylene(main) && xylene(i) && ["pr", "ideal"].contains(&model.name()) => {}
            None => out.push(format!("solid {name} beside {other} was not checked")),
        }
    }
    out
}

/// Where the first of `solids` comes out of the fluid `z` as it is cooled at `p`: the temperature (K) and which it is.
pub fn freezing_point(
    model: &dyn Model,
    p: f64,
    z: &[f64],
    solids: &[Solid],
) -> Result<(f64, usize)> {
    let z = flash::normalize(model, z)?;
    let mut found: Option<(f64, usize)> = None;
    let mut trouble = None;
    for (k, solid) in solids.iter().enumerate() {
        if solid
            .of
            .iter()
            .zip(&z)
            .any(|(nu, z)| *nu > 0.0 && *z <= 0.0)
        {
            continue;
        }
        let over = |t: f64| -> Result<f64> {
            let ln_k = solid.constant(model, t, p)?.ln_k;
            Ok(excess(solid, &flash::ln_fugacities(model, t, p, &z)?, ln_k))
        };
        let (start, end) = match &solid.what {
            What::Pure(_, m) => (1.15 * m.t, 0.3 * m.t),
            What::Salt { solid, .. } => (solid.t_max, solid.t_min),
        };
        // Down from where it is dissolved to where it is not.
        let mut above: Option<f64> = None;
        let steps = 60;
        for i in 0..=steps {
            let t = start + (end - start) * f64::from(i) / f64::from(steps);
            match over(t) {
                Ok(f) if f < 0.0 => above = Some(t),
                Ok(_) => {
                    if let Some(hot) = above {
                        let at = root("the freezing point", t, hot, 1e-10, over)?;
                        if found.is_none_or(|(best, _)| at > best) {
                            found = Some((at, k));
                        }
                        break;
                    }
                }
                Err(e) => {
                    trouble.get_or_insert(e);
                    if above.is_some() {
                        break;
                    }
                }
            }
        }
    }
    match (found, trouble) {
        (Some((t, k)), _) => {
            covered(model, t, &flash::tp(model, t, p, &z)?, solids)?;
            Ok((t, k))
        }
        (None, Some(e)) => Err(e),
        (None, None) => Err(Error::OutOfRange(
            "none of the solids known here comes out of this as it cools".into(),
        )),
    }
}

/// The mole fraction of what `solid` is made of in the liquid that it is in equilibrium with, dissolved in the mixture
/// `solvent` (which may have some of it already).
pub fn solubility(
    model: &dyn Model,
    t: f64,
    p: f64,
    solvent: &[f64],
    solid: &Solid,
) -> Result<f64> {
    let main = solid.main();
    if !solid.covers(t) {
        return Err(Error::OutOfRange(format!(
            "{} is not known at {t:.2} K",
            solid.name
        )));
    }
    let ln_k = solid.constant(model, t, p)?.ln_k;
    let others: f64 = solvent.iter().sum::<f64>() - solvent[main];
    if others <= 0.0 {
        return Err(Error::input("a solvent must have something else in it"));
    }
    let with = |x: f64| -> Vec<f64> {
        let mut z: Vec<f64> = solvent.iter().map(|z| z / others * (1.0 - x)).collect();
        z[main] = x;
        z
    };
    let over = |ln_x: f64| -> Result<f64> {
        let fluid = flash::ln_fugacities(model, t, p, &with(ln_x.exp()))?;
        Ok(excess(solid, &fluid, ln_k))
    };
    // From thin to strong, for the first strength at which it is saturated.
    let mut low = -34.0;
    if over(low)? >= 0.0 {
        return Err(Error::OutOfRange(format!(
            "next to none of {} dissolves",
            solid.name
        )));
    }
    let steps = 60;
    for i in 1..=steps {
        let high = -34.0 * (1.0 - f64::from(i) / f64::from(steps)) - 1e-9;
        if over(high)? >= 0.0 {
            let x = root("the solubility", low, high, 1e-12, over)?.exp();
            let e = flash::tp(model, t, p, &with(x))?;
            let liquid = e.liquids().next().ok_or_else(|| {
                Error::OutOfRange("there is no liquid for it to dissolve in".into())
            })?;
            return Ok(liquid.x[main]);
        }
        low = high;
    }
    Err(Error::OutOfRange(format!(
        "{} is not solid at {t:.2} K: it mixes in any amount",
        solid.name
    )))
}

/// The compounds without melting data that melt above `t` or of which nothing says where: they might freeze unnoticed.
pub(crate) fn might_freeze(
    compounds: &[Compound],
    unknown: &[usize],
    z: &[f64],
    t: f64,
) -> Vec<String> {
    let odd = |i: &&usize| z[**i] > 0.0 && compounds[**i].tm.is_none_or(|tm| tm > t);
    unknown
        .iter()
        .filter(odd)
        .map(|i| compounds[*i].name.clone())
        .collect()
}
