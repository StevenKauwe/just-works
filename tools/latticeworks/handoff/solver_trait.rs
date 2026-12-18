//! Reference only: the room-solver interface a course-timetabling consumer programs against. Such a consumer
//! implements `Solver` by translating `Problem` into LatticeWorks' own model. LatticeWorks itself should NOT copy this:
//! its API is the general CP-SAT-shaped one; this file shows the subset a timetabling consumer needs first.

/// A Boolean decision variable.
pub struct Var(pub u32);

pub struct Problem {
    pub bools: u32,
    pub constraints: Vec<Constraint>,
}

/// Every constraint is named (`group:<section>`, `clique:<n>`, `tier:<objective>`), so an infeasibility core is
/// readable by people.
pub struct Constraint {
    pub name: Option<String>,
    pub kind: Kind,
}

pub enum Kind {
    AtMostOne(Vec<Var>),
    ExactlyOne(Vec<Var>),
    Linear { terms: Vec<(Var, i64)>, lo: i64, hi: i64 },
}

/// Maximized. Tiers are lexicographic: maximize tiers[0], fix its optimum, then tiers[1], ...
pub struct Objective {
    pub name: String,
    pub terms: Vec<(Var, i64)>,
}

pub struct Limits {
    pub seconds: f64,
    pub threads: u32,
    pub seed: u32,
}

pub enum TierStatus {
    Optimal,
    Feasible,
    NotRun,
}

pub struct TierResult {
    pub status: TierStatus,
    pub value: Option<i64>,
    pub bound: Option<i64>,
}

pub enum Outcome {
    Solved { values: Vec<bool>, tiers: Vec<TierResult> },
    /// `core`: names of constraints in a minimal unsatisfiable subset.
    Infeasible { core: Vec<String> },
    Unknown { tiers: Vec<TierResult> },
    Error(String),
}

pub trait Solver {
    fn name(&self) -> &'static str;
    fn version(&self) -> String;
    fn solve(&self, problem: &Problem, tiers: &[Objective], limits: &Limits) -> Outcome;
}
