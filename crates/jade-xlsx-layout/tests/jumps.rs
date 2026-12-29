//! Keys that move further than one cell.

use jade_xlsx_layout::navigation::{jump_cell, Jump};
use jade_xlsx_layout::{layout_workbook_sheet, LayoutOptions, SheetLayout};
use jade_xlsx_reader::{read_xlsx, CellRange, CellRef, CellValue, FreezePane, Workbook};

/// Filled: A1:C1, A2, A3, A6:A8, E6. Row 7 hidden when asked.
fn book(hidden: bool) -> (Workbook, SheetLayout) {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../public/fixtures/sample-workbook.xlsx"
    );
    let mut workbook = read_xlsx(&std::fs::read(path).unwrap()).unwrap();
    let sheet = &mut workbook.sheets[0];
    let row = sheet.rows[0].clone();
    let cell = row.cells[0].clone();
    let columns = |index| match index {
        0 => vec![0, 1, 2],
        5 => vec![0, 4],
        _ => vec![0],
    };
    sheet.rows = [0, 1, 2, 5, 6, 7]
        .into_iter()
        .map(|index| jade_xlsx_reader::Row {
            index,
            hidden: hidden && index == 6,
            height_points: None,
            custom_height: false,
            cells: columns(index)
                .into_iter()
                .map(|column| jade_xlsx_reader::Cell {
                    reference: CellRef::new(column, index),
                    value: CellValue::Number(1.0),
                    formula: None,
                    ..cell.clone()
                })
                .collect(),
            ..row.clone()
        })
        .collect();
    sheet.merges.clear();
    let options = LayoutOptions {
        min_column_count: 12,
        min_row_count: 30,
        ..Default::default()
    };
    let layout = layout_workbook_sheet(&workbook, 0, &options).unwrap();
    (workbook, layout)
}

fn at(name: &str) -> CellRef {
    CellRef::parse(name).unwrap()
}

#[test]
fn ctrl_arrows_stop_at_the_edges_of_the_data() {
    let (workbook, layout) = book(false);
    let go = |from: &str, d_column, d_row| {
        jump_cell(
            &workbook.sheets[0],
            &layout,
            at(from),
            Jump::DataEdge { d_column, d_row },
        )
    };
    assert_eq!(go("A1", 0, 1), at("A3"));
    assert_eq!(go("A3", 0, 1), at("A6"));
    assert_eq!(go("A6", 0, 1), at("A8"));
    assert_eq!(go("A8", 0, 1).row as usize, layout.rows.len() - 1);
    assert_eq!(go("A8", 0, -1), at("A6"));
    assert_eq!(go("A4", 0, -1), at("A3"));
    assert_eq!(go("A1", 1, 0), at("C1"));
    assert_eq!(go("A6", 1, 0), at("E6"));
    assert_eq!(go("E6", 1, 0).column as usize, layout.columns.len() - 1);
    assert_eq!(go("A1", -1, 0), at("A1"));
}

#[test]
fn home_and_end_reach_the_row_and_the_used_sheet() {
    let (mut workbook, _) = book(false);
    let jump = |workbook: &Workbook, from: &str, jump| {
        let layout = layout_workbook_sheet(workbook, 0, &LayoutOptions::default()).unwrap();
        jump_cell(&workbook.sheets[0], &layout, at(from), jump)
    };
    assert_eq!(jump(&workbook, "D6", Jump::RowStart), at("A6"));
    assert_eq!(jump(&workbook, "A6", Jump::RowEnd), at("E6"));
    assert_eq!(jump(&workbook, "B4", Jump::RowEnd), at("B4"));
    assert_eq!(jump(&workbook, "D6", Jump::SheetStart), at("A1"));
    assert_eq!(jump(&workbook, "A1", Jump::SheetEnd), at("E8"));
    // A merge is one cell, its anchor.
    workbook.sheets[0].merges = vec![CellRange::parse("D7:E8").unwrap()];
    assert_eq!(jump(&workbook, "A1", Jump::SheetEnd), at("D7"));
    workbook.sheets[0].merges.clear();
    // Frozen rows and columns always show; Home goes to the first cell that
    // scrolls, and from among them to the very first.
    workbook.sheets[0].freeze_pane = Some(FreezePane {
        frozen_columns: 1,
        frozen_rows: 2,
        top_left_cell: None,
    });
    assert_eq!(jump(&workbook, "D6", Jump::RowStart), at("B6"));
    assert_eq!(jump(&workbook, "A6", Jump::RowStart), at("A6"));
    assert_eq!(jump(&workbook, "D6", Jump::SheetStart), at("B3"));
}

#[test]
fn pages_move_by_what_fits_and_never_land_on_a_hidden_row() {
    let (workbook, layout) = book(true);
    let row = layout.rows[0].size;
    let page = |from: &str, rows: f64, down| {
        jump_cell(
            &workbook.sheets[0],
            &layout,
            at(from),
            Jump::Page {
                height: row * rows,
                down,
            },
        )
    };
    assert_eq!(page("A1", 10.0, true), at("A12"));
    assert_eq!(page("A12", 10.0, false), at("A1"));
    assert_eq!(page("B1", 6.0, true), at("B8"));
    assert_eq!(page("A6", 0.0, true), at("A8"));
    assert_eq!(page("A8", 0.0, false), at("A6"));
    assert_eq!(page("A20", 99.0, true).row as usize, layout.rows.len() - 1);
    assert_eq!(page("A20", 99.0, false), at("A1"));

    // Paging up stops at the first row that scrolls, not among the frozen.
    let (mut workbook, _) = book(false);
    workbook.sheets[0].freeze_pane = Some(FreezePane {
        frozen_columns: 0,
        frozen_rows: 2,
        top_left_cell: None,
    });
    let up = Jump::Page {
        height: row * 99.0,
        down: false,
    };
    let layout = layout_workbook_sheet(&workbook, 0, &LayoutOptions::default()).unwrap();
    assert_eq!(
        jump_cell(&workbook.sheets[0], &layout, at("A8"), up),
        at("A3")
    );
}
