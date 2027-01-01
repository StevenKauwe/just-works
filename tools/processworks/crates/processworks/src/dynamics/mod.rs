//! Processes over time: vessels that fill, drain, heat, react and blow down, the valves and pumps between them, and
//! the controllers that keep them in place.
//!
//! A [`Plant`] says what there is, usually as JSON, and [`simulate`] works out what happens:
//!
//! - A **vessel** has a fixed volume. Its state is the moles of every compound in it and its internal energy, so its
//!   temperature, pressure, phases and level follow from an equilibrium at that energy and volume ([`contents`]). It
//!   can also be held at a temperature, a pressure or both.
//! - A **boundary** is the world outside: a supply or a sink at a given temperature, pressure and composition.
//! - **Valves** pass what the pressure difference drives, choked or not; **pumps** (compressors too) move a set flow or
//!   follow a curve.
//! - **Reliefs** are safety valves and rupture discs, which open by themselves, and **fires** heat the wet part of a
//!   vessel. Both are for studying what happens, not for sizing equipment that people depend on.
//! - **Heaters**, **exchangers** (heat loss is one) and **reactions** act on one vessel.
//! - **Controllers** (PID) move a setting to keep a measured value at its setpoint, a **schedule** changes settings
//!   at given times and **rules** change them when a measured value passes a limit.
//!
//! Settings and measured values go by name, `"object.setting"`: `"feed.t"`, `"outlet.opening"`, `"drum.level"`.
//!
//! A file for [`Simulation`] is a plant with its `compounds` and `model`, given as in a flowsheet.
//!
//! What it leaves out: flows are quasi-steady (no momentum, no water hammer), each vessel is well mixed and at
//! equilibrium, and a junction without volume needs a small vessel, as does a pipe whose contents matter. Boiling
//! liquid doesn't swell up to a vapour outlet, so a relief valve on top passes vapour until the level reaches it. The
//! liquid of an activity coefficient model (`"nrtl"`, `"ideal"` ...) can't be compressed, so such a vessel can't be
//! filled to the brim: that is an error, and takes an equation of state. Rules look at every step in several places,
//! so what they miss is a limit passed and passed back within a small part of one; a smaller `tolerance` makes for
//! shorter steps. A controller so fast that it slams a valve open and shut needs the usual tolerance, not a looser
//! one: with 1e-3 it can run out of steps.

pub mod contents;
mod file;
mod network;
mod plant;
mod run;
pub mod stiff;

pub use file::Simulation;
pub use plant::{
    Boundary, Change, Characteristic, Controller, Curve, Drainage, Draw, Exchanger, Fire, Fluid,
    Heater, Hold, Lift, Plant, Pump, Reaction, Relief, Rule, Start, Valve, Vessel,
};
pub use run::{Column, EnergyBalance, Event, History, MoleBalance, simulate};
