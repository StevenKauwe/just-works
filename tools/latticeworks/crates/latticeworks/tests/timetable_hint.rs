use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use latticeworks::{Hint, Kind, Limits, Model, Observer, Status, check, solve_hinted};

/// Each section chooses one eligible (slot, room) pair. No two sections
/// can use the same room or instructor at the same time. Each zone has
/// its own sections, rooms and instructors.
fn timetable(zones: usize, sections: usize, slots: usize, rooms: usize) -> (Model, Hint, i64) {
    assert!(sections <= slots * rooms);
    let mut model = Model::default();
    let mut preference = Vec::new();
    let mut optimum = Vec::new();

    for _ in 0..zones {
        let mut room_slots = vec![Vec::new(); slots * rooms];
        let mut instructor_slots = vec![Vec::new(); sections.div_ceil(slots) * slots];
        for section in 0..sections {
            let instructor = section / slots;
            let home_slot = section % slots;
            let preferred_slot = 0;
            let home_room = instructor;
            let enrollment = 14 + 4 * home_room;
            let mut choices = Vec::new();

            for slot in 0..slots {
                for room in (0..rooms).rev() {
                    let capacity = 16 + 4 * room;
                    if capacity < enrollment {
                        continue;
                    }
                    let choice = model.bool_var();
                    choices.push(choice);
                    room_slots[slot * rooms + room].push(choice);
                    instructor_slots[instructor * slots + slot].push(choice);
                    optimum.push(i64::from(slot == home_slot && room == home_room));
                    if slot != preferred_slot {
                        preference.push((choice, 1));
                    }
                }
            }
            model.add(Kind::ExactlyOne(choices));
        }
        for simultaneous in room_slots.into_iter().chain(instructor_slots) {
            if simultaneous.len() > 1 {
                model.add(Kind::AtMostOne(simultaneous));
            }
        }
    }
    model.minimize(preference);
    // Each instructor can use the preferred slot at most once; this
    // assignment gives each instructor that slot exactly once.
    let score = (zones * (sections - sections.div_ceil(slots))) as i64;
    assert_eq!(check(&model, &optimum).unwrap(), [score]);
    let hint = Hint {
        values: optimum.into_iter().map(Some).collect(),
    };
    (model, hint, score)
}

struct Clock {
    start: Instant,
    first: Option<(Duration, i64)>,
}

impl Observer for Clock {
    fn solution(&mut self, tier: usize, _: &[i64], scores: &[i64]) {
        assert_eq!(tier, 0);
        if self.first.is_none() {
            self.first = Some((self.start.elapsed(), scores[0]));
        }
    }
}

fn sample(
    model: &Model,
    hint: Option<&Hint>,
    feasible: bool,
    expected: i64,
) -> (Duration, Duration, i64, u64, usize) {
    let mut clock = Clock {
        start: Instant::now(),
        first: None,
    };
    let result = solve_hinted(
        model,
        Limits {
            threads: Some(1),
            time_ms: Some(30_000),
            ..Limits::default()
        },
        hint,
        &mut clock,
    )
    .unwrap();
    let total = clock.start.elapsed();

    assert_eq!(result.status, Status::Optimal, "{:?}", result.stats);
    assert_eq!(result.tiers[0].value, Some(expected));
    let values = result.values.unwrap();
    assert_eq!(check(model, &values).unwrap(), [expected]);
    let mut kept = 0;
    match (hint, result.hint) {
        (None, None) => {}
        (Some(h), Some(report)) => {
            assert_eq!(report.given, h.values.iter().flatten().count());
            kept = h
                .values
                .iter()
                .zip(&values)
                .filter(|(a, v)| **a == Some(**v))
                .count();
            assert_eq!(report.feasible, feasible);
            assert_eq!(report.objectives, feasible.then(|| vec![expected]));
            assert_eq!(report.kept, Some(kept));
        }
        _ => panic!("hint report presence does not match request"),
    }
    let (first, first_score) = clock.first.expect("no incumbent");
    (first, total, first_score, result.stats.nodes, kept)
}

/// Flip exactly floor(5% * n) Boolean choices spread evenly across the grid.
fn corrupt(hint: &Hint) -> Hint {
    let mut damaged = hint.clone();
    let count = hint.values.len() / 20;
    for value in damaged.values.iter_mut().step_by(20).take(count) {
        *value = value.map(|x| 1 - x);
    }
    damaged
}

/// Spread unsupplied sections across the term, including every column of each.
fn withhold_sections(model: &Model, hint: &Hint) -> Hint {
    let mut partial = hint.clone();
    let groups: Vec<_> = model
        .constraints
        .iter()
        .filter_map(|constraint| {
            if let Kind::ExactlyOne(choices) = &constraint.kind {
                Some(choices)
            } else {
                None
            }
        })
        .collect();
    let count = groups.len() / 20;
    for group in groups.iter().step_by(20).take(count) {
        for &var in *group {
            partial.values[var] = None;
        }
    }
    partial
}

/// The preferred time shares rooms, instructors and equipment. Three sections
/// form a conflict triangle; pairs of triangles compete for a fourth room, and
/// neighboring pods share rooms at the backup times. A half-preferred point
/// is feasible in the relaxation but not as a timetable.
fn interacting(pods: usize) -> (Model, Hint, i64) {
    assert!(pods.is_multiple_of(2));
    let mut model = Model::default();
    let mut capacity = BTreeMap::<_, Vec<_>>::new();
    let mut instructors = BTreeMap::<_, Vec<_>>::new();
    let mut tools = BTreeMap::<_, Vec<_>>::new();
    let mut score = Vec::new();
    let mut seed = Vec::new();
    let mut twice_fractional = Vec::new();
    for pod in 0..pods {
        for section in 0..3 {
            let instructor = (pod, usize::from(section != 0));
            let preferred = if pod.is_multiple_of(2) { 2 } else { 1 };
            let backup = 1 + usize::from(section == 2);
            let selected = if section == preferred { 0 } else { backup };
            let choices = (0..3)
                .map(|slot| {
                    let var = model.bool_var();
                    seed.push(Some(i64::from(slot == selected)));
                    twice_fractional.push(i64::from(slot == 0 || slot == backup));
                    let room = if slot == 0 {
                        if section < 2 { (pod, 0) } else { (pod / 2, 1) }
                    } else {
                        // A shares the next pod's backup room with C; at the
                        // other time the same rooms may host different sections.
                        ((pod + usize::from(section == 0)) % pods, section % 2)
                    };
                    capacity.entry((slot, room)).or_default().push(var);
                    instructors.entry((slot, instructor)).or_default().push(var);
                    if slot == 0 {
                        if section != 1 {
                            tools.entry(pod).or_default().push(var);
                        }
                        score.push((var, -(section as i64 + 2)));
                    }
                    var
                })
                .collect();
            model.add(Kind::ExactlyOne(choices));
        }
    }
    for row in capacity
        .into_values()
        .chain(instructors.into_values())
        .chain(tools.into_values())
    {
        if row.len() > 1 {
            model.add(Kind::AtMostOne(row));
        }
    }
    model.minimize(score);
    let expected = -7 * (pods / 2) as i64;
    assert_eq!(
        check(&model, &seed.iter().copied().flatten().collect::<Vec<_>>()).unwrap(),
        [expected]
    );
    for c in &model.constraints {
        let (row, exact) = match &c.kind {
            Kind::ExactlyOne(row) => (row, true),
            Kind::AtMostOne(row) => (row, false),
            _ => unreachable!(),
        };
        let lhs: i64 = row.iter().map(|&v| twice_fractional[v]).sum();
        assert!(lhs <= 2 && (!exact || lhs == 2));
    }
    let lp_witness: i64 = model.minimize[0]
        .iter()
        .map(|&(v, a)| a * twice_fractional[v])
        .sum();
    assert!(lp_witness < 2 * expected);
    (model, Hint { values: seed }, expected)
}

#[test]
fn timetable_warm_start_is_equivalent() {
    let (model, hint, expected) = timetable(1, 22, 5, 5);
    let damaged = corrupt(&hint);
    let partial = withhold_sections(&model, &hint);
    sample(&model, None, false, expected);
    sample(&model, Some(&hint), true, expected);
    sample(&model, Some(&partial), false, expected);
    sample(&model, Some(&damaged), false, expected);
}

fn profile(
    label: &str,
    model: &Model,
    hint: &Hint,
    expected: i64,
    runs: usize,
) -> [(Duration, Duration); 4] {
    let damaged = corrupt(hint);
    let partial = withhold_sections(model, hint);
    let cases = [
        ("no hint", None, false),
        ("optimal hint", Some(hint), true),
        ("5% of sections withheld", Some(&partial), false),
        ("5% of values flipped", Some(&damaged), false),
    ];
    eprintln!(
        "{label}: {} Boolean choices, {} constraints, optimum {expected}",
        model.vars.len(),
        model.constraints.len()
    );

    // Interleave modes so short-term load does not always affect the same case.
    let mut best = [(Duration::MAX, Duration::MAX); 4];
    for _ in 0..runs {
        for (i, &(label, input, feasible)) in cases.iter().enumerate() {
            let (first, total, first_score, nodes, kept) = sample(model, input, feasible, expected);
            let given = input.map_or(0, |h| h.values.iter().flatten().count());
            eprintln!(
                "{label}: first={first:?} (score {first_score}), total={total:?}, nodes={nodes}, kept={kept}/{given}"
            );
            best[i].0 = best[i].0.min(first);
            best[i].1 = best[i].1.min(total);
        }
    }
    for ((label, _, _), (first, total)) in cases.into_iter().zip(best) {
        eprintln!("{label} (best of {runs}): first={first:?} total={total:?}");
    }
    best
}

// cargo test --release --locked -p latticeworks --test timetable_hint timetable_warm_start_profile -- --nocapture
#[test]
#[cfg_attr(debug_assertions, ignore = "release-only wall-clock profile")]
fn timetable_warm_start_profile() {
    let (model, hint, expected) = timetable(3, 528, 22, 26);
    let best = profile(
        "large independent-zone timetable",
        &model,
        &hint,
        expected,
        3,
    );
    assert!(
        best[1].0 < best[0].0 / 4,
        "feasible hint must yield the first incumbent at least 4× faster: {best:?}"
    );
    assert!(
        best[2].0 < best[0].0 / 4,
        "whole-section partial hint must give a checked incumbent before exact LP: {best:?}"
    );
    let (model, hint, expected) = interacting(16);
    let tighter = profile("interacting timetable", &model, &hint, expected, 3);
    assert!(
        tighter[0].0 < tighter[0].1 / 4,
        "the interacting fixture must exercise search after its first incumbent: {tighter:?}"
    );
}
