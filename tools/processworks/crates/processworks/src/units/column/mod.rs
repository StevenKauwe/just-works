//! `column`: distillation, absorption and stripping, stage by stage.

mod liquids;
mod path;
mod reacting;
mod solve;
mod start;

use super::{Outcome, Ports, Stream, Unit, find, settings};
use crate::models::{Phase, Want};
use crate::quantity::{MolarFlow, Power, Pressure, Temperature, TemperatureStep, Volume};
use crate::reactions::{Chemistry, EquilibriumSettings, KineticSettings, Kinetics};
use crate::{Equilibrium, Error, Kind, Model, PhaseAt, Props, Result, flash};
use path::Solved;
use reacting::{Reacting, Settling};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use solve::{At, Cascade, Decanter, Free, Goal, Product, State};

/// A column of equilibrium stages.
///
/// Stages count from 1 at the top; a condenser is stage 1 and a reboiler the last. Inlets are the feeds in the order of
/// `feeds`; outlets are the distillate, the bottoms, then the side draws in the order of `draws`. The distillate is
/// boiling (or subcooled) liquid from a total condenser, and vapour from a partial one or from the top of a column
/// without one. A partial condenser that also gives a liquid distillate is one with a liquid draw from stage 1.
///
/// `specs` holds one specification for each of condenser and reboiler the column has. A feed enters at the enthalpy it
/// arrives with; its pressure is taken to be let down or raised to the stage's without heat or work.
///
/// A liquid that parts in two on a stage is two liquids there, in equilibrium with one vapour; a side draw of it takes
/// both alike. With a `decanter`, a total condenser gives one of its two liquids as distillate and returns the other.
///
/// Some specs have more than one answer: a condenser's duty, say, can be a lot of distillate at a little reflux or the
/// other way round. The same column with the same feeds always gives the same one, whatever was solved before it, and
/// it reports the reflux and the distillate that tell which. `near` picks another.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Column {
    pub stages: usize,
    /// The stage each feed goes to.
    pub feeds: Vec<usize>,
    /// Let the vapour in a feed go up to the stage above its own.
    #[serde(default)]
    pub split_feeds: bool,
    /// Pressure on stage 1, and on the last if it is higher; even steps in between.
    pub pressure: Pressure,
    pub bottom_pressure: Option<Pressure>,
    #[serde(default)]
    pub condenser: Condenser,
    #[serde(default = "yes")]
    pub reboiler: bool,
    /// How far a total condenser cools the liquid below its bubble point.
    pub subcooling: Option<TemperatureStep>,
    /// Murphree's efficiency by the vapour, 0 to 1, of every stage but condenser and reboiler. What it is measured from
    /// is all the vapour that comes to the stage, a feed's included.
    #[serde(default = "one")]
    pub efficiency: f64,
    #[serde(default)]
    pub draws: Vec<Draw>,
    /// Heat put into stages from outside.
    #[serde(default)]
    pub heaters: Vec<Heater>,
    #[serde(default)]
    pub specs: Vec<Spec>,
    pub decanter: Option<DecanterSettings>,
    pub reactive: Option<Reactive>,
    /// Where to look for the answer first, when there are several.
    pub near: Option<Near>,
}

/// A decanter under a total condenser. It takes the place of the condenser's specification.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct DecanterSettings {
    /// The distillate is the liquid with the higher mole fraction of this compound.
    pub takes: String,
    /// How much of that liquid is taken; the rest goes back with the other one.
    #[serde(default = "one")]
    pub share: f64,
}

/// Stages with a reaction in their liquid.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Reactive {
    /// The first and the last of them.
    pub stages: [usize; 2],
    /// What the kinetics' rates count on each stage: the liquid it holds, or its bed of catalyst.
    pub volume_per_stage: Option<Volume>,
    #[serde(default)]
    pub kinetics: Vec<KineticSettings>,
    /// Reactions that are at equilibrium on each of these stages.
    #[serde(default)]
    pub equilibria: Vec<EquilibriumSettings>,
}

/// A column near the wanted answer: what it takes off at the top, and if it has both condenser and reboiler its reflux
/// ratio too.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Near {
    pub reflux_ratio: Option<f64>,
    pub distillate: Option<MolarFlow>,
}

/// The reactions of a [`Reactive`] section, ready for use.
#[derive(Default)]
struct Chemicals {
    kinetics: Vec<Kinetics>,
    chemistry: Option<Chemistry>,
}

impl Reactive {
    fn chemicals(&self, model: &dyn Model) -> Result<Chemicals> {
        Ok(Chemicals {
            kinetics: self
                .kinetics
                .iter()
                .map(|k| Kinetics::new(model, k))
                .collect::<Result<_>>()?,
            chemistry: if self.equilibria.is_empty() {
                None
            } else {
                Some(Chemistry::of(model, &self.equilibria)?)
            },
        })
    }

    fn check(&self, model: &dyn Model, stages: usize) -> Result<()> {
        let [first, last] = self.stages;
        if first < 1 || last < first || last > stages {
            return Err(Error::input(format!(
                "reactions on stages {first} to {last} of a column with stages 1 to {stages}"
            )));
        }
        let ready = self.chemicals(model)?;
        if ready.kinetics.is_empty() && ready.chemistry.is_none() {
            return Err(Error::input("reactive stages need kinetics or equilibria"));
        }
        match self.volume_per_stage {
            Some(v) if ready.kinetics.is_empty() => {
                return Err(Error::input(format!(
                    "a volume of {} m³ for reactions at equilibrium: only kinetics need one",
                    v.0
                )));
            }
            Some(v) => between("a volume per stage", v.0, 0.0, f64::INFINITY)?,
            None if ready.kinetics.is_empty() => {}
            None => return Err(Error::input("kinetics need a volume-per-stage")),
        }
        if ready.kinetics.iter().any(Kinetics::in_vapor) {
            return Err(Error::input(
                "a reaction in the vapour: a column's reactions are in its liquid",
            ));
        }
        Ok(())
    }
}

fn yes() -> bool {
    true
}

fn one() -> f64 {
    1.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Condenser {
    #[default]
    Total,
    Partial,
    None,
}

/// A side draw.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Draw {
    pub stage: usize,
    pub phase: DrawPhase,
    pub flow: MolarFlow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DrawPhase {
    Vapor,
    Liquid,
}

/// Heat put into one stage; negative takes it out.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Heater {
    pub stage: usize,
    pub duty: Power,
}

/// What the column has to do.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Spec {
    /// Liquid returned from the condenser by everything taken from it, mol/mol.
    RefluxRatio(f64),
    /// Vapour from the reboiler by bottoms, mol/mol.
    BoilupRatio(f64),
    Distillate(MolarFlow),
    Bottoms(MolarFlow),
    /// Distillate as a share of all the feeds, mol/mol: goes on making sense when the feeds change.
    DistillateShare(f64),
    /// Heat put into the condenser: negative.
    CondenserDuty(Power),
    ReboilerDuty(Power),
    /// Mole fraction of a compound in a product.
    Purity(InProduct),
    /// How much of a compound's feed leaves in a product, 0 to 1.
    Recovery(InProduct),
    Temperature {
        stage: usize,
        value: Temperature,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct InProduct {
    pub compound: String,
    #[serde(rename = "in")]
    pub product: Which,
    pub value: f64,
}

/// A product of the column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Which {
    Distillate,
    Bottoms,
    /// A side draw, counted from 1.
    Draw(usize),
}

fn between(what: &str, value: f64, low: f64, high: f64) -> Result<()> {
    if value > low && value < high {
        Ok(())
    } else if high.is_finite() {
        Err(Error::input(format!(
            "{what} of {value}: it must lie between {low} and {high}"
        )))
    } else {
        Err(Error::input(format!(
            "{what} of {value}: it must be more than {low}"
        )))
    }
}

/// `x` moles in a unit a person reads easily.
fn flow_text(x: f64) -> String {
    format!("{x:.6} mol/s")
}

impl Column {
    /// Check everything that can be checked without the feeds.
    pub fn check(&self, model: &dyn Model) -> Result<()> {
        let n = self.stages;
        if !(2..=1000).contains(&n) {
            return Err(Error::input(format!("{n} stages: a column has 2 to 1000")));
        }
        let on = |what: &str, stage: usize| {
            if (1..=n).contains(&stage) {
                Ok(())
            } else {
                Err(Error::input(format!(
                    "{what} stage {stage} of a column with stages 1 to {n}"
                )))
            }
        };
        if self.feeds.is_empty() {
            return Err(Error::input("a column needs at least one feed"));
        }
        for &stage in &self.feeds {
            on("a feed to", stage)?;
        }
        let top = self.pressure.0;
        let bottom = self.bottom_pressure.map_or(top, |p| p.0);
        between("a pressure", top, 0.0, f64::INFINITY)?;
        if !(bottom >= top && bottom.is_finite()) {
            return Err(Error::input(format!(
                "a pressure of {bottom} Pa at the bottom, less than the {top} Pa at the top"
            )));
        }
        if !(self.efficiency > 0.0 && self.efficiency <= 1.0) {
            return Err(Error::input(format!(
                "an efficiency of {}: it must be more than 0, up to 1",
                self.efficiency
            )));
        }
        if let Some(step) = self.subcooling {
            if !(step.0 >= 0.0 && step.0.is_finite()) {
                return Err(Error::input(format!("a subcooling of {} K", step.0)));
            }
            if self.condenser != Condenser::Total {
                return Err(Error::input("only a total condenser subcools"));
            }
        }
        for (k, draw) in self.draws.iter().enumerate() {
            on("a draw from", draw.stage)?;
            between("a side draw", draw.flow.0, 0.0, f64::INFINITY)?;
            let same = |d: &Draw| d.stage == draw.stage && d.phase == draw.phase;
            if self.draws[..k].iter().any(same) {
                return Err(Error::input(format!(
                    "two draws of the same phase from stage {}: make them one and split it",
                    draw.stage
                )));
            }
            let product = match draw.phase {
                DrawPhase::Liquid if draw.stage == n => {
                    Some("the liquid of the last stage is the bottoms")
                }
                DrawPhase::Vapor if draw.stage == 1 => {
                    Some("the vapour of stage 1 is the distillate")
                }
                DrawPhase::Liquid if draw.stage == 1 && self.condenser == Condenser::Total => {
                    Some("the liquid of a total condenser is the distillate")
                }
                _ => None,
            };
            if let Some(why) = product {
                return Err(Error::input(format!("no side draw there: {why}")));
            }
        }
        for heater in &self.heaters {
            on("a heater on", heater.stage)?;
            if !heater.duty.0.is_finite() {
                return Err(Error::input(format!("a heater of {} W", heater.duty.0)));
            }
            if (heater.stage == 1 && self.condenser != Condenser::None)
                || (heater.stage == n && self.reboiler)
            {
                return Err(Error::input(format!(
                    "a heater on stage {}, whose heat is the condenser's or reboiler's already",
                    heater.stage
                )));
            }
        }
        let own = self.condenser != Condenser::None && self.decanter.is_none();
        let want = usize::from(own) + usize::from(self.reboiler);
        if self.specs.len() != want {
            return Err(Error::input(format!(
                "{} specifications: this column needs {want}, one each for a condenser (without a decanter) and a reboiler",
                self.specs.len()
            )));
        }
        if let Some(decanter) = &self.decanter {
            find(model, &decanter.takes)?;
            if self.condenser != Condenser::Total {
                return Err(Error::input("a decanter needs a total condenser"));
            }
            if !(decanter.share > 0.0 && decanter.share <= 1.0) {
                return Err(Error::input(format!(
                    "a decanter that takes a share of {}: it must be more than 0, up to 1",
                    decanter.share
                )));
            }
            if !model.splits_liquids() {
                return Err(Error::input(
                    "a decanter, and a model in which liquids never part",
                ));
            }
        }
        if let Some(reactive) = &self.reactive {
            reactive.check(model, n)?;
        }
        if let Some(near) = &self.near {
            if self.decanter.is_some() {
                return Err(Error::input("near doesn't go with a decanter"));
            }
            let asks = [
                ("reflux-ratio", near.reflux_ratio, own && self.reboiler),
                (
                    "distillate",
                    near.distillate.map(|f| f.0),
                    own || self.reboiler,
                ),
            ];
            for (what, value, can) in asks {
                match value {
                    Some(value) if can => between(what, value, 0.0, f64::INFINITY)?,
                    None if !can => {}
                    Some(_) => {
                        return Err(Error::input(format!(
                            "near a {what} that this column isn't free to choose"
                        )));
                    }
                    None => return Err(Error::input(format!("near needs a {what} too"))),
                }
            }
        }
        for spec in &self.specs {
            match spec {
                Spec::RefluxRatio(r) => {
                    self.needs_condenser()?;
                    between("a reflux ratio", *r, 0.0, f64::INFINITY)?;
                }
                Spec::BoilupRatio(r) => {
                    self.needs_reboiler()?;
                    between("a boilup ratio", *r, 0.0, f64::INFINITY)?;
                }
                Spec::Distillate(f) => between("a distillate", f.0, 0.0, f64::INFINITY)?,
                Spec::Bottoms(f) => between("a bottoms flow", f.0, 0.0, f64::INFINITY)?,
                Spec::DistillateShare(s) => between("a distillate share", *s, 0.0, 1.0)?,
                Spec::CondenserDuty(q) => {
                    self.needs_condenser()?;
                    if !(q.0 < 0.0 && q.0.is_finite()) {
                        return Err(Error::input(format!(
                            "a condenser duty of {} W: it takes heat out, so it is negative",
                            q.0
                        )));
                    }
                }
                Spec::ReboilerDuty(q) => {
                    self.needs_reboiler()?;
                    between("a reboiler duty", q.0, 0.0, f64::INFINITY)?;
                }
                Spec::Purity(of) | Spec::Recovery(of) => {
                    find(model, &of.compound)?;
                    between("a purity or recovery", of.value, 0.0, 1.0)?;
                    if let Which::Draw(k) = of.product
                        && !(1..=self.draws.len()).contains(&k)
                    {
                        return Err(Error::input(format!(
                            "no side draw {k}: there are {}",
                            self.draws.len()
                        )));
                    }
                }
                Spec::Temperature { stage, value } => {
                    on("the temperature of", *stage)?;
                    between("a temperature", value.0, 0.0, f64::INFINITY)?;
                    if model.compounds().len() == 1 {
                        return Err(Error::input(
                            "one compound boils at one temperature: it can't be a specification",
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn needs_condenser(&self) -> Result<()> {
        if self.condenser == Condenser::None {
            return Err(Error::input(
                "a specification of the condenser in a column without one",
            ));
        }
        Ok(())
    }

    fn needs_reboiler(&self) -> Result<()> {
        if self.reboiler {
            Ok(())
        } else {
            Err(Error::input(
                "a specification of the reboiler in a column without one",
            ))
        }
    }

    /// The specification in words, for errors.
    fn words(&self, spec: &Spec, value: f64) -> String {
        let of = |p: &InProduct| {
            let place = match p.product {
                Which::Distillate => "the distillate".to_owned(),
                Which::Bottoms => "the bottoms".to_owned(),
                Which::Draw(k) => format!("side draw {k}"),
            };
            format!("of {} in {place}", p.compound)
        };
        match spec {
            Spec::RefluxRatio(_) => format!("a reflux ratio of {value:.6}"),
            Spec::BoilupRatio(_) => format!("a boilup ratio of {value:.6}"),
            Spec::Distillate(_) | Spec::DistillateShare(_) => {
                format!("a distillate of {}", flow_text(value))
            }
            Spec::Bottoms(_) => format!("a bottoms flow of {}", flow_text(value)),
            Spec::CondenserDuty(_) => format!("a condenser duty of {value:.6e} W"),
            Spec::ReboilerDuty(_) => format!("a reboiler duty of {value:.6e} W"),
            Spec::Purity(p) => format!("a mole fraction of {value:.6} {}", of(p)),
            Spec::Recovery(p) => format!("a recovery of {value:.6} {}", of(p)),
            Spec::Temperature { stage, .. } => format!("{value:.3} K on stage {stage}"),
        }
    }

    /// The pressure on a stage, counted from 0.
    fn pressure_on(&self, stage: usize) -> f64 {
        let top = self.pressure.0;
        let bottom = self.bottom_pressure.map_or(top, |p| p.0);
        top + (bottom - top) * stage as f64 / (self.stages - 1) as f64
    }

    fn cascade<'m>(
        &self,
        model: &'m dyn Model,
        chemicals: &'m Chemicals,
        inlets: &[Stream],
    ) -> Result<(Cascade<'m>, Vec<f64>)> {
        let n = self.stages;
        let p: Vec<f64> = (0..n).map(|j| self.pressure_on(j)).collect();
        let all = model.compounds().len();
        let mut feeds = vec![0.0; all];
        for inlet in inlets {
            if !(inlet.flow >= 0.0 && inlet.flow.is_finite()) {
                return Err(Error::input(format!("a feed of {} mol/s", inlet.flow)));
            }
            feeds
                .iter_mut()
                .zip(inlet.moles())
                .for_each(|(f, m)| *f += m);
        }
        let flow: f64 = feeds.iter().sum();
        // What there is less than rounding of can't be balanced.
        let used: Vec<usize> = (0..all)
            .filter(|&i| feeds[i] > 0.0 || chemicals.reactions().any(|r| r.nu[i] != 0.0))
            .collect();
        let c = used.len();
        let reacting = self.reactive.as_ref().map(|reactive| {
            let on = |j: usize| (reactive.stages[0]..=reactive.stages[1]).contains(&(j + 1));
            let volume = reactive.volume_per_stage.map_or(0.0, |v| v.0);
            Reacting {
                kinetics: &chemicals.kinetics,
                volume: (0..n).map(|j| if on(j) { volume } else { 0.0 }).collect(),
                settling: chemicals
                    .chemistry
                    .as_ref()
                    .and_then(|c| Settling::new(c, &used, (0..n).map(on).collect())),
                part: 1.0,
            }
        });
        let decanter = self
            .decanter
            .as_ref()
            .map(|d| {
                let rich = find(model, &d.takes)?;
                let rich = used.iter().position(|u| *u == rich).ok_or_else(|| {
                    Error::input(format!(
                        "no {} in any feed for the decanter to take",
                        d.takes
                    ))
                })?;
                Ok::<_, Error>(Decanter {
                    rich,
                    share: d.share,
                    part: 1.0,
                    undivided: 0.0,
                })
            })
            .transpose()?;
        let mut cascade = Cascade {
            model,
            feed: vec![0.0; n * c],
            feed_vapor: vec![0.0; n * c],
            heat: vec![0.0; n],
            efficiency: (1..=n)
                .map(|j| {
                    let end =
                        (j == 1 && self.condenser != Condenser::None) || (j == n && self.reboiler);
                    if end { 1.0 } else { self.efficiency }
                })
                .collect(),
            total_condenser: self.condenser == Condenser::Total,
            subcooling: self.subcooling.map_or(0.0, |s| s.0),
            free: Vec::new(),
            softness: 1.0,
            p,
            used,
            flow,
            parts: false,
            counts: 1.0,
            decanter,
            reacting,
            held: None,
            onward: None,
        };
        let mut liquid_feed = vec![0.0; n];
        for (inlet, &stage) in inlets.iter().zip(&self.feeds) {
            if inlet.flow == 0.0 {
                continue;
            }
            let here = stage - 1;
            let state = if self.split_feeds && here > 0 && inlet.p() != cascade.p[here] {
                flash::ph(model, cascade.p[here], inlet.state.h(), inlet.z())?
            } else {
                inlet.state.clone()
            };
            // The liquid is what the vapour leaves of the whole, so that nothing is lost to the flash's tolerance.
            let vapor = state.vapor();
            let up = if self.split_feeds {
                here.saturating_sub(1)
            } else {
                here
            };
            let gas = vapor.map_or(0.0, |v| inlet.flow * v.fraction);
            let gas_heat = vapor.map_or(0.0, |v| gas * v.h);
            cascade.heat[up] += gas_heat;
            cascade.heat[here] += inlet.enthalpy() - gas_heat;
            liquid_feed[here] += inlet.flow - gas;
            for (i, &k) in cascade.used.iter().enumerate() {
                let whole = inlet.flow * inlet.z()[k];
                let moles = vapor.map_or(0.0, |v| gas * v.x[k]).min(whole);
                cascade.feed[up * c + i] += moles;
                cascade.feed_vapor[up * c + i] += moles;
                cascade.feed[here * c + i] += whole - moles;
            }
        }
        for heater in &self.heaters {
            cascade.heat[heater.stage - 1] += heater.duty.0;
        }
        match self.condenser {
            Condenser::Total if self.decanter.is_some() => {}
            Condenser::Total => cascade.free.push(Free::Draw(0, Phase::Liquid)),
            Condenser::Partial => cascade.free.push(Free::Heat(0)),
            Condenser::None => {}
        }
        if self.reboiler {
            cascade.free.push(Free::Heat(n - 1));
        }
        for draw in &self.draws {
            let phase = match draw.phase {
                DrawPhase::Liquid => Phase::Liquid,
                DrawPhase::Vapor => Phase::Vapor,
            };
            cascade.free.push(Free::Draw(draw.stage - 1, phase));
        }
        Ok((cascade, liquid_feed))
    }

    /// Side draw `k`, from 0.
    fn side(&self, cascade: &Cascade, k: usize) -> Product {
        cascade
            .side(self.specs.len() + k)
            .expect("the draws come after what the specifications settle")
    }

    /// The specifications as goals with their values, then the side draws.
    fn goals(&self, cascade: &Cascade, feeds: &[f64]) -> Result<Vec<(Goal, f64)>> {
        let product = |which: Which| match which {
            Which::Distillate => cascade.top(),
            Which::Bottoms => cascade.bottom(),
            Which::Draw(k) => self.side(cascade, k - 1),
        };
        let compound =
            |of: &InProduct| -> Result<usize> {
                let i = find(cascade.model, &of.compound)?;
                cascade.used.iter().position(|u| *u == i).ok_or_else(|| {
                    Error::input(format!("no {} in any feed, nor made", of.compound))
                })
            };
        let mut goals = Vec::new();
        for spec in &self.specs {
            goals.push(match spec {
                Spec::RefluxRatio(r) => (Goal::Reflux, *r),
                Spec::BoilupRatio(r) => (Goal::Boilup, *r),
                Spec::Distillate(f) => (Goal::Flow(cascade.top()), f.0),
                Spec::DistillateShare(s) => (Goal::Flow(cascade.top()), s * cascade.flow),
                Spec::Bottoms(f) => (Goal::Flow(cascade.bottom()), f.0),
                Spec::CondenserDuty(q) => (Goal::Heat(0), q.0),
                Spec::ReboilerDuty(q) => (Goal::Heat(self.stages - 1), q.0),
                Spec::Purity(of) => (Goal::Purity(product(of.product), compound(of)?), of.value),
                Spec::Recovery(of) => {
                    (Goal::Recovery(product(of.product), compound(of)?), of.value)
                }
                Spec::Temperature { stage, value } => (Goal::Temperature(stage - 1), value.0),
            });
        }
        for (k, draw) in self.draws.iter().enumerate() {
            goals.push((Goal::Flow(self.side(cascade, k)), draw.flow.0));
        }
        self.possible(cascade, &goals, feeds)?;
        Ok(goals)
    }

    /// Refuse what no column could do with these feeds.
    fn possible(&self, cascade: &Cascade, goals: &[(Goal, f64)], feeds: &[f64]) -> Result<()> {
        let total = cascade.flow;
        let mut out = 0.0;
        for (goal, value) in goals {
            if let Goal::Flow(_) = goal {
                out += value;
            }
        }
        let flows = goals
            .iter()
            .filter(|(g, _)| matches!(g, Goal::Flow(_)))
            .count();
        if goals
            .iter()
            .enumerate()
            .any(|(k, (goal, _))| goals[..k].iter().any(|(g, _)| g == goal))
        {
            return Err(Error::input("the same thing specified twice"));
        }
        if cascade.reacting.is_some() {
            // What the products can hold is not only what the feeds do.
            return Ok(());
        }
        if flows == self.draws.len() + 2 {
            return Err(Error::input(
                "distillate and bottoms can't both be given: with the feeds, one follows from the other",
            ));
        }
        if out >= total {
            return Err(Error::input(format!(
                "products of {} from feeds of {}",
                flow_text(out),
                flow_text(total)
            )));
        }
        let known = |p: &Product| {
            goals.iter().find_map(|(g, v)| match g {
                Goal::Flow(q) if q == p => Some(*v),
                _ => None,
            })
        };
        for (k, (goal, value)) in goals.iter().enumerate() {
            // What the product must hold of the compound against what there is.
            let (p, i, needs) = match goal {
                Goal::Purity(p, i) => (p, *i, known(p).map(|f| f * value)),
                Goal::Recovery(p, i) => (p, *i, Some(value * feeds[*i])),
                _ => continue,
            };
            let name = &cascade.model.compounds()[cascade.used[i]].name;
            if let (Goal::Recovery(..), Some(flow), Some(needs)) = (goal, known(p), needs)
                && needs > flow
            {
                return Err(Error::input(format!(
                    "a recovery of {value} of {name} is {}, more than the product of {}",
                    flow_text(needs),
                    flow_text(flow)
                )));
            }
            if let (Goal::Purity(..), Some(flow), Some(needs)) = (goal, known(p), needs) {
                if needs > feeds[i] {
                    return Err(Error::input(format!(
                        "a mole fraction of {value} {name} in a product of {} needs {}, but the feeds hold {}",
                        flow_text(flow),
                        flow_text(needs),
                        flow_text(feeds[i])
                    )));
                }
                if flow - needs > total - feeds[i] {
                    return Err(Error::input(format!(
                        "a mole fraction of only {value} {name} in a product of {} needs more of the other compounds than the feeds hold",
                        flow_text(flow)
                    )));
                }
            }
            for (other, more) in &goals[..k] {
                if let (Goal::Recovery(p, i), Goal::Recovery(q, j)) = (goal, other)
                    && i == j
                    && p != q
                    && value + more >= 1.0
                {
                    return Err(Error::input(format!(
                        "recoveries of {name} that add up to {}",
                        value + more
                    )));
                }
            }
        }
        Ok(())
    }

    /// What a column without feed gives: nothing, unless it is told to give something.
    fn idle(&self, model: &dyn Model, inlet: &Stream) -> Result<Outcome> {
        let fixed = |s: &Spec| {
            matches!(
                s,
                Spec::Distillate(_)
                    | Spec::Bottoms(_)
                    | Spec::CondenserDuty(_)
                    | Spec::ReboilerDuty(_)
            )
        };
        if !self.draws.is_empty() || !self.heaters.is_empty() || self.specs.iter().any(fixed) {
            return Err(Error::input(
                "nothing flows into the column, and it has a flow or a duty to meet",
            ));
        }
        let state = flash::tp(model, inlet.t(), self.pressure.0, inlet.z())?;
        Ok(Outcome {
            outlets: vec![Stream { flow: 0.0, state }; 2],
            ..Outcome::default()
        })
    }

    fn run(
        &self,
        cascade: &Cascade,
        liquid_feed: &[f64],
        inlets: &[Stream],
        feeds: &[f64],
    ) -> Result<Solved> {
        let asked = self.goals(cascade, feeds)?;
        let goals: Vec<(Goal, f64)> = asked
            .iter()
            .map(|(g, v)| (*g, cascade.scale(g, *v)))
            .collect();
        let flowing = |k: &usize| inlets[*k].flow > 0.0;
        let first = (0..inlets.len())
            .filter(flowing)
            .min_by_key(|k| self.feeds[*k]);
        let last = (0..inlets.len())
            .filter(flowing)
            .max_by_key(|k| self.feeds[*k]);
        let hints = start::Hints {
            goals: &goals,
            specs: self.specs.len(),
            feeds,
            liquid_feed,
            near: self.near.map(|near| {
                (
                    near.reflux_ratio.unwrap_or(1.0),
                    near.distillate.map_or(1.0, |d| d.0),
                )
            }),
            feed_t: [first, last].map(|k| k.map_or(298.15, |k| inlets[k].t())),
        };
        path::solve(cascade, &hints).map_err(|failure| {
            let Error::NoConvergence { residual, .. } = failure.error else {
                return failure.error;
            };
            let list = |values: &mut dyn Iterator<Item = f64>| {
                let words: Vec<String> =
                    self.specs.iter().zip(values).map(|(s, v)| self.words(s, v)).collect();
                words.join(" and ")
            };
            let why = match failure.nearest {
                Some(near) => {
                    let has = list(&mut goals.iter().map(|(g, _)| {
                        cascade.unscale(g, cascade.value(g, &near.state, &near.at))
                    }));
                    let has = if has.is_empty() { String::new() } else { format!(" has {has}") };
                    let meets = !goals.is_empty()
                        && goals.iter().all(|(g, to)| {
                            (cascade.value(g, &near.state, &near.at) - to).abs() < 1e-6
                        });
                    match cascade.edge(&near.state, &near.at) {
                        _ if meets => "one that does that was found, but it couldn't be pinned down: most likely many do, which differ only inside. Ask for something in which they differ, such as the temperature of a stage where the mixture changes".into(),
                        Some(end) if failure.sure => format!(
                            "out of reach: the nearest that works{has}, and with that {end}"
                        ),
                        Some(end) => format!(
                            "most likely out of reach: the nearest that worked{has}, and with that {end}"
                        ),
                        None => format!(
                            "the nearest that worked{has}; what is asked for is out of reach, or the solver did not find its way there"
                        ),
                    }
                }
                None => "most likely a stage runs out of vapour or liquid, or the pressure is past the critical point of what collects at an end".into(),
            };
            let asked = list(&mut asked.iter().map(|a| a.1));
            let with = if asked.is_empty() { String::new() } else { format!(" with {asked}") };
            Error::no_convergence(format!("a column{with}: {why}. It"), residual)
        })
    }
}

impl Cascade<'_> {
    /// A product as a stream.
    fn stream(&self, state: &State, at: &[At], of: &Product) -> Result<Stream> {
        let share = of.draw.map_or(1.0, |k| state.free[k]);
        let here = &at[of.stage];
        let colder = if of.stage == 0 && of.phase == Phase::Liquid {
            self.subcooling
        } else {
            0.0
        };
        let (t, p) = (state.t[of.stage] - colder, self.p[of.stage]);
        let amounts = self.amounts(state, at, of);
        let flow: f64 = amounts.iter().sum();
        let part = |amounts: &[f64]| -> Result<PhaseAt> {
            let own: f64 = amounts.iter().sum();
            let x = self.whole(&amounts.iter().map(|a| a / own).collect::<Vec<_>>());
            let mut props = Props::default();
            self.model
                .props(t, p, &x, of.phase, Want::Slopes, &mut props)?;
            let (h, s) = self.model.heat(t, p, &x, &props)?;
            Ok(PhaseAt {
                kind: match of.phase {
                    Phase::Liquid => Kind::Liquid,
                    Phase::Vapor => Kind::Vapor,
                },
                fraction: own / flow,
                x,
                ln_phi: props.ln_phi,
                h,
                s,
                v: props.volume,
            })
        };
        let second = here.l.second.as_ref();
        let phases = match second.filter(|_| of.phase == Phase::Liquid && !of.decanted) {
            Some(second) => {
                let first: Vec<f64> = amounts.iter().zip(&second.l).map(|(a, s)| a - s).collect();
                vec![part(&first)?, part(&second.l)?]
            }
            None => vec![part(amounts)?],
        };
        Ok(Stream {
            flow: share * flow,
            state: Equilibrium {
                t,
                p,
                z: self.whole(&amounts.iter().map(|a| a / flow).collect::<Vec<_>>()),
                phases,
            },
        })
    }

    /// In words, the stage that hardly has any vapour or liquid left: beyond it there is no column.
    fn dry(&self, state: &State, at: &[At]) -> Option<String> {
        self.below(3e-3, state, at)
    }

    /// A stage with less vapour or liquid than this share of all that is fed.
    fn below(&self, least: f64, state: &State, at: &[At]) -> Option<String> {
        let least = least * self.flow;
        for (j, here) in at.iter().enumerate() {
            let vapor = !(j == 0 && self.total_condenser);
            let up = self.kept(state, j, Phase::Vapor) * here.v.flow;
            let down = self.returned(state, at, j);
            for (what, dry) in [("vapour", vapor && up < least), ("liquid", down < least)] {
                if dry {
                    return Some(format!("stage {} all but runs out of {what}", j + 1));
                }
            }
        }
        None
    }

    /// A stage whose vapour and liquid are nearly the same, if there is one.
    fn critical(&self, at: &[At]) -> Option<String> {
        let j = at.iter().position(|a| a.v.volume < 2.0 * a.l.volume)?;
        Some(format!(
            "vapour and liquid on stage {} are nearly the same, close to the critical point",
            j + 1
        ))
    }

    /// Why there may be no column a little further on.
    fn edge(&self, state: &State, at: &[At]) -> Option<String> {
        self.dry(state, at).or_else(|| self.critical(at))
    }

    /// The liquid that goes on down from a stage, mol/s.
    fn returned(&self, state: &State, at: &[At], j: usize) -> f64 {
        let out = at[j].decanted.as_ref().map_or(0.0, |d| d.out.iter().sum());
        self.kept(state, j, Phase::Liquid) * at[j].l.flow - out
    }
}

impl Chemicals {
    fn reactions(&self) -> impl Iterator<Item = &crate::reactions::Reaction> {
        let settle = self.chemistry.iter().flat_map(Chemistry::reactions);
        self.kinetics.iter().map(|k| &k.reaction).chain(settle)
    }
}

impl Unit for Column {
    fn ports(&self) -> Ports {
        Ports::exactly(self.feeds.len(), 2 + self.draws.len())
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        self.check(model)?;
        if inlets.len() != self.feeds.len() {
            return Err(Error::input(format!(
                "{} inlets for {} feed stages",
                inlets.len(),
                self.feeds.len()
            )));
        }
        let chemicals = match &self.reactive {
            Some(reactive) => reactive.chemicals(model)?,
            None => Chemicals::default(),
        };
        let (cascade, liquid_feed) = self.cascade(model, &chemicals, inlets)?;
        let c = cascade.compounds();
        if cascade.flow == 0.0 {
            return self.idle(model, &inlets[0]);
        }
        let mut feeds = vec![0.0; c];
        for row in cascade.feed.chunks_exact(c) {
            feeds.iter_mut().zip(row).for_each(|(f, m)| *f += m);
        }
        let Solved { state, at, steps } = self.run(&cascade, &liquid_feed, inlets, &feeds)?;

        let mut products = vec![cascade.top(), cascade.bottom()];
        products.extend((0..self.draws.len()).map(|k| self.side(&cascade, k)));
        let outlets = products
            .iter()
            .map(|p| cascade.stream(&state, &at, p))
            .collect::<Result<Vec<_>>>()?;

        let n = self.stages;
        let free_heat = |stage: usize| {
            cascade
                .free
                .iter()
                .position(|f| *f == Free::Heat(stage))
                .map(|k| state.free[k])
        };
        let condenser = match self.condenser {
            Condenser::Total => Some(cascade.heat_missing(&state, &at, 0)),
            _ => free_heat(0),
        };
        let reboiler = if self.reboiler {
            free_heat(n - 1)
        } else {
            None
        };
        let mut duties = vec![0.0; n];
        for heater in &self.heaters {
            duties[heater.stage - 1] += heater.duty.0;
        }
        duties[0] += condenser.unwrap_or(0.0);
        duties[n - 1] += reboiler.unwrap_or(0.0);
        let heat = duties.iter().sum();

        let mut report = Map::new();
        report.insert("newton_steps".into(), json!(steps));
        if let Some(q) = condenser {
            report.insert("condenser_duty_w".into(), json!(q));
            let ratio = cascade.unscale(&Goal::Reflux, cascade.value(&Goal::Reflux, &state, &at));
            report.insert("reflux_ratio".into(), json!(ratio));
        }
        if let Some(q) = reboiler {
            report.insert("reboiler_duty_w".into(), json!(q));
            let ratio = cascade.unscale(&Goal::Boilup, cascade.value(&Goal::Boilup, &state, &at));
            report.insert("boilup_ratio".into(), json!(ratio));
        }
        let mut column = |name: &str, of: &dyn Fn(usize) -> Value| {
            report.insert(name.into(), (0..n).map(of).collect());
        };
        // Of a total condenser, the vapour is only the first bubble: none flows.
        let flows = |j: usize| f64::from(u8::from(!(j == 0 && cascade.total_condenser)));
        column("stage_t_k", &|j| json!(state.t[j]));
        column("stage_p_pa", &|j| json!(cascade.p[j]));
        column("stage_liquid_mol_s", &|j| {
            json!(cascade.returned(&state, &at, j))
        });
        column("stage_vapor_mol_s", &|j| {
            json!(at[j].v.flow * flows(j) * cascade.kept(&state, j, Phase::Vapor))
        });
        column("stage_duty_w", &|j| json!(duties[j]));
        column("stage_x", &|j| json!(cascade.whole(&at[j].l.x)));
        column("stage_y", &|j| json!(cascade.whole(&at[j].v.x)));
        if at.iter().any(|a| a.l.second.is_some()) {
            // Zero, and null for the composition, where there is one liquid. Which is the second is the same all the way
            // down: the one with more of the compound in which the two differ most.
            let both = |j: usize| {
                let second = &at[j].l.second.as_ref()?.l;
                let first: Vec<f64> = at[j]
                    .l
                    .x
                    .iter()
                    .zip(second)
                    .map(|(x, s)| x * at[j].l.flow - s)
                    .collect();
                let share = |l: &[f64]| {
                    let sum: f64 = l.iter().sum();
                    let x: Vec<f64> = l.iter().map(|l| l / sum).collect();
                    (sum / at[j].l.flow, x)
                };
                Some([share(&first), share(second)])
            };
            let apart = |i: usize| -> f64 {
                let all = (0..n).filter_map(both);
                all.map(|[a, b]| (a.1[i] - b.1[i]).abs()).sum()
            };
            let tells = (0..cascade.used.len()).max_by(|a, b| apart(*a).total_cmp(&apart(*b)));
            let second = |j: usize| {
                let [a, b] = both(j)?;
                let i = tells?;
                Some(if a.1[i] > b.1[i] { a } else { b })
            };
            column("stage_second_liquid_share", &|j| {
                json!(second(j).map_or(0.0, |s| s.0))
            });
            column("stage_second_liquid_x", &|j| {
                second(j).map_or(Value::Null, |s| json!(cascade.whole(&s.1)))
            });
        }
        let mut made = Vec::new();
        let mut released = 0.0;
        if self.reactive.is_some() {
            let done = cascade.done(&state, &at);
            made = vec![0.0; model.compounds().len()];
            for stage in &done {
                for (m, &i) in stage.made.iter().zip(&cascade.used) {
                    made[i] += m;
                }
                released += stage.heat;
            }
            column("stage_made_mol_s", &|j| json!(cascade.whole(&done[j].made)));
            column("stage_released_w", &|j| json!(done[j].heat));
        }
        Ok(Outcome {
            outlets,
            heat,
            made,
            released,
            report,
            ..Outcome::default()
        })
    }

    fn pressure(&self, outlet: usize, _p: &[f64], _last: Option<(&[f64], f64)>) -> f64 {
        self.pressure_on(match outlet {
            0 => 0,
            1 => self.stages - 1,
            draw => self.draws[draw - 2].stage - 1,
        })
    }
}

pub(super) fn parse(value: Value, model: &dyn Model) -> Result<Box<dyn Unit>> {
    let unit: Column = settings(value)?;
    unit.check(model)?;
    Ok(Box::new(unit))
}
