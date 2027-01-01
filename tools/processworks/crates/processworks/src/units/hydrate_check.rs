use super::{Outcome, Ports, Stream, Unit, settings};
use crate::hydrates::{self, Brine};
use crate::{Error, Model, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    /// A salt in the liquid water and its share of the brine's mass, which the model of the stream doesn't have.
    #[serde(default)]
    salt: BTreeMap<String, f64>,
}

/// Lets a stream through as it is and says how far it is from gas hydrates.
struct HydrateCheck {
    brine: Option<Brine>,
}

pub(super) fn parse(value: Value) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    if s.salt.len() > 1 {
        return Err(Error::input("only one salt at a time can be described"));
    }
    let brine = s.salt.iter().next().map(|(n, w)| Brine::new(n, *w));
    Ok(Box::new(HydrateCheck {
        brine: brine.transpose()?,
    }))
}

impl Unit for HydrateCheck {
    fn ports(&self) -> Ports {
        Ports::exactly(1, 1)
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let inlet = &inlets[0];
        let mut outcome = Outcome {
            outlets: vec![inlet.clone()],
            ..Outcome::default()
        };
        let found = hydrates::temperature(model, inlet.p(), inlet.z(), self.brine)?;
        let mut say = |key: &str, value: Value| outcome.report.insert(key.into(), value);
        say(
            "hydrates",
            json!(found.as_ref().is_some_and(|f| f.t > inlet.t())),
        );
        if let Some(f) = found {
            say("formation_temperature_k", json!(f.t));
            say("margin_k", json!(inlet.t() - f.t));
            say("structure", json!(f.structure.name()));
            say("water_per_gas", json!(f.hydration));
            if !f.unchecked.is_empty() {
                say("unchecked", json!(f.unchecked));
            }
        }
        Ok(outcome)
    }
}
