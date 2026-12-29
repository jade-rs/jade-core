//! The grid a table's cells occupy, for Word's rectangle of cells
//! ([`CellRectSelection::between`]), which the canvas highlight shares.

use super::*;
use jade_docx_layout::selection::GridCell;

/// Finds the outermost table containing one endpoint but not the other.
fn crossed_body_table_path<'a>(
    inside: &'a [PathEntry],
    outside: &[PathEntry],
) -> Option<&'a [PathEntry]> {
    inside.iter().enumerate().find_map(|(index, entry)| {
        let table = &inside[..index];
        (matches!(entry, PathEntry::TableCell { .. }) && !outside.starts_with(table))
            .then_some(table)
    })
}

impl WordDocument {
    /// The whole rows selected at a table edge by a range in layout coordinates.
    pub fn expanded_rendered_table_row_selection(
        &self,
        range: SelectionRange,
    ) -> Option<ExpandedTableRowSelection> {
        if self.paragraphs_share_a_container(range.anchor.paragraph, range.focus.paragraph) {
            return None;
        }
        let range = SelectionRange::new(
            self.rendered_to_model_text_position(range.anchor),
            self.rendered_to_model_text_position(range.focus),
        );
        let rows = self.expanded_table_row_selection(range)?;
        self.table_cell_rectangle(range).is_none().then_some(rows)
    }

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
                        true,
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

    // Expanding a partial row must not discard a visible insertion or
    // move outside the requested range. Fall back to text deletion there.
    fn has_visible_revision(&self, paragraph: usize, from: usize, to: usize) -> bool {
        if from >= to {
            return false;
        }
        let Some(paragraph) = self.paragraph(paragraph) else {
            return false;
        };
        let mut offset = 0;
        paragraph.runs.iter().any(|run| {
            let start = offset;
            offset += run.text.len();
            start < to
                && offset > from
                && offset > start
                && run
                    .revision
                    .as_ref()
                    .is_some_and(|mark| !mark.is_deletion())
        })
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
                if self.has_visible_revision(end.paragraph, end.offset, usize::MAX) {
                    return None;
                }
                let at_row_start = rows[row].first() == Some(&end.paragraph)
                    && self.has_only_deleted_text(end.paragraph, 0, end.offset);
                Some(0..row + usize::from(!at_row_start))
            }
            (Some(row), None) => {
                if self.has_visible_revision(start.paragraph, 0, start.offset) {
                    return None;
                }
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

    fn expand_body_table_rows(
        &self,
        start: TextPosition,
        end: TextPosition,
        start_path: &[PathEntry],
        end_path: &[PathEntry],
    ) -> Option<ExpandedTableRowSelection> {
        let endpoints = [
            (crossed_body_table_path(start_path, end_path), start),
            (crossed_body_table_path(end_path, start_path), end),
        ];
        if endpoints.iter().all(|(path, _)| path.is_none()) {
            return None;
        }
        let start_index = self.body_index_for_surface(start.paragraph)?;
        let end_index = self.body_index_for_surface(end.paragraph)?;
        let mut selection = ExpandedTableRowSelection {
            paragraphs: self.body_surface_indices[start_index..=end_index]
                .iter()
                .map(|&paragraph| (paragraph, false))
                .collect(),
            tables: Vec::new(),
        };
        for (path, endpoint) in endpoints {
            let Some(path) = path else { continue };
            let table = self.body_table_at_path(path)?;
            let row_at = |paragraph| match self.paragraph_surfaces.get(paragraph)? {
                ParagraphSurface::Body {
                    path: paragraph_path,
                } => match paragraph_path.strip_prefix(path)?.first()? {
                    PathEntry::TableCell { row, .. } => Some(*row),
                    PathEntry::Element(_) => None,
                },
                _ => None,
            };
            // Body surfaces visit a table's descendants consecutively. Start
            // at that span rather than indexing every paragraph in the file.
            let inside = self.body_index_for_surface(endpoint.paragraph)?;
            let first = self.body_surface_indices[..=inside]
                .partition_point(|&paragraph| row_at(paragraph).is_none());
            let mut rows = vec![Vec::new(); table.rows.len()];
            for &paragraph in &self.body_surface_indices[first..] {
                let Some(row) = row_at(paragraph) else { break };
                rows.get_mut(row)?.push(paragraph);
                selection.paragraphs.remove(&paragraph);
            }
            let selected = self.rows_in_crossing_range(&rows, start, end)?;
            let paragraphs: Vec<_> = rows[selected.clone()].iter().flatten().copied().collect();
            if paragraphs.is_empty() {
                continue;
            }
            let mut order = 0;
            let table_order = self
                .visit_body_tables(|candidate| {
                    if std::ptr::eq(candidate, table) {
                        ControlFlow::Break(order)
                    } else {
                        order += 1;
                        ControlFlow::Continue(())
                    }
                })
                .break_value()?;
            selection
                .paragraphs
                .extend(paragraphs.iter().map(|&paragraph| (paragraph, true)));
            selection.tables.push(SelectedTableRows {
                table_node_id: table.node_id,
                table_order,
                rows: selected,
                paragraphs,
            });
        }
        selection.tables.sort_by_key(|table| table.table_order);
        Some(selection)
    }

    /// For a selection crossing a table edge, returns the selected paragraph
    /// indices in document order. A true value selects the whole paragraph,
    /// including text beyond an original selection endpoint inside the row.
    pub fn expanded_table_row_selection(
        &self,
        selection: SelectionRange,
    ) -> Option<ExpandedTableRowSelection> {
        let (start, end) = selection.normalized();
        if start.paragraph == end.paragraph {
            return None;
        }
        if let (
            ParagraphSurface::Body { path: start_path },
            ParagraphSurface::Body { path: end_path },
        ) = (
            self.paragraph_surfaces.get(start.paragraph)?,
            self.paragraph_surfaces.get(end.paragraph)?,
        ) {
            return self.expand_body_table_rows(start, end, start_path, end_path);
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
                    table_node_id: Some(id),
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
