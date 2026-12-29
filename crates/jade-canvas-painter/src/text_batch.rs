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

    const BYTE_HIGH_BITS: u64 = 0x8080_8080_8080_8080;
    let count_units = |bytes: u64, high_bits: u64| {
        // Bit 7 marks each UTF-8 start. Bit 5 counts a second unit for four-byte leads.
        let starts = !(bytes & !(bytes << 1)) & high_bits;
        let pairs = bytes & (bytes << 1);
        let supplementary = pairs & (pairs >> 2) & (high_bits >> 2);
        (starts | supplementary).count_ones() as usize
    };
    let raw = text.as_bytes();
    let (chunks, tail) = raw.as_chunks::<8>();
    let units: usize = chunks
        .iter()
        .map(|&chunk| count_units(u64::from_le_bytes(chunk), BYTE_HIGH_BITS))
        .sum();
    let tail_units = if tail.is_empty() {
        0
    } else if let Some(&last) = raw.last_chunk::<8>() {
        // Little-endian order puts the bytes already counted in the low lanes.
        let mask = BYTE_HIGH_BITS << (8 * (8 - tail.len()));
        count_units(u64::from_le_bytes(last), mask)
    } else {
        tail.iter()
            .map(|&byte| usize::from(byte & 0xc0 != 0x80) + usize::from(byte >= 0xf0))
            .sum()
    };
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
  const reuseWidths = canReuseDigitWidths(ctx);
  const firstDigit = text[0];
  const firstWidth = ctx.measureText(firstDigit).width;
  let lastDigit = firstDigit;
  let lastWidth = firstWidth;
  const offsets = [0];
  let advance = 0 + firstWidth;
  for (let i = 1; i < text.length; i++) {
    if ((i > 1 || !reuseWidths) && Math.abs(advance - ctx.measureText(text.slice(0, i)).width) > 1e-5) {
      return undefined;
    }
    offsets.push(advance);
    const digit = text[i];
    if (!reuseWidths || digit !== lastDigit) {
      lastDigit = digit;
      lastWidth = reuseWidths && digit === firstDigit ? firstWidth : ctx.measureText(digit).width;
    }
    advance += lastWidth;
  }
  return Math.abs(advance - width) <= 1e-5 ? offsets : undefined;
}
export function __jadeCaptureText(ctx, text, x, y, shapedText = text) {
  captureText(ctx, text, x, y, shapedText);
}
function captureAlignment(ctx) {
  const align = ctx.textAlign;
  if (align === "center") return "center";
  return align === "right" || (align === "end" && ctx.direction !== "rtl") ||
    (align === "start" && ctx.direction === "rtl") ? "right" : "left";
}
function captureMetricsByText(state, prefix) {
  let metrics = state.metrics.get(prefix);
  if (!metrics) {
    metrics = new Map();
    state.metrics.set(prefix, metrics);
  }
  return metrics;
}
function captureMetricBucket(state, font, baseline) {
  const recent = state.prefix;
  if (recent && recent.font === font && recent.baseline === baseline) return recent.value;
  const earlier = state.earlierPrefix;
  if (earlier && earlier.font === font && earlier.baseline === baseline) return earlier.value;
  const value = captureMetricsByText(state, JSON.stringify([font, baseline]));
  if (typeof font === "string" && typeof baseline === "string") {
    state.earlierPrefix = recent;
    state.prefix = { font, baseline, value };
  }
  return value;
}
function captureText(ctx, text, x, y, shapedText = text, transform, style) {
  if (!textCapture || !text) return;
  let batchStyle = style?.capture === textCapture && !textVisibilityFilter ? style : undefined;
  const batchAlignment = batchStyle?.alignment;
  // The native batch already checked alpha before resolving its alignment.
  if (batchAlignment === undefined) {
    if (ctx.globalAlpha === 0) return;
    if (batchStyle && (batchStyle.capture !== textCapture || textVisibilityFilter)) batchStyle = undefined;
  }
  let state = textCapture.get(ctx);
  if (!state) { state = { runs: [], metrics: new Map(), prefix: undefined, earlierPrefix: undefined }; textCapture.set(ctx, state); }
  const metricsByText = batchStyle
    ? (batchStyle.metrics ??= captureMetricsByText(state, batchStyle.metricPrefix))
    : captureMetricBucket(state, ctx.font, ctx.textBaseline);
  const key = typeof shapedText === "string" ? shapedText : "" + shapedText;
  let metrics = metricsByText.get(key);
  if (!metrics) {
    metrics = ctx.measureText(shapedText);
    metricsByText.set(key, metrics);
    if (!batchStyle) state.hasUnbatchedMetrics = true;
  }
  const m = transform && !textVisibilityFilter ? transform : ctx.getTransform();
  if (textVisibilityFilter && !textVisibilityFilter(ctx, shapedText, x, y, m)) return;
  const align = batchAlignment ?? ctx.textAlign;
  const width = metrics.width;
  const offset = align === "center" ? -width / 2 :
    align === "right" || (align === "end" && ctx.direction !== "rtl") ||
    (align === "start" && ctx.direction === "rtl") ? -width : 0;
  const originX = x + offset;
  const run = { text, width,
    ascent: metrics.fontBoundingBoxAscent || metrics.actualBoundingBoxAscent || 0,
    descent: metrics.fontBoundingBoxDescent || metrics.actualBoundingBoxDescent || 0,
    transform: [m.a, m.b, m.c, m.d, m.a * originX + m.c * y + m.e, m.b * originX + m.d * y + m.f] };
  if (captureDigitOffsets && text.length > 1) {
    const digitOffsets = numericGlyphOffsets(ctx, text, width);
    if (digitOffsets) run.digitOffsets = digitOffsets;
  }
  state.runs.push(run);
}
const nativeCanvasSizes = new Map();
function isNativeCanvasFunction(method, name) {
  return typeof method === "function"
    && /^function ((?:(?:get|set) )?[A-Za-z]+)\(\)\s*\{\s*\[native code\]\s*\}$/
      .exec(Function.prototype.toString.call(method))?.[1] === name;
}
function nativeCanvasGetter(prototype, name) {
  const getter = Object.getOwnPropertyDescriptor(prototype, name)?.get;
  if (isNativeCanvasFunction(getter, `get ${name}`)) return getter;
}
for (const [Context, Canvas] of [
  [globalThis.CanvasRenderingContext2D, globalThis.HTMLCanvasElement],
  [globalThis.OffscreenCanvasRenderingContext2D, globalThis.OffscreenCanvas],
]) {
  if (!Context || !Canvas) continue;
  const prototype = Canvas.prototype;
  const canvas = nativeCanvasGetter(Context.prototype, "canvas");
  const width = nativeCanvasGetter(prototype, "width");
  const height = nativeCanvasGetter(prototype, "height");
  if (canvas && width && height) nativeCanvasSizes.set(Context.prototype, { prototype, canvas, width, height });
}
function stableCaptureCanvas(ctx) {
  const prototype = Object.getPrototypeOf(ctx);
  const native = nativeCanvasSizes.get(prototype);
  if (!native || Object.prototype.hasOwnProperty.call(ctx, "canvas") ||
      Object.getOwnPropertyDescriptor(prototype, "canvas")?.get !== native.canvas) return;
  const canvas = ctx.canvas;
  if (Object.getPrototypeOf(canvas) === native.prototype &&
      !Object.prototype.hasOwnProperty.call(canvas, "width") &&
      !Object.prototype.hasOwnProperty.call(canvas, "height") &&
      Object.getOwnPropertyDescriptor(native.prototype, "width")?.get === native.width &&
      Object.getOwnPropertyDescriptor(native.prototype, "height")?.get === native.height) return canvas;
}
const captureClipMin = Object.getOwnPropertyDescriptor(Math, "min")?.value;
const captureClipMax = Object.getOwnPropertyDescriptor(Math, "max")?.value;
const captureClipIsFinite = Object.getOwnPropertyDescriptor(Number, "isFinite")?.value;
const captureClipIntrinsics = isNativeCanvasFunction(captureClipMin, "min")
  && isNativeCanvasFunction(captureClipMax, "max") && isNativeCanvasFunction(captureClipIsFinite, "isFinite");

export function __jadeTakeTextCapture(ctx, scale) {
  const runs = textCapture?.get(ctx)?.runs || [];
  const canvas = runs.length > 1 ? stableCaptureCanvas(ctx) : undefined;
  const width = canvas?.width;
  const height = canvas?.height;
  let nativeClipping = typeof scale === "number" && canvas && captureClipIntrinsics &&
    Object.getOwnPropertyDescriptor(Math, "min")?.value === captureClipMin &&
    Object.getOwnPropertyDescriptor(Math, "max")?.value === captureClipMax;
  const visible = [];
  for (const run of runs) {
    const transform = run.transform;
    const a = transform[0], b = transform[1], c = transform[2];
    const d = transform[3], e = transform[4], f = transform[5];
    const ascent = run.ascent;
    const top = -ascent;
    const bottom = run.descent;
    const right = run.width;
    if (nativeClipping && b === 0 && c === 0 && typeof ascent === "number"
        && captureClipIsFinite(a) && captureClipIsFinite(d)
        && captureClipIsFinite(right) && captureClipIsFinite(top) && captureClipIsFinite(bottom)
        && captureClipIsFinite(e) && captureClipIsFinite(f)) {
      const x = a * right + e;
      const y1 = d * top + f;
      const y2 = d * bottom + f;
      if (!((e > 0 || x > 0) && (e < width || x < width) &&
          (y1 > 0 || y2 > 0) && (y1 < height || y2 < height))) continue;
    } else {
      if (nativeClipping && (typeof ascent !== "number" || typeof bottom !== "number" || typeof right !== "number"
          || typeof a !== "number" || typeof b !== "number" || typeof c !== "number" || typeof d !== "number"
          || typeof e !== "number" || typeof f !== "number")) nativeClipping = false;
      const x1 = a * 0 + c * top + e;
      const x2 = a * right + c * top + e;
      const x3 = a * 0 + c * bottom + e;
      const x4 = a * right + c * bottom + e;
      const y1 = b * 0 + d * top + f;
      const y2 = b * right + d * top + f;
      const y3 = b * 0 + d * bottom + f;
      const y4 = b * right + d * bottom + f;
      if (!(Math.max(x1, x2, x3, x4) > 0 && Math.min(x1, x2, x3, x4) < (width ?? ctx.canvas.width) &&
          Math.max(y1, y2, y3, y4) > 0 && Math.min(y1, y2, y3, y4) < (height ?? ctx.canvas.height))) continue;
    }
    const scaledTransform = [a / scale, b / scale, c / scale, d / scale, e / scale, f / scale];
    const text = run.text;
    if (typeof text === "string" && text.length === 1) {
      visible.push({ text, width: run.width, ascent: run.ascent, descent: run.descent, transform: scaledTransform });
    } else {
      visible.push({ ...run, transform: scaledTransform });
    }
  }
  return visible;
}
const digitMetricsPrototype = globalThis.TextMetrics?.prototype;
const nativeDigitWidth = digitMetricsPrototype && nativeCanvasGetter(digitMetricsPrototype, "width");
const nativeDigitMeasures = new Map();
function canReuseDigitWidths(ctx) {
  if (!nativeDigitWidth || Object.prototype.hasOwnProperty.call(ctx, "measureText")) return false;
  const prototype = Object.getPrototypeOf(ctx);
  const method = nativeDigitMeasures.get(prototype);
  return !!method &&
    Object.getOwnPropertyDescriptor(prototype, "measureText")?.value === method &&
    Object.getOwnPropertyDescriptor(digitMetricsPrototype, "width")?.get === nativeDigitWidth;
}
const nativeGlyphMethods = new Map();
const nativeGlyphFontDescriptors = new Map();
for (const Type of [globalThis.CanvasRenderingContext2D, globalThis.OffscreenCanvasRenderingContext2D]) {
  if (!Type) continue;
  const { fillText, measureText, getTransform } = Type.prototype;
  const font = Object.getOwnPropertyDescriptor(Type.prototype, "font");
  if (isNativeCanvasFunction(font?.get, "get font") && isNativeCanvasFunction(font.set, "set font")) {
    nativeGlyphFontDescriptors.set(Type.prototype, font);
  }
  const nativeMeasure = isNativeCanvasFunction(measureText, "measureText");
  const canSnapshot = nativeMeasure && isNativeCanvasFunction(fillText, "fillText")
    && isNativeCanvasFunction(getTransform, "getTransform");
  nativeGlyphMethods.set(fillText, { measureText, getTransform, canSnapshot });
  if (nativeMeasure) {
    nativeDigitMeasures.set(Type.prototype, measureText);
  }
}
const nativeGlyphCharAt = isNativeCanvasFunction(String.prototype.charAt, "charAt")
  ? String.prototype.charAt : undefined;
const batchMatrixPrototype = globalThis.DOMMatrix?.prototype;
const matrixComponents = ["a", "b", "c", "d", "e", "f"];
const batchMetricNames = ["width", "fontBoundingBoxAscent", "fontBoundingBoxDescent",
  "actualBoundingBoxAscent", "actualBoundingBoxDescent"];
const batchMatrixGetters = batchMatrixPrototype
  && matrixComponents.map(name => nativeCanvasGetter(batchMatrixPrototype, name));
const batchMetricGetters = digitMetricsPrototype
  && batchMetricNames.map(name => nativeCanvasGetter(digitMetricsPrototype, name));
function hasNativeBatchGetters(prototype, names, getters) {
  return !!getters && names.every((name, i) => getters[i]
    && Object.getOwnPropertyDescriptor(prototype, name)?.get === getters[i]);
}
function scalarGlyphBatchTransform(ctx, transform, text, positions, y, len) {
  if (typeof len !== "number" || len < 12 || typeof text !== "string" || typeof y !== "number" || !ArrayBuffer.isView(positions)
      || String.prototype.charAt !== nativeGlyphCharAt
      || Object.getPrototypeOf(transform) !== batchMatrixPrototype
      || !hasNativeBatchGetters(batchMatrixPrototype, matrixComponents, batchMatrixGetters)
      || !hasNativeBatchGetters(digitMetricsPrototype, batchMetricNames, batchMetricGetters)) return transform;
  const prototype = Object.getPrototypeOf(ctx);
  const fillText = Object.getOwnPropertyDescriptor(prototype, "fillText")?.value;
  const native = nativeGlyphMethods.get(fillText);
  if (!native?.canSnapshot || Object.hasOwn(ctx, "fillText") || Object.hasOwn(ctx, "measureText")
      || Object.hasOwn(ctx, "getTransform")
      || Object.getOwnPropertyDescriptor(prototype, "measureText")?.value !== native.measureText
      || Object.getOwnPropertyDescriptor(prototype, "getTransform")?.value !== native.getTransform
      || textCapture?.get(ctx)?.hasUnbatchedMetrics) return transform;
  const { a, b, c, d, e, f } = transform;
  return { a, b, c, d, e, f };
}
function glyphBatchTransform(ctx, len) {
  if (!textCapture || textVisibilityFilter || len < 2 ||
      !hasNativeGlyphFont(ctx) || Object.getOwnPropertyDescriptor(ctx, "globalAlpha") ||
      ctx.globalAlpha === 0) return;
  // Native text draws and font changes preserve the transform within this batch.
  const native = nativeGlyphMethods.get(ctx.fillText);
  if (native?.canSnapshot && ctx.measureText === native.measureText && ctx.getTransform === native.getTransform) {
    return ctx.getTransform();
  }
}
const glyphFontTables = new WeakSet();
const nativeGlyphStringify = isNativeCanvasFunction(JSON.stringify, "stringify") ? JSON.stringify : undefined;

export function __jadeCreateGlyphFontTable() {
  const fonts = [];
  glyphFontTables.add(fonts);
  return fonts;
}

export function __jadeSetPreparedGlyphFont(fonts, index, value) {
  fonts[index >>> 0] = value;
}

function hasNativeGlyphFont(ctx) {
  const prototype = Object.getPrototypeOf(ctx);
  const native = nativeGlyphFontDescriptors.get(prototype);
  const font = native && Object.getOwnPropertyDescriptor(prototype, "font");
  return font && font.get === native.get && font.set === native.set && !Object.hasOwn(ctx, "font");
}
export function __jadeFillTextGlyphRun(ctx, text, xPositions, fontIndexes, fonts, y, len) {
  const sharedTransform = glyphBatchTransform(ctx, len);
  let transform = sharedTransform;
  let style;
  if (transform && !Object.getOwnPropertyDescriptor(ctx, "textBaseline") &&
      !Object.getOwnPropertyDescriptor(ctx, "textAlign") && !Object.getOwnPropertyDescriptor(ctx, "direction")) {
    const capture = textCapture;
    const font = ctx.font;
    const baseline = ctx.textBaseline;
    style = { capture, baseline, alignment: captureAlignment(ctx),
      metricPrefix: JSON.stringify([font, baseline]) };
    if (glyphFontTables.has(fonts) && capture === textCapture && !textVisibilityFilter && typeof baseline === "string"
        && ArrayBuffer.isView(fontIndexes) && JSON.stringify === nativeGlyphStringify
        && !("toJSON" in Array.prototype) && hasNativeGlyphFont(ctx)) {
      transform = scalarGlyphBatchTransform(ctx, transform, text, xPositions, y, len);
    }
  }
  let activeFontIndex = -1;
  for (let i = 0; i < len; i += 1) {
    const fontIndex = fontIndexes[i];
    if (fontIndex !== activeFontIndex) {
      if (transform !== sharedTransform) {
        const slot = Object.getOwnPropertyDescriptor(fonts, fontIndex);
        if (!slot || !Object.hasOwn(slot, "value")) transform = sharedTransform;
      }
      const font = fonts[fontIndex];
      if (typeof font === "string") {
        ctx.font = font;
        if (style) {
          style.metricPrefix = JSON.stringify([ctx.font, style.baseline]);
          style.metrics = undefined;
        }
      }
      activeFontIndex = fontIndex;
    }
    ctx.fillText(text.charAt(i), xPositions[i], y);
    if (textCapture) captureText(ctx, text.charAt(i), xPositions[i], y, undefined, transform, style);
  }
}

export function __jadeFillTextGlyphRunSingleFont(ctx, text, xPositions, y, len) {
  let transform = glyphBatchTransform(ctx, len);
  let style;
  if (transform && !Object.getOwnPropertyDescriptor(ctx, "textBaseline")) {
    const alignment = Object.getOwnPropertyDescriptor(ctx, "textAlign") ||
      Object.getOwnPropertyDescriptor(ctx, "direction") ? undefined : captureAlignment(ctx);
    style = { capture: textCapture, alignment,
      metricPrefix: JSON.stringify([ctx.font, ctx.textBaseline]) };
    if (alignment !== undefined && style.capture === textCapture && !textVisibilityFilter) {
      transform = scalarGlyphBatchTransform(ctx, transform, text, xPositions, y, len);
    }
  }
  for (let i = 0; i < len; i += 1) {
    ctx.fillText(text.charAt(i), xPositions[i], y);
    if (textCapture) captureText(ctx, text.charAt(i), xPositions[i], y, undefined, transform, style);
  }
}

let glyphUnsharedMemory;
let glyphMemoryBuffer;
let glyphMemoryBytes;
let glyphMemoryPositions;
let glyphMemoryIndexes;
function refreshGlyphMemory(memory) {
  if (glyphUnsharedMemory === memory && glyphMemoryBytes.byteLength !== 0) return;
  const buffer = memory.buffer;
  if (glyphMemoryBuffer === buffer) return;
  const unsharedMemory = buffer instanceof ArrayBuffer ? memory : undefined;
  const bytes = new Uint8Array(buffer);
  const positions = new Float64Array(buffer);
  const indexes = new Uint16Array(buffer);
  glyphMemoryBytes = bytes;
  glyphMemoryPositions = positions;
  glyphMemoryIndexes = indexes;
  glyphMemoryBuffer = buffer;
  glyphUnsharedMemory = unsharedMemory;
}

const glyphCodeUnitsByLength = [];
function decodeGlyphTextBytes(bytes, len, start, byteLength) {
  const end = start + byteLength;
  if (byteLength === len) {
    return String.fromCharCode.apply(null, bytes.subarray(start, end));
  }
  const glyphCodeUnits = glyphCodeUnitsByLength[len] ??= [];
  if (byteLength === len * 3) {
    const prefixBits = (0xe0 << 12) + (0x80 << 6) + 0x80;
    for (let i = 0, offset = start; i < len; i++, offset += 3) {
      glyphCodeUnits[i] = (bytes[offset] << 12) +
        (bytes[offset + 1] << 6) + bytes[offset + 2] - prefixBits;
    }
  } else {
    for (let i = 0, offset = start; offset < end;) {
      const first = bytes[offset++];
      if (first < 0x80) {
        glyphCodeUnits[i++] = first;
        continue;
      }
      const second = bytes[offset++] & 63;
      if (first < 0xe0) {
        glyphCodeUnits[i++] = ((first & 31) << 6) | second;
        continue;
      }
      const third = bytes[offset++] & 63;
      if (first < 0xf0) {
        glyphCodeUnits[i++] = ((first & 15) << 12) | (second << 6) | third;
        continue;
      }
      const fourth = bytes[offset++] & 63;
      const scalar = ((first & 7) << 18) | (second << 12) | (third << 6) | fourth;
      const pair = scalar - 0x10000;
      glyphCodeUnits[i++] = 0xd800 + (pair >>> 10);
      glyphCodeUnits[i++] = 0xdc00 + (pair & 1023);
    }
  }
  return String.fromCharCode.apply(null, glyphCodeUnits);
}

// Canvas callbacks can grow Wasm memory and invalidate the input views.
export function __jadeFillTextGlyphRunFromSlices(ctx, text, xBuffer, indexBuffer, fonts, y, memory, xStart, indexStart, len, textStart, textLength) {
  refreshGlyphMemory(memory);
  xStart >>>= 3;
  indexStart >>>= 1;
  if (len <= 64) {
    for (let i = 0; i < len; i++) {
      xBuffer[i] = glyphMemoryPositions[xStart + i];
      indexBuffer[i] = glyphMemoryIndexes[indexStart + i];
    }
  } else {
    xBuffer.set(glyphMemoryPositions.subarray(xStart, xStart + len));
    indexBuffer.set(glyphMemoryIndexes.subarray(indexStart, indexStart + len));
  }
  __jadeFillTextGlyphRun(ctx, text ?? decodeGlyphTextBytes(glyphMemoryBytes, len, textStart, textLength), xBuffer, indexBuffer, fonts, y, len);
}
export function __jadeFillTextGlyphRunSingleFontFromSlice(ctx, text, xBuffer, y, memory, xStart, len, textStart, textLength) {
  refreshGlyphMemory(memory);
  xStart >>>= 3;
  if (len <= 64) {
    for (let i = 0; i < len; i++) {
      xBuffer[i] = glyphMemoryPositions[xStart + i];
    }
  } else {
    xBuffer.set(glyphMemoryPositions.subarray(xStart, xStart + len));
  }
  __jadeFillTextGlyphRunSingleFont(ctx, text ?? decodeGlyphTextBytes(glyphMemoryBytes, len, textStart, textLength), xBuffer, y, len);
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
    #[wasm_bindgen(js_name = __jadeCreateGlyphFontTable)]
    fn create_glyph_font_table_js() -> JsArray;
    #[wasm_bindgen(js_name = __jadeSetPreparedGlyphFont)]
    fn set_prepared_glyph_font_js(fonts: &JsArray, index: u32, value: &JsValue);
    #[wasm_bindgen(catch, js_name = __jadeFillTextGlyphRunFromSlices)]
    fn fill_text_glyph_run_js(
        context: &CanvasRenderingContext2d,
        text: Option<&str>,
        x_buffer: &Float64Array,
        index_buffer: &Uint16Array,
        fonts: &JsArray,
        y: f64,
        memory: &JsValue,
        x_start: u32,
        index_start: u32,
        len: u32,
        text_start: u32,
        text_length: u32,
    ) -> Result<(), JsValue>;

    #[wasm_bindgen(catch, js_name = __jadeFillTextGlyphRunSingleFontFromSlice)]
    fn fill_text_glyph_run_single_font_js(
        context: &CanvasRenderingContext2d,
        text: Option<&str>,
        x_buffer: &Float64Array,
        y: f64,
        memory: &JsValue,
        x_start: u32,
        len: u32,
        text_start: u32,
        text_length: u32,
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
enum PlainGlyphFont {
    Original,
    Suffix(usize),
    Normalized(String),
}

#[cfg(target_arch = "wasm32")]
struct GlyphFontDescriptor {
    descriptor: Rc<str>,
    plain: PlainGlyphFont,
}

#[cfg(target_arch = "wasm32")]
impl GlyphFontDescriptor {
    fn new(descriptor: &Rc<str>) -> Self {
        let plain = match jade_painter::font_features::strip_with_borrowed_tail(descriptor) {
            std::borrow::Cow::Borrowed(plain) if plain.len() == descriptor.len() => {
                PlainGlyphFont::Original
            }
            std::borrow::Cow::Borrowed(suffix) => PlainGlyphFont::Suffix(suffix.len()),
            std::borrow::Cow::Owned(plain) => PlainGlyphFont::Normalized(plain),
        };
        Self {
            descriptor: descriptor.clone(),
            plain,
        }
    }

    fn leading_feature_tail(descriptor: &str) -> Option<&str> {
        descriptor
            .strip_prefix(jade_painter::font_features::PREFIX)
            .map(|tagged| {
                tagged
                    .split_once(char::is_whitespace)
                    .map_or("", |(_, tail)| tail)
            })
    }

    fn plain_font(&self) -> &str {
        match &self.plain {
            PlainGlyphFont::Original => &self.descriptor,
            PlainGlyphFont::Suffix(len) => &self.descriptor[self.descriptor.len() - len..],
            PlainGlyphFont::Normalized(plain) => plain,
        }
    }

    fn matches_feature_alias(&self, descriptor: &str) -> bool {
        match self.plain {
            PlainGlyphFont::Original => false,
            PlainGlyphFont::Suffix(len) => {
                let tail = &self.descriptor[self.descriptor.len() - len..];
                descriptor.ends_with(tail)
                    && Self::leading_feature_tail(descriptor)
                        .is_some_and(|new_tail| new_tail.len() == len)
            }
            PlainGlyphFont::Normalized(_) => Self::leading_feature_tail(descriptor)
                .is_some_and(|tail| Self::leading_feature_tail(&self.descriptor) == Some(tail)),
        }
    }
}

#[cfg(target_arch = "wasm32")]
struct PreparedGlyphFont {
    font: GlyphFontDescriptor,
    value: JsValue,
}

#[cfg(target_arch = "wasm32")]
impl PreparedGlyphFont {
    fn new(font: GlyphFontDescriptor) -> Self {
        Self {
            value: JsValue::from_str(&super::with_system_fallback(font.plain_font())),
            font,
        }
    }
}

#[cfg(target_arch = "wasm32")]
const RECENT_GLYPH_FONTS_CAPACITY: usize = 8;

#[cfg(target_arch = "wasm32")]
struct GlyphRunBatchBuffers {
    memory: JsValue,
    x_positions: Float64Array,
    font_indexes: Uint16Array,
    x_capacity: usize,
    font_index_capacity: usize,
    font_slots: Vec<PreparedGlyphFont>,
    recent_fonts: [Option<PreparedGlyphFont>; RECENT_GLYPH_FONTS_CAPACITY],
    fonts: JsArray,
}

#[cfg(target_arch = "wasm32")]
impl GlyphRunBatchBuffers {
    fn new() -> Self {
        Self {
            memory: wasm_bindgen::memory(),
            x_positions: Float64Array::new_with_length(0),
            font_indexes: Uint16Array::new_with_length(0),
            x_capacity: 0,
            font_index_capacity: 0,
            font_slots: Vec::new(),
            recent_fonts: Default::default(),
            fonts: create_glyph_font_table_js(),
        }
    }

    fn recent_font_index(descriptor: &Rc<str>) -> usize {
        let address = Rc::as_ptr(descriptor).cast::<u8>().addr();
        ((address >> 3) ^ (address >> 8)) & (RECENT_GLYPH_FONTS_CAPACITY - 1)
    }

    fn update_fonts(&mut self, fonts: &[Rc<str>]) {
        for (index, (cached, current)) in self.font_slots.iter_mut().zip(fonts).enumerate() {
            if cached.font.descriptor == *current {
                continue;
            }
            let recent = &mut self.recent_fonts[Self::recent_font_index(current)];
            let (prepared, css_changed) = if let Some(prepared) =
                recent.take_if(|prepared| Rc::ptr_eq(&prepared.font.descriptor, current))
            {
                let css_changed = cached.font.plain_font() != prepared.font.plain_font();
                (prepared, css_changed)
            } else {
                if cached.font.matches_feature_alias(current) {
                    cached.font.descriptor.clone_from(current);
                    continue;
                }
                let updated = GlyphFontDescriptor::new(current);
                if cached.font.plain_font() == updated.plain_font() {
                    cached.font = updated;
                    continue;
                }
                (PreparedGlyphFont::new(updated), true)
            };
            if css_changed {
                set_prepared_glyph_font_js(&self.fonts, index as u32, &prepared.value);
            }
            let previous = std::mem::replace(cached, prepared);
            let previous_index = Self::recent_font_index(&previous.font.descriptor);
            self.recent_fonts[previous_index] = Some(previous);
        }

        let cached_len = self.font_slots.len();
        if cached_len < fonts.len() {
            for font in &fonts[cached_len..] {
                let prepared = PreparedGlyphFont::new(GlyphFontDescriptor::new(font));
                self.fonts.push(&prepared.value);
                self.font_slots.push(prepared);
            }
        } else if cached_len > fonts.len() {
            self.fonts.set_length(fonts.len() as u32);
            self.font_slots.truncate(fonts.len());
        }
    }

    fn ensure_x_capacity(&mut self, len: usize) {
        if self.x_capacity < len {
            let capacity = glyph_buffer_capacity(len);
            self.x_positions = Float64Array::new_with_length(capacity as u32);
            self.x_capacity = capacity;
        }
    }

    fn ensure_font_index_capacity(&mut self, len: usize) {
        if self.font_index_capacity < len {
            let capacity = glyph_buffer_capacity(len);
            self.font_indexes = Uint16Array::new_with_length(capacity as u32);
            self.font_index_capacity = capacity;
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn glyph_buffer_capacity(len: usize) -> usize {
    if len <= 512 {
        len.next_power_of_two()
    } else {
        len
    }
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static GLYPH_RUN_BATCH_BUFFERS: RefCell<GlyphRunBatchBuffers> =
        RefCell::new(GlyphRunBatchBuffers::new());
}

#[cfg(target_arch = "wasm32")]
fn glyph_text_args(text: &str, units: usize) -> (Option<&str>, &[u8]) {
    // The caller has checked the UTF-16 length; bound String.fromCharCode's argument count.
    if units <= 64 {
        (None, text.as_bytes())
    } else {
        (Some(text), &[])
    }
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
        buffers.ensure_x_capacity(x_positions.len());
        buffers.ensure_font_index_capacity(font_indexes.len());
        buffers.update_fonts(fonts);
        let (text, text_bytes) = glyph_text_args(text, x_positions.len());
        fill_text_glyph_run_js(
            context,
            text,
            &buffers.x_positions,
            &buffers.font_indexes,
            &buffers.fonts,
            y,
            &buffers.memory,
            x_positions.as_ptr() as u32,
            font_indexes.as_ptr() as u32,
            x_positions.len() as u32,
            text_bytes.as_ptr() as u32,
            text_bytes.len() as u32,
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
        buffers.ensure_x_capacity(x_positions.len());
        let (text, text_bytes) = glyph_text_args(text, x_positions.len());
        fill_text_glyph_run_single_font_js(
            context,
            text,
            &buffers.x_positions,
            y,
            &buffers.memory,
            x_positions.as_ptr() as u32,
            x_positions.len() as u32,
            text_bytes.as_ptr() as u32,
            text_bytes.len() as u32,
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
