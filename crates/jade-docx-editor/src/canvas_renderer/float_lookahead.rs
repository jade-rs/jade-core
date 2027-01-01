//! Word's look-ahead float wrap before the next anchor paragraph.
//!
//! Word lays a paragraph out around a square-wrapped shape anchored in the
//! paragraph after it (`floating-square-wrap`, `floating-wrap-sides`,
//! `floating-simple-position`, Word for Mac 16.114). A shape placed from the
//! anchor paragraph counts when its first-pass top reaches the end of the
//! earlier paragraph's space after (touching counts, 0.25pt below does not)
//! and that paragraph's last line crosses the shape; the earlier paragraph
//! then wraps as if the shape sat at its own top plus the shape's offset. A
//! shape placed on the page wraps the lines it overlaps. The shape stays where
//! the first pass put it: when the earlier paragraph grows, the anchor
//! paragraph moves down and the shape does not. In compatibility mode 15,
//! only actual overlap with the first-pass shape wraps earlier text: space
//! after alone does not count (`mac-probes-20261019/float-lookahead`).

use super::*;

// Page-fixed wrap edges can pick up fractional-pixel rounding.
const PAGE_FLOAT_TOUCH_EPSILON_PX: f64 = 0.01;
/// A floating object of the paragraph after the one being laid out.
#[derive(Clone)]
pub(super) struct LookaheadObject {
    run_index: usize,
    kind: FloatingObjectKind,
    width: Option<f64>,
    height: Option<f64>,
    layout: RunImageLayout,
    allow_overlap: Option<bool>,
    grouped_square_picture: bool,
    anchor_column: Option<(f64, f64)>,
}

/// The first page-fixed drawings in a continuous section that starts in
/// columns on the outgoing section's physical page.
pub(super) struct ContinuousSectionFloats {
    opening: usize,
    section: usize,
    section_end: usize,
    anchor: usize,
    anchor_before_page_end: bool,
    leading_columns: usize,
    opening_column_breaks: Vec<OpeningColumnBreak>,
    deferred_advance: Option<ContinuousAnchorAdvance>,
    deferred_page: Cell<Option<usize>>,
    shared_page: Cell<Option<usize>>,
    columns: ColumnLayout,
    objects: Vec<LookaheadObject>,
}

#[derive(Clone, Copy)]
struct OpeningColumnBreak {
    element: usize,
    destination: usize,
    text_split: Option<(usize, usize)>,
    keeps_text_after: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ContinuousAnchorAdvance {
    BeforeParagraph,
    AtLeadingColumnBreak,
    AtOpeningColumnBreak,
    KeepColumnBreak,
    KeepOpeningColumnBreak,
}

impl ContinuousSectionFloats {
    pub(super) fn advance_for(
        &self,
        element: usize,
        page: usize,
    ) -> Option<ContinuousAnchorAdvance> {
        if self.deferred_page.get() == Some(page) {
            if let Some(marker) = self
                .opening_column_breaks
                .last()
                .filter(|marker| marker.element == element)
            {
                return Some(if marker.keeps_text_after {
                    ContinuousAnchorAdvance::KeepOpeningColumnBreak
                } else if marker.text_split.is_some() {
                    ContinuousAnchorAdvance::AtOpeningColumnBreak
                } else {
                    ContinuousAnchorAdvance::AtLeadingColumnBreak
                });
            }
        }
        if self.shared_page.get() == Some(page)
            && self
                .opening_column_breaks
                .iter()
                .any(|marker| marker.element == element)
        {
            return Some(ContinuousAnchorAdvance::KeepOpeningColumnBreak);
        }
        if element != self.anchor {
            return None;
        }
        if self.deferred_page.get() == Some(page) {
            self.deferred_advance
        } else if self.shared_page.get() == Some(page) {
            Some(ContinuousAnchorAdvance::KeepColumnBreak)
        } else {
            None
        }
    }

    pub(super) fn moves_anchor(&self, element: usize, page: usize) -> bool {
        element == self.anchor && self.deferred_page.get() == Some(page)
    }
}

/// A page-positioned top-and-bottom drawing can intersect a line several
/// paragraphs before its anchor. A table, an authored page/column change
/// or another wrapping drawing ends this range. Only the page where
/// clearing the drawing failed has to defer the anchor.
pub(super) struct PageDrawingSpan {
    first: usize,
    pub(super) anchor: usize,
    deferred: Rc<Cell<Option<usize>>>,
}

impl PageDrawingSpan {
    pub(super) fn offers(&self, index: usize) -> bool {
        self.first <= index && index < self.anchor
    }

    pub(super) fn deferred_on(&self, page: usize) -> bool {
        self.deferred.get() == Some(page)
    }
}

/// The floating objects of a later body paragraph, offered to the paragraph
/// being laid out.
pub(super) struct FloatLookahead {
    /// Body element index of the paragraph that anchors the objects.
    anchor_element: usize,
    source_element: usize,
    deferred_page: Option<Rc<Cell<Option<usize>>>>,
    continuous_section: Option<Rc<ContinuousSectionFloats>>,
    /// How far below the end of the current paragraph's space after the
    /// anchor paragraph starts (its collapsed space before), px.
    anchor_gap: f64,
    /// Space after plus the anchor's collapsed space before, px.
    anchor_spacing: f64,
    anchor_line_height: f64,
    section_end: usize,
    space_after: f64,
    modern: bool,
    preceding_column_break: bool,
    after_page_break: bool,
    anchor_starts_with_page_break: bool,
    keep_anchor_leading_columns: bool,
    objects: Vec<LookaheadObject>,
}

impl FloatLookahead {
    pub(super) fn defer_later_anchor(&self, page: usize) -> bool {
        if let Some(deferred) = &self.deferred_page {
            deferred.set(Some(page));
            return true;
        }
        false
    }

    pub(super) fn anchor_element(&self) -> usize {
        self.anchor_element
    }

    pub(super) fn after_page_break(&self) -> bool {
        self.after_page_break
    }

    pub(super) fn has_page_horizontal_wrap(&self) -> bool {
        self.objects
            .iter()
            .any(|object| page_relative_top_bottom_drawing(&object.layout))
    }

    pub(super) fn keep_anchor_leading_columns(&self) -> bool {
        self.keep_anchor_leading_columns
    }

    pub(super) fn anchor_drawings_follow_leading_columns(&self, current: (f64, f64)) -> bool {
        self.keep_anchor_leading_columns
            && self.objects.iter().all(|object| {
                column_relative_page_top_bottom_drawing(&object.layout)
                    && (object.allow_overlap != Some(false)
                        || object.anchor_column.is_some_and(|column| column != current))
            })
    }

    pub(super) fn crosses_section(&self) -> bool {
        self.continuous_section.is_some()
    }

    pub(super) fn record_continuous_fit(&self, page: usize, fits: bool) {
        if let Some(continuous) = &self.continuous_section {
            if continuous.deferred_advance.is_some() || !continuous.opening_column_breaks.is_empty()
            {
                if fits {
                    continuous.shared_page.set(Some(page));
                } else {
                    continuous.deferred_page.set(Some(page));
                }
            }
        }
    }

    pub(super) fn has_page_top_bottom(&self) -> bool {
        self.objects
            .iter()
            .any(|object| page_top_bottom_drawing(&object.layout))
    }

    pub(super) fn needs_windows_drawing_measurement(&self) -> bool {
        let multiple = self.objects.len() > 1;
        !self.crosses_section()
            && jade_docx_layout::line_metrics::word_layout_platform()
                == jade_docx_layout::line_metrics::WordLayoutPlatform::Windows
            && self.objects.iter().any(|object| {
                object.allow_overlap.is_some()
                    && ((multiple && object.allow_overlap == Some(false))
                        || ((multiple
                            || object.kind == FloatingObjectKind::TextBox
                            || object.layout.wrap == WrapMode::TopAndBottom
                            || object.grouped_square_picture)
                            && line_positioned(&object.layout)))
            })
    }
}

/// Holds an anchor paragraph's objects where the first pass put them after
/// the paragraph above grew around them.
#[derive(Clone, Copy, Debug)]
pub(super) struct FloatLookaheadPin {
    pub(super) element: usize,
    pub(super) page_number: usize,
    pub(super) column_index: usize,
    pub(super) shift: f64,
    pub(super) fixed_drawing_column: Option<usize>,
    pub(super) keep_leading_columns: bool,
}

/// What the earlier paragraph needs to pin its successor's objects once its
/// lines are placed.
pub(super) struct FloatLookaheadApplied {
    pub(super) anchor_element: usize,
    pub(super) natural_height: f64,
    /// Word for Mac: the height the drawings added, from the same line plan
    /// as `natural_height`.
    pub(super) planned_growth: Option<f64>,
    pub(super) pin_anchor: bool,
}

struct LookaheadExclusion {
    bounds: FloatExclusion,
    overlaps: bool,
    page_top_bottom: bool,
}

fn select_lookahead_exclusions(
    candidates: Vec<LookaheadExclusion>,
    preceding_column_break: bool,
) -> Option<Vec<FloatExclusion>> {
    // Clearing a fixed full-width drawing can move this paragraph into the
    // wrap bands of the other drawings anchored in the next paragraph.
    let clears_page_drawing = candidates
        .iter()
        .any(|candidate| candidate.page_top_bottom && candidate.overlaps);
    let exclusions = candidates
        .into_iter()
        .filter_map(|candidate| {
            (clears_page_drawing
                || candidate.overlaps
                || (preceding_column_break && candidate.page_top_bottom))
                .then_some(candidate.bounds)
        })
        .collect::<Vec<_>>();
    (!exclusions.is_empty()).then_some(exclusions)
}

/// Square-wrapped floating objects.
fn lookahead_layout(layout: &RunImageLayout) -> bool {
    matches!(layout.kind, RunImageKind::Floating)
        && matches!(layout.wrap, WrapMode::Square)
        && !layout.behind_doc
}

fn line_positioned(layout: &RunImageLayout) -> bool {
    layout.simple_position.is_none()
        && layout
            .position_v
            .as_ref()
            .is_some_and(|position| position.relative_from.as_deref() == Some("line"))
}

fn top_bottom_drawing(layout: &RunImageLayout) -> bool {
    layout.kind == RunImageKind::Floating
        && layout.wrap == WrapMode::TopAndBottom
        && !layout.behind_doc
        && !layout.hidden()
}

pub(super) fn line_top_bottom_drawing(layout: &RunImageLayout) -> bool {
    top_bottom_drawing(layout) && line_positioned(layout)
}

pub(super) fn page_top_bottom_drawing(layout: &RunImageLayout) -> bool {
    top_bottom_drawing(layout) && page_positioned(layout)
}

pub(super) fn page_relative_top_bottom_drawing(layout: &RunImageLayout) -> bool {
    page_top_bottom_drawing(layout)
        && layout.position_h.as_ref().is_some_and(|position| {
            matches!(position.relative_from.as_deref(), Some("page" | "margin"))
        })
}

pub(super) fn column_relative_page_top_bottom_drawing(layout: &RunImageLayout) -> bool {
    page_top_bottom_drawing(layout)
        && layout.simple_position.is_none()
        && layout
            .position_h
            .as_ref()
            .and_then(|position| position.relative_from.as_deref())
            == Some("column")
}

/// Advance within a section's columns and report whether the break ends a
/// physical page. Non-break characters end the leading break sequence.
pub(super) fn advance_leading_break(
    ch: char,
    column: &mut usize,
    column_count: usize,
) -> Option<bool> {
    match ch {
        jade_docx_reader::COLUMN_BREAK_CHAR if *column + 1 < column_count => {
            *column += 1;
            Some(false)
        }
        PAGE_BREAK_CHAR | jade_docx_reader::COLUMN_BREAK_CHAR => {
            *column = 0;
            Some(true)
        }
        _ => None,
    }
}

fn first_leading_page_end(
    paragraph: &Paragraph,
    mut column: usize,
    column_count: usize,
) -> Option<(usize, usize)> {
    for (run_index, run) in paragraph.runs.iter().enumerate() {
        if run_has_inline_drawing(run) {
            return None;
        }
        for (offset, ch) in run.text.char_indices() {
            if advance_leading_break(ch, &mut column, column_count)? {
                return Some((run_index, offset));
            }
        }
    }
    None
}

fn run_has_inline_drawing(run: &jade_docx_reader::Run) -> bool {
    run.math.is_some()
        || run
            .image
            .as_ref()
            .is_some_and(|image| image.layout.kind != RunImageKind::Floating)
        || run
            .text_box
            .as_ref()
            .is_some_and(|text_box| text_box.layout.kind != RunImageKind::Floating)
}

fn leading_drawing_column(
    paragraph: &Paragraph,
    drawing_run: usize,
    mut column: usize,
    column_count: usize,
) -> Option<usize> {
    for (index, run) in paragraph.runs[..=drawing_run].iter().enumerate() {
        if run_has_inline_drawing(run) {
            return None;
        }
        let before_drawing = if index == drawing_run {
            run.text
                .get(..run.object_offsets().last().copied().unwrap_or(0))?
        } else {
            &run.text
        };
        for ch in before_drawing.chars() {
            if advance_leading_break(ch, &mut column, column_count)? {
                return None;
            }
        }
    }
    Some(column)
}

pub(super) fn supports_line_pin(layout: &RunImageLayout) -> bool {
    matches!(layout.wrap, WrapMode::Square | WrapMode::None) || line_top_bottom_drawing(layout)
}

pub(super) fn has_page_relative_drawing(paragraph: &Paragraph) -> bool {
    visible_floating_layouts(paragraph).any(page_relative_top_bottom_drawing)
}

fn visible_floating_layouts(paragraph: &Paragraph) -> impl Iterator<Item = &RunImageLayout> {
    paragraph
        .runs
        .iter()
        .flat_map(|run| {
            run.image
                .iter()
                .map(|image| &image.layout)
                .chain(run.text_box.iter().map(|text_box| &text_box.layout))
        })
        .filter(|layout| layout.kind == RunImageKind::Floating && !layout.hidden())
}

pub(super) fn supports_grouped_line_wrap(paragraph: &Paragraph) -> bool {
    visible_floating_layouts(paragraph).all(supports_line_pin)
}

pub(super) fn grouped_line_top_bottom_picture(image: &RunImage, paragraph: &Paragraph) -> bool {
    image.data_uri.is_some()
        && image.chart.is_none()
        && line_top_bottom_drawing(&image.layout)
        && visible_floating_layouts(paragraph).nth(1).is_some()
        && supports_grouped_line_wrap(paragraph)
}

pub(super) fn has_line_wrap_companion(paragraph: &Paragraph) -> bool {
    visible_floating_layouts(paragraph)
        .any(|layout| layout.wrap == WrapMode::None && line_positioned(layout))
        && supports_grouped_line_wrap(paragraph)
}

pub(super) fn line_square_picture(image: &RunImage) -> bool {
    image.data_uri.is_some()
        && image.chart.is_none()
        && lookahead_layout(&image.layout)
        && !image.layout.hidden()
        && line_positioned(&image.layout)
}

pub(super) fn paragraph_square_wrap(layout: &RunImageLayout) -> bool {
    layout.wrap == WrapMode::Square && paragraph_offset(layout).is_some()
}

pub(super) fn square_picture_wrap_top(top: f64, automatic_leading: f64) -> f64 {
    // The first line must reach the upper clearance edge with its font box.
    top + automatic_leading + jade_docx_layout::paragraph_pagination::FLOW_EPSILON_PX
}

/// Positioned on the page rather than from the anchor paragraph.
fn page_positioned(layout: &RunImageLayout) -> bool {
    layout.simple_position.is_some()
        || layout
            .position_v
            .as_ref()
            .and_then(|position| position.relative_from.as_deref())
            .is_some_and(|relative| {
                matches!(relative, "page" | "margin" | "topMargin" | "bottomMargin")
            })
}

fn page_fixed_overlap(layout: &RunImageLayout) -> bool {
    let relative_to_page = |position: &Option<ImagePosition>| {
        position
            .as_ref()
            .and_then(|position| position.relative_from.as_deref())
            == Some("page")
    };
    layout.simple_position.is_some()
        || (relative_to_page(&layout.position_h) && relative_to_page(&layout.position_v))
}

/// Placed from the anchor paragraph's top by an explicit offset.
fn paragraph_offset(layout: &RunImageLayout) -> Option<f64> {
    if layout.simple_position.is_some() {
        return None;
    }
    let position = layout.position_v.as_ref()?;
    if !matches!(position.relative_from.as_deref(), None | Some("paragraph")) {
        return None;
    }
    if position.align.is_some() && position.offset_px.is_none() {
        return None;
    }
    Some(position.offset_px.unwrap_or(0.0))
}

impl<P: Painter> CanvasRenderer<P>
where
    P::Error: PainterError,
{
    pub(super) fn continuous_section_floats(
        &self,
        document: &Document,
        outgoing: &jade_docx_reader::SectionRange,
        incoming: &jade_docx_reader::SectionRange,
        section: usize,
    ) -> Option<Vec<Rc<ContinuousSectionFloats>>> {
        if jade_docx_layout::line_metrics::word_layout_platform()
            != jade_docx_layout::line_metrics::WordLayoutPlatform::Windows
            || self.pageless_mode
            || self.column_layout.count() != 1
            || self
                .document_east_asian_rules
                .compatibility_mode
                .is_none_or(|mode| mode > 15)
            || incoming.properties.as_ref()?.section_type.as_deref() != Some("continuous")
            || outgoing.end != incoming.start
            || Self::resolve_section_page_settings(outgoing.properties.as_ref(), document)
                != Self::resolve_section_page_settings(incoming.properties.as_ref(), document)
        {
            return None;
        }
        let columns = self.column_layout_for_section(incoming.properties.as_ref(), document);
        let count = columns.count();
        if count < 2 {
            return None;
        }
        let elements = &document.body.as_ref()?.elements;
        let mut anchors = Vec::new();
        let mut column = 0;
        let mut opening_column_breaks: Vec<OpeningColumnBreak> = Vec::new();
        let mut exact_opening_height = 0.0;
        let opening_limit =
            (self.effective_body_bottom() - self.effective_body_top()).max(0.0) * count as f64;
        for (anchor, element) in elements
            .iter()
            .enumerate()
            .take(incoming.end)
            .skip(incoming.start)
        {
            let Some(paragraph) = element.as_paragraph() else {
                break;
            };
            if paragraph.properties.as_ref().is_some_and(|props| {
                props.frame.is_some()
                    || props.section.is_some()
                    || props.page_break_before.unwrap_or(false)
            }) {
                break;
            }
            let first_break = first_leading_page_end(paragraph, column, count);
            if first_break.is_none()
                && paragraph
                    .runs
                    .iter()
                    .any(|run| run.text.contains(PAGE_BREAK_CHAR))
            {
                break;
            }
            let mut objects = Vec::new();
            for (run_index, run) in paragraph.runs.iter().enumerate() {
                if run.revision.is_some()
                    || first_break.is_some_and(|(boundary_run, boundary_offset)| {
                        run_index > boundary_run
                            || (run_index == boundary_run
                                && run
                                    .object_offsets()
                                    .last()
                                    .is_none_or(|&at| at > boundary_offset))
                    })
                {
                    continue;
                }
                let (kind, width, height, layout) = if let Some(text_box) = run.text_box.as_ref() {
                    (
                        FloatingObjectKind::TextBox,
                        text_box.width_px,
                        text_box.height_px,
                        &text_box.layout,
                    )
                } else if let Some(image) = run
                    .image
                    .as_ref()
                    .filter(|image| image.data_uri.is_some() && image.chart.is_none())
                {
                    (
                        FloatingObjectKind::Image,
                        image.width_px,
                        image.height_px,
                        &image.layout,
                    )
                } else {
                    continue;
                };
                if !page_top_bottom_drawing(layout) {
                    continue;
                }
                let drawing_column =
                    leading_drawing_column(paragraph, run_index, column, count).unwrap_or(column);
                objects.push(LookaheadObject {
                    run_index,
                    kind,
                    width,
                    height,
                    layout: layout.clone(),
                    allow_overlap: None,
                    grouped_square_picture: false,
                    anchor_column: Some((
                        columns.start_x(drawing_column),
                        columns.width(drawing_column),
                    )),
                });
            }
            if !objects.is_empty() {
                let leading_columns = paragraph
                    .runs
                    .iter()
                    .flat_map(|run| run.text.chars())
                    .take_while(|&ch| ch == jade_docx_reader::COLUMN_BREAK_CHAR)
                    .count();
                let deferred_advance = if leading_columns == 0
                    && opening_column_breaks
                        .last()
                        .is_some_and(|marker| marker.keeps_text_after)
                {
                    // The authored break still places the visible suffix.
                    // Only the drawing in the following paragraph moves.
                    Some(ContinuousAnchorAdvance::BeforeParagraph)
                } else if first_break.is_none() && leading_columns == 1 {
                    let first = &objects[0];
                    if first.anchor_column == Some((columns.start_x(column), columns.width(column)))
                    {
                        Some(ContinuousAnchorAdvance::BeforeParagraph)
                    } else {
                        Some(ContinuousAnchorAdvance::AtLeadingColumnBreak)
                    }
                } else {
                    None
                };
                anchors.push(Rc::new(ContinuousSectionFloats {
                    opening: incoming.start,
                    section,
                    section_end: incoming.end,
                    anchor,
                    anchor_before_page_end: first_break.is_some(),
                    leading_columns,
                    opening_column_breaks: opening_column_breaks.clone(),
                    deferred_advance,
                    deferred_page: Cell::new(None),
                    shared_page: Cell::new(None),
                    columns: columns.clone(),
                    objects,
                }));
            }
            // Only a break that reaches another physical page stops the
            // search. For an ordinary text paragraph, retain the split so
            // its two pieces can be fitted in their actual columns.
            if first_break.is_some()
                || paragraph
                    .runs
                    .iter()
                    .any(|run| run.text.contains(PAGE_BREAK_CHAR))
            {
                break;
            }
            let mut markers = paragraph.runs.iter().enumerate().flat_map(|(run, part)| {
                part.text
                    .match_indices(jade_docx_reader::COLUMN_BREAK_CHAR)
                    .map(move |(offset, _)| (run, offset))
            });
            if let Some((run, offset)) = markers.next() {
                let count_in_paragraph = 1 + markers.count();
                if column + count_in_paragraph >= count
                    || paragraph
                        .properties
                        .as_ref()
                        .is_some_and(|props| props.numbering.is_some())
                    || paragraph.runs.iter().any(|run| {
                        run.revision.is_some()
                            || run.image.is_some()
                            || run.text_box.is_some()
                            || run.math.is_some()
                            || run.field.is_some()
                            || !run.footnote_reference_ids.is_empty()
                            || !run.endnote_reference_ids.is_empty()
                    })
                {
                    break;
                }
                let standalone = paragraph.runs.iter().all(|run| {
                    run.text
                        .chars()
                        .all(|ch| ch == jade_docx_reader::COLUMN_BREAK_CHAR)
                });
                if !standalone && count_in_paragraph != 1 {
                    break;
                }
                column += count_in_paragraph;
                let keeps_text_after = !standalone
                    && (!paragraph.runs[run].text[offset + 1..].is_empty()
                        || paragraph.runs[run + 1..]
                            .iter()
                            .any(|run| !run.text.is_empty()));
                opening_column_breaks.push(OpeningColumnBreak {
                    element: anchor,
                    destination: column,
                    text_split: (!standalone).then_some((run, offset)),
                    keeps_text_after,
                });
            }
            // Exact line spacing gives a lower bound on the opening's
            // height. Once even that cannot fit in the physical page's
            // columns, later paragraphs cannot contribute wrap here.
            if let Some(spacing) = paragraph
                .properties
                .as_ref()
                .and_then(|props| props.spacing.as_ref())
            {
                if spacing.line_rule.as_deref() == Some("exact") {
                    if let Ok(height) = self.resolve_paragraph_line_height_points(paragraph) {
                        exact_opening_height += points_to_px(height);
                    }
                    if exact_opening_height > opening_limit {
                        break;
                    }
                }
            }
        }
        (!anchors.is_empty()).then_some(anchors)
    }

    pub(super) fn float_lookahead_into_continuous_section(
        &self,
        elements: &[BodyElement],
        index: usize,
        continuous: &Rc<ContinuousSectionFloats>,
    ) -> Option<FloatLookahead> {
        if continuous.deferred_page.get() == Some(self.current_page_number) {
            return None;
        }
        let paragraph = elements.get(index)?.as_paragraph()?;
        if paragraph
            .properties
            .as_ref()
            .is_some_and(|props| props.frame.is_some())
            || paragraph.runs.is_empty()
            || paragraph.runs.iter().any(|run| {
                run.text
                    .contains([PAGE_BREAK_CHAR, jade_docx_reader::COLUMN_BREAK_CHAR])
            })
        {
            return None;
        }
        let anchor = elements.get(continuous.anchor)?.as_paragraph()?;
        let current_line_pt = self.resolve_paragraph_line_height_points(paragraph).ok()?;
        let anchor_line_pt = self.resolve_paragraph_line_height_points(anchor).ok()?;
        let after = if self.contextual_suppresses_spacing_after(index) {
            0.0
        } else {
            jade_docx_layout::text_extract::spacing_after_px_on_grid(
                paragraph,
                current_line_pt,
                self.paragraph_spacing_grid_pitch_pt(paragraph),
            )
        };
        Some(FloatLookahead {
            anchor_element: continuous.anchor,
            source_element: index,
            deferred_page: None,
            continuous_section: Some(Rc::clone(continuous)),
            anchor_gap: 0.0,
            anchor_spacing: after,
            anchor_line_height: points_to_px(anchor_line_pt),
            section_end: continuous.section_end,
            space_after: after,
            modern: self.document_east_asian_rules.compatibility_mode == Some(15),
            preceding_column_break: false,
            after_page_break: false,
            anchor_starts_with_page_break: continuous.anchor_before_page_end,
            keep_anchor_leading_columns: false,
            objects: continuous.objects.clone(),
        })
    }

    /// Index page anchors in document order once per section. An earlier
    /// paragraph need only consider the next one in the same flow.
    pub(super) fn page_drawing_spans(
        &self,
        elements: &[BodyElement],
        start: usize,
        end: usize,
    ) -> Vec<PageDrawingSpan> {
        let mut spans = Vec::new();
        if self.column_layout.count() != 1
            || self.pageless_mode
            || self.document_east_asian_rules.compatibility_mode != Some(15)
            || jade_docx_layout::line_metrics::word_layout_platform()
                != jade_docx_layout::line_metrics::WordLayoutPlatform::Windows
        {
            return spans;
        }
        let mut first = start;
        for (index, element) in elements.iter().enumerate().take(end).skip(start) {
            let Some(p) = element.as_paragraph() else {
                first = index + 1;
                continue;
            };
            if p.properties.as_ref().is_some_and(|props| {
                props.frame.is_some()
                    || props.section.is_some()
                    || props.page_break_before == Some(true)
            }) || p.runs.iter().any(|r| {
                memchr::memchr2(
                    PAGE_BREAK_CHAR as u8,
                    jade_docx_reader::COLUMN_BREAK_CHAR as u8,
                    r.text.as_bytes(),
                )
                .is_some()
            }) {
                first = index + 1;
                continue;
            }
            let mut drawings = visible_floating_layouts(p);
            if let Some(layout) = drawings.next() {
                if index > first + 1
                    && page_relative_top_bottom_drawing(layout)
                    && drawings.all(page_relative_top_bottom_drawing)
                {
                    spans.push(PageDrawingSpan {
                        first,
                        anchor: index,
                        deferred: Rc::new(Cell::new(None)),
                    });
                }
                first = index + 1;
            }
        }
        spans
    }

    /// The objects the body paragraph at `index` must wrap around ahead of
    /// their anchor.
    pub(super) fn float_lookahead_for(
        &self,
        elements: &[BodyElement],
        index: usize,
        section_end: usize,
        span: Option<&PageDrawingSpan>,
    ) -> Option<FloatLookahead> {
        if self
            .document_east_asian_rules
            .compatibility_mode
            .is_none_or(|mode| mode > 15)
            || self.measuring_keep_next
            || self.pageless_mode
            || self.rendering_header_footer_story
            || self.rendering_note_story
        {
            return None;
        }
        if span.is_some_and(|s| s.deferred_on(self.current_page_number)) {
            return None;
        }
        let anchor_element = span.map_or(index + 1, |s| s.anchor);
        if anchor_element >= section_end {
            return None;
        }
        let anchor = elements.get(anchor_element)?.as_paragraph()?;
        let windows = jade_docx_layout::line_metrics::word_layout_platform()
            == jade_docx_layout::line_metrics::WordLayoutPlatform::Windows;
        let windows_modern =
            windows && self.document_east_asian_rules.compatibility_mode == Some(15);
        let shape_wraps = |layout: &RunImageLayout| {
            lookahead_layout(layout)
                || (windows && page_top_bottom_drawing(layout))
                || (windows_modern
                    && line_top_bottom_drawing(layout)
                    && supports_grouped_line_wrap(anchor))
        };
        let picture_wraps = |image: &RunImage| {
            lookahead_layout(&image.layout)
                || (windows
                    && (image.data_uri.is_some() || image.shape_group.is_some())
                    && image.chart.is_none()
                    && page_top_bottom_drawing(&image.layout))
                || (windows_modern && grouped_line_top_bottom_picture(image, anchor))
        };
        if !anchor.runs.iter().any(|run| {
            run.image.as_ref().is_some_and(picture_wraps)
                || run
                    .text_box
                    .as_ref()
                    .is_some_and(|text_box| shape_wraps(&text_box.layout))
        }) {
            return None;
        }
        let paragraph = elements.get(index)?.as_paragraph()?;
        let page_break = |paragraph: &Paragraph| {
            paragraph
                .runs
                .iter()
                .any(|run| run.text.contains(PAGE_BREAK_CHAR))
        };
        let after_page_break = page_break(paragraph);
        if (after_page_break && !windows)
            || paragraph
                .properties
                .as_ref()
                .is_some_and(|props| props.frame.is_some() || props.section.is_some())
            || anchor.properties.as_ref().is_some_and(|props| {
                props.frame.is_some() || props.page_break_before.unwrap_or(false)
            })
        {
            return None;
        }
        let preceding_column_breaks =
            paragraph
                .runs
                .iter()
                .flat_map(|run| run.text.chars())
                .fold(0, |count, ch| match ch {
                    PAGE_BREAK_CHAR => 0,
                    jade_docx_reader::COLUMN_BREAK_CHAR => count + 1,
                    _ => count,
                });
        let column_count = self.column_layout.count();
        let starting_column = if after_page_break {
            0
        } else {
            self.column_index
        };
        let anchor_column = starting_column + preceding_column_breaks;
        let first_break = windows
            .then(|| first_leading_page_end(anchor, anchor_column % column_count, column_count))
            .flatten();
        // Compatibility with ordinary nonleading page breaks, which cannot
        // offer the next paragraph's drawings to this paragraph.
        if first_break.is_none() && page_break(anchor) {
            return None;
        }
        let anchor_runs = if let Some((run_index, _)) = first_break {
            if anchor_column >= column_count {
                return None;
            }
            &anchor.runs[..=run_index]
        } else {
            &anchor.runs
        };
        let line_wrap_companion = windows_modern && has_line_wrap_companion(anchor);
        let objects = anchor_runs
            .iter()
            .enumerate()
            .filter(|(run_index, run)| {
                run.revision.is_none()
                    && first_break.is_none_or(|(break_run, break_offset)| {
                        *run_index < break_run
                            || run
                                .object_offsets()
                                .last()
                                .is_some_and(|&offset| offset <= break_offset)
                    })
            })
            .filter_map(|(run_index, run)| {
                let on_earlier_page = |layout: &RunImageLayout| {
                    (!after_page_break && first_break.is_none()) || page_top_bottom_drawing(layout)
                };
                let drawing_column = |layout: &RunImageLayout| {
                    if !windows
                        || after_page_break
                        || column_count <= 1
                        || anchor_column >= column_count
                        || !column_relative_page_top_bottom_drawing(layout)
                    {
                        return None;
                    }
                    let column =
                        leading_drawing_column(anchor, run_index, anchor_column, column_count)?;
                    Some((
                        self.column_layout.start_x(column),
                        self.column_layout.width(column),
                    ))
                };
                if let Some(text_box) = run.text_box.as_ref() {
                    if !on_earlier_page(&text_box.layout) {
                        return None;
                    }
                    return shape_wraps(&text_box.layout).then(|| LookaheadObject {
                        run_index,
                        kind: FloatingObjectKind::TextBox,
                        width: text_box.width_px,
                        height: text_box.height_px,
                        layout: text_box.layout.clone(),
                        allow_overlap: self.windows_shape_overlap_option(text_box),
                        grouped_square_picture: false,
                        anchor_column: drawing_column(&text_box.layout),
                    });
                }
                let image = run.image.as_ref()?;
                (on_earlier_page(&image.layout) && picture_wraps(image)).then(|| LookaheadObject {
                    run_index,
                    kind: FloatingObjectKind::Image,
                    width: image.width_px,
                    height: image.height_px,
                    layout: image.layout.clone(),
                    allow_overlap: self.windows_picture_overlap_option(image),
                    grouped_square_picture: line_wrap_companion && line_square_picture(image),
                    anchor_column: drawing_column(&image.layout),
                })
            })
            .collect::<Vec<_>>();
        if objects.is_empty() {
            return None;
        }
        let current_line_pt = self.resolve_paragraph_line_height_points(paragraph).ok()?;
        let anchor_line_pt = self.resolve_paragraph_line_height_points(anchor).ok()?;
        let after = if self.contextual_suppresses_spacing_after(index) {
            0.0
        } else {
            jade_docx_layout::text_extract::spacing_after_px_on_grid(
                paragraph,
                current_line_pt,
                self.paragraph_spacing_grid_pitch_pt(paragraph),
            )
        };
        let anchor_gap = if self.contextual_suppresses_spacing_before(anchor_element) {
            0.0
        } else {
            jade_docx_layout::line_metrics::collapsed_spacing_before(
                jade_docx_layout::text_extract::spacing_before_px_on_grid(
                    anchor,
                    anchor_line_pt,
                    self.paragraph_spacing_grid_pitch_pt(anchor),
                ),
                after,
            )
        };
        Some(FloatLookahead {
            anchor_element,
            source_element: index,
            deferred_page: span
                .filter(|s| s.anchor > index + 1)
                .map(|s| Rc::clone(&s.deferred)),
            continuous_section: None,
            anchor_gap,
            anchor_spacing: after + anchor_gap,
            anchor_line_height: points_to_px(anchor_line_pt),
            section_end,
            space_after: after,
            modern: self.document_east_asian_rules.compatibility_mode == Some(15),
            preceding_column_break: preceding_column_breaks != 0,
            after_page_break,
            anchor_starts_with_page_break: first_break.is_some(),
            keep_anchor_leading_columns: after_page_break
                && anchor
                    .runs
                    .iter()
                    .take_while(|run| !run_has_inline_drawing(run))
                    .flat_map(|run| run.text.chars())
                    .next()
                    == Some(jade_docx_reader::COLUMN_BREAK_CHAR),
            objects,
        })
    }

    /// Resolve the drawing's column against the destination page's geometry.
    pub(super) fn position_after_page_break_lookahead(
        &self,
        lookahead: &mut FloatLookahead,
        column: usize,
    ) -> bool {
        let column_count = self.column_layout.count();
        let Some(anchor) = self
            .last_document
            .as_ref()
            .and_then(|document| document.body.as_ref())
            .and_then(|body| body.elements.get(lookahead.anchor_element))
            .and_then(BodyElement::as_paragraph)
        else {
            return false;
        };
        for object in &mut lookahead.objects {
            if column_relative_page_top_bottom_drawing(&object.layout) {
                let index = leading_drawing_column(anchor, object.run_index, column, column_count)
                    .unwrap_or(column);
                object.anchor_column = Some((
                    self.column_layout.start_x(index),
                    self.column_layout.width(index),
                ));
            }
        }
        true
    }

    /// Solve page-fixed collisions before the actual anchor paragraph is laid
    /// out, so the preceding text wraps at the same position as the drawing.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn windows_lookahead_collision_transforms(
        &self,
        lookahead: &FloatLookahead,
        paragraph_index: usize,
        drawings: &[FloatingPaintObject<'_>],
        current_transforms: &HashMap<usize, FloatingObjectTransform>,
        fitted_shape_heights: &HashMap<usize, f64>,
        anchors: FloatingImageAnchors,
    ) -> HashMap<usize, FloatingObjectTransform> {
        let mut resolved = HashMap::new();
        let eligible_next = || {
            lookahead.objects.iter().filter_map(|object| {
                let allow = object.allow_overlap?;
                page_fixed_overlap(&object.layout).then_some((object, allow))
            })
        };
        if self.object_transform_preview.is_some() || eligible_next().next().is_none() {
            return resolved;
        }
        let eligible_current = || {
            drawings.iter().filter_map(|drawing| {
                let allow = self.windows_floating_overlap_option(drawing)?;
                (page_fixed_overlap(drawing.layout())
                    || current_transforms.contains_key(&drawing.run_index()))
                .then_some((drawing, allow))
            })
        };
        let regions = self.object_debug_regions.borrow();
        let previous = || {
            regions.iter().filter(|region| {
                region.page == self.current_page_number && region.paragraph_index < paragraph_index
            })
        };
        if !eligible_next().any(|(_, allow)| !allow)
            && !eligible_current().any(|(_, allow)| !allow)
            && !previous().any(|region| {
                region
                    .drawing_collision
                    .is_some_and(|options| !options.allow_overlap)
            })
            && !self
                .drawing_table_frames()
                .any(|frame| !frame.allow_overlap)
        {
            return resolved;
        }
        let mut frames: Vec<_> = previous()
            .filter_map(DrawingOverlapFrame::from_region)
            .chain(self.drawing_table_frames())
            .collect();
        for (drawing, allow) in eligible_current() {
            let run_index = drawing.run_index();
            let transform = current_transforms
                .get(&run_index)
                .copied()
                .unwrap_or_else(|| match drawing {
                    FloatingPaintObject::Image { image, .. } => self
                        .resolve_floating_object_transform(
                            FloatingObjectTarget {
                                paragraph_index,
                                run_index,
                                kind: FloatingObjectKind::Image,
                            },
                            image.width_px.unwrap_or(anchors.line_height).max(1.0),
                            image.height_px.unwrap_or(anchors.line_height).max(1.0),
                            &image.layout,
                            anchors.paragraph_top,
                            anchors.line_height,
                            anchors.column,
                            None,
                        ),
                    FloatingPaintObject::TextBox { text_box, .. } => self
                        .floating_text_box_transform(
                            text_box,
                            FloatingObjectTarget {
                                paragraph_index,
                                run_index,
                                kind: FloatingObjectKind::TextBox,
                            },
                            anchors.paragraph_top,
                            anchors.line_height,
                            anchors.column,
                            fitted_shape_heights.get(&run_index).copied(),
                            None,
                        ),
                });
            frames.push(DrawingOverlapFrame::new(
                transform,
                DrawingOverlapOptions::new(drawing.layout(), allow),
            ));
        }
        for (object, allow) in eligible_next() {
            let line_height = lookahead.anchor_line_height;
            let transform = self.resolve_floating_object_transform(
                FloatingObjectTarget {
                    paragraph_index: paragraph_index + 1,
                    run_index: object.run_index,
                    kind: object.kind,
                },
                object.width.unwrap_or(line_height).max(1.0),
                object.height.unwrap_or(line_height).max(1.0),
                &object.layout,
                anchors.paragraph_top,
                line_height,
                object.anchor_column.or(anchors.column),
                None,
            );
            let mut frame = DrawingOverlapFrame::new(
                transform,
                DrawingOverlapOptions::new(&object.layout, allow),
            );
            frame.place_after(&frames, self.page_width, !lookahead.modern);
            if frame.transform.x != transform.x || frame.transform.y != transform.y {
                resolved.insert(object.run_index, frame.transform);
            }
            frames.push(frame);
        }
        resolved
    }

    /// Resolve the next paragraph's square drawings against their anchor
    /// lines and apply collision placement before wrapping the text above
    /// them. The unadjusted anchors can give the previous paragraph a
    /// different wrap band.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn measure_windows_drawing_lookahead(
        &mut self,
        lookahead: &FloatLookahead,
        natural_height: f64,
        bottom_border: f64,
        trailing_auto_leading: f64,
        options: &Options,
        numbering_part: Option<&NumberingPart>,
        counter: &NumberingCounter,
        deleted: &RevisionNumberingOffsets,
        section: usize,
    ) -> Result<Option<Vec<FloatExclusion>>, JsValue> {
        let natural_end = self.current_y + natural_height + bottom_border;
        if natural_end >= self.effective_body_bottom() {
            return Ok(None);
        }
        let Some(document) = self.last_document.clone() else {
            return Ok(None);
        };
        let Some(anchor) = document
            .body
            .as_ref()
            .and_then(|body| body.elements.get(lookahead.anchor_element))
        else {
            return Ok(None);
        };
        let saved_y = self.current_y;
        let saved_spacing = self.trailing_spacing_after;
        self.current_y = natural_end + lookahead.space_after;
        self.trailing_spacing_after = Some(TrailingParagraphSpacing::new(
            self.current_page_number,
            self.column_index,
            self.current_y,
            lookahead.space_after,
        ));
        let measured = self.measure_elements_height(
            std::slice::from_ref(anchor),
            options,
            numbering_part,
            counter,
            deleted,
            lookahead.anchor_element,
            section,
            super::keep_next::Measure::Whole {
                past: f64::INFINITY,
            },
        );
        self.current_y = saved_y;
        self.trailing_spacing_after = saved_spacing;
        measured?;
        let Some(measurer) = self.keep_next_measurer.as_ref() else {
            return Ok(None);
        };
        let registered = measurer.object_debug_regions.borrow();
        let column = Some((self.current_column_x(), self.current_column_width()));
        let exclusions = lookahead
            .objects
            .iter()
            .filter_map(|object| {
                let region = registered.iter().find(|region| {
                    region.run_index == object.run_index
                        && !region.inline_picture
                        && region.kind == object.kind
                        && region.page == self.current_page_number
                })?;
                let mut bounds = self.floating_wrap_exclusion_for_transform(
                    object.kind,
                    &object.layout,
                    FloatingObjectTransform {
                        x: region.x,
                        y: region.y,
                        width: region.width,
                        height: region.height,
                        rotation_deg: region.rotation_deg,
                    },
                    object.anchor_column.or(column),
                )?;
                if object.grouped_square_picture {
                    bounds.top = square_picture_wrap_top(bounds.top, trailing_auto_leading);
                }
                // Line-relative shapes wrap the preceding paragraph when they
                // reach its line box, excluding extra automatic leading below it.
                let wrap_end = if lookahead.modern
                    && (page_top_bottom_drawing(&object.layout)
                        || ((object.kind == FloatingObjectKind::TextBox
                            || object.layout.wrap == WrapMode::TopAndBottom)
                            && line_positioned(&object.layout)))
                {
                    natural_end - trailing_auto_leading
                } else {
                    natural_end
                };
                // Touching the preceding band does not require moving it.
                let edge_tolerance = if page_top_bottom_drawing(&object.layout) {
                    PAGE_FLOAT_TOUCH_EPSILON_PX
                } else if object.layout.wrap == WrapMode::TopAndBottom {
                    jade_docx_layout::paragraph_pagination::FLOW_EPSILON_PX
                } else {
                    0.0
                };
                Some(LookaheadExclusion {
                    overlaps: self.float_affects_current_column(&bounds)
                        && bounds.top + edge_tolerance < wrap_end
                        && bounds.bottom > saved_y,
                    page_top_bottom: page_top_bottom_drawing(&object.layout),
                    bounds,
                })
            })
            .collect::<Vec<_>>();
        Ok(select_lookahead_exclusions(
            exclusions,
            lookahead.preceding_column_break,
        ))
    }

    /// Reserve the same indivisible leading bands (and keepNext group) as
    /// ordinary body pagination. A float whose anchor advances must not wrap
    /// the preceding page's text, even if its paragraph offset is negative.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lookahead_anchor_flow_column(
        &mut self,
        lookahead: &FloatLookahead,
        natural_height: f64,
        bottom_border: f64,
        options: &Options,
        numbering_part: Option<&NumberingPart>,
        counter: &NumberingCounter,
        deleted: &RevisionNumberingOffsets,
        section: usize,
    ) -> Result<Option<usize>, JsValue> {
        if !(lookahead.modern
            || (self.column_layout.count() == 1 && lookahead.has_page_top_bottom()))
        {
            return Ok(Some(self.column_index));
        }
        let natural_end = self.current_y + natural_height + bottom_border;
        let bottom = self.effective_body_bottom();
        if natural_end > bottom + jade_docx_layout::paragraph_pagination::FLOW_EPSILON_PX {
            // The earlier paragraph itself continues onto a different flow
            // surface; these exclusions describe only its current surface.
            return Ok(None);
        }
        if let Some(continuous) = lookahead.continuous_section.as_ref() {
            let stays_on_page = self.continuous_float_stays_on_page(
                lookahead,
                continuous,
                natural_end,
                bottom,
                options,
                numbering_part,
                counter,
                deleted,
                section,
            )?;
            return Ok(stays_on_page.then_some(self.column_index));
        }
        if lookahead.anchor_starts_with_page_break || lookahead.keep_anchor_leading_columns {
            // The anchor's text starts after an authored advance; only the
            // preceding paragraph and its fixed wrap band need this column.
            return Ok(Some(self.column_index));
        }
        // The body loop sets last_document before constructing lookahead.
        // Borrow its existing elements only after geometry overlaps, avoiding
        // a deep paragraph/image clone for every next-paragraph float.
        let Some(document) = self.last_document.clone() else {
            return Ok(None);
        };
        let Some(body) = document.body.as_ref() else {
            return Ok(None);
        };
        let last = keep_next::group_end(
            &body.elements,
            lookahead.anchor_element,
            lookahead.section_end,
        )
        .unwrap_or(lookahead.anchor_element);
        let first = lookahead.source_element + 1;
        let Some(group) = body.elements.get(first..=last) else {
            return Ok(None);
        };
        let saved_y = self.current_y;
        let saved_spacing = self.trailing_spacing_after;
        self.current_y = (natural_end + lookahead.space_after).min(bottom);
        self.trailing_spacing_after = Some(TrailingParagraphSpacing::new(
            self.current_page_number,
            self.column_index,
            self.current_y,
            lookahead.space_after,
        ));
        let available = bottom - self.current_y;
        let measure = if first < lookahead.anchor_element {
            keep_next::Measure::Anchor {
                offset: lookahead.anchor_element - first,
                past: available,
            }
        } else {
            keep_next::Measure::GroupHead
        };
        let measured = self.measure_elements_height(
            group,
            options,
            numbering_part,
            counter,
            deleted,
            first,
            section,
            measure,
        );
        self.current_y = saved_y;
        self.trailing_spacing_after = saved_spacing;
        let required = measured?;
        let epsilon = jade_docx_layout::paragraph_pagination::FLOW_EPSILON_PX;
        if required <= available + epsilon {
            return Ok(Some(self.column_index));
        }
        let next_column = self.column_index + 1;
        let fits_next_column = lookahead.after_page_break
            && next_column < self.column_layout.count()
            && required <= bottom - self.current_column_top() + epsilon;
        Ok(fits_next_column.then_some(next_column))
    }

    #[allow(clippy::too_many_arguments)]
    fn continuous_float_stays_on_page(
        &mut self,
        lookahead: &FloatLookahead,
        continuous: &ContinuousSectionFloats,
        natural_end: f64,
        bottom: f64,
        options: &Options,
        numbering_part: Option<&NumberingPart>,
        counter: &NumberingCounter,
        deleted: &RevisionNumberingOffsets,
        section: usize,
    ) -> Result<bool, JsValue> {
        let Some(document) = self.last_document.clone() else {
            return Ok(false);
        };
        let Some(body) = document.body.as_ref() else {
            return Ok(false);
        };
        let outgoing_start = lookahead.source_element + 1;
        let Some(outgoing) = body.elements.get(outgoing_start..continuous.opening) else {
            return Ok(false);
        };
        if outgoing.iter().any(|element| {
            element.as_paragraph().is_none_or(|paragraph| {
                paragraph.runs.iter().any(|run| {
                    run.text
                        .contains([PAGE_BREAK_CHAR, jade_docx_reader::COLUMN_BREAK_CHAR])
                })
            })
        }) {
            return Ok(false);
        }
        let saved_y = self.current_y;
        let saved_spacing = self.trailing_spacing_after;
        self.current_y = natural_end + lookahead.space_after;
        self.trailing_spacing_after = Some(TrailingParagraphSpacing::new(
            self.current_page_number,
            self.column_index,
            self.current_y,
            lookahead.space_after,
        ));
        let result = (|| {
            let available = bottom - self.current_y;
            let remaining = if outgoing.is_empty() {
                0.0
            } else {
                self.measure_elements_height(
                    outgoing,
                    options,
                    numbering_part,
                    counter,
                    deleted,
                    outgoing_start,
                    section,
                    keep_next::Measure::Whole { past: available },
                )?
            };
            self.current_y += remaining;
            let available = bottom - self.current_y;
            let epsilon = jade_docx_layout::paragraph_pagination::FLOW_EPSILON_PX;
            if available < -epsilon {
                return Ok(false);
            }
            let start = self.current_y;
            let mut columns = continuous.columns.clone();
            columns.section_top = Some((self.current_page_number, start));
            let saved_columns = std::mem::replace(&mut self.column_layout, columns);
            let saved_column = std::mem::replace(&mut self.column_index, 0);
            self.trailing_spacing_after = None;
            let fits = (|| {
                let mut prefix_start = continuous.opening;
                for marker in &continuous.opening_column_breaks {
                    let available = bottom - self.current_y;
                    let before = self.measure_elements_height(
                        &body.elements[prefix_start..marker.element],
                        options,
                        numbering_part,
                        counter,
                        deleted,
                        prefix_start,
                        continuous.section,
                        keep_next::Measure::Whole { past: available },
                    )?;
                    if before > available + epsilon {
                        return Ok(false);
                    }
                    let Some(paragraph) = body.elements[marker.element].as_paragraph() else {
                        return Ok(false);
                    };
                    self.current_y += before;
                    let mut tail = paragraph.clone();
                    if let Some((run_index, offset)) = marker.text_split {
                        let mut prefix = paragraph.clone();
                        prefix.runs.truncate(run_index + 1);
                        let penultimate = &mut prefix.runs[run_index];
                        penultimate.replace_text_range(offset..penultimate.text.len(), "");
                        if prefix.runs.iter().any(|run| !run.text.is_empty()) {
                            let spacing = prefix
                                .properties
                                .get_or_insert_with(Default::default)
                                .spacing
                                .get_or_insert_with(Default::default);
                            spacing.after = Some(0.0);
                            spacing.after_lines = None;
                            spacing.after_auto_setting = Some(false);
                            let before_break = BodyElement::from_paragraph(prefix);
                            let available = bottom - self.current_y;
                            let used = self.measure_elements_height(
                                std::slice::from_ref(&before_break),
                                options,
                                numbering_part,
                                counter,
                                deleted,
                                marker.element,
                                continuous.section,
                                keep_next::Measure::Whole { past: available },
                            )?;
                            if used > available + epsilon {
                                return Ok(false);
                            }
                        }
                        tail.runs.drain(..run_index);
                        tail.runs[0].replace_text_range(0..offset + 1, "");
                    } else {
                        for run in &mut tail.runs {
                            run.replace_text_range(0..run.text.len(), "");
                        }
                    }
                    let spacing = tail
                        .properties
                        .get_or_insert_with(Default::default)
                        .spacing
                        .get_or_insert_with(Default::default);
                    spacing.before = Some(0.0);
                    spacing.before_lines = None;
                    spacing.before_auto_setting = Some(false);
                    self.current_y = start;
                    self.column_index = marker.destination;
                    self.trailing_spacing_after = None;
                    let tail = BodyElement::from_paragraph(tail);
                    let marker_height = self.measure_elements_height(
                        std::slice::from_ref(&tail),
                        options,
                        numbering_part,
                        counter,
                        deleted,
                        marker.element,
                        continuous.section,
                        keep_next::Measure::Whole {
                            past: bottom - start,
                        },
                    )?;
                    self.current_y += marker_height;
                    prefix_start = marker.element + 1;
                }
                let available = bottom - self.current_y;
                let opening_height = if prefix_start == continuous.anchor {
                    0.0
                } else {
                    self.measure_elements_height(
                        &body.elements[prefix_start..continuous.anchor],
                        options,
                        numbering_part,
                        counter,
                        deleted,
                        prefix_start,
                        continuous.section,
                        keep_next::Measure::Whole { past: available },
                    )?
                };
                if opening_height > available + epsilon {
                    return Ok(false);
                }
                if continuous.anchor_before_page_end {
                    return Ok(true);
                }
                // The opening occupies column zero. Text after the anchor's
                // leading column break starts at the section top in its own
                // column, so the two heights do not add.
                let Some(paragraph) = body.elements[continuous.anchor].as_paragraph() else {
                    return Ok(false);
                };
                if continuous.leading_columns == 0 {
                    self.current_y += opening_height;
                    let measured = self.measure_keep_next_group(
                        &body.elements[continuous.anchor..=continuous.anchor],
                        options,
                        numbering_part,
                        counter,
                        deleted,
                        continuous.anchor,
                        continuous.section,
                    )?;
                    return Ok(self.current_y + measured <= bottom + epsilon);
                }
                self.column_index = (self.column_index + continuous.leading_columns)
                    .min(self.column_layout.count() - 1);
                self.current_y = start;
                let mut anchor = paragraph.clone();
                for run in &mut anchor.runs {
                    let n = run
                        .text
                        .chars()
                        .take_while(|&ch| ch == jade_docx_reader::COLUMN_BREAK_CHAR)
                        .count();
                    if n != 0 {
                        run.replace_text_range(0..n, "");
                    }
                    if !run.text.is_empty() {
                        break;
                    }
                }
                let tail = BodyElement::from_paragraph(anchor);
                let measured = self.measure_keep_next_group(
                    std::slice::from_ref(&tail),
                    options,
                    numbering_part,
                    counter,
                    deleted,
                    continuous.anchor,
                    continuous.section,
                )?;
                Ok(start + measured <= bottom + epsilon)
            })();
            self.column_layout = saved_columns;
            self.column_index = saved_column;
            fits
        })();
        self.current_y = saved_y;
        self.trailing_spacing_after = saved_spacing;
        result
    }

    /// Gives the look-ahead's text boxes that fit their text the height
    /// they are drawn at (see [`Self::fitted_text_box_height`]), which
    /// `float_lookahead_for` cannot measure.
    pub(super) fn fit_lookahead_text_boxes(
        &mut self,
        lookahead: &mut FloatLookahead,
        elements: &[BodyElement],
    ) {
        let Some(anchor) = elements
            .get(lookahead.anchor_element)
            .and_then(BodyElement::as_paragraph)
        else {
            return;
        };
        for object in &mut lookahead.objects {
            if object.kind != FloatingObjectKind::TextBox {
                continue;
            }
            let Some(run) = anchor.runs.get(object.run_index) else {
                continue;
            };
            let Some(text_box) = run.text_box.as_ref() else {
                continue;
            };
            if text_box.layout.wrap == WrapMode::None {
                continue;
            }
            if let Some(height) = self.fitted_text_box_height(text_box, run.node_id) {
                object.height = Some(height);
            }
        }
    }

    pub(super) fn float_lookahead_wrap_top(
        &self,
        lookahead: &FloatLookahead,
        paragraph_index: usize,
    ) -> f64 {
        if !lookahead.crosses_section() {
            // Ordinary within-section lookahead keeps its existing priority.
            return f64::NEG_INFINITY;
        }
        let anchor_index = paragraph_index + (lookahead.anchor_element - lookahead.source_element);
        lookahead
            .objects
            .iter()
            .filter_map(|object| {
                self.floating_object_wrap_exclusion_in_column(
                    FloatingObjectTarget {
                        paragraph_index: anchor_index,
                        run_index: object.run_index,
                        kind: object.kind,
                    },
                    object.width.unwrap_or(lookahead.anchor_line_height),
                    object.height.unwrap_or(lookahead.anchor_line_height),
                    &object.layout,
                    self.current_y,
                    lookahead.anchor_line_height,
                    object.anchor_column,
                    None,
                )
                .map(|bounds| bounds.top)
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// Wrap exclusions for the next paragraph's objects that this paragraph
    /// must wrap around, given its lines laid out without them. `None` when
    /// none applies.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn float_lookahead_exclusions(
        &self,
        lookahead: &FloatLookahead,
        paragraph_index: usize,
        natural_lines: &[WrappedLine],
        line_left: f64,
        line_right: f64,
        paragraph_style: &ParagraphStyle,
        paragraph_top_y: f64,
        text_top_y: f64,
        natural_height: f64,
        bottom_border: f64,
        line_height: f64,
        vertical_wrap_leading: f64,
        collision_transforms: &HashMap<usize, FloatingObjectTransform>,
    ) -> Option<Vec<FloatExclusion>> {
        let anchor_paragraph_index =
            paragraph_index + (lookahead.anchor_element - lookahead.source_element);
        let last = natural_lines.last()?;
        let text_width = last
            .clusters
            .iter()
            .rposition(|cluster| !cluster.is_whitespace)
            .map(|end| {
                last.clusters[..=end]
                    .iter()
                    .map(|cluster| cluster.width)
                    .sum::<f64>()
            });
        // Legacy touch detection needs visible text on the final line. In
        // mode 15 an earlier line may overlap even if a manual break leaves
        // the final line empty.
        let has_visible_text = text_width.is_some();
        if !lookahead.modern && !has_visible_text && !lookahead.has_page_top_bottom() {
            return None;
        }
        let text_width = text_width.unwrap_or(0.0);
        let start = line_left
            + if natural_lines.len() == 1 {
                paragraph_style.first_line_indent
            } else {
                0.0
            };
        let free = (line_right - start - text_width).max(0.0);
        let text_left = start
            + match paragraph_style.alignment.as_str() {
                "center" => free / 2.0,
                "right" | "end" => free,
                _ => 0.0,
            };
        let text_right = text_left + text_width;
        // Allow for rounding where the shape only touches the space after.
        const TOUCH_EPSILON_PX: f64 = 0.01;
        let exclusions = lookahead
            .objects
            .iter()
            .filter(|object| {
                lookahead.modern
                    || page_positioned(&object.layout)
                    || paragraph_offset(&object.layout)
                        .is_some_and(|offset| offset + lookahead.anchor_gap <= TOUCH_EPSILON_PX)
            })
            .filter_map(|object| {
                let page_vertical = page_top_bottom_drawing(&object.layout);
                if let Some(&transform) = collision_transforms.get(&object.run_index) {
                    return self
                        .floating_wrap_exclusion_for_transform(
                            object.kind,
                            &object.layout,
                            transform,
                            object
                                .anchor_column
                                .or(Some((self.current_column_x(), self.current_column_width()))),
                        )
                        .map(|bounds| (bounds, true, page_vertical));
                }
                // Modern Word uses the anchor's first-pass position; legacy
                // Word lays it out as if this earlier paragraph anchored it.
                let anchor_top = if lookahead.modern {
                    text_top_y + natural_height + bottom_border + lookahead.anchor_spacing
                } else {
                    paragraph_top_y
                };
                let object_line_height = if lookahead.modern {
                    lookahead.anchor_line_height
                } else {
                    line_height
                };
                self.floating_object_wrap_exclusion_in_column(
                    FloatingObjectTarget {
                        paragraph_index: anchor_paragraph_index,
                        run_index: object.run_index,
                        kind: object.kind,
                    },
                    object.width.unwrap_or(object_line_height).max(1.0),
                    object.height.unwrap_or(object_line_height).max(1.0),
                    &object.layout,
                    anchor_top,
                    object_line_height,
                    object.anchor_column,
                    None,
                )
                .map(|bounds| (bounds, false, page_vertical))
            })
            .map(|(bounds, collision_adjusted, page_vertical)| {
                // A moved page drawing can overlap a fragment already routed
                // around a closer drawing. In that case the final line's
                // unwrapped text width does not describe its occupied lanes.
                let overlaps = if page_vertical {
                    bounds.top + PAGE_FLOAT_TOUCH_EPSILON_PX
                        < text_top_y + natural_height - vertical_wrap_leading
                        && bounds.bottom > text_top_y
                } else if lookahead.modern || collision_adjusted {
                    bounds.top < text_top_y + natural_height - TOUCH_EPSILON_PX
                        && bounds.bottom > text_top_y + TOUCH_EPSILON_PX
                        && line_right > bounds.left
                        && line_left < bounds.right
                } else {
                    has_visible_text && text_right > bounds.left && text_left < bounds.right
                };
                LookaheadExclusion {
                    overlaps: overlaps && self.float_affects_current_column(&bounds),
                    bounds,
                    page_top_bottom: page_vertical,
                }
            })
            .collect::<Vec<_>>();
        select_lookahead_exclusions(exclusions, lookahead.preceding_column_break)
    }

    /// Where the anchor paragraph at `body_element_index` places its floating
    /// objects: its top, or the first pass's top while a pin holds them.
    pub(super) fn float_anchor_top(&self, body_element_index: usize, paragraph_top_y: f64) -> f64 {
        self.float_lookahead_pin
            .filter(|pin| {
                pin.element == body_element_index
                    && pin.page_number == self.current_page_number
                    && pin.column_index == self.column_index
            })
            .map_or(paragraph_top_y, |pin| paragraph_top_y - pin.shift)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The paragraph before a fitted box's anchor wraps around the box as it
    /// is drawn: the look-ahead carries the fitted height, not the saved one.
    #[test]
    fn look_ahead_takes_a_fitted_box_at_its_fitted_height() {
        let mut renderer = super::super::recording_host::recording_renderer();
        let paragraph = |text: &str| Paragraph {
            runs: vec![Run {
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
            }],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };
        let mut text_box = RunTextBox {
            width_px: Some(200.0),
            height_px: Some(24.0),
            blocks: ["First line", "Second line", "Third line"]
                .into_iter()
                .map(|text| BodyElement::from_paragraph(paragraph(text)))
                .collect(),
            ..RunTextBox::default()
        };
        text_box.extras_mut().fits_shape_to_text = true;
        text_box.extras_mut().fit_baseline = jade_docx_reader::TextFitBaseline::Refit;
        text_box.layout.kind = RunImageKind::Floating;
        text_box.layout.wrap = WrapMode::Square;
        let mut anchor = paragraph("");
        anchor.runs[0].text_box = Some(text_box.clone());
        let elements = vec![
            BodyElement::from_paragraph(paragraph("before")),
            BodyElement::from_paragraph(anchor),
        ];
        let mut lookahead = FloatLookahead {
            anchor_element: 1,
            source_element: 0,
            deferred_page: None,
            continuous_section: None,
            anchor_gap: 0.0,
            anchor_spacing: 0.0,
            anchor_line_height: 14.0,
            section_end: 2,
            space_after: 0.0,
            modern: true,
            preceding_column_break: false,
            after_page_break: false,
            anchor_starts_with_page_break: false,
            keep_anchor_leading_columns: false,
            objects: vec![LookaheadObject {
                run_index: 0,
                kind: FloatingObjectKind::TextBox,
                width: text_box.width_px,
                height: text_box.height_px,
                layout: text_box.layout.clone(),
                allow_overlap: None,
                grouped_square_picture: false,
                anchor_column: None,
            }],
        };
        renderer.fit_lookahead_text_boxes(&mut lookahead, &elements);
        let fitted = renderer
            .fitted_text_box_height(&text_box, None)
            .expect("the box refits");
        assert!(fitted > 24.0 + 14.0, "three lines: {fitted}");
        assert_eq!(lookahead.objects[0].height, Some(fitted));

        // A box text runs over has no exclusion to size.
        lookahead.objects[0].height = Some(24.0);
        lookahead.objects[0].layout.wrap = WrapMode::None;
        let BodyElement::Paragraph(anchor) = &elements[1] else {
            unreachable!()
        };
        let mut elements = elements.clone();
        let mut over = (**anchor).clone();
        over.runs[0].text_box.as_mut().unwrap().layout.wrap = WrapMode::None;
        elements[1] = BodyElement::from_paragraph(over);
        renderer.fit_lookahead_text_boxes(&mut lookahead, &elements);
        assert_eq!(lookahead.objects[0].height, Some(24.0));
    }
}
