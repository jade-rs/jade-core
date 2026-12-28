//! Laying out only the rows typing changed gives what a full layout gives.

use jade_xlsx_layout::{layout_workbook_sheet, relayout_rows, LayoutOptions};
use jade_xlsx_reader::ignored_errors::IgnoredError;
use jade_xlsx_reader::{read_xlsx, CellRange, CellRef, CellValue};

#[test]
fn a_row_laid_out_again_keeps_the_sheets_ignored_errors() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../public/fixtures/sample-workbook.xlsx"
    );
    let mut workbook = read_xlsx(&std::fs::read(path).unwrap()).unwrap();
    let options = LayoutOptions::default();
    let row = 4;
    let set = |workbook: &mut jade_xlsx_reader::Workbook, value: &str| {
        let sheet = &mut workbook.sheets[0];
        let cells = &mut sheet
            .rows
            .iter_mut()
            .find(|r| r.index == row)
            .unwrap()
            .cells;
        let cell = cells.iter_mut().find(|c| c.reference.column == 1).unwrap();
        cell.value = CellValue::Text(value.into());
        cell.formula = None;
    };
    set(&mut workbook, "0042");
    workbook.sheets[0].ignored_errors = vec![IgnoredError {
        ranges: vec![CellRange::parse("B5").unwrap()],
        number_stored_as_text: true,
        ..Default::default()
    }];
    let mut layout = layout_workbook_sheet(&workbook, 0, &options).unwrap();
    let flagged = |layout: &jade_xlsx_layout::SheetLayout| {
        layout.cell(CellRef::new(1, row)).expect("B5").error_flag
    };
    assert!(!flagged(&layout));
    // Typing another number stored as text into the same cell.
    set(&mut workbook, "0043");
    assert!(relayout_rows(
        &mut layout,
        &workbook,
        0,
        &options,
        &[row].into()
    ));
    assert!(!flagged(&layout));
    assert_eq!(
        layout,
        layout_workbook_sheet(&workbook, 0, &options).unwrap()
    );
}

/// Every sheet of the fixtures, one cell at a time: what is laid out by row is
/// what a full layout gives, tables and rules on a cell's own value included.
#[test]
fn laying_out_a_row_gives_the_whole_layout_with_tables_and_value_rules() {
    let options = LayoutOptions::default();
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/fixtures");
    let (mut tables, mut rules) = (0, 0);
    for name in [
        "sample-workbook.xlsx",
        "grid-operations-workbook.xlsx",
        "conditional-formats-workbook.xlsx",
    ] {
        let bytes = std::fs::read(format!("{directory}/{name}")).unwrap();
        let mut workbook = read_xlsx(&bytes).unwrap();
        for index in 0..workbook.sheets.len() {
            // Rules that look past their cell need the whole sheet.
            workbook.sheets[index]
                .conditional_formats
                .iter_mut()
                .for_each(|format| {
                    format.rules.retain(|rule| {
                        rule.visual.is_none()
                            && !jade_xlsx_layout::conditional_format::is_formula_rule(rule)
                            && !matches!(
                                rule.rule_type.as_str(),
                                "top10" | "aboveAverage" | "duplicateValues" | "uniqueValues"
                            )
                    })
                });
            for at in 0..workbook.sheets[index].rows.len().min(14) {
                for value in [
                    CellValue::Number(-3.0),
                    CellValue::Number(1e6),
                    CellValue::Text("done".into()),
                    CellValue::Empty,
                    CellValue::Error("#N/A".into()),
                ] {
                    let mut layout = layout_workbook_sheet(&workbook, index, &options).unwrap();
                    let sheet = &mut workbook.sheets[index];
                    for cell in &mut sheet.rows[at].cells {
                        cell.value = value.clone();
                    }
                    let row = sheet.rows[at].index;
                    let with_table = !sheet.tables.is_empty();
                    let with_rule = sheet
                        .conditional_formats
                        .iter()
                        .any(|format| !format.rules.is_empty());
                    if relayout_rows(&mut layout, &workbook, index, &options, &[row].into()) {
                        assert!(
                            layout == layout_workbook_sheet(&workbook, index, &options).unwrap(),
                            "{name} sheet {index} row {row} {value:?}"
                        );
                        tables += usize::from(with_table);
                        rules += usize::from(with_rule);
                    }
                }
            }
        }
    }
    assert!(tables > 0 && rules > 0, "tables {tables}, rules {rules}");
}
