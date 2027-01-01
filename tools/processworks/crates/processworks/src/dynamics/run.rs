//! Running a plant and writing down what happens.

use super::network::Network;
use super::plant::{Plant, Start};
use super::stiff::{Options, Solver, System, Work};
use crate::{Error, Model, Result};
use serde::Serialize;

/// What happened.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct History {
    /// s
    pub time: Vec<f64>,
    pub columns: Vec<Column>,
    /// What the schedule and the rules did.
    pub events: Vec<Event>,
    pub moles: Vec<MoleBalance>,
    pub energy: EnergyBalance,
    pub work: Work,
}

/// One value over time, such as `"drum.level"`; a composition is empty while its phase isn't there.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Column {
    pub name: String,
    /// SI; `"1"` for a share; `"SI"` for a controller, whose unit is that of what it measures or moves.
    pub unit: &'static str,
    pub values: Vec<Option<f64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    /// s
    pub time: f64,
    pub what: String,
}

/// Where a compound went, mol. The steps conserve moles and energy to rounding, however coarse they are, so `error`
/// shows that nothing was lost or made up on the way, not how close the answer is: for that, tighten the tolerance
/// and compare.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MoleBalance {
    pub compound: String,
    pub start: f64,
    pub end: f64,
    pub came_in: f64,
    pub went_out: f64,
    pub made: f64,
    /// `end − start − came_in + went_out − made`
    pub error: f64,
}

/// Where the energy went, J: internal energy, or enthalpy for vessels held at a pressure.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EnergyBalance {
    pub start: f64,
    pub end: f64,
    pub came_in: f64,
    pub went_out: f64,
    /// Heaters, exchangers, and what it took to hold temperatures. The last is worked out from the balance of its
    /// vessel, so that vessel can't show an error.
    pub heat: f64,
    pub work: f64,
    /// Given off by reactions.
    pub reactions: f64,
    /// `end − start − came_in + went_out − heat − work − reactions`
    pub error: f64,
}

/// As much switching as this within a hundredth of the duration is a rule fighting another.
const SWITCHES: usize = 10_000;
/// More rows than this is a mistake.
const ROWS: f64 = 1e6;
/// And so are more numbers than this, which take about a gigabyte to write down.
const NUMBERS: f64 = 1e7;

/// Work out what `plant` does over its duration, with the compounds and properties of `model`.
pub fn simulate(model: &dyn Model, plant: &Plant) -> Result<History> {
    let (duration, every) = (plant.duration.0, plant.every.0);
    if !(duration.is_finite()
        && duration > 0.0
        && every.is_finite()
        && every > 0.0
        && duration / every <= ROWS)
    {
        return Err(Error::input(format!(
            "a duration of {duration} s written down every {every} s"
        )));
    }
    let (mut net, mut y) = Network::new(model, plant)?;
    // Everything the schedule asks for is checked before anything runs.
    let mut changes = Vec::new();
    let mut stops = vec![duration];
    for change in &plant.schedule {
        let over = change.over.map_or(0.0, |o| o.0);
        let at = change.at.0;
        if !(at.is_finite() && at >= 0.0 && over.is_finite() && over >= 0.0) {
            return Err(Error::input(format!("a change at {at} s over {over} s")));
        }
        stops.extend([at, at + over]);
        for (name, value) in &change.set {
            let text = format!("{name} set to {value}");
            changes.push((at, over, net.change_of(name, value)?, text));
        }
    }
    changes.sort_by(|a, b| a.0.total_cmp(&b.0));
    stops.retain(|t| *t > 0.0 && *t <= duration);
    stops.sort_by(f64::total_cmp);
    stops.dedup();
    let (absolute, positive) = net.scales(&y, plant.tolerance);
    let options = Options {
        relative: plant.tolerance,
        absolute,
        positive,
        longest: f64::INFINITY,
        steps: 300_000,
    };
    if plant.start == Start::Steady {
        y = settle(&mut net, y, &options, duration)?;
    }
    let mut solver = Solver::new(&net, 0.0, &y, options)?;
    let mut book = Book::new(&mut net, &y, every, duration)?;
    let mut events = Vec::new();
    let mut switches = Switches {
        count: 0,
        since: 0.0,
        within: 1e-2 * duration,
    };
    let mut waiting = changes.into_iter().peekable();
    let mut ended = false;
    for stop in std::iter::once(0.0).chain(stops) {
        while !ended && solver.t < stop {
            let alarm = solver.advance(&mut net, stop, |net, step| {
                book.rows(net, step.from, step.to, |t, y| step.at(t, y))
            })?;
            if alarm.is_some() {
                ended = switch(&mut net, &mut solver, &mut events, &mut switches, alarm)?;
            }
        }
        if ended {
            break;
        }
        let mut changed = false;
        while let Some((_, over, change, what)) = waiting.next_if(|c| c.0 <= solver.t) {
            net.change(solver.t, over, change);
            let time = solver.t;
            events.push(Event { time, what });
            changed = true;
        }
        // The end of a ramp is a corner too.
        if changed || solver.t > 0.0 {
            solver.restart();
        }
        if switch(&mut net, &mut solver, &mut events, &mut switches, None)? {
            break;
        }
    }
    book.finish(net, solver, events)
}

/// How often rules acted since a time, begun again after `within`.
struct Switches {
    count: usize,
    since: f64,
    within: f64,
}

/// Let the rules act whose limit is passed, `alarm` first. `true` when one of them ends the simulation.
fn switch(
    net: &mut Network,
    solver: &mut Solver,
    events: &mut Vec<Event>,
    switches: &mut Switches,
    mut alarm: Option<usize>,
) -> Result<bool> {
    if net.triggers.is_empty() {
        return Ok(false);
    }
    let mut dy = vec![0.0; solver.y.len()];
    loop {
        net.rates(solver.t, &solver.y[..net.size()], &mut dy)?;
        let mut passed = net.passed(solver.t)?;
        // At its limit to within rounding, on one side or the other.
        if let Some(first) = alarm.take()
            && !passed.contains(&first)
        {
            passed.insert(0, first);
        }
        if passed.is_empty() {
            return Ok(false);
        }
        if solver.t - switches.since > switches.within {
            (switches.count, switches.since) = (0, solver.t);
        }
        switches.count += passed.len();
        for i in passed {
            let rule = net.act_on(i);
            let time = solver.t;
            events.push(Event {
                time,
                what: rule.name,
            });
            for (name, value) in &rule.set {
                let change = net.change_of(name, value)?;
                net.change(solver.t, 0.0, change);
            }
            if rule.stop {
                return Ok(true);
            }
        }
        solver.restart();
        if switches.count > SWITCHES {
            return Err(Error::input(format!(
                "the rules acted {SWITCHES} times between {:.6} and {:.6} s: leave a gap between their limits",
                switches.since, solver.t
            )));
        }
    }
}

/// Run with everything as it is until nothing changes any more that would show within `duration`.
fn settle(net: &mut Network, y: Vec<f64>, options: &Options, duration: f64) -> Result<Vec<f64>> {
    // Nothing acts meanwhile, for nothing has happened yet.
    let triggers = std::mem::take(&mut net.triggers);
    // What settles takes hundreds of steps. What sways for ever takes all it gets.
    let options = &Options {
        steps: 10_000,
        ..options.clone()
    };
    let mut solver = Solver::new(net, 0.0, &y, options.clone())?;
    let mut dy = vec![0.0; solver.y.len()];
    let mut worst = f64::INFINITY;
    let mut before: Option<Vec<f64>> = None;
    for power in 0..8 {
        let done = solver.advance(net, duration * 10f64.powi(power), |_, _| Ok(()));
        done.map_err(|e| e.in_unit("the steady state to start from"))?;
        net.rates(solver.t, &solver.y[..net.size()], &mut dy)?;
        let most = |change: &dyn Fn(usize) -> f64| {
            (0..net.size()).fold(0.0f64, |m, i| {
                let scale = options.absolute[i] + options.relative * solver.y[i].abs();
                m.max(change(i).abs() / scale)
            })
        };
        worst = most(&|i| dy[i] * duration);
        // What grows for ever changes less and less for its size too, but it doesn't stay where it was.
        let stays = before.is_some_and(|b| most(&|i| solver.y[i] - b[i]) < 100.0);
        if worst < 10.0 && stays {
            net.triggers = triggers;
            solver.y.truncate(net.size());
            return Ok(solver.y);
        }
        before = (worst < 10.0).then(|| solver.y[..net.size()].to_vec());
    }
    Err(Error::no_convergence(
        "the steady state to start from",
        worst,
    ))
}

/// The rows written down so far.
struct Book {
    every: f64,
    end: f64,
    time: Vec<f64>,
    columns: Vec<Column>,
    /// The energy at the start of each vessel at a held temperature.
    held: Vec<f64>,
    moles: Vec<f64>,
    energy: f64,
    y: Vec<f64>,
    dy: Vec<f64>,
}

impl Book {
    fn new(net: &mut Network, y: &[f64], every: f64, end: f64) -> Result<Self> {
        let mut dy = vec![0.0; net.size() + net.totals()];
        net.rates(0.0, y, &mut dy)?;
        let (moles, energy, held) = net.stock();
        let mut columns = Vec::new();
        let mut column = |name: String, unit| {
            columns.push(Column {
                name,
                unit,
                values: Vec::new(),
            });
        };
        net.read(|object, what, compound, unit, _| {
            let dot = if compound.is_empty() { "" } else { "." };
            column(format!("{object}.{what}{dot}{compound}"), unit);
        });
        net.held_names()
            .for_each(|name| column(format!("{name}.heat"), "J"));
        let rows = end / every;
        if rows * columns.len() as f64 > NUMBERS {
            return Err(Error::input(format!(
                "{rows:.0} rows of {} columns is too much to write down: make `every` longer",
                columns.len()
            )));
        }
        Ok(Book {
            every,
            end,
            time: Vec::new(),
            columns,
            held,
            moles,
            energy,
            y: Vec::new(),
            dy,
        })
    }

    /// Write down the times from `from` up to but not including `to`; a change at `to` comes first.
    fn rows(
        &mut self,
        net: &mut Network,
        from: f64,
        to: f64,
        at: impl Fn(f64, &mut Vec<f64>),
    ) -> Result<()> {
        if let Some(mut vessel) = net.overflowing().map(str::to_owned) {
            // A step can be long: when in it the vessel was full.
            let (mut before, mut after) = (from, to);
            let mut y = Vec::new();
            while after - before > 1e-9 * to {
                let t = 0.5 * (before + after);
                at(t, &mut y);
                net.rates(t, &y[..net.size()], &mut self.dy)?;
                match net.overflowing() {
                    Some(first) => (after, vessel) = (t, first.to_owned()),
                    None => before = t,
                }
            }
            let full = Error::OutOfRange(format!("it overflows at {after:.3} s"));
            return Err(full.in_unit(&vessel));
        }
        loop {
            let t = self.time.len() as f64 * self.every;
            // The end has its own row, also where rounding puts this one just before it.
            if t >= to || t >= self.end - 1e-9 * self.every.min(self.end) {
                return Ok(());
            }
            let mut y = std::mem::take(&mut self.y);
            at(t.max(from), &mut y);
            self.row(net, t, &y)?;
            self.y = y;
        }
    }

    fn row(&mut self, net: &mut Network, t: f64, y: &[f64]) -> Result<()> {
        net.rates(t, &y[..net.size()], &mut self.dy)?;
        self.time.push(t);
        let mut columns = self.columns.iter_mut();
        net.read(|_, _, _, _, value| {
            columns
                .next()
                .expect("the same every time")
                .values
                .push(value);
        });
        let (_, _, held) = net.stock();
        let got = &y[y.len() - held.len()..];
        for (column, ((now, start), got)) in columns.zip(held.iter().zip(&self.held).zip(got)) {
            column.values.push(Some(now - start - got));
        }
        Ok(())
    }

    /// The last row and the balances.
    fn finish(mut self, mut net: Network, solver: Solver, events: Vec<Event>) -> Result<History> {
        self.row(&mut net, solver.t, &solver.y)?;
        let (moles, energy, held) = net.stock();
        let totals = &solver.y[net.size()..];
        let n = moles.len();
        let balances = (0..n).map(|i| {
            let (came_in, went_out, made) = (totals[i], totals[n + i], totals[2 * n + i]);
            MoleBalance {
                compound: net.model.compounds()[i].name.clone(),
                start: self.moles[i],
                end: moles[i],
                came_in,
                went_out,
                made,
                error: moles[i] - self.moles[i] - came_in + went_out - made,
            }
        });
        let [came_in, went_out, heat, work, reactions] = totals[3 * n..3 * n + 5] else {
            unreachable!("five totals of energy")
        };
        let holding: f64 = held
            .iter()
            .zip(&self.held)
            .zip(&totals[3 * n + 5..])
            .map(|((now, start), got)| now - start - got)
            .sum();
        let heat = heat + holding;
        let gained = energy - self.energy;
        Ok(History {
            moles: balances.collect(),
            energy: EnergyBalance {
                start: self.energy,
                end: energy,
                came_in,
                went_out,
                heat,
                work,
                reactions,
                error: gained - came_in + went_out - heat - work - reactions,
            },
            time: self.time,
            columns: self.columns,
            events,
            work: solver.work,
        })
    }
}

impl History {
    /// The column called `name`.
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == name)
    }
}
