//! Several replacements in one paragraph, as one edit.
//!
//! Replace All asks for one replacement per match. Each used to copy the
//! paragraph for undo and rebuild its XML, so a paragraph with many matches
//! paid for its whole length once per match. Here the matches are applied to
//! the runs together, and the copy and the XML rebuild happen once.

use super::insert_text::plain_body_text_len;
use super::paragraph_undo::ParagraphRangeUndo;
use super::shown_result::replace_in_result;
use super::text_edit::{apply_text_edit, normalize_break_runs, ZeroWidthRuns};
use super::{Command, CommandContext, CommandError, CommandResult, HistoryRenderFootprint};
use crate::word_document::WordDocument;
use jade_docx_headless_api::HeadlessCommand;
use jade_docx_layout::selection::{SelectionRange, TextPosition};

struct Replacement {
    /// What is replaced, with the ends it shares with `text`.
    selected: (usize, usize),
    start: usize,
    end: usize,
    text: String,
}

/// Replaces ranges of one plain body paragraph. The ranges are in the
/// paragraph's text before the edit, last first, and do not overlap.
pub(crate) struct ReplaceInParagraphCommand {
    paragraph: usize,
    replacements: Vec<Replacement>,
    /// What undo selects, as undoing the replacements one by one would: the
    /// first match whole, with the text kept at its ends.
    first_range: SelectionRange,
    caret: usize,
    undo: Option<ParagraphRangeUndo>,
    keeps_undo: bool,
}

impl ReplaceInParagraphCommand {
    /// The edit the leading commands of `commands` make together, and how many
    /// they are. `None` when fewer than two can be joined: the caller then
    /// applies the first one by itself, which also reports what is wrong with
    /// it.
    pub(crate) fn from_leading(
        document: &WordDocument,
        commands: &[HeadlessCommand],
    ) -> Option<(Self, usize)> {
        let paragraph = match commands {
            [HeadlessCommand::ReplaceRange {
                start_paragraph, ..
            }, HeadlessCommand::ReplaceRange {
                start_paragraph: next,
                ..
            }, ..]
                if start_paragraph == next =>
            {
                *start_paragraph
            }
            _ => return None,
        };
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
                selected: (*start, *end),
                start: start + prefix,
                end: end - suffix,
                text: replacement[prefix..replacement.len() - suffix].to_owned(),
            };
            first_range.get_or_insert_with(|| {
                SelectionRange::new(
                    TextPosition::new(paragraph, *start),
                    TextPosition::new(paragraph, *end),
                )
            });
            if kept.start < kept.end || !kept.text.is_empty() {
                replacements.push(kept);
            }
            caret = start + replacement.len();
            before = *start;
            count += 1;
        }
        (count > 1).then_some(())?;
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
                let changed = (replacement.start, replacement.end);
                let runs = &mut paragraph.runs;
                let in_result = replace_in_result(
                    runs,
                    replacement.selected,
                    changed,
                    &replacement.text,
                    &zero_width,
                );
                if !in_result {
                    apply_text_edit(runs, changed.0, changed.1, &replacement.text, &zero_width);
                }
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
