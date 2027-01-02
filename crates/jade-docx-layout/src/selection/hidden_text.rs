//! What a [`TextPosition`] means once the view hides text.
//!
//! No Markup leaves a tracked deletion out of the layout, Original leaves an
//! insertion out, and hidden text (`w:vanish`) is left out of both. The
//! document still holds that text, so there are two ways to count a
//! paragraph's bytes, and mixing them edits the wrong characters:
//!
//! * **Document offsets** count the text the view hides. Every
//!   [`TextPosition`] outside this crate's layout is one: the selection, what
//!   a click or an arrow key returns, what an edit command takes. An offset
//!   means the same character whatever the view shows, so an edit made with
//!   text hidden is the edit made with it shown.
//! * **Layout offsets** ([`LayoutOffset`]) index [`ParagraphLayout::text`] and
//!   the lines, fragments and glyphs registered with it, which hold only what
//!   was drawn.
//!
//! The two are different types, so one cannot stand in for the other.
//! [`SelectionManager`] converts: its methods take and return document
//! offsets, and code that reads the registered lines itself converts with
//! [`LaidOutParagraph`]. The hidden text is that of the document the layout
//! was made from. An edit puts the layout out of date
//! ([`SelectionManager::set_out_of_date`]) until the next pass, and until then
//! there is no [`LaidOutParagraph`] and a selection is kept as it is given.
//!
//! One layout offset stands for two document offsets where text is hidden:
//! the offset before the hidden text and the one after it. A caret that a
//! click or a movement puts there goes after ([`HiddenEdge::After`]), so what
//! is typed follows a deletion, as Word puts it. The end of a selection goes
//! before ([`HiddenEdge::Before`]), so a selection never takes in hidden text
//! at its edge. Both stay valid carets: text typed in front of a deletion
//! goes on in front of it.

use std::ops::{Add, AddAssign, Deref, Range, Sub, SubAssign};

use super::{
    next_grapheme_boundary, previous_grapheme_boundary, ParagraphLayout, SelectionManager,
    SelectionRange, TabStopDebug, TabStopLayout, TextPosition,
};

/// A byte offset into the text a paragraph shows. The offset of a
/// [`TextPosition`] is a `usize` into its document text;
/// [`LaidOutParagraph`] converts between the two.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LayoutOffset(usize);

impl LayoutOffset {
    pub const ZERO: Self = Self(0);
    /// Past the end of any text.
    pub const MAX: Self = Self(usize::MAX);

    /// `byte` counted in shown text. Never a document offset.
    pub const fn new(byte: usize) -> Self {
        Self(byte)
    }

    /// The byte in the shown text. Never a document offset.
    pub const fn get(self) -> usize {
        self.0
    }

    /// The offset in the text from `start` on; 0 before it.
    pub fn from_start(self, start: Self) -> Self {
        Self(self.0.saturating_sub(start.0))
    }
}

impl std::fmt::Display for LayoutOffset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl Add<usize> for LayoutOffset {
    type Output = Self;
    fn add(self, len: usize) -> Self {
        Self(self.0 + len)
    }
}

impl Sub<usize> for LayoutOffset {
    type Output = Self;
    fn sub(self, len: usize) -> Self {
        Self(self.0 - len)
    }
}

/// The length of the shown text between two offsets.
impl Sub for LayoutOffset {
    type Output = usize;
    fn sub(self, start: Self) -> usize {
        self.0 - start.0
    }
}

impl AddAssign<usize> for LayoutOffset {
    fn add_assign(&mut self, len: usize) {
        self.0 += len;
    }
}

impl SubAssign<usize> for LayoutOffset {
    fn sub_assign(&mut self, len: usize) {
        self.0 -= len;
    }
}

/// A [`TextPosition`] in the shown text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct LayoutPosition {
    pub paragraph: usize,
    pub offset: LayoutOffset,
}

impl LayoutPosition {
    pub const fn new(paragraph: usize, offset: LayoutOffset) -> Self {
        Self { paragraph, offset }
    }

    pub const fn start(paragraph: usize) -> Self {
        Self::new(paragraph, LayoutOffset::ZERO)
    }
}

/// A [`SelectionRange`] in the shown text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutRange {
    pub anchor: LayoutPosition,
    pub focus: LayoutPosition,
}

impl LayoutRange {
    pub const fn new(anchor: LayoutPosition, focus: LayoutPosition) -> Self {
        Self { anchor, focus }
    }

    pub const fn collapsed(position: LayoutPosition) -> Self {
        Self::new(position, position)
    }

    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.focus
    }

    pub fn normalized(&self) -> (LayoutPosition, LayoutPosition) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }
}

/// The text a paragraph shows. Only layout offsets index it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayoutText(String);

impl LayoutText {
    /// The text itself, to compare or print. Look a place in it up with
    /// [`Self::get`].
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn end(&self) -> LayoutOffset {
        LayoutOffset(self.0.len())
    }

    pub fn get(&self, range: Range<LayoutOffset>) -> Option<&str> {
        self.0.get(range.start.0..range.end.0)
    }

    /// The start of the character before `offset`.
    pub(super) fn previous_boundary(&self, offset: LayoutOffset) -> LayoutOffset {
        LayoutOffset(previous_grapheme_boundary(&self.0, offset.0))
    }

    /// The end of the character after `offset`.
    pub(super) fn next_boundary(&self, offset: LayoutOffset) -> LayoutOffset {
        LayoutOffset(next_grapheme_boundary(&self.0, offset.0))
    }

    pub(super) fn capacity(&self) -> usize {
        self.0.capacity()
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn push_str(&mut self, text: &str) {
        self.0.push_str(text);
    }
}

impl From<String> for LayoutText {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl PartialEq<String> for LayoutText {
    fn eq(&self, other: &String) -> bool {
        self.0 == *other
    }
}

impl PartialEq<&str> for LayoutText {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl std::fmt::Display for LayoutText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// A paragraph laid out from the text the document has now: what converts
/// between its document offsets and its layout offsets. It borrows the
/// layout, so none is left over once the paragraph is laid out again.
#[derive(Clone, Copy, Debug)]
pub struct LaidOutParagraph<'a>(pub(super) &'a ParagraphLayout);

impl Deref for LaidOutParagraph<'_> {
    type Target = ParagraphLayout;
    fn deref(&self) -> &ParagraphLayout {
        self.0
    }
}

impl<'a> LaidOutParagraph<'a> {
    /// The layout offset of document `offset`.
    pub fn layout_offset(self, offset: usize) -> LayoutOffset {
        self.0.layout_offset(offset)
    }

    /// The document offset of layout `offset`.
    pub fn document_offset(self, offset: LayoutOffset, edge: HiddenEdge) -> usize {
        self.0.document_offset(offset, edge)
    }

    /// The document range that shows as layout `start..end`, without hidden
    /// text at its edges.
    pub fn document_span(self, start: LayoutOffset, end: LayoutOffset) -> Range<usize> {
        self.0.document_span(start, end)
    }

    /// `tab_stops` of a line of this paragraph as hosts read them.
    pub fn tab_stops_in_document(self, tab_stops: &[TabStopLayout]) -> Vec<TabStopDebug> {
        tab_stops
            .iter()
            .map(|tab| {
                let range = self.document_span(tab.start_offset, tab.end_offset);
                TabStopDebug {
                    start_offset: range.start,
                    end_offset: range.end,
                    start_x: tab.start_x,
                    end_x: tab.end_x,
                }
            })
            .collect()
    }

    /// The shown part of document `range`; an end of `usize::MAX` is the
    /// paragraph's.
    pub fn shown_text(self, range: Range<usize>) -> Option<&'a str> {
        let end = if range.end == usize::MAX {
            self.0.text.end()
        } else {
            self.layout_offset(range.end)
        };
        self.0.text.get(self.layout_offset(range.start)..end)
    }

    /// The document ranges the layout leaves out, in order.
    pub fn hidden_ranges(self) -> Vec<Range<usize>> {
        let (mut layout, mut document) = (LayoutOffset::ZERO, 0);
        let mut ranges = Vec::new();
        for hidden in &self.0.hidden {
            let start = document + (hidden.at - layout);
            layout = hidden.at + hidden.shown;
            document = start + hidden.len;
            if hidden.shown == 0 {
                ranges.push(start..document);
            }
        }
        ranges
    }
}

/// Document text a paragraph's layout leaves out, or shows as other text: a
/// note mark counts at its number among all the references, and is drawn at
/// its number among the ones shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HiddenText {
    /// Where the text would be.
    pub at: LayoutOffset,
    /// How many bytes the layout shows for it; 0 for text left out.
    pub shown: usize,
    /// How many bytes of the document it is.
    pub len: usize,
}

/// The side of hidden text a layout offset stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenEdge {
    Before,
    After,
}

impl ParagraphLayout {
    /// The layout offset of document `offset`; one inside hidden text is
    /// where that text would be.
    fn layout_offset(&self, offset: usize) -> LayoutOffset {
        // How far the two counts have come.
        let (mut layout, mut document) = (LayoutOffset::ZERO, 0);
        for hidden in &self.hidden {
            let start = document + (hidden.at - layout);
            if offset <= start {
                break;
            }
            if offset < start + hidden.len {
                return hidden.at;
            }
            layout = hidden.at + hidden.shown;
            document = start + hidden.len;
        }
        layout + (offset - document)
    }

    fn document_offset(&self, offset: LayoutOffset, edge: HiddenEdge) -> usize {
        let (mut layout, mut document) = (LayoutOffset::ZERO, 0);
        for hidden in &self.hidden {
            let start = document + (hidden.at - layout);
            let before = offset < hidden.at
                || offset == hidden.at && (hidden.shown > 0 || edge == HiddenEdge::Before);
            if before {
                break;
            }
            if offset < hidden.at + hidden.shown {
                return start;
            }
            layout = hidden.at + hidden.shown;
            document = start + hidden.len;
        }
        document + (offset - layout)
    }

    /// The document range that shows as layout `start..end`, without hidden
    /// text at its edges. An empty one is after it.
    pub(super) fn document_span(&self, start: LayoutOffset, end: LayoutOffset) -> Range<usize> {
        let edge = if start == end {
            HiddenEdge::After
        } else {
            HiddenEdge::Before
        };
        self.document_offset(start, HiddenEdge::After)..self.document_offset(end, edge)
    }

    /// Whether the layout is that of `document_text`: the same text but for
    /// what is hidden.
    pub fn is_layout_of(&self, document_text: &str) -> bool {
        let mut document = document_text;
        let mut layout = self.text.as_str();
        let mut at = LayoutOffset::ZERO;
        for hidden in &self.hidden {
            let Some((shown, rest)) = layout
                .split_at_checked(hidden.at - at)
                .and_then(|(shown, rest)| Some((shown, rest.get(hidden.shown..)?)))
            else {
                return false;
            };
            let Some(after) = document
                .strip_prefix(shown)
                .and_then(|document| document.get(hidden.len..))
            else {
                return false;
            };
            (document, layout, at) = (after, rest, hidden.at + hidden.shown);
        }
        document == layout
    }

    /// The document text this paragraph's layout leaves out or shows as
    /// other text, in order.
    pub fn hidden_text(&self) -> &[HiddenText] {
        &self.hidden
    }
}

impl SelectionManager {
    /// Paragraph `index` as laid out from the text it has now. `None` from an
    /// edit until the next pass, and for a paragraph not laid out.
    pub fn laid_out(&self, index: usize) -> Option<LaidOutParagraph<'_>> {
        if self.out_of_date {
            return None;
        }
        self.paragraphs.get(index).map(LaidOutParagraph)
    }

    /// The document ranges each paragraph that hides text leaves out.
    pub fn hidden_ranges(&self) -> impl Iterator<Item = (usize, Vec<Range<usize>>)> + '_ {
        (0..self.paragraphs.len())
            .filter_map(|index| Some((index, self.laid_out(index)?)))
            .filter(|(_, layout)| !layout.hidden.is_empty())
            .map(|(index, layout)| (index, layout.hidden_ranges()))
    }

    /// The document is changing: what the layouts say of its text no longer
    /// holds. The next pass ends this, or [`Self::set_up_to_date`].
    pub fn set_out_of_date(&mut self) {
        self.out_of_date = true;
    }

    /// The document did not change after all.
    pub fn set_up_to_date(&mut self) {
        self.out_of_date = false;
    }

    /// Records the document text the layout of paragraph `index` left out,
    /// with the text it registers.
    pub fn set_hidden_text(&mut self, index: usize, hidden: &[HiddenText]) {
        if self.frozen {
            return;
        }
        let paragraph = self.ensure_paragraph_internal(index);
        paragraph.hidden.clear();
        paragraph.hidden.extend_from_slice(hidden);
    }

    /// `position`, a document one, in the layout of its paragraph.
    pub(super) fn layout_position(&self, position: TextPosition) -> LayoutPosition {
        let offset = self
            .paragraphs
            .get(position.paragraph)
            .map_or(LayoutOffset(position.offset), |paragraph| {
                paragraph.layout_offset(position.offset)
            });
        LayoutPosition::new(position.paragraph, offset)
    }

    /// `position`, a layout one, in the document.
    pub(super) fn document_position(
        &self,
        position: LayoutPosition,
        edge: HiddenEdge,
    ) -> TextPosition {
        let offset = self
            .paragraphs
            .get(position.paragraph)
            .map_or(position.offset.0, |paragraph| {
                paragraph.document_offset(position.offset, edge)
            });
        TextPosition::new(position.paragraph, offset)
    }

    /// The selection in layout offsets, for painting it.
    pub fn layout_selection(&self) -> Option<LayoutRange> {
        self.selection.map(|range| self.layout_range(range))
    }

    /// `range`, a document one, in layout offsets.
    pub fn layout_range(&self, range: SelectionRange) -> LayoutRange {
        LayoutRange {
            anchor: self.layout_position(range.anchor),
            focus: self.layout_position(range.focus),
        }
    }

    /// `range`, a layout one, in the document: it covers what it shows and
    /// no hidden text at its edges, save where it takes a whole paragraph
    /// with others. One that shows nothing is a caret.
    pub(super) fn document_range(&self, range: LayoutRange) -> SelectionRange {
        if self.shows_nothing(range) {
            return SelectionRange::collapsed(
                self.document_position(range.focus, HiddenEdge::After),
            );
        }
        let forward = range.anchor <= range.focus;
        let (start, end) = range.normalized();
        // One that runs over a paragraph mark takes a paragraph it covers to
        // the edge whole.
        let runs_on = start.paragraph != end.paragraph;
        let whole_start = runs_on && start.offset == LayoutOffset::ZERO;
        let whole_end =
            runs_on && end.offset >= self.paragraph_end(end.paragraph).max(LayoutOffset(1));
        let edge = |whole, whole_edge, tight_edge| if whole { whole_edge } else { tight_edge };
        let start = self.document_position(
            start,
            edge(whole_start, HiddenEdge::Before, HiddenEdge::After),
        );
        let end =
            self.document_position(end, edge(whole_end, HiddenEdge::After, HiddenEdge::Before));
        if forward {
            SelectionRange::new(start, end)
        } else {
            SelectionRange::new(end, start)
        }
    }

    /// Whether nothing the view shows is in `range`, a layout one: at most
    /// hidden paragraph marks.
    fn shows_nothing(&self, range: LayoutRange) -> bool {
        let (start, end) = range.normalized();
        if start.paragraph == end.paragraph {
            return range.is_collapsed();
        }
        end.offset == LayoutOffset::ZERO
            && self.drawn_together(start.paragraph, end.paragraph)
            && start.offset >= self.paragraph_end(start.paragraph)
            && (start.paragraph + 1..end.paragraph)
                .all(|index| self.paragraph_end(index) == LayoutOffset::ZERO)
    }

    /// `range` as a selection of what the view shows: with no hidden text at
    /// its edges. A caret keeps the side of hidden text it is on. `range`
    /// itself where nothing is hidden.
    pub fn shown_range(&self, range: SelectionRange) -> SelectionRange {
        let hides = |position: TextPosition| {
            self.paragraphs
                .get(position.paragraph)
                .is_some_and(|paragraph| !paragraph.hidden.is_empty())
        };
        let joined = range.anchor.paragraph != range.focus.paragraph
            && self.drawn_together(
                range.anchor.paragraph.min(range.focus.paragraph),
                range.anchor.paragraph.max(range.focus.paragraph),
            );
        if range.is_collapsed() || !(joined || hides(range.anchor) || hides(range.focus)) {
            return range;
        }
        let layout = self.layout_range(range);
        if self.shows_nothing(layout) {
            SelectionRange::collapsed(range.focus)
        } else {
            self.document_range(layout)
        }
    }

    /// `range` inside its paragraphs, as [`Self::shown_range`].
    pub(super) fn clamp_range(&self, range: SelectionRange) -> SelectionRange {
        self.shown_range(SelectionRange::new(
            self.clamp_position(range.anchor),
            self.clamp_position(range.focus),
        ))
    }

    /// Where Backspace (`backward`) or Delete at the caret `position` acts:
    /// past the hidden text and hidden paragraph marks next to the caret, so
    /// that it takes the next thing the view shows.
    pub fn delete_origin(&self, position: TextPosition, backward: bool) -> TextPosition {
        let mut at = self.layout_position(self.clamp_position(position));
        while let Some(paragraph) = self.paragraphs.get(at.paragraph) {
            if backward && at.offset == LayoutOffset::ZERO && at.paragraph > 0 {
                let previous = &self.paragraphs[at.paragraph - 1];
                if previous.joined_to_next {
                    at = LayoutPosition::new(at.paragraph - 1, previous.text.end());
                    continue;
                }
            }
            if !backward && at.offset >= paragraph.text.end() && paragraph.joined_to_next {
                at = LayoutPosition::start(at.paragraph + 1);
                continue;
            }
            break;
        }
        let edge = if backward {
            HiddenEdge::Before
        } else {
            HiddenEdge::After
        };
        self.document_position(at, edge)
    }

    /// Whether `from` and the later paragraph `to` are drawn as one, every
    /// mark between them hidden.
    pub(super) fn drawn_together(&self, from: usize, to: usize) -> bool {
        (from..to).all(|index| {
            self.paragraphs
                .get(index)
                .is_some_and(|paragraph| paragraph.joined_to_next)
        })
    }

    /// The nearest paragraph with text before (`backward`) or after `index`
    /// that is drawn as one with it.
    pub(super) fn joined_neighbor(&self, index: usize, backward: bool) -> Option<usize> {
        let mut at = index;
        loop {
            let next = if backward { at.checked_sub(1)? } else { at + 1 };
            if !self.drawn_together(next.min(at), next.max(at)) {
                return None;
            }
            at = next;
            if self.is_paragraph_selectable(at)
                && self
                    .paragraphs
                    .get(at)
                    .is_some_and(|paragraph| !paragraph.text.is_empty())
            {
                return Some(at);
            }
        }
    }

    /// Whether the last line of `from` and the first of `to`, paragraphs
    /// drawn as one, are parts of one line.
    pub(super) fn shares_line(&self, from: usize, to: usize) -> bool {
        let line = |index: usize, last: bool| {
            let lines = &self.paragraphs.get(index)?.lines;
            let line = if last { lines.last() } else { lines.first() }?;
            Some((line.absolute_top, line.column_index))
        };
        let (Some(from), Some(to)) = (line(from, true), line(to, false)) else {
            return false;
        };
        (from.0 - to.0).abs() < 0.01 && from.1 == to.1
    }

    /// Whether paragraph `index` is part of joined paragraphs without text
    /// of its own on their lines: it has a placeholder line, which the caret
    /// passes over.
    pub(super) fn is_shown_by_neighbor(&self, index: usize) -> bool {
        !self.is_paragraph_selectable(index)
            && (self.drawn_together(index, index + 1)
                || index > 0 && self.drawn_together(index - 1, index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::CaretMovement;

    /// `甲乙`, `hidden` bytes left out after `甲`, nothing after `乙`.
    fn manager(hidden: &[HiddenText]) -> SelectionManager {
        let mut manager = SelectionManager::new();
        manager.append_paragraph_text(0, "甲乙");
        manager.set_hidden_text(0, hidden);
        manager.append_paragraph_text(1, "丙");
        manager
    }

    const HIDDEN: [HiddenText; 3] = [
        HiddenText {
            at: LayoutOffset::new(0),
            shown: 0,
            len: 2,
        },
        HiddenText {
            at: LayoutOffset::new(3),
            shown: 0,
            len: 4,
        },
        HiddenText {
            at: LayoutOffset::new(3),
            shown: 0,
            len: 1,
        },
    ];

    fn at(offset: usize) -> TextPosition {
        TextPosition::new(0, offset)
    }

    #[test]
    fn offsets_round_trip_on_both_sides_of_hidden_text() {
        let manager = manager(&HIDDEN);
        let paragraph = manager.laid_out(0).unwrap();
        for (layout, before, after) in [(0, 0, 2), (3, 5, 10), (6, 13, 13)] {
            assert_eq!(
                paragraph.document_offset(LayoutOffset::new(layout), HiddenEdge::Before),
                before
            );
            assert_eq!(
                paragraph.document_offset(LayoutOffset::new(layout), HiddenEdge::After),
                after
            );
            for offset in before..=after {
                assert_eq!(
                    paragraph.layout_offset(offset),
                    LayoutOffset::new(layout),
                    "{offset}"
                );
            }
        }
        assert_eq!(paragraph.hidden_ranges(), [0..2, 5..9, 9..10]);
        assert_eq!(paragraph.shown_text(0..5), Some("甲"));
        assert_eq!(paragraph.shown_text(5..usize::MAX), Some("乙"));
        assert!(paragraph.is_layout_of("ab甲cdefg乙"));
        for other in ["甲乙", "ab甲cdefg丙", "ab甲cdef乙", "ab甲cdefg乙h"] {
            assert!(!paragraph.is_layout_of(other), "{other}");
        }
    }

    /// `ab`, a mark drawn `9` that counts as `10`, a hidden `x`, `c`.
    #[test]
    fn a_mark_drawn_shorter_than_it_counts_is_one_step() {
        let mut manager = SelectionManager::new();
        manager.append_paragraph_text(0, "ab9c");
        manager.set_hidden_text(
            0,
            &[
                HiddenText {
                    at: LayoutOffset::new(2),
                    shown: 1,
                    len: 2,
                },
                HiddenText {
                    at: LayoutOffset::new(3),
                    shown: 0,
                    len: 1,
                },
            ],
        );
        let paragraph = manager.laid_out(0).unwrap();
        assert!(paragraph.is_layout_of("ab10xc"));
        assert!(paragraph
            .hidden_ranges()
            .into_iter()
            .eq(std::iter::once(4..5)));
        for (document, layout) in [(0, 0), (2, 2), (3, 2), (4, 3), (5, 3), (6, 4)] {
            assert_eq!(
                paragraph.layout_offset(document),
                LayoutOffset::new(layout),
                "{document}"
            );
        }
        assert_eq!(manager.move_right(at(2)), at(5));
        assert_eq!(manager.move_left(at(5)), at(2));
        assert_eq!(manager.move_paragraph_end(at(0)), at(6));
        assert_eq!(manager.delete_origin(at(5), true), at(4));
    }

    /// A paragraph gone with its mark, between two others.
    #[test]
    fn a_step_over_a_shown_mark_stops_after_it() {
        let mut manager = SelectionManager::new();
        manager.append_paragraph_text(0, "ab");
        manager.append_paragraph_text(1, "cd");
        manager.split_joined_paragraph(1, &[(2, LayoutOffset::new(0))]);
        manager.set_hidden_text(
            1,
            &[HiddenText {
                at: LayoutOffset::new(0),
                shown: 0,
                len: 4,
            }],
        );
        manager.set_paragraph_selectable(1, false);
        manager.set_paragraph_selectable(2, true);
        let start = TextPosition::new(2, 0);
        for step in [
            SelectionManager::move_right,
            SelectionManager::move_word_right,
            SelectionManager::move_next_paragraph,
        ] {
            assert_eq!(step(&manager, at(2)), start);
        }
        for step in [
            SelectionManager::move_left,
            SelectionManager::move_word_left,
        ] {
            assert_eq!(step(&manager, start), at(2));
        }
        assert_eq!(manager.move_previous_paragraph(start), at(0));
        let caret = Some(SelectionRange::collapsed(at(2)));
        let (range, _) = manager.navigate(caret, CaretMovement::Right, true, None);
        assert_eq!(range, SelectionRange::new(at(2), start));
    }

    #[test]
    fn a_caret_keeps_its_side_and_leaves_the_inside_of_hidden_text() {
        let manager = manager(&HIDDEN);
        for (offset, clamped) in [(5, 5), (10, 10), (7, 10), (9, 10), (99, 13), (0, 0)] {
            assert_eq!(manager.clamp_position(at(offset)), at(clamped));
        }
        assert_eq!(manager.delete_origin(at(10), true), at(5));
        assert_eq!(manager.delete_origin(at(5), false), at(10));
    }

    #[test]
    fn a_selection_leaves_out_hidden_text_at_its_edges() {
        let manager = manager(&HIDDEN);
        let shown = |anchor, focus| manager.shown_range(SelectionRange::new(anchor, focus));
        // 甲, from either end, and with the hidden text beside it.
        assert_eq!(shown(at(2), at(10)), SelectionRange::new(at(2), at(5)));
        assert_eq!(shown(at(10), at(0)), SelectionRange::new(at(5), at(2)));
        // Nothing shown is a caret.
        assert_eq!(shown(at(5), at(10)), SelectionRange::collapsed(at(10)));
        // Whole paragraphs keep what they hide.
        let next = TextPosition::new(1, 0);
        assert_eq!(shown(at(2), next), SelectionRange::new(at(0), next));
    }

    #[test]
    fn the_caret_steps_over_a_hidden_paragraph_mark() {
        let mut manager = SelectionManager::new();
        manager.append_paragraph_text(0, "甲乙丙");
        // 甲, 5 hidden bytes, a hidden mark; 乙丙.
        manager.split_joined_paragraph(0, &[(1, LayoutOffset::new(3))]);
        manager.set_hidden_text(
            0,
            &[HiddenText {
                at: LayoutOffset::new(3),
                shown: 0,
                len: 5,
            }],
        );
        manager.set_paragraph_selectable(0, true);
        manager.set_paragraph_selectable(1, true);
        let second = |offset| TextPosition::new(1, offset);
        assert_eq!(manager.move_right(at(8)), second(3));
        assert_eq!(manager.move_left(second(0)), at(0));
        assert_eq!(manager.delete_origin(second(0), true), at(3));
        assert_eq!(manager.delete_origin(at(3), false), second(0));
        let caret = Some(SelectionRange::collapsed(at(0)));
        let (end, _) = manager.navigate(caret, CaretMovement::ParagraphEnd, false, None);
        assert_eq!(end.focus, second(6));
    }

    #[test]
    fn a_word_goes_on_over_a_hidden_paragraph_mark() {
        let mut manager = SelectionManager::new();
        manager.append_paragraph_text(0, "one two three");
        manager.split_joined_paragraph(0, &[(1, LayoutOffset::new(5))]);
        manager.set_paragraph_selectable(0, true);
        manager.set_paragraph_selectable(1, true);
        let second = |offset| TextPosition::new(1, offset);
        let mark = SelectionRange::new(at(5), second(0));
        assert!(manager.shown_range(mark).is_collapsed());
        assert_eq!(manager.move_word_left(second(1)), at(4));
        assert_eq!(manager.move_word_right(at(4)), second(3));
        assert_eq!(manager.word_range_at(at(4)), Some((4, 5)));
        assert_eq!(manager.word_range_at(second(0)), Some((0, 3)));
    }
}
