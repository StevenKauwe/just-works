//! Solving a flowsheet: block after block, independent ones at the same time, and the balances checked at the end.

use super::loops;
use super::{Asked, Block, Flowsheet, Node, Work};
use crate::expression::{Expression, Path};
use crate::{Error, Outcome, Result, Stream, flash};
use rayon::prelude::*;
use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// Balances have to close to this share of what flows.
const BALANCE: f64 = 1e-6;

/// How far a recycle or a spec has come: told after every pass round it.
#[derive(Debug, Clone, Copy)]
pub struct Progress<'a> {
    /// The unit it starts from.
    pub unit: &'a str,
    pub pass: usize,
    /// The largest relative change still being made.
    pub error: f64,
}

/// How a recycle or a spec was solved.
#[derive(Debug, Clone, PartialEq)]
pub struct LoopReport {
    pub units: Vec<String>,
    /// The streams that were guessed.
    pub guessed: Vec<String>,
    /// How often its units were worked out, trials included.
    pub passes: usize,
    /// The largest relative change after each step.
    pub errors: Vec<f64>,
}

/// A solved flowsheet: it converged, and every balance closes.
#[derive(Debug, Clone)]
pub struct Solution {
    pub(super) sheet: Flowsheet,
    /// Of each feed and unit.
    pub(super) outcomes: Vec<Outcome>,
    /// The number each spec settled on.
    pub(super) varied: Vec<super::Amount>,
    pub loops: Vec<LoopReport>,
    /// How far the whole flowsheet is from closing, as shares of the mass and energy that flow.
    pub mass_error: f64,
    pub energy_error: f64,
}

impl Solution {
    pub fn flowsheet(&self) -> &Flowsheet {
        &self.sheet
    }

    pub fn stream(&self, name: &str) -> Option<&Stream> {
        let line = self.sheet.shape.lines.iter().find(|l| l.name == name)?;
        Some(&self.outcomes[line.from.0].outlets[line.from.1])
    }

    pub fn unit(&self, name: &str) -> Option<&Outcome> {
        let mut nodes = self.sheet.nodes.iter();
        let node = nodes.position(|n| n.kind.is_some() && n.name == name)?;
        Some(&self.outcomes[node])
    }

    /// What `expression` comes to in this solution.
    pub fn value(&self, expression: &Expression) -> Result<f64> {
        expression.value(|path| self.sheet.result(path, |node| Some(&self.outcomes[node])))
    }
}

/// What a block came to.
#[derive(Clone)]
pub(super) struct Solved {
    /// In the order of the block's nodes.
    pub outcomes: Vec<Outcome>,
    /// How far along its range each of the block's specs settled.
    pub shares: Vec<f64>,
    pub report: Option<LoopReport>,
}

/// The blocks solved so far.
pub(super) type Done = [OnceLock<Option<Result<Solved>>>];

impl Flowsheet {
    /// Solve it. What the changes don't reach is taken from `start`, a solution of the same flowsheet with other
    /// settings. Everything else is solved as if there were none, so that it makes no difference to the answer.
    pub fn solve(
        &self,
        start: Option<&Solution>,
        progress: &(dyn Fn(Progress) + Sync),
    ) -> Result<Solution> {
        let start = start.filter(|s| {
            std::sync::Arc::ptr_eq(&s.sheet.shape, &self.shape)
                && std::sync::Arc::ptr_eq(&s.sheet.model, &self.model)
        });
        let shape = &*self.shape;
        let blocks = run(&shape.before, |b, done| {
            let block = &shape.blocks[b];
            Some(match start.and_then(|s| self.unchanged(block, s, done)) {
                Some(same) => Ok(same),
                None => self.solve_block(block, done, progress),
            })
        });
        // Every block that could be tried was, so the first failure is the same whatever ran first.
        let mut outcomes: Vec<Outcome> = vec![Outcome::default(); self.nodes.len()];
        let mut varied: Vec<_> = shape.specs.iter().map(|s| s.from.clone()).collect();
        let mut loops = Vec::new();
        for (block, solved) in shape.blocks.iter().zip(blocks) {
            let Some(solved) = solved.transpose()? else {
                continue;
            };
            for (node, outcome) in block.nodes.iter().zip(solved.outcomes) {
                outcomes[*node] = outcome;
            }
            for (s, u) in block.specs.iter().zip(solved.shares) {
                varied[*s] = shape.specs[*s].at(u);
            }
            loops.extend(solved.report);
        }
        let (mass_error, energy_error) = self.check(&outcomes)?;
        Ok(Solution {
            sheet: self.clone(),
            outcomes,
            varied,
            loops,
            mass_error,
            energy_error,
        })
    }

    fn solve_block(
        &self,
        block: &Block,
        done: &Done,
        progress: &(dyn Fn(Progress) + Sync),
    ) -> Result<Solved> {
        if block.tears.is_empty() && block.specs.is_empty() {
            let node = block.nodes[0];
            let outcome = self.work(&self.nodes[node], node, &|line| self.made(line, done))?;
            return Ok(Solved {
                outcomes: vec![outcome],
                shares: Vec::new(),
                report: None,
            });
        }
        loops::solve(self, block, done, progress)
    }

    /// The block as `start` has it, if nothing about it is different.
    fn unchanged(&self, block: &Block, start: &Solution, done: &Done) -> Option<Solved> {
        let same = block.nodes.iter().all(|&node| {
            let inside = |line: &usize| {
                block
                    .nodes
                    .binary_search(&self.shape.lines[*line].from.0)
                    .is_ok()
            };
            self.nodes[node].settings == start.sheet.nodes[node].settings
                && self.shape.inlets[node]
                    .iter()
                    .filter(|l| !inside(l))
                    .all(|&line| {
                        let (from, port) = self.shape.lines[line].from;
                        self.made(line, done)
                            .is_some_and(|s| *s == start.outcomes[from].outlets[port])
                    })
        });
        same.then(|| Solved {
            outcomes: block
                .nodes
                .iter()
                .map(|n| start.outcomes[*n].clone())
                .collect(),
            shares: block
                .specs
                .iter()
                .map(|s| self.shape.specs[*s].share(start.varied[*s].value))
                .collect(),
            report: None,
        })
    }

    /// The stream `line`, once the block that makes it is solved.
    pub(super) fn made<'a>(&self, line: usize, done: &'a Done) -> Option<&'a Stream> {
        let (node, port) = self.shape.lines[line].from;
        let (block, place) = self.shape.place[node];
        match done[block].get() {
            Some(Some(Ok(solved))) => solved.outcomes[place].outlets.get(port),
            _ => None,
        }
    }

    /// Work out one feed or unit from the streams `inlet` gives.
    pub(super) fn work<'a>(
        &self,
        node: &Node,
        number: usize,
        inlet: &dyn Fn(usize) -> Option<&'a Stream>,
    ) -> Result<Outcome> {
        let unit = match &*node.work {
            Work::Feed(stream) => {
                return Ok(Outcome {
                    outlets: vec![stream.clone()],
                    ..Outcome::default()
                });
            }
            Work::Unit(unit) => unit,
        };
        // A task runs only after what it waits for, so every inlet is there.
        let inlets: Vec<Stream> = self.shape.inlets[number]
            .iter()
            .filter_map(|line| inlet(*line).cloned())
            .collect();
        let crystals = |s: &Stream| s.flow > 0.0 && s.state.solids().any(|a| a.fraction > 0.0);
        if !unit.takes_solids() && inlets.iter().any(crystals) {
            return Err(Error::OutOfRange(
                "crystals come in, which only a crystallizer takes (it also melts and dissolves them)".into(),
            )
            .in_unit(&node.name));
        }
        let outlets = self.shape.outlets[number].len();
        unit.solve(&*self.model, &inlets, outlets)
            .and_then(|outcome| self.sound(outcome, outlets))
            .map_err(|e| e.in_unit(&node.name))
    }

    /// All that comes into a unit mixed, and as much of it to each outlet: in place of what the unit does.
    fn share<'a>(
        &self,
        node: &Node,
        number: usize,
        inlet: &dyn Fn(usize) -> Option<&'a Stream>,
    ) -> Result<Outcome> {
        let lines = &self.shape.inlets[number];
        let inlets: Vec<&Stream> = lines.iter().filter_map(|line| inlet(*line)).collect();
        let outlets = self.shape.outlets[number].len();
        let flow: f64 = inlets.iter().map(|s| s.flow).sum();
        // Without any flow, by the number of streams.
        let part = |s: &Stream| {
            if flow > 0.0 {
                s.flow / flow
            } else {
                1.0 / inlets.len() as f64
            }
        };
        let t = inlets.iter().map(|s| part(s) * s.t()).sum();
        let p = inlets.iter().map(|s| s.p()).fold(f64::INFINITY, f64::min);
        let mut z = vec![0.0; self.model.compounds().len()];
        for s in &inlets {
            z.iter_mut()
                .zip(s.z())
                .for_each(|(z, own)| *z += part(s) * own);
        }
        let state = flash::tp(&*self.model, t, p, &z).map_err(|e| e.in_unit(&node.name))?;
        let one = Stream {
            flow: flow / outlets as f64,
            state,
        };
        Ok(Outcome {
            outlets: vec![one; outlets],
            ..Outcome::default()
        })
    }

    /// Nothing that is not a number or flows backwards gets past the unit it comes from.
    fn sound(&self, outcome: Outcome, outlets: usize) -> Result<Outcome> {
        let n = self.model.compounds().len();
        let fine = |s: &Stream| {
            s.flow >= 0.0
                && s.z().len() == n
                && [s.flow, s.t(), s.p(), s.enthalpy()]
                    .iter()
                    .all(|x| x.is_finite())
                && s.z().iter().all(|z| *z >= 0.0)
        };
        let sound = outcome.outlets.len() == outlets
            && outcome.outlets.iter().all(fine)
            && (outcome.made.is_empty() || outcome.made.len() == n)
            && [outcome.heat, outcome.work, outcome.released]
                .iter()
                .all(|x| x.is_finite());
        if sound {
            Ok(outcome)
        } else {
            Err(Error::OutOfRange(
                "what comes out of it has no finite state or flows backwards".into(),
            ))
        }
    }

    /// What the result `path` is, with `outcome` giving what each node did.
    pub(super) fn result<'a>(
        &self,
        path: &Path,
        outcome: impl Fn(usize) -> Option<&'a Outcome>,
    ) -> Result<f64> {
        let missing = || Error::input(format!("{path} is not worked out yet"));
        let value = match self.find_result(path)? {
            Asked::Stream(line) => {
                let (node, port) = self.shape.lines[line].from;
                let outcome = outcome(node).ok_or_else(missing)?;
                let stream = outcome.outlets.get(port).ok_or_else(missing)?;
                super::report::stream(&*self.model, stream)
            }
            Asked::Unit(node) => super::report::unit(outcome(node).ok_or_else(missing)?),
        };
        super::report::number(path, &value.into(), &path.names()[2..])
    }

    /// Every balance, of every unit and of the whole: how far the whole is off, in mass and in energy.
    fn check(&self, outcomes: &[Outcome]) -> Result<(f64, f64)> {
        let shape = &*self.shape;
        let stream = |line: &usize| {
            let (node, port) = shape.lines[*line].from;
            &outcomes[node].outlets[port]
        };
        let largest = (0..shape.lines.len())
            .map(|l| stream(&l).flow)
            .fold(0.0, f64::max);
        let nothing = 1e-14 * largest;
        let mut heat = Heat::default();
        for (i, node) in self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.kind.is_some())
        {
            let inlets: Vec<&Stream> = shape.inlets[i].iter().map(stream).collect();
            let outlets: Vec<&Stream> = shape.outlets[i].iter().map(stream).collect();
            let outcome = &outcomes[i];
            self.balance(
                &inlets,
                &outlets,
                &outcome.made,
                Heat::of(outcome),
                0.0,
                nothing,
            )
            .map_err(|e| e.in_unit(&node.name))?;
            heat.add(Heat::of(outcome));
        }
        let made = (0..self.model.compounds().len())
            .map(|c| outcomes.iter().filter_map(|o| o.made.get(c)).sum())
            .collect::<Vec<f64>>();
        let feeds: Vec<&Stream> = (0..self.nodes.len())
            .filter(|n| self.nodes[*n].kind.is_none())
            .flat_map(|n| &shape.outlets[n])
            .map(stream)
            .collect();
        let products: Vec<&Stream> = (0..shape.lines.len())
            .filter(|l| shape.lines[*l].to.is_none())
            .map(|l| stream(&l))
            .collect();
        // A recycle passes the tolerance of its flashes on, however little of it leaves.
        let inside = (0..shape.lines.len())
            .map(|l| 1e-2 * size_of(stream(&l)))
            .sum();
        self.balance(&feeds, &products, &made, heat, inside, 0.0)
            .map_err(|e| e.in_unit("the whole flowsheet"))
    }

    fn balance(
        &self,
        inlets: &[&Stream],
        outlets: &[&Stream],
        made: &[f64],
        heat: Heat,
        inside: f64,
        nothing: f64,
    ) -> Result<(f64, f64)> {
        let compounds = self.model.compounds();
        let sum = |streams: &[&Stream], of: &dyn Fn(&Stream) -> f64| -> f64 {
            streams.iter().map(|s| of(s)).sum()
        };
        let through = sum(inlets, &|s| s.flow).max(sum(outlets, &|s| s.flow));
        // What rounding left of a stream that ran dry has no balance to keep.
        if through <= nothing {
            return Ok((0.0, 0.0));
        }
        for (c, compound) in compounds.iter().enumerate() {
            let into = sum(inlets, &|s| s.flow * s.z()[c]);
            let out = sum(outlets, &|s| s.flow * s.z()[c]);
            let new = made.get(c).copied().unwrap_or(0.0);
            // A trace is held to a share of the whole flow.
            if (into + new - out).abs()
                > BALANCE * (into + out + new.abs()) + 1e-3 * BALANCE * through
            {
                return Err(Error::no_convergence(
                    format!(
                        "the balance of {} ({into:.6e} mol/s in, {new:.6e} made, {out:.6e} out)",
                        compound.name
                    ),
                    (into + new - out).abs() / (into + out),
                ));
            }
        }
        let mass = |s: &Stream| s.mass_flow(&*self.model);
        let (into, out) = (sum(inlets, &mass), sum(outlets, &mass));
        let mass_error = share(into - out, into + out);
        // Reactions are balanced to the digits molar masses are given with.
        if mass_error > if made.is_empty() { BALANCE } else { 1e-4 } {
            return Err(Error::no_convergence(
                format!("the balance of mass ({into:.6e} kg/s in, {out:.6e} out)"),
                mass_error,
            ));
        }
        let into = sum(inlets, &Stream::enthalpy) + heat.net;
        let out = sum(outlets, &Stream::enthalpy);
        let size = sum(inlets, &size_of) + sum(outlets, &size_of) + heat.size + inside;
        let energy_error = share(into - out, size);
        if energy_error > BALANCE {
            return Err(Error::no_convergence(
                format!("the balance of energy ({into:.6e} W in, {out:.6e} out)"),
                energy_error,
            ));
        }
        Ok((mass_error, energy_error))
    }
}

/// What an error in a stream's enthalpy is compared with, W. Enthalpy counts from an arbitrary zero, so heating what
/// flows by some hundred kelvin (10 kJ/mol) counts too.
fn size_of(s: &Stream) -> f64 {
    s.enthalpy().abs() + 1e4 * s.flow
}

fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 { part.abs() / whole } else { 0.0 }
}

/// Heat, work and reaction heat put in, W: their sum, and the sum of their sizes.
#[derive(Default, Clone, Copy)]
struct Heat {
    net: f64,
    size: f64,
}

impl Heat {
    fn of(o: &Outcome) -> Self {
        Heat {
            net: o.heat + o.work + o.released,
            size: o.heat.abs() + o.work.abs() + o.released.abs(),
        }
    }

    fn add(&mut self, other: Heat) {
        self.net += other.net;
        self.size += other.size;
    }
}

/// Run a task for each entry of `before` once the tasks listed there are done, at the same time where it can be.
/// Tasks see what earlier ones returned. After one that fails or returns nothing, those that wait for it are left out;
/// all others still run, so the outcome doesn't depend on the number of threads.
pub(super) fn run<T: Send + Sync>(
    before: &[Vec<usize>],
    task: impl Fn(usize, &[OnceLock<Option<Result<T>>>]) -> Option<Result<T>> + Sync,
) -> Vec<Option<Result<T>>> {
    let mut after = vec![Vec::new(); before.len()];
    for (i, waits) in before.iter().enumerate() {
        waits.iter().for_each(|w| after[*w].push(i));
    }
    let tasks = Tasks {
        before,
        after,
        left: before.iter().map(|w| AtomicUsize::new(w.len())).collect(),
        done: before.iter().map(|_| OnceLock::new()).collect(),
        task,
    };
    let ready: Vec<usize> = (0..before.len())
        .filter(|i| before[*i].is_empty())
        .collect();
    match ready[..] {
        // One after another: no need to wake any thread.
        [first] if tasks.after.iter().all(|a| a.len() <= 1) => {
            let mut next = Some(first);
            while let Some(i) = next {
                next = tasks.finish(i).next();
            }
        }
        _ => rayon::scope(|scope| {
            let tasks = &tasks;
            for i in ready {
                scope.spawn(move |scope| tasks.follow(scope, i));
            }
        }),
    }
    tasks
        .done
        .into_iter()
        .map(|slot| slot.into_inner().flatten())
        .collect()
}

struct Tasks<'a, T, F> {
    before: &'a [Vec<usize>],
    after: Vec<Vec<usize>>,
    /// How many tasks each still waits for.
    left: Vec<AtomicUsize>,
    done: Vec<OnceLock<Option<Result<T>>>>,
    task: F,
}

impl<T: Send + Sync, F> Tasks<'_, T, F>
where
    F: Fn(usize, &[OnceLock<Option<Result<T>>>]) -> Option<Result<T>> + Sync,
{
    /// Run task `i`; gives the tasks that can start now.
    fn finish(&self, i: usize) -> impl Iterator<Item = usize> {
        let fine = |w: &usize| matches!(self.done[*w].get(), Some(Some(Ok(_))));
        let result = self.before[i]
            .iter()
            .all(fine)
            .then(|| (self.task)(i, &self.done))
            .flatten();
        // Nobody else sets the slot of task `i`.
        let _ = self.done[i].set(result);
        self.after[i]
            .iter()
            .copied()
            .filter(|j| self.left[*j].fetch_sub(1, Ordering::AcqRel) == 1)
    }

    fn follow<'s>(&'s self, scope: &rayon::Scope<'s>, first: usize) {
        let mut next = Some(first);
        while let Some(i) = next {
            // The rest of the list has to be counted down here too, so no short cut.
            let mut ready: Vec<usize> = self.finish(i).collect();
            next = ready.pop();
            for j in ready {
                scope.spawn(move |scope| self.follow(scope, j));
            }
        }
    }
}

/// The first node of a pass, by its place in the block, that could not be worked out, and why.
pub(super) type Gap = Mutex<Option<(usize, Error)>>;

/// The nodes of `block` once through, from guesses of its torn streams, with some nodes replaced by changed ones.
/// With a `gap`, where a unit can do nothing with what comes in, go on with a [`Flowsheet::share`] of that and note the
/// first such unit's error there.
pub(super) fn pass(
    sheet: &Flowsheet,
    block: &Block,
    done: &Done,
    guesses: &[Stream],
    nodes: &[Cow<Node>],
    gap: Option<&Gap>,
) -> Result<Vec<Outcome>> {
    let shape = &*sheet.shape;
    let outcomes = run(
        &block.before,
        |i, inner: &[OnceLock<Option<Result<Outcome>>>]| {
            let inlet = |line: usize| {
                if let Ok(tear) = block.tears.binary_search(&line) {
                    return Some(&guesses[tear]);
                }
                let (from, port) = shape.lines[line].from;
                match block.nodes.binary_search(&from) {
                    Ok(place) => match inner[place].get() {
                        Some(Some(Ok(outcome))) => outcome.outlets.get(port),
                        _ => None,
                    },
                    Err(_) => sheet.made(line, done),
                }
            };
            let (node, number) = (&nodes[i], block.nodes[i]);
            Some(sheet.work(node, number, &inlet).or_else(|error| {
                let Some(mut gap) = gap.and_then(|g| g.lock().ok()) else {
                    return Err(error);
                };
                if gap.as_ref().is_none_or(|(first, _)| i < *first) {
                    *gap = Some((i, error));
                }
                drop(gap);
                sheet.share(node, number, &inlet)
            }))
        },
    );
    outcomes.into_iter().flatten().collect()
}

/// `f` over `0..n`, at the same time when there is more than one, in order.
pub(super) fn each<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync + Send) -> Vec<T> {
    if n < 2 {
        (0..n).map(f).collect()
    } else {
        (0..n).into_par_iter().map(f).collect()
    }
}
