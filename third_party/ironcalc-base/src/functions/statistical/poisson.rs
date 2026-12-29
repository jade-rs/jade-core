use statrs::distribution::{Discrete, DiscreteCDF, Poisson};

use super::{probability_deviance, stirling_correction};
use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

fn poisson_mass(count: u64, distribution: &Poisson) -> f64 {
    if count < 16 {
        return distribution.pmf(count);
    }

    let x = count as f64;
    let mean = distribution.lambda();
    let deviance = probability_deviance(x, mean, x - mean);
    let correction = stirling_correction(x);
    (-deviance - correction).exp() / (std::f64::consts::TAU * x).sqrt()
}

pub(super) fn poisson_tail(count: u64, distribution: &Poisson) -> Option<(f64, bool)> {
    let mean = distribution.lambda();
    let upper_tail = count as f64 >= mean;
    let mut index = if upper_tail {
        let Some(next) = count.checked_add(1) else {
            return Some((0.0, true));
        };
        next
    } else {
        count
    };
    let mut mass = poisson_mass(index, distribution);
    if mass == 0.0 {
        return None;
    }
    let mut total = mass;
    let mut rounding = 0.0;

    // Sum outward from the larger mass in the selected tail. Cap the work
    // and use the regularized gamma path if the terms converge too slowly.
    for _ in 0..8192 {
        let ratio = if upper_tail {
            mean / (index as f64 + 1.0)
        } else {
            index as f64 / mean
        };
        mass *= ratio;
        if mass <= (1.0 - ratio) * total * f64::EPSILON {
            return Some((total, upper_tail));
        }
        if upper_tail {
            let Some(next) = index.checked_add(1) else {
                break;
            };
            index = next;
        } else {
            index -= 1;
        }
        let increment = mass - rounding;
        let next = total + increment;
        rounding = (next - total) - increment;
        total = next;
    }
    None
}

fn poisson_cumulative(count: u64, distribution: &Poisson) -> f64 {
    match poisson_tail(count, distribution) {
        Some((tail, true)) => 1.0 - tail,
        Some((tail, false)) => tail,
        None => distribution.cdf(count),
    }
}

impl<'a> Model<'a> {
    // =POISSON.DIST(x, mean, cumulative)
    pub(crate) fn fn_poisson_dist(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        // x
        let x = match self.get_localized_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        // mean (lambda)
        let lambda = match self.get_localized_argument_number(&args[1], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let cumulative = match self.get_boolean(&args[2], cell) {
            Ok(b) => b,
            Err(e) => return e,
        };

        if x < 0.0 || lambda < 0.0 || !x.is_finite() || !lambda.is_finite() {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid parameters for POISSON.DIST".to_string(),
            };
        }

        // Guard against large x
        if x > (u64::MAX as f64) {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "x is too large for POISSON.DIST".to_string(),
            };
        }

        let k = x.trunc() as u64;

        // Special-case lambda = 0: degenerate distribution at 0
        if lambda == 0.0 {
            let result = if cumulative {
                // For x >= 0, P(X <= x) = 1
                1.0
            } else {
                // P(X = 0) = 1, P(X = k>0) = 0
                if k == 0 {
                    1.0
                } else {
                    0.0
                }
            };
            return CalcResult::Number(result);
        }

        let dist = match Poisson::new(lambda) {
            Ok(d) => d,
            Err(_) => {
                return CalcResult::Error {
                    error: Error::NUM,
                    origin: cell,
                    message: "Invalid parameters for POISSON.DIST".to_string(),
                }
            }
        };

        let prob = if cumulative {
            poisson_cumulative(k, &dist)
        } else {
            poisson_mass(k, &dist)
        };

        if !prob.is_finite() {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid result for POISSON.DIST".to_string(),
            };
        }

        CalcResult::Number(prob)
    }
}
