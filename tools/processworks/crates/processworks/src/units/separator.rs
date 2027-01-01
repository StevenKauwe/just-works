use super::{
    Outcome, Ports, Stream, Unit, at_temperature, find, lowered, lowest, pressure_drop, settings,
    share,
};
use crate::quantity::Pressure;
use crate::{Model, Result, flash};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    /// By compound: the share of it that leaves by the first outlet.
    recoveries: BTreeMap<String, f64>,
    /// The same for every compound not named.
    #[serde(default)]
    other_recovery: f64,
    pressure_drop: Option<Pressure>,
}

/// Takes a mixture apart by compound, however that is done: both outlets have the temperature of the inlet, and the
/// heat is what that takes.
struct Separator {
    recoveries: Vec<f64>,
    drop: f64,
}

pub(super) fn parse(value: Value, model: &dyn Model) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    let mut recoveries = vec![share("other-recovery", s.other_recovery)?; model.compounds().len()];
    for (name, recovery) in &s.recoveries {
        recoveries[find(model, name)?] = share(&format!("the recovery of {name}"), *recovery)?;
    }
    Ok(Box::new(Separator {
        recoveries,
        drop: pressure_drop(s.pressure_drop)?,
    }))
}

impl Unit for Separator {
    fn ports(&self) -> Ports {
        Ports::exactly(1, 2)
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let inlet = &inlets[0];
        let p = lowered(inlet.p(), self.drop)?;
        let outlet = |part: &dyn Fn(f64) -> f64| -> Result<Stream> {
            let moles: Vec<f64> = inlet
                .moles()
                .zip(&self.recoveries)
                .map(|(m, r)| m * part(*r))
                .collect();
            let flow: f64 = moles.iter().sum();
            // All of it, or none: the composition stays.
            let whole = flow == 0.0 || flow >= inlet.flow * (1.0 - 1e-15);
            let state = if whole {
                at_temperature(model, inlet.t(), p, &inlet.state)?
            } else {
                flash::tp(model, inlet.t(), p, &moles)?
            };
            Ok(Stream { flow, state })
        };
        let outlets = vec![outlet(&|r| r)?, outlet(&|r| 1.0 - r)?];
        let heat = outlets.iter().map(Stream::enthalpy).sum::<f64>() - inlet.enthalpy();
        Ok(Outcome {
            outlets,
            heat,
            ..Outcome::default()
        })
    }

    fn pressure(&self, _outlet: usize, p: &[f64], _last: Option<(&[f64], f64)>) -> f64 {
        lowest(p) - self.drop
    }
}
