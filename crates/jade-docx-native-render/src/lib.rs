//! Drives `jade-docx-editor`'s renderer with no browser.
//!
//! The renderer is the same code the browser runs, so what it lays out here is
//! what Word parity was earned against. Only the two things it reaches outside
//! itself are swapped: it paints through [`SkiaPainter`] instead of a canvas,
//! and it measures through `jade-docx-layout`'s shaping measurer instead of
//! `measureText`.
//!
//! ## What a non-canvas host has to answer, and what it does not
//!
//! `CanvasRenderHost` is shaped around a browser, but most of it turned out to
//! be bookkeeping rather than drawing. Three groups:
//!
//! * **Painting and measuring** — the parts that decide the output. Answered
//!   here for real.
//! * **Page geometry** — sizes and counts. Answered from the page this host
//!   was built for.
//! * **Canvas handles and bitmap snapshots** — `context()`, `context_mut()`
//!   and `create_page_bitmap()`. These exist for the browser's page-bitmap
//!   cache and have no meaning without a canvas, so they are `unreachable!`.
//!   A panic here would mean the renderer took a browser-only path, which is
//!   worth failing loudly rather than stubbing into silence.
//!
//! ## Errors
//!
//! The renderer reports `JsValue`, and wasm-bindgen cannot construct one off
//! the browser — `JsValue::from_str` panics. Nothing here builds one: the
//! painter is infallible, so every error this host returns is `Ok`. It does
//! mean a failure *inside* the renderer would panic rather than return, which
//! is a real limitation of rendering natively until the renderer's error type
//! stops being `JsValue`.

pub mod document;
pub mod system_fonts;
mod tagging;
#[cfg(windows)]
mod windows_text;
pub mod word_hyphen_records;
pub use document::{
    CaretAffinity, CaretRect, CharacterFormat, FaceSpec, FontFace, NativeDocument, ObjectHit,
    PdfExportOptions, PdfRenderingMode, SearchHit, TableCell,
};
pub use jade_skia_painter::{RasterBuffer, RasterUpdate};

use jade_docx_editor::render_host::{
    ArabicClusterMeasurer, CanvasRenderHost, ImageCropMapping, SubstituteLineBoxMeasurer,
    TextWidthMeasurer,
};
use jade_docx_editor::word_document::WordDocument;
use jade_docx_layout::font_measurer::RegisteredFontStyle;
use jade_docx_layout::line_metrics::{word_layout_platform, WordLayoutPlatform};
use jade_docx_layout::shaping_measurer::{ShapingFont, ShapingMeasurer, ShapingOptions};
use jade_painter::{Painter, TextMetrics};
use jade_skia_painter::{RasterBandCapture, SkiaPainter};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use wasm_bindgen::JsValue;

/// One raster surface per page, plus the measurement the renderer needs before
/// it can lay anything out.
pub struct SkiaRenderHost {
    /// A surface per page, in document order. The renderer asks for a new page
    /// as it paginates; giving each its own surface is what keeps page 2 from
    /// being painted on top of page 1.
    /// Shared so the caller can still read the pages after the host has been
    /// moved into the renderer, which takes ownership of it.
    pages: Rc<RefCell<Vec<SkiaPainter>>>,
    page_sizes: Vec<(f64, f64)>,
    /// Whether each retained backing contains a complete page paint. A bounded
    /// layout may enter and clear its next page before stopping there.
    page_pixels_valid: Vec<bool>,
    raster_band: Option<RasterBandCapture>,
    #[cfg(target_os = "windows")]
    band_retry_painting: bool,
    /// Index into `pages` that `painter()` currently hands out.
    current_page: Cell<usize>,
    /// How many pages the last render produced. Surfaces past that are a pool
    /// kept for the next one rather than pages of the document: allocating a
    /// page-sized raster and filling it white was a quarter of every repaint.
    rendered_pages: Rc<Cell<usize>>,
    /// Whether the render in progress paginates the whole document.
    ///
    /// A bounded repaint stops at the page it was given, so the pages it
    /// produced are not the document's page count — believing them shrinks a
    /// three-page document to one the moment someone types on page 1.
    pass_covers_whole_document: Rc<Cell<bool>>,
    measurer: Rc<ShapingMeasurer>,
    recording: bool,
    pdf_options: PdfExportOptions,
    print_sheet: jade_docx_layout::windows_print::PrintSheet,
    /// Page count already used by the live host to resolve early NUMPAGES fields.
    page_count_hint: usize,
    render_error: RefCell<Option<String>>,
    /// Parsed faces kept so a page created mid-render can be given the same
    /// ones; a fresh Skia surface starts with none, and a page whose faces were
    /// missing would lay out correctly and then draw nothing.
    faces: RefCell<Vec<HostFace>>,
    /// How many times the renderer asked this host to measure, and how long
    /// that took in total. Rendering natively is measurement-heavy, and a
    /// repaint that is not getting cheaper is usually not spending its time in
    /// the rasteriser — this makes that checkable rather than guessed at.
    shared_measure_calls: Rc<Cell<u64>>,
    shared_measure_nanos: Rc<Cell<u128>>,
    page_width: f64,
    page_height: f64,
    /// Device pixels per CSS pixel for the live raster pages: the window's
    /// backing scale, so a 2x screen is painted at 2x instead of shown a 1x
    /// page stretched to fit. Recording hosts ignore it and use their PDF
    /// options instead.
    raster_scale: f64,
    /// Whether the live raster pages show the document on a dark page. Shared
    /// so the document can switch it after the renderer has taken the host;
    /// recording hosts never set it, so print and export keep the document's
    /// own colours.
    dark_paper: Rc<Cell<bool>>,
}

#[derive(Clone)]
pub(crate) struct FontEnvironment {
    measurer: Rc<ShapingMeasurer>,
    faces: Vec<HostFace>,
}

type InstalledFonts = HashMap<PathBuf, HashMap<u32, Weak<LoadedFont>>>;

thread_local! {
    // Live native documents keep their own handles. The index does not keep
    // font programs or typefaces alive after the last document closes.
    static INSTALLED_FONTS: RefCell<InstalledFonts> = RefCell::new(HashMap::new());
}

/// The same font program parsed for layout and painting.
struct LoadedFont {
    program: Arc<[u8]>,
    shaping: Rc<ShapingFont>,
    typeface: jade_skia_painter::Typeface,
}

impl LoadedFont {
    fn from_bytes(bytes: Arc<[u8]>, index: u32) -> Result<Self, String> {
        let typeface = SkiaPainter::load_typeface(&bytes, index as usize)
            .ok_or_else(|| "skia rejected the face".to_owned())?;
        let shaping = Rc::new(
            ShapingFont::from_bytes(Arc::clone(&bytes), index)
                .map_err(|error| format!("{error:?}"))?,
        );
        Ok(Self {
            program: bytes,
            shaping,
            typeface,
        })
    }

    fn from_installed_file(
        path: &Path,
        index: u32,
        program: &mut Arc<[u8]>,
    ) -> Result<Rc<Self>, String> {
        let cached = INSTALLED_FONTS.with(|fonts| {
            fonts
                .borrow()
                .get(path)
                .and_then(|faces| faces.get(&index))
                .and_then(Weak::upgrade)
        });
        if let Some(font) = cached.filter(|font| font.program.as_ref() == program.as_ref()) {
            *program = Arc::clone(&font.program);
            return Ok(font);
        }
        let font = Rc::new(Self::from_bytes(Arc::clone(program), index)?);
        INSTALLED_FONTS.with(|fonts| {
            fonts
                .borrow_mut()
                .entry(path.to_owned())
                .or_default()
                .insert(index, Rc::downgrade(&font));
        });
        Ok(font)
    }

    fn prune_installed_fonts() {
        INSTALLED_FONTS.with(|fonts| {
            fonts.borrow_mut().retain(|_, faces| {
                faces.retain(|_, font| font.strong_count() > 0);
                !faces.is_empty()
            });
        });
    }
}

#[derive(Clone)]
struct HostFace {
    family: String,
    weight: u16,
    italic: bool,
    font: Rc<LoadedFont>,
    document_font: bool,
}

impl HostFace {
    fn register_on(&self, painter: &SkiaPainter) {
        let family = self.family.as_str();
        if self.document_font {
            painter.register_document_face_styled(
                family,
                self.weight,
                self.italic,
                self.font.typeface.clone(),
            );
        } else {
            painter.register_face_styled(
                family,
                self.weight,
                self.italic,
                self.font.typeface.clone(),
            );
        }
    }
}

impl SkiaRenderHost {
    /// Builds a host whose pages are `page_width` x `page_height` CSS pixels.
    pub fn new(page_width: f64, page_height: f64) -> Option<Self> {
        let first = SkiaPainter::new(page_width.ceil() as i32, page_height.ceil() as i32)?;
        Some(Self {
            pages: Rc::new(RefCell::new(vec![first])),
            page_sizes: vec![(page_width, page_height)],
            page_pixels_valid: vec![false],
            raster_band: None,
            #[cfg(target_os = "windows")]
            band_retry_painting: false,
            current_page: Cell::new(0),
            rendered_pages: Rc::new(Cell::new(1)),
            pass_covers_whole_document: Rc::new(Cell::new(true)),
            measurer: Rc::new(ShapingMeasurer::with_options(
                12.0,
                ShapingOptions::CHROMIUM_PARITY,
            )),
            recording: false,
            pdf_options: PdfExportOptions::default(),
            print_sheet: Default::default(),
            page_count_hint: 0,
            render_error: RefCell::new(None),
            faces: RefCell::new(Vec::new()),
            shared_measure_calls: Rc::new(Cell::new(0)),
            shared_measure_nanos: Rc::new(Cell::new(0)),
            page_width,
            page_height,
            raster_scale: 1.0,
            dark_paper: Rc::new(Cell::new(false)),
        })
    }

    fn font_environment(&self) -> FontEnvironment {
        FontEnvironment {
            measurer: Rc::clone(&self.measurer),
            faces: self.faces.borrow().clone(),
        }
    }

    /// A raster host of `width` x `height` CSS px at `raster_scale`, with
    /// the faces another host already parsed: what a document builds again
    /// when its page box changes.
    pub(crate) fn with_fonts(
        width: f64,
        height: f64,
        fonts: &FontEnvironment,
        raster_scale: f64,
    ) -> Option<Self> {
        let first = SkiaPainter::new_scaled(width, height, raster_scale)?;
        for face in &fonts.faces {
            face.register_on(&first);
        }
        let mut host = Self::new(1.0, 1.0)?;
        host.pages = Rc::new(RefCell::new(vec![first]));
        host.page_sizes = vec![(width, height)];
        host.measurer = Rc::clone(&fonts.measurer);
        host.faces = RefCell::new(fonts.faces.clone());
        host.page_width = width;
        host.page_height = height;
        host.raster_scale = raster_scale;
        Some(host)
    }

    fn recording_with_fonts(
        width: f64,
        height: f64,
        fonts: &FontEnvironment,
        options: PdfExportOptions,
        page_count_hint: usize,
    ) -> Option<Self> {
        let first = match options.rendering {
            PdfRenderingMode::Editor => {
                SkiaPainter::new_editor_recording(width, height, options.scale)?
            }
            PdfRenderingMode::Vector => SkiaPainter::new_recording(width, height)?,
        };
        if options.rendering == PdfRenderingMode::Vector {
            Self::configure_word_vector_surface(&first);
        }
        for face in &fonts.faces {
            face.register_on(&first);
        }
        Some(Self {
            pages: Rc::new(RefCell::new(vec![first])),
            page_sizes: vec![(width, height)],
            page_pixels_valid: vec![false],
            raster_band: None,
            #[cfg(target_os = "windows")]
            band_retry_painting: false,
            current_page: Cell::new(0),
            rendered_pages: Rc::new(Cell::new(1)),
            pass_covers_whole_document: Rc::new(Cell::new(true)),
            measurer: Rc::clone(&fonts.measurer),
            recording: true,
            pdf_options: options,
            print_sheet: Default::default(),
            page_count_hint,
            render_error: RefCell::new(None),
            faces: RefCell::new(fonts.faces.clone()),
            shared_measure_calls: Rc::new(Cell::new(0)),
            shared_measure_nanos: Rc::new(Cell::new(0)),
            page_width: width,
            page_height: height,
            raster_scale: 1.0,
            dark_paper: Rc::new(Cell::new(false)),
        })
    }

    /// The pages, shared with the host so they stay readable after the
    /// renderer has taken ownership of it.
    pub fn pages(&self) -> Rc<RefCell<Vec<SkiaPainter>>> {
        Rc::clone(&self.pages)
    }

    /// How many of those pages the last render actually produced.
    ///
    /// `pages()` is a pool and can be longer: a document that shrinks leaves
    /// surfaces behind for the next render to reuse, and counting them as pages
    /// would report a page that is no longer there.
    pub fn rendered_pages(&self) -> Rc<Cell<usize>> {
        Rc::clone(&self.rendered_pages)
    }

    /// Whether the next render paginates the whole document.
    ///
    /// Set it to `false` around a repaint bounded to a page: the page count
    /// then keeps what a whole-document render last found, instead of being
    /// cut down to the bound.
    pub fn pass_covers_whole_document(&self) -> Rc<Cell<bool>> {
        Rc::clone(&self.pass_covers_whole_document)
    }

    /// Whether the live pages are drawn on dark paper. Read when a surface is
    /// made, so a page added later matches the ones already there.
    pub fn dark_paper(&self) -> Rc<Cell<bool>> {
        Rc::clone(&self.dark_paper)
    }

    fn new_surface(&self, width: f64, height: f64) -> Option<SkiaPainter> {
        let surface = if self.recording {
            match self.pdf_options.rendering {
                PdfRenderingMode::Editor => {
                    SkiaPainter::new_editor_recording(width, height, self.pdf_options.scale)?
                }
                PdfRenderingMode::Vector => SkiaPainter::new_recording(width, height)?,
            }
        } else {
            let surface = SkiaPainter::new_scaled(width, height, self.raster_scale)?;
            surface.set_dark_paper(self.dark_paper.get());
            surface
        };
        if self.recording && self.pdf_options.rendering == PdfRenderingMode::Vector {
            Self::configure_word_vector_surface(&surface);
            if word_layout_platform() == WordLayoutPlatform::Windows {
                if let Some(first) = self.pages.borrow().first() {
                    surface.share_pdf_glyph_mappings(first);
                }
            }
        }
        // Parsed faces, not bytes. A new Skia surface starts with none, and a
        // document that paginates mid-render creates surfaces on the hot path —
        // re-parsing megabytes of font file per page put half a repaint in
        // `memmove`. A `Typeface` is a refcounted handle, so this is a refcount.
        for face in self.faces.borrow().iter() {
            face.register_on(&surface);
        }
        Some(surface)
    }

    fn configure_word_vector_surface(surface: &SkiaPainter) {
        match word_layout_platform() {
            WordLayoutPlatform::Windows => {
                surface.set_text_output_dpi(Some(600.0));
                surface.set_preserve_clipped_pdf_text(true);
            }
            WordLayoutPlatform::Mac => surface.set_pdf_color_glyphs_at_text_size(true),
        }
    }

    fn ensure_page_size(&mut self, index: usize, width: f64, height: f64) {
        if self.page_sizes.get(index) == Some(&(width, height)) {
            return;
        }
        let surface = self
            .new_surface(width, height)
            .expect("valid layout page size");
        if index == self.page_sizes.len() {
            self.pages.borrow_mut().push(surface);
            self.page_sizes.push((width, height));
            self.page_pixels_valid.push(false);
        } else {
            self.pages.borrow_mut()[index] = surface;
            self.page_sizes[index] = (width, height);
            self.page_pixels_valid[index] = false;
        }
    }

    /// Registers one face with **both** backends under the same family name.
    ///
    /// They have to agree: the measurer decides where a line breaks and the
    /// painter decides where the glyphs land, so a face known to only one of
    /// them produces a page whose text does not sit where layout put it.
    pub fn register_font(
        &mut self,
        family: &str,
        weight: u16,
        path: impl AsRef<Path>,
    ) -> Result<(), String> {
        self.register_font_styled(family, weight, false, path, 0)
    }

    /// [`Self::register_font`] for an italic face, or face `index` of a
    /// collection (`.ttc`).
    pub fn register_font_styled(
        &mut self,
        family: &str,
        weight: u16,
        italic: bool,
        path: impl AsRef<Path>,
        index: u32,
    ) -> Result<(), String> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
        LoadedFont::from_bytes(bytes.into(), index)
            .and_then(|font| {
                self.register_loaded_font(family, weight, italic, Rc::new(font), false)
            })
            .map_err(|error| format!("{}: {error}", path.display()))
    }

    /// Register the usable embedded fonts before laying out or drawing a document.
    /// Register installed faces first. Word for Windows and Mac use the
    /// package font only if the family is unavailable on the host.
    pub fn register_embedded_fonts(&mut self, document: &WordDocument) -> usize {
        let embedded = document.embedded_fonts();
        if embedded.is_empty() {
            return 0;
        }
        // Snapshot the host families before adding any styles from this file.
        let installed: Vec<String> = self
            .faces
            .borrow()
            .iter()
            .map(|face| face.family.to_lowercase())
            .collect();
        let mut registered = 0;
        for font in embedded {
            if installed.contains(&font.family.to_lowercase()) {
                continue;
            }
            let weight = if font.style.is_bold() { 700 } else { 400 };
            let result = LoadedFont::from_bytes(font.data.into(), 0).and_then(|loaded| {
                self.register_loaded_font(
                    &font.family,
                    weight,
                    font.style.is_italic(),
                    Rc::new(loaded),
                    true,
                )
            });
            match result {
                Ok(()) => registered += 1,
                Err(error) => eprintln!("embedded font {} skipped: {error}", font.family),
            }
        }
        registered
    }

    fn register_loaded_font(
        &mut self,
        family: &str,
        weight: u16,
        italic: bool,
        font: Rc<LoadedFont>,
        document_font: bool,
    ) -> Result<(), String> {
        let style = if italic {
            RegisteredFontStyle::Italic
        } else {
            RegisteredFontStyle::Normal
        };
        let measurer = Rc::get_mut(&mut self.measurer)
            .ok_or_else(|| "register fonts before sharing the font environment".to_owned())?;
        measurer.register_shaping_font(
            family,
            weight,
            style,
            Rc::clone(&font.shaping),
            document_font,
        );
        let face = HostFace {
            family: family.to_owned(),
            weight,
            italic,
            font,
            document_font,
        };
        for page in self.pages.borrow().iter() {
            face.register_on(page);
        }
        self.faces.borrow_mut().push(face);
        Ok(())
    }

    /// PNG bytes of `page_index`.
    pub fn encode_page_png(&self, page_index: usize) -> Option<Vec<u8>> {
        self.pages.borrow().get(page_index)?.encode_png()
    }

    /// A closure that reads the counters after the host has moved into the
    /// renderer, which takes ownership of it.
    pub fn measurement_handle(&self) -> impl Fn() -> (u64, std::time::Duration) {
        let calls = Rc::clone(&self.shared_measure_calls);
        let nanos = Rc::clone(&self.shared_measure_nanos);
        move || {
            (
                calls.get(),
                std::time::Duration::from_nanos(nanos.get() as u64),
            )
        }
    }

    /// Measurement calls made so far, and the time they took.
    pub fn measurement_stats(&self) -> (u64, std::time::Duration) {
        (
            self.shared_measure_calls.get(),
            std::time::Duration::from_nanos(self.shared_measure_nanos.get() as u64),
        )
    }

    /// How many pages the renderer has asked for so far.
    pub fn rendered_page_count(&self) -> usize {
        self.pages.borrow().len()
    }
}

impl CanvasRenderHost for SkiaRenderHost {
    type Painter = SkiaPainter;

    fn set_windows_print_sheet(&mut self, sheet: jade_docx_layout::windows_print::PrintSheet) {
        self.print_sheet = sheet;
    }

    #[cfg(windows)]
    fn windows_aligned_font(
        &self,
        descriptor: &str,
        share: f64,
    ) -> Option<jade_docx_layout::windows_print::AlignedFont> {
        jade_docx_layout::windows_print::aligned_font(
            descriptor,
            share,
            windows_text::alignment_metrics,
        )
    }

    fn windows_print_page(
        &self,
        width_px: f64,
        height_px: f64,
    ) -> Option<jade_docx_layout::windows_print::PrintPage> {
        let page = jade_docx_layout::windows_print::PrintPage::new(width_px, height_px)?;
        #[cfg(windows)]
        let page = page.with_device_metrics(windows_text::advance);
        Some(
            if self.recording && self.pdf_options.rendering == PdfRenderingMode::Vector {
                page.for_pdf_on(self.print_sheet)
            } else {
                page
            },
        )
    }

    fn painter(&self) -> Self::Painter {
        // Cloning shares a surface, so every call within a page paints onto the
        // same pixels; the index is what makes it the *current* page.
        let pages = self.pages.borrow();
        let index = self.current_page.get().min(pages.len().saturating_sub(1));
        let painter = pages[index].clone();
        #[cfg(target_os = "windows")]
        let painter = painter.with_positioned_glyph_batch(
            self.band_retry_painting
                || self
                    .raster_band
                    .as_ref()
                    .is_some_and(RasterBandCapture::is_active),
        );
        painter
    }

    // ---- measurement -------------------------------------------------------

    fn set_font(&self, font_descriptor: &str) {
        self.painter().set_font(font_descriptor);
    }

    fn supports_deferred_painting(&self) -> bool {
        true
    }

    fn band_edge_pixels(&self, page: usize, top: i32, bottom: i32) -> Option<Vec<u8>> {
        self.pages.borrow().get(page)?.band_edge_pixels(top, bottom)
    }

    fn requires_full_page_repaint_without_band(&self) -> bool {
        true
    }

    #[cfg(target_os = "windows")]
    fn set_band_retry_painting(&mut self, enabled: bool) -> bool {
        std::mem::replace(&mut self.band_retry_painting, enabled && !self.recording)
    }

    fn page_has_rendered_pixels(&self, page_index: usize) -> bool {
        self.page_pixels_valid
            .get(page_index)
            .copied()
            .unwrap_or(false)
    }

    fn mark_page_rendered(&mut self, page_index: usize) {
        if let Some(valid) = self.page_pixels_valid.get_mut(page_index) {
            *valid = true;
        }
    }

    fn forget_page_pixels(&mut self, page_index: usize) {
        if let Some(valid) = self.page_pixels_valid.get_mut(page_index) {
            *valid = false;
        }
    }

    fn begin_page_raster_band(&mut self) {
        self.raster_band = self.painter().capture_raster_band();
    }

    fn end_page_raster_band(&mut self) {
        if let Some(band) = &mut self.raster_band {
            band.end();
        }
    }

    fn finish_page_raster_band(&mut self, valid: bool) {
        let band = self.raster_band.take();
        if valid && self.render_error.borrow().is_none() {
            if let Some(band) = band {
                band.publish();
            }
        }
    }

    fn draw_image_data_uri(
        &self,
        data_uri: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        crop: Option<ImageCropMapping>,
    ) -> bool {
        // Decoded here rather than through the browser's `createImageBitmap`,
        // which is asynchronous and needs a canvas. A document with a picture
        // used to reach `context()` and panic.
        let Some(bytes) = decode_data_uri(data_uri) else {
            self.render_error
                .replace(Some("invalid image data URI".to_string()));
            return true;
        };
        let (source, destination) = match crop {
            Some(crop) => (
                Some([
                    crop.source_x,
                    crop.source_y,
                    crop.source_width,
                    crop.source_height,
                ]),
                (
                    x + width * crop.destination_x,
                    y + height * crop.destination_y,
                    width * crop.destination_width,
                    height * crop.destination_height,
                ),
            ),
            None => (None, (x, y, width, height)),
        };
        let drawn = self.painter().draw_encoded_image_rect(
            &bytes,
            source,
            destination.0,
            destination.1,
            destination.2,
            destination.3,
        );
        if !drawn {
            self.render_error
                .replace(Some("could not decode embedded image".to_string()));
        }
        // This backend owns image decoding, including failures. Falling back
        // to a browser canvas would panic and discard the actionable error.
        true
    }

    fn take_render_error(&self) -> Option<String> {
        self.render_error.borrow_mut().take()
    }

    fn measure_text_width(&self, text: &str) -> Result<f64, JsValue> {
        use jade_docx_layout::layout_cache::TextMeasurer;
        // Deliberately the measurer, not the painter: `jade-docx-layout` is the
        // single source of truth for advances, and it is what the Chromium
        // parity fixtures pin. Asking Skia would reintroduce a second opinion.
        let started = std::time::Instant::now();
        let width = self
            .measurer
            .measure_text(text, &self.painter().font_descriptor())
            .unwrap_or(0.0);
        self.shared_measure_calls
            .set(self.shared_measure_calls.get() + 1);
        self.shared_measure_nanos
            .set(self.shared_measure_nanos.get() + started.elapsed().as_nanos());
        Ok(width)
    }

    fn text_width_measurer(&self) -> Option<TextWidthMeasurer> {
        use jade_docx_layout::layout_cache::TextMeasurer;
        let measurer = Rc::clone(&self.measurer);
        Some(Rc::new(move |text, font| {
            measurer.measure_text(text, font).ok()
        }))
    }

    fn arabic_cluster_measurer(&self) -> Option<ArabicClusterMeasurer> {
        let measurer = Rc::clone(&self.measurer);
        Some(Rc::new(move |text, font| {
            measurer.measure_arabic_clusters(text, font)
        }))
    }

    fn substitute_line_box_measurer(&self) -> Option<SubstituteLineBoxMeasurer> {
        let measurer = Rc::clone(&self.measurer);
        Some(Rc::new(move |grapheme, font| {
            measurer.substitute_line_box(grapheme, font)
        }))
    }

    fn face_line_boxes(&self) -> Rc<jade_docx_layout::font_resolver::FaceLineBoxes> {
        self.measurer.face_line_boxes()
    }

    fn measure_text_metrics(&self, text: &str) -> Result<TextMetrics, JsValue> {
        let descriptor = self.painter().font_descriptor();
        let width = self.measure_text_width(text)?;
        let (font_ascent, font_descent) = self
            .measurer
            .font_bounding_box(&descriptor)
            .unwrap_or((0.0, 0.0));
        let (ink_ascent, ink_descent) = self
            .measurer
            .measure_font_vertical_metrics(&descriptor)
            .unwrap_or((font_ascent, font_descent));
        Ok(TextMetrics {
            width,
            font_bounding_box_ascent: font_ascent,
            font_bounding_box_descent: font_descent,
            actual_bounding_box_ascent: ink_ascent,
            actual_bounding_box_descent: ink_descent,
            actual_bounding_box_left: 0.0,
            actual_bounding_box_right: width,
        })
    }

    // ---- page geometry -----------------------------------------------------

    fn device_pixel_ratio(&self) -> f64 {
        if self.recording {
            match self.pdf_options.rendering {
                PdfRenderingMode::Editor => self.pdf_options.scale,
                PdfRenderingMode::Vector => 1.0,
            }
        } else {
            self.raster_scale
        }
    }

    fn update_device_pixel_ratio(&mut self) -> Result<bool, JsValue> {
        Ok(false)
    }

    fn set_device_pixel_ratio(&mut self, ratio: f64) -> Result<(), JsValue> {
        // Never `Err`: a `JsValue` cannot be built off the browser. The caller
        // validates the ratio; a recording host keeps the density its PDF
        // options chose.
        if self.recording || !ratio.is_finite() || ratio <= 0.0 || ratio == self.raster_scale {
            return Ok(());
        }
        self.raster_scale = ratio;
        // Every surface in the pool, not only the rendered ones: a page reused
        // later must not come back at the old density. The renderer marks a
        // full repaint after changing the scale, so nothing has to be copied.
        let surfaces = self
            .page_sizes
            .iter()
            .map(|&(width, height)| self.new_surface(width, height))
            .collect::<Option<Vec<_>>>()
            .expect("valid layout page size");
        *self.pages.borrow_mut() = surfaces;
        self.page_pixels_valid.fill(false);
        Ok(())
    }

    fn device_to_css(&self, value: f64) -> f64 {
        value / self.device_pixel_ratio()
    }

    fn canvas_css_size(&self) -> (f64, f64) {
        (self.page_width, self.page_height)
    }

    fn page_count(&self) -> usize {
        // Surfaces are retained for reuse when a full render shrinks the
        // document. They are not additional pages in the current layout.
        // Bounded repaints preserve this count in reset_pages.
        self.rendered_pages.get().max(self.page_count_hint)
    }

    fn page_dimensions(&self, page_index: usize) -> Option<(f64, f64)> {
        self.page_sizes.get(page_index).copied()
    }

    // ---- page lifecycle ----------------------------------------------------

    fn begin_render(&mut self, reuse_pages: bool) -> Result<(), JsValue> {
        if reuse_pages {
            self.render_error.borrow_mut().take();
            self.current_page.set(0);
            Ok(())
        } else {
            self.reset_pages()
        }
    }

    fn truncate_pages(&mut self, total_pages: usize) -> Result<(), JsValue> {
        // A stable edit can stop before the retained tail. The renderer
        // supplies the authoritative count, rather than the last page visited.
        if self.pass_covers_whole_document.get() {
            self.rendered_pages.set(total_pages.max(1));
        }
        Ok(())
    }

    fn finish_pagination(
        &mut self,
        total_pages: usize,
        layout_complete: bool,
    ) -> Result<(), JsValue> {
        // A bounded pass can reach the new document end after deleting pages.
        // Its actual completion, rather than the old count used to choose the
        // bound, decides whether the retained tail still belongs to the layout.
        if layout_complete {
            self.rendered_pages.set(total_pages.max(1));
            for valid in self.page_pixels_valid.iter_mut().skip(total_pages) {
                *valid = false;
            }
        } else {
            // The layout cursor can cross the requested bound and paint the
            // first paragraph of the next page before stopping. That surface
            // is incomplete even though its page-start clear marked it drawn.
            self.forget_page_pixels(total_pages.saturating_sub(1));
        }
        Ok(())
    }

    fn reset_pages(&mut self) -> Result<(), JsValue> {
        self.render_error.borrow_mut().take();
        // A full repaint may draw only a requested window. The unpainted tail
        // retains its allocation, but cannot satisfy a later band precondition.
        self.page_pixels_valid.fill(false);
        // The surfaces are kept rather than dropped. The renderer clears a page
        // before drawing it, and only the pages it will draw, so a page it
        // skips keeps its previous pixels. Validity is tracked separately:
        // those retained pixels can belong to an earlier layout generation.
        self.current_page.set(0);
        if self.pass_covers_whole_document.get() {
            // Only a render that paginates everything may shrink the count.
            self.rendered_pages.set(1);
        }
        Ok(())
    }

    fn configure_base_canvas(
        &mut self,
        width: f64,
        height: f64,
        _pageless: bool,
        _margin_top: f64,
    ) -> Result<(), JsValue> {
        self.ensure_page_size(0, width, height);
        self.page_width = width;
        self.page_height = height;
        Ok(())
    }

    fn clear(
        &mut self,
        _page_width: f64,
        _pageless: bool,
        _full_height: f64,
    ) -> Result<(), JsValue> {
        Ok(())
    }

    fn ensure_pageless_height(
        &mut self,
        _required_height: f64,
        _margin_bottom: f64,
    ) -> Result<(), JsValue> {
        Ok(())
    }

    fn start_new_page(&mut self, w: f64, h: f64, _margin_top: f64) -> Result<(), JsValue> {
        // A surface of its own, or the page would be painted over the previous
        // one — but the one this page had last render will do. Only a document
        // that has grown needs a new one; `new_surface` re-registers the faces.
        let index = self.current_page.get() + 1;
        self.ensure_page_size(index, w, h);
        self.current_page.set(index);
        self.rendered_pages
            .set(self.rendered_pages.get().max(index + 1));
        Ok(())
    }

    // ---- browser-only ------------------------------------------------------

    fn context(&self) -> &web_sys::CanvasRenderingContext2d {
        unreachable!("native host: the renderer must not reach for a canvas")
    }

    fn context_mut(&mut self) -> &mut web_sys::CanvasRenderingContext2d {
        unreachable!("native host: the renderer must not reach for a canvas")
    }

    fn create_page_bitmap(&self, _page_index: usize) -> Result<js_sys::Promise, JsValue> {
        unreachable!("native host: page bitmaps are a browser-side cache")
    }

    fn take_paged_snapshots(&mut self) -> Result<Option<Vec<JsValue>>, JsValue> {
        Ok(None)
    }

    fn take_paged_snapshots_for_pages(
        &mut self,
        _pages: Option<&[usize]>,
    ) -> Result<Option<Vec<JsValue>>, JsValue> {
        Ok(None)
    }
}

/// The bytes behind a `data:` URI, if it carries base64.
///
/// Only the base64 form appears in a .docx: images are embedded as parts and
/// jade encodes them this way on the way to the renderer. Anything else — a
/// percent-encoded or malformed payload — returns `None` so the caller can
/// decline rather than draw garbage.
fn decode_data_uri(data_uri: &str) -> Option<Vec<u8>> {
    let (_, payload) = data_uri.split_once("base64,")?;
    let mut out = Vec::with_capacity(payload.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in payload.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => return None,
        } as u32;
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::decode_data_uri;
    use super::{CanvasRenderHost, SkiaRenderHost};

    #[test]
    fn measurement_follows_painter_font_changes_and_restore() {
        use jade_painter::Painter;

        let mut host = SkiaRenderHost::new(300.0, 300.0).unwrap();
        host.register_font(
            "Noto Sans JP",
            400,
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf"),
        )
        .unwrap();
        host.set_font("10pt 'Noto Sans JP'");
        let small = host.measure_text_width("PDF 日本語").unwrap();
        assert!(small > 0.0);
        let painter = host.painter();
        painter.save();
        // Renderer painting sets the painter directly. Its next measurement
        // may reuse the same tracked font without calling the host setter.
        painter.set_font("20pt 'Noto Sans JP'");
        assert!((host.measure_text_width("PDF 日本語").unwrap() - 2.0 * small).abs() < 1e-6);
        host.set_font("30pt 'Noto Sans JP'");
        painter.restore();
        assert!((host.measure_text_width("PDF 日本語").unwrap() - small).abs() < 1e-6);
    }

    #[test]
    fn page_surfaces_follow_renderer_geometry_and_reallocate_when_it_changes() {
        let mut host = SkiaRenderHost::new(816.0, 1056.0).unwrap();
        host.configure_base_canvas(793.6, 1122.4, false, 0.0)
            .unwrap();
        host.start_new_page(1122.4, 793.6, 0.0).unwrap();
        assert_eq!(host.page_dimensions(0), Some((793.6, 1122.4)));
        assert_eq!(host.page_dimensions(1), Some((1122.4, 793.6)));
        assert_eq!(host.page_dimensions(2), None);
        let (_, w, h) = host.pages.borrow()[1].read_bgra_premultiplied().unwrap();
        assert_eq!((w, h), (1123, 794));
        host.reset_pages().unwrap();
        host.configure_base_canvas(600.5, 800.25, false, 0.0)
            .unwrap();
        host.start_new_page(600.5, 800.25, 0.0).unwrap();
        assert_eq!(host.page_dimensions(1), Some((600.5, 800.25)));
        let (_, w, h) = host.pages.borrow()[1].read_bgra_premultiplied().unwrap();
        assert_eq!((w, h), (601, 801));
    }

    #[test]
    fn retained_page_pixels_require_a_complete_paint_after_invalidation() {
        let mut host = SkiaRenderHost::new(300.0, 300.0).unwrap();
        assert!(!host.page_has_rendered_pixels(0));
        host.mark_page_rendered(0);
        host.start_new_page(300.0, 300.0, 0.0).unwrap();
        assert!(!host.page_has_rendered_pixels(1));
        host.mark_page_rendered(1);
        host.finish_pagination(2, false).unwrap();
        assert!(host.page_has_rendered_pixels(0));
        assert!(!host.page_has_rendered_pixels(1));
        host.begin_render(true).unwrap();
        assert!(host.page_has_rendered_pixels(0));
        host.mark_page_rendered(1);
        host.finish_pagination(2, true).unwrap();
        assert!(host.page_has_rendered_pixels(1));
        host.ensure_page_size(1, 400.0, 300.0);
        assert!(!host.page_has_rendered_pixels(1));
        host.mark_page_rendered(1);
        host.forget_page_pixels(1);
        assert!(!host.page_has_rendered_pixels(1));
        host.mark_page_rendered(1);
        host.set_device_pixel_ratio(1.5).unwrap();
        assert!(!host.page_has_rendered_pixels(0));
        assert!(!host.page_has_rendered_pixels(1));
        host.mark_page_rendered(0);
        host.reset_pages().unwrap();
        assert!(!host.page_has_rendered_pixels(0));
    }

    #[test]
    fn retained_page_count_follows_authoritative_pagination() {
        let mut host = SkiaRenderHost::new(300.0, 300.0).unwrap();
        for _ in 0..2 {
            host.start_new_page(300.0, 300.0, 0.0).unwrap();
        }
        assert_eq!(host.page_count(), 3);

        // A stable edit only visits the first page, then restores the
        // completed pagination without discarding the retained surfaces.
        host.begin_render(true).unwrap();
        assert_eq!(host.page_count(), 3);
        host.finish_pagination(3, true).unwrap();
        assert_eq!(host.page_count(), 3);

        // A complete reflow can shrink the logical count while keeping the
        // allocation pool available for subsequent edits.
        host.finish_pagination(2, true).unwrap();
        assert_eq!(host.page_count(), 2);
        assert_eq!(host.pages.borrow().len(), 3);

        // A bounded fallback cannot decide whether the unseen tail shrank.
        host.pass_covers_whole_document.set(false);
        host.begin_render(false).unwrap();
        host.finish_pagination(1, false).unwrap();
        assert_eq!(host.page_count(), 2);
        // The same bound becomes authoritative if this edit removes the tail.
        host.finish_pagination(1, true).unwrap();
        assert_eq!(host.page_count(), 1);
        assert_eq!(host.pages.borrow().len(), 3);
        host.pass_covers_whole_document.set(true);
        host.begin_render(false).unwrap();
        assert_eq!(host.page_count(), 1);
    }

    #[test]
    fn band_edges_detect_a_shifted_stroke_but_ignore_interior_edits() {
        use jade_painter::Painter;
        let host = SkiaRenderHost::new(32.0, 32.0).unwrap();
        let painter = host.painter();
        painter.set_fill_style_str("#000000");
        painter.fill_rect(4.0, 2.0, 1.0, 28.0);
        let edges = || host.band_edge_pixels(0, 8, 24).unwrap();
        let before = edges();
        painter.fill_rect(10.0, 9.0, 4.0, 14.0);
        assert_eq!(edges(), before);
        for row in [8.0, 23.0] {
            painter.fill_rect(5.0, row, 1.0, 1.0);
            assert_ne!(edges(), before);
            painter.clear_rect(5.0, row, 1.0, 1.0);
            assert_eq!(edges(), before);
        }
    }

    #[test]
    fn a_raster_scale_multiplies_the_pixels_and_keeps_css_geometry() {
        let mut host = SkiaRenderHost::new(600.5, 800.25).unwrap();
        host.start_new_page(600.5, 800.25, 0.0).unwrap();
        host.set_device_pixel_ratio(2.0).unwrap();
        assert_eq!(host.device_pixel_ratio(), 2.0);
        assert_eq!(host.page_dimensions(1), Some((600.5, 800.25)));
        for page in host.pages.borrow().iter() {
            let (_, w, h) = page.read_bgra_premultiplied().unwrap();
            assert_eq!((w, h), (1201, 1601));
        }
        // A page the renderer adds afterwards comes at the same density.
        host.start_new_page(600.5, 800.25, 0.0).unwrap();
        let (_, w, h) = host.pages.borrow()[2].read_bgra_premultiplied().unwrap();
        assert_eq!((w, h), (1201, 1601));
        // Drawing stays in CSS pixels: a 10px square covers 20 device pixels.
        use jade_painter::Painter;
        let painter = host.painter();
        painter.set_fill_style_str("#000000");
        painter.fill_rect(0.0, 0.0, 10.0, 10.0);
        assert_eq!(painter.pixel(19, 19), Some((0, 0, 0, 255)));
        assert_eq!(painter.pixel(21, 21), Some((255, 255, 255, 255)));
    }

    #[test]
    fn a_base64_payload_decodes_to_its_bytes() {
        // "Man" is the canonical base64 example: three bytes, four characters,
        // no padding.
        assert_eq!(
            decode_data_uri("data:image/png;base64,TWFu").unwrap(),
            b"Man"
        );
        // One padding character means the last group carries two bytes.
        assert_eq!(
            decode_data_uri("data:image/png;base64,TWE=").unwrap(),
            b"Ma"
        );
        // Two mean it carries one.
        assert_eq!(decode_data_uri("data:image/png;base64,TQ==").unwrap(), b"M");
    }

    #[test]
    fn a_payload_that_is_not_base64_is_declined() {
        assert!(decode_data_uri("data:image/png,%89PNG").is_none());
        assert!(decode_data_uri("data:image/png;base64,not base64!").is_none());
    }
}
