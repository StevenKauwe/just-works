use super::heater::Target;
use super::mixer::mix;
use super::{
    Outcome, Ports, Stream, Unit, drawn, exactly_one, lowered, lowest, positive, pressure_drop,
    settings, share,
};
use crate::quantity::{Power, Pressure, Temperature};
use crate::{Error, Model, Result};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    temperature: Option<Temperature>,
    vapor_fraction: Option<f64>,
    duty: Option<Power>,
    pressure: Option<Pressure>,
    pressure_drop: Option<Pressure>,
}

/// A drum in which vapour and liquid part. The outlets are the vapour and the liquid; with a third outlet the lighter
/// and the heavier liquid leave apart (a single liquid leaves by the second).
struct Drum {
    target: Target,
    /// The pressure, or else the drop from the lowest inlet.
    pressure: Option<f64>,
    drop: f64,
}

pub(super) fn parse(value: Value) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    let target = exactly_one([
        (
            "temperature",
            s.temperature.map(|t| Target::Temperature(t.0)),
        ),
        (
            "vapor-fraction",
            s.vapor_fraction.map(Target::VaporFraction),
        ),
        ("duty", s.duty.map(|q| Target::Duty(q.0))),
    ])?;
    match target {
        Target::Temperature(t) => positive("temperature", t)?,
        Target::VaporFraction(f) => share("vapor-fraction", f)?,
        _ => 0.0,
    };
    if s.pressure.is_some() && s.pressure_drop.is_some() {
        return Err(Error::input("give pressure or pressure-drop, not both"));
    }
    Ok(Box::new(Drum {
        target,
        pressure: s.pressure.map(|p| positive("pressure", p.0)).transpose()?,
        drop: pressure_drop(s.pressure_drop)?,
    }))
}

impl Unit for Drum {
    fn ports(&self) -> Ports {
        Ports {
            inlets: (1, usize::MAX),
            outlets: (2, 3),
        }
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], outlets: usize) -> Result<Outcome> {
        let feed = mix(model, inlets, None)?;
        let p = match self.pressure {
            Some(p) if p > feed.p() * (1.0 + 1e-12) => {
                return Err(Error::OutOfRange(format!(
                    "the drum is at {p:.6e} Pa but what comes in only at {:.6e} Pa",
                    feed.p()
                )));
            }
            Some(p) => p,
            None => lowered(feed.p(), self.drop)?,
        };
        let (state, heat) = self.target.reach(model, &feed, p)?;
        let mut out = vec![drawn(
            &state,
            feed.flow,
            state.vapor().into_iter().collect(),
        )];
        if outlets == 2 {
            out.push(drawn(&state, feed.flow, state.liquids().collect()));
        } else {
            out.push(drawn(&state, feed.flow, state.liquids().take(1).collect()));
            out.push(drawn(&state, feed.flow, state.liquids().skip(1).collect()));
        }
        let mut outcome = Outcome {
            outlets: out,
            heat,
            ..Outcome::default()
        };
        outcome
            .report
            .insert("vapor_fraction".into(), json!(state.vapor_fraction()));
        Ok(outcome)
    }

    fn pressure(&self, _outlet: usize, p: &[f64], _last: Option<(&[f64], f64)>) -> f64 {
        self.pressure.unwrap_or(lowest(p) - self.drop)
    }
}
