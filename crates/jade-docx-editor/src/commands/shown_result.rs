//! What a field shows, or a link, as one piece of text to replace.

use super::text_edit::{
    apply_text_edit, create_run_from_template, forget_worked_out_results,
    split_runs_at_preserving_source, unprotected_spans, ZeroWidthRuns,
};
use crate::document::Run;
use crate::word_document::WordDocument;
use jade_docx_layout::selection::{SelectionRange, TextPosition};

/// Whether `run` shows a field's saved result, or a link.
fn shows(run: &Run) -> bool {
    match &run.field {
        Some(field) => field.kind.shows_saved_result(),
        None => run.hyperlink.is_some(),
    }
}

/// Whether `run` goes on with what `before`, the text before it, shows. A
/// note's fields have no element named: there a run says it continues one.
fn continues(run: &Run, before: &Run) -> bool {
    match (&run.field, &before.field) {
        (Some(field), Some(before)) => {
            match (field.source_field_id, before.source_field_id) {
                (None, None) => field.continues,
                // Read from the paragraph its field went on into.
                (None, Some(_)) => field.kind == before.kind,
                (own, before) => own == before,
            }
        }
        (None, None) => run.hyperlink == before.hyperlink,
        _ => false,
    }
}

/// The runs that show one field or link, and the text they hold.
#[derive(Clone, Copy)]
pub(crate) struct ShownResult {
    start: usize,
    end: usize,
    is_field: bool,
    first: usize,
    last: usize,
}

impl ShownResult {
    fn all(runs: &[Run]) -> Vec<Self> {
        let mut results: Vec<Self> = Vec::new();
        let mut before: Option<&Run> = None;
        let mut start = 0;
        for (index, run) in runs.iter().enumerate() {
            if run.text.is_empty() {
                continue;
            }
            let end = start + run.text.len();
            if shows(run) {
                match results.last_mut() {
                    Some(result) if before.is_some_and(|before| continues(run, before)) => {
                        result.end = end;
                        result.last = index;
                    }
                    _ => results.push(Self {
                        start,
                        end,
                        is_field: run.field.is_some(),
                        first: index,
                        last: index,
                    }),
                }
            }
            before = Some(run);
            start = end;
        }
        results
    }

    /// The result that holds all of `start..end`, which is not empty.
    fn around(runs: &[Run], start: usize, end: usize) -> Option<Self> {
        (Self::all(runs).into_iter())
            .find(|result| start < end && result.start <= start && end <= result.end)
    }

    /// Whether `selected` has one of its ends in the result, not both.
    fn is_cut_by(&self, selected: (usize, usize)) -> bool {
        let is_inside = |at: usize| self.start < at && at < self.end;
        is_inside(selected.0) && selected.1 > self.end
            || is_inside(selected.1) && selected.0 < self.start
    }

    /// Whether putting text in place of `start..end`, which is inside the
    /// result, needs its place in the result spelled out: at either edge the
    /// text could as well be beside it.
    fn is_edited_at_its_edge(&self, start: usize, end: usize) -> bool {
        match self.is_field {
            true => start == self.start || end == self.end,
            // The text after a link's own is typed into the link.
            false => start == end && start == self.start,
        }
    }

    /// The run of the result, and the offset, at which the text that takes
    /// the place of `start..end` is written: in front of that, or `behind`
    /// it where it stays, struck.
    fn place(
        &self,
        runs: &[Run],
        start: usize,
        end: usize,
        behind: bool,
    ) -> Option<(usize, usize)> {
        let mut at = runs[..self.first].iter().map(|run| run.text.len()).sum();
        let mut places = Vec::new();
        for (index, run) in runs.iter().enumerate().take(self.last + 1).skip(self.first) {
            let from: usize = at;
            at += run.text.len();
            if run.text.is_empty() {
                continue;
            }
            if start == end && from <= start && start <= at {
                places.push((index, start));
            } else if from < end && start < at {
                places.push((index, if behind { at.min(end) } else { from.max(start) }));
            }
        }
        match behind && start < end {
            true => places.last(),
            false => places.first(),
        }
        .copied()
    }

    /// `start..end` and every field it changes whose whole result is in
    /// `selected`: such a field goes, as in Word, and leaves plain text. One
    /// that the change is not at stays. When `selected` cuts a field, all of
    /// `selected`: what is typed over it is beside that, letters it had too.
    pub(crate) fn with_replaced_fields(
        runs: &[Run],
        selected: (usize, usize),
        (start, end): (usize, usize),
    ) -> (usize, usize) {
        let changed = |result: &&Self| {
            result.is_field
                && match start == end {
                    true => result.start <= start && start <= result.end,
                    false => result.start < end && start < result.end,
                }
        };
        let results = Self::all(runs);
        if (results.iter()).any(|result| result.is_field && result.is_cut_by(selected)) {
            return selected;
        }
        (results.iter().filter(changed))
            .filter(|result| {
                selected != (result.start, result.end)
                    && selected.0 <= result.start
                    && result.end <= selected.1
            })
            .fold((start, end), |(start, end), result| {
                (start.min(result.start), end.max(result.end))
            })
    }
}

/// Where in the result that holds all of `selected` the text for
/// `start..end` goes, when it could as well go beside that result.
pub(crate) fn place_in_result(
    runs: &[Run],
    selected: (usize, usize),
    (start, end): (usize, usize),
    behind: bool,
) -> Option<(usize, usize)> {
    let result = ShownResult::around(runs, selected.0, selected.1)?;
    if !result.is_edited_at_its_edge(start, end) {
        return None;
    }
    result.place(runs, start, end, behind)
}

/// The selection a caret after the last character of a field's result stands
/// for when typing goes on there: that character's.
pub(crate) fn end_of_result(
    document: &WordDocument,
    caret: TextPosition,
) -> Option<SelectionRange> {
    let at = document.rendered_to_model_text_position(caret);
    let paragraph = document.paragraph(at.paragraph)?;
    let result = ShownResult::all(&paragraph.runs)
        .into_iter()
        .find(|result| result.is_field && result.end == at.offset)?;
    let last = paragraph.runs[result.last].text.chars().next_back()?;
    let before = TextPosition::new(caret.paragraph, caret.offset.checked_sub(last.len_utf8())?);
    Some(SelectionRange::new(before, caret))
}

/// The text `selected` holds, by its place in the paragraph's runs, when all
/// of it is in what one field or link shows. A picture or a computed field
/// beside a result has no text there, but is not in it.
pub(crate) fn text_in_result(
    document: &WordDocument,
    selected: SelectionRange,
) -> Option<(usize, usize)> {
    let (start, end) = selected.normalized();
    let from = document.rendered_to_model_text_position(start);
    let to = document.rendered_to_model_text_position(end);
    let runs = &document.paragraph(from.paragraph)?.runs;
    let result = ShownResult::around(runs, from.offset, to.offset)
        .filter(|_| from.paragraph == to.paragraph)?;
    let shown = document.rendered_run_ranges(from.paragraph);
    // A picture at either end of a result is a run without text.
    let first = (0..result.first).rev();
    let first =
        first.take_while(|&run| runs[run].text.is_empty() && continues(&runs[run + 1], &runs[run]));
    let last = result.last + 1..runs.len();
    let last =
        last.take_while(|&run| runs[run].text.is_empty() && continues(&runs[run], &runs[run - 1]));
    let (first, last) = (first.last(), last.last());
    let first = shown.get(first.unwrap_or(result.first))?;
    let last = shown.get(last.unwrap_or(result.last))?;
    (first.start <= start.offset && end.offset <= last.end).then_some((from.offset, to.offset))
}

/// Writes `insert` at offset `at` into the result that run `index` shows. In
/// a tracked change it is a run of its own, no part of that change.
pub(crate) fn write_into(
    runs: &mut Vec<Run>,
    index: usize,
    at: usize,
    insert: &str,
    zero_width: &ZeroWidthRuns,
) {
    let start: usize = runs[..index].iter().map(|run| run.text.len()).sum();
    let end = start + runs[index].text.len();
    forget_worked_out_results(runs, start, end);
    let run = &mut runs[index];
    let local = at - start;
    if run.revision.is_none() {
        run.replace_text_range(local..local, insert);
        return;
    }
    let mut written = create_run_from_template(Some(run), insert);
    written.revision = None;
    written.field.clone_from(&run.field);
    written.hyperlink.clone_from(&run.hyperlink);
    let later = match local {
        0 => &mut run.field,
        _ => &mut written.field,
    };
    if let Some(field) = later {
        field.continues = true;
    }
    if local == 0 {
        runs.insert(index, written);
    } else if local == run.text.len() {
        runs.insert(index + 1, written);
    } else {
        let tail = split_runs_at_preserving_source(runs, at, zero_width);
        runs.push(written);
        runs.extend(tail);
    }
}

/// Text typed at `at`, where two paragraphs with a piece each of one result
/// were joined, is a part of that result.
pub(crate) fn take_into_joined_result(runs: &mut [Run], at: usize) {
    let mut start = 0;
    let mut before: Option<usize> = None;
    let shown: Vec<_> = (0..runs.len())
        .filter(|&run| !runs[run].text.is_empty())
        .collect();
    for pair in shown.windows(2) {
        let (typed, after) = (pair[0], pair[1]);
        if start == at {
            let own = before.filter(|&before| continues(&runs[after], &runs[before]));
            if let Some(own) = own.filter(|_| runs[typed].field.is_none()) {
                if let Some(field) = runs[own].field.clone() {
                    runs[typed].hyperlink = runs[own].hyperlink.clone();
                    runs[typed].field = Some(field);
                    join_pieces(runs);
                }
            }
            return;
        }
        start += runs[typed].text.len();
        before = Some(typed);
    }
}

/// Has each piece an edit cut from a result say that it continues it, which
/// is all that tells the pieces of one in a note from fields of their own.
pub(crate) fn join_pieces(runs: &mut [Run]) {
    let mut before = None;
    for field in runs.iter_mut().filter_map(|run| run.field.as_mut()) {
        let own = field.source_field_id;
        field.continues |= own.is_some() && own == before;
        before = own;
    }
}

/// Replaces `start..end` of a paragraph's text with `insert`, inside the
/// result that holds all of `selected`. False when there is no such result,
/// or the text goes into it anyway.
pub(crate) fn replace_in_result(
    runs: &mut Vec<Run>,
    selected: (usize, usize),
    (start, end): (usize, usize),
    insert: &str,
    zero_width: &ZeroWidthRuns,
) -> bool {
    let Some((index, at)) = place_in_result(runs, selected, (start, end), false) else {
        return false;
    };
    let mut spans = unprotected_spans(runs, start, at, zero_width);
    spans.extend(
        (unprotected_spans(runs, at, end, zero_width).into_iter())
            .map(|(from, to)| (from + insert.len(), to + insert.len())),
    );
    write_into(runs, index, at, insert, zero_width);
    for (from, to) in spans.into_iter().rev() {
        apply_text_edit(runs, from, to, "", zero_width);
    }
    true
}
