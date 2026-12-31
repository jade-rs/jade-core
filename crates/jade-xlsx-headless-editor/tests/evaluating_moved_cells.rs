//! Inserting and deleting rows and columns moves the cells of the calculation
//! model instead of building it again: it has to answer, and parse every
//! formula, as a model built from the workbook does. (Debug builds compare
//! the parsed forms.)

use jade_xlsx_headless_api::CellInput;
use jade_xlsx_headless_editor::HeadlessWorkbook;
use jade_xlsx_reader::{formula::StructureChange, read_xlsx, Axis};
use std::collections::BTreeMap;

const FORMULAS: [&str; 35] = [
    "A41*2",
    "$A$42+A$43+$A44",
    "SUM(A41:A46)",
    "SUM($A$41:$A$46)",
    "SUM(A:A)",
    "SUM(42:42)",
    "COUNTBLANK(A41:B46)",
    "ROW()+COLUMN()",
    "ROW(A44)*COLUMN(B44)",
    "ROWS(A41:A46)+COLUMNS(A41:B41)",
    "SUM(INDEX(A41:B46,3,1))",
    "SUM(INDEX(A:A,43))",
    "MATCH(43,A:A,0)",
    "VLOOKUP(43,A41:B46,2,FALSE)",
    "SUM(OFFSET(A41,2,0,2,1))",
    "SUM(INDIRECT(\"A43\"))",
    "SUMIF(A41:A46,\">42\",B41)",
    "SUMIF(A41:A46,\">42\",B41:B46)",
    "SUBTOTAL(109,A41:A46)",
    "A41&\"/\"&B46",
    "IF(A41>A46,A42,B43)",
    "D41+D42",
    "D43*2",
    "SUM(D41:D50)",
    "1/0",
    "A41/0",
    "NA()",
    "ISFORMULA(D41)",
    "FORMULATEXT(D43)",
    "ADDRESS(ROW(A41),COLUMN(B41))",
    "@A41:A46",
    "@$A$41:$A$46",
    "SUMPRODUCT(A41:A46,B41:B46)",
    "A43",
    "SUM(A41:B41,A44:B46)",
];

/// A sheet with numbers in A41:B46, and in columns D and H the same
/// formulas, so that those either side of a change differ.
fn book() -> (HeadlessWorkbook, String) {
    let bytes = include_bytes!("../../../public/fixtures/page-setup-workbook.xlsx");
    let mut book = HeadlessWorkbook::open_for_editing(bytes).unwrap();
    let sheet = book.workbook().sheets[0].name.clone();
    let mut cells = Vec::new();
    for row in 41..=46 {
        cells.push((format!("A{row}"), CellInput::Number(f64::from(row))));
        cells.push((
            format!("B{row}"),
            CellInput::Number(f64::from(row * 7 % 11)),
        ));
    }
    for (index, formula) in FORMULAS.iter().enumerate() {
        let formula = CellInput::Formula(formula.to_string());
        cells.push((format!("D{}", 41 + index), formula.clone()));
        cells.push((format!("H{}", 30 + index), formula));
    }
    book.set_cells(&sheet, &cells).unwrap();
    let arrays = &book.workbook().sheets[0].array_formulas;
    assert!(arrays.is_empty(), "arrays are not moved: {arrays:?}");
    (book, sheet)
}

#[test]
fn a_moved_model_answers_as_one_built_afresh() {
    let (book, sheet) = book();
    let manual = BTreeMap::new();
    let was = book.workbook();
    let rows = [0, 29, 35, 40, 41, 43, 45, 46, 60, 74, 90];
    let columns = [0, 1, 2, 3, 4, 7, 8, 12];
    let rows = rows.map(|at| (Axis::Rows, at));
    let columns = columns.map(|at| (Axis::Columns, at));
    let mut moved = 0;
    for (axis, at) in rows.into_iter().chain(columns) {
        for (count, inserted) in [(1, true), (3, true), (1, false), (2, false)] {
            let change = StructureChange {
                sheet: sheet.clone(),
                axis,
                at,
                count,
                inserted,
            };
            let written = jade_xlsx_writer::restructure(book.bytes(), was, &change).unwrap();
            let is = read_xlsx(&written).unwrap();
            let (_, session) = jade_xlsx_calc::evaluate_keeping(was, "UTC", &manual).unwrap();
            let mut session = session.expect("every formula is answered");
            let found =
                jade_xlsx_calc::evaluate_shifted(&mut session, was, &is, &change, "UTC", &manual)
                    .unwrap();
            let fresh =
                jade_xlsx_calc::evaluate_with_manual_filter_rows(&is, "UTC", &manual).unwrap();
            let Some(found) = found else {
                continue;
            };
            moved += 1;
            for (found, fresh) in found.cells.iter().zip(&fresh.cells) {
                assert_eq!(found, fresh, "after {change:?}");
            }
            assert_eq!(found.cells.len(), fresh.cells.len(), "after {change:?}");
        }
    }
    assert_eq!(moved, 19 * 4, "the model is moved, not built again");
}
