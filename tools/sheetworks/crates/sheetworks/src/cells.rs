//! The workbook as the engine sees it: sheets of rows of cell values, read by whatever opened the file.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The format tag of a cells document.
pub const CELLS_FORMAT: &str = "sheetworks.cells/1";

/// One cell's value as the spreadsheet stores it. Dates and times arrive as whatever the reader gives: a
/// spreadsheet serial number, or text.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Cell {
    Bool(bool),
    Number(f64),
    Text(String),
}

/// Read through `serde_json::Value`: the workspace turns on serde_json's `arbitrary_precision`, under which an
/// untagged enum cannot see a number as `f64`.
impl<'de> Deserialize<'de> for Cell {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::Bool(b) => Ok(Cell::Bool(b)),
            serde_json::Value::Number(n)
                if (n.is_i64() || n.is_u64())
                    && n.as_i64()
                        .is_none_or(|i| i.unsigned_abs() > crate::parse::MAX_EXACT as u64) =>
            {
                Err(D::Error::custom(format!(
                    "cell number {n} is too large to hold exactly; send it as text"
                )))
            }
            serde_json::Value::Number(n) => n
                .as_f64()
                .filter(|f| f.is_finite())
                .map(Cell::Number)
                .ok_or_else(|| D::Error::custom(format!("cell number {n} is out of range"))),
            serde_json::Value::String(t) => Ok(Cell::Text(t)),
            other => Err(D::Error::custom(format!(
                "a cell is a bool, number, text or null, not {other}"
            ))),
        }
    }
}

impl Cell {
    /// The cell as text, the way a person would read it: whole numbers without a decimal point.
    pub fn text(&self) -> String {
        match self {
            Cell::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
            Cell::Number(n) => number_text(*n),
            Cell::Text(s) => s.clone(),
        }
    }

    /// Empty text, or text of spaces only.
    pub fn is_blank(&self) -> bool {
        matches!(self, Cell::Text(s) if s.trim().is_empty())
    }
}

/// A number as short text: `24`, not `24.0`; `0.375`, not `0.37500000000000006` when that is the same value.
pub fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// The cells of a workbook, sheet by sheet. Row 0 is the spreadsheet's row 1; column 0 is column A.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workbook {
    #[serde(default)]
    pub format: Option<String>,
    pub sheets: Vec<Sheet>,
    /// How the workbook counts date serials: `"1900"` (the default) or `"1904"`. Whatever reads the file takes it
    /// from the workbook's own setting.
    #[serde(default, skip_serializing_if = "is_1900")]
    pub date_system: crate::parse::DateSystem,
}

/// The hidden sheet in which SheetWorks records the cells it wrote, so the record travels with the workbook. Row 1 is
/// `sheet`, `cell`, `value`; each later row is one cell and the value last written there, as JSON text. A plan keeps
/// it up to date and names it in `hide`; whatever holds the workbook creates it when missing and keeps it hidden.
pub const RECORD_SHEET: &str = "_sheetworks";

/// What the record sheet says was written: (sheet, cell in A1 form) to its row there and the value.
pub type Written = BTreeMap<(String, String), (usize, Option<Cell>)>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<Option<Cell>>>,
}

impl Sheet {
    /// The cell at a zero-based row and column, `None` when it is empty or outside what was read.
    pub fn get(&self, row: usize, col: usize) -> Option<&Cell> {
        self.rows
            .get(row)?
            .get(col)?
            .as_ref()
            .filter(|c| !c.is_blank())
    }

    /// The number of columns of the widest row.
    pub fn width(&self) -> usize {
        self.rows.iter().map(Vec::len).max().unwrap_or(0)
    }
}

fn is_1900(d: &crate::parse::DateSystem) -> bool {
    *d == crate::parse::DateSystem::Excel1900
}

impl Workbook {
    /// The cells the record sheet says SheetWorks wrote. A row that does not read (a person edited the sheet) is
    /// left out, so that cell counts as a person's.
    pub fn written(&self) -> Written {
        let Some(record) = self.sheets.iter().find(|s| s.name == RECORD_SHEET) else {
            return Written::new();
        };
        (1..record.rows.len())
            .filter_map(|r| {
                let text = |c| record.get(r, c).map(Cell::text);
                let value: serde_json::Value = serde_json::from_str(&text(2)?).ok()?;
                let value = match value {
                    serde_json::Value::Null => None,
                    v => Some(serde_json::from_value::<Cell>(v).ok()?),
                };
                Some(((text(0)?, text(1)?), (r, value)))
            })
            .collect()
    }

    /// Whether the cell at a zero-based row and column still holds what SheetWorks last wrote there.
    pub fn still_written(written: &Written, sheet: &Sheet, row: usize, col: usize) -> bool {
        written
            .get(&(sheet.name.clone(), a1(row, col)))
            .is_some_and(|(_, v)| v.as_ref().filter(|c| !c.is_blank()) == sheet.get(row, col))
    }

    /// Read a cells document; a `format` other than [`CELLS_FORMAT`] is refused.
    pub fn from_json(json: &str) -> Result<Workbook, String> {
        let wb: Workbook = serde_json::from_str(json).map_err(|e| format!("cells: {e}"))?;
        match wb.format.as_deref() {
            None | Some(CELLS_FORMAT) => Ok(wb),
            Some(other) => Err(format!(
                "cells: format {other:?}, expected {CELLS_FORMAT:?}"
            )),
        }
    }
}

/// A zero-based column as letters: 0 is `A`, 25 is `Z`, 26 is `AA`.
pub fn column_name(col: usize) -> String {
    let mut n = col + 1;
    let mut out = Vec::new();
    while n > 0 {
        let r = (n - 1) % 26;
        out.push(b'A' + r as u8);
        n = (n - 1) / 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// A cell in A1 form: `C5` for row 4, column 2 (zero-based).
pub fn a1(row: usize, col: usize) -> String {
    format!("{}{}", column_name(col), row + 1)
}

/// A cell with its sheet, as a formula names it: `Sheet1!C5`, or `'Q1 2026'!C5` when the name needs quotes.
pub fn address(sheet: &str, row: usize, col: usize) -> String {
    let plain = !sheet.is_empty() && sheet.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if plain {
        format!("{sheet}!{}", a1(row, col))
    } else {
        format!("'{}'!{}", sheet.replace('\'', "''"), a1(row, col))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_and_addresses() {
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(25), "Z");
        assert_eq!(column_name(26), "AA");
        assert_eq!(column_name(701), "ZZ");
        assert_eq!(column_name(702), "AAA");
        assert_eq!(address("Sheet1", 4, 2), "Sheet1!C5");
        assert_eq!(address("Q1 2026", 0, 0), "'Q1 2026'!A1");
        assert_eq!(address("Bob's", 0, 0), "'Bob''s'!A1");
    }

    #[test]
    fn cells_read_as_text() {
        assert_eq!(Cell::Number(24.0).text(), "24");
        assert_eq!(Cell::Number(0.375).text(), "0.375");
        assert!(Cell::Text("  ".into()).is_blank());
        let wb =
            Workbook::from_json(r#"{"sheets":[{"name":"S","rows":[["a",1,true,null]]}]}"#).unwrap();
        assert_eq!(wb.sheets[0].get(0, 1), Some(&Cell::Number(1.0)));
        assert_eq!(wb.sheets[0].get(0, 3), None);
        assert!(Workbook::from_json(r#"{"format":"other/1","sheets":[]}"#).is_err());
    }
}
