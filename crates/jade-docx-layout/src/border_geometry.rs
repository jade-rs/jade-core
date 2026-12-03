//! Shared geometry of parallel Word border rules.

use crate::line_metrics::WordLayoutPlatform;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DoubleBorderMetrics {
    pub stripe_width: f64,
    pub stripe_offset: f64,
    pub layout_width: f64,
}

/// Word uses `w:sz` for each rule of a double border and for the gap.
pub fn double_border_metrics(width: f64, _platform: WordLayoutPlatform) -> DoubleBorderMetrics {
    DoubleBorderMetrics {
        stripe_width: width,
        stripe_offset: width,
        layout_width: 3.0 * width,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_border_stripes_and_gap_share_the_authored_width() {
        for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
            for width in [0.25, 0.5, 1.0, 2.0, 3.0] {
                let metrics = double_border_metrics(width, platform);
                assert_eq!(metrics.stripe_width, width);
                assert_eq!(metrics.stripe_offset, width);
                assert_eq!(metrics.layout_width, 3.0 * width);
                assert_eq!(
                    2.0 * metrics.stripe_offset + metrics.stripe_width,
                    metrics.layout_width
                );
            }
        }
    }
}
