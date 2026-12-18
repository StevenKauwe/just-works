//! Reading and writing workbooks: delimited text, xlsx, formulas and new sheets.
use inversedesignworks::book::{Book, Value};
use rust_xlsxwriter::{Formula, Workbook};

#[test]
fn csv_reads_into_a_dataset_and_survives_xlsx() {
    let csv = "id,spend,channel,ok\n007,1.5,email,TRUE\n008,,\"search, paid\",FALSE\n";
    let book = Book::read(csv.as_bytes()).unwrap();
    let data = book.dataset(0).unwrap();
    assert_eq!(data.headers, ["id", "spend", "channel", "ok"]);
    // a leading zero keeps an id as text; an empty cell stays empty; quoted commas stay inside the cell
    assert_eq!(data.rows[0], ["007", "1.5", "email", "TRUE"]);
    assert_eq!(data.rows[1], ["008", "", "search, paid", "FALSE"]);
    assert_eq!(book.sheets[0].cells[1][1].value, Value::Number(1.5));
    assert_eq!(book.sheets[0].cells[1][0].value, Value::Text("007".into()));

    let again = Book::read(&book.to_xlsx().unwrap()).unwrap();
    assert_eq!(again.dataset(0).unwrap().rows, data.rows);
    assert_eq!(again.sheets[0].cells[1][3].value, Value::Bool(true));
}

#[test]
fn the_delimiter_is_whatever_the_header_uses_most() {
    let book = Book::read(b"a;b;c\n1;2,5;x\n").unwrap();
    assert_eq!(book.dataset(0).unwrap().rows[0], ["1", "2,5", "x"]);
    let book = Book::read(b"a\tb\n1\t2\n").unwrap();
    assert_eq!(book.dataset(0).unwrap().headers, ["a", "b"]);
    let book = Book::read("\u{feff}only\n1\n".as_bytes()).unwrap();
    assert_eq!(book.dataset(0).unwrap().headers, ["only"]);
}

#[test]
fn xlsx_keeps_sheets_formulas_and_offsets() {
    let mut wb = Workbook::new();
    let ws = wb.add_worksheet().set_name("Notes").unwrap();
    ws.write_string(3, 2, "not at A1").unwrap();
    let ws = wb.add_worksheet().set_name("Data").unwrap();
    ws.write_string(0, 0, "x").unwrap();
    ws.write_string(0, 1, "double").unwrap();
    for r in 1..4u32 {
        ws.write_number(r, 0, r as f64).unwrap();
        ws.write_formula(
            r,
            1,
            Formula::new(format!("A{}*2", r + 1)).set_result((r * 2).to_string()),
        )
        .unwrap();
    }
    let book = Book::read(&wb.save_to_buffer().unwrap()).unwrap();
    assert_eq!(
        book.sheets
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>(),
        ["Notes", "Data"]
    );
    // a sheet whose used range does not start at A1 keeps its cells where they were
    assert_eq!(book.sheets[0].cells[3][2].value.display(), "not at A1");
    assert_eq!(book.formulas(), 3);
    let data = book.dataset(1).unwrap();
    assert_eq!(data.rows[2], ["3", "6"]);

    let again = Book::read(&book.to_xlsx().unwrap()).unwrap();
    assert_eq!(again, book);
}

#[test]
fn set_and_add_table_then_export() {
    let mut book = Book::read(b"a,b\n1,2\n").unwrap();
    book.set(0, 2, 1, Value::Text("new".into())).unwrap();
    assert!(book.set(0, 0, 64, Value::Empty).is_err());
    assert!(book.set(0, 0, 0, Value::Number(f64::NAN)).is_err());
    assert!(book.set(1, 0, 0, Value::Empty).is_err());
    let table = book.dataset(0).unwrap();
    assert_eq!(table.rows[1], ["", "new"]);
    book.add_table("Survivors", &table);
    let again = Book::read(&book.to_xlsx().unwrap()).unwrap();
    assert_eq!(again.sheets[1].name, "Survivors");
    assert_eq!(again.dataset(1).unwrap().rows, table.rows);
}

#[test]
fn limits_and_bad_input() {
    assert!(Book::read(&[0xff, 0xfe, 0x00]).is_err());
    assert!(Book::read(b"PK\x03\x04 not really a zip").is_err());
    let wide = (0..65)
        .map(|i| format!("c{i}"))
        .collect::<Vec<_>>()
        .join(",");
    assert!(Book::read(wide.as_bytes()).unwrap().dataset(0).is_err());
    assert!(Book::read(b"").unwrap().dataset(0).is_err());
}
