use latticeworks::*;
fn brute(m: &Model) -> Option<Vec<i64>> {
    fn walk(m: &Model, x: &mut Vec<i64>, best: &mut Option<Vec<i64>>) {
        if let Some(d) = m.vars.get(x.len()) {
            for v in d.lo..=d.hi {
                x.push(v);
                walk(m, x, best);
                x.pop();
            }
        } else if let Ok(score) = check(m, x)
            && best.as_ref().is_none_or(|b| &score < b)
        {
            *best = Some(score);
        }
    }
    let mut best = None;
    walk(m, &mut vec![], &mut best);
    best
}

#[test]
fn random_mixed_models_match_exhaustive_enumeration() {
    let mut seed = 1729u64;
    let mut rand = |n: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 32) as usize % n
    };
    let mut learned = 0;
    for case in 0..1500 {
        let mut m = Model::default();
        for _ in 0..3 {
            m.bool_var();
        }
        m.int_var(-1, 2);
        m.int_var(0, 2);
        for _ in 0..rand(7) + 1 {
            let a = rand(3);
            let b = rand(3);
            let kind = match rand(12) {
                0 => Kind::AtMostOne(vec![a, b, rand(3)]),
                1 => Kind::ExactlyOne(vec![a, b]),
                2 => Kind::Implies(Lit::yes(a), Lit::no(b)),
                3 => Kind::Clause(vec![Lit::no(a), Lit::yes(b)]),
                4 => Kind::AllDifferent(vec![a, 3, 4]),
                5 => Kind::Table {
                    vars: vec![3, 4],
                    allowed: vec![vec![-1, 2], vec![1, 0], vec![2, 1]],
                },
                6 => Kind::Element {
                    index: 4,
                    values: vec![2, -1, 0],
                    target: 3,
                },
                7 => Kind::NoOverlap(vec![
                    IntervalVar {
                        start: 3,
                        size: rand(3) as i64,
                        presence: Some(Lit::yes(a)),
                    },
                    IntervalVar {
                        start: 4,
                        size: 2,
                        presence: None,
                    },
                ]),
                _ => {
                    let lo = rand(7) as i64 - 4;
                    Kind::Linear {
                        terms: (0..6).map(|_| (rand(5), rand(9) as i64 - 4)).collect(),
                        lo,
                        hi: lo + rand(9) as i64,
                    }
                }
            };
            let mut c = Constraint::from(kind);
            if rand(4) == 0 {
                c = c.only_if(Lit::yes(rand(3)))
            }
            m.add(c);
        }
        if rand(3) == 0 {
            m.assumptions.push(Lit::no(rand(3)))
        }
        for _ in 0..rand(4) {
            m.minimize((0..5).map(|v| (v, rand(7) as i64 - 3)).collect())
        }
        let wanted = brute(&m);
        let result = solve(
            &m,
            Limits {
                seed: case,
                threads: None,
                max_nodes: Some(5000),
                time_ms: None,
            },
        )
        .unwrap();
        learned += result.stats.learned;
        assert_eq!(
            result.status,
            if wanted.is_some() {
                Status::Optimal
            } else {
                Status::Infeasible
            },
            "case {case}: {m:?}"
        );
        assert_eq!(
            result.values.as_ref().map(|x| check(&m, x).unwrap()),
            wanted,
            "case {case}: {m:?}"
        );
        if let Some(scores) = wanted {
            for (t, v) in result.tiers.iter().zip(scores) {
                assert_eq!(
                    (t.value, t.bound, t.status),
                    (Some(v), Some(v), TierStatus::Optimal)
                )
            }
        }
    }
    assert!(learned > 0);
}

#[test]
fn lexicographic_fixes_and_duplicate_names() {
    let mut m = Model::default();
    let a = m.bool_var();
    let b = m.bool_var();
    m.add(Constraint::from(Kind::AtMostOne(vec![a, b])).named("exclusive"));
    m.minimize(vec![(a, -1)]);
    m.minimize(vec![(b, -100)]);
    let s = solve(&m, Limits::default()).unwrap();
    assert_eq!(s.values, Some(vec![1, 0]));
    assert!(s.stats.cuts + s.stats.fixings > 0);
    m.add(Constraint::from(Kind::Clause(vec![Lit::yes(a)])).named("pin"));
    m.add(Constraint::from(Kind::Clause(vec![Lit::yes(b)])).named("pin"));
    m.add(Constraint::from(Kind::Clause(vec![Lit::yes(b), Lit::no(b)])).named("redundant"));
    let s = solve(&m, Default::default()).unwrap();
    assert_eq!(s.status, Status::Infeasible);
    assert_eq!(s.core, ["exclusive", "pin"]);
    for name in &s.core {
        let mut sub = m.clone();
        sub.constraints.retain(|c| c.name.as_ref() != Some(name));
        assert!(brute(&sub).is_some())
    }
}
#[test]
fn time_limit_cancellation_and_no_false_proof() {
    struct Stop {
        seen: bool,
    }
    impl Observer for Stop {
        fn cancelled(&mut self) -> bool {
            self.seen
        }
        fn solution(&mut self, _: usize, _: &[i64], _: &[i64]) {
            self.seen = true;
        }
    }
    let mut m = Model::default();
    for _ in 0..3 {
        m.bool_var();
    }
    // The fractional optimum sets all three to 1/2. The integral optimum is one.
    for i in 0..3 {
        m.add(Kind::AtMostOne(vec![i, (i + 1) % 3]))
    }
    m.minimize(vec![(0, -1), (1, -1), (2, -1)]);
    m.minimize(vec![(1, -1)]);
    let stop = solve_with(&m, Default::default(), &mut Stop { seen: false }).unwrap();
    assert_eq!(stop.status, Status::Feasible);
    assert_eq!(stop.tiers[1].status, TierStatus::NotRun);
    assert!(check(&m, stop.values.as_ref().unwrap()).is_ok());
    for limit in [
        Limits {
            time_ms: Some(0),
            ..Default::default()
        },
        Limits {
            max_nodes: Some(0),
            ..Default::default()
        },
    ] {
        let s = solve(&m, limit).unwrap();
        assert_eq!(s.status, Status::Unknown);
        assert!(s.values.is_none());
    }
    let a = solve(&m, Default::default()).unwrap();
    let b = solve(&m, Default::default()).unwrap();
    assert_eq!(a.values, b.values);
    assert_eq!(a.values, Some(vec![0, 1, 0]));
}
#[test]
fn extreme_integers_and_validation() {
    let mut m = Model::default();
    let x = m.int_var(i64::MIN, i64::MAX);
    m.add(Kind::Linear {
        terms: vec![(x, 1)],
        lo: i64::MIN,
        hi: i64::MIN,
    });
    m.minimize(vec![(x, 1)]);
    assert_eq!(
        solve(&m, Default::default()).unwrap().tiers[0].value,
        Some(i64::MIN)
    );
    m.minimize(vec![(x, 2)]);
    assert!(solve(&m, Default::default()).is_err());
    m.minimize.clear();
    m.add(Kind::Clause(vec![Lit::yes(x)]));
    assert!(m.validate().is_err());
    assert!(check(&Model::default(), &[0]).is_err());
    let bad = Model {
        assumptions: vec![Lit::yes(0)],
        ..Default::default()
    };
    assert!(solve(&bad, Default::default()).is_err());
    assert!(serde_json::from_str::<Model>(r#"{"vars":[],"receipts":[]}"#).is_err());
}

#[test]
fn optional_intervals_and_independent_rejection() {
    let mut m = Model::default();
    let a = m.int_var(0, 0);
    let b = m.int_var(1, 2);
    let active = m.bool_var();
    m.add(Kind::NoOverlap(vec![
        IntervalVar {
            start: a,
            size: 2,
            presence: None,
        },
        IntervalVar {
            start: b,
            size: 1,
            presence: Some(Lit::yes(active)),
        },
    ]));
    assert!(check(&m, &[0, 1, 1]).is_err());
    assert!(check(&m, &[0, 1, 0]).is_ok());
    m.assumptions.push(Lit::yes(active));
    m.minimize(vec![(b, 1)]);
    assert!(check(&m, &[0, 1, 0]).is_err());
    assert_eq!(
        solve(&m, Default::default()).unwrap().values,
        Some(vec![0, 2, 1])
    );
}

#[test]
fn parallel_blocks_fix_tiers_and_respect_worker_caps() {
    let mut m = Model::default();
    for _ in 0..256 {
        m.bool_var();
    }
    // Noncontiguous columns. Each independent choice must keep its own
    // primary optimum even when only the last column wins the tie.
    for offset in 0..4 {
        m.add(Kind::AtMostOne((offset..256).step_by(4).collect()));
    }
    m.minimize((0..256).map(|v| (v, -1)).collect());
    m.minimize((252..256).map(|v| (v, -1)).collect());
    let solve_at = |n| {
        solve(
            &m,
            Limits {
                threads: Some(n),
                ..Default::default()
            },
        )
    };
    assert!(solve_at(0).is_err());
    for n in [1, 2, 4] {
        let answer = solve_at(n).unwrap();
        assert_eq!(answer.status, Status::Optimal);
        assert_eq!(
            check(&m, answer.values.as_ref().unwrap()).unwrap(),
            [-4, -4]
        );
        assert_eq!(answer.stats.lp_solves, 8);
        assert!((1..=n).contains(&answer.stats.workers));
        assert_eq!(answer.tiers[0].bound, Some(-4));
    }
    // A constraint excluded from the LP can couple blocks. Never accept
    // their individually valid assignments without checking the full model.
    m.add(Kind::AllDifferent(vec![252, 253]));
    let answer = solve(&m, Limits::default()).unwrap();
    assert_eq!(answer.status, Status::Optimal);
    assert_eq!(
        check(&m, answer.values.as_ref().unwrap()).unwrap(),
        [-4, -3]
    );
}

#[test]
fn interrupted_improvement_preserves_the_lower_bound() {
    let mut m = Model::default();
    let a = m.bool_var();
    let b = m.bool_var();
    // LP ignores the table. Its optimum is therefore a strict lower bound.
    m.add(Kind::Table {
        vars: vec![a, b],
        allowed: vec![vec![1, 0], vec![0, 1]],
    });
    m.minimize(vec![(a, 2), (b, 3)]);
    m.minimize(vec![(b, 1)]);
    struct First(bool);
    impl Observer for First {
        fn cancelled(&mut self) -> bool {
            self.0
        }
        fn solution(&mut self, _: usize, _: &[i64], _: &[i64]) {
            self.0 = true;
        }
    }
    let answer = solve_with(&m, Default::default(), &mut First(false)).unwrap();
    assert_eq!(answer.status, Status::Feasible);
    let tier = answer.tiers[0];
    assert_eq!(tier.status, TierStatus::Feasible);
    assert_eq!(tier.bound, Some(0));
    assert_eq!(
        tier.value,
        Some(check(&m, answer.values.as_ref().unwrap()).unwrap()[0])
    );
    assert_eq!(answer.tiers[1].status, TierStatus::NotRun);
    assert_eq!(
        solve(&m, Default::default()).unwrap().tiers[0].value,
        Some(2)
    );
}

#[test]
fn conflict_is_preserved_when_shrinking_runs_out_of_nodes() {
    let mut m = Model::default();
    let a = m.bool_var();
    let b = m.bool_var();
    m.add(Constraint::from(Kind::ExactlyOne(vec![a])).named("pin:A"));
    m.add(Constraint::from(Kind::ExactlyOne(vec![b])).named("pin:B"));
    m.add(Constraint::from(Kind::AtMostOne(vec![a, b])).named("exclusive"));
    m.add(Constraint::from(Kind::AtMostOne(vec![a])).named("irrelevant"));
    let full = solve(&m, Limits::default()).unwrap();
    assert_eq!(full.status, Status::Infeasible);
    assert!(full.core_minimal);
    assert_eq!(full.core, ["exclusive", "pin:A", "pin:B"]);
    let mut interrupted = 0;
    for budget in 0..=full.stats.nodes {
        let answer = solve(
            &m,
            Limits {
                max_nodes: Some(budget),
                ..Limits::default()
            },
        )
        .unwrap();
        if answer.status == Status::Unknown {
            assert!(answer.core.is_empty() && !answer.core_minimal);
            continue;
        }
        assert_eq!(answer.status, Status::Infeasible);
        let mut sub = m.clone();
        sub.constraints
            .retain(|c| answer.core.contains(c.name.as_ref().unwrap()));
        assert_eq!(brute(&sub), None);
        if answer.core_minimal {
            for name in &answer.core {
                let mut smaller = sub.clone();
                smaller
                    .constraints
                    .retain(|c| c.name.as_ref() != Some(name));
                assert!(brute(&smaller).is_some());
            }
        } else {
            interrupted += 1;
        }
    }
    assert!(interrupted > 0);
}

#[test]
fn a_bounded_packing_solve_keeps_a_checked_plan_without_claiming_optimality() {
    let mut m = Model::default();
    for i in 0..4 {
        m.bool_var();
        for j in 0..i {
            m.add(Kind::AtMostOne(vec![i, j]));
        }
    }
    m.minimize((0..4).map(|v| (v, -1)).collect());
    m.minimize(vec![(2, -1)]);
    let s = solve(
        &m,
        Limits {
            max_nodes: Some(1),
            ..Limits::default()
        },
    )
    .unwrap();
    assert_eq!(s.status, Status::Feasible);
    let scores = check(&m, s.values.as_ref().unwrap()).unwrap();
    assert_eq!(scores[0], -1);
    assert_eq!(s.tiers[0].value, Some(scores[0]));
    assert_eq!(s.tiers[0].bound, Some(-2));
    assert_eq!(s.tiers[1].status, TierStatus::NotRun);
}
