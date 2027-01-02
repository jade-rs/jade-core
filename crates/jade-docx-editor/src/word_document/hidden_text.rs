//! What hides the text of a table cell besides its own formatting: the row it
//! is in, and the table's style.

use super::*;

thread_local! {
    /// The table being drawn shows the markup (`.0`), or else the original
    /// (`.1`) or the final text: set where a table's drawing starts, read by
    /// the row checks that have no options to hand.
    pub(crate) static ROW_REVISION_VIEW: std::cell::Cell<(bool, bool)> = const { std::cell::Cell::new((true, false)) };
}

/// A row a tracked change takes out of the view shown: a deleted row in the
/// final text, an inserted one in the original.
fn row_revision_hides(row: &TableRow) -> bool {
    let Some(mark) = row.revision.as_deref() else {
        return false;
    };
    let (changes, original) = ROW_REVISION_VIEW.with(std::cell::Cell::get);
    !changes
        && if original {
            mark.insertion_layer().is_some()
        } else {
            mark.is_deletion()
        }
}

/// `w:hidden` hides the row-end marker, not visible cell content.
/// A row collapses only when its content and paragraph markers are hidden too.
pub(crate) fn table_row_is_hidden(row: &TableRow) -> bool {
    if row_revision_hides(row) {
        return true;
    }
    row.style
        .get("hidden")
        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
        && row.cells.iter().all(|cell| {
            cell.blocks.iter().all(|block| match block {
                BodyElement::Paragraph(paragraph) => {
                    let hides_content = |properties: Option<&RunProperties>| {
                        properties.is_some_and(|props| {
                            props.vanish == Some(true) || props.spec_vanish == Some(true)
                        })
                    };
                    hides_content(
                        paragraph
                            .properties
                            .as_ref()
                            .and_then(|props| props.mark_run_properties.as_ref()),
                    ) && paragraph.runs.iter().all(|run| {
                        hides_content(run.properties.as_ref())
                            || (run.text.is_empty()
                                && run.image.is_none()
                                && run.text_box.is_none()
                                && run.math.is_none()
                                && run.field.is_none()
                                && run.note_separator.is_none()
                                && run.footnote_reference_ids.is_empty()
                                && run.endnote_reference_ids.is_empty()
                                && !run.has_footnote_ref
                                && !run.has_endnote_ref)
                    })
                }
                BodyElement::Table(table) => table.rows.iter().all(table_row_is_hidden),
                BodyElement::Math(_) => false,
            })
        })
}

impl WordDocument {
    /// Whether the style of the innermost table around paragraph `index`
    /// switches the hidden text of its cell
    /// ([`StylesPart::table_switches_hidden_text`]).
    pub(crate) fn table_switches_hidden_text(&self, index: usize) -> bool {
        let Some(styles) = self.styles_part.as_ref().filter(|it| it.hides_text()) else {
            return false;
        };
        let format = || {
            let document = self.document.as_deref()?;
            let (blocks, path) = match self.paragraph_surfaces.get(index)? {
                ParagraphSurface::Body { path } => (&document.body.as_ref()?.elements, path),
                ParagraphSurface::TextBox {
                    host_path,
                    run_index,
                    block_path,
                } => {
                    let text_box = Self::locate_text_box(document, host_path, *run_index)?;
                    (&text_box.blocks, block_path)
                }
                ParagraphSurface::Note {
                    kind,
                    note_id,
                    path,
                } => (&kind.notes(document).get(note_id)?.body, path),
                ParagraphSurface::Math { .. } => return None,
            };
            innermost_cell_format(blocks, path)
        };
        format().is_some_and(|format| styles.table_switches_hidden_text(&format))
    }
}

/// What the style of the innermost table that `path` goes through in `blocks`
/// gives the cell there, among the rows the view shows.
fn innermost_cell_format(
    mut blocks: &[BodyElement],
    path: &[PathEntry],
) -> Option<crate::document::TableStyleCellFormat> {
    let mut innermost = None;
    for entry in path.chunks_exact(2) {
        let [PathEntry::Element(element), PathEntry::TableCell { row, cell }] = *entry else {
            return None;
        };
        let BodyElement::Table(table) = blocks.get(element)? else {
            return None;
        };
        innermost = Some((table, row, cell));
        blocks = &table.rows.get(row)?.cells.get(cell)?.blocks;
    }
    let (table, row, cell) = innermost?;
    let shown = |rows: &[TableRow]| rows.iter().filter(|row| !table_row_is_hidden(row)).count();
    Some(
        table.table_style_cell_format(crate::document::TableStyleCellPosition {
            row: shown(&table.rows[..row]),
            row_count: shown(&table.rows),
            cell,
            cell_count: table.rows[row].cells.len(),
        }),
    )
}
