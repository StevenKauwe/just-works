//! How a plant is written down.

use crate::quantity::{
    Area, Conductance, Length, MassFlow, MolarEnergy, MolarFlow, Power, Pressure, Temperature,
    Time, Volume,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Everything there is and what is to happen. Quantities take units (`"2 bar"`); a bare number is SI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plant {
    /// How long to simulate, and how often to write down what is going on.
    pub duration: Time,
    pub every: Time,
    /// Error allowed per step, relative.
    #[serde(default = "tolerance")]
    pub tolerance: f64,
    #[serde(default)]
    pub start: Start,
    pub vessels: Vec<Vessel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boundaries: Vec<Boundary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub valves: Vec<Valve>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reliefs: Vec<Relief>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pumps: Vec<Pump>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heaters: Vec<Heater>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exchangers: Vec<Exchanger>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fires: Vec<Fire>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<Reaction>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controllers: Vec<Controller>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedule: Vec<Change>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
}

fn tolerance() -> f64 {
    1e-6
}

/// Where the simulation starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Start {
    /// From the vessels as they are described.
    #[default]
    AsGiven,
    /// From the steady state they settle into, if there is one, before anything in the schedule happens.
    Steady,
}

/// Mole fractions by the compound's name, in any proportion.
pub type Fractions = BTreeMap<String, f64>;

/// A well-mixed vessel. Settings: `t`, if its temperature is held.
/// Measured: `t`, `p`, `level`, `moles`, `x.<compound>` (liquid), `y.<compound>` (vapour), `z.<compound>` (all).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vessel {
    pub name: String,
    pub volume: Volume,
    /// The height of an upright cylinder, if the weight of the liquid is to help push it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<Length>,
    /// What is in it at the start. Without a pressure it is the liquid's bubble pressure, which needs a level.
    pub t: Temperature,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p: Option<Pressure>,
    pub z: Fractions,
    /// The share of the volume that is liquid. The liquid and vapour that `z` splits into then fill the vessel in
    /// this proportion, so `z` as a whole changes. Without it the vessel holds `z` as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
    #[serde(default)]
    pub hold: Hold,
}

/// What is kept constant in a vessel besides the balances.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Hold {
    /// A closed, rigid vessel.
    #[default]
    Nothing,
    /// Whatever heat it takes to keep the temperature is put in or taken out; the results say how much.
    Temperature,
    /// An open tank, or a vessel that breathes: the contents take the volume they need at this pressure.
    Pressure,
    Both,
}

/// The world outside. Settings: `t`, `p`, `z`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boundary {
    pub name: String,
    pub t: Temperature,
    pub p: Pressure,
    pub z: Fractions,
}

/// What an outlet of a vessel takes. Its mouth covers the lowest (liquid) or highest (vapour) hundredth of the
/// vessel, so as the level passes it, it takes some of both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Draw {
    #[default]
    Mixed,
    Liquid,
    Vapor,
}

/// A valve or orifice, by the standard sizing equations for control valves (IEC 60534-2-1): gas expands and chokes.
/// Liquid that boils inside chokes too, and so does a mixture, by the omega method with delayed boiling.
/// Setting: `opening`, 0 to 1. Measured: `flow`, mol/s.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Valve {
    pub name: String,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub draw: Draw,
    /// The flow coefficient: m³/h of water at a pressure drop of 1 bar, fully open.
    pub kv: f64,
    #[serde(default = "one")]
    pub opening: f64,
    #[serde(default)]
    pub characteristic: Characteristic,
    /// The pressure drop, relative to the inlet pressure, at which air chokes it.
    #[serde(default = "choking")]
    pub xt: f64,
    /// The liquid pressure recovery factor `F_L`: a liquid that doesn't boil until the narrowest place chokes at
    /// `F_L² (p₁ − p_boiling)`.
    #[serde(default = "recovery")]
    pub fl: f64,
    /// What it takes from `to` when the pressure there is higher. Without this nothing flows back, and the pipe ends at
    /// the top of `to`: the liquid in there doesn't press against it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backflow: Option<Draw>,
}

fn one() -> f64 {
    1.0
}

fn choking() -> f64 {
    0.7
}

fn recovery() -> f64 {
    0.9
}

/// How the flow coefficient grows with the opening.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Characteristic {
    #[default]
    Linear,
    /// By the same factor for each step of opening, 50 in all, and closed at 0.
    EqualPercentage,
}

/// A safety valve or a rupture disc, which opens by itself at a pressure. For studying what one does to a plant:
/// it is no certified sizing. What goes through is worked out by the omega method with delayed boiling (the basis of
/// ISO 4126-10), and for a gas as an ideal gas through a nozzle. Pressures are absolute and in the vessel it stands on;
/// the pressure behind it doesn't change when it opens.
/// Setting: `opening`, which it changes itself; set to 0 it is stuck until it acts again, and one with a proportional
/// lift for good. Measured: `flow`, mol/s, also written down as `mass_flow`, kg/s.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relief {
    pub name: String,
    /// The vessel it protects.
    pub from: String,
    pub to: String,
    #[serde(default = "vapor")]
    pub draw: Draw,
    /// The pressure at which it opens.
    pub set: Pressure,
    #[serde(default)]
    pub lift: Lift,
    /// How far below `set` a valve that pops closes again, as a share of `set`.
    #[serde(default = "blowdown")]
    pub blowdown: f64,
    /// How far above `set` a proportional one is fully open, as a share of `set`; also where `capacity` is for.
    #[serde(default = "overpressure")]
    pub overpressure: f64,
    /// Of the narrowest place, fully open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
    /// Instead of the area: how much air at 15 °C it blows into the atmosphere at `set` and the overpressure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity: Option<MassFlow>,
    /// What passes over what would pass a perfect nozzle.
    #[serde(default = "gas_discharge")]
    pub gas_discharge: f64,
    #[serde(default = "liquid_discharge")]
    pub liquid_discharge: f64,
}

fn vapor() -> Draw {
    Draw::Vapor
}

fn blowdown() -> f64 {
    0.07
}

fn overpressure() -> f64 {
    0.1
}

fn gas_discharge() -> f64 {
    0.85
}

fn liquid_discharge() -> f64 {
    0.65
}

/// How a relief device opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lift {
    /// All at once, until the pressure is down by the blowdown.
    #[default]
    Pop,
    /// In proportion to the overpressure, as a spring lets it.
    Proportional,
    /// A disc that bursts and stays open.
    Disc,
}

impl Relief {
    /// The rules that open and close it.
    pub(super) fn rules(&self) -> Vec<Rule> {
        let rule = |what: &str, above, below, opening: f64| Rule {
            name: format!("{} {what}", self.name),
            when: format!("{}.p", self.from),
            above,
            below,
            set: BTreeMap::from([(format!("{}.opening", self.name), opening.into())]),
            stop: false,
        };
        let set = self.set.0;
        let open = |what| rule(what, Some(set.into()), None, 1.0);
        match self.lift {
            Lift::Proportional => Vec::new(),
            Lift::Disc => vec![open("bursts")],
            Lift::Pop => vec![
                open("opens"),
                rule(
                    "closes",
                    None,
                    Some((set * (1.0 - self.blowdown)).into()),
                    0.0,
                ),
            ],
        }
    }
}

/// Moves a set flow, whatever the pressures, or what its curve says. One that draws liquid or vapour moves only that, and less of it as its mouth
/// runs dry. Setting: `flow`, or `speed` with a curve. Measured: `flow`, mol/s.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pump {
    pub name: String,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub draw: Draw,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<MolarFlow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<Curve>,
    /// Isentropic efficiency. With it the work of raising the pressure goes into the fluid; without it the flow
    /// arrives with the enthalpy it left with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efficiency: Option<f64>,
}

/// What a centrifugal pump or compressor delivers: `H = head (speed² − (Q / flow)²)`, where `H` is the isentropic work
/// of raising the pressure, as a height, and `Q` the volume it takes in. Nothing flows backwards, and surge is not
/// modelled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Curve {
    /// Against which nothing flows, at the speed 1.
    pub head: Length,
    /// m³/h against no head, at the speed 1.
    pub flow: f64,
    #[serde(default = "one")]
    pub speed: f64,
}

/// A pool fire around the part of a vessel that liquid wets: `43.2 kW · factor · A^0.82` with `A` in m², or 70.9 kW
/// where the burning liquid can't drain away (the formula of API 521). A dry wall is not heated here: it gets hot and
/// may fail, which this doesn't show. Setting: `factor`, 0 before the fire starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fire {
    pub name: String,
    pub vessel: String,
    /// What the liquid wets when the vessel is full; it wets its level's share of that. Without it the vessel is an
    /// upright cylinder of its `height`, its bottom wet too, and the flames reach 7.62 m up from there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
    #[serde(default)]
    pub drainage: Drainage,
    /// 1 for a bare wall, less with insulation.
    #[serde(default = "one")]
    pub factor: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Drainage {
    #[default]
    Good,
    Poor,
}

/// Heat put in (or taken out, if negative). Setting: `duty`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Heater {
    pub name: String,
    pub vessel: String,
    pub duty: Power,
}

/// Heat exchanged with something at temperature `t`: a jacket, or the surroundings. Settings: `ua`, `t`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exchanger {
    pub name: String,
    pub vessel: String,
    pub ua: Conductance,
    pub t: Temperature,
}

/// A reaction in one phase of a vessel, at the rate `k exp(−E/RT) Π cᵢ^orderᵢ` in mol/(m³ s), with the
/// concentrations `c` in mol/m³. A reverse reaction is a reaction of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reaction {
    pub name: String,
    pub vessel: String,
    pub phase: Fluid,
    /// How many of each compound it makes, negative for those it uses up.
    pub stoichiometry: BTreeMap<String, f64>,
    pub k: f64,
    /// The activation energy.
    pub e: MolarEnergy,
    /// The order in each compound; without it, the numbers it uses up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orders: Option<BTreeMap<String, f64>>,
    /// The enthalpy of reaction for ideal gases at 298.15 K, negative when it gives off heat. Without it, from the
    /// compounds' enthalpies of formation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heat: Option<MolarEnergy>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fluid {
    Liquid,
    Vapor,
}

/// A PID controller: `output = gain (error + ∫ error dt / integral) − gain · derivative · d(measured)/dt`, with
/// `error = setpoint − measured`, kept between `min` and `max`. While it is at a limit its integral is led back, so
/// it leaves the limit without delay. It starts from the setting as it is. Setting: `setpoint`. Measured: `output`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controller {
    pub name: String,
    /// What it measures, such as `"drum.level"`.
    pub measure: String,
    /// The setting it moves, such as `"outlet.opening"`; another controller's setpoint makes a cascade.
    pub set: String,
    pub setpoint: Value,
    /// SI units of output per SI unit of error. Negative when more output lowers the measured value.
    pub gain: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integral: Option<Time>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub derivative: Option<Time>,
    /// The time constant of the measurement. A flow, and a derivative, need one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<Time>,
    /// The limits of the output; an opening has 0 and 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<Value>,
}

/// New values for some settings at a time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub at: Time,
    pub set: BTreeMap<String, Value>,
    /// Get there in a straight line over this time, instead of at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<Time>,
}

/// New values for some settings as soon as a measured value passes a limit: a relief valve is a rule that opens a
/// valve above one pressure and another that closes it below a lower one. It acts again once the value has been back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    pub when: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub above: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub below: Option<Value>,
    #[serde(default)]
    pub set: BTreeMap<String, Value>,
    /// End the simulation.
    #[serde(default)]
    pub stop: bool,
}
