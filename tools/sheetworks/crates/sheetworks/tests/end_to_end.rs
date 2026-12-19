//! The example plugin and workbook in `tools/sheetworks/examples`, through a whole round: read, show the guesses,
//! a person changes cells, read again.
use serde_json::{Value, json};
use sheetworks::cells::{Cell, Workbook};
use sheetworks::run::{KnobState, ResultState};
use sheetworks::{Update, plan, run};

const PLUGIN: &str = include_str!("../../../examples/events.plugin.json");
const CELLS: &str = include_str!("../../../examples/events.cells.json");

fn workbook() -> Workbook {
    Workbook::from_json(CELLS).unwrap()
}

/// A plan's writes to the workbook's own sheets, without the record sheet's.
fn mine(p: &sheetworks::Plan) -> Vec<&sheetworks::write::CellWrite> {
    p.writes
        .iter()
        .filter(|w| w.sheet != "_sheetworks")
        .collect()
}

/// Apply a plan the way a spreadsheet engine would.
fn apply(wb: &mut Workbook, plan: &sheetworks::Plan) {
    for w in &plan.writes {
        if !wb.sheets.iter().any(|s| s.name == w.sheet) {
            wb.sheets.push(sheetworks::cells::Sheet {
                name: w.sheet.clone(),
                rows: Vec::new(),
            });
        }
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
    // Nothing is stripped: every column under a header comes along as the workbook has it.
    assert_eq!(first.source.len(), 7);
    assert_eq!(first.source["Location"], Cell::Text("Hall A".into()));
    assert_eq!(first.source["Start Time"], Cell::Number(0.375));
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
    assert_eq!(mine(&overlay)[0].address, "'Events 2027'!H2");
    assert_eq!(
        mine(&overlay)[0].value,
        Some(Cell::Text("Plan: needs a venue?".into()))
    );
    assert_eq!(mine(&overlay).len(), 5, "a header and four guesses");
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
        .filter(|w| w.sheet != "_sheetworks")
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
    let start = |i: usize| &t.rows[i].results["assigned_start"];
    assert_eq!(
        (&start(0).value, start(0).state),
        (&json!("09:00"), ResultState::Written)
    );
    assert_eq!(
        (&start(2).value, start(2).state),
        (&json!("10:00"), ResultState::Pinned)
    );
    assert_eq!(start(2).cell, "'Events 2027'!J5");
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
        .filter(|w| w.sheet != "_sheetworks")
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

fn overlay(plugin: &str, wb: &Workbook) -> sheetworks::Plan {
    plan(
        plugin,
        wb,
        &sheetworks::write::assumed_knobs(plugin, wb).unwrap(),
    )
    .unwrap()
}

fn written(p: &sheetworks::Plan) -> Vec<(&str, Option<&Cell>)> {
    mine(p)
        .into_iter()
        .map(|w| (w.address.as_str(), w.value.as_ref()))
        .collect()
}

#[test]
fn rows_that_cannot_be_told_apart_are_never_written() {
    let mut wb = workbook();
    set(&mut wb, "Events 2027", 6, 0, Cell::Number(1001.0)); // 1005 becomes a second 1001
    wb.sheets[1].rows[3][0] = None; // 1002 loses its key
    let p = overlay(PLUGIN, &wb);
    let cells: Vec<&str> = written(&p).iter().map(|w| w.0).collect();
    // Only 1003 (row 5) is told apart; the header and its knob are all that is written.
    assert_eq!(cells, ["'Events 2027'!H2", "'Events 2027'!H5"]);
    let messages: Vec<&str> = p.problems.iter().map(|p| p.message.as_str()).collect();
    assert!(
        messages.contains(&"key \"1001\" is on rows 3, 7: make the key unique before writing back"),
        "{messages:?}"
    );
    assert!(messages.contains(&"an update needs a key"), "{messages:?}");
}

#[test]
fn two_tables_on_one_sheet_get_their_own_new_columns() {
    let mut plugin: Value = serde_json::from_str(PLUGIN).unwrap();
    let mut second = plugin["tables"][0].clone();
    second["entity"] = json!("staffing");
    second["knobs"][0]["field"] = json!("needs_staff");
    second["knobs"][0]["label"] = json!("Plan: staff?");
    plugin["tables"].as_array_mut().unwrap().push(second);
    let plugin = plugin.to_string();
    let p = overlay(&plugin, &workbook());
    assert!(p.problems.is_empty(), "{:?}", p.problems);
    let shown = written(&p);
    assert!(shown.contains(&(
        "'Events 2027'!H2",
        Some(&Cell::Text("Plan: needs a venue?".into()))
    )));
    assert!(shown.contains(&("'Events 2027'!I2", Some(&Cell::Text("Plan: staff?".into())))));
    assert_eq!(shown.len(), 2 + 2 * 4); // two headers, two knobs on each of four rows
}

#[test]
fn two_updates_for_one_cell_plan_neither() {
    let update = |v: &str| Update {
        entity: "bookings".into(),
        key: "1001".into(),
        field: "location".into(),
        value: json!(v),
    };
    let p = plan(PLUGIN, &workbook(), &[update("Hall A"), update("Studio 2")]).unwrap();
    assert!(mine(&p).is_empty(), "{:?}", p.writes);
    assert_eq!(p.problems.len(), 1);
    assert_eq!(p.problems[0].cell.as_deref(), Some("'Events 2027'!F3"));
    // The same value twice is one write, not a clash.
    let p = plan(PLUGIN, &workbook(), &[update("Hall A"), update("Hall A")]).unwrap();
    assert_eq!(mine(&p).len(), 1);
}

#[test]
fn a_bad_edit_is_kept_and_named_never_written_over() {
    let mut wb = workbook();
    let first = overlay(PLUGIN, &wb);
    apply(&mut wb, &first);
    set(&mut wb, "Events 2027", 2, 7, Cell::Text("maybe".into()));
    let x = run(PLUGIN, &wb).unwrap();
    let knob = &x.tables[0].rows[0].knobs["needs_venue"];
    assert_eq!(
        (&knob.value, knob.state),
        (&json!("maybe"), KnobState::Invalid)
    );
    assert_eq!(x.problems.len(), 2, "{:?}", x.problems); // "about nine", and this one
    assert!(
        x.problems
            .iter()
            .any(|p| p.cell.as_deref() == Some("'Events 2027'!H3"))
    );
    let again = overlay(PLUGIN, &wb);
    assert!(
        again.writes.iter().all(|w| w.address != "'Events 2027'!H3"),
        "{:?}",
        again.writes
    );
}

#[test]
fn a_guess_follows_its_rule_until_a_person_changes_it() {
    let mut wb = workbook();
    let first = overlay(PLUGIN, &wb);
    apply(&mut wb, &first);
    // 1001 loses its location: the guess changes, and the written "Yes" is still the engine's, so it is updated.
    wb.sheets[1].rows[2][5] = None;
    let x = run(PLUGIN, &wb).unwrap();
    let knob = &x.tables[0].rows[0].knobs["needs_venue"];
    assert_eq!(
        (&knob.value, knob.state),
        (&json!(false), KnobState::Assumed)
    );
    assert_eq!(
        written(&overlay(PLUGIN, &wb))
            .into_iter()
            .find(|w| w.0 == "'Events 2027'!H3"),
        Some(("'Events 2027'!H3", Some(&Cell::Text("No".into()))))
    );
}

#[test]
fn the_record_of_what_was_written_travels_in_the_workbook() {
    let mut wb = workbook();
    let first = overlay(PLUGIN, &wb);
    assert_eq!(first.hide, ["_sheetworks"]);
    apply(&mut wb, &first);
    let record = wb.sheets.iter().find(|s| s.name == "_sheetworks").unwrap();
    assert_eq!(
        record.rows[0],
        ["sheet", "cell", "value"].map(|h| Some(Cell::Text(h.into())))
    );
    // One record row per cell the overlay wrote: the header and four knobs.
    assert_eq!(
        record.rows.len(),
        1 + first
            .writes
            .iter()
            .filter(|w| w.sheet != "_sheetworks")
            .filter(|w| w.sheet != "_sheetworks")
            .count()
    );
    // The same overlay again changes no record.
    let again = overlay(PLUGIN, &wb);
    assert!(
        again.writes.iter().all(|w| w.sheet != "_sheetworks"),
        "{:?}",
        again.writes
    );
    assert!(again.hide.is_empty());
    // A workbook that lost its record sheet reads every written value as a person's.
    let mut bare = wb.clone();
    bare.sheets.retain(|s| s.name != "_sheetworks");
    bare.sheets[1].rows[2][5] = None; // the guess for 1001 would change
    let x = run(PLUGIN, &bare).unwrap();
    assert_eq!(
        x.tables[0].rows[0].knobs["needs_venue"].state,
        KnobState::Set
    );
}
