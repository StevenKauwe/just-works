use super::{Outcome, Ports, Stream, Unit, at_enthalpy, lowest, positive, settings};
use crate::quantity::Pressure;
use crate::{Error, Model, Result, flash};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    outlet_pressure: Option<Pressure>,
}

/// The share of a flow that is no more than what rounding leaves of one.
const TRACE: f64 = 1e-12;

/// Brings streams together without heat or work, at the lowest of their pressures or below it.
struct Mixer {
    outlet_pressure: Option<f64>,
}

pub(super) fn parse(value: Value) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    Ok(Box::new(Mixer {
        outlet_pressure: s
            .outlet_pressure
            .map(|p| positive("outlet-pressure", p.0))
            .transpose()?,
    }))
}

/// Which of `flows` that meet are more than what rounding leaves of a stream that has run dry in a recycle: only those
/// hold down the pressure of the rest.
pub(crate) fn flowing(flows: &[f64]) -> impl Fn(f64) -> bool + use<> {
    let trace = TRACE * flows.iter().sum::<f64>();
    move |flow| flow > trace
}

/// The lowest pressure of those of `inlets` that flow, or that of the first.
pub(super) fn lowest_flowing(inlets: &[Stream]) -> Option<f64> {
    let flows = flowing(&inlets.iter().map(|s| s.flow).collect::<Vec<_>>());
    let p = inlets.iter().filter(|s| flows(s.flow)).map(Stream::p);
    p.reduce(f64::min).or(inlets.first().map(Stream::p))
}

impl Unit for Mixer {
    fn ports(&self) -> Ports {
        Ports {
            inlets: (1, usize::MAX),
            outlets: (1, 1),
        }
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        Ok(Outcome {
            outlets: vec![mix(model, inlets, self.outlet_pressure)?],
            ..Outcome::default()
        })
    }

    fn pressure(&self, _outlet: usize, p: &[f64], _last: Option<(&[f64], f64)>) -> f64 {
        self.outlet_pressure.unwrap_or(lowest(p))
    }
}

/// All of `inlets` as one stream, at the lowest pressure of those that flow or at `p`.
pub(super) fn mix(model: &dyn Model, inlets: &[Stream], p: Option<f64>) -> Result<Stream> {
    let n = model.compounds().len();
    for s in inlets {
        if !(s.flow >= 0.0 && s.flow.is_finite()) || s.z().len() != n {
            return Err(Error::input(format!("an inlet with {} mol/s", s.flow)));
        }
    }
    let flowing: Vec<&Stream> = inlets.iter().filter(|s| s.flow > 0.0).collect();
    let lowest = lowest_flowing(inlets).ok_or_else(|| Error::input("nothing comes in"))?;
    if let Some(p) = p
        && !flowing.is_empty()
        && p > lowest * (1.0 + 1e-12)
    {
        return Err(Error::OutOfRange(format!(
            "mixing can't raise the pressure from {lowest:.6e} Pa to {p:.6e} Pa"
        )));
    }
    match flowing[..] {
        [] => {
            let first = &inlets[0];
            let state = at_enthalpy(model, p.unwrap_or(lowest), first.state.h(), &first.state)?;
            Ok(Stream { flow: 0.0, state })
        }
        [one] => Ok(Stream {
            flow: one.flow,
            state: at_enthalpy(model, p.unwrap_or(lowest), one.state.h(), &one.state)?,
        }),
        _ => {
            let mut z = vec![0.0; n];
            let (mut flow, mut heat) = (0.0, 0.0);
            for s in &flowing {
                z.iter_mut().zip(s.moles()).for_each(|(z, m)| *z += m);
                flow += s.flow;
                heat += s.enthalpy();
            }
            z.iter_mut().for_each(|z| *z /= flow);
            Ok(Stream {
                flow,
                state: flash::ph(model, p.unwrap_or(lowest), heat / flow, &z)?,
            })
        }
    }
}
