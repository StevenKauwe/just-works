//! Workbooks in and out. A [`Book`] is the cells of every worksheet in a spreadsheet (xlsx, xlsm, xlsb, xls or ods,
//! read with calamine) or a delimited text file (read with csv), and it writes itself back out as xlsx with
//! rust_xlsxwriter. A cell holds the value the file stored and, for a formula cell, the formula's text: formulas are
//! carried through untouched (the value is the result the spreadsheet program last computed), never evaluated here.
use crate::Dataset;
use calamine::{Data, Reader, SheetType, open_workbook_auto_from_rs};
use rust_xlsxwriter::{Formula, Workbook};
use std::io::Cursor;

/// The largest file a book is read from.
pub const MAX_FILE_BYTES: usize = 20_000_000;
/// The most data rows (below the header row) and columns a dataset may have.
pub const MAX_ROWS: usize = 5000;
pub const MAX_COLUMNS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
}

impl Value {
    /// A value as a table cell's text: numbers in Rust's shortest round-trip form, booleans as TRUE/FALSE.
    pub fn display(&self) -> String {
        match self {
            Value::Empty => String::new(),
            Value::Number(n) => n.to_string(),
            Value::Text(s) => s.clone(),
            Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub value: Value,
    /// The formula's text without the leading `=`, for a formula cell.
    pub formula: Option<String>,
}

impl Cell {
    const EMPTY: Cell = Cell {
        value: Value::Empty,
        formula: None,
    };
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    pub name: String,
    /// Rows from the sheet's first row (A1 is `cells[0][0]`); rows may be ragged, missing cells are empty.
    pub cells: Vec<Vec<Cell>>,
}

impl Sheet {
    fn cell(&self, row: usize, col: usize) -> &Cell {
        self.cells
            .get(row)
            .and_then(|r| r.get(col))
            .unwrap_or(&Cell::EMPTY)
    }

    fn width(&self) -> usize {
        self.cells.iter().map(Vec::len).max().unwrap_or(0)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Book {
    pub sheets: Vec<Sheet>,
    /// What reading left behind (chart sheets skipped, unreadable formulas).
    pub warnings: Vec<String>,
}

impl Book {
    /// Read a spreadsheet or delimited text. The file's first bytes say which: a zip (xlsx, xlsm, xlsb, ods) or an
    /// OLE compound file (xls) is a spreadsheet; anything else is text, split on whichever of comma, semicolon, tab
    /// or bar its first line has most of.
    pub fn read(bytes: &[u8]) -> Result<Book, String> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(format!("Files are limited to {MAX_FILE_BYTES} bytes"));
        }
        if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
            Self::read_spreadsheet(bytes)
        } else {
            Self::read_text(bytes)
        }
    }

    fn read_spreadsheet(bytes: &[u8]) -> Result<Book, String> {
        let mut wb = open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        let mut book = Book::default();
        for meta in wb.sheets_metadata().to_vec() {
            if meta.typ != SheetType::WorkSheet {
                book.warnings
                    .push(format!("{}: not a worksheet, skipped", meta.name));
                continue;
            }
            let values = wb.worksheet_range(&meta.name).map_err(|e| e.to_string())?;
            let mut cells: Vec<Vec<Cell>> = vec![];
            let mut put = |row: u32, col: u32, f: &mut dyn FnMut(&mut Cell)| {
                let (row, col) = (row as usize, col as usize);
                if cells.len() <= row {
                    cells.resize(row + 1, vec![]);
                }
                if cells[row].len() <= col {
                    cells[row].resize(col + 1, Cell::EMPTY);
                }
                f(&mut cells[row][col]);
            };
            if let Some((r0, c0)) = values.start() {
                for (r, c, v) in values.used_cells() {
                    let value = match v {
                        Data::Empty => Value::Empty,
                        Data::Int(i) => Value::Number(*i as f64),
                        Data::Float(f) => Value::Number(*f),
                        // Dates and times are numbers in a spreadsheet (days since 1900); that is what a model
                        // learns from, too.
                        Data::DateTime(d) => Value::Number(d.as_f64()),
                        Data::Bool(b) => Value::Bool(*b),
                        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => {
                            Value::Text(s.clone())
                        }
                        Data::Error(e) => Value::Text(e.to_string()),
                    };
                    put(r0 + r as u32, c0 + c as u32, &mut |cell| {
                        cell.value = value.clone()
                    });
                }
            }
            match wb.worksheet_formula(&meta.name) {
                Ok(formulas) => {
                    if let Some((r0, c0)) = formulas.start() {
                        for (r, c, f) in formulas.used_cells() {
                            if !f.is_empty() {
                                put(r0 + r as u32, c0 + c as u32, &mut |cell| {
                                    cell.formula = Some(f.clone())
                                });
                            }
                        }
                    }
                }
                Err(e) => book
                    .warnings
                    .push(format!("{}: formulas not read ({e})", meta.name)),
            }
            book.sheets.push(Sheet {
                name: meta.name,
                cells,
            });
        }
        if book.sheets.is_empty() {
            return Err("The workbook has no worksheets".into());
        }
        Ok(book)
    }

    fn read_text(bytes: &[u8]) -> Result<Book, String> {
        let text =
            std::str::from_utf8(bytes).map_err(|_| "Text files must be UTF-8".to_string())?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let first = text.lines().next().unwrap_or("");
        // Most of the first line's separators win; a tie (or none at all) goes to the comma.
        let delimiter = b",;\t|"
            .iter()
            .copied()
            .max_by_key(|&d| (first.bytes().filter(|&b| b == d).count(), d == b','))
            .unwrap_or(b',');
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .has_headers(false)
            .flexible(true)
            .from_reader(text.as_bytes());
        let mut cells = vec![];
        for record in reader.records() {
            let record = record.map_err(|e| e.to_string())?;
            cells.push(
                record
                    .iter()
                    .map(|s| Cell {
                        value: parse_text(s),
                        formula: None,
                    })
                    .collect(),
            );
        }
        Ok(Book {
            sheets: vec![Sheet {
                name: "Sheet1".into(),
                cells,
            }],
            warnings: vec![],
        })
    }

    pub fn sheet(&self, sheet: usize) -> Result<&Sheet, String> {
        self.sheets
            .get(sheet)
            .ok_or_else(|| format!("There is no sheet {sheet}"))
    }

    /// How many formula cells the book holds.
    pub fn formulas(&self) -> usize {
        self.sheets
            .iter()
            .flat_map(|s| s.cells.iter().flatten())
            .filter(|c| c.formula.is_some())
            .count()
    }

    /// A sheet as a table: its first row names the columns, every later row is a record, each cell as text.
    pub fn dataset(&self, sheet: usize) -> Result<Dataset, String> {
        let s = self.sheet(sheet)?;
        let (rows, cols) = (s.cells.len(), s.width());
        if rows == 0 {
            return Err(format!("{} is empty", s.name));
        }
        if rows > MAX_ROWS + 1 || cols > MAX_COLUMNS {
            return Err(format!(
                "Tables are limited to {MAX_ROWS} data rows and {MAX_COLUMNS} columns"
            ));
        }
        let mut data: Vec<Vec<String>> = (0..rows)
            .map(|r| (0..cols).map(|c| s.cell(r, c).value.display()).collect())
            .collect();
        let headers = data.remove(0);
        Ok(Dataset {
            headers,
            rows: data,
        })
    }

    /// Set one cell's value (clearing any formula there), growing the sheet as needed.
    pub fn set(
        &mut self,
        sheet: usize,
        row: usize,
        col: usize,
        value: Value,
    ) -> Result<(), String> {
        if row > MAX_ROWS || col >= MAX_COLUMNS {
            return Err("That cell is outside the table limits".into());
        }
        if let Value::Number(n) = value
            && !n.is_finite()
        {
            return Err("Use a finite number".into());
        }
        let s = self
            .sheets
            .get_mut(sheet)
            .ok_or_else(|| format!("There is no sheet {sheet}"))?;
        if s.cells.len() <= row {
            s.cells.resize(row + 1, vec![]);
        }
        if s.cells[row].len() <= col {
            s.cells[row].resize(col + 1, Cell::EMPTY);
        }
        s.cells[row][col] = Cell {
            value,
            formula: None,
        };
        Ok(())
    }

    /// Add a sheet holding a table: a header row, then the records, numbers stored as numbers.
    pub fn add_table(&mut self, name: &str, table: &Dataset) {
        let row = |r: &[String]| {
            r.iter()
                .map(|s| Cell {
                    value: parse_text(s),
                    formula: None,
                })
                .collect()
        };
        let cells = std::iter::once(row(&table.headers))
            .chain(table.rows.iter().map(|r| row(r)))
            .collect();
        self.sheets.push(Sheet {
            name: name.into(),
            cells,
        });
    }

    /// The book as an xlsx file. Formula cells keep their formula, with their last value as its cached result.
    pub fn to_xlsx(&self) -> Result<Vec<u8>, String> {
        let e = |e: rust_xlsxwriter::XlsxError| e.to_string();
        let mut wb = Workbook::new();
        for s in &self.sheets {
            let ws = wb.add_worksheet();
            ws.set_name(&s.name).map_err(e)?;
            for (r, row) in s.cells.iter().enumerate() {
                for (c, cell) in row.iter().enumerate() {
                    let (r, c) = (r as u32, c as u16);
                    if let Some(f) = &cell.formula {
                        ws.write_formula(r, c, Formula::new(f).set_result(cell.value.display()))
                            .map_err(e)?;
                        continue;
                    }
                    match &cell.value {
                        Value::Empty => continue,
                        Value::Number(n) => ws.write_number(r, c, *n),
                        Value::Text(t) => ws.write_string(r, c, t),
                        Value::Bool(b) => ws.write_boolean(r, c, *b),
                    }
                    .map_err(e)?;
                }
            }
        }
        wb.save_to_buffer().map_err(e)
    }
}

/// Text from a delimited file or a table: empty, a finite number, TRUE/FALSE, or text. Digits with a leading zero
/// ("007", a postcode or an id) stay text, so they keep their zeros.
fn parse_text(s: &str) -> Value {
    if s.is_empty() {
        return Value::Empty;
    }
    let t = s.trim();
    let digits = t.strip_prefix(['-', '+']).unwrap_or(t).as_bytes();
    let leading_zero = digits.len() > 1 && digits[0] == b'0' && digits[1].is_ascii_digit();
    if !leading_zero
        && let Ok(n) = t.parse::<f64>()
        && n.is_finite()
    {
        return Value::Number(n);
    }
    match s {
        "TRUE" => Value::Bool(true),
        "FALSE" => Value::Bool(false),
        _ => Value::Text(s.into()),
    }
}
