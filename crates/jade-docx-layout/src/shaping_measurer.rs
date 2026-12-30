//! Browser-free text measurement backed by OpenType shaping (`rustybuzz`).
//!
//! The browser renderer measures advance widths with canvas `measureText`,
//! which is Chromium's HarfBuzz + Skia pipeline. A native shell has no canvas,
//! so this module reproduces the same widths in-process.
//!
//! Plain OpenType shaping is *not* byte-identical to Chromium. Three corrections
//! close the gap; each one was derived empirically by measuring Chromium and
//! this backend over the same font file (see `tests/chromium_parity.rs`, which
//! locks the result against recorded Chromium output):
//!
//! 1. **Full-width punctuation trimming** — Chromium collapses adjacent
//!    full-width punctuation by 0.5em ([`ShapingOptions::trim_fullwidth_punctuation`]).
//! 2. **`kern` scope** — Chromium does not apply the font's kana kerning pairs
//!    ([`ShapingOptions::disable_kern_for_cjk`]).
//! 3. **Font-size quantization** — Chromium truncates the px font size to two
//!    decimals, so 14pt shapes at 18.66px rather than 18.6667px
//!    ([`ShapingOptions::quantize_px_font_size`]).
//!
//! Font fallback and vertical metrics follow the same rule-by-measurement
//! approach; see `tests/chromium_parity.rs` and `tests/chromium_vertical.rs`.

use crate::font_measurer::{
    parse_font_descriptor, pick_font_index, ParsedFontDescriptor, RegisteredFontStyle,
};
use crate::font_resolver::{
    resolve_run_style_for_wrap, FaceLineBox, FaceLineBoxes, ResolvedRunStyle,
};
use crate::layout_cache::{TextMeasureCache, TextMeasurer};
use crate::line_wrap::LineWrapContext;
use crate::units::points_to_px;
use jade_docx_reader::RunProperties;
use rustybuzz::ttf_parser::Tag;
use rustybuzz::{
    Direction, Face, Feature, GlyphBuffer, Language, Script, ShapePlan, UnicodeBuffer,
};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::error::Error;
use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

#[path = "aptos_short_shaping.rs"]
mod aptos_short_shaping;

/// Full-width punctuation whose *left* half is blank (opening brackets).
/// Chromium trims that half whenever another full-width punctuation precedes it.
const FULLWIDTH_OPEN: &[char] = &[
    '「', '『', '（', '［', '｛', '〈', '《', '【', '〔', '〖', '〘', '〚', '｟', '〝',
];

/// Full-width punctuation whose *right* half is blank (closing brackets, plus
/// the ideographic comma and full stop). Chromium trims that half whenever
/// another full-width punctuation follows.
const FULLWIDTH_CLOSE: &[char] = &[
    '」', '』', '）', '］', '｝', '〉', '》', '】', '〕', '〗', '〙', '〛', '｠', '〟', '、', '。',
    '，', '．',
];

/// Full-width punctuation that participates in trimming as a neighbour but
/// never triggers a trim on its own side.
const FULLWIDTH_NEUTRAL: &[char] = &['\u{3000}', '：', '・'];

/// The `kern` GPOS feature, disabled on CJK runs to match Chromium.
const KERN: &[u8; 4] = b"kern";

/// Sample the browser renderer measures for font-level vertical metrics. Kept
/// identical so the two backends derive line heights from the same glyphs.
const VERTICAL_METRICS_SAMPLE: &str = "Hg\u{3042}";

/// Which browser-compatibility corrections the shaper applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapingOptions {
    /// Collapse adjacent full-width punctuation by 0.5em.
    pub trim_fullwidth_punctuation: bool,
    /// Turn the `kern` feature off for CJK runs (Latin runs keep it).
    pub disable_kern_for_cjk: bool,
    /// Truncate the px font size to two decimals before shaping.
    pub quantize_px_font_size: bool,
}

impl ShapingOptions {
    /// Reproduces Chromium canvas `measureText`, i.e. what the browser renderer
    /// measures today. This is the setting to use when native layout must agree
    /// with the existing browser layout.
    pub const CHROMIUM_PARITY: Self = Self {
        trim_fullwidth_punctuation: true,
        disable_kern_for_cjk: true,
        quantize_px_font_size: true,
    };

    /// Plain OpenType shaping with no browser-specific corrections.
    pub const PLAIN_OPENTYPE: Self = Self {
        trim_fullwidth_punctuation: false,
        disable_kern_for_cjk: false,
        quantize_px_font_size: false,
    };
}

impl Default for ShapingOptions {
    fn default() -> Self {
        Self::CHROMIUM_PARITY
    }
}

/// A parsed face and the immutable font program it borrows. Several
/// registrations can share it while keeping independent style and plan caches.
pub struct ShapingFont {
    face: Face<'static>,
    _bytes: Arc<[u8]>,
}

impl ShapingFont {
    /// Parse one face of an immutable TrueType or OpenType font program.
    pub fn from_bytes(bytes: Arc<[u8]>, collection_index: u32) -> Result<Self, Box<dyn Error>> {
        // SAFETY: the backing allocation is immutable, and the Arc stored
        // here outlives the face. The face is private and all callers borrow
        // it through the owning font, so the inferred lifetime is contained.
        let borrowed = unsafe { std::slice::from_raw_parts(bytes.as_ptr(), bytes.len()) };
        let face = Face::from_slice(borrowed, collection_index).ok_or_else(|| {
            format!("failed to parse font face (collection index {collection_index})")
        })?;
        Ok(Self {
            face,
            _bytes: bytes,
        })
    }
}

/// Word's line box for a face without East Asian glyphs. Word widens the box of
/// a face that has them, see
/// [`crate::line_metrics::word_east_asian_font_vertical_metrics_px`].
fn latin_line_box(
    face: &Face<'static>,
    weight: u16,
    style: RegisteredFontStyle,
) -> Option<FaceLineBox> {
    if ['一', 'あ', '가']
        .into_iter()
        .any(|ch| face.glyph_index(ch).is_some())
    {
        return None;
    }
    let hhea = face.tables().hhea;
    let em = face.units_per_em() as f32;
    let ascent = (f32::from(hhea.ascender) + f32::from(hhea.line_gap).max(0.0)) / em;
    let descent = -f32::from(hhea.descender) / em;
    (ascent > 0.0 && descent >= 0.0).then_some(FaceLineBox {
        weight,
        italic: style == RegisteredFontStyle::Italic,
        ascent,
        descent,
    })
}

struct RegisteredFace {
    family: String,
    weight: u16,
    style: RegisteredFontStyle,
    document_font: bool,
    aptos_subset_metrics: Option<usize>,
    font: Rc<ShapingFont>,
    shape_plans: RefCell<ShapePlanCache>,
    // Cache design units, independently of descriptor size and pixel rounding.
    upright_advances: RefCell<HashMap<String, Option<u16>>>,
}

impl RegisteredFace {
    fn upright_advance(&self, text: &str) -> Option<u16> {
        if let Some(&advance) = self.upright_advances.borrow().get(text) {
            return advance;
        }
        let advance = (|| {
            let mut buffer = UnicodeBuffer::new();
            buffer.push_str(text);
            buffer.set_direction(Direction::TopToBottom);
            let shaped = self
                .shape_plans
                .borrow_mut()
                .shape(&self.font.face, buffer, true, &[]);
            let [info] = shaped.glyph_infos() else {
                return None;
            };
            if info.glyph_id == 0 {
                return None;
            }
            self.font
                .face
                .glyph_ver_advance(rustybuzz::ttf_parser::GlyphId(info.glyph_id as u16))
                .filter(|advance| *advance > 0)
        })();
        self.upright_advances
            .borrow_mut()
            .insert(text.to_owned(), advance);
        advance
    }
}

// Bound retained OpenType plans independently for every immutable face. Plans
// contain no text and no references into the font. Font size is applied after
// shaping and therefore is deliberately not part of the key.
const MAX_SHAPE_PLANS_PER_FACE: usize = 32;

#[derive(Default)]
struct ShapePlanCache {
    entries: Vec<CachedShapePlan>,
}

struct CachedShapePlan {
    direction: Direction,
    script: Script,
    language: Option<Language>,
    kern_enabled: bool,
    extra_features: Vec<Feature>,
    plan: ShapePlan,
}

impl ShapePlanCache {
    fn shape(
        &mut self,
        face: &Face<'_>,
        mut buffer: UnicodeBuffer,
        kern_enabled: bool,
        extra: &[Feature],
    ) -> GlyphBuffer {
        buffer.guess_segment_properties();
        let direction = buffer.direction();
        let script = buffer.script();
        let language = buffer.language();
        let index = self.entries.iter().position(|entry| {
            entry.direction == direction
                && entry.script == script
                && entry.language == language
                && entry.kern_enabled == kern_enabled
                && entry.extra_features == extra
        });
        let index = match index {
            Some(index) => index,
            None => {
                // Preserve both feature order and ranges: later user features
                // can override the CJK kern policy, exactly as before caching.
                let mut features = if kern_enabled {
                    Vec::new()
                } else {
                    vec![Feature::new(Tag::from_bytes(KERN), 0, ..)]
                };
                features.extend_from_slice(extra);
                #[cfg(test)]
                SHAPE_PLAN_BUILDS.with(|count| count.set(count.get() + 1));
                let plan = ShapePlan::new(
                    face,
                    direction,
                    (script != rustybuzz::script::UNKNOWN).then_some(script),
                    language.as_ref(),
                    &features,
                );
                if self.entries.len() == MAX_SHAPE_PLANS_PER_FACE {
                    self.entries.remove(0);
                }
                self.entries.push(CachedShapePlan {
                    direction,
                    script,
                    language,
                    kern_enabled,
                    extra_features: extra.to_vec(),
                    plan,
                });
                self.entries.len() - 1
            }
        };
        rustybuzz::shape_with_plan(face, &self.entries[index].plan, buffer)
    }
}

/// A font stack resolved once per descriptor: the faces named by the descriptor
/// in priority order, plus the face to use for characters none of them cover.
#[derive(Debug)]
struct ResolvedStack {
    platform: crate::line_metrics::WordLayoutPlatform,
    /// The face registered for the family the descriptor names first.
    requested: Option<usize>,
    /// Face indices for the descriptor's families, in stack order. Family names
    /// with no registered face are skipped, matching Chromium.
    faces: Vec<usize>,
    /// Face used when no family in the stack has a glyph. Chromium would reach
    /// for a system font here; with only registered faces available this is the
    /// closest match by family/weight/style.
    fallback: usize,
    size_pt: f32,
    /// OpenType features the descriptor carries (Word's 詳細設定 typography),
    /// applied on top of the shaper's defaults.
    features: Vec<Feature>,
}

/// `rustybuzz`-backed [`TextMeasurer`] that can reproduce Chromium advance widths.
pub struct ShapingMeasurer {
    default_font_size_pt: f32,
    options: ShapingOptions,
    faces: Vec<RegisteredFace>,
    face_line_boxes: Rc<FaceLineBoxes>,
    has_document_fonts: bool,
    descriptor_cache: RefCell<HashMap<String, Rc<ResolvedStack>>>,
    uncovered: RefCell<BTreeSet<char>>,
}

impl ShapingMeasurer {
    pub fn new(default_font_size_pt: f32) -> Self {
        Self::with_options(default_font_size_pt, ShapingOptions::default())
    }

    pub fn with_options(default_font_size_pt: f32, options: ShapingOptions) -> Self {
        Self {
            default_font_size_pt,
            options,
            faces: Vec::new(),
            face_line_boxes: Rc::default(),
            has_document_fonts: false,
            descriptor_cache: RefCell::new(HashMap::new()),
            uncovered: RefCell::new(BTreeSet::new()),
        }
    }

    pub fn options(&self) -> ShapingOptions {
        self.options
    }

    pub fn register_font_path<P: AsRef<Path>>(
        &mut self,
        family: impl Into<String>,
        weight: u16,
        style: RegisteredFontStyle,
        path: P,
    ) -> Result<(), Box<dyn Error>> {
        self.register_font_path_with_collection_index(family, weight, style, path, 0)
    }

    pub fn register_font_path_with_collection_index<P: AsRef<Path>>(
        &mut self,
        family: impl Into<String>,
        weight: u16,
        style: RegisteredFontStyle,
        path: P,
        collection_index: u32,
    ) -> Result<(), Box<dyn Error>> {
        let bytes = fs::read(path)?;
        let font = Rc::new(ShapingFont::from_bytes(bytes.into(), collection_index)?);
        self.register_shaping_font(family, weight, style, font, false);
        Ok(())
    }

    pub fn register_font_bytes(
        &mut self,
        family: impl Into<String>,
        weight: u16,
        style: RegisteredFontStyle,
        bytes: &[u8],
    ) -> Result<(), Box<dyn Error>> {
        self.register_font_bytes_with_collection_index(family, weight, style, bytes, 0)
    }

    pub fn register_font_bytes_with_collection_index(
        &mut self,
        family: impl Into<String>,
        weight: u16,
        style: RegisteredFontStyle,
        bytes: &[u8],
        collection_index: u32,
    ) -> Result<(), Box<dyn Error>> {
        self.register_font_with_source(family.into(), weight, style, bytes, collection_index, false)
    }

    /// Register a font embedded in the source document. It wins over an equal
    /// installed face and can fall through to that face for characters outside the subset.
    pub fn register_document_font_bytes(
        &mut self,
        family: impl Into<String>,
        weight: u16,
        style: RegisteredFontStyle,
        bytes: &[u8],
    ) -> Result<(), Box<dyn Error>> {
        self.register_font_with_source(family.into(), weight, style, bytes, 0, true)
    }

    fn register_font_with_source(
        &mut self,
        family: String,
        weight: u16,
        style: RegisteredFontStyle,
        bytes: &[u8],
        collection_index: u32,
        document_font: bool,
    ) -> Result<(), Box<dyn Error>> {
        let font = Rc::new(ShapingFont::from_bytes(Arc::from(bytes), collection_index)?);
        self.register_shaping_font(family, weight, style, font, document_font);
        Ok(())
    }

    /// Register a parsed font under a family and style. A document's own
    /// faces take precedence over matching installed faces for covered glyphs.
    pub fn register_shaping_font(
        &mut self,
        family: impl Into<String>,
        weight: u16,
        style: RegisteredFontStyle,
        font: Rc<ShapingFont>,
        document_font: bool,
    ) {
        let family = family.into();
        if let Some(line_box) = latin_line_box(&font.face, weight, style) {
            let boxes = Rc::make_mut(&mut self.face_line_boxes)
                .entry(family.trim().to_ascii_lowercase())
                .or_default();
            // The document's own face is the one drawn when both exist.
            boxes.insert(if document_font { 0 } else { boxes.len() }, line_box);
        }
        let aptos_subset_metrics =
            aptos_short_shaping::subset_face(&font.face, &family, weight, style);
        self.faces.push(RegisteredFace {
            family,
            weight,
            style,
            document_font,
            aptos_subset_metrics,
            font,
            shape_plans: RefCell::new(ShapePlanCache::default()),
            upright_advances: RefCell::new(HashMap::new()),
        });
        self.has_document_fonts |= document_font;
        self.descriptor_cache.borrow_mut().clear();
    }

    /// The line boxes of the registered Latin faces, for
    /// [`crate::font_resolver::set_host_face_line_boxes`].
    pub fn face_line_boxes(&self) -> Rc<FaceLineBoxes> {
        Rc::clone(&self.face_line_boxes)
    }

    /// Full line box height, matching the browser's
    /// `fontBoundingBoxAscent + fontBoundingBoxDescent`.
    ///
    /// Chromium derives those from the primary face's `hhea` ascender and
    /// descender, **rounds each to a whole pixel**, and ignores the line gap.
    /// Rounding before summing matters: the two halves are rounded
    /// independently, so this is not `round(ascent + descent)`.
    pub fn measure_line_box_height(&self, font_descriptor: &str) -> Option<f64> {
        let (ascent, descent) = self.font_bounding_box(font_descriptor)?;
        Some(ascent + descent)
    }

    /// The two halves of [`Self::measure_line_box_height`], separately.
    ///
    /// A canvas `TextMetrics` carries `fontBoundingBoxAscent` and
    /// `fontBoundingBoxDescent` as distinct fields, so a host answering
    /// measurement from this measurer needs both rather than their sum.
    pub fn font_bounding_box(&self, font_descriptor: &str) -> Option<(f64, f64)> {
        let (face, size_pt) = self.resolve_face(font_descriptor)?;
        let scale = self.font_size_px(size_pt) / f64::from(face.units_per_em());
        let ascent = (f64::from(face.ascender()) * scale).round();
        let descent = (f64::from(face.descender()).abs() * scale).round();
        Some((ascent, descent))
    }

    /// Ascent/descent in px, matching the browser's
    /// `actualBoundingBoxAscent/Descent` for the shared sample string.
    ///
    /// Unlike the font bounding box this is *ink* extent and it does follow
    /// per-character fallback, so a face lacking the sample's kana contributes
    /// only its Latin glyphs. Falls back to the font bounding box when the
    /// sample yields no ink, mirroring the browser path.
    pub fn measure_font_vertical_metrics(&self, font_descriptor: &str) -> Option<(f64, f64)> {
        let stack = self.resolve_stack(font_descriptor)?;
        let size_px = self.font_size_px(stack.size_pt);

        let mut ascent = f64::MIN;
        let mut descent = f64::MIN;
        for ch in VERTICAL_METRICS_SAMPLE.chars() {
            let index = self.face_for_char(&stack, ch);
            let Some(entry) = self.faces.get(index) else {
                continue;
            };
            let Some(bounds) = entry
                .font
                .face
                .glyph_index(ch)
                .and_then(|glyph| entry.font.face.glyph_bounding_box(glyph))
            else {
                continue;
            };
            let scale = size_px / f64::from(entry.font.face.units_per_em());
            ascent = ascent.max(f64::from(bounds.y_max) * scale);
            descent = descent.max(-(f64::from(bounds.y_min) * scale));
        }

        if ascent > 0.0 && descent >= 0.0 {
            return Some((ascent, descent));
        }
        self.font_bounding_box(font_descriptor)
    }

    /// Ascent and descent of Word's line box in the face that draws `grapheme`
    /// when the registered face `font_descriptor` names first has no glyph for
    /// it. `None` when that face draws it or is not registered: a stand-in
    /// drawing the whole text leaves the line box to the face asked for.
    ///
    /// Word for Mac 16.118 (26121439) draws the circled Hangul MS Mincho lacks
    /// in Noto Sans JP where that is installed, and spaces 10.5pt lines of it
    /// 19.77pt apart, Noto's East Asian box, not MS Mincho's 13.65pt. Which
    /// face Word picks for other characters is not measured; faces without
    /// known Word metrics give `None`.
    pub fn substitute_line_box(&self, grapheme: &str, font_descriptor: &str) -> Option<(f64, f64)> {
        let ch = grapheme.chars().next()?;
        let stack = self.resolve_stack(font_descriptor)?;
        let requested = stack.requested?;
        if self.covers(requested, ch) {
            return None;
        }
        let drawing = self.face_for_char(&stack, ch);
        if !self.covers(drawing, ch) {
            return None;
        }
        crate::line_metrics::word_font_vertical_metrics_px(&format!(
            "{}pt '{}'",
            stack.size_pt, self.faces[drawing].family
        ))
    }

    /// Advance of the vertically substituted glyph in the per-character fallback face.
    /// A grapheme must shape to one glyph; multiple-glyph clusters use the fallback.
    pub fn measure_upright_vertical_advance(
        &self,
        text: &str,
        font_descriptor: &str,
    ) -> Option<f64> {
        let mut chars = text.chars();
        let ch = chars.next()?;
        if text.graphemes(true).count() != 1 {
            return None;
        }
        let stack = self.resolve_stack(font_descriptor)?;
        let entry = self.faces.get(self.face_for_char(&stack, ch))?;
        let advance = entry.upright_advance(text)?;
        let px = f64::from(advance) * self.font_size_px(stack.size_pt)
            / f64::from(entry.font.face.units_per_em());
        (px.is_finite() && px > 0.0).then_some(px)
    }

    /// Converts pt to px the way Chromium does. Blink shapes at a px size that
    /// has been truncated to two decimals, so 14pt (18.6667px) actually shapes
    /// at 18.66px — a 3.6e-4 relative narrowing that is absent at sizes whose px
    /// value terminates (9pt, 10.5pt, 12pt).
    ///
    /// Word for Mac lays text out at the exact size: in its own Arial, 11pt
    /// lines of probes float-lookahead and floating-order end 0.39pt further
    /// right of where the truncated 14.66px puts them, and within 0.19pt at
    /// the exact 14.6667px.
    fn font_size_px(&self, size_pt: f32) -> f64 {
        let px = points_to_px(size_pt);
        if self.options.quantize_px_font_size
            && crate::line_metrics::word_layout_platform()
                != crate::line_metrics::WordLayoutPlatform::Mac
        {
            (px * 100.0).floor() / 100.0
        } else {
            px
        }
    }

    fn advance_font_size_px(&self, size_pt: f32, face: &RegisteredFace) -> f64 {
        if crate::line_metrics::word_layout_platform()
            == crate::line_metrics::WordLayoutPlatform::Windows
            && (face.family.eq_ignore_ascii_case("Aptos")
                || face.family.eq_ignore_ascii_case("Aptos Display")
                || face.family.eq_ignore_ascii_case("Arial")
                || face.family.eq_ignore_ascii_case("Calibri")
                || face.family.eq_ignore_ascii_case("Cambria")
                || face.family.eq_ignore_ascii_case("Times New Roman")
                || face.family.eq_ignore_ascii_case("Courier New"))
        {
            // The original Windows Word compatibility/style/number-spacing
            // controls and long Arial text use the requested size for these actual faces. The
            // 18.66px truncation at 14pt accumulates false narrowing. Base
            // this on the selected face, not a missing requested family.
            // Word 16.0.19127.20936 draws Times New Roman and Courier New
            // the same way: the device advances of an 8pt or 14pt line add
            // up to within a 600dpi pixel of its advances at the exact size
            // (66.67 and 116.67 pixels per em), two to three pixels more
            // than at the truncated one.
            points_to_px(size_pt)
        } else {
            self.font_size_px(size_pt)
        }
    }

    /// Primary face for descriptor-level queries that are not per-character
    /// (vertical metrics). This is the first family in the stack that resolves.
    fn resolve_face(&self, descriptor: &str) -> Option<(&Face<'static>, f32)> {
        let stack = self.resolve_stack(descriptor)?;
        let index = stack.faces.first().copied().unwrap_or(stack.fallback);
        self.faces
            .get(index)
            .map(|entry| (&entry.font.face, stack.size_pt))
    }

    fn resolve_stack(&self, descriptor: &str) -> Option<Rc<ResolvedStack>> {
        if self.faces.is_empty() {
            return None;
        }
        let platform = crate::line_metrics::word_layout_platform();
        if let Some(cached) = self
            .descriptor_cache
            .borrow()
            .get(descriptor)
            .filter(|stack| stack.platform == platform)
        {
            return Some(Rc::clone(cached));
        }
        let spec = parse_font_descriptor(descriptor, self.default_font_size_pt);
        let mut faces = Vec::new();
        for family in &spec.families {
            let Some(primary) = self.best_face_for_family(family, &spec) else {
                continue;
            };
            faces.push(primary);
            let selected = &self.faces[primary];
            if selected.document_font
                || platform == crate::line_metrics::WordLayoutPlatform::Windows
            {
                // Try the same family and style before another family. Word can
                // embed disjoint subsets or omit characters the user adds later.
                faces.extend(
                    self.faces
                        .iter()
                        .enumerate()
                        .rev()
                        .filter_map(|(index, face)| {
                            (index != primary
                                && face.family.eq_ignore_ascii_case(family)
                                && face.weight == selected.weight
                                && face.style == selected.style)
                                .then_some(index)
                        }),
                );
            }
        }
        let requested = spec
            .families
            .first()
            .and_then(|family| self.best_face_for_family(family, &spec));
        let stack = Rc::new(ResolvedStack {
            platform,
            requested,
            faces,
            fallback: self.pick_index(&spec).unwrap_or(0),
            size_pt: spec.size_pt,
            features: jade_painter::font_features::parse(descriptor)
                .into_iter()
                .map(|feature| Feature::new(Tag::from_bytes(&feature.tag), feature.value, ..))
                .collect(),
        });
        self.descriptor_cache
            .borrow_mut()
            .insert(descriptor.to_string(), Rc::clone(&stack));
        Some(stack)
    }

    /// Best registered face carrying `family`, scored on weight and style only —
    /// stack order is already handled by the caller.
    fn best_face_for_family(&self, family: &str, spec: &ParsedFontDescriptor) -> Option<usize> {
        let document_family = self.has_document_fonts
            && self
                .faces
                .iter()
                .any(|face| face.document_font && face.family.eq_ignore_ascii_case(family));
        let mut best = None;
        for (index, face) in self.faces.iter().enumerate() {
            if !face.family.eq_ignore_ascii_case(family) {
                continue;
            }
            let mut score = -(spec.weight as i32 - face.weight as i32).abs();
            if spec.style == face.style {
                score += 100;
            }
            // Match the painter's style-first ordering for a document family.
            let score = (
                document_family && face.style == spec.style,
                score,
                face.document_font,
            );
            if best.is_none_or(|(_, best_score)| {
                score > best_score
                    || (score == best_score
                        && (face.document_font
                            || crate::line_metrics::word_layout_platform()
                                == crate::line_metrics::WordLayoutPlatform::Windows))
            }) {
                // Keep the existing platform tie-break for installed faces.
                // Both backends use the same order for supplied document faces.
                best = Some((index, score));
            }
        }
        best.map(|(index, _)| index)
    }

    /// Face for one character: the stack's first that has it, else the
    /// fallback face, else any registered face that has it.
    ///
    /// Chromium reaches for a system font once the named families run out;
    /// the nearest a measurer built from registered faces has is another
    /// registered face carrying the character — Noto Sans Thai for Thai in a
    /// Japanese run. Characters no registered face covers would silently
    /// measure as `.notdef`, so they are recorded, letting a native shell
    /// surface "this document needs a font you have not registered" instead.
    fn face_for_char(&self, stack: &ResolvedStack, ch: char) -> usize {
        let selected = select_face(&stack.faces, stack.fallback, |index| self.covers(index, ch));
        if self.covers(selected, ch) {
            return selected;
        }
        match (0..self.faces.len()).find(|index| self.covers(*index, ch)) {
            Some(covering) => covering,
            None => {
                self.uncovered.borrow_mut().insert(ch);
                selected
            }
        }
    }

    /// Characters seen so far that none of their descriptor's families covered.
    /// A non-empty result means measurement may diverge from the browser, which
    /// would have substituted a system font.
    pub fn uncovered_characters(&self) -> Vec<char> {
        self.uncovered.borrow().iter().copied().collect()
    }

    /// Clears the recorded coverage gaps.
    pub fn clear_uncovered_characters(&self) {
        self.uncovered.borrow_mut().clear();
    }

    /// True when the face at `index` has a real glyph for `ch`.
    fn covers(&self, index: usize, ch: char) -> bool {
        self.faces
            .get(index)
            .and_then(|entry| entry.font.face.glyph_index(ch))
            .is_some_and(|glyph| glyph.0 != 0)
    }

    fn pick_index(&self, spec: &ParsedFontDescriptor) -> Option<usize> {
        pick_font_index(
            self.faces
                .iter()
                .map(|entry| (entry.family.as_str(), entry.weight, entry.style)),
            spec,
        )
    }
}

/// True for scripts where Chromium leaves the font's `kern` pairs unapplied.
fn is_cjk(ch: char) -> bool {
    matches!(ch as u32,
        0x3000..=0x303F   // CJK symbols and punctuation
        | 0x3040..=0x309F // Hiragana
        | 0x30A0..=0x30FF // Katakana
        | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0xFF00..=0xFFEF // Halfwidth and Fullwidth Forms
    )
}

fn is_fullwidth_punctuation(ch: char) -> bool {
    FULLWIDTH_OPEN.contains(&ch) || FULLWIDTH_CLOSE.contains(&ch) || FULLWIDTH_NEUTRAL.contains(&ch)
}

/// Chromium collapses the blank half of a full-width punctuation mark when it
/// sits next to another one. Both conditions can hold at a single boundary
/// (`」「`), but the collapse is still a single 0.5em — never 1.0em.
fn trims_between(left: char, right: char) -> bool {
    if !is_fullwidth_punctuation(left) || !is_fullwidth_punctuation(right) {
        return false;
    }
    FULLWIDTH_OPEN.contains(&right) || FULLWIDTH_CLOSE.contains(&left)
}

fn fullwidth_trim_count(text: &str) -> usize {
    let mut count = 0;
    let mut previous: Option<char> = None;
    for ch in text.chars() {
        if let Some(left) = previous {
            if trims_between(left, ch) {
                count += 1;
            }
        }
        previous = Some(ch);
    }
    count
}

#[cfg(test)]
thread_local! {
    static SHAPE_PLAN_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Shapes one run, retaining glyph positions in font design units.
fn shape_run(
    entry: &RegisteredFace,
    text: &str,
    kern_enabled: bool,
    extra: &[Feature],
) -> GlyphBuffer {
    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    entry
        .shape_plans
        .borrow_mut()
        .shape(&entry.font.face, buffer, kern_enabled, extra)
}

/// Picks the face for one character: the first family in the stack that has a
/// glyph, else `fallback`. Chromium resolves fallback per character rather than
/// per run, so a stack whose first font lacks Japanese still measures Latin with
/// that first font.
fn select_face(stack: &[usize], fallback: usize, covers: impl Fn(usize) -> bool) -> usize {
    stack
        .iter()
        .copied()
        .find(|index| covers(*index))
        .unwrap_or(fallback)
}

impl ShapingMeasurer {
    /// Advance of one run in px. Each face carries its own units-per-em, so the
    /// scale has to be applied per run rather than once per string.
    fn run_advance_px(
        &self,
        text: &str,
        face_index: usize,
        cjk: bool,
        size_pt: f32,
        features: &[Feature],
    ) -> f64 {
        let Some(entry) = self.faces.get(face_index) else {
            return 0.0;
        };
        let size_px = self.advance_font_size_px(size_pt, entry);
        let kern_enabled = !(cjk && self.options.disable_kern_for_cjk);
        if let Some(units) = entry
            .aptos_subset_metrics
            .and_then(|face| aptos_short_shaping::advance_units(face, text, kern_enabled, features))
        {
            return f64::from(units) / f64::from(entry.font.face.units_per_em()) * size_px;
        }
        let shaped = shape_run(entry, text, kern_enabled, features);
        let units: i32 = shaped
            .glyph_positions()
            .iter()
            .map(|position| position.x_advance)
            .sum();
        f64::from(units) / f64::from(entry.font.face.units_per_em()) * size_px
    }

    /// Returns logical UTF-8 cluster starts and advances in pixels for an Arabic
    /// fragment shaped in one face. Ligatures and their combining marks share a
    /// cluster start even when the shaping buffer contains several glyphs.
    pub fn measure_arabic_clusters(
        &self,
        text: &str,
        font_descriptor: &str,
    ) -> Option<Vec<(usize, f64)>> {
        let stack = self.resolve_stack(font_descriptor)?;
        let mut chars = text.chars();
        let face_index = self.face_for_char(&stack, chars.next()?);
        if chars.any(|ch| {
            !matches!(ch, '\u{200c}' | '\u{200d}') && self.face_for_char(&stack, ch) != face_index
        }) {
            return None;
        }
        let entry = self.faces.get(face_index)?;
        let scale = self.font_size_px(stack.size_pt) / f64::from(entry.font.face.units_per_em());
        let shaped = shape_run(entry, text, true, &stack.features);
        let mut clusters = Vec::<(usize, f64)>::new();
        for (glyph, position) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            let start = glyph.cluster as usize;
            let advance = f64::from(position.x_advance) * scale;
            if let Some((_, width)) = clusters
                .last_mut()
                .filter(|(previous, _)| *previous == start)
            {
                *width += advance;
            } else {
                clusters.push((start, advance));
            }
        }
        clusters.sort_unstable_by_key(|(start, _)| *start);
        Some(clusters)
    }
}

impl TextMeasurer for ShapingMeasurer {
    type Error = Box<dyn Error>;

    fn measure_text(&self, text: &str, font_descriptor: &str) -> Result<f64, Self::Error> {
        let Some(stack) = self.resolve_stack(font_descriptor) else {
            return Ok(0.0);
        };
        let size_px = self.font_size_px(stack.size_pt);

        // Split into maximal runs sharing a face and a kern policy. Chromium
        // shapes each fallback run independently, so no kerning crosses a font
        // boundary and none is applied inside CJK runs.
        let mut width = 0.0_f64;
        let mut run_start = 0_usize;
        let mut current: Option<(usize, bool)> = None;
        for (offset, ch) in text.char_indices() {
            let key = (self.face_for_char(&stack, ch), is_cjk(ch));
            match current {
                Some(previous) if previous == key => {}
                Some((face_index, cjk)) => {
                    width += self.run_advance_px(
                        &text[run_start..offset],
                        face_index,
                        cjk,
                        stack.size_pt,
                        &stack.features,
                    );
                    run_start = offset;
                    current = Some(key);
                }
                None => current = Some(key),
            }
        }
        if let Some((face_index, cjk)) = current {
            width += self.run_advance_px(
                &text[run_start..],
                face_index,
                cjk,
                stack.size_pt,
                &stack.features,
            );
        }

        if self.options.trim_fullwidth_punctuation {
            width -= 0.5 * size_px * fullwidth_trim_count(text) as f64;
        }
        Ok(width)
    }
}

/// [`LineWrapContext`] that wraps a [`ShapingMeasurer`] with the shared
/// measurement cache, mirroring `FontdueLineWrapContext`.
pub struct ShapingLineWrapContext {
    measurer: ShapingMeasurer,
    cache: RefCell<TextMeasureCache>,
    doc_grid_char_spacing_px: Option<f64>,
}

impl ShapingLineWrapContext {
    pub fn new(measurer: ShapingMeasurer, doc_grid_char_spacing_px: Option<f64>) -> Self {
        Self {
            measurer,
            cache: RefCell::new(TextMeasureCache::default()),
            doc_grid_char_spacing_px,
        }
    }

    pub fn measurer(&self) -> &ShapingMeasurer {
        &self.measurer
    }
}

impl LineWrapContext for ShapingLineWrapContext {
    type Error = Box<dyn Error>;

    fn face_line_boxes(&self) -> Rc<FaceLineBoxes> {
        self.measurer.face_line_boxes()
    }

    fn measure_arabic_clusters(&self, text: &str, font: &str) -> Option<Vec<(usize, f64)>> {
        self.measurer.measure_arabic_clusters(text, font)
    }

    fn resolve_run_style(
        &self,
        properties: Option<&RunProperties>,
    ) -> Result<Rc<ResolvedRunStyle>, Self::Error> {
        Ok(resolve_run_style_for_wrap(
            properties,
            self.doc_grid_char_spacing_px,
        ))
    }

    fn measure_text(&self, text: &str, font_descriptor: &str) -> Result<f64, Self::Error> {
        let mut cache = self.cache.borrow_mut();
        cache.measure_with(&self.measurer, text, font_descriptor)
    }

    #[inline]
    fn measure_text_with_hash(
        &self,
        text: &str,
        font_descriptor: &str,
        font_descriptor_hash: u64,
    ) -> Result<f64, Self::Error> {
        let mut cache = self.cache.borrow_mut();
        cache.measure_with_hash(&self.measurer, text, font_descriptor, font_descriptor_hash)
    }

    fn measure_upright_vertical_advance(
        &self,
        text: &str,
        font_descriptor: &str,
    ) -> Result<Option<f64>, Self::Error> {
        Ok(self
            .measurer
            .measure_upright_vertical_advance(text, font_descriptor))
    }

    fn measure_line_box_height(&self, font_descriptor: &str) -> Result<Option<f64>, Self::Error> {
        Ok(self.measurer.measure_line_box_height(font_descriptor))
    }

    fn measure_font_vertical_metrics(
        &self,
        font_descriptor: &str,
    ) -> Result<Option<(f64, f64)>, Self::Error> {
        Ok(self.measurer.measure_font_vertical_metrics(font_descriptor))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn bundled_font_path(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fonts/Noto_Sans_JP/static")
            .join(name)
    }

    fn measurer(options: ShapingOptions) -> ShapingMeasurer {
        let mut measurer = ShapingMeasurer::with_options(12.0, options);
        measurer
            .register_font_path(
                "Noto Sans JP",
                400,
                RegisteredFontStyle::Normal,
                bundled_font_path("NotoSansJP-Regular.ttf"),
            )
            .expect("register bundled Noto Sans JP");
        measurer
    }

    #[test]
    fn reused_measurer_reselects_fonts_when_switching_windows_and_mac() {
        use crate::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        let regular = bundled_font_path("NotoSansJP-Regular.ttf");
        let bold = bundled_font_path("NotoSansJP-Bold.ttf");
        let create = |paths: &[&std::path::Path]| {
            let mut measurer = ShapingMeasurer::new(12.0);
            for path in paths {
                measurer
                    .register_font_path("Priority Probe", 400, RegisteredFontStyle::Normal, path)
                    .unwrap();
            }
            measurer
        };
        for order in [
            [regular.as_path(), bold.as_path()],
            [bold.as_path(), regular.as_path()],
        ] {
            let shared = create(&order);
            for platform in [
                WordLayoutPlatform::Windows,
                WordLayoutPlatform::Mac,
                WordLayoutPlatform::Windows,
                WordLayoutPlatform::Mac,
            ] {
                set_word_layout_platform(platform);
                let fresh = create(&order);
                for descriptor in ["12pt 'Priority Probe'", "12pt 'PRIORITY PROBE'"] {
                    let expected = fresh.measure_text("MiAgBCAV", descriptor).unwrap();
                    let actual = shared.measure_text("MiAgBCAV", descriptor).unwrap();
                    assert!((actual-expected).abs()<1e-9,"{platform:?}/{descriptor}: prior-platform stack leaked: {actual} vs {expected}");
                }
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn windows_primary_registered_face_matches_painter_and_mac_keeps_first() {
        use crate::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        let regular = bundled_font_path("NotoSansJP-Regular.ttf");
        let bold = bundled_font_path("NotoSansJP-Bold.ttf");
        let create = |paths: &[&std::path::Path]| {
            let mut measurer = ShapingMeasurer::new(12.0);
            for path in paths {
                measurer
                    .register_font_path("Priority Probe", 400, RegisteredFontStyle::Normal, path)
                    .unwrap();
            }
            measurer
        };
        for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
            set_word_layout_platform(platform);
            for paths in [
                [regular.as_path(), bold.as_path()],
                [bold.as_path(), regular.as_path()],
            ] {
                let combined = create(&paths);
                let first = create(&[paths[0]]);
                let last = create(&[paths[1]]);
                for descriptor in ["12pt 'Priority Probe'", "12pt 'PRIORITY PROBE'"] {
                    let first_width = first.measure_text("MiAgBCAV", descriptor).unwrap();
                    let last_width = last.measure_text("MiAgBCAV", descriptor).unwrap();
                    assert!((first_width - last_width).abs() > 1e-6);
                    let expected = if platform == WordLayoutPlatform::Windows {
                        last_width
                    } else {
                        first_width
                    };
                    assert!((combined.measure_text("MiAgBCAV", descriptor).unwrap() - expected).abs() < 1e-9,
                        "{platform:?}: same-style aliases must preserve the platform's registration priority");
                }
            }
        }
        set_word_layout_platform(previous);
    }

    #[test]
    fn native_shape_plan_reuses_face_script_and_features_across_text_and_sizes() {
        let measurer = measurer(ShapingOptions::CHROMIUM_PARITY);
        SHAPE_PLAN_BUILDS.with(|count| count.set(0));
        for descriptor in ["10.50pt 'Noto Sans JP'", "16.00pt 'Noto Sans JP'"] {
            for text in ["あ", "あい", "あいう", "かきくけこ", "さしすせそ"] {
                assert!(measurer.measure_text(text, descriptor).unwrap() > 0.0);
            }
        }
        assert_eq!(
            SHAPE_PLAN_BUILDS.with(|count| count.get()),
            1,
            "only one plan is needed for the same face/script/direction/features"
        );
    }

    #[test]
    fn windows_captured_faces_use_requested_size_only_for_the_selected_face() {
        use crate::line_metrics::{
            set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
        };
        let previous = word_layout_platform();
        set_word_layout_platform(WordLayoutPlatform::Windows);
        let mut measurer = measurer(ShapingOptions::CHROMIUM_PARITY);
        let normal12 = measurer.measure_text("AV", "12pt 'Noto Sans JP'").unwrap();
        let fallback14 = measurer.measure_text("AV", "14pt Aptos").unwrap();
        assert!((fallback14 / normal12 - 18.66 / 16.0).abs() < 1e-12);
        for family in ["Aptos", "Aptos Display", "Arial", "Cambria", "Calibri"] {
            measurer
                .register_font_path(
                    family,
                    400,
                    RegisteredFontStyle::Normal,
                    bundled_font_path("NotoSansJP-Regular.ttf"),
                )
                .unwrap();
            let exact14 = measurer
                .measure_text("AV", &format!("14pt '{family}'"))
                .unwrap();
            assert!((exact14 / normal12 - 14.0 / 12.0).abs() < 1e-12);
            let exact11 = measurer
                .measure_text("AV", &format!("11pt '{family}'"))
                .unwrap();
            assert!((exact11 / normal12 - 11.0 / 12.0).abs() < 1e-12);
        }
        let normal14 = measurer.measure_text("AV", "14pt 'Noto Sans JP'").unwrap();
        assert!((normal14 - fallback14).abs() < 1e-12);
        for family in ["aptos", "APTOS DISPLAY", "ARIAL", "cambria", "CALIBRI"] {
            let mut registered =
                ShapingMeasurer::with_options(12.0, ShapingOptions::CHROMIUM_PARITY);
            registered
                .register_font_path(
                    family,
                    400,
                    RegisteredFontStyle::Normal,
                    bundled_font_path("NotoSansJP-Regular.ttf"),
                )
                .unwrap();
            let exact14 = registered
                .measure_text("AV", &format!("14pt '{family}'"))
                .unwrap();
            assert!((exact14 / normal12 - 14.0 / 12.0).abs() < 1e-12);
        }
        // Times New Roman and Courier New: 8pt is 10.6667px and 14pt is
        // 18.6667px, neither truncated to two decimals.
        for family in ["Times New Roman", "Courier New"] {
            measurer
                .register_font_path(
                    family,
                    400,
                    RegisteredFontStyle::Normal,
                    bundled_font_path("NotoSansJP-Regular.ttf"),
                )
                .unwrap();
            for size in [8.0, 14.0] {
                let exact = measurer
                    .measure_text("AV", &format!("{size}pt '{family}'"))
                    .unwrap();
                assert!(
                    (exact / normal12 - size / 12.0).abs() < 1e-12,
                    "{family} {size}"
                );
            }
        }
        set_word_layout_platform(WordLayoutPlatform::Mac);
        for family in ["Aptos", "Aptos Display", "Arial", "Noto Sans JP"] {
            let mac14 = measurer
                .measure_text("AV", &format!("14pt '{family}'"))
                .unwrap();
            assert!((mac14 / normal12 - 14.0 / 12.0).abs() < 1e-12);
        }
        set_word_layout_platform(previous);
    }

    #[test]
    #[ignore = "requires macOS Arial and Geeza Pro system fonts"]
    fn arabic_shaping_exposes_font_specific_ligature_boundaries() {
        let mut measurer = ShapingMeasurer::with_options(12.0, ShapingOptions::CHROMIUM_PARITY);
        for (family, path) in [
            ("Arial", "/System/Library/Fonts/Supplemental/Arial.ttf"),
            ("Geeza Pro", "/System/Library/Fonts/GeezaPro.ttc"),
        ] {
            measurer
                .register_font_path(family, 400, RegisteredFontStyle::Normal, path)
                .unwrap();
        }
        for (family, text, starts) in [
            ("Arial", "لَا", &[0][..]),
            ("Arial", "الله", &[0]),
            ("Geeza Pro", "الله", &[0, 2]),
            ("Geeza Pro", "سلام", &[0, 2, 6]),
        ] {
            let descriptor = format!("10.50pt '{family}'");
            let clusters = measurer.measure_arabic_clusters(text, &descriptor).unwrap();
            assert_eq!(
                clusters.iter().map(|(start, _)| *start).collect::<Vec<_>>(),
                starts,
                "{family} {text}"
            );
            let width = clusters.iter().map(|(_, width)| width).sum::<f64>();
            assert!((width - measurer.measure_text(text, &descriptor).unwrap()).abs() < 1e-9);
        }
    }

    const DESC: &str = "10.50pt 'Noto Sans JP'";
    const EM: f64 = 14.0; // 10.5pt -> 14px

    #[test]
    fn closing_then_opening_punctuation_collapses_by_half_em_only_once() {
        let measurer = measurer(ShapingOptions::CHROMIUM_PARITY);

        // Both trim rules fire at this boundary, but the collapse stays 0.5em.
        let width = measurer.measure_text("」「", DESC).expect("measure");

        assert!((width - 1.5 * EM).abs() < 1e-6, "got {width}");
    }

    #[test]
    fn opening_punctuation_collapses_after_any_fullwidth_punctuation() {
        let measurer = measurer(ShapingOptions::CHROMIUM_PARITY);

        for pair in ["、「", "。（", "：【", "・〈", "\u{3000}『"] {
            let width = measurer.measure_text(pair, DESC).expect("measure");
            assert!((width - 1.5 * EM).abs() < 1e-6, "{pair}: got {width}");
        }
    }

    #[test]
    fn closing_punctuation_collapses_before_any_fullwidth_punctuation() {
        let measurer = measurer(ShapingOptions::CHROMIUM_PARITY);

        for pair in ["」、", "。・", "）：", "］\u{3000}", "、。"] {
            let width = measurer.measure_text(pair, DESC).expect("measure");
            assert!((width - 1.5 * EM).abs() < 1e-6, "{pair}: got {width}");
        }
    }

    #[test]
    fn punctuation_next_to_ideographs_and_excluded_marks_is_not_collapsed() {
        let measurer = measurer(ShapingOptions::CHROMIUM_PARITY);

        // `！？ー〜` are full-width but outside Chromium's trimming classes, and
        // an ideograph on either side never triggers a trim.
        for pair in ["あ、", "、あ", "日「", "！「", "、！", "ー「", "」〜"] {
            let width = measurer.measure_text(pair, DESC).expect("measure");
            assert!((width - 2.0 * EM).abs() < 1e-6, "{pair}: got {width}");
        }
    }

    #[test]
    fn trimming_is_applied_per_boundary_across_longer_runs() {
        let measurer = measurer(ShapingOptions::CHROMIUM_PARITY);

        // 「「「 has two collapsing boundaries.
        let width = measurer.measure_text("「「「", DESC).expect("measure");

        assert!((width - 2.0 * EM).abs() < 1e-6, "got {width}");
    }

    #[test]
    fn disabling_the_trim_option_restores_plain_shaping_widths() {
        let plain = measurer(ShapingOptions::PLAIN_OPENTYPE);

        let width = plain.measure_text("」「", DESC).expect("measure");

        assert!((width - 2.0 * EM).abs() < 1e-6, "got {width}");
    }

    #[test]
    fn kern_stays_enabled_for_latin_and_disabled_for_kana() {
        let parity = measurer(ShapingOptions::CHROMIUM_PARITY);
        let plain = measurer(ShapingOptions::PLAIN_OPENTYPE);

        // Latin keeps its kerning pairs, so `AV` is narrower than `A` + `V`.
        let av = parity.measure_text("AV", DESC).expect("measure");
        let a = parity.measure_text("A", DESC).expect("measure");
        let v = parity.measure_text("V", DESC).expect("measure");
        assert!(av < a + v - 1e-6, "AV={av} A+V={}", a + v);

        // `えて` carries a kana kern pair that Chromium does not apply.
        let parity_kana = parity.measure_text("えて", DESC).expect("measure");
        let plain_kana = plain.measure_text("えて", DESC).expect("measure");
        assert!((parity_kana - 2.0 * EM).abs() < 1e-6, "got {parity_kana}");
        assert!(plain_kana < parity_kana - 1e-6);
    }

    #[test]
    fn px_font_size_is_truncated_to_two_decimals_like_chromium() {
        let parity = measurer(ShapingOptions::CHROMIUM_PARITY);
        let plain = measurer(ShapingOptions::PLAIN_OPENTYPE);

        // 14pt is 18.6667px; Chromium shapes at 18.66px.
        let quantized = parity.measure_text("あ", "14.00pt 'Noto Sans JP'").unwrap();
        let exact = plain.measure_text("あ", "14.00pt 'Noto Sans JP'").unwrap();
        assert!((quantized - 18.66).abs() < 1e-6, "got {quantized}");
        assert!(exact > quantized);

        // Sizes whose px value terminates are unaffected.
        let terminating = parity.measure_text("あ", DESC).unwrap();
        assert!((terminating - EM).abs() < 1e-6, "got {terminating}");
    }

    #[test]
    fn select_face_walks_the_stack_and_falls_back_when_nothing_covers() {
        // First covering family in stack order wins, regardless of position.
        assert_eq!(select_face(&[3, 1, 2], 9, |index| index == 1), 1);
        assert_eq!(select_face(&[3, 1, 2], 9, |index| index != 3), 1);
        assert_eq!(select_face(&[3, 1, 2], 9, |_| true), 3);
        // Nothing in the stack covers the character.
        assert_eq!(select_face(&[3, 1, 2], 9, |_| false), 9);
        // Empty stack (no named family resolved) always uses the fallback.
        assert_eq!(select_face(&[], 9, |_| true), 9);
    }

    #[test]
    fn unregistered_family_names_are_skipped_like_chromium() {
        let measurer = measurer(ShapingOptions::CHROMIUM_PARITY);

        let with_missing_first = measurer
            .measure_text("Aあ", "10.50pt 'No Such Font', 'Noto Sans JP'")
            .expect("measure");
        let direct = measurer.measure_text("Aあ", DESC).expect("measure");

        assert!((with_missing_first - direct).abs() < 1e-9);
    }

    #[test]
    fn characters_no_registered_family_covers_are_recorded() {
        let measurer = measurer(ShapingOptions::CHROMIUM_PARITY);

        // Noto Sans JP carries no Hangul, so the browser would substitute a
        // system font here and the native width cannot match.
        measurer.measure_text("日本語한", DESC).expect("measure");

        assert_eq!(measurer.uncovered_characters(), vec!['한']);

        measurer.clear_uncovered_characters();
        measurer.measure_text("日本語", DESC).expect("measure");
        assert!(measurer.uncovered_characters().is_empty());
    }

    /// Cross-font fallback needs two faces with different coverage, so it uses a
    /// macOS system Arial. Ignored rather than skipped so it never passes
    /// silently on a machine without that file. Expected widths are the ones
    /// Chromium reported for the same two faces.
    #[test]
    #[ignore = "requires macOS /System/Library/Fonts/Supplemental/Arial.ttf"]
    fn per_character_fallback_matches_chromium_across_two_faces() {
        let arial = PathBuf::from("/System/Library/Fonts/Supplemental/Arial.ttf");
        let mut measurer = ShapingMeasurer::with_options(12.0, ShapingOptions::CHROMIUM_PARITY);
        measurer
            .register_font_path("TestLatin", 400, RegisteredFontStyle::Normal, &arial)
            .expect("register Arial");
        measurer
            .register_font_path(
                "TestJP",
                400,
                RegisteredFontStyle::Normal,
                bundled_font_path("NotoSansJP-Regular.ttf"),
            )
            .expect("register Noto");

        let latin_first = "10.50pt 'TestLatin', 'TestJP'";
        let jp_first = "10.50pt 'TestJP', 'TestLatin'";
        for (descriptor, text, expected) in [
            (latin_first, "A", 9.3379),    // covered by both, stack order wins
            (latin_first, "あ", 14.0),     // Arial has no kana, falls through
            (latin_first, "Aあ", 23.3379), // fallback resolves per character
            (latin_first, "ا", 2.8984),    // Arial covers Arabic, Noto does not
            (jp_first, "A", 8.5120),
            (jp_first, "Aあ", 22.5120),
        ] {
            let actual = measurer.measure_text(text, descriptor).expect("measure");
            assert!(
                (actual - expected).abs() < 0.01,
                "{text:?} @{descriptor}: expected {expected}, got {actual}"
            );
        }
    }

    /// A character no family in the descriptor has falls back to a
    /// registered face that has it, as Chromium reaches for a system font:
    /// Thai in a Japanese run measures as Noto Sans Thai's glyphs, not as
    /// `.notdef` boxes, and is not reported as uncovered.
    #[test]
    fn a_character_no_named_family_has_falls_back_to_any_registered_face() {
        let mut measurer = measurer(ShapingOptions::CHROMIUM_PARITY);
        measurer
            .register_font_path(
                "Noto Sans Thai",
                400,
                RegisteredFontStyle::Normal,
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../fonts/Noto_Sans_Thai/NotoSansThai-VariableFont_wdth,wght.ttf"),
            )
            .expect("register Noto Sans Thai");
        let japanese = "10.50pt 'Noto Sans JP'";
        let latin = measurer.measure_text("Total ", japanese).expect("measure");
        let thai = measurer
            .measure_text("บาท", "10.50pt 'Noto Sans Thai'")
            .expect("measure");
        let mixed = measurer
            .measure_text("Total บาท", japanese)
            .expect("measure");
        assert!(
            (mixed - (latin + thai)).abs() < 0.01,
            "{mixed} vs {latin} + {thai}"
        );
        assert!(measurer.uncovered_characters().is_empty());
        // A character no registered face has is still reported.
        measurer.measure_text("한", japanese).expect("measure");
        assert_eq!(measurer.uncovered_characters(), ['한']);
    }

    #[test]
    fn a_character_the_requested_face_lacks_takes_the_line_box_of_the_face_drawing_it() {
        use crate::line_metrics::{
            set_word_layout_platform, word_font_vertical_metrics_px, WordLayoutPlatform,
        };
        set_word_layout_platform(WordLayoutPlatform::Mac);
        // This face has no glyph but `x`.
        let mut with_requested = measurer(ShapingOptions::CHROMIUM_PARITY);
        with_requested
            .register_font_path(
                "MS Mincho",
                400,
                RegisteredFontStyle::Normal,
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/math-font.ttf"),
            )
            .expect("register the requested face");
        let requested = "10.50pt 'MS Mincho', serif";
        let boxes = ["\u{326e}", "x", "\u{10ffff}"]
            .map(|text| with_requested.substitute_line_box(text, requested));
        let unregistered =
            measurer(ShapingOptions::CHROMIUM_PARITY).substitute_line_box("\u{326e}", requested);
        let drawing = word_font_vertical_metrics_px("10.50pt 'Noto Sans JP'");
        set_word_layout_platform(WordLayoutPlatform::Windows);
        assert!(drawing.is_some());
        assert_eq!(boxes, [drawing, None, None]);
        assert_eq!(unregistered, None, "a stand-in for the whole text");
    }

    #[test]
    fn measuring_without_registered_fonts_yields_zero() {
        let measurer = ShapingMeasurer::new(12.0);

        assert_eq!(measurer.measure_text("あ", DESC).expect("measure"), 0.0);
    }
}

#[cfg(test)]
mod shape_plan_tests;
