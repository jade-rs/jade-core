//! Renderer-independent selections used by DOCX editing operations.
//!
//! This crate deliberately contains no layout or rendering code. Both the
//! headless document engine and visual layout layer use these types so callers
//! can move selections between them without conversion.

use serde::{Deserialize, Serialize};

/// Compatibility module for callers that historically imported these types
/// from `jade_docx_layout::selection`.
pub mod selection {
    pub use super::{CellRectSelection, GridCell, SelectionRange, TextPosition};
}

/// A UTF-8 byte offset within a paragraph in document order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TextPosition {
    /// Zero-based paragraph index in the document's flattened paragraph order.
    pub paragraph: usize,
    /// Zero-based UTF-8 byte offset within the paragraph text.
    pub offset: usize,
}

impl TextPosition {
    /// Creates a logical text position.
    #[must_use]
    pub const fn new(paragraph: usize, offset: usize) -> Self {
        Self { paragraph, offset }
    }
}

/// A directional text selection represented by anchor and focus positions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionRange {
    /// The fixed end of the selection.
    pub anchor: TextPosition,
    /// The moving/caret end of the selection.
    pub focus: TextPosition,
}

impl SelectionRange {
    /// Creates a directional range without reordering its endpoints.
    #[must_use]
    pub const fn new(anchor: TextPosition, focus: TextPosition) -> Self {
        Self { anchor, focus }
    }

    /// Creates a collapsed selection (caret) at `position`.
    #[must_use]
    pub const fn collapsed(position: TextPosition) -> Self {
        Self {
            anchor: position,
            focus: position,
        }
    }

    /// Returns whether the anchor and focus refer to the same position.
    #[must_use]
    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.focus
    }

    /// Returns endpoints ordered by document position.
    #[must_use]
    pub fn normalized(&self) -> (TextPosition, TextPosition) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }
}

/// A cell's place in its table's grid: `row_span` rows from `row` and
/// `column_span` grid columns from `column` (a span of 0 counts as 1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridCell {
    pub row: usize,
    pub row_span: usize,
    pub column: usize,
    pub column_span: usize,
}

impl GridCell {
    /// First and last row, inclusive.
    fn rows(&self) -> (usize, usize) {
        (self.row, self.row + self.row_span.max(1) - 1)
    }

    /// First and last grid column, inclusive.
    fn columns(&self) -> (usize, usize) {
        (self.column, self.column + self.column_span.max(1) - 1)
    }
}

/// The row x column region of a rectangular cell selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellRectSelection {
    pub table_id: usize,
    /// First and last row, inclusive.
    pub rows: (usize, usize),
    /// First and last grid column, inclusive.
    pub columns: (usize, usize),
}

impl CellRectSelection {
    /// Word's rectangle of cells between cells `a` and `b` of table
    /// `table_id`, whose cells are `cells`: the rows and grid columns between
    /// them, grown until no merged cell straddles its edge. A cell spanning
    /// grid columns widens it; a vertically merged cell, whose continuations
    /// belong to it, lengthens it. The canvas highlight and the editor's
    /// edits (Delete, typing over, Cut and Copy) both take their cells from
    /// it, so an edit never reaches a cell that was not highlighted.
    pub fn between(table_id: usize, cells: &[GridCell], a: GridCell, b: GridCell) -> Self {
        let union = |x: (usize, usize), y: (usize, usize)| (x.0.min(y.0), x.1.max(y.1));
        let overlaps = |x: (usize, usize), y: (usize, usize)| x.0 <= y.1 && y.0 <= x.1;
        let mut rows = union(a.rows(), b.rows());
        let mut columns = union(a.columns(), b.columns());
        loop {
            let before = (rows, columns);
            for cell in cells {
                if overlaps(cell.rows(), rows) && overlaps(cell.columns(), columns) {
                    rows = union(rows, cell.rows());
                    columns = union(columns, cell.columns());
                }
            }
            if (rows, columns) == before {
                return Self {
                    table_id,
                    rows,
                    columns,
                };
            }
        }
    }

    /// Whether a cell at `row` spanning `column_span` grid columns from
    /// `column` in table `table_id` lies in the selection.
    pub fn contains(&self, table_id: usize, row: usize, column: usize, column_span: usize) -> bool {
        let last = column + column_span.max(1) - 1;
        table_id == self.table_id
            && (self.rows.0..=self.rows.1).contains(&row)
            && column <= self.columns.1
            && last >= self.columns.0
    }
}

#[cfg(test)]
mod tests {
    use super::{SelectionRange, TextPosition};

    #[test]
    fn normalizes_backward_selection() {
        let start = TextPosition::new(1, 2);
        let end = TextPosition::new(3, 4);
        assert_eq!(SelectionRange::new(end, start).normalized(), (start, end));
    }
}

#[cfg(kani)]
mod verification {
    use super::{SelectionRange, TextPosition};

    #[kani::proof]
    fn normalized_orders_both_endpoints() {
        let anchor = TextPosition::new(kani::any(), kani::any());
        let focus = TextPosition::new(kani::any(), kani::any());
        let range = SelectionRange::new(anchor, focus);
        let (start, end) = range.normalized();

        assert!(start <= end);
        assert!((start == anchor && end == focus) || (start == focus && end == anchor));
    }

    #[kani::proof]
    fn collapsed_matches_equal_endpoints() {
        let anchor = TextPosition::new(kani::any(), kani::any());
        let focus = TextPosition::new(kani::any(), kani::any());
        let range = SelectionRange::new(anchor, focus);

        assert_eq!(range.is_collapsed(), anchor == focus);
    }
}
