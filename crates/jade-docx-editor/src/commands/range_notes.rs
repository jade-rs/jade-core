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
/// paragraphs, in document order, without those a deletion of the range
/// leaves as they are (already deleted with changes tracked, or hidden). Only the paragraphs of the story the range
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
    // The ordinals need every mark before the range, which is the whole document
    // for a late edit. Replace All asks once per match, so look for marks first.
    if (start.paragraph..=end.paragraph)
        .all(|paragraph| document.reference_marker_spans(paragraph).is_empty())
    {
        return marks;
    }
    let mut seen: HashMap<(String, bool), usize> = HashMap::new();
    for paragraph in 0..=end.paragraph {
        for (mark_start, span) in document.rendered_reference_marks(paragraph) {
            let mark_end = mark_start + span.rendered_len;
            let count = seen
                .entry((span.note_id.clone(), span.is_footnote))
                .or_default();
            let occurrence = *count;
            *count += 1;
            let after_start = (paragraph > start.paragraph
                && document.paragraphs_share_a_story(start.paragraph, paragraph))
                || (paragraph == start.paragraph && mark_start >= start.offset);
            let before_end = paragraph < end.paragraph || mark_end <= end.offset;
            if after_start && before_end && !span.protected {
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

    fn is_deletion(&self) -> bool {
        self.inner.is_deletion()
    }

    fn records_by_comparison(&self, document: &crate::word_document::WordDocument) -> bool {
        self.inner.records_by_comparison(document)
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
            // The caret after the edit counts the marks deleted now.
            let caret = ctx.selection.map(|selection| {
                (ctx.document).place_without_marks(selection.focus, |note_id, is_footnote| {
                    (self.marks.iter())
                        .any(|mark| mark.note_id == note_id && mark.is_footnote == is_footnote)
                })
            });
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
            if let Some(caret) = caret {
                let caret = ctx.document.position_of(caret);
                *ctx.selection = Some(SelectionRange::collapsed(caret));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Options;
    use jade_docx_layout::selection::TextPosition;
    use std::io::{Cursor, Read, Write};

    /// `footnote.docx` with its first paragraph, which holds the reference
    /// mark, written twice.
    fn note_referenced_twice() -> WordDocument {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/fixtures/footnote.docx");
        let bytes = std::fs::read(path).expect("read fixture");
        let mut source = zip::ZipArchive::new(Cursor::new(bytes)).expect("package");
        let mut target = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..source.len() {
            let mut part = source.by_index(index).expect("part");
            let name = part.name().expect("part name").to_string();
            let mut content = Vec::new();
            part.read_to_end(&mut content).expect("part content");
            if name == "word/document.xml" {
                let xml = String::from_utf8(content).expect("utf-8");
                let start = xml.find("<w:p ").expect("a paragraph");
                let end = start + xml[start..].find("</w:p>").expect("its end") + "</w:p>".len();
                assert!(xml[start..end].contains("<w:footnoteReference"));
                content = format!("{}{}", &xml[..end], &xml[start..]).into_bytes();
            }
            target
                .start_file(name, zip::write::SimpleFileOptions::default())
                .expect("start part");
            target.write_all(&content).expect("write part");
        }
        let bytes = target.finish().expect("finish package").into_inner();
        futures::executor::block_on(WordDocument::load(&bytes, &Options::default())).expect("load")
    }

    fn marks_of_paragraph(document: &WordDocument, paragraph: usize) -> Vec<NoteMark> {
        note_marks_in_rendered_range(
            document,
            SelectionRange::new(
                TextPosition::new(paragraph, 0),
                TextPosition::new(paragraph, usize::MAX),
            ),
        )
    }

    #[test]
    fn a_later_mark_keeps_its_ordinal_and_a_range_without_marks_has_none() {
        let document = note_referenced_twice();
        let (marked, unmarked): (Vec<usize>, Vec<usize>) = (0..document.paragraph_count())
            .partition(|&index| !document.reference_marker_spans(index).is_empty());
        assert_eq!(marked.len(), 2);

        let ordinals: Vec<usize> = marked
            .iter()
            .flat_map(|&index| marks_of_paragraph(&document, index))
            .map(|mark| mark.occurrence)
            .collect();
        assert_eq!(ordinals, [0, 1], "the second mark counts the one before it");

        for index in unmarked {
            assert_eq!(marks_of_paragraph(&document, index), []);
        }
    }
}
