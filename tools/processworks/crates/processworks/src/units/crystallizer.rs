use super::heater::per_mole;
use super::mixer::lowest_flowing;
use super::{
    Outcome, Ports, Stream, Unit, drawn, exactly_one, lowered, lowest, positive, pressure_drop,
    settings, share,
};
use crate::models::molar_mass;
use crate::quantity::{MolarEnergy, Power, Pressure, Temperature};
use crate::solids::{self, Melting, Solid, Target};
use crate::{Equilibrium, Error, Kind, Model, Result};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    temperature: Option<Temperature>,
    vapor_fraction: Option<f64>,
    duty: Option<Power>,
    pressure: Option<Pressure>,
    pressure_drop: Option<Pressure>,
    /// Which compounds may freeze; all that there is data for unless given.
    solids: Option<Vec<String>>,
    /// Melting points and heats of fusion of one's own.
    #[serde(default)]
    melting: BTreeMap<String, MeltingText>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct MeltingText {
    point: Temperature,
    heat: MolarEnergy,
}

/// Cools, heats or evaporates until crystals, liquor and vapour are at equilibrium, and parts them. The outlets are the
/// liquor and the crystals, or the vapour, the liquor and the crystals. The crystals leave dry; send them to another
/// crystallizer to melt or dissolve them again, for no other unit takes them.
struct Crystallizer {
    target: Goal,
    pressure: Option<f64>,
    drop: f64,
    solids: Vec<Solid>,
    /// The compounds nothing says how they freeze, unless the settings say which may.
    unknown: Vec<usize>,
}

enum Goal {
    Temperature(f64),
    VaporFraction(f64),
    Duty(f64),
}

pub(super) fn parse(value: Value, model: &dyn Model) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    let target = exactly_one([
        ("temperature", s.temperature.map(|t| Goal::Temperature(t.0))),
        ("vapor-fraction", s.vapor_fraction.map(Goal::VaporFraction)),
        ("duty", s.duty.map(|q| Goal::Duty(q.0))),
    ])?;
    match target {
        Goal::Temperature(t) => positive("temperature", t)?,
        Goal::VaporFraction(f) => share("vapor-fraction", f)?,
        Goal::Duty(_) => 0.0,
    };
    if s.pressure.is_some() && s.pressure_drop.is_some() {
        return Err(Error::input("give pressure or pressure-drop, not both"));
    }
    let (mut known, mut unknown) = solids::known(model)?;
    for (name, own) in &s.melting {
        let i = super::find(model, name)?;
        let melting = Melting {
            t: own.point.0,
            heat: own.heat.0,
            step: 0.0,
            density: None,
            heat_capacity: None,
        };
        known.retain(|k| k.of[i] == 0.0 || k.of.iter().sum::<f64>() != 1.0);
        unknown.retain(|u| *u != i);
        known.push(Solid::pure(model, i, melting)?);
    }
    if let Some(names) = &s.solids {
        let mut wanted = Vec::new();
        for name in names {
            // A salt stands for all its solids, with and without water.
            let place = super::find(model, name).ok();
            let named = |k: &Solid| {
                k.name.eq_ignore_ascii_case(name) || place.is_some_and(|i| k.main() == i)
            };
            let before = wanted.len();
            wanted.extend(known.iter().filter(|k| named(k)).cloned());
            if wanted.len() == before {
                return Err(Error::input(format!(
                    "how \"{name}\" melts is not known here: give \"melting\": {{\"{name}\": {{\"point\": ..., \"heat\": ...}}}}"
                )));
            }
        }
        (known, unknown) = (wanted, Vec::new());
    }
    Ok(Box::new(Crystallizer {
        target,
        pressure: s.pressure.map(|p| positive("pressure", p.0)).transpose()?,
        drop: pressure_drop(s.pressure_drop)?,
        solids: known,
        unknown,
    }))
}

impl Unit for Crystallizer {
    fn ports(&self) -> Ports {
        Ports {
            inlets: (1, usize::MAX),
            outlets: (2, 3),
        }
    }

    fn takes_solids(&self) -> bool {
        true
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], outlets: usize) -> Result<Outcome> {
        let flowing: Vec<&Stream> = inlets.iter().filter(|s| s.flow > 0.0).collect();
        let first = *flowing.first().unwrap_or(&&inlets[0]);
        let flow: f64 = flowing.iter().map(|s| s.flow).sum();
        let lowest = lowest_flowing(inlets).unwrap_or(first.p());
        let p = match self.pressure {
            Some(p) if p > lowest * (1.0 + 1e-12) => {
                return Err(Error::OutOfRange(format!(
                    "it is at {p:.6e} Pa but what comes in only at {lowest:.6e} Pa"
                )));
            }
            Some(p) => p,
            None => lowered(lowest, self.drop)?,
        };
        let (z, h, t) = if flow > 0.0 {
            let mut z = vec![0.0; first.z().len()];
            for s in &flowing {
                z.iter_mut()
                    .zip(s.moles())
                    .for_each(|(z, m)| *z += m / flow);
            }
            let mean = |f: fn(&Stream) -> f64| flowing.iter().map(|s| f(s) / flow).sum::<f64>();
            (z, mean(Stream::enthalpy), mean(|s| s.flow * s.t()))
        } else {
            (first.z().to_vec(), first.state.h(), first.t())
        };
        let nothing = Stream {
            flow,
            state: first.state.clone(),
        };
        let target = match self.target {
            Goal::Temperature(t) => Target::Temperature(t),
            Goal::VaporFraction(f) => Target::VaporFraction(f),
            Goal::Duty(q) => Target::Enthalpy(h + per_mole(q, &nothing)?),
        };
        let state = solids::reach(model, p, &z, &self.solids, target, t)?;
        let silent = solids::might_freeze(model.compounds(), &self.unknown, &z, state.t);
        if !silent.is_empty() {
            return Err(Error::OutOfRange(format!(
                "nothing here says whether {} freezes at {:.2} K: give its \"melting\" point and heat, or name what may \
                 freeze under \"solids\"",
                silent.join(", "),
                state.t
            )));
        }
        self.outcome(model, &state, flow, h, outlets)
    }

    fn pressure(&self, _outlet: usize, p: &[f64], _last: Option<(&[f64], f64)>) -> f64 {
        self.pressure.unwrap_or(lowest(p) - self.drop)
    }
}

impl Crystallizer {
    fn outcome(
        &self,
        model: &dyn Model,
        state: &Equilibrium,
        flow: f64,
        h: f64,
        outlets: usize,
    ) -> Result<Outcome> {
        let part = |kind: Kind| {
            drawn(
                state,
                flow,
                state.phases.iter().filter(|a| a.kind == kind).collect(),
            )
        };
        let mut out = vec![part(Kind::Liquid), part(Kind::Solid)];
        if outlets == 3 {
            out.insert(0, part(Kind::Vapor));
        } else if state.vapor_fraction() > 0.0 {
            return Err(Error::OutOfRange(format!(
                "{:.1} % of it is vapour at {:.2} K: connect a third outlet, the vapour first",
                100.0 * state.vapor_fraction(),
                state.t
            )));
        }
        let mut crystals = Map::new();
        let mut unchecked = Vec::new();
        for solid in &self.solids {
            let mine = |a: &&crate::PhaseAt| a.kind == Kind::Solid && solid.makes(&a.x);
            let amount: f64 = state
                .phases
                .iter()
                .filter(mine)
                .map(|a| a.fraction * flow * molar_mass(model.compounds(), &a.x))
                .sum();
            if amount > 0.0 {
                crystals.insert(solid.name.clone(), json!(amount));
                if let Some(liquid) = state.liquids().next() {
                    unchecked.extend(solids::unchecked(model, &liquid.x, solid));
                }
            }
        }
        let mut outcome = Outcome {
            outlets: out,
            heat: flow * (state.h() - h),
            ..Outcome::default()
        };
        let mut say = |key: &str, value: Value| outcome.report.insert(key.into(), value);
        say("vapor_fraction", json!(state.vapor_fraction()));
        say(
            "solid_fraction",
            json!(state.solids().map(|a| a.fraction).sum::<f64>()),
        );
        say("crystals_kg_s", crystals.into());
        if !unchecked.is_empty() {
            say("unchecked", json!(unchecked));
        }
        Ok(outcome)
    }
}
