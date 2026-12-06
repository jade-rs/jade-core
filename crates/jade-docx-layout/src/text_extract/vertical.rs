use super::{
    direction_prefers_horizontal_latin, hyperlink_spans_for_wrapped_line,
    should_emit_word_oracle_line, text_spans_for_wrapped_line, wrapped_line_baseline_offset,
    LineInfo, ParagraphLayoutInput, SectionLayoutGeometry, TextColumnLayout, VerticalTableFragment,
    EPS,
};
use crate::line_wrap::{
    layout_section_text_vertically_on_grid, run_styles_for_text_range, LineWrapContext,
};
use jade_docx_reader::{TextDirection, COLUMN_BREAK_CHAR, PAGE_BREAK_CHAR};

fn advance_band(
    bands: &TextColumnLayout,
    force_page: bool,
    page: &mut usize,
    band: &mut usize,
    top: &mut f64,
) {
    if force_page || *band + 1 >= bands.len() {
        *page += 1;
        *band = 0;
    } else {
        *band += 1;
    }
    *top = bands.left(*band);
}

#[derive(Default)]
pub(super) struct VerticalSectionFlow {
    pub(super) used_width: f64,
    spacing_after: f64,
    pub(super) text_bottom: f64,
}

impl VerticalSectionFlow {
    pub(super) fn advance_band(
        &mut self,
        bands: &TextColumnLayout,
        force_page: bool,
        page: &mut usize,
        band: &mut usize,
        top: &mut f64,
    ) {
        advance_band(bands, force_page, page, band, top);
        *self = Self::default();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paragraph<C: LineWrapContext>(
        &mut self,
        context: &C,
        input: &ParagraphLayoutInput,
        geometry: &SectionLayoutGeometry,
        lines: &mut Vec<LineInfo>,
        page: &mut usize,
        band: &mut usize,
        top: &mut f64,
        section_consumes_final_break: bool,
    ) -> Result<(), C::Error> {
        let bands = geometry.vertical_bands.as_ref().expect("vertical bands");
        let direction = geometry.text_direction.expect("vertical direction");
        let line_height = input.line_height_px.max(1.0);
        let style = &input.paragraph_style;
        let grid_spacing = style
            .doc_grid_snap_to_chars
            .then_some(style.doc_grid_char_space_px)
            .flatten();
        let exact_pitch = style.exact_line_spacing
            && style.word_platform == crate::line_metrics::WordLayoutPlatform::Mac;
        let content_width = geometry.content_right_x - geometry.content_left_x;
        let indent = style.line_indent(0);
        self.used_width += (input.spacing_before_px - self.spacing_after).max(0.0);
        let mut line_index = 0;
        let mut start = 0;
        for (end, marker) in input
            .text
            .match_indices([PAGE_BREAK_CHAR, COLUMN_BREAK_CHAR])
            .chain(std::iter::once((input.text.len(), "")))
        {
            let mut chunk_start = start;
            if *top > bands.left(*band) + EPS && bands.right(*band) - *top < line_height {
                self.advance_band(bands, false, page, band, top);
            }
            // Rewrap the remaining text when a new band provides a different
            // writing length, including a fresh band after a table.
            while chunk_start < end || input.text.is_empty() {
                let styles;
                let run_styles = if chunk_start == 0 && end == input.text.len() {
                    input.run_styles.as_slice()
                } else {
                    styles = run_styles_for_text_range(&input.run_styles, chunk_start, end);
                    &styles
                };
                let available_height = |band: usize, top: f64| {
                    (bands.right(band) - top - indent - style.right_indent).max(line_height)
                };
                let chunk_height = available_height(*band, *top);
                let layout = layout_section_text_vertically_on_grid(
                    context,
                    &input.text[chunk_start..end],
                    run_styles,
                    direction_prefers_horizontal_latin(direction),
                    chunk_start,
                    Some(chunk_height),
                    line_height,
                    grid_spacing,
                )?;
                let mut rewrap_at = None;
                for (column, range) in layout.column_ranges.into_iter().enumerate() {
                    let pitch = if exact_pitch {
                        line_height
                    } else {
                        line_height.max(layout.column_widths.get(column).copied().unwrap_or(0.0))
                    };
                    if self.used_width > EPS && self.used_width + pitch > content_width + EPS {
                        self.advance_band(bands, false, page, band, top);
                        if (available_height(*band, *top) - chunk_height).abs() > EPS {
                            let first = &layout.lines[range.start];
                            rewrap_at = first
                                .segments
                                .first()
                                .map(|segment| segment.start)
                                .or_else(|| first.break_range.map(|(start, _)| start));
                            if rewrap_at.is_some() {
                                break;
                            }
                        }
                    }
                    let x = if direction == TextDirection::TbRl {
                        geometry.content_right_x - self.used_width - pitch
                    } else {
                        geometry.content_left_x + self.used_width
                    };
                    self.used_width += pitch;
                    let mut y = *top + indent;
                    for line in &layout.lines[range] {
                        let text: String = line
                            .segments
                            .iter()
                            .map(|segment| segment.text.as_str())
                            .collect();
                        let line_text = text.trim_end();
                        let advance = line
                            .clusters
                            .iter()
                            .map(|cluster| cluster.width)
                            .sum::<f64>()
                            .max(1.0);
                        if should_emit_word_oracle_line(line_text) {
                            let first = line.segments.first().expect("visible vertical segment");
                            let last = line.segments.last().expect("visible vertical segment");
                            lines.push(LineInfo {
                                index: lines.len(),
                                paragraph_index: input.paragraph_index,
                                line_index_in_paragraph: line_index,
                                page: *page + 1,
                                text: line_text.to_owned(),
                                start: first.start,
                                end: last.end,
                                x,
                                y,
                                baseline: y + wrapped_line_baseline_offset(line, advance),
                                width: 0.0,
                                height: advance,
                                spans: text_spans_for_wrapped_line(line),
                                hyperlinks: hyperlink_spans_for_wrapped_line(line),
                            });
                            line_index += 1;
                        }
                        y += advance;
                    }
                    self.text_bottom = self.text_bottom.max(y);
                }
                let Some(restart) = rewrap_at else {
                    break;
                };
                chunk_start = restart;
            }
            start = end + marker.len();
            if !marker.is_empty() && !(section_consumes_final_break && start == input.text.len()) {
                self.advance_band(bands, marker.starts_with(PAGE_BREAK_CHAR), page, band, top);
            }
        }
        self.spacing_after = input.spacing_after_px;
        self.used_width += self.spacing_after;
        Ok(())
    }
}

pub(super) struct VerticalTableFlow<'a> {
    pub(super) bands: &'a TextColumnLayout,
    pub(super) band: &'a mut usize,
    pub(super) body_index: usize,
    pub(super) opening_right: Option<f64>,
    pub(super) fragments: &'a mut Vec<VerticalTableFragment>,
    pub(super) fragment_end: f64,
}

pub(super) struct VerticalTableHeader {
    pub(super) page: usize,
    pub(super) band: usize,
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) lines: std::ops::Range<usize>,
    pub(super) heights: Vec<f64>,
}

impl VerticalTableFlow<'_> {
    pub(super) fn advance(&mut self, page: &mut usize, y: &mut f64, force_page: bool) {
        advance_band(self.bands, force_page, page, self.band, y);
    }

    pub(super) fn record_row(&mut self, page: usize, x: f64, y: f64, widths: &[f64], height: f64) {
        let current = self.fragments.last_mut().filter(|fragment| {
            fragment.body_index == self.body_index
                && fragment.page == page
                && (fragment.x - x).abs() < EPS
                && (self.fragment_end - y).abs() < EPS
        });
        if let Some(fragment) = current {
            fragment.row_heights.push(height);
        } else {
            self.fragments.push(VerticalTableFragment {
                body_index: self.body_index,
                page,
                x,
                y,
                column_widths: widths.to_vec(),
                row_heights: vec![height],
            });
        }
        self.fragment_end = y + height;
    }

    pub(super) fn repeat_header(
        &mut self,
        header: &VerticalTableHeader,
        lines: &mut Vec<LineInfo>,
        page: usize,
        x: f64,
        y: &mut f64,
        widths: &[f64],
    ) {
        let shift_x = x - header.x;
        let shift_y = *y - header.y;
        for line_index in header.lines.clone() {
            let mut line = lines[line_index].clone();
            line.index = lines.len();
            line.page = page;
            line.x += shift_x;
            line.y += shift_y;
            line.baseline += shift_y;
            lines.push(line);
        }
        for &height in &header.heights {
            self.record_row(page, x, *y, widths, height);
            *y += height;
        }
    }
}
