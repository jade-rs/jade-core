//! Text of a table cell wraps around the drawings and tables anchored in
//! that cell.
//!
//! Word for Mac 16.118 does so alike in body, header and footer tables, and
//! makes the row hold the drawings.

use super::*;
use jade_docx_layout::line_metrics::WordLayoutPlatform;
use jade_docx_layout::line_wrap::{FloatLineSegment, WINDOWS_SQUARE_WRAP_MINIMUM_WIDTH_PX};
use jade_docx_reader::{WrapMode, WrapTextSide};

/// Lanes and band edges closer than this (px) are equal.
const EDGE_PX: f64 = 1.0e-6;
/// The narrowest lane that takes text: Word leaves 17pt empty and fills 19pt.
/// The 18pt between them is the limit Word for Windows was measured to have.
const MINIMUM_LANE_PX: f64 = WINDOWS_SQUARE_WRAP_MINIMUM_WIDTH_PX - EDGE_PX;

/// A drawing's wrap area, from the top left of the cell's content.
#[derive(Clone, Copy, Debug)]
struct Obstacle {
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
    side: WrapTextSide,
    /// Compatibility mode below 15 (Word 2013).
    legacy: bool,
    /// A table holds its own height in the cell; a drawing does not.
    table: bool,
}

impl Obstacle {
    /// The interval between `left` and `right` this drawing keeps text out of.
    fn blocked(&self, left: f64, right: f64) -> (f64, f64) {
        let lanes = (self.left - left, right - self.right);
        let side = match self.side {
            // Of two equal lanes Word takes the right one, and the left one
            // before compatibility mode 15.
            WrapTextSide::Largest
                if lanes.0 - lanes.1 > EDGE_PX
                    || (self.legacy && (lanes.0 - lanes.1).abs() <= EDGE_PX) =>
            {
                WrapTextSide::Left
            }
            WrapTextSide::Largest => WrapTextSide::Right,
            side => side,
        };
        match side {
            WrapTextSide::Left => (self.left, right),
            WrapTextSide::Right => (left, self.right),
            _ => (self.left, self.right),
        }
    }
}

/// The drawings a cell's text wraps around, collected paragraph by paragraph.
pub(super) struct CellFloatWrap {
    platform: Option<WordLayoutPlatform>,
    cell: CellAnchorFrame,
    obstacles: Vec<Obstacle>,
}

impl CellFloatWrap {
    /// A cell whose content is `content_width` wide between `padding`.
    pub(super) fn new(horizontal_text: bool, content_width: f64, padding: &CellPadding) -> Self {
        let platform = jade_docx_layout::line_metrics::word_layout_platform();
        Self {
            platform: horizontal_text.then_some(platform),
            cell: CellAnchorFrame {
                cell_left: -padding.left,
                cell_width: content_width + padding.horizontal(),
                content_width,
                ..CellAnchorFrame::default()
            },
            obstacles: Vec::new(),
        }
    }

    /// Adds the drawings of a paragraph whose first line starts at `top`.
    /// Only those placed from their paragraph have a position before the row
    /// has a height.
    pub(super) fn anchor(
        &mut self,
        objects: &[CellFloatingObject],
        top: f64,
        line_height: f64,
        compatibility_mode: Option<u32>,
    ) {
        if self.platform != Some(WordLayoutPlatform::Mac) {
            return;
        }
        for object in objects {
            let layout = object.layout();
            let from_paragraph = layout.simple_position.is_none()
                && layout.position_v.as_ref().is_some_and(|position| {
                    position.offset_px.is_some()
                        && matches!(position.relative_from.as_deref(), None | Some("paragraph"))
                });
            let in_cell = compatibility_mode.is_some_and(|mode| mode >= 15)
                || layout.options().layout_in_cell != Some(false);
            let square = layout.wrap == WrapMode::Square;
            if !from_paragraph
                || !in_cell
                || layout.rotation_deg.is_some_and(|degrees| degrees != 0.0)
                || !(square || layout.wrap == WrapMode::TopAndBottom)
            {
                continue;
            }
            let (width, height) = match &object.kind {
                CellFloatingKind::Picture(image) => (image.width_px, image.height_px),
                CellFloatingKind::TextBox(text_box) => (text_box.width_px, text_box.height_px),
            };
            let (Some(width), Some(height)) = (width, height) else {
                continue;
            };
            let frame = CellAnchorFrame {
                paragraph_top: top,
                paragraph_height: line_height,
                ..self.cell
            };
            let ((x, y), _) = cell_floating_origin(layout, &frame, width, height, 1, 1);
            let distances = layout.wrap_distances();
            let (left, right) = if square {
                (
                    x - distances.left.unwrap_or(0.0),
                    x + width + distances.right.unwrap_or(0.0),
                )
            } else {
                (f64::NEG_INFINITY, f64::INFINITY)
            };
            self.obstacles.push(Obstacle {
                top: y - distances.top.unwrap_or(0.0),
                bottom: y + height + distances.bottom.unwrap_or(0.0),
                left,
                right,
                side: if square {
                    layout.wrap_text
                } else {
                    WrapTextSide::BothSides
                },
                legacy: compatibility_mode.is_some_and(|mode| mode < 15),
                table: false,
            });
        }
    }

    /// Places a table floating from the paragraph at `top`. The returned
    /// origin is relative to the cell's text edge and the paragraph top.
    pub(super) fn anchor_table(
        &mut self,
        layout: &NestedTableLayout,
        top: f64,
        parent_rules: [f64; 2],
        parent_origin: CellPrintOrigin,
        modern: bool,
    ) -> Option<(f64, f64)> {
        let table = &layout.table;
        let platform = self.platform?;
        let from_text = table
            .style
            .get("table-position-vertical-anchor")
            .is_some_and(|a| a.trim().eq_ignore_ascii_case("text"));
        if !from_text || !table_floats(table) {
            return None;
        }
        let windows = platform == WordLayoutPlatform::Windows;
        // Word's cell-relative margin frame applies to imported w:tblpPr.
        // Programmatic tables use the renderer's page margin frame. Facing
        // anchors and negative offsets also need the final page geometry.
        if windows
            && (!table.style.contains_key("ooxml-table")
                || floating_table_facing_alignment(table).is_some()
                || windows_floating_y_twips(table) < 0)
        {
            return None;
        }
        let width = self.cell.content_width;
        let mut leading = leading_cell_border_half_px(table, false);
        let mut trailing = trailing_cell_border_half_px(table);
        let mut page_left = 0.0;
        let mut page_width = width;
        let mut correction = 0.0;
        if windows {
            // Word treats the inside of the cell rules as its page.
            // The text and margin anchors both use the padded interval.
            let [left, right] = parent_rules.map(|rule| (rule * 7.5).floor() / 15.0);
            page_left = self.cell.cell_left + left;
            page_width = self.cell.cell_width - left - right;
            leading = (leading * 15.0).round() / 15.0;
            if trailing == 0.0 && !floating_trailing_rule_is_hidden(table) {
                trailing = points_to_px(0.75);
            } else if !modern {
                trailing = (trailing * 15.0).floor() / 15.0;
            }
            // Use the same origin as the parent text at half-rule ties.
            use jade_docx_layout::windows_print::position_units;
            correction = parent_origin.offset_units / position_units(1.0) - parent_origin.offset_px;
        }
        let frame_width = leading + layout.width + trailing;
        let mut left = compute_floating_table_x_in_frames(
            0.0,
            width,
            page_width,
            0.0,
            width,
            frame_width,
            table,
            1,
        )?;
        if windows
            && table
                .style
                .get("table-position-horizontal-anchor")
                .is_some_and(|a| a.trim().eq_ignore_ascii_case("page"))
        {
            left += page_left;
        }
        if windows && !modern {
            left = (left * 15.0 + 1e-8).floor() / 15.0;
        }
        // A paragraph-relative displacement is independent of page parity.
        let y = compute_floating_table_y(0.0, 0.0, 0.0, 0.0, layout.height, table, None, 1)?;
        let bounds = floating_table_text_exclusion(
            table,
            FloatingTableFrame {
                page_number: 1,
                first_paragraph: 0,
                left,
                right: left + frame_width,
                top: top + y,
                bottom: top + y + layout.height,
                prevents_overlap: false,
            },
        );
        self.obstacles.push(Obstacle {
            top: bounds.top,
            bottom: bounds.bottom,
            left: bounds.left,
            right: bounds.right,
            side: WrapTextSide::BothSides,
            legacy: false,
            table: true,
        });
        Some((left + leading + correction, y))
    }

    /// The lanes, from `left`, for lines of `line_height` from `top` down to
    /// the first line below every drawing. Empty when none is in the way.
    pub(super) fn segments(
        &self,
        top: f64,
        line_height: f64,
        left: f64,
        right: f64,
    ) -> Vec<FloatLineSegment> {
        let mut segments = Vec::new();
        if line_height <= 0.0 || self.bottom() <= top + EDGE_PX {
            return segments;
        }
        let mut line_top = top;
        let mut clearance = 0.0;
        loop {
            let mut blocked = Vec::new();
            let mut next_top = f64::INFINITY;
            for obstacle in &self.obstacles {
                if obstacle.bottom > line_top + EDGE_PX
                    && obstacle.top < line_top + line_height - EDGE_PX
                {
                    blocked.push(obstacle.blocked(left, right));
                    next_top = next_top.min(obstacle.bottom);
                }
            }
            blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
            blocked.push((right, right));
            let mut cursor = left;
            let mut shares_band = false;
            for (start, end) in blocked {
                let width = start.min(right) - cursor;
                if width >= MINIMUM_LANE_PX || next_top.is_infinite() {
                    segments.push(FloatLineSegment {
                        start_x: cursor - left,
                        width: width.max(1.0),
                        skipped_lines_before: 0,
                        exact_clearance_height: std::mem::take(&mut clearance),
                        shares_band_with_previous: shares_band,
                        windows_square_drawing: false,
                        windows_one_sided_contour: false,
                    });
                    shares_band = true;
                }
                cursor = cursor.max(end);
            }
            if next_top.is_infinite() && line_top + EDGE_PX >= self.bottom() {
                return segments;
            }
            if shares_band {
                line_top += line_height;
            } else {
                clearance += next_top - line_top;
                line_top = next_top;
            }
        }
    }

    /// The bottom of the lowest obstacle, or zero.
    fn bottom(&self) -> f64 {
        self.obstacles
            .iter()
            .map(|obstacle| obstacle.bottom)
            .fold(0.0, f64::max)
    }

    /// The bottom of the lowest drawing, or zero.
    pub(super) fn drawing_bottom(&self) -> f64 {
        self.obstacles
            .iter()
            .filter(|obstacle| !obstacle.table)
            .map(|obstacle| obstacle.bottom)
            .fold(0.0, f64::max)
    }
}

/// Moves the lines of `paragraph` into the lanes they were wrapped for.
/// `width` is the paragraph's own line width.
pub(super) fn place_lines_in_lanes(
    paragraph: &mut CellParagraph,
    segments: &[FloatLineSegment],
    width: f64,
) {
    if segments.is_empty() {
        return;
    }
    let line_height = paragraph.line_height;
    let exact = paragraph.exact_line_spacing;
    let mut previous_advance = 0.0;
    for (line, segment) in Rc::make_mut(&mut paragraph.lines).iter_mut().zip(segments) {
        line.left_inset += segment.start_x;
        line.right_inset += width - segment.start_x - segment.width;
        line.offset_before = if segment.shares_band_with_previous {
            -previous_advance
        } else {
            segment.exact_clearance_height
        };
        previous_advance = line.advance(line_height, exact);
    }
    paragraph.height = paragraph.lines_height(&paragraph.lines).max(line_height);
}
