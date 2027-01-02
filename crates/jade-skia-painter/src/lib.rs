//! Skia backend for [`jade_painter::Painter`].
//!
//! This is the first backend that actually rasterises. `RecordingPainter`
//! proves the drawing code *runs* without a browser; this proves the trait
//! carries enough information to produce pixels.
//!
//! Skia is the engine Chromium's own canvas is built on, so the mapping is
//! close to one-to-one. The places it is not are the interesting ones, and each
//! is handled explicitly below:
//!
//! - **State stack.** `Canvas2D.save()` saves styles, font, and line width
//!   alongside the matrix and clip; `SkCanvas::save` saves only the matrix and
//!   clip. This backend therefore keeps its own style stack in step with
//!   Skia's.
//! - **Current path.** Canvas has one implicit path that `fill`/`stroke`/`clip`
//!   consume; Skia takes an explicit `Path`, so one is accumulated here.
//! - **Rotation units.** Canvas rotates in radians, `SkCanvas::rotate` in
//!   degrees.
//!
//! The crate lives outside the workspace: it pulls Skia's prebuilt C++
//! binaries, which should not land in everyone's `cargo test --all` builds.

use jade_painter::{FontProgram, OutlineText, Painter, TextMetrics, TextStrokeJoin};
use lopdf::dictionary;
use skia_safe::QuickReject;
use skia_safe::RoundOut;
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;
mod clipped_pdf_text;
#[cfg(target_os = "macos")]
mod color_emoji;
mod contextual_text;
mod pdf_text;
#[cfg(target_os = "windows")]
mod windows_pdf_metrics;
#[cfg(target_os = "windows")]
mod windows_typefaces;
pub use skia_safe::Typeface;

/// A link in the painter's logical CSS-pixel page coordinate space.
/// A font file's bytes and its face index in the file.
type FontData = Rc<(Vec<u8>, u32)>;

pub struct PdfLink {
    pub page_index: usize,
    pub rect: (f64, f64, f64, f64),
    pub target: PdfLinkTarget,
    pub tooltip: Option<String>,
}

pub enum PdfLinkTarget {
    Uri(String),
    Page { page_index: usize, x: f64, y: f64 },
}

/// A node of a tagged PDF's structure tree (ISO 32000 §14.7): its standard
/// structure type (`Document`, `P`, `H1`, `Table`, `TR`, `TD`, `Figure`),
/// the node id the drawing was marked with ([`jade_painter::Painter::set_structure_node`]),
/// a figure's alternative text, and the nodes inside it in reading order.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfTag {
    pub kind: String,
    pub node_id: i32,
    pub alt: Option<String>,
    pub children: Vec<PdfTag>,
}

/// What makes an exported PDF tagged: its structure, title and language.
/// The headings among the structure become the PDF's bookmarks.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfTagging {
    pub root: PdfTag,
    pub title: Option<String>,
    pub language: Option<String>,
}

fn structure_node(tag: &PdfTag) -> skia_safe::pdf::StructureElementNode {
    let mut node = skia_safe::pdf::StructureElementNode::new(&tag.kind);
    node.set_node_id(tag.node_id);
    if let Some(alt) = &tag.alt {
        node.set_alt(alt);
    }
    for child in &tag.children {
        node.append_child(structure_node(child));
    }
    node
}

use skia_safe::{
    path::AddPathMode, surfaces, Canvas, Color, Color4f, Font, FontMgr, Matrix, Paint, Path,
    Picture, PictureRecorder, Point, Rect, Surface,
};
use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::ops::Range;
use std::rc::{Rc, Weak};

/// Style state that `Canvas2D.save()` preserves but `SkCanvas::save` does not.
#[derive(Clone)]
struct StyleState {
    fill: Color4f,
    stroke: Color4f,
    line_width: f32,
    /// Multiplies the alpha of every paint. Canvas keeps this in the saved
    /// state, and `StyleState` is what `save`/`restore` stack here, so it is
    /// restored with the rest.
    global_alpha: f32,
    pdf_rect_clip: Option<Rect>,
    dash: Vec<f32>,
    font_size_px: f32,
    font_index: usize,
    /// The descriptor asked for italic, or bold, and the face picked for it is
    /// not: drawn slanted, or emboldened, as browsers and Word synthesise the
    /// style a family does not have.
    synthetic_italic: bool,
    synthetic_bold: bool,
    /// The faces of the descriptor's later families, in order: where a
    /// character the first family's face lacks is looked for next — the
    /// East Asian face after the Latin one, as a browser walks the list.
    font_fallbacks: Rc<[ResolvedFont]>,
    /// The weight and style the descriptor asked for, which a face found
    /// only by covering a character is chosen and synthesised to.
    requested_weight: i32,
    requested_italic: bool,
    font_descriptor: Rc<str>,
    cambria_regular: bool,
    /// Canvas's shadow, which Word's shadow, emboss and imprint character
    /// effects are drawn with. Transparent means no shadow, as on a canvas.
    shadow_color: Color4f,
    shadow_blur: f32,
    shadow_offset: (f32, f32),
    blur_filter: f32,
    stroke_text_paths: bool,
    decorative_text: bool,
    decorative_text_path: bool,
    // The f32 canvas matrix loses a one-unit DrawingML rotation near 90°.
    print_rotation_deg: f64,
    /// What the `y` given to `fill_text` means, as canvas's `textBaseline`.
    /// Skia always draws from the alphabetic baseline, so this decides how far
    /// the `y` has to be moved before the glyphs land where the caller meant.
    text_baseline: TextBaseline,
}

/// The canvas text baselines the renderer sets.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum TextBaseline {
    #[default]
    Alphabetic,
    Top,
    Hanging,
    Middle,
    Ideographic,
    Bottom,
}

impl TextBaseline {
    fn parse(value: &str) -> Self {
        match value {
            "top" => Self::Top,
            "hanging" => Self::Hanging,
            "middle" => Self::Middle,
            "ideographic" => Self::Ideographic,
            "bottom" => Self::Bottom,
            _ => Self::Alphabetic,
        }
    }

    /// How far below the given `y` the alphabetic baseline sits, for a font
    /// whose metrics these are. Skia reports the ascent as a negative offset.
    fn baseline_offset(self, metrics: &skia_safe::FontMetrics) -> f32 {
        match self {
            Self::Alphabetic | Self::Ideographic => 0.0,
            Self::Top => -metrics.ascent,
            // Canvas puts `hanging` at about 80% of the ascent, which is where
            // Chromium puts it when a face carries no baseline table.
            Self::Hanging => -metrics.ascent * 0.8,
            Self::Middle => (-metrics.ascent - metrics.descent) / 2.0,
            Self::Bottom => -metrics.descent,
        }
    }
}

impl Default for StyleState {
    fn default() -> Self {
        Self {
            fill: Color4f::new(0.0, 0.0, 0.0, 1.0),
            stroke: Color4f::new(0.0, 0.0, 0.0, 1.0),
            line_width: 1.0,
            global_alpha: 1.0,
            pdf_rect_clip: None,
            dash: Vec::new(),
            font_size_px: 16.0,
            font_index: 0,
            synthetic_italic: false,
            synthetic_bold: false,
            font_fallbacks: Rc::from(Vec::new()),
            requested_weight: 400,
            requested_italic: false,
            font_descriptor: Rc::from("16px sans-serif"),
            cambria_regular: false,
            shadow_color: Color4f::new(0.0, 0.0, 0.0, 0.0),
            shadow_blur: 0.0,
            shadow_offset: (0.0, 0.0),
            blur_filter: 0.0,
            stroke_text_paths: false,
            decorative_text: false,
            decorative_text_path: false,
            print_rotation_deg: 0.0,
            text_baseline: TextBaseline::Alphabetic,
        }
    }
}

struct RegisteredTypeface {
    family: String,
    weight: u16,
    italic: bool,
    typeface: Typeface,
    document_font: bool,
}

// Word's Windows PDF export assigns Unicode equivalents to these
// Wingdings characters. Keep the original glyph IDs, advances and typeface.
// For the rest of the symbol cmap Word retains the private-use code.
fn wingdings_pdf_text(text: &str, font: &Font) -> Option<&'static str> {
    let symbol = match text {
        "\u{f04a}" => "☺",
        "\u{f06c}" => "⚫",
        "\u{f06e}" => "◼",
        "\u{f071}" => "❑",
        "\u{f073}" => "⬧",
        "\u{f074}" => "⧫",
        "\u{f075}" => "◆",
        "\u{f076}" => "❖",
        "\u{f0a7}" => "▪",
        "\u{f0d8}" => "➢",
        "\u{f0e0}" => "→",
        "\u{f0e8}" => "➔",
        "\u{f0fc}" => "✓",
        _ => return None,
    };
    font.typeface()
        .family_name()
        .eq_ignore_ascii_case("Wingdings")
        .then_some(symbol)
}

// Windows Word exports one Unicode spelling per physical glyph.
// Keep the map scoped to one PDF, even when two documents use the
// same typeface. Glyph IDs, advances and the source text stay intact.
#[derive(Default)]
struct PdfSpellings {
    alternates: HashMap<(u32, u16), &'static str>,
    latin: HashMap<(u32, u16), char>,
}
type PdfGlyphs = Rc<RefCell<PdfSpellings>>;

enum PdfInkClip {
    Outside,
    Sliver(Path),
}

struct TextSegment<'a> {
    font: Font,
    text: &'a str,
    glyph: Option<ClusterGlyph>,
}

#[derive(Clone, Copy)]
enum ClusterGlyph {
    #[cfg_attr(
        not(target_os = "macos"),
        expect(dead_code, reason = "only macOS constructs color glyphs")
    )]
    Color(ColorGlyph),
    Variation(u16),
}

impl ClusterGlyph {
    fn id(self) -> u16 {
        match self {
            Self::Color(glyph) => glyph.id,
            Self::Variation(id) => id,
        }
    }

    fn advance(self, font: &Font, paint: &Paint) -> f32 {
        match self {
            Self::Color(glyph) => glyph.advance,
            Self::Variation(id) => font.measure_text(&[id][..], Some(paint)).0,
        }
    }
}

fn is_ideographic_variation_selector(ch: char) -> bool {
    matches!(ch, '\u{e0100}'..='\u{e01ef}')
}

#[derive(Clone, Copy)]
struct ColorGlyph {
    id: u16,
    advance: f32,
    baseline_shift: f32,
    text_size: f32,
}

/// How far a synthesised italic leans: Chromium's and Skia's fake-italic skew.
const SYNTHETIC_ITALIC_SKEW: f32 = -0.25;

/// Runs `f` against a process-wide `FontMgr`.
///
/// Building one is not cheap the way a constructor usually is: on macOS
/// `SkFontMgr_New_CoreText` calls `CTFontManagerCopyAvailableFontFamilyNames`,
/// which enumerates every installed family over XPC and sorts it with
/// locale-aware string comparison. Creating one per registered face put 76% of
/// a repaint inside CoreText, found by sampling rather than by reading the code
/// — nothing at the call site suggests `FontMgr::new()` talks to another
/// process.
///
/// Thread-local rather than a global because `FontMgr` is reference-counted and
/// not `Send`.
fn with_font_mgr<R>(f: impl FnOnce(&FontMgr) -> R) -> R {
    thread_local! {
        static FONT_MGR: FontMgr = FontMgr::new();
    }
    FONT_MGR.with(|mgr| f(mgr))
}

/// Paints onto an in-memory Skia raster surface.
///
/// Cloning is cheap and every clone paints onto the *same* surface, including
/// the shared style stack and path. That is required rather than convenient:
/// `CanvasRenderHost::painter` hands the renderer a painter by value, many
/// times per page, so a backend whose painter cannot be handed out repeatedly
/// cannot be a host's painter at all. Copying the surface per call would also
/// be wrong, not just slow — each call would paint onto its own pixels.
#[derive(Clone)]
pub struct SkiaPainter {
    shared: Rc<SharedSurface>,
    #[cfg(target_os = "windows")]
    positioned_glyph_batch: bool,
}

/// A consumer's retained packed, premultiplied BGRA raster.
#[derive(Default)]
pub struct RasterBuffer {
    pixels: Vec<u8>,
    size: (i32, i32),
    source: Option<(Weak<SharedSurface>, u32)>,
}

impl RasterBuffer {
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub fn size(&self) -> (i32, i32) {
        self.size
    }
}

/// The bytes refreshed in a retained raster buffer.
#[derive(Debug, PartialEq, Eq)]
pub enum RasterUpdate {
    Unchanged,
    /// A half-open interval of complete device-pixel rows.
    Rows(Range<usize>),
    Full,
}

#[derive(Clone, Copy)]
struct RasterBand {
    before: u32,
    after: u32,
    top: usize,
    bottom: usize,
}

/// Observes a redraw between installing and restoring its outer Skia clip.
pub struct RasterBandCapture {
    painter: SkiaPainter,
    before: u32,
    top: usize,
    bottom: usize,
    save_count: Option<usize>,
    after: Option<u32>,
}

impl RasterBandCapture {
    /// Whether the capture is still observing the clipped paint.
    #[cfg(target_os = "windows")]
    #[inline]
    pub fn is_active(&self) -> bool {
        self.save_count.is_some()
    }

    /// Measure after the outer restore so its completed drawing is included.
    pub fn end(&mut self) {
        let Some(save_count) = self.save_count.take() else {
            return;
        };
        let mut target = self.painter.shared.surface.borrow_mut();
        let PaintSurface::Raster(surface) = &mut *target else {
            return;
        };
        if surface.canvas().save_count().checked_add(1) == Some(save_count) {
            self.after = Some(surface.generation_id());
        }
    }

    /// Publish only after the renderer has accepted the clipped paint.
    pub fn publish(self) {
        if let Some(after) = self.after.filter(|&after| after != self.before) {
            self.painter.shared.raster_band.set(Some(RasterBand {
                before: self.before,
                after,
                top: self.top,
                bottom: self.bottom,
            }));
        }
    }
}

/// The state every clone of a [`SkiaPainter`] shares.
struct SharedSurface {
    surface: RefCell<PaintSurface>,
    raster_band: Cell<Option<RasterBand>>,
    style: RefCell<StyleState>,
    stack: RefCell<Vec<StyleState>>,
    path: RefCell<Path>,
    /// Interior mutability so faces can be registered through a clone; the
    /// renderer only ever reads them.
    fonts: RefCell<Vec<RegisteredTypeface>>,
    font_choices: RefCell<HashMap<Rc<str>, FontChoice>>,
    outline_text_programs: RefCell<HashMap<u32, (FontProgram, bool)>>,
    pdf_glyphs: std::cell::OnceCell<PdfGlyphs>,
    images: RefCell<HashMap<String, skia_safe::Image>>,
    fill_text_calls: std::cell::Cell<u64>,
    effect_text: RefCell<Vec<pdf_text::RecordedText>>,
    clipped_pdf_text: RefCell<Vec<clipped_pdf_text::Run>>,
    preserve_clipped_pdf_text: std::cell::Cell<bool>,
    /// Whether colours are mapped onto a dark page as they are drawn. See
    /// [`SkiaPainter::set_dark_paper`].
    dark_paper: std::cell::Cell<bool>,
    text_output_dpi: std::cell::Cell<Option<f64>>,
    pdf_color_glyphs_at_text_size: std::cell::Cell<bool>,
}

enum PaintSurface {
    Raster(Surface),
    Recording {
        recorder: PictureRecorder,
        size: (f64, f64),
        picture: Option<Picture>,
        raster_scale: Option<f64>,
        pdf_size_points: Option<(f64, f64)>,
    },
}

fn copy_bgra_rows(
    surface: &mut Surface,
    stride: usize,
    rows: Range<usize>,
    pixels: &mut [u8],
) -> bool {
    let bytes = rows.start * stride..rows.end * stride;
    let output = &mut pixels[bytes.clone()];
    if let Some(source) = surface.peek_pixels() {
        if source.color_type() == skia_safe::ColorType::BGRA8888 && source.row_bytes() == stride {
            if let Some(input) = source.bytes().and_then(|input| input.get(bytes)) {
                output.copy_from_slice(input);
                return true;
            }
        }
    }
    let info = skia_safe::ImageInfo::new(
        (surface.width(), rows.len() as i32),
        skia_safe::ColorType::BGRA8888,
        skia_safe::AlphaType::Premul,
        None,
    );
    surface.read_pixels(&info, output, stride, (0, rows.start as i32))
}

/// Copies packed RGBA pixels with their red and blue channels exchanged.
#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
fn copy_rgba_as_bgra(bytes: &[u8]) -> Vec<u8> {
    use std::arch::aarch64::{vld1q_u8, vqtbl1q_u8, vst1q_u8};

    let mut output = Vec::with_capacity(bytes.len());
    let (blocks, tail) = bytes.as_chunks::<16>();
    let order = [2_u8, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15];
    // SAFETY: `order` contains 16 readable bytes.
    let shuffle = unsafe { vld1q_u8(order.as_ptr()) };
    for (source, target) in blocks
        .iter()
        .zip(output.spare_capacity_mut().chunks_exact_mut(16))
    {
        // SAFETY: Each input block and output slot span 16 bytes. The output is
        // unused capacity in a separate allocation, so the ranges cannot alias.
        unsafe {
            let rgba = vld1q_u8(source.as_ptr());
            vst1q_u8(target.as_mut_ptr().cast(), vqtbl1q_u8(rgba, shuffle));
        }
    }
    // SAFETY: The loop initialized every complete 16-byte output block.
    unsafe { output.set_len(blocks.len() * 16) };
    output.extend(
        tail.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[r, g, b, a]| [b, g, r, a]),
    );
    output
}

#[cfg(not(all(target_arch = "aarch64", target_feature = "neon")))]
fn copy_rgba_as_bgra(bytes: &[u8]) -> Vec<u8> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&bytes| {
            // Keep green and alpha, and exchange red and blue.
            let rgba = u32::from_le_bytes(bytes);
            ((rgba & 0xff00_ff00) | (rgba & 0x00ff_00ff).rotate_left(16)).to_le_bytes()
        })
        .collect::<Vec<_>>()
        .into_flattened()
}

impl SkiaPainter {
    /// Enable before drawing a new vector recording. Keep culled TrueType
    /// text with its actual physical font and rectangular clip in the PDF.
    /// Raster and ordinary/Mac vector recordings keep their existing policy.
    pub fn set_preserve_clipped_pdf_text(&self, enabled: bool) {
        self.shared.preserve_clipped_pdf_text.set(enabled);
        self.shared.style.borrow_mut().pdf_rect_clip = if enabled {
            match &*self.shared.surface.borrow() {
                PaintSurface::Recording { size, .. } => {
                    Some(Rect::from_xywh(0.0, 0.0, size.0 as f32, size.1 as f32))
                }
                _ => None,
            }
        } else {
            None
        };
    }

    /// Selects physical text sizing for an explicit print target.
    pub fn set_text_output_dpi(&self, dpi: Option<f64>) {
        self.shared
            .text_output_dpi
            .set(dpi.filter(|value| value.is_finite() && *value > 0.0));
    }

    /// Paints system colour glyphs at the text size in vector PDF.
    pub fn set_pdf_color_glyphs_at_text_size(&self, enabled: bool) {
        self.shared.pdf_color_glyphs_at_text_size.set(enabled);
    }

    /// The font on the current surface, including painter changes and the
    /// descriptor restored by `save` / `restore`.
    pub fn font_descriptor(&self) -> Rc<str> {
        self.shared.style.borrow().font_descriptor.clone()
    }

    /// Creates a `width` x `height` surface filled with opaque white.
    pub fn new(width: i32, height: i32) -> Option<Self> {
        let mut surface = surfaces::raster_n32_premul((width, height))?;
        surface.canvas().clear(Color::WHITE);
        Some(Self::with_surface(PaintSurface::Raster(surface)))
    }

    /// Creates a surface for a `width` x `height` CSS-pixel page with `scale`
    /// device pixels per CSS pixel, filled with opaque white.
    ///
    /// Drawing stays in CSS pixels: the scale is the canvas's base transform,
    /// below anything the renderer saves and restores, so a Retina screen gets
    /// glyphs rasterised at its own density rather than a 1x page stretched
    /// to fit — which is what makes text look soft.
    pub fn new_scaled(width: f64, height: f64, scale: f64) -> Option<Self> {
        if !width.is_finite() || !height.is_finite() || !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        let mut surface = surfaces::raster_n32_premul((
            (width * scale).ceil() as i32,
            (height * scale).ceil() as i32,
        ))?;
        let canvas = surface.canvas();
        canvas.clear(Color::WHITE);
        canvas.scale((scale as f32, scale as f32));
        Some(Self::with_surface(PaintSurface::Raster(surface)))
    }

    /// Shows the page dark for reading on screen, or as the document has it.
    ///
    /// Every colour drawn from then on goes through
    /// [`jade_painter::paper::to_dark_paper`], and clearing paints the dark
    /// paper rather than white; images are drawn as they are. The surface is
    /// cleared to the new paper, so the caller repaints after changing it. A
    /// surface for print or export is never switched, which is what keeps the
    /// author's colours there.
    pub fn set_dark_paper(&self, on: bool) {
        if self.shared.dark_paper.replace(on) == on {
            return;
        }
        let paper = self.paper();
        self.with_canvas(|canvas| {
            canvas.clear(paper.to_color());
        });
    }

    /// The colour a cleared page shows.
    fn paper(&self) -> Color4f {
        if self.shared.dark_paper.get() {
            let [r, g, b] = jade_painter::paper::dark_paper();
            Color4f::new(r, g, b, 1.0)
        } else {
            Color4f::new(1.0, 1.0, 1.0, 1.0)
        }
    }

    /// `color` as it is drawn on this page.
    fn on_paper(&self, color: Color4f) -> Color4f {
        if !self.shared.dark_paper.get() {
            return color;
        }
        let [r, g, b] = jade_painter::paper::to_dark_paper([color.r, color.g, color.b]);
        Color4f::new(r, g, b, color.a)
    }

    /// Records the same drawing commands without allocating page pixels.
    /// Recorded pages can be sealed into a vector PDF with [`Self::encode_pdf`].
    pub fn new_recording(width: f64, height: f64) -> Option<Self> {
        Self::recording(width, height, None)
    }

    /// Records the live raster painter's commands for an appearance-preserving
    /// PDF page. Text stays searchable through an original-Unicode text layer.
    pub fn new_editor_recording(width: f64, height: f64, scale: f64) -> Option<Self> {
        if !scale.is_finite() || !(0.5..=4.0).contains(&scale) {
            return None;
        }
        Self::recording(width, height, Some(scale))
    }

    fn recording(width: f64, height: f64, raster_scale: Option<f64>) -> Option<Self> {
        if !width.is_finite()
            || !height.is_finite()
            || width < 1.0
            || height < 1.0
            || width > f32::MAX as f64
            || height > f32::MAX as f64
        {
            return None;
        }
        let mut recorder = PictureRecorder::new();
        let scale = raster_scale.unwrap_or(1.0);
        let canvas = recorder.begin_recording(
            Rect::from_xywh(
                0.0,
                0.0,
                (width * scale).ceil() as f32,
                (height * scale).ceil() as f32,
            ),
            None,
        );
        canvas.clear(Color::WHITE);
        canvas.scale((scale as f32, scale as f32));
        Some(Self::with_surface(PaintSurface::Recording {
            recorder,
            size: (width, height),
            picture: None,
            raster_scale,
            pdf_size_points: None,
        }))
    }

    fn with_surface(surface: PaintSurface) -> Self {
        Self {
            #[cfg(target_os = "windows")]
            positioned_glyph_batch: false,
            shared: Rc::new(SharedSurface {
                surface: RefCell::new(surface),
                raster_band: Cell::new(None),
                style: RefCell::new(StyleState::default()),
                stack: RefCell::new(Vec::new()),
                path: RefCell::new(Path::new()),
                fonts: RefCell::new(Vec::new()),
                font_choices: RefCell::new(HashMap::new()),
                outline_text_programs: RefCell::new(HashMap::new()),
                pdf_glyphs: std::cell::OnceCell::new(),
                images: RefCell::new(HashMap::new()),
                fill_text_calls: std::cell::Cell::new(0),
                effect_text: RefCell::new(Vec::new()),
                clipped_pdf_text: RefCell::new(Vec::new()),
                preserve_clipped_pdf_text: std::cell::Cell::new(false),
                dark_paper: std::cell::Cell::new(false),
                text_output_dpi: std::cell::Cell::new(None),
                pdf_color_glyphs_at_text_size: std::cell::Cell::new(false),
            }),
        }
    }

    #[cfg(target_os = "windows")]
    pub fn with_positioned_glyph_batch(mut self, enabled: bool) -> Self {
        self.positioned_glyph_batch = enabled;
        self
    }

    /// The recording's logical page dimensions in PDF points.
    pub fn recording_size_points(&self) -> Option<(f64, f64)> {
        match &*self.shared.surface.borrow() {
            PaintSurface::Recording { size, .. } => Some((size.0 * 0.75, size.1 * 0.75)),
            _ => None,
        }
    }

    /// Override PDF paper bounds while retaining the recorded drawing's scale
    /// and top origin. None preserves the logical CSS-pixel page geometry.
    pub fn set_pdf_page_size_points(&self, size: Option<(f64, f64)>) -> Result<(), String> {
        if size.is_some_and(|(width, height)| {
            [width, height]
                .iter()
                .any(|v| !v.is_finite() || *v <= 0.0 || !(*v as f32).is_finite())
        }) {
            return Err("invalid PDF paper dimensions".into());
        }
        let mut surface = self.shared.surface.borrow_mut();
        let PaintSurface::Recording {
            pdf_size_points, ..
        } = &mut *surface
        else {
            return Err("PDF paper dimensions require a recording page".into());
        };
        *pdf_size_points = size;
        Ok(())
    }

    /// Seals recording pages into a PDF, preserving CSS-pixel page geometry.
    /// The pages must no longer be painted after this call. Text, fonts, paths,
    /// clips, and embedded images are replayed by Skia's PDF backend.
    pub fn encode_pdf(pages: &[Self]) -> Result<Vec<u8>, String> {
        Self::encode_pdf_with_links(pages, &[])
    }

    /// Adds link annotations without changing the recorded page drawing.
    pub fn encode_pdf_with_links(pages: &[Self], links: &[PdfLink]) -> Result<Vec<u8>, String> {
        Self::encode_pdf_with(pages, links, None)
    }

    /// A tagged PDF (PDF/UA's structure): the vector pages' drawing marked
    /// with the nodes of `tagging`'s structure tree, the headings as
    /// bookmarks, and the document's title shown as the window's.
    pub fn encode_tagged_pdf(
        pages: &[Self],
        links: &[PdfLink],
        tagging: &PdfTagging,
    ) -> Result<Vec<u8>, String> {
        Self::encode_pdf_with(pages, links, Some(tagging))
    }

    fn encode_pdf_with(
        pages: &[Self],
        links: &[PdfLink],
        tagging: Option<&PdfTagging>,
    ) -> Result<Vec<u8>, String> {
        if pages.is_empty() {
            return Err("no PDF pages".to_string());
        }
        let mut bytes = Vec::new();
        let mut sizes = Vec::with_capacity(pages.len());
        let mut metadata = skia_safe::pdf::Metadata {
            creator: "Jade".into(),
            raster_dpi: Some(96.0),
            ..Default::default()
        };
        if let Some(tagging) = tagging {
            metadata.structure_element_tree_root = Some(structure_node(&tagging.root));
            metadata.outline = skia_safe::pdf::Outline::StructureElementHeaders;
            if let Some(title) = &tagging.title {
                metadata.title = title.clone();
            }
            if let Some(language) = &tagging.language {
                metadata.lang = language.clone();
            }
        }
        let mut document = skia_safe::pdf::new_document(&mut bytes, Some(&metadata));
        for painter in pages {
            let mut surface = painter.shared.surface.borrow_mut();
            let PaintSurface::Recording {
                recorder,
                size,
                picture,
                raster_scale,
                pdf_size_points,
            } = &mut *surface
            else {
                return Err("PDF export requires recording pages".to_string());
            };
            if picture.is_none() {
                *picture = recorder.finish_recording_as_picture(None);
            }
            let picture = picture
                .as_ref()
                .ok_or_else(|| "could not seal the PDF page".to_string())?;
            let paper = (*pdf_size_points).unwrap_or((size.0 * 0.75, size.1 * 0.75));
            sizes.push(paper);
            let mut page = document.begin_page((paper.0 as f32, paper.1 as f32), None);
            let canvas = page.canvas();
            if let Some(scale) = raster_scale {
                let mut sampled = surfaces::raster_n32_premul((
                    (size.0 * *scale).ceil() as i32,
                    (size.1 * *scale).ceil() as i32,
                ))
                .ok_or("could not allocate the PDF page raster")?;
                sampled.canvas().clear(Color::WHITE);
                sampled.canvas().draw_picture(picture, None, None);
                canvas.scale(((0.75 / *scale) as f32, (0.75 / *scale) as f32));
                canvas.draw_image(sampled.image_snapshot(), (0.0, 0.0), None);
            } else {
                canvas.scale((0.75, 0.75));
                canvas.draw_picture(picture, None, None);
            }
            document = page.end_page();
        }
        document.close();
        // Skia rounds MediaBox to whole points. Restore the requested paper
        // size and move its top-origin canvas by the corresponding delta.
        let mut pdf = lopdf::Document::load_mem(&bytes).map_err(|err| err.to_string())?;
        let page_ids = pdf.get_pages().values().copied().collect::<Vec<_>>();
        for (id, (width, height)) in page_ids.iter().copied().zip(sizes.iter().copied()) {
            let page = pdf
                .get_object(id)
                .and_then(lopdf::Object::as_dict)
                .map_err(|err| err.to_string())?;
            let old_height = page
                .get(b"MediaBox")
                .and_then(lopdf::Object::as_array)
                .and_then(|bounds| bounds[3].as_float())
                .map_err(|err| err.to_string())?;
            let transform = format!("q\n1 0 0 1 0 {} cm\n", height - f64::from(old_height));
            let mut content = transform.into_bytes();
            content.extend(pdf.get_page_content(id));
            content.extend(b"\nQ\n");
            let stream = pdf.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), content));
            let page = pdf
                .get_object_mut(id)
                .and_then(lopdf::Object::as_dict_mut)
                .map_err(|err| err.to_string())?;
            page.set("Contents", stream);
            page.set(
                "MediaBox",
                vec![
                    0.into(),
                    0.into(),
                    (width as f32).into(),
                    (height as f32).into(),
                ],
            );
        }
        for ((id, (_, height)), painter) in page_ids.iter().zip(&sizes).zip(pages) {
            pdf_text::append(&mut pdf, *id, *height, &painter.shared.effect_text.borrow())?;
            clipped_pdf_text::append(
                &mut pdf,
                *id,
                *height,
                &painter.shared.clipped_pdf_text.borrow(),
            )?;
        }
        for link in links {
            let &(page_width, page_height) =
                sizes.get(link.page_index).ok_or("invalid PDF link page")?;
            let (x, y, width, height) = link.rect;
            if ![x, y, width, height].iter().all(|value| value.is_finite())
                || width <= 0.0
                || height <= 0.0
            {
                return Err("invalid PDF link rectangle".into());
            }
            let left = (x * 0.75).max(0.0);
            let right = ((x + width) * 0.75).min(page_width);
            let top = page_height - (y * 0.75).max(0.0);
            let bottom = page_height - ((y + height) * 0.75).min(page_height);
            if right <= left || top <= bottom {
                continue;
            }
            let mut annotation = lopdf::dictionary! {
                "Type" => "Annot", "Subtype" => "Link",
                "Rect" => vec![(left as f32).into(), (bottom as f32).into(), (right as f32).into(), (top as f32).into()],
                "Border" => vec![0.into(), 0.into(), 0.into()],
            };
            match &link.target {
                PdfLinkTarget::Uri(target) => {
                    annotation.set("A", lopdf::dictionary! { "S" => "URI", "URI" => lopdf::Object::string_literal(target.as_bytes()) });
                }
                PdfLinkTarget::Page { page_index, x, y } => {
                    let id = page_ids
                        .get(*page_index)
                        .ok_or("invalid PDF destination page")?;
                    if !x.is_finite() || !y.is_finite() {
                        return Err("invalid PDF destination coordinates".into());
                    }
                    annotation.set(
                        "Dest",
                        vec![
                            (*id).into(),
                            lopdf::Object::Name(b"XYZ".to_vec()),
                            ((*x * 0.75) as f32).into(),
                            ((sizes[*page_index].1 - *y * 0.75) as f32).into(),
                            lopdf::Object::Null,
                        ],
                    );
                }
            }
            if let Some(tooltip) = &link.tooltip {
                let utf16 = [0xfe, 0xff]
                    .into_iter()
                    .chain(tooltip.encode_utf16().flat_map(u16::to_be_bytes))
                    .collect::<Vec<_>>();
                annotation.set(
                    "Contents",
                    lopdf::Object::String(utf16, lopdf::StringFormat::Hexadecimal),
                );
            }
            let id = pdf.add_object(annotation);
            let page = pdf
                .get_object_mut(page_ids[link.page_index])
                .and_then(lopdf::Object::as_dict_mut)
                .map_err(|err| err.to_string())?;
            if !page.has(b"Annots") {
                page.set("Annots", Vec::<lopdf::Object>::new());
            }
            page.get_mut(b"Annots")
                .and_then(lopdf::Object::as_array_mut)
                .map_err(|err| err.to_string())?
                .push(id.into());
        }
        if tagging.is_some_and(|tagging| tagging.title.is_some()) {
            // A tagged document's window shows its title, not its file name.
            if let Ok(catalog) = pdf.catalog_mut() {
                catalog.set(
                    "ViewerPreferences",
                    lopdf::dictionary! { "DisplayDocTitle" => true },
                );
            }
        }
        pdf.prune_objects();
        pdf.compress();
        bytes.clear();
        pdf.save_to(&mut bytes).map_err(|err| err.to_string())?;
        Ok(bytes)
    }

    /// Registers a font file under a family name and weight, the same way the
    /// measurement backend does, so a CSS font shorthand can be resolved.
    pub fn register_font_bytes(
        &self,
        family: impl Into<String>,
        weight: u16,
        bytes: &[u8],
    ) -> Option<()> {
        self.register_font_bytes_styled(family, weight, false, bytes, 0)
    }

    /// [`Self::register_font_bytes`] for an italic face, or one face of a
    /// collection (`.ttc`), as `index`.
    pub fn register_font_bytes_styled(
        &self,
        family: impl Into<String>,
        weight: u16,
        italic: bool,
        bytes: &[u8],
        index: usize,
    ) -> Option<()> {
        let typeface = Self::load_typeface(bytes, index)?;
        self.register_face_styled(family, weight, italic, typeface);
        Some(())
    }

    /// Parse a font once for registration on multiple surfaces.
    pub fn load_typeface(bytes: &[u8], index: usize) -> Option<Typeface> {
        #[cfg(target_os = "windows")]
        {
            windows_typefaces::face(bytes, index)
        }
        #[cfg(not(target_os = "windows"))]
        {
            if index == 0 {
                with_font_mgr(|mgr| mgr.new_from_data(bytes, None))
            } else {
                // CoreText reads only the first face of a collection. Give it
                // the requested face as a standalone font.
                let single = sfnt_from_collection(bytes, index)?;
                with_font_mgr(|mgr| mgr.new_from_data(&single, None))
            }
        }
    }

    /// The faces registered here, ready to hand to another surface.
    ///
    /// A `Typeface` is a refcounted handle to already-parsed font data, so
    /// carrying these to a new surface costs a refcount. Re-registering from
    /// bytes instead re-parses and re-copies the file — which is megabytes per
    /// face, and showed up as half a repaint once a document paginated mid
    /// render.
    pub fn registered_faces(&self) -> Vec<(String, u16, Typeface)> {
        self.shared
            .fonts
            .borrow()
            .iter()
            .map(|entry| (entry.family.clone(), entry.weight, entry.typeface.clone()))
            .collect()
    }

    /// [`Self::registered_faces`] with whether each is an italic face.
    pub fn registered_faces_styled(&self) -> Vec<(String, u16, bool, Typeface)> {
        self.shared
            .fonts
            .borrow()
            .iter()
            .map(|entry| {
                (
                    entry.family.clone(),
                    entry.weight,
                    entry.italic,
                    entry.typeface.clone(),
                )
            })
            .collect()
    }

    /// Registers an already-parsed face, as returned by [`Self::registered_faces`].
    pub fn register_face(&self, family: impl Into<String>, weight: u16, typeface: Typeface) {
        self.register_face_styled(family, weight, false, typeface);
    }

    /// Registers an already-parsed face, italic or not.
    pub fn register_face_styled(
        &self,
        family: impl Into<String>,
        weight: u16,
        italic: bool,
        typeface: Typeface,
    ) {
        self.register_face_with_source(family.into(), weight, italic, typeface, false);
    }

    /// Register a parsed embedded font with priority over an equal installed face.
    pub fn register_document_face_styled(
        &self,
        family: impl Into<String>,
        weight: u16,
        italic: bool,
        typeface: Typeface,
    ) {
        self.register_face_with_source(family.into(), weight, italic, typeface, true);
    }

    fn register_face_with_source(
        &self,
        family: String,
        weight: u16,
        italic: bool,
        typeface: Typeface,
        document_font: bool,
    ) {
        self.shared.fonts.borrow_mut().push(RegisteredTypeface {
            family,
            weight,
            italic,
            typeface,
            document_font,
        });
        self.shared.font_choices.borrow_mut().clear();
    }

    /// Calls to `fill_text` so far.
    pub fn fill_text_calls(&self) -> u64 {
        self.shared.fill_text_calls.get()
    }

    /// Where the alphabetic baseline goes for a `y` given under the current
    /// `textBaseline`.
    ///
    /// Canvas lets the caller say what the `y` it passes means; Skia only ever
    /// draws from the alphabetic baseline. The renderer draws table cells with
    /// `textBaseline = "top"`, so ignoring this drew every cell's text an
    /// ascent too high — above the row's top border, cut in half by it.
    fn baseline_y(&self, font: &Font, y: f64) -> f32 {
        let baseline = self.shared.style.borrow().text_baseline;
        if baseline == TextBaseline::Alphabetic {
            return y as f32;
        }
        let (_, metrics) = font.metrics();
        y as f32 + baseline.baseline_offset(&metrics)
    }

    fn draw_text(&self, text: &str, font: &Font, x: f32, y: f32, paint: &Paint) {
        if text.is_empty() {
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(ch) = text.chars().next().filter(|ch| ch.len_utf8() == text.len()) {
            let glyph = Self::glyph_for_char(&font.typeface(), ch);
            self.draw_glyphs(text, &[glyph], font, (x, y), paint, None);
            return;
        }
        let glyphs = font.str_to_glyphs_vec(text);
        self.draw_glyphs(text, &glyphs, font, (x, y), paint, None);
    }

    fn upright_glyph(font: &Font, text: &str) -> Option<u16> {
        if text.graphemes(true).count() != 1 {
            return None;
        }
        let data = Self::shaping_data(&font.typeface())?;
        let face = rustybuzz::Face::from_slice(&data.0, data.1)?;
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        buffer.set_direction(rustybuzz::Direction::TopToBottom);
        let shaped = rustybuzz::shape(&face, &[], buffer);
        let [info] = shaped.glyph_infos() else {
            return None;
        };
        (info.glyph_id != 0).then_some(info.glyph_id as u16)
    }

    // Canvas quickReject uses an outward-rounded device clip. A glyph can
    // overlap that conservative box while its actual outline lies wholly
    // beyond a fractional PDF cell edge. Retain that culled text too, using
    // the existing clipped/invisible text layer, without changing any ink.
    fn clipped_pdf_ink(
        &self,
        canvas: &skia_safe::Canvas,
        font: &Font,
        glyphs: &[u16],
        origin: (f32, f32),
        bounds: &Rect,
    ) -> Option<PdfInkClip> {
        let clip = self.shared.style.borrow().pdf_rect_clip?;
        let [a, b, c, d, e, f] = canvas.local_to_device_as_3x3().to_affine()?;
        if ![a, b, c, d, e, f].iter().all(|v| v.is_finite()) {
            return None;
        }
        let mapped = |rect: Rect| {
            let mut left = f32::INFINITY;
            let mut top = f32::INFINITY;
            let mut right = f32::NEG_INFINITY;
            let mut bottom = f32::NEG_INFINITY;
            for (x, y) in [
                (rect.left(), rect.top()),
                (rect.right(), rect.top()),
                (rect.left(), rect.bottom()),
                (rect.right(), rect.bottom()),
            ] {
                let x = x + origin.0;
                let y = y + origin.1;
                let px = a * x + c * y + e;
                let py = b * x + d * y + f;
                left = left.min(px);
                top = top.min(py);
                right = right.max(px);
                bottom = bottom.max(py);
            }
            Rect::from_ltrb(left, top, right, bottom)
        };
        let conservative = mapped(*bounds);
        if conservative.left() >= clip.left()
            && conservative.top() >= clip.top()
            && conservative.right() <= clip.right()
            && conservative.bottom() <= clip.bottom()
        {
            return None;
        }
        let mut widths = vec![0.0; glyphs.len()];
        font.get_widths(glyphs, &mut widths);
        let mut ink: Option<Rect> = None;
        let mut advance = 0.0;
        for (&glyph, width) in glyphs.iter().zip(widths) {
            let path = font.get_path(glyph)?;
            if !path.is_empty() {
                let next = path.bounds().with_offset((advance, 0.0));
                ink = Some(ink.map_or(next, |old| {
                    Rect::from_ltrb(
                        old.left().min(next.left()),
                        old.top().min(next.top()),
                        old.right().max(next.right()),
                        old.bottom().max(next.bottom()),
                    )
                }));
            }
            advance += width;
        }
        let ink = ink.map(mapped)?;
        if ![ink.left(), ink.top(), ink.right(), ink.bottom()]
            .iter()
            .all(|v| v.is_finite())
        {
            return None;
        }
        if ink.right() <= clip.left()
            || ink.left() >= clip.right()
            || ink.bottom() <= clip.top()
            || ink.top() >= clip.bottom()
        {
            return Some(PdfInkClip::Outside);
        }
        // Only take the outline path when the horizontal ink intersection
        // collapses at device-pixel precision. A fractional intersection can
        // still span a pixel. Keep those visible glyphs in reading order.
        if let [glyph] = glyphs {
            if clip.right().round() <= ink.left().round()
                || ink.right().round() <= clip.left().round()
            {
                return font.get_path(*glyph).map(PdfInkClip::Sliver);
            }
        }
        None
    }

    /// Use the same PDF glyph mappings for another page of this document.
    /// Call this before drawing the first glyph on the new page.
    pub fn share_pdf_glyph_mappings(&self, first: &Self) {
        self.shared
            .pdf_glyphs
            .get_or_init(|| Rc::clone(first.shared.pdf_glyphs.get_or_init(Default::default)));
    }

    fn pdf_spelling(&self, text: &str, glyphs: &[u16], font: &Font) -> Option<&'static str> {
        let &[glyph] = glyphs else { return None };
        if glyph == 0 {
            return None;
        }
        let source = match text {
            "〜" if font.unichar_to_glyph('～' as i32) == glyph => "〜",
            "～" if font.unichar_to_glyph('〜' as i32) == glyph => "～",
            _ => {
                let (joined, split) = jade_painter::kana::spellings(text)?;
                // Only the one-glyph form can share the first spelling.
                // Yu faces draw the combining mark independently.
                if font.unichar_to_glyph(joined.chars().next()? as i32) != glyph {
                    return None;
                }
                if text == joined {
                    joined
                } else {
                    split
                }
            }
        };
        let map = self.shared.pdf_glyphs.get_or_init(Default::default);
        let key = (font.typeface().unique_id(), glyph);
        Some(*map.borrow_mut().alternates.entry(key).or_insert(source))
    }

    // In the Windows PDF a decomposed accent and its unaccented
    // counterpart use the same base glyph. Its first Unicode value
    // follows it across runs, point sizes and pages.
    fn pdf_latin_spelling(&self, font: &Font, glyph: u16, source: char) -> char {
        let key = (font.typeface().unique_id(), glyph);
        let map = self.shared.pdf_glyphs.get_or_init(Default::default);
        *map.borrow_mut().latin.entry(key).or_insert(source)
    }

    fn draw_glyphs(
        &self,
        text: &str,
        glyphs: &[u16],
        font: &Font,
        origin: (f32, f32),
        paint: &Paint,
        cluster_glyph: Option<ClusterGlyph>,
    ) {
        let (x, baseline) = origin;
        let color_glyph = match cluster_glyph {
            Some(ClusterGlyph::Color(glyph)) => Some(glyph),
            _ => None,
        };
        let recording_scale = match &*self.shared.surface.borrow() {
            PaintSurface::Recording { raster_scale, .. } => Some(*raster_scale),
            _ => None,
        };
        let editor_scale = recording_scale.flatten();
        let vector_pdf = recording_scale == Some(None);
        let printed_color =
            color_glyph.filter(|_| vector_pdf && self.shared.pdf_color_glyphs_at_text_size.get());
        let print_font = printed_color.map(|glyph| {
            let mut printed = font.clone();
            printed.set_size(glyph.text_size);
            printed
        });
        let paint_font = print_font.as_ref().unwrap_or(font);
        let baseline_shift = if let Some(glyph) = printed_color {
            // Word for Mac places the nominal-size system bitmap at the
            // text baseline with an eighth-em lift.
            glyph.text_size / 8.0
        } else {
            color_glyph.map_or(0.0, |glyph| glyph.baseline_shift)
        };
        let y = baseline - baseline_shift;
        let style = self.shared.style.borrow();
        let decorative = recording_scale.is_some() && style.decorative_text;
        let decorative_contours = vector_pdf && style.decorative_text_path;
        let stroke_contours =
            paint.style() == skia_safe::paint::Style::Stroke && style.stroke_text_paths;
        drop(style);
        // Single glyphs already have their origin. On a raster surface Skia
        // can draw them directly without constructing a text blob for each.
        if glyphs.len() == 1
            && recording_scale.is_none()
            && !stroke_contours
            && !self.shared.preserve_clipped_pdf_text.get()
        {
            self.with_canvas(|canvas| {
                canvas.draw_glyphs_at(glyphs, &[Point::new(0.0, 0.0)][..], (x, y), font, paint);
            });
            return;
        }
        let mut builder = skia_safe::TextBlobBuilder::new();
        if recording_scale.is_none() {
            builder
                .alloc_run(font, glyphs.len(), (0.0, 0.0), None)
                .copy_from_slice(glyphs);
        } else {
            let text = if vector_pdf
                && matches!(text.as_bytes().first().copied(), Some(0xef | 0xe3))
                && self.shared.text_output_dpi.get().is_some()
            {
                if text.as_bytes()[0] == 0xe3 || text == "～" {
                    self.pdf_spelling(text, glyphs, paint_font)
                } else {
                    wingdings_pdf_text(text, paint_font)
                }
                .unwrap_or(text)
            } else {
                text
            };
            let mut encoded = [0_u8; 4];
            let text: &str = if vector_pdf
                && self.shared.text_output_dpi.get().is_some()
                && text.len() == 1
                && text.as_bytes()[0].is_ascii_alphabetic()
                && self.shared.style.borrow().cambria_regular
                && glyphs.len() == 1
                && glyphs[0] != 0
            {
                self.pdf_latin_spelling(paint_font, glyphs[0], text.as_bytes()[0] as char)
                    .encode_utf8(&mut encoded)
            } else {
                text
            };
            let (run, utf8, clusters) =
                builder.alloc_run_text(paint_font, glyphs.len(), (0.0, 0.0), text.len(), None);
            run.copy_from_slice(glyphs);
            utf8.copy_from_slice(text.as_bytes());
            for (cluster, (offset, _)) in clusters.iter_mut().zip(text.char_indices()) {
                *cluster = offset as u32;
            }
        }
        let Some(blob) = builder.make() else {
            return;
        };
        let contour_path = if stroke_contours || decorative_contours {
            let mut widths = vec![0.0; glyphs.len()];
            font.get_widths(glyphs, &mut widths);
            let mut path = Path::new();
            let mut advance = 0.0;
            let mut complete = true;
            for (glyph, width) in glyphs.iter().copied().zip(widths) {
                if let Some(outline) = font.get_path(glyph) {
                    path.add_path(&outline, (advance, 0.0), None);
                } else {
                    complete = false;
                    break;
                }
                advance += width;
            }
            complete.then_some(path)
        } else {
            None
        };
        // With a single variation glyph the blob carries the complete source
        // cluster. Skia can encode it in reading order in the visible PDF run.
        let variation = matches!(cluster_glyph, Some(ClusterGlyph::Variation(_)));
        let path_text = vector_pdf
            && (contour_path.is_some()
                || color_glyph.is_some()
                || glyphs.contains(&0)
                // Skia's PDF cmap can map a substituted glyph back to its
                // presentation character instead of the original Unicode.
                || (!variation && glyphs != font.str_to_glyphs_vec(text).as_slice())
                || paint.style() != skia_safe::paint::Style::Fill
                || paint.image_filter().is_some()
                || paint.mask_filter().is_some());
        self.with_canvas(|canvas| {
            if recording_scale.is_none() {
                if let Some(path) = &contour_path {
                    canvas.save();
                    canvas.translate((x, y));
                    canvas.draw_path(path, paint);
                    canvas.restore();
                    return;
                }
            }
            if !path_text && editor_scale.is_none() {
                let clipped = if vector_pdf
                    && self.shared.preserve_clipped_pdf_text.get()
                    && !decorative
                    && glyphs.len() == text.chars().count()
                    && !text.chars().all(char::is_whitespace)
                {
                    if canvas.quick_reject(&blob.bounds().with_offset((x, y))) {
                        Some(PdfInkClip::Outside)
                    } else {
                        self.clipped_pdf_ink(canvas, font, glyphs, (x, y), blob.bounds())
                    }
                } else {
                    None
                };
                if let Some(clipped) = clipped {
                    let clip = self.shared.style.borrow().pdf_rect_clip;
                    let typeface = font.typeface();
                    if let (Some(clip), Some(data)) = (clip, Self::shaping_data(&typeface)) {
                        if clipped_pdf_text::has_truetype_outlines(&data) {
                            if let Some([a, b, c, d, e, f]) =
                                canvas.local_to_device_as_3x3().to_affine()
                            {
                                let mut widths = vec![0.0; glyphs.len()];
                                font.get_widths(glyphs, &mut widths);
                                self.shared.clipped_pdf_text.borrow_mut().push(
                                    clipped_pdf_text::Run {
                                        font: data,
                                        font_id: typeface.unique_id(),
                                        postscript_name: typeface
                                            .post_script_name()
                                            .unwrap_or_else(|| typeface.family_name()),
                                        text: text.to_string(),
                                        glyphs: glyphs.to_vec(),
                                        widths,
                                        font_size: font.size(),
                                        transform: [
                                            a,
                                            b,
                                            c + a * font.skew_x(),
                                            d + b * font.skew_x(),
                                            a * x + c * y + e,
                                            b * x + d * y + f,
                                        ],
                                        clip,
                                    },
                                );
                                if let PdfInkClip::Sliver(outline) = clipped {
                                    canvas.save();
                                    canvas.translate((x, y));
                                    canvas.draw_path(&outline, paint);
                                    canvas.restore();
                                    return;
                                }
                            }
                        }
                    }
                }
                canvas.draw_text_blob(&blob, (x, y), paint);
                return;
            }
            // PDF text operators cannot express every canvas text effect, and
            // Skia omits missing glyphs' Unicode. Preserve the same glyph paths
            // and advances alongside an invisible original-Unicode text layer.
            let mut widths = vec![0.0; glyphs.len()];
            font.get_widths(glyphs, &mut widths);
            if !decorative {
                let recorded_widths = match cluster_glyph {
                    Some(ClusterGlyph::Color(glyph)) => pdf_text::Widths::Cluster(glyph.advance),
                    Some(ClusterGlyph::Variation(_)) => pdf_text::Widths::Cluster(widths[0]),
                    None if glyphs.len() == 1 && text.chars().count() > 1 => {
                        let mut scalar_widths = vec![0.0; text.chars().count()];
                        scalar_widths[0] = widths[0];
                        pdf_text::Widths::Scalars(scalar_widths)
                    }
                    None => pdf_text::Widths::Scalars(widths.clone()),
                };
                self.record_pdf_text(canvas, font, text, origin, editor_scale, recorded_widths);
            }
            if let Some(path) = contour_path.as_ref() {
                canvas.save();
                canvas.translate((x, y));
                canvas.draw_path(path, paint);
                canvas.restore();
                return;
            }
            if editor_scale.is_some() {
                canvas.draw_text_blob(&blob, (x, y), paint);
                return;
            }
            if color_glyph.is_some() || paint.style() == skia_safe::paint::Style::Stroke {
                // Bitmap emoji have no outline. Sample their visible ink and
                // stroke effects through the rasterizer; the searchable text
                // was recorded separately above.
                let matrix = canvas.local_to_device_as_3x3();
                let style = self.shared.style.borrow();
                let padding = style.line_width / 2.0
                    + 3.0 * (style.shadow_blur + style.blur_filter)
                    + style.shadow_offset.0.abs().max(style.shadow_offset.1.abs())
                    + 1.0;
                let bounds: skia_safe::IRect = matrix
                    .map_rect(
                        blob.bounds()
                            .with_offset((x, y))
                            .with_outset((padding, padding)),
                    )
                    .0
                    .round_out();
                drop(style);
                // Keep color glyphs sharper in print without enlarging their
                // PDF bounds. Cap the extra sampling at the size of a large
                // system emoji strike to bound the per-glyph bitmap.
                let sample_scale = if color_glyph.is_some() {
                    (160 / bounds.width().max(bounds.height()).max(1)).clamp(1, 4)
                } else {
                    1
                };
                let sampled_size = bounds
                    .width()
                    .checked_mul(sample_scale)
                    .zip(bounds.height().checked_mul(sample_scale));
                if let Some(mut sampled) = sampled_size.and_then(surfaces::raster_n32_premul) {
                    sampled.canvas().clear(Color::TRANSPARENT);
                    if sample_scale > 1 {
                        let factor = sample_scale as f32;
                        sampled.canvas().scale((factor, factor));
                    }
                    sampled
                        .canvas()
                        .translate((-bounds.left as f32, -bounds.top as f32));
                    sampled.canvas().concat(&matrix);
                    sampled.canvas().draw_text_blob(&blob, (x, y), paint);
                    // A stroked space can have padded bounds but no paint.
                    // Its searchable advance was recorded above.
                    if text.chars().all(char::is_whitespace)
                        && sampled.peek_pixels().is_some_and(|pixels| {
                            pixels
                                .bytes()
                                .is_some_and(|bytes| bytes.iter().all(|&byte| byte == 0))
                        })
                    {
                        return;
                    }
                    let image = sampled.image_snapshot();
                    canvas.save();
                    canvas.reset_matrix();
                    if sample_scale == 1 {
                        canvas.draw_image(&image, (bounds.left as f32, bounds.top as f32), None);
                    } else {
                        canvas.draw_image_rect(&image, None, Rect::from(bounds), &Paint::default());
                    }
                    canvas.restore();
                    return;
                }
            }
            let mut path = Path::new();
            let mut advance = 0.0;
            for (glyph, width) in glyphs.iter().copied().zip(widths) {
                if let Some(glyph_path) = font.get_path(glyph) {
                    path.add_path(&glyph_path, (advance, 0.0), None);
                }
                advance += width;
            }
            canvas.save();
            canvas.translate((x, y));
            canvas.draw_path(&path, paint);
            canvas.restore();
        });
    }

    /// Draw a decorative layer without adding it to the searchable fallback.
    fn fill_decoration(&self, text: &str, x: f64, y: f64, path: bool) -> Result<(), Infallible> {
        let saved = {
            let mut style = self.shared.style.borrow_mut();
            let saved = (style.decorative_text, style.decorative_text_path);
            (style.decorative_text, style.decorative_text_path) = (true, path);
            saved
        };
        let result = self.fill_text(text, x, y);
        let mut style = self.shared.style.borrow_mut();
        (style.decorative_text, style.decorative_text_path) = saved;
        result
    }

    fn record_pdf_text(
        &self,
        canvas: &Canvas,
        font: &Font,
        text: &str,
        origin: (f32, f32),
        editor_scale: Option<f64>,
        widths: pdf_text::Widths,
    ) {
        let (_, metrics) = font.metrics();
        self.shared
            .effect_text
            .borrow_mut()
            .push(pdf_text::RecordedText {
                text: text.to_string(),
                // Native Word enables output DPI only for Windows vector export.
                // Preserve the actual selected face, not a requested font alias.
                postscript_name: self.shared.text_output_dpi.get().map(|_| {
                    let typeface = font.typeface();
                    typeface
                        .post_script_name()
                        .unwrap_or_else(|| typeface.family_name())
                }),
                font_size: font.size(),
                widths,
                ascent: -metrics.ascent,
                descent: metrics.descent,
                transform: Self::pdf_text_transform(canvas, origin, editor_scale),
            });
    }

    fn pdf_text_transform(
        canvas: &Canvas,
        (x, y): (f32, f32),
        editor_scale: Option<f64>,
    ) -> [f32; 6] {
        let [a, b, c, d, e, f] = canvas
            .local_to_device_as_3x3()
            .to_affine()
            .expect("2D painter transform")
            .map(|value| value / editor_scale.unwrap_or(1.0) as f32);
        [a, b, c, d, a * x + c * y + e, b * x + d * y + f]
    }

    /// The font file behind `typeface`, parsed once per face for the shaper.
    fn shaping_data(typeface: &Typeface) -> Option<FontData> {
        thread_local! {
            static DATA: RefCell<HashMap<u32, Option<FontData>>> =
                RefCell::new(HashMap::new());
        }
        let id = typeface.unique_id();
        DATA.with(|data| {
            data.borrow_mut()
                .entry(id)
                .or_insert_with(|| {
                    typeface
                        .to_font_data()
                        .map(|(bytes, index)| Rc::new((bytes, index as u32)))
                })
                .clone()
        })
    }

    /// Approximate GDI's normalized advances from the selected static Arial face.
    /// These widths are used only for the physical Windows print model.
    #[cfg(not(target_os = "windows"))]
    fn nominal_arial_pdf_widths(typeface: &Typeface, text: &str) -> Option<Vec<f64>> {
        if text.is_empty() || !text.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
            return None;
        }
        if typeface.font_style() != skia_safe::FontStyle::normal() {
            return None;
        }
        let family = typeface.family_name();
        if !family.eq_ignore_ascii_case("Arial") && !family.eq_ignore_ascii_case("ArialMT") {
            return None;
        }
        let data = Self::shaping_data(typeface)?;
        let face = rustybuzz::ttf_parser::Face::parse(&data.0, data.1).ok()?;
        if face.is_variable() || face.tables().glyf.is_none() {
            return None;
        }
        let scale = 1000.0 / f64::from(face.units_per_em());
        text.bytes()
            .map(|byte| {
                let glyph = face.glyph_index(char::from(byte))?;
                let units = face.glyph_hor_advance(glyph)?;
                (units != 0).then_some((f64::from(units) * scale).round())
            })
            .collect()
    }

    fn glyph_for_char(typeface: &Typeface, ch: char) -> u16 {
        #[cfg(target_os = "macos")]
        {
            // CoreText repeats the character map lookup when the same face
            // is used on another page. The glyph ID is independent of size.
            const MAX_CACHED_GLYPHS: usize = 8192;
            thread_local! {
                static GLYPHS: RefCell<HashMap<(u32, char), u16>> = RefCell::default();
            }
            GLYPHS.with(|glyphs| {
                let mut glyphs = glyphs.borrow_mut();
                let key = (typeface.unique_id(), ch);
                if let Some(&glyph) = glyphs.get(&key) {
                    return glyph;
                }
                let glyph = typeface.unichar_to_glyph(ch as i32);
                if glyphs.len() >= MAX_CACHED_GLYPHS {
                    glyphs.clear();
                }
                glyphs.insert(key, glyph);
                glyph
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            typeface.unichar_to_glyph(ch as i32)
        }
    }

    fn matches_font_program(typeface: &Typeface, program: &FontProgram) -> bool {
        #[cfg(not(target_os = "macos"))]
        {
            Self::shaping_data(typeface).is_some_and(|data| {
                data.1 == program.face_index && data.0.as_slice() == program.bytes.as_ref()
            })
        }
        #[cfg(target_os = "macos")]
        {
            use rustybuzz::ttf_parser::{RawFace, Tag};

            let Ok(face) = RawFace::parse(&program.bytes, program.face_index) else {
                return false;
            };
            // CoreText can expose a standalone face from a collection. Match
            // its table contents independently of the SFNT directory offsets.
            usize::from(face.table_records.len()) == typeface.count_tables()
                && face.table_records.into_iter().all(|record| {
                    let Some(expected) = face.table(record.tag) else {
                        return false;
                    };
                    typeface
                        .copy_table_data(record.tag.0)
                        .is_some_and(|actual| {
                            let actual = actual.as_bytes();
                            if record.tag == Tag::from_bytes(b"head") {
                                // checkSumAdjustment depends on the enclosing file.
                                actual.len() >= 12
                                    && expected.len() >= 12
                                    && actual[..8] == expected[..8]
                                    && actual[12..] == expected[12..]
                            } else {
                                actual == expected
                            }
                        })
                })
        }
    }

    fn shape_contextual_paint(&self, font: &Font, text: &str) -> Option<contextual_text::GlyphRun> {
        contextual_text::shape_for_paint(font, text, || {
            matches!(&*self.shared.surface.borrow(), PaintSurface::Raster(_))
        })
    }

    /// [`Painter::try_fill_shaped_text`]: shapes `text` with the descriptor's
    /// OpenType features and draws the glyphs the font substitutes, each at
    /// its cluster's x.
    fn fill_shaped(&self, text: &str, clusters: &[(usize, f64)], y: f64) -> bool {
        if text.starts_with(jade_painter::is_arabic) && !clusters.is_empty() {
            let font = self.font_covering(text);
            let Some(shaped) = self.shape_contextual_paint(&font, text) else {
                return false;
            };
            let origin = (0.0, self.baseline_y(&font, y));
            self.draw_contextual_text(&font, text, &shaped, origin, &self.fill_paint(), clusters);
            return true;
        }
        let descriptor = self.shared.style.borrow().font_descriptor.clone();
        let features = jade_painter::font_features::parse(&descriptor);
        if features.is_empty() || text.is_empty() || clusters.is_empty() {
            return false;
        }
        let font = self.font();
        let typeface = font.typeface();
        // One face draws the whole stretch, or the caller draws it per
        // character with fallback.
        if text
            .chars()
            .any(|ch| Self::glyph_for_char(&typeface, ch) == 0)
        {
            return false;
        }
        let Some(data) = Self::shaping_data(&typeface) else {
            return false;
        };
        let Some(face) = rustybuzz::Face::from_slice(&data.0, data.1) else {
            return false;
        };
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        let features: Vec<rustybuzz::Feature> = features
            .iter()
            .map(|feature| {
                rustybuzz::Feature::new(
                    rustybuzz::ttf_parser::Tag::from_bytes(&feature.tag),
                    feature.value,
                    ..,
                )
            })
            .collect();
        let shaped = rustybuzz::shape(&face, &features, buffer);
        let paint = self.fill_paint();
        let in_points = self.record_text_in_points(&paint);
        let mut font = font;
        let units = if in_points {
            // Keep the layout's f64 cluster positions until they have
            // been converted to the PDF's physical coordinate system.
            font.set_size(font.size() * 0.75);
            0.75
        } else {
            1.0
        };
        let scale = font.size() / f32::from(face.units_per_em() as u16);
        let infos = shaped.glyph_infos();
        let positions = shaped.glyph_positions();
        let baseline_y = self.baseline_y(&font, y * units);
        let cluster_x = |byte: usize| -> f32 {
            let at = clusters.partition_point(|(start, _)| *start <= byte);
            (clusters[at.saturating_sub(1)].1 * units) as f32
        };
        // Only remap a one-scalar cluster that the font has actually
        // split. Keep all of the shaped glyphs and all GPOS offsets.
        // The mark has a blank ToUnicode entry in the Word PDF.
        let composed = (in_points
            && self.shared.text_output_dpi.get().is_some()
            && self.shared.style.borrow().cambria_regular
            && descriptor.starts_with("ot:ccmp,-liga,-clig,-kern ")
            && infos.len() > text.chars().count()
            && infos.iter().all(|info| info.glyph_id != 0)
            && infos
                .iter()
                .map(|info| info.cluster as usize)
                .filter({
                    let mut last = None;
                    move |byte| last.replace(*byte) != Some(*byte)
                })
                .eq(text.char_indices().map(|(i, _)| i)))
        .then(|| {
            let mut spelling = String::new();
            let mut offsets = Vec::with_capacity(infos.len());
            let mut previous = None;
            for info in infos {
                offsets.push(spelling.len() as u32);
                if previous.replace(info.cluster) == Some(info.cluster) {
                    spelling.push(' ');
                } else {
                    let c = text[info.cluster as usize..].chars().next().unwrap();
                    spelling.push(self.pdf_latin_spelling(&font, info.glyph_id as u16, c));
                }
            }
            (spelling, offsets)
        });
        let spelling = composed.as_ref().map_or(text, |(s, _)| s.as_str());
        let mut builder = skia_safe::TextBlobBuilder::new();
        let (glyphs, points, utf8, blob_clusters) =
            builder.alloc_run_text_pos(&font, infos.len(), spelling.len(), None);
        utf8.copy_from_slice(spelling.as_bytes());
        let mut pen = 0.0_f32;
        let mut cluster_pen = 0.0_f32;
        let mut current_cluster = None;
        for (index, (info, position)) in infos.iter().zip(positions).enumerate() {
            if current_cluster != Some(info.cluster) {
                current_cluster = Some(info.cluster);
                cluster_pen = pen;
            }
            glyphs[index] = info.glyph_id as u16;
            blob_clusters[index] = composed
                .as_ref()
                .map_or(info.cluster, |(_, offsets)| offsets[index]);
            points[index] = skia_safe::Point::new(
                cluster_x(info.cluster as usize)
                    + (pen - cluster_pen)
                    + position.x_offset as f32 * scale,
                -(position.y_offset as f32) * scale,
            );
            pen += position.x_advance as f32 * scale;
        }
        let Some(blob) = builder.make() else {
            return false;
        };
        self.with_canvas(|canvas| {
            if in_points {
                canvas.save();
                canvas.scale((4.0 / 3.0, 4.0 / 3.0));
            }
            canvas.draw_text_blob(&blob, (0.0, baseline_y), &paint);
            if in_points {
                canvas.restore();
            }
        });
        true
    }

    fn record_text_in_points(&self, paint: &Paint) -> bool {
        self.shared.text_output_dpi.get().is_some()
            && self.shared.style.borrow().text_baseline == TextBaseline::Alphabetic
            && paint.style() == skia_safe::paint::Style::Fill
            && paint.image_filter().is_none()
            && paint.mask_filter().is_none()
    }

    /// PNG bytes of everything painted so far.
    pub fn encode_png(&self) -> Option<Vec<u8>> {
        let mut target = self.shared.surface.borrow_mut();
        let PaintSurface::Raster(surface) = &mut *target else {
            return None;
        };
        let image = surface.image_snapshot();
        let data = image.encode(None, skia_safe::EncodedImageFormat::PNG, 100)?;
        Some(data.as_bytes().to_vec())
    }

    /// Draws encoded image bytes (PNG, JPEG, ...) into the given rectangle.
    ///
    /// Returns `false` when Skia cannot decode them, so a caller can fall back
    /// rather than silently drawing nothing.
    pub fn draw_encoded_image(
        &self,
        bytes: &[u8],
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> bool {
        self.draw_encoded_image_rect(bytes, None, x, y, width, height)
    }

    /// Draws a normalized source rectangle from encoded image bytes.
    pub fn draw_encoded_image_rect(
        &self,
        bytes: &[u8],
        source: Option<[f64; 4]>,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> bool {
        let data = skia_safe::Data::new_copy(bytes);
        let Some(image) = skia_safe::Image::from_encoded(data) else {
            return self.draw_svg_image_rect(bytes, source, x, y, width, height);
        };
        let source = source.map(|[source_x, source_y, source_width, source_height]| {
            Rect::from_xywh(
                (source_x * image.width() as f64) as f32,
                (source_y * image.height() as f64) as f32,
                (source_width * image.width() as f64) as f32,
                (source_height * image.height() as f64) as f32,
            )
        });
        let destination = Rect::from_xywh(x as f32, y as f32, width as f32, height as f32);
        let paint = self.fill_paint();
        let recording = matches!(
            *self.shared.surface.borrow(),
            PaintSurface::Recording {
                raster_scale: None,
                ..
            }
        );
        self.with_canvas(|canvas| {
            let source = source
                .as_ref()
                .map(|source| (source, skia_safe::canvas::SrcRectConstraint::Strict));
            if recording {
                // PDF readers choose their own downsampling for embedded
                // images. Sample raster pictures through the live Skia painter
                // first, so tiny borders and cropped details cannot change.
                // Text, paths and SVG still remain vector drawing commands.
                let matrix = canvas.local_to_device_as_3x3();
                let style = self.shared.style.borrow();
                let padding = 3.0 * (style.shadow_blur + style.blur_filter)
                    + style.shadow_offset.0.abs().max(style.shadow_offset.1.abs());
                let bounds: skia_safe::IRect = matrix
                    .map_rect(destination.with_outset((padding, padding)))
                    .0
                    .round_out();
                drop(style);
                let Some(mut sampled) =
                    surfaces::raster_n32_premul((bounds.width(), bounds.height()))
                else {
                    return false;
                };
                sampled.canvas().clear(Color::TRANSPARENT);
                sampled
                    .canvas()
                    .translate((-bounds.left as f32, -bounds.top as f32));
                sampled.canvas().concat(&matrix);
                sampled
                    .canvas()
                    .draw_image_rect(&image, source, destination, &paint);
                let image = sampled.image_snapshot();
                canvas.save();
                canvas.reset_matrix();
                canvas.draw_image(&image, (bounds.left as f32, bounds.top as f32), None);
                canvas.restore();
            } else {
                canvas.draw_image_rect(&image, source, destination, &paint);
            }
            true
        })
    }

    fn draw_decoded_image(
        &self,
        image: &skia_safe::Image,
        source: Option<[f64; 4]>,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> bool {
        let source = source.map(|[source_x, source_y, source_width, source_height]| {
            Rect::from_xywh(
                (source_x * image.width() as f64) as f32,
                (source_y * image.height() as f64) as f32,
                (source_width * image.width() as f64) as f32,
                (source_height * image.height() as f64) as f32,
            )
        });
        let destination = Rect::from_xywh(x as f32, y as f32, width as f32, height as f32);
        let paint = self.fill_paint();
        self.with_canvas(|canvas| {
            canvas.draw_image_rect(
                image,
                source
                    .as_ref()
                    .map(|source| (source, skia_safe::canvas::SrcRectConstraint::Strict)),
                destination,
                &paint,
            );
        });
        true
    }

    fn draw_svg_image_rect(
        &self,
        bytes: &[u8],
        source: Option<[f64; 4]>,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> bool {
        let Ok(mut dom) = with_font_mgr(|mgr| skia_safe::svg::Dom::from_bytes(bytes, mgr.clone()))
        else {
            return false;
        };
        let intrinsic = dom.root().intrinsic_size();
        let svg_width = if intrinsic.width > 0.0 {
            intrinsic.width as f64
        } else {
            width
        };
        let svg_height = if intrinsic.height > 0.0 {
            intrinsic.height as f64
        } else {
            height
        };
        let [sx, sy, sw, sh] = source.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        if sw <= 0.0 || sh <= 0.0 || svg_width <= 0.0 || svg_height <= 0.0 {
            return false;
        }
        dom.set_container_size((svg_width as f32, svg_height as f32));
        let alpha = self.shared.style.borrow().global_alpha;
        self.with_canvas(|canvas| {
            canvas.save();
            canvas.clip_rect(
                Rect::from_xywh(x as f32, y as f32, width as f32, height as f32),
                None,
                true,
            );
            canvas.translate((x as f32, y as f32));
            canvas.scale((
                (width / (svg_width * sw)) as f32,
                (height / (svg_height * sh)) as f32,
            ));
            canvas.translate(((-sx * svg_width) as f32, (-sy * svg_height) as f32));
            if alpha < 1.0 {
                canvas.save_layer_alpha_f(None, alpha);
            }
            dom.render(canvas);
            if alpha < 1.0 {
                canvas.restore();
            }
            canvas.restore();
        });
        true
    }

    /// Identifies the current raster contents without reading the pixels.
    pub fn raster_generation(&self) -> Option<u32> {
        match &mut *self.shared.surface.borrow_mut() {
            PaintSurface::Raster(surface) => Some(surface.generation_id()),
            _ => None,
        }
    }

    /// Start observing a raster band after its clip has been installed.
    pub fn capture_raster_band(&self) -> Option<RasterBandCapture> {
        let mut target = self.shared.surface.borrow_mut();
        let PaintSurface::Raster(surface) = &mut *target else {
            return None;
        };
        let height = surface.height();
        let canvas = surface.canvas();
        let clip = canvas.device_clip_bounds()?;
        let top = clip.top.clamp(0, height) as usize;
        let bottom = clip.bottom.clamp(0, height) as usize;
        if top >= bottom || bottom - top == height as usize {
            return None;
        }
        let save_count = canvas.save_count();
        Some(RasterBandCapture {
            painter: self.clone(),
            before: surface.generation_id(),
            top,
            bottom,
            save_count: Some(save_count),
            after: None,
        })
    }

    /// Refresh a consumer's complete BGRA raster, reusing its storage.
    /// A band receipt is usable only for its exact preceding raster contents.
    pub fn refresh_bgra_premultiplied(&self, buffer: &mut RasterBuffer) -> Option<RasterUpdate> {
        let mut target = self.shared.surface.borrow_mut();
        let PaintSurface::Raster(surface) = &mut *target else {
            return None;
        };
        let size = (surface.width(), surface.height());
        let stride = usize::try_from(size.0).ok()?.checked_mul(4)?;
        let height = usize::try_from(size.1).ok()?;
        let len = height.checked_mul(stride)?;
        let generation = surface.generation_id();
        let previous = buffer.source.as_ref().and_then(|(source, generation)| {
            (source.as_ptr() == Rc::as_ptr(&self.shared)
                && buffer.size == size
                && buffer.pixels.len() == len)
                .then_some(*generation)
        });
        if previous == Some(generation) {
            return Some(RasterUpdate::Unchanged);
        }

        let band = self
            .shared
            .raster_band
            .get()
            .filter(|band| previous == Some(band.before) && generation == band.after);
        let rows = band.map_or(0..height, |band| band.top..band.bottom);
        buffer.pixels.resize(len, 0);
        if !copy_bgra_rows(surface, stride, rows.clone(), &mut buffer.pixels) {
            *buffer = RasterBuffer::default();
            return None;
        }
        buffer.size = size;
        buffer.source = Some((Rc::downgrade(&self.shared), generation));
        Some(band.map_or(RasterUpdate::Full, |_| RasterUpdate::Rows(rows)))
    }

    /// Copy just the two raster rows inside a proposed clip. Rows on the
    /// page boundary have no retained neighbor to compare against.
    pub fn band_edge_pixels(&self, top: i32, bottom: i32) -> Option<Vec<u8>> {
        let mut target = self.shared.surface.borrow_mut();
        let PaintSurface::Raster(surface) = &mut *target else {
            return None;
        };
        let map = surface.peek_pixels()?;
        let bytes = map.bytes()?;
        let width = map.width() as usize * 4;
        let mut edges = Vec::with_capacity(width * 2);
        for row in [top, bottom.saturating_sub(1)] {
            if row > 0 && row < map.height() - 1 {
                let start = row as usize * map.row_bytes();
                edges.extend_from_slice(bytes.get(start..start + width)?);
            }
        }
        Some(edges)
    }

    /// The surface's pixels as BGRA with premultiplied alpha, plus its size.
    ///
    /// gpui's `RenderImage` accepts BGRA. Copy straight into that layout so
    /// the compositor can consume the returned buffer as-is.
    pub fn read_bgra_premultiplied(&self) -> Option<(Vec<u8>, i32, i32)> {
        let mut target = self.shared.surface.borrow_mut();
        let PaintSurface::Raster(surface) = &mut *target else {
            return None;
        };
        let (width, height) = (surface.width(), surface.height());
        let row_bytes = usize::try_from(width).ok()?.checked_mul(4)?;
        let len = row_bytes.checked_mul(usize::try_from(height).ok()?)?;
        // Both raster constructors use N32 premultiplied surfaces without a
        // color space. Keep Skia's native drawing format and convert only
        // the copy returned to the compositor.
        let source = surface.peek_pixels()?;
        if source.row_bytes() == row_bytes {
            let bytes = source.bytes()?.get(..len)?;
            let pixels = match source.color_type() {
                skia_safe::ColorType::BGRA8888 => Some(bytes.to_vec()),
                // Skia's compiled conversion is faster than the unoptimized
                // Rust pixel loop in debug builds.
                skia_safe::ColorType::RGBA8888 if !cfg!(debug_assertions) => {
                    Some(copy_rgba_as_bgra(bytes))
                }
                _ => None,
            };
            if let Some(pixels) = pixels {
                return Some((pixels, width, height));
            }
        }

        let info = skia_safe::ImageInfo::new(
            (width, height),
            skia_safe::ColorType::BGRA8888,
            skia_safe::AlphaType::Premul,
            None,
        );
        let mut pixels = vec![0; len];
        surface
            .read_pixels(&info, &mut pixels, row_bytes, (0, 0))
            .then_some((pixels, width, height))
    }

    /// Colour of one pixel as `(r, g, b, a)`, for assertions in tests.
    pub fn pixel(&self, x: i32, y: i32) -> Option<(u8, u8, u8, u8)> {
        let mut target = self.shared.surface.borrow_mut();
        let PaintSurface::Raster(surface) = &mut *target else {
            return None;
        };
        let image = surface.image_snapshot();
        let info = skia_safe::ImageInfo::new(
            (1, 1),
            skia_safe::ColorType::RGBA8888,
            skia_safe::AlphaType::Unpremul,
            None,
        );
        let mut pixels = [0u8; 4];
        image
            .read_pixels(
                &info,
                &mut pixels,
                4,
                (x, y),
                skia_safe::image::CachingHint::Allow,
            )
            .then(|| (pixels[0], pixels[1], pixels[2], pixels[3]))
    }

    fn with_canvas<R>(&self, f: impl FnOnce(&Canvas) -> R) -> R {
        let mut surface = self.shared.surface.borrow_mut();
        match &mut *surface {
            PaintSurface::Raster(surface) => f(surface.canvas()),
            PaintSurface::Recording { recorder, .. } => f(recorder
                .recording_canvas()
                .expect("recording page must not be painted after PDF sealing")),
        }
    }

    fn fill_paint(&self) -> Paint {
        let style = self.shared.style.borrow();
        let mut color = self.on_paper(style.fill);
        color.a *= style.global_alpha;
        let mut paint = Paint::new(color, None);
        paint.set_anti_alias(true);
        Self::apply_shadow(&mut paint, &style);
        Self::apply_blur_filter(&mut paint, &style);
        paint
    }

    /// Puts the canvas shadow on a paint, if one is set.
    ///
    /// Word's shadow, emboss and imprint character effects are drawn as canvas
    /// shadows, so a backend that ignores them draws those runs plain. Canvas
    /// blur is a diameter and Skia takes a standard deviation, which is half of
    /// it — the same relation Chromium uses.
    fn apply_shadow(paint: &mut Paint, style: &StyleState) {
        let has_offset = style.shadow_offset.0 != 0.0 || style.shadow_offset.1 != 0.0;
        if style.shadow_color.a <= 0.0 || (!has_offset && style.shadow_blur <= 0.0) {
            return;
        }
        let sigma = (style.shadow_blur / 2.0).max(0.0);
        let mut color = style.shadow_color;
        color.a *= style.global_alpha;
        paint.set_image_filter(skia_safe::image_filters::drop_shadow(
            style.shadow_offset,
            (sigma, sigma),
            color.to_color(),
            None,
            None,
            skia_safe::image_filters::CropRect::NO_CROP_RECT,
        ));
    }

    fn apply_blur_filter(paint: &mut Paint, style: &StyleState) {
        if style.blur_filter > 0.0 && style.blur_filter.is_finite() {
            paint.set_mask_filter(skia_safe::MaskFilter::blur(
                skia_safe::BlurStyle::Normal,
                style.blur_filter,
                true,
            ));
        }
    }

    fn stroke_paint(&self) -> Paint {
        let style = self.shared.style.borrow();
        let mut color = self.on_paper(style.stroke);
        color.a *= style.global_alpha;
        let mut paint = Paint::new(color, None);
        paint.set_anti_alias(true);
        paint.set_stroke(true);
        paint.set_stroke_width(style.line_width);
        if !style.dash.is_empty() {
            paint.set_path_effect(skia_safe::PathEffect::dash(&style.dash, 0.0));
        }
        Self::apply_shadow(&mut paint, &style);
        Self::apply_blur_filter(&mut paint, &style);
        paint
    }

    /// The styled font, or a registered face that can actually draw `text`.
    ///
    /// Text is drawn one grapheme at a time, so this is a per-character
    /// fallback — the same thing the measurer does, and the same thing a
    /// browser does. Without it a glyph the styled face lacks comes out as a
    /// tofu box: formatting marks are the common case, since a Japanese text
    /// face carries the pilcrow but not the arrows Word uses for line and page
    /// breaks.
    fn font_covering(&self, text: &str) -> Font {
        let font = self.font();
        let Some(first) = text.chars().next() else {
            return font;
        };
        if Self::glyph_for_char(&font.typeface(), first) != 0 {
            return font;
        }
        self.fallback_font_covering(first)
            .map_or(font, |(fallback, _)| fallback)
    }

    fn fallback_font_covering(&self, ch: char) -> Option<(Font, u16)> {
        let style = self.shared.style.borrow();
        let fonts = self.shared.fonts.borrow();
        let covering_glyph = |entry: &RegisteredTypeface| {
            let glyph = Self::glyph_for_char(&entry.typeface, ch);
            (glyph != 0).then_some(glyph)
        };
        // The descriptor's later families first, then whichever registered
        // face has the character, nearest the weight and style asked for.
        let (resolved, glyph) = style
            .font_fallbacks
            .iter()
            .find_map(|&resolved| Some((resolved, covering_glyph(fonts.get(resolved.index)?)?)))
            .or_else(|| {
                let (index, entry, glyph) = fonts
                    .iter()
                    .enumerate()
                    .filter_map(|(index, entry)| Some((index, entry, covering_glyph(entry)?)))
                    .min_by_key(|(_, entry, _)| {
                        (
                            entry.italic != style.requested_italic,
                            (entry.weight as i32 - style.requested_weight).abs(),
                        )
                    })?;
                Some((
                    ResolvedFont {
                        index,
                        size_px: style.font_size_px,
                        synthetic_italic: style.requested_italic && !entry.italic,
                        synthetic_bold: style.requested_weight >= 600 && entry.weight < 600,
                    },
                    glyph,
                ))
            })?;
        let mut fallback =
            Font::from_typeface(fonts[resolved.index].typeface.clone(), style.font_size_px);
        if resolved.synthetic_italic {
            fallback.set_skew_x(SYNTHETIC_ITALIC_SKEW);
        }
        if resolved.synthetic_bold {
            fallback.set_embolden(true);
        }
        Some((fallback, glyph))
    }

    /// Splits text at shaping boundaries and retains composed colour glyphs.
    fn segments<'t>(&self, text: &'t str) -> Vec<TextSegment<'t>> {
        #[cfg(target_os = "macos")]
        if !text.is_ascii()
            && (text.as_bytes().contains(&0xf0)
                || text.contains('\u{200d}')
                || text.contains('\u{fe0f}'))
        {
            let size = self.shared.style.borrow().font_size_px;
            let mut start = 0;
            let mut segments = Vec::new();
            for (offset, cluster) in text.grapheme_indices(true) {
                let shaped = color_emoji::shape(cluster, size, |ch| {
                    Self::glyph_for_char(&self.font_covering(cluster).typeface(), ch) != 0
                });
                if let Some((font, glyph)) = shaped {
                    segments.extend(self.plain_segments(&text[start..offset]));
                    segments.push(TextSegment {
                        font,
                        text: cluster,
                        glyph: Some(ClusterGlyph::Color(glyph)),
                    });
                    start = offset + cluster.len();
                }
            }
            if !segments.is_empty() {
                segments.extend(self.plain_segments(&text[start..]));
                return segments;
            }
        }
        self.plain_segments(text)
    }

    /// Keep an ideograph and its supplementary variation selector in one
    /// cluster. The selector selects a glyph in the base's face.
    fn plain_segments<'t>(&self, text: &'t str) -> Vec<TextSegment<'t>> {
        if text.len() < 5 || !text.as_bytes().contains(&0xf3) {
            return self.scalar_segments(text);
        }
        let mut segments = Vec::new();
        let mut start = 0;
        for (at, selector) in text.char_indices() {
            if !is_ideographic_variation_selector(selector) {
                continue;
            }
            let Some((offset, base)) = text[start..at].char_indices().next_back() else {
                continue;
            };
            let base_at = start + offset;
            let end = at + selector.len_utf8();
            let sequence = &text[base_at..end];
            let font = self.font_covering(sequence);
            let typeface = font.typeface();
            let variation = Self::shaping_data(&typeface).and_then(|data| {
                let face = rustybuzz::ttf_parser::Face::parse(&data.0, data.1).ok()?;
                face.glyph_variation_index(base, selector).map(|id| id.0)
            });
            let id = variation.unwrap_or_else(|| Self::glyph_for_char(&typeface, base));
            segments.extend(self.scalar_segments(&text[start..base_at]));
            segments.push(TextSegment {
                font,
                text: sequence,
                glyph: Some(ClusterGlyph::Variation(id)),
            });
            start = end;
        }
        segments.extend(self.scalar_segments(&text[start..]));
        segments
    }

    /// Finds an available face for each scalar and groups shaping runs.
    fn scalar_segments<'t>(&self, text: &'t str) -> Vec<TextSegment<'t>> {
        let mut segments: Vec<TextSegment<'t>> = Vec::new();
        let mut start = 0;
        let mut script = (false, false);
        for (at, ch) in text.char_indices() {
            let end = at + ch.len_utf8();
            if script.1 && jade_painter::is_join_control(ch) {
                if let Some(segment) = segments.last_mut() {
                    segment.text = &text[start..end];
                    continue;
                }
            }
            let font = self.font_covering(&text[at..end]);
            let next = (jade_painter::is_thai(ch), jade_painter::is_arabic(ch));
            match segments.last_mut() {
                Some(current)
                    if script == next
                        && current.font.typeface().unique_id() == font.typeface().unique_id() =>
                {
                    current.text = &text[start..end];
                }
                _ => {
                    start = at;
                    segments.push(TextSegment {
                        font,
                        text: &text[at..end],
                        glyph: None,
                    });
                    script = next;
                }
            }
        }
        segments
    }

    /// Draws `text` from `x`, each segment in its face, on the first
    /// segment's baseline.
    fn print_kana_glyph(&self, text: &str) -> Option<(Font, u16)> {
        let (joined, _) = jade_painter::kana::spellings(text)?;
        let font = self.font_covering(joined);
        if !jade_painter::kana::combines_marks(&font.typeface().family_name()) {
            return None;
        }
        let glyph = font.unichar_to_glyph(joined.chars().next()? as i32);
        (glyph != 0).then_some((font, glyph))
    }

    // Convert the origin to points before narrowing to SkScalar. A round
    // trip through CSS pixels loses precision on the PDF's 72/96 scale.
    fn draw_at_point(
        &self,
        text: &str,
        font: &Font,
        origin: (f64, f64),
        paint: &Paint,
        composed: Option<u16>,
    ) {
        let mut point_font = font.clone();
        point_font.set_size(font.size() * 0.75);
        let x = (origin.0 * 0.75) as f32;
        let y = (origin.1 * 0.75) as f32;
        self.with_canvas(|canvas| {
            canvas.save();
            canvas.scale((4.0 / 3.0, 4.0 / 3.0));
        });
        if let Some(glyph) = composed {
            self.draw_glyphs(
                text,
                &[glyph],
                &point_font,
                (x, y),
                paint,
                Some(ClusterGlyph::Variation(glyph)),
            );
        } else {
            self.draw_text(text, &point_font, x, y, paint);
        }
        self.with_canvas(|canvas| {
            canvas.restore();
        });
    }

    fn draw_segments(&self, text: &str, x: f64, y: f64, paint: &Paint) {
        #[cfg(target_os = "windows")]
        if let Some(ch) = text.chars().next().filter(|ch| {
            ch.len_utf8() == text.len()
                && !jade_painter::is_thai(*ch)
                && !jade_painter::is_arabic(*ch)
                && matches!(&*self.shared.surface.borrow(), PaintSurface::Raster(_))
        }) {
            let font = self.font();
            let glyph = font.unichar_to_glyph(ch as i32);
            let (font, glyph) = if glyph == 0 {
                self.fallback_font_covering(ch).unwrap_or((font, glyph))
            } else {
                (font, glyph)
            };
            let baseline_y = self.baseline_y(&font, y);
            self.draw_glyphs(text, &[glyph], &font, (x as f32, baseline_y), paint, None);
            return;
        }

        let record_points = self.record_text_in_points(paint);
        // Windows positions a voiced kana as one grapheme. Record a single
        // glyph at the original point origin with the complete UTF-8 cluster.
        if record_points && text.len() == 6 {
            if let Some((font, glyph)) = self.print_kana_glyph(text) {
                self.draw_at_point(text, &font, (x, y), paint, Some(glyph));
                return;
            }
        }
        let point_origin = record_points
            && text
                .chars()
                .next()
                .is_some_and(|c| c.len_utf8() == text.len());
        let text = jade_painter::bidi::VisualText::new(text);
        let mut segments = text.iter().flat_map(|run| self.segments(run)).peekable();
        let Some(first) = segments.peek() else {
            return;
        };
        let baseline_y = self.baseline_y(&first.font, y);
        let mut pen = x as f32;
        for TextSegment {
            font,
            text: run,
            glyph,
        } in segments
        {
            if let Some(glyph) = glyph {
                self.draw_glyphs(
                    run,
                    &[glyph.id()],
                    &font,
                    (pen, baseline_y),
                    paint,
                    Some(glyph),
                );
                pen += glyph.advance(&font, paint);
            } else if let Some(shaped) = self.shape_contextual_paint(&font, run) {
                self.draw_contextual_text(&font, run, &shaped, (pen, baseline_y), paint, &[]);
                pen += shaped.advance(&font);
            } else if point_origin {
                self.draw_at_point(run, &font, (x, y), paint, None);
            } else {
                self.draw_text(run, &font, pen, baseline_y, paint);
                pen += font.measure_str(run, Some(paint)).0;
            }
        }
    }

    fn draw_contextual_text(
        &self,
        font: &Font,
        text: &str,
        shaped: &contextual_text::GlyphRun,
        origin: (f32, f32),
        paint: &Paint,
        clusters: &[(usize, f64)],
    ) {
        let (stroke_paths, decorative) = {
            let style = self.shared.style.borrow();
            (style.stroke_text_paths, style.decorative_text)
        };
        let recording_scale = match &*self.shared.surface.borrow() {
            PaintSurface::Recording { raster_scale, .. } => Some(*raster_scale),
            PaintSurface::Raster(_) => None,
        };
        self.with_canvas(|canvas| {
            let vector_pdf = recording_scale == Some(None);
            let use_outline =
                vector_pdf || (stroke_paths && paint.style() == skia_safe::paint::Style::Stroke);
            // Visible substitutions do not always map back to the source
            // scalars. Keep the original text alongside the ink.
            if let Some(scale) = recording_scale.filter(|_| !decorative) {
                let (text_origin, widths) =
                    if let Some(positions) = shaped.pdf_scalar_positions(font, text, clusters) {
                        (origin, pdf_text::Widths::Positioned(positions))
                    } else {
                        let left = clusters
                            .iter()
                            .map(|&(_, x)| x)
                            .reduce(f64::min)
                            .unwrap_or(0.0);
                        (
                            (origin.0 + left as f32, origin.1),
                            pdf_text::Widths::Scalars(shaped.scalar_advances(font, text)),
                        )
                    };
                self.record_pdf_text(canvas, font, text, text_origin, scale, widths);
            }
            if use_outline {
                shaped.draw_outline(canvas, font, origin, paint, clusters);
            } else {
                shaped.draw(canvas, font, origin, paint, clusters);
            }
        });
    }

    fn font(&self) -> Font {
        let style = self.shared.style.borrow();
        let mut font = match self.shared.fonts.borrow().get(style.font_index) {
            Some(entry) => Font::from_typeface(entry.typeface.clone(), style.font_size_px),
            None => return Font::default(),
        };
        if style.synthetic_italic {
            font.set_skew_x(SYNTHETIC_ITALIC_SKEW);
        }
        if style.synthetic_bold {
            font.set_embolden(true);
        }
        font
    }

    /// Resolves a CSS font shorthand to a registered face and a px size.
    ///
    /// Only the parts jade emits are handled: an optional `bold`/`italic`
    /// prefix, a `<n>pt` size, and a comma-separated family list. The first
    /// family with a registered face wins, which mirrors how the measurement
    /// backend walks the stack.
    fn resolve_font(&self, descriptor: &str) -> FontChoice {
        let lower = descriptor.to_ascii_lowercase();
        let mut size_px = 16.0_f32;
        let mut families = String::new();
        let mut weight: i32 = 400;
        let mut italic = false;
        for (index, token) in descriptor.split_whitespace().enumerate() {
            let size = token
                .strip_suffix("pt")
                .and_then(|value| value.parse::<f32>().ok())
                .map(|points| points * 96.0 / 72.0)
                .or_else(|| {
                    token
                        .strip_suffix("px")
                        .and_then(|value| value.parse::<f32>().ok())
                });
            if let Some(size) = size {
                size_px = size;
                families = descriptor
                    .split_whitespace()
                    .skip(index + 1)
                    .collect::<Vec<_>>()
                    .join(" ");
                break;
            }
            match token.to_ascii_lowercase().as_str() {
                "bold" | "bolder" => weight = 700,
                "italic" | "oblique" => italic = true,
                numeric => {
                    if let Ok(value) = numeric.parse::<i32>() {
                        if (100..=900).contains(&value) {
                            weight = value;
                        }
                    }
                }
            }
        }
        if families.is_empty() && lower.contains("bold") {
            weight = 700;
        }

        let fonts = self.shared.fonts.borrow();
        let mut chain: Vec<ResolvedFont> = Vec::new();
        for family in families.split(',') {
            let name = family.trim().trim_matches('\'').trim_matches('"');
            if name.is_empty() {
                continue;
            }
            // Keep style and weight precedence, then prefer the document face
            // to an installed face. Later registrations continue to break ties.
            let matching = || {
                fonts
                    .iter()
                    .enumerate()
                    .rev()
                    .filter(|(_, entry)| entry.family.eq_ignore_ascii_case(name))
            };
            if let Some((primary, selected)) = matching().min_by_key(|(_, entry)| {
                (
                    entry.italic != italic,
                    (entry.weight as i32 - weight).abs(),
                    !entry.document_font,
                )
            }) {
                let mut push = |index, entry: &RegisteredTypeface| {
                    if chain.iter().all(|resolved| resolved.index != index) {
                        chain.push(ResolvedFont {
                            index,
                            size_px,
                            synthetic_italic: italic && !entry.italic,
                            synthetic_bold: weight >= 600 && entry.weight < 600,
                        });
                    }
                };
                push(primary, selected);
                if selected.document_font {
                    for (index, entry) in matching().filter(|(index, entry)| {
                        *index != primary
                            && entry.italic == selected.italic
                            && entry.weight == selected.weight
                    }) {
                        push(index, entry);
                    }
                }
            }
        }
        let first = chain.first().copied().unwrap_or(ResolvedFont {
            index: 0,
            size_px,
            synthetic_italic: italic,
            synthetic_bold: false,
        });
        FontChoice {
            cambria_regular: !italic
                && weight == 400
                && fonts
                    .get(first.index)
                    .is_some_and(|face| face.family.eq_ignore_ascii_case("Cambria")),
            first,
            fallbacks: Rc::from(chain.get(1..).unwrap_or(&[]).to_vec()),
            weight,
            italic,
        }
    }
}

/// Face `index` of a font collection (`.ttc`) as a font file of its own:
/// its table directory, with each table it names copied after it.
fn sfnt_from_collection(bytes: &[u8], index: usize) -> Option<Vec<u8>> {
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    let u16_at = |at: usize| -> Option<u16> {
        Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
    };
    if bytes.get(0..4)? != b"ttcf" {
        return (index == 0).then(|| bytes.to_vec());
    }
    let count = u32_at(8)? as usize;
    if index >= count {
        return None;
    }
    let start = u32_at(12 + 4 * index)? as usize;
    let tables = u16_at(start + 4)? as usize;
    let directory = 12 + 16 * tables;
    let mut out = Vec::with_capacity(directory);
    out.extend_from_slice(bytes.get(start..start + 12)?);
    out.resize(directory, 0);
    let mut head = None;
    for table in 0..tables {
        let record = start + 12 + 16 * table;
        let offset = u32_at(record + 8)? as usize;
        let length = u32_at(record + 12)? as usize;
        let data = bytes.get(offset..offset + length)?;
        let at = out.len();
        let entry = 12 + 16 * table;
        out[entry..entry + 8].copy_from_slice(&bytes[record..record + 8]);
        out[entry + 8..entry + 12].copy_from_slice(&u32::try_from(at).ok()?.to_be_bytes());
        out[entry + 12..entry + 16].copy_from_slice(&(length as u32).to_be_bytes());
        out.extend_from_slice(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        if &out[entry..entry + 4] == b"head"
            && (length < 12 || head.replace((entry, at, out.len())).is_some())
        {
            return None;
        }
    }

    if let Some((entry, start, end)) = head {
        // Rebuilding the directory changes the standalone font checksum.
        // The head table's directory checksum is computed with this field zeroed.
        out[start + 8..start + 12].fill(0);
        let checksum = sfnt_checksum(&out[start..end]);
        out[entry + 4..entry + 8].copy_from_slice(&checksum.to_be_bytes());
        let adjustment = 0xB1B0AFBA_u32.wrapping_sub(sfnt_checksum(&out));
        out[start + 8..start + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    Some(out)
}

/// Sums the big-endian words of a four-byte-padded SFNT table or font.
fn sfnt_checksum(bytes: &[u8]) -> u32 {
    bytes.as_chunks::<4>().0.iter().fold(0_u32, |sum, &word| {
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// A face for a CSS font shorthand: which registered face, at what px size,
/// and the style it has to synthesise.
#[derive(Clone, Copy)]
struct ResolvedFont {
    index: usize,
    size_px: f32,
    synthetic_italic: bool,
    synthetic_bold: bool,
}

/// What a CSS font shorthand resolves to: the face of its first family that
/// is registered, the faces of the later ones, and the weight and style asked.
#[derive(Clone)]
struct FontChoice {
    cambria_regular: bool,
    first: ResolvedFont,
    fallbacks: Rc<[ResolvedFont]>,
    weight: i32,
    italic: bool,
}

/// Parses the CSS colour strings jade emits: `#rgb`, `#rrggbb`, `#rrggbbaa`,
/// and `rgb()` / `rgba()`. Anything unrecognised paints opaque black rather
/// than failing, matching how a browser treats an invalid style assignment as
/// a no-op rather than an error.
fn parse_css_color(value: &str) -> Color4f {
    let text = value.trim();
    if let Some(hex) = text.strip_prefix('#') {
        let expand = |c: u8| -> f32 {
            let digit = (c as char).to_digit(16).unwrap_or(0) as f32;
            digit / 15.0
        };
        let bytes = hex.as_bytes();
        let channel = |pair: &[u8]| -> f32 {
            u8::from_str_radix(std::str::from_utf8(pair).unwrap_or("0"), 16).unwrap_or(0) as f32
                / 255.0
        };
        return match bytes.len() {
            3 => Color4f::new(expand(bytes[0]), expand(bytes[1]), expand(bytes[2]), 1.0),
            6 => Color4f::new(
                channel(&bytes[0..2]),
                channel(&bytes[2..4]),
                channel(&bytes[4..6]),
                1.0,
            ),
            8 => Color4f::new(
                channel(&bytes[0..2]),
                channel(&bytes[2..4]),
                channel(&bytes[4..6]),
                channel(&bytes[6..8]),
            ),
            _ => Color4f::new(0.0, 0.0, 0.0, 1.0),
        };
    }
    if let Some(inner) = text
        .strip_prefix("rgba(")
        .or_else(|| text.strip_prefix("rgb("))
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let parts: Vec<f32> = inner
            .split(',')
            .filter_map(|part| part.trim().parse::<f32>().ok())
            .collect();
        if parts.len() >= 3 {
            return Color4f::new(
                parts[0] / 255.0,
                parts[1] / 255.0,
                parts[2] / 255.0,
                parts.get(3).copied().unwrap_or(1.0),
            );
        }
    }
    Color4f::new(0.0, 0.0, 0.0, 1.0)
}

/// Splits a device-space extent into the partially covered end pixels and
/// fully covered interior, preserving the same coverage as an AA rectangle.
fn pdf_rect_axis_spans(start: f32, end: f32) -> Vec<(f32, f32, f32)> {
    let first = start.floor();
    let last = end.ceil();
    if last - first <= 1.0 {
        return vec![(first, last, end - start)];
    }
    let mut spans = Vec::with_capacity(3);
    let inside_start = start.ceil();
    let inside_end = end.floor();
    if inside_start > start {
        spans.push((first, inside_start, inside_start - start));
    }
    if inside_end > inside_start {
        spans.push((inside_start, inside_end, 1.0));
    }
    if end > inside_end {
        spans.push((inside_end, last, end - inside_end));
    }
    spans
}

impl Painter for SkiaPainter {
    fn registered_font_families(&self) -> Option<Vec<String>> {
        Some(
            self.shared
                .fonts
                .borrow()
                .iter()
                .map(|face| face.family.clone())
                .collect(),
        )
    }
    fn set_structure_node(&self, node: i32) {
        // Only a vector recording keeps the marks: a raster one draws its
        // page as a picture.
        let vector = matches!(
            &*self.shared.surface.borrow(),
            PaintSurface::Recording {
                raster_scale: None,
                picture: None,
                ..
            }
        );
        if vector {
            self.with_canvas(|canvas| skia_safe::pdf::set_node_id(canvas, node));
        }
    }

    fn draw_image(
        &self,
        image: jade_painter::ImageSource<'_>,
        source: Option<[f64; 4]>,
        destination: jade_painter::ImageRect,
    ) -> Result<bool, Self::Error> {
        let cached = self.shared.images.borrow().get(image.key).cloned();
        let decoded = cached.or_else(|| {
            let decoded = skia_safe::Image::from_encoded(skia_safe::Data::new_copy(image.bytes))?;
            self.shared
                .images
                .borrow_mut()
                .insert(image.key.to_string(), decoded.clone());
            Some(decoded)
        });
        Ok(if let Some(decoded) = decoded {
            self.draw_decoded_image(
                &decoded,
                source,
                destination.x,
                destination.y,
                destination.width,
                destination.height,
            )
        } else {
            self.draw_svg_image_rect(
                image.bytes,
                source,
                destination.x,
                destination.y,
                destination.width,
                destination.height,
            )
        })
    }

    type Error = Infallible;

    fn save(&self) {
        self.shared
            .stack
            .borrow_mut()
            .push(self.shared.style.borrow().clone());
        self.with_canvas(|canvas| {
            canvas.save();
        });
    }

    fn restore(&self) {
        if let Some(style) = self.shared.stack.borrow_mut().pop() {
            *self.shared.style.borrow_mut() = style;
        }
        self.with_canvas(|canvas| {
            canvas.restore();
        });
    }

    fn translate(&self, x: f64, y: f64) -> Result<(), Self::Error> {
        self.with_canvas(|canvas| {
            canvas.translate((x as f32, y as f32));
        });
        Ok(())
    }

    fn scale(&self, x: f64, y: f64) -> Result<(), Self::Error> {
        if self.shared.text_output_dpi.get().is_some()
            && x.is_sign_negative() != y.is_sign_negative()
        {
            let mut style = self.shared.style.borrow_mut();
            style.print_rotation_deg = -style.print_rotation_deg;
        }
        self.with_canvas(|canvas| {
            canvas.scale((x as f32, y as f32));
        });
        Ok(())
    }

    fn rotate(&self, angle: f64) -> Result<(), Self::Error> {
        // Canvas rotates in radians, Skia in degrees.
        if self.shared.text_output_dpi.get().is_some() {
            self.shared.style.borrow_mut().print_rotation_deg += angle.to_degrees();
        }
        self.with_canvas(|canvas| {
            canvas.rotate(angle.to_degrees() as f32, None);
        });
        Ok(())
    }

    fn with_text_box_layer<T>(
        &self,
        [x, y, width, height]: [f64; 4],
        draw: impl FnOnce() -> T,
    ) -> T {
        // On Windows a shape rotated by a non-integral number of quarter
        // turns is printed as a 200 dpi image. Preserve the original story
        // for layout, editing, and ordinary vector and raster surfaces.
        let angle = self.shared.style.borrow().print_rotation_deg;
        if (angle - (angle / 90.0).round() * 90.0).abs() < 1e-8 {
            return draw();
        }
        self.with_text_scene_layer([x, y, width, height], draw)
    }

    fn with_text_scene_layer<T>(
        &self,
        [x, y, width, height]: [f64; 4],
        draw: impl FnOnce() -> T,
    ) -> T {
        // Both oblique text boxes and upright DrawingML text scenes
        // are emitted as 200 dpi images by the Windows print target.
        if self.shared.text_output_dpi.get().is_none()
            || !matches!(
                &*self.shared.surface.borrow(),
                PaintSurface::Recording {
                    raster_scale: None,
                    ..
                }
            )
        {
            return draw();
        }
        let scale = 200.0 / 96.0;
        let w = (width * scale).round() as i32;
        let h = (height * scale).round() as i32;
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 16 * 1024 * 1024 {
            return draw();
        }
        let Some(mut layer) = surfaces::raster_n32_premul((w, h)) else {
            return draw();
        };
        let canvas = layer.canvas();
        canvas.clear(Color::TRANSPARENT);
        canvas.scale(((w as f64 / width) as f32, (h as f64 / height) as f32));
        canvas.translate((-(x as f32), -(y as f32)));
        // An empty layer has no text pixels. Do not emit a
        // transparent image over the vector outline in that case.
        let before = layer.generation_id();
        let parent = self.shared.surface.replace(PaintSurface::Raster(layer));
        let result = draw();
        if let PaintSurface::Raster(mut layer) = self.shared.surface.replace(parent) {
            if layer.generation_id() == before {
                return result;
            }
            let image = layer.image_snapshot();
            let rect = Rect::from_xywh(x as f32, y as f32, width as f32, height as f32);
            self.with_canvas(|canvas| {
                canvas.draw_image_rect(&image, None, rect, &Paint::default());
            });
        }
        result
    }

    fn set_fill_style_str(&self, value: &str) {
        self.shared.style.borrow_mut().fill = parse_css_color(value);
    }

    fn set_stroke_style_str(&self, value: &str) {
        self.shared.style.borrow_mut().stroke = parse_css_color(value);
    }

    fn set_line_width(&self, width: f64) {
        self.shared.style.borrow_mut().line_width = width as f32;
    }

    fn set_global_alpha(&self, alpha: f64) {
        self.shared.style.borrow_mut().global_alpha = alpha as f32;
    }

    fn set_line_dash(&self, segments: &[f64]) {
        self.shared.style.borrow_mut().dash = segments.iter().map(|value| *value as f32).collect();
    }

    fn set_shadow_color(&self, value: &str) {
        self.shared.style.borrow_mut().shadow_color = parse_css_color(value);
    }

    fn set_shadow_blur(&self, value: f64) {
        self.shared.style.borrow_mut().shadow_blur = value as f32;
    }

    fn set_shadow_offset_x(&self, value: f64) {
        self.shared.style.borrow_mut().shadow_offset.0 = value as f32;
    }

    fn set_shadow_offset_y(&self, value: f64) {
        self.shared.style.borrow_mut().shadow_offset.1 = value as f32;
    }

    fn set_blur_filter(&self, radius_px: f64) {
        self.shared.style.borrow_mut().blur_filter = radius_px as f32;
    }

    fn set_font(&self, value: &str) {
        let (descriptor, choice) = {
            // A page repeatedly switches between a small set of fonts. Keep
            // the cache bounded for documents with many distinct descriptors.
            const MAX_FONT_CHOICES: usize = 128;
            let mut choices = self.shared.font_choices.borrow_mut();
            if let Some((descriptor, choice)) = choices.get_key_value(value) {
                (Rc::clone(descriptor), choice.clone())
            } else {
                let descriptor = Rc::from(value);
                let choice = self.resolve_font(value);
                if choices.len() < MAX_FONT_CHOICES {
                    choices.insert(Rc::clone(&descriptor), choice.clone());
                }
                (descriptor, choice)
            }
        };
        let mut style = self.shared.style.borrow_mut();
        style.font_index = choice.first.index;
        style.font_size_px = choice.first.size_px;
        style.synthetic_italic = choice.first.synthetic_italic;
        style.synthetic_bold = choice.first.synthetic_bold;
        style.font_fallbacks = choice.fallbacks;
        style.requested_weight = choice.weight;
        style.requested_italic = choice.italic;
        style.font_descriptor = descriptor;
        style.cambria_regular = choice.cambria_regular;
    }

    fn set_text_baseline(&self, value: &str) {
        self.shared.style.borrow_mut().text_baseline = TextBaseline::parse(value);
    }

    fn text_output_dpi(&self) -> Option<f64> {
        self.shared.text_output_dpi.get()
    }

    fn is_vector_output(&self) -> bool {
        matches!(
            &*self.shared.surface.borrow(),
            PaintSurface::Recording {
                raster_scale: None,
                ..
            }
        )
    }

    fn supports_font_glyphs(&self) -> bool {
        self.is_vector_output()
    }

    fn try_fill_font_glyph(
        &self,
        text: &str,
        program: &FontProgram,
        glyph: u16,
        font_units_scale: f64,
        origin: (f64, f64),
    ) -> Result<bool, Self::Error> {
        let mut chars = text.chars();
        let Some(character) = chars.next().filter(|_| chars.next().is_none()) else {
            return Ok(false);
        };
        if !self.supports_font_glyphs()
            || glyph == 0
            || !font_units_scale.is_finite()
            || font_units_scale <= 0.0
            || !origin.0.is_finite()
            || !origin.1.is_finite()
        {
            return Ok(false);
        }
        let mut font = self.font();
        let typeface = font.typeface();
        if typeface.unichar_to_glyph(character as i32) != glyph {
            return Ok(false);
        }
        let id = typeface.unique_id();
        let mut verified = self.shared.outline_text_programs.borrow_mut();
        let matches = match verified.get(&id) {
            Some((cached, matches))
                if cached.face_index == program.face_index
                    && std::sync::Arc::ptr_eq(&cached.bytes, &program.bytes) =>
            {
                *matches
            }
            _ => {
                let matches = Self::matches_font_program(&typeface, program);
                if verified.len() >= 32 {
                    verified.clear();
                }
                verified.insert(id, (program.clone(), matches));
                matches
            }
        };
        drop(verified);
        if !matches {
            return Ok(false);
        }
        let Some(units_per_em) = typeface.units_per_em() else {
            return Ok(false);
        };
        font.set_size((font_units_scale * f64::from(units_per_em)) as f32);
        font.set_skew_x(0.0);
        font.set_embolden(false);
        self.draw_glyphs(
            text,
            &[glyph],
            &font,
            (origin.0 as f32, origin.1 as f32),
            &self.fill_paint(),
            None,
        );
        Ok(true)
    }

    fn supports_outline_text(&self) -> bool {
        matches!(
            &*self.shared.surface.borrow(),
            PaintSurface::Recording { .. }
        )
    }

    fn record_outline_text(&self, text: &str, metrics: OutlineText) {
        let editor_scale = match &*self.shared.surface.borrow() {
            PaintSurface::Recording { raster_scale, .. } => *raster_scale,
            PaintSurface::Raster(_) => return,
        };
        if text.trim().is_empty() || text.chars().any(char::is_control) {
            return;
        }
        let origin = (metrics.origin.0 as f32, metrics.origin.1 as f32);
        let size = metrics.font_size as f32;
        let advance = metrics.advance as f32;
        let [left, top, right, bottom] = metrics.ink_bounds.map(|value| value as f32);
        let ascent = (-top).max(0.0);
        let descent = bottom.max(0.0);
        if size <= 0.0
            || advance < 0.0
            || left >= right
            || top >= bottom
            || ![origin.0, origin.1, size, advance, left, top, right, bottom]
                .iter()
                .all(|value| value.is_finite())
            || ![advance, ascent, descent]
                .iter()
                .all(|value| (value / size * 1000.0).is_finite())
        {
            return;
        }
        let bounds = Rect::new(left, top, right, bottom).with_offset(origin);
        self.with_canvas(|canvas| {
            let transform = Self::pdf_text_transform(canvas, origin, editor_scale);
            if !bounds.is_finite()
                || canvas.quick_reject(&bounds)
                || !transform.iter().all(|value| value.is_finite())
            {
                return;
            }
            self.shared
                .effect_text
                .borrow_mut()
                .push(pdf_text::RecordedText {
                    text: text.to_owned(),
                    postscript_name: None,
                    font_size: size,
                    widths: pdf_text::Widths::Cluster(advance),
                    ascent,
                    descent,
                    transform,
                });
        });
    }

    fn fill_scaled_scalar(
        &self,
        scalar: char,
        x: f64,
        y: f64,
        scale_x: f64,
    ) -> Result<(), Self::Error> {
        let mut bytes = [0; 4];
        let text = scalar.encode_utf8(&mut bytes);
        let mut font = self.font_covering(text);
        let paint = self.fill_paint();
        let scale = font.scale_x() * scale_x as f32;
        font.set_scale_x(scale);
        self.shared
            .fill_text_calls
            .set(self.shared.fill_text_calls.get() + 1);
        // Keep the original point origin through PDF serialization.
        // Scaling the canvas and dividing x first can shift a glyph by one ulp.
        if self.record_text_in_points(&paint) {
            self.draw_at_point(text, &font, (x, y), &paint, None);
        } else {
            self.draw_text(text, &font, x as f32, self.baseline_y(&font, y), &paint);
        }
        Ok(())
    }

    fn fill_text(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        self.shared
            .fill_text_calls
            .set(self.shared.fill_text_calls.get() + 1);
        let paint = self.fill_paint();
        self.draw_segments(text, x, y, &paint);
        Ok(())
    }

    #[cfg(target_os = "windows")]
    fn try_fill_glyph_run_batch(
        &self,
        text: &str,
        x_positions: &[f64],
        y: f64,
    ) -> Result<bool, Self::Error> {
        const MAX_GLYPHS: usize = 128;
        let count = x_positions.len();
        if !self.positioned_glyph_batch || !(4..=MAX_GLYPHS).contains(&count) || !y.is_finite() {
            return Ok(false);
        }

        let mut points = [Point::default(); MAX_GLYPHS];
        let points = &mut points[..count];
        let mut chars = text.chars();
        for (point, &x) in points.iter_mut().zip(x_positions) {
            let x = x as f32;
            let Some(ch) = chars.next() else {
                return Ok(false);
            };
            if !x.is_finite()
                || !matches!(
                    ch,
                    ' '..='~'
                        | '\u{00a0}'..='\u{024f}'
                        | '\u{3000}'..='\u{303f}'
                        | '\u{3041}'..='\u{3096}'
                        | '\u{30a1}'..='\u{30fa}'
                        | '\u{3400}'..='\u{4dbf}'
                        | '\u{4e00}'..='\u{9fff}'
                )
            {
                return Ok(false);
            }
            *point = Point::new(x, 0.0);
        }
        if chars.next().is_some() {
            return Ok(false);
        }

        let mut target = self.shared.surface.borrow_mut();
        let PaintSurface::Raster(surface) = &mut *target else {
            return Ok(false);
        };
        let style = self.shared.style.borrow();
        if style.decorative_text
            || style.decorative_text_path
            || self.shared.preserve_clipped_pdf_text.get()
        {
            return Ok(false);
        }
        drop(style);
        let paint = self.fill_paint();
        if paint.alpha_f() != 1.0 || paint.image_filter().is_some() || paint.mask_filter().is_some()
        {
            return Ok(false);
        }
        let font = self.font();
        let y = self.baseline_y(&font, y);
        let mut glyphs = [0; MAX_GLYPHS];
        let glyphs = &mut glyphs[..count];
        if !y.is_finite() || font.str_to_glyphs(text, glyphs) != count || glyphs.contains(&0) {
            return Ok(false);
        }

        let canvas = surface.canvas();
        let Some([a, b, c, d, e, f]) = canvas.local_to_device_as_3x3().to_affine() else {
            return Ok(false);
        };
        if !a.is_finite()
            || a <= 0.0
            || a != d
            || b != 0.0
            || c != 0.0
            || !e.is_finite()
            || !f.is_finite()
        {
            return Ok(false);
        }
        canvas.draw_glyphs_at(glyphs, &points[..], (0.0, y), &font, &paint);
        self.shared
            .fill_text_calls
            .set(self.shared.fill_text_calls.get() + count as u64);
        Ok(true)
    }

    fn fill_upright_text(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        // Single-grapheme cells that shape to one glyph retain layout's column origin.
        if text.graphemes(true).count() != 1 {
            return self.fill_text(text, x, y);
        }
        let font = self.font_covering(text);
        let Some(glyph) = Self::upright_glyph(&font, text) else {
            return self.fill_text(text, x, y);
        };
        let cluster = text
            .chars()
            .nth(1)
            .filter(|&ch| is_ideographic_variation_selector(ch))
            .map(|_| ClusterGlyph::Variation(glyph));
        self.shared
            .fill_text_calls
            .set(self.shared.fill_text_calls.get() + 1);
        self.draw_glyphs(
            text,
            &[glyph],
            &font,
            (x as f32, self.baseline_y(&font, y)),
            &self.fill_paint(),
            cluster,
        );
        Ok(())
    }

    fn try_fill_shaped_text(
        &self,
        text: &str,
        clusters: &[(usize, f64)],
        y: f64,
    ) -> Result<bool, Self::Error> {
        self.shared
            .fill_text_calls
            .set(self.shared.fill_text_calls.get() + 1);
        Ok(self.fill_shaped(text, clusters, y))
    }

    fn stroke_text(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        let paint = self.stroke_paint();
        self.draw_segments(text, x, y, &paint);
        Ok(())
    }

    fn stroke_text_as_path(
        &self,
        text: &str,
        x: f64,
        y: f64,
        join: TextStrokeJoin,
    ) -> Result<(), Self::Error> {
        let previous = self.shared.style.borrow().stroke_text_paths;
        self.shared.style.borrow_mut().stroke_text_paths = true;
        let mut paint = self.stroke_paint();
        paint.set_stroke_join(match join {
            TextStrokeJoin::Miter => skia_safe::paint::Join::Miter,
            TextStrokeJoin::Round => skia_safe::paint::Join::Round,
        });
        self.draw_segments(text, x, y, &paint);
        self.shared.style.borrow_mut().stroke_text_paths = previous;
        Ok(())
    }

    fn fill_text_decoration(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        self.fill_decoration(text, x, y, false)
    }

    fn supports_text_decoration_paths(&self) -> bool {
        matches!(
            &*self.shared.surface.borrow(),
            PaintSurface::Recording {
                raster_scale: None,
                ..
            }
        )
    }

    fn fill_text_decoration_path(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        self.fill_decoration(text, x, y, true)
    }

    fn measure_windows_pdf_ascii_widths(
        &self,
        text: &str,
    ) -> Result<Option<Vec<f64>>, Self::Error> {
        #[cfg(target_os = "windows")]
        {
            Ok(windows_pdf_metrics::widths(&self.font().typeface(), text))
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(Self::nominal_arial_pdf_widths(
                &self.font().typeface(),
                text,
            ))
        }
    }

    fn measure_text_width(&self, text: &str) -> Result<f64, Self::Error> {
        let paint = self.fill_paint();
        let text = jade_painter::bidi::VisualText::new(text);
        Ok(text
            .iter()
            .flat_map(|run| self.segments(run))
            .map(|TextSegment { font, text, glyph }| {
                f64::from(if let Some(glyph) = glyph {
                    glyph.advance(&font, &paint)
                } else {
                    contextual_text::shape(&font, text).map_or_else(
                        || font.measure_str(text, Some(&paint)).0,
                        |shaped| shaped.advance(&font),
                    )
                })
            })
            .sum())
    }

    fn measure_upright_vertical_advance(&self, text: &str) -> Result<Option<f64>, Self::Error> {
        if text.graphemes(true).count() != 1 {
            return Ok(None);
        }
        let font = self.font_covering(text);
        let Some(data) = Self::shaping_data(&font.typeface()) else {
            return Ok(None);
        };
        let Ok(face) = rustybuzz::ttf_parser::Face::parse(&data.0, data.1) else {
            return Ok(None);
        };
        let advance = Self::upright_glyph(&font, text)
            .map(rustybuzz::ttf_parser::GlyphId)
            .and_then(|glyph| face.glyph_ver_advance(glyph));
        Ok(advance.filter(|advance| *advance > 0).map(|advance| {
            f64::from(advance) * f64::from(font.size()) / f64::from(face.units_per_em())
        }))
    }

    fn measure_upright_vertical_origin(&self, text: &str) -> Result<Option<f64>, Self::Error> {
        if text.graphemes(true).count() != 1 {
            return Ok(None);
        }
        let font = self.font_covering(text);
        let Some(data) = Self::shaping_data(&font.typeface()) else {
            return Ok(None);
        };
        let Ok(face) = rustybuzz::ttf_parser::Face::parse(&data.0, data.1) else {
            return Ok(None);
        };
        // A blank glyph has no box; its cell has nothing to place.
        let origin = Self::upright_glyph(&font, text)
            .map(rustybuzz::ttf_parser::GlyphId)
            .and_then(|glyph| {
                face.glyph_y_origin(glyph).map(i32::from).or_else(|| {
                    let bearing = face.glyph_ver_side_bearing(glyph)?;
                    let top = face.glyph_bounding_box(glyph)?.y_max;
                    Some(i32::from(bearing) + i32::from(top))
                })
            });
        Ok(origin.map(|origin| {
            f64::from(origin) * f64::from(font.size()) / f64::from(face.units_per_em())
        }))
    }

    /// Mirrors what Chromium's canvas reports.
    ///
    /// The font bounding box comes from the face's `hhea` ascender and
    /// descender with **each half rounded to a whole pixel independently** —
    /// rounding the sum gives a different answer, and Chromium rounds the
    /// halves. The actual bounding box is the ink extent of this particular
    /// string, which Skia returns alongside the advance.
    fn measure_text_metrics(&self, text: &str) -> Result<TextMetrics, Self::Error> {
        let font = self.font();
        let paint = self.fill_paint();
        // Each segment in its face, its ink box at its pen position.
        let (mut width, mut top, mut bottom, mut right) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
        let mut left = f32::INFINITY;
        let text = jade_painter::bidi::VisualText::new(text);
        for TextSegment {
            font: segment_font,
            text: run,
            glyph,
        } in text.iter().flat_map(|run| self.segments(run))
        {
            let (advance, ink) = match glyph {
                Some(ClusterGlyph::Color(glyph)) => {
                    let ink = segment_font.measure_text(&[glyph.id][..], Some(&paint)).1;
                    (glyph.advance, ink.with_offset((0.0, -glyph.baseline_shift)))
                }
                Some(ClusterGlyph::Variation(id)) => {
                    segment_font.measure_text(&[id][..], Some(&paint))
                }
                None => contextual_text::shape(&segment_font, run).map_or_else(
                    || segment_font.measure_str(run, Some(&paint)),
                    |shaped| {
                        (
                            shaped.advance(&segment_font),
                            shaped.bounds(&segment_font, &paint),
                        )
                    },
                ),
            };
            top = top.min(ink.top);
            bottom = bottom.max(ink.bottom);
            right = right.max(width + ink.right);
            if !ink.is_empty() {
                left = left.min(width + ink.left);
            }
            width += advance;
        }
        let (_, metrics) = font.metrics();
        Ok(TextMetrics {
            width: width as f64,
            // Skia reports the ascent as a negative offset from the baseline.
            font_bounding_box_ascent: (-metrics.ascent).round() as f64,
            font_bounding_box_descent: metrics.descent.round() as f64,
            actual_bounding_box_ascent: (-top) as f64,
            actual_bounding_box_descent: bottom as f64,
            actual_bounding_box_left: if left.is_finite() { -left as f64 } else { 0.0 },
            actual_bounding_box_right: right as f64,
        })
    }

    fn fill_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        let paint = self.fill_paint();
        let recording = matches!(
            *self.shared.surface.borrow(),
            PaintSurface::Recording {
                raster_scale: None,
                ..
            }
        );
        self.with_canvas(|canvas| {
            let rect = Rect::from_xywh(x as f32, y as f32, width as f32, height as f32);
            let matrix = canvas.local_to_device_as_3x3();
            if recording
                && matrix.rect_stays_rect()
                && !rect.is_empty()
                && paint.image_filter().is_none()
                && paint.mask_filter().is_none()
            {
                // PDF readers can snap opaque fractional rectangles to whole
                // pixels, erasing a table border beneath a paragraph background.
                // Encode the live Skia painter's pixel coverage at each edge as
                // opacity on integer device rectangles. Interiors remain vector
                // fills; text, paths and transformed/effect drawing are untouched.
                let device = matrix.map_rect(rect).0;
                let xs = pdf_rect_axis_spans(device.left, device.right);
                let ys = pdf_rect_axis_spans(device.top, device.bottom);
                canvas.save();
                canvas.reset_matrix();
                for (left, right, x_coverage) in &xs {
                    for (top, bottom, y_coverage) in &ys {
                        let mut covered = paint.clone();
                        covered.set_anti_alias(false);
                        covered.set_alpha_f(paint.alpha_f() * x_coverage * y_coverage);
                        canvas.draw_rect(Rect::new(*left, *top, *right, *bottom), &covered);
                    }
                }
                canvas.restore();
            } else {
                canvas.draw_rect(rect, &paint);
            }
        });
    }

    fn stroke_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        // Deliberately not the current path: canvas `strokeRect` leaves any
        // path being built untouched.
        let paint = self.stroke_paint();
        self.with_canvas(|canvas| {
            canvas.draw_rect(
                Rect::from_xywh(x as f32, y as f32, width as f32, height as f32),
                &paint,
            );
        });
    }

    fn fill_horizontal_gradient_rect(
        &self,
        rect: jade_painter::ImageRect,
        start: [u8; 4],
        end: [u8; 4],
    ) -> Result<(), Self::Error> {
        if rect.width <= 0.0 || rect.height <= 0.0 {
            return Ok(());
        }
        let colors = [start, end].map(|color| {
            let [r, g, b] = if self.shared.dark_paper.get() {
                jade_painter::paper::to_dark_paper_u8([color[0], color[1], color[2]])
            } else {
                [color[0], color[1], color[2]]
            };
            skia_safe::Color::from_argb(color[3], r, g, b)
        });
        if let Some(shader) = skia_safe::Shader::linear_gradient(
            (
                (rect.x as f32, rect.y as f32),
                ((rect.x + rect.width) as f32, rect.y as f32),
            ),
            colors.as_slice(),
            None,
            skia_safe::TileMode::Clamp,
            None,
            None,
        ) {
            let mut paint = self.fill_paint();
            paint.set_shader(shader);
            paint.set_alpha_f(self.shared.style.borrow().global_alpha);
            self.with_canvas(|canvas| {
                canvas.draw_rect(
                    Rect::from_xywh(
                        rect.x as f32,
                        rect.y as f32,
                        rect.width as f32,
                        rect.height as f32,
                    ),
                    &paint,
                );
            });
        }
        Ok(())
    }

    fn clear_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        let mut paint = Paint::new(self.paper(), None);
        paint.set_blend_mode(skia_safe::BlendMode::Src);
        self.with_canvas(|canvas| {
            canvas.draw_rect(
                Rect::from_xywh(x as f32, y as f32, width as f32, height as f32),
                &paint,
            );
        });
    }

    fn begin_path(&self) {
        *self.shared.path.borrow_mut() = Path::new();
    }

    fn close_path(&self) {
        self.shared.path.borrow_mut().close();
    }

    fn move_to(&self, x: f64, y: f64) {
        self.shared.path.borrow_mut().move_to((x as f32, y as f32));
    }

    fn line_to(&self, x: f64, y: f64) {
        let mut path = self.shared.path.borrow_mut();
        // Canvas treats `lineTo` with no current point as `moveTo`.
        if path.is_empty() {
            path.move_to((x as f32, y as f32));
        } else {
            path.line_to((x as f32, y as f32));
        }
    }

    fn rect(&self, x: f64, y: f64, width: f64, height: f64) {
        self.shared.path.borrow_mut().add_rect(
            Rect::from_xywh(x as f32, y as f32, width as f32, height as f32),
            None,
        );
    }

    fn arc(
        &self,
        x: f64,
        y: f64,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
    ) -> Result<(), Self::Error> {
        self.ellipse(x, y, radius, radius, 0.0, start_angle, end_angle)
    }

    fn quadratic_curve_to(&self, cp_x: f64, cp_y: f64, x: f64, y: f64) {
        self.shared
            .path
            .borrow_mut()
            .quad_to((cp_x as f32, cp_y as f32), (x as f32, y as f32));
    }

    fn bezier_curve_to(&self, cp1_x: f64, cp1_y: f64, cp2_x: f64, cp2_y: f64, x: f64, y: f64) {
        self.shared.path.borrow_mut().cubic_to(
            (cp1_x as f32, cp1_y as f32),
            (cp2_x as f32, cp2_y as f32),
            (x as f32, y as f32),
        );
    }

    fn ellipse(
        &self,
        x: f64,
        y: f64,
        radius_x: f64,
        radius_y: f64,
        rotation: f64,
        start_angle: f64,
        end_angle: f64,
    ) -> Result<(), Self::Error> {
        self.ellipse_with_anticlockwise(
            x,
            y,
            radius_x,
            radius_y,
            rotation,
            start_angle,
            end_angle,
            false,
        )
    }

    fn ellipse_with_anticlockwise(
        &self,
        x: f64,
        y: f64,
        radius_x: f64,
        radius_y: f64,
        rotation: f64,
        start_angle: f64,
        end_angle: f64,
        anticlockwise: bool,
    ) -> Result<(), Self::Error> {
        let oval = Rect::from_xywh(
            (x - radius_x) as f32,
            (y - radius_y) as f32,
            (radius_x * 2.0) as f32,
            (radius_y * 2.0) as f32,
        );
        let start = start_angle.to_degrees();
        let sweep = (end_angle - start_angle).to_degrees();
        let sweep = if !anticlockwise && sweep >= 360.0 {
            360.0
        } else if anticlockwise && sweep <= -360.0 {
            -360.0
        } else if anticlockwise {
            -(-sweep).rem_euclid(360.0)
        } else {
            sweep.rem_euclid(360.0)
        };
        // Skia's `arcTo` treats the sweep modulo 360, so a full turn would
        // collapse to a single point; split it into two half turns instead.
        let add_arc = |path: &mut Path| {
            if sweep.abs() >= 360.0 {
                let half = sweep / 2.0;
                path.arc_to(oval, start as f32, half as f32, false);
                path.arc_to(oval, (start + half) as f32, half as f32, false);
            } else {
                path.arc_to(oval, start as f32, sweep as f32, false);
            }
        };
        let mut path = self.shared.path.borrow_mut();
        if rotation == 0.0 {
            add_arc(&mut path);
        } else {
            // Build the unrotated arc, then rotate it about the centre.
            // `Extend` joins it to the current point with a line, as canvas does.
            let mut arc = Path::new();
            add_arc(&mut arc);
            let matrix =
                Matrix::rotate_deg_pivot(rotation.to_degrees() as f32, (x as f32, y as f32));
            path.add_path_matrix(&arc, &matrix, AddPathMode::Extend);
        }
        Ok(())
    }

    fn fill(&self) {
        let paint = self.fill_paint();
        let path = self.shared.path.borrow().clone();
        self.with_canvas(|canvas| {
            canvas.draw_path(&path, &paint);
        });
    }

    fn stroke(&self) {
        let paint = self.stroke_paint();
        let path = self.shared.path.borrow().clone();
        self.with_canvas(|canvas| {
            canvas.draw_path(&path, &paint);
        });
    }

    fn clip(&self) {
        let path = self.shared.path.borrow().clone();
        self.with_canvas(|canvas| {
            if self.shared.preserve_clipped_pdf_text.get() {
                // Only exact axis-aligned rectangular clips are retained.
                // Unsupported clip shapes keep Skia's original behavior.
                let mapped = path.is_rect().and_then(|(rect, _, _)| {
                    let [a, b, c, d, e, f] = canvas.local_to_device_as_3x3().to_affine()?;
                    if b != 0.0 || c != 0.0 {
                        return None;
                    }
                    let x0 = a * rect.left() + e;
                    let x1 = a * rect.right() + e;
                    let y0 = d * rect.top() + f;
                    let y1 = d * rect.bottom() + f;
                    Some(Rect::from_ltrb(
                        x0.min(x1),
                        y0.min(y1),
                        x0.max(x1),
                        y0.max(y1),
                    ))
                });
                let mut style = self.shared.style.borrow_mut();
                style.pdf_rect_clip = style.pdf_rect_clip.zip(mapped).map(|(old, next)| {
                    let left = old.left().max(next.left());
                    let top = old.top().max(next.top());
                    Rect::from_ltrb(
                        left,
                        top,
                        old.right().min(next.right()).max(left),
                        old.bottom().min(next.bottom()).max(top),
                    )
                });
            }
            // A mask rounds colours differently from the rectangle it stands
            // for, so whole pixels are clipped as a region.
            let whole_pixels = covers_whole_pixels(&path, &canvas.local_to_device_as_3x3());
            canvas.clip_path(&path, None, !whole_pixels);
        });
    }

    fn use_fill_style_for_stroke(&self) {
        let fill = self.shared.style.borrow().fill;
        self.shared.style.borrow_mut().stroke = fill;
    }
}

/// Whether every edge of `path` runs along the edges of device pixels, so that
/// no pixel is covered in part.
fn covers_whole_pixels(path: &Path, to_device: &skia_safe::Matrix) -> bool {
    let whole = |value: f32| (value - value.round()).abs() < 1e-3;
    let device = path.with_transform(to_device);
    let mut segments = skia_safe::path::Iter::new(&device, true);
    segments.all(|(verb, points)| match verb {
        skia_safe::path::Verb::Line => {
            let (from, to) = (points[0], points[1]);
            (from.x == to.x || from.y == to.y)
                && [from.x, from.y, to.x, to.y].into_iter().all(whole)
        }
        skia_safe::path::Verb::Move
        | skia_safe::path::Verb::Close
        | skia_safe::path::Verb::Done => true,
        _ => false,
    })
}

#[cfg(test)]
mod print_target_tests {
    use super::*;
    use jade_painter::capture::RoutedPainter;

    #[test]
    fn upright_text_scenes_use_the_windows_print_layer_only() {
        for windows in [false, true] {
            let painter = SkiaPainter::new_recording(100.0, 100.0).unwrap();
            if windows {
                painter.set_text_output_dpi(Some(600.0));
            }
            let routed = RoutedPainter::direct(painter.clone());
            routed.with_text_scene_layer([1.0, 1.0, 48.0, 20.0], || {
                assert_eq!(
                    matches!(&*painter.shared.surface.borrow(), PaintSurface::Raster(_)),
                    windows
                );
                routed.fill_rect(2.0, 2.0, 25.0, 8.0);
            });
            assert!(matches!(
                &*painter.shared.surface.borrow(),
                PaintSurface::Recording { .. }
            ));
        }
    }

    #[test]
    fn only_oblique_windows_print_stories_are_rasterized() {
        for (units, windows, raster, empty) in [
            (0, true, false, false),
            (1, true, true, false),
            (5_399_999, true, true, false),
            (5_400_000, true, false, false),
            (-5_400_000, true, false, false),
            (5_400_001, true, true, false),
            (1_800_000, false, false, false),
            (1_800_000, true, true, true),
        ] {
            let painter = SkiaPainter::new_recording(160.0, 160.0).unwrap();
            if windows {
                painter.set_text_output_dpi(Some(600.0));
            }
            let routed = RoutedPainter::direct(painter.clone());
            routed.save();
            routed.translate(60.0, 60.0).unwrap();
            routed
                .rotate((f64::from(units) / 60_000.0).to_radians())
                .unwrap();
            let bounds = [0.0, 0.0, 48.0, 12.0];
            routed.with_text_box_layer(bounds, || {
                assert_eq!(
                    matches!(&*painter.shared.surface.borrow(), PaintSurface::Raster(_)),
                    raster
                );
                if !empty {
                    routed.fill_rect(2.0, 2.0, 36.0, 7.0);
                }
            });
            routed.restore();
            routed.with_text_box_layer(bounds, || {
                assert!(matches!(
                    &*painter.shared.surface.borrow(),
                    PaintSurface::Recording { .. }
                ));
            });
            let pdf = SkiaPainter::encode_pdf(&[painter]).unwrap();
            let pdf = lopdf::Document::load_mem(&pdf).unwrap();
            let has_image = pdf.objects.values().any(|object| {
                object.as_stream().is_ok_and(|image| {
                    image
                        .dict
                        .get(b"Subtype")
                        .and_then(lopdf::Object::as_name)
                        .ok()
                        == Some(b"Image".as_slice())
                })
            });
            assert_eq!(has_image, raster && !empty, "angle {units}, empty {empty}");
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn positioned_glyph_batch_matches_individual_raster_draws() {
        let font = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf"
        ))
        .unwrap();
        let prepare = |scale| {
            let painter = SkiaPainter::new_scaled(100.0, 40.0, scale).unwrap();
            painter.register_font_bytes("Fixture", 400, &font).unwrap();
            painter.set_font("16px Fixture");
            painter.set_text_baseline("top");
            painter.translate(0.25, 1.25).unwrap();
            painter.begin_path();
            painter.rect(2.0, 2.0, 82.0, 22.0);
            painter.clip();
            painter
        };
        let text = "AV日本eéカw";
        let positions = [1.5, 9.25, 16.0, 32.125, 48.5, 56.75, 67.0, 83.625];
        for scale in [1.0, 1.25, 2.0] {
            let raster = prepare(scale);
            let batch = raster.clone().with_positioned_glyph_batch(true);
            let scalar = prepare(scale);
            let empty = raster.read_bgra_premultiplied().unwrap();
            assert!(!raster
                .try_fill_glyph_run_batch(text, &positions, 7.375)
                .unwrap());
            assert!(batch
                .try_fill_glyph_run_batch(text, &positions, 7.375)
                .unwrap());
            for ((offset, ch), x) in text.char_indices().zip(positions) {
                scalar
                    .fill_text(&text[offset..offset + ch.len_utf8()], x, 7.375)
                    .unwrap();
            }
            let actual = raster.read_bgra_premultiplied().unwrap();
            assert!(actual != empty);
            assert!(
                actual == scalar.read_bgra_premultiplied().unwrap(),
                "{scale}"
            );
        }

        let painter = prepare(1.0).with_positioned_glyph_batch(true);
        let empty = painter.read_bgra_premultiplied().unwrap();
        assert!(!painter
            .try_fill_glyph_run_batch(text, &positions[..7], 7.375)
            .unwrap());
        assert!(!painter
            .try_fill_glyph_run_batch("AV日\u{200d}eéカw", &positions, 7.375)
            .unwrap());
        assert!(!painter
            .try_fill_glyph_run_batch(text, &positions, f64::NAN)
            .unwrap());
        painter.set_global_alpha(0.5);
        assert!(!painter
            .try_fill_glyph_run_batch(text, &positions, 7.375)
            .unwrap());
        assert!(painter.read_bgra_premultiplied().unwrap() == empty);
    }

    #[test]
    fn rgba_copy_preserves_alpha_for_complete_blocks_and_tails() {
        let pixels: Vec<u8> = (0..=255).collect();
        for len in (0..=pixels.len()).step_by(4) {
            // Offset the slice too, so a pixel row need not start at a 16-byte boundary.
            for offset in 0..=(pixels.len() - len).min(3) {
                let source = &pixels[offset..offset + len];
                let expected: Vec<_> = source
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|&[red, green, blue, alpha]| [blue, green, red, alpha])
                    .collect();
                assert_eq!(copy_rgba_as_bgra(source), expected);
            }
        }
    }

    fn media_size(bytes: &[u8]) -> (f32, f32) {
        let pdf = lopdf::Document::load_mem(bytes).unwrap();
        let id = *pdf.get_pages().values().next().unwrap();
        let page = pdf.get_object(id).unwrap().as_dict().unwrap();
        let bounds = page.get(b"MediaBox").unwrap().as_array().unwrap();
        (bounds[2].as_float().unwrap(), bounds[3].as_float().unwrap())
    }

    #[test]
    fn explicit_pdf_paper_keeps_top_origin_link_coordinates() {
        let painter = SkiaPainter::new_recording(794.0, 1122.8).unwrap();
        painter
            .set_pdf_page_size_points(Some((595.56, 842.16)))
            .unwrap();
        let link = PdfLink {
            page_index: 0,
            rect: (8.0, 16.0, 24.0, 32.0),
            target: PdfLinkTarget::Uri("https://example.invalid/paper".into()),
            tooltip: None,
        };
        let bytes = SkiaPainter::encode_pdf_with_links(&[painter], &[link]).unwrap();
        let size = media_size(&bytes);
        assert!((size.0 - 595.56).abs() < 0.001 && (size.1 - 842.16).abs() < 0.001);
        let pdf = lopdf::Document::load_mem(&bytes).unwrap();
        let id = *pdf.get_pages().values().next().unwrap();
        let page = pdf.get_object(id).unwrap().as_dict().unwrap();
        let annotations = page.get(b"Annots").unwrap().as_array().unwrap();
        let annotation = pdf
            .get_object(annotations[0].as_reference().unwrap())
            .unwrap()
            .as_dict()
            .unwrap();
        let rect = annotation.get(b"Rect").unwrap().as_array().unwrap();
        for (actual, expected) in rect.iter().zip([6.0, 806.16, 24.0, 830.16]) {
            assert!((actual.as_float().unwrap() - expected).abs() < 0.001);
        }
    }

    #[test]
    fn clearing_pdf_paper_override_preserves_exact_logical_dimensions() {
        let painter = SkiaPainter::new_recording(794.0, 1122.8).unwrap();
        painter
            .set_pdf_page_size_points(Some((595.56, 842.16)))
            .unwrap();
        painter.set_pdf_page_size_points(None).unwrap();
        let bytes = SkiaPainter::encode_pdf(&[painter]).unwrap();
        let size = media_size(&bytes);
        assert!((size.0 - 595.5).abs() < 0.001 && (size.1 - 842.1).abs() < 0.001);
    }

    #[test]
    fn standalone_collection_faces_have_valid_checksums() {
        let collection = include_bytes!("../../jade-docx-layout/tests/fixtures/math-font.ttc");
        for index in [0, 1] {
            let bytes = sfnt_from_collection(collection, index).unwrap();
            let (words, remainder) = bytes.as_chunks::<4>();
            assert!(
                remainder.is_empty(),
                "standalone face {index} is not four-byte aligned"
            );
            let sum = words
                .iter()
                .copied()
                .map(u32::from_be_bytes)
                .fold(0, u32::wrapping_add);
            assert_eq!(sum, 0xB1B0AFBA, "standalone face {index}");
            let extracted = rustybuzz::ttf_parser::Face::parse(&bytes, 0).unwrap();
            let original = rustybuzz::ttf_parser::Face::parse(collection, index as u32).unwrap();
            assert_eq!(extracted.glyph_index('x'), original.glyph_index('x'));
            assert_eq!(extracted.units_per_em(), original.units_per_em());
        }
    }

    #[test]
    fn font_choices_are_reused_and_refreshed_after_registration() {
        let painter = SkiaPainter::new(8, 8).unwrap();
        let font = include_bytes!("../../jade-docx-layout/tests/fixtures/math-font.ttf");
        let face = SkiaPainter::load_typeface(font, 0).unwrap();
        painter.register_face("Fallback", 400, face.clone());
        painter.register_face("Body", 400, face.clone());
        let descriptor = "16px Body, Fallback";
        painter.set_font(descriptor);
        let first_descriptor = painter.font_descriptor();
        assert_eq!(painter.shared.style.borrow().font_index, 1);

        painter.set_font("12px Fallback");
        painter.set_font(descriptor);
        assert!(Rc::ptr_eq(&first_descriptor, &painter.font_descriptor()));

        painter
            .clone()
            .register_document_face_styled("Body", 400, false, face);
        painter.set_font(descriptor);
        let style = painter.shared.style.borrow();
        assert_eq!(style.font_index, 2);
        assert_eq!(
            style
                .font_fallbacks
                .iter()
                .map(|fallback| fallback.index)
                .collect::<Vec<_>>(),
            [1, 0]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cached_single_glyphs_match_skia_per_face() {
        let plain = include_bytes!("../../jade-docx-layout/tests/fixtures/math-font.ttf");
        let script = include_bytes!("../../jade-docx-layout/tests/fixtures/math-script-font.ttf");
        let plain = SkiaPainter::load_typeface(plain, 0).unwrap();
        let script = SkiaPainter::load_typeface(script, 0).unwrap();
        assert_eq!(plain.unichar_to_glyph('s' as i32), 0);
        assert_ne!(script.unichar_to_glyph('s' as i32), 0);
        for typeface in [&plain, &script] {
            for size in [12.0, 24.0] {
                let font = Font::from_typeface(typeface.clone(), size);
                for text in ["s", "x", "∫", "𠮷", "\u{fe0f}"] {
                    let ch = text.chars().next().unwrap();
                    assert_eq!(
                        [SkiaPainter::glyph_for_char(typeface, ch)],
                        font.str_to_glyphs_vec(text).as_slice()
                    );
                }
            }
        }
    }

    #[test]
    fn invalid_pdf_paper_dimensions_are_rejected() {
        let painter = SkiaPainter::new_recording(8.0, 8.0).unwrap();
        for width in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::MAX] {
            assert!(painter
                .set_pdf_page_size_points(Some((width, 10.0)))
                .is_err());
        }
        assert_eq!(painter.recording_size_points(), Some((6.0, 6.0)));
        assert!(SkiaPainter::new(8, 8)
            .unwrap()
            .set_pdf_page_size_points(Some((6.0, 6.0)))
            .is_err());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn missing_emoji_uses_the_native_color_glyph() {
        let painter = SkiaPainter::new(80, 80).unwrap();
        let font = include_bytes!("../../jade-docx-layout/tests/fixtures/math-font.ttf");
        painter
            .register_font_bytes("Math Fixture", 400, font)
            .unwrap();
        painter.set_font("32px 'Math Fixture'");
        assert_eq!(
            painter
                .font_covering("😇")
                .typeface()
                .unichar_to_glyph('😇' as i32),
            0
        );

        painter.fill_text("😇", 16.0, 56.0).unwrap();
        let (pixels, _, _) = painter.read_bgra_premultiplied().unwrap();
        let contains_color = pixels.chunks_exact(4).any(|pixel| {
            let [blue, green, red, alpha] = [pixel[0], pixel[1], pixel[2], pixel[3]];
            alpha > 200 && red.max(green).max(blue) - red.min(green).min(blue) > 30
        });
        assert!(contains_color, "the system emoji glyph was not painted");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vector_pdf_retains_more_pixels_for_color_emoji() {
        let painter = SkiaPainter::new_recording(80.0, 80.0).unwrap();
        let font = include_bytes!("../../jade-docx-layout/tests/fixtures/math-font.ttf");
        painter
            .register_font_bytes("Math Fixture", 400, font)
            .unwrap();
        painter.set_font("32px 'Math Fixture'");
        painter.fill_text("😇", 16.0, 56.0).unwrap();

        let bytes = SkiaPainter::encode_pdf(&[painter]).unwrap();
        let pdf = lopdf::Document::load_mem(&bytes).unwrap();
        let page = *pdf.get_pages().values().next().unwrap();
        let images = pdf.get_page_images(page).unwrap();
        assert!(
            images
                .iter()
                .any(|image| image.width > 64 && image.height > 64),
            "the embedded emoji should retain print-resolution pixels"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vector_pdf_can_paint_emoji_at_text_size_without_changing_its_advance() {
        let render = |text_size| {
            let painter = SkiaPainter::new_recording(80.0, 80.0).unwrap();
            let font = include_bytes!("../../jade-docx-layout/tests/fixtures/math-font.ttf");
            painter
                .register_font_bytes("Math Fixture", 400, font)
                .unwrap();
            painter.set_font("14.667px 'Math Fixture'");
            painter.set_pdf_color_glyphs_at_text_size(text_size);
            let advance = painter.measure_text_metrics("😇").unwrap().width;
            painter.fill_text("😇", 16.0, 40.0).unwrap();

            let bytes = SkiaPainter::encode_pdf(&[painter]).unwrap();
            let pdf = lopdf::Document::load_mem(&bytes).unwrap();
            let page = *pdf.get_pages().values().next().unwrap();
            let image_width = pdf
                .get_page_images(page)
                .unwrap()
                .iter()
                .map(|image| image.width)
                .max()
                .expect("the colour glyph is embedded as an image");
            (advance, image_width)
        };
        let (fitted_advance, fitted_width) = render(false);
        let (nominal_advance, nominal_width) = render(true);
        assert_eq!(fitted_advance, nominal_advance);
        assert!(nominal_width > fitted_width);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn raster_scalar_pixels_match_legacy_glyph_mapping() {
        const MISSING: &str = "\u{10ffff}";
        let primary = include_bytes!("../../jade-docx-layout/tests/fixtures/math-font.ttf");
        let fallback = include_bytes!("../../jade-docx-layout/tests/fixtures/math-script-font.ttf");
        let primary = SkiaPainter::load_typeface(primary, 0).unwrap();
        let fallback = SkiaPainter::load_typeface(fallback, 0).unwrap();
        let primary_font = Font::from_typeface(primary.clone(), 24.0);
        let fallback_font = Font::from_typeface(fallback.clone(), 24.0);
        assert_eq!(primary_font.str_to_glyphs_vec("s"), [0]);
        assert_eq!(fallback_font.str_to_glyphs_vec(MISSING), [0]);

        for (text, font) in [
            ("x", &primary_font),
            ("s", &fallback_font),
            (MISSING, &primary_font),
        ] {
            let actual = SkiaPainter::new(96, 64).unwrap();
            let expected = SkiaPainter::new(96, 64).unwrap();
            actual.register_face("Primary", 400, primary.clone());
            actual.register_face("Fallback", 400, fallback.clone());
            actual.set_font("24px Primary, Fallback");

            let glyphs = font.str_to_glyphs_vec(text);
            assert_eq!(glyphs.len(), 1);
            assert_eq!(glyphs[0] == 0, text == MISSING);
            let paint = expected.fill_paint();
            for (baseline, x, y) in [("alphabetic", 8.25, 30.5), ("top", 48.75, 10.25)] {
                actual.set_text_baseline(baseline);
                expected.set_text_baseline(baseline);
                actual.fill_text(text, x, y).unwrap();
                let origin = (x as f32, expected.baseline_y(font, y));
                expected.draw_glyphs(text, &glyphs, font, origin, &paint, None);
            }
            let pixels = actual.read_bgra_premultiplied().unwrap();
            if text != MISSING {
                assert!(pixels.0.iter().any(|&channel| channel != 255));
            }
            assert!(
                pixels == expected.read_bgra_premultiplied().unwrap(),
                "{text:?}"
            );
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn prepared_font_text_requires_exact_bytes_and_preserves_capture_fallback() {
        let program: std::sync::Arc<[u8]> = std::fs::read(
            std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("Fonts/arial.ttf"),
        )
        .unwrap()
        .into();
        let painter = SkiaPainter::new_recording(96.0, 96.0).unwrap();
        painter.register_font_bytes("Arial", 400, &program).unwrap();
        painter.set_font("24px 'Arial'");
        let glyph = painter.font().str_to_glyphs_vec("A")[0];
        let scale = 24.0
            / f64::from(
                rustybuzz::Face::from_slice(&program, 0)
                    .unwrap()
                    .units_per_em(),
            );
        let mut different = program.to_vec();
        let last = different.len() - 1;
        different[last] ^= 1;
        let wrong = FontProgram {
            bytes: different.into(),
            face_index: 0,
        };
        let program = FontProgram {
            bytes: program,
            face_index: 0,
        };
        let direct = RoutedPainter::direct(painter.clone());
        assert!(!direct
            .try_fill_font_glyph("A", &wrong, glyph, scale, (12.0, 30.0))
            .unwrap());
        assert!(!direct
            .try_fill_font_glyph("B", &program, glyph, scale, (12.0, 30.0))
            .unwrap());
        let sink = Rc::new(RefCell::new(Vec::new()));
        let captured = RoutedPainter::new(painter.clone(), Some(sink.clone()));
        assert!(!captured
            .try_fill_font_glyph("A", &program, glyph, scale, (12.0, 30.0))
            .unwrap());
        assert!(sink.borrow().is_empty());
        assert!(direct
            .try_fill_font_glyph("A", &program, glyph, scale, (12.0, 30.0))
            .unwrap());
        let bytes = SkiaPainter::encode_pdf(&[painter]).unwrap();
        let pdf = lopdf_text_reader::Document::load_mem(&bytes).unwrap();
        assert_eq!(pdf.extract_text(&[1]).unwrap().trim(), "A");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn source_gdi_metrics_survive_nested_deferred_layers_without_painting() {
        let bytes = std::fs::read(
            std::path::PathBuf::from(std::env::var_os("WINDIR").expect("Windows font directory"))
                .join("Fonts/arial.ttf"),
        )
        .unwrap();
        let painter = SkiaPainter::new_recording(4.0, 4.0).unwrap();
        painter.register_font_bytes("Arial", 400, &bytes).unwrap();
        painter.set_font("12px 'Arial'");
        let expected = painter
            .measure_windows_pdf_ascii_widths("ilW")
            .unwrap()
            .unwrap();
        assert_eq!(expected.len(), 3);
        assert!(expected.iter().all(|width| *width > 0.0));
        let outer_sink = Rc::new(RefCell::new(Vec::new()));
        let inner_sink = Rc::new(RefCell::new(Vec::new()));
        let outer = RoutedPainter::new(painter.clone(), Some(outer_sink.clone()));
        let inner = RoutedPainter::new(outer, Some(inner_sink.clone()));
        assert_eq!(
            inner.measure_windows_pdf_ascii_widths("ilW").unwrap(),
            Some(expected)
        );
        assert!(outer_sink.borrow().is_empty());
        assert!(inner_sink.borrow().is_empty());
    }

    #[test]
    fn physical_text_resolution_survives_deferred_layer_capture() {
        let painter = SkiaPainter::new_recording(4.0, 4.0).unwrap();
        let sink = Rc::new(RefCell::new(Vec::new()));
        let routed = RoutedPainter::new(painter.clone(), Some(sink.clone()));
        assert_eq!(routed.text_output_dpi(), None);
        painter.save();
        painter.set_text_output_dpi(Some(600.0));
        painter.restore();
        assert_eq!(routed.text_output_dpi(), Some(600.0));
        assert!(sink.borrow().is_empty());
        painter.set_text_output_dpi(Some(f64::NAN));
        assert_eq!(routed.text_output_dpi(), None);
    }

    #[test]
    fn ideographic_variation_draws_the_selected_glyph_and_copies_the_sequence() {
        const TEXT: &str = "禰\u{e0100}";
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf"
        ))
        .unwrap();
        let face = rustybuzz::ttf_parser::Face::parse(&bytes, 0).unwrap();
        let base = face.glyph_index('禰').unwrap().0;
        let variant = face.glyph_variation_index('禰', '\u{e0100}').unwrap().0;
        assert_ne!(base, variant);

        let register = |painter: &SkiaPainter| {
            painter.register_font_bytes("Fixture", 400, &bytes).unwrap();
            painter.set_font("24px Fixture");
        };
        let pdf = SkiaPainter::new_recording(112.0, 64.0).unwrap();
        register(&pdf);
        let line = format!("前{TEXT}後");
        pdf.fill_text(&line, 8.0, 40.0).unwrap();
        let bytes = SkiaPainter::encode_pdf(&[pdf]).unwrap();
        let pdf = lopdf_text_reader::Document::load_mem(&bytes).unwrap();
        let searchable = pdf.extract_text(&[1]).unwrap();
        assert_eq!(searchable.lines().collect::<String>(), line);

        let actual = SkiaPainter::new(64, 64).unwrap();
        let expected = SkiaPainter::new(64, 64).unwrap();
        register(&actual);
        register(&expected);
        actual.fill_text(TEXT, 8.0, 40.0).unwrap();
        let font = expected.font();
        let paint = expected.fill_paint();
        expected.draw_glyphs(TEXT, &[variant], &font, (8.0, 40.0), &paint, None);
        assert!(actual.read_bgra_premultiplied() == expected.read_bgra_premultiplied());
        let width = f64::from(font.measure_text(&[variant][..], Some(&paint)).0);
        assert_eq!(actual.measure_text_width(TEXT).unwrap(), width);
        assert_eq!(actual.measure_text_metrics(TEXT).unwrap().width, width);
    }
}
