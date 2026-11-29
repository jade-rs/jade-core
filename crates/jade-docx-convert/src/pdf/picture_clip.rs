//! Bitmap projections for shear and page crops outside DrawingML's rectangular model.

use std::io::Cursor;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder, ImageReader, Rgba, RgbaImage};

use super::{apply, Matrix};
use crate::flow::{Image, ImageFormat};

/// Bounds of the actual clipped quadrilateral in displayed page coordinates.
pub(super) fn visible_bounds(
    matrix: &Matrix,
    page_width: f64,
    page_height: f64,
) -> Option<[f64; 4]> {
    let [a, b, c, d, _, _] = *matrix;
    if a * d == b * c {
        return None;
    }
    let mut polygon = vec![
        apply(matrix, 0.0, 0.0),
        apply(matrix, 1.0, 0.0),
        apply(matrix, 1.0, 1.0),
        apply(matrix, 0.0, 1.0),
    ];
    let mut clipped = Vec::with_capacity(8);
    for (axis, edge, direction) in [
        (0, 0.0, 1.0),
        (1, 0.0, 1.0),
        (0, page_width, -1.0),
        (1, page_height, -1.0),
    ] {
        let distance = |point: (f64, f64)| {
            let coordinate = if axis == 0 { point.0 } else { point.1 };
            (coordinate - edge) * direction
        };
        let mut previous = *polygon.last()?;
        let mut before = distance(previous);
        for &point in &polygon {
            let after = distance(point);
            if (before >= 0.0) != (after >= 0.0) {
                let fraction = before / (before - after);
                clipped.push((
                    previous.0 + (point.0 - previous.0) * fraction,
                    previous.1 + (point.1 - previous.1) * fraction,
                ));
            }
            if after >= 0.0 {
                clipped.push(point);
            }
            previous = point;
            before = after;
        }
        std::mem::swap(&mut polygon, &mut clipped);
        clipped.clear();
    }
    let &(x, y) = polygon.first()?;
    let [left, top, right, bottom] = polygon.iter().fold([x, y, x, y], |bounds, &(x, y)| {
        [
            bounds[0].min(x),
            bounds[1].min(y),
            bounds[2].max(x),
            bounds[3].max(y),
        ]
    });
    let bounds = [
        left.max(0.0),
        top.max(0.0),
        right.min(page_width),
        bottom.min(page_height),
    ];
    (bounds[2] > bounds[0] && bounds[3] > bounds[1]).then_some(bounds)
}

/// Rasterize the visible shape upright without stretching its clipped edges.
pub(super) fn rasterize(image: &Image, matrix: &Matrix, bounds: [f64; 4]) -> Option<Image> {
    let [a, b, c, d, e, f] = *matrix;
    let determinant = a * d - b * c;
    if determinant == 0.0 || !determinant.is_finite() {
        return None;
    }
    let inverse = [
        d / determinant,
        -b / determinant,
        -c / determinant,
        a / determinant,
        (c * f - d * e) / determinant,
        (b * e - a * f) / determinant,
    ];
    let format = match image.format {
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Png => image::ImageFormat::Png,
        _ => return None,
    };
    let reader = ImageReader::with_format(Cursor::new(image.data.as_slice()), format);
    let pixels = reader.decode().ok()?.into_rgba8();
    let [left, top, right, bottom] = bounds;
    let (width, height) = (right - left, bottom - top);
    // Keep the source resolution where possible, with a bounded temporary
    // raster even for very large or strongly skewed drawings.
    let density = (f64::from(pixels.width()) / a.hypot(b))
        .max(f64::from(pixels.height()) / c.hypot(d))
        .max(1.0)
        .min(8192.0 / width.max(height))
        .min((16_777_216.0 / (width * height)).sqrt());
    let columns = ((width * density) as u32).max(1);
    let rows = ((height * density) as u32).max(1);
    let step_x = width / f64::from(columns);
    let step_y = height / f64::from(rows);
    let bitmap = RgbaImage::from_fn(columns, rows, |column, row| {
        let x = left + f64::from(column) * step_x;
        let y = top + f64::from(row) * step_y;
        let mut sum = [0_u32; 3];
        let mut opacity = 0_u32;
        // Four coverage samples resolve diagonal edges with transparent
        // corners. Accumulate premultiplied colors to avoid fringing.
        for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
            let (u, v) = apply(&inverse, x + dx * step_x, y + dy * step_y);
            if (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v) {
                let sx = ((u * f64::from(pixels.width())) as u32).min(pixels.width() - 1);
                let sy = ((v * f64::from(pixels.height())) as u32).min(pixels.height() - 1);
                let [r, g, b, alpha] = pixels.get_pixel(sx, sy).0.map(u32::from);
                for (channel, sample) in sum.iter_mut().zip([r, g, b]) {
                    *channel += sample * alpha;
                }
                opacity += alpha;
            }
        }
        if opacity == 0 {
            return Rgba([0, 0, 0, 0]);
        }
        let [r, g, b] = sum.map(|channel| ((channel + opacity / 2) / opacity) as u8);
        Rgba([r, g, b, ((opacity + 2) / 4) as u8])
    });
    let mut encoded = Vec::new();
    PngEncoder::new_with_quality(&mut encoded, CompressionType::Fast, FilterType::Adaptive)
        .write_image(bitmap.as_raw(), columns, rows, ExtendedColorType::Rgba8)
        .ok()?;
    Image::new(encoded, image.description.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_bounds_do_not_keep_an_empty_corner_of_the_picture_box() {
        assert_eq!(
            visible_bounds(&[6.0, -6.0, 1.0, 1.0, -5.0, 1.0], 3.0, 3.0),
            None
        );
    }

    #[test]
    fn an_oblique_crop_keeps_its_visible_bounds_and_transparent_corners() {
        let matrix = [10.0, 5.0, -5.0, 10.0, 3.0, -2.0];
        let bounds = visible_bounds(&matrix, 10.0, 10.0).unwrap();
        assert_eq!(bounds, [0.0, 0.0, 10.0, 10.0]);

        let bytes = super::super::png(2, 2, 3, &[255, 0, 0].repeat(4));
        let image = Image::new(bytes, Some("Rotated picture".into())).unwrap();
        let cropped = rasterize(&image, &matrix, bounds).unwrap();
        assert_eq!(cropped.description, image.description);
        let pixels = image::load_from_memory(&cropped.data).unwrap().into_rgba8();
        assert_eq!(pixels.dimensions(), (10, 10));
        assert_eq!(pixels.get_pixel(0, 0).0, [0, 0, 0, 0]);
        assert_eq!(pixels.get_pixel(5, 5).0, [255, 0, 0, 255]);
        assert!(pixels.pixels().any(|pixel| (1..255).contains(&pixel[3])));
    }
}
