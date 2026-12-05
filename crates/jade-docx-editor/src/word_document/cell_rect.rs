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

impl WordDocument {
    /// Each row's paragraphs of table `order`, those of nested tables and
    /// text boxes included: what a range from outside the table into it
    /// selects, row by row.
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
                    super::table_revisions::collect_row_paragraphs(
                        &cell.blocks,
                        &index_of,
                        &mut paragraphs,
                    );
                }
                paragraphs
            })
            .collect()
    }
}

impl WordDocument {
    /// The editable table's order in the body, including nested tables.
    pub(crate) fn table_order_for_node(&self, id: XmlNodeId) -> Option<usize> {
        let mut order = 0;
        self.visit_body_tables(|table| {
            if table.node_id == Some(id) {
                return ControlFlow::Break(order);
            }
            order += 1;
            ControlFlow::Continue(())
        })
        .break_value()
    }

    /// Checks the edge of a row in accepted-view model coordinates. Leading
    /// or trailing deleted runs do not make an otherwise empty edge partial.
    pub(crate) fn has_only_deleted_text(&self, paragraph: usize, from: usize, to: usize) -> bool {
        let Some(paragraph) = self.paragraph(paragraph) else {
            return false;
        };
        let mut offset = 0;
        for run in &paragraph.runs {
            let end = offset + run.text.len();
            if offset < to
                && end > from
                && !run.revision.as_ref().is_some_and(|mark| mark.is_deletion())
            {
                return false;
            }
            offset = end;
        }
        to <= offset
    }

    /// Rows reached by a selection with one endpoint outside the table. An
    /// endpoint on the outer edge of a row does not select that row.
    pub(crate) fn rows_in_crossing_range(
        &self,
        rows: &[Vec<usize>],
        start: TextPosition,
        end: TextPosition,
    ) -> Option<std::ops::Range<usize>> {
        let start_row = rows.iter().position(|row| row.contains(&start.paragraph));
        let end_row = rows.iter().position(|row| row.contains(&end.paragraph));
        match (start_row, end_row) {
            (None, Some(row)) => {
                let at_row_start = rows[row].first() == Some(&end.paragraph)
                    && self.has_only_deleted_text(end.paragraph, 0, end.offset);
                Some(0..row + usize::from(!at_row_start))
            }
            (Some(row), None) => {
                let last = rows[row]
                    .iter()
                    .rev()
                    .find(|&&paragraph| self.is_body_paragraph_surface(paragraph));
                let at_row_end = last == Some(&start.paragraph)
                    && self
                        .paragraph_text_len_at(start.paragraph)
                        .is_some_and(|len| {
                            self.has_only_deleted_text(start.paragraph, start.offset, len)
                        });
                Some(row + usize::from(at_row_end)..rows.len())
            }
            _ => None,
        }
    }

    /// For a selection crossing a table edge, returns the selected paragraph
    /// indices in document order. A true value selects the whole paragraph,
    /// including text beyond an original selection endpoint inside the row.
    pub fn expanded_table_row_selection(
        &self,
        selection: SelectionRange,
    ) -> Option<ExpandedTableRowSelection> {
        let (start, end) = selection.normalized();
        if start.paragraph == end.paragraph
            || (self.is_top_level_body_paragraph_surface(start.paragraph)
                && self.is_top_level_body_paragraph_surface(end.paragraph))
        {
            return None;
        }

        let mut crossed = HashSet::new();
        let mut included = BTreeMap::new();
        let mut selected_rows = Vec::new();
        let story = |index| {
            self.paragraph_story(index).map(|mut story| {
                match &mut story {
                    ParagraphStory::Body { index } => *index = 0,
                    ParagraphStory::TextBox { paragraph, .. }
                    | ParagraphStory::Footnote { paragraph, .. }
                    | ParagraphStory::Endnote { paragraph, .. } => *paragraph = 0,
                }
                story
            })
        };
        let selected_story = story(start.paragraph)?;
        let in_story = |paragraph| story(paragraph).as_ref() == Some(&selected_story);
        self.visit_table_paragraphs(|id, paragraphs| {
            if paragraphs.contains(&start.paragraph) == paragraphs.contains(&end.paragraph)
                || paragraphs
                    .iter()
                    .any(|paragraph| crossed.contains(paragraph))
            {
                return;
            }
            let Some(order) = self.table_order_for_node(id) else {
                return;
            };
            let rows = self.table_row_paragraphs(order);
            let Some(selected) = self.rows_in_crossing_range(&rows, start, end) else {
                return;
            };
            crossed.extend(paragraphs.iter().copied());
            let selected_paragraphs: Vec<_> = rows[selected.clone()]
                .iter()
                .flatten()
                .copied()
                .filter(|&paragraph| in_story(paragraph))
                .collect();
            included.extend(
                selected_paragraphs
                    .iter()
                    .map(|&paragraph| (paragraph, true)),
            );
            if !selected_paragraphs.is_empty() {
                selected_rows.push(SelectedTableRows {
                    table_order: order,
                    rows: selected,
                    paragraphs: selected_paragraphs,
                });
            }
        });
        if crossed.is_empty() {
            return None;
        }
        included.extend(
            (start.paragraph..=end.paragraph)
                .filter(|paragraph| !crossed.contains(paragraph) && in_story(*paragraph))
                .map(|paragraph| (paragraph, false)),
        );
        Some(ExpandedTableRowSelection {
            paragraphs: included,
            tables: selected_rows,
        })
    }
}
