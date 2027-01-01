use super::*;
use std::collections::VecDeque;

#[cfg(test)]
mod topology_tests;

/// The first surface of the group that holds `paragraph`, which leads itself
/// when none does. `groups` maps the first surface of each to its last.
pub(super) fn first_of_group(
    groups: &std::collections::BTreeMap<usize, usize>,
    paragraph: usize,
) -> usize {
    groups
        .range(..=paragraph)
        .next_back()
        .filter(|(_, last)| paragraph <= **last)
        .map_or(paragraph, |(first, _)| *first)
}

/// What [`CanvasRenderer::measure_elements_height`] measures.
#[derive(Clone, Copy, Debug)]
pub(super) enum Measure {
    /// A keepNext group: up to the lines of its tail that cannot split.
    GroupHead,
    /// All paragraphs before a drawing's anchor must fit in full. At
    /// the anchor, apply the usual keepNext and widow constraints.
    Anchor { offset: usize, past: f64 },
    /// Every element whole, stopping once the height is past `past`.
    Whole { past: f64 },
    /// As [`Self::Whole`], counting every line of a paragraph that may
    /// split: the height columns share out when they balance.
    EveryLine { past: f64 },
}

#[derive(PartialEq, Eq)]
pub(super) struct BandPlacement {
    first: usize,
    last: usize,
    page: usize,
    column: usize,
    section: usize,
    paragraph: usize,
    y: u64,
    baseline: u64,
    trailing_spacing: Option<((usize, usize), u64, u64, bool)>,
    page_origin: u64,
    page_started: bool,
    body_top: u64,
    body_bottom: u64,
    column_x: u64,
    column_width: u64,
    device_scale: u64,
}

struct BandMeasurement {
    placement: BandPlacement,
    counter: NumberingCounter,
    deleted: RevisionNumberingOffsets,
    height: f64,
}

#[derive(Default)]
pub(super) struct BandMeasurements(VecDeque<BandMeasurement>);

impl BandMeasurements {
    pub(super) fn record(
        &mut self,
        placement: BandPlacement,
        counter: &NumberingCounter,
        deleted: &RevisionNumberingOffsets,
        height: f64,
    ) {
        self.0.push_back(BandMeasurement {
            placement,
            counter: counter.clone(),
            deleted: deleted.clone(),
            height,
        });
    }

    pub(super) fn for_text_groups(mut self, elements: &[BodyElement]) -> Option<Self> {
        self.0.retain(|measurement| {
            elements[measurement.placement.first..=measurement.placement.last]
                .iter()
                .all(|element| {
                    element.as_paragraph().is_some_and(|paragraph| {
                        paragraph.properties.as_ref().is_none_or(|props| {
                            props.frame.is_none()
                                && props.drop_cap.is_none()
                                && props.mark_revision.is_none()
                        }) && paragraph.comment_ranges.is_empty()
                            && paragraph.comment_markers.is_empty()
                            && paragraph.runs.iter().all(|run| {
                                run.image.is_none()
                                    && run.text_box.is_none()
                                    && run.math.is_none()
                                    && run.field.is_none()
                                    && run.note_separator.is_none()
                                    && run.comment_reference_ids.is_empty()
                                    && run.footnote_reference_ids.is_empty()
                                    && run.endnote_reference_ids.is_empty()
                                    && !run.has_footnote_ref
                                    && !run.has_endnote_ref
                            })
                    })
                })
        });
        (!self.0.is_empty()).then_some(self)
    }

    pub(super) fn take_height(
        &mut self,
        placement: &BandPlacement,
        counter: &NumberingCounter,
        deleted: &RevisionNumberingOffsets,
    ) -> Option<f64> {
        while self.0.front()?.placement.first < placement.first {
            self.0.pop_front();
        }
        self.0
            .pop_front_if(|measurement| measurement.placement.first == placement.first)
            .filter(|measurement| {
                measurement.placement == *placement
                    && measurement.counter == *counter
                    && measurement.deleted == *deleted
            })
            .map(|measurement| measurement.height)
    }
}

/// Source topology only. Explicit breaks and section boundaries retain priority.
pub(super) fn group_end(
    elements: &[BodyElement],
    start: usize,
    section_end: usize,
) -> Option<usize> {
    let mut index = start;
    loop {
        let paragraph = elements.get(index)?.as_paragraph()?;
        let keep_next = paragraph
            .properties
            .as_ref()
            .and_then(|props| props.keep_next)
            .unwrap_or(false);
        // An unlinked first paragraph cannot start a group, regardless of
        // explicit breaks in its text.
        if index == start && !keep_next {
            return None;
        }
        if paragraph.runs.iter().any(|run| {
            run.text
                .contains([PAGE_BREAK_CHAR, jade_docx_reader::COLUMN_BREAK_CHAR])
        }) {
            return if index > start { Some(index - 1) } else { None };
        }
        if !keep_next {
            return (index > start).then_some(index);
        }
        let next = index + 1;
        if next >= section_end {
            return (index > start).then_some(index);
        }
        let next_paragraph = match elements.get(next) {
            Some(BodyElement::Paragraph(paragraph)) => paragraph,
            Some(BodyElement::Table(table))
                if !table.rows.is_empty() && !table::table_floats(table) =>
            {
                return Some(next);
            }
            _ => return (index > start).then_some(index),
        };
        if next_paragraph
            .properties
            .as_ref()
            .and_then(|props| props.page_break_before)
            .unwrap_or(false)
        {
            return (index > start).then_some(index);
        }
        index = next;
    }
}

impl<P: Painter> CanvasRenderer<P>
where
    P::Error: PainterError,
{
    pub(super) fn band_keep_next_placement(
        &self,
        first: usize,
        last: usize,
        section: usize,
        body_top: f64,
    ) -> BandPlacement {
        BandPlacement {
            first,
            last,
            page: self.current_page_number,
            column: self.column_index,
            section,
            paragraph: self.paragraph_counter,
            y: self.current_y.to_bits(),
            baseline: self.last_line_baseline.to_bits(),
            trailing_spacing: self.trailing_spacing_after.map(|tail| {
                (
                    tail.flow,
                    tail.end_y.to_bits(),
                    tail.amount.to_bits(),
                    tail.border_box_crossed_flow,
                )
            }),
            page_origin: self.page_offset_y.to_bits(),
            page_started: self.current_page_started_this_pass,
            body_top: body_top.to_bits(),
            body_bottom: self.effective_body_bottom().to_bits(),
            column_x: self.current_column_x().to_bits(),
            column_width: self.current_column_width().to_bits(),
            device_scale: self.host.device_pixel_ratio().to_bits(),
        }
    }

    pub(super) fn keep_next_group_owner(&self, paragraph: usize) -> usize {
        first_of_group(&self.keep_next_group_surfaces, paragraph)
    }

    /// The paragraph a table's kept last row stays with: the next one in the
    /// same section, unless it starts a page itself.
    pub(super) fn kept_paragraph_below(&self, table_index: usize) -> Option<BodyElement> {
        let document = self.last_document.as_ref()?;
        let index = table_index.checked_add(1)?;
        let element = document.body.as_ref()?.elements.get(index)?;
        let paragraph = element.as_paragraph()?;
        let starts_page = paragraph
            .properties
            .as_ref()
            .and_then(|props| props.page_break_before)
            .unwrap_or(false)
            || paragraph.runs.iter().any(|run| {
                run.text
                    .contains([PAGE_BREAK_CHAR, jade_docx_reader::COLUMN_BREAK_CHAR])
            });
        let starts_section = document
            .sections
            .iter()
            .any(|section| section.start == index);
        (!starts_page && !starts_section).then(|| element.clone())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn measure_keep_next_group(
        &mut self,
        elements: &[BodyElement],
        options: &Options,
        numbering_part: Option<&NumberingPart>,
        counter: &NumberingCounter,
        deleted: &RevisionNumberingOffsets,
        first_element: usize,
        section: usize,
    ) -> Result<f64, JsValue> {
        self.measure_elements_height(
            elements,
            options,
            numbering_part,
            counter,
            deleted,
            first_element,
            section,
            Measure::GroupHead,
        )
    }

    /// How tall `elements` lay out from here in the current column, with no
    /// page or column breaks: a keepNext group as far as its tail's first
    /// lines ([`Measure::GroupHead`]), or whole until past a height
    /// ([`Measure::Whole`]).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn measure_elements_height(
        &mut self,
        elements: &[BodyElement],
        options: &Options,
        numbering_part: Option<&NumberingPart>,
        counter: &NumberingCounter,
        deleted: &RevisionNumberingOffsets,
        first_element: usize,
        section: usize,
        measure: Measure,
    ) -> Result<f64, JsValue> {
        let mut measurer = self
            .keep_next_measurer
            .take()
            .unwrap_or_else(|| Box::new(Self::with_preconfigured_host(None, false, Some(self))));
        // Direct body measurement bypasses the normal render-entry reset.
        // The previous group has returned and dropped all scratch borrows.
        measurer.render_pass_arena.borrow_mut().reset();
        // Object diagnostics belong to this group, not the reusable helper.
        measurer.object_debug_regions.borrow_mut().clear();
        measurer.page_width = self.page_width;
        measurer.page_height = self.page_height;
        measurer.margin_left = self.margin_left;
        measurer.margin_right = self.margin_right;
        measurer.margin_top = self.margin_top;
        measurer.margin_bottom = self.margin_bottom;
        measurer.header_distance = self.header_distance;
        measurer.footer_distance = self.footer_distance;
        measurer.fixed_page_margins = self.active_section_fixed_page_margins();
        measurer.current_page_number = self.current_page_number;
        measurer.page_offset_y = self.page_offset_y;
        measurer.column_layout = self.column_layout.clone();
        measurer.column_index = self.column_index;
        measurer
            .header_content_heights
            .clone_from(&self.header_content_heights);
        measurer
            .footer_content_heights
            .clone_from(&self.footer_content_heights);
        measurer.current_page_started_this_pass = self.current_page_started_this_pass;
        measurer.current_datetime = self.current_datetime;
        measurer
            .bookmark_paragraphs
            .clone_from(&self.bookmark_paragraphs);
        measurer
            .bookmark_page_breaks
            .clone_from(&self.bookmark_page_breaks);
        measurer
            .bookmark_note_targets
            .clone_from(&self.bookmark_note_targets);
        // PAGEREF reads the same established bookmark geometry as the body.
        // Copy only those entries; measurement never mutates body layout state.
        measurer.paragraph_layout_cache.borrow_mut().clear();
        for paragraph in self.bookmark_paragraphs.values() {
            if let Some(entry) = self
                .paragraph_layout_cache
                .borrow()
                .get_entry(*paragraph)
                .cloned()
            {
                measurer
                    .paragraph_layout_cache
                    .borrow_mut()
                    .insert(*paragraph, entry);
            }
        }
        measurer
            .page_section_indices
            .clone_from(&self.page_section_indices);
        measurer
            .mid_page_section_starts
            .clone_from(&self.mid_page_section_starts);
        // A forward PAGEREF reads the previous pass's page sections, as
        // the body does when it paints the chain.
        measurer
            .page_sections_before_pass
            .clone_from(&self.page_sections_before_pass);
        measurer
            .section_page_numbering
            .clone_from(&self.section_page_numbering);
        measurer.invalidate_page_number_table();
        measurer.page_number_start = self.page_number_start;
        measurer
            .page_number_format
            .clone_from(&self.page_number_format);
        measurer.document_has_notes = self.document_has_notes;
        measurer.document_has_comments = self.document_has_comments;
        measurer.dark_mode_text = self.dark_mode_text;
        measurer
            .footnote_display_map
            .clone_from(&self.footnote_display_map);
        measurer
            .endnote_display_map
            .clone_from(&self.endnote_display_map);
        measurer
            .footnote_section_map
            .clone_from(&self.footnote_section_map);
        measurer
            .endnote_section_map
            .clone_from(&self.endnote_section_map);
        measurer.footnote_order.clone_from(&self.footnote_order);
        measurer.endnote_order.clone_from(&self.endnote_order);
        measurer.footnote_counter = self.footnote_counter;
        measurer.endnote_counter = self.endnote_counter;
        measurer
            .section_footnote_numbering
            .clone_from(&self.section_footnote_numbering);
        measurer
            .section_endnote_numbering
            .clone_from(&self.section_endnote_numbering);
        measurer
            .footnote_surface_bases
            .clone_from(&self.footnote_surface_bases);
        measurer
            .footnote_surface_extras
            .clone_from(&self.footnote_surface_extras);
        measurer
            .footnote_number_format
            .clone_from(&self.footnote_number_format);
        measurer.footnote_number_start = self.footnote_number_start;
        measurer
            .endnote_number_format
            .clone_from(&self.endnote_number_format);
        measurer.endnote_number_start = self.endnote_number_start;
        measurer.footnote_number_restart = self.footnote_number_restart;
        measurer.endnote_number_restart = self.endnote_number_restart;
        measurer.footnote_numbering_scope = self.footnote_numbering_scope;
        measurer.endnote_numbering_scope = self.endnote_numbering_scope;
        measurer
            .word_oracle_active
            .set(self.word_oracle_active.get());
        if self.word_oracle_active.get() {
            measurer
                .word_oracle_advances
                .borrow_mut()
                .clone_from(&self.word_oracle_advances.borrow());
            measurer
                .word_oracle_text_advances
                .borrow_mut()
                .clone_from(&self.word_oracle_text_advances.borrow());
            measurer
                .word_oracle_paragraph_advances
                .borrow_mut()
                .clone_from(&self.word_oracle_paragraph_advances.borrow());
        }
        measurer.footnote_reserve_px = self.footnote_reserve_px;
        measurer.footnote_height_cache.clear();
        measurer.footnote_height_geometry = None;
        measurer.unplaced_footnote_refs.clear();
        measurer.note_resume = None;
        measurer.note_resume_offset = None;
        measurer.paragraph_restart = None;
        measurer
            .active_float_exclusions
            .clone_from(&self.active_float_exclusions);
        // The body pass has already refreshed this immutable snapshot for the
        // incoming model. Reuse it for every group instead of cloning the full
        // numbering definitions again. Counters below remain measurement-local.
        measurer.last_numbering_part = self.last_numbering_part.clone();
        measurer.current_y = self.current_y;
        measurer.last_line_baseline = self.last_line_baseline;
        measurer.trailing_spacing_after = self.trailing_spacing_after;
        measurer.paragraph_counter = self.paragraph_counter;
        measurer.active_section_index = section;
        measurer.last_document = self.last_document.clone();
        measurer.styles_part = self.styles_part.clone();
        measurer.math_settings = self.math_settings;
        measurer.math_family = Rc::clone(&self.math_family);
        measurer.theme_part = self.theme_part.clone();
        measurer.current_doc_grid = self.current_doc_grid.clone();
        measurer.current_doc_grid_char_spacing_px = self.current_doc_grid_char_spacing_px;
        measurer.current_text_direction = self.current_text_direction;
        measurer.document_snap_to_grid_default = self.document_snap_to_grid_default;
        measurer.document_default_tab_width = self.document_default_tab_width;
        measurer.document_no_tab_hanging_indent = self.document_no_tab_hanging_indent;
        measurer.document_hyphenation = self.document_hyphenation;
        measurer.document_expands_shift_return = self.document_expands_shift_return;
        measurer.document_numbering_tab_ignores_indent = self.document_numbering_tab_ignores_indent;
        measurer.document_underlines_trailing_spaces = self.document_underlines_trailing_spaces;
        measurer.document_html_auto_spacing = self.document_html_auto_spacing;
        measurer.document_aligns_tables_row_by_row = self.document_aligns_tables_row_by_row;
        measurer.document_override_table_style_font_size =
            self.document_override_table_style_font_size;
        measurer.document_adjust_line_height_in_table = self.document_adjust_line_height_in_table;
        measurer.document_keeps_contextual_spacing_in_tables =
            self.document_keeps_contextual_spacing_in_tables;
        measurer.document_splits_page_break_and_mark = self.document_splits_page_break_and_mark;
        measurer.mac_space_before_follows_break = self.mac_space_before_follows_break;
        measurer.document_east_asian_rules = self.document_east_asian_rules.clone();
        measurer
            .contextual_suppress_before
            .clone_from(&self.contextual_suppress_before);
        measurer
            .contextual_suppress_after
            .clone_from(&self.contextual_suppress_after);
        measurer
            .paragraph_border_box_continues
            .clone_from(&self.paragraph_border_box_continues);
        measurer.spacing_scan_from_story = self.spacing_scan_from_story;
        measurer.paragraph_wrap_cache = Rc::clone(&self.paragraph_wrap_cache);
        // The prepass uses the body's painter. Share its content-keyed
        // autofit results and glyph metrics across scratch renderers.
        measurer.table_autofit_cache_enabled = self.table_autofit_cache_enabled;
        measurer.table_autofit_cache = Rc::clone(&self.table_autofit_cache);
        measurer.table_text_measure_cache = Rc::clone(&self.table_text_measure_cache);
        measurer.table_trailing_overhang_cache = Rc::clone(&self.table_trailing_overhang_cache);
        measurer.render_skip_draw = true;
        measurer.measuring_keep_next = true;
        measurer.incremental_layout_enabled = false;
        measurer.skip_layout_cache_update = true;
        measurer.selection.freeze();
        measurer.invalidate_context_state_tracking();
        let start_y = measurer.current_y;
        let mut counter = counter.clone();
        let mut deleted = deleted.clone();
        std::mem::swap(&mut measurer.host.value, &mut self.host.value);
        std::mem::swap(
            &mut measurer.text_measure_cache,
            &mut self.text_measure_cache,
        );
        std::mem::swap(
            &mut measurer.applied_run_style_cache,
            &mut self.applied_run_style_cache,
        );
        #[cfg(feature = "opentype-math")]
        std::mem::swap(&mut measurer.math_fonts, &mut self.math_fonts);
        // A group ending at a table, a page break or the section end can
        // have no tail paragraph.
        let group_head = matches!(measure, Measure::GroupHead | Measure::Anchor { .. });
        let tail = elements.len().checked_sub(1).filter(|&last| {
            group_head
                && elements[last].as_paragraph().is_some_and(|paragraph| {
                    !paragraph
                        .properties
                        .as_ref()
                        .and_then(|props| props.keep_next)
                        .unwrap_or(false)
                })
        });
        let past = match measure {
            Measure::Whole { past }
            | Measure::EveryLine { past }
            | Measure::Anchor { past, .. } => Some(past),
            Measure::GroupHead => None,
        };
        let every_line = matches!(measure, Measure::EveryLine { .. });
        measurer.keep_next_tail_bottom = None;
        measurer.keep_next_wraps_authored_picture_field = false;
        measurer.balance_log = every_line.then(Box::default);
        measurer.paragraph_join = None;
        measurer.paragraph_join_last = None;
        let result = (|| {
            for (offset, element) in elements.iter().enumerate() {
                measurer.prepare_paragraph_join(
                    elements,
                    offset,
                    elements.len(),
                    first_element,
                    options,
                );
                // The group needs only the lines of its first member that may
                // split that cannot be split from what precedes them (see
                // `keep_next_tail_pending`).
                measurer.keep_next_tail_pending = element
                    .as_paragraph()
                    .filter(|_| {
                        !every_line
                            && !matches!(
                                measure,
                                Measure::Anchor { offset: anchor, .. } if offset < anchor
                            )
                    })
                    .is_some()
                    .then_some(Some(offset) == tail);
                measurer.keep_next_table_prefix = group_head
                    && offset + 1 == elements.len()
                    && matches!(element, BodyElement::Table(_));
                let element_top = measurer.current_y;
                measurer.render_body_element(
                    element,
                    options,
                    numbering_part,
                    &mut counter,
                    &mut deleted,
                    first_element + offset,
                    section,
                )?;
                if let Some(log) = measurer.balance_log.as_mut() {
                    let properties = element
                        .as_paragraph()
                        .and_then(|paragraph| paragraph.properties.as_ref());
                    log.finish_element(
                        element_top,
                        measurer.current_y,
                        column_balance::BalanceParagraph {
                            widow_control: properties
                                .and_then(|props| props.widow_control)
                                .unwrap_or(true),
                            keep_lines: properties
                                .and_then(|props| props.keep_lines)
                                .unwrap_or(false),
                            keep_next: properties
                                .and_then(|props| props.keep_next)
                                .unwrap_or(false),
                            ..Default::default()
                        },
                    );
                }
                if measurer.keep_next_tail_bottom.is_some() {
                    break;
                }
                if past.is_some_and(|past| measurer.current_y - start_y > past) {
                    break;
                }
            }
            measurer.keep_next_tail_pending = None;
            measurer.keep_next_table_prefix = false;
            self.balance_log = measurer.balance_log.take();
            let bottom = measurer
                .keep_next_tail_bottom
                .take()
                .unwrap_or(measurer.current_y);
            Ok((bottom - start_y).max(0.0))
        })();
        std::mem::swap(
            &mut measurer.applied_run_style_cache,
            &mut self.applied_run_style_cache,
        );
        #[cfg(feature = "opentype-math")]
        std::mem::swap(&mut measurer.math_fonts, &mut self.math_fonts);
        std::mem::swap(
            &mut measurer.text_measure_cache,
            &mut self.text_measure_cache,
        );
        std::mem::swap(&mut measurer.host.value, &mut self.host.value);
        // The measurement path applies fonts/fills through host measurement APIs.
        // Re-activate body drawing state after returning the host; no painter is
        // required by a headless layout-only host.
        self.invalidate_context_state_tracking();
        self.keep_next_measurer = Some(measurer);
        result
    }

    pub(super) fn advance_keep_next_group(&mut self) -> Result<(), JsValue> {
        let remaining = (self.effective_body_bottom() - self.current_y).max(0.0);
        self.ensure_space(remaining + 1.0)
    }
}
