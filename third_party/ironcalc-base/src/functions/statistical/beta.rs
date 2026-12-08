use statrs::distribution::{Beta, Continuous, ContinuousCDF};
use statrs::function::gamma::{gamma, gamma_lr};

use crate::expressions::types::CellReferenceIndex;
use crate::functions::statistical::fisher::beta_tail;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

fn beta_shape_gamma(shape: f64) -> f64 {
    if shape.fract() != 0.5 {
        return gamma(shape);
    }
    // For the bounded half-integer shapes, Gamma(1/2) and the recurrence
    // avoid accumulating error in the generic gamma approximant.
    (0..shape as u32).fold(std::f64::consts::PI.sqrt(), |product, index| {
        product * (f64::from(index) + 0.5)
    })
}

fn beta_cumulative(distribution: &Beta, x: f64) -> f64 {
    let a = distribution.shape_a();
    let b = distribution.shape_b();
    if a == 1.0 {
        -((b * (-x).ln_1p()).exp_m1())
    } else if b == 1.0 {
        x.powf(a)
    } else if a == b && x == 0.5 {
        0.5
    } else if a == b && symmetric_beta_has_bounded_sum(a) {
        if x <= 0.5 {
            beta_symmetric_lower(distribution, x)
        } else {
            1.0 - beta_symmetric_lower(distribution, 1.0 - x)
        }
    } else if (2.0..=64.0).contains(&a) && a.fract() == 0.0 && x <= 0.01 && b * x <= 0.5 {
        beta_tail(a, b, x)
    } else if b >= 1e9
        && (0.125..=4.0).contains(&a)
        && a.fract() != 0.0
        && (1e-8..=16.0).contains(&(b * x))
    {
        // On this scale the beta CDF approaches the gamma CDF. Integrating
        // the first-order density correction leaves one boundary term.
        let z = b * x;
        let boundary = z.powf(a) * (-z).exp() / beta_shape_gamma(a);
        let correction = (a - 1.0 + z) / 2.0 / b * boundary;
        gamma_lr(a, z) + correction
    } else {
        distribution.cdf(x)
    }
}

fn stirling_correction(x: f64) -> f64 {
    let reciprocal = 1.0 / x;
    let square = reciprocal * reciprocal;
    reciprocal
        * (1.0 / 12.0
            + square
                * (-1.0 / 360.0
                    + square * (1.0 / 1260.0 + square * (-1.0 / 1680.0 + square / 1188.0))))
}

fn beta_density(distribution: &Beta, x: f64) -> f64 {
    let a = distribution.shape_a();
    let b = distribution.shape_b();
    if b == 1.0 {
        return a * x.powf(a - 1.0);
    }
    if a == 1.0 || ((2.0..=64.0).contains(&a) && a.fract() == 0.0 && x <= 0.01 && b * x <= 64.0) {
        // For integral a, the normalizer is a finite product.
        let mut density = b * ((b - 1.0) * (-x).ln_1p()).exp();
        for i in 1..a as u32 {
            let i = f64::from(i);
            density *= x * ((b + i) / i);
        }
        return density;
    }
    if a == b && a >= 32.0 {
        // The duplication formula reduces the center density to a ratio of
        // gamma functions a half unit apart. Keep the logarithms in ratio form.
        let ratio_log =
            a * (0.5 / a).ln_1p() - 0.5 + stirling_correction(a + 0.5) - stirling_correction(a);
        let log_scale = if (0.25..=0.75).contains(&x) {
            (-4.0 * (x - 0.5).powi(2)).ln_1p()
        } else {
            (4.0 * x * (1.0 - x)).ln()
        };
        return 2.0 * (a / std::f64::consts::PI).sqrt() * (ratio_log + (a - 1.0) * log_scale).exp();
    }
    if b >= 32.0 && (0.125..=16.0).contains(&a) && a.fract() != 0.0 && x <= 0.01 && b * x <= 16.0 {
        // Scale Gamma(b+a)/Gamma(b) by b^a before evaluating the gamma
        // ratio so the large logarithms of the denominator cancel symbolically.
        let ratio_log = (b + a - 0.5) * (a / b).ln_1p() - a + stirling_correction(b + a)
            - stirling_correction(b);
        let scale = (ratio_log + (b - 1.0) * (-x).ln_1p()).exp() / beta_shape_gamma(a);
        return b * ((b * x).powf(a - 1.0) * scale);
    }
    distribution.pdf(x)
}

fn symmetric_beta_has_bounded_sum(shape: f64) -> bool {
    // Keep the direct binomial tail bounded for very concentrated samples.
    (32.0..=10_000_000.0).contains(&shape) && shape.fract() == 0.0
}

fn beta_symmetric_lower(distribution: &Beta, x: f64) -> f64 {
    if x == 0.5 {
        return 0.5;
    }
    let shape = distribution.shape_a();
    // For integer shapes I_x(a,a) is the binomial upper tail on 2a-1 draws.
    // The first mass is x/a times the stable beta density.
    let base = beta_density(distribution, x) * (x / shape);
    if base == 0.0 {
        return 0.0;
    }
    let shape = shape as u64;
    let draws = 2 * shape - 1;
    let odds = x / (1.0 - x);
    let mut term = 1.0;
    let mut sum = 1.0;
    let mut rounding = 0.0;
    for count in shape..draws {
        // Evaluate ratios close to one as a relative decrement so
        // rounding in the odds does not accumulate near the center.
        let relative = ((draws + 1) as f64 * (x - 0.5) - (count + 1 - shape) as f64)
            / ((count + 1) as f64 * (1.0 - x));
        if relative >= -0.25 {
            term = relative.mul_add(term, term);
        } else {
            term *= odds * ((draws - count) as f64 / (count + 1) as f64);
        }
        if term <= -relative * sum * f64::EPSILON {
            break;
        }
        let increment = term - rounding;
        let next = sum + increment;
        rounding = (next - sum) - increment;
        sum = next;
    }
    base * sum
}

pub(super) fn invert_beta_tail(
    probability: f64,
    limit: f64,
    cumulative: impl Fn(f64) -> f64,
) -> f64 {
    let mut low = 0_u64;
    let mut high = limit.to_bits();
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if cumulative(f64::from_bits(middle)) >= probability {
            high = middle;
        } else {
            low = middle;
        }
    }
    f64::from_bits(high)
}

fn skew_beta_quantile(probability: f64, a: f64, b: f64) -> Option<f64> {
    if a > 0.125 || !(2.0..=256.0).contains(&b) || b.fract() != 0.0 {
        return None;
    }
    // The integral partner makes the beta density a finite polynomial.
    // Compare log probabilities to preserve the tail near one.
    let draws = b as u32;
    let log_coefficient: f64 = (1..draws).map(|i| (a / f64::from(i)).ln_1p()).sum();
    let log_cdf = |x: f64| {
        let mut term = 1.0;
        let mut correction = 0.0;
        for i in 1..draws {
            let i = f64::from(i);
            term *= x * ((i - b) / i);
            let next = correction + a * term / (a + i);
            if next == correction {
                break;
            }
            correction = next;
        }
        a * x.ln() + log_coefficient + correction.ln_1p()
    };
    let limit = (4.0 / b).min(1.0);
    let target = probability.ln();
    if target <= log_cdf(limit) {
        Some(invert_beta_tail(target, limit, log_cdf))
    } else {
        None
    }
}

fn beta_small_shape_quantile(small: f64, large: f64, negative_log_survival: f64) -> f64 {
    let lower_limit = 0.5 / large;
    let probability = -(-negative_log_survival).exp_m1();
    if probability <= beta_tail(small, large, lower_limit) {
        return invert_beta_tail(probability, lower_limit, |x| beta_tail(small, large, x));
    }

    // A small integral shape gives a short survival sum. Invert its logarithm
    // to avoid cancellation from nearby log-gamma values.
    let upper_limit = (negative_log_survival + 64.0) / large;
    invert_beta_tail(negative_log_survival, upper_limit, |x| {
        let linear = large * x;
        let rest = if small == 3.0 {
            0.5 * linear * (linear + x) + linear
        } else {
            linear
        };
        -large * (-x).ln_1p() - rest.ln_1p()
    })
}

fn beta_quantile(distribution: &Beta, probability: f64) -> f64 {
    let a = distribution.shape_a();
    let b = distribution.shape_b();
    if a == 1.0 {
        return -((-probability).ln_1p() / b).exp_m1();
    }
    if b == 1.0 {
        return probability.powf(1.0 / a);
    }
    if a == b && probability == 0.5 {
        return 0.5;
    }
    if a == 0.5 && b == 0.5 {
        return (std::f64::consts::FRAC_PI_2 * probability).sin().powi(2);
    }

    if a == b && symmetric_beta_has_bounded_sum(a) {
        if probability <= 0.5 {
            return invert_beta_tail(probability, 0.5, |x| beta_symmetric_lower(distribution, x));
        }
        return 1.0
            - invert_beta_tail(1.0 - probability, 0.5, |x| {
                beta_symmetric_lower(distribution, x)
            });
    }

    if let Some(x) = skew_beta_quantile(probability, a, b) {
        if probability > 0.5 {
            // Excel solves the complementary tail beyond the median. Its
            // subtraction rounds to the spacing of floats below one.
            return 1.0 - (1.0 - x).min(1.0_f64.next_down());
        }
        return x;
    }
    if let Some(x) = skew_beta_quantile(1.0 - probability, b, a) {
        return 1.0 - x;
    }

    if matches!(b, 2.0 | 3.0) && a >= 1024.0 {
        return 1.0 - beta_small_shape_quantile(b, a, -probability.ln());
    }

    // Keep the search in the stable beta-tail series for small quantiles.
    let limit = 0.01_f64.min(0.5 / b);
    if (2.0..=64.0).contains(&a) && a.fract() == 0.0 && probability <= beta_tail(a, b, limit) {
        return invert_beta_tail(probability, limit, |x| beta_tail(a, b, x));
    }

    distribution.inverse_cdf(probability)
}

impl<'a> Model<'a> {
    fn beta_bound(
        &mut self,
        argument: Option<&Node>,
        default: f64,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match argument {
            None | Some(Node::EmptyArgKind) => Ok(default),
            Some(node) => self.get_localized_argument_number(node, cell),
        }
    }

    // BETA.DIST(x, alpha, beta, cumulative, [A], [B])
    pub(crate) fn fn_beta_dist(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(4..=6).contains(&arg_count) {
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
        let beta_param = match self.get_localized_argument_number(&args[2], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let cumulative = match self.evaluate_node_in_context(&args[3], cell) {
            CalcResult::Boolean(b) => b,
            CalcResult::Number(n) => n != 0.0,
            CalcResult::EmptyArg => false,
            CalcResult::EmptyCell => false,
            CalcResult::String(s) => {
                let up = s.to_uppercase();
                if up == "TRUE" {
                    true
                } else if up == "FALSE" {
                    false
                } else {
                    return CalcResult::Error {
                        error: Error::VALUE,
                        origin: cell,
                        message: "cumulative must be TRUE/FALSE or numeric".to_string(),
                    };
                }
            }
            error @ CalcResult::Error { .. } => return error,
            _ => {
                return CalcResult::Error {
                    error: Error::VALUE,
                    origin: cell,
                    message: "Invalid cumulative argument".to_string(),
                }
            }
        };

        let a = match self.beta_bound(args.get(4), 0.0, cell) {
            Ok(number) => number,
            Err(error) => return error,
        };
        let b = match self.beta_bound(args.get(5), 1.0, cell) {
            Ok(number) => number,
            Err(error) => return error,
        };

        // Excel: alpha <= 0 or beta <= 0 → #NUM!
        if alpha <= 0.0 || beta_param <= 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "alpha and beta must be > 0 in BETA.DIST".to_string(),
            );
        }

        // Excel: if x < A, x > B, or A = B → #NUM!
        if b == a || x < a || x > b {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "x must be between A and B and A < B in BETA.DIST".to_string(),
            );
        }

        // Excel checks singular density parameters against the original x.
        if !cumulative && ((x == 0.0 && alpha <= 1.0) || (x == 1.0 && beta_param <= 1.0)) {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid result for BETA.DIST".to_string(),
            );
        }
        let width = b - a;
        if (x == a || x == b) && (cumulative || width.is_finite()) {
            return CalcResult::Number(if cumulative && x == b { 1.0 } else { 0.0 });
        }
        if !width.is_finite() {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "BETA.DIST interval width exceeds the numeric range".to_string(),
            );
        }

        // Transform to standard Beta(0,1)
        let t = (x - a) / width;

        let dist = match Beta::new(alpha, beta_param) {
            Ok(d) => d,
            Err(_) => {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid parameters for Beta distribution".to_string(),
                )
            }
        };

        let result = if cumulative {
            beta_cumulative(&dist, t)
        } else {
            // general-interval beta pdf: f_X(x) = f_T(t) / (B - A), t=(x-A)/(B-A)
            beta_density(&dist, t) / width
        };

        if result.is_nan() || result.is_infinite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid result for BETA.DIST".to_string(),
            );
        }

        CalcResult::Number(result)
    }

    pub(crate) fn fn_beta_inv(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(3..=5).contains(&arg_count) {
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
        let beta_param = match self.get_localized_argument_number(&args[2], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let a = match self.beta_bound(args.get(3), 0.0, cell) {
            Ok(number) => number,
            Err(error) => return error,
        };
        let b = match self.beta_bound(args.get(4), 1.0, cell) {
            Ok(number) => number,
            Err(error) => return error,
        };

        if alpha <= 0.0 || beta_param <= 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "alpha and beta must be > 0 in BETA.INV".to_string(),
            );
        }

        if !(0.0..1.0).contains(&p) || crate::arithmetic::is_zero_for_sign(p) {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "probability must be in (0,1) in BETA.INV".to_string(),
            );
        }

        let width = b - a;
        if b <= a || !width.is_finite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "BETA.INV requires an increasing finite interval".to_string(),
            );
        }

        let dist = match Beta::new(alpha, beta_param) {
            Ok(d) => d,
            Err(_) => {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid parameters for Beta distribution".to_string(),
                )
            }
        };

        let t = beta_quantile(&dist, p);
        if t.is_nan() || t.is_infinite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid result for BETA.INV".to_string(),
            );
        }

        // Map back from [0,1] to [A,B]
        let x = a + t * width;
        CalcResult::Number(x)
    }

    // BETADIST(x, alpha, beta, [A], [B]) — always cumulative=TRUE, 3-5 args
    pub(crate) fn fn_betadist_compat(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        let arg_count = args.len();
        if !(3..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let mut new_args = args.to_vec();
        new_args.insert(3, Node::BooleanKind(true));
        self.fn_beta_dist(&new_args, cell)
    }
}
