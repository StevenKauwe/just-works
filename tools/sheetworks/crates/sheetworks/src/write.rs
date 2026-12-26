//! Planning write-back: which cells to set so the workbook shows new values. Only cells a plugin maps are ever
//! written, plus the headers of knob and result columns it adds after the table's last column. The plan is a list
//! of cells; whatever holds the workbook (a spreadsheet engine) applies it. A plan also records each cell it writes
//! in the hidden record sheet ([`RECORD_SHEET`]), so the next run can tell the engine's own values from a person's
//! edits, and the record travels with the workbook.
use crate::cells::{Cell, RECORD_SHEET, Workbook, a1, address};
use crate::parse;
use crate::plugin::Plugin;
use crate::run::{Extract, KnobState, Problem, kind_of, locate, run};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The format tag of a write plan.
pub const PLAN_FORMAT: &str = "sheetworks.writes/1";

/// Set one field of one row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Update {
    pub entity: String,
    /// The row's key, as the extract gives it.
    pub key: String,
    pub field: String,
    /// The parsed value; `null` clears the cell.
    pub value: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub format: String,
    pub writes: Vec<CellWrite>,
    /// Sheets to keep hidden: the record sheet, when the plan writes to it. Create a sheet that is missing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hide: Vec<String>,
    /// Updates that could not be planned; the rest still are.
    pub problems: Vec<Problem>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CellWrite {
    pub sheet: String,
    /// The cell in A1 form, without the sheet.
    pub cell: String,
    /// The cell with its sheet, as a formula names it.
    pub address: String,
    /// `null` clears the cell. Text is always text: write it as a literal, never as a formula.
    pub value: Option<Cell>,
}

/// Plan the cells that make the workbook show `updates`. An update is refused, and named in the plan's problems,
/// when its row cannot be told apart (an empty key, or a key more than one row has), when its field has no column
/// or its value does not fit, or when another update in the same plan wants a different value in the same cell.
/// The rest are still planned.
pub fn plan(plugin_json: &str, wb: &Workbook, updates: &[Update]) -> Result<Plan, String> {
    let plugin = Plugin::from_json(plugin_json)?;
    let extract = run(plugin_json, wb)?;
    Ok(plan_extract(&plugin, &extract, wb, updates))
}

/// [`plan`], for a workbook already read: `extract` is what `plugin` read from `wb`.
fn plan_extract(plugin: &Plugin, extract: &Extract, wb: &Workbook, updates: &[Update]) -> Plan {
    let mut problems = Vec::new();
    // (sheet, row, col) -> value; a BTreeMap keeps the plan in sheet, row, column order.
    let mut cells: BTreeMap<(String, usize, usize), Option<Cell>> = BTreeMap::new();
    let mut clashes: BTreeSet<(String, usize, usize)> = BTreeSet::new();
    let mut put = |at: (String, usize, usize),
                   value: Option<Cell>,
                   problems: &mut Vec<Problem>,
                   who: Problem| {
        match cells.get(&at) {
            Some(old) if *old != value => {
                problems.push(Problem {
                    cell: Some(address(&at.0, at.1, at.2)),
                    message: "two updates want different values in this cell; neither is planned"
                        .into(),
                    ..who
                });
                clashes.insert(at);
            }
            _ => {
                cells.insert(at, value);
            }
        }
    };
    // The next free column of each sheet, shared by every table on it, so two tables never claim the same one.
    let mut next_free: BTreeMap<String, usize> = BTreeMap::new();
    for table in &plugin.tables {
        let mine: Vec<&Update> = updates
            .iter()
            .filter(|u| u.entity == table.entity)
            .collect();
        if mine.is_empty() {
            continue;
        }
        let table_problem = |message: String| Problem {
            entity: table.entity.clone(),
            cell: None,
            field: None,
            message,
        };
        let layout = match locate(table, wb) {
            Ok(l) => l,
            Err(message) => {
                problems.push(table_problem(message));
                continue;
            }
        };
        let sheet = &layout.sheet.name;
        // Key -> every row that has it.
        let mut rows: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for t in extract.tables.iter().filter(|t| t.entity == table.entity) {
            for r in t.rows.iter().filter(|r| !r.key.is_empty()) {
                rows.entry(r.key.as_str()).or_default().push(r.row);
            }
        }
        // Knob and result columns the workbook lacks go after the sheet's last used column, in the plugin's order.
        let mut cols = layout.cols.clone();
        let next = next_free
            .entry(sheet.clone())
            .or_insert_with(|| layout.sheet.width());
        for (field, label) in table
            .knobs
            .iter()
            .map(|k| (&k.field, &k.label))
            .chain(table.results.iter().map(|r| (&r.field, &r.label)))
        {
            if !cols.contains_key(field) && mine.iter().any(|u| &u.field == field) {
                cols.insert(field.clone(), *next);
                put(
                    (sheet.clone(), layout.header, *next),
                    Some(Cell::Text(label.clone())),
                    &mut problems,
                    Problem {
                        field: Some(field.clone()),
                        ..table_problem(String::new())
                    },
                );
                *next += 1;
            }
        }
        for u in mine {
            let problem = |message: String| Problem {
                entity: u.entity.clone(),
                cell: None,
                field: Some(u.field.clone()),
                message,
            };
            let (Some(kind), Some(&col)) = (kind_of(table, &u.field), cols.get(&u.field)) else {
                problems.push(problem(format!(
                    "{:?} is not a column of this workbook",
                    u.field
                )));
                continue;
            };
            let row = match rows.get(u.key.as_str()).map(Vec::as_slice) {
                Some(&[row]) => row - 1,
                Some(many) => {
                    let list: Vec<String> = many.iter().map(usize::to_string).collect();
                    problems.push(problem(format!(
                        "key {:?} is on rows {}: make the key unique before writing back",
                        u.key,
                        list.join(", ")
                    )));
                    continue;
                }
                None if u.key.is_empty() => {
                    problems.push(problem("an update needs a key".into()));
                    continue;
                }
                None => {
                    problems.push(problem(format!("no row with key {:?}", u.key)));
                    continue;
                }
            };
            match parse::format(kind, &u.value) {
                Ok(cell) => put(
                    (sheet.clone(), row, col),
                    cell,
                    &mut problems,
                    problem(String::new()),
                ),
                Err(e) => problems.push(problem(e)),
            }
        }
    }
    for at in &clashes {
        cells.remove(at);
    }
    let hide = record(wb, &mut cells);
    problems.sort();
    problems.dedup();
    Plan {
        format: PLAN_FORMAT.into(),
        writes: cells
            .into_iter()
            .map(|((sheet, row, col), value)| CellWrite {
                cell: a1(row, col),
                address: address(&sheet, row, col),
                sheet,
                value,
            })
            .collect(),
        hide,
        problems,
    }
}

/// Add the record sheet's rows for every cell the plan writes, so the workbook remembers them. Returns the sheets
/// to hide.
fn record(
    wb: &Workbook,
    cells: &mut BTreeMap<(String, usize, usize), Option<Cell>>,
) -> Vec<String> {
    let written = wb.written();
    let record = wb.sheets.iter().find(|s| s.name == RECORD_SHEET);
    let mut next = record.map_or(0, |s| s.rows.len()).max(1);
    let mut rows = Vec::new();
    for ((sheet, row, col), value) in cells.iter() {
        let cell = a1(*row, *col);
        let json = serde_json::to_string(value).unwrap_or_else(|_| "null".into());
        match written.get(&(sheet.clone(), cell.clone())) {
            Some((_, old)) if old == value => {}
            Some(&(r, _)) => rows.push((r, None, json)),
            None => {
                rows.push((next, Some((sheet.clone(), cell)), json));
                next += 1;
            }
        }
    }
    if rows.is_empty() {
        return Vec::new();
    }
    let header_missing = record.is_none_or(|s| s.get(0, 0).is_none());
    if header_missing {
        for (c, h) in ["sheet", "cell", "value"].into_iter().enumerate() {
            cells.insert((RECORD_SHEET.into(), 0, c), Some(Cell::Text(h.into())));
        }
    }
    for (r, new, json) in rows {
        if let Some((sheet, cell)) = new {
            cells.insert((RECORD_SHEET.into(), r, 0), Some(Cell::Text(sheet)));
            cells.insert((RECORD_SHEET.into(), r, 1), Some(Cell::Text(cell)));
        }
        cells.insert((RECORD_SHEET.into(), r, 2), Some(Cell::Text(json)));
    }
    vec![RECORD_SHEET.into()]
}

/// Plan the cells that show every assumed knob in its column: what a first import writes so a person can see and
/// overrule each guess.
pub fn overlay(plugin_json: &str, wb: &Workbook) -> Result<Plan, String> {
    let plugin = Plugin::from_json(plugin_json)?;
    let extract = run(plugin_json, wb)?;
    let updates: Vec<Update> = extract
        .tables
        .iter()
        .flat_map(|t| {
            t.rows.iter().flat_map(move |r| {
                r.knobs
                    .iter()
                    .filter(|(_, k)| k.state == KnobState::Assumed)
                    .map(move |(field, k)| Update {
                        entity: t.entity.clone(),
                        key: r.key.clone(),
                        field: field.clone(),
                        value: k.value.clone(),
                    })
            })
        })
        .collect();
    Ok(plan_extract(&plugin, &extract, wb, &updates))
}
