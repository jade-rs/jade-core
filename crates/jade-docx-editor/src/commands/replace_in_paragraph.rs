//! Several replacements in one paragraph, as one edit.
//!
//! Replace All asks for one replacement per match. Each used to copy the
//! paragraph for undo and rebuild its XML, so a paragraph with many matches
//! paid for its whole length once per match. Here the matches are applied to
//! the runs together, and the copy and the XML rebuild happen once.

use super::insert_text::plain_body_text_len;
use super::paragraph_undo::ParagraphRangeUndo;
use super::text_edit::{apply_text_edit, normalize_break_runs, ZeroWidthRuns};
use super::{Command, CommandContext, CommandError, CommandResult, HistoryRenderFootprint};
use crate::word_document::WordDocument;
use jade_docx_headless_api::HeadlessCommand;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use std::collections::BTreeSet;

struct Replacement {
    start: usize,
    end: usize,
    text: String,
}

/// Replaces ranges of one plain body paragraph. The ranges are in the
/// paragraph's text before the edit, last first, and do not overlap.
pub(crate) struct ReplaceInParagraphCommand {
    paragraph: usize,
    replacements: Vec<Replacement>,
    /// What undo selects, as undoing the replacements one by one would.
    first_range: SelectionRange,
    caret: usize,
    undo: Option<ParagraphRangeUndo>,
    keeps_undo: bool,
}

impl ReplaceInParagraphCommand {
    /// The edit the leading commands of `commands` make together, and how many
    /// they are. `None` when fewer than `at_least` can be joined: the caller
    /// then applies the first one by itself, which also reports what is wrong
    /// with it.
    pub(crate) fn from_leading(
        document: &WordDocument,
        commands: &[HeadlessCommand],
        at_least: usize,
    ) -> Option<(Self, usize)> {
        let replaces = |command: &HeadlessCommand| match command {
            HeadlessCommand::ReplaceRange {
                start_paragraph, ..
            } => Some(*start_paragraph),
            _ => None,
        };
        let paragraph = replaces(commands.first()?)?;
        commands
            .get(..at_least)?
            .iter()
            .all(|command| replaces(command) == Some(paragraph))
            .then_some(())?;
        let text = plain_text(document, paragraph)?;

        let mut replacements = Vec::new();
        let mut first_range = None;
        let mut caret = 0;
        let mut count = 0;
        let mut before = text.len();
        for command in commands {
            let HeadlessCommand::ReplaceRange {
                start_paragraph,
                start_offset: start,
                end_paragraph,
                end_offset: end,
                text: replacement,
            } = command
            else {
                break;
            };
            if (*start_paragraph, *end_paragraph) != (paragraph, paragraph)
                || start >= end
                || *end > before
                || replacement.contains(char::is_control)
            {
                break;
            }
            let Some(selected) = text.get(*start..*end) else {
                break;
            };
            let (prefix, suffix) = common_ends(selected, replacement);
            let kept = Replacement {
                start: start + prefix,
                end: end - suffix,
                text: replacement[prefix..replacement.len() - suffix].to_owned(),
            };
            first_range.get_or_insert_with(|| {
                SelectionRange::new(
                    TextPosition::new(paragraph, kept.start),
                    TextPosition::new(paragraph, kept.end),
                )
            });
            if kept.start < kept.end || !kept.text.is_empty() {
                replacements.push(kept);
            }
            caret = start + replacement.len();
            before = *start;
            count += 1;
        }
        (count >= at_least).then_some(())?;
        Some((
            Self {
                paragraph,
                replacements,
                first_range: first_range?,
                caret,
                undo: None,
                keeps_undo: true,
            },
            count,
        ))
    }
}

/// The text of a paragraph whose replacements can be applied together: a body
/// paragraph that holds only text, where nothing records or anchors to its
/// ranges.
fn plain_text(document: &WordDocument, index: usize) -> Option<String> {
    plain_body_text_len(document, index)?;
    let paragraph = document.paragraph(index)?;
    let plain = document.revision_session().is_none()
        && paragraph.comment_ranges.is_empty()
        && paragraph.comment_markers.is_empty()
        && paragraph.runs.iter().all(|run| {
            // Where a run is split around a break depends on the XML being
            // rebuilt after each edit.
            !run.text.contains(|ch: char| ch.is_control() && ch != '\t')
                && run.revision.is_none()
                && run
                    .properties
                    .as_ref()
                    .is_none_or(|properties| properties.ruby.is_none())
        })
        && document.zero_width_runs(index).is_empty()
        // A restriction can allow one match and refuse the next.
        && document
            .editing_restriction()
            .is_none_or(|restriction| !restriction.enforced);
    plain.then(|| paragraph.runs.iter().map(|run| run.text.as_str()).collect())
}

/// The body paragraphs `commands` change, when they are replacements that each
/// stay in a paragraph of text and change nothing but it: no note, object,
/// comment or recorded change goes with the text, and no paragraph is split or
/// joined. Ascending, each once.
// The headless core compiles this module without the browser view that asks.
#[allow(dead_code)]
pub(crate) fn replaced_paragraphs(
    document: &WordDocument,
    commands: &[HeadlessCommand],
) -> Option<Vec<usize>> {
    if document.revision_session().is_some() {
        return None;
    }
    let mut paragraphs = BTreeSet::new();
    for command in commands {
        let HeadlessCommand::ReplaceRange {
            start_paragraph,
            end_paragraph,
            text,
            ..
        } = command
        else {
            return None;
        };
        if start_paragraph != end_paragraph || text.contains(char::is_control) {
            return None;
        }
        if !paragraphs.insert(*start_paragraph) {
            continue;
        }
        plain_body_text_len(document, *start_paragraph)?;
        let paragraph = document.paragraph(*start_paragraph)?;
        let only_text = paragraph.comment_ranges.is_empty()
            && paragraph.comment_markers.is_empty()
            && paragraph.runs.iter().all(|run| run.revision.is_none())
            && document.zero_width_runs(*start_paragraph).is_empty();
        only_text.then_some(())?;
    }
    Some(paragraphs.into_iter().collect())
}

/// How many bytes `selected` and `replacement` share at their start, and at
/// the end of the rest.
pub(crate) fn common_ends(selected: &str, replacement: &str) -> (usize, usize) {
    let shared = |pairs: &mut dyn Iterator<Item = (char, char)>| {
        pairs
            .take_while(|(left, right)| left == right)
            .map(|(character, _)| character.len_utf8())
            .sum::<usize>()
    };
    let prefix = shared(&mut selected.chars().zip(replacement.chars()));
    let suffix = shared(
        &mut selected[prefix..]
            .chars()
            .rev()
            .zip(replacement[prefix..].chars().rev()),
    );
    (prefix, suffix)
}

impl ReplaceInParagraphCommand {
    /// The command without a backup of its paragraph: it cannot be undone.
    pub(crate) fn without_undo(mut self) -> Self {
        self.keeps_undo = false;
        self
    }
}

impl Command for ReplaceInParagraphCommand {
    fn name(&self) -> &'static str {
        "insert_text"
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        if !self.replacements.is_empty() {
            let range = Some((self.paragraph, self.paragraph));
            let mut undo = self
                .keeps_undo
                .then(|| ParagraphRangeUndo::begin(ctx, range))
                .transpose()?;
            let Some(paragraph) = ctx.document.paragraph_mut(self.paragraph) else {
                if let Some(undo) = undo {
                    undo.abort(ctx);
                }
                return Err(CommandError::ParagraphUnavailable);
            };
            let zero_width = ZeroWidthRuns::default();
            for replacement in &self.replacements {
                apply_text_edit(
                    &mut paragraph.runs,
                    replacement.start,
                    replacement.end,
                    &replacement.text,
                    &zero_width,
                );
            }
            normalize_break_runs(&mut paragraph.runs);
            ctx.document
                .sync_paragraph_text_preserving_drawings(self.paragraph);
            ctx.document.apply_run_font_defaults_at(self.paragraph);
            if let Some(undo) = undo.as_mut() {
                undo.finish(ctx);
            }
            self.undo = undo;
        }
        *ctx.selection = Some(SelectionRange::collapsed(TextPosition::new(
            self.paragraph,
            self.caret,
        )));
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        if let Some(undo) = self.undo.take() {
            undo.undo(ctx)?;
        }
        *ctx.selection = Some(self.first_range);
        Ok(())
    }

    fn should_record_history(&self) -> bool {
        !self.replacements.is_empty()
    }

    fn history_render_footprint(&self) -> HistoryRenderFootprint {
        HistoryRenderFootprint::SingleParagraph {
            index: self.paragraph,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::word_document::WordDocument;
    use futures::executor::block_on;

    #[test]
    fn only_replacements_that_stay_in_plain_paragraphs_list_them() {
        let bytes = include_bytes!("../../../../public/fixtures/footnote-long-continuation.docx");
        let document = block_on(WordDocument::load(bytes, &Default::default())).expect("load");
        let replace = |start: usize, end: usize, text: &str| HeadlessCommand::ReplaceRange {
            start_paragraph: start,
            start_offset: 0,
            end_paragraph: end,
            end_offset: 1,
            text: text.into(),
        };
        let is_plain = |&index: &usize| {
            replaced_paragraphs(&document, &[replace(index, index, "x")]).is_some()
        };
        let plain = (0..document.paragraph_count())
            .find(is_plain)
            .expect("a paragraph of text");
        let noted = (0..document.paragraph_count())
            .find(|&index| {
                document.paragraph(index).is_some_and(|paragraph| {
                    let mut runs = paragraph.runs.iter();
                    runs.any(|run| !run.footnote_reference_ids.is_empty())
                })
            })
            .expect("a paragraph with a note");
        let note = (0..document.paragraph_count())
            .find(|&index| document.is_note_paragraph_surface(index))
            .expect("a note's paragraph");

        let twice = [replace(plain, plain, "x"), replace(plain, plain, "")];
        assert_eq!(replaced_paragraphs(&document, &twice), Some(vec![plain]));
        assert_eq!(replaced_paragraphs(&document, &[]), Some(vec![]));
        for refused in [
            replace(noted, noted, "x"),
            replace(note, note, "x"),
            replace(plain, plain + 1, "x"),
            replace(plain, plain, "x\ny"),
            HeadlessCommand::InsertParagraphBreak {
                paragraph: plain,
                offset: 0,
                count: 1,
            },
        ] {
            let commands = [replace(plain, plain, "x"), refused];
            assert_eq!(replaced_paragraphs(&document, &commands), None);
        }
    }
}
