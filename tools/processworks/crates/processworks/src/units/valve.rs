use super::{
    Outcome, Ports, Stream, Unit, at_enthalpy, exactly_one, lowered, lowest, moved, positive,
    pressure_drop, settings,
};
use crate::models::molar_mass;
use crate::quantity::Pressure;
use crate::{Error, Model, Result, choke, numeric};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    outlet_pressure: Option<Pressure>,
    pressure_drop: Option<Pressure>,
    /// m³/h of water at a pressure drop of 1 bar, as far as it is open.
    kv: Option<f64>,
    /// The pressure drop over the inlet pressure at which air chokes it.
    xt: Option<f64>,
    /// The liquid pressure recovery factor.
    fl: Option<f64>,
}

enum Target {
    To(f64),
    By(f64),
    /// A size, m²: `ṁ = c √(ρ Δp)`.
    Size(f64),
}

/// Lets the pressure down at constant enthalpy. Its size follows from the pressures by IEC 60534-2-1 for gas and
/// liquid, with the omega method of [`choke`] for what boils inside, or the pressure behind it from its size.
struct Valve {
    target: Target,
    xt: f64,
    fl: f64,
}

/// m³/h of water at 1 bar in terms of `c`.
const KV: f64 = 1.0 / 3600.0 / 10.0;

pub(super) fn parse(value: Value) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    let target = exactly_one([
        (
            "outlet-pressure",
            s.outlet_pressure.map(|p| Target::To(p.0)),
        ),
        ("pressure-drop", s.pressure_drop.map(|p| Target::By(p.0))),
        ("kv", s.kv.map(|kv| Target::Size(kv * KV))),
    ])?;
    match target {
        Target::To(p) => positive("outlet-pressure", p)?,
        Target::By(_) => pressure_drop(s.pressure_drop)?,
        Target::Size(c) => positive("kv", c)?,
    };
    Ok(Box::new(Valve {
        target,
        xt: positive("xt", s.xt.unwrap_or(0.7))?,
        fl: positive("fl", s.fl.unwrap_or(0.9))?,
    }))
}

impl Unit for Valve {
    fn ports(&self) -> Ports {
        Ports::exactly(1, 1)
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let from = &inlets[0];
        let mass = molar_mass(model.compounds(), from.z());
        // What it would have to pass for each unit of size, as `Inlet::valve` gives it.
        let needs = |c: f64| from.flow * mass / (c * (mass / from.state.v()).sqrt());
        let boiling = choke::boiling(model, &from.state);
        let inlet = match &boiling {
            Ok(b) => choke::inlet(model, &from.state, b.as_ref()),
            Err(e) => Err(e.clone()),
        };
        let most = |inlet: &choke::Inlet| inlet.choking_drop(self.xt, self.fl).min(from.p());
        let p = match self.target {
            Target::To(p) if p > from.p() => {
                return Err(Error::OutOfRange(format!(
                    "a valve can't raise the pressure from {:.6e} Pa to {p:.6e} Pa",
                    from.p()
                )));
            }
            Target::To(p) => p,
            Target::By(drop) => lowered(from.p(), drop)?,
            Target::Size(_) if from.flow == 0.0 => from.p(),
            Target::Size(c) => {
                let inlet = inlet.as_ref().map_err(Error::clone)?;
                let most = most(inlet);
                let best = inlet.valve(most, self.xt, self.fl);
                let want = needs(c);
                if want >= best {
                    return Err(Error::OutOfRange(format!(
                        "it chokes at {:.6} mol/s, less than the {:.6} mol/s that come: that takes a kv of more than \
                         {:.6}",
                        from.flow * best / want,
                        from.flow,
                        c * want / best / KV
                    )));
                }
                // In the logarithm of the drop: the flow is close to its root.
                let low = (1e-3 * want * want).min(1e-3 * most).ln();
                let miss = |x: f64| Ok((inlet.valve(x.exp(), self.xt, self.fl) / want).ln());
                let drop = numeric::root("the drop over the valve", low, most.ln(), 1e-12, miss)?;
                from.p() - drop.exp()
            }
        };
        let mut outcome = Outcome {
            outlets: vec![Stream {
                flow: from.flow,
                state: at_enthalpy(model, p, from.state.h(), &from.state)?,
            }],
            ..Outcome::default()
        };
        // Left out where nothing flows, and for a fluid whose boiling point can't be found.
        if from.flow > 0.0
            && p < from.p()
            && let Ok(inlet) = &inlet
        {
            let drop = from.p() - p;
            let most = most(inlet);
            let kv = needs(1.0) / inlet.valve(drop, self.xt, self.fl) / KV;
            let mut put = |name: &str, value: Value| {
                outcome.report.insert(name.into(), value);
            };
            put("kv", json!(kv));
            put("choked", json!(drop >= most * (1.0 - 1e-9)));
            put("choking_pressure_pa", json!(from.p() - most));
            put("inlet_void_fraction", json!(inlet.void));
        }
        Ok(outcome)
    }

    fn pressure(&self, _outlet: usize, p: &[f64], last: Option<(&[f64], f64)>) -> f64 {
        let p = lowest(p);
        match self.target {
            Target::To(to) => to,
            Target::By(drop) => p - drop,
            _ => moved(p, last.map(|(was, gave)| (lowest(was), gave))),
        }
    }
}
