//! Flow through a restriction: a valve, an orifice, a relief device or a burst disc, for gas, liquid that boils on its
//! way and mixtures of the two.
//!
//! The gas and the liquid move as one and the volume of the mixture grows in a straight line with one over the
//! pressure (the omega method: Leung, AIChE J. 32, 1986, 1743). How much boils lags behind equilibrium by the factor of
//! Diener and Schmidt (Process Saf. Prog. 23, 2004, 335 and 24, 2005, 29), which ISO 4126-10 uses too. Here the line
//! has two parts, one for the gas that expands and one for the liquid that boils below its boiling pressure, so a
//! boiling liquid, one below its boiling point, a gas and all in between follow from one equation. For one part at a
//! time it is the published one.

use crate::dynamics::contents::{self, Known};
use crate::models::molar_mass;
use crate::{Equilibrium, Model, PhaseAt, R, Result};

/// How far boiling falls behind in a safety valve, and in a control valve or an orifice. 0 is equilibrium.
pub(crate) const SAFETY: f64 = 0.4;
pub(crate) const CONTROL: f64 = 0.6;

/// How a liquid boils when its pressure falls.
pub(crate) struct Boiling {
    /// The pressure at which it does, Pa. A little dissolved gas doesn't count: it is where a tenth of the volume is
    /// bubbles.
    pub p: f64,
    /// `d(v/v_liquid) / d(p_boiling/p)` at equilibrium.
    omega: f64,
    /// `d(vapour by mass) / d(ln p)` at equilibrium.
    gain: f64,
    /// Where it was found, to start from the next time: there and a tenth lower.
    states: [Equilibrium; 2],
}

impl Boiling {
    /// Of a liquid at `t`; `None` for one that turns to gas without boiling. `near` is the last answer, if any.
    pub fn of(
        model: &dyn Model,
        t: f64,
        liquid: &[f64],
        v: f64,
        near: Option<&Self>,
    ) -> Result<Option<Self>> {
        // A compressed liquid close to its critical point expands by more than a tenth before it boils.
        for grown in [1.1, 1.8] {
            let known = Known::TemperatureVolume { t, v: grown * v };
            let state = contents::solve(model, known, liquid, near.map(|b| &b.states[0]))?;
            let vapor = |e: &Equilibrium| {
                let gas = e
                    .vapor()
                    .map_or(0.0, |g| g.fraction * molar_mass(model.compounds(), &g.x));
                gas / molar_mass(model.compounds(), liquid)
            };
            let share = state.vapor_fraction();
            if share <= 0.0 || share >= 1.0 {
                continue;
            }
            // Leung's way to find the slope of a mixture: one more equilibrium, a tenth lower.
            let known = Known::PressureEnthalpy {
                p: 0.9 * state.p,
                h: state.h(),
            };
            let close = near.map_or(&state, |b| &b.states[1]);
            let lower = contents::solve(model, known, liquid, Some(close))?;
            let own = state.liquids().map(|l| l.fraction * l.v).sum::<f64>()
                / state.liquids().map(|l| l.fraction).sum::<f64>();
            return Ok(Some(Boiling {
                p: state.p,
                omega: (9.0 * (lower.v() - state.v()) / own).max(0.0),
                gain: (10.0 * (vapor(&lower) - vapor(&state))).max(0.0),
                states: [state, lower],
            }));
        }
        Ok(None)
    }
}

/// What comes to the restriction.
pub(crate) struct Inlet<'a> {
    /// Pa
    pub p: f64,
    /// The share of its volume that behaves like a gas, and the share of its mass.
    pub void: f64,
    pub dry: f64,
    /// The gas's ratio of heat capacities, as an ideal gas.
    pub kappa: f64,
    /// What the liquid does; `None` if it doesn't boil.
    pub boiling: Option<&'a Boiling>,
}

/// How its volume grows, `v/v₀ = 1 + gas (1/η − 1) + boil (ηₛ/η − 1)`, the last only below `ηₛ`; `η = p/p₀`.
#[derive(Clone, Copy)]
struct Growth {
    gas: f64,
    boil: f64,
    from: f64,
}

/// The least a fluid expands: like this it is as good as incompressible, and still has a critical pressure.
const STIFF: f64 = 1e-6;

impl Growth {
    /// With `fall = 1 − η`: `∫ v dp` from `η` to 1, `v` and `d²v/dη²`, over `p₀ v₀` or `v₀`, and `−dv/dη`.
    fn at(self, fall: f64) -> [f64; 4] {
        let eta = 1.0 - fall;
        let mut work = (1.0 - self.gas) * fall - self.gas * (-fall).ln_1p();
        let mut v = 1.0 + self.gas * fall / eta;
        let mut growing = self.gas;
        let below = fall - (1.0 - self.from);
        if self.from > 0.0 && below > 0.0 {
            work -= self.boil * (self.from * (-below / self.from).ln_1p() + below);
            v += self.boil * below / eta;
            growing += self.boil * self.from;
        }
        let slope = growing / (eta * eta);
        [work, v, 2.0 * slope / eta, slope]
    }

    /// The fall at which the flow is as fast as sound. `v² + 2 ∫v dp · dv/dp` changes sign there, and rises
    /// all the way: its slope is `2 ∫v dp · d²v/dp²`.
    fn critical(self) -> f64 {
        // In ln η.
        let miss = |x: f64| {
            let [work, v, bend, slope] = self.at(-x.exp_m1());
            (v * v - 2.0 * work * slope, 2.0 * work * bend * x.exp())
        };
        if self.from > 0.0 && self.from < 1.0 {
            // It may choke just where it starts to boil.
            let above = Growth { boil: 0.0, ..self }.at(1.0 - self.from);
            let below = above[3] + self.boil / self.from;
            if above[1] * above[1] > 2.0 * above[0] * above[3]
                && above[1] * above[1] <= 2.0 * above[0] * below
            {
                return 1.0 - self.from;
            }
        }
        // Newton's method in ln η, held between what is too low and what is too high.
        let (mut low, mut high) = (-40.0f64, 0.0f64);
        let mut x = -0.6f64;
        for _ in 0..200 {
            let (f, slope) = miss(x);
            if f > 0.0 {
                high = x;
            } else {
                low = x;
            }
            let next = x - f / slope;
            let next = if next > low && next < high {
                next
            } else {
                0.5 * (low + high)
            };
            if (next - x).abs() < 1e-14 || high - low < 1e-14 {
                break;
            }
            x = next;
        }
        -x.exp_m1()
    }

    /// The flow for each area, over `√(p₀/v₀)`, after this fall or where it chokes.
    fn flux(self, fall: f64) -> f64 {
        let [work, v, ..] = self.at(fall.min(self.critical()));
        (2.0 * work.max(0.0)).sqrt() / v
    }
}

impl Inlet<'_> {
    fn growth(&self, lag: f64) -> Growth {
        let gas = (self.void / self.kappa).max(STIFF);
        let Some(boiling) = self.boiling.filter(|_| self.dry < 1.0) else {
            return Growth {
                gas,
                boil: 0.0,
                from: 0.0,
            };
        };
        // There is nothing left to boil in a gas that is dry; over the last tenth it fades.
        let boil = (1.0 - self.void) * boiling.omega * (10.0 * (1.0 - self.dry)).min(1.0);
        let full = Growth {
            gas,
            boil,
            from: (boiling.p / self.p).min(1.0),
        };
        let throat = full.critical();
        let late = (self.dry + boiling.gain * -(-throat).ln_1p()).clamp(0.0, 1.0);
        Growth {
            boil: boil * if lag > 0.0 { late.powf(lag) } else { 1.0 },
            ..full
        }
    }

    /// The flow through a frictionless nozzle over `√(p₀ ρ₀)` when the pressure falls by the share `fall`.
    #[cfg(test)]
    fn nozzle(&self, fall: f64, lag: f64) -> f64 {
        self.growth(lag).flux(fall)
    }

    /// The same for a safety valve or a disc with these discharge coefficients for gas and for liquid. A mixture's
    /// is their mean by volume, as in ISO 4126-10.
    pub fn relief(&self, fall: f64, [gas, liquid]: [f64; 2]) -> f64 {
        if fall <= 0.0 {
            return 0.0;
        }
        let flux = self.growth(SAFETY).flux(fall);
        let mut factor = (1.0 - self.void) * liquid;
        if self.void > 0.0 {
            // The straight line is a little off for a gas, so a gas gets its own equation.
            let line = Growth {
                gas: 1.0 / self.kappa,
                boil: 0.0,
                from: 0.0,
            };
            factor += self.void * gas * isentropic(fall, self.kappa) / line.flux(fall);
        }
        factor * flux
    }

    /// `ṁ/(c √ρ₀)` in √Pa for a control valve, where `c` is `ṁ/√(ρ Δp)` for a liquid that doesn't boil: IEC 60534-2-1
    /// for a gas (with `xt`) and for a liquid (with the recovery factor `fl`), whose boiling follows the line instead
    /// of the standard's factor `F_F`.
    pub fn valve(&self, drop: f64, xt: f64, fl: f64) -> f64 {
        // The pressure where the jet is narrowest is lower than behind the valve.
        let fall = drop / self.p / (fl * fl);
        if fall <= 0.0 {
            return 0.0;
        }
        let scale = fl * (0.5 * self.p).sqrt();
        let flow = scale * self.growth(CONTROL).flux(fall);
        if self.void <= 0.0 {
            return flow;
        }
        let choke = xt * self.kappa / 1.4;
        let x = (drop / self.p).min(choke);
        let gas = (1.0 - x / (3.0 * choke)) * (x * self.p).sqrt();
        let line = Growth {
            gas: 1.0 / self.kappa,
            boil: 0.0,
            from: 0.0,
        };
        flow * (self.void * gas / (scale * line.flux(fall)) + 1.0 - self.void)
    }

    /// The pressure drop from which `valve` gives no more: the larger one for a mixture.
    pub fn choking_drop(&self, xt: f64, fl: f64) -> f64 {
        let line = (fl * fl * self.growth(CONTROL).critical()).min(1.0);
        let gas = xt * self.kappa / 1.4;
        self.p
            * if self.void >= 1.0 {
                gas
            } else if self.void > 0.0 {
                line.max(gas)
            } else {
                line
            }
    }
}

/// An ideal gas through a nozzle at constant entropy, over `√(p₀ ρ₀)`.
fn isentropic(fall: f64, kappa: f64) -> f64 {
    let share = (kappa - 1.0) / kappa;
    let most = 1.0 - (2.0 / (kappa + 1.0)).powf(1.0 / share);
    let down = (-fall.min(most)).ln_1p();
    let cooler = -(share * down).exp_m1();
    (down / kappa).exp() * (2.0 / share * cooler).sqrt()
}

/// The ratio of heat capacities as an ideal gas.
pub(crate) fn kappa(model: &dyn Model, t: f64, p: f64, x: &[f64]) -> Result<f64> {
    let step = 1e-3 * t;
    let hot = model.ideal_gas(t + step, p, x)?.0;
    let cold = model.ideal_gas(t - step, p, x)?.0;
    let cp = (hot - cold) / (2.0 * step);
    Ok(cp / (cp - R))
}

/// How the liquid of `state` boils; `None` where there is none or it doesn't.
pub(crate) fn boiling(model: &dyn Model, state: &Equilibrium) -> Result<Option<Boiling>> {
    match liquid(state) {
        Some((x, v)) => Boiling::of(model, state.t, &x, v, None),
        None => Ok(None),
    }
}

/// `state` as what comes to a restriction.
pub(crate) fn inlet<'a>(
    model: &dyn Model,
    state: &Equilibrium,
    boiling: Option<&'a Boiling>,
) -> Result<Inlet<'a>> {
    let gas = state.vapor().filter(|g| g.fraction > 0.0);
    let share =
        |of: &dyn Fn(&PhaseAt) -> f64, all: f64| gas.map_or(0.0, |g| g.fraction * of(g) / all);
    let mass = |x: &[f64]| molar_mass(model.compounds(), x);
    Ok(Inlet {
        p: state.p,
        void: share(&|g| g.v, state.v()),
        dry: share(&|g| mass(&g.x), mass(&state.z)),
        kappa: match gas {
            Some(g) => kappa(model, state.t, state.p, &g.x)?,
            None => 1.4,
        },
        boiling,
    })
}

/// The liquids of `state` taken as one: mole fractions and m³/mol.
fn liquid(state: &Equilibrium) -> Option<(Vec<f64>, f64)> {
    let all =
        |of: &dyn Fn(&PhaseAt) -> f64| state.liquids().map(|l| l.fraction * of(l)).sum::<f64>();
    let amount = all(&|_| 1.0);
    (amount > 0.0).then(|| {
        let x = (0..state.z.len()).map(|i| all(&|l| l.x[i]) / amount);
        (x.collect(), all(&|l| l.v) / amount)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flash;

    fn line(gas: f64, boil: f64, from: f64) -> Growth {
        Growth { gas, boil, from }
    }

    #[test]
    fn it_is_the_published_omega_method() {
        for omega in [0.1, 0.714, 1.0, 3.0, 12.0, 80.0] {
            for growth in [line(omega, 0.0, 0.0), line(0.0, omega, 1.0)] {
                let eta = 1.0 - growth.critical();
                let left = eta * eta
                    + (omega * omega - 2.0 * omega) * (1.0 - eta).powi(2)
                    + 2.0 * omega * omega * (eta.ln() + 1.0 - eta);
                assert!(left.abs() < 1e-9 * (1.0 + omega * omega), "{omega}: {left}");
                // At the critical pressure the flux is η/√ω.
                assert!((growth.flux(1.0) * omega.sqrt() / eta - 1.0).abs() < 1e-9);
            }
        }
        // A liquid far below its boiling point chokes where it starts to boil: 2ω/(1 + 2ω) is the border.
        assert_eq!(line(0.0, 10.0, 0.9).critical(), 1.0 - 0.9);
        assert!((line(0.0, 10.0, 0.9).flux(0.8) - 0.2f64.sqrt()).abs() < 1e-12);
        assert!(line(0.0, 10.0, 0.96).critical() > 0.041);
    }

    fn steam() -> std::sync::Arc<dyn Model> {
        let water = crate::compounds::find("water").unwrap();
        crate::models::build("steam", vec![water], Default::default()).unwrap()
    }

    /// Water or wet steam at `p` with `x` of it vapour, or at `t`: what `Inlet` needs, and its density.
    fn water(model: &dyn Model, p: f64, x: Option<f64>, t: f64) -> (Inlet<'static>, f64) {
        let e = match x {
            Some(x) => flash::pv(model, p, x, &[1.0]).unwrap(),
            None => flash::tp(model, t, p, &[1.0]).unwrap(),
        };
        let dry = e.vapor_fraction();
        let gas = e.vapor().map_or(0.0, |g| g.fraction * g.v);
        let boiling = e.liquids().find(|l| l.fraction > 0.0).map(|l| {
            let found = Boiling::of(model, e.t, &[1.0], l.v, None).unwrap().unwrap();
            &*Box::leak(Box::new(found))
        });
        let inlet = Inlet {
            p,
            void: gas / e.v(),
            dry,
            kappa: kappa(model, e.t, p, &[1.0]).unwrap(),
            boiling,
        };
        (inlet, 0.018_015_268 / e.v())
    }

    /// Against the largest flux of a homogeneous mixture in equilibrium at constant entropy, from CoolProp 7 (IAPWS-95).
    #[test]
    fn at_equilibrium_it_is_close_to_an_exact_isentrope() {
        let model = steam();
        for (p, x, t, flux, limit) in [
            (1e6, Some(0.0), 0.0, 6441.0, 0.03),
            (1e6, Some(0.05), 0.0, 4370.3, 0.03),
            (1e6, Some(0.5), 0.0, 1972.3, 0.03),
            (1e6, Some(0.95), 0.0, 1478.6, 0.03),
            (1e6, Some(1.0), 0.0, 1444.0, 0.03),
            (5e6, Some(0.0), 0.0, 21_022.0, 0.03),
            (5e6, Some(0.1), 0.0, 15_325.0, 0.03),
            (1e6, None, 450.0, 11_004.0, 0.03),
            (1e6, None, 440.0, 21_928.0, 0.03),
            (1e6, None, 400.0, 37_616.0, 0.03),
            (1e7, None, 570.0, 52_014.0, 0.03),
            (1e6, None, 700.0, 1177.4, 0.03),
        ] {
            let (inlet, rho) = water(&*model, p, x, t);
            let got = inlet.nozzle(1.0, 0.0) * (p * rho).sqrt();
            println!("{p} {x:?} {t}: {got:.1} {flux} {:.4}", got / flux);
            assert!((got / flux - 1.0).abs() < limit);
        }
    }

    /// Steam and water through a safety valve of 10 mm, with 0.85 and 0.68 for vapour and liquid alone: measured at the
    /// University of Rome La Sapienza, from tables 12 to 15 of the thesis TAZ-TFM-2020-026 (Zaragoza, 2020).
    #[test]
    fn a_safety_valve_passes_what_was_measured() {
        const RUNS: [(f64, f64, f64, f64); 20] = [
            (4.91, 4.01, 0.010, 0.35),
            (5.04, 3.55, 0.015, 0.35),
            (5.07, 3.65, 0.029, 0.28),
            (4.99, 3.21, 0.068, 0.21),
            (4.97, 4.18, 0.097, 0.14),
            (7.54, 5.63, 0.020, 0.42),
            (7.62, 5.07, 0.025, 0.42),
            (7.46, 5.35, 0.037, 0.35),
            (7.50, 5.32, 0.067, 0.28),
            (7.38, 5.94, 0.095, 0.21),
            (10.1, 7.26, 0.040, 0.42),
            (10.1, 8.17, 0.050, 0.35),
            (10.0, 7.57, 0.100, 0.28),
            (12.6, 10.1, 0.050, 0.41),
            (12.5, 11.0, 0.050, 0.35),
            (12.7, 10.9, 0.096, 0.28),
            (15.1, 13.8, 0.050, 0.35),
            (15.1, 13.9, 0.080, 0.27),
            (17.4, 14.5, 0.085, 0.41),
            (17.5, 15.3, 0.101, 0.35),
        ];
        let model = steam();
        let (mut sum, mut square) = (0.0, 0.0);
        for (p, back, x, measured) in RUNS {
            let (inlet, rho) = water(&*model, 1e5 * p, Some(x), 0.0);
            let got =
                7.854e-5 * (1e5 * p * rho).sqrt() * inlet.relief(1.0 - back / p, [0.85, 0.68]);
            println!("{p} bar {x}: {got:.3} {measured} {:.3}", got / measured);
            sum += (got / measured).ln() / 20.0;
            square += (got / measured).ln().powi(2) / 20.0;
        }
        println!("mean {:.3} rms {:.3}", sum.exp(), square.sqrt());
        assert!(sum.abs() < 0.12 && square.sqrt() < 0.14);
    }

    /// Water that boils: the standard's `F_L² (p₁ − F_F p_v)`, against the drop at which this chokes.
    #[test]
    fn boiling_water_chokes_a_control_valve_as_in_the_standard() {
        let model = steam();
        // Close to boiling at the inlet the two part: the standard's factor doesn't know how much boils.
        for (p, t, limit) in [
            (10e5, 300.0, 0.01),
            (10e5, 400.0, 0.02),
            (10e5, 430.0, 0.06),
            (10e5, 445.0, 0.15),
            (10e5, 453.0, 0.3),
            (50e5, 530.0, 0.03),
        ] {
            let (inlet, _) = water(&*model, p, None, t);
            let boiling = inlet.boiling.unwrap().p;
            let factor = 0.96 - 0.28 * (boiling / 22.064e6).sqrt();
            let want = (0.81 * (p - factor * boiling)).sqrt();
            let got = inlet.valve(0.999 * p, 0.7, 0.9);
            println!("{p} {t}: {:.3}", got / want);
            assert!((got / want - 1.0).abs() < limit);
            let least = inlet.choking_drop(0.7, 0.9);
            assert!((inlet.valve(least, 0.7, 0.9) / got - 1.0).abs() < 1e-9);
            assert!(inlet.valve(0.98 * least, 0.7, 0.9) < got);
        }
    }
}
