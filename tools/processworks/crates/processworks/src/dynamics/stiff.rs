//! Stiff ordinary differential equations `dy/dt = f(t, y)`, stepped implicitly.
//!
//! The method is ESDIRK4(3)6L\[2\]SA, the implicit half of ARK4(3)6L\[2\]SA (Kennedy and Carpenter, *Applied Numerical
//! Mathematics* 44, 2003, 139): fourth order, L-stable, with an embedded third-order answer whose difference is the
//! error estimate. A one-step method was chosen over multistep ones (BDF) because processes are full of events, and
//! after each a multistep method starts again at first order with tiny steps while this one goes on at full order; and
//! over Radau IIA because its stages are solved one at a time, with one real matrix.
//!
//! Where its stages don't converge the step is tried with a plainer method of second order, whose stages don't lean on
//! the slope at the start. That is what a valve needs at whose ends the pressures have become the same: the slope there
//! differs from one side to the other, and stages that overshoot from side to side would hold the steps short for ever.
//!
//! Every stage is solved by Newton's method until its own error is far below the tolerance. Whatever sum of the
//! variables `f` conserves, the steps conserve to rounding: the matrix conserves it too.

use crate::{Error, Result, numeric};

/// What is integrated.
pub trait System {
    /// How many variables there are.
    fn size(&self) -> usize;

    /// How many further numbers are only added up over time: nothing depends on them, and they cost nothing.
    fn totals(&self) -> usize {
        0
    }

    /// The rates of change `dy` of the variables `y`, then the rates of the totals.
    fn rates(&mut self, t: f64, y: &[f64], dy: &mut [f64]) -> Result<()>;

    /// Fill `∂(rate i)/∂(variable j)`, row by row, one row for each rate. `false` to have it worked out by
    /// differences.
    fn jacobian(&mut self, _t: f64, _y: &[f64], _by: &mut [f64]) -> Result<bool> {
        Ok(false)
    }

    /// The rates each variable has a direct effect on, if not all: variables that share none are shifted together
    /// when the derivatives are worked out by differences.
    fn reach(&self) -> Option<Vec<Vec<usize>>> {
        None
    }

    /// Further results, each more than nothing, that should be as exact as the variables ([`WATCHED`] times the
    /// relative tolerance), for they may depend on them far more than in proportion.
    fn watched(&mut self, _y: &[f64], out: &mut Vec<f64>) -> Result<()> {
        out.clear();
        Ok(())
    }

    /// Values that stop the integration when they rise through zero.
    fn alarms(&mut self, _t: f64, _y: &[f64], _out: &mut Vec<f64>) -> Result<()> {
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Error allowed per step, relative to each variable.
    pub relative: f64,
    /// And absolute, per variable: what counts as nothing.
    pub absolute: Vec<f64>,
    /// Which variables can't be negative. A step that takes one below zero by more than its absolute tolerance is
    /// taken again, shorter; nothing is ever set to zero, for that would make something out of nothing.
    pub positive: Vec<bool>,
    /// The longest step.
    pub longest: f64,
    /// Steps before giving up.
    pub steps: usize,
}

/// How much work it took.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Work {
    pub steps: usize,
    pub rejected: usize,
    pub evaluations: usize,
    pub jacobians: usize,
}

/// One step taken, and everything in between (cubic Hermite interpolation).
#[derive(Debug)]
pub struct Step<'a> {
    pub from: f64,
    pub to: f64,
    h: f64,
    y: [&'a [f64]; 2],
    k: [&'a [f64]; 2],
}

impl Step<'_> {
    /// The variables and totals at `t`.
    pub fn at(&self, t: f64, out: &mut Vec<f64>) {
        let s = (t - self.from) / self.h;
        let r = 1.0 - s;
        out.clear();
        out.extend((0..self.y[0].len()).map(|i| {
            let (a, b) = (self.y[0][i], self.y[1][i]);
            let (ka, kb) = (self.h * self.k[0][i], self.h * self.k[1][i]);
            a + s * s * (3.0 - 2.0 * s) * (b - a) + s * r * (r * ka - s * kb)
        }));
    }
}

/// How much further off than a variable a watched result may be.
pub const WATCHED: f64 = 10.0;

const STAGES: usize = 6;
const GAMMA: f64 = 0.25;
const C: [f64; STAGES] = [0.0, 0.5, 83.0 / 250.0, 31.0 / 50.0, 17.0 / 20.0, 1.0];
/// The slopes before each stage's own. The last row is also the step itself.
const A: [[f64; 5]; STAGES] = [
    [0.0; 5],
    [0.25, 0.0, 0.0, 0.0, 0.0],
    [8611.0 / 62500.0, -1743.0 / 31250.0, 0.0, 0.0, 0.0],
    [
        5012029.0 / 34652500.0,
        -654441.0 / 2922500.0,
        174375.0 / 388108.0,
        0.0,
        0.0,
    ],
    [
        15267082809.0 / 155376265600.0,
        -71443401.0 / 120774400.0,
        730878875.0 / 902184768.0,
        2285395.0 / 8070912.0,
        0.0,
    ],
    [
        82889.0 / 524892.0,
        0.0,
        15625.0 / 83664.0,
        69875.0 / 102672.0,
        -2260.0 / 8211.0,
    ],
];
/// The step less the embedded third-order one.
const E: [f64; STAGES] = [
    31666707.0 / 9881966720.0,
    0.0,
    -256875.0 / 105007616.0,
    -2768025.0 / 128864768.0,
    169839.0 / 3864644.0,
    -5247.0 / 225920.0,
];

/// The stages whose slopes foretell each stage's.
const NEAR: [&[usize]; STAGES] = [&[], &[0], &[0, 1], &[0, 1, 2], &[1, 2, 3], &[1, 3, 4]];

/// The diagonal of the plainer method, `1 − 1/√2`: L-stable, of second order (Alexander, *SIAM Journal on Numerical
/// Analysis* 14, 1977, 1006). Its first stage alone, over the whole step, gives the error.
const PLAIN: f64 = 1.0 - std::f64::consts::FRAC_1_SQRT_2;

/// Where alarms are looked at between the ends of a step.
const INSIDE: [f64; 3] = [0.25, 0.5, 0.75];

/// The value of an alarm that isn't to go off.
pub const OFF: f64 = -1.0;

/// How far variables are shifted, relative to their size, to work out derivatives.
const SHIFT: f64 = 1e-11;

/// An integration under way.
pub struct Solver {
    pub t: f64,
    /// The variables, then the totals.
    pub y: Vec<f64>,
    pub work: Work,
    options: Options,
    n: usize,
    /// The next step's length; zero to work out a first one.
    h: f64,
    /// Whether `k[0]` holds the rates here, and `by` the derivatives.
    started: bool,
    by_here: bool,
    by_known: bool,
    k: [Vec<f64>; STAGES],
    by: Vec<f64>,
    /// The derivatives at the end of the step, where they were needed there.
    by_next: Vec<f64>,
    next_known: bool,
    groups: Vec<Vec<usize>>,
    reach: Option<Vec<Vec<usize>>>,
    lu: Lu,
    lu_next: Lu,
    error_before: f64,
    base: Vec<f64>,
    stage: Vec<f64>,
    rates: Vec<f64>,
}

/// Why a step was not taken.
enum Failed {
    /// The stages did not converge.
    Stages,
    /// The rates could not be worked out on the way.
    Rates(Error),
}

impl Solver {
    /// Start at `t` with the variables `y`; the totals start at zero.
    pub fn new(system: &dyn System, t: f64, y: &[f64], options: Options) -> Result<Self> {
        let n = system.size();
        let all = n + system.totals();
        let right = y.len() == n && options.absolute.len() == n && options.positive.len() == n;
        if !right || !t.is_finite() || !y.iter().all(|y| y.is_finite()) {
            return Err(Error::input("the start of an integration must be finite"));
        }
        let fine = |x: f64| x.is_finite() && x > 0.0;
        if !(options.relative < 0.1
            && fine(options.relative)
            && options.absolute.iter().all(|a| fine(*a)))
        {
            return Err(Error::input("tolerances must be more than zero and small"));
        }
        let mut start = y.to_vec();
        start.resize(all, 0.0);
        let reach = system.reach();
        Ok(Solver {
            t,
            y: start,
            work: Work::default(),
            options,
            n,
            h: 0.0,
            started: false,
            by_here: false,
            by_known: false,
            k: std::array::from_fn(|_| vec![0.0; all]),
            by: vec![0.0; all * n],
            by_next: vec![0.0; all * n],
            next_known: false,
            groups: groups(n, reach.as_deref()),
            reach,
            lu: Lu::default(),
            lu_next: Lu::default(),
            error_before: 1.0,
            base: vec![0.0; all],
            stage: vec![0.0; all],
            rates: vec![0.0; all],
        })
    }

    /// Say that the system or `y` was changed from outside: what is known of the rates no longer holds.
    pub fn restart(&mut self) {
        self.started = false;
        self.by_here = false;
        self.by_known = false;
        self.h = 0.0;
        self.error_before = 1.0;
    }

    /// Integrate up to `end`, landing on it exactly, or to where an alarm goes off: then its number is returned.
    /// `seen` gets every step.
    pub fn advance<S: System>(
        &mut self,
        system: &mut S,
        end: f64,
        seen: impl FnMut(&mut S, &Step) -> Result<()>,
    ) -> Result<Option<usize>> {
        let done = self.go(system, end, seen);
        done.map_err(|e| e.in_unit(&format!("at {:.6} s", self.t)))
    }

    fn go<S: System>(
        &mut self,
        system: &mut S,
        end: f64,
        mut seen: impl FnMut(&mut S, &Step) -> Result<()>,
    ) -> Result<Option<usize>> {
        let (mut before, mut after) = (Vec::new(), Vec::new());
        let mut last_error = None;
        let mut again = false;
        system.alarms(self.t, &self.y[..self.n], &mut before)?;
        while self.t < end {
            if self.work.steps + self.work.rejected >= self.options.steps {
                return Err(self.stuck(format!("within {} steps", self.options.steps), last_error));
            }
            if !self.started {
                self.work.evaluations += 1;
                system.rates(self.t, &self.y[..self.n], &mut self.k[0])?;
                self.started = true;
            }
            if self.h == 0.0 {
                self.h = self.first_step(end);
            }
            let left = end - self.t;
            let mut h = self.h.min(self.options.longest);
            // Land on the end, and not a sliver short of it.
            let lands = h >= 0.99 * left;
            if lands {
                h = left;
            } else if h > 0.5 * left {
                h = 0.5 * left;
            }
            // Too short to move the time on, or to ever get there; how far off the end is doesn't matter otherwise.
            if h < (1e-13 * self.t.abs()).max(1e-24 * end.abs()) && !lands {
                return Err(self.stuck("however short the step".into(), last_error));
            }
            if !self.by_known {
                let (y, mut by) = (std::mem::take(&mut self.y), std::mem::take(&mut self.by));
                let done = self.differentiate(system, self.t, &y, &mut by);
                (self.y, self.by) = (y, by);
                done?;
                (self.by_known, self.by_here) = (true, true);
            }
            self.lu.factor(&self.by, self.n, h * GAMMA);
            // How the error falls with the step: with its fourth power, or its square.
            let mut power = 0.25;
            let mut tried = self.attempt(system, h);
            if self.by_here && matches!(tried, Err(Failed::Stages)) {
                tried = self.attempt_plain(system, h);
                power = 0.5;
            }
            let error = match tried {
                Ok(error) => error,
                Err(why) => {
                    self.work.rejected += 1;
                    match why {
                        Failed::Stages if !self.by_here => self.by_known = false,
                        Failed::Stages => self.h = 0.25 * h,
                        Failed::Rates(error) => {
                            last_error = Some(error);
                            self.h = 0.25 * h;
                        }
                    }
                    again = true;
                    continue;
                }
            };
            let factor = 0.9 * error.max(1e-8).powf(-power);
            if error > 1.0 {
                self.work.rejected += 1;
                self.h = h * factor.clamp(0.1, 0.8);
                again = true;
                continue;
            }
            // The step is good.
            let next = if lands { end } else { self.t + h };
            let mut to = next;
            let mut alarm = None;
            let step = Step {
                from: self.t,
                to,
                h,
                y: [&self.y, &self.stage],
                k: [&self.k[0], &self.k[STAGES - 1]],
            };
            // Alarms that are ready to go off are looked at inside the step too: a value can pass its limit and be back
            // by the end. In the order of time, for one that went off gets ready again when its value is back.
            let mut times = vec![self.t];
            let mut seen_at = vec![std::mem::take(&mut before)];
            let (mut y, mut g) = (Vec::new(), Vec::new());
            if !seen_at[0].is_empty() {
                for part in INSIDE {
                    let t = self.t + part * (next - self.t);
                    step.at(t, &mut y);
                    system.alarms(t, &y[..self.n], &mut g)?;
                    times.push(t);
                    seen_at.push(g.clone());
                }
            }
            system.alarms(next, &self.stage[..self.n], &mut after)?;
            times.push(next);
            seen_at.push(std::mem::take(&mut after));
            for i in 0..seen_at[0].len() {
                if seen_at[0][i] >= 0.0 {
                    continue;
                }
                let mut value = |t: f64| {
                    if let Some(j) = times.iter().position(|x| *x == t) {
                        return Ok(seen_at[j][i]);
                    }
                    step.at(t, &mut y);
                    system.alarms(t, &y[..self.n], &mut g)?;
                    Ok(g[i])
                };
                let mut late = (1..times.len())
                    .find(|j| seen_at[*j][i] >= 0.0)
                    .map(|j| (times[j - 1], times[j]));
                if late.is_none() && times.len() > 2 {
                    // The top of a parabola through the highest place looked at and those beside it.
                    let top = (1..times.len() - 1)
                        .max_by(|a, b| seen_at[*a][i].total_cmp(&seen_at[*b][i]))
                        .expect("places inside");
                    let [a, b, c] = [top - 1, top, top + 1].map(|j| seen_at[j][i]);
                    let bend = a - 2.0 * b + c;
                    let off = 0.5 * (a - c) / bend;
                    if a != OFF
                        && c != OFF
                        && bend < 0.0
                        && off.abs() < 1.0
                        && b - 0.25 * (a - c) * off >= 0.1 * bend
                    {
                        let t = times[top] + off * (times[top] - times[top - 1]);
                        if t > times[0] && t < next && value(t)? >= 0.0 {
                            let before = if off > 0.0 {
                                times[top]
                            } else {
                                times[top - 1]
                            };
                            late = Some((before, t));
                        }
                    }
                }
                // One found before may come first.
                if let Some((early, late)) = late
                    && early < to
                    && (late <= to || value(to)? >= 0.0)
                {
                    let near = 1e-13 * to.abs();
                    to = numeric::root("when it happens", early, late.min(to), near, value)?;
                    alarm = Some(i);
                }
            }
            let step = Step { to, ..step };
            seen(system, &step)?;
            self.work.steps += 1;
            if alarm.is_some() {
                step.at(to, &mut self.base);
                std::mem::swap(&mut self.y, &mut self.base);
                self.t = to;
                self.restart();
                return Ok(alarm);
            }
            std::mem::swap(&mut self.y, &mut self.stage);
            self.k.swap(0, STAGES - 1);
            self.t = next;
            self.by_here = std::mem::take(&mut self.next_known);
            if self.by_here {
                std::mem::swap(&mut self.by, &mut self.by_next);
                self.by_known = true;
            }
            // Steer by this error and the one before, and don't grow right after a step that failed.
            let smooth =
                0.9 * error.max(1e-8).powf(-0.7 * power) * self.error_before.powf(0.4 * power);
            let grown = h * smooth.clamp(0.2, if again { 1.0 } else { 6.0 });
            // A step cut short to land says nothing about the next one.
            self.h = if lands || h < self.h {
                grown.max(self.h)
            } else {
                grown
            };
            self.error_before = error.max(1e-4);
            again = false;
            last_error = None;
            system.alarms(self.t, &self.y[..self.n], &mut before)?;
        }
        Ok(None)
    }

    fn stuck(&self, how: String, because: Option<Error>) -> Error {
        because.unwrap_or_else(|| Error::no_convergence(format!("the integration, {how},"), self.h))
    }

    fn scale(&self, i: usize, y: f64) -> f64 {
        self.options.absolute[i] + self.options.relative * y.abs().max(self.y[i].abs())
    }

    /// A step over which the variables change by about a hundredth.
    fn first_step(&self, end: f64) -> f64 {
        let fastest = (0..self.n)
            .map(|i| {
                let size = self.y[i]
                    .abs()
                    .max(self.options.absolute[i] / self.options.relative);
                self.k[0][i].abs() / size
            })
            .fold(0.0, f64::max);
        let whole = end - self.t;
        (1e-3 / fastest).min(1e-2 * whole).max(1e-20 * whole)
    }

    /// Try a step of `h`: leaves the variables after it in `stage`, all slopes in `k`, and gives the error, 1 being
    /// just allowed.
    fn attempt(&mut self, system: &mut dyn System, h: f64) -> std::result::Result<f64, Failed> {
        let (n, all) = (self.n, self.y.len());
        let mut speed = 1.0f64;
        for s in 1..STAGES {
            let (known, own) = self.k.split_at_mut(s);
            let own = &mut own[0];
            self.base.copy_from_slice(&self.y);
            for (a, k) in A[s].iter().zip(&*known) {
                if *a != 0.0 {
                    self.base
                        .iter_mut()
                        .zip(k)
                        .for_each(|(b, k)| *b += h * a * k);
                }
            }
            // Guess this slope from the ones before, by the polynomial through them.
            own.fill(0.0);
            for &j in NEAR[s] {
                let others = NEAR[s].iter().filter(|l| **l != j);
                let weight: f64 = others.map(|&l| (C[s] - C[l]) / (C[j] - C[l])).product();
                own.iter_mut()
                    .zip(&known[j])
                    .for_each(|(o, k)| *o += weight * k);
            }
            for ((y, base), k) in self.stage.iter_mut().zip(&self.base).zip(&*own) {
                *y = base + h * GAMMA * k;
            }
            let mut before = f64::NAN;
            let mut done = false;
            for iteration in 0..10 {
                self.work.evaluations += 1;
                system
                    .rates(self.t + C[s] * h, &self.stage[..n], &mut self.rates)
                    .map_err(Failed::Rates)?;
                for i in 0..all {
                    self.rates[i] = self.base[i] + h * GAMMA * self.rates[i] - self.stage[i];
                }
                if !self.lu.solve(&mut self.rates[..n]) {
                    return Err(Failed::Stages);
                }
                mend_totals(&mut self.rates, &self.by, n, h * GAMMA);
                let mut size = 0.0;
                for i in 0..n {
                    let scale = self.options.absolute[i]
                        + self.options.relative * self.stage[i].abs().max(self.y[i].abs());
                    size += (self.rates[i] / scale).powi(2);
                }
                let size = (size / n as f64).sqrt();
                self.stage
                    .iter_mut()
                    .zip(&self.rates)
                    .for_each(|(y, d)| *y += d);
                if iteration > 0 {
                    let ratio = size / before;
                    if ratio.is_nan() || ratio >= 0.9 && size > 1e-2 {
                        return Err(Failed::Stages);
                    }
                    speed = ratio / (1.0 - ratio.min(0.9));
                } else if !size.is_finite() {
                    return Err(Failed::Stages);
                }
                // What is left is about this step times the ratio of steps.
                if speed.min(1.0) * size < 1e-3 {
                    done = true;
                    break;
                }
                before = size;
            }
            if !done {
                return Err(Failed::Stages);
            }
            // The matrix is getting old when Newton's method slows down.
            if speed > 0.1 {
                self.by_known = self.by_here;
            }
            for ((k, y), base) in own.iter_mut().zip(&self.stage).zip(&self.base) {
                *k = (y - base) / (h * GAMMA);
            }
        }
        self.verify(system, h)?;
        for i in 0..n {
            self.rates[i] = (0..STAGES).map(|s| h * E[s] * self.k[s][i]).sum();
        }
        self.judge(system)
    }

    /// The same by the plainer method, with derivatives worked out anew wherever the stages have got to.
    fn attempt_plain(
        &mut self,
        system: &mut dyn System,
        h: f64,
    ) -> std::result::Result<f64, Failed> {
        let n = self.n;
        let own = h * PLAIN;
        self.stage.copy_from_slice(&self.y);
        for s in [1, 2] {
            let mut base = self.y.clone();
            if s == 2 {
                let slopes = base.iter_mut().zip(&self.k[1]);
                slopes.for_each(|(b, k)| *b += (h - own) * k);
            }
            let t = self.t + if s == 1 { own } else { h };
            let mut done = false;
            for _ in 0..8 {
                let (stage, mut by) = (
                    std::mem::take(&mut self.stage),
                    std::mem::take(&mut self.by_next),
                );
                let worked = self.differentiate(system, t, &stage, &mut by);
                (self.stage, self.by_next) = (stage, by);
                worked.map_err(Failed::Rates)?;
                self.lu_next.factor(&self.by_next, n, own);
                self.work.evaluations += 1;
                system
                    .rates(t, &self.stage[..n], &mut self.rates)
                    .map_err(Failed::Rates)?;
                let mut left: Vec<f64> = (0..base.len())
                    .map(|i| base[i] + own * self.rates[i] - self.stage[i])
                    .collect();
                if !self.lu_next.solve(&mut left[..n]) {
                    return Err(Failed::Stages);
                }
                mend_totals(&mut left, &self.by_next, n, own);
                let size = self.size(&left[..n]);
                self.stage.iter_mut().zip(&left).for_each(|(y, d)| *y += d);
                if !size.is_finite() {
                    return Err(Failed::Stages);
                }
                if size < 1e-3 {
                    done = true;
                    break;
                }
            }
            if !done {
                return Err(Failed::Stages);
            }
            for ((k, y), base) in self.k[s].iter_mut().zip(&self.stage).zip(&base) {
                *k = (y - base) / own;
            }
        }
        for i in 0..n {
            self.rates[i] = own * (self.k[2][i] - self.k[1][i]);
        }
        let error = self.judge(system)?;
        if error <= 1.0 {
            // In between, the step goes by its own slopes: the one at the start can be that of something long settled.
            self.k.swap(0, 1);
            self.k.swap(2, STAGES - 1);
            self.next_known = true;
        }
        Ok(error)
    }

    /// The size of the error in `rates`, 1 being just allowed, of the variables in `stage`.
    fn judge(&mut self, system: &mut dyn System) -> std::result::Result<f64, Failed> {
        let n = self.n;
        let mut error = self.size(&self.rates[..n]);
        for (e, y) in self.rates[..n].iter_mut().zip(&self.stage) {
            *e = y - *e;
        }
        let below =
            (0..n).any(|i| self.options.positive[i] && self.stage[i] < -self.options.absolute[i]);
        if error <= 1.0 {
            let (mut other, mut own) = (Vec::new(), Vec::new());
            let other_way = system.watched(&self.rates[..n], &mut other);
            system
                .watched(&self.stage[..n], &mut own)
                .map_err(Failed::Rates)?;
            // Where the less exact answer is no state at all, it is too far off.
            error = match other_way {
                Ok(()) => own.iter().zip(&other).fold(error, |worst, (a, b)| {
                    worst.max((a - b).abs() / (WATCHED * self.options.relative * a.abs()))
                }),
                Err(_) => 16.0,
            };
        }
        Ok(if below { error.max(16.0) } else { error })
    }

    /// Whether the slope at the end of the step is the rate there. Newton's method takes the smallness of its steps for
    /// convergence, and derivatives that hold no longer, such as those of a controller that has come to its limit, can
    /// make steps small far from any solution. So where the two differ, the derivatives at the end have to agree that a
    /// small step would mend it.
    fn verify(&mut self, system: &mut dyn System, h: f64) -> std::result::Result<(), Failed> {
        let n = self.n;
        self.next_known = false;
        self.work.evaluations += 1;
        system
            .rates(self.t + h, &self.stage[..n], &mut self.rates)
            .map_err(Failed::Rates)?;
        let mut left: Vec<f64> = (0..self.y.len())
            .map(|i| h * GAMMA * (self.rates[i] - self.k[STAGES - 1][i]))
            .collect();
        if self.size(&left[..n]) < 0.1 {
            return Ok(());
        }
        let (stage, mut by) = (
            std::mem::take(&mut self.stage),
            std::mem::take(&mut self.by_next),
        );
        let done = self.differentiate(system, self.t + h, &stage, &mut by);
        (self.stage, self.by_next) = (stage, by);
        done.map_err(Failed::Rates)?;
        self.lu_next.factor(&self.by_next, n, h * GAMMA);
        if !self.lu_next.solve(&mut left[..n]) || self.size(&left[..n]) >= 0.1 {
            return Err(Failed::Stages);
        }
        // The step that mends it is known now, for the totals too.
        mend_totals(&mut left, &self.by_next, n, h * GAMMA);
        for (i, l) in left.iter().enumerate() {
            self.stage[i] += l;
            self.k[STAGES - 1][i] += l / (h * GAMMA);
        }
        self.next_known = true;
        Ok(())
    }

    /// The size of a change of the variables, 1 being the error allowed.
    fn size(&self, change: &[f64]) -> f64 {
        let square = |(i, d): (usize, &f64)| (d / self.scale(i, self.stage[i])).powi(2);
        let sum: f64 = change.iter().enumerate().map(square).sum();
        (sum / self.n as f64).sqrt()
    }

    /// Work out the derivatives of the rates at `t` and `y`, with `base` and `rates` as scratch.
    fn differentiate(
        &mut self,
        system: &mut dyn System,
        t: f64,
        y: &[f64],
        by: &mut [f64],
    ) -> Result<()> {
        self.work.jacobians += 1;
        let n = self.n;
        if system.jacobian(t, &y[..n], by)? {
            return Ok(());
        }
        by.fill(0.0);
        self.work.evaluations += 1 + self.groups.len();
        system.rates(t, &y[..n], &mut self.base)?;
        let mut shifted = y[..n].to_vec();
        for group in &self.groups {
            for &j in group {
                let size = y[j]
                    .abs()
                    .max(self.options.absolute[j] / self.options.relative);
                // Not the usual root of the rounding error, 1e-8: in a vessel full of liquid that moves the pressure by
                // 20 Pa, past the bend of a valve's flow near no pressure drop, and the matrix comes out useless.
                shifted[j] += SHIFT * size;
            }
            system.rates(t, &shifted, &mut self.rates)?;
            for &j in group {
                let step = shifted[j] - y[j];
                shifted[j] = y[j];
                let mut fill = |i: usize| by[i * n + j] = (self.rates[i] - self.base[i]) / step;
                match &self.reach {
                    Some(reach) => reach[j].iter().for_each(|i| fill(*i)),
                    None => (0..y.len()).for_each(fill),
                }
            }
        }
        Ok(())
    }
}

/// Add to the totals behind the `n` variables of a Newton step what the step of the variables changes in them, for a
/// diagonal of `a`.
fn mend_totals(step: &mut [f64], by: &[f64], n: usize, a: f64) {
    let (step, totals) = step.split_at_mut(n);
    for (total, by) in totals.iter_mut().zip(by[n * n..].chunks_exact(n.max(1))) {
        *total += a * by.iter().zip(&*step).map(|(b, s)| b * s).sum::<f64>();
    }
}

/// Variables that affect no rate in common, together (greedily).
fn groups(n: usize, reach: Option<&[Vec<usize>]>) -> Vec<Vec<usize>> {
    let Some(reach) = reach else {
        return (0..n).map(|j| vec![j]).collect();
    };
    let mut groups: Vec<(Vec<usize>, Vec<usize>)> = Vec::new();
    for (j, rows) in reach.iter().enumerate() {
        match groups
            .iter_mut()
            .find(|(_, taken)| rows.iter().all(|r| !taken.contains(r)))
        {
            Some((group, taken)) => {
                group.push(j);
                taken.extend(rows);
            }
            None => groups.push((vec![j], rows.clone())),
        }
    }
    groups.into_iter().map(|g| g.0).collect()
}

/// `1 − a J` in triangular factors, kept for many right-hand sides.
#[derive(Default)]
struct Lu {
    n: usize,
    m: Vec<f64>,
    pivots: Vec<usize>,
    singular: bool,
}

impl Lu {
    fn factor(&mut self, by: &[f64], n: usize, a: f64) {
        self.n = n;
        self.singular = false;
        self.m.clear();
        self.m.extend(by[..n * n].iter().map(|x| -a * x));
        self.pivots.clear();
        for k in 0..n {
            self.m[k * n + k] += 1.0;
        }
        for k in 0..n {
            let size = |i: usize| self.m[i * n + k].abs();
            let pivot = (k..n).fold(k, |best, i| if size(i) > size(best) { i } else { best });
            self.pivots.push(pivot);
            if pivot != k {
                let (upper, lower) = self.m.split_at_mut(pivot * n);
                upper[k * n..(k + 1) * n].swap_with_slice(&mut lower[..n]);
            }
            let (upper, lower) = self.m.split_at_mut((k + 1) * n);
            let row = &upper[k * n..];
            if row[k] == 0.0 || !row[k].is_finite() {
                self.singular = true;
                return;
            }
            for line in lower.chunks_exact_mut(n) {
                if line[k] != 0.0 {
                    let f = line[k] / row[k];
                    line[k] = f;
                    for (x, u) in line[k + 1..].iter_mut().zip(&row[k + 1..]) {
                        *x -= f * u;
                    }
                }
            }
        }
    }

    /// `b` becomes the answer; `false` when there is none.
    fn solve(&self, b: &mut [f64]) -> bool {
        if self.singular {
            return false;
        }
        let n = self.n;
        for (k, &pivot) in self.pivots.iter().enumerate() {
            b.swap(k, pivot);
        }
        for i in 1..n {
            let (known, rest) = b.split_at_mut(i);
            rest[0] -= dot(&self.m[i * n..i * n + i], known);
        }
        for i in (0..n).rev() {
            let (rest, known) = b.split_at_mut(i + 1);
            let row = &self.m[i * n..(i + 1) * n];
            rest[i] = (rest[i] - dot(&row[i + 1..], known)) / row[i];
        }
        true
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rates as a function, and whatever else a test needs.
    struct Of<F> {
        size: usize,
        f: F,
        reach: Option<Vec<Vec<usize>>>,
        matrix: Option<Vec<f64>>,
        alarm: Option<fn(f64, &[f64]) -> f64>,
        calls: usize,
    }

    fn of<F: FnMut(f64, &[f64], &mut [f64])>(size: usize, f: F) -> Of<F> {
        Of {
            size,
            f,
            reach: None,
            matrix: None,
            alarm: None,
            calls: 0,
        }
    }

    impl<F: FnMut(f64, &[f64], &mut [f64])> System for Of<F> {
        fn size(&self) -> usize {
            self.size
        }
        fn rates(&mut self, t: f64, y: &[f64], dy: &mut [f64]) -> Result<()> {
            self.calls += 1;
            (self.f)(t, y, dy);
            Ok(())
        }
        fn jacobian(&mut self, _t: f64, _y: &[f64], by: &mut [f64]) -> Result<bool> {
            if let Some(matrix) = &self.matrix {
                by.copy_from_slice(matrix);
            }
            Ok(self.matrix.is_some())
        }
        fn reach(&self) -> Option<Vec<Vec<usize>>> {
            self.reach.clone()
        }
        fn alarms(&mut self, t: f64, y: &[f64], out: &mut Vec<f64>) -> Result<()> {
            out.clear();
            out.extend(self.alarm.map(|a| a(t, y)));
            Ok(())
        }
    }

    fn options(size: usize, relative: f64, absolute: f64) -> Options {
        Options {
            relative,
            absolute: vec![absolute; size],
            positive: vec![false; size],
            longest: f64::INFINITY,
            steps: 100_000,
        }
    }

    fn run(system: &mut impl System, y: &[f64], end: f64, options: Options) -> (Vec<f64>, Work) {
        let mut solver = Solver::new(system, 0.0, y, options).unwrap();
        assert_eq!(solver.advance(system, end, |_, _| Ok(())).unwrap(), None);
        assert_eq!(solver.t, end);
        (solver.y, solver.work)
    }

    #[track_caller]
    fn near(got: f64, want: f64, relative: f64) {
        assert!(
            (got - want).abs() <= relative * want.abs(),
            "got {got}, want {want}"
        );
    }

    /// The two classic stiff problems, against `scipy` 1.18.1's Radau at a tolerance of 1e-13.
    #[test]
    fn stiff_problems_match_scipy() {
        for (tolerance, most) in [(1e-4, 100), (1e-6, 200), (1e-9, 1000)] {
            let mut robertson = of(3, |_, y, d| {
                let (a, b, c) = (0.04 * y[0], 1e4 * y[1] * y[2], 3e7 * y[1] * y[1]);
                (d[0], d[1], d[2]) = (b - a, a - b - c, c);
            });
            let start = [1.0, 0.0, 0.0];
            let (y, work) = run(
                &mut robertson,
                &start,
                1e4,
                options(3, tolerance, tolerance * 1e-4),
            );
            near(y[0], 0.10730042853782178, 5.0 * tolerance);
            near(y[1], 4.800166972572499e-07, 5.0 * tolerance);
            near(y.iter().sum(), 1.0, 1e-13);
            assert!(work.steps < most, "{work:?}");

            let mut oscillator = of(2, |_, y, d| {
                (d[0], d[1]) = (y[1], 1000.0 * (1.0 - y[0] * y[0]) * y[1] - y[0]);
            });
            let (y, work) = run(
                &mut oscillator,
                &[2.0, 0.0],
                3000.0,
                options(2, tolerance, tolerance),
            );
            // Every swing passes its error in time on to the next: 2 to 40 times the tolerance in all, measured.
            for (y, want) in y.iter().zip([-1.5106069367458073, 0.001178380000727521]) {
                assert!((y - want).abs() < 50.0 * tolerance, "got {y}, want {want}");
            }
            assert!(work.steps < 4 * most, "{work:?}");
        }
    }

    /// How far off the end is doesn't keep the first steps from being as short as they must.
    #[test]
    fn a_far_end_is_reached_from_a_fast_start() {
        let mut robertson = of(3, |_, y, d| {
            let (a, b, c) = (0.04 * y[0], 1e4 * y[1] * y[2], 3e7 * y[1] * y[1]);
            (d[0], d[1], d[2]) = (b - a, a - b - c, c);
        });
        let (y, work) = run(
            &mut robertson,
            &[1.0, 0.0, 0.0],
            1e11,
            options(3, 1e-6, 1e-10),
        );
        // `scipy` 1.18.1's Radau at 1e-12.
        near(y[0], 2.08334014970e-08, 2e-4);
        near(y[1], 8.33336077033e-14, 2e-4);
        assert!(work.steps < 400, "{work:?}");
    }

    /// With steps of one length, half the length leaves a sixteenth of the error; and at a stiffness of a million
    /// (Prothero and Robinson's problem) the answer stays on the smooth solution.
    #[test]
    fn it_is_of_fourth_order_and_l_stable() {
        let mut errors = Vec::new();
        for h in [0.2, 0.1, 0.05] {
            let mut swing = of(2, |_, y, d| (d[0], d[1]) = (y[1], -y[0]));
            swing.matrix = Some(vec![0.0, 1.0, -1.0, 0.0]);
            let loose = Options {
                longest: h,
                ..options(2, 1e-2, 1e3)
            };
            let (y, _) = run(&mut swing, &[1.0, 0.0], 20.0, loose);
            errors.push((y[0] - 20f64.cos()).hypot(y[1] + 20f64.sin()));
        }
        for pair in errors.windows(2) {
            let order = (pair[0] / pair[1]).log2();
            assert!((3.8..4.3).contains(&order), "{order} of {errors:?}");
        }
        let mut stiff = of(1, |t, y, d| d[0] = -1e6 * (y[0] - t.sin()) + t.cos());
        let (y, work) = run(&mut stiff, &[1.0], 10.0, options(1, 1e-6, 1e-6));
        near(y[0], 10f64.sin(), 1e-7);
        assert!(work.steps < 300, "{work:?}");
    }

    /// Heat spreading along a rod: with what reaches what given, derivatives take 3 evaluations instead of 50, and
    /// the answer is the same.
    #[test]
    fn variables_that_share_nothing_are_shifted_together() {
        let n = 50;
        let rod = |_: f64, y: &[f64], d: &mut [f64]| {
            for i in 0..n {
                let left = if i > 0 { y[i - 1] } else { 0.0 };
                let right = if i + 1 < n { y[i + 1] } else { 0.0 };
                d[i] = 100.0 * (left - 2.0 * y[i] + right) - y[i].powi(3);
            }
        };
        let start: Vec<f64> = (0..n).map(|i| f64::from(i as u8) / 50.0).collect();
        let (mut one, mut all) = (of(n, rod), of(n, rod));
        one.reach = Some(
            (0..n)
                .map(|i| (i.max(1) - 1..(i + 2).min(n)).collect())
                .collect(),
        );
        let (a, work) = run(&mut one, &start, 1.0, options(n, 1e-8, 1e-8));
        let (b, _) = run(&mut all, &start, 1.0, options(n, 1e-8, 1e-8));
        a.iter().zip(&b).for_each(|(a, b)| near(*a, *b, 1e-7));
        assert!(
            one.calls + 45 * work.jacobians < all.calls + 45,
            "{work:?} {}",
            all.calls
        );
    }

    /// A ball thrown up (`g` = 10) is back at a height of zero after exactly one second, and steps land where told.
    #[test]
    fn alarms_are_found_and_ends_are_met() {
        let mut ball = of(2, |_, y, d| (d[0], d[1]) = (y[1], -10.0));
        ball.alarm = Some(|_, y| if y[1] < 0.0 { -y[0] } else { -1.0 });
        let mut solver = Solver::new(&ball, 0.0, &[0.0, 5.0], options(2, 1e-8, 1e-8)).unwrap();
        assert_eq!(solver.advance(&mut ball, 0.3, |_, _| Ok(())).unwrap(), None);
        assert_eq!(solver.t, 0.3);
        near(solver.y[0], 1.05, 1e-12);
        assert_eq!(
            solver.advance(&mut ball, 9.0, |_, _| Ok(())).unwrap(),
            Some(0)
        );
        near(solver.t, 1.0, 1e-11);
        near(solver.y[1], -5.0, 1e-11);
    }

    /// A ball that touches a ceiling just below its highest point is heard, though one step may take it up and down again.
    #[test]
    fn alarms_that_come_and_go_within_a_step_are_found() {
        let mut ball = of(2, |_, y, d| (d[0], d[1]) = (y[1], -10.0));
        ball.alarm = Some(|_, y| y[0] - 1.249_9);
        for end in [0.99, 1.0, 1.7] {
            let mut solver = Solver::new(&ball, 0.0, &[0.0, 5.0], options(2, 1e-8, 1e-8)).unwrap();
            let rang = solver.advance(&mut ball, end, |_, _| Ok(())).unwrap();
            assert_eq!(rang, Some(0));
            near(solver.t, 0.5 - 2e-5f64.sqrt(), 1e-9);
        }
    }

    /// Something that is used up faster and faster the less there is of it ends at nothing, without going below.
    #[test]
    fn nothing_goes_below_zero_or_on_for_ever() {
        let mut decay = of(1, |_, y, d| d[0] = -y[0].max(0.0).sqrt());
        let mut solver = Solver::new(
            &decay,
            0.0,
            &[1.0],
            Options {
                positive: vec![true],
                ..options(1, 1e-6, 1e-6)
            },
        )
        .unwrap();
        let mut least = f64::INFINITY;
        let seen = |_: &mut Of<_>, step: &Step| {
            let mut y = Vec::new();
            step.at(step.to, &mut y);
            least = least.min(y[0]);
            Ok(())
        };
        solver.advance(&mut decay, 5.0, seen).unwrap();
        assert!(
            least >= -1e-6 && solver.y[0] < 1e-4,
            "{least} {}",
            solver.y[0]
        );

        // Blows up at one second: an error that says so, not a number.
        let mut wild = of(1, |_, y, d| d[0] = y[0] * y[0]);
        let mut solver = Solver::new(&wild, 0.0, &[1.0], options(1, 1e-6, 1e-6)).unwrap();
        let error = solver.advance(&mut wild, 2.0, |_, _| Ok(())).unwrap_err();
        assert!(
            error.to_string().starts_with("at 1.0") || error.to_string().starts_with("at 0.9999"),
            "{error}"
        );
        let mut nothing = of(1, |_, _, d| d[0] = f64::NAN);
        let mut solver = Solver::new(&nothing, 0.0, &[1.0], options(1, 1e-6, 1e-6)).unwrap();
        assert!(solver.advance(&mut nothing, 2.0, |_, _| Ok(())).is_err());
        assert!(Solver::new(&nothing, 0.0, &[f64::NAN], options(1, 1e-6, 1e-6)).is_err());
        assert!(Solver::new(&nothing, 0.0, &[1.0], options(1, 0.0, 1e-6)).is_err());
    }
}
