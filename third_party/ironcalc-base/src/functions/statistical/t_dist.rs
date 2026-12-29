use statrs::distribution::{Continuous, StudentsT};
use statrs::function::beta::inv_beta_reg;
use statrs::function::gamma::{gamma_lr, gamma_ur};

use crate::expressions::types::CellReferenceIndex;
use crate::functions::statistical::beta::invert_beta_tail;
use crate::functions::statistical::fisher::beta_tail;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

const MAX_T_DEGREES_OF_FREEDOM: f64 = 10_000_000_000.0;

pub(super) fn student_large_df_probability(x: f64, df: f64, central: bool) -> Option<f64> {
    if df < 1.0e9 || !(1.0e-6..=10.0).contains(&x) {
        return None;
    }

    // Expand the central and two-sided t probabilities around the normal law through 1/df².
    // The bounded range keeps omitted terms below worksheet precision.
    let square = x * x;
    let density = (-0.5 * square).exp() / (2.0 * std::f64::consts::PI).sqrt();
    let leading = (square + 1.0) / 2.0;
    let next = (((3.0 * square - 7.0) * square - 5.0) * square - 3.0) / 48.0;
    let correction = density * (x / df) * (leading + next / df);
    Some(if central {
        gamma_lr(0.5, 0.5 * square) - correction
    } else {
        gamma_ur(0.5, 0.5 * square) + correction
    })
}

/// Density corresponding to the bounded large-degrees-of-freedom t expansion.
pub(super) fn student_large_df_density(x: f64, df: f64) -> Option<f64> {
    if df < 1.0e9 || !(0.0..=10.0).contains(&x.abs()) {
        return None;
    }

    // Differentiate the two-sided tail expansion through 1/df².
    let square = x * x;
    let density = (-0.5 * square).exp() / (2.0 * std::f64::consts::PI).sqrt();
    let leading = ((square - 2.0) * square - 1.0) / 4.0;
    let next = ((((3.0 * square - 28.0) * square + 30.0) * square + 12.0) * square + 3.0) / 96.0;
    Some(density * (1.0 + (leading + next / df) / df))
}

/// Student density near the normal limit, for degrees of freedom at least 10^10.
fn student_extreme_df_density(x: f64, df: f64) -> f64 {
    let square = x * x;
    if !square.is_finite() {
        return f64::NAN;
    }
    // At this scale the density past |x| = 40 is too small to represent.
    if square >= 1600.0 {
        return 0.0;
    }

    // Expand the log-density relative to the normal density through 1/df².
    // Keeping the correction separate avoids cancellation in the log-gamma
    // ratio and preserves the contribution of x even at enormous df.
    let leading = ((square - 2.0) * square - 1.0) / 4.0;
    let next = square * square * (0.25 - square / 6.0);
    let normal_density = (-0.5 * square).exp() / std::f64::consts::TAU.sqrt();
    normal_density * ((leading + next / df) / df).exp()
}

/// Probability outside [-x, x] for x >= 0.
fn student_two_tail(x: f64, df: f64) -> f64 {
    if x == 0.0 {
        return 1.0;
    }
    if x.is_infinite() {
        return 0.0;
    }
    // Excel reaches the beta endpoint when adding x² cannot change the degrees of freedom.
    if df + x * x == df {
        return 1.0;
    }
    if df == 1.0 {
        // Cauchy tail, evaluated at the reciprocal to avoid cancellation.
        return std::f64::consts::FRAC_2_PI * x.recip().atan();
    }
    if df == 2.0 {
        // 1 - x/sqrt(x^2 + 2), with the subtraction rationalized.
        let radius = x.hypot(std::f64::consts::SQRT_2);
        return ((2.0 / radius) / radius) / (1.0 + x / radius);
    }

    if let Some(tail) = student_large_df_probability(x, df, false) {
        return tail;
    }
    let ratio = (x / df.sqrt()).powi(2);
    if x < 1.0 {
        1.0 - beta_tail(0.5, df / 2.0, ratio / (1.0 + ratio))
    } else {
        beta_tail(df / 2.0, 0.5, (1.0 + ratio).recip())
    }
}

/// Nonnegative quantile for a two-tailed probability in (0, 1].
fn student_two_tail_quantile(probability: f64, df: f64) -> f64 {
    if df == 1.0 {
        let half_pi = std::f64::consts::FRAC_PI_2;
        return if probability <= 0.5 {
            (probability * half_pi).tan().recip()
        } else {
            ((1.0 - probability) * half_pi).tan()
        };
    }
    if df == 2.0 {
        return (1.0 - probability) / probability.sqrt() * (2.0 / (2.0 - probability)).sqrt();
    }

    if probability <= 0.5 {
        let shape = df / 2.0;
        // The inverse beta approximation squares the probability before
        // taking its logarithm. Solve the tail directly when that underflows.
        let ratio = if probability * probability < f64::MIN_POSITIVE {
            invert_beta_tail(probability, 1.0, |x| beta_tail(shape, 0.5, x))
        } else {
            inv_beta_reg(shape, 0.5, probability)
        };
        (df * (1.0 - ratio) / ratio).sqrt()
    } else {
        let ratio = inv_beta_reg(0.5, df / 2.0, 1.0 - probability);
        (df * ratio / (1.0 - ratio)).sqrt()
    }
}

fn student_inverse_result(
    probability: f64,
    checked_probability: f64,
    df: f64,
    sign: f64,
    cell: CellReferenceIndex,
) -> CalcResult {
    if checked_probability < f64::MIN_POSITIVE {
        let error = if df == 1.0 { Error::DIV } else { Error::NUM };
        return CalcResult::new_error(error, cell, "Student t tail probability underflows".into());
    }

    let result = sign * student_two_tail_quantile(probability, df);
    if !result.is_finite() {
        return CalcResult::new_error(Error::NUM, cell, "Invalid Student t quantile".into());
    }
    CalcResult::Number(result)
}

fn mean(xs: &[f64]) -> f64 {
    let n = xs.len();
    if n == 0 {
        return 0.0;
    }
    let mut s = 0.0;
    for &x in xs {
        s += x;
    }
    s / (n as f64)
}

pub(crate) fn sample_var(xs: &[f64]) -> f64 {
    let n = xs.len();
    if n < 2 {
        return 0.0;
    }
    let m = mean(xs);
    let mut s = 0.0;
    for &x in xs {
        let d = x - m;
        s += d * d;
    }
    s / ((n - 1) as f64)
}

enum TTestType {
    Paired,
    TwoSampleEqualVar,
    TwoSampleUnequalVar,
}

enum TTestTails {
    OneTailed,
    TwoTailed,
}

impl<'a> Model<'a> {
    // T.DIST(x, deg_freedom, cumulative)
    pub(crate) fn fn_t_dist(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let x = match self.get_localized_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let df = match self.get_localized_argument_number(&args[1], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };

        let cumulative = match self.get_boolean(&args[2], cell) {
            Ok(b) => b,
            Err(e) => return e,
        };

        if df == 0.0 && !cumulative {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "T.DIST density has zero degrees of freedom".into(),
            );
        }
        if !df.is_finite() || df < 1.0 || (cumulative && df > MAX_T_DEGREES_OF_FREEDOM) {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid degrees of freedom in T.DIST".to_string(),
            };
        }

        let dist = match StudentsT::new(0.0, 1.0, df) {
            Ok(d) => d,
            Err(_) => {
                return CalcResult::Error {
                    error: Error::NUM,
                    origin: cell,
                    message: "Invalid parameters for T.DIST".to_string(),
                }
            }
        };

        let result = if cumulative {
            let tail = 0.5 * student_two_tail(x.abs(), df);
            if x <= 0.0 {
                tail
            } else {
                1.0 - tail
            }
        } else if df >= MAX_T_DEGREES_OF_FREEDOM {
            student_extreme_df_density(x, df)
        } else {
            student_large_df_density(x, df).unwrap_or_else(|| dist.pdf(x))
        };

        if !result.is_finite() {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid result for T.DIST".to_string(),
            };
        }

        CalcResult::Number(result)
    }

    // T.DIST.2T(x, deg_freedom)
    pub(crate) fn fn_t_dist_2t(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }

        let x = match self.get_localized_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let df = match self.get_localized_argument_number(&args[1], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };

        if x < 0.0 {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "x must be >= 0 in T.DIST.2T".to_string(),
            };
        }

        if !(1.0..=MAX_T_DEGREES_OF_FREEDOM).contains(&df) {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "deg_freedom must be in [1, 10^10] in T.DIST.2T".to_string(),
            };
        }

        let result = student_two_tail(x, df);

        if !result.is_finite() {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid result for T.DIST.2T".to_string(),
            };
        }

        CalcResult::Number(result)
    }

    // T.DIST.RT(x, deg_freedom)
    pub(crate) fn fn_t_dist_rt(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }

        let x = match self.get_localized_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let df = match self.get_localized_argument_number(&args[1], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };

        if !(1.0..=MAX_T_DEGREES_OF_FREEDOM).contains(&df) {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "deg_freedom must be in [1, 10^10] in T.DIST.RT".to_string(),
            };
        }

        let tail = 0.5 * student_two_tail(x.abs(), df);
        let result = if x < 0.0 { 1.0 - tail } else { tail };

        if !result.is_finite() || result < 0.0 {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid result for T.DIST.RT".to_string(),
            };
        }

        CalcResult::Number(result)
    }

    // T.INV(probability, deg_freedom)
    pub(crate) fn fn_t_inv(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }

        let p = match self.get_localized_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let df = match self.get_localized_argument_number(&args[1], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };

        if !(0.0..1.0).contains(&p) || !(1.0..=MAX_T_DEGREES_OF_FREEDOM).contains(&df) {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid parameters for T.INV".to_string(),
            };
        }

        let probability = 2.0 * p.min(1.0 - p);
        // For one degree of freedom, Excel inverts the Cauchy tail using
        // the scaled angle and checks that angle for underflow.
        let checked_probability = if df == 1.0 {
            probability * std::f64::consts::FRAC_PI_2
        } else {
            probability
        };
        let sign = if p < 0.5 { -1.0 } else { 1.0 };
        student_inverse_result(probability, checked_probability, df, sign, cell)
    }

    // T.INV.2T(probability, deg_freedom)
    pub(crate) fn fn_t_inv_2t(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }

        let p = match self.get_localized_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let df = match self.get_localized_argument_number(&args[1], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };

        if !(0.0..2.0).contains(&p) || !(1.0..=MAX_T_DEGREES_OF_FREEDOM).contains(&df) {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid parameters for T.INV.2T".to_string(),
            };
        }

        // The two-tailed worksheet function checks the probability in one tail.
        let (probability, sign) = if p > 1.0 { (2.0 - p, -1.0) } else { (p, 1.0) };
        student_inverse_result(probability, probability * 0.5, df, sign, cell)
    }

    // T.TEST(array1, array2, tails, type)
    pub(crate) fn fn_t_test(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 4 {
            return CalcResult::new_args_number_error(cell);
        }

        let values1_opts = match self.evaluate_node_in_context(&args[0], cell) {
            CalcResult::Range { left, right } => match self.values_from_range(left, right) {
                Ok(v) => v,
                Err(error) => return error,
            },
            CalcResult::Array(a) => match self.values_from_array(a) {
                Ok(v) => v,
                Err(error) => {
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        format!("Error in first array: {:?}", error),
                    );
                }
            },
            _ => {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "First argument must be a range or array".to_string(),
                );
            }
        };

        let values2_opts = match self.evaluate_node_in_context(&args[1], cell) {
            CalcResult::Range { left, right } => match self.values_from_range(left, right) {
                Ok(v) => v,
                Err(error) => return error,
            },
            CalcResult::Array(a) => match self.values_from_array(a) {
                Ok(v) => v,
                Err(error) => {
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        format!("Error in second array: {:?}", error),
                    );
                }
            },
            _ => {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Second argument must be a range or array".to_string(),
                );
            }
        };

        let tails = match self.get_localized_argument_number(&args[2], cell) {
            Ok(f) => {
                let tf = f.trunc();
                if tf == 1.0 {
                    TTestTails::OneTailed
                } else if tf == 2.0 {
                    TTestTails::TwoTailed
                } else {
                    return CalcResult::new_error(
                        Error::NUM,
                        cell,
                        "tails must be 1 or 2".to_string(),
                    );
                }
            }
            Err(e) => return e,
        };
        let test_type = match self.get_localized_argument_number(&args[3], cell) {
            Ok(f) => {
                let tf = f.trunc();
                match tf {
                    1.0 => TTestType::Paired,
                    2.0 => TTestType::TwoSampleEqualVar,
                    3.0 => TTestType::TwoSampleUnequalVar,
                    _ => {
                        return CalcResult::new_error(
                            Error::NUM,
                            cell,
                            "type must be 1, 2, or 3".to_string(),
                        );
                    }
                }
            }
            Err(e) => return e,
        };

        let (values1, values2): (Vec<f64>, Vec<f64>) = if matches!(test_type, TTestType::Paired) {
            values1_opts
                .into_iter()
                .zip(values2_opts)
                .filter_map(|(o1, o2)| match (o1, o2) {
                    (Some(v1), Some(v2)) => Some((v1, v2)),
                    _ => None, // skip if either is None
                })
                .unzip()
        } else {
            // keep only numeric entries, ignore non-numeric (Option::None)
            let v1: Vec<f64> = values1_opts.into_iter().flatten().collect();
            let v2: Vec<f64> = values2_opts.into_iter().flatten().collect();
            (v1, v2)
        };

        let n1 = values1.len();
        let n2 = values2.len();

        if n1 == 0 || n2 == 0 {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "T.TEST requires non-empty samples".to_string(),
            );
        }

        let (t_stat, df) = match test_type {
            TTestType::Paired => {
                if n1 != n2 {
                    return CalcResult::new_error(
                        Error::NA,
                        cell,
                        "For paired T.TEST, both samples must have the same length".to_string(),
                    );
                }
                if n1 < 2 {
                    return CalcResult::new_error(
                        Error::DIV,
                        cell,
                        "Paired T.TEST requires at least two pairs".to_string(),
                    );
                }

                let mut diffs = Vec::with_capacity(n1);
                for i in 0..n1 {
                    diffs.push(values1[i] - values2[i]);
                }

                let nd = diffs.len();
                let md = mean(&diffs);
                let vd = sample_var(&diffs);
                if vd <= 0.0 {
                    return CalcResult::new_error(
                        Error::DIV,
                        cell,
                        "Zero variance in paired T.TEST".to_string(),
                    );
                }
                let sd = vd.sqrt();
                let t_stat = md / (sd / (nd as f64).sqrt());
                let df = (nd - 1) as f64;
                (t_stat, df)
            }

            // 2: two-sample, equal variance (homoscedastic)
            TTestType::TwoSampleEqualVar => {
                if n1 < 2 || n2 < 2 {
                    return CalcResult::new_error(
                        Error::DIV,
                        cell,
                        "Two-sample T.TEST type 2 requires at least two values in each sample"
                            .to_string(),
                    );
                }

                let m1 = mean(&values1);
                let m2 = mean(&values2);
                let v1 = sample_var(&values1);
                let v2 = sample_var(&values2);

                let df_i = (n1 + n2 - 2) as i32;
                if df_i <= 0 {
                    return CalcResult::new_error(
                        Error::DIV,
                        cell,
                        "Degrees of freedom must be positive in T.TEST type 2".to_string(),
                    );
                }
                let df = df_i as f64;

                let sp2 = (((n1 - 1) as f64) * v1 + ((n2 - 1) as f64) * v2) / df; // pooled variance

                if sp2 <= 0.0 {
                    return CalcResult::new_error(
                        Error::DIV,
                        cell,
                        "Zero pooled variance in T.TEST type 2".to_string(),
                    );
                }

                let denom = (sp2 * (1.0 / (n1 as f64) + 1.0 / (n2 as f64))).sqrt();
                if denom == 0.0 {
                    return CalcResult::new_error(
                        Error::DIV,
                        cell,
                        "Zero denominator in T.TEST type 2".to_string(),
                    );
                }

                let t_stat = (m1 - m2) / denom;
                (t_stat, df)
            }

            // two-sample, unequal variance (Welch)
            TTestType::TwoSampleUnequalVar => {
                if n1 < 2 || n2 < 2 {
                    return CalcResult::new_error(
                        Error::DIV,
                        cell,
                        "Two-sample T.TEST type 3 requires at least two values in each sample"
                            .to_string(),
                    );
                }

                let m1 = mean(&values1);
                let m2 = mean(&values2);
                let v1 = sample_var(&values1);
                let v2 = sample_var(&values2);

                let s1n = v1 / (n1 as f64);
                let s2n = v2 / (n2 as f64);
                let denom = (s1n + s2n).sqrt();
                if denom == 0.0 {
                    return CalcResult::new_error(
                        Error::DIV,
                        cell,
                        "Zero denominator in T.TEST type 3".to_string(),
                    );
                }

                let t_stat = (m1 - m2) / denom;

                let num_df = (s1n + s2n).powi(2);
                let den_df = (s1n * s1n) / ((n1 - 1) as f64) + (s2n * s2n) / ((n2 - 1) as f64);
                if den_df == 0.0 {
                    return CalcResult::new_error(
                        Error::DIV,
                        cell,
                        "Invalid degrees of freedom in T.TEST type 3".to_string(),
                    );
                }
                let df = num_df / den_df;
                (t_stat, df)
            }
        };

        if df <= 0.0 {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "Degrees of freedom must be positive in T.TEST".to_string(),
            );
        }

        if !df.is_finite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid degrees of freedom in T.TEST".to_string(),
            );
        }
        let tail = student_two_tail(t_stat.abs(), df);
        let p = match tails {
            TTestTails::OneTailed => 0.5 * tail,
            TTestTails::TwoTailed => tail,
        };
        if !p.is_finite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid result for T.TEST".to_string(),
            );
        }

        CalcResult::Number(p)
    }

    // TDIST(x, deg_freedom, tails) — x≥0; tails=1→T.DIST.RT, tails=2→T.DIST.2T
    pub(crate) fn fn_tdist_compat(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }
        let x = match self.get_localized_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        if x < 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "TDIST: x must be >= 0".to_string());
        }
        let tails = match self.get_localized_argument_number(&args[2], cell) {
            Ok(f) => f.trunc() as i64,
            Err(e) => return e,
        };
        match tails {
            1 => self.fn_t_dist_rt(&args[0..2], cell),
            2 => self.fn_t_dist_2t(&args[0..2], cell),
            _ => CalcResult::new_error(Error::NUM, cell, "TDIST: tails must be 1 or 2".to_string()),
        }
    }
}
