//! Deleting text that holds note reference marks deletes those notes, as
//! Word does: a footnote or endnote lives only as long as its mark. With
//! change tracking on, the marks are marked deleted instead and the notes go
//! when the deletion is accepted.

use super::{Command, CommandContext, CommandError, CommandResult};
use crate::word_document::{WordDocument, WordDocumentSnapshot};
use jade_docx_layout::selection::SelectionRange;
use std::collections::HashMap;

/// One reference mark: its note, and which of that note's marks in the
/// body it is, in document order. The ordinal stays the same while a text
/// edit splits the runs around it, as the edit neither adds nor removes marks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteMark {
    pub note_id: String,
    pub is_footnote: bool,
    pub occurrence: usize,
}

/// The reference marks that lie wholly inside a rendered range of body
/// paragraphs, in document order. Only the paragraphs of the story the range
/// starts in count as inside it; another story's paragraphs listed between
/// its ends (a text box hosted in the range) are not part of the range. The
/// ordinals still count every mark before.
pub fn note_marks_in_rendered_range(
    document: &WordDocument,
    range: SelectionRange,
) -> Vec<NoteMark> {
    let (start, end) = range.normalized();
    let mut marks = Vec::new();
    if start == end {
        return marks;
    }
    let mut seen: HashMap<(String, bool), usize> = HashMap::new();
    for paragraph in 0..=end.paragraph {
        let mut rendered = 0usize;
        for span in document.reference_marker_spans(paragraph) {
            let mark_start = span.model_offset + rendered;
            let mark_end = mark_start + span.rendered_len;
            rendered += span.rendered_len;
            let count = seen
                .entry((span.note_id.clone(), span.is_footnote))
                .or_default();
            let occurrence = *count;
            *count += 1;
            let after_start = (paragraph > start.paragraph
                && document.paragraphs_share_a_story(start.paragraph, paragraph))
                || (paragraph == start.paragraph && mark_start >= start.offset);
            let before_end = paragraph < end.paragraph || mark_end <= end.offset;
            if after_start && before_end {
                marks.push(NoteMark {
                    note_id: span.note_id,
                    is_footnote: span.is_footnote,
                    occurrence,
                });
            }
        }
    }
    marks
}

/// The notes whose reference marks lie wholly inside a rendered range of
/// body paragraphs: `(note id, is footnote)`, each once.
pub fn notes_in_rendered_range(
    document: &WordDocument,
    range: SelectionRange,
) -> Vec<(String, bool)> {
    let mut notes: Vec<(String, bool)> = Vec::new();
    for mark in note_marks_in_rendered_range(document, range) {
        let note = (mark.note_id, mark.is_footnote);
        if !notes.contains(&note) {
            notes.push(note);
        }
    }
    notes
}

/// Runs a text edit over a range, then deletes the notes whose marks the
/// range held. Undone from a snapshot of the whole package, which the notes
/// parts are in.
pub struct DeleteRangeNotesCommand {
    inner: Box<dyn Command>,
    marks: Vec<NoteMark>,
    snapshot: Option<(WordDocumentSnapshot, Option<SelectionRange>)>,
}

impl DeleteRangeNotesCommand {
    pub fn new(inner: Box<dyn Command>, marks: Vec<NoteMark>) -> Self {
        Self {
            inner,
            marks,
            snapshot: None,
        }
    }
}

impl Command for DeleteRangeNotesCommand {
    fn name(&self) -> &'static str {
        "delete_range_notes"
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let selection = *ctx.selection;
        let snapshot = ctx
            .document
            .snapshot_including_package()
            .ok_or_else(|| CommandError::Custom("document is unavailable".into()))?;
        let outcome = self.inner.apply(ctx).and_then(|()| {
            // Tracked, the marks are marked deleted and the notes stay
            // until the deletion is accepted, as in Word.
            // From the last, so a mark taken out outright (the author's
            // own insertion) leaves the ordinals of those before it.
            if ctx.document.revision_session().is_some() {
                for mark in self.marks.iter().rev() {
                    ctx.document
                        .apply_note_reference_deletion_revision(
                            &mark.note_id,
                            mark.is_footnote,
                            mark.occurrence,
                        )
                        .map_err(CommandError::Custom)?;
                }
                return Ok(());
            }
            let mut deleted: Vec<(&str, bool)> = Vec::new();
            for mark in &self.marks {
                let note = (mark.note_id.as_str(), mark.is_footnote);
                if deleted.contains(&note) {
                    continue;
                }
                deleted.push(note);
                let result = if mark.is_footnote {
                    ctx.document.delete_footnote(&mark.note_id)
                } else {
                    ctx.document.delete_endnote(&mark.note_id)
                };
                result.map_err(CommandError::Custom)?;
            }
            Ok(())
        });
        match outcome {
            Ok(()) => {
                self.snapshot = Some((snapshot, selection));
                Ok(())
            }
            Err(error) => {
                ctx.document.restore_snapshot(snapshot);
                *ctx.selection = selection;
                Err(error)
            }
        }
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let (snapshot, selection) = self
            .snapshot
            .take()
            .ok_or_else(|| CommandError::Custom("note deletion snapshot is missing".into()))?;
        ctx.document.restore_snapshot(snapshot);
        *ctx.selection = selection;
        Ok(())
    }
}
