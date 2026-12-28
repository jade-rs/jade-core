//! Realization of Word's Windows print-layout text on a 600 dpi page.
//!
//! Line breaks, tab stops and paragraph advances stay in layout units. A run
//! already placed on a line has two advances per character: the design width
//! and the integer width of the selected printer font. Windows Word keeps
//! the latter until the next glyph would drift off its design position.

use crate::line_metrics::{
    cached_word_fixed_east_asian_em_px, font_em_px, word_ascii_metrics, word_monospace_cell_em,
    word_windows_cjk_extra_advances_px, word_windows_cjk_synthetic_bold_extra_advance_px,
    WordAsciiMetrics,
};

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

/// The whole-page device canvas, mapped back to the document's paper size.
#[derive(Clone, Copy, Debug)]
pub struct PrintPage {
    x: Axis,
    y: Axis,
    column_px: f64,
    indent_px: f64,
}

/// Final line geometry before realization on the printer. Leading includes
/// the extra above the text imposed by a minimum line height.
#[derive(Clone, Copy, Debug, Default)]
pub struct PrintLine {
    pub top_px: f64,
    pub before_px: f64,
    pub height_px: f64,
    pub ascent_px: f64,
    pub descent_px: f64,
    pub leading_px: f64,
    pub minimum_extra_px: f64,
    pub exact: bool,
}

#[derive(Clone, Copy)]
struct Advance {
    design: f64,
    device: f64,
    pdf_width: f64,
    gap: f64,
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
}

/// The per-character adjustments that participate in Word's printer
/// advances. A run can opt out of the paragraph's character grid.
#[derive(Clone, Copy, Debug, Default)]
pub struct PrintSpacing {
    tracking_px: f64,
    grid_px: f64,
    balanced: bool,
    regular_cjk_cells: bool,
}

impl PrintSpacing {
    pub fn new(paragraph: &crate::line_wrap::ParagraphStyle, tracking_px: f64, snap: bool) -> Self {
        Self {
            tracking_px,
            grid_px: if snap && !paragraph.doc_grid_snap_to_chars {
                paragraph.doc_grid_char_space_px.unwrap_or(0.0)
            } else {
                0.0
            },
            balanced: paragraph.balances_half_width_cells() && !paragraph.doc_grid_snap_to_chars,
            regular_cjk_cells: paragraph.keeps_regular_cjk_cell(),
        }
    }
}

/// Physical alignment for a full line, measured independently from its
/// paragraph indent. Word leaves an odd spare dot on the right.
#[derive(Clone, Copy, Debug)]
pub enum PrintAlignment {
    Start,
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
        })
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
            + dots(position_units(self.indent_px)
                + position_units(x_px - self.column_px - self.indent_px))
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

    /// The top of every line is still the sum of unrounded line heights.
    /// The ink fits both the local font box and the absolute next edge.
    /// With a line grid Word centres the two rounded font extents instead.
    pub fn baseline(self, line: PrintLine) -> f64 {
        let PrintLine {
            top_px,
            before_px,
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
        let bottom = (dots(top - before) + dots(span)).min(dots(top - before + span));
        let height = (height_px - minimum_extra_px) * DOTS_PER_PX;
        let ascent = ascent_px * DOTS_PER_PX;
        let descent = descent_px * DOTS_PER_PX;
        let leading = (leading_px - minimum_extra_px) * DOTS_PER_PX;
        let y = if exact {
            // Resolve the four-fifths baseline in document units. The
            // rounded ascent must still fit when an edge loses one dot.
            let pitch = span - before;
            let below = (pitch / 5.0).floor();
            bottom - dots(below).min(dots(pitch) - dots(pitch - below))
        } else if (leading.abs() < 1e-4 && (height - ascent - descent).abs() < 1e-4)
            || (leading < 0.0 && height < ascent + descent)
        {
            // Centre any fractional overflow of the font in the local
            // height. A compressed line moves its baseline along with
            // the line box, while the ink itself retains its size.
            let below = height - ascent - leading;
            let overflow = (height - height.round()).max(0.0);
            bottom - (below - overflow / 2.0).round()
        } else if leading.abs() < 1e-4 && height > ascent + descent {
            // Auto line multiples leave their extra space below the font.
            // Round the leading and the descent independently, with at
            // least the font ascent above the baseline.
            let below = height - ascent - descent;
            (dots(top)
                + ascent
                    .round()
                    .max(height.round() - below.round() - descent.round()))
            .min(bottom - descent.round())
        } else if (leading * 2.0 + ascent + descent - height).abs() < 1e-4 {
            // A grid pitch is a local measure. At minimum spacing Word
            // pins the same grid band to the bottom of the taller line.
            let band = dots(units(height_px - minimum_extra_px));
            let start = if minimum_extra_px > 0.0 {
                bottom - band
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
                design: 0.0,
                device: 0.0,
                pdf_width: width,
                gap: 0.0,
                starts_run: false,
            }; 32];
            for chunk in result.chunks_mut(repeated.len()) {
                let x = (self.x.px(chunk[0], false) * 0.75) as f32;
                pdf_origins(&repeated[..chunk.len()], chunk, x, em);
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
        spacing: PrintSpacing,
        alignment: PrintAlignment,
        glyphs: impl ExactSizeIterator<Item = PrintGlyph<'a>>,
    ) -> Option<Vec<f64>> {
        let mut glyphs = glyphs.peekable();
        let first = *glyphs.peek()?;
        let anchor = self.column_dot(start_px + first.offset_px);
        if glyphs.len() == 1 && matches!(alignment, PrintAlignment::Start) {
            return Some(vec![self.x.px(anchor, false)]);
        }
        let em_px = font_em_px(first.descriptor)?;
        if !(em_px.is_finite()
            && em_px > 0.0
            && spacing.tracking_px.is_finite()
            && spacing.grid_px.is_finite())
        {
            return None;
        }
        let em = em_px * DOTS_PER_PX;
        let mut fixed = false;
        let mut ascii = None;
        let mut extra = [0.0; 3];
        let mut bold = false;
        let mut advances = Vec::with_capacity(glyphs.len());
        let mut corrections = 0.0;
        let mut changed = 0;
        while let Some(glyph) = glyphs.next() {
            let text = glyph.text;
            if advances.is_empty() || glyph.starts_run {
                let descriptor = glyph.descriptor;
                if font_em_px(descriptor)? != em_px {
                    return None;
                }
                fixed = cached_word_fixed_east_asian_em_px(descriptor).is_some();
                ascii = word_ascii_metrics(descriptor);
                if !fixed && ascii.is_none() {
                    return None;
                }
                if fixed {
                    extra = word_windows_cjk_extra_advances_px(descriptor);
                    bold = word_windows_cjk_synthetic_bold_extra_advance_px(descriptor) > 0.0;
                }
            }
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
            let mut bold_cell = None;
            let (advance, correction) = match text.as_bytes() {
                [c @ b' '..=b'~'] => (ascii?.advance_px(*c).unwrap_or(actual), 0.0),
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
            let delta = actual - advance - correction;
            let script_gap = if glyphs.peek().is_some_and(|g| g.starts_run)
                && delta > 0.0
                && delta <= em_px * 0.5
            {
                delta * DOTS_PER_PX
            } else {
                0.0
            };
            let gap = if script_gap > 0.0
                || (actual - advance).abs() <= em_px / 2048.0
                || delta.abs() < 1e-5
            {
                0.0
            } else if fixed && !text.is_ascii() && delta.abs() <= em_px * 0.505 {
                changed += 1;
                delta * DOTS_PER_PX
            } else {
                return None;
            };
            corrections += correction * DOTS_PER_PX;
            let design =
                ((advance + tracking_px + grid_px) * DOTS_PER_PX + script_gap) * DESIGN_SCALE;
            // Quantize the font advance and the run's tracking independently.
            let unit = (advance / em_px * em.round() * 16.0).round() / 16.0;
            // The synthesized outline advances to the next device dot,
            // but PDF uses the unmodified font program's advance.
            let ink = if bold_cell.is_some() {
                (advance * DOTS_PER_PX).ceil()
            } else {
                unit.round()
            };
            // On a linesAndChars grid Word truncates the extra device
            // dots towards zero and bounds the result by the adjacent
            // integers of the combined pitch. Rounding the gap separately
            // shifts clusters on both sides of a half-dot boundary.
            let ink = if grid_px != 0.0 {
                let pitch = (advance + grid_px) * DOTS_PER_PX;
                (ink + (grid_px * DOTS_PER_PX).trunc()).clamp(pitch.floor(), pitch.ceil())
            } else {
                ink
            };
            let device = ink + (tracking_px * DOTS_PER_PX).round() + script_gap.round();
            if design < 1.0 || device < 1.0 {
                return None;
            }
            advances.push(Advance {
                design,
                device,
                pdf_width: (bold_cell.unwrap_or(advance / em_px) * 1000.0).round(),
                gap,
                starts_run: glyph.starts_run,
            });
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
            for advance in advances.iter_mut().filter(|a| a.gap != 0.0) {
                let gap = advance.gap + remainder;
                advance.design += gap * DESIGN_SCALE;
                advance.device += gap.round();
                if advance.design < 1.0 || advance.device < 1.0 {
                    return None;
                }
            }
        }
        let mut result = Vec::with_capacity(advances.len());
        let end = place_glyphs(&advances, anchor, |dot| result.push(dot));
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
            for end in 1..=advances.len() {
                if end == advances.len() || advances[end].starts_run {
                    let x = (self.x.px(result[start], false) * 0.75) as f32;
                    pdf_origins(
                        &advances[start..end],
                        &mut result[start..end],
                        x,
                        em.round(),
                    );
                    start = end;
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
fn pdf_origins(advances: &[Advance], dots: &mut [f64], mut x: f32, em: f64) {
    let size = (em * 0.12) as f32;
    let inverse = f64::from((1.0 / em) as f32);
    let gap = |i: usize| (dots[i + 1] - dots[i]) * 0.12 - advances[i].pdf_width * em * 0.00012;
    let spacing =
        if dots.len() >= 2 && (1..7.min(dots.len() - 1)).all(|i| (gap(i) - gap(0)).abs() < 1e-8) {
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
        debt +=
            advance.pdf_width - (next - dot) * inverse * 1000.0 + spacing * 1000.0 / (em * 0.12);
        x += advance.pdf_width as f32 * 0.001 * size + tc;
        if debt.abs() >= 3.0 {
            let adjustment = (debt + 0.5).trunc();
            // A TJ displacement scales by the font size before converting
            // from thousandths. Each operation rounds to single precision.
            x -= adjustment as f32 * size * 0.001;
            debt = 0.0;
        }
    }
}

fn place_glyphs(mut advances: &[Advance], mut anchor: f64, mut emit: impl FnMut(f64)) -> f64 {
    while let Some(first) = advances.first() {
        let mut width = first.design;
        let mut i = 1;
        let mut x = anchor;
        emit(x);
        while let Some(next) = advances.get(i) {
            if (width + next.design).round() >= 1024.0 {
                break;
            }
            width += next.design;
            let target = anchor + width.round() - next.device;
            x = (x + advances[i - 1].device).clamp(target - 1.0, target + 1.0);
            emit(x);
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
    fn word_ms_mincho_restarts_after_eleven_full_cells() {
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        let x = page
            .glyph_origins(
                96.0,
                14.0 * 13.0,
                PrintSpacing::default(),
                PrintAlignment::Start,
                (0..13).map(|i| PrintGlyph {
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
                    PrintSpacing::default(),
                    PrintAlignment::Start,
                    [(text, 0.0), ("字", 22.0)]
                        .into_iter()
                        .map(|(text, offset_px)| PrintGlyph {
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
