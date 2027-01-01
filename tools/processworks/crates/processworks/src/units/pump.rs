use super::heater::per_mole;
use super::{
    Outcome, Ports, Stream, Unit, at_enthalpy, exactly_one, lowest, moved, positive, settings,
    share,
};
use crate::models::molar_mass;
use crate::quantity::{Power, Pressure};
use crate::{Error, Model, Result, flash, transport};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    outlet_pressure: Option<Pressure>,
    pressure_rise: Option<Pressure>,
    power: Option<Power>,
    efficiency: f64,
}

enum Target {
    To(f64),
    By(f64),
    Power(f64),
}

/// Raises the pressure of a liquid, whose volume it takes as constant: the work is `v Δp / efficiency`. What
/// compresses noticeably (a gas, a dense fluid near its critical point) is for the compressor.
struct Pump {
    target: Target,
    efficiency: f64,
}

pub(super) fn parse(value: Value) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    let target = exactly_one([
        (
            "outlet-pressure",
            s.outlet_pressure.map(|p| Target::To(p.0)),
        ),
        ("pressure-rise", s.pressure_rise.map(|p| Target::By(p.0))),
        ("power", s.power.map(|p| Target::Power(p.0))),
    ])?;
    if let Target::By(x) | Target::Power(x) = target
        && x < 0.0
    {
        return Err(Error::input(format!("a pump can't add {x}")));
    }
    Ok(Box::new(Pump {
        target,
        efficiency: positive("efficiency", share("efficiency", s.efficiency)?)?,
    }))
}

impl Unit for Pump {
    fn ports(&self) -> Ports {
        Ports::exactly(1, 1)
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let inlet = &inlets[0];
        if inlet.flow > 0.0 && inlet.state.vapor_fraction() > 0.0 {
            return Err(Error::OutOfRange(format!(
                "a pump needs a liquid, but {:.4} of what comes in is vapour",
                inlet.state.vapor_fraction()
            )));
        }
        let v = inlet.state.v();
        let rise = match self.target {
            Target::To(p) if p < inlet.p() => {
                return Err(Error::OutOfRange(format!(
                    "a pump can't lower the pressure from {:.6e} Pa to {p:.6e} Pa",
                    inlet.p()
                )));
            }
            Target::To(p) => p - inlet.p(),
            Target::By(rise) => rise,
            Target::Power(power) => per_mole(power, inlet)? * self.efficiency / v,
        };
        // Where nothing flows there may be gas, which must not be heated as if it were pumped.
        let work = if inlet.flow > 0.0 {
            v * rise / self.efficiency
        } else {
            0.0
        };
        let state = at_enthalpy(
            model,
            inlet.p() + rise,
            inlet.state.h() + work,
            &inlet.state,
        )?;
        let weight = molar_mass(model.compounds(), inlet.z()) * transport::GRAVITY;
        let mut outcome = Outcome {
            outlets: vec![Stream {
                flow: inlet.flow,
                state,
            }],
            work: inlet.flow * work,
            ..Outcome::default()
        };
        let report = &mut outcome.report;
        report.insert("pressure_rise_pa".into(), json!(rise));
        report.insert("head_m".into(), json!(v * rise / weight));
        // Left out for a liquid that has no bubble point at its temperature.
        if let Ok(boiling) = flash::tv(model, inlet.t(), 0.0, inlet.z()) {
            let npsh = (inlet.p() - boiling.p) * v / weight;
            report.insert("npsh_available_m".into(), json!(npsh));
        }
        Ok(outcome)
    }

    fn pressure(&self, _outlet: usize, p: &[f64], last: Option<(&[f64], f64)>) -> f64 {
        let p = lowest(p);
        match self.target {
            Target::To(to) => to,
            Target::By(rise) => p + rise,
            _ => moved(p, last.map(|(was, gave)| (lowest(was), gave))),
        }
    }
}
