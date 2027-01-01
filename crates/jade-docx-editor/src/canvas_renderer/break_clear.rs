//! Text-wrapping breaks that clear floating objects (`w:br/@w:clear`,
//! ECMA-376 Part 1 §17.3.3.1): the line after the break starts below the
//! objects on the cleared side instead of wrapping beside them.
//!
//! The renderer moves that line by adding a full-width exclusion from its top
//! to the bottom of the objects it must clear, then replanning the paragraph's
//! float segments. The planner then advances the line exactly as it does past
//! a band that objects fully cover.

use super::*;
use jade_docx_layout::line_wrap::{FloatLineSegment, WINDOWS_SQUARE_WRAP_MINIMUM_WIDTH_PX};
use jade_docx_reader::BreakClear;

impl<P: Painter> CanvasRenderer<P>
where
    P::Error: PainterError,
{
    /// Moves the line after each clearing break below the objects it clears.
    /// Adds the clearances to `exclusions`, so later replans keep them.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn clear_floats_after_breaks(
        &mut self,
        paragraph_style: &mut ParagraphStyle,
        exclusions: &mut Vec<FloatExclusion>,
        text: &str,
        run_styles: &[RunStyle],
        content_left: f64,
        content_right: f64,
        column_right: f64,
        line_height: f64,
        contour_font_box: Option<f64>,
        line_bottom_leading: f64,
        mark_font_box: Option<(f64, f64)>,
        object_line_extra_px: Option<f64>,
        numbering_ascent: Option<f64>,
    ) -> Result<(), JsValue> {
        if paragraph_style.break_clears.is_empty() || paragraph_style.float_line_segments.is_empty()
        {
            return Ok(());
        }
        let floats: Vec<FloatExclusion> = self
            .active_float_exclusions
            .iter()
            .filter(|entry| entry.page_number == self.current_page_number)
            .map(|entry| entry.bounds.clone())
            .chain(exclusions.iter().cloned())
            .collect();
        // Each pass clears one break past one more object: stacked objects
        // can each leave the next line beside the one below.
        let passes = paragraph_style.break_clears.len() * (floats.len() + 1);
        for _ in 0..passes {
            let lines = self.wrap_text_into_lines_cached(
                text,
                run_styles,
                content_left,
                paragraph_style,
                0,
                column_right,
            )?;
            let Some((clearance, band_end)) = lines.iter().enumerate().find_map(|(index, line)| {
                let LineBreakKind::Hard(clear) = line.break_kind else {
                    return None;
                };
                if clear == BreakClear::None || index + 1 >= lines.len() {
                    return None;
                }
                let windows = paragraph_style.word_platform
                    == jade_docx_layout::line_metrics::WordLayoutPlatform::Windows;
                let mut next_band = index + 1;
                if windows {
                    while paragraph_style.line_shares_float_band(next_band) {
                        next_band += 1;
                    }
                }
                let top = self.current_y
                    + WrappedLine::physical_height_px(
                        &lines[..=index],
                        paragraph_style,
                        line_height,
                        mark_font_box,
                        object_line_extra_px,
                        numbering_ascent,
                    )
                    + paragraph_style.skipped_float_height_before(next_band, line_height);
                let windows_frame = paragraph_style
                    .float_line_segments
                    .get(index)
                    .filter(|_| windows)
                    .map(|segment| {
                        let legacy = paragraph_style
                            .east_asian_rules
                            .compatibility_mode
                            .is_some_and(|mode| mode < 15);
                        (legacy, segment)
                    });
                let exclusion = clearance(
                    clear,
                    &floats,
                    top,
                    line_height,
                    content_left,
                    content_right,
                    windows_frame,
                )?;
                let band_end = line.break_range.filter(|_| next_band > index + 1);
                Some((exclusion, band_end.map(|(offset, _)| offset)))
            }) else {
                break;
            };
            if let Some(offset) = band_end {
                let ends = &mut paragraph_style.break_clear_band_ends;
                if let Err(index) = ends.binary_search(&offset) {
                    ends.insert(index, offset);
                }
            }
            exclusions.push(clearance);
            paragraph_style.float_line_segments = self.plan_paragraph_float_segments(
                self.current_y,
                line_height,
                content_left,
                content_right,
                exclusions,
                contour_font_box,
                paragraph_style.word_grid_line_sizing.is_none(),
                None,
                line_bottom_leading,
                paragraph_style.line_indent(0),
                false,
            );
        }
        Ok(())
    }
}

/// A full-width exclusion from `line_top` to the bottom of the objects that
/// `clear` makes the line starting at `line_top` avoid, or `None` when no
/// such object reaches that line.
fn clearance(
    clear: BreakClear,
    floats: &[FloatExclusion],
    line_top: f64,
    line_height: f64,
    content_left: f64,
    content_right: f64,
    windows_frame: Option<(bool, &FloatLineSegment)>,
) -> Option<FloatExclusion> {
    // Touching edges leave the line free, as the planner treats them.
    const EDGE_PX: f64 = 1.0e-6;
    let content_middle = (content_left + content_right) / 2.0;
    let bottom = floats
        .iter()
        .filter(|bounds| {
            bounds.top < line_top + line_height
                && bounds.bottom > line_top + EDGE_PX
                && bounds.right > content_left
                && bounds.left < content_right
        })
        .filter(|bounds| {
            let full_width = bounds.left == f64::NEG_INFINITY || bounds.right == f64::INFINITY;
            if let Some((legacy, frame)) = windows_frame.filter(|_| {
                !full_width
                    && bounds.wrap_text == WrapTextSide::BothSides
                    && bounds.polygon.is_none()
            }) {
                // Word clears the object on the side of the text fragment
                // ending at the break. Compatibility modes below 15 only
                // clear a left object if the left gap is under 18 pt.
                if frame.start_x >= bounds.right - EDGE_PX {
                    return clear == BreakClear::All
                        || (clear == BreakClear::Left
                            && (!legacy
                                || bounds.left - content_left
                                    < WINDOWS_SQUARE_WRAP_MINIMUM_WIDTH_PX - EDGE_PX));
                }
                if frame.start_x + frame.width <= bounds.left + EDGE_PX {
                    return matches!(clear, BreakClear::All | BreakClear::Right);
                }
            }
            let left_side = full_width || (bounds.left + bounds.right) / 2.0 < content_middle;
            match clear {
                BreakClear::None => false,
                BreakClear::All => true,
                BreakClear::Left => left_side,
                BreakClear::Right => full_width || !left_side,
            }
        })
        .map(|bounds| bounds.bottom)
        .filter(|bottom| bottom.is_finite())
        .max_by(f64::total_cmp)?;
    Some(FloatExclusion {
        top: line_top + EDGE_PX,
        bottom,
        left: f64::NEG_INFINITY,
        right: f64::INFINITY,
        wrap_text: Default::default(),
        fixed_wrap_span: None,
        square_drawing: false,
        polygon: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn float(left: f64, right: f64) -> FloatExclusion {
        FloatExclusion {
            top: 100.0,
            bottom: 196.0,
            left,
            right,
            wrap_text: Default::default(),
            fixed_wrap_span: None,
            square_drawing: false,
            polygon: None,
        }
    }

    #[test]
    fn clears_only_objects_on_the_cleared_side() {
        let left = float(96.0, 300.0);
        let right = float(500.0, 720.0);
        let at = |clear, floats: &[FloatExclusion]| {
            clearance(clear, floats, 120.0, 20.0, 96.0, 720.0, None).map(|bounds| bounds.bottom)
        };
        assert_eq!(
            at(BreakClear::All, std::slice::from_ref(&left)),
            Some(196.0)
        );
        assert_eq!(
            at(BreakClear::Left, std::slice::from_ref(&left)),
            Some(196.0)
        );
        assert_eq!(at(BreakClear::Right, std::slice::from_ref(&left)), None);
        assert_eq!(at(BreakClear::None, std::slice::from_ref(&left)), None);
        assert_eq!(at(BreakClear::Left, std::slice::from_ref(&right)), None);
        let mut lower_right = right;
        lower_right.bottom = 250.0;
        assert_eq!(
            at(BreakClear::Right, &[left.clone(), lower_right.clone()]),
            Some(250.0)
        );
        assert_eq!(at(BreakClear::All, &[left, lower_right]), Some(250.0));
    }

    #[test]
    fn a_line_below_the_object_needs_no_clearance() {
        let left = float(96.0, 300.0);
        assert_eq!(
            clearance(BreakClear::All, &[left], 196.0, 20.0, 96.0, 720.0, None),
            None
        );
    }
}
