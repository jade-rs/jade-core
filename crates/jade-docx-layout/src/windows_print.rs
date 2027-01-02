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

/// Returns the single printed glyph's spelling for a kana and combining
/// mark in a face that actually combines that sequence on Windows.
pub fn composed_kana(text: &str, descriptor: &str) -> Option<&'static str> {
    if text.len() != 6 {
        return None;
    }
    let (joined, _) = jade_painter::kana::spellings(text)?;
    let (_, family) = split_font_descriptor(descriptor)?;
    jade_painter::kana::combines_marks(family.trim_matches(['\'', '"'])).then_some(joined)
}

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

/// Word gives the lower half of a vertically centered cell any odd
/// 1/4096 pt unit. Return the upper inset in layout pixels.
pub fn centered_cell_inset_px(spare_px: f64) -> f64 {
    (units(spare_px.max(0.0)) * 0.5).floor() / UNITS_PER_PX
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
/// Quantize a horizontal position in Word's 1/4096 pt layout units,
/// recovering authored twips before combining independently stored edges.
pub fn position_units(px: f64) -> f64 {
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

/// Word stores the column measure and the paragraph's right indent
/// independently. Subtracting first can change the last unit handed
/// to a justified space.
pub fn justified_right_edge_px(origin: f64, right: f64, indent: f64) -> f64 {
    origin + (position_units(right - origin + indent) - position_units(indent)) / UNITS_PER_PX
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

/// A 10 pt face has an 83-dot em and a 42-dot average at 600 dpi.
/// At 99% its average drops to 41. Both the full cells and the PDF
/// text matrix use that ratio, independently of the layout grid.
pub fn fixed_face_scale(em_dots: f64, percent: u16) -> Option<f64> {
    let average = (em_dots * 0.5).round();
    let width = (average * f64::from(percent) / 100.0).floor();
    (average.is_finite() && width >= 1.0).then(|| width / average)
}

pub fn pdf_horizontal_factor(horizontal: f32) -> f32 {
    if horizontal == 1.0 {
        1.0
    } else {
        significant(f64::from(horizontal), 5)
    }
}

/// Metrics of the actual installed face. PDF always uses the unkerned width.
#[derive(Clone, Copy)]
pub struct DeviceGlyph {
    /// Unkerned width for a simple PDF font, in thousandths of an em.
    pub pdf_width: Option<u16>,
    pub width_em: f64,
    pub advance_dots: f64,
    pub kerning_em: f64,
    /// The face supplies an OpenType positioning table for Latin glyphs.
    pub has_latin_positioning: bool,
}

/// The optional second scalar selects the font's pair adjustment.
pub type DeviceMetrics = fn(&str, bool, bool, u32, char, Option<char>) -> Option<DeviceGlyph>;

/// Windows measures one font twice for w:textAlignment. Its design
/// box sets the line anchor. The hinted box at the realized printer
/// size sets the offset of that font's ink from the anchor.
#[derive(Clone, Copy, Debug)]
pub struct AlignmentMetrics {
    pub units_per_em: f64,
    pub ascent: i32,
    pub descent: i32,
    pub external_leading: i32,
    pub hinted_ascent: i32,
    pub hinted_descent: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct AlignedFont {
    pub above_px: f64,
    pub below_px: f64,
    pub offset_dots: i32,
}

fn alignment_offset(share: f64, east_asian: bool, ascent: i32, descent: i32) -> i32 {
    if share == 0.0 {
        ascent - 1
    } else if share == 0.5 {
        (ascent - descent + 1).div_euclid(2)
    } else {
        // Windows Word 16.0.19127 uses 497 thousandths of the
        // Western descent, not half of it. For example, the 509-dot
        // descent of a large Cambria face yields a 253-dot offset.
        let factor = if east_asian { 750 } else { 497 };
        -((descent * factor + 500) / 1000)
    }
}

// A Windows host can lack the Japanese supplemental fonts. For these
// faces GDI rounds the two design metrics independently at the printer
// size (verified at 8 through 239 pixels per em). Keep the installed
// face authoritative, and use the existing Word metrics only on a miss.
fn mincho_alignment(family: &str, em: u32) -> Option<AlignmentMetrics> {
    if !matches!(
        family,
        "MS Mincho" | "ＭＳ 明朝" | "MS 明朝" | "ＭＳ明朝" | "Yu Mincho" | "游明朝" | "YuMincho"
    ) {
        return None;
    }
    let (above, below, units) = crate::line_metrics::word_east_asian_font_vertical_units(family)?;
    let units_per_em = f64::from(units);
    let device = |v: f32| (f64::from(v) * f64::from(em) / units_per_em).round() as i32;
    Some(AlignmentMetrics {
        units_per_em,
        ascent: above as i32,
        descent: below as i32,
        // The East Asian line box already includes its own leading.
        external_leading: 0,
        hinted_ascent: device(above),
        hinted_descent: device(below),
    })
}

/// Return the geometry of a top-, center- or bottom-aligned font.
pub fn aligned_font(
    descriptor: &str,
    share: f64,
    measure: fn(&str, bool, bool, u32) -> Option<AlignmentMetrics>,
) -> Option<AlignedFont> {
    let (points, family) = split_font_descriptor(descriptor)?;
    let family = windows_metric_family(family.trim_matches(['\'', '"']));
    let (bold, italic) = font_descriptor_style(descriptor);
    let em = f64::from(points) * 96.0 / 72.0;
    let dots = (em * DOTS_PER_PX).round() as u32;
    let metrics = measure(family, bold, italic, dots).or_else(|| mincho_alignment(family, dots))?;
    let scale = em / metrics.units_per_em;
    let east = crate::line_metrics::word_east_asian_font_vertical_metrics_px(descriptor);
    let offset = alignment_offset(share, east.is_some(), metrics.ascent, metrics.descent);
    let (above, below) = east.unwrap_or_else(|| {
        let leading = crate::line_metrics::external_leading(metrics.external_leading);
        (
            f64::from(metrics.ascent + leading) * scale,
            f64::from(metrics.descent) * scale,
        )
    });
    Some(AlignedFont {
        above_px: above - f64::from(offset) * scale,
        below_px: below + f64::from(offset) * scale,
        offset_dots: alignment_offset(
            share,
            east.is_some(),
            metrics.hinted_ascent,
            metrics.hinted_descent,
        ),
    })
}

/// How a Word section maps logical pages onto printer paper. Two-up
/// printing doubles the sheet along the page stacking direction. It
/// never changes the logical coordinates used by the editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrintSheet {
    pub landscape: bool,
    pub two_up: bool,
}

impl PrintSheet {
    // Device dimensions in printer dots and millimetres. Match forms
    // in portrait order, then rotate the selected device.
    fn device(self, page_width: i32, page_height: i32) -> (f64, f64, f64, f64) {
        let (width, height) = if self.landscape {
            (page_height, page_width)
        } else {
            (page_width, page_height)
        };
        let height = if self.two_up {
            height.saturating_mul(2)
        } else {
            height
        };
        let sheet = (width, height);
        // A smaller custom sheet can use the A4 surface. Letter and Legal
        // require both edges to be near the device form. In particular a
        // Letter-width, A4-height document is laid out on the A3 surface.
        // The 12pt tolerance is tested in document twips, before the
        // dimensions are rounded to 600dpi. Both 240 and 241 twips can
        // round to 100 dots but only the former selects the stock form.
        let forms = [
            ((12240, 15840), (5100.0, 6600.0, 216.0, 279.0)), // Letter
            ((12240, 20160), (5100.0, 8400.0, 216.0, 356.0)), // Legal
            ((12246, 15704), (5102.0, 6543.0, 216.0, 277.0)),
            ((12189, 19559), (5079.0, 8150.0, 215.0, 345.0)),
            ((7920, 12240), (3300.0, 5100.0, 140.0, 216.0)), // Statement
            ((15840, 24480), (6600.0, 10200.0, 279.0, 432.0)), // Tabloid
            ((20160, 24480), (8400.0, 10200.0, 356.0, 432.0)),
            ((7200, 7200), (3000.0, 3000.0, 127.0, 127.0)), // 5 x 5 inches
        ];
        let nearest = forms
            .into_iter()
            .filter_map(|((x, y), device)| {
                let dx = sheet.0.abs_diff(x);
                let dy = sheet.1.abs_diff(y);
                (dx <= 240 && dy <= 240).then_some((dx + dy, device))
            })
            .min_by_key(|(distance, _)| *distance)
            .map(|(_, device)| device);
        let (dx, dy, mm_x, mm_y) = if let Some(form) = nearest {
            form
        } else if width <= 11906 + 240 && height <= 16838 + 240 {
            (4961.0, 7016.0, 210.0, 297.0) // A4
        } else if width <= 16838 + 240 && height <= 23811 + 240 {
            (7016.0, 9921.0, 297.0, 420.0) // A3
        } else {
            // A custom sheet beyond A3 uses the device's default form.
            forms[0].1
        };
        if self.landscape {
            (dy, dx, mm_y, mm_x)
        } else {
            (dx, dy, mm_x, mm_y)
        }
    }
}

/// The whole-page device canvas, mapped back to the document's paper size.
#[derive(Clone, Copy, Debug)]
pub struct PrintPage {
    x: Axis,
    y: Axis,
    column_px: f64,
    column_dots: f64,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum MixedBlank {
    None,
    Trailing,
    Centered,
}

#[derive(Clone, Copy)]
struct Advance {
    em: f32,
    horizontal: f32,
    design: f64,
    device: f64,
    script_gap: f64,
    pdf_width: f64,
    gap: f64,
    leading_dots: f64,
    gap_before_next: bool,
    /// Trailing and leading portions of a compressed punctuation gap, in
    /// quarter cells. A central mark has a separate blank on each side.
    blank_sides: [u8; 2],
    /// Includes a removable blank even if wrapping already fitted the
    /// mark without recording a separate gap on this cluster.
    mixed_blank: MixedBlank,
    shared_blank: bool,
    plain_symbol: bool,
    symbol_stretch: u32,
    word_space: bool,
    balanced_sequence: bool,
    kerned_space: bool,
    ideographic_space: bool,
    script_boundary: bool,
    proportional_cjk: bool,
    legacy_kern: i8,
    auto_space: bool,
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
    /// Zero is the default, unscaled run.
    scale_percent: u16,
    tracking_px: f64,
    legacy: bool,
    auto_latin: bool,
    auto_digits: bool,
    grid_px: f64,
    balanced: bool,
    regular_cjk_cells: bool,
    script_runs: bool,
    pair_kerning: bool,
    punctuation_language: Option<crate::line_wrap::PunctuationLanguage>,
    east_asian_hint: bool,
    substituted_ascii: bool,
    automatic_hyphen: bool,
    latin_east_asia: bool,
    word_spaces_only: bool,
    page_counter_space: bool,
    omit_auto_after: bool,
    justify_grid: bool,
}

/// Grid rules shared by every run in a paragraph. Table layout caches
/// these alongside its grid pitch, without storing per-run adjustments.
#[derive(Clone, Copy, Debug, Default)]
pub struct PrintGridRules {
    balanced: bool,
    justify_grid: bool,
    legacy: bool,
    auto_latin: bool,
    auto_digits: bool,
    regular_cjk_cells: bool,
}

impl PrintGridRules {
    pub fn spacing(self, grid_px: f64) -> PrintSpacing {
        PrintSpacing {
            grid_px,
            justify_grid: self.justify_grid && grid_px < 0.0,
            balanced: self.balanced,
            legacy: self.legacy,
            auto_latin: self.auto_latin,
            auto_digits: self.auto_digits,
            regular_cjk_cells: self.regular_cjk_cells,
            ..PrintSpacing::default()
        }
    }
}

impl PrintSpacing {
    pub fn with_run_punctuation(mut self, style: &crate::font_resolver::ResolvedRunStyle) -> Self {
        self.punctuation_language = Some(style.punctuation_language);
        self
    }

    // The same half-cell fit can either reduce this glyph's advance
    // or shift the following opening mark. Device rounding distinguishes
    // those cases, even when their combined advance is identical.
    fn punctuation_quarters(self, text: &str) -> [u8; 2] {
        self.punctuation_language
            .unwrap_or(crate::line_wrap::PunctuationLanguage::Japanese)
            .windows_mark_width(text)
            .punctuation_quarters(text)
    }

    fn kern_after_mark(self, text: &str) -> bool {
        self.punctuation_quarters(text)[1] == 2
    }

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

    /// Ambiguous symbols can take the East Asian font slot without
    /// changing the physical face or the Unicode script of the glyph.
    pub fn with_east_asian_hint(mut self, enabled: bool) -> Self {
        self.east_asian_hint = enabled;
        self
    }

    pub fn with_character_scale(mut self, scale: f64) -> Self {
        if scale != 1.0 {
            self.scale_percent = (scale * 100.0).round() as u16;
        }
        self
    }

    pub fn with_substituted_ascii(mut self, enabled: bool) -> Self {
        self.substituted_ascii = enabled;
        self
    }

    /// An automatic line-end hyphen is part of the word's text matrix.
    pub fn automatic_hyphen(mut self) -> Self {
        self.automatic_hyphen = true;
        self
    }

    /// A field may suppress an automatic space without suppressing
    /// ordinary justification at the same boundary.
    pub fn without_auto_space_after(mut self) -> Self {
        self.omit_auto_after = true;
        self
    }

    /// A single U+0020 beside a live counter in a balanced header or footer.
    pub fn with_page_counter_space(mut self) -> Self {
        self.page_counter_space = true;
        self
    }

    pub fn with_latin_east_asia(mut self, enabled: bool) -> Self {
        self.latin_east_asia = enabled;
        self
    }

    pub fn with_word_space_justification(mut self, enabled: bool) -> Self {
        self.word_spaces_only = enabled;
        self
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
            justify_grid: pitch < 0.0 && matches!(paragraph.alignment.as_str(), "both" | "justify"),
            auto_latin: paragraph.east_asian_rules.auto_space_de != Some(false),
            auto_digits: paragraph.east_asian_rules.auto_space_dn != Some(false),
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
    /// A complete left-aligned line has a right edge even though Word
    /// does not distribute any unused space over the line.
    Left {
        right: f64,
    },
    Tab {
        stop: f64,
        centered: bool,
    },
    /// Align a field at a glyph origin, or at its end if `at` is its length.
    CellDecimal {
        stop: f64,
        at: usize,
    },
    /// Offset measured on the final field of a tabbed line. Earlier
    /// fields retain their own stops and share this translation.
    Offset {
        dots: f64,
    },
    Justified {
        right: f64,
        /// The table wrapper expands word spaces only. A soft wrap in
        /// a cell can still need inter-character expansion at print time.
        fill_cell: bool,
        /// A Windows soft wrap with w:wordWrap disabled also spreads
        /// the characters of an unbroken Western word.
        fill_characters: bool,
    },
    TerminalStop {
        right: f64,
        /// Whether a half-cell blank may be taken from the stop.
        compress: bool,
        /// Older alternative kinsoku gives up the closing bracket's
        /// trailing half cell before it touches the inner blanks.
        bracket_first: bool,
        legacy: bool,
        /// Older formatters spread whole dots from the right on the
        /// last line. A soft wrap still uses justified design advances.
        soft_wrap: bool,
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
            column_dots: 0.0,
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
        self.column_dots = dots(position_units(x_px));
        self.indent_px = indent_px;
        self
    }

    /// A cell uses the same paragraph offsets as a text column. Its
    /// origin is assembled from individually stored table measurements,
    /// while layout and hit testing still use the unrounded cell box.
    pub fn in_cell(mut self, x_px: f64, offset_px: f64, offset_units: f64) -> Self {
        self.column_px = x_px;
        self.column_dots = dots(position_units(x_px - offset_px) + offset_units);
        self.indent_px = 0.0;
        self
    }

    /// Project both edges through the cell's printer origin. A narrow
    /// clip must start on the same dot as the text at a zero inset.
    pub fn cell_clip(self, left_px: f64, width_px: f64) -> (f64, f64) {
        let left = self.x.px(self.column_dot(left_px), false);
        let right = self.x.px(self.column_dot(left_px + width_px), false);
        (left, (right - left).max(0.0))
    }

    fn column_dot(self, x_px: f64) -> f64 {
        self.column_dots
            + dots(
                position_units(self.indent_px)
                    + position_units(x_px - self.column_px - self.indent_px),
            )
    }

    /// Print a one-cell EQ overstrike in source order. Prefix and argument
    /// lengths share a rounding origin. Between the two glyphs Word backs
    /// up by a device distance converted back to 1/4096 pt. Rounding the
    /// two moves separately matters when an argument is half a dot wide.
    ///
    /// Return [text, enclosure] and the origin for the following text.
    pub fn enclosure_origins(
        self,
        line_start_px: f64,
        prefix_px: f64,
        next_px: f64,
        sizes_pt: [f32; 2],
        text_first: bool,
    ) -> ([f64; 2], Self) {
        let prefix = position_units(prefix_px);
        let start = self.column_dot(line_start_px) + dots(prefix);
        let width = sizes_pt.map(|pt| (f64::from(pt) * UNITS_PER_PT).round());
        let advances = width.map(|u| dots(prefix + u) - dots(prefix));
        let first = usize::from(!text_first);
        let second = 1 - first;
        let span = advances[0].max(advances[1]);
        let inset = advances.map(|v| ((span - v) * 0.5).floor());
        let back = inset[second] - advances[first] - inset[first];
        let from_dots = |v: f64| (v * 3. * UNITS_PER_PT / 25.).round();
        let second_offset = dots(from_dots(inset[first]) + width[first] + from_dots(back));
        let mut x = [0.; 2];
        x[first] = self.x.px(start + inset[first], false);
        x[second] = self.x.px(start + second_offset, false);
        let after = Self {
            column_px: next_px,
            column_dots: start + dots(width[0].max(width[1])),
            indent_px: 0.,
            ..self
        };
        (x, after)
    }

    /// Microsoft Print to PDF reference paper for a single portrait page.
    pub fn for_pdf(self) -> Self {
        self.for_pdf_on(PrintSheet::default())
    }

    /// Select paper for the physical sheet while keeping the logical
    /// page's own frame, as in Word's page metafiles.
    pub fn for_pdf_on(mut self, sheet: PrintSheet) -> Self {
        let twips = |axis: Axis| (axis.points_per_dot * axis.dots * 20.0).round() as i32;
        let (dx, dy, mm_x, mm_y) = sheet.device(twips(self.x), twips(self.y));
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
        self.y
            .px(Self::line_dot::<false>(line) + dots(units(shift_px)), true)
    }

    /// The aligned runs share a device anchor. Add the hinted offset
    /// before projecting back to page coordinates, even for vector PDF.
    pub fn aligned_baselines(self, line: PrintLine) -> impl Fn(i32) -> f64 {
        let dot = Self::line_dot::<true>(line);
        move |offset| self.y.px(dot + f64::from(offset), true)
    }

    fn line_dot<const ALIGNED: bool>(line: PrintLine) -> f64 {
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
        // The printer advances to a paragraph and then applies its
        // visible before-space. Rounding their sum can shift the minimum
        // baseline either way by one dot, even on an automatic line.
        let origin = dots(top - before);
        let first_dot = origin + dots(before);
        let local_bottom = origin + dots(span + after);
        let bottom = local_bottom.min(dots(top - before + span + after));
        let height = (height_px - minimum_extra_px) * DOTS_PER_PX;
        let ascent = ascent_px * DOTS_PER_PX;
        let descent = descent_px * DOTS_PER_PX;
        let leading = (leading_px - minimum_extra_px) * DOTS_PER_PX;
        if exact {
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
            let required = first_dot + ascent;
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
            let descent = if ALIGNED {
                // If the two sides meet at a half-dot, the upper side
                // gets the odd dot. Compute twice the lower extent so
                // the two terms cancel exactly at a centered anchor.
                let below_twice = if overflow > 0.0 {
                    height.round() + (descent - ascent)
                } else {
                    2.0 * below
                };
                ((below_twice - 1.0) * 0.5).ceil()
            } else {
                (below - overflow / 2.0).round()
            };
            if after > 0.0 {
                // After-spacing belongs to the final line. It can
                // absorb a dot of overflow without moving its ascent.
                (local_bottom - dots(after) - descent)
                    .max(first_dot + (ascent + leading).round())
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
                .max(first_dot + ascent.round())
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
        }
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
        if let Some(scale) = self.x.pdf_scale {
            let ch = match character {
                "." => b'.',
                "-" | "·" => b'-',
                "_" => b'_',
                _ => return None,
            };
            // A leader's printer pitch has already been rounded. PDF
            // character spacing uses the original face in 1000 em units.
            let width = match crate::line_metrics::windows_leader_units(descriptor, character) {
                Some((units, _)) => (units * 1000.0 / 2048.0).round(),
                None => {
                    // The device can resolve a leader face even when the
                    // portable ASCII metrics do not cover it (e.g. Calibri).
                    let (_, family) = split_font_descriptor(descriptor)?;
                    let family = windows_metric_family(family.trim_matches(['\'', '"']));
                    let (bold, italic) = font_descriptor_style(descriptor);
                    match self
                        .device_metrics
                        .and_then(|measure| {
                            measure(family, bold, italic, em as u32, char::from(ch), None)
                        })
                        .and_then(|glyph| glyph.pdf_width)
                    {
                        Some(width) => f64::from(width),
                        None => (word_ascii_metrics(descriptor)?.advance_px(ch)? / em_px * 1000.0)
                            .round(),
                    }
                }
            };
            let repeated = [Advance {
                em: em as f32,
                horizontal: 1.0,
                design: 0.0,
                device: 0.0,
                script_gap: 0.0,
                pdf_width: width,
                gap: 0.0,
                leading_dots: 0.0,
                gap_before_next: false,
                blank_sides: [0; 2],
                mixed_blank: MixedBlank::None,
                shared_blank: false,
                plain_symbol: false,
                symbol_stretch: 0,
                word_space: false,
                balanced_sequence: false,
                kerned_space: false,
                ideographic_space: false,
                script_boundary: false,
                proportional_cjk: false,
                legacy_kern: 0,
                auto_space: false,
                starts_run: false,
                starts_field: false,
            }; 32];
            for chunk in result.chunks_mut(repeated.len()) {
                let x = (self.x.px(chunk[0], false) * 0.75) as f32;
                pdf_origins(&repeated[..chunk.len()], chunk, x, scale);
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
        // A justified Japanese line can start with a single Latin letter.
        // Its first gap is already included in the offset of the next glyph.
        let proportional_body = matches!(alignment, PrintAlignment::Justified { right,fill_cell:false,.. }
            if (start_px+width_px-right).abs()<0.002)
            && !first.spacing.legacy
            && first.spacing.grid_px == 0.0
            && (!first.text.is_ascii() || glyphs.peek().is_some_and(|g| !g.text.is_ascii()));
        let mut glyphs = std::iter::once(first).chain(glyphs).peekable();
        let mut em_px = 0.0;
        let mut fixed = false;
        let mut ascii = None;
        let mut extra = [0.0; 3];
        let mut bold = false;
        let mut synthetic_proportional = false;
        let mut advances = Vec::with_capacity(glyphs.size_hint().0);
        let mut corrections = 0.0;
        let mut pending_kern = 0.0_f64;
        let mut changed = 0;
        let mut wide_space = false;
        let mut latin_symbol = false;
        let mut math_symbol = false;
        let mut after_dash = None;
        let mut previous_script = None;
        let mut after_voicing_mark = false;
        let mut symbol_shaping = false;
        let mut device_face = None;
        let mut fitted_latin = matches!(alignment, PrintAlignment::Justified { .. });
        let mut content_end = 0.0;
        let mut trailing_kern = 0.0;
        let mut last_mark = None;
        let mut visible_len = 0;
        let mut changed_space = false;
        let mut narrowed_space = false;
        let mut ends_with_automatic_hyphen = false;
        let mut fixed_cells = true;
        let mut proportional_line = proportional_body
            || matches!(
                alignment,
                PrintAlignment::Justified {
                    fill_cell: true,
                    ..
                }
            ) && !first.spacing.legacy;
        let mut balanced_numbers = first.spacing.balanced && first.spacing.auto_digits;
        let mut has_number = false;
        let mut mixed_cells = matches!(
            alignment,
            PrintAlignment::Justified { .. } | PrintAlignment::TerminalStop { .. }
        ) && (!first.spacing.balanced || balanced_numbers)
            && !first.spacing.word_spaces_only;
        let mut full_cell = None;
        let mut space_average = None;
        let mut previous_text = None;
        while let Some(glyph) = glyphs.next() {
            // A combining voicing mark in a Microsoft Japanese face selects
            // one glyph, with the same device advance as the NFC spelling.
            // The painter still receives the original cluster.
            let composed = composed_kana(glyph.text, glyph.descriptor);
            let text = composed.unwrap_or(glyph.text);
            // All trailing blanks count toward printer spacing, including
            // fixed-pitch and ideographic spaces that never stretch like
            // a Western word space during justification.
            let visible = !matches!(text, " " | "　" | "\u{2002}" | "\u{2003}");
            if visible {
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
                synthetic_proportional = false;
                device_face = self.device_metrics.and_then(|measure| {
                    if matches!(ascii, Some(WordAsciiMetrics::Fixed(_))) {
                        return None;
                    }
                    let (_, family) = split_font_descriptor(descriptor)?;
                    let family = windows_metric_family(family.trim_matches(['\'', '"']));
                    // Century and Yu Mincho synthesize bold and italic
                    // from the regular program. Hint the base outline
                    // before adding the extra bold device dot.
                    let (bold, italic) = if family == "Century"
                        || matches!(
                            ascii,
                            Some(
                                WordAsciiMetrics::YuMincho(..) | WordAsciiMetrics::YuMinchoBold(..)
                            )
                        ) {
                        (false, false)
                    } else {
                        font_descriptor_style(descriptor)
                    };
                    // The proportional MS faces have regular outlines only.
                    // Measure the outline before applying printer bolding.
                    synthetic_proportional = bold
                        && matches!(
                            family,
                            "ＭＳ Ｐゴシック"
                                | "ＭＳＰゴシック"
                                | "MS PGothic"
                                | "ＭＳ Ｐ明朝"
                                | "ＭＳＰ明朝"
                                | "MS PMincho"
                        );
                    Some((measure, family, bold && !synthetic_proportional, italic))
                });
                previous_script = None;
                if fixed {
                    extra = word_windows_cjk_extra_advances_px(descriptor);
                    bold = word_windows_cjk_synthetic_bold_extra_advance_px(descriptor) > 0.0;
                }
            }
            let em = em_px * DOTS_PER_PX;
            let next = glyphs.peek().map_or(width_px, |g| g.offset_px);
            // These blanks are painted with the space glyph. Keep the original
            // text for line breaking and for trailing-space visibility above.
            let text = if matches!(text, "\u{a0}" | "\u{2002}" | "\u{2003}")
                && matches!(ascii, Some(WordAsciiMetrics::Fixed(_)))
            {
                " "
            } else {
                text
            };
            let half_symbol = fixed && matches!(text, "¢" | "£" | "¬");
            let cell = if text.is_ascii() {
                None
            } else if half_symbol {
                Some(0.5)
            } else if fixed
                && text.len() == 3
                && (matches!(text, "‖" | "\u{2001}")
                    || text.starts_with(
                        |c: char| matches!(c,'\u{2160}'..='\u{217f}'|'\u{2474}'..='\u{24b5}'),
                    ))
            {
                // In addition to CP932, the Windows printer uses full cells
                // for Roman numerals, parenthesized numbers and letters,
                // and numbers with a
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
            let fallback_math = symbol
                && !spacing.east_asian_hint
                && crate::line_metrics::word_circled_number_advance_px(
                    text,
                    glyph.descriptor,
                    crate::line_metrics::WordLayoutPlatform::Windows,
                )
                .is_some();
            let courier_symbol = if symbol && !spacing.east_asian_hint && !fallback_math {
                crate::line_metrics::word_windows_courier_symbol_advance_px(text, glyph.descriptor)
            } else {
                None
            };
            let mut substituted_family = None;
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
                    // A text record or colour change starts a new PDF
                    // matrix but does not change a kern pair's design width.
                    .filter(|g| {
                        kerned && g.descriptor == glyph.descriptor && g.spacing.pair_kerning
                    })
                    .and_then(|g| g.text.chars().next());
                if fallback_math {
                    measure("Cambria Math", false, false, em.round() as u32, ch, None)
                } else if courier_symbol.is_some() {
                    measure("Courier New", bold, italic, em.round() as u32, ch, None)
                } else {
                    measure(family, bold, italic, em.round() as u32, ch, pair).or_else(|| {
                        // A missing U+3000 in a subset must not disable device
                        // positioning for the entire run, including its digits.
                        if ch == '　' {
                            let width_em =
                                crate::line_metrics::windows_ideographic_space_em(family)?;
                            return Some(DeviceGlyph {
                                pdf_width: None,
                                width_em,
                                advance_dots: (em.round() * width_em).round(),
                                kerning_em: 0.0,
                                has_latin_positioning: true,
                            });
                        }
                        // The fallback in the descriptor is the face that
                        // supplied the Latin outline. Its hinted advance,
                        // pair adjustment and PDF width must agree.
                        // Word uses the Arial fallback of Arial Unicode MS for
                        // non-ASCII symbols such as × and ÷ as well.
                        if fixed || !ch.is_ascii() && family != "Arial Unicode MS" {
                            return None;
                        }
                        let substitute = glyph
                            .descriptor
                            .split(',')
                            .nth(1)?
                            .trim()
                            .trim_matches(['\'', '"']);
                        let metrics =
                            measure(substitute, bold, italic, em.round() as u32, ch, pair)?;
                        substituted_family = Some((family, substitute));
                        Some(metrics)
                    })
                }
            });
            // A symbol from a legacy face or a fallback math glyph
            // doesn't itemize surrounding Japanese text by script.
            let plain_symbol =
                symbol && (fallback_math || native.is_some_and(|m| !m.has_latin_positioning));
            symbol_shaping |= kerned
                && (symbol && !plain_symbol
                    || device_face.is_some_and(|(_, family, _, _)| family == "Meiryo UI"));
            // Halfwidth kana and their punctuation use the same Japanese
            // proportional face. Keep the glyph's measured width and
            // the single grid interval even for Common-script marks.
            let proportional_cjk = !fixed
                && (full || cell == Some(0.5) && !text.is_ascii())
                && native.is_some()
                && crate::line_metrics::is_proportional_japanese_face(glyph.descriptor);
            proportional_line = proportional_line
                && (visible || text == " ")
                && spacing.tracking_px == 0.0
                && (proportional_cjk
                    || !fixed
                        && text.is_ascii()
                        && native.is_some()
                        && (proportional_body
                            || crate::line_metrics::is_proportional_japanese_face(
                                glyph.descriptor,
                            )));
            // In proportional text the line offset can already include
            // the gap on either side of a Latin run. Keep the outline
            // separate from this gap for expansion and PDF font widths.
            let cell_auto = proportional_line
                && !spacing.omit_auto_after
                && glyphs.peek().is_some_and(|next| {
                    text.is_ascii() != next.text.is_ascii()
                        && matches!(
                            crate::line_wrap::east_asian_justification_gap(text, next.text),
                            Some(crate::line_wrap::EastAsianJustificationGap::AutoSpace { .. })
                        )
                });
            let double_grid = full
                && text.starts_with(|c| c > '\u{ff}')
                && (!symbol || spacing.east_asian_hint)
                && !(proportional_cjk
                    && crate::line_metrics::windows_proportional_single_interval(text));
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
                    spacing.east_asian_hint,
                ) {
                2.0
            } else {
                grid_cells
            };
            // Keep the decimal or grouping separator inside a numeric
            // run. Only its outer edges receive inter-script spacing.
            let digit = |s: &str| matches!(s.as_bytes(), [b'0'..=b'9']);
            // A single-byte bracket keeps the Western face's advance.
            // The gap next to a Japanese cell is fitted independently.
            let bracket = matches!(text, "(" | ")" | "[" | "]");
            let numeric_separator = matches!(text, "," | ".")
                && previous_text.is_some_and(digit)
                && glyphs.peek().is_some_and(|g| digit(g.text));
            let consecutive_space = spacing.balanced
                && text == " "
                && (previous_text == Some(" ") || glyphs.peek().is_some_and(|g| g.text == " "));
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
            // Office may supply the document's Aptos font without installing
            // it in the system collection. A PDF subset may also keep
            // the outlines but omit the original positioning tables.
            // Keep the subset's hinted widths on runs without kerning.
            // Separate the nominal glyph width from a pair adjustment
            // already included in the host measurement.
            let embedded_width = match (device_face, text.as_bytes()) {
                (Some((_, family, bold, italic)), [ch @ b' '..=b'~'])
                    if !spacing.substituted_ascii
                        && (substituted_family.is_some()
                            || kerned && native.is_some_and(|m| !m.has_latin_positioning)) =>
                {
                    crate::line_metrics::aptos_ascii_metrics(family, em_px, bold, italic)
                        .and_then(|metrics| metrics.advance_px(*ch))
                }
                _ => None,
            };
            let embedded_pair = embedded_width.is_some()
                && kerned
                && text != " "
                && glyphs.peek().is_some_and(|next| {
                    next.text
                        .as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_graphic)
                        && next.descriptor == glyph.descriptor
                        && next.spacing.pair_kerning
                });
            // With a private subset the printer still owns the outline.
            // Realize the recovered pair on the same 600 dpi grid as the
            // PDF. Only a substitute lacks the original device metrics.
            if embedded_pair
                && substituted_family.is_some()
                && self.x.pdf_scale.is_none()
                && matches!(
                    alignment,
                    PrintAlignment::Start | PrintAlignment::Left { .. }
                )
                && tracking_px == 0.0
                && grid_px == 0.0
            {
                return None;
            }
            // A balanced space next to a Japanese glyph can already
            // include its pair adjustment in the layout interval. In
            // that case measuring the ordinary space/A pair again would
            // subtract it a second time. Preserve the word-space glyph
            // for PDF and realize the wider interval as device padding.
            let balanced_latin_cell = if spacing.page_counter_space {
                // Keep the ordinary space glyph and realize the rest of the
                // cell as a separate device gap, even between Latin glyphs.
                Some(actual)
            } else if text == " "
                && spacing.latin_east_asia
                && tracking_cells == 2.0
                && !consecutive_space
                && !fixed
            {
                crate::line_metrics::word_windows_average_character_width_px(glyph.descriptor)
                    .filter(|cell| {
                        (actual - cell).abs() < 0.02
                            || native.is_some_and(|m| {
                                m.kerning_em != 0.0
                                    && (actual - em_px * (0.5 + m.kerning_em)).abs() < 0.02
                            })
                    })
            } else {
                None
            };
            // A document font can have different advances or omit the pair
            // table present in the installed face. Only apply a system
            // kerning pair to host-measured text if the measured width
            // agrees, allowing the same subpixel rounding as below.
            // Cambria wraps at its isolated scalar widths. Word uses the
            // system face's pair table when printing those same glyphs,
            // even if the layout didn't include the pair adjustment.
            let use_printer_pairs = native.is_some_and(|m| m.kerning_em != 0.0)
                && substituted_family.is_none()
                && device_face
                    .is_some_and(|(_, family, _, _)| family.eq_ignore_ascii_case("Cambria"));
            let native = native.map(|mut metrics| {
                if let Some(width) = embedded_width {
                    metrics.width_em = width / em_px;
                    metrics.kerning_em = if embedded_pair {
                        (actual - width) / em_px
                    } else {
                        0.0
                    };
                    metrics.advance_dots = (metrics.width_em * em.round()).round();
                    metrics.pdf_width = None;
                    metrics.has_latin_positioning = true;
                } else if balanced_latin_cell.is_some()
                    || ((ascii.is_none() && !use_printer_pairs || text == " " && spacing.latin_east_asia
                        && matches!(alignment, PrintAlignment::Start))
                    && text.is_ascii()
                    && metrics.kerning_em != 0.0
                    && (actual - (metrics.width_em + metrics.kerning_em) * em_px).abs() > 0.02)
                    // Century's legacy kern table is inactive when Word
                    // shapes the untracked run with OpenType features.
                    || (spacing.script_runs && matches!(ascii, Some(WordAsciiMetrics::Century(..)))
                        && (actual - metrics.width_em * em_px).abs() <= 0.02)
                    // A mixed line can already contain a blank expanded to
                    // the non-legacy limit (half its nominal width added).
                    // Applying a negative pair here would shrink the base
                    // used to redistribute space to the CJK characters.
                    || (text == " " && !spacing.legacy && mixed_cells && !spacing.balanced
                        && metrics.kerning_em < 0.0
                        && (actual - 1.5 * metrics.width_em * em_px).abs() <= 0.02)
                {
                    metrics.kerning_em = 0.0;
                }
                metrics
            });
            let kern_px = native.map_or(0.0, |m| m.kerning_em * em_px);
            let space = text == " " && !fixed && native.is_some();
            let western_cell = mixed_cells
                && text.len() == 1
                && (text.as_bytes()[0].is_ascii_alphanumeric() || text == "%");
            if mixed_cells {
                let digit = digit(text);
                has_number |= digit;
                // Word keeps the proportional advances of a Yu Mincho
                // label (A, %, etc.) even when half-width grids balance.
                if balanced_numbers
                    && fixed
                    && !digit
                    && western_cell
                    && !spacing.legacy
                    && matches!(ascii, Some(WordAsciiMetrics::YuMincho(..)))
                {
                    balanced_numbers = false;
                }
                mixed_cells = spacing.tracking_px == 0.0
                    && grid_px == 0.0
                    && if balanced_numbers {
                        !bold && (fixed && full || digit)
                    } else if fixed {
                        // A Japanese face can also supply Western advances
                        // (e.g. Yu Mincho digits are 1110/2048 em). Include
                        // these runs in the same spacing pass as the full cells.
                        !bold && (full || !spacing.legacy && western_cell && ascii.is_some())
                    } else {
                        space
                            || native.is_some()
                                && (western_cell || symbol || bracket || numeric_separator)
                    };
                if mixed_cells {
                    mixed_cells = *full_cell.get_or_insert(units(em_px)) == units(em_px);
                    if balanced_numbers {
                        space_average = Some(units(em_px) * 0.5);
                    } else if !fixed
                        && (!symbol
                            || !spacing.legacy
                                && !crate::font_resolver::document_opentype_features_enabled())
                        && (glyph.starts_run || space_average.is_none())
                    {
                        // Keep the document face's average when it provided
                        // the outline. For a genuine fallback, replace the
                        // authored spelling, which can differ in case.
                        let descriptor = substituted_family
                            .filter(|_| embedded_width.is_none())
                            .and_then(|(_, substitute)| {
                                let (_, requested) = split_font_descriptor(glyph.descriptor)?;
                                Some(glyph.descriptor.replacen(requested, substitute, 1))
                            });
                        let average = crate::line_metrics::word_windows_legacy_justification_average_width_px(
                            descriptor.as_deref().unwrap_or(glyph.descriptor),
                        ).map(units);
                        mixed_cells = average.is_some()
                            && (space_average.is_none() || space_average == average);
                        space_average = average;
                    }
                }
            }
            // On a balanced Latin line Word measures the blank at the
            // wrap in the font's average cell. It participates in the
            // final printer rounding, outside the justified word gaps.
            let final_blank = space && spacing.balanced && fitted_latin && glyphs.peek().is_none();
            let balanced_sequence = space && (consecutive_space || final_blank);
            // A fixed East Asian face can lack a fixed ASCII metric.
            // A widened space on a balanced line still starts at half a
            // cell. Recover that width before assigning justification.
            let fixed_blank = text == " "
                && fixed
                && !bold
                && spacing.legacy
                && spacing.balanced
                && !matches!(ascii, Some(WordAsciiMetrics::Fixed(_)))
                && matches!(alignment, PrintAlignment::Justified { .. })
                && actual > em_px * 0.5;
            let balanced_blank = fixed_blank
                || spacing.page_counter_space
                || space
                    && spacing.balanced
                    && (balanced_sequence
                        || balanced_latin_cell.is_some()
                        || (actual - em_px * 0.5).abs() < 1e-5
                        || !fitted_latin
                            && matches!(alignment, PrintAlignment::Justified { .. })
                            && actual > em_px * 0.5);
            fitted_latin &= !fixed && native.is_some();
            if visible {
                content_end = next;
                ends_with_automatic_hyphen = spacing.automatic_hyphen;
                // The layout measure ends before kerning with a
                // trailing space. The printer still kerns the pair.
                trailing_kern = if glyphs.peek().is_some_and(|next| next.text == " ") {
                    kern_px
                } else {
                    0.0
                };
                last_mark = (!spacing.automatic_hyphen
                    && text.len() == 1
                    && text.as_bytes()[0].is_ascii_punctuation()
                    || matches!(text, "’" | "”"))
                .then_some(glyph.offset_px);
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
                            ('\u{3300}'..='\u{33ff}').contains(&ch)
                                || matches!(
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
                    || (space && (fitted_latin || mixed_cells))
                    || balanced_blank
                    // The paragraph wrapper distributed spare space between
                    // proportional kana and kanji. Keep the true outline width
                    // for the PDF and recompute that space at print precision.
                    || (proportional_body && proportional_line && proportional_cjk
                         && (0.0..=em_px*0.5).contains(&difference))
                    || ((before_cjk || cell_auto)
                        && (0.0..=em_px * 0.5).contains(&difference))
                    || (mixed_cells && before_cjk && (spacing.auto_latin || spacing.auto_digits) && difference > 0.0)
                    || (mixed_cells && (symbol || bracket) && difference > 0.0)
            });
            let mut bold_cell = None;
            let (advance, correction) = match text.as_bytes() {
                [b' '] if fixed_blank => (em_px * 0.5, 0.),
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
                            // A Western scientific expression can contain
                            // Greek letters, a degree sign or a multiply
                            // sign. Keep the measured advance when the
                            // selected face supplies that single glyph.
                            || (scalar.is_some()
                                && (matches!(c.script(), Script::Greek | Script::Cyrillic)
                                    || ('\u{a0}'..='\u{ff}').contains(&c)))
                            || ((native.is_some() || (actual - em_px).abs() <= 0.02)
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
                    // The fallback renderer can truncate the font size
                    // to hundredths of a pixel. A full CJK cell still has
                    // width 1000 in the PDF font program.
                    let width = if native.is_none() && full && (actual - em_px).abs() <= 0.02 {
                        em_px
                    } else {
                        scalar.unwrap_or(actual)
                    };
                    (width, 0.0)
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
            let mut horizontal = 1.0;
            let mut design_advance = advance;
            let mut design_correction = correction;
            if spacing.scale_percent != 0 {
                if !fixed || bold {
                    return None;
                }
                let factor =
                    crate::line_metrics::fixed_cell_scale(f64::from(spacing.scale_percent));
                horizontal = fixed_face_scale(em.round(), spacing.scale_percent)?;
                design_advance *= factor;
                design_correction *= factor;
            }
            let mut delta = actual - design_advance - design_correction - kern_px;
            if spacing.scale_percent != 0 && (delta - em_px * 0.25).abs() < 1e-5 {
                // The inter-script space belongs to the preceding cell.
                delta *= crate::line_metrics::fixed_cell_scale(f64::from(spacing.scale_percent));
            }
            let simulated = text.is_ascii()
                && matches!(
                    ascii,
                    Some(WordAsciiMetrics::CenturyBold(..) | WordAsciiMetrics::YuMinchoBold(..))
                );
            // The host supplies the regular outline before Word
            // adds the synthetic design unit. Compare that outline with
            // the same tolerance used for other native scalar metrics.
            if (delta + terminal_tracking).abs() < 1e-5
                || simulated && (delta + em_px / 2048.0).abs() <= 0.02
            {
                delta = 0.0;
            }
            if space
                && !balanced_blank
                && fitted_latin
                && delta.abs() > 0.02
                && (delta + kern_px).abs() > 0.02
            {
                changed_space = true;
                narrowed_space |= delta < 0.0;
            }
            // Retain the font's own U+0020 advance in the PDF. Word adds
            // the difference to the half-em cell as a separate device gap.
            let blank_padding = if balanced_blank {
                let cell = if let Some(cell) = balanced_latin_cell {
                    cell
                } else if final_blank || balanced_sequence && spacing.latin_east_asia {
                    crate::line_metrics::word_windows_average_character_width_px(glyph.descriptor)
                        .unwrap_or(em_px * 0.5)
                } else {
                    em_px * 0.5
                };
                (cell - advance) * DOTS_PER_PX
            } else {
                0.0
            };
            let script_gap = if balanced_sequence && fitted_latin {
                // Justification fits the sequence only after ordinary
                // spaces have reached their expansion limit.
                0.0
            } else if balanced_blank {
                delta * DOTS_PER_PX - blank_padding
            } else if cell_auto && delta > 0.02
                || !space
                    && glyphs.peek().is_some_and(|g| g.starts_run)
                    && delta > 1e-5
                    && (delta <= (em_px + spacing.grid_px.max(0.0)) * 0.5 + 1e-5
                        || mixed_cells && before_cjk && (spacing.auto_latin || spacing.auto_digits)
                        || fixed
                            && (mixed_cells
                                || matches!(alignment, PrintAlignment::Justified { .. })))
            {
                delta * DOTS_PER_PX
            } else {
                0.0
            };
            // Pair kerning takes half of the gridded cell. Preserve it
            // independently of the remainder of any justified blanks.
            // GDI may realize fixed cells slightly narrower than the
            // design pitch. The line then expands in layout even while
            // its design advances still need punctuation compression.
            let rounded_pitch = fixed
                && full
                && correction < 0.0
                && spacing.pair_kerning
                && matches!(alignment, PrintAlignment::Justified { .. });
            let half_error = delta + (em_px + grid_px) * 0.5;
            let half_cell_pair = fixed
                && full
                && spacing.pair_kerning
                && (half_error.abs() < 1e-5
                    || rounded_pitch
                        && half_error >= 0.0
                        && half_error <= -correction + em_px / 2048.0
                        && crate::line_wrap::punctuation_blank_after(text)
                        && glyphs
                            .peek()
                            .is_some_and(|g| crate::line_wrap::punctuation_blank_before(g.text)));
            // A closing mark and an opening mark at the same boundary
            // supply two independent half-cell blanks. The cut can exceed
            // half a cell even when a kern pair already used one side.
            let facing_blanks = full
                && fixed
                && delta < -1e-5
                && spacing.kern_after_mark(text)
                && glyphs
                    .peek()
                    .is_some_and(|g| crate::line_wrap::punctuation_blank_before(g.text));
            // A kerned pair already used one half-cell. Only the remaining
            // blank participates in the line's compression.
            let kerned_boundary = fixed
                && full
                && spacing.pair_kerning
                && delta < -(em_px + grid_px) * 0.5 - 1e-5
                && glyphs.peek().is_some_and(|g| g.spacing.pair_kerning);
            let squeezed_center = kerned_boundary
                && glyphs.peek().is_some_and(|g| {
                    let after = spacing.punctuation_quarters(text)[1];
                    let before = g.spacing.punctuation_quarters(g.text)[0];
                    (mixed_cells
                        || spacing.punctuation_language
                            == Some(crate::line_wrap::PunctuationLanguage::TraditionalChinese))
                        && matches!((after, before), (2, 1) | (1, 2))
                });
            let squeezed_pair = facing_blanks && kerned_boundary || squeezed_center;
            // Mixed Japanese text can expand a proportional word space
            // after fixed cells. Carry their pitch correction into the
            // expanded gap, retaining the face's PDF width for the blank.
            let gap = if space
                && !balanced_blank
                && !fitted_latin
                && (mixed_cells || matches!(alignment, PrintAlignment::Justified { .. }))
                && delta.abs() > 0.02
            {
                changed += 1;
                delta * DOTS_PER_PX
            } else if script_gap != 0.0
                || half_cell_pair
                // A sub-unit expansion can accumulate across full cells.
                // When the font's realized pitch rounded down, a positive
                // delta of this size can just recover that rounding. Keep
                // the line's correction for the punctuation gaps instead.
                || (actual - advance).abs() <= em_px / 2048.0
                    && !(fixed
                        && full
                        && spacing.balanced
                        && spacing.grid_px == 0.0
                        && correction >= 0.0
                        && delta > 0.0
                        && matches!(alignment, PrintAlignment::Justified { .. })
                        && glyphs.peek().is_some())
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
                    || mixed_cells && balanced_numbers && delta > 0.0
                    || matches!(alignment, PrintAlignment::Justified { .. })
                        && !spacing.legacy
                        && (text == " " || delta > 0.0
                            // The leading half of a compressed colon can land
                            // on the preceding Latin glyph, e.g. in "B：".
                            || mixed_cells && glyphs.peek().is_some_and(|g| crate::line_wrap::is_centred_mark(g.text))))
                && (delta.abs() <= em_px * 0.505
                    || (facing_blanks || squeezed_pair)
                        && -delta <= em_px + correction + grid_px + tracking_px + 1e-5
                    // A short, manually broken line may spread a full
                    // ideograph by more than half an em. Keep the measured
                    // expansion on a filled line so the printer still
                    // quantizes its anchor and cumulative advances.
                    || full && spacing.balanced && delta > 0.0
                        && matches!(alignment, PrintAlignment::Justified { right, .. }
                            if (start_px + width_px - right).abs() < 0.002)
                    // A half punctuation cell includes its grid spacing
                    // and all tracking intervals, including on the last
                    // line of a justified table cell.
                    || full && delta < 0.0
                        && (-delta <= (em_px + correction + grid_px + tracking_px) * 0.5 + 1e-5
                            // The field can include the difference between the
                            // printer's average pitch and the nominal pitch
                            // in the cut at a single punctuation mark.
                            || correction > 0.0
                                && matches!(alignment, PrintAlignment::Justified { .. })
                                && crate::line_wrap::punctuation_blank_after(text)
                                && -delta <= (em_px + grid_px + tracking_px) * 0.5
                                    + (width_px / em_px).ceil() * correction + 1e-5)
                    || text == "　" && !spacing.balanced && delta < 0.0)
            {
                changed += 1;
                delta * DOTS_PER_PX
            } else {
                return None;
            };
            corrections += correction * DOTS_PER_PX;
            let pair_kern = if squeezed_pair {
                -(em_px + grid_px) * 0.5 * DOTS_PER_PX
            } else {
                0.0
            };
            let gap = gap - pair_kern;
            let kana_kern = if squeezed_pair || half_cell_pair {
                // Split the printed pitch. A balanced grid rounds each
                // half of an odd grid adjustment before forming the cell.
                // Using the layout pitch here loses half-cell recognition.
                -(em_px + design_grid_px) * 0.5 * DOTS_PER_PX
            } else if gap == 0.0
                && fixed
                && spacing.script_runs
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
                && !spacing.kern_after_mark(text)
                && glyphs
                    .peek()
                    .is_some_and(|g| crate::line_wrap::punctuation_blank_before(g.text));
            let leading_kern = std::mem::replace(
                &mut pending_kern,
                if gap_before_next { kana_kern } else { 0.0 },
            );
            let kana_kern = leading_kern + if gap_before_next { 0.0 } else { kana_kern };
            let tracking = units(spacing.tracking_px) / UNITS_PER_PX;
            // As for the fixed MS families, simulated bold adds one unit
            // in the 256-unit design and one dot to the hinted advance.
            // Neither increment changes the embedded PDF glyph width.
            let weight = synthetic_proportional && native.is_some() && substituted_family.is_none();
            if weight {
                design_advance += em_px / 256.0;
            }
            let design = ((design_advance + tracking * tracking_cells + design_grid_px + kern_px)
                * DOTS_PER_PX
                + blank_padding
                + script_gap
                + kana_kern)
                * DESIGN_SCALE;
            // Quantize the font advance and the run's tracking independently.
            let unit = (advance / em_px * em.round() * 16.0).round() / 16.0;
            // The synthesized outline advances to the next device dot,
            // but PDF uses the unmodified font program's advance.
            let hinted_pair = kerned
                && text.is_ascii()
                && native.is_some_and(|m| {
                    spacing.substituted_ascii
                        || !m.has_latin_positioning
                        || !crate::font_resolver::document_opentype_features_enabled()
                });
            let ink = if spacing.scale_percent != 0 {
                // ASCII uses the scaled average width directly. Rounding
                // half the full cell loses a dot on odd-height faces.
                if text.is_ascii() || cell == Some(0.5) {
                    ((em.round() * 0.5).round() * horizontal).round()
                } else {
                    (em.round() * horizontal * (advance / em_px)).round()
                }
            } else if simulated {
                native.map_or_else(
                    || ((advance / em_px - 1.0 / 2048.0) * em.round()).round(),
                    |m| m.advance_dots,
                ) + 1.0
            } else if let Some(width) = bold_cell {
                (em.round() * width).round() + 1.0
            } else {
                native
                    .and_then(|metrics| {
                        // Keep the host's own measurement for embedded fonts,
                        // substitutes, adjusted pairs and nonstandard spacing.
                        // The kerned path rounds a *combined* outline
                        // advance even where the pair adjustment is zero.
                        ((metrics.width_em - advance / em_px).abs() < 1.0 / 4096.0).then(|| {
                            if hinted_pair {
                                // Without OpenType positioning Word hints
                                // the unkerned letter and rounds the pair
                                // adjustment at the unrounded point size.
                                metrics.advance_dots + (metrics.kerning_em * em).round()
                            } else if kerned || (!fixed && spacing.script_runs) {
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
            let ink =
                ink + f64::from(u8::from(weight)) + (grid_pitch * DOTS_PER_PX).trunc() * grid_cells;
            let legacy_kern = if mixed_cells && kerned && spacing.legacy && !hinted_pair {
                native.map_or(0, |m| {
                    ((m.width_em * em.round()).round() + (m.kerning_em * em.round()).round() - ink)
                        as i8
                })
            } else {
                0
            };
            // Device tracking rounds the authored twips directly. The
            // design value for e.g. 18 twips is just below 7.5 dots
            // after rounding to 1/4096 pt, but the printer advances 8.
            let twips = spacing.tracking_px * 15.0;
            let device_tracking = if (twips.round() - twips).abs() < 1e-5 {
                (twips.round() * 5.0 / 12.0).round()
            } else {
                (spacing.tracking_px * DOTS_PER_PX).round()
            };
            let device = ink
                + device_tracking * tracking_cells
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
            let dash = (!spacing.automatic_hyphen
                && (text == "-" || !fixed && matches!(text, "–" | "—" | "‑")))
            .then_some(text);
            let width_em = if simulated {
                advance / em_px - 1.0 / 2048.0
            } else {
                bold_cell.unwrap_or(advance / em_px)
            };
            let pdf_width = native
                .filter(|m| (m.width_em - width_em).abs() < 1.0 / 4096.0)
                .and_then(|m| m.pdf_width)
                .map(f64::from)
                .unwrap_or_else(|| ((width_em * 64000.0).round() / 64.0).round());
            advances.push(Advance {
                em: em.round() as f32,
                horizontal: horizontal as f32,
                design,
                device,
                script_gap,
                pdf_width,
                gap,
                leading_dots: leading_kern.round(),
                gap_before_next,
                blank_sides: if rounded_pitch && gap == 0.0 {
                    if half_cell_pair && facing_blanks {
                        [0, 2]
                    } else if crate::line_wrap::punctuation_blank_after(text)
                        && !half_cell_pair
                        && glyphs.peek().is_some()
                    {
                        [2, 0]
                    } else {
                        [0; 2]
                    }
                } else if gap < 0.0 && fixed {
                    let trailing = spacing.punctuation_quarters(text)[1];
                    let leading = glyphs
                        .peek()
                        .map_or(0, |g| g.spacing.punctuation_quarters(g.text)[0]);
                    if squeezed_center {
                        // The half cell was already taken by pair kerning.
                        [u8::from(trailing == 1), u8::from(leading == 1)]
                    } else if trailing == 1 || leading == 1 || facing_blanks && !squeezed_pair {
                        [trailing, leading]
                    } else if gap_before_next || (facing_blanks && squeezed_pair) {
                        // Pair kerning already shortened the closing mark.
                        // Justification removes the opening mark's remaining
                        // leading space, even across a printer record boundary.
                        [0, 2]
                    } else {
                        [2, 0]
                    }
                } else {
                    [0; 2]
                },
                mixed_blank: if !mixed_cells || !fixed {
                    MixedBlank::None
                } else if crate::line_wrap::punctuation_blank_after(text) {
                    MixedBlank::Trailing
                } else if crate::line_wrap::is_centred_mark(text) {
                    MixedBlank::Centered
                } else {
                    MixedBlank::None
                },
                shared_blank: mixed_cells
                    && !squeezed_pair
                    && fixed
                    && spacing.pair_kerning
                    && gap < 0.0
                    && glyphs.peek().is_some_and(|g| {
                        g.spacing.pair_kerning
                            && crate::line_wrap::punctuation_pair_shares_blank(text, g.text)
                    }),
                // A bracket in a face without Latin GPOS still shares the
                // adjacent expansion with a Japanese cell, even if the run
                // requests pair kerning. Its legacy kern table cannot
                // create a separate OpenType positioning run.
                // Plain symbols stretch with the average of the face that
                // supplied the glyph, independent of the word-space face.
                // Courier New is monospaced, so its advance is its average.
                symbol_stretch: if symbol && !kerned && !spacing.legacy && !fallback_math {
                    courier_symbol
                        .or_else(|| {
                            crate::line_metrics::word_windows_average_character_width_px(
                                glyph.descriptor,
                            )
                        })
                        .map_or(0, |width| (units(width) / 32.0).round() as u32)
                } else {
                    0
                },
                plain_symbol: plain_symbol
                    || (!kerned && (symbol || bracket))
                    // When pair kerning is active the Latin run has its
                    // own positioned advances. Do not stretch its edges.
                    // Yu Mincho digits and Latin letters retain their proportional
                    // metrics on balanced grids. A punctuation boundary without
                    // automatic spacing (e.g. ～4) still shares justification.
                    || (!kerned
                        && mixed_cells
                        && !spacing.legacy
                        && western_cell
                        && (!spacing.balanced
                            || fixed && matches!(ascii, Some(WordAsciiMetrics::YuMincho(..)))))
                    || (bracket && native.is_some_and(|m| !m.has_latin_positioning)),
                word_space: text == " ",
                balanced_sequence,
                kerned_space: kerned && text == " ",
                ideographic_space: text == "　",
                script_boundary: script_change,
                proportional_cjk,
                legacy_kern,
                auto_space: mixed_cells
                    && !spacing.omit_auto_after
                    // Balanced digit runs can be flush with the adjacent
                    // ideographs. Only expand actual inter-script spaces.
                    // Legacy balancing restores automatic digit gaps before
                    // compressing the neighboring punctuation for print.
                    && (!balanced_numbers || spacing.legacy || delta > 1e-5)
                    && glyphs.peek().is_some_and(|next| {
                        let digit = text.as_bytes().first().is_some_and(u8::is_ascii_digit)
                            || next.text.as_bytes().first().is_some_and(u8::is_ascii_digit);
                        (if digit {
                            spacing.auto_digits
                        } else {
                            spacing.auto_latin
                        }) && matches!(
                            crate::line_wrap::east_asian_justification_gap(text, next.text),
                            Some(crate::line_wrap::EastAsianJustificationGap::AutoSpace { .. })
                        )
                    }),
                starts_field: spacing.starts_field,
                // Word gives ideographic spaces and half-cell Latin symbols
                // their own metafile records. The text matrix starts fresh
                // at each boundary without resetting grid drift.
                starts_run: glyph.starts_run
                    || composed.is_some()
                    || after_voicing_mark
                    || (spacing.script_runs && script_change)
                    || wide_space != (text == "　")
                    || latin_symbol != half_symbol
                    || math_symbol != fallback_math
                    || dash != after_dash,
            });
            // Times New Roman's tabular digits participate in the same
            // expansion as half-width MS Mincho digits. A change of
            // script slot alone does not interrupt a line of fixed cells.
            let half_digit = spacing.balanced
                && !spacing.auto_digits
                && text.as_bytes().first().is_some_and(u8::is_ascii_digit);
            fixed_cells &= balanced_blank
                || kana_kern == 0.0
                    && (fixed && full
                        || !first.spacing.legacy
                            && (fixed || half_digit)
                            && (text.len() == 1 || fixed && cell == Some(0.5))
                            && (advance * 2.0 - em_px).abs() < 1e-5);
            if text != " " {
                after_dash = dash;
            }
            after_voicing_mark = composed.is_some();
            wide_space = text == "　";
            latin_symbol = half_symbol;
            math_symbol = fallback_math;
        }
        let mut cell_end = None;
        let mut latin_edge = None;
        if let PrintAlignment::Justified {
            right,
            fill_characters,
            ..
        } = alignment
        {
            // A Western mark that hangs wholly outside a narrowed line
            // starts at the measure. Exclude it with the trailing blanks
            // when computing the word-space correction.
            let hanging =
                changed_space && last_mark.is_some_and(|x| (start_px + x - right).abs() < 0.002);
            // A line fitted by shrinking its spaces can gain a small
            // amount of width when the final kern pair is remeasured.
            // Word still fits the printed spaces against the column edge.
            let excess = start_px + content_end - right;
            // A proportional Japanese line can have native metrics for
            // every character, including the Latin text. Fit it first so
            // that a word space doesn't absorb the entire line excess.
            if proportional_line {
                let left = position_units(start_px + first.offset_px - self.column_px);
                let limit = position_units(right - self.column_px);
                cell_end = fit_proportional_line(
                    &mut advances,
                    left,
                    limit,
                    units(em_px + first.spacing.grid_px),
                );
            }
            if cell_end.is_none()
                && fitted_latin
                && (hanging
                    || excess.abs() < 0.002
                    || changed_space && (excess - trailing_kern).abs() < 0.002
                    // The wrapper may have shared the extra width with
                    // a trailing blank. Print up to the last visible glyph.
                    || changed_space && excess < 0.0
                        && start_px + width_px > right
                        && advances.len() - visible_len > 1
                        && advances[visible_len..].iter().all(|a| a.word_space)
                    // A generated hyphen can overrun the measure even
                    // when layout kept every space at its natural width.
                    // Word charges that overrun to the printed spaces.
                    || (narrowed_space || ends_with_automatic_hyphen) && excess > 0.0
                    || fill_characters)
            {
                // A last line that just fits by compressing its spaces
                // uses the same mechanism as an expanded soft wrap.
                // Trailing spaces retain their carets outside the measure.
                let end = visible_len.checked_sub(usize::from(hanging))?;
                let line = &mut advances[..end];
                // Leading spaces after a manual break retain their
                // nominal widths, including in a fully justified line.
                let first_word = line.iter().position(|a| !a.word_space)?;
                let spaces = line[first_word..].iter().filter(|a| a.word_space).count();
                if spaces > 0 || fill_characters && line.len() > 1 {
                    let start = position_units(start_px + first.offset_px - self.column_px);
                    let limit = position_units(right - self.column_px);
                    let natural: f64 = line.iter().map(|a| a.design).sum();
                    let extra = limit - start - (natural / DESIGN_UNIT).round();
                    fit_latin_gaps(&mut line[first_word..], spaces, extra)?;
                    let target = self.column_dots + dots(limit);
                    latin_edge = Some((end, target));
                }
            } else if cell_end.is_none() && changed_space && !mixed_cells {
                return None;
            }
        }
        let mixed_number_cell = !fixed_cells
            && matches!(
                alignment,
                PrintAlignment::Justified {
                    fill_cell: true,
                    ..
                }
            );
        let fit_number = mixed_cells
            && (balanced_numbers || mixed_number_cell)
            && has_number
            && advances.iter().any(|a| a.auto_space);
        // Trailing Western spaces retain their carets, but the measure
        // ends at the first of those carets.
        let mixed_end = if mixed_cells
            && !balanced_numbers
            && matches!(alignment, PrintAlignment::Justified { .. })
            && advances[visible_len..].iter().all(|a| a.word_space)
        {
            visible_len
        } else {
            advances.len()
        };
        let mut fit_mixed = |advances: &mut [Advance], right, end| {
            let cell = full_cell?;
            // A proportional symbol such as a black circle takes its
            // own advance and has no automatic space on either side.
            let average = space_average.unwrap_or(cell * 0.5);
            let left = position_units(start_px + first.offset_px - self.column_px);
            let limit = position_units(right - self.column_px);
            let edge = fit_mixed_cells(
                &mut advances[..mixed_end],
                left,
                limit,
                first.spacing,
                cell,
                average,
                end,
            )?;
            if mixed_end < advances.len() {
                latin_edge = Some((mixed_end, self.column_dots + dots(limit)));
            }
            Some(edge)
        };
        // Without punctuation compression a hanging comma still has
        // its full advance. Fit word spaces up to the mark's origin.
        let hanging_with_spaces = |line: &[Advance], overhang: f64| {
            !first.spacing.balanced
                && visible_len == line.len()
                // The soft wrap can consume a space's shrink allowance
                // and end several printer dots beyond the margin.
                && ((overhang - em_px).abs() * DOTS_PER_PX < 0.5
                    || overhang > em_px
                        && previous_text.is_some_and(|text| {
                                crate::line_wrap::is_hanging_comma_or_full_stop(text)
                                    || crate::line_wrap::punctuation_blank_after(text)
                            }))
                && line.iter().any(|a| a.word_space)
                && line.iter().all(|a| a.word_space || a.pdf_width == 1000.0)
        };
        let fitted_end = match alignment {
            PrintAlignment::Start
                if changed > 0
                    && first.spacing.legacy
                    && first.spacing.balanced
                    && previous_text
                        .is_some_and(crate::line_wrap::is_hanging_comma_or_full_stop) =>
            {
                fit_balanced_stop(&mut advances, width_px - first.offset_px)
            }
            PrintAlignment::Left { right }
                if fixed_cells && changed > 0 && (start_px + width_px - right).abs() < 0.002 =>
            {
                fit_inner_blanks(
                    &mut advances,
                    right - start_px - first.offset_px,
                    TerminalBlank::None,
                    first.spacing.legacy,
                )
            }
            PrintAlignment::TerminalStop {
                right,
                compress: false,
                soft_wrap: true,
                ..
            } if (mixed_cells || fixed_cells)
                && hanging_with_spaces(&advances, start_px + width_px - right) =>
            {
                fit_mixed(&mut advances, right, MixedEnd::Hanging)
            }
            PrintAlignment::TerminalStop {
                right,
                legacy,
                compress: false,
                soft_wrap,
                ..
            } => {
                let mixed_stop = soft_wrap
                    && !legacy
                    && mixed_cells
                    && has_number
                    && advances.iter().any(|a| a.auto_space);
                if mixed_stop {
                    fit_mixed(&mut advances, right, MixedEnd::UncompressedStop)
                } else {
                    let width = right - start_px - first.offset_px;
                    fit_hanging_stop(&mut advances[..visible_len], width, legacy)
                }
            }
            PrintAlignment::TerminalStop {
                right,
                legacy,
                soft_wrap,
                bracket_first,
                ..
            } if visible_len < advances.len() => {
                // Word fits the stop at the visible edge. Spaces beyond
                // the stop still need their caret positions.
                let width = right - start_px - first.offset_px;
                let visible = &mut advances[..visible_len];
                fit_inner_blanks(visible, width, TerminalBlank::stop(bracket_first), legacy)
                    .or_else(|| fit_terminal_blank(visible, width, legacy, soft_wrap))
            }
            PrintAlignment::TerminalStop {
                right,
                legacy,
                soft_wrap,
                bracket_first,
                ..
            } => {
                let width = right - start_px - first.offset_px;
                // The final stop can occupy zero, half or one cell.
                // A half-width digit stays at its design advance even
                // when it abuts an ideograph from another font slot.
                // On a condensed character grid Word fits the terminal
                // mark before distributing space. A single half-width blank
                // between cells shares the ordinary gaps. Consecutive blanks
                // receive the first part of the available width.
                let grid_line = first.spacing.justify_grid
                    && !bracket_first
                    && advances
                        .iter()
                        .all(|a| a.script_gap == 0.0 && (a.pdf_width == 1000.0 || a.word_space));
                // A soft wrap can leave a full-width stop inside the measure.
                // Share positive slack in integer layout units before rounding
                // to dots, just as for an ordinary justified line. Rounding the
                // mean gap instead biases every half-dot tie in one direction.
                let expanded_stop = soft_wrap
                    && !bracket_first
                    && changed > 0
                    && changed + 1 == advances.len()
                    && (start_px + width_px - right).abs() < 0.002
                    && advances[..changed]
                        .iter()
                        .all(|a| a.gap > 0.0 && a.pdf_width == 1000.0);
                let expanded = if fixed_cells
                    && !legacy
                    && (expanded_stop
                        || first.spacing.balanced
                            && (grid_line
                                || !first.spacing.auto_digits
                                    && !advances.iter().any(|a| a.word_space)))
                {
                    let left = position_units(start_px + first.offset_px - self.column_px);
                    let limit = position_units(right - self.column_px);
                    let end = if expanded_stop || grid_line && soft_wrap {
                        CellEnd::WrappedStop
                    } else {
                        CellEnd::Stop
                    };
                    fit_expanded_cells(&mut advances, left, limit, first.spacing, end)
                } else if fit_number || mixed_cells && !balanced_numbers && !fixed_cells {
                    let end = if fit_number && legacy && bracket_first {
                        MixedEnd::Bracket { soft_wrap }
                    } else if soft_wrap {
                        MixedEnd::WrappedStop
                    } else {
                        MixedEnd::FinalStop
                    };
                    fit_mixed(&mut advances, right, end)
                } else {
                    None
                };
                expanded
                    .or_else(|| {
                        fit_inner_blanks(
                            &mut advances,
                            width,
                            TerminalBlank::stop(bracket_first),
                            legacy,
                        )
                    })
                    .or_else(|| fit_terminal_blank(&mut advances, width, legacy, soft_wrap))
            }
            PrintAlignment::Justified {
                right, fill_cell, ..
            } => {
                let width = right - start_px - first.offset_px;
                // A hanging terminal mark has its own half or full cell
                // outside the measure. Its advance cannot be redistributed.
                let overhang = start_px + width_px - right;
                let expanded = if proportional_line {
                    cell_end
                } else if visible_len < advances.len()
                    && (fill_cell || (start_px + content_end - right).abs() < 0.002)
                    && advances[visible_len..]
                        .iter()
                        .all(|a| a.word_space || fill_cell && a.ideographic_space)
                    && advances[..visible_len]
                        .iter()
                        .all(|a| a.pdf_width == 1000.0)
                {
                    // Place the trailing spaces in the same printer block.
                    // The first space's origin determines the correction
                    // applied to the justified cells before it.
                    let left = position_units(start_px + first.offset_px - self.column_px);
                    let limit = position_units(right - self.column_px);
                    let edge = fit_expanded_cells(
                        &mut advances[..visible_len],
                        left,
                        limit,
                        first.spacing,
                        CellEnd::Ordinary,
                    );
                    if edge.is_some() {
                        latin_edge = Some((visible_len, self.column_dots + dots(limit)));
                    }
                    edge
                // Soft cell lines arrive at their natural width. They
                // still need the same mixed-script distribution as body lines.
                } else if fit_number && (fill_cell || overhang >= -0.002) {
                    fit_mixed(&mut advances, right, MixedEnd::Ordinary)
                } else if (mixed_cells || fixed_cells) && hanging_with_spaces(&advances, overhang) {
                    fit_mixed(&mut advances, right, MixedEnd::Hanging)
                } else if fixed_cells
                    && overhang > 0.0
                    && changed > 0
                    && changed + 1 == advances.len()
                    && advances.last().is_some_and(|a| {
                        a.gap == 0.0
                            && (overhang - a.design / (DESIGN_SCALE * DOTS_PER_PX)).abs() < 0.002
                    })
                    && advances[..changed].iter().all(|a| a.gap > 0.0)
                {
                    // With a full cell hanging outside the measure the spacing
                    // before it is still justified. Carry fractional 1/4096 pt
                    // shares across the line, including on scaled Japanese text.
                    fit_hanging_stop(&mut advances, width, first.spacing.legacy)
                } else if fixed_cells && (fill_cell || overhang >= -0.002) && overhang < em_px * 0.5
                {
                    let left = position_units(start_px + first.offset_px - self.column_px);
                    let limit = position_units(right - self.column_px);
                    fit_expanded_cells(&mut advances, left, limit, first.spacing, CellEnd::Ordinary)
                        .or_else(|| {
                            // MS Mincho digits are exactly half a cell. On a
                            // compressed line Word fits the two automatic
                            // spaces and the punctuation blanks together.
                            if changed > 0
                                && mixed_cells
                                && has_number
                                && !balanced_numbers
                                && !first.spacing.legacy
                                && advances.iter().any(|a| a.auto_space)
                                && advances.iter().any(|a| a.gap < -1e-5)
                            {
                                fit_mixed(&mut advances, right, MixedEnd::Ordinary)
                            } else {
                                None
                            }
                        })
                } else if mixed_cells
                    && !balanced_numbers
                    && !fitted_latin
                    && overhang >= -0.002
                    && (mixed_end < advances.len()
                        && (start_px + content_end - right).abs() < 0.002
                        || overhang < em_px * 0.5
                        || advances
                            .last()
                            .is_some_and(|a| a.mixed_blank == MixedBlank::None)
                            && advances.iter().any(|a| a.mixed_blank != MixedBlank::None))
                {
                    fit_mixed(&mut advances, right, MixedEnd::Ordinary)
                } else {
                    None
                };
                expanded.or_else(|| {
                    if fixed_cells
                        && changed + 1 == advances.len()
                        && !first.spacing.legacy
                        && first.spacing.balanced
                        && first.spacing.justify_grid
                        && first.spacing.pair_kerning
                    {
                        let left = position_units(start_px + first.offset_px - self.column_px);
                        let limit = position_units(right - self.column_px);
                        if let Some(edge) = fit_kerned_grid(&mut advances, left, limit) {
                            return Some(edge);
                        }
                    }
                    if changed > 0
                        || corrections < 0.0 && !fixed_cells && first.spacing.pair_kerning
                    {
                        fit_inner_blanks(
                            &mut advances,
                            width,
                            TerminalBlank::None,
                            first.spacing.legacy,
                        )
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
            // Use the origin before snapping the first trailing space to
            // the margin. Hanging punctuation keeps its own origin.
            let measured = result.get(content).copied().unwrap_or(end);
            if advances
                .get(content)
                .is_some_and(|a| a.word_space || a.ideographic_space)
            {
                result[content] = target;
            }
            Some((content, target - measured))
        } else if let Some((target, hanging)) = fitted_end {
            let count = if matches!(alignment, PrintAlignment::TerminalStop { .. }) {
                visible_len
            } else {
                result.len()
            };
            let measured = if hanging {
                *result.get(count.checked_sub(1)?)?
            } else {
                result.get(count).copied().unwrap_or(end)
            };
            Some((count, anchor + target - measured))
        } else if let PrintAlignment::Left { right } | PrintAlignment::Justified { right, .. } =
            alignment
        {
            // Independent rounding of each 1024-dot block can take a
            // line past its text edge. Return just that excess, from
            // the right. An intentionally hanging mark stays outside.
            let limit = position_units(right - self.column_px);
            let target = self.column_dots + dots(limit);
            (fixed_cells && end > target && visible_len == advances.len() && {
                let left = position_units(start_px + first.offset_px - self.column_px);
                let width: f64 = advances.iter().map(|a| a.design).sum();
                (width / DESIGN_UNIT).round() <= limit - left
            })
            .then_some((result.len(), target - end))
        } else {
            None
        };
        if let Some((length, mut error)) = adjustment {
            // Apply the integer expansion without regrouping the advances
            // into different 1024-dot blocks. The remainder travels from
            // the right, just like the normal edge correction.
            if error > length as f64
                && length > 0
                && matches!(
                    alignment,
                    PrintAlignment::TerminalStop {
                        legacy: true,
                        soft_wrap: false,
                        ..
                    }
                )
            {
                let share = (error / length as f64).floor();
                for (i, x) in result[..length].iter_mut().enumerate() {
                    *x += i as f64 * share;
                }
                error -= share * length as f64;
            }
            adjust_edge(&mut result[..length], error);
        }
        if let PrintAlignment::CellDecimal { stop, at } = alignment {
            // Round the stop separately from the device advances up to it.
            let target = self.column_dots + dots(position_units(stop));
            let shift = target - result.get(at).copied().unwrap_or(end);
            for x in &mut result {
                *x += shift;
            }
        }
        if let PrintAlignment::Tab { stop, centered } = alignment {
            // The stop and the printed text are rounded independently.
            // A long field may span multiple 1024-dot advance blocks.
            // A second collapsed tab belongs to the following field.
            // Spaces at the end of each aligned field are placed, but do
            // not widen the field. This also applies when the next tab
            // closes to zero and both fields share one placement pass.
            let mut field_len = advances
                .iter()
                .skip(1)
                .position(|a| a.starts_field)
                .map_or(visible_len, |i| i + 1);
            while field_len > 0
                && (advances[field_len - 1].word_space || advances[field_len - 1].ideographic_space)
            {
                field_len -= 1;
            }
            let field_end = result.get(field_len).copied().unwrap_or(end);
            let width = field_end - anchor;
            let target = self.column_dots + dots(position_units(stop));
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
            let right_dot =
                self.column_dots + dots(position_units(left + available - self.column_px));
            // The caret before the first trailing space is the edge.
            // Dropping that space before place_glyphs changes how Word
            // shares a final odd dot with the preceding character.
            let edge = result.get(visible_len).copied().unwrap_or(end);
            let mut free = right_dot - left_dot - (edge - anchor);
            // An exact number of nominal cells can print a dot or two
            // wider after rounding separate blocks. Word takes this
            // from the last advances before it aligns the line.
            if free < 0.0 && fixed_cells && visible_len == advances.len() {
                let design: f64 = advances.iter().map(|a| a.design).sum();
                if (design / DESIGN_UNIT).round() <= position_units(available) {
                    adjust_edge(&mut result, free);
                    free = 0.0;
                }
            }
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
        if let Some(scale) = self.x.pdf_scale {
            let mut start = 0;
            let mut run = 0;
            let opentype = crate::font_resolver::document_opentype_features_enabled();
            let itemize = symbol_shaping && opentype;
            for end in 1..=advances.len() {
                // A layout run can span several metafile records.
                // A space at the beginning of a new record is drawn on
                // its own. Neither boundary restarts the device advances.
                let boundary = end == advances.len()
                    || advances[end].starts_run
                    || (itemize && advances[end].script_boundary)
                    || (!first.spacing.legacy && end - run == 256);
                let record = end - start == 125 || (end == start + 1 && advances[start].word_space);
                if boundary || record {
                    let x = (self.x.px(result[start], false) * 0.75) as f32;
                    pdf_origins(&advances[start..end], &mut result[start..end], x, scale);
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
fn pdf_origins(advances: &[Advance], dots: &mut [f64], mut x: f32, scale: f32) {
    let em = f64::from(advances[0].em);
    let size = (em * 0.12) as f32;
    // Word computes spacing in the original font's coordinates, then
    // writes a five-significant-digit horizontal factor into the text matrix.
    let horizontal = advances[0].horizontal;
    let matrix = pdf_horizontal_factor(horizontal);
    // The exporter transforms each advance into 1/3000-inch ticks,
    // independently of the run's origin. This matters on a short line
    // justified across a large measure, where a single word space can
    // span hundreds of printer dots.
    let interval = |dx: f64| f64::from((dx as f32 * scale).round()) / 5.0;
    // Word normalizes each interval by the font height after converting
    // both through inches to points. Keep this separate from the decimal
    // font size written to the PDF. The single-precision intermediates
    // decide both the threshold and the direction of half-unit ties.
    let points = |dots: f64| (dots / 600.0) as f32 * 72.0;
    let height = points(em);
    // Character spacing compares the device distance to a width in
    // points. Multiplying before division can leave one float ulp even
    // on a full-em cell. That residual is recorded as a nonzero Tc.
    let gap = |i: usize| {
        points(interval(dots[i + 1] - dots[i])) / horizontal
            - advances[i].pdf_width as f32 * height / 1000.0
    };
    let spacing =
        if dots.len() >= 2 && (1..7.min(dots.len() - 1)).all(|i| (gap(i) - gap(0)).abs() < 0.01) {
            gap(0)
        } else {
            0.0
        };
    let tc = significant(f64::from(spacing), 3);
    let horizontal_em = height * horizontal;
    let mut nominal = 0.0_f32;
    let mut measured = 0.0_f32;
    for (i, advance) in advances.iter().enumerate() {
        let dot = dots[i];
        dots[i] = f64::from(x) / 0.75;
        let Some(next) = dots.get(i + 1) else { break };
        // The PDF writer keeps independent running lengths in ems.
        // Adding their difference instead changes when a correction
        // first reaches the three-thousandths threshold.
        nominal += (advance.pdf_width / 1000.0) as f32;
        let distance = points(interval(next - dot));
        // Without Tc the PDF exporter normalizes by the horizontal em
        // in one step. Unscaling first changes a half-unit TJ correction
        // at 80% (81 printer dots on a 12 pt face).
        measured += if spacing == 0.0 {
            distance / horizontal_em
        } else {
            (distance / horizontal - spacing) / height
        };
        let debt = nominal - measured;
        x += (advance.pdf_width as f32 * 0.001 * size + tc) * matrix;
        if debt.abs() >= 0.003 {
            // The writer adds half a unit before conversion to a signed
            // integer, including when an adjustment is negative.
            let adjustment = (debt * 1000.0 + 0.5).trunc();
            // A TJ displacement scales by the font size before converting
            // from thousandths. Each operation rounds to single precision.
            x -= adjustment * size * 0.001 * matrix;
            nominal = 0.0;
            measured = 0.0;
        }
    }
}

// With legacy half/full-width balancing a compressed final stop on a
// left-aligned line keeps the normal quarter-cell script gap. The printer
// reconciles the remaining width at the right edge after rounding the runs.
fn fit_balanced_stop(advances: &mut [Advance], width_px: f64) -> Option<(f64, bool)> {
    let (stop, rest) = advances.split_last_mut()?;
    let cell = stop.design;
    let half = cell * 0.5;
    if stop.pdf_width != 1000.
        || stop.blank_sides[0] != 2
        || (stop.gap * DESIGN_SCALE + half).abs() > 0.5
        || !width_px.is_finite()
    {
        return None;
    }
    let mut natural = cell;
    let mut has_gap = false;
    for a in rest.iter() {
        let width = a.design - a.script_gap * DESIGN_SCALE;
        if a.gap < -1e-5
            || a.leading_dots != 0.0
            || (a.pdf_width != 500.0 && a.pdf_width != 1000.0)
            || (width - cell * (a.pdf_width / 1000.)).abs() > 1e-5
        {
            return None;
        }
        natural += width;
        if a.script_gap > 0.0 {
            natural += half * 0.5;
            has_gap = true;
        }
    }
    let limit = position_units(width_px);
    let overflow = natural - limit * DESIGN_UNIT;
    if !has_gap || overflow <= 0.0 || overflow > half {
        return None;
    }
    for a in rest.iter_mut().filter(|a| a.script_gap > 0.0) {
        a.design += half * 0.5 - a.script_gap * DESIGN_SCALE;
        a.device += (half * 0.5 / DESIGN_SCALE).round() - a.script_gap.round();
    }
    stop.design = half;
    stop.device -= (half / DESIGN_SCALE).round();
    Some((dots(limit), false))
}

// Without punctuation compression the entire final mark hangs. Justify
// the cells before it and apply edge rounding at its visible origin, even
// if spaces follow the mark in the same run.
fn fit_hanging_stop(advances: &mut [Advance], width_px: f64, legacy: bool) -> Option<(f64, bool)> {
    let (stop, text) = advances.split_last_mut()?;
    let cell = stop.design;
    if text.is_empty()
        || stop.pdf_width != 1000.0
        || !width_px.is_finite()
        || text.iter().any(|a| {
            a.pdf_width != 1000.0 || a.leading_dots != 0.0 || (a.design - cell).abs() > 1e-5
        })
    {
        return None;
    }
    let width = position_units(width_px);
    let count = text.len();
    let extra = width - (cell * count as f64 / DESIGN_UNIT).round();
    if extra < 0.0 || extra * DESIGN_UNIT >= cell {
        return None;
    }
    let mut parts = GapShares::new(legacy);
    for a in text {
        let add = parts.take(extra as usize, count) as f64 * DESIGN_UNIT;
        a.design += add;
        a.device += add.round();
    }
    Some((dots(width), true))
}

/// A stop first gives up its trailing half cell. Older layout modes
/// distribute whole dots from the right on paragraph ends. A soft wrap
/// shares 1/4096 pt units, as does the 2013 layout. A further overflow
/// hangs the entire stop in either layout.
fn fit_terminal_blank(
    advances: &mut [Advance],
    width_px: f64,
    legacy: bool,
    soft_wrap: bool,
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
    // Legacy paragraph ends share whole device dots after placement.
    // The first trailing space, when present, determines the visible
    // edge. Measuring the stop again in isolation loses that rounding.
    if !legacy || soft_wrap || full {
        let slack = (if full { cell } else { half }) - overflow;
        let extra = (slack / DESIGN_UNIT).round().max(0.0) as usize;
        let gaps = count - 1;
        let mut parts = GapShares::new(legacy);
        for a in &mut advances[..gaps] {
            let gap = parts.take(extra, gaps) as f64 * DESIGN_UNIT;
            a.design += gap;
            a.device += (gap / DESIGN_SCALE).round();
        }
    }
    Some((edge, full))
}

// Word 2010 gives the first gaps one extra unit each. From 2013 on,
// the fractional remainder carries forward in reading order.
struct GapShares {
    legacy: bool,
    carry: usize,
}

impl GapShares {
    fn new(legacy: bool) -> Self {
        Self { legacy, carry: 0 }
    }

    fn take(&mut self, total: usize, count: usize) -> usize {
        if self.legacy {
            let part = total / count + usize::from(self.carry < total % count);
            self.carry += 1;
            part
        } else {
            self.carry += total;
            let part = self.carry / count;
            self.carry %= count;
            part
        }
    }
}

// Table cells supply unexpanded advances even on soft wraps. A proportional
// Japanese face gives each automatic gap up to twice its normal width
// before sharing any remaining space across Japanese boundaries. A word
// or number keeps its internal positions. Narrow kana still get a share.
fn fit_proportional_line(
    advances: &mut [Advance],
    left: f64,
    limit: f64,
    pitch: f64,
) -> Option<(f64, bool)> {
    let (last, rest) = advances.split_last()?;
    if rest.is_empty() || last.script_gap != 0.0 || last.gap < -1e-5 {
        return None;
    }
    if last.word_space || rest[0].word_space {
        return None;
    }
    let mut natural = last.design;
    let mut space_width = None;
    let mut spaces = 0;
    let mut auto = 0;
    let mut ordinary = 0;
    for (i, a) in rest.iter().enumerate() {
        if a.gap < -1e-5 {
            return None;
        }
        let width = a.design - a.script_gap * DESIGN_SCALE;
        natural += width;
        if a.word_space {
            let units = (width / DESIGN_UNIT).round() as usize;
            if *space_width.get_or_insert(units) != units || a.balanced_sequence {
                return None;
            }
            spaces += 1;
        } else if a.script_gap > 0.0 {
            auto += 1;
        } else if a.proportional_cjk || advances[i + 1].proportional_cjk {
            ordinary += 1;
        }
    }
    if auto + ordinary == 0 {
        return None;
    }
    // Reserve the normal script gaps, then shrink or stretch each
    // inter-word space by up to 1/4 or 1/2 of its own gridded width.
    // Only the remaining adjustment reaches the script boundaries.
    let normal = auto * (pitch as usize / 4);
    let width = space_width.unwrap_or(0);
    let extra = limit - left - (natural / DESIGN_UNIT).round() - normal as f64;
    let blank = extra.clamp(
        -((width / 4 * spaces) as f64),
        (width.div_ceil(2) * spaces) as f64,
    );
    let space = extra - blank + normal as f64;
    if space < 0.0 {
        return None;
    }
    let space = space as usize;
    let widened = space.min(normal * 2);
    if ordinary == 0 && space > widened {
        return None;
    }
    let mut words = GapShares::new(false);
    let mut script = GapShares::new(false);
    let mut other = GapShares::new(false);
    for i in 0..advances.len() - 1 {
        let a = advances[i];
        let amount = if a.word_space {
            words.take(blank.abs() as usize, spaces) as f64 * blank.signum()
        } else if a.script_gap > 0.0 {
            script.take(widened, auto) as f64
        } else if a.proportional_cjk || advances[i + 1].proportional_cjk {
            other.take(space - widened, ordinary) as f64
        } else {
            continue;
        };
        let gap = amount * DESIGN_UNIT;
        advances[i].design += gap - a.script_gap * DESIGN_SCALE;
        advances[i].device += gap.round() - a.script_gap.round();
    }
    Some((dots(limit) - dots(left), false))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MixedEnd {
    Ordinary,
    WrappedStop,
    UncompressedStop,
    FinalStop,
    Bracket { soft_wrap: bool },
    Hanging,
}

/// Word keeps one quarter of a Japanese em before a Latin word and half
/// the Latin font's average width after it. A word space is adjusted first.
/// Automatic spaces can then double or halve. The 2010 formatter removes
/// the same amount of unused capacity from each boundary, clamping each
/// result independently. The 2013 formatter divides in proportion to the
/// capacity and carries the remainder.
fn fit_mixed_cells(
    advances: &mut [Advance],
    left: f64,
    limit: f64,
    spacing: PrintSpacing,
    cell: f64,
    average: f64,
    end: MixedEnd,
) -> Option<(f64, bool)> {
    let legacy = spacing.legacy;
    if advances.last()?.word_space {
        return None;
    }
    // Spaces before the first word keep their full nominal advances.
    let first = advances.iter().position(|a| !a.word_space)?;
    let leading: f64 = advances[..first]
        .iter()
        .map(|a| (a.design / DESIGN_UNIT).round())
        .sum();
    let advances = &mut advances[first..];
    let terminal = end != MixedEnd::Ordinary;
    let final_stop = matches!(
        end,
        MixedEnd::FinalStop | MixedEnd::Bracket { soft_wrap: false }
    );
    if terminal && advances.last()?.pdf_width != 1000.0 {
        return None;
    }
    // With OpenType enabled even Word 2010 expands only a pair of
    // Japanese cells. A proportional symbol ends that sequence.
    let expand_beside_symbol = !crate::font_resolver::document_opentype_features_enabled();
    let ordinary = |a: &Advance, b: &Advance| {
        if expand_beside_symbol || a.plain_symbol || b.plain_symbol {
            !a.word_space && !a.auto_space && (a.pdf_width == 1000.0 || b.pdf_width == 1000.0)
        } else {
            // Pair kerning with OpenType suppresses the stretch
            // opportunity immediately before a Western blank.
            a.pdf_width == 1000.0 && (b.pdf_width == 1000.0 || b.word_space && !b.kerned_space)
        }
    };
    let auto_width = |a: &Advance| {
        if a.pdf_width == 1000.0 {
            cell as usize / 4
        } else {
            average as usize / 2
        }
    };
    // Each boundary can expand by 1/32 of the preceding font's
    // average advance (half an em in a fixed Japanese face).
    let stretch = |a: &Advance| {
        if a.pdf_width == 1000.0 {
            cell as usize / 64
        } else if a.symbol_stretch != 0 {
            a.symbol_stretch as usize
        } else {
            average as usize / 32
        }
    };
    let mut total_stretch = 0;
    let mut natural = 0.0;
    let mut space_width = None;
    let mut spaces = 0;
    let mut other = 0;
    let mut automatic = 0;
    let mut auto_total = 0;
    let mut marks = 0;
    let mut uncut = 0;
    let mut shared = 0;
    // Centered punctuation occupies two gaps but is one mark. Assign the
    // contraction to the mark's own advance, including its leading quarter.
    let centered = |line: &[Advance], i: usize| {
        i > 0
            && i + 1 < line.len()
            && line[i].mixed_blank == MixedBlank::Centered
            && !line[i - 1].shared_blank
            && line[i - 1].blank_sides[1] == 1
            && line[i].blank_sides[0] == 1
    };
    let has_cut = |line: &[Advance], i: usize| {
        let a = &line[i];
        // The provisional space and the hanging stop can be rounded to
        // different dots. A sub-dot remainder after ordinary kana is not
        // a compressed punctuation blank.
        let rounded = end == MixedEnd::Hanging
            && a.gap > -0.5
            && a.mixed_blank == MixedBlank::None
            && a.blank_sides == [2, 0];
        a.gap < -1e-5
            && !rounded
            && !a.shared_blank
            && (a.blank_sides != [0, 1] || !centered(line, i + 1))
    };
    // A stop and an opening mark at the same boundary can each give
    // up half a cell. The second cut belongs to the following glyph,
    // even when the first cut belongs to a centered mark.
    let leading_pair = |a: &Advance| a.blank_sides[0] != 0 && a.blank_sides[1] == 2;
    let can_recover = |a: &Advance, i: usize, len: usize| match a.mixed_blank {
        MixedBlank::None => false,
        MixedBlank::Trailing => true,
        MixedBlank::Centered => i > 0 && i + 1 < len,
    };
    let mut proportional = false;
    for (i, a) in advances.iter().enumerate() {
        if a.leading_dots != 0.0
            && !(i != 0
                && advances[i - 1].mixed_blank == MixedBlank::Centered
                && advances[i - 1].gap_before_next
                && advances[i - 1].blank_sides == [1, 0])
        {
            return None;
        }
        proportional |= a.pdf_width != 1000.0;
        if !(a.word_space || terminal && i + 1 == advances.len()) {
            if a.shared_blank {
                shared += 1;
            } else if has_cut(advances, i) {
                marks += 1 + usize::from(leading_pair(a));
            }
            uncut += usize::from(can_recover(a, i, advances.len()));
        }
        let width = ((a.design - a.script_gap * DESIGN_SCALE) / DESIGN_UNIT).round();
        natural += width;
        if a.word_space {
            if *space_width.get_or_insert(width) != width {
                return None;
            }
            spaces += 1;
        } else if a.auto_space {
            automatic += 1;
            auto_total += auto_width(a);
        } else if advances.get(i + 1).is_some_and(|b| ordinary(a, b)) {
            other += 1;
            total_stretch += stretch(a);
        }
    }
    let width = space_width.unwrap_or(0.0) as usize;
    // The line breaker reports kerning and justification together.
    // Restore the half cell taken by the pair before deciding whether
    // this line needs to expand or contract.
    let mut extra =
        limit - left - leading - natural - auto_total as f64 + shared as f64 * cell * 0.5;
    // A provisional wrap can already have squeezed a comma. Refit the
    // line from design widths when only word spaces or proportional
    // symbols interrupt the full cells. Automatic script gaps and
    // centered marks need their own distribution. The final stop has
    // a separate allowance after the internal blanks are counted.
    let refit_stops = end == MixedEnd::WrappedStop
        && !spacing.balanced
        && uncut > 0
        && shared == 0
        && extra < 0.0
        && (spaces > 0 || automatic == 0)
        && advances.iter().all(|a| {
            a.word_space
                || ((a.pdf_width == 1000.0 || spaces == 0)
                    && a.mixed_blank != MixedBlank::Centered
                    && a.script_gap == 0.0)
        });
    if !proportional
        || !refit_stops
            && !spacing.balanced
            && marks != 0
            && (terminal || legacy && advances.iter().any(|a| a.gap > 1e-5))
    {
        // A kerned pair can already include a half cell and the share
        // of the expansion beside it. Preserve that joint adjustment.
        return None;
    }
    // A punctuation pair can have used up its half-cell during
    // kerning. In that case contract the numeric gaps already
    // present on the line instead of charging the same blank again.
    let kerned_pair = spacing.pair_kerning
        && advances
            .iter()
            .any(|a| a.pdf_width == 1000.0 && a.design < cell * DESIGN_UNIT * 0.75);
    let recover_blanks = (refit_stops
        || (!terminal || spacing.balanced) && marks == 0 && shared == 0 && extra < 0.0)
        && !kerned_pair;
    if recover_blanks {
        marks = uncut;
    }
    if final_stop && extra >= 0.0 {
        return None;
    }
    // Drop the final blank if that alone fits the line. Otherwise
    // the inner marks and script gaps take the contraction first.
    // Hang the stop only once those spaces are at their minimum.
    let shrink = if legacy {
        width.saturating_sub(average as usize / 2)
    } else {
        width / 4
    };
    let half = cell * 0.5;
    let inner = marks as f64 * half + (shrink * spaces + auto_total / 2) as f64;
    // With alternative kinsoku the bracket gives up as much of its
    // own trailing blank as needed before any interior mark is cut.
    let bracket = matches!(end, MixedEnd::Bracket { .. });
    // With uncompressed punctuation a line of digits and ideographs
    // can still contract its automatic script gaps. Hang the entire
    // stop only when that allowance is exhausted.
    let full_stop = end == MixedEnd::UncompressedStop;
    let narrow = terminal
        && !full_stop
        && end != MixedEnd::Hanging
        && extra < 0.0
        && (bracket || -extra <= half || -extra > inner);
    let cut = if bracket {
        half.min((-extra).max(0.0))
    } else {
        half
    };
    let hangs =
        end == MixedEnd::Hanging || full_stop && -extra > inner || narrow && -extra > half + inner;
    if narrow || hangs {
        extra += if hangs { cell } else { cut };
    }
    if legacy && final_stop && narrow && !hangs && extra >= 0.0 {
        extra = 0.0;
    }
    let contract = extra < 0.0;
    let extra = extra.abs() as usize;
    let space_capacity = match (legacy, contract) {
        (_, true) => shrink,
        (true, false) => (average as usize).saturating_sub(width),
        (false, false) => width.div_ceil(2),
    };
    let first = extra.min(space_capacity * spaces);
    let capacity = if contract { auto_total / 2 } else { auto_total };
    let blank_cut = if contract {
        (extra - first).min(marks * cell as usize / 2)
    } else {
        0
    };
    let second = (extra - first - blank_cut).min(capacity);
    let rest = extra - first - blank_cut - second;
    if contract && rest > 0 {
        return None;
    }
    let third = if legacy { 0 } else { rest.min(total_stretch) };
    let common = rest - third;
    let mut word = GapShares::new(legacy);
    let mut adjacent = 0u64;
    let mut all = GapShares::new(legacy);
    let mut carry = 0;
    let sign = if contract { -1.0 } else { 1.0 };
    let count = spaces + automatic + other;
    if shared != 0 {
        for i in 0..advances.len() - 1 {
            if advances[i].shared_blank && advances[i].gap_before_next {
                let a = &mut advances[i + 1];
                a.design -= half * DESIGN_UNIT;
                a.device -= dots(half);
                a.leading_dots -= dots(half);
            }
        }
    }
    for i in 0..advances.len() {
        let a = &advances[i];
        let part = if a.word_space {
            sign * word.take(first, spaces) as f64 + all.take(common, count) as f64
        } else if a.auto_space {
            let base = auto_width(a);
            let part = if second == 0 {
                0
            } else if legacy {
                let room = if contract { base / 2 } else { base };
                let remaining = capacity - second;
                let index = if contract {
                    automatic - carry - 1
                } else {
                    carry
                };
                let unused = remaining / automatic + usize::from(index < remaining % automatic);
                carry += 1;
                room.saturating_sub(unused)
            } else {
                carry += second * base;
                let part = carry / auto_total;
                carry %= auto_total;
                part
            };
            (base + all.take(common, count)) as f64 + sign * part as f64
        } else if advances.get(i + 1).is_some_and(|b| ordinary(a, b)) {
            let share = if third == 0 {
                0
            } else {
                adjacent += third as u64 * stretch(a) as u64;
                let share = adjacent / total_stretch as u64;
                adjacent %= total_stretch as u64;
                share as usize
            };
            (share + all.take(common, count)) as f64
        } else {
            0.0
        };
        // In a fractional cell the cut and the stretch at this
        // boundary are rounded together on the printer.
        let cut = if a.shared_blank && !a.gap_before_next {
            half
        } else {
            0.0
        };
        let gap = (part - cut) * DESIGN_UNIT;
        let a = &mut advances[i];
        a.design += gap - a.script_gap * DESIGN_SCALE;
        a.device += gap.round() - a.script_gap.round() + f64::from(a.legacy_kern);
    }
    if blank_cut != 0 {
        let mut cuts = GapShares::new(legacy);
        for i in 0..advances.len() - usize::from(terminal) {
            let removable = if recover_blanks {
                can_recover(&advances[i], i, advances.len())
            } else {
                has_cut(advances, i)
            };
            if advances[i].word_space || !removable {
                continue;
            }
            let take = cuts.take(blank_cut, marks);
            if (recover_blanks && advances[i].mixed_blank == MixedBlank::Centered)
                || centered(advances, i)
            {
                // The two sides are rounded separately on the device. In
                // Word 2010 the extra layout unit goes to the trailing side.
                let before = (take / 2) as f64 * DESIGN_UNIT;
                let after = take.div_ceil(2) as f64 * DESIGN_UNIT;
                let a = &mut advances[i];
                a.design -= before + after;
                a.device -= before.round() + after.round();
                a.leading_dots -= before.round();
            } else {
                let cut = take as f64 * DESIGN_UNIT;
                let leading = advances[i].gap_before_next;
                let a = &mut advances[i + usize::from(leading)];
                a.design -= cut;
                a.device -= cut.round();
                if leading {
                    a.leading_dots -= cut.round();
                }
            }
            if !recover_blanks && leading_pair(&advances[i]) {
                let cut = cuts.take(blank_cut, marks) as f64 * DESIGN_UNIT;
                let next = advances.get_mut(i + 1)?;
                next.design -= cut;
                next.device -= cut.round();
                next.leading_dots -= cut.round();
            }
        }
    }
    if narrow {
        let stop = advances.last_mut()?;
        stop.design = (cell - cut) * DESIGN_UNIT;
        stop.device -= dots(cut);
    }
    let edge = dots(limit) - dots(left);
    Some((edge, hangs))
}

/// Word first widens each word space by the same *fraction* of its
/// kerned advance, up to half that advance. The remaining expansion is
/// shared equally. In Times New Roman, for example, a blank before A is
/// narrower than one before S. Sharing all the space equally can shift
/// every subsequent character, even across 1024-dot boundaries.
fn fit_latin_gaps(line: &mut [Advance], spaces: usize, extra: f64) -> Option<()> {
    let count = if spaces == 0 { line.len() - 1 } else { spaces };
    let weight = |a: &Advance| {
        if a.balanced_sequence {
            0.0
        } else {
            (a.design / DESIGN_UNIT).round()
        }
    };
    let mut widths = line.iter().filter(|a| a.word_space).map(weight);
    let first = widths.next().unwrap_or_default();
    let total = if widths.any(|w| w != first) {
        line.iter()
            .filter(|a| a.word_space)
            .map(weight)
            .sum::<f64>()
    } else {
        0.0
    };
    let proportional = if total > 0.0 {
        extra.min((total * 0.5).floor())
    } else {
        0.0
    };
    let common = extra - proportional;
    let mut accumulated = 0.0;
    let mut distributed = 0.0;
    for (i, a) in line
        .iter_mut()
        .filter(|a| spaces == 0 || a.word_space)
        .take(count)
        .enumerate()
    {
        accumulated += weight(a);
        let mut target = (common * (i + 1) as f64 / count as f64).trunc();
        if proportional != 0.0 {
            target += (proportional * accumulated / total).trunc();
        }
        let gap = (target - distributed) * DESIGN_UNIT;
        distributed = target;
        a.design += gap;
        a.device += gap.round();
        if a.device < 1.0 || a.design < 1.0 {
            return None;
        }
    }
    Some(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CellEnd {
    Ordinary,
    Stop,
    WrappedStop,
}

/// An adjacent pair of opening or closing marks can share half a cell
/// even on an expanding line. Word takes that blank out of the measure
/// before dividing the remaining space across all the boundaries.
fn fit_kerned_grid(line: &mut [Advance], left: f64, limit: f64) -> Option<(f64, bool)> {
    let (last, rest) = line.split_last()?;
    let pitch = last.design;
    if last.gap != 0.0
        || last.pdf_width != 1000.
        || last.leading_dots != 0.0
        || last.script_gap != 0.0
    {
        return None;
    }
    let ordinary = rest.iter().find(|a| a.gap > 1e-5)?.gap;
    let mut pairs = 0;
    for a in rest {
        if a.pdf_width != 1000.
            || a.leading_dots != 0.0
            || a.script_gap != 0.0
            || (a.design - pitch).abs() > 1e-5
        {
            return None;
        }
        if a.gap < 0.0 {
            if !matches!(a.blank_sides, [2, 0] | [0, 2])
                || ((ordinary - a.gap) * DESIGN_SCALE - pitch * 0.5).abs() > DESIGN_UNIT
            {
                return None;
            }
            pairs += 1;
        } else if (a.gap - ordinary).abs() > 1e-5 {
            return None;
        }
    }
    let half = (pitch * 0.5 / DESIGN_UNIT).round();
    let total =
        limit - left - (pitch * line.len() as f64 / DESIGN_UNIT).round() + half * f64::from(pairs);
    if pairs == 0 || total <= 0.0 || total * DESIGN_UNIT >= pitch {
        return None;
    }
    let count = rest.len();
    let mut parts = GapShares::new(false);
    for i in 0..count {
        let mut step = parts.take(total as usize, count) as f64 * DESIGN_UNIT;
        if line[i].gap < 0.0 {
            let cut = half * DESIGN_UNIT;
            if line[i].gap_before_next {
                // The opening mark owns the leading blank. The expansion
                // still belongs to the preceding character.
                let next = &mut line[i + 1];
                next.design -= cut;
                next.device -= cut.round();
                next.leading_dots -= cut.round();
            } else {
                step -= cut;
            }
        }
        line[i].design += step;
        line[i].device += step.round();
    }
    Some((dots(limit) - dots(left), false))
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
    end: CellEnd,
) -> Option<(f64, bool)> {
    let terminal = end != CellEnd::Ordinary;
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
    if last.script_gap != 0.0 || rest.is_empty() {
        return None;
    }
    let unit = DESIGN_SCALE * 25.0 / (3.0 * UNITS_PER_PT);
    // A balanced line can end on the second digit of a number. Recover
    // the full pitch from that half cell and check every interval below.
    let pitch = if last.pdf_width == 1000.0 {
        last.design
    } else if !terminal
        && !legacy
        && spacing.balanced
        && !spacing.auto_digits
        && last.pdf_width == 500.0
        && rest.iter().any(|a| a.pdf_width == 1000.0)
    {
        last.design * 2.0
    } else {
        return None;
    };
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
    // Initial half-width spaces stay at the pitch of their own run.
    // A full ideographic blank joins the ordinary expansion sequence.
    let leading = advances.iter().take_while(|a| a.word_space).count();
    for (i, a) in advances.iter().enumerate() {
        let design = a.design - a.script_gap * DESIGN_SCALE;
        if i < leading {
            if a.script_gap != 0.0 || a.gap != 0.0 {
                return None;
            }
            natural += design;
            continue;
        }
        let expected = if a.word_space && spacing.balanced {
            // The blank gets two tracking intervals even at half pitch.
            half + units(spacing.tracking_px) * unit
        } else if a.pdf_width == 500.0 {
            half
        } else {
            pitch * a.pdf_width / 1000.0
        };
        if (design - expected).abs() > 1e-5
            || (a.gap < -1e-5 && !(terminal && i == rest.len()))
            || a.leading_dots != 0.0
        {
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
    let mut extra = measure - (natural / unit).round();
    let narrow = terminal && extra < 0.0;
    let hangs = narrow && -extra > (half / unit).round();
    if narrow {
        extra += (if hangs { pitch } else { half } / unit).round();
    } else if end == CellEnd::Stop && extra > advances.len() as f64 {
        // A full cell contains two independently rounded tracking
        // intervals. Their accumulated error is at most one design
        // unit per cell. A shorter paragraph needs no expansion.
        return None;
    }
    if extra < 0.0 || gaps == 0 {
        return None;
    }
    // A run boundary also occurs with autoSpaceDN/DE disabled. In that
    // case the boundary receives the same share as all other gaps.
    let auto = (spacing.auto_latin || spacing.auto_digits)
        && script_gaps > 0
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
    // In modern mode fixed-width leading blanks occupy half cells
    // but do not participate in either distribution pass.
    let fixed_leading = !legacy
        && !terminal
        && spacing.tracking_px == 0.0
        && (spacing.balanced || spacing.grid_px == 0.0);
    if spaces > 0 && (auto || leading > 0 && !fixed_leading) {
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
    let mut priority_shares = GapShares::new(legacy);
    if contracting {
        priority_shares.carry = priority - 1;
    }
    let mut ordinary_shares = GapShares::new(legacy);
    let mut common_shares = GapShares::new(legacy);
    for i in leading..advances.len() - 1 {
        let next = advances[i + 1].pdf_width;
        let word_gap = advances[i].word_space && !ordinary_blank(advances, i);
        let a = &mut advances[i];
        if !a.word_space && a.pdf_width != 1000.0 && next != 1000.0 {
            continue;
        }
        let part = if word_gap || auto && a.pdf_width != next && a.script_gap > 0.0 {
            priority_shares.take(first, priority)
        } else {
            ordinary_shares.take(second, ordinary)
        };
        let gap = (part + common_shares.take(common, gaps)) as f64 * unit;
        a.design += gap - a.script_gap * DESIGN_SCALE;
        a.device += gap.round() - a.script_gap.round();
    }
    // The printer rounds both column-relative edges independently. A
    // half-dot first-line indent can change the last character by a dot.
    if narrow {
        let stop = advances.last_mut()?;
        stop.design = half;
        stop.device -= (half / DESIGN_SCALE).round();
    }
    Some((dots(limit) - dots(left), hangs))
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum TerminalBlank {
    None,
    Stop,
    Bracket,
}

impl TerminalBlank {
    fn stop(bracket_first: bool) -> Self {
        if bracket_first {
            Self::Bracket
        } else {
            Self::Stop
        }
    }
}

/// A compressed line of fixed cells is measured in design units. The
/// average device advance used for wrapping can be a few dots longer.
/// Return that difference to the internal blanks, leaving a terminal
/// half cell intact. Word distributes the 1/4096pt remainder from the
/// left in older layouts and carries it forward in 2013 layout.
fn fit_inner_blanks(
    advances: &mut [Advance],
    width_px: f64,
    end: TerminalBlank,
    legacy: bool,
) -> Option<(f64, bool)> {
    let count = advances.len();
    let terminal = end != TerminalBlank::None;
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
            end != TerminalBlank::Bracket && a.gap > 1e-5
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
    // The blank before a centred mark is recorded on its predecessor.
    // At the line edge Word first spends the quarter cell after the mark.
    let outer = if !terminal
        && !legacy
        && advances[count - 2].blank_sides[1] == 1
        && advances[count - 1].pdf_width == 1000.
    {
        overflow.max(0.).min((cell * 0.25 / unit).round())
    } else {
        0.
    };
    overflow -= outer;
    if end == TerminalBlank::Bracket && overflow > 0.0 && overflow <= half {
        // The trailing blank can absorb the entire overflow. Its
        // unused part still contributes to the width of the last
        // printer block and can shift the bracket origin by one dot.
        let cut = overflow * unit;
        let a = advances.last_mut()?;
        a.design -= cut;
        a.device -= cut.round();
        return Some((edge, false));
    }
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
    // A mid-dot or full-width colon gives up a quarter cell on either
    // side. For other punctuation all of the half cell lies on one side.
    // Keep the original half-cell remainder order on lines without one.
    let quarters = advances[..inner_count]
        .iter()
        .any(|a| a.blank_sides.contains(&1));
    let divisor = if quarters { 1 } else { 2 };
    let shares = |weight: u8| usize::from(weight) / divisor;
    let (trailing, leading) = advances[..inner_count]
        .iter()
        .filter(|a| a.blank_sides != [0; 2] && removable(a) == 0.0)
        .fold((0, 0), |(after, before), a| {
            (
                after + shares(a.blank_sides[0]),
                before + shares(a.blank_sides[1]),
            )
        });
    let blanks = trailing + leading;
    if (blanks == 0 && overflow > 0.0) || overflow < 0.0 || terminal && overflow <= half {
        return None;
    }
    let capacity = blanks as f64 * half * divisor as f64 * 0.5;
    let reduce_last = terminal && (end == TerminalBlank::Bracket || overflow > capacity);
    let hangs = reduce_last && overflow > capacity + half;
    if reduce_last {
        overflow -= if hangs { half * 2.0 } else { half };
    }
    if overflow < 0.0 || overflow > capacity {
        return None;
    }
    let total = overflow as usize;
    let mut parts = GapShares::new(legacy);
    // In modern layout, Word compresses leading half-cell blanks (opening
    // brackets) in reading order, then trailing blanks (stops and closing
    // brackets). Keep separate cursors so the cuts still apply in one pass.
    // A single 1/4096 pt unit can change the printed dot after a comma.
    let leading_first = !legacy && !quarters && leading != 0 && trailing != 0;
    let mut opening = GapShares::new(false);
    if leading_first {
        for _ in 0..leading {
            parts.take(total, blanks);
        }
    }
    // In legacy layout the remainder is assigned to punctuation
    // marks first. A centred mark splits that share between its
    // two sides, leaving an odd layout unit on the trailing side.
    let paired = legacy
        && quarters
        && blanks.is_multiple_of(2)
        && advances[..inner_count].iter().enumerate().all(|(i, a)| {
            (a.blank_sides[0] != 1 || (i > 0 && advances[i - 1].blank_sides[1] == 1))
                && (a.blank_sides[1] != 1
                    || (i + 1 < inner_count && advances[i + 1].blank_sides[0] == 1))
        });
    let mut centered_cut = 0;
    let mut space_carry = 0.0;
    for i in 0..inner_count {
        if advances[i].blank_sides == [0; 2] && advances[i].gap >= -1e-5 {
            continue;
        }
        let space = removable(&advances[i]);
        if space > 0.0 {
            space_carry += space_cut * space;
            let take = (space_carry / space_capacity).floor();
            space_carry -= take * space_capacity;
            let cut = take * unit;
            advances[i].design -= cut;
            advances[i].device -= cut.round();
            continue;
        }
        for (side, weight) in advances[i].blank_sides.into_iter().enumerate() {
            if weight == 0 {
                continue;
            }
            let take: usize = if leading_first && side == 1 {
                opening.take(total, blanks)
            } else if paired {
                if weight == 2 {
                    parts.take(total, blanks / 2)
                } else if side == 1 {
                    centered_cut = parts.take(total, blanks / 2);
                    centered_cut / 2
                } else {
                    centered_cut.div_ceil(2)
                }
            } else {
                (0..shares(weight)).map(|_| parts.take(total, blanks)).sum()
            };
            let cut = take as f64 * unit;
            let a = &mut advances[i + side];
            a.design -= cut;
            a.device -= cut.round();
            if side == 1 {
                a.leading_dots -= cut.round();
            }
        }
    }
    if reduce_last || outer > 0. {
        let cut = if reduce_last { half } else { outer } * unit;
        let a = &mut advances[count - 1];
        a.design -= cut;
        a.device -= cut.round();
    }
    Some((edge, hangs))
}

// Apply one dot per advance from the right, leaving earlier origins fixed.
fn adjust_edge(origins: &mut [f64], error: f64) {
    let count = (error.abs() as usize).min(origins.len());
    for (i, x) in origins.iter_mut().rev().take(count).enumerate() {
        *x += (count - i - 1) as f64 * error.signum();
    }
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
    fn word_chooses_the_device_for_the_whole_sheet_in_the_section_orientation() {
        let portrait = PrintSheet::default();
        let landscape = PrintSheet {
            landscape: true,
            two_up: false,
        };
        let folded = PrintSheet {
            landscape: true,
            two_up: true,
        };
        let stacked = PrintSheet {
            two_up: true,
            ..portrait
        };
        let a4 = (11907, 16839);
        let device = |s: PrintSheet| s.device(a4.0, a4.1);
        assert_eq!(device(portrait), (4961.0, 7016.0, 210.0, 297.0));
        assert_eq!(device(landscape), (9921.0, 7016.0, 420.0, 297.0));
        assert_eq!(device(folded), device(landscape));
        assert_eq!(device(stacked), (5100.0, 6600.0, 216.0, 279.0));
        assert_eq!(folded.device(12240, 15840), (10200.0, 6600.0, 432.0, 279.0));
        assert_eq!(
            landscape.device(15840, 12240),
            (6600.0, 5100.0, 279.0, 216.0)
        );
        assert_eq!(
            portrait.device(15840, 12240),
            (7016.0, 9921.0, 297.0, 420.0)
        );
    }

    #[test]
    fn a_closed_tab_does_not_center_the_spaces_before_it() {
        let page = PrintPage::new(816., 1056.).unwrap();
        let origin = |text: &[&str], second: usize, centered| {
            let glyphs = text.iter().enumerate().map(|(i, &s)| PrintGlyph {
                text: s,
                offset_px: i as f64 * 14.,
                descriptor: "10.5pt 'MS Mincho'",
                starts_run: i == 0 || i == second,
                spacing: PrintSpacing {
                    starts_field: i == second,
                    ..Default::default()
                },
            });
            page.glyph_origins(
                0.,
                text.len() as f64 * 14.,
                PrintAlignment::Tab {
                    stop: 400.,
                    centered,
                },
                glyphs,
            )
            .unwrap()[0]
        };
        // Word 16.0.19127.20936, 600 dpi. With no space the two glyphs
        // end at 175 dots. With a space we use its origin at 176 dots,
        // even if another tab closes onto the field. A second space
        // doesn't add its advance to the field width.
        let dots = |v: f64| (v * DOTS_PER_PX).round() as i32;
        for (centered, end, before_space) in [(true, 2413, 2412), (false, 2325, 2324)] {
            assert_eq!(dots(origin(&["春", "夏"], 2, centered)), end);
            for text in [&["春", "夏", "　"][..], &["春", "夏", "　", "　"][..]] {
                assert_eq!(dots(origin(text, text.len(), centered)), before_space);
                let mut closed = text.to_vec();
                closed.push("秋");
                assert_eq!(dots(origin(&closed, text.len(), centered)), before_space);
            }
        }
    }

    #[test]
    fn scaled_mincho_runs_share_a_device_face_but_keep_different_design_advances() {
        // Windows Word 16.0.19127.20936, 600 dpi. Both runs request a
        // 41-dot average width. Their design pitches are 125 and 126 units.
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        for (scale, units, expected) in [
            (0.98, 125.0, [0, 81, 162, 244, 325, 406, 488, 569]),
            (0.99, 126.0, [0, 82, 164, 246, 328, 410, 492, 574]),
        ] {
            let pitch = (10.0 / 0.75) * units / 128.0;
            let glyphs = (0..8).map(|i| PrintGlyph {
                text: "春",
                offset_px: f64::from(i) * pitch,
                descriptor: "10pt 'MS Mincho'",
                starts_run: i == 0,
                spacing: PrintSpacing::default().with_character_scale(scale),
            });
            let origins = page
                .glyph_origins(0.0, 8.0 * pitch, PrintAlignment::Start, glyphs)
                .unwrap();
            assert_eq!(origins.len(), expected.len());
            for (x, dot) in origins.iter().zip(expected) {
                assert_eq!((x * DOTS_PER_PX).round() as i32, dot);
            }
        }
    }

    #[test]
    fn overstrike_uses_the_rounding_origin_and_instruction_order() {
        let page = PrintPage::new(816., 1056.).unwrap();
        // Word EMF, 600 dpi. Input widths are half-points. The two
        // identical 10.5pt characters change sides after a longer prefix.
        for (prefix, a, b, xa, xb, after) in [
            (18i32, 44i32, 18i32, 0, 54, 183),
            (20, 27, 20, 0, 14, 113),
            (40, 27, 20, 0, 14, 113),
            (20, 20, 31, 23, -1, 129),
            (21, 21, 21, 0, 1, 88),
            (21, 31, 21, 0, 21, 129),
            (42, 21, 21, 0, -1, 88),
            (42, 31, 21, 0, 20, 129),
            (21, 21, 14, 0, 14, 88),
            (63, 21, 40, 39, 0, 167),
        ] {
            let before = f64::from(prefix) * 2. / 3.;
            let end = before + f64::from(a.max(b)) * 2. / 3.;
            for text_first in [true, false] {
                let order = if text_first { [a, b] } else { [b, a] };
                let (positions, following) = page.enclosure_origins(
                    0.,
                    before,
                    end,
                    order.map(|v| v as f32 / 2.),
                    text_first,
                );
                let dot = |px: f64| (px * DOTS_PER_PX).round() as i32 - (prefix * 25 + 3) / 6;
                let expected = if text_first { [xa, xb] } else { [xb, xa] };
                assert_eq!(positions.map(dot), expected);
                assert_eq!(
                    following.column_dot(end) as i32 - (prefix * 25 + 3) / 6,
                    after
                );
            }
        }
    }

    #[test]
    fn consecutive_inline_shapes_discard_each_fractional_dot() {
        let px = |extra: f64| inline_shape_advance_px((304_800.0 + extra) / 9525.0);
        assert_eq!(px(1270.0), 200.0 / DOTS_PER_PX);
        assert_eq!(px(1524.0), 201.0 / DOTS_PER_PX);
        assert_eq!(px(1905.0) * 4.0, 804.0 / DOTS_PER_PX);
    }

    #[test]
    fn proportional_body_distributes_subpixel_gaps_separately_from_glyph_advances() {
        let page = PrintPage::new(816., 1056.)
            .unwrap()
            .with_device_metrics(|_, _, _, em, _, _| {
                Some(DeviceGlyph {
                    pdf_width: None,
                    width_em: 1.,
                    advance_dots: f64::from(em),
                    kerning_em: 0.,
                    has_latin_positioning: true,
                })
            });
        for (twips, expected) in [
            (8008., [834, 1251, 1584, 1918, 2502, 2919, 3253]),
            (8088., [842, 1263, 1600, 1937, 2527, 2948, 3285]),
        ] {
            let width = twips / 15.;
            let em = 10. / 0.75;
            let advance = (width - em) / 39.;
            let origins = page
                .glyph_origins(
                    0.,
                    width,
                    PrintAlignment::Justified {
                        right: width,
                        fill_cell: false,
                        fill_characters: false,
                    },
                    (0..40).map(|i| PrintGlyph {
                        text: "海",
                        offset_px: f64::from(i) * advance,
                        descriptor: "10pt 'ＭＳ Ｐ明朝', serif",
                        starts_run: i == 0,
                        spacing: PrintSpacing::default(),
                    }),
                )
                .unwrap();
            let actual = [10, 15, 19, 23, 30, 35, 39]
                .map(|i: usize| (origins[i] * DOTS_PER_PX).round() as i32);
            assert_eq!(actual, expected, "{twips}");
        }
    }

    #[test]
    fn proportional_blank_missing_from_subset_keeps_print_origins() {
        let base = PrintPage::new(816., 1056.).unwrap();
        let full = base.with_device_metrics(|_, _, _, em, ch, _| {
            let width_em = if ch == '　' { 1360.0 / 2048.0 } else { 1.0 };
            Some(DeviceGlyph {
                pdf_width: None,
                width_em,
                advance_dots: (f64::from(em) * width_em).round(),
                kerning_em: 0.0,
                has_latin_positioning: true,
            })
        });
        let subset = base.with_device_metrics(|_, _, _, em, ch, _| {
            (ch != '　').then_some(DeviceGlyph {
                pdf_width: None,
                width_em: 1.0,
                advance_dots: f64::from(em),
                kerning_em: 0.0,
                has_latin_positioning: true,
            })
        });
        let origins = |page: PrintPage| {
            page.glyph_origins(
                96.0,
                37.296875,
                PrintAlignment::Start,
                [("１", 0.0), ("　", 14.0), ("朝", 23.296875)]
                    .into_iter()
                    .map(|(text, offset_px)| PrintGlyph {
                        text,
                        offset_px,
                        descriptor: "10.5pt 'Meiryo UI', sans-serif",
                        starts_run: offset_px == 0.0,
                        spacing: PrintSpacing::default(),
                    }),
            )
            .unwrap()
        };
        assert_eq!(origins(subset), origins(full));
        assert_eq!(origins(subset.for_pdf()), origins(full.for_pdf()));
    }

    #[test]
    fn justified_proportional_cell_shares_space_with_script_gaps() {
        // Word 16.0.19127, Meiryo UI 10 pt, 4090 twips. The table
        // wrapper gave all the extra width to the ordinary word space.
        fn text_units(ch: char) -> f64 {
            match ch {
                'A' => 1388.0,
                'B' => 1378.0,
                'C' => 1377.0,
                ' ' => 696.0,
                _ => 2048.0,
            }
        }
        let page =
            PrintPage::new(816.0, 1056.0)
                .unwrap()
                .with_device_metrics(|_, _, _, _, ch, _| {
                    let width_em = text_units(ch) / 2048.0;
                    Some(DeviceGlyph {
                        pdf_width: None,
                        width_em,
                        advance_dots: (83.0 * width_em).round(),
                        kerning_em: 0.0,
                        has_latin_positioning: true,
                    })
                });
        let width = 4090.0 / 15.0;
        let em = 10.0 / 0.75;
        let line = "春夏秋冬山A BC星空山川海星空山川海星空";
        let mut offset = 0.0;
        let glyphs = line.char_indices().map(|(i, ch)| {
            let start = offset;
            let advance = match ch {
                ' ' => {
                    width
                        - em * (17.5
                            + (text_units('A') + text_units('B') + text_units('C')) / 2048.0)
                }
                '山' if i == 12 => em * 1.25,
                'C' => em * (0.25 + text_units(ch) / 2048.0),
                _ => em * text_units(ch) / 2048.0,
            };
            offset += advance;
            PrintGlyph {
                text: &line[i..i + ch.len_utf8()],
                offset_px: start,
                descriptor: "10pt 'Meiryo UI', sans-serif",
                starts_run: matches!(i, 0 | 15 | 19),
                spacing: PrintSpacing {
                    auto_latin: true,
                    auto_digits: true,
                    balanced: true,
                    ..Default::default()
                },
            }
        });
        let origins = page
            .glyph_origins(
                0.0,
                width,
                PrintAlignment::Justified {
                    right: width,
                    fill_cell: true,
                    fill_characters: false,
                },
                glyphs,
            )
            .unwrap();
        let dots = |i: usize| (origins[i] * DOTS_PER_PX).round() as i32;
        assert_eq!(
            [dots(4), dots(5), dots(7), dots(8), dots(9)],
            [333, 454, 553, 609, 704]
        );
    }

    #[test]
    fn windows_print_rounds_counter_space_padding_separately() {
        // Word 16.0.19127.20936, footer-times-plain-both. The live digits
        // are 12 pt. The separator is 10 pt. Each of its 34-dot cells
        // combines a 21-dot space with 13 dots of padding. Rounding the
        // combined advance instead loses one dot on each side of the slash.
        let page = PrintPage::new(816.0, 1056.0)
            .unwrap()
            .in_column(96.0, 0.0)
            .with_device_metrics(|_, _, _, em, ch, _| {
                let width_em = match ch {
                    '1' => 0.5,
                    ' ' => 0.25,
                    '/' => 569.0 / 2048.0,
                    _ => return None,
                };
                Some(DeviceGlyph {
                    pdf_width: None,
                    width_em,
                    advance_dots: (f64::from(em) * width_em).round(),
                    kerning_em: 0.0,
                    has_latin_positioning: true,
                })
            });
        let line = "1 / 1";
        let unit = 10.0 * 4.0 / 3.0 / 2048.0;
        let cell = unit * 821.0;
        let slash = unit * 569.0;
        let last = 8.0 + 2.0 * cell + slash;
        let offsets = [0.0, 8.0, 8.0 + cell, last - cell, last];
        let glyphs = line.char_indices().map(|(i, ch)| PrintGlyph {
            text: &line[i..i + 1],
            offset_px: offsets[i],
            descriptor: if ch == '1' {
                "12pt Times New Roman"
            } else {
                "10pt Times New Roman"
            },
            starts_run: matches!(i, 0 | 1 | 4),
            spacing: PrintSpacing {
                balanced: true,
                latin_east_asia: ch != '1',
                page_counter_space: ch == ' ',
                ..Default::default()
            },
        });
        let origins = page
            .glyph_origins(96.0, last + 8.0, PrintAlignment::Start, glyphs)
            .unwrap();
        let dots = [0, 2, 4].map(|i| (origins[i] * DOTS_PER_PX).round() as i32);
        assert_eq!(dots, [600, 684, 741]);
    }

    #[test]
    fn balanced_justification_uses_the_average_width_for_the_last_space() {
        // Word 16.0.19127.20936, Arial 9 pt, 2,022 and 2,034 twips, followed by
        // another word that wraps. The trailing blank participates in
        // printer rounding even though it carries no justification.
        let start = 2420.0 / 15.0;
        let page = PrintPage::new(960.0, 1152.0)
            .unwrap()
            .in_column(start, 0.0)
            .with_device_metrics(|_, _, _, _, ch, _| {
                let width_em = if ch == 'v' { 0.5 } else { 569.0 / 2048.0 };
                Some(DeviceGlyph {
                    pdf_width: None,
                    width_em,
                    advance_dots: (75.0 * width_em).round(),
                    kerning_em: 0.0,
                    has_latin_positioning: true,
                })
            });
        let line = "v ".repeat(13);
        // Each row is the column width and right indent in twips,
        // followed by the final visible origin with balancing off/on
        // and the first trailing space in 600 dpi device dots.
        for (column, indent, plain, balanced_last, end) in [
            (10660.0, 8638.0, 1814, 1814, 1851),
            (10659.0, 8637.0, 1814, 1813, 1850),
            (10660.0, 8626.0, 1819, 1818, 1855),
        ] {
            let width = (column - indent) / 15.0;
            let space = (width - 13.0 * 6.0) / 12.0;
            let right = justified_right_edge_px(start, start + width, indent / 15.0);
            for (balanced, last) in [(false, plain), (true, balanced_last)] {
                let glyphs = line.char_indices().map(|(i, ch)| PrintGlyph {
                    text: &line[i..i + 1],
                    offset_px: (i / 2) as f64 * (6.0 + space) + if ch == ' ' { 6.0 } else { 0.0 },
                    descriptor: "9pt Arial",
                    starts_run: i == 0,
                    spacing: PrintSpacing {
                        balanced,
                        word_spaces_only: true,
                        ..Default::default()
                    },
                });
                let origins = page
                    .glyph_origins(
                        start,
                        width + 569.0 * 12.0 / 2048.0,
                        PrintAlignment::Justified {
                            right,
                            fill_cell: false,
                            fill_characters: false,
                        },
                        glyphs,
                    )
                    .unwrap();
                let tail: Vec<_> = origins[24..]
                    .iter()
                    .map(|x| (x * DOTS_PER_PX).round() as i32)
                    .collect();
                assert_eq!(tail, [last, end], "{column} {indent} {balanced}");
            }
        }
    }

    #[test]
    fn latin_justification_excludes_repeated_trailing_spaces() {
        // Word 16.0.19127, Arial 9 pt, 1030 twips. The wrap stage shared
        // the expansion with the first of the two trailing spaces.
        fn units(ch: char) -> f64 {
            if ch == 'a' {
                1139.0
            } else {
                569.0
            }
        }
        let start = 1701.0 / 15.0;
        let width = 1030.0 / 15.0;
        let page = PrintPage::new(816.0, 1056.0)
            .unwrap()
            .in_column(start, 0.0)
            .with_device_metrics(|_, _, _, _, ch, _| {
                let width_em = units(ch) / 2048.0;
                Some(DeviceGlyph {
                    pdf_width: None,
                    width_em,
                    advance_dots: (75.0 * width_em).round(),
                    kerning_em: 0.0,
                    has_latin_positioning: true,
                })
            });
        let line = "aa aa aa aa.  ";
        let natural = line
            .trim_end()
            .chars()
            .map(|c| units(c) * 12.0 / 2048.0)
            .sum::<f64>();
        let extra = (width - natural) / 4.0;
        let mut offset = 0.0;
        let glyphs = line.char_indices().map(|(i, ch)| {
            let origin = offset;
            offset += units(ch) * 12.0 / 2048.0;
            if ch == ' ' && i + 1 < line.len() {
                offset += extra;
            }
            PrintGlyph {
                text: &line[i..i + 1],
                offset_px: origin,
                descriptor: "9pt Arial",
                starts_run: i == 0,
                spacing: PrintSpacing {
                    word_spaces_only: true,
                    ..Default::default()
                },
            }
        });
        let origins = page
            .glyph_origins(
                start,
                width + 2.0 * units(' ') * 12.0 / 2048.0,
                PrintAlignment::Justified {
                    right: start + width,
                    fill_cell: false,
                    fill_characters: false,
                },
                glyphs,
            )
            .unwrap();
        let dots: Vec<_> = origins[..line.trim_end().len()]
            .iter()
            .map(|x| (x * DOTS_PER_PX).round() as i32)
            .collect();
        assert_eq!(
            dots,
            [709, 751, 793, 818, 860, 902, 926, 968, 1010, 1035, 1076, 1118]
        );
    }

    #[test]
    fn windows_print_kern_side_follows_the_east_asian_language() {
        use crate::line_wrap::PunctuationLanguage::*;
        // Word 16.0.19127 prints the second stop of 山。（空山。「空
        // at dot 895 for zh-CN and 894 for zh-TW in 10.5 pt MS Mincho.
        for (language, stops, colons) in [
            (Japanese, true, false),
            (SimplifiedChinese, true, true),
            (TraditionalChinese, false, false),
        ] {
            let spacing = PrintSpacing {
                pair_kerning: true,
                punctuation_language: Some(language),
                ..Default::default()
            };
            for stop in ["。", "、", "．", "，"] {
                assert_eq!(spacing.kern_after_mark(stop), stops);
            }
            for colon in ["：", "；"] {
                assert_eq!(spacing.kern_after_mark(colon), colons);
            }
            assert!(spacing.kern_after_mark("）"));
            assert!(!spacing.kern_after_mark("「"));
        }
    }

    #[test]
    fn arial_unicode_fallback_measures_the_multiplication_sign() {
        let page =
            PrintPage::new(816.0, 1056.0)
                .unwrap()
                .with_device_metrics(|family, _, _, _, ch, _| {
                    (family == "Arial" && ch == '×').then_some(DeviceGlyph {
                        width_em: 1196.0 / 2048.0,
                        advance_dots: 51.0,
                        pdf_width: None,
                        kerning_em: 0.0,
                        has_latin_positioning: true,
                    })
                });
        let advance = 14.0 * 1196.0 / 2048.0;
        let glyphs = [0.0, advance].into_iter().map(|offset_px| PrintGlyph {
            text: "×",
            descriptor: "10.5pt 'Arial Unicode MS', 'Arial', sans-serif",
            offset_px,
            spacing: PrintSpacing::default(),
            starts_run: offset_px == 0.0,
        });
        let x = page
            .glyph_origins(96.0, advance * 2.0, PrintAlignment::Start, glyphs)
            .unwrap();
        assert_eq!(((x[1] - x[0]) * DOTS_PER_PX).round(), 51.0);
    }

    #[test]
    fn proportional_ms_faces_bold_the_regular_outline_in_design_and_device_units() {
        let page =
            PrintPage::new(816.0, 1056.0)
                .unwrap()
                .with_device_metrics(|_, bold, _, em, _, _| {
                    assert!(!bold);
                    Some(DeviceGlyph {
                        width_em: 1.0,
                        advance_dots: f64::from(em),
                        pdf_width: None,
                        kerning_em: 0.0,
                        has_latin_positioning: true,
                    })
                });
        for descriptor in [
            "bold 12pt 'MS PGothic', sans-serif",
            "bold 12pt 'ＭＳ Ｐ明朝', serif",
        ] {
            let glyphs = (0..13).map(|i| PrintGlyph {
                descriptor,
                text: "青",
                offset_px: 16.0 * f64::from(i),
                spacing: PrintSpacing::default(),
                starts_run: i == 0,
            });
            let x = page
                .glyph_origins(96.0, 208.0, PrintAlignment::Start, glyphs)
                .unwrap();
            assert_eq!(
                [1, 2, 4, 8, 12].map(|i: usize| ((x[i] - x[0]) * DOTS_PER_PX).round() as i32),
                [101, 201, 402, 804, 1205]
            );
        }
    }

    #[test]
    fn left_balanced_stop_rounds_a_quarter_cell_before_distributing_the_edge() {
        use unicode_segmentation::UnicodeSegmentation as _;
        let margin = 1701. / 15.;
        let page = PrintPage::new(11906. / 15., 16838. / 15.)
            .unwrap()
            .in_column(margin, 420. / 15.);
        let mut x = 0.;
        let glyphs =
            "山山山山山山山山山山、雨雨雨雨雨雨雨雨雨（aaa湖森森、川川川川川、bb-ccc、dd、"
                .graphemes(true)
                .enumerate()
                .map(|(i, text)| {
                    let offset_px = x;
                    x += match i {
                        0..=19 | 24..=32 => 14.02096,
                        20 | 33 | 40 => 14.007273,
                        23 => 13.3,
                        _ => 7.,
                    };
                    PrintGlyph {
                        text,
                        offset_px,
                        starts_run: matches!(i, 0 | 21 | 24 | 34 | 40 | 41 | 43),
                        descriptor: "10.50pt 'MS Mincho', serif",
                        spacing: PrintSpacing {
                            balanced: true,
                            legacy: true,
                            auto_latin: true,
                            auto_digits: true,
                            pair_kerning: true,
                            ..Default::default()
                        },
                    }
                });
        let origins = page
            .glyph_origins(margin + 28., 8084. / 15., PrintAlignment::Start, glyphs)
            .unwrap();
        assert_eq!(
            [3, 14, 21, 23, 24, 25, 33, 40, 43]
                .map(|i: usize| (origins[i] * DOTS_PER_PX).round() as i32),
            [1147, 2110, 2723, 2810, 2876, 2965, 3673, 4029, 4208]
        );
    }

    #[test]
    fn tiny_justification_gaps_accumulate_across_balanced_full_cells() {
        let margin = 1701.0 / 15.;
        let width = 8504.0 / 15.;
        let page = PrintPage::new(11906. / 15., 16838. / 15.)
            .unwrap()
            .in_column(margin, 629. / 15.);
        let pitch = 10. * (96. / 72.);
        // 40 full and four half cells plus half a cell before the digits.
        let gap = (width - 42.5 * pitch) / 41.;
        assert!(gap > 0. && gap < pitch / 2048.);
        let mut x = 0.;
        let glyphs = (0..44).map(|i| {
            let offset_px = x;
            x += match i {
                0 | 3 => pitch * 0.5 + gap,
                41 => pitch * 1.5,
                42 | 43 => pitch * 0.5,
                _ => pitch + gap,
            };
            PrintGlyph {
                text: match i {
                    0 => "(",
                    2 => "１",
                    3 => ")",
                    4 => "　",
                    13 | 32 => "、",
                    42 => "7",
                    43 => "8",
                    _ => "海",
                },
                descriptor: "10.00pt 'MS Mincho', serif",
                starts_run: matches!(i, 0 | 1 | 3 | 4 | 42),
                spacing: PrintSpacing {
                    balanced: true,
                    auto_digits: true,
                    auto_latin: true,
                    ..Default::default()
                },
                offset_px,
            }
        });
        let origins = page
            .glyph_origins(
                margin,
                width,
                PrintAlignment::Justified {
                    right: margin + width,
                    fill_cell: false,
                    fill_characters: false,
                },
                glyphs,
            )
            .unwrap();
        assert_eq!(
            [4, 11, 15, 22, 32, 40, 42, 43]
                .map(|k: usize| (origins[k] * DOTS_PER_PX).round() as i32),
            [959, 1542, 1876, 2460, 3294, 3962, 4170, 4211]
        );
    }

    #[test]
    fn centred_final_mark_uses_its_outer_quarter_before_inner_commas() {
        let margin = 1134. / 15.;
        let width = 9639. / 15.;
        let page = PrintPage::new(11907. / 15., 16840. / 15.)
            .unwrap()
            .in_column(margin, 0.);
        let descriptor = "10.5pt 'MS Mincho', serif";
        let grid_px = -4251.0 / UNITS_PER_PX;
        let half = (14. + grid_px) * 0.5;
        let pitch =
            2. * half + crate::line_metrics::word_windows_cjk_extra_advances_px(descriptor)[0];
        let shrink = (51. * pitch + 2. * half - width) / 5.;
        let mut offset = 0.;
        let glyphs = (0..53).map(|i| {
            let offset_px = offset;
            offset += match i {
                1 | 2 => half,
                13 | 29 => pitch - 2. * shrink,
                51 => pitch - shrink,
                _ => pitch,
            };
            PrintGlyph {
                text: match i {
                    0 => "９",
                    1 | 2 => " ",
                    13 | 29 => "、",
                    52 => "・",
                    _ => "水",
                },
                descriptor,
                starts_run: matches!(i, 0 | 1 | 3 | 30),
                spacing: PrintSpacing {
                    pair_kerning: true,
                    balanced: true,
                    grid_px,
                    justify_grid: true,
                    east_asian_hint: true,
                    ..Default::default()
                },
                offset_px,
            }
        });
        let x = page
            .glyph_origins(
                margin,
                width,
                PrintAlignment::Justified {
                    right: margin + width,
                    fill_cell: false,
                    fill_characters: false,
                },
                glyphs,
            )
            .unwrap();
        assert_eq!(
            [13, 14, 29, 30, 51, 52].map(|k: usize| (x[k] * DOTS_PER_PX).round() as i32),
            [1419, 1471, 2654, 2707, 4362, 4428]
        );
    }

    #[test]
    fn balanced_grid_expands_after_sharing_a_punctuation_blank() {
        let left = 1134.0 / 15.0;
        let width = 9639.0 / 15.0;
        let page = PrintPage::new(11907.0 / 15.0, 16840.0 / 15.0)
            .unwrap()
            .in_column(left, 0.0);
        let descriptor = "10.5pt 'MS Mincho', serif";
        let grid_px = -4251.0 / UNITS_PER_PX;
        let half = (14.0 + grid_px) * 0.5;
        let pitch =
            2.0 * half + crate::line_metrics::word_windows_cjk_extra_advances_px(descriptor)[0];
        let step = pitch + (width + half - 51.0 * pitch) / 50.0;
        for (at, pair, indices, expected) in [
            (
                0,
                ["（", "「"],
                [0, 1, 2, 9, 38, 50],
                [472, 513, 592, 1149, 3457, 4411],
            ),
            (
                45,
                ["。", "）"],
                [0, 9, 38, 45, 46, 50],
                [472, 1188, 3497, 4054, 4094, 4411],
            ),
        ] {
            let glyphs = (0..51).map(|i| PrintGlyph {
                descriptor,
                text: if i == at {
                    pair[0]
                } else if i == at + 1 {
                    pair[1]
                } else {
                    "海"
                },
                spacing: PrintSpacing {
                    pair_kerning: true,
                    balanced: true,
                    grid_px,
                    justify_grid: true,
                    ..Default::default()
                },
                offset_px: f64::from(i) * step - if i > at { half } else { 0.0 },
                starts_run: i == 0,
            });
            let v = page
                .glyph_origins(
                    left,
                    width,
                    PrintAlignment::Justified {
                        right: left + width,
                        fill_cell: false,
                        fill_characters: false,
                    },
                    glyphs,
                )
                .unwrap();
            assert_eq!(
                indices.map(|i: usize| (v[i] * DOTS_PER_PX).round() as i32),
                expected
            );
        }
    }

    #[test]
    fn balanced_grid_uses_the_printed_pitch_for_punctuation_pairs() {
        let margin = 1134.0 / 15.0;
        let indent = 189.0 / 15.0;
        let left = margin + indent;
        let width = 9450.0 / 15.0;
        let page = PrintPage::new(11907.0 / 15.0, 16840.0 / 15.0)
            .unwrap()
            .in_column(margin, indent);
        let descriptor = "10.5pt 'MS Mincho', serif";
        let grid_px = -4251.0 / UNITS_PER_PX;
        let half = (14.0 + grid_px) * 0.5;
        let pitch =
            2.0 * half + crate::line_metrics::word_windows_cjk_extra_advances_px(descriptor)[0];
        let cut = (51.0 * pitch - 2.0 * half - width) / 4.0;
        let mut offset = 0.0;
        let glyphs = (0..51).map(|i| {
            let offset_px = offset;
            offset += pitch
                - match i {
                    1 | 2 => half,
                    3 | 5 | 8 | 10 => cut,
                    _ => 0.0,
                };
            PrintGlyph {
                descriptor,
                text: match i {
                    1 => "。",
                    2 => "）",
                    3 | 5 | 8 | 10 => "、",
                    _ => "春",
                },
                spacing: PrintSpacing {
                    pair_kerning: true,
                    balanced: true,
                    grid_px,
                    justify_grid: true,
                    ..Default::default()
                },
                offset_px,
                starts_run: i == 0,
            }
        });
        let v = page
            .glyph_origins(
                left,
                width,
                PrintAlignment::Justified {
                    right: left + width,
                    fill_cell: false,
                    fill_characters: false,
                },
                glyphs,
            )
            .unwrap();
        assert_eq!(
            [0, 1, 2, 3, 7, 10, 11, 50].map(|i: usize| (v[i] * DOTS_PER_PX).round() as i32),
            [551, 630, 670, 709, 1023, 1258, 1335, 4409]
        );
    }

    #[test]
    fn host_measured_pairs_use_only_kerning_present_in_the_layout() {
        let page =
            PrintPage::new(816.0, 1056.0)
                .unwrap()
                .with_device_metrics(|_, _, _, _, _, next| {
                    Some(DeviceGlyph {
                        pdf_width: Some(500),
                        width_em: 0.5,
                        advance_dots: 50.0,
                        kerning_em: if next == Some('V') { -0.05 } else { 0.0 },
                        has_latin_positioning: true,
                    })
                });
        for (advance, dots) in [(8.0, 50.0), (7.2, 45.0), (6.72, 42.0)] {
            let positions = page
                .glyph_origins(
                    96.0,
                    advance + 8.0,
                    PrintAlignment::Start,
                    [("A", 0.0), ("V", advance)]
                        .into_iter()
                        .map(|(text, offset_px)| PrintGlyph {
                            spacing: PrintSpacing::default().for_run(0.0, false, false, true),
                            text,
                            offset_px,
                            descriptor: "12pt 'Document Font', sans-serif",
                            starts_run: offset_px == 0.0,
                        }),
                )
                .unwrap();
            assert_eq!(((positions[1] - positions[0]) * DOTS_PER_PX).round(), dots);
        }
    }

    #[test]
    fn aptos_subset_without_gpos_retains_the_layout_pair() {
        // Word 16.0.19127.20936, positive-kern-bold-s13p5-V48-m14:
        // the embedded face contains the outline but drops the +22 pair.
        let page = PrintPage::new(1152.0, 16838.0 / 15.0)
            .unwrap()
            .with_device_metrics(|_, _, _, _, _, _| {
                Some(DeviceGlyph {
                    pdf_width: Some(601),
                    width_em: 1230.0 / 2048.0,
                    advance_dots: 68.0,
                    kerning_em: 0.0,
                    has_latin_positioning: false,
                })
            });
        let step = 18.0 * 1252.0 / 2048.0;
        let origins = |page: PrintPage| {
            page.glyph_origins(
                96.0,
                47.0 * step + 18.0 * 1230.0 / 2048.0,
                PrintAlignment::Start,
                (0..48).map(|i| PrintGlyph {
                    spacing: PrintSpacing::default().for_run(0.0, false, false, true),
                    text: "V",
                    offset_px: f64::from(i) * step,
                    descriptor: "bold 13.50pt 'Aptos Display', sans-serif",
                    starts_run: i == 0,
                }),
            )
        };
        let screen = origins(page).unwrap();
        let device = |i: usize| ((screen[i] - screen[0]) * DOTS_PER_PX).round();
        assert_eq!([device(1), device(5), device(6)], [69.0, 345.0, 413.0]);
        let pdf = origins(page.for_pdf()).unwrap();
        assert_eq!((pdf[47] * 0.75) as f32, 459.545_04_f32);
    }

    #[test]
    fn windows_fixed_spaces_use_the_same_print_cells_as_word() {
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        let em = 9.5 / 0.75;
        for (space, cells, dots) in [
            ("\u{2001}", 1.0, [0, 79, 158, 237, 316, 395, 474]),
            ("\u{2002}", 0.5, [0, 79, 158, 237, 277, 356, 435]),
            ("\u{2003}", 0.5, [0, 79, 158, 237, 277, 356, 435]),
            ("\u{a0}", 0.5, [0, 79, 158, 237, 277, 356, 435]),
        ] {
            let glyphs = ["森", "２", "川", space, "林", "林", "林"];
            let origins = page
                .glyph_origins(
                    96.0,
                    (6.0 + cells) * em,
                    PrintAlignment::Start,
                    glyphs.into_iter().enumerate().map(|(i, text)| PrintGlyph {
                        spacing: PrintSpacing::default(),
                        text,
                        offset_px: (i as f64 - if i > 3 { 1.0 - cells } else { 0.0 }) * em,
                        descriptor: "9.50pt 'MS Mincho', serif",
                        starts_run: i == 0,
                    }),
                )
                .unwrap();
            let actual: Vec<_> = origins
                .iter()
                .map(|x| (x * DOTS_PER_PX).round() as i32 - 600)
                .collect();
            assert_eq!(actual, dots, "{space:?}");
        }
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
    fn partially_compressed_final_bracket_keeps_the_unused_part_of_its_blank() {
        // Windows Word 16.0.19127.20936, 42 full cells and a closing quote.
        // Moving the margin by less than two points changes the last device advance.
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        let em = 10.0 / 0.75;
        for (width, expected) in [(8571.0, 3499), (8543.0, 3500), (8501.0, 3499)] {
            let origins = page
                .glyph_origins(
                    0.0,
                    42.5 * em,
                    PrintAlignment::TerminalStop {
                        right: width / 15.0,
                        compress: true,
                        bracket_first: true,
                        legacy: true,
                        soft_wrap: true,
                    },
                    (0..43).map(|i| PrintGlyph {
                        spacing: PrintSpacing::default(),
                        text: if i == 42 { "」" } else { "春" },
                        offset_px: f64::from(i) * em,
                        descriptor: "10pt 'MS Mincho', serif",
                        starts_run: i == 0,
                    }),
                )
                .unwrap();
            assert_eq!((origins[41] * DOTS_PER_PX).round() as i32, 3416);
            assert_eq!((origins[42] * DOTS_PER_PX).round() as i32, expected);
        }
    }

    #[test]
    fn windows_print_justifies_a_cell_before_trailing_ideographic_spaces() {
        // A 6645-twip cell with 102-twip margins on each side. Word
        // extends the 34th full-width glyph to the edge, then prints
        // the two trailing spaces at their original 9pt advances.
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        let origins = page
            .glyph_origins(
                0.0,
                36.0 * 12.0,
                PrintAlignment::Justified {
                    right: 6441.0 / 15.0,
                    fill_cell: true,
                    fill_characters: false,
                },
                (0..36).map(|i| PrintGlyph {
                    spacing: PrintSpacing {
                        balanced: true,
                        ..Default::default()
                    },
                    text: if i >= 34 || matches!(i, 28 | 29 | 31 | 32) {
                        "　"
                    } else {
                        "春"
                    },
                    offset_px: f64::from(i) * 12.0,
                    descriptor: "9pt 'MS Mincho', serif",
                    starts_run: i == 0,
                }),
            )
            .unwrap();
        let dots = |i: usize| (origins[i] * DOTS_PER_PX).round() as i32;
        assert_eq!(
            [dots(0), dots(33), dots(34), dots(35)],
            [0, 2609, 2684, 2759]
        );
    }

    #[test]
    fn fixed_grid_keeps_leading_spaces_and_expands_before_a_half_cell_ending() {
        // Word 16.0.19127.20936, compatibility mode 15. The adjacent
        // spaces after the number can expand. The initial ones cannot.
        let origins = |text: &str, width: f64, grid: f64, balanced: bool| {
            let page = PrintPage::new(816.0, 1056.0).unwrap();
            let pitch = 14.0 + 2.0 * (grid / 2.0).floor() / UNITS_PER_PX;
            let spacing = PrintSpacing {
                grid_px: grid / UNITS_PER_PX,
                balanced,
                justify_grid: grid != 0.0,
                ..Default::default()
            };
            let mut offset = 0.0;
            let glyphs: Vec<_> = text
                .char_indices()
                .map(|(i, c)| {
                    let start = offset;
                    offset += if c.is_ascii() { pitch / 2.0 } else { pitch };
                    PrintGlyph {
                        spacing,
                        text: &text[i..i + c.len_utf8()],
                        starts_run: i == 0,
                        offset_px: start,
                        descriptor: "10.5pt 'MS Mincho', serif",
                    }
                })
                .collect();
            page.glyph_origins(
                0.0,
                offset,
                PrintAlignment::Justified {
                    right: width / 15.0,
                    fill_cell: true,
                    fill_characters: false,
                },
                glyphs.into_iter(),
            )
            .unwrap()
        };
        let blanks = origins(
            &format!("  (7)  {}", "海".repeat(32)),
            6772.0,
            -4251.0,
            true,
        );
        let digits = origins(
            &format!("春海77山8{}77", "風".repeat(25)),
            6500.0,
            0.0,
            true,
        );
        let plain = origins(
            &format!(" １ {} 空空", "春".repeat(44)),
            10214.0,
            0.0,
            false,
        );
        assert_eq!(
            [1, 2, 3, 17, 31, 46, 47, 48, 49]
                .map(|i: usize| (plain[i] * DOTS_PER_PX).round() as i32),
            [44, 132, 182, 1407, 2633, 3946, 4034, 4083, 4170]
        );
        assert_eq!(
            [1, 2, 5, 6, 7, 8, 9, 21, 38].map(|i: usize| (blanks[i] * DOTS_PER_PX).round() as i32),
            [40, 79, 198, 249, 299, 378, 457, 1403, 2743]
        );
        assert_eq!(
            [1, 4, 6, 7, 10, 20, 30, 31, 32]
                .map(|i: usize| (digits[i] * DOTS_PER_PX).round() as i32),
            [89, 267, 401, 490, 757, 1645, 2533, 2622, 2665]
        );
    }

    #[test]
    fn justified_fixed_face_space_is_measured_before_sharing_the_extra_width() {
        use crate::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let margin = 1701. / 15.;
        let width = 8504. / 15.;
        let page = PrintPage::new(11906. / 15., 16838. / 15.)
            .unwrap()
            .in_column(margin, 0.);
        let glyphs = (0..43).map(|i| PrintGlyph {
            text: match i {
                0 => "３",
                1 => " ",
                _ => "森",
            },
            starts_run: i <= 2,
            offset_px: (200. * f64::from(i) - if i > 1 { 96. } else { 0. }) / 15.,
            descriptor: "10pt 'HGMaruGothicMPRO', sans-serif",
            spacing: PrintSpacing {
                legacy: true,
                balanced: true,
                auto_digits: true,
                ..Default::default()
            },
        });
        let result = page.glyph_origins(
            margin,
            width,
            PrintAlignment::Justified {
                right: margin + width,
                fill_cell: false,
                fill_characters: false,
            },
            glyphs,
        );
        set_word_layout_platform(previous);
        let origins = result.unwrap();
        assert_eq!(
            [0, 2, 3, 5, 10, 18, 23, 31, 39, 40, 41, 42]
                .map(|i: usize| (origins[i] * DOTS_PER_PX).round() as i32),
            [709, 834, 917, 1084, 1501, 2168, 2585, 3252, 3920, 4003, 4086, 4169]
        );
    }

    #[test]
    fn legacy_balanced_numbers_recover_a_gap_before_splitting_punctuation_blanks() {
        let margin = 1701. / 15.;
        let right = margin + 8504. / 15.;
        let page = PrintPage::new(11906. / 15., 16838. / 15.)
            .unwrap()
            .in_column(margin, 0.);
        let mut offset = 0.;
        let glyphs = (0..44).map(|i| {
            let start = offset;
            // The wrapped layout has spent one script gap and 23 twips
            // from each punctuation blank. Word uses all four gaps for
            // print and shares 96 twips across the comma and the bracket.
            offset += match i {
                0 => 250.,
                1 | 32 => 100.,
                2 | 33 => 150.,
                13 | 29 => 177.,
                _ => 200.,
            };
            PrintGlyph {
                text: match i {
                    1 | 2 | 32 | 33 => "1",
                    4 => "　",
                    13 => "、",
                    30 => "（",
                    _ => "森",
                },
                starts_run: matches!(i, 0 | 1 | 3 | 5 | 30 | 32 | 34),
                offset_px: start / 15.,
                descriptor: "10pt 'MS Mincho', serif",
                spacing: PrintSpacing {
                    legacy: true,
                    balanced: true,
                    auto_digits: true,
                    ..Default::default()
                },
            }
        });
        let origins = page
            .glyph_origins(
                margin,
                right - margin,
                PrintAlignment::Justified {
                    right,
                    fill_cell: false,
                    fill_characters: false,
                },
                glyphs,
            )
            .unwrap();
        assert_eq!(
            [13, 14, 23, 29, 30, 31, 32, 33, 34, 41, 43]
                .map(|i: usize| (origins[i] * DOTS_PER_PX).round() as i32),
            [1750, 1813, 2563, 3063, 3126, 3210, 3314, 3356, 3419, 4002, 4168]
        );
    }

    #[test]
    fn balanced_number_before_a_legacy_bracket_takes_its_trailing_blank_first() {
        // Word 16.0.19127.20936 with alternative kinsoku. At 8504
        // twips only part of the closing bracket is needed. At 8433
        // the two opening marks share the remaining reduction.
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        let spacing = PrintSpacing {
            balanced: true,
            auto_digits: true,
            legacy: true,
            ..Default::default()
        };
        for (width, expected) in [
            (8504.0, [104, 167, 2499, 2583, 2833, 3416, 3499]),
            (8433.0, [104, 167, 2499, 2569, 2805, 3388, 3472]),
        ] {
            let right = width / 15.0;
            let mut offset = 0.0;
            let origins = page
                .glyph_origins(
                    0.0,
                    right,
                    PrintAlignment::TerminalStop {
                        right,
                        legacy: true,
                        bracket_first: true,
                        soft_wrap: true,
                        compress: true,
                    },
                    (0..43).map(|i| {
                        let start = offset;
                        let advance = match i {
                            0 => 250.0,
                            1 => 150.0,
                            30 | 33 => 200.0 - (8600.0 - width) / 2.0,
                            _ => 200.0,
                        };
                        offset += advance / 15.0;
                        PrintGlyph {
                            spacing,
                            text: match i {
                                1 => "7",
                                3 => "　",
                                31 => "（",
                                34 => "「",
                                42 => "」",
                                _ => "森",
                            },
                            descriptor: "10pt 'MS Mincho', serif",
                            starts_run: matches!(i, 0..=2),
                            offset_px: start,
                        }
                    }),
                )
                .unwrap();
            assert_eq!(
                [1, 2, 30, 31, 34, 41, 42]
                    .map(|i: usize| (origins[i] * DOTS_PER_PX).round() as i32),
                expected
            );
        }
    }

    #[test]
    fn balanced_grid_gives_adjacent_spaces_priority_before_a_terminal_stop() {
        // Word 16.0.19127.20936, 10.5 pt MS Mincho with a -4251 grid.
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        let em = 10.5 / 0.75;
        let pitch = em - 4252.0 / UNITS_PER_PX;
        let spacing = PrintSpacing {
            grid_px: -4251.0 / UNITS_PER_PX,
            balanced: true,
            justify_grid: true,
            auto_latin: true,
            auto_digits: true,
            ..PrintSpacing::default()
        };
        for soft_wrap in [false, true] {
            let mut offset = 0.0;
            let glyphs = (0..52).map(|i| {
                let start = offset;
                offset += if matches!(i, 1 | 2) {
                    pitch / 2.0
                } else {
                    pitch
                };
                PrintGlyph {
                    spacing,
                    text: match i {
                        0 => "２",
                        1 | 2 => " ",
                        51 => "。",
                        _ => "春",
                    },
                    starts_run: matches!(i, 0 | 1 | 3),
                    offset_px: start,
                    descriptor: "10.5pt 'MS Mincho', serif",
                }
            });
            let v = page
                .glyph_origins(
                    0.0,
                    51.0 * pitch,
                    PrintAlignment::TerminalStop {
                        right: 9639.0 / 15.0,
                        compress: true,
                        bracket_first: false,
                        legacy: false,
                        soft_wrap,
                    },
                    glyphs,
                )
                .unwrap();
            assert_eq!(
                [3, 4, 5, 51].map(|i: usize| (v[i] * DOTS_PER_PX).round() as i32),
                [192, 271, 350, 3977]
            );
        }
    }

    fn page_with_arial_space() -> PrintPage {
        // Inject the installed face's advance just as the Windows renderer
        // does. Without it the proportional space cannot be fitted.
        PrintPage::new(816.0, 1056.0)
            .unwrap()
            .with_device_metrics(|family, _, _, em, ch, _| {
                let width_em = 569.0 / 2048.0;
                (family == "Arial" && ch == ' ').then_some(DeviceGlyph {
                    pdf_width: None,
                    width_em,
                    advance_dots: (f64::from(em) * width_em).round(),
                    kerning_em: 0.0,
                    has_latin_positioning: true,
                })
            })
    }

    #[test]
    fn justification_preserves_a_kerned_stop_and_compresses_the_next_opening_mark() {
        // Word 16.0.19127, Yu Mincho. Compare 600 dpi origins on
        // either side of the dot boundary, including the next comma.
        let margin = 1701.0 / 15.0;
        let indent = 420.0 / 15.0;
        for (half_points, at, available, twips, expected) in [
            (
                21,
                28,
                8078.0,
                8030.0,
                [884, 3248, 3336, 3368, 3980, 4057, 4144],
            ),
            (
                21,
                28,
                8078.0,
                8045.0,
                [884, 3248, 3336, 3371, 3983, 4063, 4150],
            ),
            (
                21,
                28,
                8078.0,
                8077.0,
                [884, 3248, 3336, 3378, 3991, 4076, 4163],
            ),
            (
                21,
                28,
                8078.0,
                8078.0,
                [884, 3248, 3336, 3378, 3990, 4077, 4164],
            ),
            (
                21,
                28,
                8078.0,
                8079.0,
                [884, 3248, 3336, 3378, 3990, 4077, 4164],
            ),
            (
                21,
                28,
                8078.0,
                8082.0,
                [884, 3248, 3336, 3379, 3992, 4078, 4165],
            ),
            (
                18,
                13,
                12078.0,
                6929.0,
                [884, 1784, 1859, 1897, 3547, 3622, 3697],
            ),
            (
                19,
                28,
                12078.0,
                7312.0,
                [884, 3021, 3100, 3139, 3693, 3772, 3851],
            ),
            (
                21,
                14,
                12078.0,
                8082.0,
                [884, 2023, 2110, 2153, 3992, 4078, 4165],
            ),
            (
                23,
                10,
                12078.0,
                8843.0,
                [884, 1747, 1843, 1887, 4284, 4377, 4473],
            ),
            (
                18,
                1,
                12078.0,
                6930.0,
                [884, 884, 959, 996, 3547, 3622, 3697],
            ),
            (
                23,
                10,
                12078.0,
                8855.0,
                [884, 1747, 1843, 1890, 4286, 4382, 4478],
            ),
            (
                23,
                10,
                12078.0,
                8854.0,
                [884, 1747, 1843, 1890, 4286, 4382, 4478],
            ),
            (
                23,
                10,
                12078.0,
                8853.0,
                [884, 1747, 1843, 1890, 4286, 4381, 4477],
            ),
            (
                23,
                10,
                12078.0,
                8852.0,
                [884, 1747, 1843, 1889, 4286, 4381, 4477],
            ),
            (
                28,
                14,
                12078.0,
                10777.0,
                [884, 2401, 2517, 2575, 5025, 5141, 5257],
            ),
        ] {
            let page = PrintPage::new((available + 3822.0) / 15.0, 16840.0 / 15.0)
                .unwrap()
                .in_column(margin, indent);
            let size = f64::from(half_points) * 0.5;
            let name = format!("{size}pt 'Yu Mincho', serif");
            let descriptor = name.as_str();
            let half_cell = size * 2.0 / 3.0;
            let pitch = 2.0 * half_cell
                + crate::line_metrics::word_windows_cjk_extra_advances_px(descriptor)[0];
            let left = margin + indent;
            let right =
                justified_right_edge_px(margin, left + twips / 15.0, (available - twips) / 15.0);
            let width = right - left;
            let cut = (39.0 * pitch - half_cell - width) / 2.0;
            let expansion = (-2.0 * cut / 38.0).max(0.0);
            let cut = cut.max(0.0);
            for legacy in [false, true] {
                let mut offset = 0.0;
                let glyphs = (0..39).map(|i| {
                    let offset_px = offset;
                    offset += expansion
                        + match i {
                            n if n == at => pitch - half_cell - cut,
                            36 => pitch - cut,
                            _ => pitch,
                        };
                    PrintGlyph {
                        text: match i {
                            n if n == at => "。",
                            n if n == at + 1 => "（",
                            36 => "、",
                            _ => "山",
                        },
                        descriptor,
                        spacing: PrintSpacing {
                            pair_kerning: true,
                            legacy,
                            balanced: true,
                            ..Default::default()
                        },
                        offset_px,
                        starts_run: i == 0,
                    }
                });
                let x = page
                    .glyph_origins(
                        left,
                        width,
                        PrintAlignment::Justified {
                            right,
                            fill_cell: false,
                            fill_characters: false,
                        },
                        glyphs,
                    )
                    .unwrap();
                assert_eq!(
                    [0, at - 1, at, at + 1, 36, 37, 38]
                        .map(|i: usize| (x[i] * DOTS_PER_PX).round() as i32),
                    expected,
                    "{twips} twips, legacy={legacy}"
                );
            }
        }
    }

    #[test]
    fn windows_print_stretches_a_symbol_with_the_realized_font_average() {
        // Word 16.0.19127, 600 dpi. Calibri provides the circle, but
        // the two missing squares are rendered in Courier New.
        let margin = 806.0 / 15.0;
        let indent = 630.0 / 15.0;
        let left = margin + indent;
        let page = PrintPage::new(11907.0 / 15.0, 16839.0 / 15.0)
            .unwrap()
            .in_column(margin, indent)
            .with_device_metrics(|family, _, _, _, ch, _| {
                let width = match (family, ch) {
                    ("Courier New", '■') => 1229.0,
                    ("Calibri", '●') => 1237.0,
                    _ => return None,
                };
                Some(DeviceGlyph {
                    width_em: width / 2048.0,
                    advance_dots: 53.0,
                    pdf_width: None,
                    kerning_em: 0.0,
                    has_latin_positioning: true,
                })
            });
        for (symbol, units, twips, expected) in [
            (
                "■",
                1229.0,
                8740.0,
                [599, 2015, 2067, 2121, 2209, 2386, 3005, 3624, 3978, 4154],
            ),
            (
                "●",
                1237.0,
                8700.0,
                [599, 2007, 2060, 2114, 2202, 2378, 2993, 3609, 3961, 4137],
            ),
        ] {
            let width = twips / 15.0;
            let right = justified_right_edge_px(margin, left + width, (8844.0 - twips) / 15.0);
            let symbol_width = 14.0 * units / 2048.0;
            let gap = (width - 40.0 * 14.0 - 2.0 * symbol_width) / 40.0;
            let mut offset = 0.0;
            let glyphs = (0..42).map(|i| {
                let offset_px = offset;
                let mark = matches!(i, 16 | 17);
                offset += if mark { symbol_width } else { 14.0 };
                if !matches!(i, 16 | 41) {
                    offset += gap;
                }
                PrintGlyph {
                    text: if mark {
                        symbol
                    } else if matches!(i, 3 | 40) {
                        "、"
                    } else {
                        "森"
                    },
                    descriptor: if mark {
                        "10.5pt 'Calibri', sans-serif"
                    } else {
                        "10.5pt 'MS Gothic', sans-serif"
                    },
                    spacing: PrintSpacing::default(),
                    offset_px,
                    starts_run: matches!(i, 0 | 16 | 18),
                }
            });
            let x = page
                .glyph_origins(
                    left,
                    width,
                    PrintAlignment::Justified {
                        right,
                        fill_cell: false,
                        fill_characters: false,
                    },
                    glyphs,
                )
                .unwrap();
            assert_eq!(
                [0, 16, 17, 18, 19, 21, 28, 35, 39, 41]
                    .map(|i| (x[i] * DOTS_PER_PX).round() as i32),
                expected,
                "{symbol}"
            );
        }
    }

    #[test]
    fn wrapped_stop_shares_compression_across_full_cells_and_proportional_symbols() {
        // Word 16.0.19127 at 600 dpi. Calibri black circles between MS Gothic
        // text runs. A wider line lets the internal commas absorb the entire
        // deficit without using the end-of-line punctuation allowance.
        // The right edge and the indent round independently in Word.
        let margin = 806.0 / 15.0;
        let indent = 630.0 / 15.0;
        let left = margin + indent;
        let page = PrintPage::new(816.0, 1056.0)
            .unwrap()
            .in_column(margin, indent)
            .with_device_metrics(|_, _, _, _, ch, _| {
                (ch == '●').then_some(DeviceGlyph {
                    width_em: 1237.0 / 2048.0,
                    advance_dots: 53.0,
                    pdf_width: None,
                    kerning_em: 0.0,
                    has_latin_positioning: true,
                })
            });
        for (width, expected) in [
            (8844.0, [263, 325, 1375, 1481, 3407, 3468, 3642]),
            (8870.0, [263, 308, 1359, 1464, 3390, 3435, 3609]),
        ] {
            for legacy in [false, true] {
                let symbol = 14.0 * 1237.0 / 2048.0;
                let mut offset = 0.0;
                let glyphs = (0..44).map(|i| {
                    let start = offset;
                    let disc = matches!(i, 16 | 17);
                    // Line layout has already compressed the inner commas.
                    offset += if disc {
                        symbol
                    } else if matches!(i, 3 | 40) {
                        9.0
                    } else {
                        14.0
                    };
                    PrintGlyph {
                        text: match i {
                            3 | 40 | 43 => "、",
                            16 | 17 => "●",
                            _ => "森",
                        },
                        descriptor: if disc {
                            "10.5pt 'Calibri', sans-serif"
                        } else {
                            "10.5pt 'MS Gothic', sans-serif"
                        },
                        spacing: PrintSpacing {
                            legacy,
                            ..PrintSpacing::default()
                        },
                        offset_px: start,
                        starts_run: matches!(i, 0 | 16 | 18),
                    }
                });
                let x = page
                    .glyph_origins(
                        left,
                        42.0 * 14.0 + 2.0 * symbol - 10.0,
                        PrintAlignment::TerminalStop {
                            right: left + width / 15.0,
                            compress: true,
                            bracket_first: false,
                            soft_wrap: true,
                            legacy,
                        },
                        glyphs,
                    )
                    .unwrap();
                assert_eq!((x[0] * DOTS_PER_PX).round() as i32, 599);
                assert_eq!(
                    [3, 4, 16, 18, 40, 41, 43]
                        .map(|i: usize| ((x[i] - x[0]) * DOTS_PER_PX).round() as i32),
                    expected,
                    "{width} legacy={legacy}"
                );
            }
        }
    }

    #[test]
    fn hanging_stop_refits_internal_commas_after_taking_the_space_allowance() {
        // Windows Word 16.0.19127.20936, 600 dpi. The narrowest line
        // hangs the stop. The other two retain half its punctuation cell.
        let page = page_with_arial_space();
        let space = 14.0 * 569.0 / 2048.0;
        for (width, expected) in [
            (8990.0, [1401, 1454, 3642, 3660, 3747]),
            (9075.0, [1401, 1445, 3634, 3652, 3739]),
            (9110.0, [1401, 1460, 3648, 3666, 3754]),
        ] {
            let x = page
                .glyph_origins(
                    0.0,
                    44.0 * 14.0 + space,
                    PrintAlignment::TerminalStop {
                        right: width / 15.0,
                        compress: true,
                        bracket_first: false,
                        soft_wrap: true,
                        legacy: false,
                    },
                    (0..45).map(|i| PrintGlyph {
                        spacing: PrintSpacing::default(),
                        text: match i {
                            16 | 44 => "、",
                            42 => " ",
                            43 => "か",
                            _ => "夏",
                        },
                        offset_px: if i > 42 {
                            14.0 * f64::from(i - 1) + space
                        } else {
                            14.0 * f64::from(i)
                        },
                        descriptor: if i == 42 {
                            "10.5pt 'Arial', sans-serif"
                        } else {
                            "10.5pt 'MS Mincho', serif"
                        },
                        starts_run: matches!(i, 0 | 42 | 43),
                    }),
                )
                .unwrap();
            assert_eq!(
                [16, 17, 42, 43, 44].map(|i: usize| (x[i] * DOTS_PER_PX).round() as i32),
                expected,
                "{width}"
            );
        }
    }

    #[test]
    fn hanging_stop_shrinks_the_interior_space_even_when_the_wrap_edge_is_long() {
        // Word 16.0.19127.20936, 600 dpi. The wrapped advances put
        // the stop two dots past the edge. Refit the *preceding* cells.
        let page = page_with_arial_space();
        for (width, space, family, expected) in [
            (
                9080.0,
                23.0,
                "10.5pt 'Arial', sans-serif",
                [3677, 3698, 3784],
            ),
            (
                9110.0,
                35.0,
                "10.5pt 'MS Mincho', serif",
                [3677, 3710, 3797],
            ),
        ] {
            let edge = width / 15.0;
            let cell = "10.5pt 'MS Mincho', serif";
            let x = page
                .glyph_origins(
                    0.0,
                    edge + 14.0 + 2.0 / DOTS_PER_PX,
                    PrintAlignment::Justified {
                        right: edge,
                        fill_cell: false,
                        fill_characters: false,
                    },
                    (0..45).map(|i| PrintGlyph {
                        spacing: PrintSpacing::default(),
                        text: match i {
                            42 => " ",
                            43 => "か",
                            44 => "、",
                            _ => "夏",
                        },
                        offset_px: match i {
                            43 => 588.0 + space / DOTS_PER_PX,
                            44 => edge + 2.0 / DOTS_PER_PX,
                            _ => 14.0 * f64::from(i),
                        },
                        descriptor: if i == 42 { family } else { cell },
                        starts_run: matches!(i, 0 | 42 | 43),
                    }),
                )
                .unwrap();
            assert_eq!(
                [42, 43, 44].map(|i: usize| (x[i] * DOTS_PER_PX).round() as i32),
                expected
            );
        }
    }

    #[test]
    fn uncompressed_stop_uses_the_auto_space_allowance_before_hanging() {
        let margin = 1701.0 / 15.0;
        let indent = 200.0 / 15.0;
        let left = margin + indent;
        let page = PrintPage::new(11906.0 / 15.0, 16838.0 / 15.0)
            .unwrap()
            .in_column(margin, indent);
        let em = 200.0 / 15.0;
        for (width, stop) in [(4388.0, 2620), (4410.0, 2545), (4461.0, 2567)] {
            let mut offset = 0.0;
            let glyphs = (0..23).map(|i| {
                let offset_px = offset;
                let digit = matches!(i, 3 | 4 | 11);
                offset += if digit { em / 2.0 } else { em };
                if matches!(i, 2 | 4 | 10 | 11) {
                    offset += em / 4.0;
                }
                PrintGlyph {
                    text: if digit {
                        "3"
                    } else if i == 22 {
                        "、"
                    } else {
                        "森"
                    },
                    descriptor: "10pt 'MS Mincho', serif",
                    spacing: PrintSpacing {
                        auto_digits: true,
                        balanced: true,
                        ..Default::default()
                    },
                    offset_px,
                    starts_run: i == 0,
                }
            });
            let x = page
                .glyph_origins(
                    left,
                    4500.0 / 15.0,
                    PrintAlignment::TerminalStop {
                        right: left + width / 15.0,
                        compress: false,
                        bracket_first: false,
                        soft_wrap: true,
                        legacy: false,
                    },
                    glyphs,
                )
                .unwrap();
            assert_eq!((x[22] * DOTS_PER_PX).round() as i32, stop, "{width}");
        }
    }

    #[test]
    fn hanging_stop_uses_the_visible_text_edge_in_both_layout_modes() {
        // Word 16.0.19127, 8940 twips, 42 full cells and a comma.
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        for (compress, legacy, soft_wrap, trailing, expected) in [
            (true, true, true, false, [614, 1754, 3506, 3682]),
            (true, true, false, false, [613, 1751, 3504, 3681]),
            (true, true, false, true, [613, 1751, 3503, 3680]),
            (true, false, false, false, [614, 1754, 3506, 3682]),
            (false, true, true, false, [622, 1775, 3550, 3726]),
            (false, false, true, true, [622, 1775, 3550, 3726]),
        ] {
            let count = if trailing { 44 } else { 43 };
            let x = page
                .glyph_origins(
                    96.0,
                    14.0 * f64::from(count),
                    PrintAlignment::TerminalStop {
                        right: 96.0 + 8940.0 / 15.0,
                        compress,
                        bracket_first: false,
                        legacy,
                        soft_wrap,
                    },
                    (0..count).map(|i| PrintGlyph {
                        spacing: PrintSpacing::default(),
                        text: match i {
                            42 => "、",
                            43 => "　",
                            _ => "春",
                        },
                        offset_px: 14.0 * f64::from(i),
                        descriptor: "10.5pt 'MS Mincho', serif",
                        starts_run: i == 0,
                    }),
                )
                .unwrap();
            let dots = [7, 20, 40, 42].map(|i: usize| (x[i] * DOTS_PER_PX).round() as i32 - 600);
            assert_eq!(
                dots, expected,
                "compress={compress}, legacy={legacy}, soft={soft_wrap}, trailing={trailing}"
            );
        }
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
                    PrintAlignment::TerminalStop {
                        right,
                        compress: true,
                        bracket_first: false,
                        legacy,
                        soft_wrap: false,
                    },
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
    fn exact_first_line_uses_the_authored_space_even_when_page_top_hides_it() {
        let page = PrintPage::new(480.0, 528.0).unwrap();
        let line = PrintLine {
            top_px: 48.0,
            height_px: 16.0 / 0.75,
            exact: true,
            ..PrintLine::default()
        };
        let dot = |l| (page.baseline(l) * DOTS_PER_PX).round() as i32;
        assert_eq!(dot(line), 407);
        assert_eq!(
            dot(PrintLine {
                before_px: 12.0,
                ..line
            }),
            406
        );
        assert_eq!(
            dot(PrintLine {
                before_px: 12.0,
                top_px: 60.0,
                ..line
            }),
            481
        );
    }

    #[test]
    fn missing_mincho_faces_keep_the_installed_print_anchors() {
        use crate::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        // Design and device pairs from GetTextMetricsW on the capture PC.
        for (face, design, small, large) in [
            ("ＭＳ 明朝", (220, 36), (76, 12), (86, 14)),
            ("MS Mincho", (220, 36), (76, 12), (86, 14)),
            ("游明朝", (2038, 598), (88, 26), (100, 29)),
            ("Yu Mincho", (2038, 598), (88, 26), (100, 29)),
        ] {
            for (size, dots, hinted) in [("10.5", 88, small), ("12", 100, large)] {
                let m = mincho_alignment(face, dots).unwrap();
                assert_eq!((m.ascent, m.descent), design);
                assert_eq!((m.hinted_ascent, m.hinted_descent), hinted);
                for share in [0.0, 0.5, 1.0] {
                    let descriptor = format!("{size}pt '{face}', serif");
                    let f = aligned_font(&descriptor, share, |_, _, _, _| None).unwrap();
                    assert_eq!(
                        f.offset_dots,
                        alignment_offset(share, true, hinted.0, hinted.1)
                    );
                }
            }
        }
        assert!(aligned_font("12pt 'Unknown Face'", 0.5, |_, _, _, _| None).is_none());
        set_word_layout_platform(previous);
    }

    #[test]
    fn text_alignment_uses_the_device_box_of_each_run() {
        // Word 16.0.19127.20936 on an exact line at 600 dpi.
        // The same offset rules apply to the font's design box.
        for (east, ascent, descent, offsets) in [
            (false, 95, 22, [94, 37, -11]),
            (false, 90, 24, [89, 33, -12]),
            (true, 86, 14, [85, 36, -11]),
            (true, 100, 29, [99, 36, -22]),
            (false, 1946, 455, [1945, 746, -226]),
            (true, 2038, 598, [2037, 720, -449]),
        ] {
            assert_eq!(
                [0.0, 0.5, 1.0].map(|share| alignment_offset(share, east, ascent, descent)),
                offsets
            );
        }
        assert_eq!(alignment_offset(1.0, false, 2174, 509), -253);
    }

    #[test]
    fn automatic_lines_round_the_visible_before_space_separately() {
        // Word 16.0.19127.20936, 600 dpi. Positions are in 1/4096 pt.
        // 10pt MS Mincho at 280/240 with 44 twips before, then 61 before
        // and 23 after. The latter leaves 38 twips of visible space.
        let page = PrintPage::new(816.0, 1056.0).unwrap();
        let px = |u: u32| f64::from(u) / UNITS_PER_PX;
        for (top, before, height, ascent, descent, after, expected) in [
            (227451, 9011, 61973, 41280, 11840, 0, 546),
            (308879, 7782, 61973, 41280, 11840, 4710, 713),
            // Cambria at 259/240, and a single-spaced line with after-space.
            (338966, 9011, 51822, 38920, 9100, 0, 768),
            (160563, 12493, 52822, 42812, 10010, 4710, 413),
        ] {
            let line = PrintLine {
                top_px: px(top),
                before_px: px(before),
                after_px: px(after),
                height_px: px(height),
                ascent_px: px(ascent),
                descent_px: px(descent),
                ..PrintLine::default()
            };
            assert_eq!((page.baseline(line) * DOTS_PER_PX).round() as i32, expected);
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
