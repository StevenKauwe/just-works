use super::{
    Outcome, Ports, Stream, Unit, at_enthalpy, at_temperature, exactly_one, lowered, lowest,
    positive, pressure_drop, settings, share,
};
use crate::quantity::{Power, Pressure, Temperature, TemperatureStep};
use crate::{Equilibrium, Error, Model, Result, flash};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    outlet_temperature: Option<Temperature>,
    temperature_step: Option<TemperatureStep>,
    vapor_fraction: Option<f64>,
    duty: Option<Power>,
    pressure_drop: Option<Pressure>,
}

/// Where heating or cooling ends.
pub(super) enum Target {
    /// K
    Temperature(f64),
    /// K, from the temperature at the inlet
    Step(f64),
    /// Share of the moles
    VaporFraction(f64),
    /// W into the material
    Duty(f64),
}

impl Target {
    /// Bring `feed` to the target at the pressure `p`: its state there and the heat that takes, W.
    pub(super) fn reach(
        &self,
        model: &dyn Model,
        feed: &Stream,
        p: f64,
    ) -> Result<(Equilibrium, f64)> {
        let state = match *self {
            Target::Temperature(t) => at_temperature(model, t, p, &feed.state)?,
            Target::Step(step) => at_temperature(model, feed.t() + step, p, &feed.state)?,
            Target::VaporFraction(f) => flash::pv(model, p, f, feed.z())?,
            Target::Duty(duty) => {
                let state = at_enthalpy(
                    model,
                    p,
                    feed.state.h() + per_mole(duty, feed)?,
                    &feed.state,
                )?;
                return Ok((state, duty));
            }
        };
        let heat = feed.flow * (state.h() - feed.state.h());
        Ok((state, heat))
    }
}

/// J/mol from W; no flow can't take up any.
pub(super) fn per_mole(power: f64, feed: &Stream) -> Result<f64> {
    if power == 0.0 {
        Ok(0.0)
    } else if feed.flow > 0.0 {
        Ok(power / feed.flow)
    } else {
        Err(Error::OutOfRange(format!(
            "nothing flows that could take up {power} W"
        )))
    }
}

/// Heats or cools: positive duty heats.
struct Heater {
    target: Target,
    drop: f64,
}

pub(super) fn parse(value: Value) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    let target = exactly_one([
        (
            "outlet-temperature",
            s.outlet_temperature.map(|t| Target::Temperature(t.0)),
        ),
        (
            "temperature-step",
            s.temperature_step.map(|t| Target::Step(t.0)),
        ),
        (
            "vapor-fraction",
            s.vapor_fraction.map(Target::VaporFraction),
        ),
        ("duty", s.duty.map(|q| Target::Duty(q.0))),
    ])?;
    match target {
        Target::Temperature(t) => positive("outlet-temperature", t)?,
        Target::VaporFraction(f) => share("vapor-fraction", f)?,
        _ => 0.0,
    };
    Ok(Box::new(Heater {
        target,
        drop: pressure_drop(s.pressure_drop)?,
    }))
}

impl Unit for Heater {
    fn ports(&self) -> Ports {
        Ports::exactly(1, 1)
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let inlet = &inlets[0];
        let p = lowered(inlet.p(), self.drop)?;
        let (state, heat) = self.target.reach(model, inlet, p)?;
        Ok(Outcome {
            outlets: vec![Stream {
                flow: inlet.flow,
                state,
            }],
            heat,
            ..Outcome::default()
        })
    }

    fn pressure(&self, _outlet: usize, p: &[f64], _last: Option<(&[f64], f64)>) -> f64 {
        lowest(p) - self.drop
    }
}
