//! What the tests of units share.
#![allow(dead_code)] // each test binary uses its own part

use processworks::models::cubic::{Cubic, Kind};
use processworks::units::{Outcome, Stream, parse};
use processworks::{Compound, Model, Result, compounds, flash};
use serde_json::Value;

/// From the database, under the name asked for.
pub fn compound(name: &str) -> Compound {
    Compound {
        name: name.into(),
        ..compounds::find(name).unwrap()
    }
}

/// Peng and Robinson's equation without interactions.
pub fn pr(names: &[&str]) -> Cubic {
    Cubic::new(Kind::Pr, names.iter().map(|n| compound(n)).collect()).unwrap()
}

pub fn stream(model: &dyn Model, flow: f64, t: f64, p: f64, z: &[f64]) -> Stream {
    let state = flash::tp(model, t, p, z).unwrap();
    Stream { flow, state }
}

pub fn run(
    model: &dyn Model,
    kind: &str,
    settings: Value,
    inlets: &[Stream],
    outlets: usize,
) -> Result<Outcome> {
    parse(kind, settings, model)?.solve(model, inlets, outlets)
}

pub fn reported(outcome: &Outcome, name: &str) -> f64 {
    outcome.report[name]
        .as_f64()
        .unwrap_or_else(|| panic!("{name} is no number"))
}

#[track_caller]
pub fn near(got: f64, want: f64, relative: f64) {
    assert!(
        (got - want).abs() <= relative * want.abs(),
        "got {got}, want {want}: off by {:.2e}",
        (got / want - 1.0).abs()
    );
}

/// What doesn't add up: moles of each compound, mass made of nothing, or energy.
pub fn unbalanced(model: &dyn Model, inlets: &[Stream], out: &Outcome) -> Option<String> {
    let total: f64 = inlets.iter().map(|s| s.flow).sum();
    let mut mass = 0.0;
    for (i, c) in model.compounds().iter().enumerate() {
        let sum = |s: &[Stream]| -> f64 { s.iter().map(|s| s.flow * s.z()[i]).sum() };
        let made = out.made.get(i).copied().unwrap_or(0.0);
        mass += made * c.molar_mass;
        let gap = sum(inlets) + made - sum(&out.outlets);
        if gap.abs() > 1e-10 * total {
            return Some(format!("{} off by {gap:.2e} mol/s", c.name));
        }
    }
    if mass.abs() > 1e-6 * total {
        return Some(format!("{mass:.2e} kg/s out of nothing"));
    }
    let heat = |s: &[Stream]| -> f64 { s.iter().map(Stream::enthalpy).sum() };
    let gap = heat(inlets) + out.heat + out.work + out.released - heat(&out.outlets);
    let size = heat(inlets).abs() + out.heat.abs() + out.work.abs() + out.released.abs();
    if gap.abs() > 1e-8 * (size + 1e3 * total) || gap.is_nan() {
        return Some(format!("{gap:.2e} W of {size:.2e}"));
    }
    None
}
