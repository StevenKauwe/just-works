//! How a column gets solved when Newton's method doesn't get there at once: by way of columns that are easier.
//!
//! Two things make a column hard. Between compounds that part easily the profiles are nearly steps, and where a step
//! stands hangs on next to nothing; so solve first for `K` to a power below 1, which smooths them, and sharpen from
//! there. And what is asked for may lie far from any estimate; so solve first for a reflux and a distillate, which
//! almost always works, and walk from what that column does to what is asked for. The straight way there can lead
//! through columns that can't be; then look over the refluxes and distillates there are for the nearest to go on from.

use super::solve::{At, Cascade, Free, Goal, State};
use super::start::{Hints, start};
use crate::models::Phase;
use crate::{Error, Props, Result, flash, numeric};
use rayon::prelude::*;
use std::cell::RefCell;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
use std::sync::Mutex;

#[derive(Clone)]
pub(super) struct Solved {
    pub state: State,
    pub at: Vec<At>,
    /// Steps of Newton's method on the way here.
    pub steps: usize,
}

/// Why it can't be solved, and the nearest thing that was.
pub(super) struct Failure {
    pub error: Error,
    pub nearest: Option<Box<Solved>>,
    /// Whether nothing beyond the nearest can be.
    pub sure: bool,
}

/// What can be wrong with a solution of the equations.
enum Doubt {
    /// A stage whose liquid would part in two, where only one was looked for.
    Parts(usize),
    Wrong(Error),
}

/// Whether a solution of the equations is one: not two phases that are the same, nor a liquid that would part.
fn doubt(cascade: &Cascade, there: &Solved) -> Option<Doubt> {
    let wrong = |what: String| Some(Doubt::Wrong(Error::OutOfRange(what)));
    for (j, here) in there.at.iter().enumerate() {
        let (stage, t, p) = (j + 1, there.state.t[j], cascade.p[j]);
        if here.v.volume < 1.001 * here.l.volume {
            return wrong(format!(
                "vapour and liquid are the same on stage {stage}, at {t:.2} K and {p:.4e} Pa: too near the critical point"
            ));
        }
        if !cascade.model.splits_liquids() {
            continue;
        }
        if here.l.second.is_some() && here.made.is_some() {
            return wrong(format!(
                "the liquid on stage {stage} parts in two, and a rate of reaction needs one"
            ));
        }
        // Each liquid by itself has to stay one.
        let c = cascade.compounds();
        let l = &there.state.l[j * c..(j + 1) * c];
        let first: Vec<f64> = match &here.l.second {
            Some(second) => l.iter().zip(&second.l).map(|(l, s)| l - s).collect(),
            None => l.to_vec(),
        };
        if j == 0 && cascade.total_condenser && cascade.subcooling > 0.0 && !cascade.parts {
            // What stays one as it boils may part as it cools.
            let mut props = Props::default();
            if cascade
                .second_liquid(t - cascade.subcooling, p, l, None, &mut props)
                .is_some()
            {
                return Some(Doubt::Parts(stage));
            }
        }
        let flow: f64 = first.iter().sum();
        let x = cascade.whole(&first.iter().map(|l| l / flow).collect::<Vec<_>>());
        match flash::tp(cascade.model, t, p, &x) {
            Ok(e) if e.liquids().filter(|l| l.fraction > 1e-6).count() > 1 => {
                return if cascade.parts {
                    wrong(format!(
                        "stage {stage} has more liquids than two, or two that were not found"
                    ))
                } else {
                    Some(Doubt::Parts(stage))
                };
            }
            Err(e) => return Some(Doubt::Wrong(e)),
            _ => {}
        }
    }
    None
}

/// Newton's method to the goals from `state`, and only what [`doubt`] lets pass.
fn finish(cascade: &Cascade, state: State, goals: &[(Goal, f64)]) -> Result<Solved> {
    let there = cascade.newton(state, goals)?;
    match doubt(cascade, &there) {
        None => Ok(there),
        Some(Doubt::Wrong(error)) => Err(error),
        Some(Doubt::Parts(stage)) => {
            let error = Error::OutOfRange(format!("the liquid on stage {stage} parts in two"));
            let parting = Cascade {
                parts: true,
                ..cascade.clone()
            };
            let little = |part: f64, state| {
                let some = Cascade {
                    counts: part,
                    ..parting.clone()
                };
                some.newton_within(PATIENCE, state, goals)
            };
            let two = parting
                .newton(there.state.clone(), goals)
                .or_else(|_| walk(there.clone(), 0.2, 2e-3, little))
                .map_err(|_| error)?;
            match doubt(&parting, &two) {
                None => Ok(Solved {
                    steps: two.steps + there.steps,
                    ..two
                }),
                Some(Doubt::Wrong(error)) => Err(error),
                Some(Doubt::Parts(_)) => unreachable!("two liquids were looked for"),
            }
        }
    }
}

pub(super) fn solve(cascade: &Cascade, hints: &Hints) -> std::result::Result<Solved, Failure> {
    if cascade.decanter.is_some() {
        return decanted(cascade, hints);
    }
    if cascade.reacting.is_some() {
        return reacted(cascade, hints);
    }
    plain(cascade, hints)
}

fn plain(cascade: &Cascade, hints: &Hints) -> std::result::Result<Solved, Failure> {
    if let Some((reflux, distillate)) = hints.near {
        return near(cascade, hints, reflux, distillate);
    }
    let first = match start(cascade, hints, 1.0) {
        Ok(begin) => match finish(cascade, begin.state, hints.goals) {
            Ok(done) => return Ok(done),
            Err(e) => e,
        },
        Err(e) => e,
    };
    let failure = match with_reflux(cascade, hints) {
        Ok(done) => return Ok(done),
        Err(Some(failure)) if failure.sure => failure,
        Err(_) => {
            let failure = match gentle(cascade, hints, first) {
                Ok(done) => return Ok(done),
                Err(failure) => failure,
            };
            if hints.specs == 0 {
                return held(cascade, hints)
                    .or_else(|_| fed(cascade, hints))
                    .map_err(|other| match other {
                        Some(error) => Failure {
                            error,
                            nearest: None,
                            sure: false,
                        },
                        None => failure,
                    });
            }
            match search(cascade, hints) {
                Ok(done) => return Ok(done),
                Err(other) => match (failure.nearest.is_some(), other) {
                    (false, Some(other)) => other,
                    _ => failure,
                },
            }
        }
    };
    // An end for good, of columns whose liquids are each one.
    let near = failure.nearest.as_ref().filter(|_| failure.sure);
    let settled = near.is_some_and(|n| !matches!(doubt(cascade, n), Some(Doubt::Parts(_))));
    if cascade.model.splits_liquids() && !cascade.parts && !settled {
        // Where one liquid is not stable by itself, its equations may lead nowhere.
        let parting = Cascade {
            parts: true,
            ..cascade.clone()
        };
        let begin = start(cascade, hints, 1.0).ok();
        let nearest = failure.nearest.as_ref().map(|n| n.state.clone());
        let two = begin.into_iter().map(|b| b.state).chain(nearest);
        let two: Vec<State> = two
            .filter(|state| {
                let at = parting.at(state, None);
                at.is_ok_and(|at| at.iter().any(|a| a.l.second.is_some()))
            })
            .collect();
        if two.is_empty() {
            return Err(failure);
        }
        for state in two {
            if let Ok(done) = finish(&parting, state, hints.goals) {
                return Ok(done);
            }
        }
        match with_reflux(&parting, hints) {
            Ok(done) => return Ok(done),
            // The equations are met, but not by a column there can be.
            Err(Some(wrong)) if !wrong.sure => return search(&parting, hints).map_err(|_| wrong),
            Err(_) => {}
        }
        if let Ok(done) = search(&parting, hints) {
            return Ok(done);
        }
    }
    Err(failure)
}

/// Whether what is asked for is the reflux (or boilup) and how much leaves at an end.
fn simple(cascade: &Cascade, asked: &[(Goal, f64)]) -> bool {
    let ends = [cascade.top(), cascade.bottom()].map(Goal::Flow);
    let has = |goals: &[Goal]| asked.iter().any(|(g, _)| goals.contains(g));
    asked.len() == 2 && has(&[cascade.inner()]) && has(&ends)
}

/// Reflux ratios to come from, over the one that is asked for.
const RICHER: [f64; 5] = [3.0, 10.0, 30.0, 0.3, 0.1];

/// Where a reflux ratio and a product's flow are asked for: from another reflux ratio with the same products. What goes
/// up and down inside grows with the reflux on every stage, so where that way ends at a stage without vapour or liquid
/// there is no column with less, and an error says so. It ends for good, too, where vapour and liquid become the same.
/// Without that, an error is what is wrong with the column that was found, and none is an end that tells nothing.
fn with_reflux(cascade: &Cascade, hints: &Hints) -> std::result::Result<Solved, Option<Failure>> {
    let asked = &hints.goals[..hints.specs];
    let reflux = asked.iter().position(|(g, _)| *g == Goal::Reflux);
    let (Some(k), true) = (reflux, simple(cascade, asked)) else {
        return Err(None);
    };
    let mut wrong = None;
    for times in RICHER {
        let to = |part: f64| {
            let mut goals = hints.goals.to_vec();
            goals[k].1 += (1.0 - part) * times.ln();
            goals
        };
        let goals = to(0.0);
        let there = Hints {
            goals: &goals,
            ..*hints
        };
        let Ok(base) = start(cascade, &there, 1.0)
            .and_then(|b| cascade.newton_within(PATIENCE, b.state, &goals))
        else {
            continue;
        };
        let walked = walk(base, 0.3, 1e-3, |part, state| {
            cascade.newton_within(PATIENCE, state, &to(part))
        });
        match walked {
            Ok(there) => match finish(cascade, there.state, hints.goals) {
                Ok(sure) => {
                    return Ok(Solved {
                        steps: there.steps + sure.steps,
                        ..sure
                    });
                }
                Err(error) => wrong = Some(error),
            },
            Err(failure) => {
                let end = failure.nearest.as_ref();
                let dry = end.is_some_and(|n| cascade.dry(&n.state, &n.at).is_some());
                if times > 1.0 && dry || end.is_some_and(|n| cascade.critical(&n.at).is_some()) {
                    return Err(Some(Failure {
                        sure: true,
                        ..failure
                    }));
                }
            }
        }
    }
    Err(wrong.map(|error| Failure {
        error,
        nearest: None,
        sure: false,
    }))
}

/// How many times the liquid (or the vapour) fed is raised at first, where a column without condenser and reboiler
/// has little of it.
const MORE: [f64; 4] = [30.0, 100.0, 10.0, 300.0];

/// From a column with much more liquid coming in, or vapour if there is less of that, down to what there is. An error
/// tells how little of it still works.
fn fed(cascade: &Cascade, hints: &Hints) -> std::result::Result<Solved, Option<Error>> {
    let c = cascade.compounds();
    let liquid: f64 = hints.liquid_feed.iter().sum();
    let scarce_liquid = liquid < 0.5 * cascade.flow;
    let raised: Vec<bool> = (0..cascade.stages())
        .map(|j| {
            let all: f64 = cascade.feed[j * c..(j + 1) * c].iter().sum();
            all > 0.0 && (hints.liquid_feed[j] > 0.5 * all) == scarce_liquid
        })
        .collect();
    if !raised.contains(&true) {
        return Err(None);
    }
    let with = |times: f64| {
        let mut out = cascade.clone();
        for j in (0..raised.len()).filter(|j| raised[*j]) {
            for row in [&mut out.feed, &mut out.feed_vapor] {
                row[j * c..(j + 1) * c].iter_mut().for_each(|f| *f *= times);
            }
            out.heat[j] *= times;
        }
        out
    };
    let begin = MORE.iter().find_map(|&most| {
        let more = with(most);
        let mut feeds = vec![0.0; c];
        for row in more.feed.chunks_exact(c) {
            feeds.iter_mut().zip(row).for_each(|(f, m)| *f += m);
        }
        let times = |j: usize| if raised[j] { most } else { 1.0 };
        let liquid_feed: Vec<f64> = hints
            .liquid_feed
            .iter()
            .enumerate()
            .map(|(j, l)| l * times(j))
            .collect();
        let hints = Hints {
            feeds: &feeds,
            liquid_feed: &liquid_feed,
            ..*hints
        };
        let more = Cascade {
            flow: feeds.iter().sum(),
            ..more
        };
        let direct = start(&more, &hints, 1.0).and_then(|b| more.newton(b.state, hints.goals));
        Some((direct.ok().or_else(|| held(&more, &hints).ok())?, most))
    });
    let Some((begin, most)) = begin else {
        return Err(None);
    };
    let mut least = most;
    let there = walk(begin, 0.1, 2e-3, |part, state| {
        let times = most.powf(1.0 - part);
        let there = with(times).newton(state, hints.goals)?;
        least = times;
        Ok(there)
    });
    match there {
        Ok(there) => finish(cascade, there.state, hints.goals).map_err(Some),
        Err(failure) => {
            let dry = failure.nearest.and_then(|n| {
                let near = Cascade {
                    flow: cascade.flow,
                    ..with(least)
                };
                near.dry(&n.state, &n.at)
            });
            let what = if scarce_liquid { "liquid" } else { "vapour" };
            let why = dry.map_or(String::new(), |d| format!(", and with that {d}"));
            Err(Some(Error::OutOfRange(format!(
                "a column with too little {what} fed to it: it takes about {least:.3} times as much for one that works{why}"
            ))))
        }
    }
}

/// The answer that a column with this reflux and this distillate leads to by the shortest way.
fn near(
    cascade: &Cascade,
    hints: &Hints,
    reflux: f64,
    distillate: f64,
) -> std::result::Result<Solved, Failure> {
    let mut goals = cascade.simple(reflux, distillate);
    if goals.len() == 1 {
        // Two distillates can share a reflux ratio, but there is one column for each distillate.
        goals = vec![(Goal::Flow(cascade.top()), distillate.ln())];
    }
    goals.extend(&hints.goals[hints.specs..]);
    let there = plain(
        cascade,
        &Hints {
            goals: &goals,
            near: None,
            ..*hints
        },
    )?;
    let from = Tried {
        off: missing(cascade, &hints.goals[..hints.specs], &there),
        simple: goals[..hints.specs].to_vec(),
        at: there.clone(),
    };
    let done = match descend(cascade, &from, hints) {
        Some(done) => done,
        None => approach(cascade, there, hints.goals, 2e-3)?,
    };
    finish(cascade, done.state, hints.goals).map_err(|error| Failure {
        error,
        nearest: None,
        sure: false,
    })
}

/// By way of softer compounds and simpler goals.
fn gentle(
    cascade: &Cascade,
    hints: &Hints,
    mut error: Error,
) -> std::result::Result<Solved, Failure> {
    let lost = |error| Failure {
        error,
        nearest: None,
        sure: false,
    };
    let sure = |done: Solved| match finish(cascade, done.state, hints.goals) {
        Ok(sure) => Ok(Solved {
            steps: done.steps + sure.steps,
            ..sure
        }),
        Err(error) => Err(lost(error)),
    };
    let softness = (8.0 / cascade.stages() as f64).clamp(0.1, 0.5);
    let soft = cascade.softened(softness, 0.0);
    for more in [1.0, 3.0, 10.0] {
        let begin = start(&soft, hints, more).map_err(lost)?;
        let base = match soft.newton(begin.state, &begin.simple) {
            Ok(base) => base,
            Err(e) => {
                error = e;
                if hints.specs == 0 {
                    break;
                }
                continue;
            }
        };
        let again = base.clone();
        let sharpen = |from: Solved, goals: &[(Goal, f64)]| {
            walk(from, 0.4, 3e-3, |part, state| {
                cascade.softened(softness, part).newton(state, goals)
            })
        };
        if let Ok(there) = approach(&soft, base, hints.goals, 0.03)
            && let Ok(done) = sharpen(there, hints.goals)
        {
            return sure(done);
        }
        match sharpen(again, &begin.simple) {
            Ok(base) => return approach(cascade, base, hints.goals, 2e-3).and_then(sure),
            Err(failure) => error = failure.error,
        }
    }
    Err(lost(error))
}

/// A column with neither condenser nor reboiler, from one whose temperatures are held: those equations hardly bend.
fn held(cascade: &Cascade, hints: &Hints) -> std::result::Result<Solved, Failure> {
    let lost = |error| Failure {
        error,
        nearest: None,
        sure: false,
    };
    let begin = start(cascade, hints, 1.0).map_err(lost)?;
    let hold = |part: f64| Cascade {
        held: Some((part, begin.state.t.clone())),
        ..cascade.clone()
    };
    let base = hold(0.0)
        .newton(begin.state.clone(), hints.goals)
        .map_err(lost)?;
    let there = walk(base, 0.3, 1e-3, |part, state| {
        hold(part).newton(state, hints.goals)
    })?;
    finish(cascade, there.state, hints.goals).map_err(lost)
}

/// Walk from what a solved column does to `goals`.
fn approach(
    cascade: &Cascade,
    base: Solved,
    goals: &[(Goal, f64)],
    least: f64,
) -> std::result::Result<Solved, Failure> {
    let from: Vec<f64> = goals
        .iter()
        .map(|(goal, _)| cascade.value(goal, &base.state, &base.at))
        .collect();
    walk(base, 0.5, least, |part, state| {
        let between: Vec<(Goal, f64)> = goals
            .iter()
            .zip(&from)
            .map(|((goal, to), from)| (*goal, from + part * (to - from)))
            .collect();
        cascade.newton(state, &between)
    })
}

/// Shares of the feeds to try as distillate, and liquids to return over all the feeds, the most first: a column with
/// much of it is the easiest to solve.
const DISTILLATES: [f64; 8] = [0.05, 0.13, 0.22, 0.33, 0.5, 0.7, 0.85, 0.95];
const RETURNED: [f64; 5] = [10.0, 3.0, 1.0, 0.4, 0.1];
/// From how many of those to go on.
const NEAREST: usize = 4;
/// How many of them it takes to do without those of a lower pressure.
const FEW: usize = 4;

/// A column solved for simple goals, and what it lacks of those asked for.
#[derive(Clone)]
struct Tried {
    at: Solved,
    simple: Vec<(Goal, f64)>,
    off: Vec<f64>,
}

/// The most steps of Newton's method for each of the many columns that only lead on to others.
const PATIENCE: usize = 50;

/// Columns of all kinds, solved for a reflux and a distillate (whichever of them is free).
struct Grid {
    /// The distillates, over all that is fed and not drawn.
    shares: Vec<f64>,
    /// For each of them and each of [`RETURNED`], the column if there was one.
    found: Vec<Vec<Option<Tried>>>,
}

impl Grid {
    fn all(&self) -> Vec<Tried> {
        self.found.iter().flatten().flatten().cloned().collect()
    }
}

/// The simple goals of one of a [`Grid`].
fn plan(cascade: &Cascade, hints: &Hints, returned: f64, share: f64) -> Vec<(Goal, f64)> {
    let draws = &hints.goals[hints.specs..];
    let total: f64 = hints.feeds.iter().sum();
    let taken: f64 = draws.iter().map(|(g, x)| cascade.unscale(g, *x)).sum();
    let distillate = share * (total - taken);
    let mut goals = cascade.simple(returned * total / distillate, distillate);
    goals.extend(draws);
    goals
}

/// How much of what is fed and not drawn is asked for at the top, if that is.
fn asked_share(cascade: &Cascade, hints: &Hints) -> Option<f64> {
    let (asked, draws) = hints.goals.split_at(hints.specs);
    let total: f64 = hints.feeds.iter().sum();
    let left = total
        - draws
            .iter()
            .map(|(g, x)| cascade.unscale(g, *x))
            .sum::<f64>();
    let of = |(goal, x): &(Goal, f64)| match goal {
        Goal::Flow(p) if *p == cascade.top() => Some(cascade.unscale(goal, *x)),
        Goal::Flow(p) if *p == cascade.bottom() => Some(left - cascade.unscale(goal, *x)),
        _ => None,
    };
    asked.iter().find_map(of).map(|d| d / left)
}

/// The columns of a grid that only come by way of softer compounds; how many there were. Where the distillate is asked
/// for, only with that and its neighbours.
fn fill(cascade: &Cascade, hints: &Hints, grid: &mut Grid) -> usize {
    let asked = &hints.goals[..hints.specs];
    let only = asked_share(cascade, hints).filter(|_| simple(cascade, asked));
    let shares = &grid.shares;
    let at = only.and_then(|s| shares.iter().position(|x| (x - s).abs() < 1e-9));
    let missed: Vec<(usize, usize)> = (0..shares.len())
        .filter(|k| at.is_none_or(|at| at.abs_diff(*k) <= 1))
        .flat_map(|k| (0..RETURNED.len()).map(move |q| (k, q)))
        .filter(|(k, q)| grid.found[*k][*q].is_none())
        .collect();
    let more: Vec<(usize, usize, Tried)> = missed
        .into_par_iter()
        .filter_map(|(k, q)| {
            let goals = plan(cascade, hints, RETURNED[q], shares[k]);
            let hints = Hints {
                goals: &goals,
                ..*hints
            };
            let lost = Error::no_convergence("the column", f64::NAN);
            let at = gentle(cascade, &hints, lost).ok()?;
            let off = missing(cascade, asked, &at);
            let simple = goals;
            Some((k, q, Tried { at, simple, off }))
        })
        .collect();
    let count = more.len();
    for (k, q, one) in more {
        grid.found[k][q] = Some(one);
    }
    count
}

fn grid(cascade: &Cascade, hints: &Hints) -> Grid {
    let asked = &hints.goals[..hints.specs];
    let total: f64 = hints.feeds.iter().sum();
    let tried = |goals: Vec<(Goal, f64)>, at: Solved| Tried {
        off: missing(cascade, asked, &at),
        simple: goals,
        at,
    };
    let goals = |returned, share| plan(cascade, hints, returned, share);
    let along = |share: f64| {
        let mut found: Vec<Option<Tried>> = Vec::new();
        for returned in RETURNED {
            let goals = goals(returned, share);
            let hints = Hints {
                goals: &goals,
                ..*hints
            };
            let begin = start(cascade, &hints, 1.0);
            let solved = begin.and_then(|begin| {
                cascade
                    .newton_within(PATIENCE, begin.state, &goals)
                    .or_else(|e| {
                        let near = found.last().and_then(Option::as_ref).ok_or(e)?;
                        cascade.newton_within(PATIENCE, near.at.state.clone(), &goals)
                    })
            });
            found.push(solved.ok().map(|at| tried(goals, at)));
        }
        found
    };
    let mut shares = DISTILLATES.to_vec();
    if hints.specs == 2 {
        // Columns change most where a compound's last leaves at the top: one a little short of each such place.
        let mut order: Vec<usize> = (0..hints.feeds.len()).collect();
        let by = |i: &usize| {
            let compound = &cascade.model.compounds()[cascade.used[*i]];
            compound.wilson_ln_k(hints.feed_t[0], cascade.p[0])
        };
        order.sort_by(|a, b| by(b).total_cmp(&by(a)));
        let mut lighter = 0.0;
        for i in order {
            lighter += hints.feeds[i] / total;
            let share = 0.92 * lighter;
            if lighter > 0.05 && lighter < 0.99 && shares.iter().all(|s| (s - share).abs() > 0.03) {
                shares.push(share);
            }
        }
        // And the one that is asked for, if it is.
        let asked = asked_share(cascade, hints);
        if let Some(share) = asked.filter(|s| (0.001..0.999).contains(s)) {
            shares.retain(|s| (s - share).abs() > 0.02);
            shares.push(share);
        }
        shares.sort_by(f64::total_cmp);
    }
    let mut found: Vec<Vec<Option<Tried>>> = shares.par_iter().map(|s| along(*s)).collect();
    if hints.specs == 2 {
        // What the estimates miss, from its neighbours with a little more or less distillate.
        found = (0..found.len())
            .into_par_iter()
            .map(|k| {
                (0..RETURNED.len())
                    .map(|q| {
                        if let Some(there) = &found[k][q] {
                            return Some(there.clone());
                        }
                        let beside = [k.checked_sub(1), Some(k + 1)];
                        beside.into_iter().flatten().find_map(|b| {
                            let from = found.get(b)?[q].as_ref()?;
                            let to = goals(RETURNED[q], shares[k]);
                            let mut now = from.simple.clone();
                            let there = walk(from.at.clone(), 0.5, 0.05, |part, state| {
                                for ((n, f), t) in now.iter_mut().zip(&from.simple).zip(&to) {
                                    n.1 = f.1 + part * (t.1 - f.1);
                                }
                                cascade.newton_within(PATIENCE, state, &now)
                            });
                            Some(tried(to, there.ok()?))
                        })
                    })
                    .collect()
            })
            .collect();
    }
    Grid { shares, found }
}

/// What part of its own pressure a column is tried at where nothing works at that.
const LOWER: f64 = 0.3;

/// Where no column works at its pressure: solve them at a lower one and raise it.
fn raised(cascade: &Cascade, hints: &Hints) -> std::result::Result<Vec<Tried>, Option<Failure>> {
    let at = |part: f64| Cascade {
        p: cascade
            .p
            .iter()
            .map(|p| p * LOWER.powf(1.0 - part))
            .collect(),
        ..cascade.clone()
    };
    let asked = &hints.goals[..hints.specs];
    let tried: Vec<(f64, std::result::Result<Tried, Failure>)> = grid(&at(0.0), hints)
        .all()
        .into_par_iter()
        .map(|from| {
            let mut reached = 0.0;
            let there = walk(from.at, 0.3, 1e-2, |part, state| {
                let there = at(part).newton_within(PATIENCE, state, &from.simple)?;
                if alike(&there).1 < 1.001 {
                    return Err(Error::no_convergence("the column", f64::NAN));
                }
                reached = part;
                Ok(there)
            });
            let there = there.map(|there| Tried {
                off: missing(cascade, asked, &there),
                simple: from.simple,
                at: there,
            });
            (reached, there)
        })
        .collect();
    let mut furthest: Option<(f64, usize)> = None;
    let mut found = Vec::new();
    for (reached, one) in tried {
        match one {
            Ok(one) => found.push(one),
            Err(Failure {
                nearest: Some(near),
                ..
            }) if furthest.is_none_or(|f| f.0 < reached) => {
                let (stage, ratio) = alike(&near);
                if ratio < 3.0 {
                    furthest = Some((reached, stage));
                }
            }
            Err(_) => {}
        }
    }
    if !found.is_empty() {
        return Ok(found);
    }
    Err(furthest.map(|(part, stage)| Failure {
        error: Error::OutOfRange(format!(
            "no column works at this pressure: up to about {:.3e} Pa at the top some do, and there vapour and liquid become the same on stage {}, at the critical point",
            at(part).p[0],
            stage + 1
        )),
        nearest: None,
        sure: false,
    }))
}

/// The stage where vapour and liquid differ least, and their volumes' ratio.
fn alike(there: &Solved) -> (usize, f64) {
    let ratios = there.at.iter().map(|a| a.v.volume / a.l.volume);
    ratios
        .enumerate()
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap_or((0, f64::INFINITY))
}

/// From the columns that come nearest to the goals on to the goals themselves. An error is the nearest there was.
fn search(cascade: &Cascade, hints: &Hints) -> std::result::Result<Solved, Option<Failure>> {
    let mut grid = grid(cascade, hints);
    let mut found = grid.all();
    let mut lower = Vec::new();
    if found.len() < FEW {
        match raised(cascade, hints) {
            Ok(more) => lower = more,
            Err(failure) if found.is_empty() => return Err(failure),
            Err(_) => {}
        }
    }
    found.extend_from_slice(&lower);
    let failure = match look(cascade, hints, found) {
        Err(Some(failure)) => failure,
        other => return other,
    };
    // Once more and slower, unless it is clear what stands in the way.
    let near = failure.nearest.as_ref();
    let clear = near.is_none_or(|n| cascade.edge(&n.state, &n.at).is_some());
    if clear || hints.specs < 2 || fill(cascade, hints, &mut grid) == 0 {
        return Err(Some(failure));
    }
    let mut found = grid.all();
    found.extend(lower);
    look(cascade, hints, found)
}

fn look(
    cascade: &Cascade,
    hints: &Hints,
    mut found: Vec<Tried>,
) -> std::result::Result<Solved, Option<Failure>> {
    let asked = &hints.goals[..hints.specs];
    // What is missing counts by how much of it these columns differ in.
    let spread: Vec<f64> = (0..asked.len())
        .map(|i| {
            let of = || found.iter().map(|f| f.off[i]);
            let apart = of().fold(f64::NEG_INFINITY, f64::max) - of().fold(f64::INFINITY, f64::min);
            if apart > 0.0 { apart } else { 1.0 }
        })
        .collect();
    let far = |off: &[f64]| {
        let parts = off.iter().zip(&spread).map(|(o, s)| (o / s).abs());
        parts.fold(0.0, f64::max)
    };
    found.sort_by(|a, b| far(&a.off).total_cmp(&far(&b.off)));
    let sure = |done: Solved| {
        let sure = finish(cascade, done.state, hints.goals).ok()?;
        Some(Solved {
            steps: done.steps + sure.steps,
            ..sure
        })
    };
    for from in found.iter().take(NEAREST) {
        if let Some(done) = descend(cascade, from, hints).and_then(sure) {
            return Ok(done);
        }
    }
    let ends = Mutex::new(Vec::new());
    if let Some(done) = follow(cascade, &found, hints, &sure, &ends) {
        return Ok(done);
    }
    // Of where the lines ended, those say most that ended at a stage without vapour or liquid.
    let mut nearest = found.swap_remove(0);
    let mut dry = false;
    for end in ends.into_inner().unwrap_or_default() {
        let end: Tried = end;
        let ended = cascade.edge(&end.at.state, &end.at.at).is_some();
        if (ended, -far(&end.off)) > (dry, -far(&nearest.off)) {
            (nearest, dry) = (end, ended);
        }
    }
    Err(Some(Failure {
        error: Error::no_convergence("the column", far(&nearest.off)),
        nearest: Some(Box::new(nearest.at)),
        sure: false,
    }))
}

/// How far apart the columns along a line are, at first and at most, in the logarithm of reflux or distillate; how many
/// there are at most to each side; and the shortest way between two. There have to be many: where a sharp front goes
/// through the column nothing at its ends changes, and it goes less than a stage at a time.
const STRIDE: [f64; 2] = [0.15, 0.6];
const ALONG: usize = 1000;
const SHORT: f64 = 1e-4;
/// How many lines are followed from each goal, and what a goal has to change by, of what it lacks, to go on.
const LINES: usize = 4;
const MOVES: f64 = 1e-3;
/// The most steps of Newton's method from one to the next, and how many are right: with fewer the next is further on.
const BRISK: usize = 15;
const RIGHT: f64 = 10.0;
/// How far from the goal it has to come again after a place where that was met for nothing.
const PASSED: f64 = 1e-6;
/// The flow, over all that is fed, below which a stage has no liquid or vapour left to go on with.
const NOTHING: f64 = 1e-4;

/// Walk along all columns that meet one goal and watch the other: where what it lacks changes its sign, it is met.
fn follow(
    cascade: &Cascade,
    found: &[Tried],
    hints: &Hints,
    sure: &(dyn Fn(Solved) -> Option<Solved> + Sync),
    ends: &Mutex<Vec<Tried>>,
) -> Option<Solved> {
    let (asked, draws) = hints.goals.split_at(hints.specs);
    let with = |goals: &[(Goal, f64)]| [goals, draws].concat();
    let solve = |from: &Solved, goals: &[(Goal, f64)]| {
        let there = cascade
            .newton_within(PATIENCE, from.state.clone(), &with(goals))
            .ok()?;
        Some(Solved {
            steps: from.steps + there.steps,
            ..there
        })
    };
    let place = |s: &Solved| {
        [cascade.inner(), Goal::Flow(cascade.top())].map(|g| cascade.value(&g, &s.state, &s.at))
    };
    let towards = |a: &Solved, b: &Solved| {
        let (a, b) = (place(a), place(b));
        (b[1] - a[1]).atan2(b[0] - a[0])
    };
    // From `begin` in the direction `angle` through columns that also meet `hold`, if there is one. Where the line goes
    // on from there is told by all of the column: reflux and distillate can stand still while the inside changes.
    let trace = |begin: Solved,
                 angle: f64,
                 hold: Option<(Goal, f64)>,
                 seek: (Goal, f64),
                 sure: &dyn Fn(Solved) -> Option<Solved>| {
        let mut line = Line {
            off: seek.1 - cascade.value(&seek.0, &begin.state, &begin.at),
            here: begin,
        };
        let onward: RefCell<Option<Cascade>> = RefCell::new(None);
        let step = |here: &Solved, by: f64| {
            let onward = onward.borrow();
            let (cascade, goal) = match onward.as_ref() {
                Some(cascade) => (cascade, Goal::Onward),
                None => (cascade, Goal::Along(angle)),
            };
            let to = cascade.value(&goal, &here.state, &here.at) + by;
            let goals: Vec<_> = hold.into_iter().chain([(goal, to)]).collect();
            let there = cascade
                .newton_within(BRISK, here.state.clone(), &with(&goals))
                .ok()?;
            let next = Cascade {
                onward: Some(cascade.direction(&here.state, &there.state)),
                ..cascade.clone()
            };
            let steps = here.steps + there.steps;
            Some((Solved { steps, ..there }, next))
        };
        let there = |next| *onward.borrow_mut() = Some(next);
        let done = line.go(cascade, seek, step, there, sure);
        (done, line)
    };
    let go = |begin: Solved, angle: f64, hold: Option<(Goal, f64)>, seek: (Goal, f64)| {
        let first = seek.1 - cascade.value(&seek.0, &begin.state, &begin.at);
        let (done, line) = trace(begin, angle, hold, seek, sure);
        // The end of a line that leads away says nothing.
        if done.is_none()
            && line.off.abs() < first.abs()
            && let Ok(mut ends) = ends.lock()
        {
            ends.push(Tried {
                off: missing(cascade, asked, &line.here),
                simple: Vec::new(),
                at: line.here,
            });
        }
        done
    };
    if let [asked] = asked {
        // One line has every column there is; where it turns back there are several for the same distillate.
        return found.iter().take(LINES).find_map(|from| {
            let (goal, at) = from.simple[0];
            [0.02, -0.02].into_iter().find_map(|by| {
                let next = solve(&from.at, &[(goal, at + by)])?;
                let angle = towards(&from.at, &next);
                go(from.at.clone(), angle, None, *asked)
            })
        });
    }
    let [one, two] = asked else {
        return None;
    };
    // With these, all columns that meet one goal are on one line.
    let most = if simple(cascade, asked) { 1 } else { LINES };
    [(one, two), (two, one)]
        .into_par_iter()
        .find_map_first(|(hold, seek)| {
            let k = usize::from(std::ptr::eq(hold, two));
            // Between two columns with too much and too little there is one that has it right. The two have the same
            // liquid returned, so go from one towards the other with that held.
            let middle = |a: &Tried, b: &Tried| {
                let held = Goal::Along(FRAC_PI_4);
                [(a, b), (b, a)].into_iter().find_map(|(from, to)| {
                    let more = from.simple[1].1 < to.simple[1].1;
                    let angle = if more { 3.0 * FRAC_PI_4 } else { -FRAC_PI_4 };
                    let value = cascade.value(&held, &from.at.state, &from.at.at);
                    let begin = from.at.clone();
                    let there = trace(begin, angle, Some((held, value)), *hold, &Some).0?;
                    let simple = from.simple.iter().map(|(goal, _)| {
                        let value = cascade.value(goal, &there.state, &there.at);
                        (*goal, value)
                    });
                    Some(Tried {
                        off: missing(cascade, asked, &there),
                        simple: simple.collect(),
                        at: there,
                    })
                })
            };
            lines(found, k)
                .into_iter()
                .take(most)
                .find_map(|(from, other)| {
                    let between = other.and_then(|other| middle(from, other));
                    let from = between.as_ref().unwrap_or(from);
                    // Onto the line: straight across it.
                    let mut slope = [0.0; 2];
                    for (i, slope) in slope.iter_mut().enumerate() {
                        let mut to = from.simple[..2].to_vec();
                        to[i].1 += 1e-3;
                        let there = solve(&from.at, &to)?;
                        let value = cascade.value(&hold.0, &there.state, &there.at);
                        *slope = (value + from.off[k] - hold.1) / 1e-3;
                    }
                    let angle = slope[1].atan2(slope[0]) + FRAC_PI_2;
                    let at = place(&from.at);
                    let across = angle.cos() * at[0] + angle.sin() * at[1];
                    let begin = walk(from.at.clone(), 0.5, 1e-2, |part, state| {
                        let to = hold.1 - (1.0 - part) * from.off[k];
                        let goals = with(&[(hold.0, to), (Goal::Along(angle), across)]);
                        cascade.newton_within(PATIENCE, state, &goals)
                    })
                    .ok()?;
                    [angle, angle + PI]
                        .into_iter()
                        .find_map(|angle| go(begin.clone(), angle, Some(*hold), *seek))
                })
        })
}

/// Where to start lines on which goal `k` is met: from two columns next to each other of which one has too much and one
/// too little, each pair between other distillates, for there can be several such lines; then from whatever is nearest.
fn lines(found: &[Tried], k: usize) -> Vec<(&Tried, Option<&Tried>)> {
    let place = |f: &Tried| (f.simple[0].1 + f.simple[1].1, f.simple[1].1);
    let mut order: Vec<&Tried> = found.iter().collect();
    order.sort_by(|a, b| {
        let (a, b) = (place(a), place(b));
        a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    let least = |a: &&Tried, b: &&Tried| a.off[k].abs().total_cmp(&b.off[k].abs());
    let mut pairs: Vec<(&Tried, &Tried)> = order
        .windows(2)
        .filter(|w| (place(w[0]).0 - place(w[1]).0).abs() < 1e-6)
        .filter(|w| w[0].off[k].signum() != w[1].off[k].signum())
        .map(|w| {
            if least(&w[0], &w[1]).is_lt() {
                (w[0], w[1])
            } else {
                (w[1], w[0])
            }
        })
        .collect();
    pairs.sort_by(|a, b| least(&a.0, &b.0));
    order.sort_by(least);
    let alone = order.into_iter().map(|one| (one, None));
    let pairs = pairs.into_iter().map(|(a, b)| (a, Some(b)));
    let same = |a: &Tried, b: &Tried| (place(a).1 - place(b).1).abs() < 1e-6;
    let mut out: Vec<(&Tried, Option<&Tried>)> = Vec::new();
    for (one, other) in pairs.chain(alone) {
        let known = out.iter().any(|(o, with)| {
            same(o, one)
                && match (with, other) {
                    (Some(a), Some(b)) => same(a, b),
                    _ => true,
                }
        });
        if !known {
            out.push((one, other));
        }
    }
    out.truncate(LINES);
    out
}

/// A walk along a line of columns.
struct Line {
    here: Solved,
    /// What the goal lacks here.
    off: f64,
}

impl Line {
    /// Go until the goal is met. `step` solves the column that far on and says where that is; `there` takes note of it.
    /// Where `sure` makes nothing of a column it goes on: there are stretches on which nothing outside changes, and what
    /// is asked for is met but for rounding.
    fn go<P>(
        &mut self,
        cascade: &Cascade,
        goal: (Goal, f64),
        mut step: impl FnMut(&Solved, f64) -> Option<(Solved, P)>,
        mut there: impl FnMut(P),
        sure: &dyn Fn(Solved) -> Option<Solved>,
    ) -> Option<Solved> {
        let mut stride = STRIDE[0];
        let mut crossed = false;
        let mut passing = false;
        for _ in 0..ALONG {
            let Some((next, place)) = step(&self.here, stride) else {
                stride *= 0.4;
                if stride < if crossed { 0.03 * SHORT } else { SHORT } {
                    return None;
                }
                continue;
            };
            let off = goal.1 - cascade.value(&goal.0, &next.state, &next.at);
            passing = passing && off.abs() < PASSED;
            if off.signum() != self.off.signum() && off != 0.0 && !passing && stride >= 1e-9 {
                // Between the two: nearer, until Newton's method gets there from here.
                stride *= (self.off / (self.off - off)).clamp(0.05, 0.95);
                crossed = true;
                continue;
            }
            there(place);
            if !crossed && stride >= STRIDE[1] && (off - self.off).abs() < MOVES * off.abs() {
                // Nothing changes any more.
                return None;
            }
            let slower = (off / self.off).abs();
            let longer = RIGHT / (next.steps - self.here.steps).max(1) as f64;
            (self.here, self.off) = (next, off);
            if cascade
                .below(NOTHING, &self.here.state, &self.here.at)
                .is_some()
            {
                return None;
            }
            stride = if crossed {
                // On towards the place where it changes sign.
                (stride * slower / (1.0 - slower).max(0.05)).clamp(1e-9, stride.max(1e-9))
            } else {
                f64::min(longer.clamp(0.5, 1.6) * stride, STRIDE[1])
            };
            if !passing && off.abs() < 1e-7 || crossed && stride <= 1e-9 {
                if let Some(done) = sure(self.here.clone()) {
                    return Some(done);
                }
                (passing, crossed, stride) = (true, false, STRIDE[0]);
            }
        }
        None
    }
}

/// How far a solution is from what is asked, goal by goal on their scales.
fn missing(cascade: &Cascade, asked: &[(Goal, f64)], at: &Solved) -> Vec<f64> {
    asked
        .iter()
        .map(|(goal, to)| to - cascade.value(goal, &at.state, &at.at))
        .collect()
}

/// The most steps of [`descend`], how far one goes at once in the logarithm of reflux or distillate, and how far the
/// goals may seem to be before it gives up: they no longer answer to either.
const ROUNDS: usize = 12;
const REACH: f64 = 0.7;
const HOPELESS: f64 = 100.0;

/// From a column solved for `simple` goals to what is asked, by Newton's method on the values of the simple goals: every
/// column on the way is one that can be.
fn descend(cascade: &Cascade, from: &Tried, hints: &Hints) -> Option<Solved> {
    let n = hints.specs;
    let asked = &hints.goals[..n];
    let (mut here, mut now) = (from.at.clone(), from.simple.clone());
    let solve = |from: &Solved, goals: &[(Goal, f64)]| {
        let there = cascade
            .newton_within(PATIENCE, from.state.clone(), goals)
            .ok()?;
        Some(Solved {
            steps: from.steps + there.steps,
            ..there
        })
    };
    for _ in 0..ROUNDS {
        let off = missing(cascade, asked, &here);
        let mut slopes = vec![0.0; n * n];
        for k in 0..n {
            let (there, by) = [1e-3, -1e-3].iter().find_map(|by| {
                let mut to = now.clone();
                to[k].1 += by;
                Some((solve(&here, &to)?, by))
            })?;
            let after = missing(cascade, asked, &there);
            for (i, (a, b)) in off.iter().zip(after).enumerate() {
                slopes[i * n + k] = (a - b) / by;
            }
        }
        let correct = |off: &[f64]| {
            let mut step = off.to_vec();
            numeric::solve(&mut slopes.clone(), &mut step).then_some(step)
        };
        let size = |step: &[f64]| step.iter().fold(0.0, |m: f64, s| m.max(s.abs()));
        let step = correct(&off)?;
        let whole = size(&step);
        if whole > HOPELESS {
            return None;
        }
        if whole < REACH
            && let Some(done) = solve(&here, hints.goals)
        {
            return Some(done);
        }
        let mut part = f64::min(1.0, REACH / whole);
        let least = 1e-2 * part;
        loop {
            let mut to = now.clone();
            to.iter_mut()
                .zip(&step)
                .for_each(|(to, s)| to.1 += part * s);
            // Better is what leaves less to go, as the slopes here tell it.
            if let Some(there) = solve(&here, &to)
                && correct(&missing(cascade, asked, &there)).is_some_and(|left| size(&left) < whole)
            {
                (here, now) = (there, to);
                break;
            }
            part *= 0.4;
            if part < least {
                return None;
            }
        }
    }
    None
}

/// Shares of the condensed liquid that leave where a decanter doesn't part it yet, the likeliest first.
const UNDIVIDED: [f64; 5] = [0.5, 0.25, 0.75, 0.1, 0.9];

/// A column with a decanter, by way of one that lets out the same share of both liquids.
fn decanted(cascade: &Cascade, hints: &Hints) -> std::result::Result<Solved, Failure> {
    let parting = Cascade {
        parts: true,
        ..cascade.clone()
    };
    let mut failure = Failure {
        error: Error::no_convergence("the column", f64::NAN),
        nearest: None,
        sure: false,
    };
    for undivided in UNDIVIDED {
        let to = |part: f64| {
            let mut to = parting.clone();
            if let Some(decanter) = &mut to.decanter {
                (decanter.part, decanter.undivided) = (part, undivided);
            }
            to
        };
        // Without the decanter it is a column with a reflux ratio.
        let mut whole = parting.clone();
        whole.decanter = None;
        whole.free.insert(0, Free::Draw(0, Phase::Liquid));
        let reflux = ((1.0 - undivided) / undivided).ln();
        let mut goals = vec![(Goal::Reflux, reflux)];
        goals.extend(hints.goals);
        // The draws have moved up by one.
        for (goal, _) in &mut goals {
            *goal = goal.moved(&whole);
        }
        let there = solve(
            &whole,
            &Hints {
                goals: &goals,
                specs: hints.specs + 1,
                ..*hints
            },
        );
        let base = match there {
            Ok(there) => there,
            Err(Failure {
                nearest: Some(near),
                ..
            }) => *near,
            Err(other) => {
                failure = other;
                continue;
            }
        };
        let steps = base.steps;
        let mut state = base.state;
        state.free.remove(0);
        // Hold the boilup while the liquids part; then to what is asked.
        let first = to(0.0);
        let mut simple = hints.goals.to_vec();
        if let Some(spec) = simple[..hints.specs].first_mut() {
            spec.0 = Goal::Boilup;
        }
        let at = match first.at(&state, None) {
            Ok(at) => at,
            Err(error) => {
                failure.error = error;
                continue;
            }
        };
        for (goal, value) in &mut simple[..hints.specs] {
            *value = first.value(goal, &state, &at);
        }
        let done = first
            .newton(state, &simple)
            .map_err(|error| Failure {
                error,
                nearest: None,
                sure: false,
            })
            .and_then(|base| {
                walk(base, 0.3, 3e-3, |part, state| {
                    to(part).newton(state, &simple)
                })
            })
            .and_then(|there| approach(&to(1.0), there, hints.goals, 2e-3))
            .and_then(|there| match finish(&to(1.0), there.state, hints.goals) {
                Ok(sure) => Ok(Solved {
                    steps: steps + there.steps + sure.steps,
                    ..sure
                }),
                Err(error) => Err(Failure {
                    error,
                    nearest: None,
                    sure: false,
                }),
            });
        match done {
            Ok(done) => {
                let parted = done.at[0].decanted.as_ref().is_some_and(|d| d.parted);
                if parted {
                    return Ok(done);
                }
                failure = Failure {
                    error: Error::OutOfRange(
                        "what the condenser makes stays one liquid: there is nothing for the decanter to part".into(),
                    ),
                    nearest: None,
                    sure: false,
                };
            }
            Err(other) => failure = other,
        }
    }
    Err(failure)
}

/// A column in which something reacts, by way of one whose feeds have reacted already.
fn reacted(cascade: &Cascade, hints: &Hints) -> std::result::Result<Solved, Failure> {
    let c = cascade.compounds();
    let t = 0.5 * (hints.feed_t[0] + hints.feed_t[1]);
    let made = cascade.likely(t, hints.feeds);
    let feeds: Vec<f64> = hints
        .feeds
        .iter()
        .zip(&made)
        .map(|(f, m)| (f + m).max(1e-9 * cascade.flow))
        .collect();
    // Each feed gives up its share of what is used up, and gets one of what is made.
    let mut fixed = Cascade {
        reacting: None,
        ..cascade.clone()
    };
    let mut liquid_feed = hints.liquid_feed.to_vec();
    let used_up: f64 = made.iter().filter(|m| **m < 0.0).sum();
    let heat = cascade.heat_of(&made);
    for (j, row) in fixed.feed.chunks_exact_mut(c).enumerate() {
        let mut share = 0.0;
        for i in 0..c {
            if made[i] < 0.0 {
                let less = row[i] * made[i] / hints.feeds[i];
                share += less / used_up;
                row[i] += less;
                liquid_feed[j] += less;
            }
        }
        for i in (0..c).filter(|i| made[*i] >= 0.0) {
            row[i] += share * (feeds[i] - hints.feeds[i]);
            liquid_feed[j] += share * made[i];
        }
        liquid_feed[j] = liquid_feed[j].max(0.0);
        fixed.heat[j] += share * heat;
    }
    let to = |part: f64| {
        let mut to = cascade.clone();
        if let Some(reacting) = &mut to.reacting {
            reacting.part = part;
        }
        let between = |to: &mut [f64], from: &[f64]| {
            to.iter_mut()
                .zip(from)
                .for_each(|(t, f)| *t = part * *t + (1.0 - part) * f);
        };
        between(&mut to.feed, &fixed.feed);
        between(&mut to.heat, &fixed.heat);
        to
    };
    let hints = Hints {
        feeds: &feeds,
        liquid_feed: &liquid_feed,
        ..*hints
    };
    let lost = |error| Failure {
        error,
        nearest: None,
        sure: false,
    };
    let begin = start(&fixed, &hints, 1.0).map_err(lost)?;
    if let Ok(done) = finish(cascade, begin.state, hints.goals) {
        return Ok(done);
    }
    let base = plain(&fixed, &hints)?;
    let there = walk(base, 0.1, 1e-3, |part, state| {
        to(part).newton(state, hints.goals)
    })?;
    finish(cascade, there.state, hints.goals).map_err(lost)
}

/// Go from a solution at 0 to one at 1 in strides that grow while they succeed, until one of `least` fails.
fn walk(
    mut here: Solved,
    mut stride: f64,
    least: f64,
    mut solve: impl FnMut(f64, State) -> Result<Solved>,
) -> std::result::Result<Solved, Failure> {
    let mut done = 0.0;
    while done < 1.0 {
        let next = f64::min(done + stride, 1.0);
        match solve(next, here.state.clone()) {
            Ok(there) => {
                here = Solved {
                    steps: here.steps + there.steps,
                    ..there
                };
                done = next;
                stride *= 2.0;
            }
            Err(_) if stride > least => stride *= 0.3,
            Err(error) => {
                return Err(Failure {
                    error,
                    nearest: Some(Box::new(here)),
                    sure: false,
                });
            }
        }
    }
    Ok(here)
}
