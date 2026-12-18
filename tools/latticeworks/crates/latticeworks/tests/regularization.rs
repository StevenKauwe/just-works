use latticeworks::{
    Domain, IntervalVar, Kind, Lit, Model, Status, check, l2_regularized_costs, solve,
};

#[test]
fn costs_are_squared_per_leg_and_never_trade_away_placement() {
    let mut m = Model::default();
    let near = m.bool_var();
    let balanced = m.bool_var();
    m.add(Kind::AtMostOne(vec![near, balanced]));
    m.minimize(vec![(near, -1), (balanced, -1)]);
    let legs = [(near, 400), (balanced, 220), (balanced, 220)];
    assert_eq!(l2_regularized_costs(&legs, 0, 1).unwrap(), legs);
    // 400 + λ*160000 and 440 + λ*96800 tie at λ = 1/1580.
    for (p, q, want) in [
        (0, 1, near),
        (1, 1581, near),
        (1, 1579, balanced),
        (1, 100, balanced),
        (10000, 1, balanced),
    ] {
        let mut trial = m.clone();
        trial.minimize(l2_regularized_costs(&legs, p, q).unwrap());
        let s = solve(&trial, Default::default()).unwrap();
        assert_eq!(s.status, Status::Optimal);
        let x = s.values.unwrap();
        assert_eq!(x[want], 1);
        let expected = (400 * q + 160000 * p).min(440 * q + 96800 * p) as i64;
        assert_eq!(check(&trial, &x).unwrap(), [-1, expected]);
        assert_eq!(s.tiers[1].bound, Some(expected));
    }
}

#[test]
fn invalid_weights_and_out_of_range_scores_are_rejected() {
    assert!(l2_regularized_costs(&[], 1, 0).is_err());
    for c in [i64::MIN, i64::MAX] {
        assert!(l2_regularized_costs(&[(0, c)], u64::MAX, u64::MAX).is_err());
        assert_eq!(l2_regularized_costs(&[(0, c)], 0, 1).unwrap(), [(0, c)]);
    }
    let mut m = Model::default();
    let x = m.bool_var();
    m.minimize(l2_regularized_costs(&[(x, 3_000_000_000); 2], 1, 1).unwrap());
    assert!(m.validate().is_err());
}

#[test]
fn gap_is_directed_inclusive_and_conditioned_on_both_intervals() {
    for gap in [-90, 0, 59, 60, 61, 90, 91, 300] {
        for max in [None, Some(90)] {
            for mask in 0..4 {
                let mut m = Model::default();
                let x = m.bool_var();
                let y = m.bool_var();
                let a = IntervalVar {
                    start: m.int_var(540, 540),
                    size: 45,
                    presence: Some(Lit::yes(x)),
                };
                let b = IntervalVar {
                    start: m.int_var(585 + gap, 585 + gap),
                    size: 30,
                    presence: Some(Lit::no(y)),
                };
                m.assumptions = vec![
                    Lit {
                        var: x,
                        positive: mask & 1 != 0,
                    },
                    Lit {
                        var: y,
                        positive: mask & 2 != 0,
                    },
                ];
                m.add(m.end_to_start_gap(&a, &b, 60, max).unwrap().named("gap"));
                let expected = mask != 1 || (gap >= 60 && max.is_none_or(|hi| gap <= hi));
                let s = solve(&m, Default::default()).unwrap();
                if expected {
                    assert_eq!(s.status, Status::Optimal);
                    assert!(check(&m, &s.values.unwrap()).is_ok());
                } else {
                    assert_eq!(s.status, Status::Infeasible);
                    assert!(s.core_minimal);
                    assert_eq!(s.core, ["gap"]);
                }
            }
        }
    }
}

#[test]
fn gap_bounds_are_checked_before_insertion() {
    let mut m = Model::default();
    let start = m.int_var(0, 1440);
    let a = IntervalVar {
        start,
        size: 45,
        presence: None,
    };
    let b = IntervalVar {
        start: m.int_var(0, 1440),
        size: 50,
        presence: None,
    };
    assert!(m.end_to_start_gap(&a, &b, 61, Some(60)).is_err());
    assert!(m.end_to_start_gap(&a, &b, i64::MAX, None).is_err());
    assert!(m.delta_range(&[(start, i64::MIN)], &[], 60, None).is_err());
    assert!(m.delta_range(&[], &[(8, 1)], 60, None).is_err());
    m.vars[start] = Domain {
        lo: i64::MIN,
        hi: 0,
    };
    assert!(m.end_to_start_gap(&a, &b, 60, None).is_err());
    assert!(m.constraints.is_empty());
}
