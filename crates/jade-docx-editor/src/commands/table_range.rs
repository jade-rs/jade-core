//! A text selection covering every paragraph of a table deletes its structure,
//! rather than leaving an empty grid. Partial-cell selections keep their cells.

use super::delete_table::DeleteTableCommand;
use super::inline_objects::{inline_objects_in_range, InlineObject};
use super::insert_text::InsertTextCommand;
use super::range_notes::{note_marks_in_rendered_range, DeleteRangeNotesCommand};
use super::snapshot_edit::{delete_orphaned_comments, EditScope, SnapshotEditCommand};
use super::{Command, CommandContext, CommandError, CommandResult};
use crate::document::BodyElement;
use crate::docx_xml::XmlNodeId;
use crate::word_document::{TableCellRectangle, WordDocument, WordDocumentSnapshot};
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use std::collections::{HashMap, HashSet};

/// Clears the cells in the rectangle, then puts replacement text in its
/// first cell. Children keep their normal undo records, and the whole edit is
/// one history step.
pub(crate) struct ReplaceTableCellContentsCommand {
    rectangle: TableCellRectangle,
    text: String,
    applied: Vec<Box<dyn Command>>,
    previous_selection: Option<SelectionRange>,
}

impl ReplaceTableCellContentsCommand {
    pub(crate) fn new(rectangle: TableCellRectangle, text: String) -> Self {
        Self {
            rectangle,
            text,
            applied: Vec::new(),
            previous_selection: None,
        }
    }

    fn execute_child(
        &mut self,
        mut command: Box<dyn Command>,
        ctx: &mut CommandContext<'_>,
    ) -> CommandResult<()> {
        command.apply(ctx)?;
        self.applied.push(command);
        Ok(())
    }

    fn replace_cell(&mut self, ctx: &mut CommandContext<'_>, cell: usize) -> CommandResult<()> {
        let cell_range = |document: &WordDocument, rectangle: &TableCellRectangle| {
            rectangle
                .cell_range(document, cell)
                .ok_or(CommandError::ParagraphUnavailable)
        };
        let range = cell_range(ctx.document, &self.rectangle)?;
        let tracking = ctx.document.revision_session().is_some();
        let objects = inline_objects_in_range(ctx.document, range);
        // Work from the end. Removing an inline text box can remove its
        // surfaces too, without moving any of the earlier object targets.
        for object in objects.into_iter().rev() {
            let (paragraph, run) = object.key();
            if !ctx.document.is_body_paragraph_surface(paragraph)
                || (tracking && matches!(object, InlineObject::Equation { .. }))
                || (tracking
                    && ctx
                        .document
                        .paragraph(paragraph)
                        .and_then(|p| p.runs.get(run))
                        .and_then(|run| run.revision.as_ref())
                        .is_some_and(|mark| mark.is_deletion()))
            {
                continue;
            }
            self.execute_child(object.command(), ctx)?;
        }

        let range = cell_range(ctx.document, &self.rectangle)?;
        let model = self
            .rectangle
            .cell(ctx.document, cell)
            .ok_or(CommandError::ParagraphUnavailable)?;
        let nested = model
            .blocks
            .iter()
            .any(|block| matches!(block, BodyElement::Table(_)));
        let cell_id = model.node_id;
        let text = if cell == 0 && !nested {
            self.text.clone()
        } else {
            String::new()
        };
        let (start, end) = range.normalized();
        if nested || start != end || !text.is_empty() {
            let insert = InsertTextCommand::new(range, text, None);
            let command: Box<dyn Command> = if nested {
                let scope = cell_id.map_or(TableDeletion::Range, TableDeletion::Cell);
                Box::new(insert.with_table_deletion(scope))
            } else {
                Box::new(insert)
            };
            let marks = if (start.paragraph..=end.paragraph)
                .any(|index| !ctx.document.reference_marker_spans(index).is_empty())
            {
                note_marks_in_rendered_range(ctx.document, range)
            } else {
                Vec::new()
            };
            let command = if marks.is_empty() {
                command
            } else {
                Box::new(DeleteRangeNotesCommand::new(command, marks))
            };
            *ctx.selection = Some(range);
            self.execute_child(command, ctx)?;
        } else {
            *ctx.selection = Some(SelectionRange::collapsed(start));
        }

        if cell == 0 {
            // Deleting a nested table can remove the original first paragraph.
            // Removing a note can also shift the first cell's surface index.
            let (mut start, _) = cell_range(ctx.document, &self.rectangle)?.normalized();
            // With changes tracked the nested table is still there. The text
            // goes beside it: accepting the change takes what is in it.
            if nested {
                let own = self
                    .rectangle
                    .cell(ctx.document, cell)
                    .into_iter()
                    .flat_map(|cell| &cell.blocks)
                    .find_map(|block| match block {
                        BodyElement::Paragraph(paragraph) => paragraph.node_id,
                        _ => None,
                    });
                if let Some(index) = own.and_then(|id| index_of(ctx.document, id)) {
                    start = TextPosition::new(index, 0);
                }
            }
            let offset = ctx
                .selection
                .filter(|_| !nested)
                .map_or(0, |selection| selection.focus.offset);
            let caret = SelectionRange::collapsed(TextPosition::new(start.paragraph, offset));
            *ctx.selection = Some(caret);
            if nested && !self.text.is_empty() {
                self.execute_child(
                    Box::new(InsertTextCommand::new(caret, self.text.clone(), None)),
                    ctx,
                )?;
            }
        }
        Ok(())
    }
}

impl Command for ReplaceTableCellContentsCommand {
    fn name(&self) -> &'static str {
        "insert_text"
    }

    fn is_deletion(&self) -> bool {
        self.text.is_empty()
    }

    fn records_by_comparison(&self, document: &crate::word_document::WordDocument) -> bool {
        (0..self.rectangle.len())
            .filter_map(|cell| self.rectangle.cell_range(document, cell))
            .any(|range| document.selects_an_equation(range))
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.previous_selection = *ctx.selection;
        // The comments whose reference marks the cells hold go with them, as
        // in Word, rather than staying on an emptied cell. With changes
        // tracked they stay until the deletion is accepted.
        if ctx.document.revision_session().is_none() {
            let mut comments: Vec<String> = self
                .rectangle
                .paragraphs(ctx.document)
                .filter_map(|index| ctx.document.paragraph(index))
                .flat_map(|paragraph| &paragraph.runs)
                .flat_map(|run| run.comment_reference_ids.iter().cloned())
                .collect();
            comments.sort();
            comments.dedup();
            if !comments.is_empty() {
                let command = SnapshotEditCommand::with_scope(
                    "delete_comment",
                    EditScope::Document,
                    move |document| {
                        let comments: Vec<&String> = comments
                            .iter()
                            .filter(|id| document.comments.contains_key(*id))
                            .collect();
                        delete_orphaned_comments(document, &comments)
                    },
                );
                if let Err(error) = self.execute_child(Box::new(command), ctx) {
                    self.undo(ctx)?;
                    return Err(error);
                }
            }
        }
        // Right to left keeps every earlier cell address stable. The first
        // selected cell runs last so its caret becomes the result.
        for cell in (0..self.rectangle.len()).rev() {
            if let Err(error) = self.replace_cell(ctx, cell) {
                self.undo(ctx)?;
                return Err(error);
            }
        }
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        while let Some(mut command) = self.applied.pop() {
            command.undo(ctx)?;
        }
        *ctx.selection = self.previous_selection;
        Ok(())
    }

    fn should_record_history(&self) -> bool {
        !self.applied.is_empty()
    }
}

fn len(document: &WordDocument, paragraph: usize) -> usize {
    document
        .paragraph(paragraph)
        .map_or(0, |p| p.runs.iter().map(|run| run.text.len()).sum())
}

fn index_of(document: &WordDocument, id: XmlNodeId) -> Option<usize> {
    (0..document.paragraph_count())
        .find(|index| document.paragraph(*index).and_then(|p| p.node_id) == Some(id))
}

#[derive(Clone, Copy)]
pub(super) enum TableDeletion {
    Range,
    Cell(XmlNodeId),
}

/// The range is given in model offsets and in `rendered` ones, which say on
/// which side of a picture, a text box or a note mark an end is.
pub(super) fn delete_range_with_tables(
    ctx: &mut CommandContext<'_>,
    (start, end): (TextPosition, TextPosition),
    rendered: (TextPosition, TextPosition),
    scope: TableDeletion,
) -> CommandResult<Option<WordDocumentSnapshot>> {
    if matches!(scope, TableDeletion::Range) && start == end {
        return Ok(None);
    }
    // A top-level body paragraph cannot belong to a table. This also
    // excludes text box paragraphs, which can belong to nested tables.
    if (start.paragraph..=end.paragraph)
        .all(|index| ctx.document.is_top_level_body_paragraph_surface(index))
    {
        return Ok(None);
    }
    // A text box or note listed between the ends, after the paragraph that
    // holds it, is not in the range: it goes or stays with its run.
    let in_range = |document: &WordDocument, index: usize| {
        document.paragraphs_share_a_story(index, start.paragraph)
            || document.paragraphs_share_a_story(index, end.paragraph)
    };
    let raw = ctx.document.raw_document.as_ref();
    let cell_path = match scope {
        TableDeletion::Range => None,
        TableDeletion::Cell(cell) => raw.and_then(|raw| raw.path(cell)),
    };
    let mut tables = Vec::new();
    let mut partial_rows: Vec<(XmlNodeId, std::ops::Range<usize>)> = Vec::new();
    let mut covered = HashSet::new();
    // The paragraphs of a table only one end lies in, which the range
    // takes whole rows of or nothing: none of them is text to delete,
    // whatever their indices (a text box anchored in a kept row is indexed
    // after its host, between the range's ends).
    let mut row_tables = HashSet::new();
    // The last paragraph of the table taken whole that the range ends in.
    let mut end_table_last = None;
    ctx.document.visit_table_paragraphs(|id, paragraphs| {
        if paragraphs.is_empty() || paragraphs.iter().any(|p| covered.contains(p)) {
            return;
        }
        if matches!(scope, TableDeletion::Range) && !in_range(ctx.document, paragraphs[0]) {
            return;
        }
        // A table nested in a crossed table, in a cell or a text box, sits in
        // a row the range keeps: the rows it takes are covered above. Tables
        // are visited outermost first.
        if matches!(scope, TableDeletion::Range)
            && paragraphs.iter().all(|p| row_tables.contains(p))
        {
            return;
        }
        let selected = match scope {
            // An explicit cell rectangle includes all nested tables, even
            // when its last paragraph is empty and the range ends at zero.
            TableDeletion::Cell(_) => cell_path.as_ref().is_some_and(|cell| {
                raw.and_then(|raw| raw.path(id))
                    .is_some_and(|table| table.as_slice().starts_with(cell.as_slice()))
            }),
            // Selecting just the text inside a table does not select its grid.
            TableDeletion::Range
                if paragraphs.first() == Some(&start.paragraph)
                    && paragraphs.last() == Some(&end.paragraph) =>
            {
                false
            }
            TableDeletion::Range => paragraphs.iter().all(|p| {
                *p >= start.paragraph
                && *p <= end.paragraph
                && (*p != start.paragraph || ctx.document.has_only_deleted_text(*p, 0, start.offset))
                // The range end is exclusive. Reaching an empty cell at offset
                // zero does not select that cell or its enclosing table.
                && (*p != end.paragraph
                    || (end.offset > 0
                        && ctx.document.has_only_deleted_text(*p, end.offset, len(ctx.document, *p))))
            }),
        };
        if selected {
            if paragraphs.contains(&end.paragraph) {
                end_table_last = paragraphs.last().copied();
            }
            covered.extend(paragraphs.iter().copied());
            tables.push(id);
            return;
        }
        if !matches!(scope, TableDeletion::Range) {
            return;
        }
        // A range from outside a table into it selects whole rows, as in
        // Word: those from the table's edge to the row the range ends (or
        // starts) in. Rows a deletion selects go, or with changes tracked
        // are marked deleted, rather than having just part of their text
        // cleared. Both ends are exclusive: a range ending at the start of a
        // row, or starting at the end of one, does not reach that row.
        let start_inside = paragraphs.contains(&start.paragraph);
        let end_inside = paragraphs.contains(&end.paragraph);
        if start_inside == end_inside {
            return;
        }
        row_tables.extend(paragraphs.iter().copied());
        let Some(order) = ctx.document.table_order_for_node(id) else {
            return;
        };
        let rows = ctx.document.table_row_paragraphs(order);
        let Some(selected) = ctx.document.rows_in_crossing_range(&rows, start, end) else {
            return;
        };
        if selected.is_empty() {
            return;
        }
        if selected.len() == rows.len() {
            if end_inside {
                end_table_last = paragraphs.last().copied();
            }
            covered.extend(paragraphs.iter().copied());
            tables.push(id);
            return;
        }
        for row in &rows[selected.clone()] {
            covered.extend(row.iter().copied());
        }
        partial_rows.push((id, selected));
    });
    if tables.is_empty() && partial_rows.is_empty() {
        return Ok(None);
    }
    // Stable raw IDs survive removal of preceding tables and paragraphs.
    let outside: Vec<_> = (start.paragraph..=end.paragraph)
        .filter(|p| !covered.contains(p) && !row_tables.contains(p))
        .filter(|p| !matches!(scope, TableDeletion::Range) || in_range(ctx.document, *p))
        .filter_map(|p| {
            Some((
                ctx.document.paragraph(p)?.node_id?,
                if p == start.paragraph {
                    start.offset
                } else {
                    0
                },
                if p == end.paragraph {
                    end.offset
                } else {
                    len(ctx.document, p)
                },
            ))
        })
        .collect();
    // A table taken whole up to the range's end joins the text before it
    // to the paragraph after it.
    let following = end_table_last.and_then(|last| ctx.document.paragraph(last + 1)?.node_id);
    let start_node = (ctx.document.paragraph(start.paragraph)).and_then(|p| p.node_id);
    let end_node = (ctx.document.paragraph(end.paragraph)).and_then(|p| p.node_id);
    let tracking = ctx.document.revision_session().is_some();
    let selected_tables = tables.iter().copied().collect();
    let table_boundaries: HashMap<_, _> = outside
        .iter()
        .filter_map(|(id, _, to)| {
            let index = index_of(ctx.document, *id)?;
            if *to < len(ctx.document, index) {
                return None;
            }
            let next = ctx
                .document
                .paragraph_after_removed_tables(index, &selected_tables)?;
            Some((*id, ctx.document.paragraph(next)?.node_id?))
        })
        .collect();
    let snapshot = ctx
        .document
        .snapshot_including_package()
        .ok_or(CommandError::DocumentUnavailable)?;
    let previous_selection = *ctx.selection;
    let result = (|| -> CommandResult<()> {
        // Deleting a row rewrites its table under a new id, but no table
        // goes, so each keeps its order.
        let partial_rows: Vec<(usize, std::ops::Range<usize>)> = partial_rows
            .into_iter()
            .map(|(id, rows)| {
                Ok((
                    ctx.document
                        .table_order_for_node(id)
                        .ok_or(CommandError::DocumentUnavailable)?,
                    rows,
                ))
            })
            .collect::<CommandResult<_>>()?;
        for (order, rows) in partial_rows.into_iter().rev() {
            for row in rows.rev() {
                let remove = !tracking
                    || ctx
                        .document
                        .track_table_row_deletion(order, row)
                        .map_err(CommandError::Custom)?;
                if remove {
                    ctx.document
                        .delete_table_row(order, row)
                        .map_err(CommandError::Custom)?;
                }
            }
        }
        for id in tables.into_iter().rev() {
            let order = (0..)
                .take_while(|order| ctx.document.table_by_order(*order).is_some())
                .find(|order| {
                    ctx.document.table_by_order(*order).and_then(|t| t.node_id) == Some(id)
                })
                .ok_or(CommandError::DocumentUnavailable)?;
            DeleteTableCommand::new(order).apply(ctx)?;
        }
        let mut groups: Vec<Vec<(XmlNodeId, usize, usize)>> = Vec::new();
        for item in outside {
            let index = index_of(ctx.document, item.0).ok_or(CommandError::ParagraphUnavailable)?;
            let joins = groups
                .last()
                .and_then(|group| group.last())
                .and_then(|last| index_of(ctx.document, last.0))
                .is_some_and(|last| {
                    (last + 1..=index)
                        .filter(|p| *p == index || ctx.document.paragraphs_share_a_story(last, *p))
                        .all(|p| ctx.document.paragraphs_share_a_container(last, p))
                });
            if joins {
                groups.last_mut().unwrap().push(item);
            } else {
                groups.push(vec![item]);
            }
        }
        for group in groups.into_iter().rev() {
            let first = group.first().unwrap();
            let last = group.last().unwrap();
            let from = index_of(ctx.document, first.0).unwrap();
            let from = if Some(first.0) == start_node {
                TextPosition::new(from, rendered.0.offset)
            } else {
                (ctx.document).model_to_rendered_text_position(TextPosition::new(from, first.1))
            };
            let to = index_of(ctx.document, last.0).unwrap();
            let mut to = if Some(last.0) == end_node {
                TextPosition::new(to, rendered.1.offset)
            } else {
                // With what stands behind the last of its text.
                TextPosition::new(to, ctx.document.rendered_paragraph_len(to))
            };
            // After physical table removal the selected heading's paragraph
            // mark can join the following body paragraph in the normal path.
            if !tracking {
                if let Some(next) = following.and_then(|id| index_of(ctx.document, id)) {
                    if to.paragraph + 1 == next
                        && ctx
                            .document
                            .paragraphs_share_a_container(to.paragraph, next)
                    {
                        to = TextPosition::new(next, 0);
                    }
                }
            }
            // What stands at the start of a later paragraph without text goes
            // with it.
            let from_start = first.1 == 0 && Some(first.0) != start_node;
            let range = SelectionRange {
                anchor: from,
                focus: to,
            };
            InsertTextCommand::new(range, String::new(), None)
                .starting_at_paragraph_start(from_start)
                .apply(ctx)?;
            if tracking {
                if let Some(index) = group
                    .iter()
                    .rev()
                    .find_map(|item| index_of(ctx.document, item.0))
                {
                    // This group's boundary is selected only when the range
                    // continues into one of the tables covered above.
                    if let Some(next) = table_boundaries
                        .get(&last.0)
                        .and_then(|id| index_of(ctx.document, *id))
                    {
                        if ctx.document.story_neighbor(index, true) == Some(next)
                            && ctx.document.paragraphs_share_a_container(index, next)
                        {
                            // Cancelling an inserted table removes it now;
                            // its heading boundary is still a tracked edit.
                            ctx.document.mark_deleted_paragraph_break(index)
                        } else {
                            ctx.document
                                .mark_deleted_paragraph_break_before_tables(index, &selected_tables)
                        }
                        .map_err(CommandError::Custom)?;
                    }
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        ctx.document.restore_snapshot(snapshot);
        *ctx.selection = previous_selection;
        return Err(error);
    }
    Ok(Some(snapshot))
}
