//! The best settings: the least or most of an expression over the results, with settings between bounds and
//! conditions on other results.
//!
//! First a look around: points spread evenly over the whole range (Halton's sequence) and, for up to four settings, its
//! corners, all at the same time. Then
//! sequential quadratic programming from the best few of them, from the file's own settings and from where conditions
//! stop better points, and the best end wins.
//! That finds the best of several valleys more often than one descent does, but it is no proof that there is no better.

use super::sqp::{self, Eval, Function, Minimum};
use super::sweep::{change, place, range_of, split_path};
use crate::expression::{Condition, Relation};
use crate::flowsheet::Amount;
use crate::numeric;
use crate::{Error, Expression, Flowsheet, Path, Result, Solution};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Conditions have to hold to this share of their size.
const HOLDS: f64 = 1e-6;
/// How many descents to start besides the one from the file's settings.
const STARTS: usize = 3;

/// What to make least or most.
#[derive(Debug, Clone)]
pub enum Goal {
    Minimize(Expression),
    Maximize(Expression),
}

impl Goal {
    fn expression(&self) -> &Expression {
        match self {
            Goal::Minimize(e) | Goal::Maximize(e) => e,
        }
    }
}

/// One step of the descent that won.
#[derive(Debug, Clone)]
pub struct Step {
    /// The goal, in SI.
    pub value: f64,
    /// By how much the worst condition was missed, as a share of its size.
    pub missed: f64,
}

#[derive(Debug, Clone)]
pub struct Optimum {
    pub vary: Vec<Path>,
    /// The best settings, and the flowsheet solved with them.
    pub settings: Vec<Amount>,
    pub solution: Solution,
    pub goal: Goal,
    pub value: f64,
    /// Each condition, with what its sides came to.
    pub conditions: Vec<(Condition, [f64; 2])>,
    pub steps: Vec<Step>,
    /// How many times the flowsheet was solved.
    pub solved: usize,
}

/// A setting between bounds, as [`super::Vary::parse`] reads one, without a count: `units.heater.t=80 C..120 C`.
fn between(sheet: &Flowsheet, text: &str) -> Result<(Path, Amount, Amount)> {
    let (path, range) = split_path(text)?;
    let (from, to) = range_of(&path, range)?;
    from.same_unit(&sheet.setting(&path)?, &path)?;
    if from.value >= to.value {
        return Err(Error::input(format!(
            "{path}: from {from} to {to} leaves no room"
        )));
    }
    Ok((path, from, to))
}

/// Find the settings that do best. `vary` are ranges such as `units.heater.t=80 C..120 C`; `progress` is told how many
/// times the flowsheet has been solved.
pub fn optimize(
    sheet: &Flowsheet,
    vary: &[&str],
    goal: Goal,
    conditions: &[Condition],
    progress: &(dyn Fn(usize) + Sync),
) -> Result<Optimum> {
    let ranges: Vec<(Path, Amount, Amount)> = vary
        .iter()
        .map(|text| between(sheet, text))
        .collect::<Result<_>>()?;
    if ranges.is_empty() {
        return Err(Error::input("nothing to vary"));
    }
    for (i, r) in ranges.iter().enumerate() {
        if ranges[..i].iter().any(|other| other.0 == r.0) {
            return Err(Error::input(format!("{} is varied twice", r.0)));
        }
    }
    sheet.check_expression(goal.expression())?;
    for c in conditions {
        sheet.check_expression(&c.left)?;
        sheet.check_expression(&c.right)?;
    }
    let n = ranges.len();
    let settings = |x: &[f64]| -> Vec<Amount> {
        let at = |((_, from, to), x): (&(Path, Amount, Amount), &f64)| {
            from.with(place(from.value, to.value, *x))
        };
        ranges.iter().zip(x).map(at).collect()
    };
    let start = sheet.solve(None, &|_| ());
    let solved = AtomicUsize::new(1);
    let solve = |x: &[f64]| -> Result<Solution> {
        let solution = change(sheet, ranges.iter().map(|r| &r.0).zip(&settings(x)))
            .and_then(|sheet| sheet.solve(start.as_ref().ok(), &|_| ()));
        progress(solved.fetch_add(1, Ordering::Relaxed) + 1);
        solution
    };
    let measure = |solution: &Solution| -> Result<Raw> {
        Ok(Raw {
            value: solution.value(goal.expression())?,
            sides: conditions
                .iter()
                .map(|c| Ok([solution.value(&c.left)?, solution.value(&c.right)?]))
                .collect::<Result<_>>()?,
        })
    };

    // Look around, from the file's own settings first.
    let own = ranges.iter().map(|(path, from, to)| {
        let now = sheet.setting(path)?.value;
        Ok(((now - from.value) / (to.value - from.value)).clamp(0.0, 1.0))
    });
    let mut points: Vec<Vec<f64>> = vec![own.collect::<Result<_>>()?];
    points.extend((1..=(16 * n).min(200)).map(|k| numeric::halton(k, n)));
    // The best is often in a corner, and a search that starts at the wrong side of a hump ends in the wrong one.
    if n <= 4 {
        let corner = |k: usize| {
            (0..n)
                .map(|i| f64::from(u8::from(k >> i & 1 == 1)))
                .collect()
        };
        points.extend((0..1 << n).map(corner));
    }
    let looked: Vec<Result<Raw>> = points
        .par_iter()
        .map(|x| solve(x).and_then(|s| measure(&s)))
        .collect();
    let fine: Vec<&Raw> = looked.iter().flatten().collect();
    if fine.is_empty() {
        let first = looked.into_iter().find_map(Result::err);
        return Err(first.unwrap_or_else(|| Error::input("nothing to vary")));
    }
    // Values are compared with how much they vary over the whole range.
    let spread = |of: &dyn Fn(&Raw) -> f64| {
        let (a, b) = fine
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), r| {
                (a.min(of(r)), b.max(of(r)))
            });
        if b > a { b - a } else { a.abs().max(1.0) }
    };
    let sign = if matches!(goal, Goal::Maximize(_)) {
        -1.0
    } else {
        1.0
    };
    let size = spread(&|r| r.value);
    // Less than recycles are solved to is no change.
    let first = fine[0].value;
    let same = |r: &&Raw| (r.value - first).abs() <= 1e-8 * first.abs();
    if fine.len() > 1 && fine.iter().all(same) {
        return Err(Error::input(format!(
            "{} stays {:.6e} whatever the settings are: vary something that changes it",
            goal.expression(),
            first
        )));
    }
    let sizes: Vec<f64> = (0..conditions.len())
        .map(|c| spread(&|r| r.sides[c][0] - r.sides[c][1]))
        .collect();
    let scaled = |raw: &Raw| {
        let mut c = Vec::new();
        for ((condition, [left, right]), size) in conditions.iter().zip(&raw.sides).zip(&sizes) {
            let over = (left - right) / size;
            if condition.relation != Relation::AtMost {
                c.push(over);
            }
            if condition.relation != Relation::AtLeast {
                c.push(-over);
            }
        }
        Eval {
            f: sign * raw.value / size,
            c,
        }
    };
    let function = |x: &[f64]| Some(scaled(&measure(&solve(x).ok()?).ok()?));

    let mut order: Vec<(usize, Eval)> = looked
        .iter()
        .enumerate()
        .filter_map(|(i, r)| Some((i, scaled(r.as_ref().ok()?))))
        .collect();
    let merit = |e: &Eval| e.f + 10.0 * e.violation();
    order.sort_by(|a, b| merit(&a.1).total_cmp(&merit(&b.1)));
    let function: &Function = &function;
    let starts: Vec<(Vec<f64>, Eval)> = order
        .iter()
        .enumerate()
        .filter(|(rank, (i, _))| *rank < STARTS || *i == 0)
        .map(|(_, (i, at))| (points[*i].clone(), at.clone()))
        .chain(edges(function, &points, &order))
        .collect();
    let ends: Vec<Minimum> = starts
        .into_par_iter()
        .map(|(x, at)| sqp::minimize(function, x, at))
        .collect();
    let best = ends
        .into_iter()
        .min_by(|a, b| {
            let misses = |m: &Minimum| (m.at.violation() - HOLDS).max(0.0);
            misses(a)
                .total_cmp(&misses(b))
                .then(a.at.f.total_cmp(&b.at.f))
        })
        .ok_or_else(|| Error::input("nothing to vary"))?;
    let solution = solve(&best.x)?;
    let raw = measure(&solution)?;
    let end = scaled(&raw);
    if end.violation() > HOLDS {
        let worst = conditions
            .iter()
            .zip(&raw.sides)
            .zip(&sizes)
            .map(|((c, [left, right]), size)| {
                let over = (left - right) / size;
                let missed = match c.relation {
                    Relation::AtMost => over,
                    Relation::AtLeast => -over,
                    Relation::Equal => over.abs(),
                };
                (missed, c, left, right)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, condition, left, right)) = worst else {
            return Err(Error::no_convergence("the optimum", end.violation()));
        };
        return Err(Error::input(format!(
            "no settings found that meet every condition: \"{condition}\" comes closest with {left:.6e} against {right:.6e}"
        )));
    }
    if !best.settled {
        let at: Vec<String> = ranges
            .iter()
            .zip(settings(&best.x))
            .map(|(range, amount)| format!("{} = {amount}", range.0))
            .collect();
        return Err(Error::OutOfRange(format!(
            "the search for the best settings did not come to an end: {:.6e} at {} is the best it saw, and there may be \
             better nearby. That happens along an edge, as max, min and abs make: start there, or vary less",
            raw.value,
            at.join(", ")
        )));
    }
    Ok(Optimum {
        settings: settings(&best.x),
        vary: ranges.into_iter().map(|r| r.0).collect(),
        value: raw.value,
        conditions: conditions.iter().cloned().zip(raw.sides).collect(),
        steps: best
            .steps
            .iter()
            .map(|e| Step {
                value: sign * e.f * size,
                missed: e.violation(),
            })
            .collect(),
        solution,
        goal,
        solved: solved.load(Ordering::Relaxed),
    })
}

/// How often to halve the way from a point that meets the conditions to one that doesn't.
const HALVINGS: usize = 12;

/// Where the conditions are only just met, on the way to points that would do better than the best that meets them. The
/// best is often there, on a strip that points further apart than it is wide have all missed.
fn edges(
    function: &Function,
    points: &[Vec<f64>],
    looked: &[(usize, Eval)],
) -> Vec<(Vec<f64>, Eval)> {
    let (fine, missed): (Vec<_>, Vec<_>) = looked.iter().partition(|(_, e)| e.violation() <= HOLDS);
    let Some(best) = fine.iter().map(|(_, e)| e.f).reduce(f64::min) else {
        return Vec::new();
    };
    let mut missed: Vec<_> = missed.into_iter().filter(|(_, e)| e.f < best).collect();
    missed.sort_by(|a, b| a.1.f.total_cmp(&b.1.f));
    // One way from each point that is fine, and to the nearest.
    let mut ways: Vec<(&(usize, Eval), usize)> = Vec::new();
    for (to, _) in missed {
        let apart = |i: usize| -> f64 {
            let way = points[i].iter().zip(&points[*to]);
            way.map(|(a, b)| (a - b) * (a - b)).sum()
        };
        let from = fine.iter().min_by(|a, b| apart(a.0).total_cmp(&apart(b.0)));
        if let Some(from) = from.filter(|from| ways.iter().all(|(f, _)| f.0 != from.0)) {
            ways.push((from, *to));
        }
    }
    ways.truncate(STARTS);
    ways.into_par_iter()
        .map(|((from, at), to)| {
            let mut edge = (points[*from].clone(), at.clone());
            let mut beyond = points[to].clone();
            for _ in 0..HALVINGS {
                let middle: Vec<f64> = edge
                    .0
                    .iter()
                    .zip(&beyond)
                    .map(|(a, b)| 0.5 * (a + b))
                    .collect();
                match function(&middle).filter(|e| e.violation() <= HOLDS) {
                    Some(e) => edge = (middle, e),
                    None => beyond = middle,
                }
            }
            edge
        })
        .collect()
}

/// The goal and both sides of every condition, as they are.
struct Raw {
    value: f64,
    sides: Vec<[f64; 2]>,
}

impl Optimum {
    pub fn to_json(&self) -> Value {
        let (goal, expression) = match &self.goal {
            Goal::Minimize(e) => ("minimize", e),
            Goal::Maximize(e) => ("maximize", e),
        };
        let settings: Vec<Value> = self
            .vary
            .iter()
            .zip(&self.settings)
            .map(|(path, amount)| json!({"vary": path.to_string(), "value": amount.to_string()}))
            .collect();
        let conditions: Vec<Value> = self
            .conditions
            .iter()
            .map(|(c, [left, right])| json!({"condition": c.to_string(), "left": left, "right": right}))
            .collect();
        let steps: Vec<Value> = self
            .steps
            .iter()
            .map(|s| json!({"value": s.value, "missed": s.missed}))
            .collect();
        json!({
            goal: expression.to_string(),
            "value": self.value,
            "settings": settings,
            "conditions": conditions,
            "steps": steps,
            "solved": self.solved,
            "solution": self.solution.to_json(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A valley floor that is best at 0.7, and a wall that leaves only what is past 0.699 of it: the points looked at are
    /// 0.1 apart.
    #[test]
    fn the_edge_of_a_condition_is_found_between_points() {
        let function = |x: &[f64]| {
            Some(Eval {
                f: (x[0] - 0.7).abs(),
                c: vec![x[0] - 0.699],
            })
        };
        let points: Vec<Vec<f64>> = [0.55, 0.65, 0.95].map(|x| vec![x]).to_vec();
        let looked: Vec<(usize, Eval)> = points
            .iter()
            .map(|x| function(x).unwrap())
            .enumerate()
            .collect();
        let found = edges(&function, &points, &looked);
        assert_eq!(found.len(), 1);
        assert!((found[0].0[0] - 0.699).abs() < 1e-4, "{:?}", found[0]);
    }
}
