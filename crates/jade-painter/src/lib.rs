//! Backend-agnostic 2D painting surface.
//!
//! `jade-docx-editor` draws documents through the browser's `CanvasRenderingContext2d`.
//! This trait names exactly the operations that renderer already performs, so a
//! non-browser backend (Skia, and in turn a native shell) can be plugged in
//! without the drawing code knowing which one it is talking to.
//!
//! ## Why the signatures look like `web_sys`
//!
//! Method names, argument order, and — importantly — **which methods can fail**
//! all mirror `web_sys::CanvasRenderingContext2d` exactly. That is deliberate:
//! migrating existing drawing code becomes a change of the parameter's *type*
//! with no edit to the call sites themselves, so a migration step cannot
//! silently add, drop, or reorder a canvas operation. Fallibility is copied for
//! the same reason — a method that returns `Result` here does so because the
//! canvas one does, not because a backend is expected to fail.
//!
//! Methods take `&self` rather than `&mut self` because the canvas API does, and
//! the renderer paints from `&self` methods throughout. Backends that need
//! mutable state use interior mutability.

pub mod bidi;
pub mod capture;
pub mod font_features;
pub mod kana;
pub mod paper;
pub mod recording;

/// Whether a character belongs to the Thai ranges used for shaping runs.
/// Thai marks and their base letters need to stay together even in a face
/// that also covers the surrounding Latin letters.
pub fn is_thai(ch: char) -> bool {
    matches!(ch, '\u{0e01}'..='\u{0e3a}' | '\u{0e40}'..='\u{0e5b}')
}

/// Whether a scalar can participate in an Arabic shaping span, including
/// vowel marks, punctuation, and Arabic-Indic numerals.
pub fn is_arabic(ch: char) -> bool {
    matches!(
        ch,
        '\u{0600}'..='\u{06ff}'
            | '\u{0750}'..='\u{077f}'
            | '\u{0870}'..='\u{089f}'
            | '\u{08a0}'..='\u{08ff}'
            | '\u{fb50}'..='\u{fdff}'
            | '\u{fe70}'..='\u{fefc}'
    )
}

/// Whether a zero-width control affects joining within the current span.
pub fn is_join_control(ch: char) -> bool {
    matches!(ch, '\u{200c}' | '\u{200d}' | '\u{061c}')
}

/// Destination geometry for an encoded image, in the current painter coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub struct ImageSource<'a> {
    /// A content-aware key unique within a painter's lifetime. Reusing a key
    /// means the bytes are identical, including across document replacements.
    pub key: &'a str,
    pub bytes: &'a [u8],
}

/// The subset of canvas `TextMetrics` the renderer reads.
///
/// Canvas returns all of these from one `measureText` call, so a backend that
/// is a canvas pays nothing to fill them in. Backends that compute metrics
/// themselves may find the ink box more expensive than the advance, which is
/// why [`Painter::measure_text_width`] stays a separate method for the
/// per-grapheme hot path.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextMetrics {
    /// Advance width.
    pub width: f64,
    /// Ascent of the font's bounding box, independent of the string's glyphs.
    pub font_bounding_box_ascent: f64,
    /// Descent of the font's bounding box, as a positive distance below the
    /// baseline.
    pub font_bounding_box_descent: f64,
    /// Ascent of the inked area of this particular string.
    pub actual_bounding_box_ascent: f64,
    /// Descent of the inked area of this particular string, positive downwards.
    pub actual_bounding_box_descent: f64,
    /// Distance from the left edge of the ink to the text origin.
    /// Negative when the ink begins to the right of the origin.
    pub actual_bounding_box_left: f64,
    /// Distance from the text origin to the right edge of the inked area. Wider
    /// than `width` when the last glyph overhangs its advance.
    pub actual_bounding_box_right: f64,
}

/// How adjacent segments of a stroked glyph contour meet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextStrokeJoin {
    Miter,
    Round,
}

/// The font program and face that supplied a prepared glyph outline.
#[derive(Debug, Clone)]
pub struct FontProgram {
    pub bytes: std::sync::Arc<[u8]>,
    pub face_index: u32,
}

/// Metrics for text whose visible ink is painted as an outline. All values
/// use the painter's coordinates, with the ink bounds relative to the baseline
/// origin and ordered left, top, right, bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlineText {
    pub origin: (f64, f64),
    pub font_size: f64,
    pub advance: f64,
    pub ink_bounds: [f64; 4],
}

/// The 2D drawing operations `jade-docx-editor` performs.
///
/// Painter state (transform, styles, clip) is a stack manipulated with
/// [`Painter::save`] / [`Painter::restore`], and paths are built with
/// [`Painter::begin_path`] and consumed by [`Painter::fill`],
/// [`Painter::stroke`], or [`Painter::clip`] — the canvas model.
pub trait Painter {
    /// Failure reported by the backend. `JsValue` for the canvas backend;
    /// backends that cannot fail use [`core::convert::Infallible`].
    type Error;

    /// Registered logical family names, including metric-compatible aliases.
    /// Unknown backends retain their existing font selection policy.
    fn registered_font_families(&self) -> Option<Vec<String>> {
        None
    }

    /// Draws an encoded image or a previously decoded resource with the same
    /// key. Source coordinates are normalized to the image's natural size.
    /// False means decoding is unavailable, allowing a visible fallback.
    fn draw_image(
        &self,
        _image: ImageSource<'_>,
        _source: Option<[f64; 4]>,
        _destination: ImageRect,
    ) -> Result<bool, Self::Error> {
        Ok(false)
    }

    // ---- state stack -------------------------------------------------------

    /// Pushes the current transform, styles, and clip region.
    fn save(&self);
    /// Pops the state pushed by the matching [`Painter::save`].
    fn restore(&self);

    // ---- transform ---------------------------------------------------------

    fn translate(&self, x: f64, y: f64) -> Result<(), Self::Error>;
    fn scale(&self, x: f64, y: f64) -> Result<(), Self::Error>;
    /// Rotates the coordinate system clockwise by `angle` radians.
    fn rotate(&self, angle: f64) -> Result<(), Self::Error>;

    // ---- styles ------------------------------------------------------------

    /// Sets the fill style from a CSS color string.
    fn set_fill_style_str(&self, value: &str);
    /// Sets the stroke style from a CSS color string.
    fn set_stroke_style_str(&self, value: &str);
    fn set_line_width(&self, width: f64);
    /// Scales the opacity of everything drawn subsequently, on top of any
    /// alpha already in the fill or stroke colour.
    ///
    /// Part of the saved state, so the usual way to bound it is `save`, draw,
    /// `restore` rather than setting it back to 1.0 by hand.
    fn set_global_alpha(&self, alpha: f64);
    /// Sets the stroke dash pattern as alternating on/off lengths. An empty
    /// slice restores a solid line.
    ///
    /// Table borders use this for Word's dashed and dotted line styles, so the
    /// pattern is part of stroke state and is saved and restored with it.
    fn set_line_dash(&self, segments: &[f64]);
    fn set_shadow_color(&self, value: &str);
    fn set_shadow_blur(&self, value: f64);
    fn set_shadow_offset_x(&self, value: f64);
    fn set_shadow_offset_y(&self, value: f64);
    /// Applies a Gaussian blur to subsequent drawing. Zero disables it.
    /// Like the other styles, this is part of the saved painter state.
    fn set_blur_filter(&self, radius_px: f64);

    // ---- text --------------------------------------------------------------

    /// Sets the font from a CSS font shorthand, e.g. `"bold 10.50pt 'Noto Sans JP'"`.
    fn set_font(&self, value: &str);
    /// Sets an already shared font descriptor. Capturing painters can retain
    /// the descriptor without copying its text; other backends use `set_font`.
    fn set_font_rc(&self, value: &std::rc::Rc<str>) {
        self.set_font(value);
    }
    /// Sets the baseline the y coordinate of text operations refers to.
    fn set_text_baseline(&self, value: &str);
    /// Physical text resolution of an explicit print/export target. Screen
    /// painters leave this unset; layout retains logical font metrics.
    fn text_output_dpi(&self) -> Option<f64> {
        None
    }
    fn fill_text(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error>;

    /// Draw one pre-positioned character. Horizontal scaling applies to
    /// the glyph only. Its origin is already in the page coordinate system.
    fn fill_scaled_scalar(
        &self,
        scalar: char,
        x: f64,
        y: f64,
        scale_x: f64,
    ) -> Result<(), Self::Error> {
        self.save();
        let result = self
            .translate(x, y)
            .and_then(|()| self.scale(scale_x, 1.0))
            .and_then(|()| self.fill_text(scalar.encode_utf8(&mut [0; 4]), 0.0, 0.0));
        self.restore();
        result
    }

    /// Draws a text box in local coordinates. Print targets can composite
    /// the story as a single image under an oblique transform.
    fn with_text_box_layer<T>(&self, _bounds: [f64; 4], draw: impl FnOnce() -> T) -> T
    where
        Self: Sized,
    {
        draw()
    }

    /// Draw the content of a DrawingML text scene. Ordinary screen and
    /// vector painters retain their normal glyph operations.
    fn with_text_scene_layer<T>(&self, _bounds: [f64; 4], draw: impl FnOnce() -> T) -> T
    where
        Self: Sized,
    {
        draw()
    }

    /// Draws a span with additional invisible shaping context when supported.
    /// Text extraction should retain the source text.
    fn fill_text_with_shaping_context(
        &self,
        text: &str,
        _shaped_text: &str,
        x: f64,
        y: f64,
    ) -> Result<(), Self::Error> {
        self.fill_text(text, x, y)
    }

    /// Paints an upright vertical character using font vertical alternates when available.
    /// Coordinates retain the current text baseline; column placement belongs to layout.
    fn fill_upright_text(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        self.fill_text(text, x, y)
    }
    fn stroke_text(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error>;
    /// Paint an auxiliary copy of text, such as a shadow or bevel layer.
    /// Raster PDF backends can omit duplicate searchable overlays while
    /// preserving every visible paint operation.
    fn fill_text_decoration(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        self.fill_text(text, x, y)
    }

    /// Whether this target can draw legacy text effects using filled contours.
    fn supports_text_decoration_paths(&self) -> bool {
        false
    }

    /// Paints a decorative layer as a filled contour on supporting targets.
    fn fill_text_decoration_path(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        self.fill_text_decoration(text, x, y)
    }

    /// Strokes scalable font contours with the requested joins when available.
    /// Backends without contour strokes fall back to their normal text stroke.
    fn stroke_text_as_path(
        &self,
        text: &str,
        x: f64,
        y: f64,
        _join: TextStrokeJoin,
    ) -> Result<(), Self::Error> {
        self.stroke_text(text, x, y)
    }
    /// Advance width of `text` under the current font.
    ///
    /// Line breaking never goes through here — `jade-docx-layout` owns wrap and
    /// per-line advance decisions. This exists for painting-time adjustments
    /// that need the width of what is about to be drawn.
    fn measure_text_width(&self, text: &str) -> Result<f64, Self::Error>;

    /// Source-face ASCII advances at a 1000-pixel em for physical Windows text.
    /// Backends can use GDI or the selected font's nominal advances when appropriate.
    fn measure_windows_pdf_ascii_widths(
        &self,
        _text: &str,
    ) -> Result<Option<Vec<f64>>, Self::Error> {
        Ok(None)
    }

    /// Full metrics for `text` under the current font.
    ///
    /// Separate from [`Self::measure_text_width`] because the renderer reads
    /// these only for line heights and ink overhang, while advance width is
    /// measured per grapheme while wrapping.
    fn measure_text_metrics(&self, text: &str) -> Result<TextMetrics, Self::Error>;

    /// Font-provided vertical advance for one upright grapheme, in pixels.
    /// Returns `None` when vertical metrics or glyph coverage are unavailable.
    /// Backends may return `None` for clusters that require multiple glyphs.
    fn measure_upright_vertical_advance(&self, _text: &str) -> Result<Option<f64>, Self::Error> {
        Ok(None)
    }

    /// How far below the top of its vertical advance the font puts the
    /// horizontal baseline of one upright grapheme, in pixels, where it says so.
    fn measure_upright_vertical_origin(&self, _text: &str) -> Result<Option<f64>, Self::Error> {
        Ok(None)
    }

    // ---- rectangles --------------------------------------------------------

    fn fill_rect(&self, x: f64, y: f64, width: f64, height: f64);
    /// Fills a horizontal RGBA gradient without changing the current style/path.
    /// Backends can override the bounded rectangle fallback with a native shader.
    fn fill_horizontal_gradient_rect(
        &self,
        rect: ImageRect,
        start: [u8; 4],
        end: [u8; 4],
    ) -> Result<(), Self::Error> {
        if !rect.width.is_finite()
            || !rect.height.is_finite()
            || rect.width <= 0.0
            || rect.height <= 0.0
        {
            return Ok(());
        }
        let steps = rect.width.ceil().clamp(1.0, 1024.0) as u32;
        self.save();
        for index in 0..steps {
            let t = (f64::from(index) + 0.5) / f64::from(steps);
            let rgba: [u8; 4] = std::array::from_fn(|channel| {
                (f64::from(start[channel]) * (1.0 - t) + f64::from(end[channel]) * t).round() as u8
            });
            self.set_fill_style_str(&format!(
                "rgba({}, {}, {}, {})",
                rgba[0],
                rgba[1],
                rgba[2],
                f64::from(rgba[3]) / 255.0
            ));
            let left = rect.x + rect.width * f64::from(index) / f64::from(steps);
            let right = rect.x + rect.width * f64::from(index + 1) / f64::from(steps);
            self.fill_rect(left, rect.y, right - left, rect.height);
        }
        self.restore();
        Ok(())
    }
    fn clear_rect(&self, x: f64, y: f64, width: f64, height: f64);
    /// Strokes a rectangle's outline without disturbing the current path.
    ///
    /// Not the same as `rect` + `stroke`: that appends to whatever path is
    /// being built, so a caller mid-path would stroke its own work too.
    fn stroke_rect(&self, x: f64, y: f64, width: f64, height: f64);

    // ---- paths -------------------------------------------------------------

    fn begin_path(&self);
    fn close_path(&self);
    fn move_to(&self, x: f64, y: f64);
    fn line_to(&self, x: f64, y: f64);
    /// Adds a closed rectangle subpath to the current path.
    fn rect(&self, x: f64, y: f64, width: f64, height: f64);
    fn arc(
        &self,
        x: f64,
        y: f64,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
    ) -> Result<(), Self::Error>;
    /// Adds a quadratic Bézier from the current point, via one control point.
    fn quadratic_curve_to(&self, cp_x: f64, cp_y: f64, x: f64, y: f64);
    /// Adds a cubic Bézier from the current point, via two control points.
    fn bezier_curve_to(&self, cp1_x: f64, cp1_y: f64, cp2_x: f64, cp2_y: f64, x: f64, y: f64);
    /// Adds an elliptical arc subpath. `rotation` tilts the ellipse's axes.
    #[allow(clippy::too_many_arguments)]
    fn ellipse(
        &self,
        x: f64,
        y: f64,
        radius_x: f64,
        radius_y: f64,
        rotation: f64,
        start_angle: f64,
        end_angle: f64,
    ) -> Result<(), Self::Error>;
    /// [`Painter::ellipse`] with an explicit sweep direction.
    #[allow(clippy::too_many_arguments)]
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
    ) -> Result<(), Self::Error>;
    fn fill(&self);
    fn stroke(&self);
    /// Intersects the clip region with the current path.
    fn clip(&self);

    /// Copies the current fill style onto the stroke style.
    ///
    /// Text decorations (underline, strike-through, character borders) are
    /// drawn in the colour of the text they belong to. The renderer has already
    /// set that colour as the fill style before painting the glyphs, and canvas
    /// expresses "stroke in the same colour" by reading the fill style back and
    /// assigning it. Exposing the intent rather than a `fill_style()` getter
    /// keeps the trait free of the canvas value type, and lets a backend that
    /// stores styles natively just copy its own field.
    fn use_fill_style_for_stroke(&self);

    // ---- optional fast paths ----------------------------------------------

    /// Whether the destination preserves vector drawing, including deferred drawing.
    fn is_vector_output(&self) -> bool {
        false
    }

    /// Whether this surface can attempt prepared font glyphs as vector text.
    /// Callers must keep their original outline and font state otherwise.
    fn supports_font_glyphs(&self) -> bool {
        false
    }

    /// Preserves a prepared outline glyph as selectable vector text when the
    /// backend can verify the current face matches the supplied font program
    /// and the Unicode maps to this glyph. Otherwise the caller paints its
    /// original outline. Raster backends keep the default outline path.
    fn try_fill_font_glyph(
        &self,
        _text: &str,
        _program: &FontProgram,
        _glyph: u16,
        _font_units_scale: f64,
        _origin: (f64, f64),
    ) -> Result<bool, Self::Error> {
        Ok(false)
    }

    /// Whether this surface can preserve text without painting additional ink.
    fn supports_outline_text(&self) -> bool {
        false
    }

    /// Keep the searchable text of an outline already drawn by the caller.
    fn record_outline_text(&self, _text: &str, _metrics: OutlineText) {}

    /// Both positioned glyph batch methods decline runs below this length.
    #[inline]
    fn min_glyph_run_batch_len(&self) -> usize {
        0
    }

    /// Draws a run of single-code-unit glyphs at explicit x positions in one
    /// call, using the font already set.
    ///
    /// Returns `Ok(false)` when the backend has no batch path or declines this
    /// run; the caller then falls back to per-glyph drawing, which produces the
    /// same pixels. Backends that gain nothing from batching keep the default.
    fn try_fill_glyph_run_batch(
        &self,
        _text: &str,
        _x_positions: &[f64],
        _y: f64,
    ) -> Result<bool, Self::Error> {
        Ok(false)
    }

    /// Draws `text` shaped as one run with the OpenType features the current
    /// font descriptor carries (see [`font_features`]): ligatures, contextual
    /// alternates, old-style figures and the like, drawn as the glyphs the
    /// font substitutes rather than a character at a time.
    ///
    /// `clusters` places the text: each entry is a byte offset into `text`
    /// where a character (grapheme) starts, with the x layout gave it. A glyph
    /// is drawn at its cluster's x plus its offset within the cluster, so
    /// layout's justification and spacing survive, and a ligature spanning
    /// several characters is drawn at the first one's x.
    ///
    /// Arabic spans may require shaping even when the font descriptor has
    /// no optional features. The caller supplies clusters in logical byte order.
    ///
    /// `Ok(false)` when the backend declines or cannot shape the run; the caller draws it a
    /// character at a time.
    fn try_fill_shaped_text(
        &self,
        _text: &str,
        _clusters: &[(usize, f64)],
        _y: f64,
    ) -> Result<bool, Self::Error> {
        Ok(false)
    }

    /// Multi-font variant: `font_indexes[i]` selects `fonts[font_indexes[i]]`
    /// for the i-th glyph. Same `Ok(false)` fallback contract.
    ///
    /// A backend that handles this may leave its own font state changed, so the
    /// caller must treat any tracked font as invalid afterwards.
    fn try_fill_glyph_run_batch_multi_font(
        &self,
        _text: &str,
        _x_positions: &[f64],
        _font_indexes: &[u16],
        _fonts: &[std::rc::Rc<str>],
        _y: f64,
    ) -> Result<bool, Self::Error> {
        Ok(false)
    }

    /// Says which node of a tagged PDF's structure tree what is drawn next
    /// belongs to: a paragraph, a table cell, a figure. `0` is none — page
    /// furniture such as headers and footers. Only a backend that writes
    /// tagged PDF does anything with it.
    fn set_structure_node(&self, _node: i32) {}
}
