use serde::{Deserialize, Serialize};
pub type Var = usize;
pub type Expr = Vec<(Var, i64)>;

/// Apply a squared penalty to each fixed cost before building a linear objective.
///
/// For a choice with cost `d`, the coefficient is `denominator * d + numerator * d²`.
/// This minimizes the sum of `d + λ d²` for λ = numerator / denominator, in units
/// scaled by the denominator. Use 0/1 to keep the original costs. The input may
/// list the same variable for multiple costs. Each cost is squared separately.
///
/// This squares the supplied constants only. The expression remains linear in
/// the decision variables and uses the ordinary model, checker and tier bounds.
/// Returns an error on a zero denominator or an unrepresentable coefficient.
///
/// ```
/// use latticeworks::{Model, l2_regularized_costs};
/// let mut m = Model::default();
/// let choice = m.bool_var();
/// let costs = [(choice, 220), (choice, 220)];
/// m.minimize(l2_regularized_costs(&costs, 1, 100)?);
/// assert_eq!(m.minimize[0], [(choice, 70_400), (choice, 70_400)]);
/// # Ok::<(), String>(())
/// ```
pub fn l2_regularized_costs(
    costs: &[(Var, i64)],
    numerator: u64,
    denominator: u64,
) -> Result<Expr, String> {
    if denominator == 0 {
        return Err("regularization denominator must be positive".into());
    }
    costs
        .iter()
        .map(|&(v, cost)| {
            let d = i128::from(cost);
            // The inner sum of a u64 and an i64 × u64 fits in i128.
            let factor = i128::from(denominator) + i128::from(numerator) * d;
            let coefficient = d
                .checked_mul(factor)
                .and_then(|c| i64::try_from(c).ok())
                .ok_or_else(|| format!("regularized cost for variable {v} exceeds i64"))?;
            Ok((v, coefficient))
        })
        .collect()
}

/// Closed integer domain. Booleans have domain `[0,1]`.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Domain {
    pub lo: i64,
    pub hi: i64,
}
impl Domain {
    pub const BOOL: Domain = Domain { lo: 0, hi: 1 };
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lit {
    pub var: Var,
    pub positive: bool,
}
impl Lit {
    pub fn yes(var: Var) -> Self {
        Self {
            var,
            positive: true,
        }
    }
    pub fn no(var: Var) -> Self {
        Self {
            var,
            positive: false,
        }
    }
}

/// Half-open `[start, start + size)`. An absent interval occupies no space.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntervalVar {
    pub start: Var,
    pub size: i64,
    pub presence: Option<Lit>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Kind {
    AtMostOne(Vec<Var>),
    ExactlyOne(Vec<Var>),
    Linear {
        terms: Expr,
        lo: i64,
        hi: i64,
    },
    Clause(Vec<Lit>),
    Implies(Lit, Lit),
    AllDifferent(Vec<Var>),
    NoOverlap(Vec<IntervalVar>),
    Element {
        index: Var,
        values: Vec<i64>,
        target: Var,
    },
    Table {
        vars: Vec<Var>,
        allowed: Vec<Vec<i64>>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Constraint {
    pub name: Option<String>,
    #[serde(default)]
    pub enforce: Vec<Lit>,
    pub kind: Kind,
}
impl Constraint {
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
    pub fn only_if(mut self, lit: Lit) -> Self {
        self.enforce.push(lit);
        self
    }
}
impl From<Kind> for Constraint {
    fn from(kind: Kind) -> Self {
        Self {
            name: None,
            enforce: Vec::new(),
            kind,
        }
    }
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub vars: Vec<Domain>,
    #[serde(default)]
    pub constraints: Vec<Constraint>,
    #[serde(default)]
    pub assumptions: Vec<Lit>,
    /// Most important first. A later objective is only started after proof of its predecessors.
    #[serde(default)]
    pub minimize: Vec<Expr>,
}
impl Model {
    pub fn int_var(&mut self, lo: i64, hi: i64) -> Var {
        let v = self.vars.len();
        self.vars.push(Domain { lo, hi });
        v
    }
    pub fn bool_var(&mut self) -> Var {
        self.int_var(0, 1)
    }
    pub fn add(&mut self, c: impl Into<Constraint>) {
        self.constraints.push(c.into())
    }
    pub fn minimize(&mut self, expr: Expr) {
        self.minimize.push(expr)
    }

    /// Constrain `min <= later - earlier <= max`, inclusive. Both endpoints
    /// are linear expressions in the same units. Use one term of coefficient
    /// one for an integer time, or a weighted sum of one-hot placement flags.
    /// Pass `None` for no additional upper limit.
    ///
    /// ```
    /// use latticeworks::Model;
    /// let mut m = Model::default();
    /// let a_end = m.int_var(540, 600);
    /// let b_start = m.int_var(600, 720);
    /// m.add(m.delta_range(&[(a_end, 1)], &[(b_start, 1)], 60, None)?.named("A before B"));
    /// # Ok::<(), String>(())
    /// ```
    pub fn delta_range(
        &self,
        earlier: &[(Var, i64)],
        later: &[(Var, i64)],
        min: i64,
        max: Option<i64>,
    ) -> Result<Constraint, String> {
        if max.is_some_and(|hi| hi < min) {
            return Err("reversed delta range".into());
        }
        let mut terms = later.to_vec();
        for &(v, a) in earlier {
            terms.push((v, a.checked_neg().ok_or("delta coefficient exceeds i64")?));
        }
        // Linear rows have finite i64 bounds. Derive a redundant upper bound
        // from the domains, without silently clipping a wide time difference.
        let mut upper = 0i128;
        for &(v, a) in &terms {
            let d = self
                .vars
                .get(v)
                .ok_or_else(|| format!("unknown variable {v}"))?;
            if max.is_none() {
                let endpoint = if a < 0 { d.lo } else { d.hi };
                upper = upper
                    .checked_add(i128::from(a) * i128::from(endpoint))
                    .ok_or("delta range exceeds i128")?;
            }
        }
        let hi = match max {
            Some(hi) => hi,
            // A domain that cannot reach min is a named conflict, not malformed input.
            None => i64::try_from(upper.max(i128::from(min)))
                .map_err(|_| "delta upper bound exceeds i64")?,
        };
        Ok(Kind::Linear { terms, lo: min, hi }.into())
    }

    /// Bound the time from the end of the first interval to the start of the
    /// second. Apply the constraint only when both intervals are present.
    pub fn end_to_start_gap(
        &self,
        first: &IntervalVar,
        second: &IntervalVar,
        min: i64,
        max: Option<i64>,
    ) -> Result<Constraint, String> {
        if first.size < 0 || second.size < 0 {
            return Err("negative interval size".into());
        }
        let shift = |gap: i64| {
            first
                .size
                .checked_add(gap)
                .ok_or("gap plus duration exceeds i64")
        };
        let mut c = self.delta_range(
            &[(first.start, 1)],
            &[(second.start, 1)],
            shift(min)?,
            max.map(shift).transpose()?,
        )?;
        c.enforce.extend(first.presence);
        c.enforce.extend(second.presence);
        Ok(c)
    }

    /// Validate indices and arithmetic before any indexing or propagation. Reserve
    /// headroom for bounds differences, repeated coefficients and signed division.
    pub fn validate(&self) -> Result<(), String> {
        let var = |v: Var| {
            self.vars
                .get(v)
                .ok_or_else(|| format!("unknown variable {v}"))
        };
        let boolean = |v: Var| {
            let d = var(v)?;
            if d.lo < 0 || d.hi > 1 {
                Err(format!("variable {v} must be Boolean"))
            } else {
                Ok(())
            }
        };
        let lit = |l: &Lit| boolean(l.var);
        let expr = |terms: &Expr, objective: bool| {
            let (mut lo, mut hi, mut mag) = (0i128, 0i128, 0i128);
            for &(v, c) in terms {
                let d = var(v)?;
                let (a, b) = (d.lo as i128 * c as i128, d.hi as i128 * c as i128);
                mag += a.abs().max(b.abs()).max((c as i128).abs());
                if mag > i128::MAX / 4 {
                    return Err("expression exceeds safe arithmetic range".to_string());
                }
                lo += a.min(b);
                hi += a.max(b);
            }
            if objective && (i64::try_from(lo).is_err() || i64::try_from(hi).is_err()) {
                return Err("objective range exceeds i64".into());
            }
            Ok(())
        };
        for d in &self.vars {
            if d.lo > d.hi {
                return Err("empty variable domain".into());
            }
        }
        self.assumptions.iter().try_for_each(lit)?;
        for e in &self.minimize {
            expr(e, true)?;
        }
        for c in &self.constraints {
            c.enforce.iter().try_for_each(lit)?;
            match &c.kind {
                Kind::Linear { terms, lo, hi } => {
                    expr(terms, false)?;
                    if lo > hi {
                        return Err("reversed linear bounds".into());
                    }
                }
                Kind::AtMostOne(vs) | Kind::ExactlyOne(vs) => {
                    for &v in vs {
                        boolean(v)?
                    }
                }
                Kind::Clause(ls) => ls.iter().try_for_each(lit)?,
                Kind::Implies(a, b) => {
                    lit(a)?;
                    lit(b)?
                }
                Kind::AllDifferent(vs) => {
                    for &v in vs {
                        var(v)?;
                    }
                }
                Kind::NoOverlap(xs) => {
                    for x in xs {
                        var(x.start)?;
                        if x.size < 0 {
                            return Err("negative interval size".into());
                        }
                        if let Some(l) = &x.presence {
                            lit(l)?
                        }
                    }
                }
                Kind::Element { index, target, .. } => {
                    var(*index)?;
                    var(*target)?;
                }
                Kind::Table { vars, allowed } => {
                    for &v in vars {
                        var(v)?;
                    }
                    if allowed.iter().any(|a| a.len() != vars.len()) {
                        return Err("table arity mismatch".into());
                    }
                }
            }
        }
        Ok(())
    }
}
/// Suggested values in model variable order. JSON is a bare array;
/// a null entry leaves that variable's value to the search.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Hint {
    pub values: Vec<Option<i64>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HintReport {
    pub given: usize,
    /// True only for a complete assignment accepted by the model checker.
    pub feasible: bool,
    /// Scores of the original hint, not of the final solution.
    pub objectives: Option<Vec<i64>>,
    /// Supplied values still present in the final assignment, or None if there is no assignment.
    #[serde(default)]
    pub kept: Option<usize>,
}

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub seed: u64,
    /// Maximum workers for independent blocks. None uses the available pool.
    pub threads: Option<usize>,
    pub max_nodes: Option<u64>,
    pub time_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Optimal,
    Feasible,
    Infeasible,
    Unknown,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TierStatus {
    Optimal,
    Feasible,
    NotRun,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Tier {
    pub status: TierStatus,
    pub value: Option<i64>,
    pub bound: Option<i64>,
}
#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Stats {
    pub workers: usize,
    pub nodes: u64,
    pub conflicts: u64,
    pub learned: u64,
    pub lp_solves: u64,
    pub pivots: u64,
    pub lp_fallbacks: u64,
    pub cuts: u64,
    pub fixings: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Solution {
    #[serde(default)]
    pub hint: Option<HintReport>,
    pub status: Status,
    pub values: Option<Vec<i64>>,
    pub tiers: Vec<Tier>,
    /// Sufficient conflicting names relative to the unnamed rules and assumptions.
    pub core: Vec<String>,
    /// True if every name was proved necessary. False on interruption or no conflict.
    #[serde(default)]
    pub core_minimal: bool,
    pub stats: Stats,
}
