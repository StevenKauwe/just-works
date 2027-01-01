//! `shortcut-column`: how many stages and how much reflux a distillation needs, without working out the stages.
//!
//! Fenske gives the fewest stages (at total reflux) and how the other compounds split there; Underwood the least reflux
//! (with endless stages); Gilliland's correlation, in Molokanov's form (*Int. Chem. Eng.* 12, 1972, 209),
//! the stages in between; Kirkbride where the feed goes. All of them take relative
//! volatilities and molar flows to be constant, so this is a sketch to start a design from, not a substitute for the
//! rigorous column.

use super::column::Condenser;
use super::{Outcome, Ports, Stream, Unit, find, settings};
use crate::numeric::{self, root};
use crate::quantity::Pressure;
use crate::{Equilibrium, Error, Model, Result, flash};
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// A column that parts a feed between two key compounds. One inlet; the outlets are the distillate and the bottoms.
///
/// Everything lighter than the light key goes mostly up and everything heavier than the heavy key mostly down.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct ShortcutColumn {
    pub light_key: String,
    pub heavy_key: String,
    /// How much of the light key's feed goes to the distillate and of the heavy key's to the bottoms, 0 to 1.
    pub light_recovery: f64,
    pub heavy_recovery: f64,
    pub reflux: Reflux,
    /// At the top, and at the bottom if it is higher there.
    pub pressure: Pressure,
    pub bottom_pressure: Option<Pressure>,
    /// Total (liquid distillate) or partial (vapour distillate).
    #[serde(default)]
    pub condenser: Condenser,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reflux {
    /// Liquid returned by distillate, mol/mol.
    Ratio(f64),
    /// As a multiple of the least that would do.
    TimesMinimum(f64),
}

/// The feed's compounds and how they divide.
struct Split {
    /// Their places in the model, and where the keys are among them.
    used: Vec<usize>,
    light: usize,
    heavy: usize,
    /// Volatilities relative to the heavy key.
    alpha: Vec<f64>,
    feed: Vec<f64>,
    /// mol/s to the distillate.
    up: Vec<f64>,
    /// Fenske's number of stages.
    stages: f64,
    /// The distillate at its dew point and the bottoms at its bubble point.
    top: Equilibrium,
    bottom: Equilibrium,
}

impl Split {
    fn down(&self) -> Vec<f64> {
        self.feed.iter().zip(&self.up).map(|(f, d)| f - d).collect()
    }

    fn whole(&self, model: &dyn Model, flows: &[f64]) -> Vec<f64> {
        whole(model, &self.used, flows)
    }
}

/// Mole fractions over all of the model's compounds.
fn whole(model: &dyn Model, used: &[usize], flows: &[f64]) -> Vec<f64> {
    let sum: f64 = flows.iter().sum();
    let mut all = vec![0.0; model.compounds().len()];
    used.iter().zip(flows).for_each(|(&i, f)| all[i] = f / sum);
    all
}

/// `ln K` of every compound of the model in a mixture that boils.
fn ln_k(boiling: &Equilibrium) -> Result<Vec<f64>> {
    match (boiling.vapor(), boiling.liquids().next()) {
        (Some(v), Some(l)) => Ok(l.ln_phi.iter().zip(&v.ln_phi).map(|(l, v)| l - v).collect()),
        _ => Err(Error::OutOfRange(format!(
            "vapour and liquid are the same at {:.2} K and {:.4e} Pa",
            boiling.t, boiling.p
        ))),
    }
}

impl ShortcutColumn {
    /// Check everything that can be checked without the feed.
    pub fn check(&self, model: &dyn Model) -> Result<()> {
        let light = find(model, &self.light_key)?;
        let heavy = find(model, &self.heavy_key)?;
        if light == heavy {
            return Err(Error::input(
                "the light and the heavy key are the same compound",
            ));
        }
        for (what, value) in [
            ("light", self.light_recovery),
            ("heavy", self.heavy_recovery),
        ] {
            if !(value > 0.0 && value < 1.0) {
                return Err(Error::input(format!(
                    "a recovery of {value} of the {what} key: it must lie between 0 and 1"
                )));
            }
        }
        if self.light_recovery + self.heavy_recovery <= 1.0 {
            return Err(Error::input(format!(
                "recoveries of {} and {}: nothing is parted unless they add up to more than 1",
                self.light_recovery, self.heavy_recovery
            )));
        }
        match self.reflux {
            Reflux::Ratio(r) if !(r > 0.0 && r.is_finite()) => {
                return Err(Error::input(format!(
                    "a reflux ratio of {r}: it must be more than 0"
                )));
            }
            Reflux::TimesMinimum(r) if !(r > 1.0 && r.is_finite()) => {
                return Err(Error::input(format!(
                    "a reflux of {r} times the minimum: it must be more than 1"
                )));
            }
            _ => {}
        }
        let (top, bottom) = self.pressures();
        if !(top > 0.0 && bottom >= top && bottom.is_finite()) {
            return Err(Error::input(format!(
                "a pressure of {top} Pa at the top and {bottom} Pa at the bottom"
            )));
        }
        if self.condenser == Condenser::None {
            return Err(Error::input(
                "a shortcut column has a total or a partial condenser",
            ));
        }
        Ok(())
    }

    fn pressures(&self) -> (f64, f64) {
        (
            self.pressure.0,
            self.bottom_pressure.unwrap_or(self.pressure).0,
        )
    }

    /// The split at total reflux (Fenske, *Ind. Eng. Chem.* 24, 1932, 482), with volatilities that are the geometric
    /// mean of those at the two ends, which hang on the split in turn.
    fn split(&self, model: &dyn Model, feed: &Stream) -> Result<Split> {
        let all: Vec<f64> = feed.moles().collect();
        let used: Vec<usize> = (0..all.len()).filter(|i| all[*i] > 0.0).collect();
        let f: Vec<f64> = used.iter().map(|&i| all[i]).collect();
        let key = |name: &str| -> Result<usize> {
            let i = find(model, name)?;
            used.iter()
                .position(|u| *u == i)
                .ok_or_else(|| Error::input(format!("no {name} in the feed")))
        };
        let (light, heavy) = (key(&self.light_key)?, key(&self.heavy_key)?);
        let (p_top, p_bottom) = self.pressures();
        let relative = |boiling: &Equilibrium| -> Result<Vec<f64>> {
            let k = ln_k(boiling)?;
            let base = k[used[heavy]];
            Ok(used.iter().map(|&i| k[i] - base).collect())
        };
        // By how much each key's amount above beats that below.
        let odds = |recovery: f64| (recovery / (1.0 - recovery)).ln();
        let apart = odds(self.light_recovery) + odds(self.heavy_recovery);
        let share_out = |ln_alpha: &[f64]| -> Result<(Vec<f64>, f64)> {
            if ln_alpha[light] < 1e-6 {
                return Err(Error::input(format!(
                    "{} is no more volatile than {} here (relative volatility {:.4}): swap the keys, or there is an azeotrope between them",
                    self.light_key,
                    self.heavy_key,
                    ln_alpha[light].exp()
                )));
            }
            let n = apart / ln_alpha[light];
            let up = ln_alpha
                .iter()
                .zip(&f)
                .map(|(a, f)| f / (1.0 + (odds(self.heavy_recovery) - n * a).exp()))
                .collect();
            Ok((up, n))
        };

        let p_mid = 0.5 * (p_top + p_bottom);
        let mut ln_alpha = relative(&flash::pv(model, p_mid, 0.5, feed.z())?)?;
        let mut change = f64::INFINITY;
        for _ in 0..100 {
            let (up, stages) = share_out(&ln_alpha)?;
            let down: Vec<f64> = f.iter().zip(&up).map(|(f, d)| f - d).collect();
            let top = flash::pv(model, p_top, 1.0, &whole(model, &used, &up))?;
            let bottom = flash::pv(model, p_bottom, 0.0, &whole(model, &used, &down))?;
            let (a, b) = (relative(&top)?, relative(&bottom)?);
            let next: Vec<f64> = a.iter().zip(&b).map(|(a, b)| 0.5 * (a + b)).collect();
            if a[light] <= 0.0 || b[light] <= 0.0 {
                return Err(Error::OutOfRange(format!(
                    "the volatility of {} over {} is {:.4} at the top and {:.4} at the bottom: an azeotrope lies in between, and no such column parts them",
                    self.light_key,
                    self.heavy_key,
                    a[light].exp(),
                    b[light].exp()
                )));
            }
            change = next
                .iter()
                .zip(&ln_alpha)
                .fold(0.0, |m, (a, b)| f64::max(m, (a - b).abs()));
            if change < 1e-10 {
                return Ok(Split {
                    alpha: ln_alpha.iter().map(|a| a.exp()).collect(),
                    used,
                    light,
                    heavy,
                    feed: f,
                    up,
                    stages,
                    top,
                    bottom,
                });
            }
            ln_alpha = next;
        }
        Err(Error::no_convergence(
            "the volatilities at the ends",
            change,
        ))
    }

    /// How much of the feed is liquid: more than 1 when it is colder than its bubble point, less than 0 when it is
    /// hotter than its dew point.
    fn quality(&self, model: &dyn Model, feed: &Stream, p: f64) -> Result<f64> {
        let h = feed.state.h();
        let bubble = flash::pv(model, p, 0.0, feed.z())?.h();
        let dew = flash::pv(model, p, 1.0, feed.z())?.h();
        if h > bubble && h < dew {
            return Ok(1.0 - flash::ph(model, p, h, feed.z())?.vapor_fraction());
        }
        Ok((dew - h) / (dew - bubble))
    }
}

/// Compounds of one volatility: what is fed of them, and what goes up, where that is settled.
struct Group {
    alpha: f64,
    feed: f64,
    up: f64,
    settled: bool,
}

/// The least reflux.
struct Least {
    /// At the top of the column, mol/s.
    vapor: f64,
    distillate: f64,
    /// Underwood's roots that decide it.
    roots: Vec<f64>,
}

/// Underwood's least vapour (*Chem. Eng. Prog.* 44, 1948, 603), for `quality` of the feed liquid.
///
/// Between any two neighbours in volatility lies one root of `Σ αᵢ fᵢ / (αᵢ − θ) = (1 − q) F`. The vapour is never less
/// than `Σ αᵢ dᵢ / (αᵢ − θ)`, and just that for the roots between compounds that go both ways; from these equations
/// come the vapour and how the compounds between the keys split. One of those that they send further than wholly up or
/// down goes wholly there, which leaves the root on its other side without a say. One outside the keys joins those
/// that go both ways when the vapour is too little to send it wholly to its end.
fn least(split: &Split, quality: f64) -> Result<Least> {
    let mut order: Vec<usize> = (0..split.used.len()).collect();
    order.sort_by(|a, b| split.alpha[*b].total_cmp(&split.alpha[*a]));
    let mut groups: Vec<Group> = Vec::new();
    for i in order {
        let (alpha, key) = (split.alpha[i], i == split.light || i == split.heavy);
        match groups.last_mut() {
            Some(g) if g.alpha < alpha * (1.0 + 1e-9) => {
                g.feed += split.feed[i];
                g.up += split.up[i];
                g.settled |= key;
            }
            _ => groups.push(Group {
                alpha,
                feed: split.feed[i],
                up: split.up[i],
                settled: key,
            }),
        }
    }
    let light = groups.iter().position(|g| g.settled).unwrap_or(0);
    let heavy = groups.iter().rposition(|g| g.settled).unwrap_or(0);
    let vapor_feed = (1.0 - quality) * split.feed.iter().sum::<f64>();
    let thetas = groups
        .windows(2)
        .map(|pair| {
            let (high, low) = (pair[0].alpha, pair[1].alpha);
            // Times both poles, so that it is finite all the way.
            root(
                "a root of Underwood's equation",
                low,
                high,
                1e-15 * high,
                |theta| {
                    let others = |g: &Group| g.alpha != high && g.alpha != low;
                    let sum: f64 = groups
                        .iter()
                        .filter(|g| others(g))
                        .map(|g| g.alpha * g.feed / (g.alpha - theta))
                        .sum();
                    let (a, b) = (high - theta, theta - low);
                    Ok((sum - vapor_feed) * a * b + high * pair[0].feed * b
                        - low * pair[1].feed * a)
                },
            )
        })
        .collect::<Result<Vec<f64>>>()?;
    let carried = |group: &Group, root: usize| group.alpha / (group.alpha - thetas[root]);

    for (j, g) in groups.iter_mut().enumerate() {
        if j < light {
            (g.up, g.settled) = (g.feed, true);
        } else if j > heavy {
            (g.up, g.settled) = (0.0, true);
        }
    }
    let mut active: Vec<usize> = (light..heavy).collect();
    for _ in 0..4 * groups.len() {
        let open: Vec<usize> = (0..groups.len()).filter(|j| !groups[*j].settled).collect();
        let n = active.len();
        if n != open.len() + 1 {
            break;
        }
        let mut a = vec![0.0; n * n];
        let mut b = vec![0.0; n];
        for (row, &r) in active.iter().enumerate() {
            a[row * n] = 1.0;
            for (k, &j) in open.iter().enumerate() {
                a[row * n + 1 + k] = -carried(&groups[j], r);
            }
            b[row] = groups
                .iter()
                .filter(|g| g.settled)
                .map(|g| carried(g, r) * g.up)
                .sum();
        }
        if !numeric::solve(&mut a, &mut b) {
            break;
        }
        let vapor = b[0];
        for (&j, up) in open.iter().zip(&b[1..]) {
            groups[j].up = *up;
        }
        // The one furthest beyond wholly up or down.
        let beyond = |j: usize| {
            let share = groups[j].up / groups[j].feed;
            (share - 1.0).max(-share)
        };
        let worst = open
            .iter()
            .copied()
            .max_by(|a, b| beyond(*a).total_cmp(&beyond(*b)));
        if let Some(j) = worst.filter(|j| beyond(*j) > 1e-12) {
            let g = &mut groups[j];
            let up = g.up > g.feed;
            (g.up, g.settled) = (if up { g.feed } else { 0.0 }, true);
            let idle = if up {
                active.iter().position(|r| *r >= j)
            } else {
                active.iter().rposition(|r| *r < j)
            };
            match idle {
                Some(k) => active.remove(k),
                None => break,
            };
            continue;
        }
        let needs = |r: usize| groups.iter().map(|g| carried(g, r) * g.up).sum::<f64>();
        let short = (0..thetas.len())
            .filter(|r| !active.contains(r) && needs(*r) > vapor * (1.0 + 1e-9))
            .max_by(|a, b| needs(*a).total_cmp(&needs(*b)));
        let Some(r) = short else {
            return Ok(Least {
                vapor,
                distillate: groups.iter().map(|g| g.up).sum(),
                roots: active.iter().map(|r| thetas[*r]).collect(),
            });
        };
        // The compound on the far side of the keys goes both ways after all.
        let joins = if r < light {
            r
        } else if r >= heavy {
            r + 1
        } else {
            break;
        };
        groups[joins].settled = false;
        active.push(r);
        active.sort_unstable();
    }
    Err(Error::no_convergence(
        "which compounds go both ways at the least reflux",
        1.0,
    ))
}

/// How much more than the fewest stages a reflux takes, by Molokanov's form of Gilliland's correlation.
fn gilliland(fewest: f64, reflux: f64, least: f64) -> f64 {
    let x = (reflux - least) / (reflux + 1.0);
    let y = 1.0 - ((1.0 + 54.4 * x) / (11.0 + 117.2 * x) * (x - 1.0) / x.sqrt()).exp();
    (fewest + y) / (1.0 - y)
}

impl Unit for ShortcutColumn {
    fn ports(&self) -> Ports {
        Ports::exactly(1, 2)
    }

    fn solve(&self, model: &dyn Model, inlets: &[Stream], _outlets: usize) -> Result<Outcome> {
        self.check(model)?;
        let [feed] = inlets else {
            return Err(Error::input(format!(
                "{} inlets for a column with one feed",
                inlets.len()
            )));
        };
        let (p_top, p_bottom) = self.pressures();
        if feed.flow == 0.0 {
            let dry = |p| {
                flash::tp(model, feed.t(), p, feed.z()).map(|state| Stream { flow: 0.0, state })
            };
            return Ok(Outcome {
                outlets: vec![dry(p_top)?, dry(p_bottom)?],
                ..Outcome::default()
            });
        }
        if !(feed.flow > 0.0 && feed.flow.is_finite()) {
            return Err(Error::input(format!("a feed of {} mol/s", feed.flow)));
        }
        let split = self.split(model, feed)?;
        let quality = self.quality(model, feed, 0.5 * (p_top + p_bottom))?;
        let least = least(&split, quality)?;
        // Below that the reboiler would have to condense, or the condenser to boil.
        let vapor = least.vapor.max((1.0 - quality) * feed.flow);
        let least_reflux = (vapor / least.distillate - 1.0).max(0.0);
        let reflux = match self.reflux {
            Reflux::Ratio(r) => r,
            Reflux::TimesMinimum(_) if least_reflux == 0.0 => {
                return Err(Error::input(
                    "this split needs no reflux at all, so no multiple of the least will do: give a ratio",
                ));
            }
            Reflux::TimesMinimum(times) => times * least_reflux,
        };
        if reflux <= least_reflux {
            return Err(Error::input(format!(
                "a reflux ratio of {reflux:.6}: with fewer than {least_reflux:.6} no number of stages is enough"
            )));
        }
        let stages = gilliland(split.stages, reflux, least_reflux);

        let down = split.down();
        let (d, b): (f64, f64) = (split.up.iter().sum(), down.iter().sum());
        // Stages above the feed by those below it (Kirkbride, *Petroleum Refiner* 23, 1944, 321).
        let (l, h) = (split.light, split.heavy);
        let ends = (down[l] / b) / (split.up[h] / d);
        let ratio = (b / d * split.feed[h] / split.feed[l] * ends * ends).powf(0.206);
        let above = stages * ratio / (1.0 + ratio);
        // As the rigorous column counts: a total condenser is stage 1, but not one that parts anything.
        let extra = f64::from(u8::from(self.condenser == Condenser::Total));
        let count = (stages - 1e-9).ceil().max(2.0) + extra;
        let feed_stage = (extra + above.round() + 1.0).clamp(1.0, count);

        // What rises to the condenser holds the distillate and the liquid it returns.
        let returned = reflux * d;
        let (distillate, rising) = if self.condenser == Condenser::Total {
            let liquid = flash::pv(model, p_top, 0.0, &split.top.z)?;
            let rising = (d + returned) * split.top.h();
            (
                Stream {
                    flow: d,
                    state: liquid.clone(),
                },
                rising - returned * liquid.h(),
            )
        } else {
            let liquid = split
                .top
                .liquids()
                .next()
                .ok_or_else(|| Error::OutOfRange("the distillate has no dew point".into()))?;
            let mixed: Vec<f64> = split
                .used
                .iter()
                .map(|&i| d * split.top.z[i] + returned * liquid.x[i])
                .collect();
            let rising = flash::pv(model, p_top, 1.0, &split.whole(model, &mixed))?;
            (
                Stream {
                    flow: d,
                    state: split.top.clone(),
                },
                (d + returned) * rising.h() - returned * liquid.h,
            )
        };
        let bottoms = Stream {
            flow: b,
            state: split.bottom.clone(),
        };
        let condenser = distillate.enthalpy() - rising;
        let heat = distillate.enthalpy() + bottoms.enthalpy() - feed.enthalpy();

        let mut report = Map::new();
        for (name, value) in [
            ("minimum_stages", split.stages),
            ("minimum_reflux_ratio", least_reflux),
            ("reflux_ratio", reflux),
            ("stages", stages),
            ("stages_above_feed", above),
            ("feed_liquid_fraction", quality),
            ("condenser_duty_w", condenser),
            ("reboiler_duty_w", heat - condenser),
        ] {
            report.insert(name.into(), json!(value));
        }
        report.insert("column_stages".into(), json!(count as u64));
        report.insert("column_feed_stage".into(), json!(feed_stage as u64));
        report.insert("underwood_roots".into(), json!(least.roots));
        let mut alpha = vec![Value::Null; model.compounds().len()];
        split
            .used
            .iter()
            .zip(&split.alpha)
            .for_each(|(&i, a)| alpha[i] = json!(a));
        report.insert("relative_volatility".into(), alpha.into());
        Ok(Outcome {
            outlets: vec![distillate, bottoms],
            heat,
            report,
            ..Outcome::default()
        })
    }

    fn pressure(&self, outlet: usize, _p: &[f64], _last: Option<(&[f64], f64)>) -> f64 {
        let (top, bottom) = self.pressures();
        if outlet == 0 { top } else { bottom }
    }
}

pub(super) fn parse(value: Value, model: &dyn Model) -> Result<Box<dyn Unit>> {
    let unit: ShortcutColumn = settings(value)?;
    unit.check(model)?;
    Ok(Box::new(unit))
}
