//! A PDF opened as an editable document, as Word's PDF 変換 (PDF Reflow)
//! opens one: the pages' text read with its positions, fonts and colours,
//! put back into lines and the lines into paragraphs — their alignment,
//! indents and headings worked out from where they sit — lists from their
//! bullets and numbers, simple ruled tables from their rules, pictures
//! where they are drawn, and isolated text repeated on every page taken as
//! the header and footer.
//!
//! A PDF has no paragraphs, only glyphs placed on pages; what comes back is
//! Word's guess at the document they were drawn from, as Word's is.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use lopdf::content::Content;
use lopdf::{Dictionary, Document, Object, ObjectId};

use crate::flow::*;

mod picture_clip;
mod repeated_text;
mod vertical;

/// A run of text as the page draws it: its baseline's start in points from
/// the page's top-left, its width, size and look.
#[derive(Clone, Debug)]
struct TextPiece {
    x: f64,
    y: f64,
    width: f64,
    /// Extent through the last drawn glyph, without following cursor motion.
    drawn_width: f64,
    size: f64,
    upright: bool,
    text: String,
    font: String,
    bold: bool,
    italic: bool,
    color: Option<String>,
    reading: Option<Box<TextPiece>>,
}

impl TextPiece {
    fn format(&self, body_size: f64) -> CharFormat {
        CharFormat {
            bold: self.bold,
            italic: self.italic,
            size: Some((self.size * 2.0).round() as u32)
                .filter(|size| (*size as f64 - body_size * 2.0).abs() > 0.9),
            font: Some(self.font.clone()).filter(|font| !font.is_empty()),
            color: self.color.clone(),
            ..CharFormat::default()
        }
    }

    fn append_to(&self, paragraph: &mut Paragraph, text: &str, body_size: f64) {
        let format = self.format(body_size);
        let Some(reading) = &self.reading else {
            paragraph.push_text(text, &format);
            return;
        };
        let base = text.trim();
        if base.is_empty() {
            paragraph.push_text(text, &format);
            paragraph.push_text(&reading.text, &reading.format(0.0));
            return;
        }
        let alignment = if (reading.x - self.x).abs() <= 0.35 {
            "left"
        } else if (reading.x + reading.drawn_width - self.x - self.drawn_width).abs() <= 0.35 {
            "right"
        } else {
            "center"
        };
        let half_points = |points: f64| (points * 2.0).round() as u32;
        paragraph.push_text(&text[..text.len() - text.trim_start().len()], &format);
        let language = if base.chars().any(is_cjk) {
            "ja-JP"
        } else {
            "en-US"
        };
        paragraph.inlines.push(Inline::Ruby(Box::new(Ruby {
            base: vec![Inline::Text(base.to_string(), format.clone())],
            guide: vec![Inline::Text(
                reading.text.trim().to_string(),
                reading.format(0.0),
            )],
            alignment: Some(alignment.into()),
            size: Some(half_points(reading.size)),
            raise: Some(half_points(self.y - reading.y)),
            base_size: Some(half_points(self.size)),
            language: Some(language.into()),
        })));
        paragraph.push_text(&text[text.trim_end().len()..], &format);
    }
}

/// A picture as the page draws it.
#[derive(Clone, Debug)]
struct PicturePiece {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    image: Rc<Image>,
    shape_size: (u64, u64),
    transform: ImageTransform,
    crop: ImageCrop,
    /// Top-down bitmap coordinates mapped into the displayed page.
    bitmap_to_page: Option<Matrix>,
    sheared: bool,
}

impl PicturePiece {
    fn new(
        matrix: Matrix,
        page_height: f64,
        image: impl FnOnce() -> Option<Rc<Image>>,
    ) -> Option<Self> {
        let [a, b, c, d, e, f] = matrix;
        let x = e + a.min(0.0) + c.min(0.0);
        let y = f + b.max(0.0) + d.max(0.0);
        let width = (e + a.max(0.0) + c.max(0.0)) - x;
        let height = y - (f + b.min(0.0) + d.min(0.0));
        if width <= 2.0 || height <= 2.0 || !width.is_finite() || !height.is_finite() {
            return None;
        }

        // The bitmap x and y axes in top-down display coordinates.
        let (x_length, y_length) = (a.hypot(b), c.hypot(d));
        let (x_axis, y_axis) = ((a / x_length, -b / x_length), (-c / y_length, d / y_length));
        let dot = x_axis.0 * y_axis.0 + x_axis.1 * y_axis.1;
        let perpendicular = dot.abs() <= 0.00001;
        let mut size = (width, height);
        let mut transform = ImageTransform::default();
        // DrawingML pictures can rotate and flip, but cannot shear.
        if perpendicular {
            let rotation = (-b).atan2(a).to_degrees();
            let reflected = x_axis.0 * y_axis.1 - x_axis.1 * y_axis.0 < 0.0;
            transform.rotation = ((rotation * 60_000.0).round() as i32).rem_euclid(21_600_000);
            if reflected {
                if transform.rotation == 10_800_000 {
                    transform.rotation = 0;
                    transform.flip_horizontal = true;
                } else {
                    transform.flip_vertical = true;
                }
            }
            if transform.rotation != 0 {
                size = (x_length, y_length);
            }
        }
        Some(Self {
            x,
            y: page_height - y,
            width,
            height,
            bitmap_to_page: (!perpendicular || transform.rotation % 10_800_000 != 0).then_some([
                a,
                -b,
                -c,
                d,
                e + c,
                page_height - f - d,
            ]),
            sheared: !perpendicular,
            image: image()?,
            shape_size: ((size.0 * 12700.0) as u64, (size.1 * 12700.0) as u64),
            transform,
            crop: ImageCrop::default(),
        })
    }

    fn clip_to_page(&mut self, page_width: f64, page_height: f64) -> bool {
        let right = self.x + self.width;
        let bottom = self.y + self.height;
        let visible_left = self.x.max(0.0);
        let visible_top = self.y.max(0.0);
        let visible_right = right.min(page_width);
        let visible_bottom = bottom.min(page_height);
        if visible_left >= visible_right || visible_top >= visible_bottom {
            return false;
        }
        if !self.sheared
            && visible_left == self.x
            && visible_top == self.y
            && visible_right == right
            && visible_bottom == bottom
        {
            return true;
        }
        // DrawingML pictures cannot shear, and their crops are rectangular
        // in the bitmap's own coordinates.
        if let Some(matrix) = self
            .bitmap_to_page
            .filter(|_| self.sheared || self.transform.rotation % 5_400_000 != 0)
        {
            let Some(bounds) = picture_clip::visible_bounds(&matrix, page_width, page_height)
            else {
                return false;
            };
            if let Some(bitmap) = picture_clip::rasterize(&self.image, &matrix, bounds) {
                let [left, top, right, bottom] = bounds;
                (self.x, self.y) = (left, top);
                (self.width, self.height) = (right - left, bottom - top);
                self.shape_size = (
                    ((self.width * 12700.0) as u64).max(1),
                    ((self.height * 12700.0) as u64).max(1),
                );
                self.transform = ImageTransform::default();
                self.bitmap_to_page = None;
                self.sheared = false;
                self.image = Rc::new(bitmap);
            }
            return true;
        }

        let inset = |distance: f64, extent: f64| {
            ((distance / extent * 100_000.0).round() as i32).min(99_999)
        };
        let mut edges = [
            inset(visible_left - self.x, self.width),
            inset(visible_top - self.y, self.height),
            inset(right - visible_right, self.width),
            inset(bottom - visible_bottom, self.height),
        ];
        // Map displayed edges back to the bitmap before its rotation and flips.
        let turns = (self.transform.rotation / 5_400_000) as usize;
        edges.rotate_left(turns);
        if self.transform.flip_horizontal {
            edges.swap(0, 2);
        }
        if self.transform.flip_vertical {
            edges.swap(1, 3);
        }
        let [left, top, right, bottom] = edges;
        self.crop = ImageCrop {
            left,
            top,
            right: right.min(99_999 - left),
            bottom: bottom.min(99_999 - top),
        };
        self.x = visible_left;
        self.y = visible_top;
        self.width = visible_right - visible_left;
        self.height = visible_bottom - visible_top;
        let (width, height) = if turns.is_multiple_of(2) {
            (self.width, self.height)
        } else {
            (self.height, self.width)
        };
        self.shape_size = (
            ((width * 12700.0) as u64).max(1),
            ((height * 12700.0) as u64).max(1),
        );
        true
    }

    fn into_flow_image(
        self,
        text_width: u64,
        writer_width: u64,
        body_height: u64,
        narrow_body_width: Option<u64>,
    ) -> Image {
        let mut image = Rc::unwrap_or_clone(self.image);
        (image.width, image.height) = self.shape_size;
        image.transform = self.transform;
        image.crop = self.crop;
        let picture_width = text_width.min(narrow_body_width.unwrap_or(text_width));
        image.fit_width(picture_width);
        let fit_size = image.fitted_page_size(writer_width, body_height);

        // Word renderers can position a rotated inline picture differently
        // from the box it occupies. Project it upright before fitting it to
        // a page that cannot accommodate the original box.
        let needs_width_projection = narrow_body_width.is_some_and(|width| {
            let inline_width = self.shape_size.0;
            let displayed_width = (self.width * 12700.0) as u64;
            // The displayed bounds can grow past the inline frame's edge.
            inline_width.max(displayed_width) > width
                || displayed_width > inline_width.saturating_add(EMU_PER_TWIP)
        });
        let projected = self
            .bitmap_to_page
            .filter(|_| fit_size.is_some() || needs_width_projection)
            .and_then(|matrix| {
                let bounds = [self.x, self.y, self.x + self.width, self.y + self.height];
                picture_clip::rasterize(&image, &matrix, bounds)
            });
        let Some(mut upright) = projected else {
            if let Some(size) = fit_size {
                (image.width, image.height) = size;
            }
            return image;
        };
        upright.width = (self.width * 12700.0) as u64;
        upright.height = (self.height * 12700.0) as u64;
        upright.fit_width(picture_width);
        if let Some(size) = upright.fitted_page_size(writer_width, body_height) {
            (upright.width, upright.height) = size;
        }
        upright
    }
}

/// A rule: a line drawn, or a thin filled rectangle, horizontal or vertical.
#[derive(Clone, Copy, Debug)]
struct Rule {
    horizontal: bool,
    /// y for a horizontal rule, x for a vertical one.
    at: f64,
    from: f64,
    to: f64,
}

#[derive(Default)]
struct PageContent {
    width: f64,
    height: f64,
    rotation: i64,
    text: Vec<TextPiece>,
    pictures: Vec<PicturePiece>,
    rules: Vec<Rule>,
}

impl PageContent {
    fn clip_to_crop(&mut self) {
        let (width, height) = (self.width, self.height);
        self.text.retain(|piece| {
            // Allow an em of overhang so a run near the crop edge can
            // still be reconstructed.
            piece.x + piece.width + piece.size > 0.0
                && piece.x - piece.size < width
                && piece.y + piece.size > 0.0
                && piece.y - piece.size < height
        });
        self.rules.retain_mut(|rule| {
            let (along, across) = if rule.horizontal {
                (width, height)
            } else {
                (height, width)
            };
            rule.from = rule.from.max(0.0);
            rule.to = rule.to.min(along);
            (0.0..=across).contains(&rule.at) && rule.from < rule.to
        });
    }
}

type Matrix = [f64; 6];

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn apply(m: &Matrix, x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn number(object: &Object) -> f64 {
    object.as_float().map(f64::from).unwrap_or(0.0)
}

/// A font's `/ToUnicode` CMap: each code — `code_bytes` long — to its text.
/// The PDF reference reads text through it before the font's encoding: a
/// subset font's codes (Word for Mac's, for one) are only its own numbering
/// of the glyphs it kept, whatever `/Encoding` names.
struct ToUnicode {
    code_bytes: usize,
    map: HashMap<u32, String>,
}

impl ToUnicode {
    fn parse(content: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(content);
        // Tokens: hex strings, array brackets and keywords.
        let mut tokens: Vec<String> = Vec::new();
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '<' => {
                    let hex: String = chars.by_ref().take_while(|ch| *ch != '>').collect();
                    tokens.push(format!("<{}", hex.split_whitespace().collect::<String>()));
                }
                '[' | ']' => tokens.push(ch.to_string()),
                '%' => {
                    for ch in chars.by_ref() {
                        if ch == '\n' || ch == '\r' {
                            break;
                        }
                    }
                }
                ch if ch.is_whitespace() => {}
                ch => {
                    let mut word = ch.to_string();
                    while let Some(next) = chars.peek() {
                        if next.is_whitespace() || matches!(next, '<' | '[' | ']' | '/' | '%') {
                            break;
                        }
                        word.push(*next);
                        chars.next();
                    }
                    tokens.push(word);
                }
            }
        }
        let hex = |token: &str| -> Option<(u32, usize)> {
            let digits = token.strip_prefix('<')?;
            Some((u32::from_str_radix(digits, 16).ok()?, digits.len() / 2))
        };
        let utf16 = |token: &str| -> Option<String> {
            let digits = token.strip_prefix('<')?;
            let units: Vec<u16> = (0..digits.len() / 4)
                .filter_map(|at| u16::from_str_radix(digits.get(at * 4..at * 4 + 4)?, 16).ok())
                .collect();
            Some(String::from_utf16_lossy(&units))
        };
        let mut map = HashMap::new();
        let mut code_bytes = 0;
        let mut at = 0;
        let mut mode = "";
        while at < tokens.len() {
            let token = tokens[at].as_str();
            match token {
                "begincodespacerange" | "beginbfchar" | "beginbfrange" => {
                    mode = token;
                    at += 1;
                    continue;
                }
                "endcodespacerange" | "endbfchar" | "endbfrange" => {
                    mode = "";
                    at += 1;
                    continue;
                }
                _ => {}
            }
            match mode {
                "begincodespacerange" => {
                    if let Some((_, bytes)) = hex(token) {
                        code_bytes = code_bytes.max(bytes);
                    }
                    at += 1;
                }
                "beginbfchar" => {
                    if let (Some((code, bytes)), Some(text)) =
                        (hex(token), tokens.get(at + 1).and_then(|next| utf16(next)))
                    {
                        code_bytes = code_bytes.max(bytes);
                        map.insert(code, text);
                    }
                    at += 2;
                }
                "beginbfrange" => {
                    let (Some((low, bytes)), Some((high, _))) =
                        (hex(token), tokens.get(at + 1).and_then(|next| hex(next)))
                    else {
                        at += 1;
                        continue;
                    };
                    code_bytes = code_bytes.max(bytes);
                    let high = high.min(low + 0xFFFF);
                    if tokens.get(at + 2).map(String::as_str) == Some("[") {
                        let mut index = at + 3;
                        let mut code = low;
                        while index < tokens.len() && tokens[index] != "]" {
                            if let Some(text) = utf16(&tokens[index]) {
                                if code <= high {
                                    map.insert(code, text);
                                }
                                code += 1;
                            }
                            index += 1;
                        }
                        at = index + 1;
                    } else if let Some(start) = tokens.get(at + 2).and_then(|next| utf16(next)) {
                        // Consecutive codes: the destination's last unit counts up.
                        let mut units: Vec<u16> = start.encode_utf16().collect();
                        for code in low..=high {
                            map.insert(code, String::from_utf16_lossy(&units));
                            if let Some(last) = units.last_mut() {
                                *last = last.wrapping_add(1);
                            }
                        }
                        at += 3;
                    } else {
                        at += 3;
                    }
                }
                _ => at += 1,
            }
        }
        (!map.is_empty()).then_some(Self {
            code_bytes: code_bytes.clamp(1, 4),
            map,
        })
    }
}

/// A font as the text in it is decoded and measured.
struct FontInfo<'a> {
    to_unicode: Option<ToUnicode>,
    encoding: Option<lopdf::Encoding<'a>>,
    /// Two-byte codes (a CID font).
    two_byte: bool,
    widths: HashMap<u32, f64>,
    default_width: f64,
    name: String,
    bold: bool,
    italic: bool,
}

impl FontInfo<'_> {
    fn decode(&self, bytes: &[u8]) -> String {
        if let Some(cmap) = &self.to_unicode {
            let width = if self.two_byte { 2 } else { cmap.code_bytes };
            let mut text = String::new();
            let mut unmapped = false;
            for chunk in bytes.chunks(width) {
                let code = chunk
                    .iter()
                    .fold(0u32, |code, byte| (code << 8) | *byte as u32);
                match cmap.map.get(&code) {
                    Some(mapped) => text.push_str(mapped),
                    None => unmapped = true,
                }
            }
            if !unmapped {
                return text;
            }
        }
        if let Some(encoding) = &self.encoding {
            if let Ok(text) = encoding.bytes_to_string(bytes) {
                return text;
            }
        }
        if self.two_byte {
            let units: Vec<u16> = bytes
                .chunks(2)
                .map(|pair| u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]))
                .collect();
            return String::from_utf16_lossy(&units);
        }
        bytes.iter().map(|byte| *byte as char).collect()
    }

    /// The width of `bytes` in text space units (thousandths of the size),
    /// with how many single-byte spaces it has (for word spacing).
    fn width(&self, bytes: &[u8]) -> (f64, usize, usize) {
        let mut total = 0.0;
        let mut spaces = 0;
        let mut codes = 0;
        if self.two_byte {
            for pair in bytes.chunks(2) {
                let code = u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]) as u32;
                total += self
                    .widths
                    .get(&code)
                    .copied()
                    .unwrap_or(self.default_width);
                codes += 1;
            }
        } else {
            for byte in bytes {
                total += self
                    .widths
                    .get(&(*byte as u32))
                    .copied()
                    .unwrap_or(self.default_width);
                if *byte == 32 {
                    spaces += 1;
                }
                codes += 1;
            }
        }
        (total, spaces, codes)
    }
}

/// Separate PostScript style suffixes while keeping hyphens in the family itself.
fn pdf_font_family(name: &str) -> String {
    let mut family = name.trim();
    while let Some((prefix, suffix)) = family.rsplit_once([',', '-']) {
        let suffix = suffix.trim().to_ascii_lowercase();
        let style = suffix.strip_suffix("mt").unwrap_or(&suffix);
        if !matches!(
            style,
            "regular"
                | "roman"
                | "book"
                | "medium"
                | "light"
                | "ultralight"
                | "extralight"
                | "bold"
                | "italic"
                | "bolditalic"
                | "oblique"
                | "boldoblique"
                | "semibold"
                | "demibold"
                | "extrabold"
                | "ultrabold"
                | "black"
                | "heavy"
                | "w1"
                | "w2"
                | "w3"
                | "w4"
                | "w5"
                | "w6"
                | "w7"
                | "w8"
                | "w9"
        ) {
            break;
        }
        family = prefix.trim_end();
    }
    match family.to_ascii_lowercase().as_str() {
        "ms-mincho" | "msmincho" => "MS Mincho",
        "ms-pmincho" | "mspmincho" => "MS PMincho",
        "ms-gothic" | "msgothic" => "MS Gothic",
        "ms-pgothic" | "mspgothic" => "MS PGothic",
        "ms-uigothic" | "msuigothic" => "MS UI Gothic",
        "arialmt" | "arial" => "Arial",
        "timesnewromanpsmt" | "timesnewromanps" | "timesnewroman" => "Times New Roman",
        "couriernewpsmt" | "couriernewps" | "couriernew" => "Courier New",
        _ => family,
    }
    .to_string()
}

fn font_info<'a>(document: &'a Document, font: &'a Dictionary) -> FontInfo<'a> {
    let base = font
        .get(b"BaseFont")
        .and_then(Object::as_name)
        .map(String::from_utf8_lossy)
        .unwrap_or_default();
    // "ABCDEF+Family-Bold": the subset tag off, the style read from the rest.
    let without_tag = match base.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|ch| ch.is_ascii_uppercase()) => {
            rest
        }
        _ => &base,
    };
    let lower = without_tag.to_ascii_lowercase();
    let bold = [
        "bold", "black", "heavy", "semibold", "demibold", "-w6", "-w7", "-w8", "-w9",
    ]
    .iter()
    .any(|marker| lower.contains(marker));
    let italic = lower.contains("italic") || lower.contains("oblique");
    let family = pdf_font_family(without_tag);
    let subtype = font
        .get(b"Subtype")
        .and_then(Object::as_name)
        .unwrap_or(b"");
    let two_byte = subtype == b"Type0";
    let mut widths = HashMap::new();
    let mut default_width = 500.0;
    if two_byte {
        if let Ok(descendant) = font
            .get_deref(b"DescendantFonts", document)
            .and_then(Object::as_array)
            .and_then(|array| {
                array
                    .first()
                    .ok_or(lopdf::Error::DictKey("DescendantFonts".into()))
            })
            .and_then(|object| document.dereference(object).map(|(_, object)| object))
            .and_then(Object::as_dict)
        {
            default_width = descendant.get(b"DW").map(number).unwrap_or(1000.0);
            if let Ok(array) = descendant
                .get_deref(b"W", document)
                .and_then(Object::as_array)
            {
                let mut at = 0;
                while at + 1 < array.len() {
                    let first = number(&array[at]) as u32;
                    match document
                        .dereference(&array[at + 1])
                        .map(|(_, object)| object)
                    {
                        Ok(Object::Array(list)) => {
                            for (index, width) in list.iter().enumerate() {
                                widths.insert(first + index as u32, number(width));
                            }
                            at += 2;
                        }
                        _ if at + 2 < array.len() => {
                            let last = number(&array[at + 1]) as u32;
                            let width = number(&array[at + 2]);
                            for code in first..=last.min(first + 65535) {
                                widths.insert(code, width);
                            }
                            at += 3;
                        }
                        _ => break,
                    }
                }
            }
        }
    } else {
        let first = font.get(b"FirstChar").map(number).unwrap_or(0.0) as u32;
        if let Ok(list) = font
            .get_deref(b"Widths", document)
            .and_then(Object::as_array)
        {
            for (index, width) in list.iter().enumerate() {
                let width = document
                    .dereference(width)
                    .map(|(_, object)| number(object))
                    .unwrap_or(0.0);
                widths.insert(first + index as u32, width);
            }
        }
        if let Some(average) =
            (!widths.is_empty()).then(|| widths.values().sum::<f64>() / widths.len() as f64)
        {
            default_width = average.max(250.0);
        }
    }
    let to_unicode = font
        .get_deref(b"ToUnicode", document)
        .and_then(Object::as_stream)
        .ok()
        .and_then(|stream| stream.get_plain_content().ok())
        .and_then(|content| ToUnicode::parse(&content));
    FontInfo {
        to_unicode,
        encoding: font.get_font_encoding(document).ok(),
        two_byte,
        widths,
        default_width,
        name: family,
        bold,
        italic,
    }
}

#[derive(Clone)]
struct TextState {
    font: Option<Vec<u8>>,
    size: f64,
    char_spacing: f64,
    word_spacing: f64,
    scale: f64,
    leading: f64,
    rise: f64,
}

impl Default for TextState {
    fn default() -> Self {
        Self {
            font: None,
            size: 12.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
        }
    }
}

#[derive(Clone)]
struct GraphicsState {
    ctm: Matrix,
    text: TextState,
    fill: Option<String>,
}

type PdfFonts<'a> = HashMap<ObjectId, Rc<FontInfo<'a>>>;

struct Interpreter<'a, 'cache> {
    document: &'a Document,
    page_height: f64,
    out: PageContent,
    fonts: HashMap<(ObjectId, Vec<u8>), Rc<FontInfo<'a>>>,
    page_fonts: PdfFonts<'a>,
    previous_fonts: PdfFonts<'a>,
    images: &'cache mut HashMap<ObjectId, Option<Rc<Image>>>,
    depth: usize,
}

fn rgb(r: f64, g: f64, b: f64) -> Option<String> {
    let channel = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let color = format!("{:02X}{:02X}{:02X}", channel(r), channel(g), channel(b));
    (color != "000000").then_some(color)
}

impl<'a> Interpreter<'a, '_> {
    fn run(
        &mut self,
        content: &[u8],
        resources: Option<&'a Dictionary>,
        resources_id: ObjectId,
        base: Matrix,
    ) {
        let Ok(content) = Content::decode(content) else {
            return;
        };
        let mut state = GraphicsState {
            ctm: base,
            text: TextState::default(),
            fill: None,
        };
        let mut stack: Vec<GraphicsState> = Vec::new();
        let mut text_matrix = IDENTITY;
        let mut line_matrix = IDENTITY;
        let mut path: Vec<(f64, f64)> = Vec::new();
        let mut segments: Vec<((f64, f64), (f64, f64))> = Vec::new();
        let mut rectangles: Vec<(f64, f64, f64, f64)> = Vec::new();
        for operation in &content.operations {
            let operands = &operation.operands;
            let n = |index: usize| operands.get(index).map(number).unwrap_or(0.0);
            match operation.operator.as_str() {
                "q" => stack.push(state.clone()),
                "Q" => {
                    if let Some(previous) = stack.pop() {
                        state = previous;
                    }
                }
                "cm" => {
                    let m = [n(0), n(1), n(2), n(3), n(4), n(5)];
                    state.ctm = multiply(&m, &state.ctm);
                }
                "rg" => state.fill = rgb(n(0), n(1), n(2)),
                "g" => state.fill = rgb(n(0), n(0), n(0)),
                "k" => {
                    let k = n(3);
                    state.fill = rgb(
                        (1.0 - n(0)) * (1.0 - k),
                        (1.0 - n(1)) * (1.0 - k),
                        (1.0 - n(2)) * (1.0 - k),
                    );
                }
                "sc" | "scn" if operands.len() == 3 => state.fill = rgb(n(0), n(1), n(2)),
                "BT" => {
                    text_matrix = IDENTITY;
                    line_matrix = IDENTITY;
                }
                "Tf" => {
                    state.text.font = operands
                        .first()
                        .and_then(|o| o.as_name().ok())
                        .map(<[u8]>::to_vec);
                    state.text.size = n(1);
                }
                "Tc" => state.text.char_spacing = n(0),
                "Tw" => state.text.word_spacing = n(0),
                "Tz" => state.text.scale = n(0) / 100.0,
                "TL" => state.text.leading = n(0),
                "Ts" => state.text.rise = n(0),
                "Td" => {
                    line_matrix = multiply(&[1.0, 0.0, 0.0, 1.0, n(0), n(1)], &line_matrix);
                    text_matrix = line_matrix;
                }
                "TD" => {
                    state.text.leading = -n(1);
                    line_matrix = multiply(&[1.0, 0.0, 0.0, 1.0, n(0), n(1)], &line_matrix);
                    text_matrix = line_matrix;
                }
                "Tm" => {
                    line_matrix = [n(0), n(1), n(2), n(3), n(4), n(5)];
                    text_matrix = line_matrix;
                }
                "T*" => {
                    line_matrix = multiply(
                        &[1.0, 0.0, 0.0, 1.0, 0.0, -state.text.leading],
                        &line_matrix,
                    );
                    text_matrix = line_matrix;
                }
                "Tj" | "'" | "\"" | "TJ" => {
                    if operation.operator == "'" || operation.operator == "\"" {
                        if operation.operator == "\"" {
                            state.text.word_spacing = n(0);
                            state.text.char_spacing = n(1);
                        }
                        line_matrix = multiply(
                            &[1.0, 0.0, 0.0, 1.0, 0.0, -state.text.leading],
                            &line_matrix,
                        );
                        text_matrix = line_matrix;
                    }
                    let items: Vec<&Object> = match operation.operator.as_str() {
                        "TJ" => operands
                            .first()
                            .and_then(|o| o.as_array().ok())
                            .map(|a| a.iter().collect())
                            .unwrap_or_default(),
                        _ => operands.last().into_iter().collect(),
                    };
                    self.show_text(&items, &state, &mut text_matrix, resources, resources_id);
                }
                "Do" => {
                    let Some(name) = operands.first().and_then(|o| o.as_name().ok()) else {
                        continue;
                    };
                    self.draw_xobject(name, &state, resources, resources_id);
                }
                "m" => {
                    path.clear();
                    path.push(apply(&state.ctm, n(0), n(1)));
                }
                "l" => {
                    let point = apply(&state.ctm, n(0), n(1));
                    if let Some(last) = path.last().copied() {
                        segments.push((last, point));
                    }
                    path.push(point);
                }
                "re" => {
                    let (x0, y0) = apply(&state.ctm, n(0), n(1));
                    let (x1, y1) = apply(&state.ctm, n(0) + n(2), n(1) + n(3));
                    rectangles.push((x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)));
                }
                "S" | "s" | "B" | "B*" | "b" | "b*" => {
                    for ((x0, y0), (x1, y1)) in segments.drain(..) {
                        self.add_segment(x0, y0, x1, y1);
                    }
                    for (x0, y0, x1, y1) in rectangles.drain(..) {
                        // A stroked rectangle is four rules.
                        self.add_segment(x0, y0, x1, y0);
                        self.add_segment(x0, y1, x1, y1);
                        self.add_segment(x0, y0, x0, y1);
                        self.add_segment(x1, y0, x1, y1);
                    }
                    path.clear();
                }
                "f" | "F" | "f*" => {
                    // A thin filled rectangle is a rule; a cell's shading is not.
                    for (x0, y0, x1, y1) in rectangles.drain(..) {
                        if (y1 - y0) < 2.5 && (x1 - x0) > 4.0 {
                            self.add_segment(x0, (y0 + y1) / 2.0, x1, (y0 + y1) / 2.0);
                        } else if (x1 - x0) < 2.5 && (y1 - y0) > 4.0 {
                            self.add_segment((x0 + x1) / 2.0, y0, (x0 + x1) / 2.0, y1);
                        }
                    }
                    segments.clear();
                    path.clear();
                }
                "n" => {
                    segments.clear();
                    rectangles.clear();
                    path.clear();
                }
                _ => {}
            }
        }
    }

    fn add_segment(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        let (top0, top1) = (self.page_height - y0, self.page_height - y1);
        if (y0 - y1).abs() < 1.0 && (x1 - x0).abs() > 3.0 {
            self.out.rules.push(Rule {
                horizontal: true,
                at: (top0 + top1) / 2.0,
                from: x0.min(x1),
                to: x0.max(x1),
            });
        } else if (x0 - x1).abs() < 1.0 && (y1 - y0).abs() > 3.0 {
            self.out.rules.push(Rule {
                horizontal: false,
                at: (x0 + x1) / 2.0,
                from: top0.min(top1),
                to: top0.max(top1),
            });
        }
    }

    fn font(
        &mut self,
        resources: Option<&'a Dictionary>,
        resources_id: ObjectId,
        name: &[u8],
    ) -> Option<&FontInfo<'a>> {
        let key = (resources_id, name.to_vec());
        if !self.fonts.contains_key(&key) {
            let fonts = resources?
                .get_deref(b"Font", self.document)
                .ok()?
                .as_dict()
                .ok()?;
            let (id, font) = self.document.dereference(fonts.get(name).ok()?).ok()?;
            let font = font.as_dict().ok()?;
            let decode = || Rc::new(font_info(self.document, font));
            let info = match id {
                Some(id) => Rc::clone(
                    self.page_fonts
                        .entry(id)
                        .or_insert_with(|| self.previous_fonts.remove(&id).unwrap_or_else(decode)),
                ),
                None => decode(),
            };
            self.fonts.insert(key.clone(), info);
        }
        self.fonts.get(&key).map(Rc::as_ref)
    }

    fn show_text(
        &mut self,
        items: &[&Object],
        state: &GraphicsState,
        text_matrix: &mut Matrix,
        resources: Option<&'a Dictionary>,
        resources_id: ObjectId,
    ) {
        let Some(font_name) = state.text.font.clone() else {
            return;
        };
        let text_state = state.text.clone();
        let ctm = state.ctm;
        let fill = state.fill.clone();
        let page_height = self.page_height;
        let size = text_state.size;
        let transform = multiply(text_matrix, &ctm);
        let start = multiply(
            &[
                size * text_state.scale,
                0.0,
                0.0,
                size,
                0.0,
                text_state.rise,
            ],
            &transform,
        );
        let (x, y) = (start[4], start[5]);
        let effective_size = (start[2] * start[2] + start[3] * start[3]).sqrt();
        let mut text = String::new();
        let mut advance = 0.0;
        let mut drawn_advance = 0.0;
        let Some(font) = self.font(resources, resources_id, &font_name) else {
            return;
        };
        let (name, bold, italic) = (font.name.clone(), font.bold, font.italic);
        for item in items {
            match item {
                Object::String(bytes, _) => {
                    let (width, spaces, codes) = font.width(bytes);
                    let piece = width / 1000.0 * size
                        + text_state.char_spacing * codes as f64
                        + text_state.word_spacing * spaces as f64;
                    advance += piece * text_state.scale;
                    if codes != 0 {
                        drawn_advance = advance - text_state.char_spacing * text_state.scale;
                    }
                    text.push_str(&font.decode(bytes));
                }
                Object::Integer(_) | Object::Real(_) => {
                    let adjustment = number(item);
                    advance -= adjustment / 1000.0 * size * text_state.scale;
                    // A wide gap is a space the PDF left out.
                    if adjustment < -250.0 && !text.ends_with(' ') && !text.is_empty() {
                        text.push(' ');
                    }
                }
                _ => {}
            }
        }
        // Where the text ends, through the same matrices.
        let width_at = |advance| {
            let end = apply(&transform, advance, 0.0);
            ((end.0 - x).powi(2) + (end.1 - y).powi(2)).sqrt()
        };
        let width = width_at(advance);
        let drawn_width = if drawn_advance == advance {
            width
        } else {
            width_at(drawn_advance)
        };
        *text_matrix = multiply(&[1.0, 0.0, 0.0, 1.0, advance, 0.0], text_matrix);
        let text: String = text
            .chars()
            .filter(|ch| !ch.is_control() || *ch == '\t')
            .collect();
        if text.trim().is_empty() && width < effective_size * 0.2 {
            return;
        }
        self.out.text.push(TextPiece {
            x,
            y: page_height - y,
            width,
            drawn_width,
            size: effective_size.max(1.0),
            upright: start[0] > 0.0
                && start[3] > 0.0
                && start[1].abs().max(start[2].abs()) < effective_size * 0.05,
            text,
            font: name,
            bold,
            italic,
            color: fill,
            reading: None,
        });
    }

    fn draw_xobject(
        &mut self,
        name: &[u8],
        state: &GraphicsState,
        resources: Option<&'a Dictionary>,
        resources_id: ObjectId,
    ) {
        let Some(xobjects) = resources
            .and_then(|r| r.get_deref(b"XObject", self.document).ok())
            .and_then(|o| o.as_dict().ok())
        else {
            return;
        };
        let Ok(reference) = xobjects.get(name) else {
            return;
        };
        let Ok((id, object)) = self.document.dereference(reference) else {
            return;
        };
        let Ok(stream) = object.as_stream() else {
            return;
        };
        let subtype = stream
            .dict
            .get(b"Subtype")
            .and_then(Object::as_name)
            .unwrap_or(b"");
        if subtype == b"Image" {
            let picture = PicturePiece::new(state.ctm, self.page_height, || {
                let decode = || image_of(self.document, stream).map(Rc::new);
                match id {
                    Some(id) => self.images.entry(id).or_insert_with(decode).clone(),
                    None => decode(),
                }
            });
            if let Some(picture) = picture {
                self.out.pictures.push(picture);
            }
        } else if subtype == b"Form" && self.depth < 6 {
            let matrix = stream
                .dict
                .get(b"Matrix")
                .and_then(Object::as_array)
                .map(|m| {
                    let v: Vec<f64> = m.iter().map(number).collect();
                    if v.len() == 6 {
                        [v[0], v[1], v[2], v[3], v[4], v[5]]
                    } else {
                        IDENTITY
                    }
                })
                .unwrap_or(IDENTITY);
            let own_resources = stream
                .dict
                .get_deref(b"Resources", self.document)
                .ok()
                .and_then(|o| o.as_dict().ok());
            // Font names are scoped to the resources used for this draw.
            // A form reusing its caller's resources also reuses that scope.
            let (form_resources, resources_id) = match own_resources {
                Some(resources) => (Some(resources), id.unwrap_or(resources_id)),
                None => (resources, resources_id),
            };
            if let Ok(content) = stream.get_plain_content() {
                self.depth += 1;
                let base = multiply(&matrix, &state.ctm);
                self.run(&content, form_resources, resources_id, base);
                self.depth -= 1;
            }
        }
    }
}

/// A picture's bytes as a file: a JPEG as it is stored, an 8-bit RGB or
/// grey bitmap as a PNG.
fn image_of(document: &Document, stream: &lopdf::Stream) -> Option<Image> {
    let filters: Vec<Vec<u8>> = match stream.dict.get(b"Filter") {
        Ok(Object::Name(name)) => vec![name.clone()],
        Ok(Object::Array(list)) => list
            .iter()
            .filter_map(|o| o.as_name().ok().map(<[u8]>::to_vec))
            .collect(),
        _ => Vec::new(),
    };
    if filters.last().is_some_and(|filter| filter == b"DCTDecode") {
        return Image::new(stream.content.clone(), None);
    }
    if !filters.iter().all(|filter| filter == b"FlateDecode") {
        return None;
    }
    let width = stream.dict.get(b"Width").ok().map(number)? as u32;
    let height = stream.dict.get(b"Height").ok().map(number)? as u32;
    let bits = stream
        .dict
        .get(b"BitsPerComponent")
        .map(number)
        .unwrap_or(8.0) as u32;
    let space = stream
        .dict
        .get_deref(b"ColorSpace", document)
        .ok()
        .and_then(|o| o.as_name().ok())
        .unwrap_or(b"DeviceRGB");
    let channels = match space {
        b"DeviceRGB" => 3,
        b"DeviceGray" => 1,
        _ => return None,
    };
    if bits != 8 || width == 0 || height == 0 {
        return None;
    }
    let pixels = stream.get_plain_content().ok()?;
    if pixels.len() < (width * height * channels) as usize {
        return None;
    }
    Image::new(png(width, height, channels, &pixels), None)
}

/// A PNG of 8-bit `channels`-channel pixels.
fn png(width: u32, height: u32, channels: u32, pixels: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let row = (width * channels) as usize;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in pixels.chunks(row).take(height as usize) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    // Level 3 keeps lossless page images compact while reducing reflow time.
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(3));
    encoder.write_all(&raw).ok();
    let compressed = encoder.finish().unwrap_or_default();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let chunk = |out: &mut Vec<u8>, kind: &[u8], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut checksum = flate2::Crc::new();
        checksum.update(kind);
        checksum.update(data);
        out.extend_from_slice(&checksum.sum().to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, if channels == 3 { 2 } else { 0 }, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &compressed);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn page_bounds(bounds: &[Object]) -> Option<[f64; 4]> {
    let [x0, y0, x1, y1] = bounds else {
        return None;
    };
    let [Some(x0), Some(y0), Some(x1), Some(y1)] =
        [x0, y0, x1, y1].map(|value| value.as_float().ok().map(f64::from))
    else {
        return None;
    };
    ([x0, y0, x1, y1].into_iter().all(f64::is_finite) && x0 != x1 && y0 != y1)
        .then(|| [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])
}

fn page_geometry(document: &Document, mut page_id: ObjectId) -> (f64, f64, i64, Matrix, bool) {
    let mut media_box = None;
    let mut crop_box = None;
    let mut rotation = None;
    let mut visited = HashSet::new();
    while visited.insert(page_id) {
        let Ok(page) = document.get_dictionary(page_id) else {
            break;
        };
        if media_box.is_none() {
            media_box = page
                .get_deref(b"MediaBox", document)
                .and_then(Object::as_array)
                .ok()
                .and_then(|bounds| page_bounds(bounds));
        }
        if crop_box.is_none() {
            crop_box = page
                .get_deref(b"CropBox", document)
                .and_then(Object::as_array)
                .ok()
                .and_then(|bounds| page_bounds(bounds));
        }
        if rotation.is_none() {
            rotation = page
                .get_deref(b"Rotate", document)
                .and_then(Object::as_i64)
                .ok();
        }
        if media_box.is_some() && crop_box.is_some() && rotation.is_some() {
            break;
        }
        let Ok(parent) = page.get(b"Parent").and_then(Object::as_reference) else {
            break;
        };
        page_id = parent;
    }

    let media = media_box.unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let visible = crop_box
        .map(|crop| {
            [
                crop[0].max(media[0]),
                crop[1].max(media[1]),
                crop[2].min(media[2]),
                crop[3].min(media[3]),
            ]
        })
        .filter(|[left, bottom, right, top]| left < right && bottom < top)
        .unwrap_or(media);
    let cropped = visible != media;
    let [left, bottom, right, top] = visible;
    let (width, height) = (right - left, top - bottom);
    let origin = [1.0, 0.0, 0.0, 1.0, -left, -bottom];
    // Rotate the page before projecting its positions from the top left.
    let rotation = rotation.unwrap_or(0).rem_euclid(360);
    let (width, height, turn) = match rotation {
        90 => (height, width, [0.0, -1.0, 1.0, 0.0, 0.0, width]),
        180 => (width, height, [-1.0, 0.0, 0.0, -1.0, width, height]),
        270 => (height, width, [0.0, 1.0, -1.0, 0.0, height, 0.0]),
        _ => return (width, height, rotation, origin, cropped),
    };
    (width, height, rotation, multiply(&origin, &turn), cropped)
}

fn page_content<'a>(
    document: &'a Document,
    page_id: ObjectId,
    images: &mut HashMap<ObjectId, Option<Rc<Image>>>,
    previous_fonts: &mut PdfFonts<'a>,
) -> PageContent {
    let (width, height, rotation, transform, cropped) = page_geometry(document, page_id);
    // The page's resources, inline or referenced (and inherited).
    let (inline, referenced) = document
        .get_page_resources(page_id)
        .unwrap_or((None, Vec::new()));
    let resources = inline.or_else(|| {
        referenced
            .iter()
            .find_map(|id| document.get_dictionary(*id).ok())
    });
    let content = document.get_page_content(page_id);
    let mut interpreter = Interpreter {
        document,
        page_height: height,
        out: PageContent {
            width,
            height,
            rotation,
            ..PageContent::default()
        },
        fonts: HashMap::new(),
        page_fonts: HashMap::new(),
        previous_fonts: std::mem::take(previous_fonts),
        images,
        depth: 0,
    };
    interpreter.run(&content, resources, page_id, transform);
    if cropped {
        interpreter.out.clip_to_crop();
    }
    interpreter
        .out
        .pictures
        .retain_mut(|picture| !(cropped || picture.sheared) || picture.clip_to_page(width, height));
    *previous_fonts = interpreter.page_fonts;
    interpreter.out
}

// ---- lines and paragraphs ------------------------------------------------------

/// A line of text on a page.
#[derive(Clone, Debug)]
struct Line {
    x0: f64,
    x1: f64,
    y: f64,
    size: f64,
    pieces: Vec<TextPiece>,
}

impl Line {
    fn text(&self) -> String {
        self.pieces
            .iter()
            .map(|piece| piece.text.as_str())
            .collect()
    }

    fn page_chrome(&self, body_size: f64) -> Paragraph {
        if self.pieces.iter().all(|piece| piece.reading.is_none()) {
            return Paragraph::with_text(self.text().trim());
        }
        let mut paragraph = Paragraph::default();
        for piece in &self.pieces {
            piece.append_to(&mut paragraph, &piece.text, body_size);
        }
        trim_paragraph(&mut paragraph);
        paragraph
    }
}

fn is_cjk(ch: char) -> bool {
    matches!(ch as u32, 0x3000..=0x30ff | 0x3400..=0x9fff | 0xff00..=0xffef)
}

/// Verify the overlaid reading against adjacent text in the source draw order.
fn is_ruby(before: &TextPiece, base: &TextPiece, guide: &TextPiece, after: &TextPiece) -> bool {
    let gap = -0.5..=base.size * 0.5;
    let left = base.x.min(guide.x);
    let right = (base.x + base.drawn_width).max(guide.x + guide.drawn_width);
    let slack = base.size * 0.25;
    let guide_center = guide.x + guide.drawn_width * 0.5;
    if !((before.y - base.y).abs() < 0.5
        && (after.y - base.y).abs() < 0.5
        && (0.39..=0.70).contains(&(guide.size / base.size))
        && (0.8..=1.6).contains(&((base.y - guide.y) / base.size))
        && gap.contains(&(left - before.x - before.drawn_width))
        && gap.contains(&(after.x - right))
        && (base.x - slack..=base.x + base.drawn_width + slack).contains(&guide_center)
        && !base.font.is_empty()
        && !guide.font.is_empty()
        && base.color == guide.color)
    {
        return false;
    }
    let same_family = base.font == guide.font;
    let base = base.text.as_str();
    let guide = guide.text.trim();
    if base.is_empty() || guide.is_empty() {
        return false;
    }
    let kanji = |ch: char| matches!(ch, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '々');
    let kana = |ch: char| matches!(ch, '\u{3041}'..='\u{309e}' | '\u{30a1}'..='\u{30fa}' | 'ー');
    (base.chars().all(kanji) && guide.chars().all(kana))
        || (same_family
            && base.bytes().all(|byte| byte.is_ascii_alphabetic())
            && guide.bytes().all(|byte| byte.is_ascii_alphabetic()))
}

fn recover_ruby(pieces: Vec<TextPiece>) -> Vec<TextPiece> {
    let bases: Vec<usize> = pieces
        .windows(4)
        .enumerate()
        .filter_map(|(index, window)| match window {
            [before, base, guide, after] if is_ruby(before, base, guide, after) => Some(index + 1),
            _ => None,
        })
        .collect();
    if bases.is_empty() {
        return pieces;
    }
    let mut pieces: Vec<_> = pieces.into_iter().map(Some).collect();
    for base in bases {
        let reading = pieces[base + 1].take();
        if let Some(piece) = &mut pieces[base] {
            piece.reading = reading.map(Box::new);
        } else {
            pieces[base + 1] = reading;
        }
    }
    pieces.into_iter().flatten().collect()
}

/// The pieces in lines: those on one baseline, left to right, with a space
/// where a gap is a word's.
fn lines_of(pieces: Vec<TextPiece>) -> Vec<Line> {
    // 影付き and 中抜き text is drawn twice, the copy a little off: one of
    // each is the text.
    let mut kept: HashMap<String, repeated_text::Locations> = HashMap::new();
    let pieces: Vec<TextPiece> = pieces
        .into_iter()
        .filter(|piece| {
            if piece.text.trim().is_empty() {
                return true;
            }
            kept.entry(piece.text.clone())
                .or_default()
                .retain(piece.x, piece.y, piece.size)
        })
        .collect();
    let mut pieces = recover_ruby(pieces);
    pieces.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    let mut lines: Vec<Line> = Vec::new();
    for piece in pieces {
        let same = lines
            .iter_mut()
            .rev()
            .take(3)
            .find(|line| (line.y - piece.y).abs() < piece.size.min(line.size) * 0.35);
        match same {
            Some(line) => {
                line.pieces.push(piece);
            }
            None => lines.push(Line {
                x0: piece.x,
                x1: piece.x + piece.width,
                y: piece.y,
                size: piece.size,
                pieces: vec![piece],
            }),
        }
    }
    for line in &mut lines {
        line.pieces.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut merged: Vec<TextPiece> = Vec::new();
        for piece in std::mem::take(&mut line.pieces) {
            if let Some(last) = merged.last_mut() {
                let gap = piece.x - (last.x + last.width);
                let joins_cjk = last.text.chars().last().is_some_and(is_cjk)
                    || piece.text.chars().next().is_some_and(is_cjk);
                let needs_space = gap > piece.size.min(last.size) * 0.22
                    && !last.text.ends_with(' ')
                    && !piece.text.starts_with(' ')
                    && !joins_cjk;
                let same_look = last.font == piece.font
                    && last.bold == piece.bold
                    && last.italic == piece.italic
                    && last.color == piece.color
                    && (last.size - piece.size).abs() < 0.5;
                if same_look
                    && gap < piece.size * 3.0
                    && last.reading.is_none()
                    && piece.reading.is_none()
                {
                    if needs_space {
                        last.text.push(' ');
                    }
                    last.text.push_str(&piece.text);
                    last.width = piece.x + piece.width - last.x;
                    continue;
                }
                if needs_space {
                    last.text.push(' ');
                }
            }
            merged.push(piece);
        }
        line.pieces = merged;
        line.x0 = line.pieces.first().map(|p| p.x).unwrap_or(line.x0);
        line.x1 = line
            .pieces
            .iter()
            .map(|p| p.x + p.width)
            .fold(line.x0, f64::max);
        // The size most of the line is in.
        let mut weights: Vec<(f64, usize)> = Vec::new();
        for piece in &line.pieces {
            let count = piece.text.chars().count();
            match weights
                .iter_mut()
                .find(|(size, _)| (size - piece.size).abs() < 0.3)
            {
                Some(entry) => entry.1 += count,
                None => weights.push((piece.size, count)),
            }
        }
        line.size = weights
            .iter()
            .max_by_key(|(_, count)| *count)
            .map(|(size, _)| *size)
            .unwrap_or(line.size);
    }
    lines.retain(|line| !line.text().trim().is_empty());
    lines
}

/// The most common value of `values`, rounded to `step`.
fn mode(values: impl Iterator<Item = f64>, step: f64) -> Option<f64> {
    weighted_mode(values.map(|value| (value, 1)), step)
}

fn weighted_mode(values: impl Iterator<Item = (f64, usize)>, step: f64) -> Option<f64> {
    let mut counts: BTreeMap<i64, usize> = BTreeMap::new();
    for (value, count) in values {
        if count > 0 {
            *counts.entry((value / step).round() as i64).or_default() += count;
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(value, _)| value as f64 * step)
}

/// The bullet or number a list item starts with, and what it is.
fn list_marker(text: &str) -> Option<(usize, bool)> {
    let trimmed = text.trim_start();
    let skipped = text.len() - trimmed.len();
    let mut chars = trimmed.char_indices();
    let (_, first) = chars.next()?;
    if matches!(
        first,
        '•' | '・' | '●' | '○' | '■' | '□' | '◆' | '▪' | '‣' | '–' | '-' | '*'
    ) {
        let rest = &trimmed[first.len_utf8()..];
        return rest
            .chars()
            .next()
            .filter(|ch| matches!(ch, ' ' | '\t' | '\u{3000}'))
            .map(|separator| (skipped + first.len_utf8() + separator.len_utf8(), false));
    }
    // 1. 1) (1) a. (a)
    let bracketed = trimmed.starts_with('(') || trimmed.starts_with('（');
    let body = trimmed.trim_start_matches(['(', '（']);
    let label: String = body
        .chars()
        .take_while(|ch| ch.is_ascii_alphanumeric())
        .collect();
    if label.is_empty()
        || label.len() > 3
        || (!label.chars().all(|ch| ch.is_ascii_digit()) && label.len() > 1)
    {
        return None;
    }
    let after = &body[label.len()..];
    let close = after.chars().next()?;
    let closes = matches!(
        (bracketed, close),
        (true, ')' | '）') | (false, '.' | ')' | '）' | '．')
    );
    let rest = &after[close.len_utf8()..];
    let separator = rest
        .chars()
        .next()
        .filter(|ch| matches!(ch, ' ' | '\t' | '\u{3000}'));
    if closes {
        if let Some(separator) = separator {
            let length = text.len() - rest.len() + separator.len_utf8();
            return Some((length.min(text.len()), true));
        }
    }
    None
}

/// The pages' lines as paragraphs.
fn paragraphs_of(
    pages: &[(Vec<Line>, f64, f64)],
    body_size: f64,
    margins: (f64, f64),
) -> Vec<(usize, Paragraph, f64)> {
    let (left, right) = margins;
    let width = (right - left).max(1.0);
    let mut out: Vec<(usize, Paragraph, f64)> = Vec::new();
    let mut heading_sizes: Vec<f64> = pages
        .iter()
        .flat_map(|(lines, _, _)| lines.iter())
        .map(|line| (line.size * 2.0).round() / 2.0)
        .filter(|size| *size >= body_size * 1.25)
        .collect();
    heading_sizes.sort_by(|a, b| b.total_cmp(a));
    heading_sizes.dedup();
    let mut previous: Option<&Line> = None;
    // Each paragraph's lines' left and right ends, to tell its alignment.
    let mut geometry: Vec<Vec<(f64, f64)>> = Vec::new();
    for (page_index, (lines, _, _)) in pages.iter().enumerate() {
        let spacing = mode(
            lines
                .windows(2)
                .map(|pair| pair[1].y - pair[0].y)
                .filter(|gap| *gap > 0.0),
            0.5,
        )
        .unwrap_or(body_size * 1.4);
        for (index, line) in lines.iter().enumerate() {
            let gap = if index == 0 {
                f64::INFINITY
            } else {
                line.y - lines[index - 1].y
            };
            let starts_new = match previous {
                None => true,
                Some(prev) => {
                    let prev_full = prev.x1 > right - (width * 0.12).max(prev.size * 3.0);
                    let same_size = (prev.size - line.size).abs() < 0.6;
                    let indented =
                        line.x0 > left + line.size * 0.8 && prev.x0 <= left + line.size * 0.5;
                    let continues_page = index == 0 && prev_full && same_size && !indented;
                    !(continues_page
                        || (gap <= spacing * 1.35
                            && prev_full
                            && same_size
                            && !indented
                            && list_marker(&line.text()).is_none()))
                }
            };
            if starts_new {
                let mut paragraph = Paragraph::default();
                let size = (line.size * 2.0).round() / 2.0;
                if let Some(level) = heading_sizes
                    .iter()
                    .position(|heading| (heading - size).abs() < 0.01)
                {
                    if line.text().chars().count() < 150 {
                        paragraph.kind = ParagraphKind::Heading((level as u8 + 1).min(9));
                        paragraph.keep_with_next = true;
                    }
                }
                if let Some((_, ordered)) = list_marker(&line.text()) {
                    if paragraph.kind == ParagraphKind::Normal {
                        paragraph.list = Some(ListItem {
                            ordered,
                            level: ((line.x0 - left) / (body_size * 2.0)).max(0.0) as u8,
                        });
                    }
                }
                if index > 0 && gap > spacing * 1.35 {
                    paragraph.space_before = Some(((gap - spacing).max(0.0) * 20.0).round() as u32);
                }
                out.push((page_index, paragraph, line.y));
                geometry.push(Vec::new());
                // Where the paragraph starts tells its first-line indent.
                let paragraph = &mut out.last_mut().expect("just pushed").1;
                paragraph.indent_first_line = ((line.x0 - left) * 20.0).round() as i32;
            } else {
                let paragraph = &mut out.last_mut().expect("a paragraph is open").1;
                // A second line says where the paragraph's left edge is.
                let first = paragraph.indent_first_line;
                let indent = ((line.x0 - left) * 20.0).round() as i32;
                if paragraph.indent_left == 0 {
                    paragraph.indent_left = indent.max(0);
                    paragraph.indent_first_line = first - indent;
                }
                // Continued: the line break was the page's, not the text's.
                let last_char = paragraph.last_text_char();
                let next_char = line
                    .pieces
                    .iter()
                    .find_map(|piece| piece.text.chars().next());
                let joins = last_char.is_some_and(|ch| is_cjk(ch) || ch == '-')
                    || next_char.is_some_and(is_cjk);
                if !joins {
                    paragraph.push_text(" ", &CharFormat::default());
                }
            }
            let paragraph = &mut out.last_mut().expect("a paragraph is open").1;
            // A list's marker is the list's, not the text's: its characters
            // are left out, across however many pieces they were drawn in.
            let mut skip = if paragraph.list.is_some() && paragraph.is_empty() {
                list_marker(&line.text())
                    .map(|(length, _)| line.text()[..length].chars().count())
                    .unwrap_or(0)
            } else {
                0
            };
            for piece in &line.pieces {
                let mut chars = piece.text.chars();
                if skip != 0 {
                    skip -= chars.by_ref().take(skip).count();
                }
                piece.append_to(paragraph, chars.as_str(), body_size);
            }
            if let Some(lines) = geometry.last_mut() {
                lines.push((line.x0, line.x1));
            }
            previous = Some(line);
        }
    }
    // Alignment, from where the lines sit: clear of both margins by the same
    // amount, centred; against the right edge but not starting together on
    // the left, right-aligned; every line but the last across the full
    // width, justified.
    for ((_, paragraph, _), lines) in out.iter_mut().zip(&geometry) {
        let size = 10.0f64;
        let centred = lines.iter().all(|(x0, x1)| {
            let (left_gap, right_gap) = (x0 - left, right - x1);
            left_gap > width * 0.05 && (left_gap - right_gap).abs() < size * 0.6
        });
        let lefts_differ = lines
            .windows(2)
            .any(|pair| (pair[0].0 - pair[1].0).abs() > 3.0);
        let righted = lines.iter().all(|(_, x1)| right - x1 < size * 0.6)
            && if lines.len() == 1 {
                lines[0].0 > left + width * 0.3
            } else {
                lefts_differ
            };
        let justified = lines.len() > 2
            && lines[..lines.len() - 1]
                .iter()
                .all(|(_, x1)| right - x1 < size * 0.6)
            && lines.last().is_some_and(|(_, x1)| right - x1 > size);
        paragraph.alignment = if centred {
            Some(Alignment::Center)
        } else if righted {
            Some(Alignment::Right)
        } else if justified {
            Some(Alignment::Justify)
        } else {
            None
        };
        if centred || righted {
            paragraph.indent_left = 0;
            paragraph.indent_first_line = 0;
        }
    }
    for (_, paragraph, _) in &mut out {
        if paragraph.list.is_some() || paragraph.kind != ParagraphKind::Normal {
            paragraph.indent_left = 0;
            paragraph.indent_first_line = 0;
        }
        trim_paragraph(paragraph);
    }
    out
}

fn trim_paragraph(paragraph: &mut Paragraph) {
    if let Some(Inline::Text(text, _)) = paragraph.inlines.first_mut() {
        *text = text.trim_start().to_string();
    }
    if let Some(Inline::Text(text, _)) = paragraph.inlines.last_mut() {
        *text = text.trim_end().to_string();
    }
    paragraph
        .inlines
        .retain(|inline| !matches!(inline, Inline::Text(text, _) if text.is_empty()));
}

// ---- tables -------------------------------------------------------------------------

struct FoundTable {
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
    xs: Vec<f64>,
    ys: Vec<f64>,
    horizontals: Vec<Rule>,
    verticals: Vec<Rule>,
}

fn cluster(values: &mut Vec<f64>, tolerance: f64) {
    values.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::new();
    for value in values.drain(..) {
        match out.last() {
            Some(last) if (value - last).abs() <= tolerance => {}
            _ => out.push(value),
        }
    }
    *values = out;
}

const RULE_TOLERANCE: f64 = 2.0;

fn rule_group_root(group: &mut [usize], mut index: usize) -> usize {
    while group[index] != index {
        group[index] = group[group[index]];
        index = group[index];
    }
    index
}

fn group_table_rules(all: &[Rule], horizontal_count: usize) -> Vec<usize> {
    let mut group: Vec<usize> = (0..all.len()).collect();
    let mut join_if_touching = |i: usize, j: usize| {
        let (a, b) = (&all[i], &all[j]);
        let touches = if a.horizontal == b.horizontal {
            (a.at - b.at).abs() < RULE_TOLERANCE
                && a.from <= b.to + RULE_TOLERANCE
                && b.from <= a.to + RULE_TOLERANCE
        } else {
            b.at >= a.from - RULE_TOLERANCE
                && b.at <= a.to + RULE_TOLERANCE
                && a.at >= b.from - RULE_TOLERANCE
                && a.at <= b.to + RULE_TOLERANCE
        };
        if touches {
            let (a, b) = (
                rule_group_root(&mut group, i),
                rule_group_root(&mut group, j),
            );
            group[a] = b;
        }
    };

    // Small pages do less work by scanning directly. Keep the direct scan
    // for nonfinite coordinates, where geometric range searches do not apply.
    if all.len() < 64
        || all
            .iter()
            .any(|rule| !rule.at.is_finite() || !rule.from.is_finite() || !rule.to.is_finite())
    {
        for i in 0..all.len() {
            for j in i + 1..all.len() {
                join_if_touching(i, j);
            }
        }
        return group;
    }

    let mut horizontal: Vec<_> = (0..horizontal_count).collect();
    let mut vertical: Vec<_> = (horizontal_count..all.len()).collect();
    for parallel in [&mut horizontal, &mut vertical] {
        parallel.sort_unstable_by(|&a, &b| all[a].at.total_cmp(&all[b].at).then(a.cmp(&b)));
    }

    let mut candidates = Vec::new();
    for (i, rule) in all.iter().enumerate() {
        let parallel = if rule.horizontal {
            &horizontal
        } else {
            &vertical
        };
        let lower = parallel.partition_point(|&j| all[j].at - rule.at <= -RULE_TOLERANCE);
        let upper = parallel.partition_point(|&j| all[j].at - rule.at < RULE_TOLERANCE);
        let parallel = &parallel[lower..upper];
        let crossing = if rule.horizontal {
            let lower = vertical.partition_point(|&j| all[j].at < rule.from - RULE_TOLERANCE);
            let upper = vertical.partition_point(|&j| all[j].at <= rule.to + RULE_TOLERANCE);
            &vertical[lower..upper]
        } else {
            &[]
        };
        let in_input_order = |nearby: &[usize]| {
            nearby
                .first()
                .zip(nearby.last())
                .is_none_or(|(&a, &b)| all[a].at.total_cmp(&all[b].at).is_eq())
        };
        let parallel_ordered = in_input_order(parallel);
        let crossing_ordered = in_input_order(crossing);
        // When most of the remaining rules would need reordering, scan them.
        if (!parallel_ordered || !crossing_ordered)
            && parallel.len() + crossing.len() > (all.len() - i) / 2
        {
            for j in i + 1..all.len() {
                join_if_touching(i, j);
            }
            continue;
        }

        // Union in the original order, with the horizontal rules first, so
        // tables at the same height keep their prior ordering.
        for (nearby, ordered) in [(parallel, parallel_ordered), (crossing, crossing_ordered)] {
            if ordered {
                let next = nearby.partition_point(|&j| j <= i);
                for &j in &nearby[next..] {
                    join_if_touching(i, j);
                }
            } else {
                candidates.extend(nearby.iter().copied().filter(|&j| j > i));
                candidates.sort_unstable();
                for j in candidates.drain(..) {
                    join_if_touching(i, j);
                }
            }
        }
    }
    group
}

/// A cell boundary can be drawn as several strokes on the same line.
/// Join touching intervals while keeping any visible gap.
fn join_collinear_rules(rules: &mut Vec<Rule>) {
    rules.sort_unstable_by(|a, b| a.at.total_cmp(&b.at).then(a.from.total_cmp(&b.from)));
    let mut kept = 0;
    for index in 0..rules.len() {
        let rule = rules[index];
        if let Some(last) = rules[..kept].last_mut() {
            if last.at.total_cmp(&rule.at).is_eq() && rule.from <= last.to {
                last.to = last.to.max(rule.to);
                continue;
            }
        }
        rules[kept] = rule;
        kept += 1;
    }
    rules.truncate(kept);
}

/// Ruled tables: rules that cross one another in a grid of at least two
/// cells.
fn tables_of(rules: &[Rule]) -> Vec<FoundTable> {
    // Preserve the input order within each axis for component ordering.
    let mut all = Vec::with_capacity(rules.len());
    all.extend(rules.iter().copied().filter(|rule| rule.horizontal));
    let horizontal_count = all.len();
    if horizontal_count < 2 || rules.len() - horizontal_count < 2 {
        return Vec::new();
    }
    all.extend(rules.iter().copied().filter(|rule| !rule.horizontal));
    let mut group = group_table_rules(&all, horizontal_count);
    let mut groups: BTreeMap<usize, Vec<Rule>> = BTreeMap::new();
    for (index, rule) in all.iter().enumerate() {
        let key = rule_group_root(&mut group, index);
        groups.entry(key).or_default().push(*rule);
    }
    let mut out = Vec::new();
    for rules in groups.into_values() {
        let mut ys: Vec<f64> = rules
            .iter()
            .filter(|r| r.horizontal)
            .map(|r| r.at)
            .collect();
        let mut xs: Vec<f64> = rules
            .iter()
            .filter(|r| !r.horizontal)
            .map(|r| r.at)
            .collect();
        cluster(&mut ys, 2.0);
        cluster(&mut xs, 2.0);
        if ys.len() < 2 || xs.len() < 2 {
            continue;
        }
        if (ys.len() - 1) * (xs.len() - 1) < 2 {
            continue;
        }
        let (mut horizontals, mut verticals): (Vec<_>, Vec<_>) = rules
            .into_iter()
            .filter(|rule| rule.at.is_finite())
            .partition(|rule| rule.horizontal);
        for axis in [&mut horizontals, &mut verticals] {
            join_collinear_rules(axis);
        }
        out.push(FoundTable {
            top: ys[0],
            bottom: *ys.last().expect("two or more"),
            left: xs[0],
            right: *xs.last().expect("two or more"),
            horizontals,
            verticals,
            xs,
            ys,
        });
    }
    out
}

impl FoundTable {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.left - 1.0
            && x <= self.right + 1.0
            && y >= self.top - 1.0
            && y <= self.bottom + 1.0
    }

    /// Whether a rule runs along `at` from `from` to `to`.
    fn ruled(&self, horizontal: bool, at: f64, from: f64, to: f64) -> bool {
        let rules = if horizontal {
            &self.horizontals
        } else {
            &self.verticals
        };
        let lower = rules.partition_point(|rule| rule.at - at <= -RULE_TOLERANCE);
        rules[lower..]
            .iter()
            .take_while(|rule| rule.at - at < RULE_TOLERANCE)
            .any(|rule| rule.from <= from + RULE_TOLERANCE && rule.to >= to - RULE_TOLERANCE)
    }

    #[allow(clippy::needless_range_loop)]
    fn build(&self, pieces: &[TextPiece], body_size: f64) -> Table {
        let rows = self.ys.len() - 1;
        let columns = self.xs.len() - 1;
        let mut texts: Vec<Vec<Vec<TextPiece>>> = vec![vec![Vec::new(); columns]; rows];
        for piece in pieces {
            let cx = piece.x + piece.width.min(piece.size) / 2.0;
            let cy = piece.y - piece.size * 0.3;
            let column = self
                .xs
                .windows(2)
                .position(|pair| cx >= pair[0] - 1.0 && cx <= pair[1] + 1.0);
            let row = self
                .ys
                .windows(2)
                .position(|pair| cy >= pair[0] - 1.0 && cy <= pair[1] + 1.0);
            if let (Some(row), Some(column)) = (row, column) {
                texts[row][column].push(piece.clone());
            }
        }
        let mut table = Table {
            columns: self
                .xs
                .windows(2)
                .map(|pair| ((pair[1] - pair[0]) * 20.0).round().max(1.0) as u32)
                .collect(),
            rows: Vec::new(),
            borders: true,
        };
        for row in 0..rows {
            let mut cells = Vec::new();
            let mut column = 0;
            while column < columns {
                // Columns with no rule between them are one cell.
                let mut span = 1;
                while column + span < columns
                    && !self.ruled(
                        false,
                        self.xs[column + span],
                        self.ys[row],
                        self.ys[row + 1],
                    )
                {
                    span += 1;
                }
                let above_open = row > 0
                    && !self.ruled(true, self.ys[row], self.xs[column], self.xs[column + span]);
                let below_open = row + 1 < rows
                    && !self.ruled(
                        true,
                        self.ys[row + 1],
                        self.xs[column],
                        self.xs[column + span],
                    );
                let vertical_merge = match (above_open, below_open) {
                    (true, _) => VerticalMerge::Continue,
                    (false, true) => VerticalMerge::Restart,
                    _ => VerticalMerge::None,
                };
                let mut pieces: Vec<TextPiece> = (column..column + span)
                    .flat_map(|c| texts[row][c].clone())
                    .collect();
                if vertical_merge == VerticalMerge::Continue {
                    pieces.clear();
                }
                let lines = lines_of(pieces);
                let mut blocks = Vec::new();
                for line in lines {
                    let mut paragraph = Paragraph::default();
                    for piece in &line.pieces {
                        piece.append_to(&mut paragraph, &piece.text, body_size);
                    }
                    trim_paragraph(&mut paragraph);
                    blocks.push(Block::Paragraph(paragraph));
                }
                cells.push(Cell {
                    blocks,
                    span: span as u32,
                    vertical_merge,
                    shading: None,
                });
                column += span;
            }
            table.rows.push(Row {
                cells,
                header: false,
            });
        }
        // A continued cell's restart is the one above it: fix the starts.
        table
    }
}

// ---- the document ----------------------------------------------------------------------

/// A running header or footer is separated from the body by a gap larger
/// than ordinary line spacing. The outer tenth only limits the search.
fn isolated_margin_lines(lines: &[Line], height: f64, top: bool) -> &[Line] {
    let at = |offset| {
        if top {
            &lines[offset]
        } else {
            &lines[lines.len() - 1 - offset]
        }
    };
    for offset in 0..lines.len().saturating_sub(1) {
        let outer: &Line = at(offset);
        let distance = if top { outer.y } else { height - outer.y };
        if distance > height * 0.1 {
            break;
        }
        let inner: &Line = at(offset + 1);
        let gap = (outer.y - inner.y).abs();
        if gap > 1.8 * outer.size.max(inner.size) {
            return if top {
                &lines[..=offset]
            } else {
                &lines[lines.len() - 1 - offset..]
            };
        }
    }
    &[]
}

/// A single Word story applies to every output page. Use it for an isolated
/// band with the same content and position on every source page.
fn shared_margin(
    pages: &[PageContent],
    page_lines: &[Vec<Line>],
    page_tables: &[Vec<FoundTable>],
    top: bool,
    body_size: f64,
) -> Vec<Block> {
    if pages.len() < 2 {
        return Vec::new();
    }
    let first = isolated_margin_lines(&page_lines[0], pages[0].height, top);
    if first.is_empty() {
        return Vec::new();
    }
    let text: Vec<String> = first.iter().map(|line| line.text().trim().into()).collect();
    let distance = |line: &Line, height| if top { line.y } else { height - line.y };
    let repeats = pages
        .iter()
        .zip(page_lines)
        .zip(page_tables)
        .all(|((page, lines), tables)| {
            let margin = isolated_margin_lines(lines, page.height, top);
            margin.len() == first.len()
                && margin
                    .iter()
                    .zip(first)
                    .zip(&text)
                    .all(|((line, model), text)| {
                        line.text().trim() == text
                            && line
                                .pieces
                                .iter()
                                .filter_map(|piece| {
                                    piece
                                        .reading
                                        .as_ref()
                                        .map(|part| (piece.text.trim(), part.text.trim()))
                                })
                                .eq(model.pieces.iter().filter_map(|piece| {
                                    piece
                                        .reading
                                        .as_ref()
                                        .map(|part| (piece.text.trim(), part.text.trim()))
                                }))
                            && (line.x0 - model.x0).abs() <= 2.0
                            && (line.x1 - model.x1).abs() <= 2.0
                            && (line.size - model.size).abs() <= 0.5
                            && (distance(line, page.height) - distance(model, pages[0].height))
                                .abs()
                                <= 2.0
                            && !tables.iter().any(|table| {
                                table.contains(line.x0 + 1.0, line.y - line.size * 0.3)
                            })
                    })
        });
    if repeats {
        first
            .iter()
            .map(|line| Block::Paragraph(line.page_chrome(body_size)))
            .collect()
    } else {
        Vec::new()
    }
}

/// Reads a PDF as a document.
pub fn read_pdf(bytes: &[u8]) -> Result<FlowDocument, String> {
    let document =
        Document::load_mem(bytes).map_err(|error| format!("not a readable PDF: {error}"))?;
    if document.is_encrypted() {
        return Err("the PDF is password-protected".to_string());
    }
    let pages: Vec<ObjectId> = document.get_pages().values().copied().collect();
    if pages.is_empty() {
        return Err("the PDF has no pages".to_string());
    }
    let mut contents: Vec<PageContent> = {
        // Forms and pages can paint the same image stream at different sizes.
        let mut images = HashMap::new();
        // Word reuses its font dictionaries across pages. Keep only the
        // previous page's decoded fonts so unrelated fonts do not accumulate.
        let mut fonts = HashMap::new();
        pages
            .iter()
            .map(|page| page_content(&document, *page, &mut images, &mut fonts))
            .collect()
    };
    if contents
        .iter()
        .all(|page| page.text.is_empty() && page.pictures.is_empty())
    {
        return Err(
            "the PDF has no text to convert (a scanned PDF needs text recognition)".to_string(),
        );
    }
    let body_size = weighted_mode(
        contents
            .iter()
            .flat_map(|page| page.text.iter())
            .map(|piece| (piece.size, piece.text.chars().count().min(200))),
        0.5,
    )
    .unwrap_or(10.5);
    let mut sections = Vec::new();
    let mut horizontal_start = 0;
    for index in 0..contents.len() {
        if let Some(section) = vertical::section(&contents[index], body_size) {
            if horizontal_start < index {
                sections.push(horizontal_section(
                    &mut contents[horizontal_start..index],
                    body_size,
                ));
            }
            sections.push(section);
            horizontal_start = index + 1;
        }
    }
    if horizontal_start < contents.len() {
        sections.push(horizontal_section(
            &mut contents[horizontal_start..],
            body_size,
        ));
    }
    let language = sections
        .iter()
        .flat_map(|section| &section.blocks)
        .take(50)
        .any(|block| matches!(block, Block::Paragraph(p) if p.text().chars().any(is_cjk)))
        .then(|| "ja-JP".to_string());
    let title = document
        .trailer
        .get(b"Info")
        .ok()
        .and_then(|info| document.dereference(info).ok())
        .and_then(|(_, info)| info.as_dict().ok())
        .and_then(|info| info.get(b"Title").ok())
        .and_then(|title| title.as_str().ok())
        .map(|title| {
            if title.starts_with(&[0xfe, 0xff]) {
                let units: Vec<u16> = title[2..]
                    .chunks(2)
                    .map(|pair| u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]))
                    .collect();
                String::from_utf16_lossy(&units)
            } else {
                String::from_utf8_lossy(title).into_owned()
            }
        })
        .filter(|title| !title.trim().is_empty());
    Ok(FlowDocument {
        title,
        author: None,
        default_font: None,
        default_size: Some((body_size * 2.0).round() as u32),
        language,
        sections,
    })
}

/// Adjacent horizontal source pages continue to flow into one section.
fn horizontal_section(contents: &mut [PageContent], body_size: f64) -> FlowSection {
    let page_lines: Vec<Vec<Line>> = contents
        .iter()
        .map(|page| lines_of(page.text.clone()))
        .collect();
    let page_tables: Vec<_> = contents.iter().map(|page| tables_of(&page.rules)).collect();
    let header = shared_margin(contents, &page_lines, &page_tables, true, body_size);
    let footer = shared_margin(contents, &page_lines, &page_tables, false, body_size);
    let mut pages_for_flow: Vec<(Vec<Line>, f64, f64)> = Vec::new();
    let mut tables_by_page: Vec<Vec<(FoundTable, Table)>> = Vec::new();
    for ((page, mut lines), tables) in contents.iter().zip(page_lines).zip(page_tables) {
        lines.truncate(lines.len() - footer.len());
        let body_lines = lines
            .into_iter()
            .skip(header.len())
            .filter(|line| {
                !tables
                    .iter()
                    .any(|table| table.contains(line.x0 + 1.0, line.y - line.size * 0.3))
            })
            .collect();
        let built: Vec<(FoundTable, Table)> = tables
            .into_iter()
            .map(|table| {
                let inside: Vec<TextPiece> = page
                    .text
                    .iter()
                    .filter(|piece| table.contains(piece.x + 1.0, piece.y - piece.size * 0.3))
                    .cloned()
                    .collect();
                let built = table.build(&inside, body_size);
                (table, built)
            })
            .collect();
        tables_by_page.push(built);
        pages_for_flow.push((body_lines, page.width, page.height));
    }
    let left = mode(
        pages_for_flow
            .iter()
            .flat_map(|(lines, _, _)| lines.iter().map(|line| line.x0)),
        2.0,
    )
    .unwrap_or(72.0);
    // The text's right edge: where most full lines end, not the furthest a
    // line overflows.
    let right = {
        let mut ends: Vec<f64> = pages_for_flow
            .iter()
            .flat_map(|(lines, _, _)| lines.iter().map(|line| line.x1))
            .collect();
        ends.sort_by(f64::total_cmp);
        ends.get(ends.len() * 9 / 10)
            .copied()
            .unwrap_or(left + 100.0)
            .max(left + 100.0)
    };
    let first = &contents[0];
    let top = pages_for_flow
        .first()
        .and_then(|(lines, _, _)| lines.first().map(|line| line.y - line.size))
        .unwrap_or(72.0);
    let twips = |points: f64| (points.max(0.0) * 20.0).round() as u32;
    let margin = |points: f64, dimension: f64| points.max(18.0).min(dimension / 3.0);
    let page = PageSetup {
        width: twips(first.width),
        height: twips(first.height),
        top: twips(margin(top, first.height)),
        bottom: twips((first.height * 0.08).max(36.0).min(first.height / 3.0)),
        left: twips(margin(left, first.width)),
        right: twips(margin(first.width - right, first.width)),
        header: twips(36.0),
        footer: twips(36.0),
    };
    let word_width = page.text_width();
    let body_width = page.body_width();
    // The text writer uses a minimum width that can exceed a label's body.
    let narrow_body_width =
        (body_width < word_width).then(|| u64::from(body_width.max(1)) * EMU_PER_TWIP);
    let writer_width = u64::from(word_width) * EMU_PER_TWIP;
    // Inline layout can round up an image that reaches the last twip.
    let body_height = page
        .height
        .saturating_sub(page.top)
        .saturating_sub(page.bottom)
        .saturating_sub(1)
        .max(1);
    let body_height = u64::from(body_height) * EMU_PER_TWIP;
    let paragraphs = paragraphs_of(&pages_for_flow, body_size, (left, right));
    // Paragraphs, tables and pictures in page order, by where they start.
    let mut placed: Vec<(usize, f64, Block)> = paragraphs
        .into_iter()
        .map(|(page, paragraph, y)| (page, y, Block::Paragraph(paragraph)))
        .collect();
    for (page, tables) in tables_by_page.into_iter().enumerate() {
        for (found, table) in tables {
            placed.push((page, found.top, Block::Table(table)));
        }
    }
    let text_width = (right - left).max(72.0);
    let picture_width = (text_width * 12700.0) as u64;
    for (page_index, page) in contents.iter_mut().enumerate() {
        for picture in page.pictures.drain(..) {
            let mut paragraph = Paragraph::default();
            let centre = picture.x + picture.width / 2.0;
            if (centre - (left + right) / 2.0).abs() < text_width * 0.1
                && picture.width < text_width * 0.9
            {
                paragraph.alignment = Some(Alignment::Center);
            }
            let y = picture.y;
            let image = picture.into_flow_image(
                picture_width,
                writer_width,
                body_height,
                narrow_body_width,
            );
            paragraph.inlines.push(Inline::Image(image));
            placed.push((page_index, y, Block::Paragraph(paragraph)));
        }
    }
    placed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let blocks: Vec<Block> = placed.into_iter().map(|(_, _, block)| block).collect();
    FlowSection {
        page,
        header,
        footer,
        blocks,
        ..FlowSection::default()
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn table_rule_index_preserves_touching_tolerances_and_table_order() {
        let mut rules = Vec::new();
        for left in [120.0, 20.0, 220.0] {
            for y in [50.0, 70.0, 90.0] {
                for _ in 0..4 {
                    // A two-point gap still joins these parallel fragments.
                    rules.push(Rule {
                        horizontal: true,
                        at: y,
                        from: left + 2.0,
                        to: left + 23.0,
                    });
                    rules.push(Rule {
                        horizontal: true,
                        at: y,
                        from: left + 25.0,
                        to: left + 48.0,
                    });
                }
            }
            // These ends are two points from the outer horizontal rules.
            for x in [left, left + 25.0, left + 50.0] {
                rules.push(Rule {
                    horizontal: false,
                    at: x,
                    from: 52.0,
                    to: 88.0,
                });
            }
            // A parallel offset of exactly two points does not join.
            rules.push(Rule {
                horizontal: true,
                at: 92.0,
                from: left,
                to: left + 50.0,
            });
        }
        assert!(rules.len() >= 64);

        let tables = tables_of(&rules);
        assert_eq!(
            tables.iter().map(|table| table.left).collect::<Vec<_>>(),
            [120.0, 20.0, 220.0]
        );
        for table in tables {
            assert_eq!(table.ys, [50.0, 70.0, 90.0]);
            assert_eq!(table.xs, [table.left, table.left + 25.0, table.right]);
            assert!(table.ruled(true, 70.0, table.left, table.left + 25.0));
            assert!(!table.ruled(true, 72.0, table.left, table.left + 25.0));
            assert!(!table.ruled(true, 70.0, table.left, table.right));
        }
    }

    #[test]
    fn cell_boundaries_join_touching_pieces_and_leave_real_gaps() {
        let mut rules = Vec::new();
        for horizontal in [true, false] {
            for at in [0.0, 40.0] {
                rules.push(Rule {
                    horizontal,
                    at,
                    from: 0.0,
                    to: 40.0,
                });
            }
            // The first cell's boundary is split and partially overdrawn.
            // The second cell has a six-point gap.
            for (from, to) in [(34.0, 40.0), (9.0, 20.0), (20.0, 28.0), (0.0, 10.0)] {
                rules.push(Rule {
                    horizontal,
                    at: 20.0,
                    from,
                    to,
                });
            }
        }

        let tables = tables_of(&rules);
        let [table] = tables.as_slice() else {
            panic!("expected one table");
        };
        for horizontal in [true, false] {
            assert!(table.ruled(horizontal, 20.0, 0.0, 20.0));
            assert!(!table.ruled(horizontal, 20.0, 20.0, 40.0));
        }
    }

    #[test]
    fn pdf_fonts_keep_word_families_and_separate_style_suffixes() {
        use lopdf::dictionary;

        let document = Document::new();
        for (name, expected, bold, italic) in [
            ("BCDEEE+MS-Mincho", "MS Mincho", false, false),
            ("BCDEEE+MS-PGothic", "MS PGothic", false, false),
            ("AAAAAG+ArialMT", "Arial", false, false),
            ("Arial-BoldItalicMT", "Arial", true, true),
            ("TimesNewRomanPS-BoldMT", "Times New Roman", true, false),
            ("CourierNewPS-ItalicMT", "Courier New", false, true),
            ("Brand-Wordmark-Bold", "Brand-Wordmark", true, false),
            ("Brand-Wordmark", "Brand-Wordmark", false, false),
            ("HiraginoSans-W6", "HiraginoSans", true, false),
            ("Family,Oblique", "Family", false, true),
        ] {
            let dictionary = dictionary! { "Subtype" => "Type1", "BaseFont" => name };
            let font = font_info(&document, &dictionary);
            assert_eq!(
                (font.name.as_str(), font.bold, font.italic),
                (expected, bold, italic),
                "{name}"
            );
        }
    }

    #[test]
    fn a_to_unicode_cmap_maps_codes_by_char_and_by_range() {
        let cmap = ToUnicode::parse(
            b"/CIDInit /ProcSet findresource begin\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n\
2 beginbfchar\n<03> <0020>\n<11> <3042>\nendbfchar\n\
2 beginbfrange\n<20> <22> <0041>\n<30> <31> [<65E5> <672C>]\nendbfrange\nendcmap",
        )
        .unwrap();
        assert_eq!(cmap.code_bytes, 1);
        let text =
            |codes: &[u32]| -> String { codes.iter().map(|code| cmap.map[code].clone()).collect() };
        assert_eq!(
            text(&[0x11, 0x03, 0x20, 0x21, 0x22, 0x30, 0x31]),
            "あ ABC日本"
        );
    }

    use super::*;

    #[test]
    fn a_simple_font_uses_to_unicode_for_its_custom_glyph_codes() {
        use lopdf::dictionary;

        let mut document = Document::with_version("1.4");
        let cmap = document.add_object(lopdf::Stream::new(
            Dictionary::new(),
            b"/CIDInit /ProcSet findresource begin
1 begincodespacerange
<00> <FF>
endcodespacerange
2 beginbfchar
<01> <65E5>
<02> <672C>
endbfchar
endcmap
"
            .to_vec(),
        ));
        let font = dictionary! {
            "Type" => "Font",
            "Subtype" => "Type3",
            "Encoding" => dictionary! {
                "Type" => "Encoding",
                "Differences" => vec![1.into(), Object::Name(b"A".to_vec()), Object::Name(b"B".to_vec())],
            },
            "ToUnicode" => cmap,
        };
        assert_eq!(font_info(&document, &font).decode(&[1, 2]), "日本");
    }

    #[test]
    fn word_pdf_vertical_prose_opens_as_an_editable_vertical_paragraph() {
        let source = include_bytes!(
            "../../../tests/word-oracle/mac-glyph-corpus-20261019/pdf/vertical-hello.pdf"
        );
        let flow = read_pdf(source).unwrap();
        let bytes = crate::write_docx(&flow).unwrap();
        let package = jade_opc::OpcPackage::open(&bytes).unwrap();
        let xml = package.part_str("word/document.xml").unwrap().unwrap();
        assert!(xml.contains(r#"<w:textDirection w:val="tbRl"/>"#));
        assert_eq!(flow.plain_text().trim(), "こんにちは");
        assert_eq!(flow.paragraphs().len(), 1);
    }

    #[test]
    fn weighted_font_sizes_keep_rounded_votes_and_ignore_empty_runs() {
        let sizes = [(10.0, 3), (11.9, 2), (12.1, 1), (24.0, 0)];
        assert_eq!(weighted_mode(sizes.into_iter(), 0.5), Some(12.0));
        assert_eq!(weighted_mode([(24.0, 0)].into_iter(), 0.5), None);
    }

    #[test]
    fn list_markers_are_recognised() {
        assert_eq!(list_marker("• item"), Some(("• ".len(), false)));
        assert_eq!(list_marker("1. first"), Some(("1. ".len(), true)));
        assert_eq!(list_marker("(2) second"), Some(("(2) ".len(), true)));
        assert_eq!(list_marker("1.5 inches"), None);
        assert_eq!(list_marker("Hello"), None);
    }

    #[test]
    fn nested_forms_use_the_inherited_font_scope_on_each_draw() {
        use lopdf::{dictionary, Stream};

        fn form(document: &mut Document, bytes: &[u8], resources: Option<Dictionary>) -> ObjectId {
            let mut dictionary = dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 320.into(), 130.into()],
            };
            if let Some(resources) = resources {
                dictionary.set("Resources", resources);
            }
            document.add_object(Stream::new(dictionary, bytes.to_vec()))
        }

        let mut document = Document::with_version("1.4");
        let leaf = form(
            &mut document,
            b"BT /F 12 Tf 30 100 Td (Inherited) Tj ET",
            None,
        );
        let explicit_font = document.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let explicit = form(
            &mut document,
            b"BT /F 12 Tf 30 80 Td (Explicit) Tj ET",
            Some(dictionary! { "Font" => dictionary! { "F" => explicit_font } }),
        );
        let [first, second] = ["Courier", "Times-Roman"].map(|family| {
            let font = document.add_object(dictionary! {
                "Type" => "Font", "Subtype" => "Type1", "BaseFont" => family,
            });
            form(
                &mut document,
                b"/Leaf Do /Explicit Do",
                Some(dictionary! {
                    "Font" => dictionary! { "F" => font },
                    "XObject" => dictionary! { "Leaf" => leaf, "Explicit" => explicit },
                }),
            )
        });
        let bytes = b"q 1 0 0 1 0 70 cm /A Do Q /B Do";
        let contents = document.add_object(Stream::new(Dictionary::new(), bytes.to_vec()));
        let pages = document.new_object_id();
        let page = document.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages,
            "MediaBox" => vec![0.into(), 0.into(), 320.into(), 220.into()],
            "Resources" => dictionary! { "XObject" => dictionary! { "A" => first, "B" => second } },
            "Contents" => contents,
        });
        document.objects.insert(
            pages,
            dictionary! { "Type" => "Pages", "Kids" => vec![Object::Reference(page)], "Count" => 1 }.into(),
        );
        let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        document.trailer.set("Root", catalog);
        let mut pdf = Vec::new();
        document.save_to(&mut pdf).unwrap();

        let flow = read_pdf(&pdf).unwrap();
        let runs: Vec<_> = flow
            .paragraphs()
            .into_iter()
            .flat_map(|paragraph| &paragraph.inlines)
            .filter_map(|inline| match inline {
                Inline::Text(text, format) => Some((text.trim(), format.font.as_deref().unwrap())),
                _ => None,
            })
            .collect();
        assert_eq!(
            runs,
            [
                ("Inherited", "Courier"),
                ("Explicit", "Helvetica"),
                ("Inherited", "Times"),
                ("Explicit", "Helvetica"),
            ]
        );
    }

    #[test]
    fn png_reflow_preserves_rgb_and_grayscale_samples() {
        use std::io::Read;

        for (channels, pixels) in [(3, &[255, 0, 0, 0, 255, 0][..]), (1, &[12, 245][..])] {
            let png = png(2, 1, channels, pixels);
            assert_eq!(ImageFormat::sniff(&png), Some(ImageFormat::Png));
            assert_eq!(ImageFormat::pixel_size(&png), Some((2, 1)));
            // Read the IDAT chunk after the signature and 13-byte IHDR.
            let length = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
            assert_eq!(&png[37..41], b"IDAT");
            let mut scanline = Vec::new();
            flate2::read::ZlibDecoder::new(&png[41..41 + length])
                .read_to_end(&mut scanline)
                .unwrap();
            assert_eq!(scanline[0], 0);
            assert_eq!(&scanline[1..], pixels);
        }
    }

    #[test]
    fn adjacent_pages_share_pdf_fonts_by_object_not_resource_name() {
        use lopdf::{dictionary, Stream};

        let mut document = Document::new();
        let shared = document.add_object(dictionary! {
            "Subtype" => "Type1", "BaseFont" => "Helvetica",
            "FirstChar" => 65, "Widths" => vec![Object::Integer(500)],
        });
        let different = document.add_object(dictionary! {
            "Subtype" => "Type1", "BaseFont" => "Courier",
            "FirstChar" => 65, "Widths" => vec![Object::Integer(750)],
        });
        let mut add_page = |fonts: Dictionary, content: &[u8]| {
            let content = document.add_object(Stream::new(Dictionary::new(), content.to_vec()));
            document.add_object(dictionary! {
                "Type" => "Page",
                "Resources" => dictionary! { "Font" => fonts },
                "Contents" => content,
            })
        };
        let first = add_page(dictionary! { "F1" => shared }, b"BT /F1 10 Tf (A) Tj ET");
        let second = add_page(
            dictionary! { "F1" => different, "F2" => shared },
            b"BT /F1 10 Tf (A) Tj /F2 10 Tf (A) Tj ET",
        );
        let third = add_page(dictionary! { "F1" => different }, b"BT /F1 10 Tf (A) Tj ET");

        let mut images = HashMap::new();
        let mut fonts = HashMap::new();
        let first = page_content(&document, first, &mut images, &mut fonts);
        assert_eq!(
            (first.text[0].font.as_str(), first.text[0].width),
            ("Helvetica", 5.0)
        );
        let shared_font = Rc::clone(&fonts[&shared]);
        let second = page_content(&document, second, &mut images, &mut fonts);
        assert_eq!(
            (second.text[0].font.as_str(), second.text[0].width),
            ("Courier", 7.5)
        );
        assert_eq!(
            (second.text[1].font.as_str(), second.text[1].width),
            ("Helvetica", 5.0)
        );
        assert!(Rc::ptr_eq(&fonts[&shared], &shared_font));
        page_content(&document, third, &mut images, &mut fonts);
        assert_eq!(fonts.len(), 1);
        assert!(fonts.contains_key(&different));
    }

    #[test]
    fn a_shared_header_keeps_ruby_and_requires_the_same_reading() {
        let base = TextPiece {
            x: 72.0,
            y: 45.0,
            width: 24.0,
            drawn_width: 24.0,
            size: 12.0,
            upright: true,
            text: "漢字".into(),
            font: "MS Mincho".into(),
            bold: false,
            italic: false,
            color: None,
            reading: None,
        };
        let header = Line {
            x0: 72.0,
            x1: 96.0,
            y: 45.0,
            size: 12.0,
            pieces: vec![TextPiece {
                reading: Some(Box::new(TextPiece {
                    y: 36.0,
                    size: 6.0,
                    text: "かんじ".into(),
                    ..base.clone()
                })),
                ..base.clone()
            }],
        };
        let body = Line {
            x0: 72.0,
            x1: 96.0,
            y: 100.0,
            size: 12.0,
            pieces: vec![TextPiece {
                y: 100.0,
                text: "Body".into(),
                ..base
            }],
        };
        let mut lines = [vec![header.clone(), body.clone()], vec![header, body]];
        let pages = [
            PageContent {
                height: 792.0,
                ..PageContent::default()
            },
            PageContent {
                height: 792.0,
                ..PageContent::default()
            },
        ];
        let tables = [Vec::new(), Vec::new()];
        let shared = shared_margin(&pages, &lines, &tables, true, 12.0);
        let [Block::Paragraph(paragraph)] = shared.as_slice() else {
            panic!("one repeated header");
        };
        assert!(matches!(paragraph.inlines.as_slice(), [Inline::Ruby(_)]));

        lines[1][0].pieces[0].reading.as_mut().unwrap().text = "もじ".into();
        assert!(shared_margin(&pages, &lines, &tables, true, 12.0).is_empty());
    }

    #[test]
    fn repeated_image_streams_share_pixels_but_keep_each_page_placement() {
        use lopdf::{dictionary, Stream};

        let mut document = Document::new();
        let image_dict = dictionary! {
            "Subtype" => "Image",
            "Width" => 1,
            "Height" => 1,
            "ColorSpace" => "DeviceGray",
        };
        let first_image = document.add_object(Stream::new(image_dict.clone(), vec![10]));
        let second_image = document.add_object(Stream::new(image_dict, vec![20]));
        let pages_id = document.new_object_id();
        let mut add_page = |image: ObjectId, content: &[u8]| {
            let content = document.add_object(Stream::new(Dictionary::new(), content.to_vec()));
            document.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "Resources" => dictionary! { "XObject" => dictionary! { "Im" => image } },
                "Contents" => content,
            })
        };
        let first = add_page(first_image, b"q 20 0 0 25 5 10 cm /Im Do Q");
        let repeated = add_page(first_image, b"q 30 0 0 35 15 20 cm /Im Do Q");
        let different = add_page(second_image, b"q 20 0 0 25 5 10 cm /Im Do Q");
        let sheared = add_page(first_image, b"q 20 10 7 25 5 10 cm /Im Do Q");
        document.objects.insert(
            pages_id,
            dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(first), Object::Reference(repeated), Object::Reference(different), Object::Reference(sheared)],
                "Count" => 4,
            }
            .into(),
        );
        let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        document.trailer.set("Root", catalog);
        let mut images = HashMap::new();
        let mut fonts = HashMap::new();
        let first = page_content(&document, first, &mut images, &mut fonts);
        let repeated = page_content(&document, repeated, &mut images, &mut fonts);
        let different = page_content(&document, different, &mut images, &mut fonts);
        let sheared = page_content(&document, sheared, &mut images, &mut fonts);
        let first = &first.pictures[0];
        let repeated = &repeated.pictures[0];
        let different = &different.pictures[0];
        let sheared = &sheared.pictures[0];

        assert!(Rc::ptr_eq(&first.image, &repeated.image));
        assert_ne!(first.image.data, different.image.data);
        assert!(!Rc::ptr_eq(&first.image, &sheared.image));
        assert_eq!(sheared.shape_size, (27 * 12700, 35 * 12700));
        let pixels = image::load_from_memory(&sheared.image.data)
            .unwrap()
            .into_rgba8();
        assert!(pixels.pixels().any(|pixel| pixel[3] == 0));
        assert_eq!((first.x, first.width, first.height), (5.0, 20.0, 25.0));
        assert_eq!(
            (repeated.x, repeated.width, repeated.height),
            (15.0, 30.0, 35.0)
        );

        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();
        let flow = read_pdf(&bytes).unwrap();
        let pictures: Vec<_> = flow
            .paragraphs()
            .into_iter()
            .flat_map(|p| &p.inlines)
            .filter_map(|inline| match inline {
                Inline::Image(image) => Some(image),
                _ => None,
            })
            .collect();
        let [first, repeated, different, sheared] = pictures.as_slice() else {
            panic!("four editable pictures");
        };
        assert!(std::sync::Arc::ptr_eq(&first.data, &repeated.data));
        assert_ne!(first.width, repeated.width);
        assert_ne!(first.data, different.data);
        assert!(!std::sync::Arc::ptr_eq(&first.data, &sheared.data));
    }

    #[test]
    fn continued_paragraph_keeps_list_format_and_language_joining_rules() {
        let line = |y, pieces: &[&str]| Line {
            x0: 40.0,
            x1: 520.0,
            y,
            size: 10.0,
            pieces: pieces
                .iter()
                .map(|&text| TextPiece {
                    x: 40.0,
                    y,
                    width: 480.0,
                    drawn_width: 480.0,
                    size: 10.0,
                    upright: true,
                    text: text.into(),
                    font: "Helvetica".into(),
                    bold: false,
                    italic: false,
                    color: None,
                    reading: None,
                })
                .collect(),
        };
        let pages = [
            (
                vec![
                    line(100.0, &["1", ") 東京へ"]),
                    line(112.0, &["English mis-"]),
                ],
                600.0,
                800.0,
            ),
            (
                vec![
                    line(100.0, &["take"]),
                    line(112.0, &["and"]),
                    line(124.0, &["かな"]),
                ],
                600.0,
                800.0,
            ),
        ];
        let paragraphs = paragraphs_of(&pages, 10.0, (40.0, 520.0));
        let [(_, paragraph, _)] = paragraphs.as_slice() else {
            panic!("expected one paragraph");
        };
        assert_eq!(
            paragraph.list,
            Some(ListItem {
                ordered: true,
                level: 0
            })
        );
        assert_eq!(paragraph.text(), "東京へEnglish mis-take andかな");
    }
}
