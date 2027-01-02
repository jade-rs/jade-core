//! Paragraphs joined by a hidden paragraph mark.
//!
//! A tracked deletion of a paragraph mark (`w:pPr/w:rPr/w:del`, ECMA-376 Part
//! 1 §17.13.5.15) removes the break between the paragraph and the one after
//! it once the deletion is applied. Word's final view (No Markup) therefore
//! draws both as one paragraph: `numbering-del2` (Word for Mac 16.114) draws
//! `Hello`, whose mark is deleted, two paragraphs deleted with their marks,
//! and `World` with its `W` deleted as the single numbered line
//! `１.Helloorld`. The original view hides an inserted mark the same way.
//!
//! The joined paragraphs are laid out as one paragraph under the first one's
//! surface index. The joined paragraph takes the paragraph properties of the
//! first member that shows any text (Word keeps the first paragraph's
//! formatting when two are joined; a paragraph deleted with its mark is gone
//! entirely) and the mark properties of the last member, whose mark remains.
//! Each member keeps its own selection registration (see
//! `SelectionManager::split_joined_paragraph`) and layout cache entry, and an
//! edit of any member lays the whole group out again from its first member.
//! The markup view shows every mark and never joins.
//!
//! Word 16.0.19127.20936 for Windows instead gives the joined paragraph all
//! the properties of the last member, the one whose mark remains: style,
//! alignment, indents, spacing, borders and numbering. The other members'
//! numbers neither show nor count. A paragraph that starts a page, and the
//! first paragraph of a table, stay where they are, but the group before
//! them still has their properties (with no space after before a table); its
//! number repeats the one they get. A group that shows no text there leaves
//! nothing.
//!
//! A paragraph mark formatted as hidden text (`w:pPr/w:rPr/w:vanish`, which a
//! style separator carries too) joins its paragraph to the next one the same
//! way while hidden text is not shown. Word 16.0.19127.20936 for Windows and
//! Word for Mac 16.118 set such a group with the properties of its last
//! paragraph, whose mark shows: alignment, indents, tab stops, numbering, borders, line spacing and the
//! space after. Only the space before and `w:pageBreakBefore` come from the
//! first paragraph that shows text; a paragraph hidden with its mark leaves
//! nothing. A next paragraph that starts a page keeps its own line. Every
//! numbered paragraph of the group counts in its list, though only the last
//! one's number shows. Before a table the group ends with its last hidden
//! mark and has no space after; one that shows no text leaves nothing. Every
//! line that starts before the last paragraph's text has the first-line
//! indent and that space before, and a line has the line spacing of the
//! paragraph it ends in. That is not followed for a numbered group, for
//! earlier paragraphs that differ in line spacing or set an exact or minimum
//! one, or past a page break. Word for Mac differs in two points: only the
//! group's first line is a first line, and the number is that of the first
//! paragraph that shows text, or none unless both it and the last have one.
//! Behind a style separator it is always that one's, with its indents.

use super::keep_next::first_of_group;
use super::*;
use crate::commands::text_edit::hides_as_styled;

/// Body paragraphs drawn as one, planned before the first is rendered.
pub(super) struct ParagraphJoin {
    /// Body element index of the first member.
    first_element: usize,
    merged: Paragraph,
    /// Index in `merged.runs` of the first run of each member after the
    /// first.
    member_runs: Vec<usize>,
    /// Content hash of each member, as `find_first_changed_paragraph` reads
    /// the layout cache.
    member_hashes: Vec<ContentHash>,
    /// List and level of the members whose numbers count without showing.
    counted_numbering: Vec<(String, u32)>,
    /// Those that count after the number the group shows.
    counted_after: Vec<(String, u32)>,
    /// A group that shows no text before a table: Word leaves neither a
    /// line nor spacing for it.
    leaves_nothing: bool,
    /// The group borrows the number of the paragraph after it, which counts
    /// it again.
    borrows_number: bool,
    /// Joined by hidden marks, and not numbered.
    repeats_first_lines: bool,
    /// Line spacing multiple of the members before the last, when they
    /// agree on an automatic line spacing that is not the last member's.
    earlier_line: Option<Option<f32>>,
}

/// The joined paragraph being rendered.
pub(super) struct JoinedRender {
    member_runs: Vec<usize>,
    /// Layout text offset where each member after the first starts.
    member_offsets: Vec<Option<usize>>,
    /// How many hidden texts of the joined paragraph come before each member
    /// after the first.
    member_hidden: Vec<Option<usize>>,
    /// Content hash of the first member, keyed by the layout cache.
    pub(super) head_hash: ContentHash,
    /// The members are joined by hidden marks: every line that starts
    /// before the last member is a first line.
    repeats_first_lines: bool,
    /// Line height (pt) of the joined paragraph at the automatic line
    /// spacing of the members before the last, when that differs.
    earlier_line_height_pt: Option<f32>,
}

impl JoinedRender {
    /// The first run of each member after the first, in the joined paragraph.
    pub(super) fn member_runs(&self) -> impl Iterator<Item = usize> + '_ {
        self.member_runs.iter().copied()
    }

    /// What a line that ends before the last member adds (px) to the
    /// joined paragraph's `line_height`.
    pub(super) fn earlier_line_advance_px(&self, line_height: f64) -> f64 {
        self.earlier_line_height_pt
            .map_or(0.0, |height| points_to_px(height) - line_height)
    }

    /// Layout text offset before which a line is a first line.
    pub(super) fn first_lines_end(&self) -> Option<usize> {
        self.member_offsets
            .last()
            .copied()
            .flatten()
            .filter(|offset| self.repeats_first_lines && *offset > 0)
    }

    /// In Windows Word each wrapped line up to and including the line
    /// starting at the last member's boundary shows the joined list label.
    /// An empty final member has no run to record its offset.
    pub(super) fn repeats_label_at(&self, line_start: usize) -> bool {
        self.member_offsets
            .last()
            .is_some_and(|last| last.is_none_or(|offset| line_start <= offset))
    }

    /// Called for every run of the joined paragraph as its layout text is
    /// built. Returns whether a hidden paragraph mark precedes this run.
    pub(super) fn record_run_start(
        &mut self,
        run_index: usize,
        offset: usize,
        hidden: usize,
    ) -> bool {
        let mut begins_member = false;
        for (member, &first_run) in self.member_runs.iter().enumerate() {
            if first_run == run_index && self.member_offsets[member].is_none() {
                self.member_offsets[member] = Some(offset);
                self.member_hidden[member] = Some(hidden);
                begins_member = true;
            }
        }
        begins_member
    }
}

/// Whether the view applies the tracked change on the paragraph mark, which
/// then no longer ends the paragraph. Mirrors `run_is_hidden_revision`.
fn paragraph_mark_hidden(paragraph: &Paragraph, options: &Options) -> bool {
    if options.render_changes {
        // A reviewer the view leaves out: their deleted mark reads as
        // accepted, the paragraphs joined.
        return paragraph
            .properties
            .as_ref()
            .and_then(|props| props.mark_revision.as_ref())
            .is_some_and(|mark| options.revision_view().drops(mark));
    }
    let Some(mark) = paragraph
        .properties
        .as_ref()
        .and_then(|props| props.mark_revision.as_ref())
    else {
        return false;
    };
    match mark.kind {
        // A deletion stacked on an insertion: the mark is in neither the
        // final view nor the original.
        RevisionKind::Deleted | RevisionKind::MovedFrom => {
            !options.render_original || mark.insertion.is_some()
        }
        RevisionKind::Inserted | RevisionKind::MovedTo => options.render_original,
    }
}

/// Whether the mark carries hidden-text formatting of its own.
fn mark_may_be_hidden_text(paragraph: &Paragraph) -> bool {
    paragraph
        .properties
        .as_ref()
        .and_then(|props| props.mark_run_properties.as_ref())
        .is_some_and(|mark| mark.vanish.is_some() || mark.style.is_some())
}

/// Content the joined layout does not carry over: objects and notes keep
/// per-paragraph state keyed by run index or by surface, frames and drop caps
/// lay a paragraph out on their own.
fn joinable(paragraph: &Paragraph) -> bool {
    !paragraph
        .properties
        .as_ref()
        .is_some_and(|props| props.frame.is_some() || props.drop_cap.is_some())
        && paragraph.runs.iter().all(|run| {
            run.image.is_none()
                && run.text_box.is_none()
                && run.math.is_none()
                && run.note_separator.is_none()
                && !run.has_footnote_ref
                && !run.has_endnote_ref
                && run.footnote_reference_ids.is_empty()
                && run.endnote_reference_ids.is_empty()
        })
}

/// The line spacing multiple of a paragraph with automatic line spacing;
/// `Some(None)` when it sets none.
fn automatic_line(paragraph: &Paragraph) -> Option<Option<f32>> {
    let spacing = paragraph
        .properties
        .as_ref()
        .and_then(|props| props.spacing.as_ref());
    match spacing.and_then(|spacing| spacing.line_rule.as_deref()) {
        None | Some("auto") => Some(spacing.and_then(|spacing| spacing.line)),
        Some(_) => None,
    }
}

/// The list and level `paragraph` counts in.
fn paragraph_list(paragraph: &Paragraph) -> Option<(String, u32)> {
    let numbering = paragraph.properties.as_ref()?.numbering.as_ref()?;
    // Number 0 takes the paragraph out of its style's list.
    let id = numbering.id.clone().filter(|id| id != "0")?;
    Some((id, numbering.level?))
}

fn count_without_showing(
    lists: &[(String, u32)],
    numbering_part: Option<&NumberingPart>,
    numbering_counter: &mut NumberingCounter,
) {
    let Some(numbering_part) = numbering_part else {
        return;
    };
    for (num_id, level) in lists {
        let Some(abstract_num_id) = numbering_part.abstract_num_id(num_id) else {
            continue;
        };
        numbering_counter.initialize_ancestor_levels(Some(numbering_part), num_id, *level);
        numbering_counter.increment_with(
            Some(numbering_part),
            num_id,
            abstract_num_id,
            *level,
            numbering_part.start_value(num_id, *level),
            numbering_part.has_start_override(num_id, *level),
        );
    }
}

fn shows_text(paragraph: &Paragraph, options: &Options) -> bool {
    paragraph.runs.iter().any(|run| {
        !run.text.is_empty()
            && !run_is_hidden_revision(run, options.render_changes, options.render_original)
            && (!options.render_changes
                || !run
                    .revision
                    .as_ref()
                    .is_some_and(|mark| options.revision_view().drops(mark)))
    })
}

impl<P: Painter> CanvasRenderer<P>
where
    P::Error: PainterError,
{
    /// What the view hides of paragraph `index` of `document`, in document
    /// offsets, whether or not the paragraph is laid out: what the layout
    /// leaves out of it.
    pub fn hidden_text(
        &self,
        document: &WordDocument,
        index: usize,
        options: &Options,
    ) -> Vec<std::ops::Range<usize>> {
        let Some(paragraph) = document.paragraph(index) else {
            return Vec::new();
        };
        let hides = |index: usize, paragraph: &Paragraph| -> Vec<bool> {
            let table_switches = document.table_switches_hidden_text(index);
            (paragraph.runs.iter())
                .map(|run| self.hides_run(paragraph, run, table_switches, options))
                .collect()
        };
        // A note or a text box goes with its place in the text.
        if let Some((host, run)) = document.story_place(index) {
            let hidden = document.paragraph(host).map(|it| hides(host, it));
            if hidden.is_some_and(|hidden| hidden.get(run) == Some(&true)) {
                let len = document.rendered_paragraph_len(index);
                return std::iter::once(0..len)
                    .filter(|all| len > all.start)
                    .collect();
            }
        }
        let hidden = hides(index, paragraph);
        if !hidden.contains(&true) {
            return Vec::new();
        }
        let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
        for (range, hidden) in document
            .rendered_run_ranges(index)
            .into_iter()
            .zip(hidden)
            .filter(|(range, _)| !range.is_empty())
        {
            match ranges.last_mut() {
                Some(last) if hidden && last.end == range.start => last.end = range.end,
                _ if hidden => ranges.push(range),
                _ => {}
            }
        }
        ranges
    }

    /// Whether the view leaves `run` of `paragraph` out. `table_switches` says
    /// whether the style of a table around it switches hidden text.
    pub fn hides_run(
        &self,
        paragraph: &Paragraph,
        run: &Run,
        table_switches: bool,
        options: &Options,
    ) -> bool {
        run_is_hidden_revision(run, options.render_changes, options.render_original)
            || (options.render_changes
                && (run.revision.as_ref()).is_some_and(|mark| options.revision_view().drops(mark)))
            || (!options.shown_formatting_marks().hidden_text
                && hides_as_styled(
                    self.effective_run_properties_rc(paragraph, run.properties.as_ref())
                        .as_deref(),
                    run.properties.as_ref(),
                    table_switches,
                ))
    }

    /// The text of paragraph `index` of `document` that the view shows.
    pub fn shown_text(
        &self,
        document: &WordDocument,
        index: usize,
        options: &Options,
    ) -> crate::word::ShownText {
        document.shown_paragraph_text(index, &self.hidden_text(document, index, options))
    }

    /// Whether the view hides the mark that ends `paragraph`.
    fn hides_mark(&self, paragraph: &Paragraph, options: &Options) -> bool {
        paragraph_mark_hidden(paragraph, options) || self.paragraph_mark_is_hidden_text(paragraph)
    }

    /// Where Backspace (`backward`) or Delete at the caret `position` of
    /// `document` acts: past the hidden text and hidden paragraph marks next
    /// to the caret ([`SelectionManager::delete_origin`]), those of paragraphs
    /// that are not drawn as one included, and past a note's own number, which
    /// Delete leaves.
    pub fn delete_origin(
        &self,
        document: &WordDocument,
        position: TextPosition,
        backward: bool,
        options: &Options,
    ) -> TextPosition {
        let mut at = self.selection.delete_origin(position, backward);
        // Ends: every round goes on from the paragraph it was in to a later
        // one the same way, never back.
        loop {
            if !backward {
                // A note's own number stays, so the next thing is after it.
                let number = document.rendered_note_marker_text(at.paragraph).len();
                if at.offset < number {
                    let after = TextPosition::new(at.paragraph, number);
                    at = self.selection.delete_origin(after, false);
                }
            }
            let len = document.rendered_paragraph_len(at.paragraph);
            let at_edge = if backward {
                at.offset == 0
            } else {
                at.offset >= len
            };
            let neighbor = document
                .story_neighbor(at.paragraph, !backward)
                .filter(|&next| {
                    at_edge && document.paragraphs_share_a_container(at.paragraph, next)
                });
            let Some(next) = neighbor else {
                return at;
            };
            let mark_owner = if backward { next } else { at.paragraph };
            if !(document.paragraph(mark_owner))
                .is_some_and(|paragraph| self.hides_mark(paragraph, options))
            {
                return at;
            }
            let edge = if backward {
                document.rendered_paragraph_len(next)
            } else {
                0
            };
            let there = TextPosition::new(next, edge);
            let past = self.selection.delete_origin(there, backward);
            // A paragraph the layout has nothing for sends the caret back to
            // one it has: go on from the paragraph itself.
            let went_back = if backward {
                past.paragraph > next
            } else {
                past.paragraph < next
            };
            at = if went_back { there } else { past };
        }
    }

    /// Whether the view draws paragraph `index + 1` of `document` on in the
    /// last line of paragraph `index`.
    pub fn draws_next_paragraph_on(
        &self,
        document: &WordDocument,
        index: usize,
        options: &Options,
    ) -> bool {
        let (Some(paragraph), Some(next)) =
            (document.paragraph(index), document.paragraph(index + 1))
        else {
            return false;
        };
        self.hides_mark(paragraph, options)
            && document.is_consecutive_body_range(index, index + 1)
            && joinable(paragraph)
            && joinable(next)
    }

    /// Plans the join that starts at body element `index` of `elements`
    /// (whose first element is body element `element_base`), or notes that
    /// the element belongs to a join planned earlier. Called for every body
    /// element before it is rendered.
    #[inline]
    pub(super) fn prepare_paragraph_join(
        &mut self,
        elements: &[BodyElement],
        index: usize,
        section_end: usize,
        element_base: usize,
        options: &Options,
    ) {
        // Almost every paragraph mark carries no revision.
        if self.paragraph_join_last.is_none()
            && elements
                .get(index)
                .and_then(BodyElement::as_paragraph)
                .is_none_or(|paragraph| {
                    paragraph
                        .properties
                        .as_ref()
                        .is_none_or(|props| props.mark_revision.is_none())
                        && !mark_may_be_hidden_text(paragraph)
                        && !self.field_code_hides_mark(paragraph)
                })
        {
            return;
        }
        self.plan_paragraph_join(elements, index, section_end, element_base, options);
    }

    fn plan_paragraph_join(
        &mut self,
        elements: &[BodyElement],
        index: usize,
        section_end: usize,
        element_base: usize,
        options: &Options,
    ) {
        let element = element_base + index;
        if self.paragraph_join_last.is_some_and(|last| element <= last) {
            return;
        }
        self.paragraph_join = None;
        self.paragraph_join_last = None;
        if self.rendering_header_footer_story
            || self.rendering_note_story
            || self.rendering_page_furniture
        {
            return;
        }
        let Some(first) = elements.get(index).and_then(BodyElement::as_paragraph) else {
            return;
        };
        let mut hidden_text_mark = self.paragraph_mark_is_hidden_text(first);
        if !hidden_text_mark && !paragraph_mark_hidden(first, options) {
            return;
        }
        let mut members = vec![first];
        let mut last = index;
        let mut joined_by_hidden_text = false;
        let mut before_table = false;
        // The paragraph after the group whose properties Word for Windows
        // gives it, when a tracked change removes the mark before that one.
        let mut borrowed = None;
        let windows = jade_docx_layout::line_metrics::word_layout_platform()
            == jade_docx_layout::line_metrics::WordLayoutPlatform::Windows;
        while hidden_text_mark || paragraph_mark_hidden(members[members.len() - 1], options) {
            last += 1;
            // A hidden mark before a table or the section end has nothing to
            // join.
            let Some(next) = (last < section_end)
                .then(|| elements.get(last).and_then(BodyElement::as_paragraph))
                .flatten()
            else {
                // Word still sets a hidden-text mark before a table apart:
                // the group ends there.
                if hidden_text_mark
                    && last < section_end
                    && matches!(elements.get(last), Some(BodyElement::Table(_)))
                {
                    before_table = true;
                    joined_by_hidden_text = true;
                    last -= 1;
                    break;
                }
                if windows && last < section_end {
                    if let Some(BodyElement::Table(table)) = elements.get(last) {
                        before_table = true;
                        borrowed = table_first_paragraph(table);
                        last -= 1;
                        break;
                    }
                }
                return;
            };
            // Word starts the page with the next paragraph's own line.
            if (hidden_text_mark || windows)
                && next
                    .properties
                    .as_ref()
                    .is_some_and(|props| props.page_break_before == Some(true))
            {
                if hidden_text_mark {
                    return;
                }
                borrowed = Some(next);
                last -= 1;
                break;
            }
            joined_by_hidden_text |= hidden_text_mark;
            members.push(next);
            hidden_text_mark = self.paragraph_mark_is_hidden_text(next);
        }
        if !members.iter().all(|member| joinable(member)) {
            return;
        }
        let first_shown = members
            .iter()
            .find(|member| {
                shows_text(member, options)
                    && (!joined_by_hidden_text || self.shows_unhidden_text(member))
            })
            .or(members.last())
            .copied()
            .unwrap_or(first);
        let formatting = if joined_by_hidden_text {
            members.last().copied().unwrap_or(first)
        } else if let Some(next) = borrowed {
            next
        } else if windows {
            members.last().copied().unwrap_or(first)
        } else {
            first_shown
        };
        let leaves_nothing = (before_table || borrowed.is_some())
            && !members
                .iter()
                .any(|member| shows_text(member, options) && self.shows_unhidden_text(member));
        let mut properties = formatting.properties.clone();
        // The last member's number shows with the joined paragraph. Word for
        // Mac shows that of the first member with text instead, and none
        // unless both have one or a style separator joins them.
        let mut numbered = (!leaves_nothing).then_some(members.len() - 1);
        if joined_by_hidden_text && !windows {
            let style_separator = self.mark_is_style_separator(first_shown);
            numbered = numbered.and_then(|last| {
                if !style_separator {
                    paragraph_list(members[last])?;
                }
                paragraph_list(first_shown)?;
                members
                    .iter()
                    .position(|member| std::ptr::eq(*member, first_shown))
            });
            let first = first_shown.properties.as_ref();
            let properties = properties.get_or_insert_with(Default::default);
            properties.numbering = numbered
                .and(first)
                .and_then(|first| first.numbering.clone());
            if style_separator {
                properties.indent = first.and_then(|first| first.indent.clone());
            }
        }
        let counted = |members: &[&Paragraph]| {
            members
                .iter()
                .filter(|member| {
                    joined_by_hidden_text && !Self::paragraph_is_entirely_deleted(member)
                })
                .filter_map(|member| paragraph_list(member))
                .collect()
        };
        let counted_numbering = counted(&members[..numbered.unwrap_or(members.len())]);
        let counted_after = numbered.map_or_else(Vec::new, |index| counted(&members[index + 1..]));
        if before_table {
            // 15pt after a paragraph with a hidden mark leaves the table
            // where no space after would.
            let spacing = properties
                .get_or_insert_with(Default::default)
                .spacing
                .get_or_insert_with(Default::default);
            spacing.after = Some(0.0);
            spacing.after_lines = None;
            spacing.after_auto = false;
            spacing.after_auto_setting = Some(false);
        }
        if let Some(props) = properties.as_mut() {
            if !joined_by_hidden_text && borrowed.is_some() {
                props.page_break_before = None;
                props.section = None;
            }
            props.mark_revision = None;
            props.mark_run_properties = members
                .last()
                .and_then(|member| member.properties.as_ref())
                .and_then(|props| props.mark_run_properties.clone());
        }
        if joined_by_hidden_text && !std::ptr::eq(first_shown, formatting) {
            let opening = first_shown.properties.as_ref();
            let before = opening.and_then(|props| props.spacing.as_ref());
            let page_break_before = opening.and_then(|props| props.page_break_before);
            let props = properties.get_or_insert_with(Default::default);
            props.page_break_before = page_break_before;
            if before.is_some() || props.spacing.is_some() {
                let spacing = props.spacing.get_or_insert_with(Default::default);
                spacing.before = before.and_then(|spacing| spacing.before);
                spacing.before_lines = before.and_then(|spacing| spacing.before_lines);
                spacing.before_auto = before.is_some_and(|spacing| spacing.before_auto);
            }
        }
        let formatting_style = formatting
            .properties
            .as_ref()
            .and_then(|props| props.style.as_deref());
        let mut merged = Paragraph {
            runs: Vec::new(),
            properties,
            node_id: first.node_id,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        let mut member_runs = Vec::with_capacity(members.len() - 1);
        let mut text_offset = 0;
        for (position, member) in members.iter().enumerate() {
            if position > 0 {
                member_runs.push(merged.runs.len());
            }
            merged
                .comment_ranges
                .extend(member.comment_ranges.iter().map(|range| CommentRange {
                    id: range.id.clone(),
                    start: range.start + text_offset,
                    end: range.end + text_offset,
                }));
            merged
                .comment_markers
                .extend(member.comment_markers.iter().map(|marker| CommentMarker {
                    id: marker.id.clone(),
                    position: marker.position + text_offset,
                }));
            text_offset += member.runs.iter().map(|run| run.text.len()).sum::<usize>();
            let member_style = member
                .properties
                .as_ref()
                .and_then(|props| props.style.as_deref());
            if joined_by_hidden_text && member_style != formatting_style {
                // The runs keep the character formatting of their own
                // paragraph style under the joined paragraph's.
                merged.runs.extend(member.runs.iter().map(|run| {
                    let mut run = run.clone();
                    run.properties = self.effective_run_properties(member, run.properties.as_ref());
                    run
                }));
            } else {
                merged.runs.extend(member.runs.iter().cloned());
            }
        }
        let unnumbered = joined_by_hidden_text
            && merged
                .properties
                .as_ref()
                .is_none_or(|props| props.numbering.is_none());
        let earlier_line = unnumbered
            .then(|| automatic_line(members[0]))
            .flatten()
            .filter(|line| {
                members[..members.len() - 1]
                    .iter()
                    .all(|member| automatic_line(member) == Some(*line))
                    && automatic_line(formatting).is_some_and(|last| last != *line)
            });
        let member_hashes = members
            .iter()
            .map(|member| self.paragraph_content_hash_cached(member))
            .collect();
        self.paragraph_join_last = Some(element_base + last);
        self.paragraph_join = Some(ParagraphJoin {
            first_element: element,
            merged,
            member_runs,
            member_hashes,
            counted_numbering,
            counted_after,
            leaves_nothing,
            borrows_number: !joined_by_hidden_text && borrowed.is_some(),
            repeats_first_lines: unnumbered,
            earlier_line,
        });
    }

    /// Whether Word lays `paragraph` out without its mark: the mark is
    /// hidden text and hidden text is not shown, or it is in the result of a
    /// field that shows its code. A style separator
    /// (`w:specVanish`) stays joined when it is.
    fn paragraph_mark_is_hidden_text(&self, paragraph: &Paragraph) -> bool {
        mark_may_be_hidden_text(paragraph) && self.mark_run_is_hidden(paragraph)
            || self.field_code_hides_mark(paragraph)
    }

    /// Whether neither the text nor the mark of `paragraph` is shown. Word for
    /// Windows and Mac paints no label for such a list item.
    pub(super) fn paragraph_is_wholly_hidden(&self, paragraph: &Paragraph) -> bool {
        mark_may_be_hidden_text(paragraph)
            && self.mark_run_is_hidden(paragraph)
            && !self.shows_unhidden_text(paragraph)
    }

    fn mark_run_is_hidden(&self, paragraph: &Paragraph) -> bool {
        let mark = paragraph
            .properties
            .as_ref()
            .and_then(|props| props.mark_run_properties.as_ref());
        self.effective_run_properties_rc(paragraph, mark)
            .is_some_and(|mark| {
                mark.vanish == Some(true)
                    && (!self.mark_kinds.hidden_text || mark.spec_vanish == Some(true))
            })
    }

    /// Whether the mark of `paragraph` is a style separator.
    fn mark_is_style_separator(&self, paragraph: &Paragraph) -> bool {
        let mark = paragraph
            .properties
            .as_ref()
            .and_then(|props| props.mark_run_properties.as_ref());
        self.effective_run_properties_rc(paragraph, mark)
            .is_some_and(|mark| mark.spec_vanish == Some(true))
    }

    /// Whether `paragraph` has text that hidden-text formatting leaves shown.
    fn shows_unhidden_text(&self, paragraph: &Paragraph) -> bool {
        paragraph.runs.iter().any(|run| {
            !run.text.is_empty()
                && (self.mark_kinds.hidden_text
                    || !run_properties_are_hidden(
                        self.effective_run_properties_rc(paragraph, run.properties.as_ref())
                            .as_deref(),
                    ))
        })
    }

    /// Renders the join that starts at `body_element_index`, or skips a
    /// later member that its first member has already drawn. `None` when the
    /// paragraph renders on its own.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_paragraph_join_member(
        &mut self,
        options: &Options,
        numbering_part: Option<&NumberingPart>,
        numbering_counter: &mut NumberingCounter,
        deleted_numbering_offsets: &mut RevisionNumberingOffsets,
        paragraph_index: usize,
        body_element_index: usize,
        section_index: usize,
    ) -> Option<Result<(), JsValue>> {
        // Auxiliary stories restart their element indexes at zero. Their
        // paragraphs cannot belong to a pending join in the main body,
        // even if we draw the story in the middle of rendering the join.
        if self.rendering_header_footer_story
            || self.rendering_note_story
            || self.rendering_page_furniture
        {
            return None;
        }
        let head = self
            .paragraph_join
            .as_ref()
            .is_some_and(|join| join.first_element == body_element_index);
        if !head {
            if self
                .paragraph_join_last
                .is_some_and(|last| body_element_index <= last)
            {
                return Some(Ok(()));
            }
            self.forget_paragraph_join(paragraph_index);
            return None;
        }
        let join = self.paragraph_join.take()?;
        let members = join.member_hashes.len();
        count_without_showing(&join.counted_numbering, numbering_part, numbering_counter);
        if join.leaves_nothing {
            self.selection.reset_paragraph_registration(paragraph_index);
            for member in paragraph_index..paragraph_index + members {
                self.selection.set_paragraph_selectable(member, false);
            }
            if !self.measuring_keep_next {
                self.paragraph_join_surfaces
                    .insert(paragraph_index, paragraph_index + members - 1);
            }
            return Some(Ok(()));
        }
        self.joined_render = Some(JoinedRender {
            member_offsets: vec![None; join.member_runs.len()],
            member_hidden: vec![None; join.member_runs.len()],
            member_runs: join.member_runs,
            head_hash: join.member_hashes[0],
            repeats_first_lines: join.repeats_first_lines,
            earlier_line_height_pt: join.earlier_line.and_then(|line| {
                let mut earlier = join.merged.clone();
                earlier
                    .properties
                    .get_or_insert_with(Default::default)
                    .spacing
                    .get_or_insert_with(Default::default)
                    .line = line;
                self.resolve_paragraph_line_height_plan(&earlier)
                    .ok()
                    .map(|(height, _)| height)
            }),
        });
        let counted_by_next = join.borrows_number.then(|| numbering_counter.clone());
        let result = self.render_paragraph_with_numbering(
            &join.merged,
            options,
            numbering_part,
            numbering_counter,
            deleted_numbering_offsets,
            paragraph_index,
            body_element_index,
            section_index,
        );
        if let Some(counter) = counted_by_next {
            *numbering_counter = counter;
        }
        count_without_showing(&join.counted_after, numbering_part, numbering_counter);
        let joined = self.joined_render.take();
        if let Err(error) = result {
            return Some(Err(error));
        }
        let joined = joined?;
        let text_len = self
            .selection
            .paragraphs()
            .get(paragraph_index)
            .map_or(LayoutOffset::ZERO, |layout| layout.text.end());
        let pieces: Vec<(usize, LayoutOffset)> = joined
            .member_offsets
            .iter()
            .enumerate()
            .map(|(member, offset)| {
                let start = offset.map_or(text_len, LayoutOffset::new);
                (paragraph_index + 1 + member, start)
            })
            .collect();
        let hidden = self
            .selection
            .paragraphs()
            .get(paragraph_index)
            .map_or_else(Vec::new, |layout| layout.hidden_text().to_vec());
        self.selection
            .split_joined_paragraph(paragraph_index, &pieces);
        // Each member's own hidden text, in its own offsets.
        let firsts = joined
            .member_hidden
            .iter()
            .map(|first| first.unwrap_or(hidden.len()).min(hidden.len()));
        let bounds: Vec<(usize, LayoutOffset)> = std::iter::once((0, LayoutOffset::ZERO))
            .chain(firsts.zip(pieces.iter().map(|&(_, start)| start)))
            .collect();
        for (member, &(from, start)) in bounds.iter().enumerate() {
            let to = bounds.get(member + 1).map_or(hidden.len(), |next| next.0);
            let own: Vec<HiddenText> = hidden[from..to.max(from)]
                .iter()
                .map(|text| HiddenText {
                    at: text.at.from_start(start),
                    ..*text
                })
                .collect();
            self.selection
                .set_hidden_text(paragraph_index + member, &own);
        }
        if self.incremental_layout_enabled && !self.skip_layout_cache_update {
            // Later members take no space of their own: they end where the
            // joined paragraph ends, so a cache walk lands on the next
            // paragraph after the group.
            let head_entry = self
                .paragraph_layout_cache
                .borrow()
                .get_entry(paragraph_index)
                .filter(|entry| entry.content_hash == joined.head_hash)
                .cloned();
            if let Some(head_entry) = head_entry {
                let mut cache = self.paragraph_layout_cache.borrow_mut();
                for (member, hash) in join.member_hashes.iter().enumerate().skip(1) {
                    let mut entry = head_entry.clone();
                    entry.content_hash = *hash;
                    entry.start_y = entry.end_y;
                    entry.start_page = entry.end_page;
                    entry.start_page_offset_y = entry.end_page_offset_y;
                    entry.start_column = entry.end_column;
                    entry.start_last_line_baseline = entry.end_last_line_baseline;
                    entry.height = 0.0;
                    cache.insert(paragraph_index + member, entry);
                }
            }
        }
        if !self.measuring_keep_next {
            self.paragraph_join_surfaces
                .insert(paragraph_index, paragraph_index + members - 1);
        }
        Some(Ok(()))
    }

    /// A paragraph that renders on its own no longer leads a join it led in
    /// an earlier pass: its former members are selectable again.
    fn forget_paragraph_join(&mut self, paragraph_index: usize) {
        if let Some(last) = self.paragraph_join_surfaces.remove(&paragraph_index) {
            for member in paragraph_index..=last {
                self.selection.set_paragraph_selectable(member, true);
            }
        }
    }

    /// The first surface of the join holding `paragraph`, from the last
    /// render: an edit of any member lays the group out again from there.
    pub(super) fn paragraph_join_owner(&self, paragraph: usize) -> usize {
        first_of_group(&self.paragraph_join_surfaces, paragraph)
    }

    /// The surfaces drawn together with `paragraph`.
    pub(super) fn paragraph_join_group(&self, paragraph: usize) -> std::ops::RangeInclusive<usize> {
        let first = self.paragraph_join_owner(paragraph);
        let last = self
            .paragraph_join_surfaces
            .get(&first)
            .copied()
            .unwrap_or(paragraph);
        first..=last
    }

    /// The first surface whose layout an edit of `paragraph` invalidates:
    /// joined paragraphs and `w:keepNext` groups are laid out together.
    pub(super) fn layout_group_owner(&self, paragraph: usize) -> usize {
        let owner = self.keep_next_group_owner(self.paragraph_join_owner(paragraph));
        self.paragraph_join_owner(owner)
    }

    /// The first surface that an edit can move to another page together with
    /// `paragraph`: [`Self::layout_group_owner`] in the layout before the edit,
    /// also once the edit has started.
    pub(super) fn layout_block_owner(&self, paragraph: usize) -> usize {
        let owner = self.layout_group_owner(paragraph);
        let first = first_of_group(&self.keep_next_groups_before_edit, owner);
        self.paragraph_join_owner(first)
    }
}

#[cfg(test)]
mod tests {
    use super::super::recording_host::recording_renderer;
    use super::super::section_tests::build_docx_with_body;
    use super::*;
    use crate::commands::document_edit::DocumentEditCommand;
    use crate::commands::snapshot_edit::{RunOnceEditCommand, SnapshotEditCommand};
    use crate::commands::{Command, CommandContext, CommandExecutor, HistoryRenderFootprint};
    use crate::word_document::{RevisionSession, WordDocument};
    use jade_docx_layout::selection::{SelectionRange, TextPosition};
    use jade_painter::recording::RecordingPainter;

    const DELETED_MARK: &str = r#"<w:pPr><w:rPr><w:del w:id="1" w:author="A"/></w:rPr></w:pPr>"#;

    /// `numbering-del2` without the list: `Hello` with its mark deleted, two
    /// paragraphs deleted with their marks, `World` with its `W` deleted.
    fn joined_body() -> String {
        let deleted = |text: &str| {
            format!(
                r#"<w:p>{DELETED_MARK}<w:del w:id="2" w:author="A"><w:r><w:delText>{text}</w:delText></w:r></w:del></w:p>"#
            )
        };
        format!(
            r#"<w:p>{DELETED_MARK}<w:r><w:t>Hello</w:t></w:r></w:p>{}{}<w:p><w:del w:id="3" w:author="A"><w:r><w:delText>W</w:delText></w:r></w:del><w:r><w:t>orld</w:t></w:r></w:p><w:p><w:r><w:t>Next</w:t></w:r></w:p>"#,
            deleted("Foo"),
            deleted("Bar"),
        )
    }

    fn load(body: &str) -> WordDocument {
        let data = build_docx_with_body(body);
        futures::executor::block_on(WordDocument::load(&data, &Options::default())).expect("load")
    }

    fn options(render_changes: bool) -> Options {
        Options {
            render_changes,
            ..Options::default()
        }
    }

    fn render(renderer: &mut CanvasRenderer<RecordingPainter>, doc: &WordDocument, changes: bool) {
        let document = doc.document.as_ref().expect("document");
        renderer
            .render(document, &options(changes))
            .expect("render");
    }

    /// `(start, end, left, right)` of a fragment.
    type Fragment = (usize, usize, i64, i64);
    /// A line's top and fragments.
    type Line = (i64, Vec<Fragment>);

    /// Text, line tops and fragment extents of every paragraph surface.
    fn registrations(renderer: &CanvasRenderer<RecordingPainter>) -> Vec<(String, Vec<Line>)> {
        renderer
            .selection
            .paragraphs()
            .iter()
            .map(|paragraph| {
                let lines = paragraph
                    .lines
                    .iter()
                    .map(|line| {
                        let fragments = line
                            .fragments
                            .iter()
                            .map(|fragment| {
                                (
                                    fragment.start.get(),
                                    fragment.end.get(),
                                    fragment.x.round() as i64,
                                    (fragment.x + fragment.width).round() as i64,
                                )
                            })
                            .collect();
                        (line.absolute_top.round() as i64, fragments)
                    })
                    .collect();
                (paragraph.text.to_string(), lines)
            })
            .collect()
    }

    /// The paragraphs that take the caret.
    fn caret_stops(renderer: &CanvasRenderer<RecordingPainter>, count: usize) -> Vec<bool> {
        (0..count)
            .map(|index| {
                let position = TextPosition::new(index, 0);
                renderer.selection.clamp_position(position) == position
            })
            .collect()
    }

    /// Moving a paragraph with recording on deletes it where it was. Undo and
    /// redo have to lay it out again there, wherever the caret is.
    #[test]
    fn history_of_a_recorded_move_leaves_the_caret_stops_of_a_fresh_layout() {
        const PARAGRAPHS: usize = 8;
        let body: String = (0..PARAGRAPHS)
            .map(|index| format!("<w:p><w:r><w:t>line {index}</w:t></w:r></w:p>"))
            .collect();
        let moves = [(1, 1, 3), (1, 2, 5), (0, 0, 2), (4, 4, 1), (3, 4, 2)];
        for (first, last, before) in moves {
            for (caret, redo_edits_again) in
                [(0, false), (PARAGRAPHS - 1, false), (PARAGRAPHS - 1, true)]
            {
                let mut doc = load(&body);
                doc.ensure_roundtrip_xml().expect("XML");
                doc.set_revision_session(Some(RevisionSession {
                    author: Some("A".into()),
                    date: Some("2026-01-01T00:00:00Z".into()),
                    date_utc: None,
                }));
                let mut renderer = recording_renderer();
                let mut executor = CommandExecutor::new();
                render(&mut renderer, &doc, true);
                let mut selection = Some(SelectionRange {
                    anchor: TextPosition::new(caret, 0),
                    focus: TextPosition::new(caret, 0),
                });
                let step = |doc: &mut WordDocument, from: usize, renderer: &mut _, label: &str| {
                    let renderer: &mut CanvasRenderer<RecordingPainter> = renderer;
                    renderer.set_incremental_dirty_from(from);
                    renderer.invalidate_layout_from(from);
                    render(renderer, doc, true);
                    let mut fresh = recording_renderer();
                    render(&mut fresh, doc, true);
                    let count = doc.paragraph_count();
                    let moved = format!("{first}..={last} before {before}");
                    let label = format!("{moved}, caret {caret}, {redo_edits_again}: {label}");
                    assert_eq!(
                        caret_stops(renderer, count),
                        caret_stops(&fresh, count),
                        "{label}"
                    );
                    assert_eq!(registrations(renderer), registrations(&fresh), "{label}");
                };
                for _ in 0..2 {
                    renderer.drop_document_cache();
                    let edit = move |document: &mut WordDocument| {
                        document.recording_by_comparison(&mut None, |document, _| {
                            document.move_body_elements(first, last, before)
                        })
                    };
                    let edit: Box<dyn Command> = if redo_edits_again {
                        let edit = Box::new(move |document: &mut _, _: &mut _| edit(document));
                        Box::new(DocumentEditCommand::new("move", edit))
                    } else {
                        Box::new(RunOnceEditCommand::new("move", move |document| {
                            edit(document)
                        }))
                    };
                    let mut ctx = CommandContext::new(&mut doc, &mut selection);
                    executor.execute(edit, &mut ctx).expect("move");
                    step(&mut doc, 0, &mut renderer, "move");
                }
                for undo in [true, true, false, true, false, false, true, true] {
                    renderer.drop_document_cache();
                    let mut ctx = CommandContext::new(&mut doc, &mut selection);
                    let footprint = if undo {
                        executor.undo_with_footprint(&mut ctx)
                    } else {
                        executor.redo_with_footprint(&mut ctx)
                    };
                    assert_eq!(
                        footprint.expect("history"),
                        Some(HistoryRenderFootprint::Structural)
                    );
                    let changed = executor.step_changed_paragraph(&doc).unwrap_or(caret);
                    let label = if undo { "undo" } else { "redo" };
                    step(&mut doc, changed.min(caret), &mut renderer, label);
                }
            }
        }
    }

    /// What a pass resumes from holds the columns, which the section break
    /// after it sets: they go when that changes.
    #[test]
    fn undoing_a_sections_columns_lays_its_text_out_over_the_page_again() {
        let text = "one two three four five six seven eight nine ten ".repeat(6);
        let text = format!("<w:r><w:t>{text}</w:t></w:r>");
        for break_before_last in [false, true] {
            let section = if break_before_last { "<w:sectPr/>" } else { "" };
            let mut doc = load(&format!(
                "<w:p>{text}</w:p><w:p><w:pPr>{section}</w:pPr>{text}</w:p><w:p>{text}</w:p>"
            ));
            doc.ensure_roundtrip_xml().expect("XML");
            let mut renderer = recording_renderer();
            let mut executor = CommandExecutor::new();
            render(&mut renderer, &doc, false);
            let before = registrations(&renderer);
            let mut selection = None;
            let edit = SnapshotEditCommand::new("columns", move |document| {
                document.set_page_columns_in_section(break_before_last.then_some(0), 2, 20.0, false)
            });
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            executor.execute(Box::new(edit), &mut ctx).expect("columns");
            for undone in [false, true, false, true] {
                renderer.drop_document_cache();
                renderer.set_incremental_dirty_from(0);
                renderer.invalidate_layout_from(0);
                render(&mut renderer, &doc, false);
                let laid_out = registrations(&renderer);
                assert_eq!(
                    laid_out == before,
                    undone,
                    "{break_before_last}: {laid_out:?}"
                );
                let mut ctx = CommandContext::new(&mut doc, &mut selection);
                if undone {
                    executor.redo(&mut ctx).expect("redo");
                } else {
                    executor.undo(&mut ctx).expect("undo");
                }
            }
        }
    }

    #[test]
    fn final_view_draws_a_deleted_paragraph_mark_joined_with_the_next_paragraph() {
        let doc = load(&joined_body());
        let mut renderer = recording_renderer();
        render(&mut renderer, &doc, false);
        let paragraphs = registrations(&renderer);
        let texts: Vec<&str> = paragraphs.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(texts, ["Hello", "", "", "orld", "Next"]);
        let (_, hello) = &paragraphs[0];
        let (_, world) = &paragraphs[3];
        let (_, next) = &paragraphs[4];
        assert_eq!(hello.len(), 1, "{paragraphs:?}");
        assert_eq!(world.len(), 1, "{paragraphs:?}");
        assert_eq!(hello[0].0, world[0].0, "one line: {paragraphs:?}");
        assert!(next[0].0 > hello[0].0, "{paragraphs:?}");
        // `orld` continues right after `Hello`, in its own offsets.
        let hello_end = hello[0].1.last().expect("Hello fragment").3;
        let world_fragment = world[0].1.first().expect("orld fragment");
        assert_eq!((world_fragment.0, world_fragment.2), (0, hello_end));
        assert_eq!(world[0].1.last().expect("orld").1, 4);
        // The deleted paragraphs keep an empty line at the join, which
        // clicks pass over.
        for index in [1, 2] {
            let (_, lines) = &paragraphs[index];
            assert_eq!(lines.len(), 1);
            assert!(lines[0].1.is_empty());
            assert_eq!(lines[0].0, hello[0].0);
        }
        let selection = &renderer.selection;
        let line = &selection.paragraphs()[0].lines[0];
        let y = line.absolute_top + line.height / 2.0;
        let click_at = |paragraph: usize, offset: usize| {
            selection.paragraphs()[paragraph].lines[0]
                .fragments
                .iter()
                .find_map(|fragment| {
                    fragment
                        .glyphs
                        .iter()
                        .find(|glyph| glyph.start == LayoutOffset::new(offset))
                        .map(|glyph| fragment.x + glyph.x + glyph.width * 0.2)
                })
                .expect("target glyph")
        };
        assert_eq!(
            selection.hit_test(click_at(3, 1), y),
            // Past the `W` the view hides.
            Some(TextPosition::new(3, 2))
        );
        assert_eq!(
            selection.hit_test(click_at(0, 4), y),
            Some(TextPosition::new(0, 4))
        );
    }

    #[test]
    fn a_join_at_the_end_of_the_body_does_not_hide_the_footer() {
        let footer = load("<w:p><w:r><w:t>Footer</w:t></w:r></w:p>");
        let footer_body = footer.document.as_ref().unwrap().body.clone().unwrap();
        let doc = load(&format!(
            "<w:p>{DELETED_MARK}<w:r><w:t>Left</w:t></w:r></w:p>\
             <w:p><w:r><w:t>Right</w:t></w:r></w:p>"
        ));
        let mut renderer = recording_renderer();
        renderer.footer_body = Some(Rc::new(footer_body));
        renderer.set_auxiliary_story_capture_enabled(true);
        render(&mut renderer, &doc, false);
        assert!(renderer
            .auxiliary_story_debug_lines()
            .iter()
            .any(|line| line.story == "footer" && line.line.text == "Footer"));
    }

    #[test]
    fn markup_view_keeps_every_paragraph_mark() {
        let doc = load(&joined_body());
        let mut renderer = recording_renderer();
        render(&mut renderer, &doc, true);
        let paragraphs = registrations(&renderer);
        let tops: Vec<i64> = paragraphs.iter().map(|(_, lines)| lines[0].0).collect();
        assert!(
            tops.windows(2).all(|pair| pair[0] < pair[1]),
            "{paragraphs:?}"
        );
        assert_eq!(paragraphs[0].0, "Hello");
        assert_eq!(paragraphs[3].0, "World");
    }

    /// An edit of a later member lays the whole join out again, as a fresh
    /// render of the edited document does, and so does switching views.
    #[test]
    fn editing_a_joined_paragraph_matches_a_fresh_render() {
        let mut doc = load(&joined_body());
        let mut renderer = recording_renderer();
        render(&mut renderer, &doc, false);
        render(&mut renderer, &doc, true);
        render(&mut renderer, &doc, false);
        let mut fresh = recording_renderer();
        render(&mut fresh, &doc, false);
        assert_eq!(registrations(&renderer), registrations(&fresh));

        for (paragraph, text) in [(3, "orld and more"), (0, "Hello there")] {
            renderer.drop_document_cache();
            let run = doc
                .paragraph_mut(paragraph)
                .and_then(|paragraph| paragraph.runs.last_mut())
                .expect("run");
            run.text = text.into();
            renderer.set_incremental_dirty_from(paragraph);
            render(&mut renderer, &doc, false);
            let mut fresh = recording_renderer();
            render(&mut fresh, &doc, false);
            assert_eq!(
                registrations(&renderer),
                registrations(&fresh),
                "after editing paragraph {paragraph}"
            );
        }
        let paragraphs = registrations(&renderer);
        assert_eq!(paragraphs[0].0, "Hello there");
        assert_eq!(paragraphs[3].0, "orld and more");
        assert_eq!(paragraphs[0].1[0].0, paragraphs[3].1[0].0);
    }

    /// Accepting the deleted marks joins the paragraphs in the model, and the
    /// joined paragraph no longer carries the mark revision.
    #[test]
    fn deciding_a_deleted_mark_updates_the_model() {
        let mut doc = load(&joined_body());
        let mark = |doc: &WordDocument, index: usize| {
            doc.paragraph(index)
                .and_then(|paragraph| paragraph.properties.as_ref())
                .and_then(|props| props.mark_revision.as_ref())
                .map(|mark| mark.kind.clone())
        };
        assert_eq!(mark(&doc, 0), Some(RevisionKind::Deleted));
        doc.reject_revisions(None, None, None, None)
            .expect("reject");
        assert!((0..doc.paragraph_count()).all(|index| mark(&doc, index).is_none()));

        let mut doc = load(&joined_body());
        doc.accept_revisions(None, None, None, None)
            .expect("accept");
        assert!((0..doc.paragraph_count()).all(|index| mark(&doc, index).is_none()));
        let mut renderer = recording_renderer();
        render(&mut renderer, &doc, false);
        let texts: Vec<String> = registrations(&renderer)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert_eq!(texts, ["Helloorld", "Next"]);
    }

    /// A host configures a decoration from each paragraph's own text. It is
    /// drawn on that paragraph's part of the joined line.
    #[test]
    fn decorations_are_drawn_on_joined_paragraphs() {
        use crate::plugins::{DecoratedRange, DecorationPlugin, DecorationStyle};
        use jade_painter::recording::Op;
        struct HostPlugin;
        impl DecorationPlugin for HostPlugin {
            fn name(&self) -> &str {
                "host"
            }
            fn decorate(&self, _text: &str) -> Vec<DecoratedRange> {
                Vec::new()
            }
        }
        let doc = load(&joined_body());
        let document = doc.document.as_ref().expect("document");
        let painter = RecordingPainter::new();
        let host = super::super::recording_host::RecordingHost {
            painter: painter.clone(),
        };
        let mut renderer =
            CanvasRenderer::with_host(Box::new(host), false).expect("recording renderer");
        renderer.register_plugin(Box::new(HostPlugin));
        renderer.render(document, &options(false)).expect("render");
        let asked = renderer.take_pending_decorations();
        for (text, color) in [("Hello", "#aa0001"), ("World", "#aa0002")] {
            assert!(asked.iter().any(|asked| asked == text), "{asked:?}");
            // `orld` of `World` is shown; the mark covers all of it.
            renderer.apply_decoration_result(
                text.into(),
                vec![DecoratedRange {
                    start: 0,
                    end: text.len(),
                    style: DecorationStyle::Highlight {
                        color: color.into(),
                    },
                }],
            );
        }
        let texts = ["Hello".to_string(), "World".to_string()];
        assert!(renderer.invalidate_render_cache_for_decoration_texts(&texts) > 0);
        renderer.mark_full_repaint();
        painter.clear();
        renderer.render(document, &options(false)).expect("render");
        let mut fill = String::new();
        let mut marks = Vec::new();
        for op in painter.ops() {
            match op {
                Op::SetFillStyle(style) => fill = style,
                Op::FillRect(x, _, width, _) if fill.starts_with("#aa000") => {
                    marks.push((fill.clone(), x, x + width));
                }
                _ => {}
            }
        }
        let caret = |paragraph, offset| {
            renderer
                .caret_metrics_at(TextPosition::new(paragraph, offset))
                .expect("caret")
                .x
        };
        let want = [
            ("#aa0001".to_string(), caret(0, 0), caret(0, 5)),
            ("#aa0002".to_string(), caret(3, 1), caret(3, 5)),
        ];
        assert_eq!(marks.len(), 2, "{marks:?}");
        for (mark, want) in marks.iter().zip(&want) {
            assert_eq!(mark.0, want.0);
            assert!(
                (mark.1 - want.1).abs() < 1.0 && (mark.2 - want.2).abs() < 1.0,
                "{mark:?} is not {want:?}"
            );
        }
    }

    /// The page break in the first of two joined paragraphs draws the next
    /// page's header, a story of its own, before the second is laid out.
    #[test]
    fn a_header_drawn_between_joined_paragraphs_is_not_one_of_them() {
        use crate::plugins::{DecoratedRange, DecorationPlugin};
        struct HostPlugin;
        impl DecorationPlugin for HostPlugin {
            fn name(&self) -> &str {
                "host"
            }
            fn decorate(&self, _text: &str) -> Vec<DecoratedRange> {
                Vec::new()
            }
        }
        // `Hello`, a page break, and `World`, with an empty header.
        let data = include_bytes!("../../../../public/fixtures/hello.docx");
        let mut doc = futures::executor::block_on(WordDocument::load(data, &Options::default()))
            .expect("load");
        doc.set_revision_session(Some(crate::word_document::RevisionSession {
            author: Some("A".into()),
            date: None,
            date_utc: None,
        }));
        crate::headless_api::apply_headless_commands_with_executor_to_document(
            &mut doc,
            &mut crate::commands::CommandExecutor::new(),
            None,
            &jade_docx_headless_api::HeadlessEditRequest {
                commands: vec![serde_json::from_value(serde_json::json!({
                    "type": "delete_text", "paragraph": 1, "offset": 0,
                    "direction": "backward", "count": 1,
                }))
                .expect("command")],
            },
        )
        .expect("backspace");
        let mut renderer = recording_renderer();
        renderer.register_plugin(Box::new(HostPlugin));
        renderer.sync_document_header_footer_stories(&doc);
        render(&mut renderer, &doc, false);
        let texts: Vec<_> = (renderer.selection.paragraphs().iter())
            .map(|paragraph| paragraph.text.as_str().to_string())
            .collect();
        assert_eq!(texts, ["Hello\u{c}", "World"]);
        let mut pending = renderer.take_pending_decorations();
        pending.sort();
        assert_eq!(pending, texts);
    }

    fn with_platform<T>(
        platform: jade_docx_layout::line_metrics::WordLayoutPlatform,
        body: impl FnOnce() -> T,
    ) -> T {
        let saved = jade_docx_layout::line_metrics::word_layout_platform();
        jade_docx_layout::line_metrics::set_word_layout_platform(platform);
        let result = body();
        jade_docx_layout::line_metrics::set_word_layout_platform(saved);
        result
    }

    /// Text and first-line top (px) and left edge of every paragraph surface
    /// that has a line.
    fn rendered(body: &str) -> Vec<(String, i64, i64)> {
        let doc = load(body);
        let mut renderer = recording_renderer();
        // Hidden text is not shown.
        let options = Options {
            show_formatting_marks: false,
            ..options(false)
        };
        renderer
            .render(doc.document.as_ref().expect("document"), &options)
            .expect("render");
        registrations(&renderer)
            .into_iter()
            .filter_map(|(text, lines)| {
                let (top, fragments) = lines.first()?.clone();
                Some((
                    text,
                    top,
                    fragments.first().map_or(0, |fragment| fragment.2),
                ))
            })
            .collect()
    }

    const HIDDEN_MARK: &str = r#"<w:rPr><w:vanish/></w:rPr>"#;

    fn spaced(properties: &str, mark: &str, runs: &str) -> String {
        format!(r#"<w:p><w:pPr>{properties}{mark}</w:pPr>{runs}</w:p>"#)
    }

    fn text_run(text: &str) -> String {
        format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    }

    /// Word 16.0.19127.20936 for Windows sets a paragraph whose mark is
    /// hidden text on the line of the next paragraph
    /// (`word-windows-feature-hidden-paragraph-mark`), with the next
    /// paragraph's indent and the first paragraph's space before.
    #[test]
    fn hidden_text_mark_joins_the_next_paragraph() {
        use jade_docx_layout::line_metrics::WordLayoutPlatform;
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            let body = format!(
                "{}{}{}{}",
                spaced("", "", &text_run("Top")),
                spaced(
                    r#"<w:spacing w:before="200" w:after="600"/><w:ind w:left="1440"/>"#,
                    HIDDEN_MARK,
                    &text_run("First. ")
                ),
                spaced(
                    r#"<w:spacing w:before="800" w:after="0"/><w:ind w:left="720"/>"#,
                    "",
                    &text_run("Second.")
                ),
                spaced("", "", &text_run("Next")),
            );
            let joined = with_platform(platform, || rendered(&body));
            // `First. ` at 10pt before from its own paragraph and the 36pt
            // indent of `Second.`, which follows it on the line.
            let plain = with_platform(platform, || {
                rendered(&format!(
                    "{}{}{}",
                    spaced("", "", &text_run("Top")),
                    spaced(
                        r#"<w:spacing w:before="200" w:after="0"/><w:ind w:left="720"/>"#,
                        "",
                        &text_run("First. Second.")
                    ),
                    spaced("", "", &text_run("Next")),
                ))
            });
            let texts: Vec<&str> = joined.iter().map(|line| line.0.as_str()).collect();
            assert_eq!(texts, ["Top", "First. ", "Second.", "Next"]);
            assert_eq!(joined[0], plain[0]);
            assert_eq!(joined[1].1, plain[1].1, "{joined:?} {plain:?}");
            assert_eq!(joined[1].2, plain[1].2, "{joined:?} {plain:?}");
            assert_eq!(joined[2].1, plain[1].1, "{joined:?} {plain:?}");
            assert!(joined[2].2 > joined[1].2, "{joined:?}");
            assert_eq!(joined[3], plain[2], "{joined:?} {plain:?}");
        }
    }

    /// A paragraph hidden with its mark leaves no line and no spacing
    /// (`word-windows-feature-hidden-whole-paragraph`); `w:specVanish` alone
    /// and a next paragraph that starts a page keep the mark.
    #[test]
    fn hidden_paragraph_with_hidden_mark_takes_no_space() {
        use jade_docx_layout::line_metrics::WordLayoutPlatform;
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            let hidden_run = r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>Hidden</w:t></w:r>"#;
            let document = |middle: &str| {
                format!(
                    "{}{middle}{}",
                    spaced("", "", &text_run("Top")),
                    spaced("", "", &text_run("Next")),
                )
            };
            let rendered_on =
                |middle: &str| with_platform(platform, || rendered(&document(middle)));
            let without = rendered_on("");
            let hidden = rendered_on(&spaced(
                r#"<w:spacing w:before="480" w:after="480"/>"#,
                HIDDEN_MARK,
                hidden_run,
            ));
            assert_eq!(hidden.first(), without.first(), "{hidden:?}");
            assert_eq!(hidden.last(), without.last(), "{hidden:?}");

            let spec_vanish = rendered_on(&spaced(
                "",
                r#"<w:rPr><w:specVanish/></w:rPr>"#,
                &text_run("Kept"),
            ));
            assert!(spec_vanish[1].1 < spec_vanish[2].1, "{spec_vanish:?}");

            let page_start = with_platform(platform, || {
                rendered(&format!(
                    "{}{}",
                    spaced("", HIDDEN_MARK, &text_run("First")),
                    spaced("<w:pageBreakBefore/>", "", &text_run("Second")),
                ))
            });
            assert_ne!(page_start[0].1, page_start[1].1, "{page_start:?}");
        }
    }

    /// Word 16.0.19127.20936 for Windows ends a paragraph whose mark is
    /// hidden text before a table, without its space after: with 5pt before
    /// and 15pt after the table's first line is 13.8pt below the
    /// paragraph's, where a shown mark leaves 28.8pt. A paragraph hidden
    /// with its mark leaves nothing there (the table follows the lead
    /// paragraph at 13.8pt whatever spacing the hidden one has).
    #[test]
    fn hidden_mark_before_a_table_ends_its_paragraph_without_space_after() {
        use jade_docx_layout::line_metrics::WordLayoutPlatform;
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            const TABLE: &str = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
            let document = |before_table: &str| {
                format!(
                    "{}{before_table}{TABLE}{}",
                    spaced("", "", &text_run("Top")),
                    spaced("", "", &text_run("Next")),
                )
            };
            let rendered_with =
                |before_table: &str| with_platform(platform, || rendered(&document(before_table)));
            let hidden_mark = rendered_with(&spaced(
                r#"<w:spacing w:before="100" w:after="300"/>"#,
                HIDDEN_MARK,
                &text_run("Text"),
            ));
            let no_space_after = rendered_with(&spaced(
                r#"<w:spacing w:before="100" w:after="0"/>"#,
                "",
                &text_run("Text"),
            ));
            assert_eq!(hidden_mark, no_space_after);
            let shown_mark = rendered_with(&spaced(
                r#"<w:spacing w:before="100" w:after="300"/>"#,
                "",
                &text_run("Text"),
            ));
            assert_eq!(shown_mark[2].1 - hidden_mark[2].1, 20, "{shown_mark:?}");

            // Two paragraphs with hidden marks join; the table still follows.
            let two = rendered_with(&format!(
                "{}{}",
                spaced(
                    r#"<w:spacing w:before="100" w:after="300"/>"#,
                    HIDDEN_MARK,
                    &text_run("Te")
                ),
                spaced(
                    r#"<w:spacing w:before="500" w:after="200"/>"#,
                    HIDDEN_MARK,
                    &text_run("xt")
                ),
            ));
            assert_eq!(two[1].1, hidden_mark[1].1, "{two:?}");
            assert_eq!(two[2].1, two[1].1, "{two:?}");
            assert_eq!(two[3..], hidden_mark[2..], "{two:?}");

            let hidden_run = r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>Hidden</w:t></w:r>"#;
            let hidden = rendered_with(&spaced(
                r#"<w:spacing w:before="480" w:after="480"/>"#,
                HIDDEN_MARK,
                hidden_run,
            ));
            assert_eq!(hidden, rendered_with(""));
        }
    }

    /// Top and left edge (px) of every line of every paragraph surface.
    fn surface_lines(body: &str) -> Vec<Vec<(i64, i64)>> {
        let doc = load(body);
        let mut renderer = recording_renderer();
        let options = Options {
            show_formatting_marks: false,
            ..options(false)
        };
        renderer
            .render(doc.document.as_ref().expect("document"), &options)
            .expect("render");
        registrations(&renderer)
            .into_iter()
            .map(|(_, lines)| {
                lines
                    .into_iter()
                    .filter_map(|(top, fragments)| Some((top, fragments.first()?.2)))
                    .collect()
            })
            .collect()
    }

    /// Word 16.0.19127.20936 for Windows sets every line that starts before
    /// the last joined paragraph as a first line: at the first-line position
    /// of the last paragraph's indent and with the space before again (7pt
    /// before: the first paragraph's second line 20.7pt below its first at a
    /// 13.8pt pitch).
    #[test]
    fn lines_before_the_last_joined_paragraph_are_first_lines_on_windows() {
        use jade_docx_layout::line_metrics::WordLayoutPlatform;
        let words = "alpha theta omicron chi epsilon mu tau beta iota pi psi zeta nu ".repeat(4);
        let document = |first: &str, second: &str| {
            format!(
                "{}{}{}{}",
                spaced("", "", &text_run("Top")),
                spaced(first, HIDDEN_MARK, &text_run(&words)),
                spaced(second, "", &text_run(&words)),
                spaced("", "", &text_run("Next")),
            )
        };
        let indented = document(
            r#"<w:spacing w:before="140" w:after="260"/><w:ind w:left="600" w:firstLine="300"/>"#,
            r#"<w:spacing w:before="460" w:after="340"/><w:ind w:left="1500" w:hanging="400"/>"#,
        );
        let windows = with_platform(WordLayoutPlatform::Windows, || surface_lines(&indented));
        let (first, second) = (&windows[1], &windows[2]);
        assert!(first.len() >= 3 && second.len() >= 3, "{windows:?}");
        // 1500 - 400 twips from the 1in margin, and 1500 twips after.
        let first_line_left = first[0].1;
        assert!(
            first.iter().all(|line| line.1 == first_line_left),
            "{windows:?}"
        );
        let last = second[second.len() - 1];
        assert!(
            (26..=27).contains(&(last.1 - first_line_left)),
            "{windows:?}"
        );
        let pitch = last.0 - second[second.len() - 2].0;
        for lines in first.windows(2) {
            // 7pt before: 9.33px.
            let step = lines[1].0 - lines[0].0 - pitch;
            assert!((8..=10).contains(&step), "{windows:?}");
        }

        // Word for Mac 16.118 sets only the first as one.
        let mac = with_platform(WordLayoutPlatform::Mac, || surface_lines(&indented));
        let lines = &mac[1];
        assert!((26..=27).contains(&(lines[1].1 - lines[0].1)), "{mac:?}");
        assert_eq!(lines[1].1, lines[2].1, "{mac:?}");
        let step = lines[2].0 - lines[1].0;
        assert!((lines[1].0 - lines[0].0 - step).abs() <= 1, "{mac:?}");
    }

    #[test]
    fn repeated_list_labels_keep_the_space_suffix_on_wrapped_lines_before_a_deleted_tail() {
        use jade_docx_layout::line_metrics::WordLayoutPlatform;
        with_platform(WordLayoutPlatform::Windows, || {
            let numbering=NumberingPart::from_xml(
                r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
                    <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0">
                        <w:start w:val="1"/><w:numFmt w:val="decimalFullWidth"/>
                        <w:suff w:val="space"/><w:lvlText w:val="第%1項"/>
                        <w:pPr><w:ind w:left="1440" w:hanging="1440"/></w:pPr>
                    </w:lvl></w:abstractNum>
                    <w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>
                </w:numbering>"#,
            ).expect("numbering");
            let list = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr>"#;
            let doc = load(&format!(
                r#"<w:p><w:pPr>{list}<w:rPr><w:del w:id="1" w:author="A"/></w:rPr></w:pPr>
                  <w:r><w:t>{}</w:t></w:r></w:p>
                  <w:p><w:pPr>{list}</w:pPr><w:del w:id="2" w:author="A">
                  <w:r><w:delText>海</w:delText></w:r></w:del></w:p>"#,
                "森と光".repeat(72),
            ));
            let mut renderer = recording_renderer();
            renderer
                .render_with_numbering(
                    doc.document.as_ref().unwrap(),
                    &options(false),
                    Some(&numbering),
                    None,
                    None,
                    None,
                )
                .expect("joined list");
            let paragraphs = renderer.selection.paragraphs();
            let lines = &paragraphs[0].lines;
            assert!(lines.len() >= 3);
            assert!(lines
                .iter()
                .all(|line| (line.start_x - lines[0].start_x).abs() < 0.01));
        });
    }

    /// Word 16.0.19127.20936 for Windows shows the number of the last
    /// paragraph a hidden mark joins and counts every numbered one: the
    /// first of three list items joined to the second is numbered 2 and the
    /// third 3; joined to an unnumbered paragraph it shows no number and the
    /// next item is 2.
    #[test]
    fn numbered_paragraphs_joined_by_a_hidden_mark_all_count() {
        use jade_docx_layout::line_metrics::WordLayoutPlatform;
        const NUMBERED: &str = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#;
        let numbering = NumberingPart::from_xml(
            r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
              <w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0">
                <w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/>
                <w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr>
              </w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
            </w:numbering>"#,
        )
        .expect("numbering");
        let numbers = |platform, body: &str| {
            with_platform(platform, || {
                let doc = load(body);
                let mut renderer = recording_renderer();
                renderer.set_auxiliary_story_capture_enabled(true);
                let options = Options {
                    show_formatting_marks: false,
                    ..options(false)
                };
                renderer
                    .render_with_numbering(
                        doc.document.as_ref().expect("document"),
                        &options,
                        Some(&numbering),
                        None,
                        None,
                        None,
                    )
                    .expect("render");
                renderer
                    .auxiliary_story_debug_lines()
                    .iter()
                    .filter(|line| line.story == "numbering")
                    .map(|line| line.line.text.trim().to_string())
                    .collect::<Vec<_>>()
            })
        };
        let all_numbered = format!(
            "{}{}{}",
            spaced(NUMBERED, HIDDEN_MARK, &text_run("First. ")),
            spaced(NUMBERED, "", &text_run("Second.")),
            spaced(NUMBERED, "", &text_run("Third.")),
        );
        assert_eq!(
            numbers(WordLayoutPlatform::Windows, &all_numbered),
            ["2.", "3."]
        );
        let first_numbered = format!(
            "{}{}{}",
            spaced(NUMBERED, HIDDEN_MARK, &text_run("First. ")),
            spaced("", "", &text_run("Second.")),
            spaced(NUMBERED, "", &text_run("Third.")),
        );
        assert_eq!(
            numbers(WordLayoutPlatform::Windows, &first_numbered),
            ["2."]
        );

        // Word for Mac 16.118 shows the first number instead, and none when
        // only one of the two is numbered.
        assert_eq!(
            numbers(WordLayoutPlatform::Mac, &all_numbered),
            ["1.", "3."]
        );
        assert_eq!(numbers(WordLayoutPlatform::Mac, &first_numbered), ["2."]);
        let last_numbered = format!(
            "{}{}{}",
            spaced("", HIDDEN_MARK, &text_run("First. ")),
            spaced(NUMBERED, "", &text_run("Second.")),
            spaced(NUMBERED, "", &text_run("Third.")),
        );
        assert_eq!(numbers(WordLayoutPlatform::Mac, &last_numbered), ["2."]);
        // A style separator shows it whatever the last paragraph has.
        let separator = HIDDEN_MARK.replace("<w:vanish/>", "<w:vanish/><w:specVanish/>");
        let separated = first_numbered.replace(HIDDEN_MARK, &separator);
        assert_ne!(separated, first_numbered);
        assert_eq!(numbers(WordLayoutPlatform::Mac, &separated), ["1.", "2."]);
    }
}
