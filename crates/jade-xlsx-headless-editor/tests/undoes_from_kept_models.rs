//! Undo and Redo go back to the model a write replaced, and clearing a cell is
//! taken in place as typing is. Debug builds compare every model taken in
//! place, or kept, with the package it stands for.

use jade_xlsx_headless_api::CellInput;
use jade_xlsx_headless_editor::HeadlessWorkbook;

const SHEET: &str = "売上サマリ";

fn open() -> HeadlessWorkbook {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../public/fixtures/sample-workbook.xlsx"
    );
    HeadlessWorkbook::open(&std::fs::read(path).expect("fixture")).expect("open")
}

fn assert_reads_as_its_bytes(book: &HeadlessWorkbook) {
    assert_eq!(
        book.workbook(),
        &jade_xlsx_reader::read_xlsx(book.bytes()).expect("read")
    );
}

#[test]
fn mixed_writes_undo_and_redo_to_the_packages_they_made() {
    type Write = fn(&mut HeadlessWorkbook);
    let writes: [Write; 7] = [
        |book| book.set(SHEET, "B4", CellInput::Number(5.0)).unwrap(),
        |book| drop(book.insert_rows(SHEET, 3, 2).unwrap()),
        |book| book.set(SHEET, "B7", CellInput::Blank).unwrap(),
        |book| drop(book.delete_columns(SHEET, "C", 1).unwrap()),
        |book| book.set(SHEET, "A12", CellInput::Text("x".into())).unwrap(),
        |book| {
            book.set(SHEET, "A13", CellInput::Formula("COUNTA(A:A)".into()))
                .unwrap()
        },
        |book| book.set(SHEET, "A12", CellInput::Blank).unwrap(),
    ];
    let mut book = open();
    let mut states = vec![(book.bytes().to_vec(), book.workbook().clone())];
    for write in writes {
        write(&mut book);
        assert_reads_as_its_bytes(&book);
        states.push((book.bytes().to_vec(), book.workbook().clone()));
        // Straight back, and straight on again.
        assert!(book.undo().unwrap());
        assert_eq!(book.workbook(), &states[states.len() - 2].1);
        assert!(book.redo().unwrap());
        assert_eq!(book.workbook(), &states[states.len() - 1].1);
    }
    for (bytes, model) in states.iter().rev().skip(1) {
        assert!(book.undo().unwrap());
        assert_eq!((book.bytes(), book.workbook()), (bytes.as_slice(), model));
    }
    assert!(!book.undo().unwrap());
    for (bytes, model) in states.iter().skip(1) {
        assert!(book.redo().unwrap());
        assert_eq!((book.bytes(), book.workbook()), (bytes.as_slice(), model));
    }
}

#[test]
fn clearing_a_cell_after_typing_reaches_the_formulas_reading_it() {
    let mut book = open();
    for (at, formula) in [
        ("H1", "COUNTA(G1:G3)"),
        ("H2", "SUM(G1:G3)"),
        ("H3", "ISBLANK(G2)"),
    ] {
        book.set(SHEET, at, CellInput::Formula(formula.into()))
            .unwrap();
    }
    for (at, number) in [("G1", 1.0), ("G2", 2.0), ("G3", 4.0)] {
        book.set(SHEET, at, CellInput::Number(number)).unwrap();
    }
    let shown = |book: &HeadlessWorkbook| {
        ["H1", "H2", "H3"].map(|at| book.cell(SHEET, at).unwrap().display)
    };
    assert_eq!(shown(&book), ["3", "7", "FALSE"]);
    book.set(SHEET, "G2", CellInput::Blank).unwrap();
    assert_eq!(shown(&book), ["2", "5", "TRUE"]);
    book.set(SHEET, "G2", CellInput::Number(8.0)).unwrap();
    assert_eq!(shown(&book), ["3", "13", "FALSE"]);
    book.undo().unwrap();
    assert_eq!(shown(&book), ["2", "5", "TRUE"]);
    assert_reads_as_its_bytes(&book);
}
