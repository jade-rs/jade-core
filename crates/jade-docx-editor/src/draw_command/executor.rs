//! Draw command executor for executing DrawCommand on a Canvas context.
//!
//! This module provides functions to execute DrawCommand against any
//! [`Painter`] backend. The browser renderer supplies the canvas-backed one.

use std::mem::MaybeUninit;
use std::rc::Rc;

use crate::document::FontHint;
use crate::draw_command::{CommandText, DrawCommand, TabLeaderStyle, TextStyle};
use jade_docx_layout::line_metrics::{word_layout_platform, WordLayoutPlatform};
use jade_painter::{Painter, TextStrokeJoin};
use rustc_hash::FxHashMap;
use unicode_script::{Script as UnicodeScriptKind, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

mod windows_control_text;
pub(crate) mod windows_pdf_text;

/// Maximum number of entries in the grapheme width cache.
/// Graphemes are typically single characters or small clusters,
/// so this provides good coverage for most text rendering scenarios.
/// Grapheme width cache capacity. CJK documents have many distinct graphemes,
/// so a larger capacity reduces eviction and expensive measure_text calls.
const GRAPHEME_CACHE_CAPACITY: usize = 2048;

/// Session-lifetime diagnostics for the draw-command REPLAY glyph path,
/// surfaced via `debugRendererStats.glyph_batch.replay_*`. The replay path is a
/// free function (no `&CanvasRenderer`), so counters live in a thread-local
/// (WASM is single-threaded; mirrors the thread-local batch scratch buffers).
/// Monotonic — never reset per render — so a probe observes cumulative shares.
#[derive(Default, Clone, Copy)]
struct ReplayGlyphBatchStats {
    /// `DrawCommand::TextRun` runs (and glyphs) drawn via the batched helper.
    batch_runs: u64,
    batch_glyphs: u64,
    /// `DrawCommand::TextRun` runs (and glyphs) drawn via the per-glyph loop.
    fallback_runs: u64,
    fallback_glyphs: u64,
    /// `DrawCommand::Text` whole-string replays (font-grouped segment fillText,
    /// never per-glyph batched); `glyphs` counts graphemes.
    text_runs: u64,
    text_glyphs: u64,
}

struct ControlMarkFont {
    source: Rc<str>,
    size_bits: u32,
    paragraph_mark: bool,
    keep_style: bool,
    scaled: Rc<str>,
}

struct ControlMarkFontCache {
    recent: Option<ControlMarkFont>,
    previous: Option<ControlMarkFont>,
}

thread_local! {
    // Single-command mark replays use fresh trackers. Keep only the two most
    // recent pure descriptor conversions across those trackers; owning each
    // source prevents a reused allocation address from becoming a false hit.
    static CONTROL_MARK_FONTS: std::cell::RefCell<ControlMarkFontCache> =
        const { std::cell::RefCell::new(ControlMarkFontCache {
            recent: None,
            previous: None,
        }) };
    static REPLAY_GLYPH_BATCH_STATS: std::cell::Cell<ReplayGlyphBatchStats> =
        const { std::cell::Cell::new(ReplayGlyphBatchStats {
            batch_runs: 0,
            batch_glyphs: 0,
            fallback_runs: 0,
            fallback_glyphs: 0,
            text_runs: 0,
            text_glyphs: 0,
        }) };
}

#[inline]
fn record_replay_batch_run(glyphs: u64) {
    REPLAY_GLYPH_BATCH_STATS.with(|c| {
        let mut s = c.get();
        s.batch_runs += 1;
        s.batch_glyphs += glyphs;
        c.set(s);
    });
}

#[inline]
fn record_replay_fallback_run(glyphs: u64) {
    REPLAY_GLYPH_BATCH_STATS.with(|c| {
        let mut s = c.get();
        s.fallback_runs += 1;
        s.fallback_glyphs += glyphs;
        c.set(s);
    });
}

#[inline]
fn record_replay_text_run(glyphs: u64) {
    REPLAY_GLYPH_BATCH_STATS.with(|c| {
        let mut s = c.get();
        s.text_runs += 1;
        s.text_glyphs += glyphs;
        c.set(s);
    });
}

/// Returns cumulative replay glyph-batch diagnostics as
/// `(batch_runs, batch_glyphs, fallback_runs, fallback_glyphs, text_runs, text_glyphs)`.
pub fn replay_glyph_batch_stats() -> (u64, u64, u64, u64, u64, u64) {
    REPLAY_GLYPH_BATCH_STATS.with(|c| {
        let s = c.get();
        (
            s.batch_runs,
            s.batch_glyphs,
            s.fallback_runs,
            s.fallback_glyphs,
            s.text_runs,
            s.text_glyphs,
        )
    })
}

/// Tracks the current font state to avoid redundant `set_font()` calls.
///
/// Setting fonts on a Canvas context is relatively expensive because the browser
/// must parse the font descriptor string and resolve the font. By tracking the
/// current font, we can skip redundant calls when drawing text with the same font.
///
/// Also includes a fast grapheme width cache for frequently measured single-character
/// strings, which avoids expensive WASM↔JS boundary crossings for measure_text calls.
///
/// ## Usage
///
/// ```ignore
/// let mut font_state = FontStateTracker::new();
/// font_state.set_font_if_changed(context, "12pt Arial")?;
/// // ... draw text ...
/// font_state.set_font_if_changed(context, "12pt Arial")?; // Skipped!
/// ```
#[derive(Clone, Debug, Default)]
pub struct FontStateTracker {
    /// The current font set on the canvas context, stored as Rc<str> so that
    /// pointer comparison with incoming Rc<str> font descriptors is O(1).
    current_font: Option<Rc<str>>,
    current_font_hash: Option<u64>,
    /// Retains the command's fill style without copying its color string.
    current_fill_style: Option<Rc<str>>,
    /// Cached line width to avoid redundant `set_line_width()` calls.
    current_line_width: Option<f64>,
    /// Whether textBaseline is already set to "alphabetic".
    /// Avoids redundant WASM→JS string transfer for this constant value.
    baseline_is_alphabetic: bool,
    /// Fast cache for grapheme widths keyed by (font_hash, grapheme_hash).
    /// Uses u64 hash keys to avoid string allocations during lookup.
    grapheme_cache: FxHashMap<u64, f64>,
    /// Reusable buffer for accumulating text segments in execute_text.
    /// Avoids allocating a new String on every text draw call.
    segment_buf: String,
    /// Reusable buffer for pair kerning measurement.
    pair_buf: String,
    /// The two most recent immutable descriptors' feature facts, independent
    /// of canvas state. Mixed-script runs commonly alternate two fonts.
    /// Owning the Rcs prevents an allocation address from being reused as a hit.
    last_font_features: Option<(Rc<str>, bool)>,
    previous_font_features: Option<(Rc<str>, bool)>,
    #[cfg(test)]
    feature_checks: usize,
}

impl FontStateTracker {
    /// Creates a tracker without allocating a grapheme-width table.
    /// Single-command replays (including whitespace marks) often measure at
    /// most one symbol. Grow on demand instead of reserving the full limit
    /// for each of those short-lived trackers.
    pub fn new() -> Self {
        Self::default()
    }

    // Keep repeated pointer hits in the replay loop. Outlining this helper
    // adds a call for every checked font, outweighing the avoided parsing.
    #[inline(always)]
    fn font_has_features(&mut self, font: &Rc<str>) -> bool {
        if let Some((previous, has_features)) = &self.last_font_features {
            if Rc::ptr_eq(previous, font) {
                return *has_features;
            }
        }
        if let Some((previous, has_features)) = &self.previous_font_features {
            if Rc::ptr_eq(previous, font) {
                let has_features = *has_features;
                std::mem::swap(
                    &mut self.last_font_features,
                    &mut self.previous_font_features,
                );
                return has_features;
            }
        }
        #[cfg(test)]
        {
            self.feature_checks += 1;
        }
        let has_features = jade_painter::font_features::has_features(font);
        self.previous_font_features = self
            .last_font_features
            .replace((Rc::clone(font), has_features));
        has_features
    }

    /// Sets the font on the context only if it differs from the current font.
    /// Returns true if the font was changed, false if skipped.
    ///
    /// Uses Rc pointer comparison as the fastest path (O(1) when the Rc
    /// came from the same source), then hash + length before full memcmp.
    #[inline]
    pub fn set_font_if_changed<P: Painter>(&mut self, context: &P, font: &str) -> bool {
        // Fast path: data pointer + length comparison.
        // When `font` is a borrow from the same Rc<str>, its data pointer
        // matches the cached Rc's data pointer, making this O(1).
        if let Some(ref current) = self.current_font {
            let current_str: &str = current;
            if std::ptr::eq(current_str.as_ptr(), font.as_ptr()) && current_str.len() == font.len()
            {
                return false;
            }
            // Rc-backed replay leaves the measurement hash uncomputed. Keep
            // the borrowed setter's content-equality behavior in that state.
            if self.current_font_hash.is_none() && current_str == font {
                return false;
            }
        }
        // Medium path: hash + length + content comparison
        let new_hash = Self::compute_font_hash(font);
        if self.current_font_hash == Some(new_hash) {
            if let Some(ref current) = self.current_font {
                let current_str: &str = current;
                if current_str.len() == font.len() && current_str == font {
                    return false;
                }
            }
        }
        context.set_font(font);
        self.current_font = Some(Rc::from(font));
        self.current_font_hash = Some(new_hash);
        true
    }

    /// Sets the font from an Rc<str>, enabling O(1) pointer comparison.
    /// Prefer this over `set_font_if_changed` when the font comes from
    /// an existing Rc<str> (e.g. TextStyle or GlyphRunStep fonts).
    #[inline]
    pub fn set_font_rc_if_changed<P: Painter>(&mut self, context: &P, font: &Rc<str>) -> bool {
        // O(1) pointer comparison: if the Rc points to the same allocation, skip.
        if let Some(ref current) = self.current_font {
            if Rc::ptr_eq(current, font) {
                return false;
            }
        }
        context.set_font_rc(font);
        self.current_font = Some(Rc::clone(font));
        // Positioned glyph replay does not measure text. Hash this descriptor
        // only if a later short-text measurement needs a grapheme-cache key.
        self.current_font_hash = None;
        true
    }

    /// Clears all tracked canvas state. Call this after `save()`/`restore()` pairs
    /// that may have modified the context's state.
    #[inline]
    pub fn invalidate(&mut self) {
        self.current_font = None;
        self.current_font_hash = None;
        self.current_fill_style = None;
        self.current_line_width = None;
        self.baseline_is_alphabetic = false;
    }

    /// Sets textBaseline to "alphabetic" only if not already set.
    /// This is the most common baseline and avoids a WASM→JS string transfer.
    #[inline]
    pub fn ensure_text_baseline_alphabetic<P: Painter>(&mut self, context: &P) {
        if !self.baseline_is_alphabetic {
            context.set_text_baseline("alphabetic");
            self.baseline_is_alphabetic = true;
        }
    }

    /// Marks only the fill style as unknown. Use this when fill_style was changed
    /// without a full save()/restore() cycle, keeping font state intact.
    #[inline]
    pub fn invalidate_fill_style(&mut self) {
        self.current_fill_style = None;
    }

    /// Sets the fill style on the context only if it differs from the cached value.
    /// Uses length pre-check before string comparison.
    #[inline]
    pub fn set_fill_style_if_changed<P: Painter>(&mut self, context: &P, color: &str) -> bool {
        if let Some(ref current) = self.current_fill_style {
            if current.len() == color.len() && current.as_ref() == color {
                return false;
            }
        }
        context.set_fill_style_str(color);
        self.current_fill_style = Some(Rc::from(color));
        true
    }

    /// Sets a shared fill style without allocating a second color string.
    /// Equal values from separate allocations still skip the backend setter.
    #[inline]
    pub fn set_fill_style_rc_if_changed<P: Painter>(
        &mut self,
        context: &P,
        color: &Rc<str>,
    ) -> bool {
        if let Some(ref current) = self.current_fill_style {
            if Rc::ptr_eq(current, color) || current.as_ref() == color.as_ref() {
                return false;
            }
        }
        context.set_fill_style_str(color);
        self.current_fill_style = Some(Rc::clone(color));
        true
    }

    /// Sets the line width on the context only if it differs from the cached value.
    #[inline]
    pub fn set_line_width_if_changed<P: Painter>(&mut self, context: &P, width: f64) -> bool {
        if self.current_line_width == Some(width) {
            return false;
        }
        context.set_line_width(width);
        self.current_line_width = Some(width);
        true
    }

    /// Returns the currently tracked font, if any.
    #[allow(dead_code)]
    pub fn current(&self) -> Option<&str> {
        self.current_font.as_deref()
    }

    /// Measures text width with caching for single graphemes.
    /// For graphemes, uses a fast hash-based cache to avoid repeated measure_text calls.
    ///
    /// # Safety note
    /// This uses unchecked hash operations for performance. The hash collision
    /// probability is negligible for the cache sizes used here.
    #[inline]
    pub fn measure_text_cached<P: Painter>(
        &mut self,
        context: &P,
        text: &str,
        font: &str,
    ) -> Result<f64, P::Error> {
        // For short strings (graphemes), use the fast cache
        if text.len() <= 8 {
            // Rc-backed font changes defer hashing until the first measurement.
            // A measurement for another font must not populate the active font's hash.
            let font_hash = if self.current_font.as_deref() == Some(font) {
                *self
                    .current_font_hash
                    .get_or_insert_with(|| Self::compute_font_hash(font))
            } else {
                Self::compute_font_hash(font)
            };
            let cache_key = Self::compute_cache_key_from_font_hash(font_hash, text);

            // Fast path: check cache first
            if let Some(&width) = self.grapheme_cache.get(&cache_key) {
                return Ok(width);
            }

            // Cache miss: measure and store
            let width = context.measure_text_width(text)?;

            // Evict oldest entry if at capacity (simple strategy)
            if self.grapheme_cache.len() >= GRAPHEME_CACHE_CAPACITY {
                // Remove a random entry (first one found in iteration)
                if let Some(&key) = self.grapheme_cache.keys().next() {
                    self.grapheme_cache.remove(&key);
                }
            }

            self.grapheme_cache.insert(cache_key, width);
            Ok(width)
        } else {
            // For longer strings, just measure directly
            context.measure_text_width(text)
        }
    }

    /// Computes a cache key from font and text using fast hashing.
    #[inline]
    #[allow(dead_code)]
    fn compute_cache_key(font: &str, text: &str) -> u64 {
        Self::compute_cache_key_from_font_hash(Self::compute_font_hash(font), text)
    }

    #[inline]
    fn compute_font_hash(font: &str) -> u64 {
        use std::hash::{Hash, Hasher};

        let mut hasher = jade_docx_layout::key_hasher::CacheKeyHasher::default();
        font.hash(&mut hasher);
        hasher.finish()
    }

    #[inline]
    fn compute_cache_key_from_font_hash(font_hash: u64, text: &str) -> u64 {
        if let Some(text_key) = Self::pack_short_text_key(text) {
            return font_hash.rotate_left(7) ^ text_key.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }

        use std::hash::{Hash, Hasher};

        let mut hasher = jade_docx_layout::key_hasher::CacheKeyHasher::default();
        font_hash.hash(&mut hasher);
        text.hash(&mut hasher);
        hasher.finish()
    }

    #[inline]
    fn pack_short_text_key(text: &str) -> Option<u64> {
        let bytes = text.as_bytes();
        if bytes.len() > 8 {
            return None;
        }

        let mut packed = (bytes.len() as u64) << 56;
        for (index, byte) in bytes.iter().enumerate() {
            packed |= (*byte as u64) << (index * 8);
        }
        Some(packed)
    }

    /// Clears the grapheme width cache.
    #[inline]
    pub fn clear_cache(&mut self) {
        self.grapheme_cache.clear();
    }
}

/// Script category for font selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptCategory {
    Latin,
    EastAsia,
    Complex,
}

/// Classifies a grapheme into a script category for font selection.
///
/// ## Performance
///
/// Uses fast paths for ASCII and common CJK ranges before falling back to
/// full Unicode script lookup. This avoids the expensive `UnicodeScript` trait
/// method for the vast majority of characters in Japanese/Chinese documents.
#[inline]
pub fn classify_script(grapheme: &str) -> ScriptCategory {
    let bytes = grapheme.as_bytes();
    if bytes.is_empty() {
        return ScriptCategory::Latin;
    }
    let first_byte = bytes[0];

    // Fast path 1: ASCII (0x00-0x7F) — single byte, covers Latin text
    if first_byte < 0x80 {
        return ScriptCategory::Latin;
    }

    // Fast path 2: decode the first codepoint for common CJK / Latin ranges.
    // This avoids the full `UnicodeScript` lookup for >95% of Japanese text.
    if let Some(ch) = grapheme.chars().next() {
        let cp = ch as u32;
        // CJK Unified Ideographs (most common CJK block)
        if (0x4E00..=0x9FFF).contains(&cp)
            // Hiragana
            || (0x3040..=0x309F).contains(&cp)
            // Katakana
            || (0x30A0..=0x30FF).contains(&cp)
            // CJK Symbols and Punctuation + Fullwidth Forms
            || (0x3000..=0x303F).contains(&cp)
            || (0xFF00..=0xFFEF).contains(&cp)
            // Hangul Syllables
            || (0xAC00..=0xD7AF).contains(&cp)
            // CJK Unified Ideographs Extension A
            || (0x3400..=0x4DBF).contains(&cp)
            // CJK Compatibility Ideographs
            || (0xF900..=0xFAFF).contains(&cp)
        {
            return ScriptCategory::EastAsia;
        }
        // Latin Extended (covers accented Latin, common in European text)
        if (0x0080..=0x024F).contains(&cp) {
            return ScriptCategory::Latin;
        }
    }

    // Slow path: full Unicode script analysis
    classify_script_slow(grapheme)
}

/// Slow path for script classification with full Unicode analysis.
#[inline(never)]
fn classify_script_slow(grapheme: &str) -> ScriptCategory {
    for ch in grapheme.chars() {
        match ch.script() {
            UnicodeScriptKind::Han
            | UnicodeScriptKind::Hiragana
            | UnicodeScriptKind::Katakana
            | UnicodeScriptKind::Bopomofo
            | UnicodeScriptKind::Hangul => {
                return ScriptCategory::EastAsia;
            }
            UnicodeScriptKind::Common => {
                if is_east_asian_punctuation(ch) {
                    return ScriptCategory::EastAsia;
                }
            }
            UnicodeScriptKind::Arabic
            | UnicodeScriptKind::Hebrew
            | UnicodeScriptKind::Syriac
            | UnicodeScriptKind::Thaana
            | UnicodeScriptKind::Thai
            | UnicodeScriptKind::Lao
            | UnicodeScriptKind::Devanagari
            | UnicodeScriptKind::Bengali
            | UnicodeScriptKind::Gurmukhi
            | UnicodeScriptKind::Gujarati
            | UnicodeScriptKind::Oriya
            | UnicodeScriptKind::Tamil
            | UnicodeScriptKind::Telugu
            | UnicodeScriptKind::Kannada
            | UnicodeScriptKind::Malayalam
            | UnicodeScriptKind::Sinhala
            | UnicodeScriptKind::Tibetan
            | UnicodeScriptKind::Myanmar => {
                return ScriptCategory::Complex;
            }
            _ => {}
        }

        if is_east_asian_punctuation(ch) {
            return ScriptCategory::EastAsia;
        }
    }
    ScriptCategory::Latin
}

fn apply_hint_to_script(
    script: ScriptCategory,
    hint: Option<&FontHint>,
    grapheme: &str,
) -> ScriptCategory {
    // w:hint moves shared-range Latin to the EastAsia/Complex font in Word;
    // Basic Latin always keeps the ascii font (ECMA-376 Part 1 §17.3.2.26).
    if grapheme.is_ascii() {
        return script;
    }
    match (script, hint) {
        (ScriptCategory::Latin, Some(FontHint::EastAsia)) => ScriptCategory::EastAsia,
        (ScriptCategory::Latin, Some(FontHint::Complex)) => ScriptCategory::Complex,
        _ => script,
    }
}

#[inline]
fn is_east_asian_punctuation(ch: char) -> bool {
    let code = ch as u32;
    matches!(
        code,
        0x3000..=0x303F   // CJK Symbols and Punctuation
            | 0xFE30..=0xFE4F // CJK Compatibility Forms
            | 0xFF00..=0xFFEF // Halfwidth and Fullwidth Forms
            | 0x31C0..=0x31EF // CJK Strokes (wide forms)
    )
}

impl TextStyle {
    /// Returns the font descriptor for the given script category.
    pub fn font_for_script(&self, script: ScriptCategory) -> &str {
        match script {
            ScriptCategory::Latin => &self.font_descriptor_latin_ascii,
            ScriptCategory::EastAsia => &self.font_descriptor_east_asia,
            ScriptCategory::Complex => &self.font_descriptor_complex,
        }
    }

    pub fn font_for_grapheme(&self, grapheme: &str, script: ScriptCategory) -> &str {
        // Apply w:hint before deciding which font to use for this grapheme.
        let script = apply_hint_to_script(script, self.font_hint.as_ref(), grapheme);
        match script {
            ScriptCategory::Latin => self.latin_descriptor_for_grapheme(grapheme),
            ScriptCategory::EastAsia => &self.font_descriptor_east_asia,
            ScriptCategory::Complex => &self.font_descriptor_complex,
        }
    }

    fn latin_descriptor_for_grapheme(&self, grapheme: &str) -> &str {
        // Word treats ASCII as w:ascii and non-ASCII Latin as w:hAnsi.
        if grapheme.is_ascii() || self.font_descriptor_latin_hansi.is_empty() {
            &self.font_descriptor_latin_ascii
        } else {
            &self.font_descriptor_latin_hansi
        }
    }

    fn requires_advanced_layout(&self) -> bool {
        (self.text_scale_x - 1.0).abs() > f64::EPSILON || self.enable_pair_kerning
    }
}

/// Converts points to CSS pixels.
#[inline]
pub fn points_to_px(points: f32) -> f64 {
    (points as f64) * 96.0 / 72.0
}

/// Executes a single DrawCommand on the given canvas context.
pub fn execute_command<P: Painter>(context: &P, command: &DrawCommand) -> Result<(), P::Error> {
    let mut font_state = FontStateTracker::new();
    execute_command_with_font_state(context, command, &mut font_state)
}

/// Executes a single DrawCommand on the given canvas context with font state tracking.
pub fn execute_command_with_font_state<P: Painter>(
    context: &P,
    command: &DrawCommand,
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    match command {
        DrawCommand::TextRun {
            text,
            x,
            y,
            style,
            fonts,
            glyphs,
        } => {
            execute_cached_text_run_with_font_state(
                context, text, *x, *y, style, fonts, glyphs, font_state,
            )?;
        }
        DrawCommand::Text { text, x, y, style } => {
            execute_text_with_font_state(context, text, *x, *y, style, font_state)?;
        }
        DrawCommand::TextWithSpacing {
            text,
            x,
            y,
            letter_spacing_px,
            style,
        } => {
            execute_text_with_spacing_and_font_state(
                context,
                text,
                *x,
                *y,
                *letter_spacing_px,
                style,
                font_state,
            )?;
        }
        DrawCommand::StrikeThrough {
            x,
            y,
            width,
            font_size_pt,
            color,
            double,
        } => {
            execute_strike_through(context, *x, *y, *width, *font_size_pt, color, *double)?;
        }
        DrawCommand::Underline {
            x,
            y,
            width,
            font_size_pt,
            color,
            kind,
        } => {
            execute_underline(
                context,
                *x,
                *y,
                *width,
                *font_size_pt,
                color,
                kind.as_deref(),
            )?;
        }
        DrawCommand::SquigglyUnderline {
            x,
            y,
            width,
            font_size_pt,
            color,
        } => {
            execute_squiggly_underline(context, *x, *y, *width, *font_size_pt, color)?;
        }
        DrawCommand::EmphasisMark {
            x,
            y,
            radius,
            filled,
            color,
        } => {
            execute_emphasis_mark(context, *x, *y, *radius, *filled, color, font_state)?;
        }
        DrawCommand::FillRect {
            x,
            y,
            width,
            height,
            color,
        } => {
            // Avoid save()/restore() which resets all canvas state and forces
            // expensive font re-application.  Instead, change only fill_style
            // and let the FontStateTracker's fill-style cache handle the
            // restore to the previous color on the next draw call.
            context.set_fill_style_str(color);
            context.fill_rect(*x, *y, *width, *height);
            font_state.invalidate_fill_style();
        }
        DrawCommand::FillVectorRect {
            x,
            y,
            width,
            height,
            color,
        } => {
            context.set_fill_style_str(color);
            context.begin_path();
            context.rect(*x, *y, *width, *height);
            context.fill();
            font_state.invalidate_fill_style();
        }
        DrawCommand::StrokePolyline {
            points,
            line_width,
            color,
        } => {
            context.save();
            context.set_line_dash(&[]);
            context.set_stroke_style_str(color);
            context.set_line_width(*line_width);
            context.begin_path();
            for (index, &(x, y)) in points.iter().enumerate() {
                if index == 0 {
                    context.move_to(x, y);
                } else {
                    context.line_to(x, y);
                }
            }
            context.stroke();
            context.restore();
            font_state.invalidate();
        }
        DrawCommand::ClearRect {
            x,
            y,
            width,
            height,
        } => {
            context.clear_rect(*x, *y, *width, *height);
        }
        DrawCommand::SelectionHighlight {
            x,
            y,
            width,
            height,
        } => {
            const SELECTION_FILL_STYLE: &str = "rgba(51, 153, 255, 0.35)";
            context.set_fill_style_str(SELECTION_FILL_STYLE);
            context.fill_rect(*x, *y, *width, *height);
            font_state.invalidate_fill_style();
        }
        DrawCommand::CommentHighlight {
            x,
            y,
            width,
            height,
        } => {
            const COMMENT_HIGHLIGHT_FILL_STYLE: &str = "rgba(255, 213, 79, 0.35)";
            context.set_fill_style_str(COMMENT_HIGHLIGHT_FILL_STYLE);
            context.fill_rect(*x, *y, *width, *height);
            font_state.invalidate_fill_style();
        }
        DrawCommand::TabLeader {
            baseline,
            leader,
            style,
            glyph_positions,
            ..
        } => {
            execute_tab_leader_with_font_state(
                context,
                *baseline,
                *leader,
                style,
                glyph_positions,
                font_state,
            )?;
        }
        DrawCommand::ControlMark {
            symbol,
            x,
            baseline,
            style,
        } => {
            execute_control_mark_with_font_state::<true, _>(
                context, symbol, *x, *baseline, style, font_state,
            )?;
        }
        DrawCommand::RevisionHighlight {
            x,
            y,
            width,
            height,
            is_inserted,
        } => {
            const REVISION_INSERTED_FILL: &str = "rgba(129, 199, 132, 0.35)";
            const REVISION_DELETED_FILL: &str = "rgba(239, 154, 154, 0.35)";
            let fill_color = if *is_inserted {
                REVISION_INSERTED_FILL
            } else {
                REVISION_DELETED_FILL
            };
            context.set_fill_style_str(fill_color);
            context.fill_rect(*x, *y, *width, *height);
            font_state.invalidate_fill_style();
        }
        DrawCommand::Save => {
            context.save();
            // Note: save() pushes state; we don't invalidate here but on restore()
        }
        DrawCommand::ClipRect {
            x,
            y,
            width,
            height,
        } => {
            context.begin_path();
            context.rect(*x, *y, *width, *height);
            context.clip();
            font_state.invalidate();
        }
        DrawCommand::Restore => {
            context.restore();
            // restore() pops state which may have a different font
            font_state.invalidate();
        }
        DrawCommand::SetFillStyle { color } => {
            font_state.set_fill_style_rc_if_changed(context, color);
        }
        DrawCommand::SetFont { font } => {
            font_state.set_font_rc_if_changed(context, font);
        }
    }
    Ok(())
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn execute_cached_text_run_with_font_state<P: Painter>(
    context: &P,
    text: &CommandText,
    x: f64,
    y: f64,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    if text.requires_windows_control_paint()
        || (style.literal_soft_hyphen
            && jade_docx_layout::line_metrics::word_layout_platform()
                == jade_docx_layout::line_metrics::WordLayoutPlatform::Windows)
    {
        return execute_windows_control_text(context, text, x, y, style, fonts, glyphs, font_state);
    }
    execute_text_run_with_font_state(
        context,
        RunText {
            text,
            has_arabic: text.has_arabic(),
            bmp_stride: text.bmp_stride(),
        },
        x,
        y,
        style,
        fonts,
        glyphs,
        font_state,
    )
}

pub(crate) fn is_windows_unpositioned_nonprinting_run(text: &str, style: &TextStyle) -> bool {
    windows_control_text::is_unpositioned_nonprinting_run(text, style)
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn execute_windows_control_text<P: Painter>(
    context: &P,
    text: &CommandText,
    x: f64,
    y: f64,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    // The soft-hyphen cluster remains in the logical layout for editing.
    // Word paints only the separate line-end dash when that break is used.
    // Passing U+00AD to Skia's glyph batch paints its font glyph as another
    // dash, including on lines where no discretionary break was taken.
    let has_soft_hyphen = text.has_soft_hyphen() || style.literal_soft_hyphen;
    let has_zero_width_controls = text.has_zero_width_controls();
    let has_arabic = text.has_arabic();
    let text: &str = text;
    let visible_glyphs;
    let literal_text;
    let (text, glyphs) = if !has_soft_hyphen {
        (text, glyphs)
    } else if style.literal_soft_hyphen {
        // Normalize only the temporary paint buffer. Editable text, cached
        // source ranges, font choices and positioned origins stay intact.
        // Browser shaping and effects otherwise hide this format character.
        let mut remap = vec![0; text.len() + 1];
        let mut normalized = String::with_capacity(text.len());
        for (offset, character) in text.char_indices() {
            remap[offset] = normalized.len();
            normalized.push(match character {
                '\u{ad}' | '\u{2011}' => '-',
                character => character,
            });
            remap[offset + character.len_utf8()] = normalized.len();
        }
        literal_text = normalized;
        visible_glyphs = glyphs
            .iter()
            .filter_map(|glyph| {
                glyph.text(text)?;
                let mut step = glyph.clone();
                step.text_start = (*remap.get(glyph.text_start as usize)?).try_into().ok()?;
                step.text_end = (*remap.get(glyph.text_end as usize)?).try_into().ok()?;
                Some(step)
            })
            .collect::<Vec<_>>();
        (literal_text.as_str(), visible_glyphs.as_slice())
    } else {
        visible_glyphs = glyphs
            .iter()
            .filter(|glyph| glyph.text(text) != Some("\u{ad}"))
            .cloned()
            .collect::<Vec<_>>();
        (text, visible_glyphs.as_slice())
    };
    if has_zero_width_controls {
        font_state.set_fill_style_rc_if_changed(context, &style.fill_color);
        font_state.ensure_text_baseline_alphabetic(context);
        if windows_control_text::try_draw(context, text, x, y, style, fonts, glyphs, font_state)? {
            record_replay_fallback_run(glyphs.len() as u64);
            return Ok(());
        }
    }
    execute_text_run_with_font_state(
        context,
        RunText {
            text,
            has_arabic,
            bmp_stride: 0,
        },
        x,
        y,
        style,
        fonts,
        glyphs,
        font_state,
    )
}

/// The mask belongs to this immutable command slice. A public DrawCommand
/// can be edited or deserialized with arbitrary ranges, so the proof must
/// never travel with the text alone.
#[derive(Clone, Debug)]
pub(crate) struct CachedDrawCommands {
    commands: Rc<[DrawCommand]>,
    simple_runs: u32,
    contains_selection_highlights: bool,
    contains_control_marks: bool,
}

impl From<Vec<DrawCommand>> for CachedDrawCommands {
    fn from(commands: Vec<DrawCommand>) -> Self {
        let mut contains_control_marks = false;
        let mut contains_selection_highlights = false;
        let mut simple_runs = 0;
        for (index, command) in commands.iter().enumerate() {
            contains_selection_highlights |=
                matches!(command, DrawCommand::SelectionHighlight { .. });
            contains_control_marks |= matches!(command, DrawCommand::ControlMark { .. });
            // One word fits beside the existing flag. Longer paragraphs
            // use the regular executor after the last bit.
            if index < u32::BITS as usize && simple_bmp_run(command) {
                simple_runs |= 1 << index;
            }
        }
        Self {
            commands: commands.into(),
            simple_runs,
            contains_selection_highlights,
            contains_control_marks,
        }
    }
}

fn simple_bmp_run(command: &DrawCommand) -> bool {
    let DrawCommand::TextRun {
        text,
        fonts,
        glyphs,
        style,
        ..
    } = command
    else {
        return false;
    };
    let stride = text.bmp_stride();
    if fonts.is_empty()
        || glyphs.is_empty()
        || u32::try_from(text.len()).is_err()
        || text.has_arabic()
        || text.has_soft_hyphen()
        || text.has_zero_width_controls()
        || style.literal_soft_hyphen
        || style.effects.is_some()
        || style.outline
        || style.shadow
        || style.emboss
        || style.imprint
        || (style.text_scale_x - 1.0).abs() > f64::EPSILON
        || fonts
            .iter()
            .any(|font| jade_painter::font_features::has_features(font))
    {
        return false;
    }
    let mut start = 0;
    if stride == 0 || fonts.len() != 1 {
        let first = glyphs[0].font_index;
        let mut mixed = false;
        // A mixed Latin and CJK line can still use a single UTF-16 unit
        // per glyph. Check the immutable ranges once, including coverage.
        for glyph in glyphs {
            mixed |= glyph.font_index != first;
            if usize::from(glyph.font_index) >= fonts.len()
                || glyph.text_start != start
                || !is_single_bmp_glyph_range(text, start as usize, glyph.text_end as usize)
            {
                return false;
            }
            start = glyph.text_end;
        }
        // A font table may contain entries with no references. Keep
        // single-slot batches on the ordinary path in that case.
        return (fonts.len() == 1 || mixed) && start as usize == text.len();
    }
    if glyphs.len().checked_mul(stride) != Some(text.len()) {
        return false;
    }
    let mut mismatch = 0;
    for glyph in glyphs {
        let end = start + stride as u32;
        mismatch |=
            (glyph.text_start ^ start) | (glyph.text_end ^ end) | u32::from(glyph.font_index);
        start = end;
    }
    mismatch == 0
}

impl CachedDrawCommands {
    pub(crate) fn unfiltered(&self) -> &Rc<[DrawCommand]> {
        &self.commands
    }

    pub(crate) fn for_replay(
        &self,
        skip_selection_highlights: bool,
    ) -> std::borrow::Cow<'_, [DrawCommand]> {
        if !skip_selection_highlights || !self.contains_selection_highlights {
            return std::borrow::Cow::Borrowed(&self.commands);
        }
        std::borrow::Cow::Owned(
            self.commands
                .iter()
                .filter(|command| !matches!(command, DrawCommand::SelectionHighlight { .. }))
                .cloned()
                .collect(),
        )
    }

    pub(crate) fn replay<P: Painter>(
        &self,
        context: &P,
        font_state: &mut FontStateTracker,
        skip_selection_highlights: bool,
    ) -> Result<(), P::Error> {
        let commands = self.for_replay(skip_selection_highlights);
        // Filtering changes the run indices. A mark still has its final
        // position even when selection highlights have been removed.
        let mut mask = if matches!(commands, std::borrow::Cow::Owned(_)) {
            0
        } else {
            self.simple_runs
        };
        if mask == 0 && !self.contains_control_marks {
            return execute_commands_with_font_state(context, &commands, font_state);
        }
        let mut rest = commands.as_ref();
        while let Some((command, tail)) = rest.split_first() {
            // A plain clipped line is self-contained. The clip and restore
            // invalidate the tracker, so nothing can reuse the temporary
            // font and color between those two commands.
            if mask & 4 != 0
                && matches!(command, DrawCommand::Save)
                && context.text_output_dpi().is_none()
            {
                if let [DrawCommand::Save, DrawCommand::ClipRect {
                    x: left,
                    y: top,
                    width,
                    height,
                }, DrawCommand::TextRun {
                    text,
                    x,
                    y,
                    style,
                    fonts,
                    glyphs,
                }, DrawCommand::Restore, remaining @ ..] = rest
                {
                    context.save();
                    context.begin_path();
                    context.rect(*left, *top, *width, *height);
                    context.clip();
                    font_state.invalidate();
                    context.set_fill_style_str(&style.fill_color);
                    context.set_text_baseline("alphabetic");
                    let result = if fonts.len() == 1 {
                        context.set_font_rc(&fonts[0]);
                        replay_simple_glyphs(context, text, *x, *y, glyphs)
                    } else {
                        let result =
                            replay_mixed_glyphs(context, text, *x, *y, fonts, glyphs, font_state);
                        font_state.invalidate();
                        result
                    };
                    context.restore();
                    result?;
                    mask >>= 4;
                    rest = remaining;
                    continue;
                }
            }
            rest = tail;
            let simple = mask & 1 != 0;
            mask >>= 1;
            match command {
                DrawCommand::TextRun {
                    text,
                    x,
                    y,
                    style,
                    fonts,
                    glyphs,
                } if simple && context.text_output_dpi().is_none() => {
                    font_state.set_fill_style_rc_if_changed(context, &style.fill_color);
                    font_state.ensure_text_baseline_alphabetic(context);
                    if fonts.len() == 1 {
                        font_state.set_font_rc_if_changed(context, &fonts[0]);
                        replay_simple_glyphs(context, text, *x, *y, glyphs)?;
                    } else {
                        replay_mixed_glyphs(context, text, *x, *y, fonts, glyphs, font_state)?;
                    }
                }
                DrawCommand::ControlMark {
                    symbol,
                    x,
                    baseline,
                    style,
                } => {
                    execute_control_mark_with_font_state::<false, _>(
                        context, symbol, *x, *baseline, style, font_state,
                    )?;
                }
                _ => execute_command_with_font_state(context, command, font_state)?,
            }
        }
        Ok(())
    }
}

/// The cache has checked both the UTF-8 slices and the font of each glyph.
/// A painter can decline the mixed batch, including for short labels.
fn replay_mixed_glyphs<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    if glyphs.len() >= context.min_glyph_run_batch_len() {
        let mut local = [0.0; 64];
        let mut heap;
        let positions = if glyphs.len() <= local.len() {
            &mut local[..glyphs.len()]
        } else {
            heap = vec![0.0; glyphs.len()];
            &mut heap[..]
        };
        for (glyph, position) in glyphs.iter().zip(positions.iter_mut()) {
            *position = x + glyph.x_offset;
        }
        if try_mixed_glyph_batch(context, text, positions, y, fonts, glyphs)? {
            font_state.invalidate();
            record_replay_batch_run(glyphs.len() as u64);
            return Ok(());
        }
    }
    record_replay_fallback_run(glyphs.len() as u64);
    for glyph in glyphs {
        let s = &text[glyph.text_start as usize..glyph.text_end as usize];
        font_state.set_font_rc_if_changed(context, &fonts[usize::from(glyph.font_index)]);
        context.fill_text(s, x + glyph.x_offset, y)?;
    }
    Ok(())
}

fn try_mixed_glyph_batch<P: Painter>(
    context: &P,
    text: &str,
    x_positions: &[f64],
    y: f64,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
) -> Result<bool, P::Error> {
    const LOCAL_CAPACITY: usize = 64;
    // Build indexes only for a validated multi-font batch, keeping buffer
    // management out of the common single-font loop. Short runs use stack
    // storage. Longer runs retain their complete index list on the heap.
    let mut local_font_indexes = [MaybeUninit::<u16>::uninit(); LOCAL_CAPACITY];
    let heap_font_indexes;
    let font_indexes = if glyphs.len() <= LOCAL_CAPACITY {
        let indexes = &mut local_font_indexes[..glyphs.len()];
        for (index, glyph) in indexes.iter_mut().zip(glyphs) {
            index.write(glyph.font_index);
        }
        // SAFETY: the same-length loop initialized every index above.
        // MaybeUninit<u16> has u16's layout, and this array outlives the
        // immutable slice passed to the painter below.
        unsafe { std::slice::from_raw_parts(indexes.as_ptr().cast::<u16>(), indexes.len()) }
    } else {
        heap_font_indexes = glyphs
            .iter()
            .map(|glyph| glyph.font_index)
            .collect::<Vec<_>>();
        &heap_font_indexes
    };

    context.try_fill_glyph_run_batch_multi_font(text, x_positions, font_indexes, fonts, y)
}

/// The immutable cache has checked all ranges, font slots, controls, effects
/// and transforms. A painter can still decline a batch. Keep the same glyph
/// order and use the same font for the individual calls in that case.
#[inline]
fn replay_simple_glyphs<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    glyphs: &[crate::draw_command::GlyphRunStep],
) -> Result<(), P::Error> {
    if glyphs.len() >= context.min_glyph_run_batch_len() {
        let mut local = [MaybeUninit::<f64>::uninit(); 128];
        let mut heap;
        let slots = if glyphs.len() <= local.len() {
            &mut local[..glyphs.len()]
        } else {
            heap = vec![MaybeUninit::<f64>::uninit(); glyphs.len()];
            &mut heap[..]
        };
        for (glyph, position) in glyphs.iter().zip(slots.iter_mut()) {
            position.write(x + glyph.x_offset);
        }
        // SAFETY: both slices have glyphs.len() elements. Each slot is
        // written by the loop before it is borrowed by the painter.
        let positions =
            unsafe { std::slice::from_raw_parts(slots.as_ptr().cast::<f64>(), slots.len()) };
        if context.try_fill_glyph_run_batch(text, positions, y)? {
            record_replay_batch_run(glyphs.len() as u64);
            return Ok(());
        }
    }
    record_replay_fallback_run(glyphs.len() as u64);
    for glyph in glyphs {
        let s = &text[glyph.text_start as usize..glyph.text_end as usize];
        context.fill_text(s, x + glyph.x_offset, y)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct RunText<'a> {
    text: &'a str,
    has_arabic: bool,
    bmp_stride: usize,
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn execute_text_run_with_font_state<P: Painter>(
    context: &P,
    run_text: RunText<'_>,
    x: f64,
    y: f64,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    if glyphs.is_empty() {
        return Ok(());
    }
    if style.effects.is_none() && !style.shadow && !style.emboss && !style.imprint {
        return paint_text_run_glyphs(context, run_text, x, y, style, fonts, glyphs, font_state);
    }
    execute_text_run_with_effects(context, run_text, x, y, style, fonts, glyphs, font_state)
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn execute_text_run_with_effects<P: Painter>(
    context: &P,
    run_text: RunText<'_>,
    x: f64,
    y: f64,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    if style.effects.as_ref().is_some_and(|fx| fx.scene_3d)
        && context.text_output_dpi().is_some()
        && jade_docx_layout::line_metrics::word_layout_platform()
            == jade_docx_layout::line_metrics::WordLayoutPlatform::Windows
    {
        // The scene can contain negative bearings or a halo. Allocate a
        // local surface from the glyph extents, preserving all advance and
        // caret positions in document coordinates.
        let em = jade_docx_layout::units::points_to_px(style.font_size_pt);
        let (left, right) = glyphs.iter().fold((0.0_f64, 0.0_f64), |(l, r), g| {
            (l.min(g.x_offset), r.max(g.x_offset))
        });
        let pad = em * 2.0;
        let bounds = [x + left - pad, y - pad, right - left + pad * 2.0, pad * 3.0];
        return context.with_text_scene_layer(bounds, || {
            paint_text_run_effects(context, run_text, x, y, style, fonts, glyphs, font_state)
        });
    }
    paint_text_run_effects(context, run_text, x, y, style, fonts, glyphs, font_state)
}

#[allow(clippy::too_many_arguments)]
fn paint_text_run_effects<P: Painter>(
    context: &P,
    run_text: RunText<'_>,
    x: f64,
    y: f64,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    let text = run_text.text;
    if let Some(enclosure) = style
        .effects
        .as_ref()
        .and_then(|effects| effects.enclosure.as_ref())
    {
        return draw_enclosed_character(
            context, text, x, y, enclosure, style, fonts, glyphs, font_state,
        );
    }
    if let Some(combine) = style
        .effects
        .as_ref()
        .and_then(|effects| effects.combine.as_ref())
    {
        return draw_combined_characters(
            context, text, x, y, combine, style, fonts, glyphs, font_state,
        );
    }
    // `w14:glow`: the glyphs drawn once with a soft, unoffset shadow of the
    // glow's colour, which haloes them; their own fill draws over it.
    if let Some((color, radius)) = style
        .effects
        .as_ref()
        .and_then(|effects| effects.glow.as_ref())
    {
        context.set_shadow_color(color);
        context.set_shadow_offset_x(0.0);
        context.set_shadow_offset_y(0.0);
        context.set_shadow_blur(*radius);
        // Twice: one blurred pass is fainter near the glyph than Word's glow.
        let halo = paint_text_run_glyphs(context, run_text, x, y, style, fonts, glyphs, font_state)
            .and_then(|()| {
                paint_text_run_glyphs(context, run_text, x, y, style, fonts, glyphs, font_state)
            });
        clear_text_shadow(context);
        halo?;
    }
    let shadow_applied = style.emboss || style.imprint || style.shadow;
    if shadow_applied {
        if try_draw_legacy_effect(context, text, x, y, style, fonts, glyphs, font_state)? {
            return Ok(());
        }
        if style.emboss || style.imprint {
            apply_emboss_shadow(context, style.font_size_pt, !style.emboss);
        } else {
            apply_text_shadow(context, style.font_size_pt);
        }
    }

    let result = paint_text_run_glyphs(context, run_text, x, y, style, fonts, glyphs, font_state);

    if shadow_applied {
        clear_text_shadow(context);
    }
    result?;
    // `w14:textOutline`: the glyph outlines stroked in their own colour over
    // the fill.
    if let Some((color, width)) = style
        .effects
        .as_ref()
        .and_then(|effects| effects.outline.as_ref())
    {
        let mut stroked = style.clone();
        stroked.outline = true;
        stroked.fill_color = Rc::clone(color);
        stroked.effects = None;
        context.set_stroke_style_str(color);
        context.set_line_width(width.max(0.5));
        stroke_text_run_glyphs(context, text, x, y, &stroked, fonts, glyphs, font_state)?;
        font_state.invalidate();
    }
    Ok(())
}

/// 組み文字 / 割注: the run's glyphs as two lines, the first half raised and
/// the second lowered, each starting where the run does, unscaled; 割注's
/// brackets at full size either side.
#[allow(clippy::too_many_arguments)]
fn draw_combined_characters<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    combine: &crate::draw_command::CombinedCharacters,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    // Word keeps a single half-size character on the surrounding baseline.
    let split = if glyphs.len() == 1 {
        0
    } else {
        glyphs.len().div_ceil(2)
    };
    let mut start_x = x + glyphs.first().map_or(0.0, |glyph| glyph.x_offset);
    font_state.set_fill_style_rc_if_changed(context, &style.fill_color);
    font_state.ensure_text_baseline_alphabetic(context);
    let first_font = glyphs
        .first()
        .and_then(|glyph| fonts.get(glyph.font_index as usize));
    // The glyph offsets already include the layout's compression into two
    // lines and the authored w:w scale. Recover the allocated advance before
    // stacking the glyphs, then fit the stacked drawing to that advance.
    // Applying text_scale_x directly would compress the two halves twice.
    let mut widths = Vec::with_capacity(glyphs.len());
    for glyph in glyphs {
        let width = match (fonts.get(glyph.font_index as usize), glyph.text(text)) {
            (Some(font), Some(value)) => {
                font_state.set_font_rc_if_changed(context, font);
                context.measure_text_width(value)?
            }
            _ => 0.0,
        };
        widths.push(width);
    }
    let allocated_width = glyphs.last().map_or(0.0, |last| {
        last.x_offset - glyphs[0].x_offset
            + widths.last().copied().unwrap_or(0.0) * style.text_scale_x
    });
    let (open_width, close_width) = match (combine.brackets.as_ref(), first_font) {
        (Some((open, close)), Some(font)) => {
            font_state.set_font_rc_if_changed(context, font);
            let advance = |mark: &str| -> Result<f64, P::Error> {
                let width =
                    match jade_docx_layout::combined_characters::word_combined_bracket_advance_px(
                        font, mark,
                    ) {
                        Some(width) => width,
                        None => context.measure_text_width(mark)?,
                    };
                Ok(width * 2.0)
            };
            (advance(open)?, advance(close)?)
        }
        _ => (0.0, 0.0),
    };
    // Layout scales both glyphs and tracking when flattening the group.
    // Dividing tracking by that scale recovers its distance in the raw
    // half-size font coordinates; the outer transform restores w:w alone.
    let spacing = if style.text_scale_x.is_finite() && style.text_scale_x > 0.0 {
        style.letter_spacing_px / style.text_scale_x
    } else {
        0.0
    };
    let row_width =
        |row: &[f64]| row.iter().sum::<f64>() + row.len().saturating_sub(1) as f64 * spacing;
    let stacked_width =
        row_width(&widths[..split]).max(row_width(&widths[split..])) + open_width + close_width;
    let scale = allocated_width / stacked_width;
    let scaled = scale.is_finite() && scale > 0.0 && (scale - 1.0).abs() > 1e-9;
    if scaled {
        context.save();
        context.translate(start_x, 0.0)?;
        context.scale(scale, 1.0)?;
        start_x = 0.0;
    }
    // A bracket at twice the run's size, sitting on the line's baseline.
    let bracket =
        |mark: &str, at: f64, font_state: &mut FontStateTracker| -> Result<(), P::Error> {
            if let Some(font) = first_font {
                font_state.set_font_rc_if_changed(context, font);
            }
            context.save();
            context.translate(at, y)?;
            context.scale(2.0, 2.0)?;
            context.fill_text(mark, 0.0, 0.0)?;
            context.restore();
            font_state.invalidate();
            Ok(())
        };
    if let Some((open, _)) = combine.brackets.as_ref() {
        bracket(open, start_x, font_state)?;
        start_x += open_width;
    }
    let mut widest = start_x;
    for (line, line_widths, baseline) in [
        (&glyphs[..split], &widths[..split], y - combine.raise),
        (
            &glyphs[split..],
            &widths[split..],
            if glyphs.len() == 1 {
                y
            } else {
                y + combine.lower
            },
        ),
    ] {
        let mut pen = start_x;
        for (index, (glyph, width)) in line.iter().zip(line_widths).enumerate() {
            if index > 0 {
                pen += spacing;
            }
            let (Some(font_descriptor), Some(glyph_text)) =
                (fonts.get(glyph.font_index as usize), glyph.text(text))
            else {
                continue;
            };
            font_state.set_font_rc_if_changed(context, font_descriptor);
            context.fill_text(glyph_text, pen, baseline)?;
            pen += width;
        }
        widest = widest.max(pen);
    }
    if let Some((_, close)) = combine.brackets.as_ref() {
        bracket(close, widest, font_state)?;
    }
    if scaled {
        context.restore();
    }
    font_state.invalidate();
    Ok(())
}

/// 囲い文字: the enclosure at the run's size and the character at two
/// thirds of it, centred inside, as Word's 文字のサイズを合わせる draws it.
#[allow(clippy::too_many_arguments)]
fn draw_enclosed_character<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    enclosure: &str,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    let Some(first) = glyphs.first() else {
        return Ok(());
    };
    let Some(font) = fonts.get(first.font_index as usize) else {
        return Ok(());
    };
    let start_x = x + first.x_offset;
    let inner: String = glyphs.iter().filter_map(|glyph| glyph.text(text)).collect();
    font_state.set_fill_style_rc_if_changed(context, &style.fill_color);
    font_state.ensure_text_baseline_alphabetic(context);
    font_state.set_font_rc_if_changed(context, font);
    let enclosure_width = context.measure_text_width(enclosure)?;
    context.fill_text(enclosure, start_x, y)?;
    let inner_width = context.measure_text_width(&inner)?;
    const SHRINK: f64 = 2.0 / 3.0;
    let em = style.font_size_pt as f64 * 96.0 / 72.0;
    context.save();
    context.translate(
        start_x + (enclosure_width - inner_width * SHRINK) * 0.5,
        // Raised so the smaller character sits in the middle of the
        // enclosure rather than on the baseline.
        y - em * 0.11,
    )?;
    context.scale(SHRINK, SHRINK)?;
    context.fill_text(&inner, 0.0, 0.0)?;
    context.restore();
    font_state.invalidate();
    Ok(())
}

/// Strokes each glyph of a run with the current stroke style.
#[allow(clippy::too_many_arguments)]
fn stroke_text_run_glyphs<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    let scale = style.text_scale_x;
    context.save();
    context.translate(0.0, y)?;
    context.scale(scale, 1.0)?;
    for glyph in glyphs {
        let (Some(font_descriptor), Some(glyph_text)) =
            (fonts.get(glyph.font_index as usize), glyph.text(text))
        else {
            continue;
        };
        font_state.set_font_rc_if_changed(context, font_descriptor);
        context.stroke_text(glyph_text, (x + glyph.x_offset) / scale, 0.0)?;
    }
    context.restore();
    font_state.invalidate();
    Ok(())
}

/// Applies a Word-style drop shadow to the canvas context. The offset and blur
/// scale with the font size so larger glyphs cast a proportionally larger
/// shadow. The shadow stays active until [`clear_text_shadow`] is called.
fn apply_text_shadow<P: Painter>(context: &P, font_size_pt: f32) {
    let offset = text_shadow_offset_px(font_size_pt);
    context.set_shadow_color("rgba(0, 0, 0, 0.35)");
    context.set_shadow_offset_x(offset);
    context.set_shadow_offset_y(offset);
    context.set_shadow_blur(offset * 0.5);
}

/// Word on Mac and Windows paints these legacy effects as ordered glyph copies.
/// Scaled, outlined, combined and shaped runs use the canvas shadow fallback.
#[allow(clippy::too_many_arguments)]
#[cold]
fn try_draw_legacy_effect<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<bool, P::Error> {
    use jade_docx_layout::line_metrics::{word_layout_platform, WordLayoutPlatform};

    let mac = word_layout_platform() == WordLayoutPlatform::Mac;
    let effects = u8::from(style.shadow) + u8::from(style.emboss) + u8::from(style.imprint);
    if effects != 1
        || (mac && !context.supports_text_decoration_paths())
        || style.outline
        || style.effects.is_some()
        || (style.text_scale_x - 1.0).abs() > f64::EPSILON
        || fonts.iter().any(|font| font_state.font_has_features(font))
    {
        return Ok(false);
    }
    record_replay_fallback_run(glyphs.len() as u64);
    clear_text_shadow(context);
    font_state.ensure_text_baseline_alphabetic(context);
    let gray: Rc<str> = Rc::from(if style.shadow { "#c0c0c0" } else { "#999999" });
    let black: Rc<str> = Rc::from("#000000");
    let depth = jade_docx_layout::units::points_to_px(0.96);
    let shadow_offset = jade_docx_layout::units::points_to_px(style.font_size_pt / 24.0);
    let decorate = |text, x, y| {
        if mac {
            context.fill_text_decoration_path(text, x, y)
        } else {
            context.fill_text_decoration(text, x, y)
        }
    };
    for glyph in glyphs {
        let (Some(font), Some(value)) = (fonts.get(glyph.font_index as usize), glyph.text(text))
        else {
            continue;
        };
        font_state.set_font_rc_if_changed(context, font);
        let gx = x + glyph.x_offset;
        if style.emboss {
            font_state.set_fill_style_rc_if_changed(context, &gray);
            decorate(value, gx, y)?;
            font_state.set_fill_style_rc_if_changed(context, &black);
            decorate(value, gx - 2.0 * depth, y - 2.0 * depth)?;
            font_state.set_fill_style_rc_if_changed(context, &style.fill_color);
            context.fill_text(value, gx - depth, y - depth)?;
        } else if style.imprint {
            font_state.set_fill_style_rc_if_changed(context, &black);
            decorate(value, gx + 2.0 * depth, y + 2.0 * depth)?;
            font_state.set_fill_style_rc_if_changed(context, &gray);
            decorate(value, gx, y)?;
            font_state.set_fill_style_rc_if_changed(context, &style.fill_color);
            context.fill_text(value, gx + depth, y + depth)?;
        } else {
            font_state.set_fill_style_rc_if_changed(context, &gray);
            decorate(value, gx + shadow_offset, y + shadow_offset)?;
            font_state.set_fill_style_rc_if_changed(context, &style.fill_color);
            context.fill_text(value, gx, y)?;
        }
    }
    Ok(true)
}

/// Applies a light highlight shadow to fake an embossed (raised) or imprinted
/// (engraved) look. On a light page, a white highlight cast below-right reads as
/// raised, while the same highlight cast above-left reads as pressed in. The
/// `engrave` flag flips the offset direction. The effect stays active until
/// [`clear_text_shadow`] is called.
fn apply_emboss_shadow<P: Painter>(context: &P, font_size_pt: f32, engrave: bool) {
    let offset = emboss_shadow_offset_px(font_size_pt);
    let signed = if engrave { -offset } else { offset };
    context.set_shadow_color("rgba(255, 255, 255, 0.7)");
    context.set_shadow_offset_x(signed);
    context.set_shadow_offset_y(signed);
    context.set_shadow_blur(0.0);
}

/// Highlight offset (in CSS px) for an emboss/imprint run, scaled with the font
/// size and clamped to at least 1px so the effect stays visible at small sizes.
fn emboss_shadow_offset_px(font_size_pt: f32) -> f64 {
    ((font_size_pt as f64) * 0.05).max(1.0)
}

/// Stroke width (in CSS px) for a `w:outline` run, scaled with the font size and
/// clamped to at least 1px so the hollow glyph outline stays visible at small
/// sizes without flooding the interior at large sizes.
fn outline_line_width_px(font_size_pt: f32) -> f64 {
    ((font_size_pt as f64) * 0.04).max(1.0)
}

/// Drop-shadow offset (in CSS px) for a `w:shadow` run, scaled with the font
/// size and clamped to at least 1px so small text still casts a visible shadow.
fn text_shadow_offset_px(font_size_pt: f32) -> f64 {
    ((font_size_pt as f64) * 0.08).max(1.0)
}

/// Resets the canvas drop shadow to the inert default so subsequent draws are
/// not shadowed.
fn clear_text_shadow<P: Painter>(context: &P) {
    context.set_shadow_color("rgba(0, 0, 0, 0)");
    context.set_shadow_offset_x(0.0);
    context.set_shadow_offset_y(0.0);
    context.set_shadow_blur(0.0);
}

// Outline selection is rare. Keep feature/platform checks out of ordinary
// glyph painting so its existing batch path remains small and inlineable.
#[cold]
#[inline(never)]
fn isolated_outline_platform(
    style: &TextStyle,
    fonts: &[Rc<str>],
    font_state: &mut FontStateTracker,
) -> Option<WordLayoutPlatform> {
    (!style.shadow
        && !style.emboss
        && !style.imprint
        && style.effects.is_none()
        && (style.text_scale_x - 1.0).abs() <= f64::EPSILON
        && !fonts.iter().any(|font| font_state.font_has_features(font)))
    .then(word_layout_platform)
}

/// Word realizes GDI glyph outlines on its 600 dpi em grid: the original
/// 12/20/40 pt control PDFs use 12/20.04/39.96 pt text sizes. Preserve style
/// and family while using that realized size for Windows contour painting.
#[cold]
fn windows_outline_font(source: &Rc<str>) -> Rc<str> {
    let Some(end) = source.find("pt ") else {
        return Rc::clone(source);
    };
    let start = source[..end]
        .char_indices()
        .rev()
        .find(|(_, character)| character.is_whitespace())
        .map_or(0, |(index, character)| index + character.len_utf8());
    let Ok(size) = source[start..end].parse::<f64>() else {
        return Rc::clone(source);
    };
    let realized = (size * 600.0 / 72.0).round() * 72.0 / 600.0;
    if !size.is_finite() || !realized.is_finite() || realized <= 0.0 || size == realized {
        return Rc::clone(source);
    }
    Rc::from(format!(
        "{}{}{}",
        &source[..start],
        realized,
        &source[end..]
    ))
}

#[cold]
#[allow(clippy::too_many_arguments)]
fn draw_unscaled_outline_glyphs<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
    platform: Option<WordLayoutPlatform>,
) -> Result<(), P::Error> {
    record_replay_fallback_run(glyphs.len() as u64);
    let realized: Vec<_>;
    let fonts = if platform == Some(WordLayoutPlatform::Windows) {
        realized = fonts.iter().map(windows_outline_font).collect();
        &realized[..]
    } else {
        fonts
    };
    let join = platform.map(|platform| match platform {
        WordLayoutPlatform::Mac => TextStrokeJoin::Miter,
        WordLayoutPlatform::Windows => TextStrokeJoin::Round,
    });
    for glyph in glyphs {
        let Some(font_descriptor) = fonts.get(glyph.font_index as usize) else {
            continue;
        };
        let Some(glyph_text) = glyph.text(text) else {
            continue;
        };
        font_state.set_font_rc_if_changed(context, font_descriptor);
        if let Some(join) = join {
            context.stroke_text_as_path(glyph_text, x + glyph.x_offset, y, join)?;
        } else {
            context.stroke_text(glyph_text, x + glyph.x_offset, y)?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint_text_run_glyphs<P: Painter>(
    context: &P,
    run_text: RunText<'_>,
    x: f64,
    y: f64,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    let RunText {
        text, has_arabic, ..
    } = run_text;
    font_state.set_fill_style_rc_if_changed(context, &style.fill_color);
    font_state.ensure_text_baseline_alphabetic(context);

    // `w:outline` (§17.3.2.23): draw the glyphs as hollow stroked outlines using
    // the run's color, rather than solid fills. The glyph-batch fast path only
    // fills, so outline runs always take the per-glyph stroke path below.
    let outline_platform = if style.outline {
        let platform = isolated_outline_platform(style, fonts, font_state);
        context.set_stroke_style_str(&style.fill_color);
        // The stroke width is constant across font sizes in Word's PDFs.
        context.set_line_width(match platform {
            Some(WordLayoutPlatform::Mac) => points_to_px(0.24),
            Some(WordLayoutPlatform::Windows) => points_to_px(0.14),
            None => outline_line_width_px(style.font_size_pt),
        });
        platform
    } else {
        None
    };

    let needs_scale = (style.text_scale_x - 1.0).abs() > f64::EPSILON;

    if needs_scale {
        record_replay_fallback_run(glyphs.len() as u64);
        if windows_pdf_text::try_draw_scaled_cells(
            context,
            text,
            (x, y),
            style,
            fonts,
            glyphs,
            font_state,
        )? {
            return Ok(());
        }
        // For scaled text, apply transform once for the entire run.
        context.save();
        context.translate(0.0, y)?;
        context.scale(style.text_scale_x, 1.0)?;
        for glyph in glyphs {
            let Some(font_descriptor) = fonts.get(glyph.font_index as usize) else {
                continue;
            };
            let Some(glyph_text) = glyph.text(text) else {
                continue;
            };
            font_state.set_font_rc_if_changed(context, font_descriptor);
            let gx = (x + glyph.x_offset) / style.text_scale_x;
            if style.outline {
                context.stroke_text(glyph_text, gx, 0.0)?;
            } else {
                context.fill_text(glyph_text, gx, 0.0)?;
            }
        }
        context.restore();
        font_state.invalidate();
        return Ok(());
    }

    if style.outline {
        return draw_unscaled_outline_glyphs(
            context,
            text,
            x,
            y,
            fonts,
            glyphs,
            font_state,
            outline_platform,
        );
    }

    if let Some(dpi) = context.text_output_dpi() {
        if windows_pdf_text::try_draw(context, text, x, y, style, fonts, glyphs, font_state, dpi)? {
            record_replay_fallback_run(glyphs.len() as u64);
            return Ok(());
        }
    }

    // Draw each glyph at its pre-calculated position.
    //
    // NOTE: We intentionally do NOT batch consecutive same-font glyphs into a
    // single fillText call here. While batching reduces WASM→JS boundary
    // crossings, it causes the browser to apply its own kerning/letter-spacing
    // to the concatenated string, producing a different total width than the
    // individually measured glyphs used during layout. This mismatch causes
    // visible paragraph expansion/contraction when cache-replayed commands are
    // drawn at positions computed from individual glyph measurements.
    if (has_arabic || fonts.iter().any(|font| font_state.font_has_features(font)))
        && try_fill_featured_glyph_run(
            context,
            (text, has_arabic),
            x,
            y,
            fonts,
            glyphs,
            font_state,
        )?
    {
        record_replay_batch_run(glyphs.len() as u64);
        return Ok(());
    }
    if try_execute_bmp_glyph_run_batch(context, run_text, x, y, fonts, glyphs, font_state)? {
        record_replay_batch_run(glyphs.len() as u64);
        return Ok(());
    }
    record_replay_fallback_run(glyphs.len() as u64);
    for glyph in glyphs {
        let Some(font_descriptor) = fonts.get(glyph.font_index as usize) else {
            continue;
        };
        let Some(glyph_text) = glyph.text(text) else {
            continue;
        };
        font_state.set_font_rc_if_changed(context, font_descriptor);
        context.fill_text(glyph_text, x + glyph.x_offset, y)?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn draw_text_run_glyphs<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    style: &TextStyle,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    paint_text_run_glyphs(
        context,
        RunText {
            text,
            has_arabic: text_has_arabic(text),
            bmp_stride: CommandText::from(text).bmp_stride(),
        },
        x,
        y,
        style,
        fonts,
        glyphs,
        font_state,
    )
}

// Keep the temporary shaping buffer out of the ordinary glyph replay path.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn try_fill_featured_glyph_run<P: Painter>(
    context: &P,
    run_text: (&str, bool),
    x: f64,
    y: f64,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<bool, P::Error> {
    const LOCAL_CAPACITY: usize = 32;
    let characters = glyphs.iter().filter_map(|glyph| {
        Some(PlacedCharacter {
            start: glyph.text_start as usize,
            end: glyph.text_end as usize,
            font: fonts.get(glyph.font_index as usize)?.as_ref(),
            x_offset: glyph.x_offset,
        })
    });
    let mut inline;
    let heap;
    let characters = if glyphs.len() <= LOCAL_CAPACITY {
        inline = [const {
            PlacedCharacter {
                start: 0,
                end: 0,
                font: "",
                x_offset: 0.0,
            }
        }; LOCAL_CAPACITY];
        let mut count = 0;
        for (character, slot) in characters.zip(&mut inline) {
            *slot = character;
            count += 1;
        }
        &inline[..count]
    } else {
        heap = characters.collect::<Vec<_>>();
        heap.as_slice()
    };
    if characters.is_empty() {
        return Ok(false);
    }
    try_fill_featured_text_with_arabic(context, run_text, x, y, characters, &mut |context, font| {
        font_state.set_font_if_changed(context, font);
    })
}

/// One character of a text run as layout placed it: its byte range in the
/// run's text, its font, and its x from the run's origin.
pub(crate) struct PlacedCharacter<'a> {
    pub start: usize,
    pub end: usize,
    pub font: &'a str,
    pub x_offset: f64,
}

#[inline]
fn has_zero_byte(word: u64) -> bool {
    const ONES: u64 = u64::from_ne_bytes([1; 8]);
    const HIGH_BITS: u64 = u64::from_ne_bytes([0x80; 8]);
    (word.wrapping_sub(ONES) & !word & HIGH_BITS) != 0
}

#[inline]
pub(super) fn word_may_contain_text_flag(bytes: u64, e0_mask: u64) -> bool {
    // D8..DF also admits DC, DE, and DF, which the exact scan skips.
    has_zero_byte((bytes & u64::from_ne_bytes([0xf8; 8])) ^ u64::from_ne_bytes([0xd8; 8]))
        || has_zero_byte((bytes ^ u64::from_ne_bytes([0xe0; 8])) & e0_mask)
        || {
            let ef = bytes ^ u64::from_ne_bytes([0xef; 8]);
            has_zero_byte(ef) && {
                // After EF, bits 0x1c identify 9C..9F and BC..BF, outside the
                // Arabic ranges. The last lane has no lookahead.
                let next = bytes >> 8;
                let non_arabic_lanes =
                    (next & (next << 1) & (next << 2)) << 3 & u64::from_ne_bytes([0x80; 8]);
                has_zero_byte(ef | non_arabic_lanes)
            }
        }
}

#[inline]
pub(crate) fn text_has_arabic(text: &str) -> bool {
    if text.is_ascii() {
        return false;
    }
    let (words, tail) = text.as_bytes().as_chunks::<8>();
    let scan_start = words
        .iter()
        .position(|word| word_may_contain_text_flag(u64::from_le_bytes(*word), u64::MAX))
        .map_or(text.len() - tail.len(), |index| index * 8);
    text.as_bytes()[scan_start..]
        .iter()
        .position(|&byte| matches!(byte, 0xd8..=0xdb | 0xdd | 0xe0 | 0xef))
        .is_some_and(|start| {
            text[scan_start + start..]
                .chars()
                .any(jade_painter::is_arabic)
        })
}

/// Shapes Arabic joining and requested OpenType features a font span at a
/// time. Each cluster keeps the x supplied by layout, including RTL spans
/// whose glyph steps arrive in visual order.
///
/// Returns `Ok(false)` when there is no shaping to try. A span the painter
/// declines is drawn at its existing character positions.
pub(crate) fn try_fill_featured_text<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    characters: &[PlacedCharacter<'_>],
    set_font: &mut dyn FnMut(&P, &str),
) -> Result<bool, P::Error> {
    try_fill_featured_text_with_arabic(
        context,
        (text, text_has_arabic(text)),
        x,
        y,
        characters,
        set_font,
    )
}

fn try_fill_featured_text_with_arabic<P: Painter>(
    context: &P,
    run_text: (&str, bool),
    x: f64,
    y: f64,
    characters: &[PlacedCharacter<'_>],
    set_font: &mut dyn FnMut(&P, &str),
) -> Result<bool, P::Error> {
    let (text, has_arabic) = run_text;
    if !has_arabic
        && !characters
            .iter()
            .any(|character| jade_painter::font_features::has_features(character.font))
    {
        return Ok(false);
    }
    // Short spans fit inline. Longer spans share a buffer that only allocates
    // when a span exceeds its capacity.
    let mut inline_clusters = [(0, 0.0); 16];
    let mut overflow_clusters = Vec::new();
    let mut index = 0;
    while index < characters.len() {
        let first = &characters[index];
        let is_arabic = |character: &PlacedCharacter<'_>| {
            text.get(character.start..character.end)
                .is_some_and(|glyph| glyph.starts_with(jade_painter::is_arabic))
        };
        let arabic = is_arabic(first);
        let rtl = arabic
            && characters
                .get(index + 1)
                .is_some_and(|next| next.end == first.start);
        let mut end = index + 1;
        while end < characters.len()
            && (std::ptr::eq(characters[end].font, first.font)
                || characters[end].font == first.font)
            && is_arabic(&characters[end]) == arabic
            && if rtl {
                characters[end].end == characters[end - 1].start
            } else {
                characters[end].start == characters[end - 1].end
            }
        {
            end += 1;
        }
        let group = &characters[index..end];
        set_font(context, first.font);
        let shaped = if arabic || jade_painter::font_features::has_features(first.font) {
            let last = &group[group.len() - 1];
            let start = if rtl { last.start } else { first.start };
            let stop = if rtl { first.end } else { last.end };
            match text.get(start..stop) {
                Some(stretch) => {
                    let positions = group
                        .iter()
                        .map(|character| (character.start - start, x + character.x_offset));
                    let clusters = if let Some(inline) = inline_clusters.get_mut(..group.len()) {
                        for (cluster, position) in inline.iter_mut().zip(positions) {
                            *cluster = position;
                        }
                        inline
                    } else {
                        overflow_clusters.clear();
                        overflow_clusters.extend(positions);
                        overflow_clusters.as_mut_slice()
                    };
                    if rtl {
                        clusters.reverse();
                    }
                    if context.try_fill_shaped_text(stretch, clusters, y)? {
                        true
                    } else if arabic {
                        // A platform canvas shapes the complete span itself.
                        // The x of the first visual cluster is its left edge.
                        context.fill_text(stretch, x + first.x_offset, y)?;
                        true
                    } else {
                        false
                    }
                }
                None => false,
            }
        } else {
            false
        };
        if !shaped {
            for character in group {
                if let Some(glyph) = text.get(character.start..character.end) {
                    context.fill_text(glyph, x + character.x_offset, y)?;
                }
            }
        }
        index = end;
    }
    Ok(true)
}

/// `text` is already valid UTF-8. A single BMP scalar therefore has one of
/// these byte shapes; no decoding and re-encoding is needed to copy the glyph.
#[inline]
pub(crate) fn try_append_bmp_glyph(output: &mut String, text: &str) -> bool {
    match text.as_bytes() {
        [0..=0x7f] => output.push_str(&text[..1]),
        [0xc2..=0xdf, _] => output.push_str(&text[..2]),
        [0xe0..=0xef, _, _] => output.push_str(&text[..3]),
        _ => return false,
    }
    true
}

#[inline]
pub(crate) fn is_single_bmp_glyph(text: &str) -> bool {
    matches!(
        text.as_bytes(),
        [0..=0x7f] | [0xc2..=0xdf, _] | [0xe0..=0xef, _, _]
    )
}

/// A valid UTF-8 string already guarantees the continuation bytes following
/// a leading byte. Check the scalar width and requested end once; the common
/// consecutive batch can then borrow its source span without slicing and
/// validating the same boundaries for every glyph.
#[inline]
pub(crate) fn is_single_bmp_glyph_range(text: &str, start: usize, end: usize) -> bool {
    // For valid UTF-8, the first byte's high nibble determines the width.
    // Zero rejects continuation bytes and four-byte scalars.
    const BMP_WIDTHS: [u8; 16] = [1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 2, 2, 3, 0];
    let Some(&first) = text.as_bytes().get(start) else {
        return false;
    };
    let width = BMP_WIDTHS[usize::from(first >> 4)];
    width != 0 && end == start + usize::from(width)
}

fn try_execute_bmp_glyph_run_batch<P: Painter>(
    context: &P,
    source: RunText<'_>,
    x: f64,
    y: f64,
    fonts: &[Rc<str>],
    glyphs: &[crate::draw_command::GlyphRunStep],
    font_state: &mut FontStateTracker,
) -> Result<bool, P::Error> {
    if glyphs.len() < context.min_glyph_run_batch_len() {
        return Ok(false);
    }
    let Some(first_glyph) = glyphs.first() else {
        return Ok(false);
    };
    let first_font_index = first_glyph.font_index;
    let Some(first_font) = fonts.get(first_font_index as usize) else {
        return Ok(false);
    };
    // Runs up to 64 glyphs use a stack buffer. Longer runs keep the
    // same exact positions in a heap buffer rather than truncating the batch.
    const LOCAL_CAPACITY: usize = 64;
    // Every submitted position is written below. Avoid clearing unused stack
    // slots or zeroing a heap allocation that the loop immediately replaces.
    let mut local_positions = [MaybeUninit::<f64>::uninit(); LOCAL_CAPACITY];
    let mut heap_positions;
    let x_positions = if glyphs.len() <= local_positions.len() {
        &mut local_positions[..glyphs.len()]
    } else {
        heap_positions = vec![MaybeUninit::<f64>::uninit(); glyphs.len()];
        &mut heap_positions[..]
    };
    let run_text = source.text;
    // The buffer stores UTF-8 bytes, not glyphs: a BMP character needs up to
    // three bytes. Use the source length as a bounded estimate so dense CJK
    // runs do not repeatedly grow, without reserving an entire large source
    // string when this batch references only a few glyphs.
    let text_capacity = run_text
        .len()
        .clamp(glyphs.len(), glyphs.len().saturating_mul(3));
    // Cached runs normally reference consecutive characters. Borrow that source
    // span until a gap, repetition or reordering requires a concatenated copy.
    let text_start = first_glyph.text_start as usize;
    let mut text_end = text_start;
    let mut copied_text: Option<String> = None;
    let mut suffix_start = glyphs.len();
    let stride = source.bmp_stride;
    if stride != 0
        && fonts.len() == 1
        && text_start == 0
        && glyphs.len() * stride == run_text.len()
        && u32::try_from(run_text.len()).is_ok()
    {
        // The text is immutable, but the ranges and font slots can
        // change. Accumulate all differences while translating the
        // positions, with no early branch per glyph. On a mismatch
        // revalidate the full run below, including gaps and reordering.
        let mut mismatch = 0u32;
        let mut start = 0u32;
        for (glyph, x_position) in glyphs.iter().zip(x_positions.iter_mut()) {
            let end = start + stride as u32;
            mismatch |=
                (glyph.text_start ^ start) | (glyph.text_end ^ end) | u32::from(glyph.font_index);
            x_position.write(x + glyph.x_offset);
            start = end;
        }
        if mismatch == 0 {
            text_end = run_text.len();
        } else {
            suffix_start = 0;
        }
    } else {
        for (index, (glyph, x_position)) in glyphs.iter().zip(x_positions.iter_mut()).enumerate() {
            let start = glyph.text_start as usize;
            if glyph.font_index != first_font_index || start != text_end {
                suffix_start = index;
                break;
            }
            let end = glyph.text_end as usize;
            if !is_single_bmp_glyph_range(run_text, start, end) {
                return Ok(false);
            }
            text_end = end;
            x_position.write(x + glyph.x_offset);
        }
    }

    let mut single_font_run = true;
    for (glyph, x_position) in glyphs[suffix_start..]
        .iter()
        .zip(x_positions[suffix_start..].iter_mut())
    {
        // The common font slot was validated before allocating buffers.
        // Distinct slots remain distinct even when descriptors alias.
        if glyph.font_index != first_font_index {
            if fonts.get(glyph.font_index as usize).is_none() {
                return Ok(false);
            }
            single_font_run = false;
        }
        let start = glyph.text_start as usize;
        let end = glyph.text_end as usize;
        if !is_single_bmp_glyph_range(run_text, start, end) {
            return Ok(false);
        }
        if let Some(text) = &mut copied_text {
            text.push_str(&run_text[start..end]);
        } else if start == text_end {
            text_end = end;
        } else {
            let mut text = String::with_capacity(text_capacity);
            text.push_str(&run_text[text_start..text_end]);
            text.push_str(&run_text[start..end]);
            copied_text = Some(text);
        }
        x_position.write(x + glyph.x_offset);
    }

    // SAFETY: the slice and glyph list have the same length, and the completed
    // loops wrote every slot. Early validation failures return before this
    // conversion. MaybeUninit<f64> has f64's size/alignment, and both backing
    // buffers stay alive and immutable through the painter call.
    let x_positions = unsafe {
        std::slice::from_raw_parts(x_positions.as_ptr().cast::<f64>(), x_positions.len())
    };

    // Every endpoint in the borrowed span was checked by glyph.text above.
    let text = copied_text
        .as_deref()
        .unwrap_or(&run_text[text_start..text_end]);
    if single_font_run {
        font_state.set_font_rc_if_changed(context, first_font);
        if !context.try_fill_glyph_run_batch(text, x_positions, y)? {
            return Ok(false);
        }
    } else {
        if !try_mixed_glyph_batch(context, text, x_positions, y, fonts, glyphs)? {
            return Ok(false);
        }
        // The multi-font JS helper mutates `ctx.font` directly while preserving exact
        // glyph positions. Invalidate tracked canvas state so later Rust-side draws do
        // not assume the pre-batch font is still active.
        font_state.invalidate();
    }
    Ok(true)
}

/// Executes a list of DrawCommands on the given canvas context.
pub fn execute_commands<P: Painter>(context: &P, commands: &[DrawCommand]) -> Result<(), P::Error> {
    let mut font_state = FontStateTracker::new();
    execute_commands_with_font_state(context, commands, &mut font_state)
}

/// Executes a list of DrawCommands on the given canvas context with font state tracking.
///
/// This variant allows callers to share a font state tracker across multiple
/// command batches, maximizing the benefit of font caching.
pub fn execute_commands_with_font_state<P: Painter>(
    context: &P,
    commands: &[DrawCommand],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    for command in commands {
        execute_command_with_font_state(context, command, font_state)?;
    }
    Ok(())
}

/// Executes draw commands with a y-axis offset applied via canvas translate,
/// avoiding the need to clone each command with `with_y_offset`.
///
/// When `y_offset` is zero (or negligible), delegates directly to
/// `execute_commands_with_font_state` without any translate overhead.
pub fn execute_commands_with_y_offset<P: Painter>(
    context: &P,
    commands: &[DrawCommand],
    y_offset: f64,
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    if y_offset.abs() < f64::EPSILON {
        return execute_commands_with_font_state(context, commands, font_state);
    }
    context.save();
    context.translate(0.0, y_offset)?;
    // Invalidate font/fill state because save() pushes canvas state.
    font_state.invalidate();
    let result = execute_commands_with_font_state(context, commands, font_state);
    context.restore();
    font_state.invalidate();
    result
}

/// Executes text drawing without letter spacing.
#[allow(dead_code)]
fn execute_text<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    style: &TextStyle,
) -> Result<f64, P::Error> {
    let mut font_state = FontStateTracker::new();
    execute_text_with_font_state(context, text, x, y, style, &mut font_state)
}

/// Executes text drawing without letter spacing, with font state tracking.
fn execute_text_with_font_state<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    style: &TextStyle,
    font_state: &mut FontStateTracker,
) -> Result<f64, P::Error> {
    if text.is_empty() {
        return Ok(0.0);
    }

    // Keep replayed body text on alphabetic baseline even if callers changed it.
    font_state.ensure_text_baseline_alphabetic(context);
    if style.requires_advanced_layout() {
        return execute_text_with_spacing_and_font_state(
            context, text, x, y, 0.0, style, font_state,
        );
    }

    font_state.set_fill_style_rc_if_changed(context, &style.fill_color);
    record_replay_text_run(text.graphemes(true).count() as u64);

    if let Some(physical_font) = windows_pdf_text::single_scalar_font(context, text, style) {
        let logical_font = style.font_for_grapheme(text, classify_script(text));
        font_state.set_font_if_changed(context, logical_font);
        let width = font_state.measure_text_cached(context, text, logical_font)?;
        font_state.set_font_rc_if_changed(context, &physical_font);
        context.fill_text(text, x, y)?;
        return Ok(width);
    }

    let mut width = 0.0;
    let mut cursor_x = x;
    // Group consecutive graphemes by the resolved font descriptor.
    let mut current_font: Option<&str> = None;
    // Take the tracker's segment buffer to avoid per-call allocation.
    // The buffer retains its heap capacity across calls.
    let mut segment = std::mem::take(&mut font_state.segment_buf);
    segment.clear();

    for grapheme in text.graphemes(true) {
        let script = classify_script(grapheme);
        let font = style.font_for_grapheme(grapheme, script);
        match current_font {
            Some(active) if active == font => {}
            Some(active) => {
                // Flush the current segment before changing font
                if !segment.is_empty() {
                    font_state.set_font_if_changed(context, active);
                    // Measure first (with caching), then draw
                    let segment_width =
                        font_state.measure_text_cached(context, &segment, active)?;
                    context.fill_text(&segment, cursor_x, y)?;
                    cursor_x += segment_width;
                    width += segment_width;
                    segment.clear();
                }
                current_font = Some(font);
            }
            None => {
                current_font = Some(font);
            }
        }
        segment.push_str(grapheme);
    }

    // Flush any remaining segment
    if let Some(active) = current_font {
        if !segment.is_empty() {
            font_state.set_font_if_changed(context, active);
            // Measure first (with caching), then draw
            let segment_width = font_state.measure_text_cached(context, &segment, active)?;
            context.fill_text(&segment, cursor_x, y)?;
            width += segment_width;
        }
    }

    // Return the buffer to the tracker for reuse in future calls.
    font_state.segment_buf = segment;

    Ok(width)
}

/// Executes text drawing with letter spacing.
#[allow(dead_code)]
fn execute_text_with_spacing<P: Painter>(
    context: &P,
    text: &str,
    x: f64,
    y: f64,
    letter_spacing: f64,
    style: &TextStyle,
) -> Result<f64, P::Error> {
    let mut font_state = FontStateTracker::new();
    execute_text_with_spacing_and_font_state(
        context,
        text,
        x,
        y,
        letter_spacing,
        style,
        &mut font_state,
    )
}

/// Executes text drawing with letter spacing and font state tracking.
fn execute_text_with_spacing_and_font_state<P: Painter>(
    context: &P,
    text: &str,
    mut x: f64,
    y: f64,
    letter_spacing: f64,
    style: &TextStyle,
    font_state: &mut FontStateTracker,
) -> Result<f64, P::Error> {
    if text.is_empty() {
        return Ok(0.0);
    }

    // Keep replayed body text on alphabetic baseline even if callers changed it.
    font_state.ensure_text_baseline_alphabetic(context);
    font_state.set_fill_style_rc_if_changed(context, &style.fill_color);

    if letter_spacing.abs() < f64::EPSILON && !style.requires_advanced_layout() {
        return execute_text_with_font_state(context, text, x, y, style, font_state);
    }

    let text_scale_x = if style.text_scale_x.is_finite() && style.text_scale_x > 0.0 {
        style.text_scale_x
    } else {
        1.0
    };
    let needs_scale = (text_scale_x - 1.0).abs() > f64::EPSILON;
    let mut width = 0.0;
    let mut iter = text.graphemes(true).peekable();
    // Use per-grapheme font switching to mirror Word's ascii/hAnsi behavior.
    let mut current_font = style.font_for_script(ScriptCategory::Latin);
    let mut prev_grapheme: Option<&str> = None;
    let mut prev_font: Option<&str> = None;
    let mut prev_raw_glyph_width: Option<f64> = None;
    font_state.set_font_if_changed(context, current_font);

    // Apply horizontal scale once for the entire run instead of per-grapheme.
    // Each grapheme's x position is pre-divided by text_scale_x so that after
    // the canvas transform the visual position is correct.
    if needs_scale {
        context.save();
        context.translate(0.0, y)?;
        context.scale(text_scale_x, 1.0)?;
    }

    while let Some(grapheme) = iter.next() {
        let script = classify_script(grapheme);
        let font = style.font_for_grapheme(grapheme, script);
        if font != current_font {
            current_font = font;
            font_state.set_font_if_changed(context, current_font);
        }
        // Measure first (with caching), then draw
        let raw_glyph_width = font_state.measure_text_cached(context, grapheme, current_font)?;
        let glyph_width = raw_glyph_width * text_scale_x;
        if style.enable_pair_kerning
            && prev_grapheme.is_some()
            && prev_font == Some(current_font)
            && prev_raw_glyph_width.is_some()
        {
            // Reuse the tracker's pair buffer to avoid per-iteration allocation.
            let mut pair = std::mem::take(&mut font_state.pair_buf);
            pair.clear();
            pair.push_str(prev_grapheme.unwrap_or_default());
            pair.push_str(grapheme);
            let pair_raw_width = font_state.measure_text_cached(context, &pair, current_font)?;
            font_state.pair_buf = pair;
            let raw_adjustment =
                pair_raw_width - prev_raw_glyph_width.unwrap_or_default() - raw_glyph_width;
            if raw_adjustment.is_finite() {
                let kerning_adjustment = raw_adjustment * text_scale_x;
                x += kerning_adjustment;
                width += kerning_adjustment;
            }
        }
        if needs_scale {
            // Canvas is already scaled; draw at unscaled x position so the
            // scale transform produces the correct visual position.
            context.fill_text(grapheme, x / text_scale_x, 0.0)?;
        } else {
            context.fill_text(grapheme, x, y)?;
        }
        x += glyph_width;
        width += glyph_width;

        if iter.peek().is_some() {
            x += letter_spacing;
            width += letter_spacing;
        }

        prev_grapheme = Some(grapheme);
        prev_font = Some(current_font);
        prev_raw_glyph_width = Some(raw_glyph_width);
    }

    if needs_scale {
        context.restore();
        font_state.invalidate();
    }

    Ok(width)
}

/// Executes strikethrough drawing.
fn execute_strike_through<P: Painter>(
    context: &P,
    start_x: f64,
    baseline_y: f64,
    width: f64,
    font_size_pt: f32,
    color: &str,
    double: bool,
) -> Result<(), P::Error> {
    if width <= 0.0 {
        return Ok(());
    }

    let font_px = points_to_px(font_size_pt);
    let strike_y = baseline_y - font_px * 0.3;

    context.save();
    context.set_stroke_style_str(color);
    context.set_line_width((font_px * 0.05).max(1.0));
    context.begin_path();
    if double {
        // Two parallel lines straddling the single-strike baseline.
        let gap = (font_px * 0.06).max(1.0);
        context.move_to(start_x, strike_y - gap);
        context.line_to(start_x + width, strike_y - gap);
        context.move_to(start_x, strike_y + gap);
        context.line_to(start_x + width, strike_y + gap);
    } else {
        context.move_to(start_x, strike_y);
        context.line_to(start_x + width, strike_y);
    }
    context.stroke();
    context.restore();

    Ok(())
}

/// Executes underline drawing.
pub(crate) fn execute_underline<P: Painter>(
    context: &P,
    start_x: f64,
    baseline_y: f64,
    width: f64,
    font_size_pt: f32,
    color: &str,
    kind: Option<&str>,
) -> Result<(), P::Error> {
    if width <= 0.0 {
        return Ok(());
    }

    context.save();
    context.set_stroke_style_str(color);
    stroke_underline_with_kind(context, start_x, baseline_y, width, font_size_pt, kind)?;
    context.restore();

    Ok(())
}

/// Strokes an underline of the given `w:u` kind (§17.3.2.40) with the current
/// stroke style. The caller owns save/restore; line width and dash pattern are
/// set here. Unknown kinds fall back to the single rule. `words` is split into
/// non-whitespace spans by the renderer before commands reach this executor.
pub(crate) fn stroke_underline_with_kind<P: Painter>(
    context: &P,
    start_x: f64,
    baseline_y: f64,
    width: f64,
    font_size_pt: f32,
    kind: Option<&str>,
) -> Result<(), P::Error> {
    if width <= 0.0 {
        return Ok(());
    }
    let font_px = points_to_px(font_size_pt);
    let underline_y = baseline_y + font_px * 0.15;
    let base = (font_px * 0.05).max(1.0);
    let kind = kind.unwrap_or("single");
    let heavy = matches!(
        kind,
        "thick"
            | "dottedHeavy"
            | "dashedHeavy"
            | "dashLongHeavy"
            | "dashDotHeavy"
            | "dashDotDotHeavy"
            | "wavyHeavy"
    );
    let line_width = if heavy { base * 2.0 } else { base };
    context.set_line_width(line_width);

    if matches!(kind, "wave" | "wavyHeavy" | "wavyDouble") {
        stroke_wave(context, start_x, underline_y, width, font_px);
        if kind == "wavyDouble" {
            stroke_wave(
                context,
                start_x,
                underline_y + line_width * 2.5,
                width,
                font_px,
            );
        }
        return Ok(());
    }

    if kind == "double" {
        // Keep a visible gap between the two rules; at small sizes a 2×
        // offset collapses into one thick line after canvas scaling.
        for y in [underline_y, underline_y + (line_width + base * 2.0)] {
            context.begin_path();
            context.move_to(start_x, y);
            context.line_to(start_x + width, y);
            context.stroke();
        }
        return Ok(());
    }

    let dash = underline_dash_pattern(kind, base);
    if let Some(pattern) = dash.as_ref() {
        context.set_line_dash(pattern);
    }
    context.begin_path();
    context.move_to(start_x, underline_y);
    context.line_to(start_x + width, underline_y);
    context.stroke();
    if dash.is_some() {
        context.set_line_dash(&[]);
    }
    Ok(())
}

/// Dash pattern for a `w:u` kind, scaled by the base line width. `None`
/// means a solid stroke. Heavy variants share their base pattern; the stroke
/// width difference is applied by the caller.
pub(crate) fn underline_dash_pattern(kind: &str, base: f64) -> Option<Vec<f64>> {
    match kind {
        "dotted" | "dottedHeavy" => Some(vec![base, base * 1.6]),
        "dash" | "dashedHeavy" => Some(vec![base * 4.0, base * 2.0]),
        "dashLong" | "dashLongHeavy" => Some(vec![base * 8.0, base * 3.0]),
        "dotDash" | "dashDotHeavy" => Some(vec![base * 4.0, base * 2.0, base, base * 2.0]),
        "dotDotDash" | "dashDotDotHeavy" => Some(vec![
            base * 4.0,
            base * 2.0,
            base,
            base * 2.0,
            base,
            base * 2.0,
        ]),
        _ => None,
    }
}

/// One zigzag wave pass centered on `y`, matching the squiggly geometry so
/// `w:u wave` and lint squiggles stay visually consistent.
fn stroke_wave<P: Painter>(context: &P, start_x: f64, y: f64, width: f64, font_px: f64) {
    let amplitude = (font_px * 0.10).clamp(1.0, 3.0);
    let wavelength = (font_px * 0.30).clamp(3.0, 6.0);
    context.begin_path();
    let mut x = start_x;
    context.move_to(x, y);
    let end_x = start_x + width;
    let mut up = true;
    while x < end_x {
        let next_x = (x + wavelength * 0.5).min(end_x);
        let wave_y = if up { y - amplitude } else { y + amplitude };
        context.line_to(next_x, wave_y);
        up = !up;
        x = next_x;
    }
    context.stroke();
}

/// Executes a squiggly ("wavy") underline — the lint / spellcheck
/// decoration pattern. Draws a sequence of short diagonal strokes that
/// alternate above and below an underline baseline, with wavelength
/// and amplitude proportional to the font size.
///
/// Shared helper reused by the plugin decoration pass so sync and
/// cache-replay rendering agree byte-for-byte.
pub(crate) fn execute_squiggly_underline<P: Painter>(
    context: &P,
    start_x: f64,
    baseline_y: f64,
    width: f64,
    font_size_pt: f32,
    color: &str,
) -> Result<(), P::Error> {
    if width <= 0.0 {
        return Ok(());
    }
    let font_px = points_to_px(font_size_pt);
    // Offset below baseline roughly matches a spellchecker underline.
    let baseline = baseline_y + font_px * 0.20;
    // Amplitude and wavelength scale with font size so the wave stays
    // visually consistent across heading and body text.
    let amplitude = (font_px * 0.10).clamp(1.0, 3.0);
    let wavelength = (font_px * 0.30).clamp(3.0, 6.0);
    let line_width = (font_px * 0.05).max(1.0);

    context.save();
    context.set_stroke_style_str(color);
    context.set_line_width(line_width);
    context.begin_path();
    let mut x = start_x;
    context.move_to(x, baseline);
    let end_x = start_x + width;
    let mut up = true;
    while x < end_x {
        let next_x = (x + wavelength * 0.5).min(end_x);
        let y = if up {
            baseline - amplitude
        } else {
            baseline + amplitude
        };
        context.line_to(next_x, y);
        up = !up;
        x = next_x;
    }
    context.line_to(end_x, baseline);
    context.stroke();
    context.restore();
    Ok(())
}

/// Executes a single emphasis mark (`w:em`, ECMA-376 Part 1 §17.3.2.12) — a
/// small circle centered at (`x`, `y`). A filled mark is a solid dot
/// (dot/comma/underDot); an unfilled mark is an open ring (circle).
fn execute_emphasis_mark<P: Painter>(
    context: &P,
    x: f64,
    y: f64,
    radius: f64,
    filled: bool,
    color: &str,
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    if radius <= 0.0 {
        return Ok(());
    }
    let two_pi = std::f64::consts::PI * 2.0;
    if filled {
        context.set_fill_style_str(color);
        context.begin_path();
        context.arc(x, y, radius, 0.0, two_pi)?;
        context.fill();
        font_state.invalidate_fill_style();
    } else {
        context.save();
        context.set_stroke_style_str(color);
        context.set_line_width((radius * 0.5).max(1.0));
        context.begin_path();
        context.arc(x, y, radius, 0.0, two_pi)?;
        context.stroke();
        context.restore();
    }
    Ok(())
}

fn execute_tab_leader_with_font_state<P: Painter>(
    context: &P,
    baseline: f64,
    leader: TabLeaderStyle,
    style: &TextStyle,
    glyph_positions: &[f64],
    font_state: &mut FontStateTracker,
) -> Result<(), P::Error> {
    if matches!(leader, TabLeaderStyle::None) {
        return Ok(());
    }

    let character = leader.character();
    if character.is_empty() {
        return Ok(());
    }

    font_state.set_fill_style_rc_if_changed(context, &style.fill_color);
    match windows_pdf_text::positioned_scalar_font(context, character, style) {
        Some(font) => font_state.set_font_rc_if_changed(context, &font),
        None => font_state.set_font_if_changed(context, &style.font_descriptor_latin_ascii),
    };

    for &x in glyph_positions {
        context.fill_text(character, x, baseline + style.baseline_shift_px)?;
    }

    Ok(())
}

/// Executes control mark drawing.
#[allow(dead_code)]
fn execute_control_mark<P: Painter>(
    context: &P,
    symbol: &str,
    x: f64,
    baseline: f64,
    style: &TextStyle,
) -> Result<f64, P::Error> {
    let mut font_state = FontStateTracker::new();
    execute_control_mark_with_font_state::<true, _>(
        context,
        symbol,
        x,
        baseline,
        style,
        &mut font_state,
    )
}

fn execute_control_mark_with_font_state<const MEASURE_WIDTH: bool, P: Painter>(
    context: &P,
    symbol: &str,
    x: f64,
    baseline: f64,
    style: &TextStyle,
    font_state: &mut FontStateTracker,
) -> Result<f64, P::Error> {
    if symbol.is_empty() {
        return Ok(0.0);
    }

    font_state.set_fill_style_rc_if_changed(context, &style.fill_color);

    // Line-end marks use the same authored font style as the direct painter.
    let line_end = matches!(symbol, "\u{21B5}" | "\u{2193}" | "\u{21D3}");
    if line_end {
        font_state.ensure_text_baseline_alphabetic(context);
    }
    let scaled_descriptor =
        control_mark_descriptor_for(style, line_end, symbol == super::PARAGRAPH_MARK_SYMBOL);
    // Keep the cached Rc across replays. Line endings never need a width,
    // so they can also skip hashing the descriptor entirely.
    if font_state.current_font.as_deref() != Some(scaled_descriptor.as_ref()) {
        font_state.set_font_rc_if_changed(context, &scaled_descriptor);
    }

    // Cached marks have absolute positions. Their advances do not affect
    // the next command. Standalone dispatch keeps the width measurement.
    let width = if line_end || !MEASURE_WIDTH {
        0.0
    } else {
        font_state.measure_text_cached(context, symbol, &scaled_descriptor)?
    };
    context.fill_text(symbol, x, control_mark_baseline(baseline, style))?;

    Ok(width)
}

const CONTROL_MARK_FONT_SCALE: f64 = 0.75;

pub(crate) fn control_mark_descriptor(style: &TextStyle, keep_style: bool) -> Rc<str> {
    control_mark_descriptor_for(style, keep_style, false)
}

/// [`control_mark_descriptor`], where the paragraph mark names faces that
/// carry it ahead of the run's own.
fn control_mark_descriptor_for(
    style: &TextStyle,
    keep_style: bool,
    paragraph_mark: bool,
) -> Rc<str> {
    let size = (f64::from(style.font_size_pt) * CONTROL_MARK_FONT_SCALE).max(1.0) as f32;
    control_mark_font(
        &style.font_descriptor_latin_ascii,
        size,
        keep_style,
        paragraph_mark,
    )
}

fn control_mark_baseline(baseline: f64, style: &TextStyle) -> f64 {
    let reduction_points = style.font_size_pt * ((1.0 - CONTROL_MARK_FONT_SCALE) * 0.5) as f32;
    baseline + style.baseline_shift_px * CONTROL_MARK_FONT_SCALE - points_to_px(reduction_points)
}

/// Paints a control mark whose advance was already measured to position it.
pub(crate) fn paint_measured_control_mark<P: Painter>(
    context: &P,
    symbol: &str,
    x: f64,
    baseline: f64,
    style: &TextStyle,
    descriptor: &str,
) -> Result<(), P::Error> {
    context.set_fill_style_str(&style.fill_color);
    context.set_font(descriptor);
    context.fill_text(symbol, x, control_mark_baseline(baseline, style))
}

fn control_mark_font(
    source: &Rc<str>,
    scaled_size: f32,
    keep_style: bool,
    paragraph_mark: bool,
) -> Rc<str> {
    // Release the cache borrow before calling any Painter methods, which may
    // themselves replay commands. This cache contains no painter state.
    CONTROL_MARK_FONTS.with_borrow_mut(|cache| {
        let size_bits = scaled_size.to_bits();
        if let Some(entry) = &cache.recent {
            if entry.size_bits == size_bits
                && entry.keep_style == keep_style
                && entry.paragraph_mark == paragraph_mark
                && (Rc::ptr_eq(&entry.source, source) || entry.source == *source)
            {
                return Rc::clone(&entry.scaled);
            }
        }
        if let Some(entry) = &cache.previous {
            if entry.size_bits == size_bits
                && entry.keep_style == keep_style
                && entry.paragraph_mark == paragraph_mark
                && (Rc::ptr_eq(&entry.source, source) || entry.source == *source)
            {
                let scaled = Rc::clone(&entry.scaled);
                std::mem::swap(&mut cache.recent, &mut cache.previous);
                return scaled;
            }
        }
        let prefix = if keep_style {
            source
                .split_once("pt ")
                .and_then(|(before_size, _)| before_size.rfind(' '))
                .map_or("", |end| &source[..=end])
        } else {
            ""
        };
        let family = extract_font_family(source);
        // The paragraph mark names faces that carry it ahead of the run's;
        // one format keeps a cache miss to a single allocation.
        let faces = if paragraph_mark {
            super::PARAGRAPH_MARK_FAMILIES
        } else {
            ""
        };
        let scaled: Rc<str> = Rc::from(format!("{prefix}{scaled_size:0.2}pt {faces}{family}"));
        cache.previous = cache.recent.replace(ControlMarkFont {
            source: Rc::clone(source),
            size_bits,
            keep_style,
            paragraph_mark,
            scaled: Rc::clone(&scaled),
        });
        scaled
    })
}

/// Extracts font family from a font descriptor string.
fn extract_font_family(descriptor: &str) -> &str {
    // Font descriptor format: "12pt 'Times New Roman', serif"
    // We need to extract "'Times New Roman', serif"
    if let Some(idx) = descriptor.find("pt ") {
        &descriptor[idx + 3..]
    } else {
        descriptor
    }
}

#[cfg(test)]
mod fill_style_tests;

#[cfg(test)]
mod control_mark_tests;

#[cfg(test)]
mod discretionary_hyphen_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_prefilter_agrees_with_the_classifier_around_a_word_boundary() {
        let mut text = String::with_capacity(20);
        for prefix in ["abcdef", "abcdefg"] {
            for scalar in (0..=0x10ffff).filter_map(char::from_u32) {
                text.clear();
                text.push_str(prefix);
                text.push(scalar);
                text.push_str("日本語");
                assert_eq!(
                    text_has_arabic(&text),
                    jade_painter::is_arabic(scalar),
                    "{scalar:?} after {prefix:?}"
                );
            }
        }
        assert!(!text_has_arabic("abcdefg\u{0800}日本￥"));
        assert!(text_has_arabic("abcdefg\u{0800}日本￥ع"));
        assert!(text_has_arabic("￥abc\u{fb50}"));
    }

    #[test]
    fn cached_draw_batches_validate_the_complete_command_and_preserve_fallbacks() {
        use crate::draw_command::GlyphRunStep;
        use jade_painter::recording::RecordingPainter;

        let run = |s: &str, font: &str| DrawCommand::TextRun {
            text: s.into(),
            x: 23.0,
            y: 14.0,
            style: TextStyle::default(),
            fonts: vec![Rc::from(font)].into(),
            glyphs: s
                .char_indices()
                .enumerate()
                .map(|(i, (start, c))| GlyphRunStep {
                    text_start: start as u32,
                    text_end: (start + c.len_utf8()) as u32,
                    font_index: 0,
                    x_offset: 5.25 * i as f64,
                })
                .collect(),
        };
        let simple = run("日本語の文章", "12pt serif");
        let mut reordered = simple.clone();
        let mut invalid_font = simple.clone();
        if let DrawCommand::TextRun { glyphs, .. } = &mut reordered {
            glyphs.swap(0, 2);
        }
        if let DrawCommand::TextRun { glyphs, .. } = &mut invalid_font {
            glyphs[1].font_index = 1;
        }
        let mixed = run("文字aé2", "12pt serif");
        let mut invalid_mixed = mixed.clone();
        if let DrawCommand::TextRun { glyphs, .. } = &mut invalid_mixed {
            glyphs[0].text_end = 2;
            glyphs[1].text_start = 2;
        }
        let mut short = mixed.clone();
        if let DrawCommand::TextRun { glyphs, .. } = &mut short {
            glyphs.pop();
        }
        let mut two_fonts = mixed.clone();
        if let DrawCommand::TextRun { fonts, glyphs, .. } = &mut two_fonts {
            fonts.push(Rc::from("12pt sans-serif"));
            glyphs[1].font_index = 1;
        }
        let clip = |command: DrawCommand| {
            [
                DrawCommand::Save,
                DrawCommand::ClipRect {
                    x: 2.0,
                    y: 4.0,
                    width: 56.0,
                    height: 18.0,
                },
                command,
                DrawCommand::Restore,
            ]
        };
        let mut lines = Vec::new();
        lines.push(run("lead", "12pt serif"));
        lines.extend(clip(run("AあBえ", "12pt serif")));
        lines.extend(clip(run("看板", "14pt sans-serif")));
        lines.extend(clip(run("emoji😀", "14pt sans-serif")));
        let mixed_line = |n: usize| {
            let mut r = run(&"日A".repeat(n), "12pt serif");
            if let DrawCommand::TextRun { fonts, glyphs, .. } = &mut r {
                fonts.push(Rc::from("12pt sans-serif"));
                for glyph in glyphs.iter_mut().skip(1).step_by(2) {
                    glyph.font_index = 1;
                }
            }
            r
        };
        let mut unused = two_fonts.clone();
        if let DrawCommand::TextRun { glyphs, .. } = &mut unused {
            glyphs[1].font_index = 0;
        }
        assert!(!simple_bmp_run(&unused));
        let mut bad = two_fonts.clone();
        if let DrawCommand::TextRun { glyphs, .. } = &mut bad {
            glyphs[1].font_index = 2;
        }
        assert!(!simple_bmp_run(&bad));
        if let DrawCommand::TextRun { fonts, glyphs, .. } = &mut bad {
            glyphs[1].font_index = 1;
            fonts[1] = Rc::from("ot:kern 12pt sans-serif");
        }
        assert!(!simple_bmp_run(&bad));
        lines.extend(clip(two_fonts.clone()));
        lines.extend(clip(mixed_line(32)));
        lines.push(mixed_line(33));
        for _ in 0..5 {
            lines.extend(clip(run("同じ文字列", "13pt serif")));
        }
        lines.push(run("tail", "13pt serif"));
        let saved = CachedDrawCommands::from(lines);
        let fast = RecordingPainter::new();
        let direct = RecordingPainter::new();
        saved
            .replay(&fast, &mut FontStateTracker::new(), false)
            .unwrap();
        execute_commands(&direct, saved.unfiltered()).unwrap();
        assert_eq!(fast.ops(), direct.ops());
        let mut commands = vec![
            simple,
            reordered,
            invalid_font,
            run("abcdef", "ot:kern 12pt serif"),
            mixed,
            run("a😀b", "12pt serif"),
            invalid_mixed,
            short,
            two_fonts,
            run("日\u{200b}本a", "12pt serif"),
            run("abc", "12pt serif"),
            run(&"空".repeat(64), "12pt serif"),
            run(&"春A".repeat(33), "12pt serif"),
        ];
        commands.push(run(&"a文".repeat(65), "12pt serif"));
        commands.resize(35, run("abcdef", "12pt serif"));
        let saved = CachedDrawCommands::from(commands);
        assert_eq!(saved.simple_runs, u32::MAX << 10 | (1 << 8) | (1 << 4) | 1);
        let mut effect = run("basic", "12pt serif");
        if let DrawCommand::TextRun { style, .. } = &mut effect {
            style.outline = true;
        }
        assert!(!simple_bmp_run(&effect));
        if let DrawCommand::TextRun { style, .. } = &mut effect {
            style.outline = false;
            style.text_scale_x = 0.75;
        }
        assert!(!simple_bmp_run(&effect));
        let cached = RecordingPainter::new();
        let direct = RecordingPainter::new();
        saved
            .replay(&cached, &mut FontStateTracker::new(), false)
            .unwrap();
        execute_commands(&direct, saved.unfiltered()).unwrap();
        assert_eq!(cached.ops(), direct.ops());
    }

    #[test]
    fn cached_bmp_stride_requires_uniform_scalar_boundaries() {
        for (source, stride) in [
            ("English", 1),
            ("日本語", 3),
            ("日a本", 0),
            ("aé", 0),
            ("😀ab", 0),
            ("あéa", 0),
            ("日\u{200b}本", 3),
        ] {
            let text = CommandText::from(source);
            assert_eq!(text.bmp_stride(), stride);
            assert_eq!(text.as_ref(), source);
            assert_eq!(text.has_zero_width_controls(), source.contains('\u{200b}'));
        }
    }

    #[test]
    fn command_text_keeps_drawing_flags_across_word_boundaries() {
        for prefix in ["1234567", "123456日本"] {
            let source = format!("{prefix}\u{200b}abc\u{ad}ع");
            let borrowed = CommandText::from(source.as_str());
            assert_eq!(borrowed.as_ref(), source);
            assert!(borrowed.has_soft_hyphen());
            assert!(borrowed.has_zero_width_controls());
            assert!(borrowed.has_arabic());

            let planned = CommandText::from_plan(&source, false);
            assert_eq!(planned.as_ref(), source);
            assert!(!planned.has_soft_hyphen());
            assert!(planned.has_zero_width_controls());
            assert!(planned.has_arabic());
        }
        assert!(CommandText::from_plan("plain ASCII", true).has_soft_hyphen());
    }

    #[test]
    fn replay_of_serialized_arabic_text_paints_the_joined_span() {
        use crate::draw_command::GlyphRunStep;
        use jade_painter::recording::{Op, RecordingPainter};

        let painter = RecordingPainter::new();
        let command = DrawCommand::TextRun {
            text: serde_json::from_str(r#""اب""#).unwrap(),
            x: 10.0,
            y: 20.0,
            style: TextStyle::default(),
            fonts: vec![Rc::from("12pt Arabic")].into(),
            glyphs: [(2, 4, 0.0), (0, 2, 7.0)]
                .into_iter()
                .map(|(text_start, text_end, x_offset)| GlyphRunStep {
                    text_start,
                    text_end,
                    font_index: 0,
                    x_offset,
                })
                .collect(),
        };

        execute_command(&painter, &command).unwrap();
        let painted: Vec<_> = painter
            .ops()
            .into_iter()
            .filter(|op| matches!(op, Op::FillText(..) | Op::FillShapedText(..)))
            .collect();
        assert_eq!(painted, [Op::FillText("اب".into(), 10.0, 20.0)]);
    }

    #[test]
    fn positioned_arabic_keeps_source_byte_order_and_visual_x_coordinates() {
        use jade_painter::recording::{Op, RecordingPainter};

        for text in ["سلام".to_string(), "سلسلة".repeat(8)] {
            let length = text.chars().count();
            let characters: Vec<_> = text
                .char_indices()
                .rev()
                .enumerate()
                .map(|(visual_index, (start, character))| PlacedCharacter {
                    start,
                    end: start + character.len_utf8(),
                    font: "ot:liga 16px Arabic",
                    x_offset: visual_index as f64 * 7.0,
                })
                .collect();
            let expected: Vec<_> = text
                .char_indices()
                .enumerate()
                .map(|(index, (start, _))| (start, 25.0 + (length - index - 1) as f64 * 7.0))
                .collect();
            let painter = RecordingPainter::new();
            assert!(try_fill_featured_text(
                &painter,
                &text,
                25.0,
                32.0,
                &characters,
                &mut |painter, font| {
                    painter.set_font(font);
                }
            )
            .unwrap());
            assert_eq!(
                painter.ops(),
                [
                    Op::SetFont("ot:liga 16px Arabic".into()),
                    Op::FillShapedText(text, expected, 32.0),
                ]
            );
        }
    }

    #[test]
    fn test_classify_script_latin() {
        assert_eq!(classify_script("a"), ScriptCategory::Latin);
        assert_eq!(classify_script("A"), ScriptCategory::Latin);
        assert_eq!(classify_script("1"), ScriptCategory::Latin);
    }

    #[test]
    fn test_classify_script_east_asia() {
        assert_eq!(classify_script("あ"), ScriptCategory::EastAsia);
        assert_eq!(classify_script("漢"), ScriptCategory::EastAsia);
        assert_eq!(classify_script("カ"), ScriptCategory::EastAsia);
        assert_eq!(classify_script("。"), ScriptCategory::EastAsia);
    }

    #[test]
    fn test_classify_script_complex() {
        assert_eq!(classify_script("ا"), ScriptCategory::Complex);
        assert_eq!(classify_script("א"), ScriptCategory::Complex);
    }

    #[test]
    fn test_extract_font_family() {
        assert_eq!(
            extract_font_family("12pt 'Times New Roman', serif"),
            "'Times New Roman', serif"
        );
        assert_eq!(extract_font_family("10.5pt Arial"), "Arial");
    }

    #[test]
    fn test_points_to_px() {
        assert!((points_to_px(72.0) - 96.0).abs() < 0.001);
        assert!((points_to_px(12.0) - 16.0).abs() < 0.001);
    }

    #[test]
    fn test_text_style_font_for_script() {
        let style = TextStyle {
            font_size_pt: 12.0,
            letter_spacing_px: 0.0,
            text_scale_x: 1.0,
            enable_pair_kerning: false,
            literal_soft_hyphen: false,
            baseline_shift_px: 0.0,
            strike: false,
            underline: false,
            shadow: false,
            outline: false,
            emboss: false,
            imprint: false,
            effects: None,
            font_descriptor_latin_ascii: Rc::from("12pt Arial"),
            font_descriptor_latin_hansi: Rc::from("12pt Arial Unicode"),
            font_descriptor_east_asia: Rc::from("12pt 'MS Mincho'"),
            font_descriptor_complex: Rc::from("12pt 'Times New Roman'"),
            fill_color: Rc::from("#000000"),
            highlight_color: None,
            font_hint: None,
        };

        assert_eq!(style.font_for_script(ScriptCategory::Latin), "12pt Arial");
        assert_eq!(
            style.font_for_script(ScriptCategory::EastAsia),
            "12pt 'MS Mincho'"
        );
        assert_eq!(
            style.font_for_script(ScriptCategory::Complex),
            "12pt 'Times New Roman'"
        );
    }

    #[test]
    fn test_text_style_font_for_grapheme_uses_hansi() {
        let style = TextStyle {
            font_size_pt: 12.0,
            letter_spacing_px: 0.0,
            text_scale_x: 1.0,
            enable_pair_kerning: false,
            literal_soft_hyphen: false,
            baseline_shift_px: 0.0,
            strike: false,
            underline: false,
            shadow: false,
            outline: false,
            emboss: false,
            imprint: false,
            effects: None,
            font_descriptor_latin_ascii: Rc::from("12pt Ascii"),
            font_descriptor_latin_hansi: Rc::from("12pt HAnsi"),
            font_descriptor_east_asia: Rc::from("12pt EastAsia"),
            font_descriptor_complex: Rc::from("12pt Complex"),
            fill_color: Rc::from("#000000"),
            highlight_color: None,
            font_hint: None,
        };

        assert_eq!(
            style.font_for_grapheme("A", ScriptCategory::Latin),
            "12pt Ascii"
        );
        assert_eq!(
            style.font_for_grapheme("é", ScriptCategory::Latin),
            "12pt HAnsi"
        );
    }

    #[test]
    fn test_text_style_font_for_grapheme_falls_back_to_ascii_when_hansi_empty() {
        let style = TextStyle {
            font_size_pt: 12.0,
            letter_spacing_px: 0.0,
            text_scale_x: 1.0,
            enable_pair_kerning: false,
            literal_soft_hyphen: false,
            baseline_shift_px: 0.0,
            strike: false,
            underline: false,
            shadow: false,
            outline: false,
            emboss: false,
            imprint: false,
            effects: None,
            font_descriptor_latin_ascii: Rc::from("12pt Ascii"),
            font_descriptor_latin_hansi: Rc::from(""),
            font_descriptor_east_asia: Rc::from("12pt EastAsia"),
            font_descriptor_complex: Rc::from("12pt Complex"),
            fill_color: Rc::from("#000000"),
            highlight_color: None,
            font_hint: None,
        };

        assert_eq!(
            style.font_for_grapheme("é", ScriptCategory::Latin),
            "12pt Ascii"
        );
    }

    #[test]
    fn test_text_style_font_for_grapheme_applies_hint() {
        let style = TextStyle {
            font_size_pt: 12.0,
            letter_spacing_px: 0.0,
            text_scale_x: 1.0,
            enable_pair_kerning: false,
            literal_soft_hyphen: false,
            baseline_shift_px: 0.0,
            strike: false,
            underline: false,
            shadow: false,
            outline: false,
            emboss: false,
            imprint: false,
            effects: None,
            font_descriptor_latin_ascii: Rc::from("12pt Ascii"),
            font_descriptor_latin_hansi: Rc::from("12pt HAnsi"),
            font_descriptor_east_asia: Rc::from("12pt EastAsia"),
            font_descriptor_complex: Rc::from("12pt Complex"),
            fill_color: Rc::from("#000000"),
            highlight_color: None,
            font_hint: Some(FontHint::EastAsia),
        };

        assert_eq!(
            style.font_for_grapheme("\u{201C}", ScriptCategory::Latin),
            "12pt EastAsia"
        );
        // Basic Latin keeps the ascii font whatever the hint says.
        assert_eq!(
            style.font_for_grapheme("A", ScriptCategory::Latin),
            "12pt Ascii"
        );
    }

    /// The `w:shadow` drop-shadow offset scales with the font size and is
    /// clamped so small text still casts a visible shadow.
    #[test]
    fn text_shadow_offset_scales_with_font_size_and_clamps() {
        // Clamped to 1px for small fonts (8pt * 0.08 = 0.64 < 1.0).
        assert!((text_shadow_offset_px(8.0) - 1.0).abs() < 1e-9);
        // Scales linearly for larger fonts.
        assert!((text_shadow_offset_px(48.0) - 48.0 * 0.08).abs() < 1e-9);
        // The clamp boundary sits at 12.5pt.
        assert!(text_shadow_offset_px(20.0) > 1.0);
    }

    /// The `w:outline` stroke width scales with the font size and is clamped so
    /// the hollow glyph outline stays visible at small sizes.
    #[test]
    fn outline_line_width_scales_with_font_size_and_clamps() {
        // Clamped to 1px for small fonts (10pt * 0.04 = 0.4 < 1.0).
        assert!((outline_line_width_px(10.0) - 1.0).abs() < 1e-9);
        // Scales linearly for larger fonts (40pt * 0.04 = 1.6).
        assert!((outline_line_width_px(40.0) - 40.0 * 0.04).abs() < 1e-9);
        // The clamp boundary sits at 25pt.
        assert!(outline_line_width_px(48.0) > 1.0);
    }

    /// The emboss/imprint highlight offset scales with the font size and is
    /// clamped so the raised/engraved effect stays visible at small sizes.
    #[test]
    fn emboss_shadow_offset_scales_with_font_size_and_clamps() {
        // Clamped to 1px for small fonts (10pt * 0.05 = 0.5 < 1.0).
        assert!((emboss_shadow_offset_px(10.0) - 1.0).abs() < 1e-9);
        // Scales linearly for larger fonts (40pt * 0.05 = 2.0).
        assert!((emboss_shadow_offset_px(40.0) - 40.0 * 0.05).abs() < 1e-9);
        // The clamp boundary sits at 20pt.
        assert!(emboss_shadow_offset_px(48.0) > 1.0);
    }

    #[test]
    fn text_style_requires_advanced_layout_when_text_scale_is_applied() {
        let style = TextStyle {
            text_scale_x: 1.1,
            ..TextStyle::default()
        };
        assert!(style.requires_advanced_layout());
    }

    #[test]
    fn text_style_requires_advanced_layout_when_pair_kerning_is_enabled() {
        let style = TextStyle {
            enable_pair_kerning: true,
            ..TextStyle::default()
        };
        assert!(style.requires_advanced_layout());
    }

    #[test]
    fn test_font_state_tracker_new() {
        let tracker = FontStateTracker::new();
        assert!(tracker.current().is_none());
    }

    #[test]
    fn lazy_rc_font_hash_preserves_mixed_setter_operations() {
        use jade_painter::recording::{Op, RecordingPainter};

        for descriptor in ["12pt Arial", "ot:liga 10pt 'Noto Sans JP'", ""] {
            let painter = RecordingPainter::with_width_per_char(1.0);
            let mut tracker = FontStateTracker::new();
            let font: Rc<str> = Rc::from(descriptor);
            let equal_font: Rc<str> = Rc::from(descriptor);
            let borrowed_font = descriptor.to_owned();

            assert!(tracker.set_font_rc_if_changed(&painter, &font));
            assert!(!tracker.set_font_rc_if_changed(&painter, &font));
            assert!(!tracker.set_font_if_changed(&painter, &borrowed_font));
            // The Rc setter historically sets equal text from a different
            // allocation; deferring its hash must preserve those operations.
            assert!(tracker.set_font_rc_if_changed(&painter, &equal_font));
            assert!(!tracker.set_font_if_changed(&painter, &borrowed_font));
            assert_eq!(tracker.current_font_hash, None);

            assert_eq!(
                tracker.measure_text_cached(&painter, "long text", descriptor),
                Ok(9.0)
            );
            assert_eq!(tracker.current_font_hash, None);
            tracker.invalidate();
            assert!(tracker.set_font_if_changed(&painter, &borrowed_font));
            assert!(tracker.set_font_rc_if_changed(&painter, &font));
            assert!(!tracker.set_font_if_changed(&painter, &borrowed_font));
            assert_eq!(tracker.current_font_hash, None);
            assert_eq!(
                painter.ops(),
                vec![
                    Op::SetFont(descriptor.into()),
                    Op::SetFont(descriptor.into()),
                    Op::MeasureText("long text".into()),
                    Op::SetFont(descriptor.into()),
                    Op::SetFont(descriptor.into()),
                ]
            );
        }
    }

    #[test]
    fn lazy_rc_font_hash_keeps_widths_separate_across_font_switches() {
        use jade_painter::recording::{Op, RecordingPainter};

        let mut tracker = FontStateTracker::new();
        let fonts: [Rc<str>; 2] = [Rc::from("10pt Arial"), Rc::from("12pt Arial")];
        let painters = [
            RecordingPainter::with_width_per_char(3.0),
            RecordingPainter::with_width_per_char(5.0),
        ];
        let texts = ["", "A", "·", "日本", "12345678", "123456789"];
        for round in 0..8 {
            let index = round % 2;
            let font = &fonts[index];
            let painter = &painters[index];
            assert!(tracker.set_font_rc_if_changed(painter, font));
            assert_eq!(tracker.current_font_hash, None);
            for text in texts {
                assert_eq!(
                    tracker.measure_text_cached(painter, text, font),
                    Ok(text.chars().count() as f64 * [3.0, 5.0][index])
                );
            }
            assert_eq!(
                tracker.current_font_hash,
                Some(FontStateTracker::compute_font_hash(font))
            );
        }
        for painter in painters {
            // Five distinct short strings are measured once per font; the
            // long string bypasses the cache on each of that font's four turns.
            assert_eq!(painter.count(|op| matches!(op, Op::MeasureText(_))), 9);
        }
    }

    #[test]
    fn lazy_rc_font_hash_does_not_cache_another_fonts_hash() {
        use jade_painter::recording::{Op, RecordingPainter};

        let mut tracker = FontStateTracker::new();
        let font: Rc<str> = Rc::from("10pt Arial");
        let painter = RecordingPainter::with_width_per_char(3.0);
        let other_painter = RecordingPainter::with_width_per_char(5.0);
        tracker.set_font_rc_if_changed(&painter, &font);
        assert_eq!(
            tracker.measure_text_cached(&other_painter, "A", "12pt Arial"),
            Ok(5.0)
        );
        assert_eq!(tracker.current_font_hash, None);
        assert_eq!(tracker.measure_text_cached(&painter, "A", &font), Ok(3.0));
        assert_eq!(
            tracker.current_font_hash,
            Some(FontStateTracker::compute_font_hash(&font))
        );
        assert_eq!(
            tracker.measure_text_cached(&other_painter, "A", "12pt Arial"),
            Ok(5.0)
        );
        tracker.invalidate();
        assert_eq!(tracker.measure_text_cached(&painter, "A", &font), Ok(3.0));
        assert_eq!(tracker.current_font_hash, None);
        assert_eq!(painter.count(|op| matches!(op, Op::MeasureText(_))), 1);
        assert_eq!(
            other_painter.count(|op| matches!(op, Op::MeasureText(_))),
            1
        );
    }

    #[test]
    fn font_state_tracker_allocates_only_for_measured_graphemes() {
        use jade_painter::recording::RecordingPainter;

        let mut tracker = FontStateTracker::new();
        assert_eq!(tracker.grapheme_cache.capacity(), 0);
        let painter = RecordingPainter::with_width_per_char(7.0);
        assert_eq!(
            tracker.measure_text_cached(&painter, "long string", "12pt Arial"),
            Ok(77.0)
        );
        assert_eq!(tracker.grapheme_cache.capacity(), 0);
        assert_eq!(
            tracker.measure_text_cached(&painter, "·", "12pt Arial"),
            Ok(7.0)
        );
        assert_eq!(tracker.grapheme_cache.len(), 1);
        assert!(tracker.grapheme_cache.capacity() < 16);
    }

    #[test]
    fn font_state_tracker_keeps_cache_bounded_after_lazy_growth() {
        use jade_painter::recording::{Op, RecordingPainter};

        let painter = RecordingPainter::with_width_per_char(7.0);
        let mut tracker = FontStateTracker::new();
        for index in 0..GRAPHEME_CACHE_CAPACITY * 2 {
            let text = format!("{index:04}");
            assert_eq!(
                tracker.measure_text_cached(&painter, &text, "12pt Arial"),
                Ok(28.0)
            );
            assert!(tracker.grapheme_cache.len() <= GRAPHEME_CACHE_CAPACITY);
        }
        assert_eq!(tracker.grapheme_cache.len(), GRAPHEME_CACHE_CAPACITY);
        let before = painter.count(|op| matches!(op, Op::MeasureText(_)));
        assert_eq!(
            tracker.measure_text_cached(&painter, "4095", "12pt Arial"),
            Ok(28.0)
        );
        assert_eq!(painter.count(|op| matches!(op, Op::MeasureText(_))), before);
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config::with_cases(96))]
        #[test]
        fn font_feature_facts_match_parser_across_descriptor_lifecycles(
            operations in proptest::collection::vec((0u8..6, 0usize..9), 1..100)
        ) {
            let mut tracker = FontStateTracker::new();
            let mut fonts: Vec<Rc<str>> = [
                "10.50pt 'Noto Sans JP'",
                "ot:onum 10.50pt Calibri",
                "italic 10.50pt Calibri ot:liga",
                "10.50pt 'Not:an OpenType token'",
                "10.50pt\u{3000}Calibri\u{3000}ot:liga",
                "font:a ot:liga 10.50pt Calibri",
                "font:ot:liga 10.50pt Calibri",
                "font:\u{0085}ot:liga 10.50pt Calibri",
                "ot: 10.50pt Calibri",
            ].into_iter().map(Rc::from).collect();
            for (operation, index) in operations {
                match operation {
                    0 => tracker.invalidate(),
                    1 => tracker = tracker.clone(),
                    2 => fonts[index] = Rc::from(fonts[index].as_ref()),
                    3 => Rc::make_mut(&mut fonts[index]).make_ascii_uppercase(),
                    4 => tracker = FontStateTracker::new(),
                    _ => {}
                }
                let font = Rc::clone(&fonts[index]);
                let expected = jade_painter::font_features::features_token(&font).is_some();
                proptest::prop_assert_eq!(tracker.font_has_features(&font), expected);
                proptest::prop_assert_eq!(tracker.font_has_features(&font), expected);
            }
        }

        #[test]
        fn font_state_tracker_lifecycle_preserves_measurements(
            operations in proptest::collection::vec((0u8..5, 0usize..3, 0usize..5), 1..100)
        ) {
            use jade_painter::recording::{Op, RecordingPainter};
            use std::collections::HashSet;

            let mut tracker = FontStateTracker::new();
            let mut measured = HashSet::new();
            let fonts = ["10pt Arial", "12pt Arial", "14pt Arial"];
            let texts = ["A", "·", "日本", "", "long uncached text"];
            for (operation, font_index, text_index) in operations {
                match operation {
                    0..=1 => {
                        let painter = RecordingPainter::with_width_per_char((font_index + 1) as f64);
                        let text = texts[text_index];
                        let font = fonts[font_index];
                        tracker.set_font_if_changed(&painter, font);
                        let expected = text.chars().count() as f64 * (font_index + 1) as f64;
                        proptest::prop_assert_eq!(tracker.measure_text_cached(&painter, text, font), Ok(expected));
                        let should_measure = text.len() > 8 || measured.insert((font_index, text_index));
                        proptest::prop_assert_eq!(painter.count(|op| matches!(op, Op::MeasureText(_))), usize::from(should_measure));
                    }
                    2 => tracker.invalidate(),
                    3 => {
                        tracker.clear_cache();
                        measured.clear();
                    }
                    _ => {
                        tracker = FontStateTracker::new();
                        measured.clear();
                        proptest::prop_assert_eq!(tracker.grapheme_cache.capacity(), 0);
                    }
                }
                proptest::prop_assert_eq!(tracker.grapheme_cache.len(), measured.len());
            }
        }
    }

    #[test]
    fn font_feature_facts_retain_two_descriptors_and_evict_the_least_recent() {
        let mut tracker = FontStateTracker::new();
        let old: Rc<str> = Rc::from("ot:liga 10pt Calibri");
        let old_weak = Rc::downgrade(&old);
        assert!(tracker.font_has_features(&old));
        drop(old);
        tracker.invalidate();
        assert!(old_weak.upgrade().is_some());
        let replacement: Rc<str> = Rc::from("10pt Calibri");
        assert!(!tracker.font_has_features(&replacement));
        let replacement_weak = Rc::downgrade(&replacement);
        drop(replacement);
        let old = old_weak.upgrade().expect("second descriptor remains owned");
        assert!(tracker.font_has_features(&old));
        drop(old);
        let third: Rc<str> = Rc::from("ot:onum 12pt Arial");
        assert!(tracker.font_has_features(&third));
        let third_weak = Rc::downgrade(&third);
        drop(third);
        assert!(replacement_weak.upgrade().is_none());
        assert!(old_weak.upgrade().is_some());
        let cloned = tracker.clone();
        drop(tracker);
        assert!(old_weak.upgrade().is_some());
        assert!(third_weak.upgrade().is_some());
        drop(cloned);
        assert!(old_weak.upgrade().is_none());
        assert!(third_weak.upgrade().is_none());
    }

    #[test]
    fn test_font_state_tracker_tracks_font() {
        let mut tracker = FontStateTracker::new();

        // Manually set font (simulating set_font_if_changed without context)
        tracker.current_font = Some(Rc::from("12pt Arial"));
        tracker.current_font_hash = Some(FontStateTracker::compute_font_hash("12pt Arial"));

        assert_eq!(tracker.current(), Some("12pt Arial"));
    }

    #[test]
    fn test_font_state_tracker_invalidate() {
        let mut tracker = FontStateTracker::new();
        tracker.current_font = Some(Rc::from("12pt Arial"));
        tracker.current_font_hash = Some(FontStateTracker::compute_font_hash("12pt Arial"));

        tracker.invalidate();

        assert!(tracker.current().is_none());
        assert!(tracker.current_font_hash.is_none());
    }

    #[test]
    fn test_font_state_tracker_detects_change() {
        let mut tracker = FontStateTracker::new();

        // First font should be "changed" (from None)
        tracker.current_font = None;
        let needs_change1 = tracker.current_font.as_deref() != Some("12pt Arial");
        assert!(needs_change1);

        // Set to "12pt Arial"
        tracker.current_font = Some(Rc::from("12pt Arial"));
        tracker.current_font_hash = Some(FontStateTracker::compute_font_hash("12pt Arial"));

        // Same font should not need change
        let needs_change2 = tracker.current_font.as_deref() != Some("12pt Arial");
        assert!(!needs_change2);

        // Different font should need change
        let needs_change3 = tracker.current_font.as_deref() != Some("14pt Arial");
        assert!(needs_change3);
    }

    #[test]
    fn test_compute_cache_key_from_font_hash_matches_full_key() {
        let font = "12pt 'Times New Roman', serif";
        let text = "詳細";
        let font_hash = FontStateTracker::compute_font_hash(font);
        assert_eq!(
            FontStateTracker::compute_cache_key(font, text),
            FontStateTracker::compute_cache_key_from_font_hash(font_hash, text)
        );
    }

    #[test]
    fn test_pack_short_text_key_distinguishes_common_inputs() {
        assert_ne!(
            FontStateTracker::pack_short_text_key("A"),
            FontStateTracker::pack_short_text_key("B")
        );
        assert_ne!(
            FontStateTracker::pack_short_text_key("A"),
            FontStateTracker::pack_short_text_key("AA")
        );
        assert_eq!(
            FontStateTracker::pack_short_text_key("詳細"),
            FontStateTracker::pack_short_text_key("詳細")
        );
        assert_eq!(FontStateTracker::pack_short_text_key("123456789"), None);
    }

    #[test]
    #[ignore]
    fn benchmark_font_cache_key_fast_path() {
        use std::time::Instant;

        let font = "12pt 'Times New Roman', serif";
        let text = "詳細";
        let iterations = 500_000;
        let font_hash = FontStateTracker::compute_font_hash(font);
        let packed_text = FontStateTracker::pack_short_text_key(text).expect("short text");

        let old_started = Instant::now();
        let mut old_acc = 0_u64;
        for _ in 0..iterations {
            old_acc ^= FontStateTracker::compute_cache_key(font, text);
        }
        let old_elapsed = old_started.elapsed();

        let new_started = Instant::now();
        let mut new_acc = 0_u64;
        for _ in 0..iterations {
            new_acc ^= FontStateTracker::compute_cache_key_from_font_hash(font_hash, text);
        }
        let new_elapsed = new_started.elapsed();

        let packed_started = Instant::now();
        let mut packed_acc = 0_u64;
        for _ in 0..iterations {
            packed_acc ^=
                font_hash.rotate_left(7) ^ packed_text.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        let packed_elapsed = packed_started.elapsed();

        assert_eq!(new_acc, packed_acc);
        assert_eq!(old_acc, new_acc);
        println!(
            "font cache key benchmark: old={}us new={}us packed={}us iterations={}",
            old_elapsed.as_micros(),
            new_elapsed.as_micros(),
            packed_elapsed.as_micros(),
            iterations
        );
    }
}

#[cfg(test)]
#[path = "bmp_batch_histories.rs"]
pub(crate) mod bmp_batch_histories;

#[cfg(test)]
mod painter_backend_tests {
    use super::*;
    use crate::draw_command::{GlyphRunStep, TextStyle};
    use jade_painter::recording::{Op, RecordingPainter};
    use proptest::prelude::*;
    use std::rc::Rc;

    fn style() -> TextStyle {
        TextStyle {
            font_size_pt: 10.5,
            font_descriptor_east_asia: Rc::from("10.50pt 'Noto Sans JP'"),
            fill_color: Rc::from("#000000"),
            ..TextStyle::default()
        }
    }

    #[test]
    fn positioned_tab_leaders_keep_origins_and_following_font_on_screen_and_print() {
        use jade_docx_layout::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        let descriptor: Rc<str> = Rc::from("10.50pt 'Yu Mincho'");
        let leader_style = TextStyle {
            font_descriptor_latin_ascii: descriptor.clone(),
            font_size_pt: 10.5,
            baseline_shift_px: 2.5,
            enable_pair_kerning: true,
            ..TextStyle::default()
        };
        for (platform, dpi, expected_font) in [
            (WordLayoutPlatform::Mac, Some(600.0), descriptor.as_ref()),
            (WordLayoutPlatform::Windows, None, descriptor.as_ref()),
            (
                WordLayoutPlatform::Windows,
                Some(600.0),
                "14.080000px 'Yu Mincho'",
            ),
        ] {
            set_word_layout_platform(platform);
            let mut painter = RecordingPainter::with_width_per_char(9.25);
            if let Some(dpi) = dpi {
                painter = painter.with_text_output_dpi(dpi);
            }
            let mut tracker = FontStateTracker::new();
            super::execute_tab_leader_with_font_state(
                &painter,
                35.5,
                TabLeaderStyle::Dot,
                &leader_style,
                &[8.125, 11.005, 13.885],
                &mut tracker,
            )
            .unwrap();
            assert!(!painter
                .ops()
                .iter()
                .any(|op| matches!(op, Op::MeasureText(_))));
            let following = TextStyle {
                font_descriptor_latin_ascii: Rc::from("12pt Arial"),
                ..TextStyle::default()
            };
            assert_eq!(
                super::execute_text_with_font_state(
                    &painter,
                    "Z",
                    88.0,
                    35.5,
                    &following,
                    &mut tracker,
                )
                .unwrap(),
                9.25
            );
            let mut font = String::new();
            let mut fills = Vec::new();
            for op in painter.ops() {
                match op {
                    Op::SetFont(value) => font = value,
                    Op::FillText(text, x, y) => fills.push((text, font.clone(), x, y)),
                    _ => {}
                }
            }
            assert_eq!(
                fills,
                vec![
                    (".".to_string(), expected_font.to_string(), 8.125, 38.0),
                    (".".to_string(), expected_font.to_string(), 11.005, 38.0),
                    (".".to_string(), expected_font.to_string(), 13.885, 38.0),
                    ("Z".to_string(), "12pt Arial".to_string(), 88.0, 35.5),
                ]
            );
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn ruby_scalar_printing_keeps_logical_width_origin_and_following_font() {
        use jade_docx_layout::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        let descriptor: Rc<str> = Rc::from("5.50pt 'MS Mincho'");
        let ruby = TextStyle {
            font_size_pt: 5.5,
            font_descriptor_latin_ascii: descriptor.clone(),
            font_descriptor_east_asia: descriptor.clone(),
            enable_pair_kerning: false,
            ..TextStyle::default()
        };
        for (platform, dpi, expected) in [
            (WordLayoutPlatform::Mac, Some(600.0), descriptor.as_ref()),
            (WordLayoutPlatform::Windows, None, descriptor.as_ref()),
            (
                WordLayoutPlatform::Windows,
                Some(600.0),
                "7.360000px 'MS Mincho'",
            ),
        ] {
            set_word_layout_platform(platform);
            let mut painter = RecordingPainter::with_width_per_char(9.25);
            if let Some(dpi) = dpi {
                painter = painter.with_text_output_dpi(dpi);
            }
            let mut tracker = FontStateTracker::new();
            assert_eq!(
                super::execute_text_with_font_state(
                    &painter,
                    "か",
                    19.25,
                    35.5,
                    &ruby,
                    &mut tracker
                )
                .unwrap(),
                9.25
            );
            let following = TextStyle {
                font_descriptor_latin_ascii: Rc::from("12pt Arial"),
                enable_pair_kerning: false,
                ..TextStyle::default()
            };
            assert_eq!(
                super::execute_text_with_font_state(
                    &painter,
                    "Z",
                    88.0,
                    35.5,
                    &following,
                    &mut tracker
                )
                .unwrap(),
                9.25
            );
            let mut font = String::new();
            let mut fills = Vec::new();
            for op in painter.ops() {
                match op {
                    Op::SetFont(value) => font = value,
                    Op::FillText(text, x, y) => fills.push((text, font.clone(), x, y)),
                    _ => {}
                }
            }
            assert_eq!(
                fills,
                vec![
                    ("か".into(), expected.into(), 19.25, 35.5),
                    ("Z".into(), "12pt Arial".into(), 88.0, 35.5)
                ]
            );
        }
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let painter = RecordingPainter::new().with_text_output_dpi(600.0);
        for text in ["か\u{3099}", "ab", "مرحبا", "😀"] {
            assert!(super::windows_pdf_text::single_scalar_font(&painter, text, &ruby).is_none());
        }
        for guarded in [
            TextStyle {
                outline: true,
                ..ruby.clone()
            },
            TextStyle {
                enable_pair_kerning: true,
                ..ruby.clone()
            },
        ] {
            assert!(
                super::windows_pdf_text::single_scalar_font(&painter, "か", &guarded).is_none()
            );
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn legacy_effects_keep_cached_color_and_following_text_in_sync() {
        let fonts = [Rc::from("20pt 'Times New Roman'")];
        let glyphs = [GlyphRunStep {
            text_start: 0,
            text_end: 1,
            font_index: 0,
            x_offset: 0.0,
        }];
        for effect in ["shadow", "emboss", "imprint"] {
            let painter = RecordingPainter::new();
            let mut tracker = FontStateTracker::new();
            let mut effect_style = TextStyle {
                font_size_pt: 20.0,
                fill_color: Rc::from("#ff0000"),
                ..TextStyle::default()
            };
            match effect {
                "shadow" => effect_style.shadow = true,
                "emboss" => effect_style.emboss = true,
                _ => effect_style.imprint = true,
            }
            execute_cached_text_run_with_font_state(
                &painter,
                &CommandText::from("A"),
                100.0,
                200.0,
                &effect_style,
                &fonts,
                &glyphs,
                &mut tracker,
            )
            .unwrap();
            let plain = TextStyle {
                fill_color: Rc::clone(&effect_style.fill_color),
                ..TextStyle::default()
            };
            // Reusing the same color exercises the tracker cache: the final
            // text must not inherit a secondary layer's color or translation.
            execute_cached_text_run_with_font_state(
                &painter,
                &CommandText::from("Z"),
                300.0,
                400.0,
                &plain,
                &fonts,
                &glyphs,
                &mut tracker,
            )
            .unwrap();
            let mut color = String::new();
            let mut last = None;
            for op in painter.ops() {
                match op {
                    Op::SetFillStyle(value) => color = value,
                    Op::FillText(text, x, y) => last = Some((text, color.clone(), x, y)),
                    Op::SetShadowColor(value) => assert_eq!(value, "rgba(0, 0, 0, 0)"),
                    _ => {}
                }
            }
            assert_eq!(
                last,
                Some(("Z".into(), "#ff0000".into(), 300.0, 400.0)),
                "{effect}"
            );
        }
    }

    #[test]
    fn outline_font_realization_preserves_font_style_and_family() {
        for (input, expected) in [
            ("12pt 'Yu Mincho'", "12pt 'Yu Mincho'"),
            (
                "bold italic 20pt 'Yu Mincho'",
                "bold italic 20.04pt 'Yu Mincho'",
            ),
            (
                "italic 40pt 'Times New Roman'",
                "italic 39.96pt 'Times New Roman'",
            ),
        ] {
            assert_eq!(windows_outline_font(&Rc::from(input)).as_ref(), expected);
        }
        for input in ["12pt 'Yu Mincho'", "unparsed-font", "0pt 'Yu Mincho'"] {
            let source: Rc<str> = Rc::from(input);
            assert!(Rc::ptr_eq(&source, &windows_outline_font(&source)));
        }
    }

    #[test]
    fn outline_realization_is_windows_only_and_restores_the_following_font() {
        use jade_docx_layout::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        let source: Rc<str> = Rc::from("bold italic 20pt 'Yu Mincho'");
        let fonts = [Rc::clone(&source)];
        let glyphs = [GlyphRunStep {
            text_start: 0,
            text_end: 1,
            font_index: 0,
            x_offset: 0.0,
        }];
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            set_word_layout_platform(platform);
            let painter = RecordingPainter::new();
            let mut tracker = FontStateTracker::new();
            let outline = TextStyle {
                outline: true,
                font_size_pt: 20.0,
                ..TextStyle::default()
            };
            execute_cached_text_run_with_font_state(
                &painter,
                &CommandText::from("A"),
                12.0,
                34.0,
                &outline,
                &fonts,
                &glyphs,
                &mut tracker,
            )
            .unwrap();
            execute_cached_text_run_with_font_state(
                &painter,
                &CommandText::from("Z"),
                56.0,
                78.0,
                &TextStyle::default(),
                &fonts,
                &glyphs,
                &mut tracker,
            )
            .unwrap();
            let ops = painter.ops();
            let selected: Vec<_> = ops
                .iter()
                .filter_map(|op| match op {
                    Op::SetFont(font) => Some(font.as_str()),
                    _ => None,
                })
                .collect();
            let expected = if platform == WordLayoutPlatform::Windows {
                "bold italic 20.04pt 'Yu Mincho'"
            } else {
                source.as_ref()
            };
            assert_eq!(selected.first().copied(), Some(expected), "{platform:?}");
            assert_eq!(
                selected.last().copied(),
                Some(source.as_ref()),
                "{platform:?}"
            );
            let width_pt = match platform {
                WordLayoutPlatform::Mac => 0.24,
                WordLayoutPlatform::Windows => 0.14,
            };
            assert!(ops.contains(&Op::SetLineWidth(points_to_px(width_pt))));
            assert!(ops.contains(&Op::FillText("Z".into(), 56.0, 78.0)));
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn legacy_effects_fall_back_for_scaled_outlined_or_combined_runs() {
        let fonts = [Rc::from("20pt 'Times New Roman'")];
        let glyphs = [GlyphRunStep {
            text_start: 0,
            text_end: 1,
            font_index: 0,
            x_offset: 0.0,
        }];
        let base = TextStyle {
            shadow: true,
            ..TextStyle::default()
        };
        for style in [
            TextStyle {
                text_scale_x: 0.75,
                ..base.clone()
            },
            TextStyle {
                outline: true,
                ..base.clone()
            },
            TextStyle {
                emboss: true,
                ..base
            },
        ] {
            let painter = RecordingPainter::new();
            assert!(!try_draw_legacy_effect(
                &painter,
                "A",
                100.0,
                200.0,
                &style,
                &fonts,
                &glyphs,
                &mut FontStateTracker::new()
            )
            .unwrap());
            assert!(painter.ops().is_empty());
        }
    }

    /// The executor used to require a live `CanvasRenderingContext2d`, so none
    /// of it could run outside a browser. Going through `Painter` means the
    /// draw-command path is now exercised natively.
    #[test]
    fn commands_execute_against_a_non_canvas_backend() {
        let painter = RecordingPainter::new();

        execute_commands(
            &painter,
            &[
                DrawCommand::FillRect {
                    x: 1.0,
                    y: 2.0,
                    width: 3.0,
                    height: 4.0,
                    color: Rc::from("#ff0000"),
                },
                DrawCommand::Text {
                    text: Rc::from("横浜"),
                    x: 10.0,
                    y: 20.0,
                    style: style(),
                },
            ],
        )
        .expect("recording backend is infallible");

        let ops = painter.ops();
        assert!(ops.contains(&Op::FillRect(1.0, 2.0, 3.0, 4.0)), "{ops:?}");
        assert!(
            ops.contains(&Op::SetFillStyle("#ff0000".to_string())),
            "{ops:?}"
        );
        assert!(
            ops.contains(&Op::FillText("横浜".to_string(), 10.0, 20.0)),
            "{ops:?}"
        );
    }

    /// Backends without the batched glyph fast path must still paint every
    /// glyph, via the same fallback the canvas backend uses when it declines.
    #[test]
    fn glyph_runs_fall_back_to_per_glyph_drawing_without_a_batch_path() {
        let painter = RecordingPainter::new();
        let text = "横浜市市税条例";
        let glyphs: Vec<GlyphRunStep> = text
            .char_indices()
            .enumerate()
            .map(|(index, (offset, ch))| GlyphRunStep {
                text_start: offset as u32,
                text_end: (offset + ch.len_utf8()) as u32,
                font_index: 0,
                x_offset: index as f64 * 14.0,
            })
            .collect();
        let glyph_count = glyphs.len();

        execute_commands(
            &painter,
            &[DrawCommand::TextRun {
                text: text.into(),
                x: 0.0,
                y: 100.0,
                style: style(),
                fonts: vec![Rc::from("10.50pt 'Noto Sans JP'")].into(),
                glyphs,
            }],
        )
        .expect("recording backend is infallible");

        assert_eq!(
            painter.count(|op| matches!(op, Op::FillText(..))),
            glyph_count,
            "every glyph should be painted individually: {:?}",
            painter.ops()
        );
    }

    #[test]
    fn bmp_batch_accepts_exactly_one_utf16_unit_for_every_unicode_scalar() {
        let mut buffer = [0; 4];
        let mut output = String::new();
        for value in 0..=0x10ffff {
            let Some(ch) = char::from_u32(value) else {
                continue;
            };
            output.clear();
            let text = ch.encode_utf8(&mut buffer);
            let expected = ch.len_utf16() == 1;
            assert_eq!(is_single_bmp_glyph(text), expected, "U+{value:04X}");
            assert_eq!(
                is_single_bmp_glyph_range(text, 0, text.len()),
                expected,
                "U+{value:04X}"
            );
            assert_eq!(CommandText::text_has_soft_hyphen(text), ch == '\u{ad}');
            let stored = CommandText::from(&*text);
            assert_eq!(stored.as_ref(), text);
            assert_eq!(stored.has_soft_hyphen(), ch == '\u{ad}');
            assert_eq!(
                try_append_bmp_glyph(&mut output, text),
                expected,
                "U+{value:04X}"
            );
            assert_eq!(output, if expected { text } else { "" }, "U+{value:04X}");
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn bmp_batch_rejects_empty_and_multi_scalar_text(
            characters in proptest::collection::vec(any::<char>(), 0..12),
        ) {
            let text: String = characters.iter().collect();
            let mut output = String::from("prefix");
            let expected = text.encode_utf16().count() == 1;
            prop_assert_eq!(try_append_bmp_glyph(&mut output, &text), expected);
            prop_assert_eq!(output, if expected { format!("prefix{text}") } else { String::from("prefix") });
        }

        #[test]
        fn glyph_run_fallback_preserves_unicode_ranges_and_positions(
            characters in proptest::collection::vec(
                prop_oneof![Just('A'), Just('é'), Just('税'), Just('\u{0301}'), Just('😀')],
                0..96,
            ),
            selections in proptest::collection::vec((0usize..128, 0u16..3, -500i32..500), 0..128),
        ) {
            let painter = RecordingPainter::new();
            let text: String = characters.iter().collect();
            let mut starts = Vec::with_capacity(characters.len());
            let mut offset = 0;
            for ch in &characters {
                starts.push(offset);
                offset += ch.len_utf8();
            }
            let mut glyphs = Vec::with_capacity(selections.len());
            let mut expected = Vec::new();
            for (index, font_index, x_offset) in selections {
                // Generated references may be sparse, repeated, reordered or invalid.
                let (start, end) = if let Some(ch) = characters.get(index) {
                    if font_index < 2 {
                        expected.push((ch.to_string(), 8.0 + f64::from(x_offset), 21.0));
                    }
                    (starts[index] as u32, (starts[index] + ch.len_utf8()) as u32)
                } else {
                    (u32::MAX, u32::MAX)
                };
                glyphs.push(GlyphRunStep {
                    text_start: start,
                    text_end: end,
                    font_index,
                    x_offset: f64::from(x_offset),
                });
            }
            execute_commands(&painter, &[DrawCommand::TextRun {
                text: text.into(),
                x: 8.0,
                y: 21.0,
                style: style(),
                fonts: vec![Rc::from("10.50pt 'Noto Sans JP'"), Rc::from("10.50pt Calibri")].into(),
                glyphs,
            }]).unwrap();
            let actual: Vec<_> = painter.ops().into_iter().filter_map(|op| match op {
                Op::FillText(text, x, y) => Some((text, x, y)),
                _ => None,
            }).collect();
            prop_assert_eq!(actual, expected);
        }
    }

    #[test]
    fn bmp_range_validation_matches_utf8_slicing_for_all_boundaries() {
        let text = "A\u{a0}\u{ad}é日\u{ffff}😀Z";
        for start in 0..=text.len() + 2 {
            for end in 0..=text.len() + 2 {
                assert_eq!(
                    is_single_bmp_glyph_range(text, start, end),
                    text.get(start..end).is_some_and(is_single_bmp_glyph),
                    "{start}..{end}"
                );
            }
        }
        assert!(!is_single_bmp_glyph_range(text, usize::MAX, usize::MAX));
        assert!(!is_single_bmp_glyph_range(text, 0, usize::MAX));
        for text in [
            "",
            "ASCII",
            "日本語",
            "\u{a0}",
            "\u{a2}",
            "\u{ad}",
            "a\u{ad}日",
        ] {
            assert_eq!(
                CommandText::text_has_soft_hyphen(text),
                text.contains('\u{ad}')
            );
        }
    }

    #[test]
    fn replay_reuses_mixed_font_feature_facts_without_changing_shaping() {
        for first_featured in [false, true] {
            for second_featured in [false, true] {
                let fonts: Vec<Rc<str>> = vec![
                    Rc::from(if first_featured {
                        "ot:liga 10.50pt Calibri"
                    } else {
                        "10.50pt Calibri"
                    }),
                    Rc::from(if second_featured {
                        "ot:onum 10.50pt 'Noto Sans JP'"
                    } else {
                        "10.50pt 'Noto Sans JP'"
                    }),
                ];
                let painter = RecordingPainter::new();
                let reference = RecordingPainter::new();
                let mut tracker = FontStateTracker::new();
                for font in &fonts {
                    tracker.font_has_features(font);
                }
                let glyphs = [
                    GlyphRunStep {
                        text_start: 0,
                        text_end: 1,
                        font_index: 0,
                        x_offset: 0.0,
                    },
                    GlyphRunStep {
                        text_start: 1,
                        text_end: 4,
                        font_index: 1,
                        x_offset: 7.0,
                    },
                ];
                for line in 0..32 {
                    tracker.invalidate();
                    let mut ordered_fonts = fonts.clone();
                    if line % 2 != 0 {
                        ordered_fonts.reverse();
                    }
                    let mut fresh_tracker = FontStateTracker::new();
                    for (target, state) in
                        [(&painter, &mut tracker), (&reference, &mut fresh_tracker)]
                    {
                        draw_text_run_glyphs(
                            target,
                            "A日",
                            8.0,
                            line as f64 * 16.0,
                            &style(),
                            &ordered_fonts,
                            &glyphs,
                            state,
                        )
                        .unwrap();
                    }
                }
                assert_eq!(painter.ops(), reference.ops());
                assert_eq!(tracker.feature_checks, 2);
                assert_eq!(
                    painter.count(|op| matches!(op, Op::FillShapedText(..))),
                    32 * (usize::from(first_featured) + usize::from(second_featured))
                );
                let visible_characters: usize = painter
                    .ops()
                    .iter()
                    .map(|op| match op {
                        Op::FillText(text, ..) | Op::FillShapedText(text, ..) => {
                            text.chars().count()
                        }
                        _ => 0,
                    })
                    .sum();
                assert_eq!(visible_characters, 64);
            }
        }
    }

    #[test]
    fn replay_reuses_feature_checks_without_changing_visible_glyphs() {
        for descriptor in ["10.50pt 'Noto Sans JP'", "ot:onum 10.50pt Calibri"] {
            let painter = RecordingPainter::new();
            let reference = RecordingPainter::new();
            let mut tracker = FontStateTracker::new();
            let fonts = [Rc::<str>::from(descriptor)];
            let glyphs = [
                GlyphRunStep {
                    text_start: 0,
                    text_end: 1,
                    font_index: 0,
                    x_offset: 0.0,
                },
                GlyphRunStep {
                    text_start: 1,
                    text_end: 4,
                    font_index: 0,
                    x_offset: 7.0,
                },
            ];
            for line in 0..100 {
                // Canvas state invalidation does not change an immutable font.
                tracker.invalidate();
                draw_text_run_glyphs(
                    &painter,
                    "A日",
                    8.0,
                    line as f64 * 16.0,
                    &style(),
                    &fonts,
                    &glyphs,
                    &mut tracker,
                )
                .unwrap();
                draw_text_run_glyphs(
                    &reference,
                    "A日",
                    8.0,
                    line as f64 * 16.0,
                    &style(),
                    &fonts,
                    &glyphs,
                    &mut FontStateTracker::new(),
                )
                .unwrap();
            }
            let visible_characters: usize = painter
                .ops()
                .iter()
                .map(|op| match op {
                    Op::FillText(text, ..) | Op::FillShapedText(text, ..) => text.chars().count(),
                    _ => 0,
                })
                .sum();
            assert_eq!(visible_characters, 200);
            assert_eq!(painter.ops(), reference.ops());
            assert_eq!(tracker.feature_checks, 1, "{descriptor}");
        }
    }
}

#[cfg(test)]
mod underline_kind_tests {
    use super::underline_dash_pattern;

    /// Word's dashed underline family must produce distinct, gap-bearing
    /// patterns while single/double/wave stroke solid lines.
    #[test]
    fn underline_dash_patterns_cover_the_word_kinds() {
        for kind in ["single", "double", "thick", "wave", "wavyDouble", "words"] {
            assert!(underline_dash_pattern(kind, 1.0).is_none(), "{kind}");
        }
        for kind in [
            "dotted",
            "dottedHeavy",
            "dash",
            "dashedHeavy",
            "dashLong",
            "dashLongHeavy",
            "dotDash",
            "dashDotHeavy",
            "dotDotDash",
            "dashDotDotHeavy",
        ] {
            let pattern = underline_dash_pattern(kind, 2.0).expect(kind);
            assert!(!pattern.is_empty(), "{kind}");
            assert!(pattern.iter().all(|len| *len > 0.0), "{kind}");
        }
        assert!(
            underline_dash_pattern("dotDotDash", 1.0).unwrap().len()
                > underline_dash_pattern("dotted", 1.0).unwrap().len()
        );
    }
}
