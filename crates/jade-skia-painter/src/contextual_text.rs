use super::{pdf_text::PositionedScalar, Font, Paint, Path, Rect, SkiaPainter};
use skia_safe::{Canvas, Point, TextBlobBuilder};

pub(super) struct GlyphRun {
    glyphs: rustybuzz::GlyphBuffer,
    scale: f32,
}

pub(super) fn shape(font: &Font, text: &str) -> Option<GlyphRun> {
    if !text.starts_with(|ch| jade_painter::is_thai(ch) || jade_painter::is_arabic(ch)) {
        return None;
    }
    let data = SkiaPainter::shaping_data(&font.typeface())?;
    let face = rustybuzz::Face::from_slice(&data.0, data.1)?;
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.set_flags(rustybuzz::BufferFlags::DO_NOT_INSERT_DOTTED_CIRCLE);
    buffer.guess_segment_properties();
    let glyphs = rustybuzz::shape(&face, &[], buffer);
    if glyphs.glyph_infos().iter().any(|info| info.glyph_id == 0) {
        return None;
    }
    Some(GlyphRun {
        glyphs,
        scale: font.size() / face.units_per_em() as f32,
    })
}

impl GlyphRun {
    pub(super) fn advance(&self, font: &Font) -> f32 {
        self.glyphs
            .glyph_positions()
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
            .glyph_infos()
            .iter()
            .zip(self.glyphs.glyph_positions())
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
        for (info, position) in self
            .glyphs
            .glyph_infos()
            .iter()
            .zip(self.glyphs.glyph_positions())
        {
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
            .zip(self.glyphs.glyph_infos())
            .zip(self.glyphs.glyph_positions())
            .peekable();
        let mut scalars = Vec::with_capacity(self.glyphs.len());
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
        let (glyphs, points) = builder.alloc_run_pos(font, self.glyphs.len(), None);
        for (i, (glyph, point)) in self.positioned(font, clusters).enumerate() {
            glyphs[i] = glyph;
            points[i] = point;
        }
        if let Some(blob) = builder.make() {
            canvas.draw_text_blob(&blob, origin, paint);
        }
    }
}
