//! A selection that ends inside a field it does not lie in. Word puts what
//! replaces it beside the field: in the result, the next update of the field
//! would take the new text away.

use super::text_edit::create_run_from_template;
use crate::document::{RevisionKind, Run, RunField, RunFieldKind};
use crate::docx_xml::XmlNodeId;
use crate::word_document::WordDocument;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use std::collections::HashSet;

/// A place among the runs of the paragraphs read, and the offset the page
/// shows there.
#[derive(Clone, Copy)]
struct Edge {
    paragraph: usize,
    run: usize,
    offset: usize,
}

impl Edge {
    fn position(&self) -> (usize, usize) {
        (self.paragraph, self.offset)
    }

    fn run(&self) -> (usize, usize) {
        (self.paragraph, self.run)
    }
}

/// The first and the last run of a field, its code included. `None` when that
/// is in a paragraph before, or after, those read.
#[derive(Clone, Copy)]
struct FieldSpan {
    first: Option<Edge>,
    last: Option<Edge>,
}

impl FieldSpan {
    fn starts_before(&self, at: (usize, usize)) -> bool {
        self.first.is_none_or(|first| first.position() < at)
    }

    fn ends_after(&self, at: (usize, usize)) -> bool {
        self.last.is_none_or(|last| at < last.position())
    }

    /// Whether something put right behind `run` (before every run when
    /// `None`) of `paragraph` is in the field.
    fn is_around(&self, paragraph: usize, run: Option<usize>) -> bool {
        let gap = (paragraph, run.map_or(0, |run| run + 1));
        self.first.is_none_or(|first| first.run() < gap)
            && self.last.is_none_or(|last| gap <= last.run())
    }
}

/// The fields of `paragraphs`, which follow each other in one story, in the
/// order they begin in: one around another is in front of it.
fn field_spans(document: &mut WordDocument, paragraphs: &[usize]) -> Vec<FieldSpan> {
    let mut spans: Vec<FieldSpan> = Vec::new();
    // Those begun in a paragraph before, from the innermost out.
    let mut begun_before = Vec::new();
    // The complex fields begun and not ended.
    let mut open = Vec::new();
    for &index in paragraphs {
        let zero_width = document.begin_run_edit(index);
        let shown = document.rendered_run_ranges(index);
        let runs = document.paragraph(index).map_or(&[][..], |it| &it.runs);
        let mut simple = std::collections::HashMap::new();
        for (run, (model, shown)) in runs.iter().zip(shown).enumerate() {
            let edge = |offset| {
                Some(Edge {
                    paragraph: index,
                    run,
                    offset,
                })
            };
            let own = (model.field.as_ref()).and_then(|field| field.source_field_id);
            if let Some(own) = own.filter(|&own| document.is_simple_field(own)) {
                let span = *simple.entry(own).or_insert_with(|| {
                    spans.push(FieldSpan {
                        first: edge(shown.start),
                        last: None,
                    });
                    spans.len() - 1
                });
                spans[span].last = edge(shown.end);
            }
            let chars = zero_width.field_chars(model).unwrap_or_default();
            for _ in 0..chars.closes {
                match open.pop() {
                    Some(span) => {
                        let span: &mut FieldSpan = &mut spans[span];
                        span.last = edge(shown.end);
                    }
                    None => begun_before.push(FieldSpan {
                        first: None,
                        last: edge(shown.end),
                    }),
                }
            }
            for _ in 0..chars.opens {
                open.push(spans.len());
                spans.push(FieldSpan {
                    first: edge(shown.start),
                    last: None,
                });
            }
        }
    }
    document.close_note_edit();
    begun_before.into_iter().rev().chain(spans).collect()
}

/// How a selection lies among fields.
pub(crate) struct CutFields {
    /// The fields that hold the whole of it, by their place in
    /// [`field_spans`]. Its deletion leaves the fields in front of them.
    around: Vec<usize>,
}

/// How `selected` lies among the fields of `paragraphs`, when what replaces
/// it has to be told its side of one: a field is cut, or the selection takes
/// the first or the last paragraphs of a result, or paragraphs right behind
/// one. In a note, any over paragraphs with a field: folded at once with the
/// text, their runs lose the elements of the field's code. When it
/// `held_more`, an object right beside it that is gone now, a field it
/// reaches the edge of does not hold it.
pub(crate) fn cut_by(
    document: &mut WordDocument,
    paragraphs: &[usize],
    selected: SelectionRange,
    held_more: bool,
) -> Option<CutFields> {
    let has_field = |&index: &usize| {
        (document.paragraph(index)).is_some_and(|it| it.runs.iter().any(|run| run.field.is_some()))
    };
    if selected.is_collapsed() || !paragraphs.iter().any(has_field) {
        return None;
    }
    let (start, end) = selected.normalized();
    let start = (start.paragraph, start.offset);
    let end = (end.paragraph, end.offset);
    let mut cut = CutFields { around: Vec::new() };
    let mut is_cut = false;
    let mut needs_place = start.0 != end.0
        && document.is_note_paragraph_surface(start.0)
        && document.revision_session().is_none();
    for (nth, span) in field_spans(document, paragraphs).into_iter().enumerate() {
        // Folded behind a result, the text would join its last run.
        needs_place |= start.0 != end.0 && span.last.is_some_and(|last| last.position() == start);
        let holds_start = span.first.is_none_or(|first| first.position() <= start);
        let holds_end = span.last.is_none_or(|last| end <= last.position());
        let is_apart = span.starts_before(start) && span.ends_after(end);
        if holds_start && holds_end && (is_apart || !held_more) {
            let (begins_before, ends_behind) = (span.starts_before(start), span.ends_after(end));
            // Over a paragraph mark, all of a result goes with its field.
            if start.0 == end.0 || begins_before || ends_behind {
                cut.around.push(nth);
            }
            needs_place |= start.0 != end.0 && begins_before != ends_behind;
            continue;
        }
        is_cut |= span.starts_before(start) && span.ends_after(start)
            || span.starts_before(end) && span.ends_after(end);
    }
    (is_cut || needs_place).then_some(cut)
}

/// Whether what replaces `selected`, put in once that is deleted, could end
/// up in a field: one is cut, or ends right in front.
// The renderer-free document crate has no caller.
#[allow(dead_code)]
pub(crate) fn is_at_field_edge(document: &mut WordDocument, selected: SelectionRange) -> bool {
    let (start, end) = selected.normalized();
    let paragraphs: Vec<usize> = (start.paragraph..=end.paragraph).collect();
    let at = (start.paragraph, start.offset);
    cut_by(document, &paragraphs, selected, false).is_some()
        || (field_spans(document, &paragraphs).iter())
            .any(|span| span.last.is_some_and(|last| last.position() == at))
}

/// Where what is put in at `caret` goes when recording. A caret behind text
/// struck at the start of a field's result is one in front of the field: the
/// struck text is still there, but the caret has nothing of the result before
/// it. Put in the result, the next update of the field would take it away.
pub(super) fn outside_struck_start(
    document: &mut WordDocument,
    caret: TextPosition,
) -> TextPosition {
    let has_struck = |document: &WordDocument| {
        document.paragraph(caret.paragraph).is_some_and(|it| {
            it.runs.iter().any(|run| run.field.is_some()) && it.runs.iter().any(is_struck)
        })
    };
    if document.revision_session().is_none() || !has_struck(document) {
        return caret;
    }
    let spans = field_spans(document, &[caret.paragraph]);
    let shown = document.rendered_run_ranges(caret.paragraph);
    let runs = document
        .paragraph(caret.paragraph)
        .map_or(&[][..], |it| &it.runs);
    let is_at_struck_start = |first: &Edge| {
        let mut before = (runs.iter().zip(&shown).skip(first.run))
            .take_while(|(_, shown)| shown.start < caret.offset)
            .filter(|(_, shown)| !shown.is_empty())
            .peekable();
        before.peek().is_some()
            && before.all(|(run, shown)| is_struck(run) && shown.end <= caret.offset)
    };
    let at = (caret.paragraph, caret.offset);
    (spans.iter())
        .filter(|span| span.ends_after(at))
        .filter_map(|span| span.first)
        .find(|first| first.position() < at && is_at_struck_start(first))
        .map_or(caret, |first| {
            TextPosition::new(caret.paragraph, first.offset)
        })
}

fn is_struck(run: &Run) -> bool {
    (run.revision.as_ref()).is_some_and(|mark| mark.kind == RevisionKind::Deleted)
}

impl CutFields {
    /// Where the text goes once the selection is deleted: a paragraph and how
    /// many of its runs are in front.
    pub(super) fn place(
        &self,
        document: &mut WordDocument,
        paragraphs: &[usize],
        selected: SelectionRange,
        at: TextPosition,
    ) -> (usize, usize) {
        let start = selected.normalized().0;
        let start = (start.paragraph, start.offset);
        let spans = field_spans(document, paragraphs);
        document.begin_run_edit(at.paragraph);
        let shown = document.rendered_run_ranges(at.paragraph);
        let before = (shown.iter()).rposition(|shown| {
            shown.start < shown.end && shown.start < at.offset && shown.end <= at.offset
        });
        let is_in_place =
            |run| (self.around.iter()).all(|&nth| spans[nth].is_around(at.paragraph, run));
        // At the start of a result, the code of its field is in between.
        let behind_code = (shown.iter())
            .position(|shown| at.offset <= shown.start && shown.start < shown.end)
            .unwrap_or(shown.len())
            .checked_sub(1);
        let before = match !is_in_place(before) && is_in_place(behind_code) {
            true => behind_code,
            false => before,
        };
        let default = (at.paragraph, before.map_or(0, |run| run + 1));
        // The outermost field there that did not hold the selection.
        let field = (spans.iter().enumerate())
            .find(|(nth, span)| !self.around.contains(nth) && span.is_around(at.paragraph, before));
        let Some((_, field)) = field else {
            return default;
        };
        // What is left of a field that begins in the selection, or right
        // behind it, was behind the selection.
        match (field.starts_before(start), field.first, field.last) {
            (false, Some(first), _) => first.run(),
            (_, _, Some(last)) => (last.paragraph, last.run + 1),
            (_, Some(first), None) => first.run(),
            (_, None, None) => default,
        }
    }
}

/// The code of the fields a selection holds whole that begin in one of its
/// paragraphs and end in another. A paragraph's own fields go with its text.
pub(super) enum CrossingCode {
    /// The runs of the main document part.
    Body(HashSet<XmlNodeId>),
    /// A note's runs have no lasting names. Each entry is a paragraph, and
    /// which of the fields that it begins and does not end, or ends and does
    /// not begin, goes.
    Note(Vec<(usize, HalfField)>),
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum HalfField {
    Begin(usize),
    End(usize),
}

impl CrossingCode {
    /// `start` and `end` are offsets in the runs' text.
    pub(super) fn new(
        document: &mut WordDocument,
        paragraphs: &[usize],
        start: TextPosition,
        end: TextPosition,
    ) -> Self {
        if !document.is_note_paragraph_surface(start.paragraph) {
            let paragraphs = paragraphs.iter().copied();
            return Self::Body(document.cross_paragraph_field_code(paragraphs, start, end));
        }
        let start = document.model_to_rendered_text_position(start);
        let end = document.model_to_rendered_text_position(end);
        let spans = field_spans(document, paragraphs);
        let paragraph = |edge: Option<Edge>| edge.map(|edge| edge.paragraph);
        let is_half = |span: &&FieldSpan| paragraph(span.first) != paragraph(span.last);
        // How many half fields of a paragraph are in front of one there.
        let nth = |of: fn(&FieldSpan) -> Option<Edge>, own: Edge| {
            let edges = spans.iter().filter(is_half).filter_map(of);
            edges
                .filter(|edge| edge.paragraph == own.paragraph && edge.run < own.run)
                .count()
        };
        let mut code = Vec::new();
        for span in spans.iter().filter(is_half) {
            let (Some(first), Some(last)) = (span.first, span.last) else {
                continue;
            };
            if (start.paragraph, start.offset) <= first.position()
                && last.position() <= (end.paragraph, end.offset)
            {
                let begin = HalfField::Begin(nth(|span| span.first, first));
                code.push((first.paragraph, begin));
                code.push((last.paragraph, HalfField::End(nth(|span| span.last, last))));
            }
        }
        Self::Note(code)
    }

    /// The runs of the code in paragraph `index`, which is open for an edit
    /// from here on.
    pub(super) fn runs_in(&self, document: &mut WordDocument, index: usize) -> HashSet<XmlNodeId> {
        let halves: Vec<HalfField> = match self {
            Self::Body(code) => return code.clone(),
            Self::Note(code) => (code.iter())
                .filter(|(paragraph, _)| *paragraph == index)
                .map(|(_, half)| *half)
                .collect(),
        };
        if halves.is_empty() {
            return HashSet::new();
        }
        let zero_width = document.begin_run_edit(index);
        let runs = document.paragraph(index).map_or(&[][..], |it| &it.runs);
        let (mut open, mut ends) = (Vec::new(), Vec::new());
        for (at, run) in runs.iter().enumerate() {
            let chars = zero_width.field_chars(run).unwrap_or_default();
            for _ in 0..chars.closes {
                if open.pop().is_none() {
                    ends.push(at);
                }
            }
            open.extend((0..chars.opens).map(|_| at));
        }
        let is_code = |run: &&Run| run.text.is_empty() && zero_width.protects_field_code(run);
        halves
            .into_iter()
            .flat_map(|half| match half {
                HalfField::Begin(nth) => (open.get(nth).into_iter())
                    .flat_map(|&at| runs[at..].iter().take_while(is_code))
                    .filter_map(|run| run.node_id)
                    .collect::<Vec<_>>(),
                HalfField::End(nth) => (ends.get(nth))
                    .and_then(|&at| runs[at].node_id)
                    .into_iter()
                    .collect(),
            })
            .collect()
    }
}

/// A run of `text` in the format of `replaced`, which goes beside a field.
pub(super) fn typed_beside_field(replaced: Option<&Run>, text: &str) -> Run {
    let mut typed = create_run_from_template(replaced, text);
    typed.revision = None;
    // A field that is a link has its text say so too.
    let is_link =
        |field: &RunField| matches!(field.kind.base_kind(), RunFieldKind::Hyperlink { .. });
    if (replaced.and_then(|run| run.field.as_ref())).is_some_and(is_link) {
        typed.hyperlink = None;
    }
    typed
}
