//! Deferred painting: capture drawing now, paint it later.
//!
//! Word paints a page in layers — objects behind text, then the text, then
//! objects in front of text, each layer in `relativeHeight` order — while a
//! renderer reaches those objects one anchor paragraph at a time. A
//! [`RoutedPainter`] lets the renderer keep its single walk: while a capture
//! is active, drawing calls are stored as [`PaintOp`]s instead of reaching the
//! surface, and [`replay`] paints them onto the real painter once the page's
//! layer order is known.
//!
//! Measurement always reaches the real painter, and so does `set_font`
//! (besides being recorded), because text measured during a capture must use
//! the font the capture selected.

use crate::{
    FontProgram, ImageRect, ImageSource, OutlineText, Painter, TextMetrics, TextStrokeJoin,
};
use std::cell::RefCell;
use std::rc::Rc;

/// One captured drawing call, with its arguments owned.
#[derive(Clone, Debug, PartialEq)]
pub enum PaintOp {
    DrawImage {
        key: Rc<str>,
        bytes: Rc<[u8]>,
        source: Option<[f64; 4]>,
        destination: ImageRect,
    },
    Save,
    Restore,
    Translate(f64, f64),
    Scale(f64, f64),
    Rotate(f64),
    TextBoxLayer([f64; 4], Rc<[PaintOp]>),
    TextSceneLayer([f64; 4], Rc<[PaintOp]>),
    SetFillStyle(Rc<str>),
    SetStrokeStyle(Rc<str>),
    SetLineWidth(f64),
    SetGlobalAlpha(f64),
    SetLineDash(Vec<f64>),
    SetShadowColor(Rc<str>),
    SetShadowBlur(f64),
    SetShadowOffsetX(f64),
    SetShadowOffsetY(f64),
    SetBlurFilter(f64),
    SetFont(Rc<str>),
    SetTextBaseline(Rc<str>),
    FillText(Rc<str>, f64, f64),
    /// A scaled face at an unscaled origin. Keep the point coordinates
    /// until the PDF painter has chosen its page transform.
    FillScaledScalar(char, f64, f64, f64),
    FillTextWithShapingContext(Rc<str>, Rc<str>, f64, f64),
    FillUprightText(Rc<str>, f64, f64),
    OutlineText(Rc<str>, OutlineText),
    /// [`Painter::try_fill_shaped_text`]: the text, its clusters (byte
    /// offset, x) and `y`; drawn a cluster at a time at replay when the
    /// painter cannot shape it.
    FillShapedText(Rc<str>, Rc<[(usize, f64)]>, f64),
    StrokeText(Rc<str>, f64, f64),
    StrokeTextAsPath(Rc<str>, f64, f64, TextStrokeJoin),
    FillTextDecoration(Rc<str>, f64, f64),
    FillTextDecorationPath(Rc<str>, f64, f64),
    FillRect(f64, f64, f64, f64),
    HorizontalGradientRect(ImageRect, [u8; 4], [u8; 4]),
    ClearRect(f64, f64, f64, f64),
    StrokeRect(f64, f64, f64, f64),
    BeginPath,
    ClosePath,
    MoveTo(f64, f64),
    LineTo(f64, f64),
    Rect(f64, f64, f64, f64),
    Arc(f64, f64, f64, f64, f64),
    QuadraticCurveTo(f64, f64, f64, f64),
    BezierCurveTo(f64, f64, f64, f64, f64, f64),
    Ellipse(f64, f64, f64, f64, f64, f64, f64),
    EllipseAnticlockwise(f64, f64, f64, f64, f64, f64, f64, bool),
    Fill,
    Stroke,
    Clip,
    UseFillStyleForStroke,
    /// The tagged-PDF structure node what follows belongs to (see
    /// [`Painter::set_structure_node`]).
    StructureNode(i32),
    /// A drawing step the capturing code performs itself at replay time —
    /// typically a host-level image draw that does not go through
    /// [`Painter`]. The number identifies it to the caller of [`replay`].
    Marker(usize),
}

/// The shared buffer a capture writes into.
pub type CaptureSink = Rc<RefCell<Vec<PaintOp>>>;

/// Creates an empty capture buffer.
pub fn new_sink() -> CaptureSink {
    Rc::new(RefCell::new(Vec::new()))
}

/// A painter that either forwards to `inner` or, while `sink` is set, records.
#[derive(Clone)]
pub struct RoutedPainter<P> {
    inner: P,
    sink: Option<CaptureSink>,
}

impl<P> RoutedPainter<P> {
    /// Paints straight onto `inner`.
    pub fn direct(inner: P) -> Self {
        Self { inner, sink: None }
    }

    /// Records into `sink` when it is set, otherwise paints onto `inner`.
    pub fn new(inner: P, sink: Option<CaptureSink>) -> Self {
        Self { inner, sink }
    }

    /// The painter the drawing would reach without a capture.
    pub fn inner(&self) -> &P {
        &self.inner
    }

    /// Whether drawing is currently being recorded.
    pub fn is_capturing(&self) -> bool {
        self.sink.is_some()
    }

    /// Records `op` and reports true, or reports false when not capturing.
    fn record(&self, op: impl FnOnce() -> PaintOp) -> bool {
        match &self.sink {
            Some(sink) => {
                sink.borrow_mut().push(op());
                true
            }
            None => false,
        }
    }
}

/// Paints `ops` onto `painter`; `on_marker` performs each [`PaintOp::Marker`].
pub fn replay<P: Painter>(
    ops: &[PaintOp],
    painter: &P,
    mut on_marker: impl FnMut(usize),
) -> Result<(), P::Error> {
    replay_layer(ops, painter, &mut on_marker)
}

fn replay_layer<P: Painter>(
    ops: &[PaintOp],
    painter: &P,
    on_marker: &mut dyn FnMut(usize),
) -> Result<(), P::Error> {
    for op in ops {
        match op {
            PaintOp::DrawImage {
                key,
                bytes,
                source,
                destination,
            } => {
                painter.draw_image(ImageSource { key, bytes }, *source, *destination)?;
            }
            PaintOp::Save => painter.save(),
            PaintOp::Restore => painter.restore(),
            PaintOp::Translate(x, y) => painter.translate(*x, *y)?,
            PaintOp::Scale(x, y) => painter.scale(*x, *y)?,
            PaintOp::Rotate(angle) => painter.rotate(*angle)?,
            PaintOp::TextBoxLayer(bounds, children) => {
                painter
                    .with_text_box_layer(*bounds, || replay_layer(children, painter, on_marker))?;
            }
            PaintOp::TextSceneLayer(bounds, children) => {
                painter.with_text_scene_layer(*bounds, || {
                    replay_layer(children, painter, on_marker)
                })?;
            }
            PaintOp::SetFillStyle(value) => painter.set_fill_style_str(value),
            PaintOp::SetStrokeStyle(value) => painter.set_stroke_style_str(value),
            PaintOp::SetLineWidth(width) => painter.set_line_width(*width),
            PaintOp::SetGlobalAlpha(alpha) => painter.set_global_alpha(*alpha),
            PaintOp::SetLineDash(segments) => painter.set_line_dash(segments),
            PaintOp::SetShadowColor(value) => painter.set_shadow_color(value),
            PaintOp::SetShadowBlur(value) => painter.set_shadow_blur(*value),
            PaintOp::SetShadowOffsetX(value) => painter.set_shadow_offset_x(*value),
            PaintOp::SetShadowOffsetY(value) => painter.set_shadow_offset_y(*value),
            PaintOp::SetBlurFilter(radius) => painter.set_blur_filter(*radius),
            PaintOp::SetFont(value) => painter.set_font_rc(value),
            PaintOp::SetTextBaseline(value) => painter.set_text_baseline(value),
            PaintOp::FillText(text, x, y) => painter.fill_text(text, *x, *y)?,
            PaintOp::FillScaledScalar(ch, x, y, scale) => {
                painter.fill_scaled_scalar(*ch, *x, *y, *scale)?;
            }
            PaintOp::FillTextWithShapingContext(text, shaped_text, x, y) => {
                painter.fill_text_with_shaping_context(text, shaped_text, *x, *y)?;
            }
            PaintOp::FillUprightText(text, x, y) => painter.fill_upright_text(text, *x, *y)?,
            PaintOp::OutlineText(text, metrics) => painter.record_outline_text(text, *metrics),
            PaintOp::FillShapedText(text, clusters, y) => {
                if !painter.try_fill_shaped_text(text, clusters, *y)? {
                    for (index, (start, x)) in clusters.iter().enumerate() {
                        let end = clusters
                            .get(index + 1)
                            .map_or(text.len(), |(next, _)| *next);
                        if let Some(cluster) = text.get(*start..end) {
                            painter.fill_text(cluster, *x, *y)?;
                        }
                    }
                }
            }
            PaintOp::StrokeText(text, x, y) => painter.stroke_text(text, *x, *y)?,
            PaintOp::StrokeTextAsPath(text, x, y, join) => {
                painter.stroke_text_as_path(text, *x, *y, *join)?
            }
            PaintOp::FillTextDecoration(text, x, y) => {
                painter.fill_text_decoration(text, *x, *y)?
            }
            PaintOp::FillTextDecorationPath(text, x, y) => {
                painter.fill_text_decoration_path(text, *x, *y)?
            }
            PaintOp::FillRect(x, y, w, h) => painter.fill_rect(*x, *y, *w, *h),
            PaintOp::HorizontalGradientRect(rect, start, end) => {
                painter.fill_horizontal_gradient_rect(*rect, *start, *end)?
            }
            PaintOp::ClearRect(x, y, w, h) => painter.clear_rect(*x, *y, *w, *h),
            PaintOp::StrokeRect(x, y, w, h) => painter.stroke_rect(*x, *y, *w, *h),
            PaintOp::BeginPath => painter.begin_path(),
            PaintOp::ClosePath => painter.close_path(),
            PaintOp::MoveTo(x, y) => painter.move_to(*x, *y),
            PaintOp::LineTo(x, y) => painter.line_to(*x, *y),
            PaintOp::Rect(x, y, w, h) => painter.rect(*x, *y, *w, *h),
            PaintOp::Arc(x, y, r, start, end) => painter.arc(*x, *y, *r, *start, *end)?,
            PaintOp::QuadraticCurveTo(cx, cy, x, y) => painter.quadratic_curve_to(*cx, *cy, *x, *y),
            PaintOp::BezierCurveTo(c1x, c1y, c2x, c2y, x, y) => {
                painter.bezier_curve_to(*c1x, *c1y, *c2x, *c2y, *x, *y)
            }
            PaintOp::Ellipse(x, y, rx, ry, rotation, start, end) => {
                painter.ellipse(*x, *y, *rx, *ry, *rotation, *start, *end)?
            }
            PaintOp::EllipseAnticlockwise(x, y, rx, ry, rotation, start, end, anticlockwise) => {
                painter.ellipse_with_anticlockwise(
                    *x,
                    *y,
                    *rx,
                    *ry,
                    *rotation,
                    *start,
                    *end,
                    *anticlockwise,
                )?
            }
            PaintOp::Fill => painter.fill(),
            PaintOp::Stroke => painter.stroke(),
            PaintOp::Clip => painter.clip(),
            PaintOp::UseFillStyleForStroke => painter.use_fill_style_for_stroke(),
            PaintOp::StructureNode(node) => painter.set_structure_node(*node),
            PaintOp::Marker(id) => on_marker(*id),
        }
    }
    Ok(())
}

impl<P: Painter> Painter for RoutedPainter<P> {
    type Error = P::Error;

    fn registered_font_families(&self) -> Option<Vec<String>> {
        self.inner.registered_font_families()
    }

    // Tagged PDF marks go where the drawing goes: into a capture, to be
    // replayed with it, or on to the painter — never dropped.
    fn set_structure_node(&self, node: i32) {
        if !self.record(|| PaintOp::StructureNode(node)) {
            self.inner.set_structure_node(node);
        }
    }

    fn draw_image(
        &self,
        image: ImageSource<'_>,
        source: Option<[f64; 4]>,
        destination: ImageRect,
    ) -> Result<bool, Self::Error> {
        if self.record(|| PaintOp::DrawImage {
            key: Rc::from(image.key),
            bytes: Rc::from(image.bytes),
            source,
            destination,
        }) {
            return Ok(true);
        }
        self.inner.draw_image(image, source, destination)
    }

    fn save(&self) {
        if !self.record(|| PaintOp::Save) {
            self.inner.save();
        }
    }

    fn restore(&self) {
        if !self.record(|| PaintOp::Restore) {
            self.inner.restore();
        }
    }

    fn translate(&self, x: f64, y: f64) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::Translate(x, y)) {
            return Ok(());
        }
        self.inner.translate(x, y)
    }

    fn scale(&self, x: f64, y: f64) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::Scale(x, y)) {
            return Ok(());
        }
        self.inner.scale(x, y)
    }

    fn rotate(&self, angle: f64) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::Rotate(angle)) {
            return Ok(());
        }
        self.inner.rotate(angle)
    }

    fn with_text_box_layer<T>(&self, bounds: [f64; 4], draw: impl FnOnce() -> T) -> T {
        let Some(sink) = &self.sink else {
            return self.inner.with_text_box_layer(bounds, draw);
        };
        let start = sink.borrow().len();
        let result = draw();
        let mut ops = sink.borrow_mut();
        let children = ops.split_off(start);
        ops.push(PaintOp::TextBoxLayer(bounds, children.into()));
        result
    }

    fn with_text_scene_layer<T>(&self, bounds: [f64; 4], draw: impl FnOnce() -> T) -> T {
        let Some(sink) = &self.sink else {
            return self.inner.with_text_scene_layer(bounds, draw);
        };
        let start = sink.borrow().len();
        let result = draw();
        let mut ops = sink.borrow_mut();
        let children = ops.split_off(start);
        ops.push(PaintOp::TextSceneLayer(bounds, children.into()));
        result
    }

    fn set_fill_style_str(&self, value: &str) {
        if !self.record(|| PaintOp::SetFillStyle(Rc::from(value))) {
            self.inner.set_fill_style_str(value);
        }
    }

    fn set_stroke_style_str(&self, value: &str) {
        if !self.record(|| PaintOp::SetStrokeStyle(Rc::from(value))) {
            self.inner.set_stroke_style_str(value);
        }
    }

    fn set_line_width(&self, width: f64) {
        if !self.record(|| PaintOp::SetLineWidth(width)) {
            self.inner.set_line_width(width);
        }
    }

    fn set_global_alpha(&self, alpha: f64) {
        if !self.record(|| PaintOp::SetGlobalAlpha(alpha)) {
            self.inner.set_global_alpha(alpha);
        }
    }

    fn set_line_dash(&self, segments: &[f64]) {
        if !self.record(|| PaintOp::SetLineDash(segments.to_vec())) {
            self.inner.set_line_dash(segments);
        }
    }

    fn set_shadow_color(&self, value: &str) {
        if !self.record(|| PaintOp::SetShadowColor(Rc::from(value))) {
            self.inner.set_shadow_color(value);
        }
    }

    fn set_shadow_blur(&self, value: f64) {
        if !self.record(|| PaintOp::SetShadowBlur(value)) {
            self.inner.set_shadow_blur(value);
        }
    }

    fn set_shadow_offset_x(&self, value: f64) {
        if !self.record(|| PaintOp::SetShadowOffsetX(value)) {
            self.inner.set_shadow_offset_x(value);
        }
    }

    fn set_shadow_offset_y(&self, value: f64) {
        if !self.record(|| PaintOp::SetShadowOffsetY(value)) {
            self.inner.set_shadow_offset_y(value);
        }
    }

    fn set_blur_filter(&self, radius_px: f64) {
        if !self.record(|| PaintOp::SetBlurFilter(radius_px)) {
            self.inner.set_blur_filter(radius_px);
        }
    }

    /// Recorded *and* applied: text measured inside a capture must see the
    /// font the capture chose.
    fn set_font(&self, value: &str) {
        self.record(|| PaintOp::SetFont(Rc::from(value)));
        self.inner.set_font(value);
    }

    fn set_font_rc(&self, value: &Rc<str>) {
        self.record(|| PaintOp::SetFont(Rc::clone(value)));
        self.inner.set_font_rc(value);
    }

    fn set_text_baseline(&self, value: &str) {
        if !self.record(|| PaintOp::SetTextBaseline(Rc::from(value))) {
            self.inner.set_text_baseline(value);
        }
    }

    fn text_output_dpi(&self) -> Option<f64> {
        self.inner.text_output_dpi()
    }

    fn fill_text(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::FillText(Rc::from(text), x, y)) {
            return Ok(());
        }
        self.inner.fill_text(text, x, y)
    }

    fn fill_scaled_scalar(
        &self,
        scalar: char,
        x: f64,
        y: f64,
        scale_x: f64,
    ) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::FillScaledScalar(scalar, x, y, scale_x)) {
            return Ok(());
        }
        self.inner.fill_scaled_scalar(scalar, x, y, scale_x)
    }

    fn fill_text_with_shaping_context(
        &self,
        text: &str,
        shaped_text: &str,
        x: f64,
        y: f64,
    ) -> Result<(), Self::Error> {
        if self.record(|| {
            PaintOp::FillTextWithShapingContext(Rc::from(text), Rc::from(shaped_text), x, y)
        }) {
            return Ok(());
        }
        self.inner
            .fill_text_with_shaping_context(text, shaped_text, x, y)
    }

    fn fill_upright_text(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::FillUprightText(Rc::from(text), x, y)) {
            return Ok(());
        }
        self.inner.fill_upright_text(text, x, y)
    }

    fn is_vector_output(&self) -> bool {
        self.inner.is_vector_output()
    }

    fn supports_font_glyphs(&self) -> bool {
        !self.is_capturing() && self.inner.supports_font_glyphs()
    }

    fn try_fill_font_glyph(
        &self,
        text: &str,
        program: &FontProgram,
        glyph: u16,
        font_units_scale: f64,
        origin: (f64, f64),
    ) -> Result<bool, Self::Error> {
        // Keep the caller's exact outline during deferred capture. A replay
        // backend may differ from the surface on which the capture began.
        if self.is_capturing() {
            return Ok(false);
        }
        self.inner
            .try_fill_font_glyph(text, program, glyph, font_units_scale, origin)
    }

    fn supports_outline_text(&self) -> bool {
        self.inner.supports_outline_text()
    }

    fn record_outline_text(&self, text: &str, metrics: OutlineText) {
        if !self.record(|| PaintOp::OutlineText(Rc::from(text), metrics)) {
            self.inner.record_outline_text(text, metrics);
        }
    }

    /// Recorded whole, so the shaping (a ligature for its letters) happens
    /// when the capture is painted.
    fn try_fill_shaped_text(
        &self,
        text: &str,
        clusters: &[(usize, f64)],
        y: f64,
    ) -> Result<bool, Self::Error> {
        if self.record(|| PaintOp::FillShapedText(Rc::from(text), Rc::from(clusters), y)) {
            return Ok(true);
        }
        self.inner.try_fill_shaped_text(text, clusters, y)
    }

    fn stroke_text(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::StrokeText(Rc::from(text), x, y)) {
            return Ok(());
        }
        self.inner.stroke_text(text, x, y)
    }

    fn stroke_text_as_path(
        &self,
        text: &str,
        x: f64,
        y: f64,
        join: TextStrokeJoin,
    ) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::StrokeTextAsPath(Rc::from(text), x, y, join)) {
            Ok(())
        } else {
            self.inner.stroke_text_as_path(text, x, y, join)
        }
    }

    fn fill_text_decoration(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::FillTextDecoration(Rc::from(text), x, y)) {
            Ok(())
        } else {
            self.inner.fill_text_decoration(text, x, y)
        }
    }

    fn supports_text_decoration_paths(&self) -> bool {
        self.inner.supports_text_decoration_paths()
    }

    fn fill_text_decoration_path(&self, text: &str, x: f64, y: f64) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::FillTextDecorationPath(Rc::from(text), x, y)) {
            Ok(())
        } else {
            self.inner.fill_text_decoration_path(text, x, y)
        }
    }

    fn measure_text_width(&self, text: &str) -> Result<f64, Self::Error> {
        self.inner.measure_text_width(text)
    }

    fn measure_windows_pdf_ascii_widths(
        &self,
        text: &str,
    ) -> Result<Option<Vec<f64>>, Self::Error> {
        self.inner.measure_windows_pdf_ascii_widths(text)
    }

    fn measure_upright_vertical_advance(&self, text: &str) -> Result<Option<f64>, Self::Error> {
        self.inner.measure_upright_vertical_advance(text)
    }

    fn measure_upright_vertical_origin(&self, text: &str) -> Result<Option<f64>, Self::Error> {
        self.inner.measure_upright_vertical_origin(text)
    }

    fn measure_text_metrics(&self, text: &str) -> Result<TextMetrics, Self::Error> {
        self.inner.measure_text_metrics(text)
    }

    fn fill_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        if !self.record(|| PaintOp::FillRect(x, y, width, height)) {
            self.inner.fill_rect(x, y, width, height);
        }
    }

    fn fill_horizontal_gradient_rect(
        &self,
        rect: ImageRect,
        start: [u8; 4],
        end: [u8; 4],
    ) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::HorizontalGradientRect(rect, start, end)) {
            return Ok(());
        }
        self.inner.fill_horizontal_gradient_rect(rect, start, end)
    }

    fn clear_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        if !self.record(|| PaintOp::ClearRect(x, y, width, height)) {
            self.inner.clear_rect(x, y, width, height);
        }
    }

    fn stroke_rect(&self, x: f64, y: f64, width: f64, height: f64) {
        if !self.record(|| PaintOp::StrokeRect(x, y, width, height)) {
            self.inner.stroke_rect(x, y, width, height);
        }
    }

    fn begin_path(&self) {
        if !self.record(|| PaintOp::BeginPath) {
            self.inner.begin_path();
        }
    }

    fn close_path(&self) {
        if !self.record(|| PaintOp::ClosePath) {
            self.inner.close_path();
        }
    }

    fn move_to(&self, x: f64, y: f64) {
        if !self.record(|| PaintOp::MoveTo(x, y)) {
            self.inner.move_to(x, y);
        }
    }

    fn line_to(&self, x: f64, y: f64) {
        if !self.record(|| PaintOp::LineTo(x, y)) {
            self.inner.line_to(x, y);
        }
    }

    fn rect(&self, x: f64, y: f64, width: f64, height: f64) {
        if !self.record(|| PaintOp::Rect(x, y, width, height)) {
            self.inner.rect(x, y, width, height);
        }
    }

    fn arc(
        &self,
        x: f64,
        y: f64,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
    ) -> Result<(), Self::Error> {
        if self.record(|| PaintOp::Arc(x, y, radius, start_angle, end_angle)) {
            return Ok(());
        }
        self.inner.arc(x, y, radius, start_angle, end_angle)
    }

    fn quadratic_curve_to(&self, cp_x: f64, cp_y: f64, x: f64, y: f64) {
        if !self.record(|| PaintOp::QuadraticCurveTo(cp_x, cp_y, x, y)) {
            self.inner.quadratic_curve_to(cp_x, cp_y, x, y);
        }
    }

    fn bezier_curve_to(&self, cp1_x: f64, cp1_y: f64, cp2_x: f64, cp2_y: f64, x: f64, y: f64) {
        if !self.record(|| PaintOp::BezierCurveTo(cp1_x, cp1_y, cp2_x, cp2_y, x, y)) {
            self.inner.bezier_curve_to(cp1_x, cp1_y, cp2_x, cp2_y, x, y);
        }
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
        if self
            .record(|| PaintOp::Ellipse(x, y, radius_x, radius_y, rotation, start_angle, end_angle))
        {
            return Ok(());
        }
        self.inner
            .ellipse(x, y, radius_x, radius_y, rotation, start_angle, end_angle)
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
        if self.record(|| {
            PaintOp::EllipseAnticlockwise(
                x,
                y,
                radius_x,
                radius_y,
                rotation,
                start_angle,
                end_angle,
                anticlockwise,
            )
        }) {
            return Ok(());
        }
        self.inner.ellipse_with_anticlockwise(
            x,
            y,
            radius_x,
            radius_y,
            rotation,
            start_angle,
            end_angle,
            anticlockwise,
        )
    }

    fn fill(&self) {
        if !self.record(|| PaintOp::Fill) {
            self.inner.fill();
        }
    }

    fn stroke(&self) {
        if !self.record(|| PaintOp::Stroke) {
            self.inner.stroke();
        }
    }

    fn clip(&self) {
        if !self.record(|| PaintOp::Clip) {
            self.inner.clip();
        }
    }

    fn use_fill_style_for_stroke(&self) {
        if !self.record(|| PaintOp::UseFillStyleForStroke) {
            self.inner.use_fill_style_for_stroke();
        }
    }

    #[inline]
    fn min_glyph_run_batch_len(&self) -> usize {
        self.inner.min_glyph_run_batch_len()
    }

    /// A capture declines the batch so the caller draws glyph by glyph; the
    /// pixels are the same and every glyph is recorded.
    fn try_fill_glyph_run_batch(
        &self,
        text: &str,
        x_positions: &[f64],
        y: f64,
    ) -> Result<bool, Self::Error> {
        if self.is_capturing() {
            return Ok(false);
        }
        self.inner.try_fill_glyph_run_batch(text, x_positions, y)
    }

    fn try_fill_glyph_run_batch_multi_font(
        &self,
        text: &str,
        x_positions: &[f64],
        font_indexes: &[u16],
        fonts: &[Rc<str>],
        y: f64,
    ) -> Result<bool, Self::Error> {
        if self.is_capturing() {
            return Ok(false);
        }
        self.inner
            .try_fill_glyph_run_batch_multi_font(text, x_positions, font_indexes, fonts, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::{Op, RecordingPainter};

    #[test]
    fn shared_font_defaults_and_direct_routes_apply_each_call() {
        for descriptor in ["", "12px Arial", "ot:liga 12px '日本語 😀'"] {
            let surface = RecordingPainter::new();
            let font: Rc<str> = Rc::from(descriptor);
            surface.set_font_rc(&font);
            let direct = RoutedPainter::direct(surface.clone());
            direct.set_font_rc(&font);
            direct.clone().set_font_rc(&font);
            assert_eq!(surface.ops(), vec![Op::SetFont(descriptor.into()); 3]);
            assert_eq!(Rc::strong_count(&font), 1);
        }
    }

    #[test]
    fn nested_captures_share_fonts_and_apply_them_before_measurement() {
        let surface = RecordingPainter::with_width_per_char(2.0);
        let outer_sink = new_sink();
        let inner_sink = new_sink();
        let outer = RoutedPainter::new(surface.clone(), Some(outer_sink.clone()));
        let inner = RoutedPainter::new(outer, Some(inner_sink.clone()));
        let font: Rc<str> = Rc::from("12px Arial");
        inner.clone().set_font_rc(&font);
        assert_eq!(inner.measure_text_width("日本語😀"), Ok(8.0));
        for sink in [&outer_sink, &inner_sink] {
            let ops = sink.borrow();
            let [PaintOp::SetFont(captured)] = ops.as_slice() else {
                panic!("unexpected captured operations: {ops:?}");
            };
            assert!(Rc::ptr_eq(captured, &font));
        }
        assert_eq!(
            surface.ops(),
            vec![
                Op::SetFont("12px Arial".into()),
                Op::MeasureText("日本語😀".into())
            ]
        );
    }

    #[test]
    fn replay_retains_shared_font_until_captures_are_released() {
        let first_sink = new_sink();
        let first = RoutedPainter::new(RecordingPainter::new(), Some(first_sink.clone()));
        let mut font: Rc<str> = Rc::from("12px Arial");
        let original = Rc::downgrade(&font);
        first.set_font_rc(&font);

        let surface = RecordingPainter::new();
        let second_sink = new_sink();
        let second = RoutedPainter::new(surface.clone(), Some(second_sink.clone()));
        replay(&first_sink.borrow(), &second, |_| {}).unwrap();
        {
            let ops = second_sink.borrow();
            let [PaintOp::SetFont(captured)] = ops.as_slice() else {
                panic!("unexpected replayed operations: {ops:?}");
            };
            assert!(Rc::ptr_eq(captured, &font));
        }
        Rc::make_mut(&mut font).make_ascii_uppercase();
        drop(font);
        first_sink.borrow_mut().clear();
        assert!(original.upgrade().is_some());
        surface.clear();
        replay(&second_sink.borrow(), &surface, |_| {}).unwrap();
        assert_eq!(surface.ops(), vec![Op::SetFont("12px Arial".into())]);
        second_sink.borrow_mut().clear();
        assert!(original.upgrade().is_none());
    }

    #[test]
    fn a_capture_paints_nothing_until_it_is_replayed() {
        let surface = RecordingPainter::new();
        let sink = new_sink();
        let captured = RoutedPainter::new(surface.clone(), Some(sink.clone()));
        captured.set_fill_style_str("#ff0000");
        captured.fill_rect(1.0, 2.0, 3.0, 4.0);
        captured.set_font("12px Arial");
        // Only the font reaches the surface, so measurement inside the capture
        // sees it.
        assert_eq!(surface.ops(), vec![Op::SetFont("12px Arial".into())]);

        surface.clear();
        replay(&sink.borrow(), &surface, |_| {}).unwrap();
        assert_eq!(
            surface.ops(),
            vec![
                Op::SetFillStyle("#ff0000".into()),
                Op::FillRect(1.0, 2.0, 3.0, 4.0),
                Op::SetFont("12px Arial".into()),
            ]
        );
    }

    #[test]
    fn recorded_box_layers_keep_nested_operations_and_markers_in_order() {
        let surface = RecordingPainter::new();
        let sink = new_sink();
        let captured = RoutedPainter::new(surface.clone(), Some(sink.clone()));
        let bounds = [1.0, 2.0, 30.0, 10.0];
        captured.save();
        let value = captured.with_text_box_layer(bounds, || {
            captured.fill_rect(1.0, 2.0, 3.0, 4.0);
            captured.with_text_box_layer(bounds, || sink.borrow_mut().push(PaintOp::Marker(9)));
            42
        });
        captured.restore();
        assert_eq!(value, 42);
        assert!(surface.ops().is_empty());
        let ops = sink.borrow();
        assert!(
            matches!(ops.as_slice(), [PaintOp::Save, PaintOp::TextBoxLayer(rect, _), PaintOp::Restore] if *rect == bounds)
        );
        let mut seen = Vec::new();
        replay(&ops, &surface, |id| seen.push((id, surface.ops().len()))).unwrap();
        assert_eq!(seen, vec![(9, 2)]);
        assert_eq!(
            surface.ops(),
            vec![Op::Save, Op::FillRect(1.0, 2.0, 3.0, 4.0), Op::Restore]
        );
    }

    #[test]
    fn markers_hand_control_back_to_the_caller() {
        let surface = RecordingPainter::new();
        let mut seen = Vec::new();
        replay(
            &[PaintOp::Save, PaintOp::Marker(7), PaintOp::Restore],
            &surface,
            |id| seen.push(id),
        )
        .unwrap();
        assert_eq!(seen, vec![7]);
        assert_eq!(surface.ops(), vec![Op::Save, Op::Restore]);
    }

    #[test]
    fn structure_nodes_are_captured_and_replayed_in_order() {
        let sink = new_sink();
        let captured = RoutedPainter::new(RecordingPainter::new(), Some(sink.clone()));
        captured.set_structure_node(3);
        captured.fill_rect(0.0, 0.0, 1.0, 1.0);
        captured.set_structure_node(0);
        let ops = sink.borrow();
        assert!(matches!(ops[0], PaintOp::StructureNode(3)));
        assert!(matches!(ops[1], PaintOp::FillRect(..)));
        assert!(matches!(ops[2], PaintOp::StructureNode(0)));
    }

    #[test]
    fn a_capture_declines_glyph_batches() {
        let sink = new_sink();
        let captured = RoutedPainter::new(RecordingPainter::new(), Some(sink));
        assert!(!captured
            .try_fill_glyph_run_batch("ab", &[0.0, 1.0], 0.0)
            .unwrap());
    }

    #[test]
    fn captured_scaled_scalar_keeps_its_origin_and_scale_on_replay() {
        let source = new_sink();
        let destination = new_sink();
        let first = RoutedPainter::new(RecordingPainter::new(), Some(source.clone()));
        let second = RoutedPainter::new(RecordingPainter::new(), Some(destination.clone()));
        let x = 117.62 * 4.0 / 3.0;
        let scale = 41.0 / 42.0;
        first.fill_scaled_scalar('春', x, 90.0, scale).unwrap();
        replay(&source.borrow(), &second, |_| {}).unwrap();
        assert_eq!(
            destination.borrow().as_slice(),
            &[PaintOp::FillScaledScalar('春', x, 90.0, scale)]
        );
    }

    #[test]
    fn captured_outline_strokes_retain_path_intent_through_replay() {
        let surface = RecordingPainter::new();
        let sink = new_sink();
        let captured = RoutedPainter::new(surface.clone(), Some(sink.clone()));
        captured
            .stroke_text_as_path("A", 12.0, 34.0, TextStrokeJoin::Miter)
            .unwrap();
        captured.fill_text_decoration("B", 56.0, 78.0).unwrap();
        assert!(surface.ops().is_empty());
        assert_eq!(
            sink.borrow().as_slice(),
            &[
                PaintOp::StrokeTextAsPath(Rc::from("A"), 12.0, 34.0, TextStrokeJoin::Miter),
                PaintOp::FillTextDecoration(Rc::from("B"), 56.0, 78.0),
            ]
        );
        // Backends without scalable contours keep their existing stroke API.
        replay(&sink.borrow(), &surface, |_| {}).unwrap();
        assert_eq!(
            surface.ops(),
            vec![
                Op::StrokeText("A".into(), 12.0, 34.0),
                Op::FillText("B".into(), 56.0, 78.0),
            ]
        );
    }
}
