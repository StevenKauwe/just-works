//! Unit operations: what stands between the streams.

pub mod column;
mod compressor;
mod crystallizer;
mod exchanger;
mod flash_drum;
mod heater;
mod hydrate_check;
mod integrate;
mod mixer;
mod pipe;
mod pump;
mod reactors;
mod separator;
pub mod shortcut;
mod splitter;
mod valve;

pub(crate) use mixer::flowing;

use crate::models::molar_mass;
use crate::{Equilibrium, Error, Model, PhaseAt, Result, flash};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// Material that flows: how much, and in what state.
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    /// mol/s
    pub flow: f64,
    pub state: Equilibrium,
}

impl Stream {
    pub fn t(&self) -> f64 {
        self.state.t
    }

    pub fn p(&self) -> f64 {
        self.state.p
    }

    /// Mole fractions.
    pub fn z(&self) -> &[f64] {
        &self.state.z
    }

    /// The enthalpy it carries, W, counted from the ideal gases at 298.15 K (no enthalpies of formation).
    pub fn enthalpy(&self) -> f64 {
        self.flow * self.state.h()
    }

    /// mol/s of each compound.
    pub fn moles(&self) -> impl Iterator<Item = f64> {
        self.state.z.iter().map(|z| z * self.flow)
    }

    /// kg/s
    pub fn mass_flow(&self, model: &dyn Model) -> f64 {
        self.flow * molar_mass(model.compounds(), &self.state.z)
    }
}

/// What a unit operation did.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub outlets: Vec<Stream>,
    /// Heat put into the material, W (negative when it is taken out).
    pub heat: f64,
    /// Shaft work put into the material, W (negative when it is taken out).
    pub work: f64,
    /// Made of each compound by reactions, mol/s (negative: used up). Empty where nothing reacts.
    pub made: Vec<f64>,
    /// Heat those reactions release, W: enthalpy of formation that became sensible heat (positive when exothermic).
    pub released: f64,
    /// Anything else worth knowing (stages, efficiencies, conversions, profiles), by plain name with SI values, the
    /// unit in the name where there is one: `"area_m2"`.
    pub report: Map<String, Value>,
}

/// A unit operation with its settings.
///
/// Material balances close to rounding and `Σ outlet enthalpy = Σ inlet enthalpy + heat + work +
/// released` to the flash tolerance: the flowsheet checks every unit after solving it.
pub trait Unit: Send + Sync {
    /// The fewest and most inlets and outlets it can have.
    fn ports(&self) -> Ports;

    /// Work it out. `outlets` is how many outlets are connected, within [`Unit::ports`]. No flow in an inlet is
    /// allowed; every input a unit can't handle is an error, never a panic.
    fn solve(&self, model: &dyn Model, inlets: &[Stream], outlets: usize) -> Result<Outcome>;

    /// The pressure at which `outlet` leaves with the inlets at pressures `p`, infinite where nothing flows: from its
    /// settings, or from `last`, the pressures of the inlets and of this outlet when it was worked out before. With this
    /// a recycle finds out at which pressure its feeds hold it.
    fn pressure(&self, _outlet: usize, p: &[f64], last: Option<(&[f64], f64)>) -> f64 {
        moved(lowest(p), last.map(|(was, gave)| (lowest(was), gave)))
    }

    /// Whether crystals may come in. The flowsheet refuses them to any other unit, which would take them for a fluid.
    fn takes_solids(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ports {
    pub inlets: (usize, usize),
    pub outlets: (usize, usize),
}

impl Ports {
    /// Exactly this many of each.
    pub fn exactly(inlets: usize, outlets: usize) -> Self {
        Ports {
            inlets: (inlets, inlets),
            outlets: (outlets, outlets),
        }
    }
}

/// Every kind of unit, as a flowsheet names it.
pub const KINDS: &[&str] = &[
    "mixer",
    "splitter",
    "component-separator",
    "heater",
    "valve",
    "pump",
    "compressor",
    "expander",
    "flash",
    "crystallizer",
    "hydrate-check",
    "heat-exchanger",
    "pipe",
    "conversion-reactor",
    "equilibrium-reactor",
    "gibbs-reactor",
    "cstr",
    "pfr",
    "column",
    "shortcut-column",
];

/// The unit `kind` with the settings in `settings` (a JSON object, without the keys the flowsheet itself reads).
pub fn parse(kind: &str, settings: Value, model: &dyn Model) -> Result<Box<dyn Unit>> {
    if !settings.is_object() {
        return Err(Error::input(format!(
            "{kind}: the settings must be an object, not {settings}"
        )));
    }
    let unit = match kind {
        "mixer" => mixer::parse(settings),
        "splitter" => splitter::parse(settings),
        "component-separator" => separator::parse(settings, model),
        "heater" => heater::parse(settings),
        "valve" => valve::parse(settings),
        "pump" => pump::parse(settings),
        "compressor" => compressor::parse(settings, compressor::Direction::Up),
        "expander" => compressor::parse(settings, compressor::Direction::Down),
        "flash" => flash_drum::parse(settings),
        "crystallizer" => crystallizer::parse(settings, model),
        "hydrate-check" => hydrate_check::parse(settings),
        "heat-exchanger" => exchanger::parse(settings),
        "pipe" => pipe::parse(settings),
        "conversion-reactor" => reactors::conversion(settings, model),
        "equilibrium-reactor" => reactors::equilibrium(settings, model),
        "gibbs-reactor" => reactors::gibbs(settings, model),
        "cstr" => reactors::cstr(settings, model),
        "pfr" => reactors::pfr(settings, model),
        "column" => column::parse(settings, model),
        "shortcut-column" => shortcut::parse(settings, model),
        _ => {
            return Err(Error::input(format!(
                "no unit is called \"{kind}\"; there are {}",
                KINDS.join(", ")
            )));
        }
    };
    unit.map_err(|e| match e {
        Error::Input(message) => Error::Input(format!("{kind}: {message}")),
        other => other,
    })
}

/// Read a unit's settings.
fn settings<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|e| Error::unread(&e))
}

/// The one of several ways to say the same thing that was given; none or more than one is an error that names them.
fn exactly_one<T, const N: usize>(options: [(&str, Option<T>); N]) -> Result<T> {
    let names = options.each_ref().map(|o| o.0).join(", ");
    let mut given = options.into_iter().filter_map(|(name, x)| Some((name, x?)));
    match (given.next(), given.next()) {
        (Some((_, one)), None) => Ok(one),
        (None, _) => Err(Error::input(format!("give one of {names}"))),
        (Some((a, _)), Some((b, _))) => Err(Error::input(format!(
            "{a} and {b} are both given: give only one of {names}"
        ))),
    }
}

/// An error unless `x` is more than zero.
fn positive(what: &str, x: f64) -> Result<f64> {
    if x > 0.0 && x.is_finite() {
        Ok(x)
    } else {
        Err(Error::input(format!("{what} must be more than 0, not {x}")))
    }
}

/// An error unless `x` is a share: 0 to 1.
fn share(what: &str, x: f64) -> Result<f64> {
    if (0.0..=1.0).contains(&x) {
        Ok(x)
    } else {
        Err(Error::input(format!("{what} must be from 0 to 1, not {x}")))
    }
}

/// A pressure drop from the settings: none if it isn't given, never a rise.
fn pressure_drop(drop: Option<crate::quantity::Pressure>) -> Result<f64> {
    let drop = drop.map_or(0.0, |d| d.0);
    if drop >= 0.0 {
        Ok(drop)
    } else {
        Err(Error::input(format!(
            "pressure-drop must not be negative, but is {drop} Pa"
        )))
    }
}

fn lowest(p: &[f64]) -> f64 {
    p.iter().copied().fold(f64::INFINITY, f64::min)
}

/// The pressure behind a unit that takes the same drop from an inlet at `p` as from the one it had before.
fn moved(p: f64, last: Option<(f64, f64)>) -> f64 {
    last.map_or(p, |(was, gave)| p + (gave - was))
}

/// `p` less `drop`, as long as something is left.
fn lowered(p: f64, drop: f64) -> Result<f64> {
    if drop < p {
        Ok(p - drop)
    } else {
        Err(Error::OutOfRange(format!(
            "a pressure drop of {drop:.6e} Pa is more than the {p:.6e} Pa there is"
        )))
    }
}

/// `state` brought to another pressure and enthalpy (J/mol); itself where nothing changes.
fn at_enthalpy(model: &dyn Model, p: f64, h: f64, state: &Equilibrium) -> Result<Equilibrium> {
    if p == state.p && h == state.h() {
        return Ok(state.clone());
    }
    flash::ph_near(model, p, h, &state.z, state.t)
}

/// `state` brought to another temperature and pressure; itself where nothing changes, which keeps the vapour fraction
/// of a pure compound that boils.
fn at_temperature(model: &dyn Model, t: f64, p: f64, state: &Equilibrium) -> Result<Equilibrium> {
    if t == state.t && p == state.p {
        return Ok(state.clone());
    }
    flash::tp(model, t, p, &state.z)
}

/// A stream of some of the phases of `whole`, which flows at `flow` mol/s. Without any of them in it, no flow in the
/// state of the whole.
fn drawn(whole: &Equilibrium, flow: f64, phases: Vec<&PhaseAt>) -> Stream {
    let part: f64 = phases.iter().map(|p| p.fraction).sum();
    if part <= 0.0 {
        return Stream {
            flow: 0.0,
            // Right at a bubble or dew point: none of it yet, but what it would be made of is known.
            state: phases
                .first()
                .map_or_else(|| whole.clone(), |p| single(whole, p)),
        };
    }
    let mut z = vec![0.0; whole.z.len()];
    let mut taken = Vec::new();
    for phase in phases {
        let fraction = phase.fraction / part;
        z.iter_mut()
            .zip(&phase.x)
            .for_each(|(z, x)| *z += fraction * x);
        taken.push(PhaseAt {
            fraction,
            ..phase.clone()
        });
    }
    Stream {
        flow: flow * part,
        state: Equilibrium {
            t: whole.t,
            p: whole.p,
            z,
            phases: taken,
        },
    }
}

fn single(whole: &Equilibrium, phase: &PhaseAt) -> Equilibrium {
    Equilibrium {
        t: whole.t,
        p: whole.p,
        z: phase.x.clone(),
        phases: vec![PhaseAt {
            fraction: 1.0,
            ..phase.clone()
        }],
    }
}

/// Which of the model's compounds goes by `name`: its name, CAS number or, if only one has it, its formula.
pub(crate) fn find(model: &dyn Model, name: &str) -> Result<usize> {
    let compounds = model.compounds();
    let same = |a: &str| a.eq_ignore_ascii_case(name.trim());
    if let Some(i) = compounds.iter().position(|c| same(&c.name) || same(&c.cas)) {
        return Ok(i);
    }
    let mut by_formula = (0..compounds.len()).filter(|i| compounds[*i].formula == name.trim());
    match (by_formula.next(), by_formula.next()) {
        (Some(i), None) => Ok(i),
        (Some(_), Some(_)) => Err(Error::input(format!(
            "more than one compound has the formula {name}: use its name"
        ))),
        _ => Err(Error::input(format!(
            "\"{name}\" is not one of the compounds here: {}",
            compounds
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}
