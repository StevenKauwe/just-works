//! Exercise the actual handoff Solver trait from a serialized Boolean model.
//! The adapter has no access to packets, indexes or expected results.
#[rustfmt::skip]
#[path="../../../handoff/solver_trait.rs"]
mod problem;
#[path = "backend/latticeworks.rs"]
mod adapter;
use adapter::LatticeWorks;
use problem::*;
use serde_json::json;
use std::time::Instant;

fn backend() -> impl Solver {
    LatticeWorks
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let m: latticeworks::Model = serde_json::from_reader(std::io::stdin().lock())?;
    m.validate()?;
    if !m.assumptions.is_empty() || m.vars.iter().any(|&d| d != latticeworks::Domain::BOOL) {
        return Err("expected a Boolean handoff model".into());
    }
    let mut p = Problem {
        bools: m.vars.len().try_into()?,
        constraints: Vec::new(),
    };
    let vars = |vs: Vec<usize>| vs.into_iter().map(|v| Var(v as u32)).collect();
    for c in m.constraints {
        if !c.enforce.is_empty() {
            return Err("unsupported guard".into());
        }
        let kind = match c.kind {
            latticeworks::Kind::AtMostOne(vs) => Kind::AtMostOne(vars(vs)),
            latticeworks::Kind::ExactlyOne(vs) => Kind::ExactlyOne(vars(vs)),
            latticeworks::Kind::Linear { terms, lo, hi } => Kind::Linear {
                terms: terms.into_iter().map(|(v, c)| (Var(v as u32), c)).collect(),
                lo,
                hi,
            },
            _ => return Err("unsupported handoff row".into()),
        };
        p.constraints.push(Constraint { name: c.name, kind });
    }
    let mut tiers = vec![];
    for (i, e) in m.minimize.into_iter().enumerate() {
        let mut terms = vec![];
        for (v, c) in e {
            terms.push((
                Var(v as u32),
                c.checked_neg().ok_or("coefficient overflow")?,
            ))
        }
        tiers.push(Objective {
            name: i.to_string(),
            terms,
        });
    }
    let solver = backend();
    let threads = std::env::args()
        .nth(1)
        .map(|t| t.parse::<u32>())
        .transpose()?
        .unwrap_or(1);
    let start = Instant::now();
    let result = solver.solve(
        &p,
        &tiers,
        &Limits {
            seconds: 60.,
            threads,
            seed: 1729,
        },
    );
    let seconds = start.elapsed().as_secs_f64();
    let serialize = |ts: Vec<TierResult>| {
        ts.into_iter().map(|t|json!({
        "status":match t.status{TierStatus::Optimal=>"optimal",TierStatus::Feasible=>"feasible",TierStatus::NotRun=>"not_run"},
        "value":t.value,"bound":t.bound
    })).collect::<Vec<_>>()
    };
    let mut reply = match result {
        Outcome::Solved { values, tiers } => {
            json!({"status":"solved","values":values,"tiers":serialize(tiers)})
        }
        Outcome::Infeasible { core } => json!({"status":"infeasible","core":core}),
        Outcome::Unknown { tiers } => json!({"status":"unknown","tiers":serialize(tiers)}),
        Outcome::Error(e) => return Err(e.into()),
    };
    reply["seconds"] = json!(seconds);
    reply["name"] = json!(solver.name());
    reply["version"] = json!(solver.version());
    println!("{reply}");
    Ok(())
}

#[test]
fn maximization_with_a_named_linear_fix() {
    let p = Problem {
        bools: 2,
        constraints: vec![Constraint {
            name: Some("tier:placed".into()),
            kind: Kind::Linear {
                terms: vec![(Var(0), 1), (Var(1), 1)],
                lo: 1,
                hi: 1,
            },
        }],
    };
    let tiers = [Objective {
        name: "priority".into(),
        terms: vec![(Var(0), -1), (Var(1), 2)],
    }];
    let limits = Limits {
        threads: 1,
        seconds: 10.,
        seed: 123,
    };
    let Outcome::Solved {
        values,
        tiers: results,
    } = backend().solve(&p, &tiers, &limits)
    else {
        panic!("expected a solution")
    };
    assert_eq!(values, [false, true]);
    assert!(matches!(results[0].status, TierStatus::Optimal));
    assert_eq!((results[0].value, results[0].bound), (Some(2), Some(2)));
    assert!(matches!(
        backend().solve(
            &p,
            &tiers,
            &Limits {
                seconds: 0.,
                ..limits
            }
        ),
        Outcome::Unknown { .. }
    ));
}
