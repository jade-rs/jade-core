//! A paragraph's text as the view shows it.
//!
//! Find, Replace and AutoCorrect go by the text on the page: a deletion the
//! view hides neither holds a match nor stands between the two halves of one.
//! What they find is edited in document offsets, which count hidden text, so
//! the text comes with the document offset of every character.

use std::ops::Range;

/// What a note's reference mark reads as: one character no query holds.
/// Its number is Word's to write, and an edit never matches it.
pub const NOTE_MARK: char = '\u{2}';
/// What a picture, an equation or a field Word computes reads as.
pub const OBJECT: char = '\u{fffc}';

/// The text a paragraph shows, and where each character is in the document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShownText {
    text: String,
    /// Where stretches of `text` start in it, and what each covers of the
    /// document. A stretch whose lengths differ is one character ([`OBJECT`]).
    pieces: Vec<(usize, Range<usize>)>,
}

impl ShownText {
    /// Adds text that is itself in the document.
    pub(crate) fn push_text(&mut self, text: &str, start: usize) {
        if !text.is_empty() {
            self.pieces
                .push((self.text.len(), start..start + text.len()));
            self.text.push_str(text);
        }
    }

    /// Adds `stand_in` for something that takes `document` in the document.
    pub(crate) fn push_unit(&mut self, stand_in: char, document: Range<usize>) {
        self.pieces.push((self.text.len(), document));
        self.text.push(stand_in);
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The text shown in the document range `document`, without the note marks
    /// and objects in it.
    pub fn text_in(&self, document: Range<usize>) -> String {
        let shown = self.shown_before(document.start)..self.shown_before(document.end);
        self.text
            .get(shown)
            .unwrap_or_default()
            .replace([NOTE_MARK, OBJECT], "")
    }

    /// The document range of the shown characters `shown`, without what is
    /// hidden at its edges.
    pub fn document_range(&self, shown: Range<usize>) -> Range<usize> {
        let mut covered: Option<Range<usize>> = None;
        for (index, (at, document)) in self.pieces.iter().enumerate() {
            let end = self
                .pieces
                .get(index + 1)
                .map_or(self.text.len(), |next| next.0);
            if *at >= shown.end || end <= shown.start {
                continue;
            }
            let (from, to) = if end - at == document.len() {
                (
                    document.start + shown.start.saturating_sub(*at),
                    document.start + shown.end.min(end) - at,
                )
            } else {
                (document.start, document.end)
            };
            covered = Some(covered.map_or(from, |covered| covered.start)..to);
        }
        covered.unwrap_or_else(|| {
            // An empty range: beside the character before it.
            let at = (self.pieces.iter())
                .take_while(|(at, _)| *at < shown.start)
                .last()
                .map_or(0, |(_, document)| document.end);
            at..at
        })
    }

    /// Where the `count` shown characters after document offset `caret` end:
    /// what typing over them replaces. A note mark, an object or a computed
    /// field is no character: it stays, and typing goes in ahead of it.
    pub fn after(&self, caret: usize, count: usize) -> usize {
        let from = self.shown_before(caret);
        let rest = &self.text[from..];
        let len = (rest.char_indices().enumerate())
            .find(|(typed, (_, shown))| *typed == count || [NOTE_MARK, OBJECT].contains(shown))
            .map_or(rest.len(), |(_, (at, _))| at);
        self.document_range(from..from + len).end.max(caret)
    }

    /// How much of the text shows before document offset `document`.
    pub fn shown_before(&self, document: usize) -> usize {
        let mut shown = 0;
        for (index, (at, range)) in self.pieces.iter().enumerate() {
            let end = self
                .pieces
                .get(index + 1)
                .map_or(self.text.len(), |next| next.0);
            if document >= range.end {
                shown = end;
            } else if document > range.start && end - at == range.len() {
                shown = at + (document - range.start);
            } else {
                break;
            }
        }
        self.text.floor_char_boundary(shown)
    }
}

impl From<String> for ShownText {
    fn from(text: String) -> Self {
        let mut shown = Self::default();
        shown.push_text(&text, 0);
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_across_a_gap_covers_it() {
        // 甲乙[-消去-]丙 and a note mark three bytes long, then 丁.
        let mut shown = ShownText::default();
        shown.push_text("甲乙", 0);
        shown.push_text("丙", 12);
        shown.push_unit(NOTE_MARK, 15..18);
        shown.push_text("丁", 18);
        assert_eq!(shown.as_str(), "甲乙丙\u{2}丁");
        assert_eq!(shown.document_range(3..9), 3..15);
        assert_eq!(shown.document_range(6..9), 12..15);
        assert_eq!(shown.document_range(9..13), 15..21);
        assert_eq!(shown.shown_before(12), 6);
        assert_eq!(shown.shown_before(9), 6);
        assert_eq!(shown.shown_before(15), 9);
        assert_eq!(shown.shown_before(18), 10);
        assert_eq!(shown.shown_before(99), 13);
    }

    #[test]
    fn overtype_counts_the_characters_that_show() {
        // 甲[-消去-]乙丙.
        let mut shown = ShownText::default();
        shown.push_text("甲", 0);
        shown.push_text("乙丙", 9);
        assert_eq!(shown.after(0, 1), 3);
        assert_eq!(shown.after(0, 2), 12);
        assert_eq!(shown.after(3, 1), 12);
        assert_eq!(shown.after(9, 5), 15);
        assert_eq!(shown.after(15, 1), 15);
    }

    #[test]
    fn overtype_stops_at_a_note_mark_and_at_a_field() {
        // 甲^1{PAGE}乙.
        for (first, second) in [(NOTE_MARK, OBJECT), (OBJECT, NOTE_MARK)] {
            let mut shown = ShownText::default();
            shown.push_text("甲", 0);
            shown.push_unit(first, 3..4);
            shown.push_unit(second, 4..5);
            shown.push_text("乙", 5);
            assert_eq!(shown.after(0, 1), 3);
            assert_eq!(shown.after(0, 2), 3);
            assert_eq!(shown.after(3, 1), 3);
            assert_eq!(shown.after(4, 1), 4);
            assert_eq!(shown.after(5, 1), 8);
        }
    }
}
