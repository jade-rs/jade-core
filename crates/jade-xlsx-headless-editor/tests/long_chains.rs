//! Workbooks whose formulas lead on to one another for thousands of rows, or
//! nest thousands deep, are calculated or left as they are. They used to
//! exhaust the stack, which ends the process.

use jade_xlsx_headless_api::CellInput;
use jade_xlsx_headless_editor::HeadlessWorkbook;
use jade_xlsx_reader::OpcPackage;

const SHEET: &str = "Operations";

/// A workbook whose first sheet holds nothing but `rows`.
fn book(rows: &str) -> HeadlessWorkbook {
    let mut package = OpcPackage::open(include_bytes!(
        "../../../public/fixtures/grid-operations-workbook.xlsx"
    ))
    .unwrap();
    let xml = format!(
        "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
         <sheetData>{rows}</sheetData></worksheet>"
    );
    package.replace("xl/worksheets/sheet1.xml", xml.into_bytes());
    HeadlessWorkbook::open_for_editing(&package.write().unwrap()).unwrap()
}

fn shown(book: &HeadlessWorkbook, address: &str) -> String {
    book.cell(SHEET, address).unwrap().display
}

#[test]
fn a_column_adding_up_from_the_bottom_is_calculated() {
    let last = 5_000;
    let rows: String = (1..last)
        .map(|row| {
            format!(
                "<row r=\"{row}\"><c r=\"A{row}\"><f>A{}+1</f><v>0</v></c></row>",
                row + 1
            )
        })
        .collect();
    let mut book = book(&format!(
        "{rows}<row r=\"{last}\"><c r=\"A{last}\"><v>1</v></c></row>"
    ));
    book.set(SHEET, &format!("A{last}"), CellInput::Number(11.0))
        .unwrap();
    assert_eq!(shown(&book, "A1"), "5010");
    assert_eq!(shown(&book, "A4999"), "12");
}

#[test]
fn a_formula_nested_without_end_keeps_its_value() {
    // Frames of an unoptimized build are several times as large.
    let size = if cfg!(debug_assertions) { 8 } else { 1 };
    let test = || {
        for depth in [1_000, 20_000] {
            let mut book = book(&format!(
                "<row r=\"1\"><c r=\"A1\"><v>1</v></c><c r=\"B1\"><f>{}A1{}</f><v>7</v></c></row>",
                "(".repeat(depth),
                ")".repeat(depth)
            ));
            book.set(SHEET, "A1", CellInput::Number(2.0)).unwrap();
            assert_eq!(shown(&book, "B1"), "7");
        }
    };
    std::thread::Builder::new()
        .stack_size(size << 20)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_formula_of_thousands_of_operators_is_calculated() {
    // Frames of an unoptimized build are several times as large.
    let size = if cfg!(debug_assertions) { 8 } else { 1 };
    let test = || {
        // "1+1+…" is all that fits that often in what Excel allows.
        let sum = format!("$A$1{}", "+1".repeat(4_000));
        let mut book = book(&format!(
            "<row r=\"1\"><c r=\"A1\"><v>1</v></c><c r=\"B1\"><f>{sum}</f><v>7</v></c></row>"
        ));
        book.set(SHEET, "A1", CellInput::Number(2.0)).unwrap();
        assert_eq!(shown(&book, "B1"), "4002");
        book.set(SHEET, "C1", CellInput::Formula(sum)).unwrap();
        assert_eq!(shown(&book, "C1"), "4002");
    };
    std::thread::Builder::new()
        .stack_size(size << 20)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}
