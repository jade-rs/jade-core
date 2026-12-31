//! Advances of the selected Windows printer face, at its actual integer
//! pixels per em. The hinted advances differ from both classic GDI and
//! rounded outline widths, particularly in small Latin text.
use jade_docx_layout::windows_print::{AlignmentMetrics, DeviceGlyph};
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use ttf_parser::{
    gpos::{PairAdjustment, PositioningSubtable},
    GlyphId, RawFaceTables, Tag,
};
use windows::core::{Interface, BOOL, PCWSTR};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontIndirectW, DeleteDC, DeleteObject, GetCharWidth32W,
    GetTextMetricsW, SelectObject, HDC, LOGFONTW, TEXTMETRICW,
};

struct Face {
    face: IDWriteFontFace,
    units: f64,
    kerning: Option<IDWriteFontFace1>,
    positioning: OnceCell<Option<Positioning>>,
    pdf_widths: OnceCell<Option<Box<[i32; 224]>>>,
    alignment: OnceCell<Option<AlignmentMetrics>>,
    advances: HashMap<(char, Option<char>), Option<DeviceGlyph>>,
}

// DirectWrite's GetKerningPairAdjustments exposes the legacy 'kern'
// table. For Latin pairs Word uses the 'kern' feature of GPOS when
// present. They disagree even on common pairs like Cambria Italic t/h.
// Obtain the tables from the same face as the device metrics, so glyph
// indices are valid even with several versions of one font installed.
struct Positioning {
    gpos: Vec<u8>,
    head: Vec<u8>,
    hhea: Vec<u8>,
    maxp: Vec<u8>,
}

impl Positioning {
    fn read(face: &IDWriteFontFace) -> Option<Self> {
        fn table(face: &IDWriteFontFace, tag: &[u8; 4]) -> Option<Vec<u8>> {
            let mut data = std::ptr::null_mut();
            let mut context = std::ptr::null_mut();
            let mut size = 0;
            let mut exists = BOOL::default();
            // SAFETY: the face keeps the returned buffer of `size` bytes
            // valid until ReleaseFontTable. Copy it before releasing the
            // associated context. Missing tables don't return a context.
            unsafe {
                face.TryGetFontTable(
                    u32::from_le_bytes(*tag),
                    &mut data,
                    &mut size,
                    &mut context,
                    &mut exists,
                )
                .ok()?;
                if !exists.as_bool() {
                    return None;
                }
                let bytes = (!data.is_null() && size as usize <= isize::MAX as usize)
                    .then(|| std::slice::from_raw_parts(data.cast::<u8>(), size as usize).to_vec());
                face.ReleaseFontTable(context);
                bytes
            }
        }
        Some(Self {
            gpos: table(face, b"GPOS")?,
            head: table(face, b"head")?,
            hhea: table(face, b"hhea")?,
            maxp: table(face, b"maxp")?,
        })
    }

    /// A missing pair in an active GPOS feature means zero, while a
    /// missing feature permits the legacy fallback.
    fn latin_pair(&self, left: u16, right: u16) -> Option<i32> {
        let font = ttf_parser::Face::from_raw_tables(RawFaceTables {
            head: &self.head,
            hhea: &self.hhea,
            maxp: &self.maxp,
            gpos: Some(&self.gpos),
            ..Default::default()
        })
        .ok()?;
        let pos = font.tables().gpos?;
        let script = pos
            .scripts
            .find(Tag::from_bytes(b"latn"))
            .or_else(|| pos.scripts.find(Tag::from_bytes(b"DFLT")))?;
        let feature = script
            .default_language?
            .feature_indices
            .into_iter()
            .filter_map(|i| pos.features.get(i))
            .find(|feature| feature.tag == Tag::from_bytes(b"kern"))?;
        let (left, right) = (GlyphId(left), GlyphId(right));
        let mut total = 0_i32;
        for index in feature.lookup_indices {
            let lookup = pos.lookups.get(index)?;
            let pair = lookup
                .subtables
                .into_iter::<PositioningSubtable>()
                .find_map(|subtable| match subtable {
                    PositioningSubtable::Pair(PairAdjustment::Format1 { coverage, sets }) => {
                        sets.get(coverage.get(left)?)?.get(right)
                    }
                    PositioningSubtable::Pair(PairAdjustment::Format2 {
                        coverage,
                        classes,
                        matrix,
                    }) => {
                        coverage.get(left)?;
                        matrix.get((classes.0.get(left), classes.1.get(right)))
                    }
                    _ => None,
                });
            if let Some((first, _)) = pair {
                total += i32::from(first.x_advance);
            }
        }
        Some(total)
    }
}

impl Face {
    fn get(fonts: &IDWriteFontCollection, family: &str, bold: bool, italic: bool) -> Option<Self> {
        if family.is_empty() || family.contains('\0') {
            return None;
        }
        let mut found = BOOL::default();
        let mut index = 0;
        // DirectWrite groups these named weights with their base family.
        // A failed family lookup would silently measure the next font
        // in the fallback stack instead of the selected outline.
        let (family, weight) = if family.eq_ignore_ascii_case("Arial Black") {
            ("Arial", DWRITE_FONT_WEIGHT_BLACK)
        } else if family.eq_ignore_ascii_case("Yu Gothic Light") || family == "游ゴシック Light"
        {
            ("Yu Gothic", DWRITE_FONT_WEIGHT_LIGHT)
        } else if bold {
            (family, DWRITE_FONT_WEIGHT_BOLD)
        } else {
            (family, DWRITE_FONT_WEIGHT_NORMAL)
        };
        let name: Vec<_> = family.encode_utf16().chain([0]).collect();
        let style = if italic {
            DWRITE_FONT_STYLE_ITALIC
        } else {
            DWRITE_FONT_STYLE_NORMAL
        };
        // SAFETY: the UTF-16 family name is terminated and lives through
        // the lookup. DirectWrite writes only to the supplied out values.
        unsafe {
            fonts
                .FindFamilyName(PCWSTR(name.as_ptr()), &mut index, &mut found)
                .ok()?;
            if !found.as_bool() {
                return None;
            }
            let family = fonts.GetFontFamily(index).ok()?;
            let font = family
                .GetFirstMatchingFont(weight, DWRITE_FONT_STRETCH_NORMAL, style)
                .ok()?;
            if font.GetSimulations() != DWRITE_FONT_SIMULATIONS_NONE {
                return None;
            }
            Self::from_face(font.CreateFontFace().ok()?)
        }
    }

    /// Office's font cache can contain a face which Windows has not installed.
    /// Use the same outline as the renderer for hinting, including its face
    /// index in a collection. Never install the file or substitute a GDI face.
    fn from_file(family: &str, bold: bool, italic: bool) -> Option<Self> {
        let source = crate::system_fonts::FontLibrary::indexed_face(family, bold, italic)?;
        Self::open(&source.path, source.index)
    }

    fn open(path: &std::path::Path, index: u32) -> Option<Self> {
        use std::os::windows::ffi::OsStrExt;
        let path = std::path::absolute(path).ok()?;
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut supported = BOOL::default();
        let mut file_type = DWRITE_FONT_FILE_TYPE::default();
        let mut face_type = DWRITE_FONT_FACE_TYPE::default();
        let mut count = 0;
        // SAFETY: the path is null-terminated and lives through the call.
        // DirectWrite fills the four out parameters before their use below.
        let face = unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let file = factory
                .CreateFontFileReference(PCWSTR(path.as_ptr()), None)
                .ok()?;
            file.Analyze(
                &mut supported,
                &mut file_type,
                Some(&mut face_type),
                &mut count,
            )
            .ok()?;
            if !supported.as_bool() || index >= count {
                return None;
            }
            factory
                .CreateFontFace(
                    face_type,
                    &[Some(file)],
                    index,
                    DWRITE_FONT_SIMULATIONS_NONE,
                )
                .ok()?
        };
        let result = Self::from_face(face)?;
        // CreateFontIndirect can silently map an uninstalled font name to
        // a different typeface. Keep the embedded face's actual widths.
        result.pdf_widths.set(None).ok()?;
        result.alignment.set(None).ok()?;
        Some(result)
    }

    fn from_face(face: IDWriteFontFace) -> Option<Self> {
        let mut metrics = DWRITE_FONT_METRICS::default();
        // SAFETY: DirectWrite initializes the metrics for this live face.
        unsafe { face.GetMetrics(&mut metrics) };
        let units = f64::from(metrics.designUnitsPerEm);
        (units > 0.0).then(|| Self {
            kerning: face.cast().ok(),
            positioning: OnceCell::new(),
            pdf_widths: OnceCell::new(),
            alignment: OnceCell::new(),
            face,
            units,
            advances: HashMap::new(),
        })
    }

    fn measure(&self, em: u32, ch: char, next: Option<char>) -> Option<DeviceGlyph> {
        let mut id = 0;
        let mut metrics = DWRITE_GLYPH_METRICS::default();
        // SAFETY: all three calls address one initialized scalar or one
        // glyph. No pointers are retained beyond their calls.
        unsafe {
            self.face.GetGlyphIndices(&u32::from(ch), 1, &mut id).ok()?;
            if id == 0 {
                return None;
            }
            self.face
                .GetDesignGlyphMetrics(&id, 1, &mut metrics, false)
                .ok()?;
            let design = f64::from(metrics.advanceWidth) / self.units;
            self.face
                .GetGdiCompatibleGlyphMetrics(
                    em as f32,
                    1.0,
                    None,
                    true,
                    &id,
                    1,
                    &mut metrics,
                    false,
                )
                .ok()?;
            let dots = (f64::from(metrics.advanceWidth) * f64::from(em) / self.units).round();
            let kerning_em = if let (Some(pair), Some(second)) = (&self.kerning, next) {
                // Two glyphs in reading order, one adjustment per input.
                let mut ids = [id, 0];
                self.face
                    .GetGlyphIndices(&u32::from(second), 1, &mut ids[1])
                    .ok()?;
                let adjustment = if ch.is_ascii_graphic() && second.is_ascii_graphic() {
                    self.positioning
                        .get_or_init(|| Positioning::read(&self.face))
                        .as_ref()
                        .and_then(|table| table.latin_pair(id, ids[1]))
                } else {
                    None
                };
                let kern = match adjustment {
                    Some(kern) => kern,
                    None => {
                        let mut adjustments = [0; 2];
                        pair.GetKerningPairAdjustments(2, ids.as_ptr(), adjustments.as_mut_ptr())
                            .ok()?;
                        adjustments[0]
                    }
                };
                f64::from(kern) / self.units
            } else {
                0.0
            };
            let pdf_width = (32..=255)
                .contains(&u32::from(ch))
                .then(|| {
                    let widths = self
                        .pdf_widths
                        .get_or_init(|| pdf_widths(&self.face))
                        .as_ref()?;
                    u16::try_from(widths[ch as usize - 32])
                        .ok()
                        .filter(|w| *w != 0)
                })
                .flatten();
            (dots > 0.0).then_some(DeviceGlyph {
                pdf_width,
                width_em: design,
                advance_dots: dots,
                kerning_em,
                has_latin_positioning: !ch.is_ascii() && !('\u{2000}'..='\u{2bff}').contains(&ch)
                    || self
                        .positioning
                        .get_or_init(|| Positioning::read(&self.face))
                        .is_some(),
            })
        }
    }
}

// GDI may select a substitute for a private font. The caller restricts
// these queries to installed faces.
fn with_gdi_font<T>(
    face: &IDWriteFontFace,
    height: i32,
    measure: impl FnOnce(HDC) -> Option<T>,
) -> Option<T> {
    let mut font = LOGFONTW::default();
    // SAFETY: the face is live and the DC is private. Restore its old
    // font before releasing both resources, even on a failed query.
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        factory
            .GetGdiInterop()
            .ok()?
            .ConvertFontFaceToLOGFONT(face, &mut font)
            .ok()?;
        font.lfHeight = -height;
        font.lfWidth = 0;
        let handle = CreateFontIndirectW(&font);
        if handle.is_invalid() {
            return None;
        }
        let dc = CreateCompatibleDC(None);
        let mut result = None;
        if !dc.is_invalid() {
            let saved = SelectObject(dc, handle.into());
            if !saved.is_invalid() {
                result = measure(dc);
                SelectObject(dc, saved);
            }
            let _ = DeleteDC(dc);
        }
        let _ = DeleteObject(handle.into());
        result
    }
}

// A Word PDF's simple font Widths array uses GDI at 1000 pixels/em.
// Re-scaling the design units or the printer's hinted advance gives
// different results, for example for Cambria Bold Y and Verdana i.
fn pdf_widths(face: &IDWriteFontFace) -> Option<Box<[i32; 224]>> {
    with_gdi_font(face, 1000, |dc| {
        let mut widths = Box::new([0; 224]);
        // SAFETY: one output slot for each character from U+0020 to U+00FF.
        unsafe { GetCharWidth32W(dc, 32, 255, widths.as_mut_ptr()) }
            .as_bool()
            .then_some(widths)
    })
}

fn font_box(face: &Face, em: u32) -> Option<AlignmentMetrics> {
    let query = |height| {
        with_gdi_font(&face.face, height, |dc| {
            let mut m = TEXTMETRICW::default();
            // SAFETY: the DC has a selected font and m is a writable TEXTMETRIC.
            unsafe { GetTextMetricsW(dc, &mut m) }
                .as_bool()
                .then_some(m)
        })
    };
    let design = query(face.units as i32)?;
    let device = query(i32::try_from(em).ok()?)?;
    Some(AlignmentMetrics {
        units_per_em: face.units,
        ascent: design.tmAscent,
        descent: design.tmDescent,
        external_leading: design.tmExternalLeading,
        hinted_ascent: device.tmAscent,
        hinted_descent: device.tmDescent,
    })
}

struct Entry {
    family: String,
    bold: bool,
    italic: bool,
    em: u32,
    face: Option<Face>,
}

struct Cache {
    fonts: IDWriteFontCollection,
    entries: VecDeque<Entry>,
}

impl Cache {
    fn new() -> Option<Self> {
        let mut fonts = None;
        // SAFETY: the requested COM interface is IDWriteFactory and the
        // out pointer is a valid optional collection.
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            factory.GetSystemFontCollection(&mut fonts, false).ok()?;
        }
        Some(Self {
            fonts: fonts?,
            entries: VecDeque::new(),
        })
    }

    fn face(&mut self, family: &str, bold: bool, italic: bool, em: u32) -> Option<&mut Face> {
        let index = self.entries.iter().position(|entry| {
            entry.em == em && entry.bold == bold && entry.italic == italic && entry.family == family
        });
        match index {
            Some(0) => {}
            Some(i) => {
                let entry = self.entries.remove(i)?;
                self.entries.push_front(entry);
            }
            None => {
                let face = Face::get(&self.fonts, family, bold, italic)
                    .or_else(|| Face::from_file(family, bold, italic));
                self.entries.push_front(Entry {
                    family: family.to_owned(),
                    bold,
                    italic,
                    em,
                    face,
                });
                self.entries.truncate(32);
            }
        }
        self.entries.front_mut()?.face.as_mut()
    }

    fn advance(
        &mut self,
        family: &str,
        bold: bool,
        italic: bool,
        em: u32,
        ch: char,
        next: Option<char>,
    ) -> Option<DeviceGlyph> {
        let face = self.face(family, bold, italic, em)?;
        if let Some(&advance) = face.advances.get(&(ch, next)) {
            return advance;
        }
        let advance = face.measure(em, ch, next);
        if face.advances.len() >= 2048 {
            face.advances.clear();
        }
        face.advances.insert((ch, next), advance);
        advance
    }
}

thread_local! { static CACHE: RefCell<Option<Cache>> = RefCell::new(Cache::new()); }

pub(super) fn alignment_metrics(
    family: &str,
    bold: bool,
    italic: bool,
    em: u32,
) -> Option<AlignmentMetrics> {
    CACHE.with(|state| {
        let mut state = state.borrow_mut();
        let face = state.as_mut()?.face(family, bold, italic, em)?;
        *face.alignment.get_or_init(|| font_box(face, em))
    })
}

pub(super) fn advance(
    family: &str,
    bold: bool,
    italic: bool,
    em: u32,
    ch: char,
    next: Option<char>,
) -> Option<DeviceGlyph> {
    CACHE.with(|state| {
        state
            .borrow_mut()
            .as_mut()?
            .advance(family, bold, italic, em, ch, next)
    })
}

#[cfg(test)]
mod tests {
    use super::Face;

    #[test]
    fn read_file_metrics_without_using_the_gdi_substitute() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf");
        let face = Face::open(&path, 0).expect("open bundled Japanese font");
        let glyph = face
            .measure(100, '国', None)
            .expect("measure a full-width ideograph");
        assert_eq!(glyph.width_em, 1.0);
        assert_eq!(glyph.advance_dots, 100.0);
        assert_eq!(face.measure(100, 'A', None).unwrap().pdf_width, None);
        assert!(Face::open(&path, 1).is_none());
    }
}
