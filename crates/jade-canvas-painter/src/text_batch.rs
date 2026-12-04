use std::rc::Rc;

#[cfg(target_arch = "wasm32")]
use js_sys::{Array as JsArray, Float64Array, Uint16Array};
#[cfg(target_arch = "wasm32")]
use std::cell::RefCell;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsValue;
use web_sys::CanvasRenderingContext2d;

/// Minimum glyph-run length (in UTF-16 code units) for the batched
/// `__jadeFillTextGlyphRun*` helper. Runs shorter than this fall back to the
/// per-glyph `fill_text` loop, which crosses the wasm→JS string boundary once
/// per glyph (one `decodeText`).
///
/// Tuned from `capture-edit-scroll-trace` on yokohama.docx (dense CJK body):
/// the value gates the initial-render immediate draw *and* the draw-command
/// replay (both call `fill_bmp_glyph_run_batch*`). CJK body text segments into
/// many sub-16-glyph runs, so a threshold of 16 left ~20% of drawn glyphs on
/// the per-glyph path. Lowering to 4 cuts the fallback share to ~5% (batching
/// ~76% of the previously-unbatched glyphs) and drops the worker
/// decode+fillText+decodeText+set_font self-time cluster ~14% per sample
/// (2.04% → 1.75% of worker samples). Going to 2 removes a further ~3pp of
/// fallback glyphs but showed no additional worker-time gain (the batch's
/// fixed per-call overhead — one typed-array copy plus the JS-side loop — is
/// least amortized on 2-3 glyph runs), so 4 is the sweet spot. Output is
/// pixel-identical at any threshold: the JS helper draws each glyph with its
/// own `fillText(charAt(i), xPositions[i], y)` — the batch only concatenates
/// for the boundary transfer, never for shaping.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const MIN_GLYPH_RUN_BATCH_LEN: usize = 4;

#[cfg(any(target_arch = "wasm32", test))]
#[inline]
fn glyph_batch_matches(text: &str, positions: usize) -> bool {
    if positions < MIN_GLYPH_RUN_BATCH_LEN || positions > text.len() {
        return false;
    }
    if positions == text.len() {
        return text.is_ascii();
    }

    // Each UTF-8 leading byte contributes one UTF-16 unit; a four-byte
    // lead contributes a second. Mark both classes in the high bit of each
    // byte lane before counting the marks eight bytes at a time.
    const BYTE_HIGH_BITS: u64 = 0x8080_8080_8080_8080;
    let (chunks, tail) = text.as_bytes().as_chunks::<8>();
    let units: usize = chunks
        .iter()
        .map(|&chunk| {
            let bytes = u64::from_ne_bytes(chunk);
            let starts = !(bytes & !(bytes << 1)) & BYTE_HIGH_BITS;
            let supplementary = bytes & (bytes << 1) & (bytes << 2) & (bytes << 3) & BYTE_HIGH_BITS;
            (starts.count_ones() + supplementary.count_ones()) as usize
        })
        .sum();
    let tail_units: usize = tail
        .iter()
        .map(|&byte| usize::from(byte & 0xc0 != 0x80) + usize::from(byte >= 0xf0))
        .sum();
    units + tail_units == positions
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(inline_js = r#"
let textCapture = null;
let captureDigitOffsets = false;
let textVisibilityFilter;
export function __jadeBeginTextCapture(withDigitOffsets, visibilityFilter) {
  textVisibilityFilter = visibilityFilter;
  textCapture = new WeakMap();
  captureDigitOffsets = withDigitOffsets;
}
export function __jadeEndTextCapture() {
  textCapture = null;
  textVisibilityFilter = undefined;
}
// A numeric run can be painted by one fillText. Recover its glyph origins
// only when its measured prefixes and full width agree with individual
// advances. Leave shaped or otherwise non-additive text as a single run.
function numericGlyphOffsets(ctx, text, width) {
  if (!/^[0-9]{2,}$/.test(text)) return undefined;
  const offsets = [];
  let advance = 0;
  for (let i = 0; i < text.length; i++) {
    if (i > 0 && Math.abs(advance - ctx.measureText(text.slice(0, i)).width) > 1e-5) {
      return undefined;
    }
    offsets.push(advance);
    advance += ctx.measureText(text[i]).width;
  }
  return Math.abs(advance - width) <= 1e-5 ? offsets : undefined;
}
export function __jadeCaptureText(ctx, text, x, y, shapedText = text) {
  if (!textCapture || !text || ctx.globalAlpha === 0) return;
  let state = textCapture.get(ctx);
  if (!state) { state = { runs: [], metrics: new Map() }; textCapture.set(ctx, state); }
  const key = JSON.stringify([ctx.font, ctx.textBaseline, shapedText]);
  let metrics = state.metrics.get(key);
  if (!metrics) { metrics = ctx.measureText(shapedText); state.metrics.set(key, metrics); }
  const m = ctx.getTransform();
  if (textVisibilityFilter && !textVisibilityFilter(ctx, shapedText, x, y, m)) return;
  const offset = ctx.textAlign === "center" ? -metrics.width / 2 :
    ctx.textAlign === "right" || (ctx.textAlign === "end" && ctx.direction !== "rtl") ||
    (ctx.textAlign === "start" && ctx.direction === "rtl") ? -metrics.width : 0;
  const originX = x + offset;
  const run = { text, width: metrics.width,
    ascent: metrics.fontBoundingBoxAscent || metrics.actualBoundingBoxAscent || 0,
    descent: metrics.fontBoundingBoxDescent || metrics.actualBoundingBoxDescent || 0,
    transform: [m.a, m.b, m.c, m.d, m.a * originX + m.c * y + m.e, m.b * originX + m.d * y + m.f] };
  if (captureDigitOffsets) {
    const digitOffsets = numericGlyphOffsets(ctx, text, metrics.width);
    if (digitOffsets) run.digitOffsets = digitOffsets;
  }
  state.runs.push(run);
}
export function __jadeTakeTextCapture(ctx, scale) {
  const runs = textCapture?.get(ctx)?.runs || [];
  return runs.filter(run => {
    const [a, b, c, d, e, f] = run.transform;
    const corners = [[0, -run.ascent], [run.width, -run.ascent],
      [0, run.descent], [run.width, run.descent]].map(([x, y]) => [a*x + c*y + e, b*x + d*y + f]);
    const xs = corners.map(point => point[0]), ys = corners.map(point => point[1]);
    return Math.max(...xs) > 0 && Math.min(...xs) < ctx.canvas.width &&
      Math.max(...ys) > 0 && Math.min(...ys) < ctx.canvas.height;
  }).map(run => ({ ...run, transform: run.transform.map(value => value / scale) }));
}
export function __jadeFillTextGlyphRun(ctx, text, xPositions, fontIndexes, fonts, y, len) {
  let activeFontIndex = -1;
  for (let i = 0; i < len; i += 1) {
    const fontIndex = fontIndexes[i];
    if (fontIndex !== activeFontIndex) {
      const font = fonts[fontIndex];
      if (typeof font === "string") {
        ctx.font = font;
      }
      activeFontIndex = fontIndex;
    }
    ctx.fillText(text.charAt(i), xPositions[i], y);
    if (textCapture) __jadeCaptureText(ctx, text.charAt(i), xPositions[i], y);
  }
}

export function __jadeFillTextGlyphRunSingleFont(ctx, text, xPositions, y, len) {
  for (let i = 0; i < len; i += 1) {
    ctx.fillText(text.charAt(i), xPositions[i], y);
    if (textCapture) __jadeCaptureText(ctx, text.charAt(i), xPositions[i], y);
  }
}
"#)]
extern "C" {
    #[wasm_bindgen(js_name = __jadeBeginTextCapture)]
    fn begin_text_capture_js(
        capture_digit_offsets: bool,
        visibility_filter: Option<js_sys::Function>,
    );
    #[wasm_bindgen(js_name = __jadeEndTextCapture)]
    fn end_text_capture_js();
    #[wasm_bindgen(js_name = __jadeCaptureText)]
    fn capture_text_js(context: &CanvasRenderingContext2d, text: &str, x: f64, y: f64);
    #[wasm_bindgen(js_name = __jadeCaptureText)]
    fn capture_text_with_shaping_context_js(
        context: &CanvasRenderingContext2d,
        text: &str,
        x: f64,
        y: f64,
        shaped_text: &str,
    );
    #[wasm_bindgen(js_name = __jadeTakeTextCapture)]
    pub fn take_text_capture(context: &CanvasRenderingContext2d, scale: f64) -> JsValue;
    #[wasm_bindgen(catch, js_name = __jadeFillTextGlyphRun)]
    fn fill_text_glyph_run_js(
        context: &CanvasRenderingContext2d,
        text: &str,
        x_positions: &Float64Array,
        font_indexes: &Uint16Array,
        fonts: &JsArray,
        y: f64,
        len: u32,
    ) -> Result<(), JsValue>;

    #[wasm_bindgen(catch, js_name = __jadeFillTextGlyphRunSingleFont)]
    fn fill_text_glyph_run_single_font_js(
        context: &CanvasRenderingContext2d,
        text: &str,
        x_positions: &Float64Array,
        y: f64,
        len: u32,
    ) -> Result<(), JsValue>;
}

pub(crate) fn capture_text(context: &CanvasRenderingContext2d, text: &str, x: f64, y: f64) {
    #[cfg(target_arch = "wasm32")]
    if TEXT_CAPTURE_ENABLED.with(std::cell::Cell::get) {
        capture_text_js(context, text, x, y);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (context, text, x, y);
}

pub(crate) fn capture_text_with_shaping_context(
    context: &CanvasRenderingContext2d,
    text: &str,
    shaped_text: &str,
    x: f64,
    y: f64,
) {
    #[cfg(target_arch = "wasm32")]
    if TEXT_CAPTURE_ENABLED.with(std::cell::Cell::get) {
        capture_text_with_shaping_context_js(context, text, x, y, shaped_text);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (context, text, shaped_text, x, y);
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static TEXT_CAPTURE_ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(target_arch = "wasm32")]
pub fn begin_text_capture(
    capture_digit_offsets: bool,
    visibility_filter: Option<js_sys::Function>,
) {
    TEXT_CAPTURE_ENABLED.with(|enabled| enabled.set(true));
    begin_text_capture_js(capture_digit_offsets, visibility_filter);
}

#[cfg(target_arch = "wasm32")]
pub fn end_text_capture() {
    TEXT_CAPTURE_ENABLED.with(|enabled| enabled.set(false));
    end_text_capture_js();
}

#[cfg(not(target_arch = "wasm32"))]
pub fn begin_text_capture(
    _capture_digit_offsets: bool,
    _visibility_filter: Option<js_sys::Function>,
) {
}
#[cfg(not(target_arch = "wasm32"))]
pub fn end_text_capture() {}
#[cfg(not(target_arch = "wasm32"))]
pub fn take_text_capture(_context: &CanvasRenderingContext2d, _scale: f64) -> JsValue {
    JsValue::NULL
}

#[cfg(target_arch = "wasm32")]
struct GlyphRunBatchBuffers {
    x_positions: Float64Array,
    font_indexes: Uint16Array,
    fonts: JsArray,
}

#[cfg(target_arch = "wasm32")]
impl GlyphRunBatchBuffers {
    fn new() -> Self {
        Self {
            x_positions: Float64Array::new_with_length(0),
            font_indexes: Uint16Array::new_with_length(0),
            fonts: JsArray::new(),
        }
    }

    fn ensure_capacity(&mut self, len: usize) {
        let len = len as u32;
        if self.x_positions.length() < len {
            self.x_positions = Float64Array::new_with_length(len);
        }
        if self.font_indexes.length() < len {
            self.font_indexes = Uint16Array::new_with_length(len);
        }
    }
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static GLYPH_RUN_BATCH_BUFFERS: RefCell<GlyphRunBatchBuffers> =
        RefCell::new(GlyphRunBatchBuffers::new());
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn fill_bmp_glyph_run_batch(
    context: &CanvasRenderingContext2d,
    text: &str,
    x_positions: &[f64],
    font_indexes: &[u16],
    fonts: &[Rc<str>],
    y: f64,
) -> Result<bool, JsValue> {
    if x_positions.len() != font_indexes.len()
        || fonts.is_empty()
        || !glyph_batch_matches(text, x_positions.len())
    {
        return Ok(false);
    }

    GLYPH_RUN_BATCH_BUFFERS.with(|buffers| {
        let mut buffers = buffers.borrow_mut();
        buffers.ensure_capacity(x_positions.len());
        buffers.fonts.set_length(0);
        for font in fonts {
            buffers.fonts.push(&JsValue::from_str(font));
        }
        // Copy into reusable JS typed arrays. This keeps the exact glyph
        // positioning behavior while avoiding a fresh typed-array backing store
        // for every rendered line/run.
        buffers
            .x_positions
            .subarray(0, x_positions.len() as u32)
            .copy_from(x_positions);
        buffers
            .font_indexes
            .subarray(0, font_indexes.len() as u32)
            .copy_from(font_indexes);
        fill_text_glyph_run_js(
            context,
            text,
            &buffers.x_positions,
            &buffers.font_indexes,
            &buffers.fonts,
            y,
            x_positions.len() as u32,
        )
    })?;
    Ok(true)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn fill_bmp_glyph_run_batch_single_font(
    context: &CanvasRenderingContext2d,
    text: &str,
    x_positions: &[f64],
    y: f64,
) -> Result<bool, JsValue> {
    if !glyph_batch_matches(text, x_positions.len()) {
        return Ok(false);
    }

    GLYPH_RUN_BATCH_BUFFERS.with(|buffers| {
        let mut buffers = buffers.borrow_mut();
        buffers.ensure_capacity(x_positions.len());
        buffers
            .x_positions
            .subarray(0, x_positions.len() as u32)
            .copy_from(x_positions);
        fill_text_glyph_run_single_font_js(
            context,
            text,
            &buffers.x_positions,
            y,
            x_positions.len() as u32,
        )
    })?;
    Ok(true)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn fill_bmp_glyph_run_batch(
    _context: &CanvasRenderingContext2d,
    _text: &str,
    _x_positions: &[f64],
    _font_indexes: &[u16],
    _fonts: &[Rc<str>],
    _y: f64,
) -> Result<bool, JsValue> {
    Ok(false)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn fill_bmp_glyph_run_batch_single_font(
    _context: &CanvasRenderingContext2d,
    _text: &str,
    _x_positions: &[f64],
    _y: f64,
) -> Result<bool, JsValue> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::glyph_batch_matches;

    #[test]
    fn glyph_batch_requires_positions_for_each_utf16_unit() {
        for (text, units) in [
            ("", 0),
            ("abc", 3),
            ("abcd", 4),
            ("日本語", 3),
            ("日本語文", 4),
            ("abé日", 4),
            ("a🙂b", 4),
            ("😀😀", 4),
            ("1234567𠮷日", 10),
            ("1234567é日🙂Z", 12),
            ("🧪𐀀𠮷\u{10ffff}", 8),
        ] {
            for reported in 0..=text.len() + 1 {
                assert_eq!(
                    glyph_batch_matches(text, reported),
                    units >= 4 && reported == units,
                    "{text:?}, {reported} positions",
                );
            }
        }
    }
}
