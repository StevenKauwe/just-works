use super::{
    Outcome, Ports, Stream, Unit, at_temperature, exactly_one, lowered, moved, positive,
    pressure_drop, settings, share,
};
use crate::numeric::root;
use crate::quantity::{Conductance, HeatTransfer, Power, Pressure, Temperature, TemperatureStep};
use crate::{Equilibrium, Error, Model, Result, flash};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct Settings {
    #[serde(default)]
    flow: Arrangement,
    duty: Option<Power>,
    hot_outlet_temperature: Option<Temperature>,
    cold_outlet_temperature: Option<Temperature>,
    hot_outlet_vapor_fraction: Option<f64>,
    cold_outlet_vapor_fraction: Option<f64>,
    /// The least temperature difference anywhere inside.
    approach: Option<TemperatureStep>,
    ua: Option<Conductance>,
    hot_pressure_drop: Option<Pressure>,
    cold_pressure_drop: Option<Pressure>,
    /// Only to report the area.
    heat_transfer_coefficient: Option<HeatTransfer>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "kebab-case")]
enum Arrangement {
    #[default]
    CounterCurrent,
    CoCurrent,
}

#[derive(Clone, Copy)]
enum Target {
    Duty(f64),
    HotTemperature(f64),
    ColdTemperature(f64),
    HotVapor(f64),
    ColdVapor(f64),
    Approach(f64),
    Ua(f64),
}

/// Passes heat from the hotter of two streams to the colder; each leaves by the outlet of its inlet's number.
///
/// Temperatures are followed all along the exchanger, with the pressure of each side falling evenly with the heat
/// passed, so that boiling, condensing and glide count: `UA = ∫ dQ/ΔT` over zones in which both temperatures are
/// straight, and a difference that vanishes anywhere inside is an error, not only one at the ends.
struct Exchanger {
    arrangement: Arrangement,
    target: Target,
    hot_drop: f64,
    cold_drop: f64,
    coefficient: Option<f64>,
}

pub(super) fn parse(value: Value) -> Result<Box<dyn Unit>> {
    let s: Settings = settings(value)?;
    let target = exactly_one([
        ("duty", s.duty.map(|q| Target::Duty(q.0))),
        (
            "hot-outlet-temperature",
            s.hot_outlet_temperature
                .map(|t| Target::HotTemperature(t.0)),
        ),
        (
            "cold-outlet-temperature",
            s.cold_outlet_temperature
                .map(|t| Target::ColdTemperature(t.0)),
        ),
        (
            "hot-outlet-vapor-fraction",
            s.hot_outlet_vapor_fraction.map(Target::HotVapor),
        ),
        (
            "cold-outlet-vapor-fraction",
            s.cold_outlet_vapor_fraction.map(Target::ColdVapor),
        ),
        ("approach", s.approach.map(|t| Target::Approach(t.0))),
        ("ua", s.ua.map(|u| Target::Ua(u.0))),
    ])?;
    match target {
        Target::Duty(q) if q < 0.0 => Err(Error::input(format!(
            "duty goes from the hot side to the cold, so it can't be {q} W"
        ))),
        Target::HotTemperature(t) => positive("hot-outlet-temperature", t),
        Target::ColdTemperature(t) => positive("cold-outlet-temperature", t),
        Target::HotVapor(f) => share("hot-outlet-vapor-fraction", f),
        Target::ColdVapor(f) => share("cold-outlet-vapor-fraction", f),
        Target::Approach(t) => positive("approach", t),
        Target::Ua(u) if u < 0.0 => Err(Error::input(format!("ua can't be {u} W/K"))),
        _ => Ok(0.0),
    }?;
    Ok(Box::new(Exchanger {
        arrangement: s.flow,
        target,
        hot_drop: pressure_drop(s.hot_pressure_drop)?,
        cold_drop: pressure_drop(s.cold_pressure_drop)?,
        coefficient: s
            .heat_transfer_coefficient
            .map(|u| positive("heat-transfer-coefficient", u.0))
            .transpose()?,
    }))
}

/// One place inside: the share of the duty passed since the hot inlet, and both temperatures.
#[derive(Clone, Copy)]
struct Place {
    share: f64,
    hot: f64,
    cold: f64,
}

impl Place {
    fn gap(&self) -> f64 {
        self.hot - self.cold
    }
}

/// The two streams between which heat passes.
struct Pair<'a> {
    model: &'a dyn Model,
    arrangement: Arrangement,
    hot: &'a Stream,
    cold: &'a Stream,
    hot_drop: f64,
    cold_drop: f64,
}

/// Both temperatures are taken as straight where the middle is off by less than this share of their difference.
const STRAIGHT: f64 = 3e-3;
/// Nor is a zone cut finer than this share of the duty.
const FINEST: f64 = 1e-6;

impl Pair<'_> {
    fn hot_at(&self, duty: f64, share: f64, guess: f64) -> Result<Equilibrium> {
        let s = self.hot;
        let h = s.state.h()
            - if s.flow > 0.0 {
                duty * share / s.flow
            } else {
                0.0
            };
        near(self.model, s, s.p() - self.hot_drop * share, h, guess)
    }

    fn cold_at(&self, duty: f64, share: f64, guess: f64) -> Result<Equilibrium> {
        let s = self.cold;
        let h = s.state.h()
            + if s.flow > 0.0 {
                duty * share / s.flow
            } else {
                0.0
            };
        near(self.model, s, s.p() - self.cold_drop * share, h, guess)
    }

    /// `guess`: about the temperatures there, K.
    fn place(&self, duty: f64, share: f64, guess: (f64, f64)) -> Result<Place> {
        let cold = match self.arrangement {
            Arrangement::CounterCurrent => 1.0 - share,
            Arrangement::CoCurrent => share,
        };
        Ok(Place {
            share,
            hot: self.hot_at(duty, share, guess.0)?.t,
            cold: self.cold_at(duty, cold, guess.1)?.t,
        })
    }

    /// The temperatures from end to end for this duty, close enough together to be joined by straight lines. Stops
    /// at the first place where they cross, which is then the last of the list.
    fn profile(&self, duty: f64) -> Result<Vec<Place>> {
        let inlets = (self.hot.t(), self.cold.t());
        let first = self.place(duty, 0.0, inlets)?;
        let mut places = vec![first];
        if first.gap() <= 0.0 {
            return Ok(places);
        }
        let last = self.place(duty, 1.0, inlets)?;
        if last.gap() <= 0.0 {
            return Ok(vec![last]);
        }
        // Places still to be reached, the nearest on top; `true` when the way to it is known to be straight.
        let mut ahead = vec![(last, false)];
        for i in (1..8).rev() {
            let share = f64::from(i) / 8.0;
            let next = ahead[ahead.len() - 1].0;
            ahead.push((self.place(duty, share, (next.hot, next.cold))?, false));
        }
        while let Some((next, straight)) = ahead.pop() {
            if next.gap() <= 0.0 {
                return Ok(vec![next]);
            }
            let here = places[places.len() - 1];
            let width = next.share - here.share;
            if straight || width < FINEST {
                places.push(next);
                continue;
            }
            let mean = (0.5 * (here.hot + next.hot), 0.5 * (here.cold + next.cold));
            let middle = self.place(duty, here.share + 0.5 * width, mean)?;
            let off = (middle.hot - mean.0).abs() + (middle.cold - mean.1).abs();
            let straight = off <= STRAIGHT * middle.gap();
            ahead.push((next, straight));
            ahead.push((middle, straight));
        }
        Ok(places)
    }

    /// The most heat that could pass if one side reached the other's inlet temperature.
    fn most(&self) -> Result<f64> {
        let (hot, cold) = (self.hot, self.cold);
        let give = at_temperature(self.model, cold.t(), hot.p() - self.hot_drop, &hot.state)?;
        let take = at_temperature(self.model, hot.t(), cold.p() - self.cold_drop, &cold.state)?;
        Ok((hot.flow * (hot.state.h() - give.h()))
            .min(cold.flow * (take.h() - cold.state.h()))
            .max(0.0))
    }
}

/// The stream `s` at another pressure and enthalpy; as it is where nothing changes.
fn near(model: &dyn Model, s: &Stream, p: f64, h: f64, guess: f64) -> Result<Equilibrium> {
    if p == s.p() && h == s.state.h() {
        return Ok(s.state.clone());
    }
    flash::ph_near(model, p, h, s.z(), guess)
}

/// `∫ dq/ΔT` over the profile per watt of duty, 1/K: infinite where the temperatures meet.
fn per_watt(profile: &[Place]) -> f64 {
    if profile[profile.len() - 1].gap() <= 0.0 {
        return f64::INFINITY;
    }
    profile
        .windows(2)
        .map(|w| (w[1].share - w[0].share) / log_mean(w[0].gap(), w[1].gap()))
        .sum()
}

fn log_mean(a: f64, b: f64) -> f64 {
    let x = (b - a) / a;
    if x.abs() < 1e-5 {
        a * (1.0 + 0.5 * x)
    } else {
        (b - a) / x.ln_1p()
    }
}

fn closest(profile: &[Place]) -> Place {
    profile
        .iter()
        .copied()
        .fold(profile[0], |m, p| if p.gap() < m.gap() { p } else { m })
}

impl Exchanger {
    fn duty(&self, pair: &Pair) -> Result<f64> {
        let (hot, cold) = (pair.hot, pair.cold);
        let (hot_p, cold_p) = (hot.p() - self.hot_drop, cold.p() - self.cold_drop);
        let given = |state: Equilibrium| hot.flow * (hot.state.h() - state.h());
        let taken = |state: Equilibrium| cold.flow * (state.h() - cold.state.h());
        let duty = match self.target {
            Target::Duty(q) => q,
            Target::HotTemperature(t) => given(at_temperature(pair.model, t, hot_p, &hot.state)?),
            Target::ColdTemperature(t) => {
                taken(at_temperature(pair.model, t, cold_p, &cold.state)?)
            }
            Target::HotVapor(f) => given(flash::pv(pair.model, hot_p, f, hot.z())?),
            Target::ColdVapor(f) => taken(flash::pv(pair.model, cold_p, f, cold.z())?),
            Target::Approach(gap) => {
                if hot.flow == 0.0 || cold.flow == 0.0 {
                    return Ok(0.0);
                }
                if hot.t() - cold.t() < gap {
                    return Err(Error::OutOfRange(format!(
                        "the inlets are only {:.3} K apart, less than the approach of {gap} K",
                        hot.t() - cold.t()
                    )));
                }
                let most = pair.most()?;
                let miss = |q: f64| Ok(closest(&pair.profile(q)?).gap() - gap);
                if most == 0.0 || miss(most)? >= 0.0 {
                    most
                } else {
                    root("the duty for the approach", 0.0, most, 1e-8 * most, miss)?
                }
            }
            Target::Ua(ua) => {
                let most = pair.most()?;
                // UA times the mean difference it leaves, less the duty: falls all the way, without a pole. With
                // more UA than can matter the temperatures end up closer than they can be told apart, so keep to
                // the side where they have not met.
                let mut open = 0.0;
                let mut miss = |q: f64| {
                    let mean = 1.0 / per_watt(&pair.profile(q)?);
                    if mean > 0.0 {
                        open = f64::max(open, q);
                    }
                    Ok(ua * mean - q)
                };
                if most == 0.0 || ua == 0.0 {
                    0.0
                } else if miss(most)? >= 0.0 {
                    most
                } else {
                    let duty = root("the duty for the UA", 0.0, most, 1e-8 * most, &mut miss)?;
                    if miss(duty)? > -duty { duty } else { open }
                }
            }
        };
        if duty < 0.0 {
            return Err(Error::OutOfRange(format!(
                "that would take {:.6e} W from the colder side to the hotter",
                -duty
            )));
        }
        if duty > 0.0 && (hot.flow == 0.0 || cold.flow == 0.0) {
            return Err(Error::OutOfRange(format!(
                "nothing flows on one side to pass {duty:.6e} W"
            )));
        }
        Ok(duty)
    }
}

impl Unit for Exchanger {
    fn ports(&self) -> Ports {
        Ports::exactly(2, 2)
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        let first_is_hot = inlets[0].t() >= inlets[1].t();
        let (hot, cold) = if first_is_hot {
            (&inlets[0], &inlets[1])
        } else {
            (&inlets[1], &inlets[0])
        };
        lowered(hot.p(), self.hot_drop)?;
        lowered(cold.p(), self.cold_drop)?;
        let pair = Pair {
            model,
            arrangement: self.arrangement,
            hot,
            cold,
            hot_drop: self.hot_drop,
            cold_drop: self.cold_drop,
        };
        let duty = self.duty(&pair)?;
        let mut outcome = Outcome::default();
        let mut put = |name: &str, value: Value| {
            outcome.report.insert(name.into(), value);
        };
        put("duty_w", json!(duty));
        if duty > 0.0 {
            let profile = pair.profile(duty)?;
            let least = closest(&profile);
            if least.gap() <= 0.0 {
                return Err(Error::OutOfRange(format!(
                    "the temperatures cross inside the exchanger: after {:.1}% of the {duty:.6e} W the hot side \
                     would be at {:.2} K and the cold side at {:.2} K",
                    100.0 * least.share,
                    least.hot,
                    least.cold
                )));
            }
            let per_watt = per_watt(&profile);
            let ua = match self.target {
                Target::Ua(ua) => ua,
                _ => duty * per_watt,
            };
            put("ua_w_per_k", json!(ua));
            put("lmtd_k", json!(duty / ua));
            put("minimum_approach_k", json!(least.gap()));
            if let Some(u) = self.coefficient {
                put("area_m2", json!(ua / u));
            }
            let list = |f: fn(&Place) -> f64| json!(profile.iter().map(f).collect::<Vec<_>>());
            put("profile_duty_share", list(|p| p.share));
            put("profile_hot_k", list(|p| p.hot));
            put("profile_cold_k", list(|p| p.cold));
        }
        let after = |s: &Stream, state| Stream {
            flow: s.flow,
            state,
        };
        let hot_out = after(hot, pair.hot_at(duty, 1.0, cold.t())?);
        let cold_out = after(cold, pair.cold_at(duty, 1.0, hot.t())?);
        outcome.outlets = if first_is_hot {
            vec![hot_out, cold_out]
        } else {
            vec![cold_out, hot_out]
        };
        Ok(outcome)
    }

    // Which side is the hot one, and so whose drop it takes, shows only in what it did.
    fn pressure(&self, outlet: usize, p: &[f64], last: Option<(&[f64], f64)>) -> f64 {
        moved(p[outlet], last.map(|(was, gave)| (was[outlet], gave)))
    }
}
