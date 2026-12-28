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

fn units(px: f64) -> f64 {
    (px * UNITS_PER_PX).round()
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
        let frame = ((self.dots - 1.0) * units).round();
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

/// The optional second scalar selects the font's legacy pair adjustment.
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
    pdf_width: f64,
    gap: f64,
    leading_dots: f64,
    gap_before_next: bool,
    word_space: bool,
    starts_run: bool,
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
    tracking_px: f64,
    grid_px: f64,
    balanced: bool,
    regular_cjk_cells: bool,
    script_runs: bool,
    pair_kerning: bool,
}

impl PrintSpacing {
    pub fn ungridded(tracking_px: f64, script_runs: bool, pair_kerning: bool) -> Self {
        Self {
            tracking_px,
            script_runs,
            pair_kerning,
            ..Self::default()
        }
    }

    pub fn new(
        paragraph: &crate::line_wrap::ParagraphStyle,
        tracking_px: f64,
        snap: bool,
        script_runs: bool,
        pair_kerning: bool,
    ) -> Self {
        Self {
            tracking_px,
            grid_px: if snap && !paragraph.doc_grid_snap_to_chars {
                paragraph.doc_grid_char_space_px.unwrap_or(0.0)
            } else {
                0.0
            },
            balanced: paragraph.balances_half_width_cells() && !paragraph.doc_grid_snap_to_chars,
            regular_cjk_cells: paragraph.keeps_regular_cjk_cell(),
            script_runs,
            pair_kerning,
        }
    }
}

/// Physical alignment for a full line, measured independently from its
/// paragraph indent. Word leaves an odd spare dot on the right.
#[derive(Clone, Copy, Debug)]
pub enum PrintAlignment {
    Start,
    Justified { right: f64 },
    TerminalStop { right: f64, legacy: bool },
    Center { left: f64, available: f64 },
    Right { left: f64, available: f64 },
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
            // Resolve the four-fifths baseline in document units. The
            // rounded ascent must still fit when an edge loses one dot.
            let pitch = span - before;
            let below = (pitch / 5.0).floor();
            let bottom = (dots(top - before) + dots(span)).min(dots(top - before + span));
            bottom - dots(below).min(dots(pitch) - dots(pitch - below))
        } else if (leading.abs() < 1e-4 && (height - ascent - descent).abs() < 1e-4)
            || (leading < 0.0 && height < ascent + descent)
        {
            // Centre any fractional overflow of the font in the local
            // height. A compressed line moves its baseline along with
            // the line box, while the ink itself retains its size.
            let below = height - ascent - leading;
            let overflow = (height - height.round()).max(0.0);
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
        self.y.px(y, true)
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
                pdf_width: width,
                gap: 0.0,
                leading_dots: 0.0,
                gap_before_next: false,
                word_space: false,
                starts_run: false,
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
        let mut glyphs = glyphs.peekable();
        let first = glyphs.next()?;
        let anchor = self.column_dot(start_px + first.offset_px);
        if glyphs.peek().is_none() && matches!(alignment, PrintAlignment::Start) {
            return Some(vec![self.x.px(anchor, false)]);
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
        let mut after_dash = false;
        let mut previous_script = None;
        let mut device_face = None;
        let mut fitted_latin = matches!(alignment, PrintAlignment::Justified { .. });
        let mut content_end = 0.0;
        let mut changed_space = false;
        while let Some(glyph) = glyphs.next() {
            let text = glyph.text;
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
            let cell = (!text.is_ascii())
                .then(|| word_monospace_cell_em(text))
                .flatten();
            let full = cell == Some(1.0);
            let share = if spacing.balanced && !full { 0.5 } else { 1.0 };
            let grid_px = spacing.grid_px * share;
            let tracking_px =
                spacing.tracking_px * if spacing.balanced && full { 2.0 } else { 1.0 };
            let actual = next - glyph.offset_px - tracking_px - grid_px;
            let kerned = !fixed && spacing.pair_kerning;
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
            // Host shaping can round the requested size to a subpixel
            // before measuring. If this is the same face, retain its
            // full design advance rather than scaling that error up to
            // printer resolution.
            let kern_px = native.map_or(0.0, |m| m.kerning_em * em_px);
            let space = text == " " && !fixed && native.is_some();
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
                    || (space && fitted_latin)
                    || (before_cjk && (0.0..=em_px * 0.5).contains(&difference))
            });
            let mut bold_cell = None;
            let (advance, correction) = match text.as_bytes() {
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
                            || matches!(
                                c,
                                '–' | '—' | '’' | '‘' | '“' | '”' | '©' | '®' | '…' | '•'
                            )
                            || (c == '●' && scalar.is_some())
                    }) =>
                {
                    (scalar.unwrap_or(actual), 0.0)
                }
                _ if fixed => {
                    let cell = cell?;
                    let index = if text == "　" {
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
            let delta = actual - advance - correction - kern_px;
            if space && fitted_latin && delta.abs() > 0.02 {
                changed_space = true;
            }
            let script_gap = if !space
                && glyphs.peek().is_some_and(|g| g.starts_run)
                && delta > 0.0
                && delta <= em_px * 0.5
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
            let gap = if script_gap > 0.0
                || half_cell_pair
                || (actual - advance).abs() <= em_px / 2048.0
                || scalar == Some(advance)
                || delta.abs() < 1e-5
            {
                0.0
            } else if fixed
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
            } else if fixed && !text.is_ascii() && delta.abs() <= em_px * 0.505 {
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
                && !crate::line_wrap::punctuation_blank_after(text)
                && glyphs
                    .peek()
                    .is_some_and(|g| crate::line_wrap::punctuation_blank_before(g.text));
            let leading_kern = std::mem::replace(
                &mut pending_kern,
                if gap_before_next { kana_kern } else { 0.0 },
            );
            let kana_kern = leading_kern + if gap_before_next { 0.0 } else { kana_kern };
            let design = ((advance + tracking_px + grid_px + kern_px) * DOTS_PER_PX
                + script_gap
                + kana_kern)
                * DESIGN_SCALE;
            // Quantize the font advance and the run's tracking independently.
            let unit = (advance / em_px * em.round() * 16.0).round() / 16.0;
            // The synthesized outline advances to the next device dot,
            // but PDF uses the unmodified font program's advance.
            let ink = if bold_cell.is_some() {
                (advance * DOTS_PER_PX).ceil()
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
            let ink = ink + (grid_px * DOTS_PER_PX).trunc();
            let device =
                ink + (tracking_px * DOTS_PER_PX).round() + script_gap.round() + kana_kern.round();
            if design < 1.0 || device < 1.0 {
                return None;
            }
            let mut script_change = false;
            if spacing.script_runs {
                let script = text.chars().next()?.script();
                if matches!(script, Script::Han | Script::Hiragana | Script::Katakana) {
                    script_change = previous_script.replace(script).is_some_and(|p| p != script);
                }
            }
            let dash = !fixed && matches!(text, "-" | "–" | "—");
            advances.push(Advance {
                em: em.round(),
                design,
                device,
                pdf_width: ((bold_cell.unwrap_or(advance / em_px) * 64000.0).round() / 64.0)
                    .round(),
                gap,
                leading_dots: leading_kern.round(),
                gap_before_next,
                word_space: space,
                // In the metafile Word paints ideographic spaces as
                // ordinary spaces in a separate record. Its neighbouring
                // text matrices start fresh without resetting grid drift.
                starts_run: glyph.starts_run
                    || script_change
                    || wide_space != (text == "　")
                    || dash
                    || after_dash,
            });
            if text != " " {
                after_dash = dash;
            }
            wide_space = text == "　";
        }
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
                    let available = (right - start_px - first.offset_px) * DOTS_PER_PX;
                    let natural: f64 = line.iter().map(|a| a.design).sum();
                    let extra = (available * DESIGN_SCALE - natural) / spaces as f64;
                    for word in line[first_word..].iter_mut().filter(|a| a.word_space) {
                        word.design += extra;
                        word.device += extra.round();
                        if word.device < 1.0 || word.design < 1.0 {
                            return None;
                        }
                    }
                }
            } else if changed_space {
                return None;
            }
        }
        let fitted_end = if let PrintAlignment::TerminalStop { right, legacy } = alignment {
            fit_terminal_blank(&mut advances, right - start_px - first.offset_px, legacy)
        } else {
            None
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
        if let Some((target, hanging)) = fitted_end {
            // The measure ends at the stop's origin when it hangs fully.
            // Share any remaining printer dots among the final advances,
            // including the stop's, starting from the right.
            let measured = if hanging { *result.last()? } else { end };
            let error = anchor + target - measured;
            let count = (error.abs() as usize).min(result.len());
            for (i, x) in result.iter_mut().rev().take(count).enumerate() {
                *x += (count - i - 1) as f64 * error.signum();
            }
        }
        if let PrintAlignment::Center { left, available }
        | PrintAlignment::Right { left, available } = alignment
        {
            let left_dot = self.column_dot(left);
            let right_dot = dots(position_units(self.column_px))
                + dots(position_units(left + available - self.column_px));
            let free = right_dot - left_dot - (end - anchor);
            let extra = if matches!(alignment, PrintAlignment::Center { .. }) {
                (free.max(0.0) * 0.5).floor()
            } else {
                free
            };
            let shift = left_dot + extra - anchor;
            for x in &mut result {
                *x += shift;
            }
        }
        if self.x.pdf_scale.is_some() {
            let mut start = 0;
            let mut run = 0;
            for end in 1..=advances.len() {
                // A layout run can span several metafile records.
                // A space at the beginning of a new record is drawn on
                // its own. Neither boundary restarts the device advances.
                let boundary =
                    end == advances.len() || advances[end].starts_run || end - run == 256;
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
        Some(result)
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

fn place_glyphs(mut advances: &[Advance], mut anchor: f64, mut emit: impl FnMut(f64)) -> f64 {
    while let Some(first) = advances.first() {
        let mut width = first.design;
        let mut i = 1;
        let mut x = anchor;
        emit(x + first.leading_dots);
        while let Some(next) = advances.get(i) {
            if (width + next.design).round() >= 1024.0 {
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
        let dots = |extra: f64| inline_shape_advance_px((304_800.0 + extra) / 9525.0) * DOTS_PER_PX;
        assert_eq!(dots(1270.0), 200.0);
        assert_eq!(dots(1524.0), 201.0);
        assert_eq!(dots(1905.0) * 4.0, 804.0);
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
