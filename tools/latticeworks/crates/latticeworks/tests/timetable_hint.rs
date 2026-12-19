use std::time::{Duration, Instant};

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
    first: Option<Duration>,
}

impl Observer for Clock {
    fn solution(&mut self, tier: usize, _: &[i64], _: &[i64]) {
        assert_eq!(tier, 0);
        if self.first.is_none() {
            self.first = Some(self.start.elapsed());
        }
    }
}

fn sample(
    model: &Model,
    hint: Option<&Hint>,
    feasible: bool,
    expected: i64,
) -> (Duration, Duration) {
    let mut clock = Clock {
        start: Instant::now(),
        first: None,
    };
    let result = solve_hinted(
        model,
        Limits {
            threads: Some(1),
            time_ms: Some(60_000),
            ..Limits::default()
        },
        hint,
        &mut clock,
    )
    .unwrap();
    let total = clock.start.elapsed();

    assert_eq!(result.status, Status::Optimal);
    assert_eq!(result.tiers[0].value, Some(expected));
    assert_eq!(check(model, &result.values.unwrap()).unwrap(), [expected]);
    match (hint, result.hint) {
        (None, None) => {}
        (Some(_), Some(report)) => {
            assert_eq!(report.given, model.vars.len());
            assert_eq!(report.feasible, feasible);
            assert_eq!(report.objectives, feasible.then(|| vec![expected]));
        }
        _ => panic!("hint report presence does not match request"),
    }
    (clock.first.expect("no incumbent"), total)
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

#[test]
fn timetable_warm_start_is_equivalent() {
    let (model, hint, expected) = timetable(1, 8, 5, 3);
    let damaged = corrupt(&hint);
    sample(&model, None, false, expected);
    sample(&model, Some(&hint), true, expected);
    sample(&model, Some(&damaged), false, expected);
}

// cargo test --release --locked -p latticeworks --test timetable_hint timetable_warm_start_profile -- --nocapture
#[test]
#[cfg_attr(debug_assertions, ignore = "release-only wall-clock profile")]
fn timetable_warm_start_profile() {
    const RUNS: usize = 3;
    let (model, hint, expected) = timetable(3, 528, 22, 26);
    let damaged = corrupt(&hint);
    let cases = [
        ("no hint", None, false),
        ("optimal hint", Some(&hint), true),
        ("5% of values flipped", Some(&damaged), false),
    ];
    eprintln!(
        "{} Boolean choices, {} constraints, optimum {expected}",
        model.vars.len(),
        model.constraints.len()
    );

    // Interleave modes so short-term load does not always affect the same case.
    let mut best = [(Duration::MAX, Duration::MAX); 3];
    for _ in 0..RUNS {
        for (i, &(label, input, feasible)) in cases.iter().enumerate() {
            let (first, total) = sample(&model, input, feasible, expected);
            eprintln!("{label}: first={first:?} total={total:?}");
            best[i].0 = best[i].0.min(first);
            best[i].1 = best[i].1.min(total);
        }
    }
    for ((label, _, _), (first, total)) in cases.into_iter().zip(best) {
        eprintln!("{label} (best of {RUNS}): first={first:?} total={total:?}");
    }
    assert!(
        best[1].0 < best[0].0 / 4,
        "feasible hint must yield the first incumbent at least 4× faster: {best:?}"
    );
}
