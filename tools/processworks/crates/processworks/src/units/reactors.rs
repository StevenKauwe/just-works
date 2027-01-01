//! Reactors: by conversion, to equilibrium, stirred and tubular. All but the tubular one see only what comes in and
//! what goes out; all balance energy with the heat of reaction between ideal gases at 298.15 K.

use super::heater::per_mole;
use super::integrate::integrate;
use super::mixer::mix;
use super::{
    Outcome, Ports, Stream, Unit, at_enthalpy, at_temperature, exactly_one, find, lowered, lowest,
    positive, pressure_drop, settings, share,
};
use crate::models::{Phase, Want, molar_mass};
use crate::numeric::{self, root};
use crate::quantity::{Length, MolarEnergy, Power, Pressure, Temperature, Volume};
use crate::reactions::{
    Chemistry, EquilibriumSettings, KineticSettings, Kinetics, Reaction, Stoichiometry,
};
use crate::{Error, Model, Props, Result, flash, transport};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::cell::Cell;
use std::f64::consts::PI;

const PORTS: Ports = Ports {
    inlets: (1, usize::MAX),
    outlets: (1, 1),
};

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
enum Operation {
    /// No heat in or out.
    Adiabatic,
    /// At the temperature of what comes in.
    Isothermal,
}

/// What decides the temperature.
#[derive(Clone, Copy)]
enum Thermal {
    /// Heat put in, W.
    Duty(f64),
    /// Outlet temperature, K.
    Temperature(f64),
    Isothermal,
}

impl Thermal {
    fn new(
        operation: Option<Operation>,
        temperature: Option<Temperature>,
        duty: Option<Power>,
    ) -> Result<Self> {
        let thermal = exactly_one([
            (
                "operation (adiabatic or isothermal)",
                operation.map(|o| match o {
                    Operation::Adiabatic => Thermal::Duty(0.0),
                    Operation::Isothermal => Thermal::Isothermal,
                }),
            ),
            (
                "outlet-temperature",
                temperature.map(|t| Thermal::Temperature(t.0)),
            ),
            ("duty", duty.map(|q| Thermal::Duty(q.0))),
        ])?;
        if let Thermal::Temperature(t) = thermal {
            positive("outlet-temperature", t)?;
        }
        Ok(thermal)
    }
}

/// What a reactor has made of its feed.
struct Change<'a> {
    feed: &'a Stream,
    /// mol/s of each compound
    made: Vec<f64>,
    /// W
    released: f64,
    /// About the temperature it ends at, K: only to get there sooner.
    near: f64,
}

impl<'a> Change<'a> {
    /// The sum of `reactions`, each gone as far as its number of `extents` (mol/s).
    fn by<'r>(
        feed: &'a Stream,
        reactions: impl Iterator<Item = &'r Reaction>,
        extents: &[f64],
    ) -> Self {
        let mut made = vec![0.0; feed.z().len()];
        let mut released = 0.0;
        for (reaction, extent) in reactions.zip(extents) {
            made.iter_mut()
                .zip(&reaction.nu)
                .for_each(|(m, n)| *m += n * extent);
            released -= reaction.heat * extent;
        }
        Change {
            feed,
            made,
            released,
            near: feed.t(),
        }
    }

    /// An error where more is used than there is, by more than an integration's last digits. Rates are all zero past
    /// that point, so a step that lands there would look as if nothing happened.
    fn possible(self) -> Result<Self> {
        let mut left = self.feed.moles().zip(&self.made).map(|(f, m)| f + m);
        if left.all(|n| n >= -1e-6 * self.feed.flow) {
            Ok(self)
        } else {
            Err(Error::OutOfRange("more reacts than there is".into()))
        }
    }

    /// mol/s of each compound that leave. What is a rounding below zero is zero.
    fn moles(&self) -> Vec<f64> {
        let moles = self.feed.moles().zip(&self.made);
        moles.map(|(f, m)| (f + m).max(0.0)).collect()
    }

    /// The stream that leaves at `p`, and the heat put in for it, W. `Duty` and `Temperature` are what they are here:
    /// a tubular reactor asks for places inside it.
    fn settle(&self, model: &dyn Model, p: f64, thermal: Thermal) -> Result<(Stream, f64)> {
        let feed = self.feed;
        let moles = self.moles();
        let flow: f64 = moles.iter().sum();
        let mut like = feed.state.clone();
        if self.made.iter().any(|m| *m != 0.0) {
            like.z = moles.iter().map(|m| m / flow).collect();
        }
        let same = like.z == feed.state.z;
        let before = feed.enthalpy() + self.released;
        let t = match thermal {
            Thermal::Duty(duty) => {
                let h = if same {
                    feed.state.h() + per_mole(duty, feed)?
                } else {
                    (before + duty) / flow
                };
                let state = if same {
                    at_enthalpy(model, p, h, &like)?
                } else {
                    flash::ph_near(model, p, h, &like.z, self.near)?
                };
                return Ok((Stream { flow, state }, duty));
            }
            Thermal::Temperature(t) => t,
            Thermal::Isothermal => feed.t(),
        };
        let state = if same {
            at_temperature(model, t, p, &like)?
        } else {
            flash::tp(model, t, p, &like.z)?
        };
        let out = Stream { flow, state };
        let heat = out.enthalpy() - before;
        Ok((out, heat))
    }

    fn outcome(
        mut self,
        model: &dyn Model,
        p: f64,
        thermal: Thermal,
        extents: &[f64],
    ) -> Result<Outcome> {
        let (out, heat) = self.settle(model, p, thermal)?;
        let after = self.moles();
        let mut report = Map::new();
        // How much of each compound that was used up on the whole was used up.
        let mut conversion = Map::new();
        for ((c, before), after) in model.compounds().iter().zip(self.feed.moles()).zip(&after) {
            if *after < before {
                conversion.insert(c.name.clone(), json!(1.0 - after / before));
            }
        }
        report.insert("conversion".into(), Value::Object(conversion));
        report.insert("heat_of_reaction_released_w".into(), json!(self.released));
        if !extents.is_empty() {
            report.insert("extents_mol_s".into(), json!(extents));
        }
        // Exactly what the outlet says, whatever was rounded away.
        for ((m, after), before) in self.made.iter_mut().zip(after).zip(self.feed.moles()) {
            if before + *m < 0.0 {
                *m = after - before;
            }
        }
        Ok(Outcome {
            outlets: vec![out],
            heat,
            work: 0.0,
            made: self.made,
            released: self.released,
            report,
        })
    }
}

/// Take back what the reactions used of a compound beyond what there was: the last digits of an integration.
fn trim(feed: &Stream, reactions: &[Kinetics], extents: &mut [f64]) {
    let feed: Vec<f64> = feed.moles().collect();
    for _ in 0..20 {
        let mut done = true;
        for (i, there) in feed.iter().enumerate() {
            let (mut used, mut left) = (0.0, *there);
            for (k, extent) in reactions.iter().zip(&*extents) {
                let made = k.reaction.nu[i] * extent;
                left += made;
                used -= made.min(0.0);
            }
            if left < 0.0 {
                done = false;
                for (k, extent) in reactions.iter().zip(&mut *extents) {
                    if k.reaction.nu[i] * *extent < 0.0 {
                        *extent *= 1.0 + left / used;
                    }
                }
            }
        }
        if done {
            return;
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct ConversionReaction {
    stoichiometry: Stoichiometry,
    heat_of_reaction: Option<MolarEnergy>,
    /// The compound whose conversion is given.
    compound: String,
    /// The share of what is there of it when this reaction's turn comes.
    conversion: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct ConversionSettings {
    reactions: Vec<ConversionReaction>,
    operation: Option<Operation>,
    outlet_temperature: Option<Temperature>,
    duty: Option<Power>,
    pressure_drop: Option<Pressure>,
}

/// Reactions that go as far as they are told, one after the other in the order given.
struct ConversionReactor {
    reactions: Vec<(Reaction, usize, f64)>,
    thermal: Thermal,
    drop: f64,
}

fn some<T>(reactions: &[T]) -> Result<()> {
    if reactions.is_empty() {
        return Err(Error::input("reactions is empty"));
    }
    Ok(())
}

pub(super) fn conversion(value: Value, model: &dyn Model) -> Result<Box<dyn Unit>> {
    let s: ConversionSettings = settings(value)?;
    some(&s.reactions)?;
    let mut reactions = Vec::new();
    for r in &s.reactions {
        let reaction = Reaction::new(model, &r.stoichiometry, r.heat_of_reaction)?;
        let of = find(model, &r.compound)?;
        if reaction.nu[of] >= 0.0 {
            return Err(Error::input(format!(
                "the reaction doesn't use up {}, so it has no conversion",
                r.compound
            )));
        }
        reactions.push((reaction, of, share("conversion", r.conversion)?));
    }
    Ok(Box::new(ConversionReactor {
        reactions,
        thermal: Thermal::new(s.operation, s.outlet_temperature, s.duty)?,
        drop: pressure_drop(s.pressure_drop)?,
    }))
}

impl Unit for ConversionReactor {
    fn ports(&self) -> Ports {
        PORTS
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let feed = mix(model, inlets, None)?;
        let p = lowered(feed.p(), self.drop)?;
        let mut moles: Vec<f64> = feed.moles().collect();
        let mut extents = Vec::with_capacity(self.reactions.len());
        for (reaction, of, conversion) in &self.reactions {
            let extent = conversion * moles[*of] / -reaction.nu[*of];
            for (i, nu) in reaction.nu.iter().enumerate() {
                let before = moles[i];
                let after = before + nu * extent;
                if after < -1e-12 * before {
                    return Err(Error::OutOfRange(format!(
                        "there is not enough {} for a conversion of {conversion}: {before:.6} mol/s, and {:.6} are \
                         needed",
                        model.compounds()[i].name,
                        -nu * extent
                    )));
                }
                moles[i] = after.max(0.0);
            }
            extents.push(extent);
        }
        Change::by(&feed, self.reactions.iter().map(|r| &r.0), &extents).outcome(
            model,
            p,
            self.thermal,
            &extents,
        )
    }

    fn pressure(&self, _outlet: usize, p: &[f64], _last: Option<(&[f64], f64)>) -> f64 {
        lowest(p) - self.drop
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "kebab-case")]
enum Phases {
    /// Whatever phases there are at the outlet, in equilibrium with each other too.
    #[default]
    Any,
    /// The reactions see a gas even where some of it would condense.
    Vapor,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct EquilibriumReactorSettings {
    reactions: Vec<EquilibriumSettings>,
    #[serde(default)]
    phases: Phases,
    operation: Option<Operation>,
    outlet_temperature: Option<Temperature>,
    duty: Option<Power>,
    pressure_drop: Option<Pressure>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct GibbsSettings {
    /// Compounds that take no part.
    #[serde(default)]
    inert: Vec<String>,
    #[serde(default)]
    phases: Phases,
    operation: Option<Operation>,
    outlet_temperature: Option<Temperature>,
    duty: Option<Power>,
    pressure_drop: Option<Pressure>,
}

/// Everything leaves at chemical equilibrium: of the reactions given, or of all that the atoms allow.
struct EquilibriumReactor {
    chemistry: Chemistry,
    phases: Phases,
    thermal: Thermal,
    drop: f64,
}

pub(super) fn equilibrium(value: Value, model: &dyn Model) -> Result<Box<dyn Unit>> {
    let s: EquilibriumReactorSettings = settings(value)?;
    some(&s.reactions)?;
    Ok(Box::new(EquilibriumReactor {
        chemistry: Chemistry::of(model, &s.reactions)?,
        phases: s.phases,
        thermal: Thermal::new(s.operation, s.outlet_temperature, s.duty)?,
        drop: pressure_drop(s.pressure_drop)?,
    }))
}

pub(super) fn gibbs(value: Value, model: &dyn Model) -> Result<Box<dyn Unit>> {
    let s: GibbsSettings = settings(value)?;
    Ok(Box::new(EquilibriumReactor {
        chemistry: Chemistry::free(model, &s.inert)?,
        phases: s.phases,
        thermal: Thermal::new(s.operation, s.outlet_temperature, s.duty)?,
        drop: pressure_drop(s.pressure_drop)?,
    }))
}

impl EquilibriumReactor {
    /// The change at `t`, going on from the moles of an answer nearby.
    fn at<'a>(
        &self,
        model: &dyn Model,
        feed: &'a Stream,
        t: f64,
        p: f64,
        near: &mut Option<Vec<f64>>,
    ) -> Result<(Change<'a>, Vec<f64>)> {
        let mut props = Props::default();
        let ln_gamma = |n: &[f64]| -> Result<Vec<f64>> {
            let sum: f64 = n.iter().sum();
            let z: Vec<f64> = n.iter().map(|n| n / sum).collect();
            if self.phases == Phases::Vapor {
                model.props(t, p, &z, Phase::Vapor, Want::Fugacity, &mut props)?;
                return Ok(props.ln_phi.clone());
            }
            let state = flash::tp(model, t, p, &z)?;
            Ok(z.iter()
                .enumerate()
                .map(|(i, z)| {
                    // Every phase has the same fugacity: the one richest in the compound tells it best.
                    let phase = state
                        .phases
                        .iter()
                        .max_by(|a, b| a.x[i].total_cmp(&b.x[i]))
                        .expect("a state has a phase");
                    phase.ln_phi[i]
                        + if *z > 0.0 && phase.x[i] > 0.0 {
                            (phase.x[i] / z).ln()
                        } else {
                            0.0
                        }
                })
                .collect())
        };
        let moles: Vec<f64> = feed.moles().collect();
        let after = self
            .chemistry
            .equilibrium(model, t, p, &moles, near.as_deref(), ln_gamma)?;
        let made: Vec<f64> = after.iter().zip(&moles).map(|(a, b)| a - b).collect();
        *near = Some(after);
        let (released, extents) = self.chemistry.released(model, &made)?;
        let change = Change {
            feed,
            made,
            released,
            near: t,
        };
        Ok((change, extents))
    }
}

impl Unit for EquilibriumReactor {
    fn ports(&self) -> Ports {
        PORTS
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let feed = mix(model, inlets, None)?;
        let p = lowered(feed.p(), self.drop)?;
        if feed.flow == 0.0 {
            return Change::by(&feed, [].into_iter(), &[]).outcome(model, p, self.thermal, &[]);
        }
        let mut near = None;
        let t = match self.thermal {
            Thermal::Temperature(t) => t,
            Thermal::Isothermal => feed.t(),
            // The hotter the outlet, the more heat it takes to get there, reactions included.
            Thermal::Duty(duty) => {
                let mut miss = |t: f64| -> Result<f64> {
                    let (change, _) = self.at(model, &feed, t, p, &mut near)?;
                    let heat = change.settle(model, p, Thermal::Temperature(t))?.1;
                    Ok((heat - duty) / feed.flow)
                };
                let mut a = feed.t();
                let first = miss(a)?;
                let mut factor: f64 = if first < 0.0 { 1.1 } else { 1.0 / 1.1 };
                let mut b = a;
                loop {
                    let next = b * factor;
                    if !(20.0..2e4).contains(&next) {
                        return Err(Error::OutOfRange(format!(
                            "no outlet temperature balances a duty of {duty:.6e} W"
                        )));
                    }
                    (a, b) = (b, next);
                    if (miss(b)? < 0.0) != (first < 0.0) {
                        break;
                    }
                    factor = factor.powf(1.3).clamp(0.5, 2.0);
                }
                root("the outlet temperature", a, b, 1e-9 * a, miss)?
            }
        };
        let (change, extents) = self.at(model, &feed, t, p, &mut near)?;
        change.outcome(model, p, self.thermal, &extents)
    }

    fn pressure(&self, _outlet: usize, p: &[f64], _last: Option<(&[f64], f64)>) -> f64 {
        lowest(p) - self.drop
    }
}

fn kinetics(model: &dyn Model, reactions: &[KineticSettings]) -> Result<Vec<Kinetics>> {
    some(reactions)?;
    reactions.iter().map(|r| Kinetics::new(model, r)).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct CstrSettings {
    volume: Volume,
    reactions: Vec<KineticSettings>,
    operation: Option<Operation>,
    outlet_temperature: Option<Temperature>,
    duty: Option<Power>,
    pressure_drop: Option<Pressure>,
}

/// A stirred tank: everything in it is as it leaves. Where more than one steady state is possible, it is the one it
/// comes to when started full of feed.
struct Cstr {
    volume: f64,
    reactions: Vec<Kinetics>,
    thermal: Thermal,
    drop: f64,
}

pub(super) fn cstr(value: Value, model: &dyn Model) -> Result<Box<dyn Unit>> {
    let s: CstrSettings = settings(value)?;
    Ok(Box::new(Cstr {
        volume: positive("volume", s.volume.0)?,
        reactions: kinetics(model, &s.reactions)?,
        thermal: Thermal::new(s.operation, s.outlet_temperature, s.duty)?,
        drop: pressure_drop(s.pressure_drop)?,
    }))
}

impl Unit for Cstr {
    fn ports(&self) -> Ports {
        PORTS
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let feed = mix(model, inlets, None)?;
        let p = lowered(feed.p(), self.drop)?;
        let n = self.reactions.len();
        let reactions = || self.reactions.iter().map(|k| &k.reaction);
        let mut extents = vec![0.0; n];
        if feed.flow == 0.0 {
            return Change::by(&feed, reactions(), &extents).outcome(
                model,
                p,
                self.thermal,
                &extents,
            );
        }
        let warm = Cell::new(feed.t());
        // What the reactions make less what has been made, mol/s: nothing in the steady state.
        let miss = |extents: &[f64], d: &mut [f64]| -> Result<()> {
            let mut change = Change::by(&feed, reactions(), extents).possible()?;
            change.near = warm.get();
            let state = change.settle(model, p, self.thermal)?.0.state;
            warm.set(state.t);
            for ((d, k), extent) in d.iter_mut().zip(&self.reactions).zip(extents) {
                *d = k.rate(model, &state)? * self.volume - extent;
            }
            Ok(())
        };
        // Start it up, in residence times; then Newton's method for the last digits.
        let scale = vec![feed.flow; n];
        let mut d = vec![0.0; n];
        let apart = |a: &[f64], b: &[f64]| -> f64 {
            let gaps = a.iter().zip(b).map(|(a, b)| (a - b).abs());
            gaps.fold(0.0, f64::max) / feed.flow
        };
        let mut left = f64::INFINITY;
        for span in [40.0, 4_000.0, 400_000.0] {
            let before = extents.clone();
            integrate(
                0.0,
                span,
                &mut extents,
                &scale,
                1e-6,
                |_, y, d| miss(y, d),
                |_, _| {},
            )?;
            left = apart(&before, &extents);
            let mut at = extents.clone();
            let mut settled = false;
            for _ in 0..12 {
                miss(&at, &mut d)?;
                let mut matrix = vec![0.0; n * n];
                let mut moved = vec![0.0; n];
                for j in 0..n {
                    let step = -1e-7 * feed.flow;
                    let mut y = at.clone();
                    y[j] += step;
                    miss(&y, &mut moved)?;
                    for i in 0..n {
                        matrix[i * n + j] = (moved[i] - d[i]) / -step;
                    }
                }
                if !numeric::solve(&mut matrix, &mut d) {
                    break;
                }
                let next: Vec<f64> = at.iter().zip(&d).map(|(a, d)| a + d).collect();
                settled = apart(&next, &at) < 1e-10;
                at = next;
                // Only while it is the same steady state still.
                if settled || apart(&at, &extents) > 1e-3 {
                    break;
                }
            }
            if settled {
                extents = at;
                left = 0.0;
            }
            // Where something has all but run out Newton's method finds no footing; there it is enough that nothing
            // moves any more.
            if left < 1e-6 {
                break;
            }
        }
        if left >= 1e-6 {
            return Err(Error::no_convergence(
                "a steady state of the stirred reactor",
                left,
            ));
        }
        trim(&feed, &self.reactions, &mut extents);
        let mut outcome =
            Change::by(&feed, reactions(), &extents).outcome(model, p, self.thermal, &extents)?;
        let out = &outcome.outlets[0];
        let time = self.volume / (out.flow * out.state.v());
        outcome
            .report
            .insert("residence_time_s".into(), json!(time));
        Ok(outcome)
    }

    fn pressure(&self, _outlet: usize, p: &[f64], _last: Option<(&[f64], f64)>) -> f64 {
        lowest(p) - self.drop
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct PfrSettings {
    volume: Option<Volume>,
    length: Option<Length>,
    diameter: Option<Length>,
    /// How many tubes of that length and diameter side by side.
    tubes: Option<u32>,
    packing: Option<Packing>,
    reactions: Vec<KineticSettings>,
    operation: Option<Operation>,
    outlet_temperature: Option<Temperature>,
    duty: Option<Power>,
    pressure_drop: Option<Pressure>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Packing {
    particle_diameter: Length,
    void_fraction: f64,
}

/// A tube without mixing along it. A given duty is spread evenly over the volume, a given outlet temperature is
/// reached in a straight line over it, and so is a given pressure drop; in a packed bed the pressure falls by Ergun's
/// equation (Chem. Eng. Prog. 48, 1952, 89).
struct Pfr {
    volume: f64,
    /// Of all tubes together, m²; 0 where only the volume is known.
    area: f64,
    packing: Option<Packing>,
    reactions: Vec<Kinetics>,
    thermal: Thermal,
    drop: f64,
}

pub(super) fn pfr(value: Value, model: &dyn Model) -> Result<Box<dyn Unit>> {
    let s: PfrSettings = settings(value)?;
    let (volume, area) = match (s.volume, s.length, s.diameter) {
        (Some(v), None, None) if s.tubes.is_none() => (positive("volume", v.0)?, 0.0),
        (None, Some(l), Some(d)) => {
            let d = positive("diameter", d.0)?;
            let area = 0.25 * PI * d * d * positive("tubes", f64::from(s.tubes.unwrap_or(1)))?;
            (area * positive("length", l.0)?, area)
        }
        _ => {
            return Err(Error::input(
                "give either volume, or length and diameter (and tubes)",
            ));
        }
    };
    if let Some(packing) = s.packing {
        positive("particle-diameter", packing.particle_diameter.0)?;
        let void = packing.void_fraction;
        if !(void > 0.0 && void < 1.0) {
            return Err(Error::input(format!(
                "void-fraction must be between 0 and 1, not {void}"
            )));
        }
        if area == 0.0 || s.pressure_drop.is_some() {
            return Err(Error::input(
                "packing gives the pressure drop from length and diameter: leave out pressure-drop and volume",
            ));
        }
    }
    Ok(Box::new(Pfr {
        volume,
        area,
        packing: s.packing,
        reactions: kinetics(model, &s.reactions)?,
        thermal: Thermal::new(s.operation, s.outlet_temperature, s.duty)?,
        drop: pressure_drop(s.pressure_drop)?,
    }))
}

impl Pfr {
    /// Pa per m³ of bed.
    fn ergun(&self, model: &dyn Model, packing: Packing, stream: &Stream) -> Result<f64> {
        let mut there = stream.state.phases.iter().filter(|p| p.fraction > 0.0);
        let (Some(phase), None) = (there.next(), there.next()) else {
            return Err(Error::OutOfRange(
                "gas and liquid together in a packed bed: its pressure drop is only known for one phase".into(),
            ));
        };
        let (d, void) = (packing.particle_diameter.0, packing.void_fraction);
        let viscosity = transport::viscosity(model, stream.t(), phase)?;
        let mass = stream.flow * molar_mass(model.compounds(), &phase.x) / self.area;
        let u = stream.flow * phase.v / self.area;
        let solid = 1.0 - void;
        let per_metre = 150.0 * viscosity * solid * solid * u / (void.powi(3) * d * d)
            + 1.75 * solid * mass * u / (void.powi(3) * d);
        Ok(per_metre / self.area)
    }
}

impl Unit for Pfr {
    fn ports(&self) -> Ports {
        PORTS
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let feed = mix(model, inlets, None)?;
        let p_out = lowered(feed.p(), self.drop)?;
        let n = self.reactions.len();
        let reactions = || self.reactions.iter().map(|k| &k.reaction);
        // The extents, then the pressure if it is an unknown.
        let mut y = vec![0.0; n];
        if feed.flow == 0.0 {
            return Change::by(&feed, reactions(), &y).outcome(model, p_out, self.thermal, &y);
        }
        let mut scale = vec![feed.flow; n];
        if self.packing.is_some() {
            y.push(feed.p());
            scale.push(feed.p());
        }
        let pressure =
            |share: f64, y: &[f64]| y.get(n).map_or(feed.p() - self.drop * share, |p| *p);
        let warm = Cell::new(feed.t());
        let place = |share: f64, y: &[f64]| -> Result<Stream> {
            let thermal = match self.thermal {
                Thermal::Duty(q) => Thermal::Duty(q * share),
                Thermal::Temperature(t) => Thermal::Temperature(feed.t() + (t - feed.t()) * share),
                Thermal::Isothermal => Thermal::Isothermal,
            };
            let p = pressure(share, y);
            if p <= 0.0 {
                return Err(Error::OutOfRange(
                    "the pressure runs out before the end of the bed".into(),
                ));
            }
            let mut change = Change::by(&feed, reactions(), &y[..n]).possible()?;
            change.near = warm.get();
            let here = change.settle(model, p, thermal)?.0;
            warm.set(here.t());
            Ok(here)
        };
        let mut stops = Vec::new();
        integrate(
            0.0,
            1.0,
            &mut y,
            &scale,
            1e-7,
            |share, y, d| {
                let here = place(share, y)?;
                for (d, k) in d.iter_mut().zip(&self.reactions) {
                    *d = k.rate(model, &here.state)? * self.volume;
                }
                if let Some(packing) = self.packing {
                    d[n] = -self.ergun(model, packing, &here)? * self.volume;
                }
                Ok(())
            },
            |share, y| stops.push((share, y.to_vec())),
        )?;
        trim(&feed, &self.reactions, &mut y[..n]);
        let mut outcome = Change::by(&feed, reactions(), &y[..n]).outcome(
            model,
            pressure(1.0, &y),
            self.thermal,
            &y[..n],
        )?;
        let mut lists: [Vec<f64>; 3] = Default::default();
        let mut flows = vec![Vec::new(); model.compounds().len()];
        for (share, y) in stops {
            let here = place(share, &y)?;
            for (list, value) in lists
                .iter_mut()
                .zip([share * self.volume, here.t(), here.p()])
            {
                list.push(value);
            }
            flows
                .iter_mut()
                .zip(here.moles())
                .for_each(|(list, m)| list.push(m));
        }
        for (name, list) in [
            "profile_volume_m3",
            "profile_temperature_k",
            "profile_pressure_pa",
        ]
        .iter()
        .zip(lists)
        {
            outcome.report.insert((*name).into(), json!(list));
        }
        let by_name: Map<String, Value> = model
            .compounds()
            .iter()
            .zip(flows)
            .map(|(c, f)| (c.name.clone(), json!(f)))
            .collect();
        outcome
            .report
            .insert("profile_flow_mol_s".into(), Value::Object(by_name));
        Ok(outcome)
    }
}
