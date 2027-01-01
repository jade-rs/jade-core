use super::cut_field::CrossingCode;
use super::edit_offset::rebase_byte_offset;
use crate::document::{
    DrawingAtSplit, Paragraph, RevisionKind, RubyAnnotation, Run, RunFieldKind, RunFonts,
    RunProperties, PAGE_BREAK_CHAR, PAGE_BREAK_STR,
};
use crate::docx_xml::XmlNodeId;
use crate::word_document::{is_note_own_number, WordDocument};
use std::collections::{HashMap, HashSet};

fn clamp_to_char_boundary(text: &str, idx: usize) -> usize {
    let mut i = idx.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i = i.saturating_sub(1);
    }
    i
}

/// Whether `start..end` holds text an edit of it keeps
/// ([`ZeroWidthRuns::protects`]).
pub(crate) fn range_contains_protected_text(
    runs: &[Run],
    start: usize,
    end: usize,
    zero_width: &ZeroWidthRuns,
) -> bool {
    let mut position = 0;
    for run in runs {
        let run_end = position + run.text.len();
        if start < run_end && end > position && zero_width.protects(run) {
            return true;
        }
        position = run_end;
    }
    false
}

/// The stretches of `start..end` outside text an edit keeps
/// ([`ZeroWidthRuns::protects`]), each as long as it runs: runs next to each
/// other with nothing kept between them are one stretch. Deleted one run at a time, a field with no text
/// between two runs (PAGE) sat at the edge of each piece and stayed out.
pub(super) fn unprotected_spans(
    runs: &[Run],
    start: usize,
    end: usize,
    zero_width: &ZeroWidthRuns,
) -> Vec<(usize, usize)> {
    if start >= end {
        return Vec::new();
    }

    let mut position = 0;
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut joins = false;
    for run in runs {
        let run_end = position + run.text.len();
        let from = start.max(position);
        let to = end.min(run_end);
        if zero_width.protects(run) {
            joins = false;
        } else if from < to {
            match spans.last_mut() {
                Some(span) if joins && span.1 == from => span.1 = to,
                _ => spans.push((from, to)),
            }
            joins = true;
        }
        position = run_end;
    }
    spans
}

/// The stretch from the first of `spans` to the last, for a tracked
/// deletion, which leaves the deletions between them as they are. Deleted
/// piece by piece, a field with no text next to one of them (PAGE) sat at
/// the edge of a piece and stayed out.
///
/// The stretch also takes whole runs already deleted at either edge of
/// `start..end`, as the selection does: a field selected exactly whose
/// result begins or ends with deleted text was otherwise not inside it.
pub(super) fn joined_spans(
    runs: &[Run],
    spans: &[(usize, usize)],
    start: usize,
    end: usize,
    zero_width: &ZeroWidthRuns,
) -> Vec<(usize, usize)> {
    let (Some(&(mut from, _)), Some(&(_, mut to))) = (spans.first(), spans.last()) else {
        return Vec::new();
    };
    let deleted = |run: &Run| zero_width.protects(run);
    let mut position = 0;
    let mut bounds = Vec::with_capacity(runs.len());
    for run in runs {
        bounds.push((position, position + run.text.len()));
        position += run.text.len();
    }
    for (run, &(run_start, run_end)) in runs.iter().zip(&bounds).rev() {
        if run_end == from && run_start >= start && run_start < run_end && deleted(run) {
            from = run_start;
        }
    }
    for (run, &(run_start, run_end)) in runs.iter().zip(&bounds) {
        if run_start == to && run_end <= end && run_start < run_end && deleted(run) {
            to = run_end;
        }
    }
    vec![(from, to)]
}

pub(super) fn record_cross_paragraph_deletion(
    document: &mut WordDocument,
    index: usize,
    from: usize,
    to: usize,
    field_code: &CrossingCode,
) -> Result<(), &'static str> {
    let mut changed = false;
    if from < to {
        let zero_width = document.zero_width_runs(index);
        let paragraph = document
            .paragraph(index)
            .ok_or("selected paragraph is unavailable")?;
        let spans = unprotected_spans(&paragraph.runs, from, to, &zero_width);
        for (start, end) in joined_spans(&paragraph.runs, &spans, from, to, &zero_width) {
            if !document.apply_deletion_revision(index, start, end - start) {
                return Err("could not record cross-paragraph deletion");
            }
            changed = true;
        }
    }
    // What the deletion of the text did not take along, as one between
    // changes already there.
    changed |= document.mark_covered_objects_deleted(index);
    if changed && document.is_note_paragraph_surface(index) {
        document.sync_paragraph_text_preserving_drawings(index);
        changed = false;
    }
    let code = field_code.runs_in(document, index);
    let fields = document.mark_cross_paragraph_field_code_deleted(index, &code);
    if changed || fields {
        document.sync_paragraph_text_preserving_drawings(index);
    }
    Ok(())
}

fn append_text(run: &mut Run, insert: &str) {
    let end = run.text.len();
    run.replace_text_range(end..end, insert);
}

/// Whether an update writes over the result `run` holds: a computed field's,
/// and a cross-reference's, whose text can be edited all the same. What is
/// typed right beside it is not part of it, or the update would take it.
fn result_is_rewritten(run: &Run) -> bool {
    holds_computed_result(run) || shows_cross_reference(run)
}

fn shows_cross_reference(run: &Run) -> bool {
    run.field.as_ref().is_some_and(|field| {
        matches!(
            field.kind.base_kind(),
            RunFieldKind::Ref { .. } | RunFieldKind::PageRef { .. } | RunFieldKind::NoteRef { .. }
        )
    })
}

/// Whether `run` is the result of a field Word works out.
fn holds_computed_result(run: &Run) -> bool {
    run.field
        .as_ref()
        .is_some_and(|field| !field.kind.keeps_result_in_run_text())
}

/// `offset`, or the end of the computed result (PAGE, DATE...) it is inside.
pub(crate) fn past_computed_field_result(runs: &[Run], offset: usize) -> usize {
    let computed = |run: &Run| {
        run.field
            .as_ref()
            .filter(|field| !field.kind.keeps_result_in_run_text())
            .cloned()
    };
    let mut end = 0;
    let mut runs = runs.iter().peekable();
    while let Some(run) = runs.next() {
        let start = end;
        end += run.text.len();
        let Some(field) = computed(run) else {
            continue;
        };
        // The pieces of one result.
        while let Some(piece) = runs.next_if(|next| {
            computed(next).is_some_and(|next| {
                next.source_field_id.is_some() && next.source_field_id == field.source_field_id
            })
        }) {
            end += piece.text.len();
        }
        if start < offset && offset < end {
            return end;
        }
    }
    offset
}

fn run_can_seed_text_style(run: &Run) -> bool {
    !run.text.is_empty() || run.properties.is_some()
}

pub(super) fn template_run_for_edit(runs: &[Run], offset: usize) -> Option<Run> {
    let mut cumulative = 0usize;
    let mut previous: Option<&Run> = None;
    let mut next: Option<&Run> = None;

    for run in runs {
        let len = run.text.len();
        let run_end = cumulative + len;

        if run_can_seed_text_style(run) {
            if offset < run_end {
                return Some(run.clone());
            }
            if offset == cumulative && next.is_none() {
                next = Some(run);
            }
            previous = Some(run);
        }

        cumulative = run_end;
    }

    previous.or(next).cloned()
}

/// The run of the shown text nearest before `offset`, or else after it.
fn shown_template(runs: &[Run], offset: usize, zero_width: &ZeroWidthRuns) -> Option<Run> {
    let mut position = 0;
    let mut before = None;
    for run in runs {
        let from = position;
        position += run.text.len();
        if run.text.is_empty() || zero_width.hides(run) || run_holds_object(run) {
            continue;
        }
        if from >= offset {
            return before.or(Some(run)).cloned();
        }
        before = Some(run);
    }
    before.cloned()
}

/// A neighbour's formatting for a run holding a picture, chart or other
/// drawing inserted beside it, without what belongs to that run alone: its
/// phonetic guide (the drawing is not part of that ruby base), its tracked
/// formatting change (an edit of that run, not of the drawing), and its
/// fit-text span and combined-characters group.
pub(crate) fn drawing_run_properties(source: &RunProperties) -> RunProperties {
    let mut properties = source.clone();
    properties.ruby = None;
    properties.change = None;
    properties.fit_text = None;
    properties.east_asian_layout = None;
    properties
}

pub(crate) fn create_run_from_template(template: Option<&Run>, text: &str) -> Run {
    if let Some(source) = template {
        let mut run = source.clone();
        run.text = text.to_string();
        run.text_controls = None;
        // New text takes its neighbour's formatting, not its phonetic guide:
        // it is not part of that ruby base.
        if let Some(props) = run.properties.as_mut() {
            props.ruby = None;
        }
        run.image = None;
        run.text_box = None;
        run.math = None;
        // A cross-reference is a link only as a field: what is typed beside
        // it does not go where it goes.
        if shows_cross_reference(source) {
            run.hyperlink = None;
        }
        run.field = None;
        run.node_id = None;
        run.text_node_id = None;
        run.revision_node_id = None;
        run.comment_reference_ids.clear();
        run.footnote_reference_ids.clear();
        run.endnote_reference_ids.clear();
        run.has_footnote_ref = false;
        run.has_endnote_ref = false;
        run
    } else {
        Run {
            text: text.to_string(),
            properties: None,
            image: None,
            text_box: None,
            math: None,
            field: None,
            hyperlink: None,
            node_id: None,
            text_node_id: None,
            text_controls: None,
            revision_node_id: None,
            comment_reference_ids: Vec::new(),
            footnote_reference_ids: Vec::new(),
            endnote_reference_ids: Vec::new(),
            note_separator: None,
            has_footnote_ref: false,
            has_endnote_ref: false,
            revision: None,
        }
    }
}

/// Takes `run` out of the link it is in, and the look that this gave it.
fn leave_link(run: &mut Run) {
    if run.hyperlink.take().is_some() {
        if let Some(properties) = run.properties.as_mut() {
            properties.style = None;
        }
    }
}

/// Removes the text in `[start, end)` from `runs`, and returns the index the
/// removed text was at among the runs left, or `None` when `insert` took its
/// place: a replacement that starts in a field's result stays in the field,
/// unless that goes whole.
///
/// The zero-width runs in `zero_width` stay unless the range takes them: a
/// complex field goes, code and result, when the range holds it from its
/// begin through its end, and another zero-width run outside a field when
/// text on both sides of it goes. A field the range only cuts into keeps its
/// code, so that no field is left with a begin and no end.
fn remove_range_from_runs(
    runs: &mut Vec<Run>,
    start: usize,
    end: usize,
    insert: &str,
    zero_width: &ZeroWidthRuns,
) -> Option<usize> {
    if start >= end {
        return Some(runs.len());
    }

    let mut starts = Vec::with_capacity(runs.len());
    let mut cumulative = 0usize;
    for run in runs.iter() {
        starts.push(cumulative);
        cumulative += run.text.len();
    }
    let removed_at = runs
        .iter()
        .zip(&starts)
        .position(|(run, &run_start)| run_start < end && run_start + run.text.len() > start)
        .unwrap_or(runs.len());

    let fields = DeletedFields::new(
        &runs.iter().zip(starts.iter().copied()).collect::<Vec<_>>(),
        start,
        end,
        zero_width,
    );
    // A simple field, which has no code runs to go by, goes with the whole of
    // its result.
    let simple_goes = |own: Option<XmlNodeId>| {
        runs.iter()
            .zip(&starts)
            .filter(|(run, _)| {
                run.field
                    .as_ref()
                    .is_some_and(|field| field.source_field_id == own)
            })
            .all(|(run, &at)| start <= at && at + run.text.len() <= end && !is_picture(run))
    };
    // One in the result of a complex field has only that field's code around.
    let has_code: Vec<bool> = (runs.iter().zip(&fields.inside))
        .map(|(run, &is_inside)| {
            let own = run.field.as_ref().and_then(|field| field.source_field_id);
            is_inside && own.is_none_or(|own| runs.iter().any(|run| run.node_id == Some(own)))
        })
        .collect();
    let takes_insert = runs.get(removed_at).is_some_and(|run| {
        !insert.is_empty()
            && run.revision.is_none()
            && run.field.as_ref().is_some_and(|field| {
                !fields.takes_field_of(removed_at)
                    && (has_code[removed_at] || !simple_goes(field.source_field_id))
            })
    });

    for (run_index, (run, &run_start)) in runs.iter_mut().zip(&starts).enumerate() {
        let len = run.text.len();
        let run_end = run_start + len;

        if end <= run_start || start >= run_end {
            continue;
        }

        let local_start = start.saturating_sub(run_start).min(len);
        let local_end = end.saturating_sub(run_start).min(len);

        let local_start = clamp_to_char_boundary(&run.text, local_start);
        let local_end = clamp_to_char_boundary(&run.text, local_end);
        let insert = if takes_insert && run_index == removed_at {
            insert
        } else {
            ""
        };
        run.replace_text_range(local_start..local_end, insert);
        if run.text.is_empty() && result_is_rewritten(run) && !has_code[run_index] {
            // A simple field has no code runs to go by: it goes with its
            // whole result.
            run.field = None;
        }
    }

    crate::document::leave_empty_result_runs_out(runs);
    promote_emptied_ruby_starts(runs);
    // A result in several formats is several runs of one field. One with no
    // text left would be written with the whole result again.
    let shown: HashSet<XmlNodeId> = runs
        .iter()
        .filter(|run| !run.text.is_empty())
        .filter_map(result_of)
        .collect();
    // This prunes the *whole* run list, not only the edited range: a comment
    // anchor anywhere in the paragraph has to survive an edit somewhere else
    // in it.
    let mut index = 0usize;
    let mut kept_before = 0usize;
    runs.retain(|run| {
        let run_index = index;
        index += 1;
        let rest_shown = run.text.is_empty()
            && !zero_width.keeps(run)
            && result_of(run).is_some_and(|field| shown.contains(&field));
        let keep = if fields.takes_field_of(run_index) || rest_shown {
            run_carries_content_besides_field(run)
        } else {
            run_carries_content(run)
                || (zero_width.keeps(run) && fields.keeps_zero_width(run_index, starts[run_index]))
        };
        // So is the text that its first run has before the range.
        let starts_before =
            run_index < removed_at || run_index == removed_at && starts[run_index] < start;
        if keep && starts_before {
            kept_before += 1;
        }
        keep
    });
    (!takes_insert).then_some(kept_before)
}

/// The field `run` holds a result, or a part of one, of.
fn result_of(run: &Run) -> Option<XmlNodeId> {
    run.field.as_ref()?.source_field_id
}

/// What deleting `[start, end)` does to the complex fields among runs given
/// with the offsets they start at: the fields the range holds from their
/// begin through their end, which go code and result, and the zero-width runs
/// that stay.
///
/// The runs may come from several paragraphs, at offsets that count each
/// paragraph mark between them, so that a selection joining paragraphs
/// follows the rule a deletion inside one does. A field whose begin or end is
/// not among them (a TOC running on past them) is never held whole.
pub(crate) struct DeletedFields {
    start: usize,
    end: usize,
    /// Runs of a field the range holds whole, from its begin through its end.
    removed: Vec<bool>,
    /// Zero-width runs inside a field, or holding a `w:fldChar` of one.
    inside: Vec<bool>,
}

impl DeletedFields {
    pub(crate) fn new(
        runs: &[(&Run, usize)],
        start: usize,
        end: usize,
        zero_width: &ZeroWidthRuns,
    ) -> Self {
        // A begin is in the range when text after it goes, and an end when
        // text before it goes, so an empty field right at either edge stays.
        let mut removed = vec![false; runs.len()];
        let mut inside = vec![false; runs.len()];
        let mut open_fields: Vec<(usize, usize)> = Vec::new();
        for (index, &(run, position)) in runs.iter().enumerate() {
            let Some(chars) = zero_width.field_chars(run) else {
                // The result of a field the model computes is a run with no
                // text, between that field's code runs.
                inside[index] = !open_fields.is_empty();
                continue;
            };
            inside[index] = !open_fields.is_empty() || chars != FieldChars::default();
            for _ in 0..chars.closes {
                if let Some((begin, begin_position)) = open_fields.pop() {
                    // The range leaves a result that is hidden or deleted
                    // already, and its code with it.
                    let mut result = (runs[begin..=index].iter())
                        .filter(|(run, _)| zero_width.field_chars(run).is_none())
                        .peekable();
                    let stays =
                        result.peek().is_some() && result.all(|(run, _)| zero_width.protects(run));
                    // A picture the range held was deleted before its text.
                    let leaves_picture = runs[begin..index].iter().any(|(run, _)| is_picture(run));
                    if start <= begin_position
                        && begin_position < end
                        && start < position
                        && position <= end
                        && !stays
                        && !leaves_picture
                    {
                        removed[begin..=index].fill(true);
                    }
                }
            }
            open_fields.extend(std::iter::repeat_n((index, position), chars.opens));
        }
        Self {
            start,
            end,
            removed,
            inside,
        }
    }

    /// Whether run `index` belongs to a field the range holds whole.
    pub(crate) fn takes_field_of(&self, index: usize) -> bool {
        self.removed[index]
    }

    /// Whether zero-width run `index`, at `position`, stays: its field is not
    /// held whole, and it is part of a field or not strictly inside the range.
    pub(crate) fn keeps_zero_width(&self, index: usize, position: usize) -> bool {
        !self.removed[index]
            && (self.inside[index] || position <= self.start || position >= self.end)
    }
}

fn ruby_of(run: &Run) -> Option<&RubyAnnotation> {
    run.properties.as_ref()?.ruby.as_deref()
}

/// For each run, the index of the run that starts the ruby base it belongs
/// to. A zero-width run (a comment reference) inside a base does not end it.
fn ruby_bases(runs: &[Run]) -> Vec<Option<usize>> {
    let mut current = None;
    runs.iter()
        .enumerate()
        .map(|(index, run)| match ruby_of(run) {
            Some(ruby) => {
                if !ruby.continuation || current.is_none() {
                    current = Some(index);
                }
                current
            }
            None => {
                if !run.text.is_empty() {
                    current = None;
                }
                None
            }
        })
        .collect()
}

/// The ruby base of the character before `offset` (`before`) or at it.
fn ruby_base_at(
    runs: &[Run],
    bases: &[Option<usize>],
    offset: usize,
    before: bool,
) -> Option<usize> {
    let mut position = 0usize;
    for (run, base) in runs.iter().zip(bases) {
        let end = position + run.text.len();
        let covers = if before {
            position < offset && offset <= end
        } else {
            position <= offset && offset < end
        };
        if covers {
            return *base;
        }
        position = end;
    }
    None
}

/// Whether text inserted over a range from `start` belongs to a ruby base: the
/// character before `start` and the one at it (the first one replaced, or the
/// one after a caret) are in the same base. Text typed or pasted at either
/// edge of a base stays outside it, so typing after a word with furigana does
/// not stretch the guide over the new text.
fn insertion_joins_ruby_base(runs: &[Run], start: usize) -> bool {
    let bases = ruby_bases(runs);
    let before = ruby_base_at(runs, &bases, start, true);
    before.is_some() && before == ruby_base_at(runs, &bases, start, false)
}

/// Inserts `insert` as a run of its own when [`insert_into_runs`] would add it
/// to a ruby base it does not belong to. The new run takes that base run's
/// formatting, as typed text takes its neighbour's, but not the guide.
fn insert_beside_ruby_base(
    runs: &mut Vec<Run>,
    position: usize,
    insert: &str,
    zero_width: &ZeroWidthRuns,
) -> bool {
    let target = match insertion_point(runs, position, zero_width) {
        Some(InsertionPoint::Run { index, .. }) => index,
        // `insert_into_runs` already gives this text a run of its own.
        Some(InsertionPoint::BeforeField { .. } | InsertionPoint::AfterField { .. }) => {
            return false
        }
        None => match runs.len().checked_sub(1) {
            Some(last) => last,
            None => return false,
        },
    };
    if ruby_of(&runs[target]).is_none() {
        return false;
    }
    let inserted = create_run_from_template(Some(&runs[target]), insert);
    let tail = split_runs_at_preserving_source(runs, position, zero_width);
    runs.push(inserted);
    runs.extend(tail);
    true
}

/// Makes a run that continues a ruby base start it when nothing before it in
/// the paragraph is part of that base: a split moved it into a new paragraph
/// or joined it after other text. Without this its guide would not be drawn.
pub(crate) fn normalize_ruby_bases(runs: &mut [Run]) {
    let mut in_base = false;
    for run in runs.iter_mut() {
        let has_text = !run.text.is_empty();
        match run
            .properties
            .as_mut()
            .and_then(|props| props.ruby.as_mut())
        {
            Some(ruby) => {
                if !in_base {
                    ruby.continuation = false;
                }
                in_base = true;
            }
            None => {
                if has_text {
                    in_base = false;
                }
            }
        }
    }
}

/// When an edit empties the run that starts a ruby base, the next run of that
/// base starts it instead, so the guide survives over the remaining text.
fn promote_emptied_ruby_starts(runs: &mut [Run]) {
    let mut promote = false;
    for run in runs.iter_mut() {
        let emptied = !run_carries_content(run);
        match run
            .properties
            .as_mut()
            .and_then(|props| props.ruby.as_mut())
        {
            Some(ruby) if !ruby.continuation => promote = emptied,
            Some(ruby) => {
                if promote && !emptied {
                    ruby.continuation = false;
                    promote = false;
                }
            }
            None => {
                if !emptied {
                    promote = false;
                }
            }
        }
    }
}

/// Where [`insert_into_runs`] puts text inserted at a paragraph offset.
enum InsertionPoint {
    /// Into the run at `index`, which starts at offset `start`.
    Run { index: usize, start: usize },
    /// Into a run of its own at `index`, where the marker runs of a field
    /// with a computed or hidden result start.
    BeforeField { index: usize },
    /// Into a run of its own after the field whose computed result run
    /// `index` ends.
    AfterField { index: usize },
}

/// `behind`, a place right behind a field, or past the ends of the fields
/// around it when they show nothing more there: the next update of one of
/// those would take away what is put in front of its end.
fn behind_fields_that_end(runs: &[Run], mut behind: usize, zero_width: &ZeroWidthRuns) -> usize {
    let mut open = 0;
    for (at, run) in runs.iter().enumerate().skip(behind) {
        if !run.text.is_empty() || is_picture(run) {
            break;
        }
        let chars = zero_width.field_chars(run).unwrap_or_default();
        if chars.closes > open && chars.opens == 0 {
            behind = at + 1;
        }
        open = open.saturating_sub(chars.closes) + chars.opens;
    }
    behind
}

/// Where a run goes behind the whole field that `runs[index]` is a piece of
/// the result of: past the pieces after it that hold no text, and the field's
/// end. `None` when more of the result's text follows.
fn behind_field(runs: &[Run], index: usize, zero_width: &ZeroWidthRuns) -> Option<usize> {
    let own = runs[index].field.as_ref()?.source_field_id;
    let mut behind = index + 1;
    for (at, run) in runs.iter().enumerate().skip(index + 1) {
        let continues =
            own.is_some() && (run.field.as_ref()).is_some_and(|field| field.source_field_id == own);
        if !run.text.is_empty() || is_picture(run) {
            return (!continues).then_some(behind);
        }
        if zero_width.closes_field(run) {
            return Some(behind_fields_that_end(runs, at + 1, zero_width));
        }
        let opens = (zero_width.field_chars(run)).is_some_and(|chars| chars.opens > 0);
        // Another field without text opens first or stands apart, unless the
        // field ends behind it: an emptied piece of a result split and joined
        // again names the field otherwise.
        if opens {
            break;
        }
        if continues {
            behind = at + 1;
        }
    }
    Some(behind)
}

/// `None` means past every run.
fn insertion_point(
    runs: &[Run],
    position: usize,
    zero_width: &ZeroWidthRuns,
) -> Option<InsertionPoint> {
    let mut cumulative = 0usize;
    // First zero-width run at the caret. A field's fldChar/instrText marker
    // runs start here, ahead of the run that carries its result.
    let mut zero_width_start = None;
    for (index, run) in runs.iter().enumerate() {
        let len = run.text.len();
        let run_end = cumulative + len;

        // A computed field inserted here holds its result as the run's text.
        // Typed at its end, the text joined that result and was lost on save,
        // where only the field is written: it goes after the field instead,
        // where Word puts it. Not between two pieces of one field's result.
        if position == run_end
            && len > 0
            && result_is_rewritten(run)
            && behind_field(runs, index, zero_width).is_some()
        {
            return Some(InsertionPoint::AfterField { index });
        }
        // Right before a computed result, text goes ahead of the field, code
        // and all, for the same reason. So does text in front of a link that
        // opens the paragraph: it is no part of the link.
        if position == cumulative
            && len > 0
            && (result_is_rewritten(run) || run.hyperlink.is_some())
        {
            return Some(InsertionPoint::BeforeField {
                index: zero_width_start.unwrap_or(index),
            });
        }
        if position < run_end || (position == run_end && len > 0) {
            return Some(InsertionPoint::Run {
                index,
                start: cumulative,
            });
        }

        // Deleting all text can leave an empty text run at the old text's
        // position among note references and other structural runs. Reuse it
        // so the next keystroke stays on the same side of those objects.
        if position == cumulative && len == 0 && !run_carries_content(run) && !zero_width.keeps(run)
        {
            return Some(InsertionPoint::Run {
                index,
                start: cumulative,
            });
        }

        // Text typed beside a field whose result no run holds (PAGE, DATE,
        // SET, or one never updated) becomes its own run ahead of the field,
        // its code and all, where Word puts the caret: in the result, Word
        // would lose it the next time the field is updated.
        // A note's own number stays in front of its text.
        if position == cumulative && len == 0 && !is_note_own_number(run) {
            let field_start = *zero_width_start.get_or_insert(index);
            if run.field.is_some() {
                return Some(InsertionPoint::BeforeField { index: field_start });
            }
        }

        cumulative = run_end;
    }
    None
}

fn insert_into_runs(
    runs: &mut Vec<Run>,
    position: usize,
    insert: &str,
    template: Option<&Run>,
    zero_width: &ZeroWidthRuns,
) {
    if insert.is_empty() {
        return;
    }

    if let Some(point) = insertion_point(runs, position, zero_width) {
        let (index, run_start) = match point {
            InsertionPoint::Run { index, start } => (index, start),
            InsertionPoint::BeforeField { index } => {
                // What replaces a link's first letters is still the link's.
                let link = template.and_then(|own| own.hyperlink.as_ref());
                if let Some(at) = (link.is_some())
                    .then(|| runs[index..].iter().position(|run| !run.text.is_empty()))
                    .flatten()
                {
                    let run = &mut runs[index + at];
                    if run.hyperlink.as_ref() == link && !result_is_rewritten(run) {
                        run.replace_text_range(0..0, insert);
                        return;
                    }
                }
                runs.insert(index, create_run_from_template(template, insert));
                return;
            }
            InsertionPoint::AfterField { index } => {
                let after = behind_field(runs, index, zero_width).unwrap_or(index + 1);
                let template = runs[..=index]
                    .iter()
                    .rev()
                    .find(|run| run.field.is_none() && !run.text.is_empty())
                    .or(template)
                    .cloned();
                runs.insert(after, create_run_from_template(template.as_ref(), insert));
                return;
            }
        };
        // A mark of the author's own is the text of its reference's run.
        if is_note_mark(&runs[index]) && position == run_start + runs[index].text.len() {
            let (before, after) = runs.split_at(index);
            let run = run_after_mark(
                &runs[index],
                before,
                &after[1..],
                insert,
                &zero_width.hidden_text,
            );
            runs.insert(index + 1, run);
            return;
        }
        let run = &mut runs[index];
        let local = clamp_to_char_boundary(&run.text, position.saturating_sub(run_start));
        run.replace_text_range(local..local, insert);
        return;
    }

    // Text typed into a run kept for its `w:fldChar` or `w:instrText` would
    // be written into the field's code.
    if let Some(index) = runs
        .iter()
        .rposition(|run| !zero_width.protects_field_code(run))
    {
        if run_holds_object(&runs[index]) {
            // Typed into a note reference's or a text box's run, the text
            // shared it with the object, and the next edit that split the
            // run copied the object into both halves. It takes a run of
            // its own after it instead.
            let run = if is_note_mark(&runs[index]) {
                run_after_mark(
                    &runs[index],
                    &runs[..index],
                    &[],
                    insert,
                    &zero_width.hidden_text,
                )
            } else {
                create_run_from_template(Some(&runs[index]), insert)
            };
            runs.insert(index + 1, run);
        } else {
            append_text(&mut runs[index], insert);
        }
    } else {
        let run = create_run_from_template(runs.last(), insert);
        runs.push(run);
    }
}

/// Types `insert` at model offset `position` behind the note references
/// and the fields with no text of their own that sit there: the caret Word
/// shows after a reference mark ("abc¹|def") or a page number ("Page 1|") is
/// at the same model offset as the one in front of it, and text typed there
/// belongs after them. The new run is formatted like the text before them, as
/// in Word. `zero_width` says how many of them
/// ([`ZeroWidthRuns::keeping_before_split`]). Returns whether something was
/// found to type behind.
pub(crate) fn insert_after_note_references(
    runs: &mut Vec<Run>,
    position: usize,
    insert: &str,
    zero_width: &ZeroWidthRuns,
) -> bool {
    if insert.is_empty() {
        return false;
    }
    let tail = split_runs_at_preserving_source(runs, position, zero_width);
    let text = |run: &Run| !run.text.is_empty();
    let shown = runs.iter().rposition(text).map_or(0, |last| last + 1);
    let (before, objects) = runs.split_at(shown);
    if objects.is_empty() {
        runs.extend(tail);
        return false;
    }
    let mut run = match objects.iter().rfind(|run| is_note_mark(run)) {
        Some(mark) => run_after_mark(mark, before, &tail, insert, &zero_width.hidden_text),
        None => {
            let template = before.last().or_else(|| tail.iter().find(|run| text(run)));
            create_run_from_template(template, insert)
        }
    };
    zero_width.show_if_hidden(&mut run);
    run.revision = None;
    runs.push(run);
    runs.extend(tail);
    normalize_break_runs(runs);
    true
}

/// Types `insert` at `at`, behind the text of a replaced selection that stays
/// as deleted, and formatted like `selected`, the first run of the selection.
/// `zero_width` counts the marks, objects and fields at `at` that were selected
/// too ([`ZeroWidthRuns::keeping_before_split`]).
pub(crate) fn insert_behind_deleted(
    runs: &mut Vec<Run>,
    at: usize,
    insert: &str,
    selected: Option<&Run>,
    zero_width: &ZeroWidthRuns,
) {
    let Some(selected) = selected.filter(|_| !insert.is_empty()) else {
        let is_behind = zero_width.kept_before_split > 0
            && insert_after_note_references(runs, at, insert, zero_width);
        if !is_behind {
            apply_text_edit(runs, at, at, insert, zero_width);
        }
        return;
    };
    let tail = split_runs_at_preserving_source(runs, at, zero_width);
    let before = runs.iter().rev().find(|run| !run.text.is_empty());
    // A mark, an object or a field that was not selected stays behind it.
    let field = before.and_then(|run| run.field.as_ref()?.source_field_id);
    let beside = runs
        .iter()
        .rev()
        .take_while(|run| {
            zero_width.kept_before_split == 0
                && run.text.is_empty()
                && run_carries_content(run)
                && run
                    .revision
                    .as_ref()
                    .is_none_or(|mark| mark.kind != RevisionKind::Deleted)
                && run
                    .field
                    .as_ref()
                    .is_none_or(|own| field.is_none() || own.source_field_id != field)
        })
        .count();
    let mut run = create_run_from_template(Some(selected), insert);
    zero_width.show_if_hidden(&mut run);
    run.revision = None;
    run.set_source_alternate(before.and_then(Run::source_alternate));
    // Between two characters of a field's result it is in the result.
    let behind = tail.first().and_then(|run| run.field.as_ref());
    run.field = behind
        .filter(|own| field.is_some() && own.source_field_id == field)
        .cloned();
    if before.is_none_or(|before| before.hyperlink != run.hyperlink) {
        run.hyperlink = None;
    }
    runs.insert(runs.len() - beside, run);
    runs.extend(tail);
    normalize_break_runs(runs);
}

/// The run of the first character behind `offset` in `runs`.
pub(crate) fn run_at(runs: &[Run], offset: usize) -> Option<&Run> {
    let mut end = 0;
    runs.iter().find(|run| {
        end += run.text.len();
        offset < end
    })
}

/// Replaces the text at `start..end` of a selection that begins behind marks
/// of notes, objects or fields at `start`, which `zero_width` counts
/// ([`ZeroWidthRuns::keeping_before_split`]): `insert` goes behind them too.
pub(crate) fn replace_behind_kept(
    runs: &mut Vec<Run>,
    start: usize,
    end: usize,
    insert: &str,
    zero_width: &ZeroWidthRuns,
) {
    let mut tail = split_runs_at_preserving_source(runs, start, zero_width);
    let mut run = create_run_from_template(run_at(&tail, 0), insert);
    zero_width.show_if_hidden(&mut run);
    run.revision = None;
    apply_text_edit(
        &mut tail,
        0,
        end - start,
        "",
        &zero_width.clone().keeping_before_split(0),
    );
    runs.push(run);
    runs.extend(tail);
    normalize_break_runs(runs);
}

/// Types `insert` at model offset `position` behind the first `objects`
/// inline pictures and text boxes that sit there: the caret Word shows after
/// a picture ("AB🖼|CD") is at the same model offset as the one in front of
/// it, and text typed there belongs after it. The new run is formatted like
/// the text before the caret. Returns whether that many objects were found.
pub(crate) fn insert_after_inline_objects(
    runs: &mut Vec<Run>,
    position: usize,
    objects: usize,
    equations_are_objects: bool,
    insert: &str,
    zero_width: &ZeroWidthRuns,
) -> bool {
    if insert.is_empty() || objects == 0 {
        return false;
    }
    let original = runs.clone();
    let template = runs
        .iter()
        .rev()
        .find(|run| !run.text.is_empty() && !run_holds_object(run))
        .cloned();
    let mut tail = split_runs_at_preserving_source(runs, position, zero_width);
    let mut seen = 0;
    let mut behind = None;
    for (index, run) in tail.iter().enumerate() {
        if !run.text.is_empty() {
            break;
        }
        if crate::word_document::WordDocument::is_inline_object_run(run)
            || (equations_are_objects
                && crate::word_document::WordDocument::is_inline_math_run(run))
        {
            seen += 1;
            if seen == objects {
                behind = Some(index + 1);
                break;
            }
        }
    }
    let Some(behind) = behind else {
        *runs = original;
        return false;
    };
    let template = template.or_else(|| {
        tail.iter()
            .find(|run| !run.text.is_empty() && !run_holds_object(run))
            .cloned()
    });
    // Behind a field's last picture is behind the field, not in its result.
    let behind = behind_field(&tail, behind - 1, zero_width).unwrap_or(behind);
    runs.extend(tail.drain(..behind));
    let mut run = create_run_from_template(template.as_ref(), insert);
    zero_width.show_if_hidden(&mut run);
    run.revision = None;
    runs.push(run);
    runs.extend(tail);
    normalize_break_runs(runs);
    true
}

/// Types `insert` at the end of `runs`, behind the objects and fields without
/// text of their own that end them and share the model offset there. The new
/// run is formatted as [`insert_after_note_references`] does.
pub(crate) fn insert_at_end(runs: &mut Vec<Run>, insert: &str, zero_width: &ZeroWidthRuns) {
    if insert.is_empty() {
        return;
    }
    let text = |run: &Run| !run.text.is_empty();
    let last_text = runs.iter().rposition(text);
    let behind = runs
        .iter()
        .rposition(|run| run.text.is_empty() && (run_holds_object(run) || run.field.is_some()))
        .filter(|&object| last_text.is_none_or(|text| text < object));
    let Some(object) = behind else {
        let end = runs.iter().map(|run| run.text.len()).sum();
        apply_text_edit(runs, end, end, insert, zero_width);
        return;
    };
    let mut run = if is_note_mark(&runs[object]) {
        run_after_mark(
            &runs[object],
            &runs[..object],
            &[],
            insert,
            &zero_width.hidden_text,
        )
    } else {
        let template = runs.iter().rfind(|run| text(run) && !run_holds_object(run));
        create_run_from_template(template, insert)
    };
    zero_width.show_if_hidden(&mut run);
    run.revision = None;
    // Past the code that closes the field too, or the text is its result.
    let code = runs[object + 1..].iter();
    let behind = object + 1 + code.take_while(|run| zero_width.keeps(run)).count();
    runs.insert(behind, run);
    normalize_break_runs(runs);
}

/// Types `insert` at the start of a paragraph in front of the inline picture,
/// text box or note reference that opens it. The text after it shares the caret's
/// model offset, and a plain edit would type into that. The new run is
/// formatted like that text. Returns whether an object opens the paragraph.
pub(crate) fn insert_before_leading_inline_object(
    runs: &mut Vec<Run>,
    equations_are_objects: bool,
    insert: &str,
    zero_width: &ZeroWidthRuns,
) -> bool {
    if insert.is_empty() {
        return false;
    }
    let is_object = |run: &Run| {
        crate::word_document::WordDocument::is_inline_object_run(run)
            || (equations_are_objects
                && crate::word_document::WordDocument::is_inline_math_run(run))
            || !run.footnote_reference_ids.is_empty()
            || !run.endnote_reference_ids.is_empty()
    };
    let Some(object) = runs.iter().position(|run| {
        is_object(run)
            || !run.text.is_empty()
            || run.field.is_some()
            || run_holds_object(run)
            || zero_width.keeps(run)
    }) else {
        return false;
    };
    if !is_object(&runs[object]) || !runs[object].text.is_empty() {
        return false;
    }
    let template = runs
        .iter()
        .find(|run| !run.text.is_empty() && !run_holds_object(run))
        .cloned();
    let mut run = create_run_from_template(template.as_ref(), insert);
    zero_width.show_if_hidden(&mut run);
    run.revision = None;
    runs.insert(object, run);
    normalize_break_runs(runs);
    true
}

/// Whether `run` is the mark of a footnote or endnote, in the text or in
/// front of the note itself.
pub(crate) fn is_note_mark(run: &Run) -> bool {
    run.has_footnote_ref
        || run.has_endnote_ref
        || !run.footnote_reference_ids.is_empty()
        || !run.endnote_reference_ids.is_empty()
}

/// Text typed behind the note mark `mark`. The mark's raised style belongs to
/// the mark: the text goes on with the formatting of the text before it, or of
/// the text after it where the mark is the first thing in the paragraph.
///
/// Hidden and deleted text is passed over, also in a view that shows it: what
/// is typed behind the mark is not part of it. With no other text there, the
/// new text has its formatting but is neither hidden nor raised.
pub(crate) fn run_after_mark(
    mark: &Run,
    before: &[Run],
    after: &[Run],
    insert: &str,
    hidden_text: &HiddenText,
) -> Run {
    let text = |run: &&Run| !run.text.is_empty() && !run_holds_object(run);
    let stays = |run: &&Run| {
        text(run)
            && !run.revision.as_ref().is_some_and(|mark| mark.is_deletion())
            && !hidden_text.formats_hidden(run)
    };
    let beside = |wanted: &dyn Fn(&&Run) -> bool| {
        (before.iter().rfind(|run| wanted(run))).or_else(|| after.iter().find(|run| wanted(run)))
    };
    let staying = beside(&stays);
    let mut run = create_run_from_template(staying.or_else(|| beside(&text)), insert);
    if staying.is_none() {
        if let Some(properties) = run.properties.as_mut() {
            properties.baseline = None;
        }
        hidden_text.show(&mut run);
    }
    run.revision = None;
    run.hyperlink = mark.hyperlink.clone();
    run
}

/// Whether `run` holds an object that is not text: a text box, an image,
/// an equation, a comment/note reference or a note's own number.
fn run_holds_object(run: &Run) -> bool {
    run.text_box.is_some()
        || run.image.is_some()
        || run.math.is_some()
        || !run.comment_reference_ids.is_empty()
        || !run.footnote_reference_ids.is_empty()
        || !run.endnote_reference_ids.is_empty()
        || run.has_footnote_ref
        || run.has_endnote_ref
}

/// Whether `run` places a text box, references a note or is a note's own
/// number.
fn places_a_story(run: &Run) -> bool {
    run.text_box.is_some() || is_note_mark(run)
}

/// Drops the value worked out for a field whose result `start..end` reaches
/// into: it covers all of the field's runs, and none of them is the whole.
pub(super) fn forget_worked_out_results(runs: &mut [Run], start: usize, end: usize) {
    let mut from = 0;
    let mut at = 0;
    while from < runs.len() {
        let result = 1 + runs[from + 1..]
            .iter()
            .take_while(|run| run.field.as_ref().is_some_and(|field| field.continues))
            .count();
        let result = &mut runs[from..from + result];
        from += result.len();
        let to = at + result.iter().map(|run| run.text.len()).sum::<usize>();
        if start < to && end > at && !(start == end && start == at) {
            result.iter_mut().for_each(Run::forget_worked_out_result);
        }
        at = to;
    }
}

/// Applies a text edit to the provided run sequence without discarding style
/// or breaking existing run boundaries more than necessary.
#[cfg_attr(feature = "otel", tracing::instrument(skip_all, fields(start, end, insert_len = insert.len())))]
pub fn apply_text_edit(
    runs: &mut Vec<Run>,
    start: usize,
    end: usize,
    insert: &str,
    zero_width: &ZeroWidthRuns,
) {
    let mut start = start;
    let mut end = end;
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    forget_worked_out_results(runs, start, end);

    // A caret in a tracked change must create ordinary text outside that
    // revision. Editing the deleted run directly writes into <w:delText>, so
    // the user's new characters disappear when Word shows final markup; and
    // text typed into an insertion would become part of somebody else's
    // change. With tracking on, the caller marks the new run as an insertion
    // of its own.
    if start == end && !insert.is_empty() {
        let mut cumulative = 0usize;
        let mut protected_template = None;
        for run in runs.iter() {
            let len = run.text.len();
            let run_end = cumulative + len;
            if start < run_end || (start == run_end && len > 0) {
                if run.revision.is_some() || zero_width.hides(run) {
                    protected_template = Some(run.clone());
                }
                break;
            }
            cumulative = run_end;
        }
        if let Some(mut template) = protected_template {
            // Text typed beside hidden text is not hidden itself: it reads
            // on from the nearest text that shows.
            if zero_width.hides(&template) {
                template = shown_template(runs, start, zero_width).unwrap_or(template);
                zero_width.hidden_text.show(&mut template);
            }
            let template = &template;
            let mut inserted = create_run_from_template(Some(template), insert);
            inserted.set_source_alternate(template.source_alternate());
            inserted.revision = None;
            let mut tail = split_runs_at_preserving_source(runs, start, zero_width);
            // Between two characters of a field's result it is in the result.
            let field_of = |run: Option<&Run>| run?.field.as_ref()?.source_field_id;
            if field_of(tail.first()).is_some_and(|id| field_of(runs.last()) == Some(id)) {
                inserted.field = template.field.clone();
            }
            // At a paragraph's start, typing goes after the text boxes and
            // note references there, as it does without a revision around.
            if start == 0 {
                let leading = tail
                    .iter()
                    .take_while(|run| run.text.is_empty() && places_a_story(run))
                    .count();
                runs.extend(tail.drain(..leading));
            }
            runs.push(inserted);
            runs.extend(tail);
            normalize_break_runs(runs);
            return;
        }
    }

    if start < end && !insert.is_empty() && replace_inside_run(runs, start, end, insert) {
        unmark_range(runs, start, start + insert.len(), zero_width);
        normalize_break_runs(runs);
        return;
    }

    let inserts_into_existing_text = start == end
        && !insert.is_empty()
        && matches!(
            insertion_point(runs, start, zero_width),
            Some(InsertionPoint::Run { index, .. }) if !runs[index].text.is_empty()
        );
    // Caret insertion into existing text retains its run's formatting. Other
    // paths may need a template saved before the selected runs are removed.
    let template = if inserts_into_existing_text {
        None
    } else {
        template_run_for_edit(runs, start).map(|mut template| {
            if zero_width.hides(&template) {
                template = shown_template(runs, start, zero_width).unwrap_or(template);
                zero_width.hidden_text.show(&mut template);
            }
            template
        })
    };
    // A link goes with the last of its text: kept for what is typed next, its
    // address would stay in the file, on nothing. Text typed in front of a
    // link has no part in it either.
    let leaves_link = insert.is_empty()
        || start == end
            && matches!(
                insertion_point(runs, start, zero_width),
                Some(InsertionPoint::BeforeField { .. })
            );
    let template = template.map(|mut run| {
        if leaves_link {
            leave_link(&mut run);
        }
        run
    });
    let outside_ruby_base = !insert.is_empty()
        && runs.iter().any(|run| ruby_of(run).is_some())
        && !insertion_joins_ruby_base(runs, start);

    let Some(removed_at) = remove_range_from_runs(runs, start, end, insert, zero_width) else {
        normalize_break_runs(runs);
        return;
    };
    // The text left before it is on the far side of a field or a note
    // reference, or what follows it on the far side of an object: the
    // replacement goes where the selected text was.
    let behind_other_content = removed_at.checked_sub(1).is_some_and(|before| {
        let run = &runs[before];
        run.text.is_empty() && (run_carries_content(run) || zero_width.keeps(run))
    });
    // Text left behind the cut in the same run is between the two.
    let left: usize = (runs[..removed_at].iter()).map(|run| run.text.len()).sum();
    let before_object = left == start
        && (runs.get(removed_at)).is_some_and(|run| {
            is_picture(run) || run.text.is_empty() && (places_a_story(run) || run.math.is_some())
        });
    if start < end && !insert.is_empty() && (behind_other_content || before_object) {
        let mut replacement = create_run_from_template(template.as_ref(), insert);
        replacement.set_source_alternate(template.as_ref().and_then(Run::source_alternate));
        replacement.revision = None;
        runs.insert(removed_at, replacement);
        normalize_break_runs(runs);
        return;
    }
    // A replacement takes the selected text's formatting. Inserting through
    // the caret path instead joins the run on the left at a run boundary,
    // silently changing (for example) italic replacement text to bold.
    let replacement_needs_own_style = start < end
        && !insert.is_empty()
        && match (template.as_ref(), insertion_point(runs, start, zero_width)) {
            (Some(selected), Some(InsertionPoint::Run { index, .. })) => {
                // A run that is hidden would hide the text in the saved file.
                zero_width.hides(&runs[index])
                    || ruby_of(selected).is_none()
                        && (selected.properties != runs[index].properties
                            || selected.hyperlink != runs[index].hyperlink
                            || (selected.source_alternate().is_some()
                                && selected.source_alternate() != runs[index].source_alternate()))
            }
            _ => false,
        };
    // What stood on either side of the replaced text stays on that side of
    // what replaces it.
    let passes_an_object = || match insertion_point(runs, start, zero_width) {
        Some(InsertionPoint::Run { index, .. }) if index < removed_at => runs
            .get(index..removed_at)
            .is_some_and(|passed| passed.iter().skip(1).any(run_carries_content)),
        Some(InsertionPoint::Run { index, .. }) => {
            runs.get(removed_at..index).is_some_and(|passed| {
                passed
                    .iter()
                    .any(|run| run.field.is_none() && run_carries_content(run))
            })
        }
        Some(InsertionPoint::BeforeField { index }) => index < removed_at,
        Some(InsertionPoint::AfterField { .. }) => false,
        None => runs
            .get(removed_at..)
            .is_some_and(|behind| behind.iter().any(run_carries_content)),
    };
    if start < end
        && !insert.is_empty()
        && runs[..removed_at.min(runs.len())]
            .iter()
            .map(|run| run.text.len())
            .sum::<usize>()
            == start
        && (replacement_needs_own_style || passes_an_object())
    {
        let mut replacement = create_run_from_template(template.as_ref(), insert);
        replacement.set_source_alternate(template.as_ref().and_then(Run::source_alternate));
        replacement.revision = None;
        runs.insert(removed_at.min(runs.len()), replacement);
        normalize_break_runs(runs);
        return;
    }
    if replacement_needs_own_style {
        let mut tail = split_runs_at_preserving_source(runs, start, zero_width);
        if start == 0 {
            let leading = tail
                .iter()
                .take_while(|run| run.text.is_empty() && places_a_story(run))
                .count();
            runs.extend(tail.drain(..leading));
        }
        let mut replacement = create_run_from_template(template.as_ref(), insert);
        replacement.set_source_alternate(template.as_ref().and_then(Run::source_alternate));
        replacement.revision = None;
        runs.push(replacement);
        runs.extend(tail);
        normalize_break_runs(runs);
        return;
    }
    // With no run left but the zero-width ones kept for their XML, the text
    // goes where the removed text was among them, as a run of its own.
    let only_zero_width = |runs: &[Run]| runs.iter().all(|run| zero_width.keeps(run));
    let only_field_code = |runs: &[Run]| {
        runs.iter().all(|run| zero_width.protects_field_code(run))
            && insertion_point(runs, start, zero_width).is_none()
    };
    if (start < end && only_zero_width(runs)) || only_field_code(runs) {
        if let Some(template_run) = template.as_ref() {
            let mut replacement = create_run_from_template(Some(template_run), insert);
            replacement.set_source_alternate(template_run.source_alternate());
            runs.insert(removed_at.min(runs.len()), replacement);
        } else {
            insert_into_runs(runs, start, insert, None, zero_width);
        }
    } else if !(outside_ruby_base && insert_beside_ruby_base(runs, start, insert, zero_width)) {
        insert_into_runs(runs, start, insert, template.as_ref(), zero_width);
    }

    if only_zero_width(runs) {
        if let Some(template_run) = template.as_ref() {
            let carrier = create_run_from_template(Some(template_run), "");
            runs.insert(removed_at.min(runs.len()), carrier);
        }
    }

    // Typed text is never part of somebody's tracked change, whichever run
    // took it (an insertion emptied by a deletion, say); with tracking on,
    // the caller marks it as an insertion of its own. Nor is it hidden, where
    // the run was left empty by a paragraph cut before hidden text.
    if !insert.is_empty() {
        unmark_range(runs, start, start + insert.len(), zero_width);
    }

    normalize_break_runs(runs);
}

/// Replaces `start..end` when text of the same run stays on both sides of it
/// and every run is plain text: the new text then belongs to that run, and no
/// run has to be copied, dropped or compared. Returns whether it did.
fn replace_inside_run(runs: &mut [Run], start: usize, end: usize, insert: &str) -> bool {
    if runs
        .iter()
        .any(|run| run.text.is_empty() || run.field.is_some() || ruby_of(run).is_some())
    {
        return false;
    }
    let mut run_start = 0;
    for run in runs {
        let run_end = run_start + run.text.len();
        if start < run_end {
            if start == run_start || end >= run_end || !run_can_seed_text_style(run) {
                return false;
            }
            let from = clamp_to_char_boundary(&run.text, start - run_start);
            let to = clamp_to_char_boundary(&run.text, end - run_start);
            run.replace_text_range(from..to, "");
            run.replace_text_range(from..from, insert);
            return true;
        }
        run_start = run_end;
    }
    false
}

/// Takes the revision and the hidden-text formatting off the text in
/// `start..end`, cutting runs there.
fn unmark_range(runs: &mut Vec<Run>, start: usize, end: usize, zero_width: &ZeroWidthRuns) {
    let mut offset = 0;
    let marked = runs.iter().any(|run| {
        let (from, to) = (offset, offset + run.text.len());
        offset = to;
        (run.revision.is_some() || zero_width.hides(run)) && from < end && start < to
    });
    if !marked {
        return;
    }
    let tail = split_runs_at_preserving_source(runs, end, zero_width);
    let mut middle = split_runs_at_preserving_source(runs, start, zero_width);
    for run in middle.iter_mut().filter(|run| !run.text.is_empty()) {
        run.revision = None;
        run.revision_node_id = None;
        zero_width.show_if_hidden(run);
    }
    runs.extend(middle);
    runs.extend(tail);
}

/// A paragraph's comment anchors, which hold offsets into its text and move
/// with every edit (see [`rebase_comment_anchors_for_edit`]). An undo that
/// puts the runs back has to put these back with them, or the comment is
/// drawn over other text until the document is reopened.
#[derive(Clone, Debug, Default)]
pub struct CommentAnchors {
    ranges: Vec<crate::document::CommentRange>,
    markers: Vec<crate::document::CommentMarker>,
}

impl CommentAnchors {
    pub fn of(paragraph: &Paragraph) -> Self {
        Self {
            ranges: paragraph.comment_ranges.clone(),
            markers: paragraph.comment_markers.clone(),
        }
    }

    pub fn restore(&self, paragraph: &mut Paragraph) {
        paragraph.comment_ranges = self.ranges.clone();
        paragraph.comment_markers = self.markers.clone();
    }

    /// Puts back the starts (`true`) and ends of ranges among `kept` that
    /// were at `at`, and the marks of the comments that end there.
    pub(crate) fn keep(
        &self,
        paragraph: &mut Paragraph,
        at: usize,
        kept: &std::collections::HashSet<(bool, String)>,
    ) {
        let is_kept = |start: bool, id: &str| kept.contains(&(start, id.to_owned()));
        for (now, was) in paragraph.comment_ranges.iter_mut().zip(&self.ranges) {
            if was.start == at && is_kept(true, &was.id) {
                now.start = at;
            }
            if was.end == at && is_kept(false, &was.id) {
                now.end = at;
            }
        }
        for (now, was) in paragraph.comment_markers.iter_mut().zip(&self.markers) {
            if was.position == at && is_kept(false, &was.id) {
                now.position = at;
            }
        }
    }
}

/// Rebases model-only comment anchors after replacing `[start, end)` with
/// `replacement_len` bytes. Raw OOXML markers remain in their structural
/// positions; these offsets drive editor highlighting and headless APIs.
pub fn rebase_comment_anchors_for_edit(
    paragraph: &mut Paragraph,
    start: usize,
    end: usize,
    replacement_len: usize,
) {
    let (start, end) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    for range in &mut paragraph.comment_ranges {
        range.start = rebase_byte_offset(range.start, start, end, replacement_len);
        range.end = rebase_byte_offset(range.end, start, end, replacement_len).max(range.start);
    }
    for marker in &mut paragraph.comment_markers {
        marker.position = rebase_byte_offset(marker.position, start, end, replacement_len);
    }
}

/// Moves surviving comment metadata from the tail paragraph into a paragraph
/// produced by a cross-paragraph edit.
pub fn append_rebased_tail_comment_anchors(
    target: &mut Paragraph,
    tail: CommentAnchors,
    tail_cut: usize,
    junction: usize,
) {
    let map = |position: usize| junction.saturating_add(position.saturating_sub(tail_cut));

    for range in tail.ranges {
        if range.end <= tail_cut {
            continue;
        }
        let mapped_start = map(range.start.max(tail_cut));
        let mapped_end = map(range.end).max(mapped_start);
        if let Some(existing) = target
            .comment_ranges
            .iter_mut()
            .find(|existing| existing.id == range.id)
        {
            existing.end = existing.end.max(mapped_end);
        } else {
            target.comment_ranges.push(crate::document::CommentRange {
                id: range.id,
                start: mapped_start,
                end: mapped_end,
            });
        }
    }

    for marker in tail.markers {
        if marker.position < tail_cut {
            continue;
        }
        let mapped_position = map(marker.position);
        if let Some(existing) = target
            .comment_markers
            .iter_mut()
            .find(|existing| existing.id == marker.id)
        {
            existing.position = existing.position.max(mapped_position);
        } else {
            target.comment_markers.push(crate::document::CommentMarker {
                id: marker.id,
                position: mapped_position,
            });
        }
    }
}

/// Whether a run is worth keeping when it holds no text.
///
/// A run whose only child is a `commentReference`, `footnoteReference` or
/// `endnoteReference` carries no text, but it is the anchor Word draws the
/// comment or footnote at. Dropping it as "empty" leaves a
/// `commentRangeStart`/`commentRangeEnd` pair with nothing to attach to, which
/// is a comment Word cannot show — so editing anywhere in the paragraph used
/// to silently delete every comment anchor in it.
///
/// Every place that prunes "empty" runs has to agree on this, which is why it
/// lives here rather than being spelled out at each call site.
pub(crate) fn run_carries_content(run: &Run) -> bool {
    run.field.is_some() || run_carries_content_besides_field(run)
}

/// Whether `run` is an inline picture or text box, one character of its line.
fn is_picture(run: &Run) -> bool {
    crate::word_document::WordDocument::is_inline_object_run(run)
}

/// Whether `run` is a field's result with no text of its own: a computed
/// field's (REF, IF) as loaded, whose shown value the renderer works out, or a
/// picture. It has no width in the paragraph's offsets, as the field's code
/// runs have none.
pub(crate) fn is_field_without_text(run: &Run) -> bool {
    run.field.is_some() && run.text.is_empty()
}

/// [`run_carries_content`], except that a field result emptied of its text
/// does not count: it goes when its field does.
fn run_carries_content_besides_field(run: &Run) -> bool {
    !run.text.is_empty()
        || run.image.is_some()
        || run.text_box.is_some()
        || run.math.is_some()
        || !run.comment_reference_ids.is_empty()
        || !run.footnote_reference_ids.is_empty()
        || !run.endnote_reference_ids.is_empty()
        || run.has_footnote_ref
        || run.has_endnote_ref
}

/// The zero-width runs of a paragraph that an edit inside it keeps, by the XML
/// run each is bound to; `WordDocument::zero_width_runs` reads them.
///
/// A complex field keeps its code in `w:r` elements the run model knows only
/// as empty runs: `w:fldChar` begin, separate and end, and `w:instrText`. So
/// does run content the model does not read. Pruned as empty, their elements
/// had no run left to own them and the sync discarded them, so a comment, a
/// link, formatting or a deletion anywhere in a paragraph removed every field
/// in it.
///
/// An empty run with nothing but `w:rPr` (or an empty `w:t`) is not one of
/// these and goes as before: kept, it would hand its formatting to the text
/// typed after a deletion empties the paragraph.
#[derive(Clone, Debug, Default)]
pub(crate) struct ZeroWidthRuns {
    field_chars: HashMap<XmlNodeId, FieldChars>,
    field_code: HashSet<XmlNodeId>,
    opaque_drawings: HashSet<XmlNodeId>,
    /// How many of the runs without text at a split stay before it: the
    /// caret Word shows after a mark ("Hello¹|") is at the mark's model offset.
    kept_before_split: usize,
    /// How to tell what the view leaves out.
    hidden_text: HiddenText,
    /// Formatting takes nothing out of the text: a note's runs, which have
    /// no XML ids to tell a deleted field's codes by, all stay.
    formatting: bool,
    /// Whether the selection being formatted holds each run without text that
    /// takes a place of its own (a picture, a page field, a note mark). The
    /// range in the model has the same offset on both sides of one.
    units: HashMap<XmlNodeId, bool>,
}

/// What the view leaves out of a paragraph besides tracked deletions, which
/// an edit keeps in every view.
#[derive(Clone, Debug, Default)]
pub(crate) struct HiddenText {
    /// It leaves out text inserted with changes tracked.
    pub insertions: bool,
    /// It leaves out text formatted as hidden (`w:vanish`, `w:specVanish`).
    pub vanish: bool,
    /// The document defaults and the styles of the paragraph and its table
    /// hide text.
    pub by_styles: bool,
    /// Whether they hide the text that also has a character style, by the
    /// style: hidden text is a toggle, which two styles switch off again.
    pub character_styles: HashMap<std::rc::Rc<str>, bool>,
}

impl HiddenText {
    /// How to tell the text of `paragraph` formatted as hidden.
    /// `table_switches` says whether the style of its table switches it
    /// ([`crate::styles::StylesPart::table_switches_hidden_text`]).
    pub(crate) fn formatted_in(
        paragraph: &Paragraph,
        styles: Option<&crate::styles::StylesPart>,
        table_switches: bool,
    ) -> Self {
        let Some(styles) = styles.filter(|styles| styles.hides_text()) else {
            return Self {
                vanish: true,
                ..Self::default()
            };
        };
        let paragraph_style =
            (paragraph.properties.as_ref()).and_then(|properties| properties.style.as_deref());
        let hides = |character_style: Option<&std::rc::Rc<str>>| {
            let direct = character_style.map(|style| RunProperties {
                style: Some(style.clone()),
                ..RunProperties::default()
            });
            hides_as_styled(
                (styles.resolve_effective_run_properties(paragraph_style, direct.as_ref()))
                    .as_ref(),
                direct.as_ref(),
                table_switches,
            )
        };
        let character_styles: HashSet<&std::rc::Rc<str>> = (paragraph.runs.iter())
            .filter_map(|run| run.properties.as_ref()?.style.as_ref())
            .collect();
        Self {
            insertions: false,
            vanish: true,
            by_styles: hides(None),
            character_styles: (character_styles.into_iter())
                .map(|style| (style.clone(), hides(Some(style))))
                .collect(),
        }
    }

    pub(crate) fn hides(&self, run: &Run) -> bool {
        self.insertions && (run.revision.as_ref()).is_some_and(|mark| !mark.is_deletion())
            || self.hides_vanish(run)
    }

    fn hides_vanish(&self, run: &Run) -> bool {
        self.vanish && self.formats_hidden(run)
    }

    /// Whether `run` is formatted as hidden, left out of the view or not.
    fn formats_hidden(&self, run: &Run) -> bool {
        let Some(properties) = run.properties.as_ref() else {
            return self.by_styles;
        };
        properties.spec_vanish == Some(true)
            || properties.vanish.unwrap_or_else(|| {
                (properties.style.as_ref())
                    .and_then(|style| self.character_styles.get(style).copied())
                    .unwrap_or(self.by_styles)
            })
    }

    /// Takes the hidden-text formatting off `run`.
    fn show(&self, run: &mut Run) {
        if let Some(properties) = run.properties.as_mut() {
            properties.vanish = None;
            properties.spec_vanish = None;
        }
        if self.formats_hidden(run) {
            run.properties
                .get_or_insert_with(RunProperties::default)
                .vanish = Some(false);
        }
    }
}

/// Whether a run with the formatting `direct` of its own, which the document
/// defaults and the styles of its paragraph and characters make `effective`, is
/// hidden text. The style of its table switches it too, but not a setting on
/// the run itself.
pub(crate) fn hides_as_styled(
    effective: Option<&RunProperties>,
    direct: Option<&RunProperties>,
    table_switches: bool,
) -> bool {
    let hides = effective.is_some_and(|properties| properties.vanish == Some(true));
    let switched = table_switches && direct.is_none_or(|direct| direct.vanish.is_none());
    hides != switched || effective.is_some_and(|properties| properties.spec_vanish == Some(true))
}

/// The complex fields a zero-width run ends and then begins with its
/// `w:fldChar`s. A field it begins and ends counts in neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FieldChars {
    pub closes: usize,
    pub opens: usize,
}

impl ZeroWidthRuns {
    pub(crate) fn hiding(mut self, hidden_text: HiddenText) -> Self {
        self.hidden_text = hidden_text;
        self
    }

    pub(crate) fn formatting_units(mut self, units: HashMap<XmlNodeId, bool>) -> Self {
        self.units = units;
        self
    }

    /// Whether the selection being formatted holds a run without text.
    pub(crate) fn formats_a_unit(&self) -> bool {
        self.units.values().any(|selected| *selected)
    }

    /// Whether the selection being formatted holds `run`, a run without text,
    /// when that is known.
    fn formats(&self, run: &Run) -> Option<bool> {
        run.text.is_empty().then_some(())?;
        self.units.get(&run.node_id?).copied()
    }

    /// Whether the view leaves `run` out.
    pub(crate) fn hides(&self, run: &Run) -> bool {
        self.hidden_text.hides(run)
    }

    /// Whether an edit of a range `run` is in leaves it as it is: it is
    /// already deleted with changes tracked, or the view leaves it out and
    /// whoever selected around it did not see it.
    pub(crate) fn protects(&self, run: &Run) -> bool {
        run.revision.as_ref().is_some_and(|mark| mark.is_deletion()) || self.hides(run)
    }

    /// Text typed after a hidden neighbour does not take that from it.
    pub(crate) fn show_if_hidden(&self, run: &mut Run) {
        if self.hidden_text.hides_vanish(run) {
            self.hidden_text.show(run);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.field_chars.is_empty() && self.field_code.is_empty() && self.opaque_drawings.is_empty()
    }

    pub(crate) fn insert(&mut self, run_id: XmlNodeId, field_chars: FieldChars) {
        self.field_chars.insert(run_id, field_chars);
    }

    /// Adds another paragraph's zero-width runs, for runs that paragraph
    /// hands to this one.
    pub(crate) fn extend(&mut self, other: ZeroWidthRuns) {
        self.field_chars.extend(other.field_chars);
        self.field_code.extend(other.field_code);
        self.opaque_drawings.extend(other.opaque_drawings);
    }

    /// The `w:fldChar`s of `run` when it is one of the zero-width runs kept.
    pub(crate) fn field_chars(&self, run: &Run) -> Option<FieldChars> {
        if !run.text.is_empty() {
            return None;
        }
        self.field_chars.get(&run.node_id?).copied()
    }

    /// Whether `run` is one of the zero-width runs an edit keeps.
    pub(crate) fn keeps(&self, run: &Run) -> bool {
        self.field_chars(run).is_some()
    }

    pub(crate) fn mark_field_code(&mut self, id: XmlNodeId) {
        self.field_code.insert(id);
    }

    pub(crate) fn protects_field_code(&self, run: &Run) -> bool {
        run.text.is_empty() && run.node_id.is_some_and(|id| self.field_code.contains(&id))
    }

    pub(crate) fn mark_opaque_drawing(&mut self, id: XmlNodeId) {
        self.opaque_drawings.insert(id);
    }

    pub(crate) fn holds_opaque_drawing(&self, run: &Run) -> bool {
        run.node_id
            .is_some_and(|id| self.opaque_drawings.contains(&id))
    }

    pub(crate) fn closes_field(&self, run: &Run) -> bool {
        self.field_chars(run).is_some_and(|chars| chars.closes > 0)
    }

    /// The same runs, a split keeping the first `count` without text at its
    /// offset on the side before it.
    pub(crate) fn keeping_before_split(mut self, count: usize) -> Self {
        self.kept_before_split = count;
        self
    }

    /// Whether `run`, with `passed` runs between it and the text before a
    /// split, is one the caret is after: a note's mark, a part of a field
    /// with no text of its own, or an inline object between them. A picture
    /// behind the caret ("AB¹|🖼CD") is not among the runs counted, and Enter
    /// there moves it down (#1153).
    fn stays_before_split(&self, run: &Run, passed: usize) -> bool {
        run.keeps_trailing_floating_drawing()
            || (passed < self.kept_before_split
                && run.text.is_empty()
                && (is_picture(run)
                    || !run_carries_content(run)
                    || run.math.is_some()
                    || run.has_footnote_ref
                    || run.has_endnote_ref
                    || !run.footnote_reference_ids.is_empty()
                    || !run.endnote_reference_ids.is_empty()
                    || run.field.is_some()
                    || self.keeps(run)))
    }

    fn follows_text_before_split(&self, run: &Run, passed: usize) -> bool {
        self.closes_field(run) || self.stays_before_split(run, passed)
    }

    fn keeps_after_source_split(&self, run: &Run) -> bool {
        run_carries_content(run)
            || self.keeps(run)
            || run.keeps_trailing_floating_drawing()
            || (self.formatting && run.node_id.is_none() && run.revision.is_some())
    }

    fn for_formatting(&self) -> Self {
        Self {
            formatting: true,
            ..self.clone()
        }
    }
}

/// The runs a paragraph split keeps before it: the caret Word shows right
/// after a note mark, a field or a picture ("AB🖼|C") is at its model offset,
/// as the caret in front of it is, and Enter there leaves it in the first
/// paragraph. The split by offset alone sent it to the second (#1150).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct KeptBeforeSplit {
    /// How many runs, from the start of the paragraph.
    pub runs: usize,
}

impl KeptBeforeSplit {
    /// Splits `runs` at `offset`, returning the runs after it.
    pub(crate) fn split(
        self,
        runs: &mut Vec<Run>,
        offset: usize,
        zero_width: &ZeroWidthRuns,
    ) -> Vec<Run> {
        if self.runs == 0 && offset != 0 {
            return split_runs_at_preserving_source(runs, offset, zero_width);
        }
        let at = match self.runs {
            // Whole, with the empty run that keeps the formatting of an
            // empty paragraph.
            0 => 0,
            kept => split_among_runs_without_text(runs, kept, zero_width),
        };
        runs.split_off(at)
    }
}

/// Splits a run sequence at the specified byte offset, returning the tail
/// portion while leaving the head in-place. Unsplit source runs keep their
/// XML identifiers, so unrelated run attributes survive the text edit, and so
/// do the zero-width runs in `zero_width`, which keep their elements. A tail
/// that moves to another paragraph stays bound only when its XML moves too.
pub(crate) fn split_runs_at_preserving_source(
    runs: &mut Vec<Run>,
    offset: usize,
    zero_width: &ZeroWidthRuns,
) -> Vec<Run> {
    split_runs_at_preserving_source_with(runs, offset, zero_width, DrawingAtSplit::After)
}

/// [`split_runs_at_preserving_source`] for runs whose text before `offset`
/// goes: what is left of a run cut there is still the run of its element.
pub(crate) fn split_off_kept_runs(
    runs: &mut Vec<Run>,
    offset: usize,
    zero_width: &ZeroWidthRuns,
) -> Vec<Run> {
    split_runs_at_preserving_source_with_binding(
        runs,
        offset,
        zero_width,
        DrawingAtSplit::After,
        |gone, kept| {
            if gone.image.is_none() && gone.text_box.is_none() {
                kept.node_id = gone.node_id.take();
                kept.text_node_id = gone.text_node_id.take();
            }
        },
    )
}

/// [`split_runs_at_preserving_source`], with `drawing_at_split` saying which
/// side takes a drawing sitting right at a split inside a run
/// ([`Run::split_off_text`]).
pub(crate) fn split_runs_at_preserving_source_with(
    runs: &mut Vec<Run>,
    offset: usize,
    zero_width: &ZeroWidthRuns,
    drawing_at_split: DrawingAtSplit,
) -> Vec<Run> {
    split_runs_at_preserving_source_with_binding(
        runs,
        offset,
        zero_width,
        drawing_at_split,
        |_, _| {},
    )
}

/// Where a split at the offset of the runs without text from `index` on
/// goes among them.
///
/// Such a run goes with the text after it, as a field's begin does, except
/// the end of a field whose result ends here: it stays with that result, so
/// that a range ending here (a comment, a link) holds the whole field or none
/// of it. So does what else a simple field's result ends with (the reference
/// mark of a comment in it), and what the caret is after.
fn split_among_runs_without_text(
    runs: &[Run],
    mut index: usize,
    zero_width: &ZeroWidthRuns,
) -> usize {
    let start = index;
    let source = |run: &Run| run.field.as_ref()?.source_field_id;
    while let Some(run) = runs.get(index) {
        let own = source(run);
        let continues = index > 0
            && run.text.is_empty()
            && !is_picture(run)
            && own.is_some()
            && source(&runs[index - 1]) == own
            // A field that begins in the result is not what the result ends with.
            && zero_width.field_chars(run).is_none_or(|chars| chars.opens == 0);
        let follows = index > 0 && zero_width.closes_field(run)
            || zero_width.stays_before_split(run, index - start);
        if !continues && !follows {
            break;
        }
        index += 1;
    }
    index
}

pub(crate) fn split_runs_at_preserving_source_with_binding(
    runs: &mut Vec<Run>,
    offset: usize,
    zero_width: &ZeroWidthRuns,
    drawing_at_split: DrawingAtSplit,
    bind_split: impl FnOnce(&mut Run, &mut Run),
) -> Vec<Run> {
    let mut cumulative = 0usize;
    let mut index = 0usize;

    while index < runs.len() {
        let len = runs[index].text.len();
        let run_start = cumulative;
        let run_end = cumulative + len;

        // The split point sits before this run, so everything from here on is
        // the tail. `<=` matters at offset 0 of the first run: without it the
        // loop walked past that run and left it on the head side, so splitting
        // a paragraph at its very start kept its first run.
        if offset <= run_start {
            index = split_among_runs_without_text(runs, index, zero_width);
            break;
        }

        if offset == run_end {
            index = split_among_runs_without_text(runs, index + 1, zero_width);
            break;
        }

        if offset > run_start && offset < run_end {
            let split_point = offset - run_start;
            let split_point = clamp_to_char_boundary(&runs[index].text, split_point);
            // The drawings among the text go with one piece, the run's XML
            // with them (`Run::split_off_text`).
            let mut new_run = runs[index].split_off_text(split_point, drawing_at_split);
            // The right half continues the left half's ruby base; the guide
            // stays with the run that starts it.
            if let Some(ruby) = new_run
                .properties
                .as_mut()
                .and_then(|props| props.ruby.as_mut())
            {
                ruby.continuation = true;
            }

            bind_split(&mut runs[index], &mut new_run);
            runs.insert(index + 1, new_run);
            index += 1;
            break;
        }

        cumulative = run_end;
        index += 1;
    }

    let mut right = runs.split_off(index);
    let keep = |run: &Run| zero_width.keeps_after_source_split(run);
    runs.retain(keep);
    right.retain(keep);
    right
}

/// Appends the provided runs to the target sequence, resetting XML identifiers
/// so that new nodes are generated during serialization.
pub fn append_runs(target: &mut Vec<Run>, mut tail: Vec<Run>) {
    for run in &mut tail {
        run.node_id = None;
        run.text_node_id = None;
        run.revision_node_id = None;
    }
    target.extend(tail);
}

/// Applies the provided run properties to the text range `[start, end)` within
/// `runs`, splitting runs as needed so that the styling affects only the
/// desired span. Returns the restyled source runs, as
/// [`mutate_run_properties`] does.
#[cfg_attr(feature = "otel", tracing::instrument(skip_all, fields(start, end)))]
pub fn apply_run_properties(
    runs: &mut Vec<Run>,
    start: usize,
    end: usize,
    props: &RunProperties,
    zero_width: &ZeroWidthRuns,
) -> Vec<XmlNodeId> {
    mutate_run_properties(runs, start, end, zero_width, |target| {
        merge_run_properties(target, props);
    })
}

/// Gives the `len` bytes of typed text at `at` the format of `selected`, the
/// first run of the selection they replace.
pub(super) fn format_like(
    runs: &mut Vec<Run>,
    at: usize,
    len: usize,
    selected: &Run,
    zero_width: &ZeroWidthRuns,
) {
    let format = create_run_from_template(Some(selected), "").properties;
    let mut start = 0;
    let has_format = runs.iter().all(|run| {
        let from = start;
        start += run.text.len();
        start <= at || from >= at + len || run.properties == format
    });
    if has_format {
        return;
    }
    let mut typed = split_runs_at_preserving_source(runs, at, zero_width);
    let behind = split_runs_at_preserving_source(&mut typed, len, zero_width);
    for run in typed.iter_mut().filter(|run| !run.text.is_empty()) {
        run.properties = format.clone();
        zero_width.show_if_hidden(run);
    }
    runs.extend(typed);
    runs.extend(behind);
}

/// [`apply_run_properties`] for text that was just typed: a field or an object
/// it follows at the same offset keeps its own.
pub(super) fn apply_typed_properties(
    runs: &mut Vec<Run>,
    start: usize,
    end: usize,
    props: &RunProperties,
    zero_width: &ZeroWidthRuns,
) {
    let mut offset = 0;
    let first = runs.iter().position(|run| {
        offset += run.text.len();
        offset > start
    });
    let before = first.map(|first| runs[..first].iter().map(|run| run.text.len()).sum());
    let (Some(first), true) = (first, before == Some(start)) else {
        apply_run_properties(runs, start, end, props, zero_width);
        return;
    };
    let mut typed = runs.split_off(first);
    apply_run_properties(&mut typed, 0, end - start, props, zero_width);
    runs.append(&mut typed);
}

/// Splits the runs at the range and hands each covered run's properties to
/// `mutate`.
///
/// [`apply_run_properties`] merges only the fields its `RunProperties` sets, so
/// it can turn a property on but never off. Removing a character style — Word's
/// 「標準の文字」 — has to write `None`, which that merge cannot express.
///
/// Every run stays in this paragraph, so runs keep their XML ids and the
/// writer updates their source elements: a text box or image inside or after
/// the range keeps the XML the model does not carry. Returns the ids of the
/// covered source runs whose properties changed. Patching a `w:rPr` in place
/// cannot drop a property the mutation cleared, so the caller syncs with
/// `WordDocument::sync_paragraph_run_properties`, which rebuilds those runs'
/// `w:rPr` from the model.
pub fn mutate_run_properties(
    runs: &mut Vec<Run>,
    start: usize,
    end: usize,
    zero_width: &ZeroWidthRuns,
    mutate: impl Fn(&mut RunProperties),
) -> Vec<XmlNodeId> {
    let mut restyled = Vec::new();
    if start >= end && !zero_width.formats_a_unit() {
        return restyled;
    }

    let zero_width = &zero_width.for_formatting();
    let mut right = split_runs_at_preserving_source(runs, end, zero_width);
    let mut middle = split_runs_at_preserving_source(runs, start, zero_width);
    let mut left = std::mem::take(runs);

    if middle.is_empty() {
        if start == 0 && end > 0 && !left.is_empty() {
            middle = left;
            left = Vec::new();
        } else if !zero_width.formats_a_unit() {
            // Nothing to style; restore original layout.
            left.extend(right);
            *runs = left;
            normalize_break_runs(runs);
            return Vec::new();
        }
    }

    let beside = fields_beside(middle.iter(), zero_width);
    let mut selected_bytes = 0;
    for (index, run) in middle.iter_mut().enumerate() {
        if (zero_width.formats(run)).unwrap_or(index >= beside) {
            restyled.extend(mutate_selected_run(run, &mut selected_bytes, &mutate));
        }
    }
    // The selected ones at the ends, which the range in the model misses.
    for run in left.iter_mut().chain(&mut right) {
        if zero_width.formats(run) == Some(true) {
            restyled.extend(mutate_selected_run(run, &mut 1, &mutate));
        }
    }

    left.extend(middle);
    left.extend(right);
    *runs = left;
    normalize_break_runs(runs);
    restyled
}

/// Mutates the consecutive text spans collected from the original runs. Only
/// the selection endpoints can split a text run. Internal boundaries still
/// keep field ends and trailing drawings with the preceding text.
pub(super) fn mutate_run_property_segments<T: Copy>(
    runs: &mut Vec<Run>,
    segments: &[(usize, usize, T)],
    zero_width: &ZeroWidthRuns,
    mutate: impl Fn(&mut RunProperties, T),
) -> Vec<XmlNodeId> {
    let mut restyled = Vec::new();
    // Each segment has a value for its text, and none for the runs without.
    let mut zero_width = zero_width.for_formatting();
    (zero_width.units.values_mut()).for_each(|selected| *selected = false);
    let zero_width = &zero_width;
    if segments.len() < 2
        || !can_mutate_segments(
            runs,
            segments[0].0,
            segments[segments.len() - 1].1,
            zero_width,
        )
    {
        for &(start, end, value) in segments {
            restyled.extend(mutate_run_properties(
                runs,
                start,
                end,
                zero_width,
                |props| mutate(props, value),
            ));
        }
        return restyled;
    }

    let right = split_runs_at_preserving_source(runs, segments[segments.len() - 1].1, zero_width);
    let mut middle = split_runs_at_preserving_source(runs, segments[0].0, zero_width);
    let mut selected = middle.iter_mut().peekable();
    for &(_, _, value) in segments {
        let mut selected_bytes = 0;
        let apply = |props: &mut RunProperties| mutate(props, value);
        let mut leading = Vec::new();
        for run in selected.by_ref() {
            if zero_width.formats(run) == Some(false) {
                continue;
            }
            let is_text = !run.text.is_empty();
            leading.push(run);
            if is_text {
                break;
            }
        }
        let beside = fields_beside(leading.iter().map(|run| &**run), zero_width);
        for run in leading.into_iter().skip(beside) {
            restyled.extend(mutate_selected_run(run, &mut selected_bytes, apply));
        }
        while let Some(run) = selected.next_if(|run| zero_width.follows_text_before_split(run, 0)) {
            restyled.extend(mutate_selected_run(run, &mut selected_bytes, apply));
        }
    }
    debug_assert!(selected.next().is_none());
    runs.extend(middle);
    runs.extend(right);
    restyled
}

/// How many of the first `runs` of a range are beside it: through the last
/// field that ends before its first character.
fn fields_beside<'a>(runs: impl Iterator<Item = &'a Run>, zero_width: &ZeroWidthRuns) -> usize {
    runs.take_while(|run| run.text.is_empty())
        .enumerate()
        .filter(|(_, run)| run.field.is_some() || zero_width.closes_field(run))
        .last()
        .map_or(0, |(index, _)| index + 1)
}

fn can_mutate_segments(runs: &[Run], start: usize, end: usize, zero_width: &ZeroWidthRuns) -> bool {
    let mut position = 0;
    runs.iter().all(|run| {
        let run_start = position;
        position += run.text.len();
        // The individual edits can normalize breaks or remove empty runs,
        // changing what a later segment sees at the same offset.
        zero_width.keeps_after_source_split(run)
            && !needs_break_split(run)
            && [start, end].into_iter().all(|offset| {
                offset <= run_start
                    || offset >= position
                    || (run.text.is_char_boundary(offset - run_start) && !has_break_text(run))
            })
    })
}

fn mutate_selected_run(
    run: &mut Run,
    selected_bytes: &mut usize,
    mutate: impl FnOnce(&mut RunProperties),
) -> Option<XmlNodeId> {
    // Leading note references belong before the selected text.
    if *selected_bytes == 0
        && run.text.is_empty()
        && (!run.footnote_reference_ids.is_empty() || !run.endnote_reference_ids.is_empty())
    {
        return None;
    }
    // Inline equations retain their saved OMML formatting.
    if run.math.is_some() {
        return None;
    }
    *selected_bytes += run.text.len();
    let before = run.properties.clone().unwrap_or_default();
    let mut props = before.clone();
    mutate(&mut props);
    let mut restyled = None;
    if props != before {
        // Word records no formatting change on text in a tracked insertion.
        let inserted = run
            .revision
            .as_ref()
            .is_some_and(|mark| !mark.is_deletion());
        if !inserted {
            record_format_change(&before, &mut props);
        }
        restyled = run.node_id;
    }
    run.properties = Some(props);
    restyled
}

/// Who is changing formatting while changes are tracked, and the next
/// `w:id` to give a change: set by the command executor around each command
/// while a revision session is open.
#[derive(Clone, Debug)]
pub(crate) struct FormatRevisionStamp {
    pub author: Option<String>,
    pub date: Option<String>,
    pub next_id: u32,
}

thread_local! {
    static FORMAT_REVISION: std::cell::RefCell<Option<FormatRevisionStamp>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `apply` with formatting edits recorded as tracked changes under
/// `stamp`, and returns its result and the next id left unused.
pub(crate) fn with_format_revision<R>(
    stamp: Option<FormatRevisionStamp>,
    apply: impl FnOnce() -> R,
) -> (R, Option<u32>) {
    let previous = FORMAT_REVISION.with(|slot| slot.replace(stamp));
    let result = apply();
    let left = FORMAT_REVISION.with(|slot| slot.replace(previous));
    (result, left.map(|stamp| stamp.next_id))
}

/// A formatting edit with changes tracked: the run keeps what its
/// formatting was before the first change (`w:rPrChange`), and an edit that
/// puts that formatting back leaves no change.
fn record_format_change(before: &RunProperties, after: &mut RunProperties) {
    FORMAT_REVISION.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(stamp) = slot.as_mut() else {
            return;
        };
        match before.change.clone() {
            Some(change) => {
                let mut bare = after.clone();
                bare.change = None;
                after.change = (bare != change.previous).then_some(change);
            }
            None => {
                let mut previous = before.clone();
                previous.change = None;
                after.change = Some(Box::new(crate::document::RunPropertiesChange {
                    id: Some(stamp.next_id.to_string()),
                    author: stamp.author.clone(),
                    date: stamp.date.clone(),
                    previous,
                }));
                stamp.next_id = stamp.next_id.saturating_add(1);
            }
        }
    });
}

pub(crate) fn merge_run_properties(target: &mut RunProperties, source: &RunProperties) {
    target.mark_font_properties_direct_from(source);
    if let Some(value) = source.bold {
        target.bold = Some(value);
    }
    if let Some(value) = source.bold_complex {
        target.bold_complex = Some(value);
    }
    if let Some(value) = source.italic {
        target.italic = Some(value);
    }
    if let Some(value) = source.italic_complex {
        target.italic_complex = Some(value);
    }
    if let Some(value) = source.underline {
        target.underline = Some(value);
    }
    if let Some(value) = source.underline_kind.clone() {
        target.underline_kind = Some(value);
    }
    if let Some(value) = source.strike {
        target.strike = Some(value);
    }
    if let Some(value) = source.baseline.clone() {
        target.baseline = Some(value);
    }
    if let Some(value) = source.char_spacing {
        target.char_spacing = Some(value);
    }
    if let Some(value) = source.snap_to_grid {
        target.snap_to_grid = Some(value);
    }
    if let Some(value) = source.kerning {
        target.kerning = Some(value);
    }
    if let Some(value) = source.text_scale {
        target.text_scale = Some(value);
    }
    if let Some(value) = source.font_size {
        target.font_size = Some(value);
        // Match the direct formatting written to both w:sz and w:szCs.
        target.font_size_complex = Some(value);
    }
    if let Some(value) = source.font_size_complex {
        target.font_size_complex = Some(value);
    }
    if let Some(value) = source.font_family.clone() {
        target.font_family = Some(value);
    }
    if let Some(fonts) = source.fonts.as_ref() {
        let target_fonts = target.fonts.get_or_insert_with(RunFonts::default);
        target_fonts.merge_from(fonts);
    }
    if let Some(value) = source.color.clone() {
        target.color = Some(value);
    }
    if let Some(value) = source.highlight.clone() {
        target.highlight = Some(value);
    }
}

fn needs_break_split(run: &Run) -> bool {
    // A source run keeps its raw XML identity, including whether Word encoded
    // an existing newline as w:cr or w:br.
    run.node_id.is_none()
        && run.image.is_none()
        && run.text_box.is_none()
        && run.math.is_none()
        && run.field.is_none()
        && has_break_text(run)
}

fn has_break_text(run: &Run) -> bool {
    run.text.contains('\n')
        || run.text.contains(PAGE_BREAK_STR)
        || run.text.contains(crate::document::COLUMN_BREAK_CHAR)
}

fn append_break_segments(mut run: Run, segments: &mut Vec<Run>) {
    run.text_node_id = None;
    let mut start = 0;
    for (offset, ch) in run.text.char_indices() {
        if ch == '\n' || ch == PAGE_BREAK_CHAR || ch == crate::document::COLUMN_BREAK_CHAR {
            if start < offset {
                segments.push(run.with_text_range(start..offset));
            }
            let end = offset + ch.len_utf8();
            segments.push(run.with_text_range(offset..end));
            start = end;
        }
    }
    if start < run.text.len() {
        segments.push(run.with_text_range(start..run.text.len()));
    }
}

/// ランに含まれるソフト改行 (`\n`) や手動改ページ (`PAGE_BREAK_CHAR`) を専用ランへ分割する。
#[cfg_attr(feature = "otel", tracing::instrument(skip_all))]
pub fn normalize_break_runs(runs: &mut Vec<Run>) {
    let Some(first_split) = runs.iter().position(needs_break_split) else {
        return;
    };

    let mut normalized = Vec::with_capacity(runs.len());
    let mut source = std::mem::take(runs).into_iter();
    normalized.extend(source.by_ref().take(first_split));
    for run in source {
        if needs_break_split(&run) {
            append_break_segments(run, &mut normalized);
        } else {
            normalized.push(run);
        }
    }
    *runs = normalized;
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn text_run(text: &str) -> Run {
        Run {
            text: text.to_string(),
            properties: None,
            image: None,
            text_box: None,
            math: None,
            field: None,
            hyperlink: None,
            node_id: None,
            text_node_id: None,
            text_controls: None,
            revision_node_id: None,
            comment_reference_ids: Vec::new(),
            footnote_reference_ids: Vec::new(),
            endnote_reference_ids: Vec::new(),
            note_separator: None,
            has_footnote_ref: false,
            has_endnote_ref: false,
            revision: None,
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]

        #[test]
        fn run_property_segments_match_individual_edits(
            kinds in proptest::collection::vec(0u8..11, 2..14),
            offsets in (0usize..36, 0usize..36),
        ) {
            let mut zero_width = ZeroWidthRuns::default();
            let mut runs = vec![text_run("前語")];
            for (index, kind) in kinds.into_iter().enumerate() {
                let id = XmlNodeId::new(index as u32 + 1);
                let mut run = text_run(match kind {
                    0 | 6..=9 => "",
                    1 => "字a",
                    2 | 3 => "x\nz",
                    4 => "🦀",
                    _ => "ab",
                });
                run.node_id = (kind != 3).then_some(id);
                run.text_node_id = run.node_id.map(|id| XmlNodeId::new(id.raw() + 32));
                match kind {
                    5 => {
                        run.revision = Some(crate::document::RevisionMark {
                            kind: crate::document::RevisionKind::Inserted,
                            id: Some("42".into()),
                            author: None,
                            date: None,
                            date_utc: None,
                            insertion: None,
                        });
                        run.revision_node_id = Some(XmlNodeId::new(id.raw() + 64));
                    }
                    6 => run.footnote_reference_ids.push("1".into()),
                    7 => zero_width.insert(id, FieldChars { closes: 1, opens: 0 }),
                    8 => zero_width.insert(id, FieldChars { closes: 0, opens: 1 }),
                    9 => {
                        run.text_controls.get_or_insert_with(Default::default)
                            .trailing_floating_drawing = true;
                    }
                    _ => {}
                }
                runs.push(run);
            }
            runs.push(ruby_run("終点", false));
            let paragraph_len = runs.iter().map(|run| run.text.len()).sum::<usize>();
            let start = offsets.0.min(offsets.1).min(paragraph_len);
            let end = offsets.0.max(offsets.1).min(paragraph_len);
            let mut position = 0;
            let mut segments = Vec::new();
            for run in &runs {
                let from = position.max(start);
                position += run.text.len();
                if from < position.min(end) {
                    segments.push((from, position.min(end), 12.0 + segments.len() as f32));
                }
            }
            let mut expected = runs.clone();
            let stamp = FormatRevisionStamp { author: None, date: None, next_id: 100 };
            let (expected_ids, expected_next) = with_format_revision(Some(stamp.clone()), || {
                segments.iter().flat_map(|&(start, end, size)| {
                    mutate_run_properties(&mut expected, start, end, &zero_width, |props| {
                        props.font_size = Some(size);
                    })
                }).collect::<Vec<_>>()
            });
            let (actual_ids, actual_next) = with_format_revision(Some(stamp), || {
                mutate_run_property_segments(&mut runs, &segments, &zero_width, |props, size| {
                    props.font_size = Some(size);
                })
            });
            prop_assert_eq!(actual_ids, expected_ids);
            prop_assert_eq!(actual_next, expected_next);
            // Debug includes the run and revision XML bindings omitted by Serde.
            prop_assert_eq!(format!("{runs:?}"), format!("{expected:?}"));
        }
    }

    fn ruby_run(text: &str, continuation: bool) -> Run {
        Run {
            properties: Some(RunProperties {
                ruby: Some(Box::new(RubyAnnotation {
                    text: "kana".to_string(),
                    size_pt: None,
                    align: None,
                    continuation,
                    ..RubyAnnotation::default()
                })),
                ..RunProperties::default()
            }),
            ..text_run(text)
        }
    }

    #[test]
    fn source_hyphen_identity_survives_utf8_edit_split_and_break_histories() {
        let mut run = text_run("日\u{ad}a\u{ad}b\u{ad}c");
        run.text_controls = Some(Box::new(crate::document::RunTextControls {
            literal_soft_hyphens: vec![3, 9],
            ..Default::default()
        }));
        let mut expected: Vec<(char, bool)> = run
            .text
            .char_indices()
            .map(|(offset, character)| (character, run.is_literal_soft_hyphen(offset)))
            .collect();
        let mut runs = vec![run];
        let zero_width = ZeroWidthRuns::default();
        for step in 0..120 {
            let start = (step * 7 + 1) % (expected.len() + 1);
            let end = (start + step % 3).min(expected.len());
            let byte = |index: usize| {
                expected[..index]
                    .iter()
                    .map(|(c, _)| c.len_utf8())
                    .sum::<usize>()
            };
            let insert = ["🦀", "x", "\u{ad}", "\n", "日", ""][step % 6];
            apply_text_edit(&mut runs, byte(start), byte(end), insert, &zero_width);
            expected.splice(start..end, insert.chars().map(|c| (c, false)));
            if step % 5 == 0 {
                let middle = expected[..expected.len() / 2]
                    .iter()
                    .map(|(c, _)| c.len_utf8())
                    .sum();
                let tail = split_runs_at_preserving_source(&mut runs, middle, &zero_width);
                append_runs(&mut runs, tail);
            }
            if step % 3 == 0 {
                normalize_break_runs(&mut runs);
            }
            let actual: Vec<_> = runs
                .iter()
                .flat_map(|run| {
                    run.text
                        .char_indices()
                        .map(|(offset, character)| (character, run.is_literal_soft_hyphen(offset)))
                })
                .collect();
            assert_eq!(
                actual, expected,
                "source control identity after edit {step}"
            );
        }
    }

    /// Each run's text and, for a ruby base run, whether it continues the base.
    fn ruby_layout(runs: &[Run]) -> Vec<(&str, Option<bool>)> {
        runs.iter()
            .map(|run| {
                (
                    run.text.as_str(),
                    ruby_of(run).map(|ruby| ruby.continuation),
                )
            })
            .collect()
    }

    #[test]
    fn inserted_text_joins_a_ruby_base_only_strictly_inside_it() {
        let paragraph = || {
            vec![
                text_run("a"),
                ruby_run("X", false),
                ruby_run("Y", true),
                text_run("b"),
            ]
        };

        // Between two base runs: base text.
        let mut runs = paragraph();
        apply_text_edit(&mut runs, 2, 2, "Z", &ZeroWidthRuns::default());
        assert_eq!(
            ruby_layout(&runs),
            [
                ("a", None),
                ("XZ", Some(false)),
                ("Y", Some(true)),
                ("b", None)
            ]
        );

        // After the base: a run of its own without the guide.
        let mut runs = paragraph();
        apply_text_edit(&mut runs, 3, 3, "Z", &ZeroWidthRuns::default());
        assert_eq!(
            ruby_layout(&runs),
            [
                ("a", None),
                ("X", Some(false)),
                ("Y", Some(true)),
                ("Z", None),
                ("b", None)
            ]
        );
        // Replacing that text again (an IME composition) stays outside too.
        apply_text_edit(&mut runs, 3, 4, "ZZ", &ZeroWidthRuns::default());
        assert_eq!(ruby_layout(&runs)[3], ("ZZ", None));

        // Before the base at the start of the paragraph.
        let mut runs = vec![ruby_run("X", false), ruby_run("Y", true)];
        apply_text_edit(&mut runs, 0, 0, "Z", &ZeroWidthRuns::default());
        assert_eq!(
            ruby_layout(&runs),
            [("Z", None), ("X", Some(false)), ("Y", Some(true))]
        );

        // Replacing base text that follows base text keeps it in the base.
        let mut runs = paragraph();
        apply_text_edit(&mut runs, 2, 3, "Q", &ZeroWidthRuns::default());
        assert_eq!(
            ruby_layout(&runs),
            [("a", None), ("XQ", Some(false)), ("b", None)]
        );
    }

    #[test]
    fn splitting_or_emptying_ruby_base_runs_keeps_one_guide_start() {
        // Formatting part of the starting run: the right half continues it.
        let mut runs = vec![ruby_run("XY", false), text_run("b")];
        apply_run_properties(
            &mut runs,
            1,
            2,
            &RunProperties {
                bold: Some(true),
                ..RunProperties::default()
            },
            &ZeroWidthRuns::default(),
        );
        assert_eq!(
            ruby_layout(&runs),
            [("X", Some(false)), ("Y", Some(true)), ("b", None)]
        );

        // Deleting the starting run hands the guide to the next base run.
        let mut runs = vec![text_run("a"), ruby_run("X", false), ruby_run("Y", true)];
        apply_text_edit(&mut runs, 1, 2, "", &ZeroWidthRuns::default());
        assert_eq!(ruby_layout(&runs), [("a", None), ("Y", Some(false))]);

        // Even when another ruby ends right before it.
        let mut runs = vec![
            ruby_run("W", false),
            ruby_run("X", false),
            ruby_run("Y", true),
        ];
        apply_text_edit(&mut runs, 1, 2, "", &ZeroWidthRuns::default());
        assert_eq!(ruby_layout(&runs), [("W", Some(false)), ("Y", Some(false))]);

        // A continuation that a split left first in its paragraph starts it.
        let mut runs = vec![ruby_run("Y", true), text_run("b"), ruby_run("Z", true)];
        normalize_ruby_bases(&mut runs);
        assert_eq!(
            ruby_layout(&runs),
            [("Y", Some(false)), ("b", None), ("Z", Some(false))]
        );
    }

    #[test]
    fn normalize_break_runs_reuses_the_buffer_for_authored_breaks() {
        let mut authored_break = text_run("\n");
        authored_break.node_id = Some(XmlNodeId::new(7));
        let mut runs = vec![text_run("Before"), authored_break, text_run("After")];
        let source = runs.as_ptr();

        normalize_break_runs(&mut runs);

        assert_eq!(runs.as_ptr(), source);
        assert_eq!(runs[1].node_id, Some(XmlNodeId::new(7)));
        assert_eq!(runs[1].text, "\n");
    }

    #[test]
    fn normalize_break_runs_splits_text_at_newline() {
        let mut runs = vec![text_run("Hello\nWorld")];
        normalize_break_runs(&mut runs);
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].text, "Hello");
        assert_eq!(runs[1].text, "\n");
        assert_eq!(runs[2].text, "World");
    }

    #[test]
    fn normalize_break_runs_keeps_multiple_breaks() {
        let mut runs = vec![text_run("\n\n")];
        normalize_break_runs(&mut runs);
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().all(|run| run.text == "\n"));
    }

    #[test]
    fn normalize_break_runs_splits_page_break() {
        let mut runs = vec![text_run(PAGE_BREAK_STR)];
        normalize_break_runs(&mut runs);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, PAGE_BREAK_STR);

        let mut mixed = vec![text_run(&format!("A{PAGE_BREAK_STR}B"))];
        normalize_break_runs(&mut mixed);
        assert_eq!(mixed.len(), 3);
        assert_eq!(mixed[0].text, "A");
        assert_eq!(mixed[1].text, PAGE_BREAK_STR);
        assert_eq!(mixed[2].text, "B");
    }

    #[test]
    fn apply_text_edit_keeps_formatting_carrier_when_delete_empties_paragraph() {
        let props = RunProperties {
            font_size: Some(10.5),
            bold: Some(true),
            font_family: Some("ＭＳ 明朝".into()),
            ..RunProperties::default()
        };
        let mut runs = vec![Run {
            text: "a".into(),
            properties: Some(props.clone()),
            ..text_run("")
        }];

        apply_text_edit(&mut runs, 0, 1, "", &ZeroWidthRuns::default());

        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "");
        assert_eq!(runs[0].properties, Some(props));
    }

    #[test]
    fn apply_text_edit_preserves_style_for_full_run_replacement() {
        let props = RunProperties {
            font_size: Some(12.0),
            italic: Some(true),
            ..RunProperties::default()
        };
        let mut runs = vec![Run {
            text: "a".into(),
            properties: Some(props.clone()),
            ..text_run("")
        }];

        apply_text_edit(&mut runs, 0, 1, "b", &ZeroWidthRuns::default());

        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "b");
        assert_eq!(runs[0].properties, Some(props));
    }

    /// A zero-width run bound to XML run `id`, kept with `field_chars`.
    fn zero_width_run(id: u32, field_chars: FieldChars, kept: &mut ZeroWidthRuns) -> Run {
        kept.insert(XmlNodeId::new(id), field_chars);
        kept.mark_field_code(XmlNodeId::new(id));
        Run {
            node_id: Some(XmlNodeId::new(id)),
            ..text_run("")
        }
    }

    fn run_ids(runs: &[Run]) -> Vec<Option<u32>> {
        runs.iter()
            .map(|run| run.node_id.map(|id| id.raw()))
            .collect()
    }

    #[test]
    fn typing_after_deleting_body_text_stays_before_the_note_reference() {
        for endnote in [false, true] {
            let id = XmlNodeId::new(42);
            let mut kept = ZeroWidthRuns::default();
            kept.insert(id, FieldChars::default());
            let mut reference = text_run("");
            reference.node_id = Some(id);
            if endnote {
                reference.endnote_reference_ids.push("9".into());
            } else {
                reference.footnote_reference_ids.push("7".into());
            }
            let mut runs = vec![text_run("body 日本語"), reference];
            let end = runs[0].text.len();
            apply_text_edit(&mut runs, 0, end, "", &kept);
            apply_text_edit(&mut runs, 0, 0, "日", &kept);
            assert_eq!(runs.len(), 2, "endnote={endnote}");
            assert_eq!(runs[0].text, "日", "endnote={endnote}");
            assert!(runs[0].footnote_reference_ids.is_empty());
            assert!(runs[0].endnote_reference_ids.is_empty());
            assert_eq!(runs[1].node_id, Some(id));
            assert!(runs[1].text.is_empty());
        }
    }

    #[test]
    fn typing_in_object_only_paragraph_reuses_source_run() {
        let id = XmlNodeId::new(42);
        let mut kept = ZeroWidthRuns::default();
        kept.insert(id, FieldChars::default());
        let mut runs = vec![Run {
            node_id: Some(id),
            ..text_run("")
        }];
        apply_text_edit(&mut runs, 0, 0, "X", &kept);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].node_id, Some(id));
        assert_eq!(runs[0].text, "X");
    }

    #[test]
    fn deleting_text_never_leaves_half_a_field() {
        let opens = FieldChars {
            closes: 0,
            opens: 1,
        };
        // A TOC's begin, instruction and separate, whose end is in a later
        // paragraph: no deletion in this one holds the whole field.
        let mut kept = ZeroWidthRuns::default();
        let mut runs = vec![
            zero_width_run(1, opens, &mut kept),
            zero_width_run(2, FieldChars::default(), &mut kept),
            zero_width_run(3, FieldChars::default(), &mut kept),
            text_run("Entry"),
        ];
        apply_text_edit(&mut runs, 0, 5, "X", &kept);
        assert_eq!(run_ids(&runs), [Some(1), Some(2), Some(3), None]);
        assert_eq!(runs[3].text, "X", "the text goes where the entry was");

        // Run content the model does not read, between two characters, goes
        // only with the text on both sides of it.
        for (start, end, ids) in [
            (0, 1, vec![Some(4), None]),
            (1, 2, vec![None, Some(4)]),
            (0, 2, vec![None]),
        ] {
            let mut kept = ZeroWidthRuns::default();
            let mut runs = vec![
                text_run("A"),
                zero_width_run(4, FieldChars::default(), &mut kept),
                text_run("B"),
            ];
            apply_text_edit(&mut runs, start, end, "", &kept);
            assert_eq!(run_ids(&runs), ids, "deleting {start}..{end}");
        }
    }

    /// A run carrying a distinct marker style per index.
    fn styled_run(text: &str, marker: usize) -> Run {
        Run {
            text: text.to_string(),
            properties: Some(RunProperties {
                font_size: Some((marker + 1) as f32),
                bold: Some(marker.is_multiple_of(2)),
                ..RunProperties::default()
            }),
            ..text_run("")
        }
    }

    /// Per-byte view of which run's properties each byte belongs to. Lets us
    /// assert that bytes *outside* an edit keep exactly their original style —
    /// i.e. a cross-run replace must not scramble neighbouring formatting.
    fn byte_styles(runs: &[Run]) -> Vec<Option<RunProperties>> {
        let mut styles = Vec::new();
        for run in runs {
            for _ in 0..run.text.len() {
                styles.push(run.properties.clone());
            }
        }
        styles
    }

    #[test]
    fn apply_text_edit_replaces_across_run_boundary_and_keeps_outer_styles() {
        // "Hello" split as runs ["He", "ll", "o"] with distinct styles.
        let mut runs = vec![styled_run("He", 0), styled_run("ll", 1), styled_run("o", 2)];
        let before = byte_styles(&runs);

        // Replace bytes 1..4 ("ell") which spans all three runs.
        apply_text_edit(&mut runs, 1, 4, "X", &ZeroWidthRuns::default());

        let flat: String = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(flat, "HXo");
        let after = byte_styles(&runs);
        // Byte 0 ("H") keeps run-0 style; the trailing "o" keeps run-2 style.
        assert_eq!(after[0], before[0]);
        assert_eq!(after[2], before[4]);
    }

    #[test]
    fn apply_text_edit_handles_multibyte_runs_across_boundary() {
        // Japanese text split across runs; replace a span crossing the boundary.
        // "あい" = 6 bytes, "うえ" = 6 bytes. Replace bytes 3..9 ("いう").
        let mut runs = vec![styled_run("あい", 0), styled_run("うえ", 1)];
        apply_text_edit(&mut runs, 3, 9, "X", &ZeroWidthRuns::default());
        let flat: String = runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(flat, "あXえ");
    }

    #[test]
    fn apply_text_edit_caret_insertion_preserves_run_styles_and_source_nodes() {
        for (position, left, right) in [
            (0, "Aあ", "😀Z"),
            (2, "A界あ", "😀Z"),
            (4, "Aあ界", "😀Z"),
            (6, "Aあ", "界😀Z"),
            (8, "Aあ", "😀界Z"),
            (9, "Aあ", "😀Z界"),
            (10, "Aあ", "😀Z界"),
        ] {
            let mut original = vec![styled_run("Aあ", 0), styled_run("😀Z", 1)];
            for (index, run) in original.iter_mut().enumerate() {
                run.node_id = Some(XmlNodeId::new(10 + index as u32));
                run.text_node_id = Some(XmlNodeId::new(20 + index as u32));
                run.hyperlink = Some(jade_docx_reader::document::RunHyperlink {
                    anchor: Some(format!("link-{index}")),
                    ..Default::default()
                });
            }
            let mut runs = original.clone();

            apply_text_edit(
                &mut runs,
                position,
                position,
                "界",
                &ZeroWidthRuns::default(),
            );

            // In front of the link that opens the paragraph, not in it.
            if position == 0 {
                let typed = runs.remove(0);
                assert_eq!(typed.text, "界");
                assert_eq!(typed.properties, original[0].properties);
                assert!(typed.hyperlink.is_none() && typed.node_id.is_none());
            }
            assert_eq!(runs.len(), 2);
            assert_eq!(runs[0].text, left, "inserting at byte {position}");
            assert_eq!(runs[1].text, right, "inserting at byte {position}");
            for (run, source) in runs.iter().zip(&original) {
                assert_eq!(run.properties, source.properties);
                assert_eq!(run.hyperlink, source.hyperlink);
                assert_eq!(run.node_id, source.node_id);
                assert_eq!(run.text_node_id, source.text_node_id);
            }
        }
    }

    /// Text replaced inside a run stays in it, with its XML nodes and format;
    /// inside somebody's tracked insertion it becomes text of its own.
    #[test]
    fn apply_text_edit_inside_a_run_keeps_its_source_nodes() {
        let mut run = styled_run("ABCD", 1);
        run.node_id = Some(XmlNodeId::new(10));
        run.text_node_id = Some(XmlNodeId::new(11));
        let mut runs = vec![styled_run("<", 0), run.clone(), styled_run(">", 2)];
        apply_text_edit(&mut runs, 2, 4, "xyz", &ZeroWidthRuns::default());
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[1].text, "AxyzD");
        assert_eq!(runs[1].properties, run.properties);
        assert_eq!(runs[1].node_id, run.node_id);
        assert_eq!(runs[1].text_node_id, run.text_node_id);

        run.revision = Some(crate::document::RevisionMark {
            kind: RevisionKind::Inserted,
            id: Some("42".into()),
            author: None,
            date: None,
            date_utc: None,
            insertion: None,
        });
        let mut runs = vec![run];
        apply_text_edit(&mut runs, 1, 3, "x", &ZeroWidthRuns::default());
        let texts: Vec<_> = runs
            .iter()
            .map(|run| (run.text.as_str(), run.revision.is_some()))
            .collect();
        assert_eq!(texts, [("A", true), ("x", false), ("D", true)]);
    }

    #[test]
    fn insert_into_runs_clamps_multibyte_offsets_and_preserves_run_metadata() {
        for (position, expected) in [
            (0, "界Aあ😀Z"),
            (1, "A界あ😀Z"),
            (2, "A界あ😀Z"),
            (3, "A界あ😀Z"),
            (4, "Aあ界😀Z"),
            (5, "Aあ界😀Z"),
            (6, "Aあ界😀Z"),
            (7, "Aあ界😀Z"),
            (8, "Aあ😀界Z"),
            (9, "Aあ😀Z界"),
            (usize::MAX, "Aあ😀Z界"),
        ] {
            let mut original = styled_run("Aあ😀Z", 1);
            original.node_id = Some(XmlNodeId::new(10));
            original.text_node_id = Some(XmlNodeId::new(11));
            let mut runs = vec![original.clone()];

            insert_into_runs(&mut runs, position, "界", None, &ZeroWidthRuns::default());

            assert_eq!(runs.len(), 1);
            assert_eq!(runs[0].text, expected, "inserting at byte {position}");
            assert_eq!(runs[0].properties, original.properties);
            assert_eq!(runs[0].node_id, original.node_id);
            assert_eq!(runs[0].text_node_id, original.text_node_id);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, max_shrink_iters: 4000, ..ProptestConfig::default() })]

        #[test]
        fn font_size_merge_keeps_effective_and_direct_sizes_in_sync(
            initial in prop::option::of(2u16..200),
            initial_complex in prop::option::of(2u16..200),
            edited in prop::option::of(2u16..200),
            edited_complex in prop::option::of(2u16..200),
            known in any::<bool>(),
        ) {
            let size = |value: Option<u16>| value.map(|value| f32::from(value) / 2.0);
            let mut target = RunProperties {
                font_size: size(initial),
                font_size_complex: size(initial_complex),
                bold: Some(true),
                ..RunProperties::default()
            };
            if known {
                target.capture_direct_font_properties();
            }
            let original_direct = target.direct_font_properties.clone();
            let source = RunProperties {
                font_size: size(edited),
                font_size_complex: size(edited_complex),
                ..RunProperties::default()
            };
            merge_run_properties(&mut target, &source);
            let expected = size(edited.or(initial));
            let expected_complex = size(edited_complex.or(edited).or(initial_complex));
            prop_assert_eq!(target.font_size, expected);
            prop_assert_eq!(target.font_size_complex, expected_complex);
            prop_assert_eq!(target.bold, Some(true));
            if known {
                prop_assert_eq!(target.direct_font_properties.font_size, expected);
                prop_assert_eq!(target.direct_font_properties.font_size_complex, expected_complex);
            } else {
                prop_assert_eq!(target.direct_font_properties, original_direct);
            }
        }

        /// Replacing an arbitrary byte range in a paragraph split into arbitrary
        /// runs must (a) yield the same text as a flat-string model replace, and
        /// (b) leave every byte outside the edited range with its original run
        /// style. ASCII keeps every byte a char boundary so the model is exact.
        #[test]
        fn apply_text_edit_across_arbitrary_runs_matches_model_and_preserves_outer_styles(
            base in "[a-z ]{0,40}",
            raw_splits in prop::collection::vec(0usize..40, 0..6),
            raw_start in 0usize..41,
            raw_end in 0usize..41,
            insert in "[a-z ]{0,8}",
        ) {
            let len = base.len();
            let mut start = raw_start.min(len);
            let mut end = raw_end.min(len);
            if start > end {
                std::mem::swap(&mut start, &mut end);
            }

            // Build runs by splitting `base` at sorted, unique points.
            let mut points: Vec<usize> = raw_splits.into_iter().map(|p| p.min(len)).collect();
            points.push(0);
            points.push(len);
            points.sort_unstable();
            points.dedup();
            let mut runs = Vec::new();
            for window in points.windows(2) {
                let (a, b) = (window[0], window[1]);
                if a == b {
                    continue;
                }
                let marker = runs.len();
                runs.push(styled_run(&base[a..b], marker));
            }

            let before = byte_styles(&runs);
            apply_text_edit(&mut runs, start, end, &insert, &ZeroWidthRuns::default());

            // (a) text correctness vs a plain String model
            let mut model = base.clone();
            model.replace_range(start..end, &insert);
            let flat: String = runs.iter().map(|r| r.text.as_str()).collect();
            prop_assert_eq!(&flat, &model);

            // run text length never desyncs from the flat byte length
            let after = byte_styles(&runs);
            prop_assert_eq!(after.len(), model.len());

            // (b) bytes before `start` and after the inserted text keep their
            // original per-byte style — no cross-run formatting corruption.
            prop_assert_eq!(&after[..start], &before[..start]);
            prop_assert_eq!(&after[start + insert.len()..], &before[end..]);
        }
    }
}
