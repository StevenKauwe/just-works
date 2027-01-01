//! Sweeps: every combination of some settings, or each setting by itself to see which matters most.

use crate::flowsheet::Amount;
use crate::{Error, Expression, Flowsheet, Path, Result, Solution};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The most rows of one sweep.
const MOST: usize = 1_000_000;

/// A setting and the numbers it takes.
#[derive(Debug, Clone, PartialEq)]
pub struct Vary {
    pub path: Path,
    pub values: Vec<Amount>,
}

impl Vary {
    /// Read `units.drum.temperature=80 C..120 C:9` (nine evenly spaced) or `units.drum.temperature=80 C,95 C,120 C`.
    pub fn parse(text: &str) -> Result<Self> {
        let (path, values) = split_path(text)?;
        let values = match values.rsplit_once(':') {
            None if values.contains("..") => {
                return Err(Error::input(format!(
                    "{path}: say how many values to take from {values}, such as {values}:9"
                )));
            }
            None => values
                .split(',')
                .map(Amount::parse)
                .collect::<Result<_>>()?,
            Some((range, count)) => {
                let (from, to) = range_of(&path, range)?;
                let count: usize = count
                    .trim()
                    .parse()
                    .ok()
                    .filter(|n| (2..=MOST).contains(n))
                    .ok_or_else(|| {
                        Error::input(format!(
                            "{path}: \"{count}\" is not a number of values from 2 to {MOST}"
                        ))
                    })?;
                (0..count)
                    .map(|i| from.with(place(from.value, to.value, i as f64 / (count - 1) as f64)))
                    .collect()
            }
        };
        Ok(Vary { path, values })
    }
}

/// The number a share `u` of the way from `a` to `b`, to twelve digits: 0.6, not 0.6000000000000001.
pub(super) fn place(a: f64, b: f64, u: f64) -> f64 {
    if u <= 0.0 {
        a
    } else if u >= 1.0 {
        b
    } else {
        let exact = a + (b - a) * u;
        format!("{exact:.11e}").parse().unwrap_or(exact)
    }
}

pub(super) fn split_path(text: &str) -> Result<(Path, &str)> {
    let (path, rest) = text
        .split_once('=')
        .ok_or_else(|| Error::input(format!("\"{text}\": write a setting, =, and its values")))?;
    Ok((Path::parse(path)?, rest.trim()))
}

/// Read `80 C..120 C`.
pub(super) fn range_of(path: &Path, text: &str) -> Result<(Amount, Amount)> {
    let (from, to) = text.split_once("..").ok_or_else(|| {
        Error::input(format!(
            "{path}: \"{text}\" is not a range such as 80 C..120 C"
        ))
    })?;
    let (from, to) = (Amount::parse(from)?, Amount::parse(to)?);
    from.same_unit(&to, path)?;
    Ok((from, to))
}

/// One solution's settings and what was asked of it, or why there is none.
#[derive(Debug, Clone)]
pub struct Row {
    /// One for each setting varied.
    pub settings: Vec<Amount>,
    /// One for each expression, in SI.
    pub values: Result<Vec<f64>>,
}

/// How far one setting by itself moves one result.
#[derive(Debug, Clone)]
pub struct Influence {
    /// Which of the settings varied.
    pub setting: usize,
    /// The least and most the result came to.
    pub least: f64,
    pub most: f64,
}

#[derive(Debug, Clone)]
pub struct Sweep {
    pub vary: Vec<Path>,
    pub show: Vec<Expression>,
    /// In the order of the values, the last setting changing fastest.
    pub rows: Vec<Row>,
    /// For each expression, what moves it, the most first. Only from [`one_at_a_time`].
    pub ranking: Vec<Vec<Influence>>,
}

impl Sweep {
    /// How many rows have no solution.
    pub fn failed(&self) -> usize {
        self.rows.iter().filter(|r| r.values.is_err()).count()
    }
}

/// Solve every combination of the settings, on every core. `progress` is told how many rows are done.
pub fn grid(
    sheet: &Flowsheet,
    vary: &[Vary],
    show: &[Expression],
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<Sweep> {
    let count = vary
        .iter()
        .try_fold(1usize, |n, v| n.checked_mul(v.values.len()))
        .filter(|n| *n <= MOST)
        .ok_or_else(|| Error::input(format!("more than {MOST} combinations")))?;
    let rows = (0..count)
        .map(|mut k| {
            let mut row: Vec<Amount> = vary
                .iter()
                .rev()
                .map(|v| {
                    let value = v.values[k % v.values.len()].clone();
                    k /= v.values.len();
                    value
                })
                .collect();
            row.reverse();
            row
        })
        .collect();
    // What a row doesn't change is taken from it. When the file itself has no solution, each does everything itself.
    let start = check(sheet, vary, show)?.solve(None, &|_| ()).ok();
    let rows = solve(sheet, start.as_ref(), vary, show, rows, progress);
    if rows.iter().all(|r| r.values.is_err())
        && let Some(first) = rows.iter().find_map(|r| r.values.as_ref().err())
    {
        return Err(first.clone());
    }
    Ok(Sweep {
        vary: vary.iter().map(|v| v.path.clone()).collect(),
        show: show.to_vec(),
        rows,
        ranking: Vec::new(),
    })
}

/// Change each setting by itself, the others as the file has them, and rank them by how much they move each result.
pub fn one_at_a_time(
    sheet: &Flowsheet,
    vary: &[Vary],
    show: &[Expression],
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<Sweep> {
    let start = check(sheet, vary, show)?.solve(None, &|_| ())?;
    let base: Vec<f64> = show.iter().map(|e| start.value(e)).collect::<Result<_>>()?;
    let given: Vec<Amount> = vary
        .iter()
        .map(|v| sheet.setting(&v.path))
        .collect::<Result<_>>()?;
    let (mut settings, mut which) = (Vec::new(), Vec::new());
    for (i, v) in vary.iter().enumerate() {
        for value in &v.values {
            let mut row = given.clone();
            row[i] = value.clone();
            settings.push(row);
            which.push(i);
        }
    }
    let rows = solve(sheet, Some(&start), vary, show, settings, progress);
    let ranking = base
        .iter()
        .enumerate()
        .map(|(e, base)| {
            let mut all: Vec<Influence> = (0..vary.len())
                .map(|setting| {
                    let mut found = Influence {
                        setting,
                        least: *base,
                        most: *base,
                    };
                    for (row, _) in rows.iter().zip(&which).filter(|(_, w)| **w == setting) {
                        if let Ok(values) = &row.values {
                            found.least = found.least.min(values[e]);
                            found.most = found.most.max(values[e]);
                        }
                    }
                    // Less than recycles are solved to is no influence.
                    if found.most - found.least < 1e-7 * found.most.abs().max(found.least.abs()) {
                        (found.least, found.most) = (*base, *base);
                    }
                    found
                })
                .collect();
            all.sort_by(|a, b| (b.most - b.least).total_cmp(&(a.most - a.least)));
            all
        })
        .collect();
    Ok(Sweep {
        vary: vary.iter().map(|v| v.path.clone()).collect(),
        show: show.to_vec(),
        rows,
        ranking,
    })
}

/// Mistakes in what is asked are found before anything is solved.
fn check<'a>(sheet: &'a Flowsheet, vary: &[Vary], show: &[Expression]) -> Result<&'a Flowsheet> {
    if vary.is_empty() || show.is_empty() {
        return Err(Error::input(
            "a sweep needs a setting to vary and a result to show",
        ));
    }
    for (i, v) in vary.iter().enumerate() {
        if vary[..i].iter().any(|other| other.path == v.path) {
            return Err(Error::input(format!("{} is varied twice", v.path)));
        }
        sheet.setting(&v.path)?;
        sheet.check_free(&v.path)?;
    }
    show.iter().try_for_each(|e| sheet.check_expression(e))?;
    Ok(sheet)
}

fn solve(
    sheet: &Flowsheet,
    start: Option<&Solution>,
    vary: &[Vary],
    show: &[Expression],
    settings: Vec<Vec<Amount>>,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Vec<Row> {
    let (count, done) = (settings.len(), AtomicUsize::new(0));
    settings
        .into_par_iter()
        .map(|settings| {
            // From the same solution every time, not from its neighbour: then it can't matter which thread gets to it
            // first.
            let values = change(sheet, vary.iter().map(|v| &v.path).zip(&settings))
                .and_then(|sheet| sheet.solve(start, &|_| ()))
                .and_then(|solution| show.iter().map(|e| solution.value(e)).collect());
            progress(done.fetch_add(1, Ordering::Relaxed) + 1, count);
            Row { settings, values }
        })
        .collect()
}

pub(super) fn change<'a>(
    sheet: &Flowsheet,
    settings: impl Iterator<Item = (&'a Path, &'a Amount)>,
) -> Result<Flowsheet> {
    let mut sheet = sheet.clone();
    for (path, amount) in settings {
        sheet = sheet.with_setting(path, amount)?;
    }
    Ok(sheet)
}

impl Sweep {
    pub fn to_json(&self) -> Value {
        let rows: Vec<Value> = self
            .rows
            .iter()
            .map(|row| {
                let settings: Vec<String> = row.settings.iter().map(Amount::to_string).collect();
                match &row.values {
                    Ok(values) => json!({"settings": settings, "values": values}),
                    Err(e) => json!({"settings": settings, "error": e.to_string()}),
                }
            })
            .collect();
        let vary: Vec<String> = self.vary.iter().map(Path::to_string).collect();
        let ranking: Vec<Value> = self
            .show
            .iter()
            .zip(&self.ranking)
            .map(|(show, by)| {
                let by: Vec<Value> = by
                    .iter()
                    .map(|i| json!({"vary": vary[i.setting], "least": i.least, "most": i.most, "swing": i.most - i.least}))
                    .collect();
                json!({"show": show.to_string(), "by": by})
            })
            .collect();
        let show: Vec<String> = self.show.iter().map(Expression::to_string).collect();
        let mut out = json!({"vary": vary, "show": show, "rows": rows, "failed": self.failed()});
        if !ranking.is_empty() {
            out["ranking"] = ranking.into();
        }
        out
    }
}
