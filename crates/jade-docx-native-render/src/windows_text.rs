//! Advances of the selected Windows printer face, at its actual integer
//! pixels per em. The hinted advances differ from both classic GDI and
//! rounded outline widths, particularly in small Latin text.
use jade_docx_layout::windows_print::DeviceGlyph;
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use ttf_parser::{
    gpos::{PairAdjustment, PositioningSubtable},
    GlyphId, RawFaceTables, Tag,
};
use windows::core::{Interface, BOOL, PCWSTR};
use windows::Win32::Graphics::DirectWrite::*;

struct Face {
    face: IDWriteFontFace,
    units: f64,
    kerning: Option<IDWriteFontFace1>,
    positioning: OnceCell<Option<Positioning>>,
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
        let name: Vec<_> = family.encode_utf16().chain([0]).collect();
        let mut found = BOOL::default();
        let mut index = 0;
        let weight = if bold {
            DWRITE_FONT_WEIGHT_BOLD
        } else {
            DWRITE_FONT_WEIGHT_NORMAL
        };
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
            let face = font.CreateFontFace().ok()?;
            let mut metrics = DWRITE_FONT_METRICS::default();
            face.GetMetrics(&mut metrics);
            let units = f64::from(metrics.designUnitsPerEm);
            (units > 0.0).then(|| Self {
                kerning: face.cast().ok(),
                positioning: OnceCell::new(),
                face,
                units,
                advances: HashMap::new(),
            })
        }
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
            (dots > 0.0).then_some(DeviceGlyph {
                width_em: design,
                advance_dots: dots,
                kerning_em,
            })
        }
    }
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

    fn advance(
        &mut self,
        family: &str,
        bold: bool,
        italic: bool,
        em: u32,
        ch: char,
        next: Option<char>,
    ) -> Option<DeviceGlyph> {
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
                let face = Face::get(&self.fonts, family, bold, italic);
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
        let face = self.entries.front_mut()?.face.as_mut()?;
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

pub(super) fn advance(
    family: &str,
    bold: bool,
    italic: bool,
    em: u32,
    ch: char,
    next: Option<char>,
) -> Option<DeviceGlyph> {
    thread_local! { static CACHE: RefCell<Option<Cache>> = RefCell::new(Cache::new()); }
    CACHE.with(|state| {
        state
            .borrow_mut()
            .as_mut()?
            .advance(family, bold, italic, em, ch, next)
    })
}
