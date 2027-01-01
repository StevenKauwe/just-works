//! Where to start from: a split between the ends guessed from how volatile the compounds are, constant molar overflow,
//! and a few sweeps of the bubble-point method (Wang and Henke, *Hydrocarbon Processing* 45, 1966, 155). Nothing here
//! reaches an answer; it only decides how many steps Newton's method takes.

use super::solve::{Cascade, Free, Goal, State, dot};
use crate::models::{Phase, Want};
use crate::numeric::root;
use crate::{Props, R, Result, flash};

/// What the estimate needs to know beyond the equations.
pub(super) struct Hints<'a> {
    pub goals: &'a [(Goal, f64)],
    /// How many of the goals are specifications; the others are the flows of the side draws.
    pub specs: usize,
    /// The compounds' feeds, mol/s, and the liquid part of the feed to each stage.
    pub feeds: &'a [f64],
    pub liquid_feed: &'a [f64],
    /// The temperatures of the topmost and the lowest feed, K.
    pub feed_t: [f64; 2],
    /// The reflux and distillate to start from, if they are given.
    pub near: Option<(f64, f64)>,
}

/// A state to start from, and simple goals it nearly meets.
pub(super) struct Start {
    pub state: State,
    pub simple: Vec<(Goal, f64)>,
}

/// `K` at the bottom of the volatility order can be zero to rounding.
fn ln_ratio(a: f64, b: f64) -> f64 {
    (a.max(1e-300) / b.max(1e-300)).ln()
}

/// An estimate with `more` times the reflux, or a stripper's vapour, that seems about right.
pub(super) fn start(cascade: &Cascade, hints: &Hints, more: f64) -> Result<Start> {
    let (n, c) = (cascade.stages(), cascade.compounds());
    let total: f64 = hints.feeds.iter().sum();
    let z: Vec<f64> = hints.feeds.iter().map(|f| f / total).collect();
    let middle = cascade.p[n / 2];

    // How volatile the compounds are where half of the feed boils.
    let half = flash::pv(cascade.model, middle, 0.5, &cascade.whole(&z)).ok();
    let split = half.as_ref().filter(|e| e.phases.len() >= 2);
    let t_mid = half.as_ref().map_or(hints.feed_t[0], |e| e.t);
    let ln_k: Vec<f64> = cascade
        .used
        .iter()
        .map(|&i| match split {
            Some(e) => ln_ratio(e.phases[0].x[i], e.phases[1].x[i]),
            None => cascade.model.compounds()[i].wilson_ln_k(t_mid, middle),
        })
        .collect();
    let latent = split.map_or(10.0 * R * t_mid, |e| {
        (e.phases[0].h - e.phases[1].h).max(R * t_mid)
    });

    let condenser = cascade.total_condenser || cascade.free.contains(&Free::Heat(0));
    let reboiler = cascade.free.contains(&Free::Heat(n - 1));
    let vapor_feed = total - hints.liquid_feed.iter().sum::<f64>();
    let drawn: Vec<(usize, Phase, usize, f64)> = cascade
        .free
        .iter()
        .enumerate()
        .filter_map(|(k, f)| match *f {
            Free::Draw(stage, phase) if !(stage == 0 && cascade.total_condenser) => {
                let flow = hints.goals.iter().find_map(|(g, target)| match g {
                    Goal::Flow(p) if p.draw == Some(k) => Some(*target),
                    _ => None,
                });
                Some((k, phase, stage, flow.unwrap_or(0.1 * total)))
            }
            _ => None,
        })
        .collect();
    let ends = total - drawn.iter().map(|d| d.3).sum::<f64>();
    let distillate = if reboiler && !condenser {
        // No reflux to raise; what makes a stripper easy is to boil off more.
        ends - (ends - distillate(cascade, hints, &ln_k, total, latent, vapor_feed) * ends / total)
            / more
    } else if reboiler {
        distillate(cascade, hints, &ln_k, total, latent, vapor_feed) * ends / total
    } else if condenser {
        // The feed's vapour is all that comes up: what doesn't return leaves.
        let returned = hints.goals.iter().find_map(|(g, target)| match g {
            Goal::Reflux => Some(vapor_feed / (1.0 + target.exp())),
            Goal::Heat(0) if !cascade.total_condenser => {
                Some(vapor_feed + target * cascade.heat_scale() / latent)
            }
            _ => None,
        });
        returned
            .unwrap_or_else(|| distillate(cascade, hints, &ln_k, total, latent, vapor_feed))
            .clamp(0.01 * vapor_feed, 0.99 * vapor_feed.max(0.1 * total))
    } else {
        vapor_feed
    }
    .clamp(1e-6 * ends, (1.0 - 1e-6) * ends);

    // Share the compounds out over the ends as a few stages at total reflux would.
    let sharp = cascade.softness * (0.4 * n as f64).clamp(1.0, 12.0);
    let top = |shift: f64| -> Vec<f64> {
        ln_k.iter()
            .map(|k| 1.0 / (1.0 + (-(sharp * k + shift)).exp()))
            .collect()
    };
    let shift = root("the split", -2000.0, 2000.0, 1e-9, |s| {
        Ok(dot(&top(s), &z) - distillate / ends)
    })?;
    let up = top(shift);
    let x_top: Vec<f64> = (0..c).map(|i| z[i] * up[i] * ends / distillate).collect();
    let x_bottom: Vec<f64> = (0..c)
        .map(|i| z[i] * (1.0 - up[i]) * ends / (ends - distillate))
        .collect();

    // Temperatures at the ends, straight in between.
    let boils = |p: f64, vapor: f64, x: &[f64]| {
        flash::pv(cascade.model, p, vapor, &cascade.whole(x)).map(|e| e.t)
    };
    let mut t_top = hints.feed_t[0];
    let mut t_bottom = hints.feed_t[1];
    if condenser || reboiler {
        let vapor = if cascade.total_condenser { 0.0 } else { 1.0 };
        t_top = boils(cascade.p[0], vapor, &x_top).unwrap_or(t_mid);
        t_bottom = boils(cascade.p[n - 1], 0.0, &x_bottom).unwrap_or(t_mid);
    }
    let along = |j: usize| j as f64 / (n - 1) as f64;

    // Flows. `net` is what leaves each stage for the next.
    let liquid_draw = |j| -> f64 {
        drawn
            .iter()
            .filter(|d| d.1 == Phase::Liquid && d.2 == j)
            .map(|d| d.3)
            .sum()
    };
    let vapor_draw = |j| -> f64 {
        drawn
            .iter()
            .filter(|d| d.1 == Phase::Vapor && d.2 == j)
            .map(|d| d.3)
            .sum()
    };
    let flows = |reflux: f64| -> (Vec<f64>, Vec<f64>) {
        let (mut l, mut v) = (vec![0.0; n], vec![0.0; n]);
        let mut down = 0.0;
        // Everything above the cut between two stages: in with feeds, out with products.
        let mut above = -distillate;
        for j in 0..n {
            v[j] = if j == 0 {
                distillate
            } else {
                down - above + vapor_draw(j)
            };
            let fed: f64 = cascade.feed[j * c..(j + 1) * c].iter().sum();
            above += fed - liquid_draw(j) - vapor_draw(j);
            l[j] = if j == 0 && condenser { reflux } else { down } + hints.liquid_feed[j];
            if j + 1 == n {
                l[j] = ends - distillate;
            }
            down = (l[j] - liquid_draw(j)).max(0.0);
        }
        (l, v)
    };
    let (_, bare) = flows(0.0);
    let keys = {
        // The two compounds between which the cut falls.
        let mut order: Vec<usize> = (0..c).collect();
        order.sort_by(|a, b| ln_k[*b].total_cmp(&ln_k[*a]));
        let gap = order
            .windows(2)
            .min_by(|a, b| {
                let off = |w: &[usize]| (up[w[0]] - 0.5).abs().max((up[w[1]] - 0.5).abs());
                off(a).total_cmp(&off(b))
            })
            .map_or(1.0, |w| ln_k[w[0]] - ln_k[w[1]]);
        gap.exp_m1().max(0.02)
    };
    let mut reflux = distillate * (1.3 / keys).clamp(1.0, 40.0);
    for (goal, target) in hints.goals {
        match goal {
            Goal::Reflux => {
                let top_draw = liquid_draw(0);
                reflux = target.exp() * (distillate + top_draw) + top_draw;
            }
            Goal::Boilup => reflux = target.exp() * (ends - distillate) - bare[n - 1],
            Goal::Heat(j) => {
                let vapor = target.abs() * cascade.heat_scale() / latent;
                reflux = if *j == 0 && cascade.total_condenser {
                    vapor - distillate
                } else if *j == 0 {
                    vapor
                } else {
                    vapor - bare[n - 1]
                };
            }
            _ => {}
        }
    }
    if condenser && !reboiler {
        reflux = vapor_feed - distillate;
    }
    reflux *= more;
    // No stage may start dry.
    let least = bare[1..].iter().fold(f64::INFINITY, |m, v| m.min(*v));
    reflux = reflux
        .max(0.05 * total - least.min(0.0))
        .max(0.02 * distillate);
    let (mut l, mut v) = flows(reflux);
    l.iter_mut().for_each(|l| *l = l.max(0.02 * total));
    v.iter_mut().for_each(|v| *v = v.max(0.02 * total));

    let mut free = vec![0.0; cascade.free.len()];
    for (k, f) in cascade.free.iter().enumerate() {
        free[k] = match *f {
            Free::Heat(0) => -latent * reflux,
            Free::Heat(_) => latent * v[n - 1],
            Free::Draw(0, Phase::Liquid) if cascade.total_condenser => {
                l[0] = reflux + distillate;
                distillate / l[0]
            }
            Free::Draw(stage, phase) => {
                let flow = drawn.iter().find(|d| d.0 == k).map_or(0.0, |d| d.3);
                let from = if phase == Phase::Liquid {
                    l[stage]
                } else {
                    v[stage]
                };
                (flow / from).clamp(1e-6, 0.9)
            }
        };
    }

    let mut state = State {
        l: vec![0.0; n * c],
        v: vec![0.0; n * c],
        t: (0..n)
            .map(|j| t_top + (t_bottom - t_top) * along(j))
            .collect(),
        free,
    };
    let mut x: Vec<Vec<f64>> = (0..n)
        .map(|j| {
            (0..c)
                .map(|i| x_top[i] + (x_bottom[i] - x_top[i]) * along(j))
                .collect()
        })
        .collect();
    let mut y: Vec<Vec<f64>> = (0..n)
        .map(|j| {
            let k = wilson(cascade, j, state.t[j]).ln_k;
            normal(x[j].iter().zip(k).map(|(x, k)| x * k.exp()))
        })
        .collect();
    let mut props = Props::default();
    let sweeps = if condenser || reboiler { 5 } else { 2 };
    for _ in 0..sweeps {
        let ratios: Vec<Ratios> = (0..n)
            .map(|j| ratios(cascade, j, state.t[j], &x[j], &y[j], &mut props))
            .collect();
        // Balances of one compound over all stages: one unknown per stage.
        for i in 0..c {
            let strip: Vec<f64> = (0..n)
                .map(|j| {
                    if j == 0 && cascade.total_condenser {
                        0.0
                    } else {
                        ratios[j].ln_k[i].exp() * v[j] / l[j]
                    }
                })
                .collect();
            let (mut rise, mut constant) = (vec![0.0; n], vec![0.0; n]);
            for j in 0..n {
                let (mut own, mut b) = (1.0 + strip[j], cascade.feed[j * c + i]);
                if j > 0 {
                    let kept = cascade.kept(&state, j - 1, Phase::Liquid);
                    own -= kept * rise[j - 1];
                    b += kept * constant[j - 1];
                }
                let next = if j + 1 < n {
                    cascade.kept(&state, j + 1, Phase::Vapor) * strip[j + 1]
                } else {
                    0.0
                };
                rise[j] = next / own;
                constant[j] = b / own;
            }
            let mut below = 0.0;
            for j in (0..n).rev() {
                below = constant[j] + rise[j] * below;
                state.l[j * c + i] = below.max(1e-200);
            }
        }
        for j in 0..n {
            x[j] = normal(state.l[j * c..(j + 1) * c].iter().copied());
            let step;
            (y[j], step) = boil(&ratios[j], state.t[j], &x[j]);
            if condenser || reboiler {
                state.t[j] /= 1.0 - step;
            }
        }
    }
    // Leave every stage at its bubble point: what each step of Newton's method starts from.
    for j in (0..n).filter(|_| condenser || reboiler) {
        for _ in 0..10 {
            let here = ratios(cascade, j, state.t[j], &x[j], &y[j], &mut props);
            let step;
            (y[j], step) = boil(&here, state.t[j], &x[j]);
            state.t[j] /= 1.0 - step;
            if step.abs() < 1e-3 {
                break;
            }
        }
    }
    for j in 0..n {
        let bubble = j == 0 && cascade.total_condenser;
        let vapor = if bubble { total } else { v[j] };
        for i in 0..c {
            state.l[j * c + i] = l[j] * x[j][i].max(1e-200);
            state.v[j * c + i] = vapor * y[j][i].max(1e-200);
        }
    }

    let mut simple = cascade.simple(reflux / distillate, distillate);
    simple.extend(&hints.goals[hints.specs..]);
    Ok(Start { state, simple })
}

impl Cascade<'_> {
    /// A reflux ratio and a distillate as goals, as many as the column has a condenser and a reboiler to meet them.
    pub fn simple(&self, reflux: f64, distillate: f64) -> Vec<(Goal, f64)> {
        let mut goals = Vec::new();
        if self.drawn(0, Phase::Liquid).is_some() && self.total_condenser
            || self.free.contains(&Free::Heat(0))
        {
            goals.push((Goal::Reflux, reflux.ln()));
        }
        if self.free.contains(&Free::Heat(self.stages() - 1)) {
            goals.push((Goal::Flow(self.top()), distillate.ln()));
        }
        goals
    }
}

/// `ln K` of every compound on a stage and its slope with temperature.
struct Ratios {
    ln_k: Vec<f64>,
    slope: Vec<f64>,
}

fn wilson(cascade: &Cascade, stage: usize, t: f64) -> Ratios {
    let compounds = || cascade.used.iter().map(|&i| &cascade.model.compounds()[i]);
    let soft = cascade.softness;
    Ratios {
        ln_k: compounds()
            .map(|c| (soft * c.wilson_ln_k(t, cascade.p[stage])).clamp(-200.0, 200.0))
            .collect(),
        slope: compounds()
            .map(|c| soft * 5.373 * (1.0 + c.omega) * c.tc / (t * t))
            .collect(),
    }
}

/// By the model, or by Wilson's estimate where it has no liquid.
fn ratios(
    cascade: &Cascade,
    stage: usize,
    t: f64,
    x: &[f64],
    y: &[f64],
    props: &mut Props,
) -> Ratios {
    let mut phase = |x: &[f64], phase: Phase| -> Option<(Vec<f64>, Vec<f64>)> {
        let x = cascade.whole(x);
        cascade
            .model
            .props(t, cascade.p[stage], &x, phase, Want::Slopes, props)
            .ok()?;
        let used = |all: &[f64]| cascade.used.iter().map(|&i| all[i]).collect();
        (props.root == Some(phase)).then(|| (used(&props.ln_phi), used(&props.dt)))
    };
    let Some((liquid, dl)) = phase(x, Phase::Liquid) else {
        return wilson(cascade, stage, t);
    };
    let gas = || (vec![0.0; x.len()], vec![0.0; x.len()]);
    let (vapor, dv) = phase(y, Phase::Vapor).unwrap_or_else(gas);
    let soft = cascade.softness;
    let less = |a: &[f64], b: &[f64]| -> Vec<f64> {
        a.iter().zip(b).map(|(a, b)| soft * (a - b)).collect()
    };
    Ratios {
        ln_k: less(&liquid, &vapor)
            .iter()
            .map(|k| k.clamp(-200.0, 200.0))
            .collect(),
        slope: less(&dl, &dv),
    }
}

/// The vapour over the liquid `x`, and the relative step in `1/T` towards its bubble point.
fn boil(ratios: &Ratios, t: f64, x: &[f64]) -> (Vec<f64>, f64) {
    let part: Vec<f64> = x
        .iter()
        .zip(&ratios.ln_k)
        .map(|(x, k)| x * k.exp())
        .collect();
    let sum: f64 = part.iter().sum();
    let y = normal(part.into_iter());
    let step = -sum.ln() / (dot(&y, &ratios.slope) * t);
    (
        y,
        if step.is_finite() {
            step.clamp(-0.12, 0.12)
        } else {
            0.0
        },
    )
}

fn normal(x: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut x: Vec<f64> = x.collect();
    let sum: f64 = x.iter().sum();
    x.iter_mut().for_each(|x| *x /= sum);
    x
}

/// How much should leave at the top for the goals, mol/s, were the split sharp.
fn distillate(
    cascade: &Cascade,
    hints: &Hints,
    ln_k: &[f64],
    total: f64,
    latent: f64,
    vapor_feed: f64,
) -> f64 {
    let c = ln_k.len();
    let top = cascade.top();
    let bottom = cascade.bottom();
    let mut purities: Vec<(bool, usize, f64)> = Vec::new();
    let mut guess = None;
    for (goal, target) in hints.goals {
        let value = cascade.unscale(goal, *target);
        match goal {
            Goal::Flow(p) if *p == top => return value,
            Goal::Flow(p) if *p == bottom => {
                let drawn: f64 = hints
                    .goals
                    .iter()
                    .filter(|(g, _)| matches!(g, Goal::Flow(p) if *p != bottom && *p != top))
                    .map(|(g, t)| cascade.unscale(g, *t))
                    .sum();
                // Undo the scaling by what the draws leave.
                return (total - drawn - value) * total / (total - drawn);
            }
            Goal::Purity(p, i) if *p == top || *p == bottom => {
                purities.push((*p == top, *i, value));
            }
            Goal::Recovery(p, i) if *p == top || *p == bottom => {
                let lighter: f64 = (0..c)
                    .filter(|k| ln_k[*k] > ln_k[*i])
                    .map(|k| hints.feeds[k])
                    .sum();
                let up = if *p == top { value } else { 1.0 - value };
                guess = Some(lighter + up * hints.feeds[*i]);
            }
            _ => {}
        }
    }
    if let [(a_top, a, x), (b_top, b, y)] = purities[..]
        && a == b
        && a_top != b_top
    {
        let (x, y) = if a_top { (x, y) } else { (y, x) };
        let share = (hints.feeds[a] / total - y) / (x - y);
        if share > 0.0 && share < 1.0 {
            return share * total;
        }
    }
    if guess.is_none() && purities.is_empty() {
        // Two of these fix the flows by themselves: `up` is the vapour under the condenser, by the share of the
        // distillate in it and by the bottoms.
        let (mut reflux, mut boilup, mut up) = (None, None, None);
        for (goal, target) in hints.goals {
            let value = cascade.unscale(goal, *target);
            match goal {
                Goal::Reflux => reflux = Some(value),
                Goal::Boilup => boilup = Some(value),
                Goal::Heat(0) => up = Some(-value / latent),
                Goal::Heat(_) => up = Some(value / latent + vapor_feed),
                _ => {}
            }
        }
        guess = match (reflux, boilup, up) {
            (Some(r), Some(s), _) => Some((s * total + vapor_feed) / (r + 1.0 + s)),
            (Some(r), _, Some(v)) => Some(v / (r + 1.0)),
            (_, Some(s), Some(v)) => Some(total - (v - vapor_feed) / s),
            _ => None,
        }
        .map(|d| d.clamp(0.1 * total, 0.9 * total));
    }
    if guess.is_none()
        && let Some((at_top, i, value)) = purities.first().copied()
    {
        let sum = |keep: &dyn Fn(f64) -> bool| -> f64 {
            (0..c)
                .filter(|k| keep(ln_k[*k]))
                .map(|k| hints.feeds[k])
                .sum()
        };
        let wanted = value > hints.feeds[i] / total;
        let own = if at_top {
            sum(&|k| k > ln_k[i])
        } else {
            sum(&|k| k < ln_k[i])
        };
        // Either all of it is there, thinned by what boils next to it, or a trace of what should leave at the other
        // end.
        let product = if wanted {
            (hints.feeds[i] / value).max(own + hints.feeds[i])
        } else {
            own / (1.0 - value)
        };
        guess = Some(if at_top { product } else { total - product });
    }
    guess
        .unwrap_or(0.5 * total)
        .clamp(0.02 * total, 0.98 * total)
}
