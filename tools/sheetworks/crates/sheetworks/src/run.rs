//! Running a plugin over a workbook: find each table, read its rows, apply the script, skip rows, make the
//! assumptions explicit, and report every cell that could not be read.
use crate::cells::{Sheet, Workbook, address, column_name};
use crate::parse::{self, Kind};
use crate::plugin::{Plugin, Table};
use crate::script;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// The format tag of an extract.
pub const EXTRACT_FORMAT: &str = "sheetworks.extract/1";

/// What a plugin read from a workbook. Field maps are sorted, so the same workbook and plugin always give the same
/// bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Extract {
    pub format: String,
    pub plugin: String,
    /// SHA-256 of the plugin as given.
    pub plugin_sha256: String,
    /// The engine that ran it.
    pub engine: String,
    pub tables: Vec<TableOut>,
    pub problems: Vec<Problem>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableOut {
    pub entity: String,
    pub sheet: String,
    /// The header row, as the spreadsheet numbers it.
    pub header_row: usize,
    /// Field to column letter, for every column, knob and result found.
    pub columns: BTreeMap<String, String>,
    pub rows: Vec<Row>,
    /// Rows left out by `skip_rows`, by spreadsheet row number.
    pub skipped: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    /// The spreadsheet row number.
    pub row: usize,
    /// The key fields' values joined with `|`.
    pub key: String,
    pub fields: BTreeMap<String, Value>,
    /// Where each field read from a cell came from (`'Q1 2026'!C5`).
    pub cells: BTreeMap<String, String>,
    /// Fields the script added or replaced.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived: Vec<String>,
    pub knobs: BTreeMap<String, KnobValue>,
    /// Values a person typed in a result column: decisions to keep.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<String, Pin>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnobValue {
    pub value: Value,
    pub state: KnobState,
    /// The plugin's assumption, for a value it guessed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assumption: Option<String>,
    /// The knob's cell, when its column is in the workbook.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnobState {
    /// The plugin's rule chose it: the cell is blank or holds the same value. Whether a person has looked at it
    /// is the cell's history, which the holder of the workbook keeps.
    Assumed,
    /// The cell holds a value the rule would not choose: a person set it.
    Set,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub value: Value,
    pub cell: String,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Problem {
    pub entity: String,
    /// The cell, when the problem is one cell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub message: String,
}

/// Where a table sits in a workbook.
pub(crate) struct Layout<'w> {
    pub sheet: &'w Sheet,
    pub header: usize,
    /// Field to zero-based column, for columns, knobs and results found.
    pub cols: BTreeMap<String, usize>,
}

fn norm(s: &str) -> String {
    s.trim().to_lowercase()
}

/// Find a table's sheet, header row and columns. A missing required column is an error.
pub(crate) fn locate<'w>(table: &Table, wb: &'w Workbook) -> Result<Layout<'w>, String> {
    let wanted: Vec<String> = table.sheet.name_any.iter().map(|n| norm(n)).collect();
    let re = table
        .sheet
        .name_matches
        .as_deref()
        .and_then(|r| regex::Regex::new(r).ok());
    let sheet = wanted
        .iter()
        .find_map(|w| wb.sheets.iter().find(|s| norm(&s.name) == *w))
        .or_else(|| re.and_then(|re| wb.sheets.iter().find(|s| re.is_match(&s.name))))
        .ok_or("no sheet matches")?;
    let texts = |r: usize| -> Vec<String> {
        (0..sheet.width())
            .map(|c| sheet.get(r, c).map(|v| norm(&v.text())).unwrap_or_default())
            .collect()
    };
    let must: Vec<String> = table.header.row_contains.iter().map(|h| norm(h)).collect();
    let header = (0..table.header.within_rows.min(sheet.rows.len()))
        .find(|&r| {
            let t = texts(r);
            must.iter().all(|m| t.contains(m))
        })
        .ok_or_else(|| {
            format!(
                "sheet {:?}: no header row with {:?} in the first {} rows",
                sheet.name, table.header.row_contains, table.header.within_rows
            )
        })?;
    let heads = texts(header);
    let find = |names: &[String]| -> Option<usize> {
        names
            .iter()
            .find_map(|n| heads.iter().position(|h| *h == norm(n)))
    };
    let mut cols = BTreeMap::new();
    let mut missing = Vec::new();
    for (field, c) in &table.columns {
        match find(&c.header_any) {
            Some(i) => {
                cols.insert(field.clone(), i);
            }
            None if c.required => missing.push(format!("{field} ({})", c.header_any.join(" or "))),
            None => {}
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "sheet {:?} row {}: missing columns {}",
            sheet.name,
            header + 1,
            missing.join(", ")
        ));
    }
    for (field, label) in table
        .knobs
        .iter()
        .map(|k| (&k.field, &k.label))
        .chain(table.results.iter().map(|r| (&r.field, &r.label)))
    {
        if let Some(i) = find(std::slice::from_ref(label)) {
            cols.insert(field.clone(), i);
        }
    }
    Ok(Layout {
        sheet,
        header,
        cols,
    })
}

/// Run a plugin over a workbook. `plugin_json` is the plugin as stored, hashed as given.
pub fn run(plugin_json: &str, wb: &Workbook) -> Result<Extract, String> {
    let plugin = Plugin::from_json(plugin_json)?;
    let mut tables = Vec::new();
    let mut problems = Vec::new();
    for table in &plugin.tables {
        match run_table(table, wb, &mut problems) {
            Ok(t) => tables.push(t),
            Err(message) => problems.push(Problem {
                entity: table.entity.clone(),
                cell: None,
                field: None,
                message,
            }),
        }
    }
    problems.sort();
    Ok(Extract {
        format: EXTRACT_FORMAT.into(),
        plugin: plugin.name.clone(),
        plugin_sha256: crate::sha256_hex(plugin_json.as_bytes()),
        engine: concat!("sheetworks ", env!("CARGO_PKG_VERSION")).into(),
        tables,
        problems,
    })
}

fn run_table(
    table: &Table,
    wb: &Workbook,
    problems: &mut Vec<Problem>,
) -> Result<TableOut, String> {
    let layout = locate(table, wb)?;
    let sheet = layout.sheet;
    let problem = |cell: Option<String>, field: Option<&str>, message: String| Problem {
        entity: table.entity.clone(),
        cell,
        field: field.map(str::to_string),
        message,
    };
    // Read every row below the header that has anything in it.
    let mut rows: Vec<Row> = Vec::new();
    for r in layout.header + 1..sheet.rows.len() {
        if (0..sheet.width()).all(|c| sheet.get(r, c).is_none()) {
            continue;
        }
        let mut row = Row {
            row: r + 1,
            key: String::new(),
            fields: BTreeMap::new(),
            cells: BTreeMap::new(),
            derived: Vec::new(),
            knobs: BTreeMap::new(),
            pins: BTreeMap::new(),
        };
        for (field, column) in &table.columns {
            let Some(&c) = layout.cols.get(field) else {
                row.fields.insert(field.clone(), Value::Null);
                continue;
            };
            let at = address(&sheet.name, r, c);
            let value = match sheet.get(r, c) {
                None => Value::Null,
                Some(cell) => parse::parse(column.parse, cell).unwrap_or_else(|e| {
                    problems.push(problem(Some(at.clone()), Some(field), e));
                    Value::Null
                }),
            };
            row.fields.insert(field.clone(), value);
            row.cells.insert(field.clone(), at);
        }
        rows.push(row);
    }
    if let Some(script) = &table.script {
        let input: Vec<Map<String, Value>> = rows
            .iter()
            .map(|r| r.fields.clone().into_iter().collect())
            .collect();
        for (row, out) in rows.iter_mut().zip(script::transform(script, &input)?) {
            for (k, v) in out {
                row.derived.push(k.clone());
                row.fields.insert(k, v);
            }
        }
    }
    let mut skipped = Vec::new();
    rows.retain(|row| {
        let skip = table.skip_rows.iter().any(|c| c.holds(&row.fields));
        if skip {
            skipped.push(row.row);
        }
        !skip
    });
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for row in &mut rows {
        let r = row.row - 1;
        let mut parts = Vec::new();
        for k in &table.key {
            match row.fields.get(k) {
                Some(Value::Null) | None => problems.push(problem(
                    row.cells.get(k).cloned(),
                    Some(k),
                    "key field is empty".into(),
                )),
                Some(Value::String(s)) => parts.push(s.clone()),
                Some(v) => parts.push(v.to_string()),
            }
        }
        row.key = parts.join("|");
        if parts.len() == table.key.len()
            && let Some(first) = seen.insert(row.key.clone(), row.row)
        {
            problems.push(problem(
                Some(address(&sheet.name, r, 0)),
                None,
                format!("key {:?} is also row {first}", row.key),
            ));
        }
        for knob in &table.knobs {
            let cell = layout
                .cols
                .get(&knob.field)
                .map(|&c| (c, address(&sheet.name, r, c)));
            let typed = cell.as_ref().and_then(|(c, at)| {
                let v = sheet.get(r, *c)?;
                match parse::parse(knob.parse, v) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        problems.push(problem(Some(at.clone()), Some(&knob.field), e));
                        None
                    }
                }
            });
            let guess = if knob.rule.cond.holds(&row.fields) {
                &knob.rule.then
            } else {
                &knob.rule.otherwise
            };
            let value = match typed {
                Some(value) if !same_value(&value, guess) => KnobValue {
                    value,
                    state: KnobState::Set,
                    assumption: None,
                    cell: cell.map(|c| c.1),
                },
                _ => KnobValue {
                    value: guess.clone(),
                    state: KnobState::Assumed,
                    assumption: Some(knob.assumption.clone()),
                    cell: cell.map(|c| c.1),
                },
            };
            row.knobs.insert(knob.field.clone(), value);
        }
        for result in &table.results {
            let Some(&c) = layout.cols.get(&result.field) else {
                continue;
            };
            let at = address(&sheet.name, r, c);
            if let Some(v) = sheet.get(r, c) {
                match parse::parse(result.parse, v) {
                    Ok(value) => {
                        row.pins
                            .insert(result.field.clone(), Pin { value, cell: at });
                    }
                    Err(e) => problems.push(problem(Some(at), Some(&result.field), e)),
                }
            }
        }
    }
    Ok(TableOut {
        entity: table.entity.clone(),
        sheet: sheet.name.clone(),
        header_row: layout.header + 1,
        columns: layout
            .cols
            .iter()
            .map(|(f, &c)| (f.clone(), column_name(c)))
            .collect(),
        rows,
        skipped,
    })
}

fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

/// The kind a field is written as: its column's, knob's or result's parser.
pub(crate) fn kind_of(table: &Table, field: &str) -> Option<Kind> {
    table
        .columns
        .get(field)
        .map(|c| c.parse)
        .or_else(|| {
            table
                .knobs
                .iter()
                .find(|k| k.field == field)
                .map(|k| k.parse)
        })
        .or_else(|| {
            table
                .results
                .iter()
                .find(|r| r.field == field)
                .map(|r| r.parse)
        })
}
