use statrs::distribution::{Continuous, Gamma, Poisson};
use statrs::function::gamma::{gamma, gamma_lr, gamma_ur, ln_gamma};

use super::poisson::poisson_tail;
use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

fn gamma_logarithm(x: f64) -> f64 {
    let center = x.round();
    let offset = x - center;
    if (1.0..=2.0).contains(&center) && offset.abs() <= 1e-5 {
        // Taylor series of ln Γ(1 + offset), where forming Γ and taking
        // its logarithm loses relative precision near the two roots.
        let around_one = offset
            * (-0.577_215_664_901_532_9
                + offset
                    * (std::f64::consts::PI.powi(2) / 12.0 - offset * 0.400_685_634_386_531_4));
        return if center == 1.0 {
            around_one
        } else {
            around_one + offset.ln_1p()
        };
    }
    ln_gamma(x)
}

fn gamma_lower_cdf(shape: f64, standardized: f64) -> f64 {
    if standardized == 0.0 {
        return 0.0;
    }
    if standardized.is_infinite() {
        return 1.0;
    }
    if standardized <= statrs::prec::DEFAULT_F64_ACC {
        // statrs treats this range as zero. The leading term of the
        // regularized lower incomplete gamma is accurate here to roundoff.
        return (shape * standardized.ln() - gamma_logarithm(shape + 1.0))
            .exp()
            .min(1.0);
    }
    gamma_lr(shape, standardized)
}

fn large_integer_gamma_tail(shape: f64, standardized: f64, upper: bool) -> Option<f64> {
    // The lower gamma tail is the Poisson probability of at least shape events.
    let distribution = Poisson::new(standardized).ok()?;
    let (tail, poisson_upper) = poisson_tail(shape as u64 - 1, &distribution)?;
    Some(if poisson_upper == upper {
        1.0 - tail
    } else {
        tail
    })
}

fn gamma_quantile(shape: f64, probability: f64) -> f64 {
    if probability == 0.0 {
        return 0.0;
    }
    if probability <= 0.5 {
        let estimate = ((probability.ln() + gamma_logarithm(shape + 1.0)) / shape).exp();
        if estimate <= statrs::prec::DEFAULT_F64_ACC {
            return estimate;
        }
    }

    // Work in the smaller tail so subtracting a probability near 1 does
    // not erase the information needed to locate the root.
    let integral_shape = (1_000.0..=250_000.0).contains(&shape)
        && shape.fract() == 0.0
        && (0.0001..=0.9999).contains(&probability);
    let upper_tail = probability > 0.5;
    let before_quantile = |x| {
        let stable_tail = if integral_shape {
            large_integer_gamma_tail(shape, x, upper_tail)
        } else {
            None
        };
        let tail = stable_tail.unwrap_or_else(|| {
            if upper_tail {
                gamma_ur(shape, x)
            } else {
                gamma_lower_cdf(shape, x)
            }
        });
        if upper_tail {
            tail > 1.0 - probability
        } else {
            tail < probability
        }
    };
    let mut lower = 0.0;
    let mut upper = shape.max(1.0);
    while before_quantile(upper) {
        lower = upper;
        upper *= 2.0;
        if upper.is_infinite() {
            return upper;
        }
    }
    loop {
        let mid = lower + (upper - lower) * 0.5;
        if mid == lower || mid == upper {
            return upper;
        }
        if before_quantile(mid) {
            lower = mid;
        } else {
            upper = mid;
        }
    }
}

impl<'a> Model<'a> {
    pub(crate) fn fn_gamma(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let x = match self.get_localized_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        if x < 0.0 && x.floor() == x {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid parameter for Gamma function".to_string(),
            };
        }
        let mut result = if (-171.0..0.0).contains(&x) {
            // Recurrence avoids evaluating sin(πx) close to a pole.
            let steps = -(x.floor() as i32);
            (0..steps).fold(gamma(x + f64::from(steps)), |value, n| {
                value / (x + f64::from(n))
            })
        } else {
            gamma(x)
        };
        if result.is_infinite() && (1.0..172.0).contains(&x) {
            // The direct approximation can overflow before the final value
            // does. Shift the argument and multiply via Γ(z + 1) = z Γ(z).
            let fraction = x.fract();
            result = (1..(x as u32)).fold(gamma(1.0 + fraction), |value, n| {
                value * (f64::from(n) + fraction)
            });
        }
        if result.is_nan() || result.is_infinite() {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid parameter for Gamma function".to_string(),
            };
        }
        CalcResult::Number(result)
    }

    pub(crate) fn fn_gamma_dist(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        // GAMMA.DIST(x, alpha, beta, cumulative)
        if args.len() != 4 {
            return CalcResult::new_args_number_error(cell);
        }

        let x = match self.get_localized_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        let alpha = match self.get_localized_argument_number(&args[1], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        let beta_scale = match self.get_localized_argument_number(&args[2], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let cumulative = match self.get_boolean(&args[3], cell) {
            Ok(b) => b,
            Err(e) => return e,
        };

        if x < 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "x must be >= 0 in GAMMA.DIST".to_string(),
            );
        }
        if alpha <= 0.0 || beta_scale <= 0.0 || !alpha.is_finite() || !beta_scale.is_finite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "alpha and beta must be > 0 in GAMMA.DIST".to_string(),
            );
        }

        let dist = match Gamma::new(alpha, 1.0) {
            Ok(d) => d,
            Err(_) => {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid parameters for Gamma distribution".to_string(),
                )
            }
        };

        let result = if cumulative {
            gamma_lower_cdf(alpha, x / beta_scale)
        } else if x == 0.0 {
            if alpha <= 1.0 {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "GAMMA.DIST density at zero requires alpha > 1".to_string(),
                );
            }
            0.0
        } else {
            dist.pdf(x / beta_scale) / beta_scale
        };

        if result.is_nan() || result.is_infinite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid result for GAMMA.DIST".to_string(),
            );
        }

        CalcResult::Number(result)
    }

    pub(crate) fn fn_gamma_inv(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        // GAMMA.INV(probability, alpha, beta)
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let p = match self.get_localized_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        let alpha = match self.get_localized_argument_number(&args[1], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        let beta_scale = match self.get_localized_argument_number(&args[2], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        if !(0.0..1.0).contains(&p) {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "probability must be in [0,1) in GAMMA.INV".to_string(),
            );
        }

        if alpha <= 0.0 || beta_scale <= 0.0 || !alpha.is_finite() || !beta_scale.is_finite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "alpha and beta must be > 0 in GAMMA.INV".to_string(),
            );
        }

        let x = gamma_quantile(alpha, p) * beta_scale;
        if x.is_nan() || x.is_infinite() || x < 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid result for GAMMA.INV".to_string(),
            );
        }

        CalcResult::Number(x)
    }

    pub(crate) fn fn_gamma_ln(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let x = match self.get_localized_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        if x < 0.0 {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid parameter for Gamma function".to_string(),
            };
        }
        let result = gamma_logarithm(x);
        if result.is_nan() || result.is_infinite() {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid parameter for Gamma Ln function".to_string(),
            };
        }
        CalcResult::Number(result)
    }

    pub(crate) fn fn_gamma_ln_precise(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.fn_gamma_ln(args, cell)
    }
}
