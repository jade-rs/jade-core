//! Typing evaluates in the model the edit before it left behind: the answers
//! are those of a workbook opened afresh, whatever that edit was. (Debug
//! builds also check each answer against a model built anew.)

use jade_xlsx_headless_api::{CellInput, SortKey, SortRequest};
use jade_xlsx_headless_editor::HeadlessWorkbook;
use jade_xlsx_reader::Axis;
use jade_xlsx_writer::FormatChange;
use std::collections::BTreeMap;

type Edit = (&'static str, fn(&mut HeadlessWorkbook, &str));

#[test]
fn typing_after_any_edit_answers_as_a_fresh_workbook() {
    let edits: [Edit; 16] = [
        ("format cells", |book, sheet| {
            let change = FormatChange {
                bold: Some(true),
                ..Default::default()
            };
            book.set_format(sheet, "A41:C44", &change).unwrap();
        }),
        ("format a column", |book, sheet| {
            let change = FormatChange {
                italic: Some(true),
                ..Default::default()
            };
            book.set_format(sheet, "A:A", &change).unwrap();
        }),
        ("column width", |book, sheet| {
            let sizes = BTreeMap::from([(0, 30.0)]);
            book.set_axis_sizes(sheet, Axis::Columns, &sizes).unwrap();
        }),
        ("row height", |book, sheet| {
            let sizes = BTreeMap::from([(41, 33.0)]);
            book.set_axis_sizes(sheet, Axis::Rows, &sizes).unwrap();
        }),
        ("hide a row", |book, sheet| {
            let sizes = BTreeMap::from([(41, 0.0)]);
            book.set_axis_sizes(sheet, Axis::Rows, &sizes).unwrap();
        }),
        ("note", |book, sheet| {
            book.set_note(sheet, "A42", "hello", "me").unwrap();
        }),
        ("insert a row", |book, sheet| {
            book.insert_rows(sheet, 60, 1).unwrap();
        }),
        ("insert a column", |book, sheet| {
            book.insert_columns(sheet, "H", 1).unwrap();
        }),
        ("delete a row", |book, sheet| {
            book.delete_rows(sheet, 59, 1).unwrap();
        }),
        ("delete a column", |book, sheet| {
            book.delete_columns(sheet, "H", 1).unwrap();
        }),
        ("formula", |book, sheet| {
            let formula = CellInput::Formula("A41&\"円\"".into());
            book.set(sheet, "C44", formula).unwrap();
        }),
        ("several values", |book, sheet| {
            let value = |at: &str, value| (at.to_string(), value);
            let values = [
                value("A42", CellInput::Number(7.5)),
                value("A43", CellInput::Text("text".into())),
                value("B44", CellInput::Bool(true)),
            ];
            book.set_cells(sheet, &values).unwrap();
        }),
        ("clear", |book, sheet| {
            let blank = |at: &str| (at.to_string(), CellInput::Blank);
            book.set_cells(sheet, &[blank("A42"), blank("B44")])
                .unwrap();
        }),
        ("sort", |book, sheet| {
            let request = SortRequest {
                reference: "A41:A44".into(),
                header: false,
                case_sensitive: false,
                locale: None,
                phonetic: None,
                keys: vec![SortKey {
                    column: 0,
                    descending: true,
                    color: None,
                    custom_list: None,
                }],
                by_columns: false,
            };
            book.sort_range(sheet, &request).unwrap();
        }),
        ("undo", |book, _| {
            book.undo().unwrap();
        }),
        ("redo", |book, _| {
            book.redo().unwrap();
        }),
    ];
    let set = |book: &mut HeadlessWorkbook, sheet: &str, at: &str, value: CellInput| {
        book.set(sheet, at, value).unwrap();
    };
    // The second has a table, which inserting rows and columns moves; the
    // first is there for what happens without one.
    let plain = include_bytes!("../../../public/fixtures/number-formats-workbook.xlsx").as_slice();
    let table = include_bytes!("../../../public/fixtures/grid-operations-workbook.xlsx").as_slice();
    for (bytes, looks) in [(plain, false), (table, false), (table, true)] {
        let mut book = HeadlessWorkbook::open_for_editing(bytes).unwrap();
        let sheet = book.workbook().sheets[0].name.clone();
        for row in 41..=44 {
            let value = CellInput::Number(f64::from(row));
            set(&mut book, &sheet, &format!("A{row}"), value);
        }
        for (at, formula) in [
            ("C41", "SUM(A41:A44)"),
            ("C42", "SUBTOTAL(109,A41:A44)"),
            ("C43", if looks { "CELL(\"width\",A1)" } else { "A41*2" }),
        ] {
            set(&mut book, &sheet, at, CellInput::Formula(formula.into()));
        }
        let mut typed = 100.0;
        for (first, one) in &edits {
            for (second, other) in &edits {
                let moves = |edit: &str| edit.starts_with("insert") || edit.starts_with("delete");
                let deletes = |edit: &str| edit.starts_with("delete");
                let skips = if bytes == plain {
                    !moves(first) && !moves(second)
                } else {
                    // As inserting there: the model is built again.
                    deletes(first) || deletes(second)
                };
                if skips {
                    continue;
                }
                one(&mut book, &sheet);
                other(&mut book, &sheet);
                typed += 1.0;
                set(&mut book, &sheet, "A41", CellInput::Number(typed));
                let label = format!("{first}, then {second}");
                let fresh = HeadlessWorkbook::open_for_editing(book.bytes()).unwrap();
                for at in ["C41", "C42", "C43", "C44"] {
                    assert_eq!(
                        book.cell(&sheet, at).unwrap().display,
                        fresh.cell(&sheet, at).unwrap().display,
                        "{at} after {label}"
                    );
                }
                assert!(
                    !book.workbook().full_calculation_on_load,
                    "every value is current after {label}"
                );
            }
        }
    }
}
