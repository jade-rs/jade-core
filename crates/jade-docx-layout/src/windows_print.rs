//! Realization of Word's Windows print-layout text on a 600 dpi page.
//!
//! Line breaks, tab stops and paragraph advances stay in layout units. A run
//! already placed on a line has two advances per character: the design width
//! and the integer width of the selected printer font. Windows Word keeps
//! the integer advance and shares any drift with the following glyph.

use crate::line_metrics::{
    cached_word_fixed_east_asian_em_px, font_descriptor_style, font_em_px, split_font_descriptor,
    windows_metric_family, word_ascii_metrics, word_monospace_cell_em,
    word_windows_cjk_extra_advances_px, word_windows_cjk_synthetic_bold_extra_advance_px,
    WordAsciiMetrics,
};
use unicode_script::{Script, UnicodeScript};

const DOTS_PER_PX: f64 = 600.0 / 96.0;

// Word stores distances on the same point grid as w:docGrid/@w:charSpace.
// Convert to that grid *before* accumulating advances. In particular a
// half-dot at .7 or .9 pt then falls below the tie, unlike .1, .3 or .5.
const UNITS_PER_PT: f64 = 4096.0;
const UNITS_PER_PX: f64 = UNITS_PER_PT * 0.75;

pub(crate) fn point_grid(pt: f32) -> f32 {
    ((f64::from(pt) * UNITS_PER_PT).round() / UNITS_PER_PT) as f32
}

pub(crate) fn grid_pitch(pt: f32) -> f32 {
    let twips = (f64::from(pt) * 20.0).round().max(1.0);
    ((twips * UNITS_PER_PT / 20.0).floor() / UNITS_PER_PT) as f32
}

pub(crate) fn units(px: f64) -> f64 {
    (px * UNITS_PER_PX).round()
}

/// Character indents become twips before the paragraph's left and
/// hanging offsets are combined. Word drops any fraction of a point
/// grid unit *before* rounding the twips, including at half-twip ties.
pub(crate) fn character_indent_pt(hundredths: i32, pitch_pt: f64) -> f64 {
    let pitch = (pitch_pt * UNITS_PER_PT).round();
    let distance = (pitch * f64::from(hundredths) / 100.0).trunc();
    (distance * 20.0 / UNITS_PER_PT).round() / 20.0
}

/// Line heights and inter-paragraph spaces accumulate independently on
/// Word's point grid. Converting the sum can reverse a subsequent dot tie.
pub fn vertical_advance_px(px: f64) -> f64 {
    units(px) / UNITS_PER_PX
}

/// Each inline shape advances the print cursor by the complete printer
/// dots in its line box, including the effect insets. A fractional dot
/// cannot carry over to an adjacent drawing. Keep the frame itself intact.
pub fn inline_shape_advance_px(width_px: f64) -> f64 {
    const EMUS_PER_DOT: f64 = 914_400.0 / 600.0;
    let emus = (width_px * 9525.0).round();
    (emus / EMUS_PER_DOT).floor() / DOTS_PER_PX
}

// Imported indents are f32 points. At 512pt and above the f32 error alone
// can turn a .9pt indent into the next half of a document unit.
fn position_units(px: f64) -> f64 {
    let twips = px * 15.0;
    let authored = twips.round();
    if (twips - authored).abs() <= twips.abs() * f64::from(f32::EPSILON) * 0.5 {
        (authored * UNITS_PER_PT / 20.0).round()
    } else {
        units(px)
    }
}

fn dots(distance: f64) -> f64 {
    (distance * 25.0 / (3.0 * UNITS_PER_PT)).round()
}

/// Physical extent of a paper edge authored in twips.
pub fn paper_dots(points: f64) -> f64 {
    let twips = (points * 20.0).round();
    dots((twips * UNITS_PER_PT / 20.0).round())
}

// The original sequences span four blocks of type on each line. Positions
// restart before the rounded design extent would need more than ten bits.
// Long advances at the rounding boundary (e.g. 12pt Arial '0') also resolve
// the design conversion to 4267/512 printer dots per point.
const DESIGN_DOTS_PER_PT: f64 = 4267.0 / 512.0;
const DESIGN_SCALE: f64 = DESIGN_DOTS_PER_PT * 72.0 / 600.0;
const DESIGN_UNIT: f64 = DESIGN_DOTS_PER_PT / UNITS_PER_PT;

#[derive(Clone, Copy, Debug)]
struct Axis {
    points_per_dot: f64,
    dots: f64,
    pdf_scale: Option<f32>,
}

impl Axis {
    fn new(px: f64) -> Option<Self> {
        let points = (px * 15.0).round() / 20.0;
        let dots = paper_dots(points);
        (dots.is_finite() && dots >= 1.0).then_some(Self {
            points_per_dot: points / dots,
            dots,
            pdf_scale: None,
        })
    }

    fn for_pdf(&mut self, device: f64, mm: f64) {
        // A whole-page metafile includes its end edge. Its frame is in
        // hundredths of a millimetre, and is converted to 1/3000" in PDF.
        let units = mm * 100.0 / device;
        // The device-to-frame conversion is single precision even before
        // the frame is rounded. On a 21.25-inch page 12749 printer dots
        // land just below the half-hundredth millimetre boundary.
        let frame = ((self.dots - 1.0) * f64::from(units as f32)).round();
        if frame > 0.0 {
            // The two transforms (frame to PDF and device to frame) are
            // individually single precision. Multiplying in double and
            // casting once moves text at the far side of the page.
            self.pdf_scale = Some((self.dots * 5.0 / frame) as f32 * units as f32);
        }
    }

    fn px(self, dot: f64, vertical: bool) -> f64 {
        let Some(scale) = self.pdf_scale else {
            return dot * self.points_per_dot / 0.75;
        };
        let ticks = f64::from((dot as f32 * scale).round());
        let pt = if vertical {
            let y = pdf_position(self.dots * 5.0 - ticks);
            (self.dots * 0.12) as f32 - y
        } else {
            pdf_position(ticks)
        };
        f64::from(pt) / 0.75
    }
}

fn pdf_position(ticks: f64) -> f32 {
    // Word retains thousandths below 100pt, hundredths beyond that
    // (including coordinates over 1000pt on long paper).
    if ticks.abs() * 0.024 < 100.0 {
        (ticks * 0.024) as f32
    } else {
        ((ticks * 2.4).round() / 100.0) as f32
    }
}

fn significant(value: f64, digits: i32) -> f32 {
    if value == 0.0 {
        return 0.0;
    }
    let factor = 10.0_f64.powi(digits - 1 - value.abs().log10().floor() as i32);
    ((value * factor).round() / factor) as f32
}

/// Metrics of the actual installed face. PDF always uses the unkerned width.
#[derive(Clone, Copy)]
pub struct DeviceGlyph {
    pub width_em: f64,
    pub advance_dots: f64,
    pub kerning_em: f64,
}

/// The optional second scalar selects the font's pair adjustment.
pub type DeviceMetrics = fn(&str, bool, bool, u32, char, Option<char>) -> Option<DeviceGlyph>;

/// The whole-page device canvas, mapped back to the document's paper size.
#[derive(Clone, Copy, Debug)]
pub struct PrintPage {
    x: Axis,
    y: Axis,
    column_px: f64,
    indent_px: f64,
    device_metrics: Option<DeviceMetrics>,
}

/// Final line geometry before realization on the printer. Leading includes
/// the extra above the text imposed by a minimum line height.
#[derive(Clone, Copy, Debug, Default)]
pub struct PrintLine {
    pub top_px: f64,
    pub before_px: f64,
    pub after_px: f64,
    pub height_px: f64,
    pub ascent_px: f64,
    pub descent_px: f64,
    pub leading_px: f64,
    pub minimum_extra_px: f64,
    pub exact: bool,
}

#[derive(Clone, Copy)]
struct Advance {
    em: f64,
    design: f64,
    device: f64,
    script_gap: f64,
    pdf_width: f64,
    gap: f64,
    leading_dots: f64,
    gap_before_next: bool,
    word_space: bool,
    ideographic_space: bool,
    script_boundary: bool,
    starts_run: bool,
    starts_field: bool,
}

/// A positioned cluster. The Windows layout engine carries advance
/// rounding across script boundaries, but PDF starts a new text matrix.
#[derive(Clone, Copy)]
pub struct PrintGlyph<'a> {
    pub text: &'a str,
    pub offset_px: f64,
    pub descriptor: &'a str,
    pub starts_run: bool,
    pub spacing: PrintSpacing,
}

/// The per-character adjustments that participate in Word's printer
/// advances. A run can opt out of the paragraph's character grid.
#[derive(Clone, Copy, Debug, Default)]
pub struct PrintSpacing {
    starts_field: bool,
    tracking_px: f64,
    legacy: bool,
    grid_px: f64,
    balanced: bool,
    regular_cjk_cells: bool,
    script_runs: bool,
    pair_kerning: bool,
}

/// Grid rules shared by every run in a paragraph. Table layout caches
/// these alongside its grid pitch, without storing per-run adjustments.
#[derive(Clone, Copy, Debug, Default)]
pub struct PrintGridRules {
    balanced: bool,
    legacy: bool,
    regular_cjk_cells: bool,
}

impl PrintGridRules {
    pub fn spacing(self, grid_px: f64) -> PrintSpacing {
        PrintSpacing {
            grid_px,
            balanced: self.balanced,
            legacy: self.legacy,
            regular_cjk_cells: self.regular_cjk_cells,
            ..PrintSpacing::default()
        }
    }
}

impl PrintSpacing {
    pub fn for_run(
        self,
        tracking_px: f64,
        snap: bool,
        script_runs: bool,
        pair_kerning: bool,
    ) -> Self {
        Self {
            tracking_px,
            grid_px: if snap { self.grid_px } else { 0.0 },
            script_runs,
            pair_kerning,
            ..self
        }
    }

    /// A tab with no visible gap still starts a fresh sequence of
    /// advances at the printed end of the preceding field.
    pub fn after_tab(mut self) -> Self {
        self.starts_field = true;
        self
    }

    pub fn for_paragraph(paragraph: &crate::line_wrap::ParagraphStyle) -> Self {
        let (pitch, rules) = Self::paragraph_grid(paragraph);
        rules.spacing(pitch)
    }

    pub fn paragraph_grid(paragraph: &crate::line_wrap::ParagraphStyle) -> (f64, PrintGridRules) {
        let pitch = if !paragraph.doc_grid_snap_to_chars {
            paragraph.doc_grid_char_space_px.unwrap_or(0.0)
        } else {
            0.0
        };
        let rules = PrintGridRules {
            balanced: paragraph.balances_half_width_cells() && !paragraph.doc_grid_snap_to_chars,
            legacy: paragraph
                .east_asian_rules
                .compatibility_mode
                .is_some_and(|mode| mode < 15),
            regular_cjk_cells: paragraph.keeps_regular_cjk_cell(),
        };
        (pitch, rules)
    }
}

/// Physical alignment for a full line, measured independently from its
/// paragraph indent. Word leaves an odd spare dot on the right.
#[derive(Clone, Copy, Debug)]
pub enum PrintAlignment {
    Start,
    Tab {
        stop: f64,
        centered: bool,
    },
    /// Offset measured on the final field of a tabbed line. Earlier
    /// fields retain their own stops and share this translation.
    Offset {
        dots: f64,
    },
    Justified {
        right: f64,
    },
    TerminalStop {
        right: f64,
        legacy: bool,
    },
    Center {
        left: f64,
        available: f64,
    },
    Right {
        left: f64,
        available: f64,
    },
}

impl PrintPage {
    pub fn new(width_px: f64, height_px: f64) -> Option<Self> {
        Some(Self {
            x: Axis::new(width_px)?,
            y: Axis::new(height_px)?,
            column_px: 0.0,
            indent_px: 0.0,
            device_metrics: None,
        })
    }

    pub fn with_device_metrics(mut self, metrics: DeviceMetrics) -> Self {
        self.device_metrics = Some(metrics);
        self
    }

    /// Word rounds the column origin independently of the combined
    /// paragraph and first-line indents. The right edge is the origin
    /// plus the separately rounded measure, even on centred lines.
    pub fn in_column(mut self, x_px: f64, indent_px: f64) -> Self {
        self.column_px = x_px;
        self.indent_px = indent_px;
        self
    }

    fn column_dot(self, x_px: f64) -> f64 {
        dots(position_units(self.column_px))
            + dots(
                position_units(self.indent_px)
                    + position_units(x_px - self.column_px - self.indent_px),
            )
    }

    /// Microsoft Print to PDF reference paper for the vector output path.
    /// The requested canvas can be smaller than the device's paper.
    pub fn for_pdf(mut self) -> Self {
        let (w, h) = (self.x.dots, self.y.dots);
        // A smaller custom sheet can use the A4 surface. Letter and Legal
        // require both edges to be near the device form. In particular a
        // Letter-width, A4-height document is laid out on the A3 surface.
        let forms = [
            (5100.0, 6600.0, 216.0, 279.0), // Letter
            (5100.0, 8400.0, 216.0, 356.0), // Legal
            (5102.0, 6543.0, 216.0, 277.0),
            (5079.0, 8150.0, 215.0, 345.0),
        ];
        let nearest = forms
            .into_iter()
            .filter(|(x, y, _, _)| (w - x).abs() <= 100.0 && (h - y).abs() <= 100.0)
            .min_by_key(|(x, y, _, _)| ((w - x).abs() + (h - y).abs()) as i32);
        let (dx, dy, mm_x, mm_y) = if let Some(form) = nearest {
            form
        } else if w <= 5061.0 && h <= 7116.0 {
            (4961.0, 7016.0, 210.0, 297.0) // A4
        } else if (w > 7116.0 || h > 10021.0) && (w > 10021.0 || h > 7116.0) {
            // When neither A3 orientation can contain the page within
            // the driver's form tolerance it uses the default device.
            forms[0]
        } else if w > 7016.0 && h <= 7017.0 {
            (9921.0, 7016.0, 420.0, 297.0) // landscape A3
        } else {
            (7016.0, 9921.0, 297.0, 420.0) // A3
        };
        self.x.for_pdf(dx, mm_x);
        self.y.for_pdf(dy, mm_y);
        self
    }

    /// A drawing positions its text story on its own local baseline.
    pub fn drawing_baseline(self, y_px: f64) -> f64 {
        self.y.px(dots(position_units(y_px)), true)
    }

    /// The top of every line is still the sum of unrounded line heights.
    /// The ink fits both the local font box and the absolute next edge.
    /// With a line grid Word centres the two rounded font extents instead.
    pub fn baseline(self, line: PrintLine) -> f64 {
        self.shifted_baseline(line, 0.0)
    }

    /// A script is displaced in printer dots before the page transform.
    pub fn shifted_baseline(self, line: PrintLine, shift_px: f64) -> f64 {
        let PrintLine {
            top_px,
            before_px,
            after_px,
            height_px,
            ascent_px,
            descent_px,
            leading_px,
            minimum_extra_px,
            exact,
        } = line;
        let top = units(top_px);
        let before = units(before_px);
        let span = units(height_px) + before;
        let after = units(after_px);
        let local_bottom = dots(top - before) + dots(span + after);
        let bottom = local_bottom.min(dots(top - before + span + after));
        let height = (height_px - minimum_extra_px) * DOTS_PER_PX;
        let ascent = ascent_px * DOTS_PER_PX;
        let descent = descent_px * DOTS_PER_PX;
        let leading = (leading_px - minimum_extra_px) * DOTS_PER_PX;
        let y = if exact {
            // The baseline is four fifths of the pitch. Word rounds
            // the two sides and the paragraph spaces independently,
            // returning at most one dot to the ascent when the local
            // extents would otherwise push the ink up. A line with
            // no space before may use a shorter descent to fit.
            let pitch = span - before;
            let below = (pitch / 5.0).floor();
            let ascent = dots(pitch - below);
            let descent = dots(below);
            let y = local_bottom - dots(after) - descent;
            let required = dots(top - before) + dots(before) + ascent;
            let minimum = if before == 0.0 {
                descent.min(dots(pitch) - ascent)
            } else {
                descent
            };
            y.max(required.min(y + 1.0)).min(bottom - minimum)
        } else if (leading.abs() < 1e-4 && (height - ascent - descent).abs() < 1e-4)
            || (leading < 0.0 && height < ascent + descent)
        {
            // Centre any fractional overflow of the font in the local
            // height. A compressed line moves its baseline along with
            // the line box, while the ink itself retains its size.
            let below = height - ascent - leading;
            // With a minimum, the font is pinned to the bottom of the
            // line. Spare leading already takes the fractional overflow.
            let overflow = if minimum_extra_px > 0.0 {
                0.0
            } else {
                (height - height.round()).max(0.0)
            };
            let descent = (below - overflow / 2.0).round();
            if after > 0.0 {
                // After-spacing belongs to the final line. It can
                // absorb a dot of overflow without moving its ascent.
                (local_bottom - dots(after) - descent)
                    .max(dots(top) + (ascent + leading).round())
                    .min(bottom - descent)
            } else {
                bottom - descent
            }
        } else if leading.abs() < 1e-4 && height > ascent + descent {
            // Auto line multiples leave their extra space below the font.
            // Round the leading and the descent independently, with at
            // least the font ascent above the baseline.
            let below = height - ascent - descent;
            let trailing = below + after * 25.0 / (3.0 * UNITS_PER_PT);
            (local_bottom - trailing.round() - descent.round())
                .max(dots(top) + ascent.round())
                .min(bottom - descent.round())
        } else if (leading * 2.0 + ascent + descent - height).abs() < 1e-4 {
            // A grid pitch is a local measure. At minimum spacing Word
            // pins the same grid band to the bottom of the taller line.
            let band = dots(units(height_px - minimum_extra_px));
            let start = if minimum_extra_px > 0.0 {
                (dots(top - before) + dots(span)).min(dots(top - before + span)) - band
            } else {
                dots(top)
            };
            start + ((band + ascent.round() - descent.round()) / 2.0).round()
        } else {
            dots(top + units(leading_px + ascent_px))
        };
        self.y.px(y + dots(units(shift_px)), true)
    }

    /// A leader has already been fitted to its tab stop on whole device
    /// dots. Word starts a new text matrix every 32 repeats, without the
    /// advance correction of an ordinary run.
    pub fn tab_leader_origins(
        self,
        positions: &[f64],
        descriptor: &str,
        character: &str,
    ) -> Option<Vec<f64>> {
        let em_px = font_em_px(descriptor)?;
        let em = (em_px * DOTS_PER_PX).round();
        if !em.is_finite() || em < 1.0 || positions.is_empty() {
            return None;
        }
        let mut result: Vec<_> = positions
            .iter()
            .map(|x| (x * DOTS_PER_PX).round())
            .collect();
        if self.x.pdf_scale.is_some() {
            let ch = match character {
                "." => b'.',
                "-" | "·" => b'-',
                "_" => b'_',
                _ => return None,
            };
            // A leader's printer pitch has already been rounded. PDF
            // character spacing uses the original face in 1000 em units.
            let width = match word_ascii_metrics(descriptor)? {
                WordAsciiMetrics::ArialWindows(_) | WordAsciiMetrics::ArialWindowsStyled(..) => {
                    match ch {
                        b'.' => 278.0,
                        b'-' => 333.0,
                        _ => 556.0,
                    }
                }
                WordAsciiMetrics::TimesNewRoman(_, false, false) => match ch {
                    b'.' => 250.0,
                    b'-' => 333.0,
                    _ => 500.0,
                },
                metrics => (metrics.advance_px(ch)? / em_px * 1000.0).round(),
            };
            let repeated = [Advance {
                em,
                design: 0.0,
                device: 0.0,
                script_gap: 0.0,
                pdf_width: width,
                gap: 0.0,
                leading_dots: 0.0,
                gap_before_next: false,
                word_space: false,
                ideographic_space: false,
                script_boundary: false,
                starts_run: false,
                starts_field: false,
            }; 32];
            for chunk in result.chunks_mut(repeated.len()) {
                let x = (self.x.px(chunk[0], false) * 0.75) as f32;
                pdf_origins(&repeated[..chunk.len()], chunk, x);
            }
        } else {
            for x in &mut result {
                *x = self.x.px(*x, false);
            }
        }
        Some(result)
    }

    /// Absolute ink origins for an ordinary horizontal run. If any cluster
    /// has a nonrepresentable advance (shaping, justification, inline objects,
    /// etc.), leave the complete run to the existing positioning path.
    pub fn glyph_origins<'a>(
        self,
        start_px: f64,
        width_px: f64,
        alignment: PrintAlignment,
        glyphs: impl Iterator<Item = PrintGlyph<'a>>,
    ) -> Option<Vec<f64>> {
        self.field_origins(start_px, width_px, alignment, glyphs)
            .map(|(positions, _)| positions)
    }

    /// Place a field and give the alignment of the fields to its left.
    /// For centre and right alignment, the visible end in device dots
    /// determines the shift. A tab resets advance rounding, not the shift.
    pub fn field_origins<'a>(
        self,
        start_px: f64,
        width_px: f64,
        alignment: PrintAlignment,
        glyphs: impl Iterator<Item = PrintGlyph<'a>>,
    ) -> Option<(Vec<f64>, PrintAlignment)> {
        let mut glyphs = glyphs.peekable();
        let first = glyphs.next()?;
        let mut preceding = match alignment {
            PrintAlignment::Offset { .. } => alignment,
            _ => PrintAlignment::Start,
        };
        let mut anchor = self.column_dot(start_px + first.offset_px);
        if let PrintAlignment::Offset { dots } = alignment {
            anchor += dots;
        }
        if glyphs.peek().is_none()
            && matches!(
                alignment,
                PrintAlignment::Start | PrintAlignment::Offset { .. }
            )
        {
            return Some((vec![self.x.px(anchor, false)], preceding));
        }
        let mut glyphs = std::iter::once(first).chain(glyphs).peekable();
        let mut em_px = 0.0;
        let mut fixed = false;
        let mut ascii = None;
        let mut extra = [0.0; 3];
        let mut bold = false;
        let mut advances = Vec::with_capacity(glyphs.size_hint().0);
        let mut corrections = 0.0;
        let mut pending_kern = 0.0_f64;
        let mut changed = 0;
        let mut wide_space = false;
        let mut latin_symbol = false;
        let mut after_dash = None;
        let mut previous_script = None;
        let mut symbol_shaping = false;
        let mut device_face = None;
        let mut fitted_latin = matches!(alignment, PrintAlignment::Justified { .. });
        let mut content_end = 0.0;
        let mut visible_len = 0;
        let mut changed_space = false;
        let mut fixed_cells = true;
        let mut previous_text = None;
        while let Some(glyph) = glyphs.next() {
            let text = glyph.text;
            // All trailing blanks count toward printer spacing, including
            // fixed-pitch and ideographic spaces that never stretch like
            // a Western word space during justification.
            if !matches!(text, " " | "　") {
                visible_len = advances.len() + 1;
            }
            let spacing = glyph.spacing;
            if advances.is_empty() || glyph.starts_run {
                let descriptor = glyph.descriptor;
                em_px = font_em_px(descriptor)?;
                if !(em_px.is_finite()
                    && em_px > 0.0
                    && spacing.tracking_px.is_finite()
                    && spacing.grid_px.is_finite())
                {
                    return None;
                }
                fixed = cached_word_fixed_east_asian_em_px(descriptor).is_some();
                ascii = word_ascii_metrics(descriptor);
                device_face = self.device_metrics.and_then(|measure| {
                    if matches!(ascii, Some(WordAsciiMetrics::Fixed(_))) {
                        return None;
                    }
                    let (_, family) = split_font_descriptor(descriptor)?;
                    let family = windows_metric_family(family.trim_matches(['\'', '"']));
                    let (bold, italic) = font_descriptor_style(descriptor);
                    Some((measure, family, bold, italic))
                });
                previous_script = None;
                if fixed {
                    extra = word_windows_cjk_extra_advances_px(descriptor);
                    bold = word_windows_cjk_synthetic_bold_extra_advance_px(descriptor) > 0.0;
                }
            }
            let em = em_px * DOTS_PER_PX;
            let next = glyphs.peek().map_or(width_px, |g| g.offset_px);
            let half_symbol = fixed && matches!(text, "¢" | "£" | "¬");
            let cell = if text.is_ascii() {
                None
            } else if half_symbol {
                Some(0.5)
            } else if fixed
                && text.len() == 3
                && (text == "‖"
                    || text.starts_with(|c: char| ('\u{2474}'..='\u{24b5}').contains(&c)))
            {
                // In addition to CP932, the Windows printer uses full cells
                // for parenthesized numbers and letters and numbers with a
                // full stop (U+2474 through U+24B5).
                Some(1.0)
            } else {
                word_monospace_cell_em(text)
            };
            let full = cell == Some(1.0);
            let kerned = !fixed && spacing.pair_kerning;
            // A kerned Western symbol makes Word itemize the entire line
            // by script when OpenType is enabled. A letter, a digit or a
            // symbol from the East Asian face leaves the line intact.
            let symbol = !fixed
                && text.len() == 3
                && text.starts_with(|c: char| ('\u{2000}'..='\u{2bff}').contains(&c));
            symbol_shaping |= kerned && symbol;
            let native = device_face.and_then(|(measure, family, bold, italic)| {
                if fixed && !text.is_ascii() {
                    return None;
                }
                let mut chars = text.chars();
                let ch = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                let pair = glyphs
                    .peek()
                    .filter(|g| kerned && g.descriptor == glyph.descriptor && !g.starts_run)
                    .and_then(|g| g.text.chars().next());
                measure(family, bold, italic, em.round() as u32, ch, pair)
            });
            let proportional_cjk = !fixed
                && full
                && native.is_some()
                && crate::line_metrics::is_proportional_japanese_face(glyph.descriptor);
            let double_grid = full
                && text.starts_with(|c| c > '\u{ff}')
                && !(proportional_cjk && native.is_some_and(|metrics| metrics.width_em < 1.0));
            let share = if spacing.balanced && !double_grid {
                0.5
            } else {
                1.0
            };
            let grid_px = spacing.grid_px * share;
            // With balanced single- and double-byte type the printer
            // realizes the half-cell first. Its grid adjustment is a
            // signed integer on the 1/4096 pt grid. Both the design and
            // whole-dot adjustments double for the ideograph.
            let grid_pitch = if spacing.balanced {
                (units(spacing.grid_px) * 0.5).floor() / UNITS_PER_PX
            } else {
                spacing.grid_px
            };
            let grid_cells = if spacing.balanced && double_grid {
                2.0
            } else {
                1.0
            };
            let design_grid_px = grid_pitch * grid_cells;
            let tracking_cells = if spacing.balanced
                && text == " "
                && crate::line_wrap::windows_balances_blank(
                    previous_text,
                    glyphs.peek().map(|g| g.text),
                    false,
                ) {
                2.0
            } else {
                grid_cells
            };
            previous_text = Some(text);
            let tracking_px = spacing.tracking_px * tracking_cells;
            // A run can end without the inter-character interval in
            // its layout width. The printer still realizes the final
            // cell at full pitch when it averages the last two advances.
            let terminal_tracking = if glyphs.peek().is_none() {
                tracking_px
            } else {
                0.0
            };
            let actual = next - glyph.offset_px - tracking_px - grid_px;
            // Host shaping can round the requested size to a subpixel
            // before measuring. If this is the same face, retain its
            // full design advance rather than scaling that error up to
            // printer resolution.
            let kern_px = native.map_or(0.0, |m| m.kerning_em * em_px);
            let space = text == " " && !fixed && native.is_some();
            let balanced_blank = space
                && spacing.balanced
                && ((actual - em_px * 0.5).abs() < 1e-5
                    || !fitted_latin
                        && matches!(alignment, PrintAlignment::Justified { .. })
                        && actual > em_px * 0.5);
            fitted_latin &= !fixed && native.is_some();
            if !space {
                content_end = next;
            }
            // An inter-script gap follows the Latin advance. Rounding the
            // two together loses a device dot at e.g. Times New Roman 10pt
            // before a Japanese ideograph. The PDF width remains that of
            // the digit itself, including on faces without a metrics table.
            let before_cjk = text
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && glyphs.peek().is_some_and(|next| {
                    next.starts_run
                        && next.text.chars().next().is_some_and(|ch| {
                            matches!(
                                ch.script(),
                                Script::Han | Script::Hiragana | Script::Katakana
                            )
                        })
                });
            let scalar = native.map(|m| m.width_em * em_px).filter(|&width| {
                let difference = actual - width - kern_px;
                difference.abs() <= 0.02
                    // Terminal tracking is absent from the logical line
                    // width for proportional Latin letters and digits too.
                    || (terminal_tracking != 0.0 && (difference + terminal_tracking).abs() <= 0.02)
                    || (space && fitted_latin)
                    || balanced_blank
                    || (before_cjk && (0.0..=em_px * 0.5).contains(&difference))
            });
            let mut bold_cell = None;
            let (advance, correction) = match text.as_bytes() {
                [c @ b' '..=b'~']
                    if fixed && bold && matches!(ascii, Some(WordAsciiMetrics::Fixed(_))) =>
                {
                    bold_cell = Some(0.5);
                    let width = if *c == b' ' && spacing.balanced {
                        (em_px + extra[0]) * 0.5
                    } else {
                        ascii?.advance_px(*c)?
                    };
                    (width, 0.0)
                }
                // A proportional face can have no built-in metrics (for
                // example a locally installed Cambria). The selected
                // font's measured scalar advance is already on the line.
                [c @ b' '..=b'~'] => (
                    ascii
                        .and_then(|m| m.advance_px(*c))
                        .or(scalar)
                        .unwrap_or(actual),
                    0.0,
                ),
                _ if !fixed
                    && text.chars().count() == 1
                    && text.starts_with(|c: char| {
                        c.script() == Script::Latin
                            || proportional_cjk
                            || (native.is_some()
                                && matches!(
                                    c.script(),
                                    Script::Han
                                        | Script::Hiragana
                                        | Script::Katakana
                                        | Script::Hangul
                                ))
                            || matches!(
                                c,
                                '–' | '—' | '’' | '‘' | '“' | '”' | '©' | '®' | '…' | '•'
                            )
                            || (symbol && scalar.is_some())
                    }) =>
                {
                    (scalar.unwrap_or(actual), 0.0)
                }
                _ if fixed => {
                    let cell = cell?;
                    let index =
                        if text == "　" && !matches!(ascii, Some(WordAsciiMetrics::Fixed(_))) {
                            2
                        } else if cell == 0.5 {
                            1
                        } else {
                            0
                        };
                    if bold {
                        // Synthetic weight changes the design width. The
                        // regular face's correction only averages the dots.
                        let weight = if spacing.regular_cjk_cells {
                            0.0
                        } else {
                            extra[index]
                        };
                        bold_cell = Some(cell);
                        (em_px * cell + weight, 0.0)
                    } else {
                        (em_px * cell, extra[index])
                    }
                }
                _ => return None,
            };
            if !actual.is_finite() {
                return None;
            }
            // Windows measures fixed cells at the printer's average width
            // during wrapping. Realize the type and the extra gap separately
            // when a line spreads, or when a punctuation blank contracts.
            let mut delta = actual - advance - correction - kern_px;
            if (delta + terminal_tracking).abs() < 1e-5 {
                delta = 0.0;
            }
            if space && !balanced_blank && fitted_latin && delta.abs() > 0.02 {
                changed_space = true;
            }
            // Retain the font's own U+0020 advance in the PDF. Word adds
            // the difference to the half-em cell as a separate device gap.
            let blank_padding = if balanced_blank {
                (em_px * 0.5 - advance) * DOTS_PER_PX
            } else {
                0.0
            };
            let script_gap = if balanced_blank {
                delta * DOTS_PER_PX - blank_padding
            } else if !space
                && glyphs.peek().is_some_and(|g| g.starts_run)
                && delta > 1e-5
                && (delta <= (em_px + spacing.grid_px.max(0.0)) * 0.5 + 1e-5
                    || fixed && matches!(alignment, PrintAlignment::Justified { .. }))
            {
                delta * DOTS_PER_PX
            } else {
                0.0
            };
            // Pair kerning takes half of the gridded cell. Preserve it
            // independently of the remainder of any justified blanks.
            let half_cell_pair = fixed
                && full
                && spacing.pair_kerning
                && (delta + (em_px + grid_px) * 0.5).abs() < 1e-5;
            let gap = if script_gap != 0.0
                || half_cell_pair
                || (actual - advance).abs() <= em_px / 2048.0
                || scalar == Some(advance)
                || delta.abs() < 1e-5
            {
                0.0
            } else if fixed
                && !text.is_ascii()
                && text != "　"
                && spacing.script_runs
                && delta < 0.0
                && delta > -em_px * 0.25
                && matches!(
                    text.chars().next()?.script(),
                    Script::Hiragana | Script::Katakana | Script::Common
                )
            {
                // A kern pair is independent of the fixed cell's average
                // printer pitch. Never spread line fitting across this gap.
                0.0
            } else if fixed
                && (!text.is_ascii()
                    || matches!(alignment, PrintAlignment::Justified { .. })
                        && !spacing.legacy
                        && (text == " " || delta > 0.0))
                && (delta.abs() <= em_px * 0.505
                    || text == "　" && !spacing.balanced && delta < 0.0)
            {
                changed += 1;
                delta * DOTS_PER_PX
            } else {
                return None;
            };
            corrections += correction * DOTS_PER_PX;
            let kana_kern = if gap == 0.0
                && fixed
                && (spacing.script_runs || half_cell_pair)
                && delta < -1e-5
                && (actual - advance).abs() > em_px / 2048.0
            {
                delta * DOTS_PER_PX
            } else {
                0.0
            };
            // A leading blank is charged to the opening mark in the
            // printer's rounding sequence. The actual ink then shifts by
            // the rounded cut. This distinguishes （「 from 。） even when
            // both pairs lose exactly the same amount of space.
            let gap_before_next = fixed
                && delta < 0.0
                && !matches!(text, " " | "　")
                && !crate::line_wrap::punctuation_blank_after(text)
                && glyphs
                    .peek()
                    .is_some_and(|g| crate::line_wrap::punctuation_blank_before(g.text));
            let leading_kern = std::mem::replace(
                &mut pending_kern,
                if gap_before_next { kana_kern } else { 0.0 },
            );
            let kana_kern = leading_kern + if gap_before_next { 0.0 } else { kana_kern };
            let tracking = units(spacing.tracking_px) / UNITS_PER_PX;
            let design = ((advance + tracking * tracking_cells + design_grid_px + kern_px)
                * DOTS_PER_PX
                + blank_padding
                + script_gap
                + kana_kern)
                * DESIGN_SCALE;
            // Quantize the font advance and the run's tracking independently.
            let unit = (advance / em_px * em.round() * 16.0).round() / 16.0;
            // The synthesized outline advances to the next device dot,
            // but PDF uses the unmodified font program's advance.
            let ink = if let Some(width) = bold_cell {
                (em.round() * width).round() + 1.0
            } else {
                native
                    .and_then(|metrics| {
                        // Keep the host's own measurement for embedded fonts,
                        // substitutes, adjusted pairs and nonstandard spacing.
                        // The kerned path rounds a *combined* outline
                        // advance even where the pair adjustment is zero.
                        ((metrics.width_em - advance / em_px).abs() < 1.0 / 4096.0).then(|| {
                            if kerned || (!fixed && spacing.script_runs) {
                                ((metrics.width_em + metrics.kerning_em) * em.round()).round()
                            } else {
                                metrics.advance_dots
                            }
                        })
                    })
                    .unwrap_or_else(|| unit.round())
            };
            // Only whole grid dots enter the device advance. The design
            // pitch still includes the fractional part of the grid.
            let ink = ink + (grid_pitch * DOTS_PER_PX).trunc() * grid_cells;
            let device = ink
                + (tracking * DOTS_PER_PX).round() * tracking_cells
                + blank_padding.round()
                + script_gap.round()
                + kana_kern.round();
            if design < 1.0 || device < 1.0 {
                return None;
            }
            let mut script_change = false;
            if spacing.script_runs || spacing.pair_kerning {
                let script = text.chars().next()?.script();
                if matches!(script, Script::Han | Script::Hiragana | Script::Katakana) {
                    script_change = previous_script.replace(script).is_some_and(|p| p != script);
                }
            }
            // Word starts a separate metafile record for a dash, keeping
            // adjacent copies of the same dash in that record.
            let dash = (!fixed && matches!(text, "-" | "–" | "—" | "‑")).then_some(text);
            advances.push(Advance {
                em: em.round(),
                design,
                device,
                script_gap,
                pdf_width: ((bold_cell.unwrap_or(advance / em_px) * 64000.0).round() / 64.0)
                    .round(),
                gap,
                leading_dots: leading_kern.round(),
                gap_before_next,
                word_space: text == " ",
                ideographic_space: text == "　",
                script_boundary: script_change,
                starts_field: spacing.starts_field,
                // Word gives ideographic spaces and half-cell Latin symbols
                // their own metafile records. The text matrix starts fresh
                // at each boundary without resetting grid drift.
                starts_run: glyph.starts_run
                    || (spacing.script_runs && script_change)
                    || wide_space != (text == "　")
                    || latin_symbol != half_symbol
                    || dash != after_dash,
            });
            fixed_cells &= balanced_blank
                || fixed
                    && kana_kern == 0.0
                    && (full
                        || !first.spacing.legacy
                            && text.len() == 1
                            && text.is_ascii()
                            && (advance * 2.0 - em_px).abs() < 1e-5);
            if text != " " {
                after_dash = dash;
            }
            wide_space = text == "　";
            latin_symbol = half_symbol;
        }
        let mut latin_edge = None;
        if let PrintAlignment::Justified { right } = alignment {
            if fitted_latin && (start_px + content_end - right).abs() < 0.002 {
                // A last line that just fits by compressing its spaces
                // uses the same mechanism as an expanded soft wrap.
                // Trailing spaces retain their carets outside the measure.
                let end = advances.iter().rposition(|a| !a.word_space)? + 1;
                let line = &mut advances[..end];
                // Leading spaces after a manual break retain their
                // nominal widths, including in a fully justified line.
                let first_word = line.iter().position(|a| !a.word_space)?;
                let spaces = line[first_word..].iter().filter(|a| a.word_space).count();
                if spaces > 0 {
                    let start = position_units(start_px + first.offset_px - self.column_px);
                    let limit = position_units(right - self.column_px);
                    let natural: f64 = line.iter().map(|a| a.design).sum();
                    let extra = limit - start - (natural / DESIGN_UNIT).round();
                    let mut carry = 0.0;
                    for word in line[first_word..].iter_mut().filter(|a| a.word_space) {
                        // Divide signed integer units, carrying the remainder
                        // in reading order for both expansion and contraction.
                        carry += extra;
                        let part = (carry / spaces as f64).trunc();
                        carry -= part * spaces as f64;
                        let gap = part * DESIGN_UNIT;
                        word.design += gap;
                        word.device += gap.round();
                        if word.device < 1.0 || word.design < 1.0 {
                            return None;
                        }
                    }
                    let target = dots(position_units(self.column_px)) + dots(limit);
                    latin_edge = Some((end, target));
                }
            } else if changed_space {
                return None;
            }
        }
        let fitted_end = match alignment {
            PrintAlignment::TerminalStop { right, legacy } => {
                let width = right - start_px - first.offset_px;
                fit_inner_blanks(&mut advances, width, true, legacy)
                    .or_else(|| fit_terminal_blank(&mut advances, width, legacy))
            }
            PrintAlignment::Justified { right } => {
                let width = right - start_px - first.offset_px;
                // A hanging terminal mark has its own half or full cell
                // outside the measure. Its advance cannot be redistributed.
                let overhang = start_px + width_px - right;
                let expanded = if fixed_cells && overhang >= -0.002 && overhang < em_px * 0.5 {
                    let left = position_units(start_px + first.offset_px - self.column_px);
                    let limit = position_units(right - self.column_px);
                    fit_expanded_cells(&mut advances, left, limit, first.spacing)
                } else {
                    None
                };
                expanded.or_else(|| {
                    if changed > 0 {
                        fit_inner_blanks(&mut advances, width, false, first.spacing.legacy)
                    } else {
                        None
                    }
                })
            }
            _ => None,
        };
        if fitted_end.is_some() {
            changed = 0;
        }
        if changed > 0 {
            // A uniform pitch belongs to the character grid. On a fitted
            // line, return the rounding remainder to the modified gaps so
            // the line retains its requested measure.
            let uniform = changed == advances.len()
                && advances
                    .iter()
                    .all(|advance| (advance.gap - advances[0].gap).abs() < 1e-5);
            // For a hanging final mark the measure ends *before* the
            // mark. Its own average advance belongs to neither the
            // measured line nor the extra pitch between characters.
            let hanging = changed + 1 == advances.len()
                && advances.last().is_some_and(|a| a.gap == 0.0)
                && advances[..changed].iter().all(|a| a.gap > 0.0);
            let remainder = if uniform {
                0.0
            } else if hanging {
                corrections / advances.len() as f64
            } else {
                corrections / changed as f64
            };
            for index in 0..advances.len() {
                if advances[index].gap == 0.0 {
                    continue;
                }
                let gap = advances[index].gap + remainder;
                let leading = advances[index].gap_before_next;
                let advance = advances.get_mut(index + usize::from(leading))?;
                if leading {
                    advance.leading_dots += gap.round();
                }
                advance.design += gap * DESIGN_SCALE;
                advance.device += gap.round();
                if advance.design < 1.0 || advance.device < 1.0 {
                    return None;
                }
            }
        }
        let mut result = Vec::with_capacity(advances.len());
        let end = place_glyphs(&advances, anchor, |dot| result.push(dot));
        let adjustment = if let Some((content, target)) = latin_edge {
            // When the last word is followed by whitespace, its trailing
            // edge is the first space's origin. Only visible advances
            // receive the right-edge correction.
            let measured = result.get(content).copied().unwrap_or(end);
            Some((content, target - measured))
        } else if let Some((target, hanging)) = fitted_end {
            let measured = if hanging { *result.last()? } else { end };
            Some((result.len(), anchor + target - measured))
        } else {
            None
        };
        if let Some((length, error)) = adjustment {
            let count = (error.abs() as usize).min(length);
            for (i, x) in result[..length].iter_mut().rev().take(count).enumerate() {
                *x += (count - i - 1) as f64 * error.signum();
            }
        }
        if let PrintAlignment::Tab { stop, centered } = alignment {
            // The stop and the printed text are rounded independently.
            // A long field may span multiple 1024-dot advance blocks.
            // A second collapsed tab belongs to the following field.
            let field_end = advances
                .iter()
                .skip(1)
                .position(|a| a.starts_field)
                .map_or(end, |i| result[i + 1]);
            let width = field_end - anchor;
            let target = dots(position_units(self.column_px)) + dots(position_units(stop));
            let shift = target
                - anchor
                - if centered {
                    (width * 0.5).floor()
                } else {
                    width
                };
            for x in &mut result {
                *x += shift;
            }
        }
        if let PrintAlignment::Center { left, available }
        | PrintAlignment::Right { left, available } = alignment
        {
            let left_dot = self.column_dot(left);
            let right_dot = dots(position_units(self.column_px))
                + dots(position_units(left + available - self.column_px));
            // The caret before the first trailing space is the edge.
            // Dropping that space before place_glyphs changes how Word
            // shares a final odd dot with the preceding character.
            let edge = result.get(visible_len).copied().unwrap_or(end);
            let free = right_dot - left_dot - (edge - anchor);
            let extra = if matches!(alignment, PrintAlignment::Center { .. }) {
                (free.max(0.0) * 0.5).floor()
            } else {
                free
            };
            let shift = left_dot + extra - anchor;
            preceding = PrintAlignment::Offset { dots: extra };
            for x in &mut result {
                *x += shift;
            }
        }
        if self.x.pdf_scale.is_some() {
            let mut start = 0;
            let mut run = 0;
            let itemize =
                symbol_shaping && crate::font_resolver::document_opentype_features_enabled();
            for end in 1..=advances.len() {
                // A layout run can span several metafile records.
                // A space at the beginning of a new record is drawn on
                // its own. Neither boundary restarts the device advances.
                let boundary = end == advances.len()
                    || advances[end].starts_run
                    || (itemize && advances[end].script_boundary)
                    || end - run == 256;
                let record = end - start == 125 || (end == start + 1 && advances[start].word_space);
                if boundary || record {
                    let x = (self.x.px(result[start], false) * 0.75) as f32;
                    pdf_origins(&advances[start..end], &mut result[start..end], x);
                    start = end;
                    if boundary {
                        run = start;
                    }
                }
            }
        } else {
            for x in &mut result {
                *x = self.x.px(*x, false);
            }
        }
        Some((result, preceding))
    }
}

// Word encodes advances as PDF font units with a cumulative TJ correction.
// A stable initial interval can instead share one character spacing (Tc).
// Keep the anchor, font width, advance and adjustment separate as in PDF.
fn pdf_origins(advances: &[Advance], dots: &mut [f64], mut x: f32) {
    let em = advances[0].em;
    let size = (em * 0.12) as f32;
    let gap = |i: usize| (dots[i + 1] - dots[i]) * 0.12 - advances[i].pdf_width * em * 0.00012;
    let spacing =
        if dots.len() >= 2 && (1..7.min(dots.len() - 1)).all(|i| (gap(i) - gap(0)).abs() < 0.01) {
            gap(0)
        } else {
            0.0
        };
    let tc = significant(spacing, 3);
    let mut debt = 0.0;
    for (i, advance) in advances.iter().enumerate() {
        let dot = dots[i];
        dots[i] = f64::from(x) / 0.75;
        let Some(next) = dots.get(i + 1) else { break };
        let width_pt = (advance.pdf_width * em * 0.00012) as f32;
        debt += (f64::from(width_pt / size) - f64::from(((next - dot) / em) as f32)
            + spacing / (em * 0.12))
            * 1000.0;
        x += advance.pdf_width as f32 * 0.001 * size + tc;
        if debt.abs() >= 3.0 {
            // A positive half unit stays with the lower adjustment
            // (e.g. 42 dots in a 96-dot half-em cell becomes TJ 62).
            let adjustment = if debt > 0.0 {
                (debt - 0.5).ceil()
            } else {
                (debt + 0.5).trunc()
            };
            // A TJ displacement scales by the font size before converting
            // from thousandths. Each operation rounds to single precision.
            x -= adjustment as f32 * size * 0.001;
            debt = 0.0;
        }
    }
}

/// On a line of equal full-width cells Word fits a hanging terminal
/// mark in two steps. A stop uses its half cell first. In older layout
/// modes the unused printer dots are handed out from the right, even
/// on a ragged line. In 2013 layout the expansion has continuous pitch.
/// A further overflow hangs the entire stop with either layout.
fn fit_terminal_blank(
    advances: &mut [Advance],
    width_px: f64,
    legacy: bool,
) -> Option<(f64, bool)> {
    let last = advances.last()?;
    let count = advances.len();
    let cell = last.design;
    let half = cell * 0.5;
    let available = position_units(width_px) * 25.0 / (3.0 * UNITS_PER_PT);
    let overflow = cell * count as f64 - available * DESIGN_SCALE;
    if count < 2
        || !width_px.is_finite()
        || overflow < -0.001
        || overflow > cell + 0.001
        || advances.iter().any(|a| {
            a.pdf_width != 1000.0 || a.leading_dots != 0.0 || (a.design - cell).abs() > 1e-5
        })
    {
        return None;
    }
    let edge = available.round();
    if overflow <= 0.001 {
        return Some((edge, false));
    }
    let full = overflow > half + 0.001;
    // If an inner blank contracts, its position and the amount of
    // compression come from the completed line.
    if full && advances.iter().any(|a| a.gap < -0.001) {
        return None;
    }
    let stop = &mut advances[count - 1];
    stop.design = half;
    stop.device -= (half / DESIGN_SCALE).round();
    if legacy && !full {
        let used = place_glyphs(advances, 0.0, |_| {});
        let extra = (edge - used).max(0.0) as usize;
        let share = extra / count;
        let remainder = extra % count;
        for (i, advance) in advances.iter_mut().enumerate() {
            let add = (share + usize::from(i >= count - remainder)) as f64;
            advance.design += add;
            advance.device += add;
        }
    } else {
        let slack = (if full { cell } else { half }) - overflow;
        // A whole hanging mark is outside the measure. Word divides the
        // spare point-grid units among the other cells. In the older
        // algorithm the first gaps receive the remainder. In 2013 it
        // carries forward to the next gap.
        let unit = DESIGN_SCALE * 25.0 / (3.0 * UNITS_PER_PT);
        let extra = (slack / unit).round().max(0.0) as usize;
        let gaps = count - 1;
        let mut carry = 0;
        for (i, a) in advances[..gaps].iter_mut().enumerate() {
            let gap = if !full {
                slack / gaps as f64
            } else if legacy {
                (extra / gaps + usize::from(i < extra % gaps)) as f64 * unit
            } else {
                carry += extra;
                let units = carry / gaps;
                carry %= gaps;
                units as f64 * unit
            };
            a.design += gap;
            a.device += (gap / DESIGN_SCALE).round();
        }
    }
    Some((edge, full))
}

/// A justified line of fixed cells expands on the 1/4096pt text grid.
/// A word of half-width digits keeps its internal spacing. When automatic
/// spacing is enabled, the script boundaries receive their share first.
/// Quantize the total before dividing it, so that even the last cell
/// agrees with the independently rounded measure.
fn fit_expanded_cells(
    advances: &mut [Advance],
    left: f64,
    limit: f64,
    spacing: PrintSpacing,
) -> Option<(f64, bool)> {
    let legacy = spacing.legacy;
    // In balanced Japanese text a widened proportional blank or a
    // single half-width space between full cells has the same priority
    // as an ordinary character gap.
    let ordinary_blank = |line: &[Advance], i: usize| {
        spacing.balanced
            && i > 0
            && line[i].word_space
            && (line[i].pdf_width < 500.0
                || line[i - 1].pdf_width == 1000.0 && line[i + 1].pdf_width == 1000.0)
    };
    let (last, rest) = advances.split_last()?;
    if last.pdf_width != 1000.0 || last.script_gap != 0.0 || rest.is_empty() {
        return None;
    }
    let unit = DESIGN_SCALE * 25.0 / (3.0 * UNITS_PER_PT);
    let pitch = last.design;
    // Unbalanced single-byte type gets the same grid adjustment as
    // an ideograph. Its printed space need not be exactly half a cell.
    let half = (pitch
        + if spacing.balanced {
            0.0
        } else {
            (spacing.grid_px + spacing.tracking_px) * DOTS_PER_PX * DESIGN_SCALE
        })
        * 0.5;
    let mut natural = 0.0;
    let mut gaps = 0;
    let mut script_gaps = 0;
    let mut spaces = 0;
    for (i, a) in advances.iter().enumerate() {
        let design = a.design - a.script_gap * DESIGN_SCALE;
        let expected = if a.word_space && spacing.balanced {
            // The blank gets two tracking intervals even at half pitch.
            half + units(spacing.tracking_px) * unit
        } else if a.pdf_width == 500.0 {
            half
        } else {
            pitch * a.pdf_width / 1000.0
        };
        if (design - expected).abs() > 1e-5 || a.gap < -1e-5 || a.leading_dots != 0.0 {
            return None;
        }
        natural += design;
        if let Some(next) = advances.get(i + 1) {
            spaces += usize::from(a.word_space && !ordinary_blank(advances, i));
            gaps += usize::from(a.word_space || a.pdf_width == 1000.0 || next.pdf_width == 1000.0);
            script_gaps += usize::from(
                !a.word_space
                    && !next.word_space
                    && a.pdf_width != next.pdf_width
                    && a.script_gap > 0.0,
            );
        }
    }
    let measure = limit - left;
    let extra = measure - (natural / unit).round();
    if extra < 0.0 || gaps == 0 {
        return None;
    }
    // A run boundary also occurs with autoSpaceDN/DE disabled. In that
    // case the boundary receives the same share as all other gaps.
    let auto = script_gaps > 0
        && (rest.iter().all(|a| a.gap <= 1e-5)
            || rest
                .iter()
                .any(|a| a.script_gap * DESIGN_SCALE > extra * unit / gaps as f64 + unit));
    if auto && rest.iter().any(|a| a.gap > 1e-5) {
        // The priority boundaries of a uniform line have the same
        // available space. Leave unequal, independently placed gaps
        // (such as the sides of a field) as the layout measured them.
        let mut widths = rest.iter().map(|a| a.script_gap).filter(|gap| *gap > 0.0);
        let first = widths.next()?;
        if first * DESIGN_SCALE < pitch * 0.125 || widths.any(|gap| (gap - first).abs() > 1e-5) {
            return None;
        }
    }
    // A full automatic space grows from a quarter to half a cell.
    // Ordinary gaps then take up to a 64th of a cell each. If those
    // opportunities run out too, every boundary shares what remains.
    // A fixed half-cell word space grows by half its own advance,
    // including when two adjacent ones straddle a run boundary.
    if spaces > 0 && (auto || advances[0].word_space) {
        return None;
    }
    let priority = if auto { script_gaps } else { spaces };
    let ordinary = gaps - priority;
    let cell = (pitch / unit).round() as usize;
    let extra = extra as usize;
    let first = extra.min(if auto {
        cell * priority / 2
    } else {
        (half / unit).round() as usize * priority / 2
    });
    let second = if priority > 0 {
        (extra - first).min(cell * ordinary / 64)
    } else {
        extra
    };
    let common = extra - first - second;
    // While contracting, it is the subtracted amount that carries
    // from the left. The retained space therefore rounds up first.
    let contracting = auto && 4 * first < cell * priority;
    let mut carries = [if contracting { priority - 1 } else { 0 }, 0, 0];
    let mut share = |tier: usize, total: usize, count: usize| {
        // Word 2010 hands the remainder to the first gaps. Word 2013
        // carries it forward, as it does when compressing punctuation.
        if legacy {
            let part = total / count + usize::from(carries[tier] < total % count);
            carries[tier] += 1;
            return part;
        }
        carries[tier] += total;
        let part = carries[tier] / count;
        carries[tier] %= count;
        part
    };
    for i in 0..advances.len() - 1 {
        let next = advances[i + 1].pdf_width;
        let word_gap = advances[i].word_space && !ordinary_blank(advances, i);
        let a = &mut advances[i];
        if !a.word_space && a.pdf_width != 1000.0 && next != 1000.0 {
            continue;
        }
        let part = if word_gap || auto && a.pdf_width != next && a.script_gap > 0.0 {
            share(0, first, priority)
        } else {
            share(1, second, ordinary)
        };
        let gap = (part + share(2, common, gaps)) as f64 * unit;
        a.design += gap - a.script_gap * DESIGN_SCALE;
        a.device += gap.round() - a.script_gap.round();
    }
    // The printer rounds both column-relative edges independently. A
    // half-dot first-line indent can change the last character by a dot.
    Some((dots(limit) - dots(left), false))
}

/// A compressed line of fixed cells is measured in design units. The
/// average device advance used for wrapping can be a few dots longer.
/// Return that difference to the internal blanks, leaving a terminal
/// half cell intact. Word distributes the 1/4096pt remainder from the
/// left in older layouts and carries it forward in 2013 layout.
fn fit_inner_blanks(
    advances: &mut [Advance],
    width_px: f64,
    terminal: bool,
    legacy: bool,
) -> Option<(f64, bool)> {
    let count = advances.len();
    let cell = advances.iter().map(|a| a.design).reduce(f64::max)?;
    if count < 2
        || !width_px.is_finite()
        || width_px <= 0.0
        || terminal && advances.last()?.pdf_width != 1000.0
        || advances.iter().any(|a| {
            // Half-width digits and paired punctuation consume half a
            // cell each. The other blanks still divide the same deficit.
            let half = (a.design * 2.0 - cell).abs() <= 1e-5
                || a.pdf_width == 500.0 && a.design < cell && a.leading_dots == 0.0;
            a.gap > 1e-5
                || if half {
                    a.pdf_width != 500.0 && a.pdf_width != 1000.0
                } else {
                    a.pdf_width != 1000.0 || a.leading_dots != 0.0 || (a.design - cell).abs() > 1e-5
                }
        })
    {
        return None;
    }
    let unit = DESIGN_SCALE * 25.0 / (3.0 * UNITS_PER_PT);
    let available = position_units(width_px);
    let mut overflow = (advances.iter().map(|a| a.design).sum::<f64>() / unit).round() - available;
    let edge = (available * unit / DESIGN_SCALE).round();
    if overflow == 0.0 {
        return Some((edge, false));
    }
    let half = (cell * 0.5 / unit).round();
    let inner_count = count - usize::from(terminal);
    // U+0020 can give up a quarter of its advance, U+3000 three
    // quarters. Only the remainder reaches the punctuation blanks.
    let removable = |a: &Advance| {
        if a.gap >= -1e-5 {
            0.0
        } else if a.word_space {
            (a.design / unit * 0.25).round()
        } else if a.ideographic_space {
            (a.design / unit * 0.75).round()
        } else {
            0.0
        }
    };
    let space_capacity: f64 = advances[..inner_count].iter().map(removable).sum();
    let space_cut = overflow.max(0.0).min(space_capacity);
    overflow -= space_cut;
    let blanks = advances[..inner_count]
        .iter()
        .filter(|a| removable(a) == 0.0 && a.gap < -1e-5)
        .count();
    if (blanks == 0 && overflow > 0.0) || overflow < 0.0 || terminal && overflow <= half {
        return None;
    }
    let capacity = blanks as f64 * half;
    let reduce_last = terminal && overflow > capacity;
    let hangs = reduce_last && overflow > capacity + half;
    if reduce_last {
        overflow -= if hangs { half * 2.0 } else { half };
    }
    if overflow < 0.0 || overflow > capacity {
        return None;
    }
    let total = overflow as usize;
    let mut carry = 0;
    let mut space_carry = 0.0;
    let mut index = 0;
    for i in 0..inner_count {
        if advances[i].gap >= -1e-5 {
            continue;
        }
        let space = removable(&advances[i]);
        let take = if space > 0.0 {
            space_carry += space_cut * space;
            let take = (space_carry / space_capacity).floor();
            space_carry -= take * space_capacity;
            take as usize
        } else if legacy {
            total / blanks + usize::from(index < total % blanks)
        } else {
            carry += total;
            let take = carry / blanks;
            carry %= blanks;
            take
        };
        index += usize::from(space == 0.0);
        let cut = take as f64 * unit;
        let before = advances[i].gap_before_next;
        let a = &mut advances[i + usize::from(before)];
        a.design -= cut;
        a.device -= cut.round();
        if before {
            a.leading_dots -= cut.round();
        }
    }
    if reduce_last {
        let a = &mut advances[count - 1];
        a.design -= half * unit;
        a.device -= (half * unit).round();
    }
    Some((edge, hangs))
}

fn place_glyphs(mut advances: &[Advance], mut anchor: f64, mut emit: impl FnMut(f64)) -> f64 {
    while let Some(first) = advances.first() {
        let mut width = first.design;
        let mut i = 1;
        let mut x = anchor;
        emit(x + first.leading_dots);
        while let Some(next) = advances.get(i) {
            if next.starts_field || (width + next.design).round() >= 1024.0 {
                break;
            }
            width += next.design;
            // Word shares the cumulative error between this advance
            // and the next, leaving an odd dot for the next one. A
            // three-dot error across mixed-size runs therefore moves
            // this origin by only one dot.
            x += advances[i - 1].device;
            let drift = anchor + width.round() - (x + next.device);
            x += (drift * 0.5).trunc();
            emit(x + next.leading_dots);
            i += 1;
        }
        anchor += width.round();
        advances = &advances[i..];
    }
    anchor
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consecutive_inline_shapes_discard_each_fractional_dot() {
        let px = |extra: f64| inline_shape_advance_px((304_800.0 + extra) / 9525.0);
        assert_eq!(px(1270.0), 200.0 / DOTS_PER_PX);
        assert_eq!(px(1524.0), 201.0 / DOTS_PER_PX);
        assert_eq!(px(1905.0) * 4.0, 804.0 / DOTS_PER_PX);
    }

    #[test]
    fn word_ms_mincho_restarts_after_eleven_full_cells() {
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        let x = page
            .glyph_origins(
                96.0,
                14.0 * 13.0,
                PrintAlignment::Start,
                (0..13).map(|i| PrintGlyph {
                    spacing: PrintSpacing::default(),
                    text: "字",
                    offset_px: 14.0 * f64::from(i),
                    descriptor: "10.50pt 'MS Mincho', serif",
                    starts_run: i == 0,
                }),
            )
            .unwrap();
        assert_eq!(
            x.iter()
                .map(|u| (u * DOTS_PER_PX).round() as i32 - 600)
                .collect::<Vec<_>>(),
            [0, 88, 176, 263, 351, 438, 526, 613, 701, 788, 876, 963, 1051]
        );
    }

    #[test]
    fn hanging_stop_allocates_the_remainder_in_the_compatibility_mode_order() {
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        for (size, count, overhang, legacy, index, expected) in [
            (10.0, 12, 14, true, 11, 949),
            (10.0, 12, 14, false, 11, 952),
            (10.5, 28, 110, true, 20, 1781),
            (10.5, 28, 110, false, 20, 1782),
            (12.0, 38, 121, false, 36, 3647),
            (12.0, 38, 121, false, 37, 3749),
        ] {
            let descriptor = format!("{size:.2}pt 'MS Mincho', serif");
            let cell = size / 0.75;
            let width = cell * f64::from(count);
            let right = 96.0 + width - f64::from(overhang) / 15.0;
            let x = page
                .glyph_origins(
                    96.0,
                    width,
                    PrintAlignment::TerminalStop { right, legacy },
                    (0..count).map(|i| PrintGlyph {
                        spacing: PrintSpacing::default(),
                        text: if i + 1 == count { "。" } else { "文" },
                        offset_px: cell * f64::from(i),
                        descriptor: &descriptor,
                        starts_run: i == 0,
                    }),
                )
                .unwrap();
            assert_eq!((x[index] * DOTS_PER_PX).round() as i32 - 600, expected);
        }
    }

    #[test]
    fn single_spacing_uses_the_nearer_bottom_edge() {
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        let a = 14.0 * 258.0 / 256.0;
        let d = 14.0 * 74.0 / 256.0;
        for (i, dot) in [688, 801, 915, 1028, 1142].iter().enumerate() {
            let top = 96.0 + i as f64 * (a + d);
            let y = page.baseline(PrintLine {
                top_px: top,
                height_px: a + d,
                ascent_px: a,
                descent_px: d,
                ..PrintLine::default()
            });
            assert!((y * DOTS_PER_PX - f64::from(*dot)).abs() < 1e-9);
        }
    }

    #[test]
    fn nonuniform_and_combining_runs_keep_their_layout() {
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        let face = "10.50pt 'MS Mincho', serif";
        for text in ["字", "か\u{3099}"] {
            assert!(page
                .glyph_origins(
                    96.0,
                    36.0,
                    PrintAlignment::Start,
                    [(text, 0.0), ("字", 22.0)]
                        .into_iter()
                        .map(|(text, offset_px)| PrintGlyph {
                            spacing: PrintSpacing::default(),
                            text,
                            offset_px,
                            descriptor: face,
                            starts_run: offset_px == 0.0,
                        })
                )
                .is_none());
        }
        assert!(PrintPage::new(f64::NAN, 1.0).is_none());
    }
}
