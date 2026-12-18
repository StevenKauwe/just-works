//! Planning write-back: which cells to set so the workbook shows new values. Only cells a plugin maps are ever
//! written, plus the headers of knob and result columns it adds after the table's last column. The plan is a list
//! of cells; whatever holds the workbook (a spreadsheet engine) applies it.
use crate::cells::{Cell, Workbook, a1, address};
use crate::parse;
use crate::plugin::Plugin;
use crate::run::{KnobState, Problem, kind_of, locate, run};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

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

/// Plan the cells that make the workbook show `updates`.
pub fn plan(plugin_json: &str, wb: &Workbook, updates: &[Update]) -> Result<Plan, String> {
    let plugin = Plugin::from_json(plugin_json)?;
    let extract = run(plugin_json, wb)?;
    let mut problems = Vec::new();
    // (sheet, row, col) -> value; a BTreeMap keeps the plan in sheet, row, column order.
    let mut cells: BTreeMap<(String, usize, usize), Option<Cell>> = BTreeMap::new();
    for table in &plugin.tables {
        let mine: Vec<&Update> = updates
            .iter()
            .filter(|u| u.entity == table.entity)
            .collect();
        if mine.is_empty() {
            continue;
        }
        let layout = match locate(table, wb) {
            Ok(l) => l,
            Err(message) => {
                problems.push(Problem {
                    entity: table.entity.clone(),
                    cell: None,
                    field: None,
                    message,
                });
                continue;
            }
        };
        let sheet = &layout.sheet.name;
        let rows: BTreeMap<&str, usize> = extract
            .tables
            .iter()
            .filter(|t| t.entity == table.entity)
            .flat_map(|t| t.rows.iter().map(|r| (r.key.as_str(), r.row - 1)))
            .collect();
        // Knob and result columns the workbook lacks go after its last column, in the plugin's order.
        let mut cols = layout.cols.clone();
        let mut next = layout.sheet.width();
        for (field, label) in table
            .knobs
            .iter()
            .map(|k| (&k.field, &k.label))
            .chain(table.results.iter().map(|r| (&r.field, &r.label)))
        {
            if !cols.contains_key(field) && mine.iter().any(|u| &u.field == field) {
                cols.insert(field.clone(), next);
                cells.insert(
                    (sheet.clone(), layout.header, next),
                    Some(Cell::Text(label.clone())),
                );
                next += 1;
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
            let Some(&row) = rows.get(u.key.as_str()) else {
                problems.push(problem(format!("no row with key {:?}", u.key)));
                continue;
            };
            match parse::format(kind, &u.value) {
                Ok(cell) => {
                    cells.insert((sheet.clone(), row, col), cell);
                }
                Err(e) => problems.push(problem(e)),
            }
        }
    }
    problems.sort();
    Ok(Plan {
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
        problems,
    })
}

/// The updates that show every assumed knob in its column: what a first import writes so a person can see and
/// overrule each guess.
pub fn assumed_knobs(plugin_json: &str, wb: &Workbook) -> Result<Vec<Update>, String> {
    let extract = run(plugin_json, wb)?;
    Ok(extract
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
        .collect())
}
