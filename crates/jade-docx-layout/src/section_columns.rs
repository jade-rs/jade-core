use crate::units::points_to_px;
use jade_docx_reader::SectionColumns;

/// Horizontal frame for one column, in document pixels.
#[derive(Clone, Copy, Debug)]
pub struct SectionColumnFrame {
    pub left: f64,
    pub width: f64,
}

impl SectionColumnFrame {
    pub fn right(self) -> f64 {
        self.left + self.width
    }
}

/// Resolves the columns in reading order before any right-to-left mirroring.
/// Word keeps declared unequal widths and individual gutters even when their
/// total exceeds the page body.
pub fn resolve_section_columns(
    columns: &SectionColumns,
    body_left: f64,
    body_width: f64,
) -> impl ExactSizeIterator<Item = SectionColumnFrame> + '_ {
    let count = columns
        .count
        .unwrap_or_else(|| columns.columns.len().max(1) as u32)
        .max(1) as usize;
    let custom = columns.columns.get(..count).filter(|definitions| {
        columns.equal_width == Some(false)
            && definitions.iter().all(|column| column.width.is_some())
    });
    let default_gap = columns.space.map(points_to_px).unwrap_or(0.0).max(0.0);
    let equal_width =
        (body_width - default_gap * count.saturating_sub(1) as f64).max(1.0) / count as f64;
    let mut left = body_left;

    (0..count).map(move |index| {
        let (width, gap) = match custom {
            Some(definitions) => {
                let column = &definitions[index];
                (
                    points_to_px(column.width.unwrap_or_default()).max(1.0),
                    column.space.map(points_to_px).unwrap_or(0.0).max(0.0),
                )
            }
            None => (equal_width, default_gap),
        };
        let frame = SectionColumnFrame { left, width };
        left += width + gap;
        frame
    })
}
