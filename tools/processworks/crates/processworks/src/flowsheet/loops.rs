//! Recycles and design specifications: guess the torn streams and the varied settings, work the units out once round,
//! and correct the guesses until both agree and every spec holds.
//!
//! The unknowns of a torn stream are its flow of each compound, its enthalpy flow and its pressure (not its
//! temperature, which says nothing about how much of a boiling pure compound is vapour); those of a spec are how far
//! its setting is along its range. Corrections come from the changes seen so far (Anderson acceleration, a
//! multisecant quasi-Newton method: Fang and Saad 2009), which ends after about as many passes as there are different
//! ways for the recycle to respond. When that stalls, every unknown is moved a little in turn, all at the same time,
//! for a true Newton step.

use super::file::Spec;
use super::solve::{Done, Gap, LoopReport, Progress, Solved, each, pass};
use super::{Block, Flowsheet, Node, Work};
use crate::numeric::{self, root};
use crate::units::flowing;
use crate::{Error, Outcome, Result, Stream, flash};
use std::borrow::Cow;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// Converged: the largest relative change once round, and the largest correction still called for (a slow recycle
/// changes little in one pass however far it is from its end).
const CHANGE: f64 = 1e-9;
const CORRECTION: f64 = 1e-7;
/// Flashes are solved to a tolerance of their own: when nothing gets better any more, this is good enough. The
/// balances are checked afterwards all the same.
const NOISE: f64 = 100.0;
/// The most passes by secants, and the most Newton steps after them.
const PASSES: usize = 80;
const NEWTON: usize = 25;
/// The most steps of a recycle that is followed as it fills.
const FILLS: usize = 60;
/// How many of them may end where some unit can't be worked out.
const FAILED: usize = 5;
/// How many passes of one search may end like that: a column that can't be solved can take seconds to say so.
const GIVE_UP: usize = 50;
/// How many passes may go by without a new best before the secants are given up.
const PATIENCE: usize = 15;
/// Settings to try for each of several specs before going downhill, and from how many of them.
const LOOKS: usize = 12;
const DESCENTS: usize = 4;
/// How much of a compound can pile up, compared with what comes in, before it counts as stuck.
const PILE: f64 = 1e5;
/// How many times to bring a recycle up to the pressure that its feeds give it.
const RAISES: usize = 20;
/// The relative difference of two pressures that counts as none.
const LEVEL: f64 = 1e-7;
/// J/mol: about what it takes to heat a mole by a few hundred kelvin, or to boil it.
const MOLAR: f64 = 2.5e4;

pub(super) fn solve(
    sheet: &Flowsheet,
    block: &Block,
    done: &Done,
    progress: &(dyn Fn(Progress) + Sync),
) -> Result<Solved> {
    let shape = &*sheet.shape;
    let n = sheet.model.compounds().len();
    let mut specs = Vec::new();
    for &s in &block.specs {
        let spec = &shape.specs[s];
        let (node, names) = sheet.find_setting(&spec.vary)?;
        specs.push(Varied {
            spec,
            place: block.nodes.binary_search(&node).unwrap_or(0),
            names,
        });
    }
    // What comes in from outside.
    let enters: Vec<Stream> = block
        .nodes
        .iter()
        .flat_map(|&node| match &*sheet.nodes[node].work {
            Work::Feed(stream) => vec![stream.clone()],
            Work::Unit(_) => shape.inlets[node]
                .iter()
                .filter(|l| block.nodes.binary_search(&shape.lines[**l].from.0).is_err())
                .filter_map(|l| sheet.made(*l, done).cloned())
                .collect(),
        })
        .collect();
    let mut entering = vec![0.0; n];
    for stream in &enters {
        entering
            .iter_mut()
            .zip(stream.moles())
            .for_each(|(e, f)| *e += f);
    }
    let round = Loop {
        sheet,
        block,
        done,
        enters: &enters,
        specs,
        n,
        through: entering.iter().sum(),
        entering,
        passes: AtomicUsize::new(0),
        progress,
    };
    let found = round.find()?;
    let names = sheet.names(&block.nodes);
    Ok(Solved {
        shares: found.at.x[block.tears.len() * (n + 2)..].to_vec(),
        report: Some(LoopReport {
            units: names.into_iter().map(str::to_owned).collect(),
            guessed: block
                .tears
                .iter()
                .map(|l| shape.lines[*l].name.clone())
                .collect(),
            passes: round.passes.load(Ordering::Relaxed),
            errors: found.errors,
        }),
        outcomes: found.at.outcomes,
    })
}

struct Varied<'a> {
    spec: &'a Spec,
    /// The node it changes, by its place in the block, and where in its settings.
    place: usize,
    names: &'a [String],
}

struct Loop<'a> {
    sheet: &'a Flowsheet,
    block: &'a Block,
    done: &'a Done,
    /// What comes in from outside.
    enters: &'a [Stream],
    specs: Vec<Varied<'a>>,
    /// Compounds.
    n: usize,
    /// mol/s of each compound that comes in from outside, and of all.
    entering: Vec<f64>,
    through: f64,
    passes: AtomicUsize,
    progress: &'a (dyn Fn(Progress) + Sync),
}

/// One pass: the unknowns `x` it started from, and how far off they turned out to be. For a torn stream that is what
/// came round less what was guessed; for a spec, the result less what it should be.
#[derive(Clone)]
struct Point {
    x: Vec<f64>,
    off: Vec<f64>,
    outcomes: Vec<Outcome>,
}

/// The recycle solved with the settings of the specs at the shares `u`, and by how much each spec is missed.
struct Tried {
    u: Vec<f64>,
    miss: Vec<f64>,
    found: Found,
}

struct Found {
    at: Point,
    errors: Vec<f64>,
}

impl Loop<'_> {
    fn find(&self) -> Result<Found> {
        let near = self.first_guesses()?;
        let given = &self.sheet.shape.guesses;
        let guess = |(line, near): (&usize, &Stream)| {
            let own = given.iter().find(|(l, _)| l == line);
            own.map_or_else(|| near.clone(), |(_, stream)| stream.clone())
        };
        if given.iter().any(|(l, _)| self.block.tears.contains(l)) {
            let guessed: Vec<Stream> = self.block.tears.iter().zip(&near).map(guess).collect();
            // A guess that leads nowhere is no worse than none.
            if let Ok(found) = self.from(&guessed) {
                return Ok(found);
            }
        }
        self.from(&near)
    }

    /// Solve it with the torn streams starting from `near`, and the settings of the specs from what the file gives.
    fn from(&self, near: &[Stream]) -> Result<Found> {
        let tears = flatten(near);
        let own = self.own_shares()?;
        let x = tears.iter().chain(&own).copied().collect();
        match (self.converge(x, near, None), &self.specs[..]) {
            (Err(_), [only]) => self.bracket(only.spec, &tears, near),
            (Err(error), [_, _, ..]) => self.descend(&tears, near, &own, error),
            (found, _) => found,
        }
    }

    /// How far along its range each spec's setting is in the file.
    fn own_shares(&self) -> Result<Vec<f64>> {
        let own = |v: &Varied| Ok(v.spec.share(self.sheet.setting(&v.spec.vary)?.value));
        self.specs.iter().map(own).collect()
    }

    /// All that comes in, mixed: about what goes round a recycle, and no unit starts without a flow. Each torn stream has
    /// the pressure that the units give it.
    fn first_guesses(&self) -> Result<Vec<Stream>> {
        let enters = self.enters;
        let sum = |f: &dyn Fn(&Stream) -> f64| enters.iter().map(f).sum::<f64>();
        let count = enters.len() as f64;
        let (t, z) = if self.through > 0.0 {
            let share = |e: &f64| e / self.through;
            (
                sum(&|s| s.flow * s.t()) / self.through,
                self.entering.iter().map(share).collect(),
            )
        } else {
            (sum(&Stream::t) / count, vec![1.0 / self.n as f64; self.n])
        };
        let lowest = enters.iter().map(Stream::p).fold(f64::INFINITY, f64::min);
        let tears = self.block.tears.len();
        let highest = self
            .highest(&self.nodes(&self.own_shares()?)?, None)
            .unwrap_or_else(|| vec![lowest; tears]);
        each(tears, |k| {
            let p = if highest[k].is_finite() {
                highest[k]
            } else {
                lowest
            };
            Ok(Stream {
                flow: self.through,
                state: flash::tp(&*self.sheet.model, t, p, &z)?,
            })
        })
        .into_iter()
        .collect()
    }

    /// The torn streams that the unknowns `x` describe. `near` are streams like them: one that is the same is taken
    /// as it is, and one without flow, or with what rounding leaves of one, keeps its state.
    fn streams(&self, x: &[f64], near: &[Stream]) -> Result<Vec<Stream>> {
        let m = self.n + 2;
        each(near.len(), |k| {
            let x = &x[k * m..(k + 1) * m];
            if flatten(&near[k..=k]) == *x {
                return Ok(near[k].clone());
            }
            let flow: f64 = x[..self.n].iter().sum();
            let state = if flowing(&[self.through])(flow) {
                let z: Vec<f64> = x[..self.n].iter().map(|f| f / flow).collect();
                let name = &self.sheet.shape.lines[self.block.tears[k]].name;
                let (p, h) = (x[self.n + 1], x[self.n] / flow);
                flash::ph_near(&*self.sheet.model, p, h, &z, near[k].t())
                    .map_err(|e| e.in_unit(&format!("stream {name}")))?
            } else {
                near[k].state.clone()
            };
            Ok(Stream { flow, state })
        })
        .into_iter()
        .collect()
    }

    /// Once round from `x`. With `held`, the settings of the specs stay there and only the recycle is looked at.
    fn evaluate(&self, x: Vec<f64>, near: &[Stream], held: Option<&[f64]>) -> Result<Point> {
        self.round(x, near, held, None)
    }

    /// Once round, and with a `gap` to note it in, past units that can't be worked out ([`pass`]).
    fn round(
        &self,
        x: Vec<f64>,
        near: &[Stream],
        held: Option<&[f64]>,
        gap: Option<&Gap>,
    ) -> Result<Point> {
        self.passes.fetch_add(1, Ordering::Relaxed);
        let tears = self.block.tears.len() * (self.n + 2);
        let shares = held.unwrap_or(&x[tears..]);
        let nodes = self.nodes(shares)?;
        let guesses = self.streams(&x, near)?;
        let outcomes = pass(self.sheet, self.block, self.done, &guesses, &nodes, gap)?;
        let came = flatten(&self.torn(&outcomes));
        let mut off: Vec<f64> = came.iter().zip(&x).map(|(g, x)| g - x).collect();
        let whole = gap.is_none_or(|g| g.lock().is_ok_and(|g| g.is_none()));
        if held.is_none() && whole {
            for v in &self.specs {
                off.push(self.measure(v.spec, &outcomes)? - v.spec.equals);
            }
        }
        Ok(Point { x, off, outcomes })
    }

    /// The first pass. Where a unit can do nothing with the first guess, it goes on past that unit, and what comes round
    /// then is the next guess.
    fn begin(&self, mut x: Vec<f64>, near: &[Stream], held: Option<&[f64]>) -> Result<Point> {
        if self.block.tears.is_empty() {
            return self.evaluate(x, near, held);
        }
        let gap = Mutex::new(None);
        let first = self.round(x.clone(), near, held, Some(&gap));
        let Some((_, error)) = gap.into_inner().unwrap_or_else(PoisonError::into_inner) else {
            return first;
        };
        let Ok(first) = first else {
            return Err(error);
        };
        let near = self.torn(&first.outcomes);
        x.splice(..self.block.tears.len() * (self.n + 2), flatten(&near));
        self.evaluate(x, &near, held).map_err(|_| error)
    }

    fn measure(&self, spec: &Spec, outcomes: &[Outcome]) -> Result<f64> {
        spec.until.value(|path| {
            self.sheet.result(path, |node| {
                if let Ok(place) = self.block.nodes.binary_search(&node) {
                    return outcomes.get(place);
                }
                let (block, place) = self.sheet.shape.place[node];
                match self.done[block].get() {
                    Some(Some(Ok(solved))) => solved.outcomes.get(place),
                    _ => None,
                }
            })
        })
    }

    /// The torn streams as they came round.
    fn torn(&self, outcomes: &[Outcome]) -> Vec<Stream> {
        let of = |line: &usize| {
            let (node, port) = self.sheet.shape.lines[*line].from;
            let place = self.block.nodes.binary_search(&node).unwrap_or(0);
            outcomes[place].outlets[port].clone()
        };
        self.block.tears.iter().map(of).collect()
    }

    /// What a change in each unknown is compared with.
    fn sizes(&self, at: &Point, specs: &[f64]) -> Vec<f64> {
        let m = self.n + 2;
        let mut sizes = Vec::with_capacity(at.x.len());
        for (x, off) in at.x.chunks_exact(m).zip(at.off.chunks_exact(m)) {
            let flows = || (0..self.n).map(|i| x[i].max(x[i] + off[i]));
            let flow = flows()
                .sum::<f64>()
                .max(self.through)
                .max(f64::MIN_POSITIVE);
            sizes.extend(flows().map(|f| f + 1e-6 * flow));
            sizes.push(flow * MOLAR + x[self.n].abs());
            sizes.push(x[self.n + 1]);
        }
        sizes.extend(specs);
        sizes
    }

    fn converge(&self, x: Vec<f64>, near: &[Stream], held: Option<&[f64]>) -> Result<Found> {
        let m = self.n + 2;
        let mut found = self.settle(self.begin(x, near, held)?, held)?;
        let mut tried: Vec<Vec<f64>> = Vec::new();
        for _ in 0..RAISES {
            let shares = held.unwrap_or(&found.at.x[self.block.tears.len() * m..]);
            let top = self.highest(&self.nodes(shares)?, Some(&found.at.outcomes));
            let Some(top) = top else {
                return Ok(found);
            };
            let now = |k: usize| found.at.x[(k + 1) * m - 1];
            let flows = |k: usize| {
                let flow = found.at.x[k * m..k * m + self.n].iter().sum();
                flowing(&[self.through])(flow)
            };
            let low: Vec<usize> = (0..top.len())
                .filter(|&k| flows(k) && top[k].is_finite() && now(k) < top[k] * (1.0 - LEVEL))
                .collect();
            if low.is_empty() {
                return Ok(found);
            }
            let same = |t: &Vec<f64>| low.iter().all(|&k| (t[k] / top[k] - 1.0).abs() <= LEVEL);
            if tried.iter().any(same) {
                // It has been there and came back: to a balance of its own, or to where it would stay anywhere.
                if !self.drifts(&found.at, held) {
                    return Ok(found);
                }
                return Err(self.loose(&found.at, &top, "it falls again"));
            }
            let mut x = found.at.x.clone();
            low.iter().for_each(|&k| x[(k + 1) * m - 1] = top[k]);
            let near = self.torn(&found.at.outcomes);
            let next = self.evaluate(x, &near, held);
            match next.and_then(|point| self.settle(point, held)) {
                Ok(next) => {
                    found.errors.extend(next.errors);
                    found.at = next.at;
                }
                Err(e) if self.drifts(&found.at, held) => {
                    return Err(self.loose(&found.at, &top, &e.to_string()));
                }
                Err(_) => return Ok(found),
            }
            tried.push(top);
        }
        let what = format!("the pressure of the loop through {}", self.names());
        Err(Error::no_convergence(
            what,
            found.errors.last().copied().unwrap_or(1.0),
        ))
    }

    fn settle(&self, begin: Point, held: Option<&[f64]>) -> Result<Found> {
        // Which of the two gets there is luck where a stream starts or stops boiling.
        let mut failed = 0;
        let first = self.correct(begin.clone(), held, MOLAR, &mut failed);
        first.or_else(|error| {
            if self.block.tears.is_empty() || failed >= GIVE_UP {
                return Err(error);
            }
            let filled = self.fill(begin.clone(), held, &mut failed);
            filled
                .or_else(|_| self.correct(begin, held, f64::INFINITY, &mut failed))
                .map_err(|_| error)
        })
    }

    /// Follow the recycle as it fills, pass after pass, but many at a time: implicit steps whose length grows until they
    /// are Newton's (pseudo-transient continuation: Kelley and Keyes, *SIAM J. Numer. Anal.* 35, 1998, 508). Slower than
    /// secants, which can wander off to where so much goes round that nothing seems to change.
    fn fill(&self, mut at: Point, held: Option<&[f64]>, failed: &mut usize) -> Result<Found> {
        let n = at.x.len();
        let astray = || Error::no_convergence(format!("the loop through {}", self.names()), 1.0);
        if n != self.block.tears.len() * (self.n + 2) {
            return Err(astray());
        }
        let mut errors = Vec::new();
        // How many passes a step stands for; close by, all there are.
        let mut span = 1.0;
        let mut probes = None;
        let mut failures = 0;
        for _ in 0..FILLS {
            let sizes = self.sizes(&at, &[]);
            let error = largest(&at.off, &sizes);
            let close = error <= 1e-6;
            if close {
                span = 1e12;
            }
            if probes.is_none() {
                let all = self.probe(&at, held, 0..n, Some(&sizes));
                probes = Some(all.into_iter().collect::<Result<Vec<_>>>()?);
            }
            let changes = probes.as_deref().unwrap_or_default();
            // The step is a sum of the changes probed; after it, what is off is what it did per pass.
            let mut a = vec![0.0; n * n];
            for (k, (dx, df)) in changes.iter().enumerate() {
                for i in 0..n {
                    a[i * n + k] = (dx[i] / span - df[i]) / sizes[i];
                }
            }
            let mut share: Vec<f64> = at.off.iter().zip(&sizes).map(|(f, s)| f / s).collect();
            if !numeric::solve(&mut a, &mut share) {
                return Err(astray());
            }
            let mut step = vec![0.0; n];
            for (c, (dx, _)) in share.iter().zip(changes) {
                step.iter_mut().zip(dx).for_each(|(s, d)| *s += c * d);
            }
            let within = |times: f64| {
                close && error <= times * CHANGE && largest(&step, &sizes) <= times * CORRECTION
            };
            if within(1.0) {
                errors.push(error);
                return Ok(Found { at, errors });
            }
            let x: Vec<f64> = at.x.iter().zip(&step).map(|(x, s)| x + s).collect();
            let there = |x: &[f64]| x[..self.n].iter().all(|f| *f >= 0.0) && x[self.n + 1] > 0.0;
            let next = x
                .chunks_exact(self.n + 2)
                .all(there)
                .then(|| self.evaluate(x, &self.torn(&at.outcomes), held));
            if matches!(next, Some(Err(_))) {
                failures += 1;
                *failed += 1;
                if failures > FAILED || *failed >= GIVE_UP {
                    break;
                }
            }
            let next = next.and_then(Result::ok);
            let missed = next.as_ref().map_or(f64::INFINITY, |next| {
                let pairs = step.iter().zip(&next.off).map(|(s, off)| s / span - off);
                largest(&pairs.collect::<Vec<_>>(), &sizes)
            });
            if let Some(next) = next.filter(|_| missed <= 0.5 * error) {
                errors.push(error);
                at = next;
                probes = None;
                span *= if missed <= 0.1 * error { 10.0 } else { 2.0 };
            } else if within(NOISE) {
                errors.push(error);
                return Ok(Found { at, errors });
            } else if close {
                break;
            } else {
                span *= 0.2;
                if span < 1e-3 {
                    break;
                }
            }
        }
        Err(astray())
    }

    /// The nodes with the settings of the specs at `shares` of their ranges.
    fn nodes(&self, shares: &[f64]) -> Result<Vec<Cow<'_, Node>>> {
        let block = self.block.nodes.iter();
        let mut nodes: Vec<Cow<Node>> = block
            .map(|node| Cow::Borrowed(&self.sheet.nodes[*node]))
            .collect();
        for (v, u) in self.specs.iter().zip(shares) {
            let amount = v.spec.at(*u);
            // Two specs can change the same unit, one setting each.
            let node = nodes[v.place].changed(self.sheet, v.names, &amount)?;
            nodes[v.place] = Cow::Owned(node);
        }
        Ok(nodes)
    }

    /// The highest pressures at which the torn streams come round as they went out, by what each unit makes of the
    /// pressures at its inlets. `last` is a pass that shows which streams flow; without one all of them do. None if they
    /// fall on every round.
    ///
    /// Streams mix at the lowest of their pressures, so a recycle that nothing pumps or throttles agrees with itself at
    /// any pressure below that of its feeds, and would stay wherever it started. The feeds set it: the highest.
    fn highest(&self, nodes: &[Cow<Node>], last: Option<&[Outcome]>) -> Option<Vec<f64>> {
        let shape = &*self.sheet.shape;
        let place = |line: usize| {
            let (node, port) = shape.lines[line].from;
            Some((self.block.nodes.binary_search(&node).ok()?, port))
        };
        let was = |line: usize| match place(line) {
            Some((i, port)) => last.map(|l| &l[i].outlets[port]),
            None => self.sheet.made(line, self.done),
        };
        let mut p: Vec<Vec<f64>> = nodes
            .iter()
            .zip(&self.block.nodes)
            .map(|(node, number)| match &*node.work {
                Work::Feed(stream) => vec![stream.p()],
                Work::Unit(_) => vec![f64::INFINITY; shape.outlets[*number].len()],
            })
            .collect();
        // From above, so that what comes out is the highest. As many rounds as there are units pass everything on.
        for _ in 0..=nodes.len() {
            let mut fell = false;
            for (i, node) in nodes.iter().enumerate() {
                let Work::Unit(unit) = &*node.work else {
                    continue;
                };
                let inlets = &shape.inlets[self.block.nodes[i]];
                let flows: Vec<Option<f64>> =
                    inlets.iter().map(|l| was(*l).map(|s| s.flow)).collect();
                let flowing = flowing(&flows.iter().map(|f| f.unwrap_or(0.0)).collect::<Vec<_>>());
                let wet = |flow: &Option<f64>| flow.is_none_or(&flowing);
                let none = !flows.iter().any(wet);
                let of_wet = |of: &dyn Fn(usize) -> f64| -> Vec<f64> {
                    let one = |(line, flow): (&usize, &Option<f64>)| {
                        if none || wet(flow) {
                            of(*line)
                        } else {
                            f64::INFINITY
                        }
                    };
                    inlets.iter().zip(&flows).map(one).collect()
                };
                let now = of_wet(&|line| match place(line) {
                    Some((i, port)) => p[i][port],
                    None => was(line).map_or(f64::INFINITY, Stream::p),
                });
                let before = of_wet(&|line| was(line).map_or(f64::INFINITY, Stream::p));
                for (outlet, p) in p[i].iter_mut().enumerate() {
                    let gave = last.map(|l| (&before[..], l[i].outlets[outlet].p()));
                    let new = unit.pressure(outlet, &now, gave);
                    if new <= 0.0 {
                        return None;
                    }
                    if new < *p * (1.0 - 0.01 * LEVEL) {
                        (*p, fell) = (new, true);
                    }
                }
            }
            if !fell {
                let of = |line: &usize| place(*line).map_or(f64::INFINITY, |(i, port)| p[i][port]);
                return Some(self.block.tears.iter().map(of).collect());
            }
        }
        None
    }

    /// Whether a recycle a little above its pressures stays there, instead of coming back to them.
    fn drifts(&self, at: &Point, held: Option<&[f64]>) -> bool {
        let m = self.n + 2;
        let near = self.torn(&at.outcomes);
        let rounds = self.block.tears.len();
        // As little as shows above the tolerance of the flashes: more of it could start another phase.
        [1e-4, 1e-5, 1e-6].iter().any(|by| {
            let mut x = at.x.clone();
            (0..rounds).for_each(|k| x[(k + 1) * m - 1] *= 1.0 + by);
            for _ in 0..rounds {
                let Ok(point) = self.evaluate(x.clone(), &near, held) else {
                    return false;
                };
                for k in 0..rounds {
                    let j = (k + 1) * m - 1;
                    x[j] = point.x[j] + point.off[j];
                }
            }
            (0..rounds).any(|k| {
                let j = (k + 1) * m - 1;
                x[j] / at.x[j] - 1.0 > 0.99 * by
            })
        })
    }

    /// The error for a recycle whose pressure nothing fixes. `why` is what is wrong with the one its feeds would give it.
    fn loose(&self, at: &Point, top: &[f64], why: &str) -> Error {
        let shape = &*self.sheet.shape;
        let m = self.n + 2;
        let rise = |k: usize| top[k] / at.x[(k + 1) * m - 1];
        let k = (0..top.len())
            .filter(|k| top[*k].is_finite())
            .max_by(|a, b| rise(*a).total_cmp(&rise(*b)))
            .unwrap_or(0);
        let cure = self.trickle(&at.outcomes).unwrap_or_else(|| {
            "Set the outlet-pressure of a mixer, valve, pump or compressor in it".into()
        });
        Error::input(format!(
            "nothing fixes the pressure of the loop through {}: \"{}\" agrees with itself at {:.6e} Pa and below, but \
             its feeds bring it to {:.6e} Pa, where {why}. {cure}",
            self.names(),
            shape.lines[self.block.tears[k]].name,
            at.x[(k + 1) * m - 1],
            top[k]
        ))
    }

    /// What to do about a stream that hardly flows, if there is one, but would hold down the pressure where it meets
    /// others: it may flow only because the pressure is low, or stop because of it.
    fn trickle(&self, outcomes: &[Outcome]) -> Option<String> {
        let shape = &*self.sheet.shape;
        self.block.nodes.iter().find_map(|&node| {
            let inlets: Vec<(&str, &Stream)> = shape.inlets[node]
                .iter()
                .filter_map(|&line| {
                    let (from, port) = shape.lines[line].from;
                    let stream = match self.block.nodes.binary_search(&from) {
                        Ok(i) => &outcomes[i].outlets[port],
                        Err(_) => self.sheet.made(line, self.done)?,
                    };
                    Some((shape.lines[line].name.as_str(), stream))
                })
                .collect();
            let flow: f64 = inlets.iter().map(|(_, s)| s.flow).sum();
            let (most, rest) = (1e-3 * flow, |s: &Stream| s.flow > 1e-3 * flow);
            let lowest = inlets.iter().filter(|(_, s)| rest(s)).map(|(_, s)| s.p());
            let lowest = lowest.fold(f64::INFINITY, f64::min);
            let hardly = |(_, s): &&(&str, &Stream)| {
                s.flow <= most && s.p() < lowest * (1.0 - LEVEL)
            };
            let (line, _) = inlets.iter().filter(|_| inlets.len() > 1).find(hardly)?;
            let into = &self.sheet.nodes[node].name;
            Some(format!(
                "\"{line}\" hardly flows, but holds down the pressure of {into} as soon as it does: bring it to the \
                 pressure of the rest with a pump or compressor, or put in a mixer with an outlet-pressure that is as \
                 low as it"
            ))
        })
    }

    /// Correct what a pass started from until nothing is off. A torn stream's enthalpy changes by no more than `leap`
    /// J/mol at once.
    fn correct(
        &self,
        mut at: Point,
        held: Option<&[f64]>,
        leap: f64,
        failed: &mut usize,
    ) -> Result<Found> {
        let tears = self.block.tears.len() * (self.n + 2);
        let specs = at.x.len() - tears;
        let mut secants = Secants::default();
        let mut spec_sizes = vec![f64::INFINITY; specs];
        let mut errors: Vec<f64> = Vec::new();
        // How far off each unknown was in the last few passes, relative to its size.
        let mut trail: VecDeque<Vec<f64>> = VecDeque::new();
        let mut best = (f64::INFINITY, 0);
        let mut newton = 0;
        let mut careful = false;
        let mut failure = None;
        for step in 0..PASSES + NEWTON {
            // The first passes only fill the recycle; then see what the specs' settings do.
            if specs > 0 && step == usize::from(tears > 0) * 2 {
                let probes = self.probe(&at, held, tears..at.x.len(), None);
                for (k, probe) in probes.into_iter().enumerate() {
                    let (dx, df) = probe?;
                    let slope = df[tears + k] / dx[tears + k];
                    spec_sizes[k] = slope.abs().max(self.specs[k].spec.equals.abs());
                    if spec_sizes[k] == 0.0 {
                        spec_sizes[k] = 1.0;
                    }
                    secants.add(dx, df);
                }
            }
            let sizes = self.sizes(&at, &spec_sizes);
            let known = spec_sizes.iter().all(|s| s.is_finite());
            let error = largest(&at.off, &sizes);
            errors.push(error);
            (self.progress)(Progress {
                unit: &self.sheet.nodes[self.block.nodes[0]].name,
                pass: self.passes.load(Ordering::Relaxed),
                error,
            });
            let mut correction = secants.step(&at.off, &sizes, tears);
            // How far a setting moves counts as a share of its range.
            let moves: Vec<f64> = sizes[..tears]
                .iter()
                .copied()
                .chain(vec![1.0; specs])
                .collect();
            let moved = largest(&correction, &moves);
            if known && error <= CHANGE && moved <= CORRECTION {
                return Ok(Found { at, errors });
            }
            if known && error < 0.5 * best.0 {
                best = (error, step);
            }
            let waited = step - best.1.min(step);
            if known && waited >= 5 && error <= NOISE * CHANGE && moved <= NOISE * CORRECTION {
                return Ok(Found { at, errors });
            }
            if let Some(stuck) = self.stuck(&at) {
                return Err(stuck);
            }
            trail.push_back(at.off.iter().zip(&sizes).map(|(f, s)| f / s).collect());
            if trail.len() > 4 {
                trail.pop_front();
            }
            // Secants have had their chance: look in every direction and go only where it gets better.
            careful |= waited >= PATIENCE || step >= PASSES;
            if careful {
                newton += 1;
                if newton > NEWTON {
                    break;
                }
                secants = Secants::default();
                for probe in self.probe(&at, held, 0..at.x.len(), Some(&sizes)) {
                    let (dx, df) = probe?;
                    secants.add(dx, df);
                }
                correction = secants.step(&at.off, &sizes, tears);
                self.shorten(&at.x, &mut correction);
            }
            let next = self.next(&at, &correction, step, leap);
            let near = self.torn(&at.outcomes);
            let mut length = 1.0;
            let mut found = None;
            for _ in 0..8 {
                let x = at.x.iter().zip(&next).map(|(a, b)| a + length * (b - a));
                match self.evaluate(x.collect(), &near, held) {
                    Ok(point) if !careful || largest(&point.off, &sizes) < error => {
                        found = Some(point);
                        break;
                    }
                    Ok(_) => {}
                    Err(e) => {
                        failure = Some(e);
                        *failed += 1;
                    }
                }
                if *failed >= GIVE_UP {
                    break;
                }
                length *= 0.4;
            }
            let Some(point) = found else {
                if careful || *failed >= GIVE_UP {
                    break;
                }
                // The secants point where nothing can be worked out: they are no guide any more.
                careful = true;
                continue;
            };
            let change = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a - b).collect();
            secants.add(change(&point.x, &at.x), change(&point.off, &at.off));
            at = point;
        }
        Err(self.explain(&at, &trail, failure, best.0))
    }

    /// What a small change of each unknown in `which` does, all worked out at the same time.
    fn probe(
        &self,
        at: &Point,
        held: Option<&[f64]>,
        which: std::ops::Range<usize>,
        sizes: Option<&[f64]>,
    ) -> Vec<Result<(Vec<f64>, Vec<f64>)>> {
        let m = self.n + 2;
        let tears = self.block.tears.len() * m;
        let near = self.torn(&at.outcomes);
        each(which.len(), |k| {
            let j = which.start + k;
            let by = match sizes {
                Some(sizes) if j < tears => 1e-4 * sizes[j],
                _ => 1e-3,
            };
            let mut last = None;
            // Away from the end of a setting's range, and the other way if that can't be worked out.
            let up = j < tears || at.x[j] < 0.5;
            for by in if up { [by, -by] } else { [-by, by] } {
                let mut x = at.x.clone();
                if j < tears && j % m <= self.n {
                    let (h, stream) = (j - j % m + self.n, j - j % m..j - j % m + self.n);
                    let flow: f64 = at.x[stream].iter().sum();
                    if j == h {
                        // By little per mole, however few flow.
                        x[h] += by * (flow / self.through).min(1.0);
                    } else {
                        // What is added is as warm as the rest.
                        x[j] += by;
                        x[h] += if flow > 0.0 { by * at.x[h] / flow } else { 0.0 };
                    }
                } else {
                    x[j] += by;
                }
                if (j < tears && x[j] < 0.0 && j % m != self.n)
                    || (j >= tears && !(0.0..=1.0).contains(&x[j]))
                {
                    continue;
                }
                match self.evaluate(x, &near, held) {
                    Ok(point) => {
                        let less =
                            |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a - b).collect();
                        return Ok((less(&point.x, &at.x), less(&point.off, &at.off)));
                    }
                    Err(e) => last = Some(e),
                }
            }
            Err(last.unwrap_or_else(|| {
                Error::OutOfRange("the streams of a recycle cannot be changed at all".into())
            }))
        })
    }

    /// Cut a correction that takes a torn stream's flow below zero short of that. All of it by the same share: with one
    /// flow changed by itself it would no longer lead anywhere.
    fn shorten(&self, x: &[f64], correction: &mut [f64]) {
        let m = self.n + 2;
        let tears = self.block.tears.len() * m;
        let mut length = 1.0f64;
        for (x, c) in x[..tears].chunks_exact(m).zip(correction.chunks_exact(m)) {
            let flow: f64 = x[..self.n].iter().sum();
            for (x, c) in x[..self.n].iter().zip(c) {
                // What there is only a trace of may go.
                if x + c < 0.0 && *x > 1e-6 * flow {
                    length = length.min(-0.9 * x / c);
                }
            }
        }
        correction.iter_mut().for_each(|c| *c *= length);
    }

    /// Where a correction leads, kept to flows and settings that there can be.
    fn next(&self, at: &Point, correction: &[f64], step: usize, leap: f64) -> Vec<f64> {
        let (n, m) = (self.n, self.n + 2);
        let tears = self.block.tears.len() * m;
        let mut next: Vec<f64> = at.x.iter().zip(correction).map(|(x, c)| x + c).collect();
        let piling = if step >= 3 {
            self.piling(at)
        } else {
            vec![false; n]
        };
        for k in 0..self.block.tears.len() {
            let (x, off) = (&at.x[k * m..(k + 1) * m], &at.off[k * m..(k + 1) * m]);
            let next = &mut next[k * m..(k + 1) * m];
            let flow = |x: &[f64]| x[..n].iter().sum::<f64>();
            let came: Vec<f64> = x.iter().zip(off).map(|(x, off)| x + off).collect();
            // The correction means this much enthalpy per mole, whatever happens to its flows below.
            let h = next[n] / flow(next);
            let mut kept = true;
            for i in 0..n {
                let limit = 10.0 * x[i].max(came[i]) + self.through;
                if piling[i] && off[i] > 0.0 {
                    // Nothing takes it out yet. It may once there is enough of it: go there quickly.
                    next[i] = 4.0 * came[i];
                } else if next[i] < 0.0 {
                    next[i] = came[i];
                } else if next[i] > limit {
                    next[i] = limit;
                } else {
                    continue;
                }
                kept = false;
            }
            // The changes seen so far can point to an enthalpy that no temperature gives.
            let before = if flow(&came) > 0.0 {
                came[n] / flow(&came)
            } else {
                0.0
            };
            if !kept || (h - before).abs() > leap {
                let h = if h.is_finite() { h } else { before };
                next[n] = h.clamp(before - leap, before + leap) * flow(next);
            }
            next[n + 1] = next[n + 1].clamp(0.2 * x[n + 1], 5.0 * x[n + 1]);
        }
        for (next, x) in next[tears..].iter_mut().zip(&at.x[tears..]) {
            *next = next.clamp(x - 0.3, x + 0.3).clamp(0.0, 1.0);
        }
        next
    }

    /// Which compounds come in (or are made) while next to nothing of them leaves.
    fn piling(&self, at: &Point) -> Vec<bool> {
        let mut comes = self.entering.clone();
        for made in at.outcomes.iter().map(|o| &o.made) {
            comes.iter_mut().zip(made).for_each(|(c, m)| *c += m);
        }
        let mut leaves = vec![0.0; self.n];
        for (node, outcome) in self.block.nodes.iter().zip(&at.outcomes) {
            for (line, stream) in self.sheet.shape.outlets[*node].iter().zip(&outcome.outlets) {
                let inside = |to: usize| self.block.nodes.binary_search(&to).is_ok();
                if !self.sheet.shape.lines[*line].to.is_some_and(inside) {
                    leaves
                        .iter_mut()
                        .zip(stream.moles())
                        .for_each(|(l, f)| *l += f);
                }
            }
        }
        (0..self.n)
            .map(|i| comes[i] > 1e-12 * self.through && leaves[i] < 1e-7 * comes[i])
            .collect()
    }

    /// The error for a compound that has piled up beyond any use.
    fn stuck(&self, at: &Point) -> Option<Error> {
        let m = self.n + 2;
        let piling = self.piling(at);
        let i = (0..self.n).find(|&i| {
            let round = at.x.chunks_exact(m).take(self.block.tears.len());
            piling[i] && round.map(|x| x[i]).fold(0.0, f64::max) > PILE * self.through
        })?;
        Some(self.builds_up(i))
    }

    fn builds_up(&self, i: usize) -> Error {
        Error::input(format!(
            "{} builds up in the loop through {}: it comes in, and no stream takes it out. Give it a way out, such \
             as a purge",
            self.sheet.model.compounds()[i].name,
            self.names()
        ))
    }

    fn names(&self) -> String {
        self.sheet.names(&self.block.nodes).join(", ")
    }

    /// Why it did not converge, as far as the last passes show.
    fn explain(
        &self,
        at: &Point,
        trail: &VecDeque<Vec<f64>>,
        failure: Option<Error>,
        error: f64,
    ) -> Error {
        let m = self.n + 2;
        let piling = self.piling(at);
        // It came round higher (or lower) than it went out every time.
        let grew =
            |j: usize, sign: f64| trail.len() > 2 && trail.iter().all(|r| r[j] * sign > 1e-4);
        for (k, line) in self.block.tears.iter().enumerate() {
            if let Some(i) = (0..self.n).find(|i| piling[*i] && grew(k * m + i, 1.0)) {
                return self.builds_up(i);
            }
            let p = k * m + self.n + 1;
            for (sign, what, cure) in [
                (-1.0, "falls", "a pump or compressor"),
                (1.0, "rises", "a valve"),
            ] {
                if grew(p, sign) {
                    return Error::input(format!(
                        "the pressure of \"{}\" {what} on every pass round the loop through {}: put in {cure} with a \
                         fixed outlet pressure",
                        self.sheet.shape.lines[*line].name,
                        self.names()
                    ));
                }
            }
        }
        let what = if self.block.tears.is_empty() {
            "the spec"
        } else {
            "the loop"
        };
        let missed = failure.unwrap_or_else(|| {
            Error::no_convergence(format!("{what} through {}", self.names()), error)
        });
        match self.trickle(&at.outcomes) {
            Some(cure) => Error::OutOfRange(format!("{missed}. A likely reason: {cure}")),
            None => missed,
        }
    }

    /// The slow way for several specs: the recycle solved for one choice of settings after another. First a look around,
    /// then from the best of those downhill in the settings alone (Levenberg and Marquardt's method). `error` is what
    /// the quick way ended with.
    fn descend(&self, tears: &[f64], near: &[Stream], own: &[f64], error: Error) -> Result<Found> {
        let k = self.specs.len();
        let misses = |found: &Found| -> Result<Vec<f64>> {
            let miss = |v: &Varied| Ok(self.measure(v.spec, &found.at.outcomes)? - v.spec.equals);
            self.specs.iter().map(miss).collect()
        };
        // From the start, or from a recycle that is nearly the one.
        let at = |u: &[f64], like: Option<&Tried>| -> Result<Tried> {
            let found = match like {
                Some(like) => {
                    let near = self.torn(&like.found.at.outcomes);
                    self.converge(like.found.at.x.clone(), &near, Some(u))?
                }
                None => self.converge(tears.to_vec(), near, Some(u))?,
            };
            Ok(Tried {
                u: u.to_vec(),
                miss: misses(&found)?,
                found,
            })
        };
        let points: Vec<Vec<f64>> = std::iter::once(own.to_vec())
            .chain((1..=LOOKS * k).map(|i| numeric::halton(i, k)))
            .collect();
        let mut tried: Vec<Tried> = each(points.len(), |i| at(&points[i], None).ok())
            .into_iter()
            .flatten()
            .collect();
        if tried.is_empty() {
            return Err(error);
        }
        // What a miss is compared with.
        let sizes: Vec<f64> = (0..k)
            .map(|s| {
                let all = tried.iter().map(|t| t.miss[s]);
                let (least, most) = (
                    all.clone().fold(f64::INFINITY, f64::min),
                    all.fold(f64::NEG_INFINITY, f64::max),
                );
                let size = (most - least).max(1e-6 * self.specs[s].spec.equals.abs());
                if size > 0.0 { size } else { 1.0 }
            })
            .collect();
        let merit = |t: &Tried| -> f64 {
            t.miss
                .iter()
                .zip(&sizes)
                .map(|(m, s)| (m / s) * (m / s))
                .sum()
        };
        let met = |t: &Tried| largest(&t.miss, &sizes) <= CHANGE;
        tried.sort_by(|a, b| merit(a).total_cmp(&merit(b)));
        tried.truncate(DESCENTS);
        let mut ends = Vec::new();
        for start in tried {
            let mut best = start;
            let mut damp = 1e-3;
            for _ in 0..NEWTON {
                if met(&best) {
                    break;
                }
                let slopes: Vec<Option<Vec<f64>>> = each(k, |j| {
                    let by = if best.u[j] < 0.5 { 1e-4 } else { -1e-4 };
                    [by, -by].into_iter().find_map(|by| {
                        let mut u = best.u.clone();
                        u[j] += by;
                        let there = (0.0..=1.0)
                            .contains(&u[j])
                            .then(|| at(&u, Some(&best)).ok())??;
                        let slope = |((a, b), size): ((&f64, &f64), &f64)| (a - b) / by / size;
                        Some(
                            there
                                .miss
                                .iter()
                                .zip(&best.miss)
                                .zip(&sizes)
                                .map(slope)
                                .collect(),
                        )
                    })
                });
                let Some(slopes) = slopes.into_iter().collect::<Option<Vec<_>>>() else {
                    break;
                };
                let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
                let off: Vec<f64> = best.miss.iter().zip(&sizes).map(|(m, s)| m / s).collect();
                let down: Vec<f64> = slopes.iter().map(|s| -dot(s, &off)).collect();
                // At an end of its range a setting that wants to go further stays.
                let free: Vec<usize> = (0..k)
                    .filter(|&j| {
                        if down[j] > 0.0 {
                            best.u[j] < 1.0
                        } else {
                            best.u[j] > 0.0
                        }
                    })
                    .collect();
                let mut better = None;
                for _ in 0..8 {
                    let mut a = Vec::with_capacity(free.len() * free.len());
                    for &i in &free {
                        for &j in &free {
                            let more = if i == j { 1.0 + damp } else { 1.0 };
                            a.push(more * dot(&slopes[i], &slopes[j]));
                        }
                    }
                    let mut step: Vec<f64> = free.iter().map(|j| down[*j]).collect();
                    if !numeric::solve(&mut a, &mut step) {
                        break;
                    }
                    let mut u = best.u.clone();
                    for (j, step) in free.iter().zip(step) {
                        u[*j] = (u[*j] + step).clamp(0.0, 1.0);
                    }
                    match at(&u, Some(&best)) {
                        Ok(there) if merit(&there) < merit(&best) => {
                            better = Some(there);
                            break;
                        }
                        _ => damp *= 10.0,
                    }
                }
                let Some(there) = better else { break };
                damp = (0.1 * damp).max(1e-12);
                best = there;
            }
            let left = |(miss, v): (&f64, &Varied)| (miss.abs(), 1e-6 * v.spec.equals.abs());
            if met(&best)
                || best
                    .miss
                    .iter()
                    .zip(&self.specs)
                    .map(left)
                    .all(|(miss, most)| miss <= most)
            {
                best.found.at.x.extend(best.u);
                return Ok(best.found);
            }
            ends.push(best);
        }
        ends.sort_by(|a, b| merit(a).total_cmp(&merit(b)));
        let nearest: Vec<String> = ends[0]
            .u
            .iter()
            .zip(&ends[0].miss)
            .zip(&self.specs)
            .map(|((u, miss), Varied { spec, .. })| {
                format!(
                    "{} at {} (\"{}\" is {:.6e}, not {:.6e})",
                    spec.vary,
                    spec.at(*u),
                    spec.until,
                    miss + spec.equals,
                    spec.equals
                )
            })
            .collect();
        Err(Error::OutOfRange(format!(
            "no settings were found that meet all {k} specs at once; the nearest: {}",
            nearest.join(", ")
        )))
    }

    /// The slow, sure way for one spec: the recycle solved for one setting after another, closing in between two
    /// that miss on either side.
    fn bracket(&self, spec: &Spec, x: &[f64], near: &[Stream]) -> Result<Found> {
        let at = |u: f64| self.converge(x.to_vec(), near, Some(&[u]));
        let miss = |found: &Found| -> Result<f64> {
            Ok(self.measure(spec, &found.at.outcomes)? - spec.equals)
        };
        let tries = each(13, |k| {
            let u = k as f64 / 12.0;
            at(u).and_then(|found| Ok((u, miss(&found)?)))
        });
        let ok: Vec<(f64, f64)> = tries.iter().filter_map(|t| t.clone().ok()).collect();
        // Zero itself has a sign too, and a result can come to what is asked without ever passing it.
        let meets = |w: &&[(f64, f64)]| {
            w[0].1.signum() != w[1].1.signum() || w.iter().any(|(_, miss)| *miss == 0.0)
        };
        let Some(pair) = ok.windows(2).find(meets) else {
            let failed = tries.into_iter().find_map(Result::err);
            let ([first, ..], [.., last]) = (&ok[..], &ok[..]) else {
                return Err(failed.unwrap_or_else(|| Error::input("nothing to try")));
            };
            let least = ok.iter().map(|t| t.1).fold(f64::INFINITY, f64::min);
            let most = ok.iter().map(|t| t.1).fold(f64::NEG_INFINITY, f64::max);
            let beyond = failed.map_or_else(String::new, |e| format!("; and elsewhere, {e}"));
            return Err(Error::input(format!(
                "spec on {}: between {} and {}, \"{}\" goes from {:.6e} to {:.6e} and never comes to {:.6e}{beyond}",
                spec.vary,
                spec.at(first.0),
                spec.at(last.0),
                spec.until,
                least + spec.equals,
                most + spec.equals,
                spec.equals
            )));
        };
        let what = format!("the spec on {}", spec.vary);
        let u = root(&what, pair[0].0, pair[1].0, 1e-12, |u| miss(&at(u)?))?;
        let mut found = at(u)?;
        let left = miss(&found)?;
        let size = spec.equals.abs().max((pair[0].1 - pair[1].1).abs());
        if left.abs() > 1e-6 * size {
            return Err(Error::OutOfRange(format!(
                "spec on {}: \"{}\" jumps past {:.6e} at {}",
                spec.vary,
                spec.until,
                spec.equals,
                spec.at(u)
            )));
        }
        found.at.x.push(u);
        Ok(found)
    }
}

/// The unknowns of torn streams.
fn flatten(streams: &[Stream]) -> Vec<f64> {
    let mut x = Vec::new();
    for s in streams {
        x.extend(s.moles());
        x.extend([s.enthalpy(), s.p()]);
    }
    x
}

fn largest(values: &[f64], sizes: &[f64]) -> f64 {
    values
        .iter()
        .zip(sizes)
        .fold(0.0, |m, (v, s)| f64::max(m, (v / s).abs()))
}

/// Changes of the unknowns and what they did, the newest last.
#[derive(Default)]
struct Secants(VecDeque<(Vec<f64>, Vec<f64>)>);

impl Secants {
    fn add(&mut self, dx: Vec<f64>, df: Vec<f64>) {
        self.0.push_back((dx, df));
        if self.0.len() > 60.max(2 * self.0[0].0.len()) {
            self.0.pop_front();
        }
    }

    /// The correction that takes `off` to zero as far as the changes seen say how. What they say nothing about goes
    /// on as it came round, in the first `tears` unknowns, and stays in the others.
    fn step(&self, off: &[f64], sizes: &[f64], tears: usize) -> Vec<f64> {
        let mut left: Vec<f64> = off.iter().zip(sizes).map(|(f, s)| f / s).collect();
        let mut step = vec![0.0; off.len()];
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        // Gram and Schmidt from the newest change back: what an old one adds counts only where newer ones are silent.
        let mut basis: Vec<(Vec<f64>, Vec<f64>)> = Vec::new();
        for (dx, df) in self.0.iter().rev() {
            if basis.len() == off.len() {
                break;
            }
            let mut q: Vec<f64> = df.iter().zip(sizes).map(|(f, s)| f / s).collect();
            let mut p = dx.clone();
            let whole = dot(&q, &q).sqrt();
            for _ in 0..2 {
                for (qi, pi) in &basis {
                    let c = dot(&q, qi);
                    q.iter_mut().zip(qi).for_each(|(q, b)| *q -= c * b);
                    p.iter_mut().zip(pi).for_each(|(p, b)| *p -= c * b);
                }
            }
            let new = dot(&q, &q).sqrt();
            // Too much like the others, or no more than what the flashes leave open.
            if new <= 1e-6 * whole || new <= 1e-12 {
                continue;
            }
            q.iter_mut().for_each(|q| *q /= new);
            p.iter_mut().for_each(|p| *p /= new);
            let c = dot(&left, &q);
            left.iter_mut().zip(&q).for_each(|(l, q)| *l -= c * q);
            step.iter_mut().zip(&p).for_each(|(s, p)| *s -= c * p);
            basis.push((q, p));
        }
        for (step, (left, size)) in step.iter_mut().zip(left.iter().zip(sizes)).take(tears) {
            *step += left * size;
        }
        step
    }
}
