//! Word's cell selection. A selection whose ends lie in different cells of
//! one table selects whole cells: the rectangle of rows and grid columns
//! between the two cells, grown until no merged cell (a `w:gridSpan` or a
//! `w:vMerge` run) straddles its edge. A range from outside a table into it
//! selects whole rows instead; see [`WordDocument::table_row_paragraphs`].

use super::*;

impl WordDocument {
    /// Grows the rectangle of `rows` (inclusive) and grid `columns` (end
    /// exclusive) over every merged cell it cuts through: a cell spanning
    /// grid columns widens it, and a vertical merge extends it to the
    /// merge's first and last rows.
    pub(super) fn grow_cell_rectangle_over_merges(
        table: &Table,
        mut rows: (usize, usize),
        mut columns: (usize, usize),
    ) -> ((usize, usize), (usize, usize)) {
        let boundaries: Vec<Vec<TableCellBoundary>> =
            table.rows.iter().map(Self::row_cell_boundaries).collect();
        let merge = |row: usize, boundary: &TableCellBoundary| {
            table.rows[row].cells[boundary.cell_index]
                .vertical_merge
                .as_deref()
        };
        // Whether the cell at `start` in `row` continues a merge from above.
        let continues_at = |row: usize, start: usize| {
            boundaries.get(row).is_some_and(|cells| {
                cells.iter().any(|other| {
                    other.start == start && merge(row, other).is_some_and(|m| m != "restart")
                })
            })
        };
        loop {
            let before = (rows, columns);
            let rows_before = rows;
            let rows_to_scan = boundaries
                .iter()
                .enumerate()
                .take(rows_before.1 + 1)
                .skip(rows_before.0);
            for (row, row_boundaries) in rows_to_scan {
                for boundary in row_boundaries {
                    if !(boundary.start < columns.1 && columns.0 < boundary.end) {
                        continue;
                    }
                    columns = (columns.0.min(boundary.start), columns.1.max(boundary.end));
                    let merge = merge(row, boundary);
                    // A continued cell belongs to the restart above it; a
                    // restart, to the continued cells below it.
                    if merge.is_some_and(|m| m != "restart") && row == rows.0 && row > 0 {
                        rows.0 -= 1;
                    }
                    if merge.is_some() && row == rows.1 && continues_at(row + 1, boundary.start) {
                        rows.1 += 1;
                    }
                }
            }
            if (rows, columns) == before {
                return (rows, columns);
            }
        }
    }

    /// Each row's paragraphs (nested tables' included) of table `order`.
    pub(crate) fn table_row_paragraphs(&self, order: usize) -> Vec<Vec<usize>> {
        let Some(table) = self.table_by_order(order) else {
            return Vec::new();
        };
        let index_of: HashMap<XmlNodeId, usize> = (0..self.paragraph_count())
            .filter_map(|index| self.paragraph(index)?.node_id.map(|id| (id, index)))
            .collect();
        table
            .rows
            .iter()
            .map(|row| {
                let mut paragraphs = Vec::new();
                for cell in &row.cells {
                    collect_paragraphs(&cell.blocks, &index_of, &mut paragraphs);
                }
                paragraphs
            })
            .collect()
    }
}

fn collect_paragraphs(
    elements: &[BodyElement],
    index_of: &HashMap<XmlNodeId, usize>,
    paragraphs: &mut Vec<usize>,
) {
    for element in elements {
        match element {
            BodyElement::Paragraph(paragraph) => {
                if let Some(index) = paragraph.node_id.and_then(|id| index_of.get(&id)) {
                    paragraphs.push(*index);
                }
            }
            BodyElement::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        collect_paragraphs(&cell.blocks, index_of, paragraphs);
                    }
                }
            }
            BodyElement::Math(_) => {}
        }
    }
}
