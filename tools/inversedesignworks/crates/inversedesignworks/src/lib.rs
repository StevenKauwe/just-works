//! inversedesignworks: a workbook-driven decision engine. A table of past records names inputs (with the values each may
//! take and rules tying them together) and outcomes; TabICL learns the outcomes from the records, and an
//! evolutionary search breeds new, valid input rows whose predicted outcomes best meet the goals. No network,
//! clocks or made-up scores: every prediction comes from the fitted model.
pub mod book;
pub mod constraints;
pub mod formula;
mod oracle;
pub use book::Book;
pub use constraints::{Collection, Domain, Presence, Request, evolve_result, sample_result};
pub use formula::compile_formula;
pub use jw_device::{Choice, Ran};
pub use oracle::{CARD_ROWS, Oracle};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Role {
    Input,
    Output,
    Merit,
    Id,
    Ignore,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Kind {
    Number,
    Category,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum BandMode {
    AtMost,
    Between,
    Outside,
    AtLeast,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Band {
    pub mode: BandMode,
    pub lo: f64,
    pub hi: f64,
}
/// A goal for a number: at most `hi`, at least `lo`, between them or outside them. A one-sided goal reads only its
/// own bound; a two-sided one takes the two bounds in either order.
impl Band {
    /// The chance of meeting the goal, given `p(a, b)`, the chance of a value in [a, b].
    pub fn hit(&self, p: impl Fn(f64, f64) -> Result<f64, String>) -> Result<f64, String> {
        let both = self.lo.is_finite() && self.hi.is_finite();
        let (lo, hi) = (self.lo.min(self.hi), self.lo.max(self.hi));
        match self.mode {
            BandMode::AtMost if self.hi.is_finite() => p(-1e12, self.hi),
            BandMode::AtLeast if self.lo.is_finite() => p(self.lo, 1e12),
            BandMode::Outside if both => Ok(1. - p(lo, hi)?),
            BandMode::Between if both => p(lo, hi),
            _ => Err("Nonfinite goal".into()),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dataset {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Lookup {
    pub table: Dataset,
    pub key: usize,
    pub fields: Vec<usize>,
    pub alias: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub role: Role,
    pub kind: Kind,
    /// For an input: the values a new row may take.
    pub domain: Domain,
    /// For a numeric outcome or a merit: the band to land in.
    #[serde(default)]
    pub goal: Option<Band>,
    /// For a categorical outcome: the class to predict.
    #[serde(default)]
    pub desired_class: Option<String>,
    /// For a merit: its formula over the numeric inputs and outcomes (see [`formula`]).
    #[serde(default)]
    pub formula: String,
    /// For an input: a table whose fields the model sees in place of the key this column holds.
    #[serde(default)]
    pub lookup: Option<Lookup>,
}
impl Dataset {
    pub fn infer_columns(&self) -> Vec<Column> {
        self.headers
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let vals: Vec<_> = self
                    .rows
                    .iter()
                    .map(|r| r.get(i).map(String::as_str).unwrap_or(""))
                    .collect();
                let nums: Option<Vec<f64>> = vals
                    .iter()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.parse::<f64>().ok().filter(|v| v.is_finite()))
                    .collect();
                let numeric = nums.is_some();
                let ranges = nums.map(|v| {
                    vec![[
                        v.iter().copied().reduce(f64::min).unwrap_or(0.),
                        v.iter().copied().reduce(f64::max).unwrap_or(1.),
                    ]]
                });
                Column {
                    name: name.clone(),
                    role: if name.trim().is_empty() {
                        Role::Ignore
                    } else {
                        Role::Input
                    },
                    kind: if numeric {
                        Kind::Number
                    } else {
                        Kind::Category
                    },
                    domain: Domain {
                        ranges,
                        classes: (!numeric).then(|| {
                            vals.iter()
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string())
                                .collect::<BTreeSet<_>>()
                                .into_iter()
                                .collect()
                        }),
                        presence: if vals.iter().any(|s| s.trim().is_empty()) {
                            Presence::Optional
                        } else {
                            Presence::Required
                        },
                    },
                    goal: None,
                    desired_class: None,
                    formula: String::new(),
                    lookup: None,
                }
            })
            .collect()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Aggregate {
    Mean,
    Product,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct TournamentConfig {
    pub population: usize,
    pub generations: usize,
    pub restarts: usize,
    pub elite: f64,
    pub reap: f64,
    pub seed: u32,
    pub aggregate: Aggregate,
}
impl Default for TournamentConfig {
    fn default() -> Self {
        Self {
            population: 48,
            generations: 10,
            restarts: 1,
            elite: 0.25,
            reap: 0.5,
            seed: 7,
            aggregate: Aggregate::Mean,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkRequest {
    pub dataset: Dataset,
    pub columns: Vec<Column>,
    pub collections: Vec<Collection>,
    pub tournament: TournamentConfig,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Prediction {
    Numeric {
        mean: f64,
        median: f64,
        q05: f64,
        q95: f64,
    },
    Categorical {
        labels: Vec<String>,
        proba: Vec<f64>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Candidate {
    pub row: Vec<String>,
    pub predictions: BTreeMap<String, Prediction>,
    pub merits: BTreeMap<String, Option<f64>>,
    pub hit: Option<f64>,
    pub reaped: Option<String>,
    pub generation: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Generation {
    /// Counted from 1 across every restart.
    pub generation: usize,
    /// The best chance of meeting the goals so far (the archive's best).
    pub best: Option<f64>,
    /// The median chance among this generation's survivors.
    pub median: Option<f64>,
    /// This generation's survivors and the rows it dropped.
    pub alive: usize,
    pub reaped: usize,
    /// Rows judged so far, in all generations.
    pub judged: usize,
    /// This generation's best few survivors, best first.
    pub champions: Vec<Candidate>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WorkResult {
    pub archive: Vec<Candidate>,
    pub history: Vec<Generation>,
    pub judged: usize,
    pub reaped: usize,
}
impl WorkRequest {
    pub fn constraint_request(&self) -> Request {
        Request {
            domains: self
                .columns
                .iter()
                .filter(|c| c.role == Role::Input)
                .map(|c| c.domain.clone())
                .collect(),
            collections: self.collections.clone(),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.dataset.headers.len() != self.columns.len()
            || self.columns.len() > 64
            || self.dataset.rows.len() > 5000
        {
            return Err(
                "Table/configuration width mismatch or table exceeds 5,000 rows / 64 columns"
                    .into(),
            );
        }
        let mut names = BTreeSet::new();
        for (h, c) in self.dataset.headers.iter().zip(&self.columns) {
            if h != &c.name {
                return Err("Column names must match the table".into());
            }
            if c.role != Role::Ignore && !names.insert(&c.name) {
                return Err("Column names must be unique".into());
            }
        }
        let t = &self.tournament;
        if !(1..=256).contains(&t.population)
            || !(1..=60).contains(&t.generations)
            || !(1..=6).contains(&t.restarts)
            || !t.reap.is_finite()
            || !(0.0..1.).contains(&t.reap)
            || !t.elite.is_finite()
            || !(0.0..=1.).contains(&t.elite)
        {
            return Err("Invalid tournament settings".into());
        }
        if !self.columns.iter().any(|c| c.role == Role::Output) {
            return Err("Choose an outcome".into());
        }
        // Only these goals are scored: a band on a numeric outcome or on a merit, a class for a categorical outcome.
        let scored = |c: &&Column| match (&c.role, &c.kind) {
            (Role::Output, Kind::Number) | (Role::Merit, _) => c.goal.is_some(),
            (Role::Output, Kind::Category) => c.desired_class.is_some(),
            _ => false,
        };
        if !self.columns.iter().any(|c| scored(&c)) {
            return Err(
                "Set a goal: a band for a numeric outcome or a merit, or a class for a categorical outcome"
                    .into(),
            );
        }
        for c in self.columns.iter().filter(scored) {
            if let Some(b) = &c.goal {
                b.hit(|_, _| Ok(0.))
                    .map_err(|e| format!("{}: {e}", c.name))?;
            }
        }
        self.merit_formulas()?;
        Ok(())
    }
    /// Each merit column's formula, compiled against the numeric inputs and outcomes.
    pub fn merit_formulas(&self) -> Result<BTreeMap<String, formula::Expr>, String> {
        let numeric: Vec<_> = self
            .columns
            .iter()
            .filter(|c| c.kind == Kind::Number && matches!(c.role, Role::Input | Role::Output))
            .map(|c| c.name.clone())
            .collect();
        self.columns
            .iter()
            .filter(|c| c.role == Role::Merit)
            .map(|c| {
                compile_formula(&c.formula, &numeric)
                    .map(|f| (c.name.clone(), f))
                    .map_err(|e| format!("{}: {e}", c.name))
            })
            .collect()
    }
}
pub fn score_candidates(
    req: &WorkRequest,
    rows: Vec<Vec<String>>,
    predictions: BTreeMap<String, Vec<Prediction>>,
    generation: usize,
) -> Result<Vec<Candidate>, String> {
    let inputs: Vec<_> = req
        .columns
        .iter()
        .filter(|c| c.role == Role::Input)
        .collect();
    let formulas = req.merit_formulas()?;
    rows.into_iter()
        .enumerate()
        .map(|(i, row)| {
            // What merit formulas see: each input and each numeric outcome's median, missing where empty.
            let mut values: BTreeMap<&str, Option<f64>> = BTreeMap::new();
            for (c, v) in inputs.iter().zip(&row) {
                values.insert(&c.name, v.trim().parse::<f64>().ok());
            }
            let mut preds = BTreeMap::new();
            let mut hits = vec![];
            let mut reaped = None;
            for c in req.columns.iter().filter(|c| c.role == Role::Output) {
                let p = predictions
                    .get(&c.name)
                    .and_then(|p| p.get(i))
                    .ok_or_else(|| format!("Missing prediction for {}", c.name))?
                    .clone();
                match &p {
                    Prediction::Numeric {
                        median, q05, q95, ..
                    } => {
                        values.insert(&c.name, Some(*median));
                        if let Some(b) = &c.goal {
                            match b.hit(|a, z| {
                                constraints::interval_probability(*q05, *median, *q95, a, z)
                            }) {
                                Ok(p) => hits.push(p),
                                Err(_) => reaped = Some("degenerate prediction band".into()),
                            }
                        }
                    }
                    Prediction::Categorical { labels, proba } => {
                        if let Some(want) = &c.desired_class {
                            hits.push(
                                labels
                                    .iter()
                                    .position(|x| x == want)
                                    .map(|j| proba[j])
                                    .unwrap_or(0.),
                            );
                        }
                    }
                }
                preds.insert(c.name.clone(), p);
            }
            let mut merits = BTreeMap::new();
            for c in req.columns.iter().filter(|c| c.role == Role::Merit) {
                let value = formulas[&c.name]
                    .eval(&|name| values.get(name).copied().flatten())
                    .ok()
                    .flatten();
                if let Some(b) = &c.goal {
                    hits.push(match value {
                        Some(v) => b.hit(|lo, hi| Ok(if v >= lo && v <= hi { 1. } else { 0. }))?,
                        None => 0.,
                    });
                }
                merits.insert(c.name.clone(), value);
            }
            let hit = if hits.is_empty() {
                reaped = Some("no goals set".into());
                None
            } else if hits
                .iter()
                .any(|v| !v.is_finite() || !(0.0..=1.).contains(v))
            {
                reaped = Some("invalid probability".into());
                None
            } else {
                Some(match req.tournament.aggregate {
                    Aggregate::Mean => hits.iter().sum::<f64>() / hits.len() as f64,
                    Aggregate::Product => hits.iter().product(),
                })
            };
            Ok(Candidate {
                row,
                predictions: preds,
                merits,
                hit,
                reaped,
                generation,
            })
        })
        .collect()
}
/// Each callback is a completed generation. The caller owns cancellation/thread scheduling.
pub async fn run(
    req: &WorkRequest,
    regressor_weights: Option<Vec<u8>>,
    classifier_weights: Option<Vec<u8>>,
    device: Choice,
    mut progress: impl FnMut(&Generation),
) -> Result<(WorkResult, Ran), String> {
    run_cancellable(
        req,
        regressor_weights,
        classifier_weights,
        device,
        &mut progress,
        || false,
    )
    .await
}
pub async fn run_cancellable(
    req: &WorkRequest,
    regressor_weights: Option<Vec<u8>>,
    classifier_weights: Option<Vec<u8>>,
    device: Choice,
    progress: impl FnMut(&Generation),
    cancelled: impl Fn() -> bool,
) -> Result<(WorkResult, Ran), String> {
    req.validate()?;
    if cancelled() {
        return Err("Tournament cancelled".into());
    }
    let mut oracle = Oracle::new(regressor_weights, classifier_weights);
    oracle.fit(req, device, &cancelled).await?;
    let result = tournament(req, &mut oracle, progress, cancelled).await?;
    Ok((result, oracle.device()))
}
/// The tournament alone, with an oracle already fitted to the request's records: sample, predict, score and
/// breed for the plan's generations.
pub async fn tournament(
    req: &WorkRequest,
    oracle: &mut Oracle,
    mut progress: impl FnMut(&Generation),
    cancelled: impl Fn() -> bool,
) -> Result<WorkResult, String> {
    req.validate()?;
    let constraints = req.constraint_request();
    let t = &req.tournament;
    let mut result = WorkResult::default();
    for restart in 0..t.restarts {
        let mut parents = vec![];
        for g in 0..t.generations {
            if cancelled() {
                return Err("Tournament cancelled".into());
            }
            let seed = t
                .seed
                .wrapping_mul(7919)
                .wrapping_add(restart as u32 * 1009)
                .wrapping_add(g as u32 * 31);
            let rows = if parents.is_empty() {
                sample_result(&constraints, t.population, seed)?.rows
            } else {
                evolve_result(&constraints, &parents, t.population, seed)?.rows
            };
            let preds = oracle.predict(req, &rows).await?;
            let scored = score_candidates(req, rows, preds, result.history.len() + 1)?;
            advance(&mut result, scored, t, &mut parents);
            if let Some(generation) = result.history.last() {
                progress(generation);
            }
        }
    }
    Ok(result)
}
fn advance(
    result: &mut WorkResult,
    scored: Vec<Candidate>,
    t: &TournamentConfig,
    parents: &mut Vec<Vec<String>>,
) {
    let total = scored.len();
    let mut ranked: Vec<_> = scored.into_iter().filter(|s| s.reaped.is_none()).collect();
    ranked.sort_by(|a, b| {
        b.hit
            .partial_cmp(&a.hit)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let keep = ((ranked.len() as f64 * (1. - t.reap)).ceil() as usize)
        .max(1)
        .min(ranked.len());
    ranked.truncate(keep);
    result.judged += total;
    result.reaped += total - keep;
    let mut seen: BTreeSet<_> = result.archive.iter().map(|c| c.row.clone()).collect();
    for c in &ranked {
        if seen.insert(c.row.clone()) {
            result.archive.push(c.clone());
        }
    }
    result.archive.sort_by(|a, b| {
        b.hit
            .partial_cmp(&a.hit)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    result.archive.truncate(60);
    let mut unique = BTreeSet::new();
    *parents = ranked
        .iter()
        .filter(|c| unique.insert(c.row.clone()))
        .take((t.population as f64 * t.elite).round().max(2.) as usize)
        .map(|c| c.row.clone())
        .collect();
    result.history.push(Generation {
        generation: result.history.len() + 1,
        best: result.archive.first().and_then(|c| c.hit),
        median: ranked.get(ranked.len() / 2).and_then(|c| c.hit),
        alive: keep,
        reaped: total - keep,
        judged: result.judged,
        champions: ranked.iter().take(6).cloned().collect(),
    });
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    #[test]
    fn one_sided_goals_read_only_their_own_bound() {
        let inside = |lo: f64, hi: f64| Ok(if (lo..=hi).contains(&5.) { 1. } else { 0. });
        let band = |mode, lo, hi| Band { mode, lo, hi };
        // at least 3 (the unused upper bound is left at a smaller default)
        assert_eq!(band(BandMode::AtLeast, 3., 0.).hit(inside), Ok(1.));
        assert_eq!(band(BandMode::AtMost, 9., 4.).hit(inside), Ok(0.));
        assert_eq!(band(BandMode::AtMost, f64::NAN, 6.).hit(inside), Ok(1.));
        assert_eq!(band(BandMode::Between, 6., 4.).hit(inside), Ok(1.));
        assert_eq!(band(BandMode::Outside, 6., 4.).hit(inside), Ok(0.));
        assert!(band(BandMode::Between, f64::NAN, 4.).hit(inside).is_err());
    }
    #[test]
    fn validation_wants_a_goal_that_is_scored() {
        let dataset = Dataset {
            headers: vec!["x".into(), "y".into(), "m".into()],
            rows: (0..12)
                .map(|i| vec![i.to_string(), (i * 2).to_string(), String::new()])
                .collect(),
        };
        let mut req = WorkRequest {
            columns: dataset.infer_columns(),
            dataset,
            collections: vec![],
            tournament: TournamentConfig::default(),
        };
        req.columns[1].role = Role::Output;
        // a class on a numeric outcome is never scored, so every row would be reaped
        req.columns[1].desired_class = Some("A".into());
        assert!(req.validate().unwrap_err().starts_with("Set a goal"));
        req.columns[2].role = Role::Merit;
        req.columns[2].formula = "[y] - [nope]".into();
        req.columns[2].goal = Some(Band {
            mode: BandMode::AtMost,
            lo: 0.,
            hi: f64::NAN,
        });
        assert!(req.validate().unwrap_err().starts_with("m: Nonfinite"));
        req.columns[2].goal = Some(Band {
            mode: BandMode::AtMost,
            lo: 0.,
            hi: 3.,
        });
        assert!(req.validate().unwrap_err().starts_with("m: Unknown"));
        req.columns[2].formula = "[y] - [x]".into();
        assert_eq!(req.validate(), Ok(()));
    }
    fn classifier_request() -> (WorkRequest, Vec<u8>) {
        let dataset = Dataset {
            headers: vec!["x".into(), "y".into(), "class".into()],
            rows: (0..12)
                .map(|i| {
                    vec![
                        (i as f64 / 11.).to_string(),
                        (i % 3).to_string(),
                        if i % 2 == 0 { "A" } else { "B" }.into(),
                    ]
                })
                .collect(),
        };
        let mut columns = dataset.infer_columns();
        columns[2].role = Role::Output;
        columns[2].desired_class = Some("A".into());
        let request = WorkRequest {
            dataset,
            columns,
            collections: vec![],
            tournament: TournamentConfig {
                population: 4,
                generations: 1,
                ..Default::default()
            },
        };
        let weights =
            include_bytes!("../../../../priorworks/crates/priorworks/tests/data/tiny-clf.ckpt")
                .to_vec();
        (request, weights)
    }
    #[test]
    fn auto_runs_a_small_tournament_on_the_cpu() {
        let (req, weights) = classifier_request();
        assert!(req.dataset.rows.len() < CARD_ROWS);
        let (_, ran) =
            priorworks::wait::block_on(run(&req, None, Some(weights), Choice::Auto, |_| {}))
                .unwrap();
        assert!(
            matches!(ran,Ran::Cpu{why,..} if why==format!("fewer than {CARD_ROWS} records: the CPU finishes the tournament before the GPU is ready"))
        );
    }
    #[test]
    fn real_classifier_tiny_checkpoint_runs_a_tournament() {
        let (request, weights) = classifier_request();
        let (result, _) =
            priorworks::wait::block_on(run(&request, None, Some(weights), Choice::Cpu, |_| {}))
                .unwrap();
        assert_eq!(result.judged, 4);
        assert!(!result.archive.is_empty());
        assert!(result.archive.iter().all(|c| {
            c.hit
                .is_some_and(|p| p.is_finite() && (0.0..=1.).contains(&p))
        }));
    }
}
