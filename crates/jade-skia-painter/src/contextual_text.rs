use super::{pdf_text::PositionedScalar, Font, Paint, Path, Rect, SkiaPainter, Typeface};
use skia_safe::{Canvas, Point, TextBlobBuilder};
#[cfg(target_os = "windows")]
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};

#[cfg(target_os = "windows")]
const MAX_CACHED_RUN_BYTES: usize = 256;
#[cfg(target_os = "windows")]
const MAX_CACHED_RUN_GLYPHS: usize = 256;

enum Glyphs {
    Owned(rustybuzz::GlyphBuffer),
    #[cfg(target_os = "windows")]
    Cached(Rc<CachedGlyphs>),
}

impl Glyphs {
    fn infos(&self) -> &[rustybuzz::GlyphInfo] {
        match self {
            Self::Owned(glyphs) => glyphs.glyph_infos(),
            #[cfg(target_os = "windows")]
            Self::Cached(glyphs) => &glyphs.infos,
        }
    }

    fn positions(&self) -> &[rustybuzz::GlyphPosition] {
        match self {
            Self::Owned(glyphs) => glyphs.glyph_positions(),
            #[cfg(target_os = "windows")]
            Self::Cached(glyphs) => &glyphs.positions,
        }
    }
}

#[cfg(target_os = "windows")]
struct CachedGlyphs {
    infos: Box<[rustybuzz::GlyphInfo]>,
    positions: Box<[rustybuzz::GlyphPosition]>,
    units_per_em: f32,
}

#[derive(Clone)]
enum ShapeOutcome<T> {
    Drawable(T),
    MissingGlyph,
}

#[cfg(target_os = "windows")]
#[derive(Default)]
struct ArabicGlyphCache {
    by_face: HashMap<u32, HashMap<Rc<str>, ShapeOutcome<Rc<CachedGlyphs>>>>,
    order: VecDeque<(u32, Rc<str>)>,
}

#[cfg(target_os = "windows")]
impl ArabicGlyphCache {
    fn insert(&mut self, face: u32, text: &str, outcome: ShapeOutcome<Rc<CachedGlyphs>>) {
        const MAX_ENTRIES: usize = 256;
        if self.order.len() == MAX_ENTRIES {
            let (old_face, old_text) = self.order.pop_front().unwrap();
            let runs = self.by_face.get_mut(&old_face).unwrap();
            runs.remove(old_text.as_ref());
            if runs.is_empty() {
                self.by_face.remove(&old_face);
            }
        }
        let text: Rc<str> = Rc::from(text);
        self.order.push_back((face, Rc::clone(&text)));
        self.by_face.entry(face).or_default().insert(text, outcome);
    }
}

pub(super) struct GlyphRun {
    glyphs: Glyphs,
    scale: f32,
}

pub(super) fn shape(font: &Font, text: &str) -> Option<GlyphRun> {
    shape_for_paint(font, text, || false)
}

pub(super) fn shape_for_paint(
    font: &Font,
    text: &str,
    _is_raster: impl FnOnce() -> bool,
) -> Option<GlyphRun> {
    let first = text.chars().next()?;
    let is_arabic = jade_painter::is_arabic(first);
    if !is_arabic && !jade_painter::is_thai(first) {
        return None;
    }
    let typeface = font.typeface();
    #[cfg(target_os = "windows")]
    if is_arabic && text.len() <= MAX_CACHED_RUN_BYTES && _is_raster() {
        return shape_cached_arabic(font, &typeface, text);
    }
    let ShapeOutcome::Drawable((glyphs, units_per_em)) = shape_unscaled(&typeface, text)? else {
        return None;
    };
    Some(GlyphRun {
        glyphs: Glyphs::Owned(glyphs),
        scale: font.size() / units_per_em,
    })
}

fn shape_unscaled(
    typeface: &Typeface,
    text: &str,
) -> Option<ShapeOutcome<(rustybuzz::GlyphBuffer, f32)>> {
    let data = SkiaPainter::shaping_data(typeface)?;
    let face = rustybuzz::Face::from_slice(&data.0, data.1)?;
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.set_flags(rustybuzz::BufferFlags::DO_NOT_INSERT_DOTTED_CIRCLE);
    buffer.guess_segment_properties();
    let glyphs = rustybuzz::shape(&face, &[], buffer);
    if glyphs.glyph_infos().iter().any(|info| info.glyph_id == 0) {
        return Some(ShapeOutcome::MissingGlyph);
    }
    Some(ShapeOutcome::Drawable((glyphs, face.units_per_em() as f32)))
}

#[cfg(target_os = "windows")]
fn shape_cached_arabic(font: &Font, typeface: &Typeface, text: &str) -> Option<GlyphRun> {
    thread_local! {
        static CACHE: RefCell<ArabicGlyphCache> = RefCell::default();
    }
    let face_id = typeface.unique_id();
    let cached = CACHE.with(|cache| {
        let cache = cache.borrow();
        cache.by_face.get(&face_id)?.get(text).cloned()
    });
    let cached = if let Some(cached) = cached {
        cached
    } else {
        let cached = match shape_unscaled(typeface, text)? {
            ShapeOutcome::MissingGlyph => ShapeOutcome::MissingGlyph,
            ShapeOutcome::Drawable((glyphs, units_per_em))
                if glyphs.len() > MAX_CACHED_RUN_GLYPHS =>
            {
                return Some(GlyphRun {
                    glyphs: Glyphs::Owned(glyphs),
                    scale: font.size() / units_per_em,
                });
            }
            ShapeOutcome::Drawable((glyphs, units_per_em)) => {
                ShapeOutcome::Drawable(Rc::new(CachedGlyphs {
                    infos: glyphs.glyph_infos().into(),
                    positions: glyphs.glyph_positions().into(),
                    units_per_em,
                }))
            }
        };
        CACHE.with(|cache| cache.borrow_mut().insert(face_id, text, cached.clone()));
        cached
    };
    let ShapeOutcome::Drawable(cached) = cached else {
        return None;
    };
    Some(GlyphRun {
        scale: font.size() / cached.units_per_em,
        glyphs: Glyphs::Cached(cached),
    })
}

impl GlyphRun {
    pub(super) fn advance(&self, font: &Font) -> f32 {
        self.glyphs
            .positions()
            .iter()
            .map(|pos| pos.x_advance as f32 * self.scale * font.scale_x())
            .sum()
    }

    fn positioned<'a>(
        &'a self,
        font: &'a Font,
        clusters: &'a [(usize, f64)],
    ) -> impl Iterator<Item = (u16, Point)> + 'a {
        let mut pen = 0.0;
        let mut cluster = None;
        let mut cluster_shift = 0.0;
        let x_scale = self.scale * font.scale_x();
        self.glyphs
            .infos()
            .iter()
            .zip(self.glyphs.positions())
            .map(move |(info, pos)| {
                if !clusters.is_empty() {
                    let index = clusters
                        .partition_point(|&(start, _)| start <= info.cluster as usize)
                        .saturating_sub(1);
                    if cluster != Some(index) {
                        cluster_shift = clusters[index].1 as f32 - pen;
                        cluster = Some(index);
                    }
                }
                let y = -(pos.y_offset as f32) * self.scale;
                let x = pen + cluster_shift + pos.x_offset as f32 * x_scale + y * font.skew_x();
                pen += pos.x_advance as f32 * x_scale;
                (info.glyph_id as u16, Point::new(x, y))
            })
    }

    pub(super) fn bounds(&self, font: &Font, paint: &Paint) -> Rect {
        let mut ink = Rect::default();
        for (glyph, position) in self.positioned(font, &[]) {
            let mut bounds = [Rect::default()];
            font.get_bounds(&[glyph], &mut bounds, Some(paint));
            if !bounds[0].is_empty() {
                ink.join(bounds[0].with_offset(position));
            }
        }
        ink
    }

    pub(super) fn scalar_advances(&self, font: &Font, text: &str) -> Vec<f32> {
        let mut scalars: Vec<_> = text
            .char_indices()
            .map(|(offset, _)| (offset, 0.0))
            .collect();
        let x_scale = self.scale * font.scale_x();
        for (info, position) in self.glyphs.infos().iter().zip(self.glyphs.positions()) {
            if let Ok(index) =
                scalars.binary_search_by_key(&(info.cluster as usize), |&(byte, _)| byte)
            {
                scalars[index].1 += position.x_advance as f32 * x_scale;
            }
        }
        scalars.into_iter().map(|(_, width)| width).collect()
    }

    /// Use the painted positions when each right-to-left source scalar has
    /// its own cluster. A glyph for a dot can precede the advancing glyph.
    pub(super) fn pdf_scalar_positions(
        &self,
        font: &Font,
        text: &str,
        clusters: &[(usize, f64)],
    ) -> Option<Vec<PositionedScalar>> {
        if !text.starts_with(jade_painter::is_arabic) {
            return None;
        }
        let x_scale = self.scale * font.scale_x();
        let mut glyphs = self
            .positioned(font, clusters)
            .zip(self.glyphs.infos())
            .zip(self.glyphs.positions())
            .peekable();
        let mut scalars = Vec::with_capacity(self.glyphs.infos().len());
        for (byte, _) in text.char_indices().rev() {
            let (((_, point), info), position) = glyphs.next()?;
            if info.cluster as usize != byte {
                return None;
            }
            let mut scalar = PositionedScalar {
                advance: position.x_advance as f32 * x_scale,
                offset: (point.x, point.y),
            };
            while glyphs
                .peek()
                .is_some_and(|((_, info), _)| info.cluster as usize == byte)
            {
                let (((_, point), _), position) = glyphs.next().unwrap();
                let advance = position.x_advance as f32 * x_scale;
                if scalar.advance == 0.0 && advance != 0.0 {
                    scalar.offset = (point.x, point.y);
                }
                scalar.advance += advance;
            }
            scalars.push(scalar);
        }
        if glyphs.next().is_some() {
            return None;
        }
        scalars.reverse();
        Some(scalars)
    }

    pub(super) fn draw_outline(
        &self,
        canvas: &Canvas,
        font: &Font,
        origin: (f32, f32),
        paint: &Paint,
        clusters: &[(usize, f64)],
    ) {
        let mut path = Path::new();
        for (glyph, point) in self.positioned(font, clusters) {
            if let Some(outline) = font.get_path(glyph) {
                path.add_path(&outline, point, None);
            }
        }
        canvas.save();
        canvas.translate(origin);
        canvas.draw_path(&path, paint);
        canvas.restore();
    }

    pub(super) fn draw(
        &self,
        canvas: &Canvas,
        font: &Font,
        origin: (f32, f32),
        paint: &Paint,
        clusters: &[(usize, f64)],
    ) {
        let mut builder = TextBlobBuilder::new();
        let (glyphs, points) = builder.alloc_run_pos(font, self.glyphs.infos().len(), None);
        for (i, (glyph, point)) in self.positioned(font, clusters).enumerate() {
            glyphs[i] = glyph;
            points[i] = point;
        }
        if let Some(blob) = builder.make() {
            canvas.draw_text_blob(&blob, origin, paint);
        }
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn arabic_raster_cache_respects_face_and_font_size() {
        let arabic = include_bytes!("../../../fonts/Noto_Sans_Arabic/NotoSansArabic-Regular.ttf");
        let japanese = include_bytes!("../../../fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf");
        let arabic = SkiaPainter::load_typeface(arabic, 0).unwrap();
        let japanese = SkiaPainter::load_typeface(japanese, 0).unwrap();
        let text = "سلام";

        let fallback = Font::from_typeface(japanese, 27.0);
        assert!(shape(&fallback, text).is_none());
        assert!(shape_for_paint(&fallback, text, || true).is_none());
        assert!(shape_for_paint(&fallback, text, || true).is_none());

        let small = Font::from_typeface(arabic.clone(), 16.0);
        assert!(shape_for_paint(&small, text, || true).is_some());

        let font = Font::from_typeface(arabic, 27.0);
        let clusters = [(0, 0.0), (2, 16.0), (4, 30.0)];
        let cached = shape_for_paint(&font, text, || true).unwrap();
        let uncached = shape(&font, text).unwrap();
        assert_eq!(cached.advance(&font), uncached.advance(&font));
        assert_eq!(
            cached.positioned(&font, &clusters).collect::<Vec<_>>(),
            uncached.positioned(&font, &clusters).collect::<Vec<_>>(),
        );
    }
}
