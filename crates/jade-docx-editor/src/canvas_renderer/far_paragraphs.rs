//! Where paragraphs far from the visible pages were last placed.
//!
//! An edit of the whole document (page margins, Replace All) lays out every
//! page before the visible ones, and its undo lays them out as they were. The
//! render cache drops those paragraphs, whose draw commands nobody will paint.
//! This memo keeps only their placement, for the last two layouts of each, so
//! the way back does not rebuild it line by line. Paragraphs on visible pages
//! are kept too: the edit may be made from other pages than the ones on screen
//! when they were laid out.
//!
//! A placement is used again only for the same content at the same place in
//! the same page box: [`FarParagraphKey`] is compared in full.

use super::*;

/// Everything outside the paragraph's own content that decides where its lines
/// go, compared bit for bit.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FarParagraphKey {
    render_hash: ContentHash,
    start_page: usize,
    /// Start, previous baseline and spacing, then the page box.
    places: [u64; 13],
    contextual: (bool, bool),
    shading_continues: bool,
}

/// One placement of a paragraph that stays on its page.
#[derive(Clone, Debug)]
pub(super) struct FarParagraph {
    pub(super) key: FarParagraphKey,
    pub(super) layout: jade_docx_layout::layout_cache::ParagraphLayoutResult,
    pub(super) end_y: f64,
    pub(super) end_last_line_baseline: f64,
    pub(super) end_spacing_after: Option<f64>,
    pub(super) last_body_line_px: f64,
    pub(super) last_line_box: Option<(f64, f64)>,
    pub(super) keep_next: bool,
    /// The paragraph's entry in the chapter numbers page fields show.
    pub(super) chapter_number: Option<(usize, u8, String)>,
    pub(super) report_x_offsets: Option<WordOracleLineXOffsets>,
    pub(super) numbering_increment: Option<CachedNumberingIncrement>,
    pub(super) start_numbering_state: Option<NumberingCounterState>,
    pub(super) numbering_region: Option<Box<NumberingDebugInfo>>,
    pub(super) text: String,
    pub(super) lines: Vec<SelectionLineLayout>,
    /// What the view leaves out of the text.
    pub(super) hidden: Vec<HiddenText>,
}

/// The last two placements of each paragraph, the latest first.
#[derive(Debug, Default)]
pub(super) struct FarParagraphs {
    entries: Vec<[Option<Rc<FarParagraph>>; 2]>,
    hits: u64,
}

impl FarParagraphs {
    pub(super) fn hits(&self) -> u64 {
        self.hits
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }

    fn find(
        &mut self,
        paragraph_index: usize,
        key: &FarParagraphKey,
        counter: &NumberingCounter,
    ) -> Option<Rc<FarParagraph>> {
        let slots = self.entries.get_mut(paragraph_index)?;
        let found = slots.iter().position(|slot| {
            slot.as_ref().is_some_and(|far| {
                far.key == *key
                    && match (&far.numbering_increment, &far.start_numbering_state) {
                        (Some(increment), Some(state)) => counter.matches_state(
                            &increment.num_id,
                            &increment.abstract_num_id,
                            state,
                        ),
                        (None, None) => true,
                        _ => false,
                    }
            })
        })?;
        slots.swap(0, found);
        self.hits += 1;
        slots[0].clone()
    }

    fn insert(&mut self, paragraph_index: usize, far: FarParagraph) {
        if paragraph_index >= self.entries.len() {
            self.entries
                .resize_with(paragraph_index + 1, Default::default);
        }
        let slots = &mut self.entries[paragraph_index];
        if slots[0].as_ref().is_none_or(|latest| latest.key != far.key) {
            slots.swap(0, 1);
        }
        slots[0] = Some(Rc::new(far));
    }
}

impl<HostPainter: Painter> CanvasRenderer<HostPainter>
where
    HostPainter::Error: PainterError,
{
    /// The key of a body paragraph starting at the current position, when its
    /// placement can be kept: all a layout of it leaves behind, besides what
    /// it draws, is what [`FarParagraph`] holds. Nothing is kept for a render
    /// of every page, such as an export.
    /// `cache_eligible` has already ruled out floats, notes, pictures, joins
    /// and vertical text.
    pub(super) fn far_paragraph_key(
        &self,
        paragraph: &Paragraph,
        body_element_index: usize,
        render_hash: ContentHash,
        spacing_after_input: f64,
        shading_continues: bool,
    ) -> Option<FarParagraphKey> {
        if self.visible_page_range.is_none()
            || !self.incremental_layout_enabled
            || self.skip_layout_cache_update
            || self.pageless_mode
            || self.band_redraw_plan.is_some()
            || self.fast_replay_trigger.is_some()
            || self.spacing_scan_from_story
            || self.rendering_header_footer_story
            || self.rendering_note_story
            || self.auxiliary_story_capture_mode != AuxiliaryStoryCaptureMode::Disabled
            || self.valign_justify_active
            || self.column_layout.count() > 1
            || self.has_any_line_numbering()
            || self.word_oracle_active.get()
        {
            return None;
        }
        // A field's text, a link's region and a section's end depend on more
        // than the key holds, and borders on the neighbouring paragraphs.
        if paragraph.properties.as_ref().is_some_and(|properties| {
            properties.section.is_some()
                || properties.borders.is_some()
                || properties.drop_cap.is_some()
        }) || paragraph
            .runs
            .iter()
            .any(|run| run.field.is_some() || run.hyperlink.is_some())
        {
            return None;
        }
        Some(FarParagraphKey {
            render_hash,
            start_page: self.current_page_number,
            places: [
                self.current_y,
                self.page_offset_y,
                self.last_line_baseline,
                spacing_after_input,
                self.page_width,
                self.page_height,
                self.margin_left,
                self.margin_right,
                self.margin_top,
                self.margin_bottom,
                self.effective_body_top(),
                self.effective_body_bottom(),
                self.footnote_reserve_px,
            ]
            .map(f64::to_bits),
            contextual: (
                self.contextual_suppresses_spacing_before(body_element_index),
                self.contextual_suppresses_spacing_after(body_element_index),
            ),
            shading_continues,
        })
    }

    /// On a page far from the visible ones, places the paragraph as a kept
    /// placement did, leaving what laying it out would leave. Returns whether
    /// it did.
    pub(super) fn replay_far_paragraph(
        &mut self,
        paragraph: &Paragraph,
        paragraph_index: usize,
        section_index: usize,
        key: &FarParagraphKey,
        numbering_part: Option<&NumberingPart>,
        numbering_counter: &mut NumberingCounter,
    ) -> bool {
        if self
            .render_cache_pages()
            .is_none_or(|pages| pages.contains(&key.start_page))
            || self.should_draw_page_for_current_render(key.start_page)
        {
            return false;
        }
        let Some(far) = self
            .far_paragraphs
            .find(paragraph_index, key, numbering_counter)
        else {
            return false;
        };
        if let Some(increment) = &far.numbering_increment {
            numbering_counter.initialize_ancestor_levels(
                numbering_part,
                &increment.num_id,
                increment.level,
            );
            numbering_counter.increment_with(
                numbering_part,
                &increment.num_id,
                &increment.abstract_num_id,
                increment.level,
                increment.start_override,
                increment.has_start_override,
            );
        }
        self.note_mid_page_section_content(section_index);
        self.selection
            .append_paragraph_text_and_lines_with_y_offset(
                paragraph_index,
                &far.text,
                &far.lines,
                0.0,
            );
        self.selection.set_hidden_text(paragraph_index, &far.hidden);
        if !far.lines.is_empty() {
            self.note_mid_page_section_line(self.active_section_index);
        }
        if let Some(region) = far.numbering_region.as_deref() {
            self.numbering_debug_regions.get_mut().push(region.clone());
        }
        self.current_y = far.end_y;
        self.last_line_baseline = far.end_last_line_baseline;
        self.last_body_line_px = far.last_body_line_px;
        self.last_line_box = far.last_line_box;
        self.current_paragraph_keep_next = far.keep_next;
        match &far.chapter_number {
            Some(chapter) => {
                self.chapter_numbers
                    .insert(paragraph_index, chapter.clone());
            }
            None => {
                self.chapter_numbers.remove(&paragraph_index);
            }
        }
        if let Some(offsets) = far.report_x_offsets {
            self.word_oracle_report_x_offsets
                .get_mut()
                .insert(paragraph_index, offsets);
        }
        self.trailing_spacing_after = far.end_spacing_after.map(|amount| {
            TrailingParagraphSpacing::new(
                self.current_page_number,
                self.column_index,
                self.current_y,
                amount,
            )
        });
        self.paragraph_layout_cache
            .borrow_mut()
            .insert(paragraph_index, far.layout.clone());
        let style = paragraph
            .properties
            .as_ref()
            .and_then(|properties| properties.style.clone());
        self.register_styled_paragraph(
            paragraph,
            paragraph_index,
            self.current_page_number.max(1),
            style,
        );
        true
    }

    /// Keeps the placement of the paragraph just laid out from `key`, unless
    /// it went on to another page.
    pub(super) fn keep_far_paragraph(
        &mut self,
        paragraph_index: usize,
        key: FarParagraphKey,
        numbering_increment: Option<CachedNumberingIncrement>,
        start_numbering_state: Option<NumberingCounterState>,
    ) {
        if self.current_page_number != key.start_page || self.column_index != 0 {
            return;
        }
        let Some(layout) = self
            .paragraph_layout_cache
            .borrow()
            .get_entry(paragraph_index)
            .cloned()
        else {
            return;
        };
        let Some(placed) = self.selection.paragraphs().get(paragraph_index) else {
            return;
        };
        let far = FarParagraph {
            key,
            layout,
            end_y: self.current_y,
            end_last_line_baseline: self.last_line_baseline,
            end_spacing_after: self.trailing_spacing_after.map(|tail| tail.amount),
            last_body_line_px: self.last_body_line_px,
            last_line_box: self.last_line_box,
            keep_next: self.current_paragraph_keep_next,
            chapter_number: self.chapter_numbers.get(&paragraph_index).cloned(),
            report_x_offsets: self
                .word_oracle_report_x_offsets
                .get_mut()
                .get(&paragraph_index)
                .copied(),
            numbering_increment,
            start_numbering_state,
            numbering_region: self
                .numbering_debug_regions
                .get_mut()
                .last()
                .filter(|region| region.paragraph == paragraph_index)
                .cloned()
                .map(Box::new),
            text: placed.text.to_string(),
            lines: placed.lines.clone(),
            hidden: placed.hidden_text().to_vec(),
        };
        self.far_paragraphs.insert(paragraph_index, far);
    }
}
