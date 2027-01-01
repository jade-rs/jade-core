//! A header or footer edit as a step of the document's one undo history.
//!
//! The header/footer editor changes a story in place, then records what it
//! changed here. The step sits among the body's in the order they were made,
//! so undo takes back the newest edit wherever it is and touches no other.

use super::{Command, CommandContext, CommandError, CommandResult, HistoryRenderFootprint};
use crate::word_document::{
    DocumentStateDelta, EditReach, HeaderFooterRole, HeaderFooterVariant, HeaderLine, WordDocument,
};
use serde::Serialize;

/// Which segment of a header/footer line the cursor is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum HfSegment {
    Left,
    Center,
    Right,
}

/// Cursor state when editing a header or footer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HfEditCursor {
    pub(crate) page_index: usize,
    pub(crate) line_index: usize,
    pub(crate) segment: HfSegment,
    pub(crate) offset: usize,
}

impl HfEditCursor {
    /// This caret once its story's lines went from `before` to `after`. It
    /// stays behind the text both start with or in front of the text both
    /// end with; in text that is gone, it goes to where that was.
    pub(crate) fn carried(self, before: &[HeaderLine], after: &[HeaderLine]) -> Self {
        const SEGMENTS: [HfSegment; 3] = [HfSegment::Left, HfSegment::Center, HfSegment::Right];
        fn segments(line: &HeaderLine) -> [&str; 3] {
            [&line.left, &line.center, &line.right].map(|text| text.as_deref().unwrap_or(""))
        }
        // A story's text on one line, so that a joined paragraph is no other
        // case than deleted text.
        fn text(lines: &[HeaderLine]) -> String {
            let lines: Vec<_> = lines.iter().map(|line| segments(line).join("\t")).collect();
            lines.join("\n")
        }
        let segment = SEGMENTS
            .iter()
            .position(|segment| *segment == self.segment)
            .unwrap_or(0);
        let caret = before
            .iter()
            .take(self.line_index)
            .map(|line| segments(line).join("\t").len() + 1)
            .sum::<usize>()
            + before.get(self.line_index).map_or(0, |line| {
                let texts = segments(line);
                texts[..segment]
                    .iter()
                    .map(|text| text.len() + 1)
                    .sum::<usize>()
                    + self.offset.min(texts[segment].len())
            });
        let (before, joined) = (text(before), text(after));
        let caret = caret.min(before.len());
        let same = |a: &str, b: &str| {
            a.chars()
                .zip(b.chars())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a.len_utf8())
                .sum::<usize>()
        };
        let front = same(&before, &joined);
        let back: usize = before[front..]
            .chars()
            .rev()
            .zip(joined[front..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum();
        let mut rest = if caret <= front {
            caret
        } else {
            joined.len() - (before.len() - caret).min(back)
        };
        for (line_index, line) in after.iter().enumerate() {
            for (segment, text) in SEGMENTS.into_iter().zip(segments(line)) {
                if rest <= text.len() {
                    return Self {
                        line_index,
                        segment,
                        offset: rest,
                        ..self
                    };
                }
                rest -= text.len() + 1;
            }
        }
        Self {
            line_index: 0,
            segment: HfSegment::Left,
            offset: 0,
            ..self
        }
    }
}

/// Where the user is in a header or footer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeaderFooterPlace {
    pub(crate) role: HeaderFooterRole,
    pub(crate) variant: HeaderFooterVariant,
    /// The section whose story is open.
    pub(crate) section: Option<usize>,
    pub(crate) cursor: Option<HfEditCursor>,
    pub(crate) selection_anchor: Option<HfEditCursor>,
}

/// What a history step shows once it ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditPlace {
    Body,
    HeaderFooter(HeaderFooterPlace),
}

pub(crate) struct HeaderFooterEditCommand {
    delta: DocumentStateDelta,
    before: EditPlace,
    after: EditPlace,
}

impl HeaderFooterEditCommand {
    /// The step for an edit already made, from `before` to `document`; `None`
    /// when it changed nothing.
    pub(crate) fn from_applied(
        before: WordDocument,
        document: &mut WordDocument,
        reach: EditReach,
        place_before: EditPlace,
        place_after: EditPlace,
    ) -> Option<Self> {
        Some(Self {
            delta: DocumentStateDelta::since(before, document, reach)?,
            before: place_before,
            after: place_after,
        })
    }

    fn exchange(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.delta
            .exchange(ctx.document)
            .map_err(CommandError::Custom)
    }
}

impl Command for HeaderFooterEditCommand {
    fn name(&self) -> &'static str {
        "edit_header_footer"
    }

    fn place_after_undo(&self) -> Option<EditPlace> {
        Some(self.before)
    }

    fn place_after_redo(&self) -> Option<EditPlace> {
        Some(self.after)
    }

    /// Only ever reached as a redo: the edit was made before it was recorded.
    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.exchange(ctx)
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.exchange(ctx)
    }

    fn history_render_footprint(&self) -> HistoryRenderFootprint {
        if self.delta.reaches_beyond_stories() {
            HistoryRenderFootprint::Structural
        } else {
            HistoryRenderFootprint::HeaderFooterStory
        }
    }
}

/// A document command run while a header or footer was being edited, such as
/// a page number format: undoing it leaves the user in that story.
pub(crate) struct FromHeaderFooterCommand {
    inner: Box<dyn Command>,
    place: HeaderFooterPlace,
}

impl FromHeaderFooterCommand {
    pub(crate) fn new(inner: Box<dyn Command>, place: HeaderFooterPlace) -> Self {
        Self { inner, place }
    }
}

impl Command for FromHeaderFooterCommand {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn records_by_comparison(&self, document: &crate::word_document::WordDocument) -> bool {
        self.inner.records_by_comparison(document)
    }

    fn place_after_undo(&self) -> Option<EditPlace> {
        Some(EditPlace::HeaderFooter(self.place))
    }

    fn place_after_redo(&self) -> Option<EditPlace> {
        Some(EditPlace::HeaderFooter(self.place))
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.apply(ctx)
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.undo(ctx)
    }

    fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.redo(ctx)
    }

    fn should_record_history(&self) -> bool {
        self.inner.should_record_history()
    }
}

#[cfg(test)]
#[path = "header_footer_edit_tests.rs"]
mod tests;
