import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdir, readFile, readdir, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { availableParallelism } from 'node:os';
import { gunzipSync } from 'node:zlib';
import { compareGlyphs, matchImageBounds } from './word_coordinate_matching.mjs';

const { chromium } = createRequire(import.meta.url)('playwright');
const root = new URL('../../', import.meta.url);
const corpus = new URL('tests/word-oracle/mac-elsa-synthetic/', root);
const wasm = new URL('crates/jade-docx-editor/pkg/', root);
const report = new URL('target/word-mac-browser-differences.json', root);
const pt = 72 / 96;
const finalRevisionView = new Set([
  'numbering-with-review-mac', 'review-duplicate-ids-mac', 'review-kinds-mac',
  'numbering-del-mac', 'numbering-del2-mac',
]);
const hyphenGlyph = /^[-\u00ad\u2010\u2011]$/u;
const arabicPattern = /،|\p{Script=Arabic}|(?=\p{Mark})\p{Script_Extensions=Arabic}/u;
const isArabic = text => arabicPattern.test(text);
const textBoxes = new Map([
  ['numbering-textbox-overflow-mac', 1],
  ['floating-wrap-sides-mac', 3], ['floating-inside-outside-mac', 4],
  ['floating-simple-position-mac', 1], ['floating-square-wrap-mac', 1],
  ['floating-through-concave-mac', 1], ['floating-tight-polygon-mac', 1],
  ['floating-top-bottom-offset-mac', 1], ['floating-z-order-mac', 3],
  ['numbering-textbox-full-matrix-mac', 1], ['textbox-fixed-pitch-matrix-mac', 1],
  ['textbox-exact-line-matrix-mac', 1], ['textbox-body-properties-mac', 1], ['textbox-dashed-mac', 1],
  ['textbox-tall-header-overlap-mac', 1], ['document-variable-fields-mac', 1],
  ['word-compat-comprehensive-mac', 1], ['table-object-edge-cases-mac', 1],
  ['table-inline-image-mac', 1],
  ['footnote-table-textbox-order-mac', 1], ['word-mac-probe-float-lookahead', 5],
]);

const textBoxParagraphsWithoutGlyphs = new Map([
  ['floating-z-order-mac', 1],
  ['textbox-tall-header-overlap-mac', 1],
  ['numbering-textbox-overflow-mac', 5],
  ['word-mac-probe-float-lookahead', 5],
]);

function hash(bytes) {
  return createHash('sha256').update(bytes).digest('hex');
}

function visibleGlyph(text = '') {
  const normalized = text.replaceAll('\u200B', '')
    // Word's PDF omits standalone join controls and those following Latin
    // letters. Keep the joiners inside painted emoji and shaping clusters.
    .replace(/(^|[A-Za-z])[\u200C\u200D]+$/u, '$1')
    // Chromium can append ZWNJ to a single Arabic letter's grapheme. Word
    // exports the letter's origin without that invisible suffix.
    .replace(/^(\p{Script=Arabic})\u200C+$/u, '$1')
    .trim().normalize('NFC')
    .replace(/[\u2F00-\u2FD5]/g, radical => radical.normalize('NFKC'))
    .replaceAll('⻑', '長').replaceAll('⺠', '民').replaceAll('⻘', '青').replaceAll('⻲', '亀');
  return /\p{Extended_Pictographic}/u.test(normalized)
    ? normalized.replace(/[\uFE0F\u200D]/g, '')
    : normalized;
}

// Canvas rotates the image around its center. Word's PDF reports the
// axis-aligned page bounds after that transform.
function imageBoundsPt({ x, y, width, height, rotationDeg }) {
  const radians = rotationDeg * Math.PI / 180;
  const cos = Math.abs(Math.cos(radians));
  const sin = Math.abs(Math.sin(radians));
  const halfWidth = (width * cos + height * sin) / 2;
  const halfHeight = (width * sin + height * cos) / 2;
  const centerX = x + width / 2;
  const centerY = y + height / 2;
  return [
    (centerX - halfWidth) * pt,
    (centerY - halfHeight) * pt,
    (centerX + halfWidth) * pt,
    (centerY + halfHeight) * pt,
  ];
}

async function capture(page, bytes, name, { captureArabic = false, captureHyphens = false, captureAllGlyphs = false, clipPaintedGlyphs = false } = {}) {
  await page.route('https://word-coordinates.test/document.docx', route => route.fulfill({
    body: bytes,
  }));
  try {
    return await page.evaluate(async ({ revisionFinal, arabicPatternSource, captureHyphens, captureAllGlyphs, clipPaintedGlyphs, pointsPerPixel }) => {
      const arabic = arabicPatternSource && new RegExp(arabicPatternSource, 'u');
      const capturePaintedText = arabic || captureHyphens || captureAllGlyphs;
      const wasm = await import('/wasm/jade_docx.js');
      await wasm.default();
      wasm.setWordLayoutPlatform('mac');
      const options = new wasm.Options();
      options.show_formatting_marks = false;
      if (revisionFinal) options.renderChanges = false;
      else options.useDocumentRevisionView();
      const view = new wasm.OffscreenDocumentView(new OffscreenCanvas(816, 1056), options, 1);
      // The Word PDF extractor omits text whose ink is outside a table cell.
      // Track rectangular canvas clips during this fixture's coordinate capture.
      function observeRectangularClips() {
        const clipStates = new WeakMap();
        const originalMethods = new Map();
        const prototype = OffscreenCanvasRenderingContext2D.prototype;
        const methods = [
          'save', 'restore', 'beginPath', 'rect', 'clip', 'moveTo', 'lineTo',
          'arc', 'ellipse', 'arcTo', 'bezierCurveTo', 'quadraticCurveTo', 'roundRect',
        ];
        for (const method of methods) {
          const original = prototype[method];
          if (!original) continue;
          originalMethods.set(method, original);
          prototype[method] = function(...args) {
            const result = original.apply(this, args);
            let state = clipStates.get(this);
            if (!state) { state = { clip: null, stack: [], path: undefined }; clipStates.set(this, state); }
            if (method === "save") state.stack.push(state.clip);
            else if (method === "restore") {
              if (state.stack.length) state.clip = state.stack.pop();
            } else if (method === "beginPath") state.path = undefined;
            else if (method === "clip") {
              if (args.length === 0 && state.path) {
                const [l, t, r, b] = state.path;
                const [pl, pt, pr, pb] = state.clip ?? [-Infinity, -Infinity, Infinity, Infinity];
                state.clip = [Math.max(l, pl), Math.max(t, pt), Math.min(r, pr), Math.min(b, pb)];
              }
            } else if (method === "rect" && state.path === undefined) {
              const [x, y, w, h] = args;
              const m = this.getTransform();
              if (m.b === 0 && m.c === 0) {
                const x1 = m.a*x + m.e, y1 = m.d*y + m.f;
                const x2 = x1 + m.a*w, y2 = y1 + m.d*h;
                state.path = [Math.min(x1,x2), Math.min(y1,y2), Math.max(x1,x2), Math.max(y1,y2)];
              } else state.path = null;
            } else state.path = null;
            return result;
          };
        }
        return {
          restore() {
            for (const [method, original] of originalMethods) prototype[method] = original;
          },
          isVisible(ctx, text, x, y, m) {
            const clip = clipStates.get(ctx)?.clip;
            if (clip && m.b === 0 && m.c === 0) {
              const [l, t, r, b] = clip;
              const metrics = ctx.measureText(text);
              const x1 = m.a*(x - metrics.actualBoundingBoxLeft) + m.e;
              const x2 = m.a*(x + metrics.actualBoundingBoxRight) + m.e;
              const y1 = m.d*(y - metrics.actualBoundingBoxAscent) + m.f;
              const y2 = m.d*(y + metrics.actualBoundingBoxDescent) + m.f;
              if (l >= r || t >= b || Math.max(x1,x2) <= l || Math.min(x1,x2) >= r ||
                  Math.max(y1,y2) <= t || Math.min(y1,y2) >= b) return false;
            }
            return true;
          },
        };
      }
      const clips = clipPaintedGlyphs ? observeRectangularClips() : undefined;
      try {
        const response = await fetch('/document.docx');
        await view.load_docx(new Uint8Array(await response.arrayBuffer()));
        await view.waitForPendingImages();
        if (capturePaintedText) view.beginPdfTextCapture(captureAllGlyphs, clips?.isVisible);
        const layout = view.captureFullLayoutDebug();
        const paintedPages = capturePaintedText
          ? Array.from({ length: layout.page_count }, (_, i) => view.takePagePdfTextRuns(i))
          : [];
        const glyphOrigins = ({ text, transform: [, , , , x, y] }) =>
          [text, x * pointsPerPixel, y * pointsPerPixel];
        const paintedArabic = arabic
          ? paintedPages.map(page => page.filter(({ text }) => arabic.test(text)).map(glyphOrigins))
          : [];
        const paintedHyphens = captureHyphens
          ? paintedPages.map(page => page.filter(({ text }) => /^[-\u2010\u2011]$/u.test(text)).map(glyphOrigins))
          : [];
        return {
          ...layout,
          paintedArabic,
          paintedHyphens,
          paintedGlyphs: captureAllGlyphs ? paintedPages.map(page => page.flatMap(run => {
            if (!run.digitOffsets) return [glyphOrigins(run)];
            const [a, b, , , x, y] = run.transform;
            return run.digitOffsets.map((advance, i) =>
              [run.text[i], (x + a * advance) * pointsPerPixel, (y + b * advance) * pointsPerPixel]);
          })) : [],
          dimensions: Array.from({ length: layout.page_count }, (_, i) => view.page_dimensions(i)),
        };
      } finally {
        if (capturePaintedText) view.endPdfTextCapture();
        clips?.restore();
        view.free();
      }
    }, {
      revisionFinal: finalRevisionView.has(name),
      arabicPatternSource: captureArabic ? arabicPattern.source : null,
      captureHyphens,
      captureAllGlyphs,
      clipPaintedGlyphs,
      pointsPerPixel: pt,
    });
  } finally {
    await page.unroute('https://word-coordinates.test/document.docx');
  }
}

function checkStories(name, actual) {
  const uncaptured = [];
  if (name === 'footnote-table-textbox-order-mac') {
    // Word omits the note referenced from inside the text box.
    uncaptured.push('footnotes');
    assert.equal(actual.auxiliary_lines.filter(entry => entry.story === 'footnote').length, 7);
    assert.equal(actual.auxiliary_lines.filter(entry => entry.story === 'endnote').length, 2);
  }
  if (textBoxes.has(name)) {
    uncaptured.push('text_boxes');
    assert.equal(actual.source_surface_indices_complete, true);
    assert.equal(actual.text_box_source_inventory_complete, true);
    assert.equal(actual.source_text_stories.length, textBoxes.get(name));
    assert.equal(actual.text_box_regions.length, textBoxes.get(name));
    let paragraphsWithoutGlyphs = 0;
    for (const { kind, paragraphIndex, runIndex } of actual.source_text_stories) {
      assert.equal(kind, 'text_box');
      const regions = actual.text_box_regions.filter(region =>
        region.paragraphIndex === paragraphIndex && region.runIndex === runIndex);
      assert.equal(regions.length, 1);
      const [region] = regions;
      assert(region.contentParagraphEnd > region.contentParagraphStart);
      for (let paragraph = region.contentParagraphStart; paragraph < region.contentParagraphEnd; paragraph++) {
        const visible = actual.auxiliary_lines.some(entry =>
          entry.page === region.page - 1 && entry.story === 'text_box' &&
          entry.line.paragraph === paragraph &&
          entry.line.fragments?.some(fragment => fragment.glyphs?.some(glyph => visibleGlyph(glyph.text))));
        if (!visible) paragraphsWithoutGlyphs++;
      }
    }
    assert.equal(paragraphsWithoutGlyphs, textBoxParagraphsWithoutGlyphs.get(name) ?? 0,
      'text box paragraphs without visible glyphs');
  }
  assert.deepEqual(actual.known_uncaptured_stories, uncaptured);
}

function referenceGlyphs(name, page) {
  if (name === 'hidden-text-character-effects-mac') {
    // Word exports the decorative paragraphs as paths and multiple PDF layers.
    const visible = page.body.filter(([, , y]) => y > 150 && y < 165);
    assert.equal(visible.map(([text]) => text).join(''), 'Visibletail');
    return visible;
  }
  if (name === 'unicode-segmentation-mac') {
    assert.equal(page.body.filter(([text]) => text === '禰' || text === '🧑🧑🧒🧒').length, 2);
    // Word sets the half-width voicing mark of ﾌﾟ as a character of its own.
    const kana = page.body.findIndex(([text]) => text === 'ﾌ');
    assert.deepEqual(page.body.slice(kana, kana + 2).map(([text]) => text), ['ﾌ', 'ﾟ']);
    // Map the PDF text layer back to the graphemes whose origins Word exported.
    const graphemes = { '禰': '禰󠄀', '🧑🧑🧒🧒': '👨👨👧👦' };
    return page.body.map(([text, x, y]) => [graphemes[text] ?? text, x, y]);
  }
  return [...page.header, ...page.body, ...page.footer];
}

function* glyphOrigins(line) {
  for (const fragment of line.fragments ?? []) {
    for (const glyph of fragment.glyphs ?? []) {
      const x = fragment.x + glyph.x - 2 * line.report_x_offset;
      yield [glyph.text, x * pt, fragment.baseline * pt];
    }
  }
}

const tallGridName = 'word-mac-grid-tall-face';
const gridProbes = new URL('tests/word-oracle/mac-probes-20261107/', root);
const rubyProbes = new URL('tests/word-oracle/mac-probes-16114/', root);
const archivedGlyphProbes = new Map([
  ['word-mac-probe-grid-line-unit', gridProbes],
  ['word-mac-probe-grid-line-unit-table', gridProbes],
  ['word-mac-probe-kinsoku-widow', gridProbes],
  ['word-mac-probe-latin-east-asia-face', gridProbes],
  ['word-mac-probe-eqruby-grid', rubyProbes],
  ['word-mac-probe-eqruby-nogrid', rubyProbes],
  ['word-mac-probe-ruby-grid', rubyProbes],
  ['word-mac-probe-ruby-nogrid', rubyProbes],
  ['word-mac-probe-ruby-wide-grid', rubyProbes],
  ['word-mac-probe-ruby-wide-nogrid', rubyProbes],
]);
const tallGridTolerancePt = 0.65;

async function checkTallGrid(page) {
  const [bytes, referenceJson] = await Promise.all([
    readFile(new URL(`${tallGridName}.docx`, gridProbes)),
    readFile(new URL(`${tallGridName}.pages.json`, gridProbes)),
  ]);
  const reference = JSON.parse(referenceJson);
  assert.equal(hash(bytes), reference.docx_sha256, 'DOCX digest');
  assert.equal(reference.page_count, 265, 'reference page count');
  assert.equal(reference.pages.length, reference.page_count);
  assert.equal(reference.pages.reduce((total, { rows }) => total + rows.length, 0), 4692);
  const actual = await capture(page, bytes, tallGridName);
  assert.equal(actual.complete, true, 'layout capture is incomplete');
  assert.equal(actual.page_count, reference.page_count, 'page count');
  checkStories(tallGridName, actual);
  const glyphs = reference.pages.map(() => []);
  for (const { page: index, line } of [
    ...actual.body_lines.map(line => ({ page: line.page, line })), ...actual.auxiliary_lines,
  ]) {
    for (const glyph of glyphOrigins(line)) {
      if (glyph[0].trim()) glyphs[index].push(glyph);
    }
  }
  const differences = [];
  for (const [index, { page: number, rows: expected }] of reference.pages.entries()) {
    assert.equal(number, index + 1, 'reference page number');
    const rows = [];
    for (const [text, x, baseline] of glyphs[index].sort((a, b) => a[2] - b[2] || a[1] - b[1])) {
      let row = rows.at(-1);
      if (!row || baseline - row.baseline >= 1) {
        row = { baseline, glyphs: [] };
        rows.push(row);
      }
      row.glyphs.push([x, text]);
    }
    if (rows.length !== expected.length) {
      differences.push({ page: number, expectedRows: expected.length, actualRows: rows.length });
    }
    for (const [i, { baseline, glyphs: rowGlyphs }] of rows.entries()) {
      if (i >= expected.length) break;
      const text = rowGlyphs.sort((a, b) => a[0] - b[0]).map(([, text]) => text).join('');
      const [wordBaseline, wordText] = expected[i];
      if (text !== wordText || Math.abs(baseline - wordBaseline) > tallGridTolerancePt) {
        differences.push({ page: number, row: i + 1, expected: expected[i], actual: [baseline, text] });
      }
    }
  }
  return differences;
}

async function loadArchivedGlyphFixture(name) {
  const [bytes, referenceJson] = await Promise.all([
    readFile(new URL(`public/fixtures/${name}.docx`, root)),
    readFile(new URL(`${name}.json`, archivedGlyphProbes.get(name))),
  ]);
  const word = JSON.parse(referenceJson);
  assert.equal(hash(bytes), word.docx_sha256, 'DOCX digest');
  assert.equal(word.pages.length, word.page_count, 'reference page count');
  const reference = word.pages.map((page, index) => {
    assert.equal(page.page, index + 1, 'reference page number');
    return {
      size: [page.width_pt, page.height_pt],
      body: page.rows.flatMap(row => row.characters
        .filter(glyph => glyph.text.trim())
        .map(glyph => [glyph.text, glyph.x_pt, glyph.baseline_pt ?? row.baseline_pt])),
      header: [],
      footer: [],
      images: [],
    };
  });
  return { bytes, reference, manifest: { pages: word.page_count, axisTolerancePt: 0.65 } };
}

async function loadSyntheticFixture(name) {
  const dir = new URL(`${name}/`, corpus);
  const [manifestBytes, bytes, compressed] = await Promise.all(
    ['manifest.json', 'source.docx', 'pages.json.gz'].map(filename => readFile(new URL(filename, dir))),
  );
  const manifest = JSON.parse(manifestBytes);
  assert.equal(manifest.schema, 1);
  assert.equal(manifest.reference.platform, 'mac');
  assert.equal(hash(bytes), manifest.sourceSha256, 'DOCX digest');
  assert.equal(hash(compressed), manifest.coordinatesSha256, 'Word reference digest');
  const reference = JSON.parse(gunzipSync(compressed));
  assert.equal(reference.length, manifest.pages, 'reference page count');
  return { bytes, reference, manifest };
}

function referenceArabicSpans(name, reference) {
  if (!reference.some(page => Object.hasOwn(page, 'arabicSpans'))) return null;
  return reference.map((page, i) => {
    const { arabicSpans } = page;
    assert(Array.isArray(arabicSpans), `page ${i + 1} Arabic spans`);
    if (referenceGlyphs(name, page).some(([text]) => isArabic(text))) {
      assert(arabicSpans.length > 0, `page ${i + 1} missing Word Arabic spans`);
    }
    for (const [text, x, y] of arabicSpans) {
      assert(isArabic(text) && Number.isFinite(x) && Number.isFinite(y),
        `page ${i + 1} invalid Word Arabic span`);
    }
    return arabicSpans;
  });
}

function checkPages(name, reference, actual, manifest, expectedArabic) {
  assert.equal(actual.complete, true, 'layout capture is incomplete');
  assert.equal(actual.page_count, reference.length, 'page count');
  assert(Array.isArray(actual.objects), 'missing object bounds');
  checkStories(name, actual);
  const tolerance = manifest.axisTolerancePt;
  const registration = manifest.horizontalPrintRegistration;
  const compareAsGlyph = text => !expectedArabic || !isArabic(text);
  const captureHyphens = manifest.capturePaintedHyphens === true;
  // Word's PDF encodes the nonbreaking hyphen as an ASCII dash.
  const glyphs = reference.map((_, i) => captureHyphens
    ? actual.paintedHyphens[i].map(([text, x, y]) => [text === '\u2011' ? '-' : text, x, y])
    : []);
  const images = reference.map(() => []);
  const entries = actual.body_lines.map(line => ({ page: line.page, line }));
  const layoutLines = name === 'hidden-text-character-effects-mac'
    ? entries.filter(({ line }) => line.paragraph === 4)
    : [...entries, ...actual.auxiliary_lines];
  const lines = manifest.capturePaintedGlyphs ? [] : layoutLines;
  if (manifest.capturePaintedGlyphs) {
    for (const [i, runs] of actual.paintedGlyphs.entries()) {
      for (const [rawText, x, y] of runs) {
        const text = visibleGlyph(rawText);
        if (text) glyphs[i].push([text, x, y]);
      }
    }
  }
  for (const { page, line } of lines) {
    for (const [rawText, x, baseline] of glyphOrigins(line)) {
      const text = visibleGlyph(rawText);
      if (text && compareAsGlyph(text) && !(captureHyphens && hyphenGlyph.test(text))) {
        glyphs[page].push([text, x, baseline]);
      }
    }
  }
  for (const object of actual.objects) {
    if (object.kind !== 'image') continue;
    images[object.page - 1].push(imageBoundsPt(object));
  }

  const within = (expected, measured) => expected.every((v, i) => Math.abs(v - measured[i]) <= tolerance);
  const differences = [];
  for (const [i, expected] of reference.entries()) {
    const page = i + 1;
    if (expectedArabic) {
      const { missing, extra } = compareGlyphs(expectedArabic[i], actual.paintedArabic[i], tolerance);
      if (missing.length || extra.length) differences.push({ page, arabic: { missing, extra } });
    }
    const size = actual.dimensions[i];
    if (!size || !within(expected.size, [size.width * pt, size.height * pt])) {
      differences.push({ page, expectedSize: expected.size, actualSize: size });
    }
    let offset = 0;
    if (registration) {
      const firstX = expected.body[0][1];
      offset = firstX - registration.bodyLeftMarginPt;
      const lines = actual.body_lines.filter(line => line.page === i);
      assert.equal(lines.length, expected.bodyLineEnds.length, `page ${page} line count`);
      for (const [j, [x, y]] of expected.bodyLineEnds.entries()) {
        const line = lines[j];
        if (line.report_x_offset !== 0 ||
            !within([firstX, x, y], [line.start_x * pt, line.end_x * pt, line.baseline * pt])) {
          differences.push({ page, line: j + 1, expected: [firstX, x, y], actual: line });
        }
      }
    }
    const origins = referenceGlyphs(name, expected)
      .filter(([text]) => compareAsGlyph(text))
      .map(([text, x, y]) => [visibleGlyph(text), x - offset, y]);
    const { missing, extra } = compareGlyphs(origins, glyphs[i], tolerance, registration?.glyphTolerancePt);
    if (missing.length || extra.length) differences.push({ page, missing, extra });
    const expectedImages = expected.images;
    const actualImages = images[i];
    if (!matchImageBounds(expectedImages, actualImages, within)) {
      differences.push({ page, expectedImages, actualImages });
    }
  }
  return differences;
}

const directories = (await readdir(corpus, { withFileTypes: true }))
  .filter(entry => entry.isDirectory()).map(entry => entry.name).sort();
assert(directories.length > 0, 'no Word coordinate fixtures found');
const names = process.argv.length > 2 ? process.argv.slice(2) : [...directories, ...archivedGlyphProbes.keys(), tallGridName];
const platformRegistry = JSON.parse(await readFile(new URL('tests/word-oracle/platform-coordinates.json', root), 'utf8'));
assert.equal(platformRegistry.schema, 1);
assert(platformRegistry.fixtures.length > 0, 'no shared platform fixtures');
for (const fixture of platformRegistry.fixtures) {
  assert(directories.includes(fixture.mac_case), `missing Mac original: ${fixture.mac_case}`);
  if (process.argv.length <= 2) {
    assert(names.includes(fixture.mac_case), `shared fixture omitted from Mac assertion: ${fixture.mac_case}`);
  }
}
const failures = [];
const assets = new Map();
const left = [...names];

// Pages of one browser wait for the processes they share, so each has its own.
async function checkRemaining() {
  const browser = await chromium.launch();
  try {
    await checkRemainingIn(await browser.newPage());
  } finally {
    await browser.close();
  }
}

async function checkRemainingIn(page) {
  await page.route('https://word-coordinates.test/', route => route.fulfill({
    contentType: 'text/html', body: '<!doctype html><title>Word coordinate comparison</title>',
  }));
  await page.route('https://word-coordinates.test/wasm/**', async route => {
    const filename = new URL(route.request().url()).pathname.slice('/wasm/'.length);
    if (!/^(jade_docx\.js|jade_docx_bg\.wasm|snippets\/[a-z0-9-]+\/[a-z0-9]+\.js)$/.test(filename)) {
      await route.fulfill({ status: 404 });
      return;
    }
    if (!assets.has(filename)) assets.set(filename, await readFile(new URL(filename, wasm)));
    await route.fulfill({
      body: assets.get(filename),
      contentType: filename.endsWith('.wasm') ? 'application/wasm' : 'text/javascript',
    });
  });
  while (left.length) {
    const name = left.shift();
    try {
      if (name === tallGridName) {
        await page.goto('https://word-coordinates.test/');
        const differences = await checkTallGrid(page);
        if (differences.length) {
          failures.push({ name, differences });
          console.error(`${name}: ${differences.length} pagination or baseline differences`);
        } else {
          console.log(`${name}: 265 pages and 4692 row baselines within ${tallGridTolerancePt} pt`);
        }
        continue;
      }
      const isArchivedProbe = archivedGlyphProbes.has(name);
      assert(isArchivedProbe || directories.includes(name), `unknown fixture: ${name}`);
      const { bytes, reference, manifest } = await (isArchivedProbe
        ? loadArchivedGlyphFixture(name)
        : loadSyntheticFixture(name));
      await page.goto('https://word-coordinates.test/');
      const expectedArabic = referenceArabicSpans(name, reference);
      if (manifest.arabicRuns !== undefined) {
        const pdfRuns = manifest.arabicRuns.map(runs => runs.map(run => {
          if (typeof run === 'string') return run;
          assert(Array.isArray(run) && run.length === 2 && run.every(text =>
            typeof text === 'string' && isArabic(text)), 'invalid Arabic run recipe');
          return run[0];
        }));
        assert.deepEqual(expectedArabic?.map(spans => spans.map(([text]) => text)),
          pdfRuns, 'Word Arabic spans differ from the extraction recipe');
        // Word's PDF text layer may omit a joining control or combining mark.
        // Keep its measured origin and compare the source DOCX's shaped text.
        for (const [i, spans] of expectedArabic.entries()) {
          for (const [j, span] of spans.entries()) {
            const run = manifest.arabicRuns[i][j];
            if (Array.isArray(run)) span[0] = run[1];
          }
        }
      }
      assert(manifest.capturePaintedHyphens === undefined || typeof manifest.capturePaintedHyphens === 'boolean',
        'capturePaintedHyphens must be a boolean');
      assert(manifest.capturePaintedGlyphs === undefined || typeof manifest.capturePaintedGlyphs === 'boolean',
        'capturePaintedGlyphs must be a boolean');
      assert(manifest.clipPaintedGlyphs === undefined || typeof manifest.clipPaintedGlyphs === 'boolean',
        'clipPaintedGlyphs must be a boolean');
      assert(!manifest.clipPaintedGlyphs || manifest.capturePaintedGlyphs,
        'clipPaintedGlyphs requires capturePaintedGlyphs');
      if (manifest.capturePaintedGlyphs) {
        assert(manifest.bodyOnly && !expectedArabic && !manifest.capturePaintedHyphens,
          'capturePaintedGlyphs requires a body-only fixture without separate glyph capture');
      }
      const actual = await capture(page, bytes, name, {
        captureAllGlyphs: manifest.capturePaintedGlyphs === true,
        clipPaintedGlyphs: manifest.clipPaintedGlyphs === true,
        captureArabic: expectedArabic !== null,
        captureHyphens: manifest.capturePaintedHyphens === true,
      });
      const differences = checkPages(name, reference, actual, manifest, expectedArabic);
      if (differences.length) {
        failures.push({ name, differences });
        const pages = [...new Set(differences.map(difference => difference.page))];
        console.error(`${name}: coordinates differ on pages ${pages.join(', ')}`);
      } else {
        console.log(`${name}: ${manifest.pages} pages within ${manifest.axisTolerancePt} pt`);
      }
    } catch (error) {
      failures.push({ name, error: error.message });
      console.error(`${name}: ${error.message}`);
    } finally {
      checked++;
    }
  }
}

let checked = 0;
const browsers = Math.min(availableParallelism(), names.length);
await Promise.all(Array.from({ length: browsers }, checkRemaining));
assert.equal(checked, names.length, 'not every fixture was compared');
failures.sort((a, b) => names.indexOf(a.name) - names.indexOf(b.name));
console.log(`${names.length - failures.length}/${names.length} Word coordinate fixtures passed`);
if (failures.length) {
  await mkdir(new URL('.', report), { recursive: true });
  await writeFile(report, JSON.stringify(failures, null, 2) + '\n');
  process.exitCode = 1;
}
