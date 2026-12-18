//! Reference adapter. The scheduling application owns this translation.
//! This module is compiled against the handoff trait only in the example.
use crate::problem::*;
use ::latticeworks as lw;

pub struct LatticeWorks;

impl Solver for LatticeWorks {
    fn name(&self) -> &'static str {
        "latticeworks"
    }
    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_string()
    }
    fn solve(&self, problem: &Problem, tiers: &[Objective], limits: &Limits) -> Outcome {
        translate(problem, tiers, limits).unwrap_or_else(Outcome::Error)
    }
}

fn translate(problem: &Problem, tiers: &[Objective], limits: &Limits) -> Result<Outcome, String> {
    if !limits.seconds.is_finite() || limits.seconds < 0. || limits.threads == 0 {
        return Err("invalid time or worker budget".into());
    }
    let mut model = lw::Model {
        vars: vec![lw::Domain::BOOL; problem.bools as usize],
        ..Default::default()
    };
    let ids = |vs: &[Var]| vs.iter().map(|v| v.0 as usize).collect();
    for c in &problem.constraints {
        let kind = match &c.kind {
            Kind::AtMostOne(vs) => lw::Kind::AtMostOne(ids(vs)),
            Kind::ExactlyOne(vs) => lw::Kind::ExactlyOne(ids(vs)),
            Kind::Linear { terms, lo, hi } => lw::Kind::Linear {
                terms: terms.iter().map(|(v, a)| (v.0 as usize, *a)).collect(),
                lo: *lo,
                hi: *hi,
            },
        };
        model.add(lw::Constraint {
            name: c.name.clone(),
            kind,
            enforce: Vec::new(),
        });
    }
    for tier in tiers {
        let mut expr = Vec::new();
        for (v, a) in &tier.terms {
            expr.push((
                v.0 as usize,
                a.checked_neg()
                    .ok_or_else(|| format!("coefficient overflow in {}", tier.name))?,
            ));
        }
        model.minimize(expr);
    }
    let answer = lw::solve(
        &model,
        lw::Limits {
            time_ms: Some((limits.seconds * 1000.).floor() as u64),
            seed: limits.seed.into(),
            threads: Some(limits.threads as usize),
            max_nodes: None,
        },
    )?;
    // The reference trait promises minimality and has no partial-core flag.
    // An interrupted shrink must fall through to Unknown in this adapter.
    if answer.status == lw::Status::Infeasible && answer.core_minimal {
        return Ok(Outcome::Infeasible { core: answer.core });
    }
    let negate = |a: Option<i64>| {
        a.map(|v| v.checked_neg().ok_or("tier overflow"))
            .transpose()
    };
    let mut tiers = Vec::new();
    for t in answer.tiers {
        tiers.push(TierResult {
            status: match t.status {
                lw::TierStatus::Optimal => TierStatus::Optimal,
                lw::TierStatus::Feasible => TierStatus::Feasible,
                lw::TierStatus::NotRun => TierStatus::NotRun,
            },
            value: negate(t.value)?,
            bound: negate(t.bound)?,
        });
    }
    Ok(match answer.values {
        Some(x) => Outcome::Solved {
            values: x.into_iter().map(|v| v != 0).collect(),
            tiers,
        },
        None => Outcome::Unknown { tiers },
    })
}
