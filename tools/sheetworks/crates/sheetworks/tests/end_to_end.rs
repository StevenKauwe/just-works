//! The example plugin and workbook in `tools/sheetworks/examples`, through a whole round: read, show the guesses,
//! a person changes cells, read again.
use serde_json::{Value, json};
use sheetworks::cells::{Cell, Workbook};
use sheetworks::run::KnobState;
use sheetworks::{Update, plan, run};

const PLUGIN: &str = include_str!("../../../examples/events.plugin.json");
const CELLS: &str = include_str!("../../../examples/events.cells.json");

fn workbook() -> Workbook {
    Workbook::from_json(CELLS).unwrap()
}

/// Apply a plan the way a spreadsheet engine would.
fn apply(wb: &mut Workbook, plan: &sheetworks::Plan) {
    for w in &plan.writes {
        let sheet = wb.sheets.iter_mut().find(|s| s.name == w.sheet).unwrap();
        let col = w
            .cell
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .fold(0, |n, c| n * 26 + (c as usize - 'A' as usize + 1))
            - 1;
        let row: usize = w
            .cell
            .trim_start_matches(|c: char| c.is_ascii_alphabetic())
            .parse::<usize>()
            .unwrap()
            - 1;
        if sheet.rows.len() <= row {
            sheet.rows.resize(row + 1, Vec::new());
        }
        let r = &mut sheet.rows[row];
        if r.len() <= col {
            r.resize(col + 1, None);
        }
        r[col] = w.value.clone();
    }
}

fn set(wb: &mut Workbook, sheet: &str, row: usize, col: usize, v: Cell) {
    let s = wb.sheets.iter_mut().find(|s| s.name == sheet).unwrap();
    if s.rows[row].len() <= col {
        s.rows[row].resize(col + 1, None);
    }
    s.rows[row][col] = Some(v);
}

#[test]
fn reads_the_table() {
    let x = run(PLUGIN, &workbook()).unwrap();
    let t = &x.tables[0];
    assert_eq!((t.sheet.as_str(), t.header_row), ("Events 2027", 2));
    assert_eq!(
        t.rows.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
        ["1001", "1002", "1003", "1005"]
    );
    assert_eq!(t.skipped, [6]);
    let first = &t.rows[0];
    assert_eq!(first.fields["days"], json!("MWF"));
    assert_eq!(first.fields["start"], json!("09:00"));
    assert_eq!(first.fields["end"], json!("09:50"));
    assert_eq!(first.cells["start"], "'Events 2027'!D3");
    assert_eq!(t.rows[1].fields["days"], json!("TR"));
    assert_eq!(t.rows[1].fields["start"], json!("13:30"));
    // The script's field, and the knob it feeds.
    assert_eq!(t.rows[2].fields["online"], json!(true));
    assert_eq!(t.rows[2].derived, ["online"]);
    let needs = |i: usize| {
        (
            t.rows[i].knobs["needs_venue"].value.clone(),
            t.rows[i].knobs["needs_venue"].state,
        )
    };
    assert_eq!(needs(0), (json!(true), KnobState::Assumed));
    assert_eq!(needs(1), (json!(false), KnobState::Assumed));
    assert_eq!(needs(2), (json!(false), KnobState::Assumed));
    // One unreadable cell, named.
    assert_eq!(x.problems.len(), 1);
    assert_eq!(x.problems[0].cell.as_deref(), Some("'Events 2027'!D7"));
    assert_eq!(t.rows[3].fields["start"], Value::Null);
}

#[test]
fn the_same_inputs_give_the_same_bytes() {
    let a = sheetworks::run_json(PLUGIN, CELLS).unwrap();
    let b = sheetworks::run_json(PLUGIN, CELLS).unwrap();
    assert_eq!(a, b);
    assert!(a.contains(&sheetworks::sha256_hex(PLUGIN.as_bytes())));
}

#[test]
fn a_round_with_a_person_in_it() {
    let mut wb = workbook();
    // First import: every guess shown in its own column, after the table.
    let overlay: sheetworks::Plan =
        serde_json::from_str(&sheetworks::overlay_json(PLUGIN, CELLS).unwrap()).unwrap();
    assert_eq!(overlay.writes[0].address, "'Events 2027'!H2");
    assert_eq!(
        overlay.writes[0].value,
        Some(Cell::Text("Plan: needs a venue?".into()))
    );
    assert_eq!(overlay.writes.len(), 5, "a header and four guesses");
    apply(&mut wb, &overlay);
    let x = run(PLUGIN, &wb).unwrap();
    let t = &x.tables[0];
    assert_eq!(t.columns["needs_venue"], "H");
    assert!(
        t.rows
            .iter()
            .all(|r| r.knobs["needs_venue"].state == KnobState::Assumed),
        "a written guess is still a guess"
    );
    assert_eq!(
        t.rows[0].knobs["needs_venue"].cell.as_deref(),
        Some("'Events 2027'!H3")
    );

    // A planner's choices go into result columns, in the sheet's own time format.
    let updates = vec![
        Update {
            entity: "bookings".into(),
            key: "1001".into(),
            field: "assigned_venue".into(),
            value: json!("Hall A"),
        },
        Update {
            entity: "bookings".into(),
            key: "1001".into(),
            field: "assigned_start".into(),
            value: json!("09:00"),
        },
    ];
    let p = plan(PLUGIN, &wb, &updates).unwrap();
    assert!(p.problems.is_empty(), "{:?}", p.problems);
    let shown: Vec<(&str, Option<&Cell>)> = p
        .writes
        .iter()
        .map(|w| (w.address.as_str(), w.value.as_ref()))
        .collect();
    assert_eq!(
        shown,
        [
            ("'Events 2027'!I2", Some(&Cell::Text("Plan: venue".into()))),
            ("'Events 2027'!J2", Some(&Cell::Text("Plan: start".into()))),
            ("'Events 2027'!I3", Some(&Cell::Text("Hall A".into()))),
            ("'Events 2027'!J3", Some(&Cell::Text("9:00 AM".into()))),
        ]
    );
    apply(&mut wb, &p);

    // A person overrules a guess and types a time for another booking: a set knob and a pin.
    set(&mut wb, "Events 2027", 3, 7, Cell::Text("Yes".into()));
    set(&mut wb, "Events 2027", 4, 9, Cell::Text("10:00 AM".into()));
    let x = run(PLUGIN, &wb).unwrap();
    let t = &x.tables[0];
    assert_eq!(t.rows[1].knobs["needs_venue"].state, KnobState::Set);
    assert_eq!(t.rows[1].knobs["needs_venue"].value, json!(true));
    assert_eq!(t.rows[0].pins["assigned_start"].value, json!("09:00"));
    assert_eq!(t.rows[2].pins["assigned_start"].value, json!("10:00"));
    assert_eq!(t.rows[2].pins["assigned_start"].cell, "'Events 2027'!J5");
}

#[test]
fn bad_updates_are_named_and_the_rest_still_planned() {
    let updates = vec![
        Update {
            entity: "bookings".into(),
            key: "9999".into(),
            field: "location".into(),
            value: json!("X"),
        },
        Update {
            entity: "bookings".into(),
            key: "1001".into(),
            field: "nope".into(),
            value: json!("X"),
        },
        Update {
            entity: "bookings".into(),
            key: "1001".into(),
            field: "start".into(),
            value: json!("9am"),
        },
        Update {
            entity: "bookings".into(),
            key: "1002".into(),
            field: "location".into(),
            value: json!("Studio 2"),
        },
        Update {
            entity: "bookings".into(),
            key: "1002".into(),
            field: "days".into(),
            value: Value::Null,
        },
    ];
    let p = plan(PLUGIN, &workbook(), &updates).unwrap();
    assert_eq!(p.problems.len(), 3, "{:?}", p.problems);
    let shown: Vec<(&str, Option<&Cell>)> = p
        .writes
        .iter()
        .map(|w| (w.address.as_str(), w.value.as_ref()))
        .collect();
    assert_eq!(
        shown,
        [
            ("'Events 2027'!C4", None),
            ("'Events 2027'!F4", Some(&Cell::Text("Studio 2".into())))
        ]
    );
}

#[test]
fn a_missing_sheet_or_column_is_a_problem_not_a_crash() {
    let mut wb = workbook();
    wb.sheets[1].rows[1][1] = Some(Cell::Text("Title".into()));
    let x = run(PLUGIN, &wb).unwrap();
    assert!(x.tables.is_empty());
    assert!(
        x.problems[0].message.contains("no header row"),
        "{:?}",
        x.problems
    );
    wb.sheets.remove(1);
    let x = run(PLUGIN, &wb).unwrap();
    assert_eq!(x.problems[0].message, "no sheet matches");
}
