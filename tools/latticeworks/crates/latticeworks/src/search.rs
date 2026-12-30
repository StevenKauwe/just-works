use crate::{
    check,
    lp::{self, Certificate, Row, Simplex},
    *,
};
use std::collections::{BTreeMap, BTreeSet};

/// Polling and callbacks run on the solving thread. Return true to interrupt.
pub trait Observer {
    fn cancelled(&mut self) -> bool {
        false
    }
    fn progress(&mut self, _tier: usize, _stats: &Stats) {}
    fn solution(&mut self, _tier: usize, _values: &[i64], _objectives: &[i64]) {}
}
impl Observer for () {}

struct Run<'a> {
    limits: Limits,
    stats: Stats,
    observer: &'a mut dyn Observer,
    start: f64,
    tier: usize,
    stopped: bool,
}

#[cfg(not(target_arch = "wasm32"))]
fn now() -> f64 {
    use std::{sync::OnceLock, time::Instant};
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.
}
#[cfg(target_arch = "wasm32")]
fn now() -> f64 {
    js_sys::Date::now()
}

impl Run<'_> {
    fn poll(&mut self) -> bool {
        self.stopped |= self.observer.cancelled()
            || self
                .limits
                .time_ms
                .is_some_and(|ms| now() - self.start >= ms as f64);
        self.stopped
    }
    fn node(&mut self) -> bool {
        self.stopped |= self
            .limits
            .max_nodes
            .is_some_and(|max| self.stats.nodes >= max);
        if self.poll() {
            return false;
        }
        self.stats.nodes += 1;
        if self.stats.nodes % 256 == 1 {
            self.observer.progress(self.tier, &self.stats)
        }
        true
    }
    fn relax(&mut self, lp: &mut Simplex, vars: &[Domain], rows: &[Row]) -> Option<Certificate> {
        let mut stats = self.stats;
        let status = lp.optimize(vars, rows, &mut stats, || self.poll());
        self.stats = stats;
        if status == lp::Status::Optimal
            && let Some(cert) = lp.certify(rows)
        {
            return Some(cert);
        }
        self.stats.lp_fallbacks += 1;
        None
    }
}

pub fn solve(model: &Model, limits: Limits) -> Result<Solution, String> {
    solve_with(model, limits, &mut ())
}
pub fn solve_with(
    model: &Model,
    limits: Limits,
    observer: &mut dyn Observer,
) -> Result<Solution, String> {
    solve_hinted(model, limits, None, observer)
}

/// Solve using an optional variable-indexed hint. Only a checked, complete
/// assignment is an incumbent. Partial or infeasible hints guide a bounded
/// first attempt and branch order; the exact search never fixes them.
pub fn solve_hinted(
    model: &Model,
    limits: Limits,
    hint: Option<&Hint>,
    observer: &mut dyn Observer,
) -> Result<Solution, String> {
    if limits.threads == Some(0) {
        return Err("worker count must be positive".into());
    }
    let mut run = Run {
        limits,
        stats: Stats {
            workers: 1,
            ..Stats::default()
        },
        observer,
        start: now(),
        tier: 0,
        stopped: false,
    };
    model.validate()?;
    let mut solution = optimize(model, &mut run, hint, false)?;
    if solution.status == Status::Infeasible {
        // Deletion gives an inclusion-minimal set, relative to all unnamed
        // constraints and assumptions. Remove repeated names as a group.
        let mut sub = model.clone();
        sub.minimize.clear();
        let names: BTreeSet<_> = sub
            .constraints
            .iter()
            .filter_map(|c| c.name.clone())
            .collect();
        solution.core_minimal = true;
        // The current submodel is always proved infeasible. Only drop a
        // group once its removal is proved safe, even if a probe times out.
        let mut remaining = names.clone();
        for name in names {
            if run.poll() {
                solution.core_minimal = false;
                break;
            }
            let mut trial = sub.clone();
            trial.constraints.retain(|c| c.name.as_ref() != Some(&name));
            match optimize(&trial, &mut run, None, true)?.status {
                Status::Infeasible => {
                    sub = trial;
                    remaining.remove(&name);
                }
                Status::Unknown => {
                    solution.core_minimal = false;
                    break;
                }
                _ => {}
            }
        }
        solution.core = remaining.into_iter().collect();
    }
    if let (Some(input), Some(report), Some(values)) = (hint, &mut solution.hint, &solution.values)
    {
        report.kept = Some(
            input
                .values
                .iter()
                .zip(values)
                .filter(|(given, x)| **given == Some(**x))
                .count(),
        );
    }
    solution.stats = run.stats;
    Ok(solution)
}

fn row(terms: impl IntoIterator<Item = (Var, i128)>, lo: i128, hi: i128) -> Row {
    let mut map = BTreeMap::new();
    for (v, c) in terms {
        *map.entry(v).or_insert(0) += c;
    }
    Row {
        terms: map.into_iter().filter(|&(_, c)| c != 0).collect(),
        lo,
        hi,
    }
}
fn linear(kind: &Kind) -> Option<Row> {
    match kind {
        Kind::AtMostOne(vs) | Kind::ExactlyOne(vs) => {
            let lo = i128::from(matches!(kind, Kind::ExactlyOne(_)));
            let terms = vs.iter().map(|&v| (v, 1));
            if vs.windows(2).all(|w| w[0] < w[1]) {
                Some(Row {
                    terms: terms.collect(),
                    lo,
                    hi: 1,
                })
            } else {
                Some(row(terms, lo, 1))
            }
        }
        Kind::Linear { terms, lo, hi } => Some(row(
            terms.iter().map(|&(v, c)| (v, c as i128)),
            *lo as i128,
            *hi as i128,
        )),
        Kind::Clause(ls) => {
            let neg = ls.iter().filter(|l| !l.positive).count() as i128;
            Some(row(
                ls.iter().map(|l| (l.var, if l.positive { 1 } else { -1 })),
                1 - neg,
                ls.len() as i128 - neg,
            ))
        }
        Kind::Implies(a, b) => linear(&Kind::Clause(vec![
            Lit {
                positive: !a.positive,
                ..*a
            },
            *b,
        ])),
        _ => None,
    }
}

struct Problem<'a> {
    vars: Vec<Domain>,
    rows: Vec<Row>,
    other: Vec<(&'a Constraint, Option<Row>)>,
}
impl<'a> Problem<'a> {
    fn new(m: &'a Model) -> Self {
        let mut p = Self {
            vars: m.vars.clone(),
            rows: vec![],
            other: vec![],
        };
        for &l in &m.assumptions {
            let value = i128::from(l.positive);
            p.rows.push(row([(l.var, 1)], value, value));
        }
        for c in &m.constraints {
            match linear(&c.kind) {
                Some(r) if r.terms.is_empty() && r.lo <= 0 && 0 <= r.hi => {}
                Some(r) if c.enforce.is_empty() => p.rows.push(r),
                r => p.other.push((c, r)),
            }
        }
        p
    }
    fn fix_tier(
        &mut self,
        cost: &[i128],
        value: i64,
        cert: Option<Certificate>,
        stats: &mut Stats,
    ) {
        // With zero dual slack, every nonzero price forces its cheapest
        // endpoint. These sparse equalities imply the dense tier equation.
        if let Some(c) = cert {
            for (v, d) in self.vars.iter_mut().enumerate() {
                if c.restrict(v, d, value) {
                    stats.fixings += 1
                }
            }
            for (i, row) in self.rows.iter_mut().enumerate() {
                let (lo, hi) = row.range(&self.vars);
                let mut b = Domain {
                    lo: lo.max(row.lo) as i64,
                    hi: hi.min(row.hi) as i64,
                };
                if c.restrict(self.vars.len() + i, &mut b, value) {
                    row.lo = b.lo as i128;
                    row.hi = b.hi as i128;
                    stats.cuts += 1;
                }
            }
            // Eliminate constants before the next LP. A formerly dense row
            // may now be redundant or a singleton.
            self.rows.retain_mut(|row| {
                let mut offset = 0;
                row.terms.retain(|&(v, a)| {
                    let d = self.vars[v];
                    if d.lo != d.hi {
                        return true;
                    }
                    offset += a * d.lo as i128;
                    false
                });
                row.lo -= offset;
                row.hi -= offset;
                let (lo, hi) = row.range(&self.vars);
                lo < row.lo || hi > row.hi
            });
            if c.tight(value) {
                return;
            }
        }
        self.rows.push(row(
            cost.iter().copied().enumerate(),
            value as i128,
            value as i128,
        ));
    }
}

// A coupled relaxation can consume the entire budget before producing
// an integral point. For Boolean packing, try a maximal set first. Favor
// variables that occupy fewer rows. The model checker has the final say.
fn packing_start(m: &Model, cost: &[i128]) -> Option<(Vec<i64>, Vec<i64>)> {
    if !m.assumptions.is_empty()
        || m.vars.iter().any(|d| *d != Domain::BOOL)
        || m.constraints
            .iter()
            .any(|c| !c.enforce.is_empty() || !matches!(c.kind, Kind::AtMostOne(_)))
    {
        return None;
    }
    let mut uses = vec![vec![]; m.vars.len()];
    for (i, c) in m.constraints.iter().enumerate() {
        let Kind::AtMostOne(vs) = &c.kind else {
            return None;
        };
        for &v in vs {
            uses[v].push(i);
        }
    }
    let mut taken = vec![false; m.constraints.len()];
    let mut x = vec![0; m.vars.len()];
    let mut order: Vec<_> = (0..m.vars.len()).filter(|&v| cost[v] < 0).collect();
    order.sort_by_key(|&v| (cost[v], uses[v].len()));
    for v in order {
        if uses[v].iter().all(|&i| !taken[i]) {
            x[v] = 1;
            for &i in &uses[v] {
                taken[i] = true;
            }
        }
    }
    let scores = check(m, &x).ok()?;
    Some((x, scores))
}

// Validate the input shape even for a partial hint. Only an independently
// checked assignment can establish an upper bound or reach the observer.
fn seed(
    m: &Model,
    hint: &Hint,
    observer: &mut dyn Observer,
    out: &mut Solution,
) -> Result<(), String> {
    if hint.values.len() != m.vars.len() {
        return Err("hint has wrong length".into());
    }
    let mut given = 0;
    for (v, (value, d)) in hint.values.iter().zip(&m.vars).enumerate() {
        if let Some(x) = value {
            if !(d.lo..=d.hi).contains(x) {
                return Err(format!("hint for variable {v} out of range"));
            }
            given += 1;
        }
    }
    let mut objectives = None;
    if given == m.vars.len() {
        let x: Vec<_> = hint.values.iter().flatten().copied().collect();
        if let Ok(scores) = check::validated(m, &x) {
            observer.solution(0, &x, &scores);
            objectives = Some(scores);
            out.values = Some(x);
        }
    }
    out.hint = Some(HintReport {
        given,
        feasible: objectives.is_some(),
        objectives,
        kept: None,
    });
    Ok(())
}

fn optimize(
    m: &Model,
    run: &mut Run,
    hint: Option<&Hint>,
    probe: bool,
) -> Result<Solution, String> {
    let mut out = Solution {
        hint: None,
        status: Status::Unknown,
        values: None,
        tiers: vec![
            Tier {
                status: TierStatus::NotRun,
                value: None,
                bound: None
            };
            m.minimize.len()
        ],
        core: vec![],
        core_minimal: false,
        stats: Stats::default(),
    };
    if let Some(h) = hint {
        seed(m, h, run.observer, &mut out)?;
        if out.values.is_some() && m.minimize.is_empty() {
            // A checked witness is a complete proof for a satisfaction model.
            out.status = Status::Optimal;
            return Ok(out);
        }
    }
    let mut compiled = None;
    for t in 0..m.minimize.len().max(1) {
        run.tier = t;
        if !run.node() {
            if t == 0
                && let Some(scores) = out.hint.as_ref().and_then(|h| h.objectives.as_ref())
            {
                // The seed predates any search budget. Its score is an upper
                // bound, not a proof; the model's box gives a valid lower bound.
                let lower: i128 = m.minimize[0]
                    .iter()
                    .map(|&(v, c)| {
                        i128::from(c) * i128::from(if c < 0 { m.vars[v].hi } else { m.vars[v].lo })
                    })
                    .sum();
                out.tiers[0] = Tier {
                    status: TierStatus::Feasible,
                    value: Some(scores[0]),
                    bound: Some(lower as i64),
                };
            }
            break;
        }
        let p = compiled.get_or_insert_with(|| Problem::new(m));
        let mut cost = vec![0i128; p.vars.len()];
        if let Some(expr) = m.minimize.get(t) {
            for &(v, c) in expr {
                cost[v] += c as i128;
            }
        }
        let mut bound = cost
            .iter()
            .zip(&p.vars)
            .map(|(&c, d)| c * if c >= 0 { d.lo } else { d.hi } as i128)
            .sum::<i128>();
        let mut incumbent = out.values.as_ref().map(|x| objective(&cost, x));
        if t == 0
            && incumbent.is_none()
            && out.hint.as_ref().is_some_and(|h| h.given > 0)
            && let Some(input) = hint
            && let Some((values, scores)) = first_dive(m, p, &cost, input, run)
        {
            run.observer.solution(t, &values, &scores);
            incumbent = Some(scores.first().copied().unwrap_or(0));
            out.values = Some(values);
            run.poll();
        }
        let deadline = run.limits.time_ms.map(|ms| run.start + ms as f64);
        let mut lp = None;
        let relaxed = if run.stopped {
            None
        } else {
            lp::blocks::solve(
                &p.vars,
                &p.rows,
                &cost,
                run.limits.threads,
                &mut run.stats,
                || deadline.is_some_and(|d| now() >= d),
            )
            .or_else(|| {
                if run.poll() {
                    return None;
                }
                if !probe
                    && t == 0
                    && !m.minimize.is_empty()
                    && (run.limits.time_ms.is_some() || run.limits.max_nodes.is_some())
                    && let Some((x, scores)) = packing_start(m, &cost)
                    && incumbent.is_none_or(|best| scores[t] < best)
                {
                    run.observer.solution(t, &x, &scores);
                    incumbent = Some(scores[t]);
                    out.values = Some(x);
                    if run.poll() {
                        return None;
                    }
                }
                lp = Simplex::new(&p.vars, &p.rows, &cost);
                let basis = lp.as_mut()?;
                let cert = run.relax(basis, &p.vars, &p.rows)?;
                Some((cert, basis.candidate()))
            })
        };
        let mut cert = None;
        let mut relaxed_values = None;
        if let Some((c, x)) = relaxed {
            bound = bound.max(c.bound);
            cert = Some(c);
            if let Ok(scores) = check(m, &x)
                && scores[..t]
                    .iter()
                    .zip(&out.tiers)
                    .all(|(&v, r)| Some(v) == r.value)
            {
                let val = objective(&cost, &x);
                if incumbent.is_none_or(|b| val < b) {
                    if !probe {
                        run.observer.solution(t, &x, &scores)
                    }
                    out.values = Some(x.clone());
                    incumbent = Some(val);
                }
            }
            relaxed_values = Some(x);
        }
        if incumbent.is_none_or(|best| bound < best as i128) && !run.poll() {
            let mut search = Search {
                m,
                p,
                run,
                cost: &cost,
                hint: BranchHint {
                    supplied: hint.filter(|_| t == 0),
                    relaxed: relaxed_values,
                },
                lp: lp.or_else(|| Simplex::new(&p.vars, &p.rows, &cost)),
                best: incumbent,
                values: &mut out.values,
                probe,
            };
            search.run(bound)?;
            incumbent = search.best;
        }
        if let Some(val) = incumbent {
            let optimal = !run.stopped || bound == val as i128;
            if let Some(tier) = out.tiers.get_mut(t) {
                *tier = Tier {
                    status: if optimal {
                        TierStatus::Optimal
                    } else {
                        TierStatus::Feasible
                    },
                    value: Some(val),
                    bound: Some(if optimal { val } else { bound as i64 }),
                };
            }
            if !optimal {
                break;
            }
            if t + 1 < m.minimize.len() {
                p.fix_tier(&cost, val, cert, &mut run.stats)
            } else {
                out.status = Status::Optimal;
            }
        } else {
            if !run.stopped {
                out.status = Status::Infeasible;
            }
            break;
        }
    }
    if out.status == Status::Unknown && out.values.is_some() {
        out.status = Status::Feasible
    }
    Ok(out)
}
fn objective(c: &[i128], x: &[i64]) -> i64 {
    c.iter().zip(x).map(|(&w, &v)| w * v as i128).sum::<i128>() as i64
}
// One ordering guide: explicit first-tier values take precedence over the
// relaxation; missing coordinates retain the normal LP/cost preference.
struct BranchHint<'a> {
    supplied: Option<&'a Hint>,
    relaxed: Option<Vec<i64>>,
}
impl BranchHint<'_> {
    fn value(&self, v: Var, d: Domain) -> Option<i64> {
        self.supplied
            .and_then(|h| h.values[v])
            .filter(|x| (d.lo..=d.hi).contains(x))
            .or_else(|| self.relaxed.as_ref().map(|x| x[v]))
    }
}

fn propagate(
    p: &Problem<'_>,
    state: &mut cp::State,
    cutoff: Option<&Row>,
    mut stopped: impl FnMut() -> bool,
) -> cp::Propagation {
    loop {
        let before = state.size();
        state.units()?;
        for row in &p.rows {
            state.linear(row, &[])?;
        }
        if let Some(row) = cutoff {
            state.linear(row, &[])?;
        }
        for (constraint, row) in &p.other {
            state.propagate(constraint, row.as_ref())?;
        }
        if before == state.size() || stopped() {
            return Ok(());
        }
    }
}

fn branch(
    state: &cp::State,
    cost: &[i128],
    hint: &BranchHint<'_>,
    rng: &mut u64,
) -> Option<cp::Fact> {
    *rng = rng
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let n = state.vars.len();
    let offset = ((*rng >> 32) as usize) % n.max(1);
    let v = (0..n)
        .map(|j| (j + offset) % n)
        .filter(|&v| state.vars[v].lo < state.vars[v].hi)
        .min_by_key(|&v| {
            (
                state.vars[v].hi as i128 - state.vars[v].lo as i128,
                -cost[v].abs(),
            )
        })?;
    let d = state.vars[v];
    let high = hint
        .value(v, d)
        .map_or(cost[v] < 0, |x| 2 * x as i128 > d.hi as i128 + d.lo as i128);
    Some(cp::Fact::split(v, d, high))
}

// A mostly fixed model often has only a small live relaxation. Like the
// normal search, try its rounded candidate before integer branching. This
// dictionary is never reused by the exact solve and gives no proof bounds.
fn completion_candidate(
    m: &Model,
    p: &Problem<'_>,
    state: &cp::State,
    cost: &[i128],
    mut stop: impl FnMut() -> bool,
    stats: &mut Stats,
) -> Option<(Vec<i64>, Vec<i64>)> {
    if stop() || state.vars.len() < 256 {
        return None;
    }
    let live: Vec<_> = state
        .vars
        .iter()
        .enumerate()
        .filter_map(|(v, d)| (d.lo < d.hi).then_some(v))
        .collect();
    if live.is_empty() || live.len() > state.vars.len() / 8 {
        return None;
    }
    let mut local = vec![usize::MAX; state.vars.len()];
    let vars: Vec<_> = live
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            local[v] = i;
            state.vars[v]
        })
        .collect();
    let cost: Vec<_> = live.iter().map(|&v| cost[v]).collect();
    let rows: Vec<_> = p
        .rows
        .iter()
        .filter_map(|row| {
            let (lo, hi) = row.range(&state.vars);
            if lo >= row.lo && hi <= row.hi {
                return None;
            }
            let mut fixed = 0;
            let terms = row
                .terms
                .iter()
                .filter_map(|&(v, a)| {
                    if local[v] == usize::MAX {
                        fixed += a * i128::from(state.vars[v].lo);
                        None
                    } else {
                        Some((local[v], a))
                    }
                })
                .collect();
            Some(Row {
                terms,
                lo: row.lo - fixed,
                hi: row.hi - fixed,
            })
        })
        .collect();
    let mut lp = Simplex::new(&vars, &rows, &cost)?;
    if lp.optimize(&vars, &rows, stats, &mut stop) != lp::Status::Optimal || stop() {
        return None;
    }
    let mut values: Vec<_> = state.vars.iter().map(|d| d.lo).collect();
    for (&v, x) in live.iter().zip(lp.candidate()) {
        values[v] = x;
    }
    let scores = check::validated(m, &values).ok()?;
    (!stop()).then_some((values, scores))
}

// This search can only contribute a checked incumbent. Its decisions,
// learned clauses and conflicts are discarded before the exact search.
fn first_dive(
    m: &Model,
    p: &Problem<'_>,
    cost: &[i128],
    input: &Hint,
    run: &mut Run<'_>,
) -> Option<(Vec<i64>, Vec<i64>)> {
    // Count speculative nodes against the real budget, but reserve most
    // of a caller's finite budget for exact search and core extraction.
    const MAX_NODES: u64 = 512;
    const MAX_MS: f64 = 500.;
    let start = now();
    let remaining_ms = run.limits.time_ms.map_or(MAX_MS, |ms| {
        ((ms as f64 - (start - run.start)) / 8.).clamp(0., MAX_MS)
    });
    let end = start + remaining_ms;
    let last_node = run.stats.nodes
        + run.limits.max_nodes.map_or(MAX_NODES, |max| {
            (max.saturating_sub(run.stats.nodes) / 4).min(MAX_NODES)
        });
    let stopped = |run: &mut Run<'_>| run.poll() || now() >= end;
    let step = |run: &mut Run<'_>| !stopped(run) && run.stats.nodes < last_node && run.node();
    if !step(run) {
        return None;
    }
    let mut state = cp::State::new(&p.vars);
    propagate(p, &mut state, None, || stopped(run)).ok()?;
    let guesses: Vec<_> = input
        .values
        .iter()
        .copied()
        .enumerate()
        .filter_map(|(v, x)| x.map(|x| (v, x)))
        .collect();

    // Apply compatible assignments together to avoid sweeping every row per
    // value. On conflict undo the batch, try both halves, and skip a value
    // only if contradicting propagation (or after the local budget runs out).
    let mut pending = vec![guesses.as_slice()];
    while let Some(batch) = pending.pop() {
        if !step(run) {
            return None;
        }
        let level = state.level();
        for chunk in batch.chunks(4096) {
            if stopped(run) {
                return None;
            }
            for &(v, x) in chunk {
                if (state.vars[v].lo..=state.vars[v].hi).contains(&x) {
                    state.decide_value(v, x);
                }
            }
        }
        if propagate(p, &mut state, None, || stopped(run)).is_err() {
            run.stats.conflicts += 1;
            state.backtrack(level);
            if batch.len() > 1 {
                let (left, right) = batch.split_at(batch.len() / 2);
                pending.extend([right, left]);
            }
        }
    }

    let hint = BranchHint {
        supplied: Some(input),
        relaxed: None,
    };
    let mut rng = run.limits.seed;
    let mut stats = run.stats;
    let attempt = completion_candidate(m, p, &state, cost, || stopped(run), &mut stats);
    run.stats = stats;
    if attempt.is_some() {
        return attempt;
    }
    loop {
        if stopped(run) {
            return None;
        }
        if let Some(fact) = branch(&state, cost, &hint, &mut rng) {
            if !step(run) {
                return None;
            }
            state.decide(fact);
            loop {
                match propagate(p, &mut state, None, || stopped(run)) {
                    Ok(()) => break,
                    Err(why) => {
                        run.stats.conflicts += 1;
                        if !step(run) || !state.learn(why) {
                            return None;
                        }
                        run.stats.learned += 1;
                    }
                }
            }
        } else {
            let values: Vec<_> = state.vars.iter().map(|d| d.lo).collect();
            let scores = check::validated(m, &values).ok()?;
            return (!stopped(run)).then_some((values, scores));
        }
    }
}

struct Search<'a, 'r> {
    m: &'a Model,
    p: &'a Problem<'a>,
    run: &'a mut Run<'r>,
    cost: &'a [i128],
    hint: BranchHint<'a>,
    lp: Option<Simplex>,
    best: Option<i64>,
    values: &'a mut Option<Vec<i64>>,
    probe: bool,
}
impl Search<'_, '_> {
    fn propagate(&mut self, state: &mut cp::State, cutoff: &Row) -> cp::Propagation {
        propagate(self.p, state, self.best.map(|_| cutoff), || self.run.poll())
    }
    fn filter(&mut self, state: &mut cp::State, cutoff: &Row) -> cp::Propagation {
        self.propagate(state, cutoff)?;
        if self.lp.as_ref().is_some_and(|lp| lp.dense) {
            self.lp = None;
        }
        // Reoptimize the parent's dictionary after a bound change. Use
        // only certified costs for conflicts and coarser integer bounds.
        if let (Some(best), Some(lp)) = (self.best, &mut self.lp)
            && let Some(cert) = self.run.relax(lp, &state.vars, &self.p.rows)
        {
            let why = state.all();
            if cert.bound >= best as i128 {
                return Err(why);
            }
            let old = state.size();
            for v in 0..state.vars.len() {
                let mut d = state.vars[v];
                if cert.restrict(v, &mut d, best - 1) {
                    self.run.stats.fixings += 1;
                    state.narrow(v, d.lo as i128, d.hi as i128, &why)?;
                }
            }
            if state.size() != old {
                self.propagate(state, cutoff)?;
            }
        }
        Ok(())
    }
    fn run(&mut self, bound: i128) -> Result<(), String> {
        let mut state = cp::State::new(&self.p.vars);
        let mut cutoff = row(
            self.cost.iter().copied().enumerate(),
            i64::MIN as i128,
            i64::MAX as i128,
        );
        let mut rng = self.run.limits.seed;
        loop {
            if !self.run.node() {
                break;
            }
            if let Some(best) = self.best {
                cutoff.hi = best as i128 - 1;
            }
            if let Err(why) = self.filter(&mut state, &cutoff) {
                self.run.stats.conflicts += 1;
                if !state.learn(why) {
                    break;
                }
                self.run.stats.learned += 1;
                continue;
            }
            if self.run.stopped {
                break;
            }
            if let Some(fact) = branch(&state, self.cost, &self.hint, &mut rng) {
                state.decide(fact);
            } else {
                let x: Vec<_> = state.vars.iter().map(|d| d.lo).collect();
                let scores = check(self.m, &x)?;
                let val = objective(self.cost, &x);
                self.best = Some(val);
                if !self.probe {
                    self.run.observer.solution(self.run.tier, &x, &scores)
                }
                *self.values = Some(x);
                if val as i128 == bound {
                    break;
                }
                // Tightening the objective preserves all learned clauses.
                state.backtrack(0);
            }
        }
        Ok(())
    }
}
