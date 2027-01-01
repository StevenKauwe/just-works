use super::integrate::integrate;
use super::{Outcome, Ports, Stream, Unit, positive, settings};
use crate::models::molar_mass;
use crate::quantity::{HeatTransfer, Length, Temperature};
use crate::transport::{self, GRAVITY};
use crate::{Equilibrium, Error, Model, R, Result, flash};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cell::Cell;
use std::f64::consts::PI;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    length: Length,
    /// Inside.
    diameter: Length,
    /// Of the wall; commercial steel if not given.
    roughness: Option<Length>,
    /// How much higher the outlet is than the inlet.
    elevation: Option<Length>,
    /// From the fluid to the surroundings, on the inside area.
    heat_transfer_coefficient: Option<HeatTransfer>,
    ambient_temperature: Option<Temperature>,
}

/// A straight pipe of constant slope, for one phase or for gas and liquid together.
///
/// Pressure falls by friction, height and acceleration. For gas and liquid together friction and height are those of
/// Beggs and Brill (J. Pet. Technol. 25, 1973, 607, with the flow map of 1977). Down a slope liquid may run ahead of
/// the gas as a film that gravity pulls and the wall holds back; its weight then doesn't raise the pressure, which that
/// correlation doesn't know. So on the way down the film is worked out too ([`Pipe::film`]), and counts where it leaves
/// the lower pressure.
///
/// Enthalpy changes by the heat through the wall and by the height, which counts as work. It includes the kinetic
/// energy, and so does that of the streams: a gas that goes fast is colder in the pipe than where it comes to rest.
/// Both phases count as equally fast for that and for the acceleration. The step along the pipe adapts itself.
struct Pipe {
    length: f64,
    diameter: f64,
    roughness: f64,
    elevation: f64,
    /// W/(m² K) and K
    wall: Option<(f64, f64)>,
}

pub(super) fn parse(value: Value) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    let length = positive("length", s.length.0)?;
    let elevation = s.elevation.map_or(0.0, |e| e.0);
    if elevation.abs() > length {
        return Err(Error::input(format!(
            "a pipe of {length} m can't rise by {elevation} m"
        )));
    }
    let roughness = s.roughness.map_or(4.6e-5, |r| r.0);
    let diameter = positive("diameter", s.diameter.0)?;
    if !(0.0..0.1 * diameter).contains(&roughness) {
        return Err(Error::input(format!(
            "a roughness of {roughness} m in a pipe of {diameter} m"
        )));
    }
    let wall = match (s.heat_transfer_coefficient, s.ambient_temperature) {
        (Some(u), Some(t)) => Some((
            positive("heat-transfer-coefficient", u.0)?,
            positive("ambient-temperature", t.0)?,
        )),
        (None, None) => None,
        _ => {
            return Err(Error::input(
                "heat through the wall needs both heat-transfer-coefficient and ambient-temperature",
            ));
        }
    };
    Ok(Box::new(Pipe {
        length,
        diameter,
        roughness,
        elevation,
        wall,
    }))
}

/// How gas and liquid flow at one place.
struct Flow {
    pattern: &'static str,
    /// The share of the pipe that is liquid.
    holdup: f64,
    /// m/s, both phases together
    velocity: f64,
    /// Pa/m by friction and by height
    friction: f64,
    height: f64,
}

/// What the phases are like at one place.
#[derive(Clone, Copy)]
struct Fluids {
    /// m³/s
    gas: f64,
    liquid: f64,
    /// kg/m³
    gas_density: f64,
    liquid_density: f64,
    /// Pa s
    gas_viscosity: f64,
    liquid_viscosity: f64,
    /// N/m
    tension: f64,
}

impl Pipe {
    fn fluids(&self, model: &dyn Model, flow: f64, state: &Equilibrium) -> Result<Fluids> {
        let mut f = Fluids {
            gas: 0.0,
            liquid: 0.0,
            gas_density: 0.0,
            liquid_density: 0.0,
            gas_viscosity: 0.0,
            liquid_viscosity: 0.0,
            tension: 0.0,
        };
        let both = state.vapor_fraction() > 0.0 && state.vapor_fraction() < 1.0;
        if let Some(gas) = state.vapor().filter(|g| g.fraction > 0.0) {
            f.gas = flow * gas.fraction * gas.v;
            f.gas_density = transport::density(model, gas);
            f.gas_viscosity = transport::viscosity(model, state.t, gas)?;
        }
        // Two liquids flow as one, with the mean by volume of their properties.
        let volume: f64 = state.liquids().map(|l| l.fraction * l.v).sum();
        f.liquid = flow * volume;
        for l in state.liquids().filter(|l| l.fraction > 0.0) {
            let part = l.fraction * l.v / volume;
            f.liquid_density += part * transport::density(model, l);
            f.liquid_viscosity += part * transport::viscosity(model, state.t, l)?;
            if both && self.elevation != 0.0 {
                f.tension += part * transport::surface_tension(model, state.t, l)?;
            }
        }
        Ok(f)
    }

    fn flow(&self, f: Fluids) -> Flow {
        let area = 0.25 * PI * self.diameter * self.diameter;
        let velocity = (f.gas + f.liquid) / area;
        let sine = self.elevation / self.length;
        // The liquid's share if both phases went at the same speed.
        let inlet = f.liquid / (f.gas + f.liquid);
        let mix = |a: f64, b: f64, part: f64| a * part + b * (1.0 - part);
        let density = mix(f.liquid_density, f.gas_density, inlet);
        let viscosity = mix(f.liquid_viscosity, f.gas_viscosity, inlet);
        let reynolds = density * velocity * self.diameter / viscosity;
        let smooth = transport::friction_factor(reynolds, self.roughness / self.diameter);
        let (pattern, holdup, more) = if inlet == 0.0 || inlet == 1.0 {
            ("single phase", inlet, 1.0)
        } else {
            let froude = velocity * velocity / (GRAVITY * self.diameter);
            let number = if sine == 0.0 {
                0.0
            } else {
                f.liquid / area * (f.liquid_density / (GRAVITY * f.tension)).powf(0.25)
            };
            let (pattern, holdup) = holdup(inlet, froude, number, sine);
            let y = inlet / (holdup * holdup);
            let s = if y > 1.0 && y < 1.2 {
                (2.2 * y - 1.2).ln()
            } else {
                let l = y.ln();
                l / (-0.0523 + l * (3.182 + l * (-0.8725 + 0.01853 * l * l)))
            };
            (pattern, holdup, s.exp())
        };
        let weight = |holdup: f64| mix(f.liquid_density, f.gas_density, holdup) * GRAVITY * sine;
        let friction = smooth * more * density * velocity * velocity / (2.0 * self.diameter);
        let mut flow = Flow {
            pattern,
            holdup,
            velocity,
            friction,
            height: weight(holdup),
        };
        if inlet > 0.0 && inlet < 1.0 && sine < STEEP[0] {
            // The film takes over from the correlation as the slope gets steep, and gives way as it fills the pipe.
            if let Some((film, falls)) = self.film(&f, sine) {
                let part = ease((sine - STEEP[0]) / (STEEP[1] - STEEP[0]))
                    * ease((FILM[1] - film) / (FILM[1] - FILM[0]));
                let more = part * (falls - flow.friction - flow.height);
                if more > 0.0 {
                    let total = flow.friction + flow.height + more;
                    flow.holdup = part * film + (1.0 - part) * holdup;
                    flow.height = weight(flow.holdup);
                    flow.friction = total - flow.height;
                    let fast = f.liquid / area > FILLS[0] * (GRAVITY * self.diameter).sqrt();
                    if part > 0.5 {
                        flow.pattern = if fast && inlet > FILLS[1] {
                            "falling film or full pipe"
                        } else {
                            "falling film"
                        };
                    }
                }
            }
        }
        flow
    }

    /// What of this two-phase flow is far from anything the method was measured on.
    fn beyond(&self, patterns: &[&str]) -> Vec<&'static str> {
        let mut out = Vec::new();
        if patterns.iter().all(|p| *p == "single phase") {
            return out;
        }
        if self.diameter > 0.3 {
            out.push("two phases in a pipe wider than 0.3 m: the method comes from pipes of 25 and 38 mm");
        }
        let sine = self.elevation / self.length;
        let filled = |p: &&str| !["single phase", "falling film"].contains(p);
        if sine < STEEP[1] && patterns.iter().any(filled) {
            out.push("gas and liquid that fill a pipe going steeply down: the pressure can be off by the weight of the liquid");
        }
        out
    }

    /// Liquid running down the wall around a core of gas: the film's share of the pipe and the pressure drop, Pa/m, at
    /// which the forces on both balance. The wall holds the film back as it does a full pipe of the same hydraulic
    /// diameter, and the waves on the film make the gas feel a wall that is rougher by Wallis's factor 1 + 300 δ/D
    /// (One-dimensional Two-phase Flow, 1969). `None` for a film that fills more than half of the pipe.
    fn film(&self, f: &Fluids, sine: f64) -> Option<(f64, f64)> {
        let d = self.diameter;
        let area = 0.25 * PI * d * d;
        // Pa/m: what the gas loses, and what the film loses less that.
        let forces = |film: f64| {
            let core = (1.0 - film).sqrt();
            let (gas, liquid) = (f.gas / area / (1.0 - film), f.liquid / area / film);
            let wall = transport::friction_factor(
                f.liquid_density * liquid * d * film / f.liquid_viscosity,
                self.roughness / d,
            ) * f.liquid_density
                * liquid
                * liquid
                / 8.0;
            let waves =
                transport::friction_factor(f.gas_density * gas * d * core / f.gas_viscosity, 0.0)
                    * (1.0 + 150.0 * (1.0 - core));
            let slip = gas - liquid;
            let drag = waves * f.gas_density * slip * slip.abs() / 8.0;
            let gas = 4.0 * drag / (d * core) + f.gas_density * GRAVITY * sine;
            let film = 4.0 * (wall - drag * core) / (d * film) + f.liquid_density * GRAVITY * sine;
            (gas, film - gas)
        };
        let (mut thin, mut thick) = (1e-6f64, 0.5f64);
        if forces(thick).1 > 0.0 {
            return None;
        }
        // Halving, for the root is sharp and friction factors are cheap.
        while thick / thin > 1.0 + 1e-13 {
            let film = (thin * thick).sqrt();
            if film <= thin || film >= thick {
                break;
            }
            if forces(film).1 > 0.0 {
                thin = film;
            } else {
                thick = film;
            }
        }
        Some((thick, forces(thick).0))
    }
}

/// The sines between which a slope down gets steep enough for a film: 5 and 15 degrees.
const STEEP: [f64; 2] = [-0.087_155_742_7, -0.258_819_045_1];
/// The shares of the pipe between which a film gives way to flow that fills it. Water in 38 mm still ran as a film at
/// 0.35 of the pipe.
const FILM: [f64; 2] = [0.35, 0.5];
/// Water in 38 mm that came faster than this times √(g D) filled the tube, though a film would have fitted, once it was
/// more than this share of the flow.
const FILLS: [f64; 2] = [1.4, 0.59];

fn ease(u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Beggs and Brill's flow pattern and share of liquid, for the liquid's share `inlet` of the flow, the Froude number
/// of the mixture, the liquid's velocity number and the sine of the slope.
fn holdup(inlet: f64, froude: f64, number: f64, sine: f64) -> (&'static str, f64) {
    let l1 = 316.0 * inlet.powf(0.302);
    let l2 = 9.252e-4 * inlet.powf(-2.4684);
    let l3 = 0.10 * inlet.powf(-1.4516);
    let l4 = 0.5 * inlet.powf(-6.738);
    // For each pattern: the level holdup's constants, and the slope correction's going up.
    const SEGREGATED: ([f64; 3], [f64; 4]) =
        ([0.98, 0.4846, 0.0868], [0.011, -3.768, 3.539, -1.614]);
    const INTERMITTENT: ([f64; 3], [f64; 4]) =
        ([0.845, 0.5351, 0.0173], [2.96, 0.305, -0.4473, 0.0978]);
    const DISTRIBUTED: ([f64; 3], [f64; 4]) = ([1.065, 0.5824, 0.0609], [1.0, 0.0, 0.0, 0.0]);
    const DOWN: [f64; 4] = [4.70, -0.3692, 0.1244, -0.5056];
    let of = |([a, b, c], up): ([f64; 3], [f64; 4])| {
        let level = (a * inlet.powf(b) * froude.powf(-c)).max(inlet);
        if sine == 0.0 {
            return level.min(1.0);
        }
        let [d, e, f, g] = if sine > 0.0 { up } else { DOWN };
        let c = (1.0 - inlet)
            * (d * inlet.powf(e) * number.powf(f) * froude.powf(g))
                .ln()
                .max(0.0);
        let s = (1.8 * sine.asin()).sin();
        // Never all liquid, nor less liquid than nothing.
        (level * (1.0 + c * (s - s.powi(3) / 3.0))).clamp(1e-3 * inlet, 1.0)
    };
    if (inlet < 0.01 && froude < l1) || (inlet >= 0.01 && froude < l2) {
        ("segregated", of(SEGREGATED))
    } else if inlet >= 0.01 && froude <= l3 {
        let a = (l3 - froude) / (l3 - l2);
        (
            "transition",
            a * of(SEGREGATED) + (1.0 - a) * of(INTERMITTENT),
        )
    } else if (inlet < 0.4 && froude < l1) || (inlet >= 0.4 && froude <= l4) {
        ("intermittent", of(INTERMITTENT))
    } else {
        ("distributed", of(DISTRIBUTED))
    }
}

/// Below this `G² v / p` the acceleration is too small to matter, and how far states are shifted for it, relative.
const SLOW: f64 = 1e-6;
const SHIFT: f64 = 3e-5;
/// 1 − M² where the flow counts as choked. From here the speed of sound is about the square of this away, as a share of
/// the pipe: nothing to follow with ever smaller steps.
const SONIC: f64 = 1e-3;

impl Unit for Pipe {
    fn ports(&self) -> Ports {
        Ports::exactly(1, 1)
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let inlet = &inlets[0];
        if inlet.flow == 0.0 {
            return Ok(Outcome {
                outlets: vec![inlet.clone()],
                ..Outcome::default()
            });
        }
        let sine = self.elevation / self.length;
        // J/mol for a metre up
        let weight = molar_mass(model.compounds(), inlet.z()) * GRAVITY;
        let area = 0.25 * PI * self.diameter * self.diameter;
        let mass = molar_mass(model.compounds(), inlet.z());
        // J/mol of kinetic energy for (m³/mol)²
        let kinetic = 0.5 * mass * (inlet.flow / area).powi(2);
        // y: pressure, enthalpy with the kinetic energy, and the pressure friction has taken
        let warm = Cell::new((inlet.t(), inlet.state.v()));
        let at = |p: f64, h: f64| -> Result<Equilibrium> {
            let (mut t, mut v) = warm.get();
            for _ in 0..50 {
                let state = flash::ph_near(model, p, h - kinetic * v * v, inlet.z(), t)?;
                let now = state.v();
                let miss = kinetic * (now * now - v * v);
                // An ideal gas at constant enthalpy grows by this for a joule; it makes the search a Newton's method.
                let grows = 0.25 * now / state.t / R;
                v += (now - v) / (1.0 + 2.0 * kinetic * v * grows);
                t = state.t;
                if miss.abs() <= 1e-9 * R * t {
                    warm.set((t, now));
                    return Ok(state);
                }
            }
            Err(Error::no_convergence(
                "the speed in the pipe",
                kinetic * v * v,
            ))
        };
        let slopes = |y: &[f64], d: &mut [f64]| -> Result<(Equilibrium, Flow)> {
            if y[0] <= 0.0 {
                return Err(Error::OutOfRange(
                    "the pressure runs out before the end of the pipe".into(),
                ));
            }
            let state = at(y[0], y[1])?;
            let flow = self.flow(self.fluids(model, inlet.flow, &state)?);
            d[1] = -weight * sine;
            if let Some((u, ambient)) = self.wall {
                d[1] += u * PI * self.diameter * (ambient - state.t) / inlet.flow;
            }
            d[2] = flow.friction;
            d[0] = -(flow.friction + flow.height);
            // Speeding up takes `G² dv`.
            let push = mass * (inlet.flow / area).powi(2);
            let v = state.v();
            if push * v > SLOW * y[0] {
                let less = (1.0 - SHIFT) * y[0];
                let by_p = (v - at(less, y[1])?.v()) / (SHIFT * y[0]);
                let left = 1.0 + push * by_p;
                if left < SONIC {
                    return Err(Error::OutOfRange(format!(
                        "the flow reaches the speed of sound before the end of the pipe, at {:.4e} Pa",
                        y[0]
                    )));
                }
                let step = SHIFT * R * state.t;
                let by_h = (at(y[0], y[1] + step)?.v() - v) / step;
                d[0] = (d[0] - push * by_h * d[1]) / left;
            }
            Ok((state, flow))
        };
        let mut y = vec![inlet.p(), inlet.state.h(), 0.0];
        let scale = [inlet.p(), inlet.state.h().abs() + 1e3, inlet.p()];
        let mut stops = Vec::new();
        integrate(
            0.0,
            self.length,
            &mut y,
            &scale,
            1e-5,
            |_, y, d| slopes(y, d).map(|_| ()),
            |x, y| stops.push((x, y.to_vec())),
        )?;
        let mut outcome = Outcome::default();
        let mut lists: [Vec<f64>; 5] = Default::default();
        let mut patterns = Vec::new();
        let mut last = None;
        for (x, y) in stops {
            let state = at(y[0], y[1])?;
            let flow = self.flow(self.fluids(model, inlet.flow, &state)?);
            for (list, value) in
                lists
                    .iter_mut()
                    .zip([x, y[0], state.t, flow.holdup, flow.velocity])
            {
                list.push(value);
            }
            patterns.push(flow.pattern);
            last = Some(state);
        }
        let state = last.expect("the start at least");
        let work = -weight * self.elevation;
        outcome.work = inlet.flow * work;
        // It leaves the pipe at this pressure and comes to rest, like every stream.
        let speed = lists[4].last().copied().unwrap_or_default();
        let state = flash::ph_near(model, state.p, y[1], inlet.z(), state.t)?;
        outcome.heat = inlet.flow * (state.h() - inlet.state.h() - work);
        let mut put = |name: &str, value: Value| {
            outcome.report.insert(name.into(), value);
        };
        put("pressure_drop_pa", json!(inlet.p() - state.p));
        put("friction_drop_pa", json!(y[2]));
        put("outlet_velocity_m_s", json!(speed));
        let beyond = self.beyond(&patterns);
        if !beyond.is_empty() {
            put("outside_the_data", json!(beyond));
        }
        for (name, list) in [
            "profile_length_m",
            "profile_pressure_pa",
            "profile_temperature_k",
            "profile_liquid_holdup",
            "profile_velocity_m_s",
        ]
        .iter()
        .zip(lists)
        {
            put(name, json!(list));
        }
        put("profile_pattern", json!(patterns));
        outcome.outlets.push(Stream {
            flow: inlet.flow,
            state,
        });
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against `Beggs_Brill` in `fluids` 1.3.1 (Python, an independent implementation), made to use Churchill's
    /// friction factor as here.
    #[test]
    fn two_phase_gradients_match_an_independent_program() {
        // gas and liquid, m³/s; slope, degrees; Pa/m
        const CASES: &[(f64, f64, f64, f64)] = &[
            (0.02, 0.002, 0.0, 96.63522257311874),
            (0.002, 0.0005, 5.0, 500.3935466701336),
            (0.001, 0.02, -3.0, 183.09761135347821),
            (0.05, 0.0005, 10.0, 394.86347183839723),
            (0.2, 0.002, 30.0, 2941.4995423725886),
            (0.004, 0.008, 90.0, 5558.99761964458),
            (0.3, 0.03, 2.0, 28077.247306087076),
            (0.02, 5e-05, 1.0, 26.980702136700568),
            (0.006, 0.0012, 1.0, 72.0828575138601),
            (0.0015, 0.03, 0.0, 1226.937108816859),
        ];
        let mut seen = std::collections::BTreeSet::new();
        for &(gas, liquid, degrees, want) in CASES {
            let pipe = Pipe {
                length: 1.0,
                diameter: 0.1,
                roughness: 4.6e-5,
                elevation: degrees.to_radians().sin(),
                wall: None,
            };
            let fluids = Fluids {
                gas,
                liquid,
                gas_density: 20.0,
                liquid_density: 800.0,
                gas_viscosity: 1.5e-5,
                liquid_viscosity: 1e-3,
                tension: 0.02,
            };
            let f = pipe.flow(fluids);
            // That program takes the gas to be ideal and at one temperature for the acceleration.
            let there = f.holdup * 800.0 + (1.0 - f.holdup) * 20.0;
            let faster = there * f.velocity * gas / (0.25 * PI * 0.01) / 1e6;
            let got = (f.friction + f.height) / (1.0 - faster);
            println!("{} {degrees}: {got} {want}", f.pattern);
            assert!((got / want - 1.0).abs() < 1e-3, "{degrees}: {got} {want}");
            seen.insert(f.pattern);
        }
        // Down a steep slope the published correction would leave less liquid than none.
        let (pattern, holdup) = holdup(0.286, 0.0081, 0.36, -0.342);
        assert!(pattern == "segregated" && holdup > 0.0 && holdup < 0.286);
        assert_eq!(seen.len(), 4, "every pattern: {seen:?}");
    }

    /// The pressure change measured in 169 runs with air and water in a vertical tube, against what the pipe gives.
    #[test]
    fn air_and_water_up_and_down_a_tube_as_measured() {
        const PSI: f64 = 6_894.757;
        const FEET: f64 = 0.304_8;
        const DIAMETER: f64 = 0.038_1;
        let area = 0.25 * PI * DIAMETER * DIAMETER;
        // Runs, and the sums of the errors and of their squares, Pa/m: up; down as a film, down where a film may fill
        // the tube, and down with fast gas.
        let mut sums = [(0.0, 0.0, 0.0); 4];
        let lines = include_str!("pipe_runs.txt").lines();
        for line in lines.filter(|l| !l.starts_with('#')) {
            let x: Vec<f64> = line.split(' ').map(|x| x.parse().unwrap()).collect();
            let [
                _,
                meter,
                meter_t,
                t,
                air,
                water,
                up_in,
                up_out,
                down_in,
                down_out,
            ] = x[..]
            else {
                panic!("{line}")
            };
            // The meter was read at its own pressure and temperature: standard feet, of 60 °F and 14.7 psi, by the
            // rule given with the table.
            let air = air * (7.1 * (meter + 14.7) / (meter_t + 460.0)).sqrt() * FEET.powi(3) / 60.0;
            let t = (t + 459.67) / 1.8;
            for (from, to, inches, sign) in
                [(up_in, up_out, 110.0, 1.0), (down_in, down_out, 97.5, -1.0)]
            {
                let p = (0.5 * (from + to) + 14.696) * PSI;
                let measured = (from - to) * PSI / (inches * FEET / 12.0);
                let pipe = Pipe {
                    length: 1.0,
                    diameter: DIAMETER,
                    roughness: 1.5e-6,
                    elevation: sign,
                    wall: None,
                };
                let fluids = Fluids {
                    gas: air * 101_325.0 / 288.71 * t / p,
                    liquid: water * 6.309_02e-5,
                    gas_density: p * 0.028_965 / (R * t),
                    liquid_density: 996.0,
                    gas_viscosity: 1.85e-5,
                    liquid_viscosity: 8.6e-4,
                    tension: 0.071_5,
                };
                let gas = fluids.gas / area;
                let flux = (fluids.gas * fluids.gas_density + fluids.liquid * 996.0) / area;
                let f = pipe.flow(fluids);
                // With what it takes to speed up the gas as it expands.
                let got = (f.friction + f.height) / (1.0 - flux * gas / p);
                let sum = &mut sums[match f.pattern {
                    _ if sign > 0.0 => 0,
                    "falling film" => 1,
                    "falling film or full pipe" => 2,
                    _ => 3,
                }];
                let off = got - measured;
                *sum = (sum.0 + 1.0, sum.1 + off, sum.2 + off * off);
            }
        }
        let seen = sums.map(|(n, sum, square)| (n, sum / n, (square / n).sqrt()));
        // The gauges were read to 0.1 psi, 280 Pa/m, and the water weighs 9770 Pa/m.
        let [up, film, full, fast] = seen;
        assert!(up.0 == 169.0 && film.0 + full.0 + fast.0 == 169.0);
        assert!(up.1.abs() < 400.0 && up.2 < 650.0);
        assert!(film.1.abs() < 150.0 && film.2 < 550.0);
        assert!(fast.2 < 1_700.0);
        // No film there: far off, which `beyond` says.
        assert!(full.0 == 14.0 && full.2 < 3_000.0);
    }
}
