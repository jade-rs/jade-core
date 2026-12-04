//! Word's cell selection. A selection whose ends lie in different cells of
//! one table selects whole cells: the rectangle of rows and grid columns
//! between the two cells, grown until no merged cell (a `w:gridSpan` or a
//! `w:vMerge` run) straddles its edge. Editing it works on those cells and
//! leaves every other cell alone, however the cells fall in text order.

use super::*;

impl WordDocument {
    /// The body path of paragraph `index`: a paragraph's or a display
    /// equation's.
    fn body_surface_path(&self, index: usize) -> Option<&[PathEntry]> {
        match self.paragraph_surfaces.get(index)? {
            ParagraphSurface::Body { path } => Some(path),
            ParagraphSurface::Math {
                path: Some(path), ..
            } => Some(path),
            _ => None,
        }
    }

    /// When paragraphs `start` and `end` lie in different cells of one table
    /// (the innermost table holding both), the cells Word selects between
    /// them, each as its paragraphs (nested tables' included), in document
    /// order. `None` when they share a cell or are not both in that table.
    pub fn selected_cells(&self, start: usize, end: usize) -> Option<Vec<Vec<usize>>> {
        let (first, last) = (self.body_surface_path(start)?, self.body_surface_path(end)?);
        let depth = first.iter().zip(last).take_while(|(a, b)| a == b).count();
        let (
            PathEntry::TableCell {
                row: first_row,
                cell: first_cell,
            },
            PathEntry::TableCell {
                row: last_row,
                cell: last_cell,
            },
        ) = (first.get(depth)?.clone(), last.get(depth)?.clone())
        else {
            return None;
        };
        let table_path = &first[..depth];
        let table = Self::table_at_path(self.document.as_ref()?.body.as_ref()?, table_path)?;

        let boundaries: Vec<Vec<TableCellBoundary>> =
            table.rows.iter().map(Self::row_cell_boundaries).collect();
        let extent = |row: usize, cell: usize| {
            boundaries
                .get(row)?
                .get(cell)
                .map(|boundary| (boundary.start, boundary.end - 1))
        };
        let (first_start, first_end) = extent(first_row, first_cell)?;
        let (last_start, last_end) = extent(last_row, last_cell)?;
        let mut rows = (first_row.min(last_row), first_row.max(last_row));
        let mut columns = (first_start.min(last_start), first_end.max(last_end));

        // Grow the rectangle over every merged cell it cuts through.
        let overlaps = |boundary: &TableCellBoundary, columns: (usize, usize)| {
            boundary.start <= columns.1 && boundary.end > columns.0
        };
        loop {
            let before = (rows, columns);
            for row in rows.0..=rows.1 {
                for boundary in &boundaries[row] {
                    if !overlaps(boundary, columns) {
                        continue;
                    }
                    columns = (
                        columns.0.min(boundary.start),
                        columns.1.max(boundary.end - 1),
                    );
                    let merge = table.rows[row].cells[boundary.cell_index]
                        .vertical_merge
                        .as_deref();
                    // A continued cell belongs to the restart above it; a
                    // restart, to the continued cells below it.
                    let continues_at = |row: usize| {
                        boundaries.get(row).is_some_and(|cells| {
                            cells.iter().any(|other| {
                                other.start == boundary.start
                                    && table.rows[row].cells[other.cell_index]
                                        .vertical_merge
                                        .as_deref()
                                        .is_some_and(|merge| merge != "restart")
                            })
                        })
                    };
                    if merge.is_some_and(|merge| merge != "restart") && row == rows.0 && row > 0 {
                        rows.0 -= 1;
                    }
                    if merge.is_some() && row == rows.1 && continues_at(row + 1) {
                        rows.1 += 1;
                    }
                }
            }
            if (rows, columns) == before {
                break;
            }
        }

        let mut selected: Vec<(usize, usize)> = Vec::new();
        for (row, row_boundaries) in boundaries.iter().enumerate().take(rows.1 + 1).skip(rows.0) {
            for boundary in row_boundaries {
                if overlaps(boundary, columns) {
                    selected.push((row, boundary.cell_index));
                }
            }
        }
        let mut cells: Vec<Vec<usize>> = vec![Vec::new(); selected.len()];
        for index in 0..self.paragraph_surfaces.len() {
            let Some(path) = self.body_surface_path(index) else {
                continue;
            };
            if path.len() <= depth || path[..depth] != *table_path {
                continue;
            }
            let PathEntry::TableCell { row, cell } = path[depth] else {
                continue;
            };
            if let Some(position) = selected.iter().position(|&at| at == (row, cell)) {
                cells[position].push(index);
            }
        }
        cells.retain(|paragraphs| !paragraphs.is_empty());
        (cells.len() > 1).then_some(cells)
    }

    fn table_at_path<'a>(body: &'a Body, path: &[PathEntry]) -> Option<&'a Table> {
        let mut elements = &body.elements;
        let mut table = None;
        let mut entries = path.iter();
        while let Some(entry) = entries.next() {
            let PathEntry::Element(index) = *entry else {
                return None;
            };
            let BodyElement::Table(found) = elements.get(index)? else {
                return None;
            };
            table = Some(&**found);
            match entries.next() {
                Some(PathEntry::TableCell { row, cell }) => {
                    elements = &found.rows.get(*row)?.cells.get(*cell)?.blocks;
                }
                Some(PathEntry::Element(_)) => return None,
                None => break,
            }
        }
        table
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

impl WordDocument {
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
