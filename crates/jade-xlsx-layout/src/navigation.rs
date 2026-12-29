//! Keyboard movement uses the same visible axes as drawing and hit testing.

use crate::{AxisEntry, SheetLayout};
use jade_xlsx_reader::{CellRef, Sheet};

/// Steps across visible cells, leaving a merge at its outer edge and landing
/// on a destination merge's anchor. At a grid boundary the selection stays put.
pub fn move_cell(
    sheet: &Sheet,
    layout: &SheetLayout,
    from: CellRef,
    d_column: i32,
    d_row: i32,
) -> CellRef {
    let merge = sheet.merge_at(from);
    let start = merge.map(|range| range.start).unwrap_or(from);
    let end = merge.map(|range| range.end).unwrap_or(from);
    let column_from = if d_column > 0 {
        end.column
    } else {
        start.column
    };
    let row_from = if d_row > 0 { end.row } else { start.row };
    let landed = CellRef::new(
        step_axis(&layout.columns, column_from, d_column),
        step_axis(&layout.rows, row_from, d_row),
    );
    sheet
        .merge_at(landed)
        .map(|range| range.start)
        .unwrap_or(landed)
}

/// Where a key that moves further than one cell lands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Jump {
    /// Ctrl+arrow: the edge of the run of filled cells in a direction, or the
    /// next filled cell past a gap, or the edge of the grid.
    DataEdge { d_column: i32, d_row: i32 },
    /// Home: the row's first cell past the frozen columns.
    RowStart,
    /// End: the row's last filled cell.
    RowEnd,
    /// Ctrl+Home: the first cell past the frozen rows and columns.
    SheetStart,
    /// Ctrl+End: where the last used row meets the last used column.
    SheetEnd,
    /// Page Up and Page Down: as many rows as scroll in a view `height` px
    /// high.
    Page { height: f64, down: bool },
}

/// The visible cell `jump` leads to from `from`; a merge gives its anchor.
pub fn jump_cell(sheet: &Sheet, layout: &SheetLayout, from: CellRef, jump: Jump) -> CellRef {
    let landed = match jump {
        Jump::DataEdge { d_column, d_row } => data_edge(sheet, layout, from, d_column, d_row),
        Jump::RowStart => {
            let first = if from.column < layout.frozen_columns {
                0
            } else {
                layout.frozen_columns
            };
            CellRef::new(visible_from(&layout.columns, first), from.row)
        }
        Jump::RowEnd => {
            let last = sheet.row(from.row).and_then(|row| {
                row.cells
                    .iter()
                    .rev()
                    .find(|cell| is_filled(cell) && shows(&layout.columns, cell.reference.column))
            });
            last.map_or(from, |cell| cell.reference)
        }
        Jump::SheetStart => CellRef::new(
            visible_from(&layout.columns, layout.frozen_columns),
            visible_from(&layout.rows, layout.frozen_rows),
        ),
        Jump::SheetEnd => {
            let row = sheet
                .rows
                .iter()
                .rev()
                .find(|row| !row.cells.is_empty() && shows(&layout.rows, row.index));
            let column = sheet
                .rows
                .iter()
                .flat_map(|row| row.cells.iter().rev())
                .map(|cell| cell.reference.column)
                .filter(|column| shows(&layout.columns, *column))
                .max();
            CellRef::new(column.unwrap_or(0), row.map_or(0, |row| row.index))
        }
        Jump::Page { height, down } => CellRef::new(from.column, page(layout, from, height, down)),
    };
    sheet
        .merge_at(landed)
        .map(|range| range.start)
        .unwrap_or(landed)
}

fn is_filled(cell: &jade_xlsx_reader::Cell) -> bool {
    !cell.value.is_empty() || cell.formula.is_some()
}

fn shows(entries: &[AxisEntry], index: u32) -> bool {
    entries
        .get(index as usize)
        .is_some_and(|entry| !entry.hidden && entry.size > 0.0)
}

/// `index`, or the first entry after it that shows.
fn visible_from(entries: &[AxisEntry], index: u32) -> u32 {
    (index..entries.len() as u32)
        .find(|at| shows(entries, *at))
        .unwrap_or(index)
}

fn data_edge(
    sheet: &Sheet,
    layout: &SheetLayout,
    from: CellRef,
    d_column: i32,
    d_row: i32,
) -> CellRef {
    let filled = |at| sheet.cell_at(at).is_some_and(is_filled);
    let step = |at| move_cell(sheet, layout, at, d_column, d_row);
    let mut current = from;
    let mut next = step(current);
    // From inside a run its last cell; from its end, or a gap, the next run.
    let in_run = filled(current) && next != current && filled(next);
    while next != current {
        if in_run && !filled(next) {
            break;
        }
        current = next;
        if !in_run && filled(current) {
            break;
        }
        next = step(current);
    }
    current
}

/// The row a page away: the one now a page's height from the row left, or at
/// least the next that shows.
fn page(layout: &SheetLayout, from: CellRef, height: f64, down: bool) -> u32 {
    let Some(row) = layout.row(from.row) else {
        return from.row;
    };
    let height = (height - layout.frozen_height()).max(0.0);
    let one = step_axis(&layout.rows, from.row, if down { 1 } else { -1 });
    let offset = if down {
        row.offset + height
    } else {
        row.offset - height
    };
    let last = step_axis(&layout.rows, layout.rows.len() as u32, -1);
    let reached = if offset <= 0.0 {
        0
    } else {
        layout.row_at(offset).unwrap_or(last)
    };
    let reached = if shows(&layout.rows, reached) {
        reached
    } else {
        step_axis(&layout.rows, reached, if down { -1 } else { 1 })
    };
    if down {
        return reached.max(one);
    }
    // Paging stays among the rows that scroll until it starts on the first.
    let top = visible_from(&layout.rows, layout.frozen_rows);
    if from.row > top {
        reached.min(one).max(top)
    } else {
        reached.min(one)
    }
}

fn step_axis(entries: &[AxisEntry], from: u32, delta: i32) -> u32 {
    let mut current = from;
    let direction = delta.signum();
    for _ in 0..delta.unsigned_abs() {
        let mut next = i64::from(current) + i64::from(direction);
        while let Some(entry) = usize::try_from(next)
            .ok()
            .and_then(|index| entries.get(index))
        {
            if !entry.hidden && entry.size > 0.0 {
                current = entry.index;
                break;
            }
            next += i64::from(direction);
        }
        if next < 0 || next >= entries.len() as i64 {
            break;
        }
    }
    current
}
