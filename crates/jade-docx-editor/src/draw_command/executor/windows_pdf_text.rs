//! Physical font sizing from independently captured Windows Word PDF text.
//!
//! The 22pt Calibri tracking controls use 21.96pt in Word's PDF (183 pixels
//! at 600dpi). Screen EMFs retain logical advances. Only physical drawing is
//! quantized here; line breaking, source tracking and Mac text stay logical.
use super::{FontStateTracker, TextStyle};
use crate::draw_command::GlyphRunStep;
use jade_painter::Painter;
use std::rc::Rc;

// Windows Word uses the regular Cambria face's Latin ccmp lookup
// when it shapes a kerned Western run. The lookup splits several
// accented scalars into a base and a positioned mark. Shape only
// the print command. Layout has already decided the cluster origins.
const LATIN_COMPOSITION: &str = "ot:ccmp,-liga,-clig,-kern ";

pub(crate) fn prepare_latin_composition(
    style: &mut TextStyle,
    text: &str,
    family: &str,
    language: Option<&str>,
    dpi: f64,
) {
    let first = family
        .split(',')
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches(['\'', '"']);
    if !first.eq_ignore_ascii_case("Cambria")
        || !style.enable_pair_kerning
        || style.letter_spacing_px != 0.0
        || style.text_scale_x != 1.0
        || style.outline
        || style.shadow
        || style.emboss
        || style.imprint
        || style.effects.is_some()
        || jade_docx_layout::line_metrics::word_layout_platform()
            != jade_docx_layout::line_metrics::WordLayoutPlatform::Windows
        || !jade_docx_layout::font_resolver::document_opentype_features_enabled()
        || language.is_some_and(|lang| matches!(lang.split('-').next(), Some("ja" | "zh" | "ko")))
        || !text.chars().any(|c| matches!(c, '\u{c0}'..='\u{24f}'))
        || !text
            .chars()
            .all(|c| matches!(c, ' '..='~' | '\u{a0}'..='\u{24f}'))
    {
        return;
    }
    let font = &style.font_descriptor_latin_hansi;
    if !font.starts_with(|c: char| c.is_ascii_digit()) {
        return;
    }
    let physical = |font: &Rc<str>| -> Rc<str> {
        if let Some((prefix, tail, em)) = realized_print_parts(font, dpi) {
            Rc::from(format!("{prefix}{em:.6}px{tail}"))
        } else {
            Rc::clone(font)
        }
    };
    style.font_descriptor_latin_hansi = Rc::from(format!("{LATIN_COMPOSITION}{}", physical(font)));
    style.font_descriptor_latin_ascii = physical(&style.font_descriptor_latin_ascii);
}

pub(crate) fn eligible<P: Painter>(context: &P, text: &str, style: &TextStyle) -> bool {
    let Some(dpi) = context.text_output_dpi() else {
        return false;
    };
    if style
        .font_descriptor_latin_hansi
        .starts_with(LATIN_COMPOSITION)
    {
        return true;
    }
    jade_docx_layout::line_metrics::word_layout_platform()
        == jade_docx_layout::line_metrics::WordLayoutPlatform::Windows
        && (style.text_scale_x - 1.0).abs() < f64::EPSILON
        && !style.outline
        && !style.shadow
        && !style.emboss
        && !style.imprint
        && style.effects.is_none()
        && !text.is_empty()
        && (supported_print_text(text)
            || (text.contains(['\u{3099}', '\u{309a}']) && voiced_kana_text(text))
            || (latin_join_control_text(text)
                && regular_arial_print_realization(&style.font_descriptor_latin_ascii, dpi)))
        && ((style.letter_spacing_px != 0.0
            && style.enable_pair_kerning
            && regular_calibri(&style.font_descriptor_latin_ascii).is_some())
            || realized_print_parts(&style.font_descriptor_latin_ascii, dpi).is_some())
}

// Limit this extension to individually positioned, nonjoining CJK, Thai and Devanagari scalars.
// Combining marks, Thai SARA AM, viramas, variation selectors, joining scripts and features
// retain the established path; no font change enters logical measurements.
fn supported_print_text(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| {
            let value = u32::from(c);
            (' '..='~').contains(&c)
                || matches!(value, 0x0e01..=0x0e2e | 0x0e30 | 0x0e32 | 0x0e40..=0x0e46)
                || matches!(value, 0x0915..=0x0939)
                || matches!(value, 0x00b7 | 0x2014 | 0x2026 | 0x2190..=0x2193 | 0x2460..=0x2473)
                || (matches!(value, 0x3000..=0x303f | 0x3040..=0x30ff | 0x31f0..=0x31ff
                | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff
                | 0xff01..=0xff60 | 0xffe0..=0xffe6 | 0x20000..=0x2ffff)
                    && !matches!(value, 0x302a..=0x302f | 0x3099..=0x309a))
        })
}

// Allow only canonical kana clusters. A leading mark, a second mark or
// an unrelated base retains the normal shaping path.
#[cold]
fn voiced_kana_text(text: &str) -> bool {
    use unicode_segmentation::UnicodeSegmentation;
    text.graphemes(true)
        .all(|part| supported_print_text(part) || jade_painter::kana::spellings(part).is_some())
}

#[cold]
fn voiced_kana_steps(text: &str, glyphs: &[GlyphRunStep], fonts: &[Rc<str>]) -> bool {
    let mut cursor = 0;
    let mut combined = false;
    for glyph in glyphs {
        let Some(font) = fonts.get(glyph.font_index as usize) else {
            return false;
        };
        let Some(part) = glyph.text(text) else {
            return false;
        };
        if glyph.text_start as usize != cursor || part.is_empty() || !glyph.x_offset.is_finite() {
            return false;
        }
        if part.chars().nth(1).is_some() {
            if jade_docx_layout::windows_print::composed_kana(part, font).is_none() {
                return false;
            }
            combined = true;
        }
        cursor = glyph.text_end as usize;
    }
    combined && cursor == text.len()
}

// Print-only candidate: ASCII letters may carry unpainted join controls.
// Keep all source ranges and physical origins, and reject leading controls,
// combining marks, other scripts, styled faces and mixed font slots.
fn latin_join_control_text(text: &str) -> bool {
    let mut follows_letter = false;
    let mut has_control = false;
    for c in text.chars() {
        if matches!(c, '\u{200c}' | '\u{200d}') {
            if !follows_letter {
                return false;
            }
            has_control = true;
        } else {
            if !(' '..='~').contains(&c) {
                return false;
            }
            follows_letter = c.is_ascii_alphabetic();
        }
    }
    has_control
}

fn regular_arial_print_realization(descriptor: &str, dpi: f64) -> bool {
    realized_print_parts(descriptor, dpi).is_some_and(|(prefix, suffix, _)| {
        let prefix = prefix.trim();
        let family = suffix
            .split(',')
            .next()
            .unwrap_or_default()
            .trim()
            .trim_matches(['\'', '"']);
        (prefix.is_empty() || prefix.eq_ignore_ascii_case("normal"))
            && (family.eq_ignore_ascii_case("Arial") || family.eq_ignore_ascii_case("ArialMT"))
    })
}

fn latin_join_control_steps(text: &str, glyphs: &[GlyphRunStep], font_count: usize) -> bool {
    if font_count != 1 || !latin_join_control_text(text) {
        return false;
    }
    let mut cursor = 0;
    for glyph in glyphs {
        let start = glyph.text_start as usize;
        let end = glyph.text_end as usize;
        if start != cursor || end <= start || glyph.font_index != 0 || !glyph.x_offset.is_finite() {
            return false;
        }
        let Some(part) = text.get(start..end) else {
            return false;
        };
        let mut chars = part.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !(' '..='~').contains(&first) {
            return false;
        }
        if chars.clone().next().is_some()
            && (!first.is_ascii_alphabetic()
                || !chars.all(|c| matches!(c, '\u{200c}' | '\u{200d}')))
        {
            return false;
        }
        cursor = end;
    }
    cursor == text.len()
}

/// Word selects an integer average width for a scaled Japanese fixed
/// face. Apply that ratio to the ink, keeping the printer's origins.
pub(super) fn try_draw_scaled_cells<P: Painter>(
    context: &P,
    text: &str,
    origin: (f64, f64),
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<bool, P::Error> {
    use jade_docx_layout::{line_metrics, windows_print};
    let Some(dpi) = context.text_output_dpi() else {
        return Ok(false);
    };
    let percentage = style.text_scale_x * 100.0;
    if line_metrics::word_layout_platform() != line_metrics::WordLayoutPlatform::Windows
        || !dpi.is_finite()
        || dpi <= 0.0
        || (percentage.round() - percentage).abs() > 1e-4
        || style.outline
        || style.shadow
        || style.emboss
        || style.imprint
        || style.effects.is_some()
        || !supported_print_text(text)
        || !single_scalar_steps(text, glyphs, fonts.len())
    {
        return Ok(false);
    }
    let mut faces = smallvec::SmallVec::<[(Rc<str>, f64); 1]>::new();
    for font in fonts {
        if !line_metrics::uses_windows_fixed_cell_scale(font)
            || jade_painter::font_features::has_features(font)
        {
            return Ok(false);
        }
        let Some(height) = line_metrics::font_em_px(font) else {
            return Ok(false);
        };
        let Some(ratio) = windows_print::fixed_face_scale(
            (height * dpi / 96.0).round(),
            percentage.round() as u16,
        ) else {
            return Ok(false);
        };
        let realized = if let Some((prefix, suffix, em)) = realized_print_parts(font, dpi) {
            Rc::from(format!("{prefix}{em:.6}px{suffix}"))
        } else {
            Rc::clone(font)
        };
        faces.push((
            realized,
            f64::from(windows_print::pdf_horizontal_factor(ratio as f32)),
        ));
    }
    for (glyph, ch) in glyphs.iter().zip(text.chars()) {
        let (font, scale) = &faces[glyph.font_index as usize];
        font_state.set_font_rc_if_changed(context, font);
        context.fill_scaled_scalar(ch, origin.0 + glyph.x_offset, origin.1, *scale)?;
    }
    Ok(true)
}

fn single_scalar_steps(text: &str, glyphs: &[GlyphRunStep], font_count: usize) -> bool {
    glyphs.len() == text.chars().count()
        && glyphs
            .iter()
            .zip(text.char_indices())
            .all(|(glyph, (start, c))| {
                (glyph.font_index as usize) < font_count
                    && glyph.text_start as usize == start
                    && glyph.text_end as usize == start + c.len_utf8()
                    && glyph.x_offset.is_finite()
            })
}

// Source-only physical em realization on the existing print-device grid.
// Keep precomputed glyph origins and preserve the tracked Calibri path.
// Actual corpus font-size and coordinate assertions are required for promotion.
fn realized_print_parts(descriptor: &str, dpi: f64) -> Option<(&str, &str, f64)> {
    if !dpi.is_finite() || dpi <= 0.0 {
        return None;
    }
    for token in descriptor.split_whitespace() {
        let Some(number) = token
            .strip_suffix("px")
            .or_else(|| token.strip_suffix("pt"))
        else {
            continue;
        };
        let size = number.parse::<f64>().ok()?;
        let source_em = if token.ends_with("pt") {
            size * 96.0 / 72.0
        } else {
            size
        };
        if !source_em.is_finite() || source_em <= 0.0 {
            return None;
        }
        let position = descriptor.find(token)?;
        let prefix = &descriptor[..position];
        let suffix = &descriptor[position + token.len()..];
        let family = suffix
            .split(',')
            .next()?
            .trim()
            .trim_matches(&['\'', '"'][..]);
        if family.is_empty() {
            return None;
        }
        let realized = (source_em * dpi / 96.0).round() * 96.0 / dpi;
        return (realized.is_finite() && realized > 0.0 && (realized - source_em).abs() > 1e-9)
            .then_some((prefix, suffix, realized));
    }
    None
}

// Realization must use the actual selected slot, including a different
// East Asian face. Already realized slots keep their original descriptor/Rc.
fn realized_print_fonts(fonts: &[Rc<str>], dpi: f64) -> Option<Vec<Rc<str>>> {
    let mut changed = false;
    let physical = fonts
        .iter()
        .map(|font| {
            if let Some((prefix, suffix, realized)) = realized_print_parts(font, dpi) {
                changed = true;
                Rc::from(format!("{prefix}{realized:.6}px{suffix}"))
            } else {
                Rc::clone(font)
            }
        })
        .collect();
    changed.then_some(physical)
}

// Supplied scalar origins, including tab leaders, retain logical placement.
// Realize only the Windows print font; never remeasure or reposition the glyph.
// Effects, features, clusters, screen and Mac drawing keep their paths.
pub(crate) fn positioned_scalar_font<P: Painter>(
    context: &P,
    text: &str,
    style: &TextStyle,
) -> Option<Rc<str>> {
    if text.chars().count() != 1 || !eligible(context, text, style) {
        return None;
    }
    let descriptor = style.font_for_grapheme(text, super::classify_script(text));
    if jade_painter::font_features::has_features(descriptor) {
        return None;
    }
    let (prefix, suffix, em) = realized_print_parts(descriptor, context.text_output_dpi()?)?;
    Some(Rc::from(format!("{prefix}{em:.6}px{suffix}")))
}

// Unpositioned scalar Text keeps the existing conservative kerning guard.
pub(crate) fn single_scalar_font<P: Painter>(
    context: &P,
    text: &str,
    style: &TextStyle,
) -> Option<Rc<str>> {
    if style.enable_pair_kerning {
        return None;
    }
    positioned_scalar_font(context, text, style)
}

fn regular_calibri(descriptor: &str) -> Option<(&str, &str)> {
    for token in descriptor.split_whitespace() {
        let numeric = token
            .strip_suffix("px")
            .or_else(|| token.strip_suffix("pt"));
        let Some(numeric) = numeric else { continue };
        let size = numeric.parse::<f64>().ok()?;
        if !size.is_finite() || size <= 0.0 {
            return None;
        }
        let position = descriptor.find(token)?;
        let prefix = &descriptor[..position];
        if !prefix
            .split_whitespace()
            .all(|value| matches!(value, "normal" | "400"))
        {
            return None;
        }
        let suffix = &descriptor[position + token.len()..];
        let family = suffix
            .split(',')
            .next()?
            .trim()
            .trim_matches(&['\'', '"'][..]);
        return (family == "Calibri").then_some((prefix, suffix));
    }
    None
}

// Word places text after inline pictures on the printer grid and adjusts
// individual Arial advances at the realized em.
pub(crate) fn inline_picture_print_origins<P: Painter>(
    context: &P,
    text: &str,
    style: &TextStyle,
    page_x: f64,
    offsets: impl ExactSizeIterator<Item = f64> + Clone,
) -> Option<Vec<f64>> {
    let dpi = context.text_output_dpi()?;
    let descriptor = &style.font_descriptor_latin_ascii;
    if !text.is_ascii()
        || style.letter_spacing_px != 0.0
        || jade_painter::font_features::has_features(descriptor)
        || !eligible(context, text, style)
        || !regular_arial_print_realization(descriptor, dpi)
    {
        return None;
    }
    let (_, _, realized) = realized_print_parts(descriptor, dpi)?;
    context.save();
    context.set_font(descriptor);
    let widths = context
        .measure_windows_pdf_ascii_widths(text)
        .ok()
        .flatten();
    context.restore();
    if let Some(widths) = widths {
        if let Some(origins) =
            normalized_print_offsets(offsets.clone(), &widths, realized, dpi, Some(page_x))
        {
            return Some(origins);
        }
    }

    let source = jade_docx_layout::line_metrics::font_em_px(descriptor)?;
    let first = offsets.clone().next()?;
    let scale = realized / source;
    Some(offsets.map(|x| first + (x - first) * scale).collect())
}

#[allow(clippy::too_many_arguments)]
#[cold]
pub(super) fn try_draw<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[GlyphRunStep],
    font_state: &mut FontStateTracker,
    dpi: f64,
) -> Result<bool, P::Error> {
    if eligible(context, text, style)
        && !fonts.is_empty()
        && (single_scalar_steps(text, glyphs, fonts.len())
            || (text.contains(['\u{3099}', '\u{309a}']) && voiced_kana_steps(text, glyphs, fonts))
            || (fonts.len() == 1
                && regular_arial_print_realization(&fonts[0], dpi)
                && latin_join_control_steps(text, glyphs, fonts.len())))
        && ((text.is_ascii() && fonts.len() == 1)
            || fonts
                .iter()
                .all(|font| !jade_painter::font_features::has_features(font)))
    {
        // Keep tracked Calibri on the established advance path. Mixed-font
        // runs otherwise realize each selected font, preserving every origin.
        let tracked_calibri = style.letter_spacing_px != 0.0
            && style.enable_pair_kerning
            && fonts.iter().any(|font| regular_calibri(font).is_some());
        if !tracked_calibri {
            if let Some(physical_fonts) = realized_print_fonts(fonts, dpi) {
                for glyph in glyphs {
                    font_state.set_font_rc_if_changed(
                        context,
                        &physical_fonts[glyph.font_index as usize],
                    );
                    context.fill_text(
                        glyph.text(text).unwrap_or_default(),
                        x + glyph.x_offset,
                        y,
                    )?;
                }
                return Ok(true);
            }
        }
    }
    if !eligible(context, text, style)
        || fonts.len() != 1
        || glyphs.len() != text.len()
        || !dpi.is_finite()
        || dpi <= 0.0
    {
        return Ok(false);
    }
    let Some((prefix, suffix)) = regular_calibri(&fonts[0]) else {
        return Ok(false);
    };
    let Some(source_em) = jade_docx_layout::line_metrics::font_em_px(&fonts[0]) else {
        return Ok(false);
    };
    let requested_pt = f64::from(style.font_size_pt);
    let print_em = (requested_pt * dpi / 72.0).round() * 96.0 / dpi;
    if !print_em.is_finite() || print_em <= 0.0 {
        return Ok(false);
    }
    if glyphs.iter().enumerate().any(|(index, glyph)| {
        glyph.font_index != 0
            || glyph.text_start as usize != index
            || glyph.text_end as usize != index + 1
            || !glyph.x_offset.is_finite()
    }) {
        return Ok(false);
    }
    let Some(first) = glyphs.first() else {
        return Ok(false);
    };
    font_state.set_font_rc_if_changed(context, &fonts[0]);
    // Font-size realization keeps authored tracking in logical units. Only
    // normalize integer source-device advances when its em already matches
    // the physical em; otherwise retain the established scaled advance path.
    if print_em_matches_source(source_em, print_em) {
        if let Some(widths) = context.measure_windows_pdf_ascii_widths(text)? {
            if let Some(origins) = normalized_print_origins(glyphs, &widths, print_em, dpi) {
                let font: Rc<str> = Rc::from(format!("{prefix}{print_em:.6}px{suffix}"));
                font_state.set_font_rc_if_changed(context, &font);
                for (glyph, origin) in glyphs.iter().zip(origins) {
                    context.fill_text(glyph.text(text).unwrap_or_default(), x + origin, y)?;
                }
                return Ok(true);
            }
        }
        return Ok(false);
    }
    let ratio = print_em / source_em;
    let font: Rc<str> = Rc::from(format!("{prefix}{print_em:.6}px{suffix}"));
    font_state.set_font_rc_if_changed(context, &font);
    for (index, glyph) in glyphs.iter().enumerate() {
        let tracking = index as f64 * style.letter_spacing_px;
        let relative = glyph.x_offset - first.x_offset;
        let print_x = first.x_offset + (relative - tracking) * ratio + tracking;
        context.fill_text(glyph.text(text).unwrap_or_default(), x + print_x, y)?;
    }
    Ok(true)
}

fn print_em_matches_source(source: f64, physical: f64) -> bool {
    source.is_finite()
        && physical.is_finite()
        && source > 0.0
        && physical > 0.0
        && (source - physical).abs() < 1e-9
}

// Word's physical text stream normalizes integer device advances by the
// realized font em. Obtain widths from the exact selected source font in GDI.
// Logical glyph origins, screen pixels, tracking and line breaking are untouched.
fn normalized_print_origins(
    glyphs: &[GlyphRunStep],
    widths: &[f64],
    em: f64,
    dpi: f64,
) -> Option<Vec<f64>> {
    normalized_print_offsets(
        glyphs.iter().map(|glyph| glyph.x_offset),
        widths,
        em,
        dpi,
        None,
    )
}

fn normalized_print_offsets(
    mut offsets: impl ExactSizeIterator<Item = f64>,
    widths: &[f64],
    em: f64,
    dpi: f64,
    page_x: Option<f64>,
) -> Option<Vec<f64>> {
    if offsets.len() != widths.len()
        || !em.is_finite()
        || em <= 0.0
        || !dpi.is_finite()
        || dpi <= 0.0
        || widths.iter().any(|w| !w.is_finite() || *w <= 0.0)
    {
        return None;
    }
    let height = (em * dpi / 96.0).round();
    if height <= 0.0 || !height.is_finite() {
        return None;
    }
    let first = offsets.next()?;
    // Inline-picture runs inherit the printer grid at their page position.
    let device_origin = page_x.unwrap_or(-first);
    let phases: Vec<f64> = std::iter::once(first)
        .chain(offsets)
        .map(|x| ((device_origin + x) * dpi / 96.0).round())
        .collect();
    if phases.iter().any(|x| !x.is_finite()) || phases.windows(2).any(|p| p[1] < p[0]) {
        return None;
    }
    let mut x = page_x.map_or(first, |page_x| phases[0] * 96.0 / dpi - page_x);
    let mut debt = 0.0;
    let mut origins = Vec::with_capacity(widths.len());
    for (i, width) in widths.iter().enumerate() {
        origins.push(x);
        if i + 1 == widths.len() {
            break;
        }
        let dx = phases[i + 1] - phases[i];
        debt += width - dx * f64::from((1.0 / height) as f32) * 1000.0;
        let adjustment = debt.trunc();
        if adjustment != 0.0 {
            debt = 0.0;
        }
        x += (width - adjustment) * em / 1000.0;
    }
    origins.iter().all(|x| x.is_finite()).then_some(origins)
}

#[cfg(test)]
mod tests {
    use super::{normalized_print_origins, regular_calibri, GlyphRunStep};

    #[test]
    fn physical_em_realization_handles_body_fonts_and_styles() {
        for (descriptor, expected) in [
            ("10.5pt Arial", 14.08),
            ("bold 16pt Calibri", 21.28),
            ("italic 13pt Arial", 17.28),
        ] {
            let (_, _, em) = super::realized_print_parts(descriptor, 600.0).unwrap();
            assert!((em - expected).abs() < 1e-9);
        }
        assert!(super::realized_print_parts("12pt Arial", 600.0).is_none());
        assert!(super::realized_print_parts("NaNpt Arial", 600.0).is_none());
        assert!(super::realized_print_parts("12pt Arial", f64::NAN).is_none());
        assert!(super::realized_print_parts("12pt Arial", 0.0).is_none());
    }

    #[test]
    fn resized_print_fonts_keep_logical_tracking_on_the_scaled_path() {
        assert!(super::print_em_matches_source(32.0, 32.0));
        assert!(!super::print_em_matches_source(
            22.0 * 96.0 / 72.0,
            183.0 * 96.0 / 600.0
        ));
        for (source, physical) in [(0.0, 0.0), (f64::NAN, 32.0), (32.0, f64::NAN)] {
            assert!(!super::print_em_matches_source(source, physical));
        }
    }

    #[test]
    fn voicing_marks_require_a_canonical_pair() {
        for text in ["か\u{3099}", "ハ\u{309a}山パ", "ガか\u{3099}"] {
            assert!(super::voiced_kana_text(text));
        }
        for text in [
            "\u{3099}か",
            "か\u{309a}",
            "ハ\u{309a}\u{3099}",
            "漢\u{3099}",
        ] {
            assert!(!super::voiced_kana_text(text));
        }
    }

    #[test]
    fn simple_cjk_printing_rejects_joining_and_combining_sequences() {
        for text in [
            "ASCII 123",
            "Arial · 10.5 pt",
            "กาลา",
            "कमल",
            "เกลา",
            "日本語カナかな。ＡＢ１２",
            "𠀀",
            "something…",
            "Heading→①",
            "①②③⑳",
        ] {
            assert!(super::supported_print_text(text), "{text}");
        }
        for text in [
            "",
            "a\t",
            "กิ",
            "กุ",
            "ก่",
            "กำ",
            "कि",
            "क्ष",
            "क़",
            "\u{0e48}",
            "a\n",
            "か\u{3099}",
            "中\u{302a}",
            "葛\u{fe00}",
            "مرحبا",
            "officeé",
            "😀",
            "①\u{fe00}",
            "…\u{200d}",
        ] {
            assert!(!super::supported_print_text(text), "{text}");
        }
    }

    #[test]
    fn latin_control_printing_preserves_complete_utf8_cluster_ranges() {
        let text = "A\u{200d}B";
        let mut steps = vec![
            GlyphRunStep {
                text_start: 0,
                text_end: 4,
                font_index: 0,
                x_offset: 0.0,
            },
            GlyphRunStep {
                text_start: 4,
                text_end: 5,
                font_index: 0,
                x_offset: 7.0,
            },
        ];
        assert!(super::latin_join_control_steps(text, &steps, 1));
        assert!(!super::latin_join_control_steps(text, &steps, 2));
        assert!(!super::latin_join_control_steps(text, &steps[..1], 1));
        steps[0].text_end = 3;
        assert!(!super::latin_join_control_steps(text, &steps, 1));
        steps[0].text_end = 4;
        steps[1].x_offset = f64::NAN;
        assert!(!super::latin_join_control_steps(text, &steps, 1));
    }

    #[test]
    fn latin_control_printing_rejects_joining_scripts_and_other_faces() {
        for text in [
            "\u{200d}A",
            "1\u{200d}",
            "ا\u{200d}",
            "क\u{200d}",
            "A\u{301}\u{200d}",
        ] {
            assert!(!super::latin_join_control_text(text));
        }
        assert!(super::regular_arial_print_realization(
            "10.5pt Arial",
            600.0
        ));
        for font in ["10.5pt Calibri", "bold 10.5pt Arial", "italic 10.5pt Arial"] {
            assert!(!super::regular_arial_print_realization(font, 600.0));
        }
    }

    #[test]
    fn physical_scalar_origins_validate_utf8_boundaries_and_complete_coverage() {
        let text = "A日𠀀。";
        let mut steps: Vec<GlyphRunStep> = text
            .char_indices()
            .enumerate()
            .map(|(i, (start, c))| GlyphRunStep {
                text_start: start as u32,
                text_end: (start + c.len_utf8()) as u32,
                font_index: 0,
                x_offset: i as f64 * 10.0,
            })
            .collect();
        assert!(super::single_scalar_steps(text, &steps, 1));
        steps[1].text_end -= 1;
        assert!(!super::single_scalar_steps(text, &steps, 1));
        steps[1].text_end += 1;
        steps[2].x_offset = f64::NAN;
        assert!(!super::single_scalar_steps(text, &steps, 1));
        assert!(!super::single_scalar_steps(text, &steps[..3], 1));
    }

    #[test]
    fn mixed_print_fonts_realize_each_slot_without_replacing_exact_slots() {
        let fonts: Vec<std::rc::Rc<str>> =
            ["10.5pt 'MS Mincho'", "12pt Arial", "bold 16pt Calibri"]
                .into_iter()
                .map(std::rc::Rc::from)
                .collect();
        let printed = super::realized_print_fonts(&fonts, 600.0).unwrap();
        assert_eq!(printed[0].as_ref(), "14.080000px 'MS Mincho'");
        assert!(std::rc::Rc::ptr_eq(&printed[1], &fonts[1]));
        assert_eq!(printed[2].as_ref(), "bold 21.280000px Calibri");
        assert!(super::realized_print_fonts(&fonts[1..2], 600.0).is_none());
        let text = "A日";
        let mut steps = vec![
            GlyphRunStep {
                text_start: 0,
                text_end: 1,
                font_index: 1,
                x_offset: 2.25,
            },
            GlyphRunStep {
                text_start: 1,
                text_end: 4,
                font_index: 0,
                x_offset: 31.75,
            },
        ];
        assert!(super::single_scalar_steps(text, &steps, fonts.len()));
        assert!(!super::single_scalar_steps(text, &steps, 1));
        steps[1].font_index = fonts.len() as u16;
        assert!(!super::single_scalar_steps(text, &steps, fonts.len()));
    }

    fn glyphs(offsets: &[f64]) -> Vec<GlyphRunStep> {
        offsets
            .iter()
            .enumerate()
            .map(|(i, x)| GlyphRunStep {
                text_start: i as u32,
                text_end: i as u32 + 1,
                font_index: 0,
                x_offset: *x,
            })
            .collect()
    }

    #[test]
    fn realized_em_retains_origin_and_integer_device_advance_at_both_sizes() {
        let glyphs = glyphs(&[3.25, 16.083333, 35.8]);
        for em in [29.28, 32.0] {
            let origins =
                normalized_print_origins(&glyphs, &[579.0, 488.0, 300.0], em, 600.0).unwrap();
            assert_eq!(origins[0], 3.25);
            for (actual, source) in origins.iter().zip(&glyphs) {
                let device = ((source.x_offset - 3.25) * 600.0 / 96.0).round();
                assert!((actual - 3.25 - device * 96.0 / 600.0).abs() < 0.1);
            }
        }
    }

    #[test]
    fn invalid_or_reversed_print_metrics_keep_the_existing_path() {
        let good = glyphs(&[0.0, 10.0]);
        for widths in [
            vec![],
            vec![500.0],
            vec![500.0, f64::NAN],
            vec![500.0, -1.0],
        ] {
            assert!(normalized_print_origins(&good, &widths, 32.0, 600.0).is_none());
        }
        assert!(normalized_print_origins(&good, &[500.0, 500.0], 0.0, 600.0).is_none());
        assert!(normalized_print_origins(&good, &[500.0, 500.0], 32.0, f64::NAN).is_none());
        assert!(
            normalized_print_origins(&glyphs(&[10.0, 0.0]), &[500.0, 500.0], 32.0, 600.0).is_none()
        );
        assert!(
            normalized_print_origins(&glyphs(&[0.0, f64::NAN]), &[500.0, 500.0], 32.0, 600.0)
                .is_none()
        );
    }

    #[test]
    fn measured_face_guard_keeps_other_fonts_and_styles_on_their_paths() {
        assert!(regular_calibri("22.00pt Calibri, serif").is_some());
        assert!(regular_calibri("400 29.33px 'Calibri', 'Noto Sans JP', serif").is_some());
        for font in [
            "bold 22pt Calibri",
            "italic 22pt Calibri",
            "22pt Arial, Calibri",
            "22pt 'Calibri Light'",
            "NaNpt Calibri",
            "0px Calibri",
        ] {
            assert!(regular_calibri(font).is_none(), "{font}");
        }
    }
}
