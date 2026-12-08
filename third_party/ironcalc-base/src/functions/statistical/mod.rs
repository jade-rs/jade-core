mod beta;
mod binom;
mod chisq;
mod correl;
pub(super) mod count_and_average;
mod covariance;
mod devsq;
mod ets;
mod exponential;
mod fisher;
mod forecast;
mod frequency;
mod gamma;
mod gauss;
mod geomean;
mod hypegeom;
mod if_ifs;
mod linest;
mod log_normal;
mod mode_functions;
mod normal;
mod pearson;
mod percentile;
mod permut;
mod phi;
mod poisson;
mod prob;
mod quartile;
mod rank_eq_avg;
mod standard_dev;
mod standardize;
mod t_dist;
mod trimmean;
pub(super) mod variance;
mod weibull;
mod z_test;

fn stirling_correction(count: f64) -> f64 {
    let inverse = 1.0 / count;
    let squared = inverse * inverse;
    inverse
        * (1.0 / 12.0
            + squared
                * (-1.0 / 360.0
                    + squared * (1.0 / 1260.0 + squared * (-1.0 / 1680.0 + squared / 1188.0))))
}

// Evaluate x*ln(x/mean) + mean - x using a precomputed difference x - mean.
fn probability_deviance(observed: f64, mean: f64, difference: f64) -> f64 {
    let offset = difference / observed;
    if offset.abs() >= 0.1 {
        return observed * (observed.ln() - mean.ln()) - difference;
    }
    let ratio = difference / (observed + mean);
    let ratio_squared = ratio * ratio;
    let mut value = difference * ratio;
    let mut term = 2.0 * observed * ratio;
    for order in 1..=8 {
        term *= ratio_squared;
        value += term / f64::from(2 * order + 1);
    }
    value
}
