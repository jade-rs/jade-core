//! Fitting uniformly sized full-width cells in Word's Windows print view.
//! Resolve effective properties on the layout runs so neither the original
//! document nor its edit history is changed.
use super::{LineWrapContext, ParagraphStyle, RunStyle};
use crate::line_metrics::{
    fixed_cell_scale, uses_windows_fixed_cell_scale, windows_double_grid_interval,
    WordLayoutPlatform,
};
use crate::windows_print::units;
use jade_docx_reader::document::RunFitText;
use std::borrow::Cow;
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;

const UNITS_PER_TWIP: f64 = 4096.0 / 20.0;

#[derive(Debug, PartialEq)]
struct Fit {
    scale: f64,
    gap: f64,
    last: f64,
}

impl Fit {
    /// Word truncates the target but rounds the signed tracking intervals
    /// to its 1/4096 pt grid. Keep that distinction through the last cell.
    fn resolve(
        target_twips: u32,
        em: f64,
        count: usize,
        scale: f64,
        tracking: f64,
        double: bool,
    ) -> Option<Self> {
        if count < 2 || em <= 0.0 || !em.is_finite() {
            return None;
        }
        let target = (f64::from(target_twips) * UNITS_PER_TWIP).floor();
        let full = em * count as f64;
        let cell_units = full * fixed_cell_scale(scale);
        let factor = if double { 2.0 } else { 1.0 };
        if (target - cell_units - factor * tracking).abs() <= 10.0 * UNITS_PER_TWIP {
            return None;
        }
        let percent = (100.0 * target / full).floor().clamp(1.0, scale);
        let remaining = target - full * fixed_cell_scale(percent);
        let gaps = (count - 1) as f64;
        let mut gap = if target < cell_units {
            0.0
        } else {
            ((remaining / gaps).trunc() / UNITS_PER_TWIP).trunc()
        };
        let residual =
            |spacing: f64| remaining - factor * gaps * (spacing * UNITS_PER_TWIP).round();
        let last_gap = |spacing: f64| (residual(spacing) / (factor * UNITS_PER_TWIP)).trunc();
        // With two tracking intervals per cell, Word can first assign
        // more space than requested. It redistributes the excess when
        // the final correction would compress by more than two points.
        if double && last_gap(gap) < -40.0 {
            gap = ((remaining / UNITS_PER_TWIP).round() / gaps - gap * 0.5).trunc();
        }
        let delta = residual(gap);
        let last = if delta > 0.0 && delta <= factor * gap * UNITS_PER_TWIP {
            ((delta / UNITS_PER_TWIP).ceil() / factor).trunc()
        } else {
            last_gap(gap)
        };
        Some(Self {
            scale: percent,
            gap,
            last,
        })
    }

    fn apply(&self, run: &RunStyle, spacing: f64) -> RunStyle {
        let mut fitted = run.clone();
        if let Some(props) = fitted.properties.as_mut() {
            let props = Rc::make_mut(props);
            props.text_scale = Some(self.scale as f32);
            props.char_spacing = Some((spacing / 20.0) as f32);
        }
        fitted
    }
}

fn fit(run: &RunStyle) -> Option<&RunFitText> {
    let props = run.properties.as_ref()?;
    if run.inline_object.is_some() || props.fit_guide.is_some() {
        return None;
    }
    props.fit_text.as_ref().filter(|f| f.val > 0)
}

fn plan<C: LineWrapContext>(
    ctx: &C,
    text: &str,
    group: &[RunStyle],
    target: u32,
    double: bool,
) -> Result<Option<(Fit, usize)>, C::Error> {
    let mut metrics = None;
    let mut count = 0;
    let mut last = 0;
    let mut tracking = 0.0;
    for run in group {
        let Some(value) = text.get(run.start..run.end).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let style = ctx.resolve_run_style_rc(run.properties.as_ref())?;
        let face = &style.font_descriptor_east_asia;
        if !uses_windows_fixed_cell_scale(face) {
            return Ok(None);
        }
        let Some(em) = style.fixed_cjk_em_px(face) else {
            return Ok(None);
        };
        let scale = (style.text_scale_x * 100.0).round();
        if !(1.0..=1000.0).contains(&scale) {
            return Ok(None);
        }
        let uniform = (units(em), scale);
        if metrics.replace(uniform).is_some_and(|m| m != uniform) {
            return Ok(None);
        }
        let spacing = units(style.letter_spacing_px);
        for (offset, g) in value.grapheme_indices(true) {
            if !windows_double_grid_interval(g) {
                return Ok(None);
            }
            last = run.start + offset;
            count += 1;
            tracking += spacing;
        }
    }
    Ok(metrics
        .and_then(|(em, scale)| Fit::resolve(target, em, count, scale, tracking, double))
        .map(|fit| (fit, last)))
}

pub(super) fn prepare<'a, C: LineWrapContext>(
    ctx: &C,
    text: &str,
    runs: &'a [RunStyle],
    paragraph: &ParagraphStyle,
) -> Result<Cow<'a, [RunStyle]>, C::Error> {
    if paragraph.word_platform != WordLayoutPlatform::Windows
        || paragraph.doc_grid_snap_to_chars
        || paragraph.oracle_advance_px_by_text_offset.is_some()
    {
        return Ok(Cow::Borrowed(runs));
    }
    let mut out = Vec::new();
    let mut copied = 0;
    let mut start = 0;
    while start < runs.len() {
        let Some(spec) = fit(&runs[start]) else {
            start += 1;
            continue;
        };
        let mut end = start + 1;
        while end < runs.len()
            && runs[end - 1].end == runs[end].start
            && fit(&runs[end]) == Some(spec)
        {
            end += 1;
        }
        if let Some((p, last)) = plan(
            ctx,
            text,
            &runs[start..end],
            spec.val,
            paragraph.tracks_full_width_twice(),
        )? {
            out.extend_from_slice(&runs[copied..start]);
            for r in &runs[start..end] {
                if r.end <= last || p.gap == p.last {
                    out.push(p.apply(r, p.gap));
                    continue;
                }
                if r.start < last {
                    let mut prefix = p.apply(r, p.gap);
                    prefix.end = last;
                    out.push(prefix);
                }
                let mut tail = p.apply(r, p.last);
                tail.start = last;
                out.push(tail);
            }
            copied = end;
        }
        start = end;
    }
    if copied == 0 {
        return Ok(Cow::Borrowed(runs));
    }
    out.extend_from_slice(&runs[copied..]);
    Ok(Cow::Owned(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_cells_split_the_last_tracking_interval() {
        // Word 16.0.19127, four MS Mincho characters at 10.5 points.
        // These are the effective scale and spacing read back after pagination.
        let em = units(14.0);
        for (target, initial, scale, gap, last) in [
            (748, 100.0, 89.0, 0.0, 3.0),
            (794, 100.0, 94.0, 0.0, 3.0),
            (805, 100.0, 95.0, 0.0, 5.0),
            (840, 94.0, 94.0, 17.0, -24.0),
            (894, 100.0, 100.0, 17.0, -24.0),
            (928, 100.0, 100.0, 14.0, 2.0),
            (930, 100.0, 100.0, 15.0, 0.0),
        ] {
            assert_eq!(
                Fit::resolve(target, em, 4, initial, 0.0, true),
                Some(Fit { scale, gap, last }),
                "{target}"
            );
        }
        let last = (2.0 * UNITS_PER_TWIP).round();
        for target in 782..=801 {
            assert_eq!(Fit::resolve(target, em, 4, 94.0, last, true), None);
        }
        for target in [781, 802] {
            assert!(Fit::resolve(target, em, 4, 94.0, last, true).is_some());
        }
    }
}
