use statrs::distribution::{Discrete, DiscreteCDF, Poisson};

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
    let delta = x - mean;
    let deviance = if (delta / x).abs() < 0.1 {
        // Expand x*ln(x/mean) + mean - x around equal arguments.
        let ratio = delta / (x + mean);
        let ratio_squared = ratio * ratio;
        let mut value = delta * ratio;
        let mut term = 2.0 * x * ratio;
        for order in 1..=8 {
            term *= ratio_squared;
            value += term / f64::from(2 * order + 1);
        }
        value
    } else {
        x * (x.ln() - mean.ln()) - delta
    };

    // Stirling's correction to ln(x!), evaluated without a large subtraction.
    let inverse = 1.0 / x;
    let squared = inverse * inverse;
    let correction = inverse
        * (1.0 / 12.0
            + squared
                * (-1.0 / 360.0
                    + squared * (1.0 / 1260.0 + squared * (-1.0 / 1680.0 + squared / 1188.0))));
    (-deviance - correction).exp() / (std::f64::consts::TAU * x).sqrt()
}

fn poisson_cumulative(count: u64, distribution: &Poisson) -> f64 {
    let mean = distribution.lambda();
    let upper_tail = count as f64 >= mean;
    let mut index = if upper_tail {
        let Some(next) = count.checked_add(1) else {
            return 1.0;
        };
        next
    } else {
        count
    };
    let mut mass = poisson_mass(index, distribution);
    if mass == 0.0 {
        return distribution.cdf(count);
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
            return if upper_tail { 1.0 - total } else { total };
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
    distribution.cdf(count)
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
        let x = match self.get_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        // mean (lambda)
        let lambda = match self.get_number(&args[1], cell) {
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
