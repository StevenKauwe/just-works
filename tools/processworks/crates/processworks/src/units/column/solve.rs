//! The equations of a column, and Newton's method on all of them at once (Naphtali and Sandholm, *AIChE J.* 17, 1971,
//! 148).
//!
//! Every stage has the flows of each compound in the liquid and the vapour that leave it and its temperature as
//! unknowns, and a balance per compound, an equilibrium per compound and an energy balance as equations. The heats of
//! condenser and reboiler and the share of a phase that each draw takes are unknown too, one for each specification.
//! A stage meets only its neighbours, so a step is an elimination from the top down with one small matrix per stage;
//! the few extra unknowns ride along as more right-hand sides.

use super::liquids::Second;
use super::path::Solved;
use super::reacting::{Apart, Made, Reacting};
use crate::models::{Phase, Want};
use crate::{Error, Model, Props, R, Result, numeric};

/// What comes in, stage by stage from the top, and how the column is built.
#[derive(Clone)]
pub(super) struct Cascade<'a> {
    pub model: &'a dyn Model,
    /// The compounds that are really there, by their place in the model.
    pub used: Vec<usize>,
    /// Pa and Murphree's vapour efficiency on each stage.
    pub p: Vec<f64>,
    pub efficiency: Vec<f64>,
    /// mol/s of each used compound fed to each stage, row by row, and how much of it is vapour.
    pub feed: Vec<f64>,
    pub feed_vapor: Vec<f64>,
    /// W that feeds and side heaters bring to each stage.
    pub heat: Vec<f64>,
    pub total_condenser: bool,
    /// How far below its bubble point a total condenser cools, K.
    pub subcooling: f64,
    pub free: Vec<Free>,
    /// The power `K` is taken to: 1 but on the way to a solution.
    pub softness: f64,
    /// All the feeds together, mol/s.
    pub flow: f64,
    /// Look for a second liquid on every stage.
    pub parts: bool,
    /// How much a second liquid counts for: 1 but on the way from a column that has one liquid throughout.
    pub counts: f64,
    pub decanter: Option<Decanter>,
    pub reacting: Option<Reacting<'a>>,
    /// Temperatures to hold instead of the energy balances, K, and how much the balances count already.
    pub held: Option<(f64, Vec<f64>)>,
    /// A weight for the logarithm of each amount, the liquids' first: the direction from one column to the next.
    pub onward: Option<Vec<f64>>,
}

/// Parts the liquid of a total condenser: one of the two leaves, the other goes back down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Decanter {
    /// The compound (of those used) that the liquid that leaves is the richer in.
    pub rich: usize,
    /// How much of that liquid leaves.
    pub share: f64,
    /// On the way to a solution: how much the parting counts; the rest leaves as `undivided`, a share of everything.
    pub part: f64,
    pub undivided: f64,
}

/// An unknown beyond those of the stages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Free {
    /// The heat put into a stage, W.
    Heat(usize),
    /// The share of a phase leaving a stage that is drawn off instead of going on to the next.
    Draw(usize, Phase),
}

/// A stream that leaves the column: a whole phase of a stage, or the share of it that a [`Free::Draw`] takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Product {
    pub stage: usize,
    pub phase: Phase,
    pub draw: Option<usize>,
    /// What a decanter lets out of the first stage's liquid.
    pub decanted: bool,
}

/// What a specification fixes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Goal {
    Flow(Product),
    /// Reflux by everything drawn off at the condenser.
    Reflux,
    /// Vapour by liquid leaving the last stage.
    Boilup,
    Heat(usize),
    /// Mole fraction of a compound.
    Purity(Product, usize),
    /// Share of a compound's feed.
    Recovery(Product, usize),
    Temperature(usize),
    /// `cos(a) ln(reflux) + sin(a) ln(top product)`, for the angle `a`: a coordinate along which to go through columns.
    /// Without a condenser it is the boilup instead of the reflux.
    Along(f64),
    /// How far a column is in the direction [`Cascade::onward`].
    Onward,
}

impl Goal {
    /// The same in `cascade`, where another free unknown came before all others and the top leaves another way.
    pub fn moved(self, cascade: &Cascade) -> Self {
        let of = |p: Product| {
            if p.decanted {
                cascade.top()
            } else {
                Product {
                    draw: p.draw.map(|k| k + 1),
                    ..p
                }
            }
        };
        match self {
            Goal::Flow(p) => Goal::Flow(of(p)),
            Goal::Purity(p, i) => Goal::Purity(of(p), i),
            Goal::Recovery(p, i) => Goal::Recovery(of(p), i),
            other => other,
        }
    }
}

/// The unknowns: amounts by stage and compound (mol/s), temperatures (K) and the free ones. A total condenser's vapour
/// is the first bubble of its liquid, not a flow.
#[derive(Debug, Clone)]
pub(super) struct State {
    pub l: Vec<f64>,
    pub v: Vec<f64>,
    pub t: Vec<f64>,
    pub free: Vec<f64>,
}

/// One phase leaving a stage. `h` is the partial molar enthalpies, `heat` the enthalpy flow (W), `cap` its slope with
/// temperature (W/K).
#[derive(Debug, Clone, Default)]
pub(super) struct Leaving {
    pub flow: f64,
    pub x: Vec<f64>,
    pub ln_phi: Vec<f64>,
    pub dt: Vec<f64>,
    pub dn: Vec<f64>,
    h: Vec<f64>,
    pub heat: f64,
    cap: f64,
    pub volume: f64,
    /// The other of two liquids.
    pub second: Option<Second>,
}

/// What a decanter lets out: the amounts, their slopes by the logarithms of the first stage's liquid and temperature,
/// row by row, the enthalpy they carry and its slopes.
#[derive(Debug, Clone, Default)]
pub(super) struct Decanted {
    pub out: Vec<f64>,
    by: Vec<f64>,
    pub heat: f64,
    heat_by: Vec<f64>,
    /// Whether there were two liquids to choose from.
    pub parted: bool,
}

#[derive(Debug, Clone, Default)]
pub(super) struct At {
    pub l: Leaving,
    pub v: Leaving,
    pub made: Option<Made>,
    apart: Option<Apart>,
    pub decanted: Option<Decanted>,
}

/// How far a specification's value is along a scale on which Newton's method goes straight, and its slopes by the
/// unknowns of a few stages and by the free ones.
struct Measured {
    value: f64,
    stages: Vec<(usize, Vec<f64>)>,
    free: Vec<f64>,
}

/// How far a state is from solving the equations.
struct Misses {
    /// Equation by equation, stage by stage, each on the scale its slopes are worked out in.
    rows: Vec<f64>,
    /// Their size with each compound counted by how much of it there is: what steps have to bring down.
    size: f64,
    /// The largest one that matters.
    worst: f64,
}

const STEPS: usize = 100;
/// Below this no balance is off by more than about this much of the stage's flow; one more step then takes it to
/// rounding.
const CLOSE: f64 = 1e-8;
/// The largest step, by [`Cascade::weight`], that counts as standing still.
const STILL: f64 = 1e-5;
const TINY: f64 = 1e-250;

pub(super) fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

impl Cascade<'_> {
    pub fn stages(&self) -> usize {
        self.p.len()
    }

    /// The same column on the way to being hard: at `part` 0 with `K` to the power `soft`, so that the compounds are
    /// alike and the profiles smooth, and with perfect stages; at 1 itself.
    pub fn softened(&self, soft: f64, part: f64) -> Self {
        Cascade {
            softness: soft.powf(1.0 - part),
            efficiency: self
                .efficiency
                .iter()
                .map(|e| 1.0 - part * (1.0 - e))
                .collect(),
            ..self.clone()
        }
    }

    pub fn compounds(&self) -> usize {
        self.used.len()
    }

    /// What a heat is measured against, W.
    pub fn heat_scale(&self) -> f64 {
        self.flow * 10.0 * R * 300.0
    }

    /// The share of a phase of a stage that goes on to the next.
    pub fn kept(&self, state: &State, stage: usize, phase: Phase) -> f64 {
        self.drawn(stage, phase)
            .map_or(1.0, |k| 1.0 - state.free[k])
    }

    pub fn drawn(&self, stage: usize, phase: Phase) -> Option<usize> {
        self.free
            .iter()
            .position(|f| *f == Free::Draw(stage, phase))
    }

    /// Mole fractions over all of the model's compounds.
    pub fn whole(&self, x: &[f64]) -> Vec<f64> {
        let mut all = vec![0.0; self.model.compounds().len()];
        self.used.iter().zip(x).for_each(|(&i, &x)| all[i] = x);
        all
    }

    /// The ideal-gas enthalpy of each used compound, J/mol.
    fn ideal(&self, t: f64, p: f64) -> Result<Vec<f64>> {
        let mut pure = vec![0.0; self.model.compounds().len()];
        self.used
            .iter()
            .map(|&i| {
                pure[i] = 1.0;
                let h = self.model.ideal_gas(t, p, &pure);
                pure[i] = 0.0;
                h.map(|h| h.0)
            })
            .collect()
    }

    fn phase(
        &self,
        t: f64,
        p: f64,
        amounts: &[f64],
        phase: Phase,
        props: &mut Props,
    ) -> Result<Leaving> {
        let flow: f64 = amounts.iter().sum();
        let x: Vec<f64> = amounts.iter().map(|a| a / flow).collect();
        let whole = self.whole(&x);
        self.model
            .props(t, p, &whole, phase, Want::Hessian, props)?;
        let pick = |all: &[f64]| self.used.iter().map(|&i| all[i]).collect::<Vec<f64>>();
        let n = whole.len();
        let mut out = Leaving {
            flow,
            ln_phi: pick(&props.ln_phi),
            dt: pick(&props.dt),
            dn: self
                .used
                .iter()
                .flat_map(|&i| self.used.iter().map(move |&j| (i, j)))
                .map(|(i, j)| props.dn[i * n + j])
                .collect(),
            volume: props.volume,
            x,
            ..Leaving::default()
        };
        // The slopes at `t` came with the Hessian: only the warmer state, for the heat capacity, is asked for anew.
        let enthalpies = |t: f64, dt: &[f64]| -> Result<Vec<f64>> {
            let mut h = self.ideal(t, p)?;
            for (h, &i) in h.iter_mut().zip(&self.used) {
                *h -= R * t * t * dt[i];
            }
            Ok(h)
        };
        out.h = enthalpies(t, &props.dt)?;
        let step = 1e-5 * t;
        self.model
            .props(t + step, p, &whole, phase, Want::Slopes, props)?;
        let warm = enthalpies(t + step, &props.dt)?;
        out.heat = dot(&out.h, amounts);
        out.cap = (dot(&warm, amounts) - out.heat) / step;
        Ok(out)
    }

    /// The liquid of a stage, as one or as two that share their fugacities; and the two by themselves, if so.
    fn liquid(
        &self,
        t: f64,
        p: f64,
        l: &[f64],
        like: Option<&Second>,
        props: &mut Props,
    ) -> Result<(Leaving, Option<[Leaving; 2]>)> {
        let second = if self.parts {
            self.second_liquid(t, p, l, like.map(|s| &s.l[..]), props)
        } else {
            None
        };
        let Some(second) = second else {
            return Ok((self.phase(t, p, l, Phase::Liquid, props)?, None));
        };
        let c = l.len();
        let first: Vec<f64> = l.iter().zip(&second.l).map(|(l, s)| l - s).collect();
        let a = self.phase(t, p, &first, Phase::Liquid, props)?;
        let b = self.phase(t, p, &second.l, Phase::Liquid, props)?;
        let flow: f64 = l.iter().sum();
        let x: Vec<f64> = l.iter().map(|l| l / flow).collect();
        let mut out = Leaving {
            flow,
            ln_phi: (0..c).map(|i| a.ln_phi[i] + (a.x[i] / x[i]).ln()).collect(),
            dt: a.dt.clone(),
            dn: vec![0.0; c * c],
            h: a.h.clone(),
            heat: a.heat + b.heat,
            cap: a.cap + b.cap,
            volume: (a.volume * a.flow + b.volume * b.flow) / flow,
            x,
            second: None,
        };
        // Follow the first liquid's fugacities as it gives to the second.
        for (i, own) in first.iter().enumerate() {
            for m in 0..c {
                let own = if i == m { 1.0 / own } else { 0.0 };
                let slope = (a.dn[i * c + m] - 1.0) / a.flow + own;
                out.dt[i] -= slope * second.by_t[m] / t;
                for (k, l) in l.iter().enumerate() {
                    let all = if m == k { *l } else { 0.0 };
                    out.dn[i * c + k] += slope * (all - second.by[m * c + k]);
                }
            }
            for k in 0..c {
                let own = if i == k { 1.0 } else { 0.0 };
                out.dn[i * c + k] = (out.dn[i * c + k] - own) / out.x[k] + 1.0;
            }
        }
        for m in 0..c {
            let more = b.h[m] - a.h[m];
            out.cap += more * second.by_t[m] / t;
            for (k, l) in l.iter().enumerate() {
                out.h[k] += more * second.by[m * c + k] / l;
            }
        }
        if self.counts < 1.0 {
            let one = self.phase(t, p, l, Phase::Liquid, props)?;
            let between = |to: &mut [f64], from: &[f64]| {
                to.iter_mut()
                    .zip(from)
                    .for_each(|(t, f)| *t = self.counts * *t + (1.0 - self.counts) * f);
            };
            between(&mut out.ln_phi, &one.ln_phi);
            between(&mut out.dt, &one.dt);
            between(&mut out.dn, &one.dn);
            between(&mut out.h, &one.h);
            between(std::slice::from_mut(&mut out.heat), &[one.heat]);
            between(std::slice::from_mut(&mut out.cap), &[one.cap]);
        }
        out.second = Some(second);
        Ok((out, Some([a, b])))
    }

    /// What a decanter lets out of `l`, as it leaves the condenser at `t`.
    fn decant(
        &self,
        of: Decanter,
        t: f64,
        l: &[f64],
        whole: &Leaving,
        two: Option<&[Leaving; 2]>,
    ) -> Decanted {
        let c = l.len();
        let w = c + 1;
        // Everything alike.
        let alike = (1.0 - of.part * f64::from(u8::from(two.is_some()))) * of.undivided;
        let mut out = Decanted {
            out: l.iter().map(|l| alike * l).collect(),
            by: vec![0.0; c * w],
            heat: alike * whole.heat,
            heat_by: (0..c).map(|k| alike * whole.h[k] * l[k]).collect(),
            parted: two.is_some(),
        };
        out.heat_by.push(alike * whole.cap * t);
        for (i, l) in l.iter().enumerate() {
            out.by[i * w + i] = alike * l;
        }
        let (Some([a, b]), Some(second)) = (two, &whole.second) else {
            return out;
        };
        let take = of.part * of.share;
        let is_b = b.x[of.rich] > a.x[of.rich];
        let one = if is_b { b } else { a };
        out.heat += take * one.heat;
        out.heat_by[c] += take * one.cap * t;
        for (i, l) in l.iter().enumerate() {
            out.out[i] += take * one.x[i] * one.flow;
            for k in 0..w {
                let to_b = if k < c {
                    second.by[i * c + k]
                } else {
                    second.by_t[i]
                };
                let own = if i == k { *l } else { 0.0 };
                let by = take * if is_b { to_b } else { own - to_b };
                out.by[i * w + k] += by;
                out.heat_by[k] += by * one.h[i];
            }
        }
        out
    }

    fn stage_at(
        &self,
        stage: usize,
        state: &State,
        before: Option<&At>,
        props: &mut Props,
    ) -> Result<At> {
        let c = self.compounds();
        let of = stage * c..(stage + 1) * c;
        let (t, p, l) = (state.t[stage], self.p[stage], &state.l[of.clone()]);
        let like = before.and_then(|b| b.l.second.as_ref());
        let (mut liquid, mut two) = self.liquid(t, p, l, like, props)?;
        let mut colder = t;
        if stage == 0 && self.subcooling > 0.0 {
            // A total condenser's liquid leaves colder than it boils.
            colder -= self.subcooling;
            let cold;
            (cold, two) = self.liquid(colder, p, l, like, props)?;
            (liquid.heat, liquid.cap) = (cold.heat, cold.cap);
            liquid.h.clone_from(&cold.h);
            liquid.second = cold.second;
        }
        let decanter = self.decanter.filter(|_| stage == 0);
        Ok(At {
            decanted: decanter.map(|d| {
                let mut out = self.decant(d, colder, l, &liquid, two.as_ref());
                // By the logarithm of the temperature it boils at.
                for row in out.by.chunks_exact_mut(c + 1).chain([&mut out.heat_by[..]]) {
                    row[c] *= t / colder;
                }
                out
            }),
            made: self.made(stage, t, l, props)?,
            apart: self.apart(stage, t, &liquid)?,
            v: self.phase(t, p, &state.v[of], Phase::Vapor, props)?,
            l: liquid,
        })
    }

    /// Every stage's phases at a state; `before` is how they were at one close by.
    pub fn at(&self, state: &State, before: Option<&[At]>) -> Result<Vec<At>> {
        let mut props = Props::default();
        (0..self.stages())
            .map(|j| self.stage_at(j, state, before.map(|b| &b[j]), &mut props))
            .collect()
    }

    /// The share of the vapour coming up to a stage that is each compound, and how much vapour that is.
    fn rising(&self, state: &State, stage: usize) -> (f64, Vec<f64>) {
        let c = self.compounds();
        let mut up = self.feed_vapor[stage * c..(stage + 1) * c].to_vec();
        if stage + 1 < self.stages() {
            let kept = self.kept(state, stage + 1, Phase::Vapor);
            let below = &state.v[(stage + 1) * c..(stage + 2) * c];
            up.iter_mut().zip(below).for_each(|(u, v)| *u += kept * v);
        }
        let sum: f64 = up.iter().sum();
        if sum > 0.0 {
            up.iter_mut().for_each(|u| *u /= sum);
        }
        (sum, up)
    }

    /// `yᵢ` that equilibrium and efficiency would give, as the share of it that comes from equilibrium and its whole.
    fn reached(&self, stage: usize, i: usize, at: &At, rising: &(f64, Vec<f64>)) -> (f64, f64) {
        let e = self.efficiency[stage];
        let k = (self.softness * (at.l.ln_phi[i] - at.v.ln_phi[i]))
            .clamp(-600.0, 600.0)
            .exp();
        if e == 1.0 || rising.0 <= 0.0 {
            return (1.0, k * at.l.x[i]);
        }
        let equilibrium = e * k * at.l.x[i];
        let y = equilibrium + (1.0 - e) * rising.1[i];
        (equilibrium / y, y)
    }

    /// What the energy balance of a stage lacks, W, without the free heats.
    pub fn heat_missing(&self, state: &State, at: &[At], j: usize) -> f64 {
        let mut sum = at[j].l.heat - self.heat[j];
        if !(j == 0 && self.total_condenser) {
            sum += at[j].v.heat;
        }
        if j > 0 {
            sum -= self.kept(state, j - 1, Phase::Liquid) * at[j - 1].l.heat;
            sum += at[j - 1].decanted.as_ref().map_or(0.0, |d| d.heat);
        }
        sum -= at[j].made.as_ref().map_or(0.0, |m| m.heat);
        if j + 1 < self.stages() {
            sum -= self.kept(state, j + 1, Phase::Vapor) * at[j + 1].v.heat;
        }
        sum
    }

    /// What the balance of each compound lacks on a stage, mol/s, before anything settles there.
    fn lacks(&self, state: &State, at: &[At], j: usize) -> Vec<f64> {
        let (n, c) = (self.stages(), self.compounds());
        let vapor = !(j == 0 && self.total_condenser);
        let mut out = self.feed[j * c..(j + 1) * c].to_vec();
        for (i, out) in out.iter_mut().enumerate() {
            if j > 0 {
                *out += self.kept(state, j - 1, Phase::Liquid) * state.l[(j - 1) * c + i];
                if let Some(d) = &at[j - 1].decanted {
                    *out -= d.out[i];
                }
            }
            if j + 1 < n {
                *out += self.kept(state, j + 1, Phase::Vapor) * state.v[(j + 1) * c + i];
            }
            if let Some(m) = &at[j].made {
                *out += m.made[i];
            }
            *out -= state.l[j * c + i] + if vapor { state.v[j * c + i] } else { 0.0 };
        }
        out
    }

    /// What settled on each stage where something does: mol/s of each reaction's pivot.
    pub fn settled(&self, state: &State, at: &[At], j: usize) -> Vec<f64> {
        let Some(settling) = self.reacting.as_ref().and_then(|r| r.settles(j)) else {
            return Vec::new();
        };
        let lacks = self.lacks(state, at, j);
        settling.pivots.iter().map(|&p| -lacks[p]).collect()
    }

    /// A reaction on its way from none at all to its equilibrium: what it lacks, and how much that
    /// answers to `ln Q` and to the extent.
    fn settling(&self, extent: f64, miss: f64) -> (f64, f64, f64) {
        let Some(r) = self.reacting.as_ref().filter(|r| r.part < 1.0) else {
            return (miss, 1.0, 0.0);
        };
        let scale = (1.0 - r.part) / (0.01 * self.flow);
        (r.part * miss - scale * extent, r.part, scale)
    }

    fn misses(&self, state: &State, at: &[At]) -> Misses {
        let (n, c) = (self.stages(), self.compounds());
        let mut out = Misses {
            rows: Vec::with_capacity(n * (2 * c + 1)),
            size: 0.0,
            worst: 0.0,
        };
        for (j, here) in at.iter().enumerate() {
            let mut add = |miss: f64, weight: f64, matters: bool| {
                out.size += (miss * weight).powi(2);
                if matters || !miss.is_finite() {
                    out.worst = out.worst.max(if miss.is_finite() {
                        miss.abs()
                    } else {
                        f64::INFINITY
                    });
                }
            };
            let vapor = !(j == 0 && self.total_condenser);
            let through = here.l.flow + if vapor { here.v.flow } else { 0.0 };
            let lacks = self.lacks(state, at, j);
            let settling = self.reacting.as_ref().and_then(|r| r.settles(j));
            let mut released = 0.0;
            for i in 0..c {
                let leaves = state.l[j * c + i] + if vapor { state.v[j * c + i] } else { 0.0 };
                out.rows.push(lacks[i] / leaves);
                let share = leaves / through;
                let Some(settling) = settling else {
                    add(lacks[i] / leaves, share, share > 1e-10);
                    continue;
                };
                if let Some(q) = settling.pivots.iter().position(|p| *p == i) {
                    released -= settling.heat[q] * lacks[i];
                    let apart = here.apart.as_ref().map_or(0.0, |a| a.miss[q]);
                    let (miss, ..) = self.settling(-lacks[i], apart);
                    add(miss, 1.0, true);
                } else {
                    let mut lacks_now = lacks[i];
                    for (q, &p) in settling.pivots.iter().enumerate() {
                        lacks_now -= settling.rows[q * c + i] * lacks[p];
                    }
                    let miss = lacks_now / leaves;
                    add(miss, share, share > 1e-10);
                }
            }
            let rising = self.rising(state, j);
            for i in 0..c {
                let (_, y) = self.reached(j, i, here, &rising);
                let share = here.v.x[i].max(here.l.x[i]);
                let miss = (here.v.x[i] / y).ln();
                out.rows.push(miss);
                add(miss, share.sqrt(), share > 1e-10);
            }
            let (miss, matters) = if vapor {
                let mut missing = released - self.heat_missing(state, at, j);
                for (f, value) in self.free.iter().zip(&state.free) {
                    if *f == Free::Heat(j) {
                        missing += value;
                    }
                }
                let miss = missing / self.heat_row(here, state.t[j]);
                match &self.held {
                    Some((part, t)) => {
                        (part * miss + (1.0 - part) * (t[j] / state.t[j]).ln(), true)
                    }
                    None => (miss, true),
                }
            } else {
                ((self.flow / here.v.flow).ln(), false)
            };
            out.rows.push(miss);
            add(miss, 1.0, matters);
        }
        out.size = out.size.sqrt();
        out
    }

    fn heat_row(&self, at: &At, t: f64) -> f64 {
        10.0 * R * t * (at.l.flow + at.v.flow)
    }

    /// The equations of stage `j`, linearised: its own unknowns, the vapour and temperature of the stage below, what is
    /// missing, and the free unknowns. The stage above has been eliminated already and is put in from `above`.
    #[allow(clippy::too_many_arguments)]
    fn stage(
        &self,
        state: &State,
        at: &[At],
        misses: &[f64],
        j: usize,
        inertia: f64,
        above: &[f64],
        width: usize,
        out: &mut Vec<f64>,
    ) {
        let (n, c) = (self.stages(), self.compounds());
        let m = 2 * c + 1;
        let w = m + width;
        let (below, rhs, free) = (m, m + c + 1, m + c + 2);
        out.clear();
        out.resize(m * w, 0.0);
        let here = &at[j];
        let (l, v) = (&state.l[j * c..(j + 1) * c], &state.v[j * c..(j + 1) * c]);
        let vapor = !(j == 0 && self.total_condenser);
        let t = state.t[j];
        let (from_above, from_below) = (
            if j > 0 {
                self.kept(state, j - 1, Phase::Liquid)
            } else {
                0.0
            },
            if j + 1 < n {
                self.kept(state, j + 1, Phase::Vapor)
            } else {
                0.0
            },
        );
        let drawn = |stage: Option<usize>, phase| {
            stage
                .and_then(|s| self.drawn(s, phase))
                .map(|k| (free + k, state.free[k]))
        };
        let taken = [
            drawn(j.checked_sub(1), Phase::Liquid),
            drawn(Some(j + 1), Phase::Vapor),
        ];
        // Take `factor` times unknown `row` of the stage above into the line.
        let put_in = |line: &mut [f64], row: usize, factor: f64| {
            let g = &above[row * width..(row + 1) * width];
            let (own, rest) = line.split_at_mut(m);
            for (a, g) in own[c..].iter_mut().zip(&g[..=c]) {
                *a -= factor * g;
            }
            for (a, g) in rest[c + 1..].iter_mut().zip(&g[c + 1..]) {
                *a -= factor * g;
            }
        };

        // Balances.
        for i in 0..c {
            let line = &mut out[i * w..(i + 1) * w];
            let leaves = l[i] + if vapor { v[i] } else { 0.0 };
            line[i] = l[i] / leaves;
            if vapor {
                line[c + i] = v[i] / leaves;
            }
            line[rhs] = misses[i];
            if inertia > 0.0 {
                let held = inertia * l[i] / leaves;
                line[i] += held;
                line[..c]
                    .iter_mut()
                    .zip(&here.l.x)
                    .for_each(|(a, x)| *a -= held * x);
            }
            if j > 0 {
                let down = state.l[(j - 1) * c + i] / leaves;
                if let Some((k, share)) = taken[0] {
                    line[k] += share * down;
                }
                put_in(line, i, -from_above * down);
            }
            if j + 1 < n {
                let up = state.v[(j + 1) * c + i] / leaves;
                line[below + i] = -from_below * up;
                if let Some((k, share)) = taken[1] {
                    line[k] += share * up;
                }
            }
            if let Some(made) = &here.made {
                let by = &made.by[i * (c + 1)..(i + 1) * (c + 1)];
                line[..c]
                    .iter_mut()
                    .zip(by)
                    .for_each(|(a, b)| *a -= b / leaves);
                line[2 * c] -= by[c] / leaves;
            }
            if let Some(d) = j.checked_sub(1).and_then(|j| at[j].decanted.as_ref()) {
                let by = &d.by[i * (c + 1)..(i + 1) * (c + 1)];
                for (k, b) in by.iter().enumerate() {
                    put_in(line, if k < c { k } else { 2 * c }, b / leaves);
                }
            }
        }

        // Equilibrium.
        let rising = self.rising(state, j);
        for i in 0..c {
            let line = &mut out[(c + i) * w..(c + i + 1) * w];
            let (part, _) = self.reached(j, i, here, &rising);
            let by_k = part * self.softness;
            for k in 0..c {
                line[k] = (part - by_k * here.l.dn[i * c + k]) * here.l.x[k];
                line[c + k] = (by_k * here.v.dn[i * c + k] - 1.0) * here.v.x[k];
            }
            line[i] -= part;
            line[c + i] += 1.0;
            line[2 * c] = -by_k * t * (here.l.dt[i] - here.v.dt[i]);
            line[rhs] = -misses[c + i];
            if part < 1.0 && j + 1 < n {
                // The vapour from below that came through unchanged.
                let up = &state.v[(j + 1) * c..(j + 2) * c];
                let (sum, y) = (rising.0, &rising.1);
                let scale = (1.0 - part) / sum;
                for k in 0..c {
                    line[below + k] = scale * from_below * up[k];
                }
                line[below + i] -= scale * from_below * up[i] / y[i];
                if let Some((k, share)) = taken[1] {
                    line[k] -= scale * share * (up.iter().sum::<f64>() - up[i] / y[i]);
                }
            }
        }

        // Energy; for a total condenser, whose heat is worked out afterwards, the size of its bubble.
        let (rows, line) = out.split_at_mut(2 * c * w);
        let line = &mut line[..w];
        line[rhs] = misses[2 * c];
        if vapor {
            let counts = self.held.as_ref().map_or(1.0, |h| h.0);
            let scale = counts / self.heat_row(here, t);
            for k in 0..c {
                line[k] = scale * here.l.h[k] * l[k];
                line[c + k] = scale * here.v.h[k] * v[k];
            }
            line[2 * c] = scale * t * (here.l.cap + here.v.cap) + 1.0 - counts;
            if let Some(made) = &here.made {
                line[..c]
                    .iter_mut()
                    .zip(&made.heat_by)
                    .for_each(|(a, b)| *a -= scale * b);
                line[2 * c] -= scale * made.heat_by[c];
            }
            if j > 0 {
                let up = &at[j - 1].l;
                let amounts = &state.l[(j - 1) * c..j * c];
                let let_out = |k: usize| at[j - 1].decanted.as_ref().map_or(0.0, |d| d.heat_by[k]);
                for (k, (h, amount)) in up.h.iter().zip(amounts).enumerate() {
                    put_in(line, k, scale * (let_out(k) - from_above * h * amount));
                }
                let cap = from_above * up.cap * state.t[j - 1];
                put_in(line, 2 * c, scale * (let_out(c) - cap));
                if let Some((k, share)) = taken[0] {
                    line[k] += scale * share * up.heat;
                }
            }
            if j + 1 < n {
                let down = &at[j + 1].v;
                for k in 0..c {
                    line[below + k] = -scale * from_below * down.h[k] * state.v[(j + 1) * c + k];
                }
                line[below + c] = -scale * from_below * down.cap * state.t[j + 1];
                if let Some((k, share)) = taken[1] {
                    line[k] += scale * share * down.heat;
                }
            }
            for (k, f) in self.free.iter().enumerate() {
                if *f == Free::Heat(j) {
                    line[free + k] = -scale * self.heat_scale();
                }
            }
            if let Some(settling) = self.reacting.as_ref().and_then(|r| r.settles(j)) {
                // The heat of what the pivots' balances lack; `misses` has it already.
                for (q, &pivot) in settling.pivots.iter().enumerate() {
                    let factor = scale * settling.heat[q] * (l[pivot] + v[pivot]);
                    let own = &rows[pivot * w..(pivot + 1) * w];
                    line.iter_mut().zip(own).for_each(|(a, b)| *a -= factor * b);
                    line[rhs] += factor * misses[pivot];
                }
            }
        } else {
            line[c..2 * c].copy_from_slice(&here.v.x);
        }

        // Where reactions settle, their pivots' balances go from the others, and equilibria take their place.
        let settling = self.reacting.as_ref().and_then(|r| r.settles(j));
        if let (Some(settling), Some(apart)) = (settling, &here.apart) {
            let leaves = |i: usize| l[i] + if vapor { v[i] } else { 0.0 };
            let pivots: Vec<Vec<f64>> = settling
                .pivots
                .iter()
                .map(|p| rows[p * w..(p + 1) * w].to_vec())
                .collect();
            for i in (0..c).filter(|i| !settling.pivots.contains(i)) {
                let line = &mut rows[i * w..(i + 1) * w];
                for (q, own) in pivots.iter().enumerate() {
                    let factor = settling.rows[q * c + i] * leaves(settling.pivots[q]) / leaves(i);
                    line.iter_mut().zip(own).for_each(|(a, b)| *a -= factor * b);
                }
            }
            for (q, &pivot) in settling.pivots.iter().enumerate() {
                let line = &mut rows[pivot * w..(pivot + 1) * w];
                let lacks = misses[pivot] * leaves(pivot);
                let (miss, by_q, by_extent) = self.settling(-lacks, apart.miss[q]);
                // The extent is minus what the balance lacks: its slopes are the balance's own.
                let factor = by_extent * leaves(pivot);
                line.iter_mut().for_each(|a| *a *= factor);
                line[rhs] += miss - factor * misses[pivot];
                let by = &apart.by[q * (c + 1)..(q + 1) * (c + 1)];
                line[..c]
                    .iter_mut()
                    .zip(by)
                    .for_each(|(a, b)| *a += by_q * b);
                line[2 * c] += by_q * by[c];
            }
        }
    }

    /// The direction from one state to another, for [`Goal::Onward`]: each amount counts by its share of its phase, so
    /// that the distance is about how far amounts have changed, in their logarithms.
    pub fn direction(&self, from: &State, to: &State) -> Vec<f64> {
        let c = self.compounds();
        let mut out = Vec::with_capacity(2 * from.l.len());
        let mut size = 0.0;
        for (a, b) in [(&from.l, &to.l), (&from.v, &to.v)] {
            for (a, b) in a.chunks_exact(c).zip(b.chunks_exact(c)) {
                let (all_a, all_b): (f64, f64) = (a.iter().sum(), b.iter().sum());
                for (a, b) in a.iter().zip(b) {
                    let share = 0.5 * (a / all_a + b / all_b);
                    let by = (b / a).ln();
                    size += share * by * by;
                    out.push(share * by);
                }
            }
        }
        let size = (size * 2.0 * self.stages() as f64).sqrt();
        out.iter_mut().for_each(|w| *w /= size.max(1e-300));
        out
    }

    /// The ratio that tells how much goes round inside: the reflux, or without a condenser the boilup.
    pub fn inner(&self) -> Goal {
        let condenser = self.total_condenser || self.free.contains(&Free::Heat(0));
        if condenser {
            Goal::Reflux
        } else {
            Goal::Boilup
        }
    }

    /// What leaves the top, by whichever way it does.
    pub fn top(&self) -> Product {
        let draw = if self.total_condenser {
            self.drawn(0, Phase::Liquid)
        } else {
            None
        };
        Product {
            stage: 0,
            phase: if self.total_condenser {
                Phase::Liquid
            } else {
                Phase::Vapor
            },
            draw,
            decanted: self.decanter.is_some(),
        }
    }

    pub fn bottom(&self) -> Product {
        self.end(Phase::Liquid)
    }

    /// All of a phase of the last stage.
    fn end(&self, phase: Phase) -> Product {
        Product {
            stage: self.stages() - 1,
            phase,
            draw: None,
            decanted: false,
        }
    }

    /// The product that free unknown `k` takes, if it is a draw.
    pub fn side(&self, k: usize) -> Option<Product> {
        let Free::Draw(stage, phase) = self.free[k] else {
            return None;
        };
        Some(Product {
            stage,
            phase,
            draw: Some(k),
            decanted: false,
        })
    }

    /// Every way out.
    fn products(&self) -> Vec<Product> {
        let top = self.top();
        let sides = (0..self.free.len()).filter_map(|k| self.side(k));
        let mut all = vec![self.bottom(), top];
        all.extend(sides.filter(|p| *p != top));
        all
    }

    /// The amounts in the phase a product is taken from, or in all of what is decanted.
    pub fn amounts<'s>(&self, state: &'s State, at: &'s [At], of: &Product) -> &'s [f64] {
        let c = self.compounds();
        if let (true, Some(d)) = (of.decanted, &at[0].decanted) {
            return &d.out;
        }
        let all = match of.phase {
            Phase::Liquid => &state.l,
            Phase::Vapor => &state.v,
        };
        &all[of.stage * c..(of.stage + 1) * c]
    }

    /// Where a specified value lies on the scale of [`Measured`]: logarithms for what is positive, so that a purity of
    /// 0.99999 and one of 0.9 are equally easy to approach.
    pub fn scale(&self, goal: &Goal, value: f64) -> f64 {
        match goal {
            Goal::Purity(..) | Goal::Recovery(..) => (value / (1.0 - value)).ln(),
            Goal::Heat(_) => value / self.heat_scale(),
            Goal::Along(_) | Goal::Onward => value,
            _ => value.ln(),
        }
    }

    pub fn unscale(&self, goal: &Goal, scaled: f64) -> f64 {
        match goal {
            Goal::Purity(..) | Goal::Recovery(..) => 1.0 / (1.0 + (-scaled).exp()),
            Goal::Heat(_) => scaled * self.heat_scale(),
            Goal::Along(_) | Goal::Onward => scaled,
            _ => scaled.exp(),
        }
    }

    pub fn value(&self, goal: &Goal, state: &State, at: &[At]) -> f64 {
        self.measure(goal, state, at).value
    }

    fn measure(&self, goal: &Goal, state: &State, at: &[At]) -> Measured {
        let c = self.compounds();
        let m = 2 * c + 1;
        let mut out = Measured {
            value: 0.0,
            stages: Vec::new(),
            free: vec![0.0; self.free.len()],
        };
        // Add `sign ln Σ` over products of the amounts of the compounds that count.
        let mut ln_sum = |of: &[(Product, f64, f64)], counts: &dyn Fn(usize) -> bool, sign: f64| {
            let amount = |p: &Product| -> f64 {
                let all = self.amounts(state, at, p);
                (0..c).filter(|i| counts(*i)).map(|i| all[i]).sum()
            };
            let sum: f64 = of.iter().map(|(p, share, _)| share * amount(p)).sum();
            out.value += sign * sum.max(TINY).ln();
            for (p, share, d_share) in of {
                let mut row = vec![0.0; m];
                let shift = if p.phase == Phase::Liquid { 0 } else { c };
                for (i, a) in self.amounts(state, at, p).iter().enumerate() {
                    if !counts(i) {
                        continue;
                    }
                    if let (true, Some(d)) = (p.decanted, &at[0].decanted) {
                        let by = &d.by[i * (c + 1)..(i + 1) * (c + 1)];
                        for (k, b) in by.iter().enumerate() {
                            row[if k < c { k } else { 2 * c }] += sign * share * b / sum;
                        }
                    } else {
                        row[shift + i] = sign * share * a / sum;
                    }
                }
                out.stages.push((p.stage, row));
                if let Some(k) = p.draw {
                    out.free[k] += sign * d_share * state.free[k] * amount(p) / sum;
                }
            }
        };
        let taken = |p: &Product| (*p, p.draw.map_or(1.0, |k| state.free[k]), 1.0);
        match goal {
            Goal::Flow(p) => ln_sum(&[taken(p)], &|_| true, 1.0),
            Goal::Purity(p, i) => {
                ln_sum(&[taken(p)], &|k| k == *i, 1.0);
                ln_sum(&[taken(p)], &|k| k != *i, -1.0);
            }
            Goal::Recovery(p, i) => {
                let others: Vec<_> = self
                    .products()
                    .iter()
                    .filter(|q| *q != p)
                    .map(taken)
                    .collect();
                ln_sum(&[taken(p)], &|k| k == *i, 1.0);
                ln_sum(&others, &|k| k == *i, -1.0);
            }
            Goal::Reflux => {
                let top = self.top();
                let liquid = Product {
                    stage: 0,
                    phase: Phase::Liquid,
                    draw: self.drawn(0, Phase::Liquid),
                    decanted: false,
                };
                let kept = self.kept(state, 0, Phase::Liquid);
                if top.decanted {
                    // All of the liquid but what is let out.
                    ln_sum(&[(liquid, 1.0, 0.0), (top, -1.0, 0.0)], &|_| true, 1.0);
                } else {
                    ln_sum(&[(liquid, kept, -1.0)], &|_| true, 1.0);
                }
                let mut out = vec![taken(&top)];
                if liquid.draw.is_some() && liquid != top {
                    out.push(taken(&liquid));
                }
                ln_sum(&out, &|_| true, -1.0);
            }
            Goal::Boilup => {
                ln_sum(&[taken(&self.end(Phase::Vapor))], &|_| true, 1.0);
                ln_sum(&[taken(&self.end(Phase::Liquid))], &|_| true, -1.0);
            }
            Goal::Temperature(stage) => {
                let mut row = vec![0.0; m];
                row[2 * c] = 1.0;
                out.value = state.t[*stage].ln();
                out.stages.push((*stage, row));
            }
            Goal::Onward => {
                let weights = self.onward.as_deref().unwrap_or_default();
                let (liquid, vapor) = weights.split_at(state.l.len().min(weights.len()));
                for (weights, amounts) in [(liquid, &state.l), (vapor, &state.v)] {
                    let each = weights.iter().zip(amounts);
                    out.value += each.map(|(w, x)| w * x.ln()).sum::<f64>();
                }
                let pairs = liquid.chunks_exact(c).zip(vapor.chunks_exact(c));
                for (stage, (l, v)) in pairs.enumerate() {
                    out.stages.push((stage, [l, v, &[0.0]].concat()));
                }
            }
            Goal::Along(angle) => {
                let parts = [
                    (angle.cos(), self.inner()),
                    (angle.sin(), Goal::Flow(self.top())),
                ];
                for (share, goal) in parts {
                    let part = self.measure(&goal, state, at);
                    out.value += share * part.value;
                    for (stage, mut row) in part.stages {
                        row.iter_mut().for_each(|x| *x *= share);
                        out.stages.push((stage, row));
                    }
                    out.free
                        .iter_mut()
                        .zip(part.free)
                        .for_each(|(x, by)| *x += share * by);
                }
            }
            Goal::Heat(stage) => {
                let scale = 1.0 / self.heat_scale();
                if let Some(k) = self.free.iter().position(|f| *f == Free::Heat(*stage)) {
                    out.value = state.free[k] * scale;
                    out.free[k] = 1.0;
                } else {
                    // A total condenser: what its energy balance leaves over.
                    out.value = self.heat_missing(state, at, 0) * scale;
                    let kept = self.kept(state, 1, Phase::Vapor);
                    let (l, v) = (&at[0].l, &at[1].v);
                    let mut top = vec![0.0; m];
                    let mut next = vec![0.0; m];
                    for i in 0..c {
                        top[i] = scale * l.h[i] * state.l[i];
                        next[c + i] = -scale * kept * v.h[i] * state.v[c + i];
                    }
                    top[2 * c] = scale * l.cap * state.t[0];
                    next[2 * c] = -scale * kept * v.cap * state.t[1];
                    out.stages.extend([(0, top), (1, next)]);
                    if let Some(k) = self.drawn(1, Phase::Vapor) {
                        out.free[k] = scale * state.free[k] * v.heat;
                    }
                }
            }
        }
        out
    }

    /// The step to where the linearised equations hold: for every stage the relative change of each amount and of the
    /// temperature, then the free unknowns' (heats by [`Cascade::heat_scale`]). `None` when the equations are singular.
    fn step(
        &self,
        state: &State,
        at: &[At],
        misses: &[f64],
        specs: &[(Measured, f64)],
        inertia: f64,
    ) -> Option<Vec<f64>> {
        let (n, c, f) = (self.stages(), self.compounds(), self.free.len());
        let m = 2 * c + 1;
        // What is kept of an eliminated stage: its unknowns by the vapour and temperature below, the constant, and by
        // the free unknowns.
        let width = c + 2 + f;
        let mut kept = vec![0.0; n * m * width];
        let mut block = Vec::new();
        for j in 0..n {
            let (done, rest) = kept.split_at_mut(j * m * width);
            let above = &done[j.saturating_sub(1) * m * width..];
            self.stage(
                state,
                at,
                &misses[j * m..(j + 1) * m],
                j,
                inertia,
                above,
                width,
                &mut block,
            );
            if !eliminate(&mut block, m, m + width) {
                return None;
            }
            for (to, from) in rest
                .chunks_exact_mut(width)
                .zip(block.chunks_exact(m + width))
            {
                to.copy_from_slice(&from[m..]);
            }
        }
        // Back up: column 0 is the constant, the others by the free unknowns.
        let mut found = vec![0.0; n * m * (1 + f)];
        for j in (0..n).rev() {
            let (here, below) = found[j * m * (1 + f)..].split_at_mut(m * (1 + f));
            for (row, g) in kept[j * m * width..(j + 1) * m * width]
                .chunks_exact(width)
                .enumerate()
            {
                let line = &mut here[row * (1 + f)..(row + 1) * (1 + f)];
                for (k, x) in line.iter_mut().enumerate() {
                    *x = if k == 0 { g[c + 1] } else { -g[c + 1 + k] };
                }
                if !below.is_empty() {
                    for (g, next) in g[..=c].iter().zip(below[c * (1 + f)..].chunks_exact(1 + f)) {
                        line.iter_mut().zip(next).for_each(|(x, u)| *x -= g * u);
                    }
                }
            }
        }
        let mut free = vec![0.0; f];
        if f > 0 {
            let mut a = vec![0.0; f * f];
            for (r, (spec, target)) in specs.iter().enumerate() {
                free[r] = target - spec.value;
                a[r * f..(r + 1) * f].copy_from_slice(&spec.free);
                for (stage, row) in &spec.stages {
                    let block = &found[stage * m * (1 + f)..(stage + 1) * m * (1 + f)];
                    for (g, line) in row.iter().zip(block.chunks_exact(1 + f)) {
                        free[r] -= g * line[0];
                        for k in 0..f {
                            a[r * f + k] += g * line[1 + k];
                        }
                    }
                }
            }
            if !numeric::solve(&mut a, &mut free) {
                return None;
            }
        }
        let mut step: Vec<f64> = found
            .chunks_exact(1 + f)
            .map(|line| line[0] + dot(&line[1..], &free))
            .collect();
        step.extend(free);
        step.iter().all(|s| s.is_finite()).then_some(step)
    }

    /// The largest part of `step` worth taking at once.
    fn most(&self, state: &State, step: &[f64]) -> f64 {
        let c = self.compounds();
        let m = 2 * c + 1;
        let mut part = 1.0f64;
        for (j, u) in step.chunks_exact(m).take(self.stages()).enumerate() {
            part = part.min(0.12 / u[2 * c].abs());
            for (amounts, u) in [(&state.l, &u[..c]), (&state.v, &u[c..2 * c])] {
                let amounts = &amounts[j * c..(j + 1) * c];
                let total = dot(amounts, u) / amounts.iter().sum::<f64>();
                part = part.min(if total < 0.0 {
                    -0.8 / total
                } else {
                    4.0 / total
                });
            }
        }
        part
    }

    /// The largest change in a step, each compound's counted by its share of the phase.
    fn weight(&self, at: &[At], step: &[f64]) -> f64 {
        let c = self.compounds();
        let m = 2 * c + 1;
        step.chunks_exact(m).zip(at).fold(0.0, |most, (u, at)| {
            let shares = at.l.x.iter().chain(&at.v.x);
            let of = |m: f64, (u, x): (&f64, &f64)| m.max((u * x).abs());
            most.max(u.iter().zip(shares).fold(u[2 * c].abs(), of))
        })
    }

    fn moved(&self, state: &State, step: &[f64], part: f64) -> State {
        let c = self.compounds();
        let m = 2 * c + 1;
        // Straight, except that nothing may reach zero.
        let grown = |x: f64, u: f64| {
            let u = part * u;
            (x * if u > -0.5 {
                1.0 + u
            } else {
                0.5 * (1.0 + 2.0 * u).exp()
            })
            .max(TINY)
        };
        let mut out = state.clone();
        for (j, u) in step.chunks_exact(m).take(self.stages()).enumerate() {
            for i in 0..c {
                out.l[j * c + i] = grown(out.l[j * c + i], u[i]);
                out.v[j * c + i] = grown(out.v[j * c + i], u[c + i]);
            }
            out.t[j] /= 1.0 - part * u[2 * c];
        }
        for ((x, f), u) in out
            .free
            .iter_mut()
            .zip(&self.free)
            .zip(&step[self.stages() * m..])
        {
            match f {
                Free::Heat(_) => *x += part * u * self.heat_scale(),
                Free::Draw(..) => {
                    let next = grown(*x, *u);
                    *x = if next < 1.0 { next } else { 0.5 * (1.0 + *x) };
                }
            }
        }
        out
    }

    /// Solve the column from `state` with every goal at its place on its scale. On failure, how far off it stayed.
    ///
    /// Where a step is useless the balances get inertia: liquid that resists changing its composition, as in a column
    /// that is followed through time. It is raised until steps work again and fades as they do.
    pub fn newton(&self, state: State, specs: &[(Goal, f64)]) -> Result<Solved> {
        self.newton_within(STEPS, state, specs)
    }

    /// The same in no more than `most` steps, where there are many columns to try and those that take long mostly don't
    /// get there.
    pub fn newton_within(
        &self,
        most: usize,
        mut state: State,
        specs: &[(Goal, f64)],
    ) -> Result<Solved> {
        let measured = |state: &State, at: &[At]| -> Vec<(Measured, f64)> {
            specs
                .iter()
                .map(|(goal, target)| (self.measure(goal, state, at), *target))
                .collect()
        };
        let sized = |state: &State, at: &[At]| {
            let mut misses = self.misses(state, at);
            let specs = measured(state, at);
            for (spec, target) in &specs {
                let miss = (spec.value - target).abs();
                misses.size = misses.size.hypot(miss);
                misses.worst = misses.worst.max(miss);
            }
            (misses, specs)
        };
        let mut at = self.at(&state, None)?;
        let (mut misses, mut goals) = sized(&state, &at);
        let failed = |size: f64| Error::no_convergence("the column", size);
        let mut inertia = 0.0;
        for steps in 1..=most {
            let step = self.step(&state, &at, &misses.rows, &goals, inertia);
            let part = step.as_ref().map_or(0.0, |s| self.most(&state, s));
            // Where a sharp front stands decides almost nothing, so the balances alone don't tell that it stands
            // right: the step has to be small as well.
            let last = misses.worst < CLOSE
                && inertia == 0.0
                && step.as_ref().is_some_and(|s| self.weight(&at, s) < STILL);
            let mut taken = None;
            if let Some(step) = step
                && part > if inertia > 0.0 { 0.4 } else { 0.2 }
            {
                let next = self.moved(&state, &step, part);
                if let Ok(there) = self.at(&next, Some(&at)) {
                    let (m, g) = sized(&next, &there);
                    let limit = if inertia > 0.0 {
                        2.0 * misses.size + 0.1
                    } else {
                        ((1.0 - 0.1 * part) * misses.size).max(0.05)
                    };
                    if last || m.size < limit {
                        taken = Some((next, there, m, g));
                    }
                }
            }
            let Some((next, there, m, g)) = taken else {
                if last || inertia > 1e4 {
                    break;
                }
                inertia = if inertia == 0.0 { 0.01 } else { 4.0 * inertia };
                continue;
            };
            if last {
                if m.worst < CLOSE {
                    return Ok(Solved {
                        state: next,
                        at: there,
                        steps,
                    });
                }
                return Err(failed(m.worst));
            }
            inertia = if inertia < 5e-5 { 0.0 } else { 0.2 * inertia };
            (state, at, misses, goals) = (next, there, m, g);
        }
        Err(failed(misses.worst))
    }
}

/// Solve for the first `m` columns of the `m` rows of `a`, each `w` long; the rest of each row becomes the solution.
fn eliminate(a: &mut [f64], m: usize, w: usize) -> bool {
    for k in 0..m {
        let pivot = (k..m).fold(k, |best, i| {
            if a[i * w + k].abs() > a[best * w + k].abs() {
                i
            } else {
                best
            }
        });
        let top = a[pivot * w + k];
        if top == 0.0 || !top.is_finite() {
            return false;
        }
        let (upper, lower) = a.split_at_mut((k + 1) * w);
        let row = &mut upper[k * w + k..];
        if pivot != k {
            row.swap_with_slice(&mut lower[(pivot - k - 1) * w + k..(pivot - k) * w]);
        }
        row.iter_mut().for_each(|x| *x /= top);
        for line in lower.chunks_exact_mut(w) {
            let f = line[k];
            if f != 0.0 {
                line[k + 1..]
                    .iter_mut()
                    .zip(&row[1..])
                    .for_each(|(x, u)| *x -= f * u);
            }
        }
    }
    for k in (1..m).rev() {
        let (upper, lower) = a.split_at_mut(k * w);
        let row = &lower[m..w];
        for line in upper.chunks_exact_mut(w) {
            let f = line[k];
            if f != 0.0 {
                line[m..].iter_mut().zip(row).for_each(|(x, u)| *x -= f * u);
            }
        }
    }
    true
}
