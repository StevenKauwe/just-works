use super::{Outcome, Ports, Stream, Unit, exactly_one, settings, share};
use crate::quantity::{MassFlow, MolarFlow};
use crate::{Error, Model, Result};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    ratios: Option<Vec<f64>>,
    flows: Option<Vec<MolarFlow>>,
    mass_flows: Option<Vec<MassFlow>>,
}

/// How much goes to each outlet but the last, which gets the rest.
enum Parts {
    Shares(Vec<f64>),
    /// mol/s
    Moles(Vec<f64>),
    /// kg/s
    Mass(Vec<f64>),
}

/// Divides a stream into several of the same state.
struct Splitter(Parts);

pub(super) fn parse(value: Value) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    let parts = exactly_one([
        ("ratios", s.ratios.map(Parts::Shares)),
        (
            "flows",
            s.flows
                .map(|f| Parts::Moles(f.iter().map(|f| f.0).collect())),
        ),
        (
            "mass-flows",
            s.mass_flows
                .map(|f| Parts::Mass(f.iter().map(|f| f.0).collect())),
        ),
    ])?;
    let (Parts::Shares(all) | Parts::Moles(all) | Parts::Mass(all)) = &parts;
    if all.is_empty() || all.iter().any(|x| *x < 0.0) {
        return Err(Error::input("a splitter needs parts of zero or more"));
    }
    if let Parts::Shares(all) = &parts {
        for r in all {
            share("each of the ratios", *r)?;
        }
    }
    Ok(Box::new(Splitter(parts)))
}

impl Splitter {
    fn shares(&self, model: &dyn Model, inlet: &Stream, outlets: usize) -> Result<Vec<f64>> {
        let of = |parts: &[f64], total: f64, unit: &str| -> Result<Vec<f64>> {
            let sum: f64 = parts.iter().sum();
            if sum > total * (1.0 + 1e-12) {
                return Err(Error::OutOfRange(format!(
                    "{sum:.6} {unit} are to leave but only {total:.6} {unit} come in"
                )));
            }
            Ok(parts
                .iter()
                .map(|p| if total > 0.0 { p / total } else { 0.0 })
                .collect())
        };
        let mut shares = match &self.0 {
            Parts::Shares(r) if r.len() == outlets => {
                let sum: f64 = r.iter().sum();
                if (sum - 1.0).abs() > 1e-9 {
                    return Err(Error::input(format!(
                        "the ratios add up to {sum}, not 1; leave out the last to give it the rest"
                    )));
                }
                r[..outlets - 1].to_vec()
            }
            Parts::Shares(r) => of(r, 1.0, "parts")?,
            Parts::Moles(f) => of(f, inlet.flow, "mol/s")?,
            Parts::Mass(f) => of(f, inlet.mass_flow(model), "kg/s")?,
        };
        if shares.len() + 1 != outlets {
            return Err(Error::input(format!(
                "{outlets} outlets need {} numbers (the last gets the rest), not {}",
                outlets - 1,
                shares.len()
            )));
        }
        shares.push((1.0 - shares.iter().sum::<f64>()).max(0.0));
        Ok(shares)
    }
}

impl Unit for Splitter {
    fn ports(&self) -> Ports {
        Ports {
            inlets: (1, 1),
            outlets: (2, usize::MAX),
        }
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], outlets: usize) -> Result<Outcome> {
        let inlet = &inlets[0];
        Ok(Outcome {
            outlets: self
                .shares(model, inlet, outlets)?
                .into_iter()
                .map(|share| Stream {
                    flow: inlet.flow * share,
                    state: inlet.state.clone(),
                })
                .collect(),
            ..Outcome::default()
        })
    }
}
