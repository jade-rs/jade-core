//! The grid a table's cells occupy, for Word's rectangle of cells
//! ([`CellRectSelection::between`]), which the canvas highlight shares.

use super::*;
use jade_docx_layout::selection::GridCell;

impl WordDocument {
    /// Each cell of `table` with its row and physical index, and its place
    /// in the table's grid. A `w:vMerge` restart spans the rows of the
    /// continuations below it; a continuation spans its own row only.
    pub(super) fn table_grid_cells(table: &Table) -> Vec<(usize, usize, GridCell)> {
        let boundaries: Vec<Vec<TableCellBoundary>> =
            table.rows.iter().map(Self::row_cell_boundaries).collect();
        let merge = |row: usize, cell: usize| table.rows[row].cells[cell].vertical_merge.as_deref();
        let continues = |row: usize, boundary: &TableCellBoundary| {
            boundaries.get(row).is_some_and(|cells| {
                cells.iter().any(|other| {
                    other.start == boundary.start
                        && other.end == boundary.end
                        && merge(row, other.cell_index).is_some_and(|merge| merge != "restart")
                })
            })
        };
        let mut cells = Vec::new();
        for (row, row_boundaries) in boundaries.iter().enumerate() {
            for boundary in row_boundaries {
                let mut row_span = 1;
                if merge(row, boundary.cell_index) == Some("restart") {
                    while continues(row + row_span, boundary) {
                        row_span += 1;
                    }
                }
                cells.push((
                    row,
                    boundary.cell_index,
                    GridCell {
                        row,
                        row_span,
                        column: boundary.start,
                        column_span: boundary.end - boundary.start,
                    },
                ));
            }
        }
        cells
    }
}
