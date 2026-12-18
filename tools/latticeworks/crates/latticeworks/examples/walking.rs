//! Two required courses on one day. A shares an instructor with its
//! neighbors. B shares a core student group with its neighbors. The two
//! courses also have a directed minimum gap. All route data is synthetic.
use latticeworks::{Constraint, Expr, Kind, Model, Status, check, l2_regularized_costs, solve};

const DURATION: i64 = 45;
const HOUR: i64 = 60;

struct Options {
    starts: Expr,
    walks: Expr,
    rooms: Vec<&'static str>,
}

// Each course fits between fixed meetings at West and East. Garden opens
// ten minutes after the preceding meeting. The following one starts an
// hour after the preceding one ends. All candidate gaps are 5 or 10 minutes.
fn options(m: &mut Model, course: &str, previous_end: i64) -> Options {
    let mut starts = vec![];
    let mut walks = vec![];
    let mut rooms = vec![];
    // Offset, room, then (metres, verified minutes) for each directed leg.
    for (offset, room, incoming, outgoing) in [
        (5, "West", (0, 0), (400, 7)),
        (10, "West", (0, 0), (400, 7)),
        (10, "Garden", (220, 4), (220, 4)),
    ] {
        let v = m.bool_var();
        let start = previous_end + offset;
        starts.push((v, start));
        rooms.push(room);
        if incoming.1 > offset || outgoing.1 > HOUR - offset - DURATION {
            // A verified impossible walk stays forbidden at every weight.
            let ban = Kind::Linear {
                terms: vec![(v, 1)],
                lo: 0,
                hi: 0,
            };
            m.add(Constraint::from(ban).named(format!("{course} walk at minute {start}")));
        }
        walks.extend([(v, incoming.0), (v, outgoing.0)]);
    }
    let choices = starts.iter().map(|&(v, _)| v).collect();
    m.add(Constraint::from(Kind::ExactlyOne(choices)).named(format!("place {course}")));
    Options {
        starts,
        walks,
        rooms,
    }
}

fn joint(faculty: (u64, u64), core: (u64, u64)) -> Result<(Model, Options, Options), String> {
    let mut m = Model::default();
    let a = options(&mut m, "A", 9 * HOUR);
    let b = options(&mut m, "B", 10 * HOUR + 45);
    let ends: Expr = a.starts.iter().map(|&(v, t)| (v, t + DURATION)).collect();
    m.add(
        m.delta_range(&ends, &b.starts, 60, None)?
            .named("B at least 60 min after A"),
    );
    // Each route contributes its own cost. The core tier breaks faculty ties.
    m.minimize(l2_regularized_costs(&a.walks, faculty.0, faculty.1)?);
    m.minimize(l2_regularized_costs(&b.walks, core.0, core.1)?);
    Ok((m, a, b))
}

fn weight(s: &str) -> Result<(u64, u64), String> {
    let (p, q) = s.split_once('/').ok_or("expected p/q")?;
    Ok((
        p.parse().map_err(|_| "bad numerator")?,
        q.parse().map_err(|_| "bad denominator")?,
    ))
}

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if !(args.len() == 2 || (args.len() == 3 && args[2] == "--model")) {
        return Err("usage: walking FACULTY_P/Q CORE_P/Q [--model]".into());
    }
    let (m, a, b) = joint(weight(&args[0])?, weight(&args[1])?)?;
    if args.len() == 3 {
        println!(
            "{}",
            serde_json::to_string_pretty(&m).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let result = solve(&m, Default::default())?;
    if result.status != Status::Optimal {
        return Err(format!("{:?} {:?}", result.status, result.core));
    }
    let values = result.values.as_deref().ok_or("missing assignment")?;
    let scores = check(&m, values)?;
    for (i, (name, opts)) in [("A", a), ("B", b)].into_iter().enumerate() {
        for (&(v, t), room) in opts.starts.iter().zip(opts.rooms) {
            if values[v] == 1 {
                println!(
                    "{name}  {:02}:{:02}  {room}  scaled cost {}",
                    t / HOUR,
                    t % HOUR,
                    scores[i]
                );
            }
        }
    }
    Ok(())
}

#[test]
fn both_weights_change_joint_decisions_and_pins_can_explain_a_conflict() {
    for (faculty, core, want) in [
        (0, 0, [0, 3]),
        (0, 1, [0, 5]),
        (1, 0, [2, 5]),
        (1, 1, [2, 5]),
    ] {
        let (m, _, _) = joint((faculty, 100), (core, 100)).unwrap();
        let s = solve(&m, Default::default()).unwrap();
        assert_eq!(s.status, Status::Optimal);
        let x = s.values.unwrap();
        assert!(want.iter().all(|&v| x[v] == 1));
        assert_eq!(
            check(&m, &x).unwrap(),
            s.tiers.iter().map(|t| t.bound.unwrap()).collect::<Vec<_>>()
        );
    }
    let (mut m, _, _) = joint((1, 100), (1, 100)).unwrap();
    // 09:10 + 45 minutes to 10:50 leaves only 55 minutes.
    for (v, name) in [(2, "pin A late"), (3, "pin B early")] {
        m.add(Constraint::from(Kind::ExactlyOne(vec![v])).named(name));
    }
    let s = solve(&m, Default::default()).unwrap();
    assert_eq!(s.status, Status::Infeasible);
    assert!(s.core_minimal);
    assert!(s.core.iter().any(|s| s == "B at least 60 min after A"));
    assert!(s.core.iter().any(|s| s == "pin A late"));
    assert!(s.core.iter().any(|s| s == "pin B early"));
}
