use super::heater::per_mole;
use super::{
    Outcome, Ports, Stream, Unit, at_enthalpy, exactly_one, lowest, moved, positive, settings,
    share,
};
use crate::models::molar_mass;
use crate::quantity::{Power, Pressure};
use crate::{Equilibrium, Error, Model, Result, flash, transport};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::Cell;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    outlet_pressure: Option<Pressure>,
    /// The higher pressure over the lower.
    pressure_ratio: Option<f64>,
    /// What a compressor takes or an expander gives.
    power: Option<Power>,
    isentropic_efficiency: Option<f64>,
    polytropic_efficiency: Option<f64>,
}

enum Target {
    To(f64),
    Ratio(f64),
    Power(f64),
}

enum Efficiency {
    Isentropic(f64),
    Polytropic(f64),
}

/// Whether the pressure goes up (a compressor) or down (an expander).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Direction {
    Up,
    Down,
}

/// Changes the pressure of a gas with shaft work and no heat. Both paths use the model's own entropy and volume, not an
/// ideal gas with a fixed heat capacity ratio.
struct Compressor {
    direction: Direction,
    target: Target,
    efficiency: Efficiency,
}

pub(super) fn parse(value: Value, direction: Direction) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    let target = exactly_one([
        (
            "outlet-pressure",
            s.outlet_pressure.map(|p| Target::To(p.0)),
        ),
        ("pressure-ratio", s.pressure_ratio.map(Target::Ratio)),
        ("power", s.power.map(|p| Target::Power(p.0))),
    ])?;
    match target {
        Target::To(p) => {
            positive("outlet-pressure", p)?;
        }
        Target::Ratio(r) if !(r >= 1.0 && r.is_finite()) => {
            return Err(Error::input(format!(
                "pressure-ratio is the higher pressure over the lower, so 1 or more, not {r}"
            )));
        }
        Target::Power(p) if p < 0.0 => {
            return Err(Error::input(format!(
                "power is what a compressor takes or an expander gives, so not negative: {p} W"
            )));
        }
        _ => {}
    }
    let efficiency = exactly_one([
        (
            "isentropic-efficiency",
            s.isentropic_efficiency.map(Efficiency::Isentropic),
        ),
        (
            "polytropic-efficiency",
            s.polytropic_efficiency.map(Efficiency::Polytropic),
        ),
    ])?;
    let (Efficiency::Isentropic(e) | Efficiency::Polytropic(e)) = efficiency;
    positive("the efficiency", share("the efficiency", e)?)?;
    Ok(Box::new(Compressor {
        direction,
        target,
        efficiency,
    }))
}

impl Compressor {
    /// `∫ v dp` over the enthalpy it takes: the losses add to a compressor's work and take from an expander's.
    fn useful(&self, efficiency: f64) -> f64 {
        match self.direction {
            Direction::Up => efficiency,
            Direction::Down => 1.0 / efficiency,
        }
    }

    /// The pressure asked for, if it was.
    fn pressure(&self, p: f64) -> Result<Option<f64>> {
        let to = match (&self.target, self.direction) {
            (Target::To(to), _) => *to,
            (Target::Ratio(r), Direction::Up) => p * r,
            (Target::Ratio(r), Direction::Down) => p / r,
            (Target::Power(_), _) => return Ok(None),
        };
        let wrong = match self.direction {
            Direction::Up => to < p,
            Direction::Down => to > p,
        };
        if wrong {
            return Err(Error::OutOfRange(format!(
                "{} from {p:.6e} Pa to {to:.6e} Pa",
                match self.direction {
                    Direction::Up => "a compressor can't lower the pressure",
                    Direction::Down => "an expander can't raise the pressure",
                }
            )));
        }
        Ok(Some(to))
    }

    fn isentropic(&self, model: &dyn Model, inlet: &Stream, e: f64) -> Result<Equilibrium> {
        let from = &inlet.state;
        let k = self.useful(e);
        let along = |p: f64| flash::ps(model, p, from.s(), &from.z);
        if let Some(p) = self.pressure(from.p)? {
            let change = if p == from.p {
                0.0
            } else {
                along(p)?.h() - from.h()
            };
            return at_enthalpy(model, p, from.h() + change / k, from);
        }
        let step = self.step(inlet)?;
        let target = from.h() + k * step;
        // At constant entropy the enthalpy rises with ln p, ever faster (its slope is p v), so Newton's method closes
        // in on it from above.
        let (mut p, mut state) = (from.p, from.clone());
        for _ in 0..60 {
            let miss = target - state.h();
            if miss.abs() <= 1e-9 * (target.abs() + 1e3) {
                return at_enthalpy(model, p, from.h() + step, from);
            }
            p *= (miss / (p * state.v())).clamp(-3.0, 3.0).exp();
            if !(p > 1e-3 && p < 1e12) {
                break;
            }
            state = along(p)?;
        }
        Err(self.too_much(inlet))
    }

    /// Follow the path on which every small step has the same efficiency: `v dp = k dh`, by Runge and Kutta's method
    /// in `ln p` (or in the enthalpy, when that is what is known).
    fn polytropic(&self, model: &dyn Model, inlet: &Stream, e: f64) -> Result<Equilibrium> {
        let from = &inlet.state;
        let k = self.useful(e);
        let warm = Cell::new(from.t);
        let pv = |ln_p: f64, h: f64| -> Result<f64> {
            let p = ln_p.exp();
            let state = flash::ph_near(model, p, h, &from.z, warm.get())?;
            warm.set(state.t);
            Ok(p * state.v())
        };
        let start = from.p.ln();
        if let Some(p) = self.pressure(from.p)? {
            if p == from.p {
                return Ok(from.clone());
            }
            let h = runge_kutta(
                start,
                p.ln(),
                from.h(),
                STEP,
                |ln_p, h| Ok(pv(ln_p, h)? / k),
            )?;
            return at_enthalpy(model, p, h, from);
        }
        let end = from.h() + self.step(inlet)?;
        let stride = STEP * from.p * from.v() / k;
        let ln_p = runge_kutta(from.h(), end, start, stride, |h, ln_p| {
            if !(-7.0..28.0).contains(&ln_p) {
                return Err(self.too_much(inlet));
            }
            Ok(k / pv(ln_p, h)?)
        })?;
        at_enthalpy(model, ln_p.exp(), end, from)
    }

    /// The enthalpy the given power adds, J/mol.
    fn step(&self, inlet: &Stream) -> Result<f64> {
        let Target::Power(power) = self.target else {
            unreachable!("only asked when power is given")
        };
        let step = per_mole(power, inlet)?;
        Ok(match self.direction {
            Direction::Up => step,
            Direction::Down => -step,
        })
    }

    fn too_much(&self, inlet: &Stream) -> Error {
        Error::OutOfRange(format!(
            "no outlet pressure gives that power with {:.6} mol/s",
            inlet.flow
        ))
    }
}

/// How far a step on the polytropic path goes, in `ln p`: the error is below a millionth of the work.
const STEP: f64 = 0.25;

fn runge_kutta(
    from: f64,
    to: f64,
    mut y: f64,
    stride: f64,
    mut f: impl FnMut(f64, f64) -> Result<f64>,
) -> Result<f64> {
    let steps = ((to - from) / stride).abs().ceil().clamp(1.0, 1e4);
    let d = (to - from) / steps;
    for i in 0..steps as usize {
        let x = from + d * i as f64;
        let a = f(x, y)?;
        let b = f(x + 0.5 * d, y + 0.5 * d * a)?;
        let c = f(x + 0.5 * d, y + 0.5 * d * b)?;
        let e = f(x + d, y + d * c)?;
        y += d / 6.0 * (a + 2.0 * (b + c) + e);
    }
    Ok(y)
}

impl Unit for Compressor {
    fn ports(&self) -> Ports {
        Ports::exactly(1, 1)
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let inlet = &inlets[0];
        let state = match self.efficiency {
            Efficiency::Isentropic(e) => self.isentropic(model, inlet, e)?,
            Efficiency::Polytropic(e) => self.polytropic(model, inlet, e)?,
        };
        let change = state.h() - inlet.state.h();
        let mut outcome = Outcome {
            work: inlet.flow * change,
            ..Outcome::default()
        };
        let weight = molar_mass(model.compounds(), inlet.z()) * transport::GRAVITY;
        let r = state.p / inlet.p();
        let mut put = |name: &str, value: f64| {
            outcome.report.insert(name.into(), json!(value));
        };
        put("pressure_ratio", r.max(1.0 / r));
        put("discharge_temperature_k", state.t);
        let ideal = match self.efficiency {
            Efficiency::Isentropic(e) => {
                put("isentropic_efficiency", e);
                change * self.useful(e)
            }
            Efficiency::Polytropic(e) => {
                put("polytropic_efficiency", e);
                put("polytropic_head_m", change.abs() * self.useful(e) / weight);
                let ideal = if state.p == inlet.p() {
                    0.0
                } else {
                    flash::ps(model, state.p, inlet.state.s(), inlet.z())?.h() - inlet.state.h()
                };
                if ideal != 0.0 {
                    let ratio = ideal / change;
                    put(
                        "isentropic_efficiency",
                        match self.direction {
                            Direction::Up => ratio,
                            Direction::Down => 1.0 / ratio,
                        },
                    );
                }
                ideal
            }
        };
        put("isentropic_head_m", ideal.abs() / weight);
        outcome.outlets.push(Stream {
            flow: inlet.flow,
            state,
        });
        Ok(outcome)
    }

    fn pressure(&self, _outlet: usize, p: &[f64], last: Option<(&[f64], f64)>) -> f64 {
        let p = lowest(p);
        match self.target {
            Target::To(to) => to,
            Target::Ratio(r) if self.direction == Direction::Up => p * r,
            Target::Ratio(r) => p / r,
            _ => moved(p, last.map(|(was, gave)| (lowest(was), gave))),
        }
    }
}
