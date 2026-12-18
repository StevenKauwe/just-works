//! The engine end to end: sampling under linear bounds, seeded evolution, and tournaments on TabICL's tiny test
//! checkpoints.
use inversedesignworks::constraints::{Presence, valid_row};
use inversedesignworks::{
    Aggregate, Band, BandMode, Collection, Dataset, Domain, Prediction, Request, Role,
    TournamentConfig, WorkRequest, evolve_result, sample_result, score_candidates,
};
use std::collections::BTreeMap;

const TINY: &str = "../../../priorworks/crates/priorworks/tests/data";

fn budget() -> Request {
    let number = |lo: f64, hi: f64, presence: Presence| Domain {
        ranges: Some(vec![[lo, hi]]),
        classes: None,
        presence,
    };
    Request {
        domains: vec![
            number(0., 10., Presence::Required),
            number(0., 10., Presence::Optional),
            number(2., 4., Presence::Required),
            Domain {
                ranges: None,
                classes: Some(vec!["email".into(), "search".into()]),
                presence: Presence::Required,
            },
        ],
        collections: vec![Collection {
            name: "Budget".into(),
            columns: vec![0, 1, 2],
            counts: vec![2, 3],
            sum: Some([9., 11.]),
        }],
    }
}

#[test]
fn samples_meet_the_linear_bounds() {
    let req = budget();
    let r = sample_result(&req, 200, 3).unwrap();
    assert_eq!(r.rows.len(), 200);
    for row in &r.rows {
        assert!(valid_row(row, &req), "{row:?}");
        let sum: f64 = row[..3].iter().filter_map(|v| v.parse::<f64>().ok()).sum();
        assert!((9.0..=11.0).contains(&sum), "{row:?} sums to {sum}");
    }
    // both patterns (column 1 empty, column 1 filled) are reachable and drawn
    assert!(r.rows.iter().any(|row| row[1].is_empty()));
    assert!(r.rows.iter().any(|row| !row[1].is_empty()));
    assert!(sample_result(&req, 0, 3).is_err());
    assert!(sample_result(&req, 513, 3).is_err());
}

#[test]
fn evolution_is_deterministic_for_a_seed() {
    let req = budget();
    let parents = sample_result(&req, 12, 5).unwrap().rows;
    let a = evolve_result(&req, &parents, 40, 11).unwrap();
    let b = evolve_result(&req, &parents, 40, 11).unwrap();
    assert_eq!(a.rows, b.rows);
    assert!(a.rows.iter().all(|row| valid_row(row, &req)));
    assert_eq!(
        a.crossover_children + a.explorers + a.mutation_fallbacks,
        40
    );
    assert!(a.crossover_children > 0);
    assert_ne!(a.rows, evolve_result(&req, &parents, 40, 12).unwrap().rows);
}

fn table(output: &str) -> Dataset {
    Dataset {
        headers: vec!["x".into(), "y".into(), output.into()],
        rows: (0..16)
            .map(|i| {
                let x = i as f64 / 15.;
                let y = (i % 4) as f64;
                vec![x.to_string(), y.to_string(), (2. * x + y).to_string()]
            })
            .collect(),
    }
}

#[test]
fn merit_formulas_and_goals_score_rows() {
    let dataset = table("z");
    let mut columns = dataset.infer_columns();
    columns[2].role = Role::Output;
    columns.push(inversedesignworks::Column {
        name: "gap".into(),
        role: Role::Merit,
        formula: "[z] - [x]".into(),
        goal: Some(Band {
            mode: BandMode::AtMost,
            lo: 0.,
            hi: 1.,
        }),
        ..columns[0].clone()
    });
    let req = WorkRequest {
        dataset,
        columns,
        collections: vec![],
        tournament: TournamentConfig {
            aggregate: Aggregate::Product,
            ..Default::default()
        },
    };
    let pred = |median: f64| Prediction::Numeric {
        mean: median,
        median,
        q05: median - 1.,
        q95: median + 1.,
    };
    let predictions = BTreeMap::from([("z".to_string(), vec![pred(1.5), pred(5.)])]);
    let rows = vec![vec!["1".into(), "0".into()], vec!["1".into(), "3".into()]];
    let scored = score_candidates(&req, rows, predictions, 1).unwrap();
    assert_eq!(scored[0].merits["gap"], Some(0.5));
    assert_eq!(scored[0].hit, Some(1.));
    assert_eq!(scored[1].merits["gap"], Some(4.));
    assert_eq!(scored[1].hit, Some(0.));
}

#[test]
fn real_regressor_tiny_checkpoint_runs_a_seeded_tournament() {
    let path = format!("{TINY}/tiny-reg.ckpt");
    let Ok(weights) = std::fs::read(&path) else {
        eprintln!("skipped: {path} is not here");
        return;
    };
    let dataset = table("z");
    let mut columns = dataset.infer_columns();
    columns[2].role = Role::Output;
    columns[2].goal = Some(Band {
        mode: BandMode::AtLeast,
        lo: 1.5,
        hi: 100.,
    });
    let request = WorkRequest {
        dataset,
        columns,
        collections: vec![],
        tournament: TournamentConfig {
            population: 6,
            generations: 3,
            ..Default::default()
        },
    };
    let run = || {
        let mut seen = vec![];
        let (r, _) = priorworks::wait::block_on(inversedesignworks::run(
            &request,
            Some(weights.clone()),
            None,
            inversedesignworks::Choice::Cpu,
            |g| seen.push(g.generation),
        ))
        .unwrap();
        (r, seen)
    };
    let (result, seen) = run();
    assert_eq!(seen, [1, 2, 3]);
    assert_eq!(result.judged, 18);
    assert!(!result.archive.is_empty());
    for c in &result.archive {
        assert!(c.hit.is_some_and(|p| (0.0..=1.).contains(&p)));
        assert!(matches!(c.predictions["z"], Prediction::Numeric { .. }));
    }
    let (again, _) = run();
    assert_eq!(
        serde_json::to_string(&again).unwrap(),
        serde_json::to_string(&result).unwrap()
    );
}
