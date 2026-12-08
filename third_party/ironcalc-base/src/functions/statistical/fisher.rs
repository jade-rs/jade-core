use statrs::distribution::{Continuous, ContinuousCDF, FisherSnedecor};
use statrs::function::beta::checked_beta_reg;

use crate::expressions::types::CellReferenceIndex;
use crate::functions::statistical::t_dist::{
    sample_var, student_large_df_density, student_large_df_probability,
};
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

const MAX_F_DEGREES_OF_FREEDOM: f64 = 10_000_000_000.0;

// Evaluate a small beta tail without losing precision in the difference
// of log-gammas used by statrs. For integral a, the normalization reduces
// to a finite product, and the integrated binomial series converges rapidly.
pub(super) fn beta_tail(a: f64, b: f64, x: f64) -> f64 {
    if (1.0..=64.0).contains(&a) && a.fract() == 0.0 && (0.0..=0.01).contains(&x) && b * x <= 0.5 {
        let mut scale = b * x;
        for i in 1..a as u32 {
            let i = f64::from(i);
            scale *= x * ((b + i) / i);
        }

        let mut term = 1.0;
        let mut sum = 1.0 / a;
        for n in 1..=64 {
            let n = f64::from(n);
            term *= x * ((n - b) / n);
            let next = sum + term / (a + n);
            if next == sum {
                break;
            }
            sum = next;
        }
        scale * sum
    } else {
        checked_beta_reg(a, b, x).unwrap_or(f64::NAN)
    }
}

fn f_two_df_log_tail(x: f64, df2: f64) -> f64 {
    let scale = df2 / 2.0;
    let ratio = x / scale;
    if ratio <= f64::EPSILON {
        -x
    } else if ratio.is_infinite() && x.is_finite() {
        -scale * (x.ln() - scale.ln())
    } else {
        -scale * ratio.ln_1p()
    }
}

fn f_two_denominator_density(x: f64, df1: f64) -> f64 {
    // The beta density has second shape 1, so its normalization reduces to the first shape.
    let shape = df1 / 2.0;
    let weighted_x = shape * x;
    let log_ratio = if weighted_x < 1.0 {
        weighted_x.ln() - weighted_x.ln_1p()
    } else {
        -weighted_x.recip().ln_1p()
    };
    // Excel evaluates the scaled beta term before dividing by x. If the
    // term rounds to zero, the division cannot recover a nonzero density.
    let log_kernel = shape * log_ratio + shape.ln() - weighted_x.ln_1p();
    if log_kernel.exp() == 0.0 {
        return 0.0;
    }
    let log_scale = (x + shape.recip()).ln();
    let density = ((shape - 1.0) * log_ratio - 2.0 * log_scale).exp();
    if density.is_subnormal() {
        0.0
    } else {
        density
    }
}

fn f_large_df_probability(x: f64, df1: f64, df2: f64, central: bool) -> Option<f64> {
    if df1 == 1.0 {
        // The square of a Student t variable has an F(1, df2) law.
        student_large_df_probability(x.sqrt(), df2, central)
    } else {
        None
    }
}

fn f_right_tail(x: f64, df1: f64, df2: f64) -> f64 {
    if df1 == 2.0 {
        return f_two_df_log_tail(x, df2).exp();
    }
    if let Some(tail) = f_large_df_probability(x, df1, df2, false) {
        return tail;
    }
    let scale = df2 / df1;
    beta_tail(df2 / 2.0, df1 / 2.0, scale / (x + scale))
}

fn f_quantile(probability: f64, df1: f64, df2: f64, right_tail: bool) -> f64 {
    let (probability, right_tail) = if probability > 0.5 {
        (1.0 - probability, !right_tail)
    } else {
        (probability, right_tail)
    };
    if probability == 0.0 {
        return if right_tail { f64::INFINITY } else { 0.0 };
    }
    let (a, b) = if right_tail {
        (df2 / 2.0, df1 / 2.0)
    } else {
        (df1 / 2.0, df2 / 2.0)
    };

    // Search the smaller beta tail. Ordering the positive floats by their
    // bits retains resolution even when the target ratio is very near zero.
    let mut low = 0_u64;
    let mut high = 1.0_f64.to_bits();
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if beta_tail(a, b, f64::from_bits(middle)) >= probability {
            high = middle;
        } else {
            low = middle;
        }
    }
    let ratio = f64::from_bits(high);
    if right_tail {
        (df2 / df1) * (1.0 - ratio) / ratio
    } else {
        (df2 / df1) * ratio / (1.0 - ratio)
    }
}

impl<'a> Model<'a> {
    pub(crate) fn fn_fisher(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.fisher_arguments(args, cell, false)
    }

    pub(crate) fn fn_fisher_inv(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.fisher_arguments(args, cell, true)
    }

    fn fisher_arguments(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        inverse: bool,
    ) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_values(&args[0], cell, |model, value| {
            let number = match model.cast_to_localized_argument_number(&value, cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            if !number.is_finite() || (!inverse && (number <= -1.0 || number >= 1.0)) {
                return CalcResult::new_error(Error::NUM, cell, "Invalid Fisher parameter".into());
            }
            let result = if inverse {
                // Match Excel's rounding near zero and its limit for large inputs.
                let exponential = (2.0 * number).exp();
                if exponential.is_infinite() {
                    1.0
                } else {
                    (exponential - 1.0) / (exponential + 1.0)
                }
            } else {
                // Retain the existing arithmetic/rounding for the transform.
                0.5 * ((1.0 + number) / (1.0 - number)).ln()
            };
            if result.is_finite() {
                CalcResult::Number(result)
            } else {
                CalcResult::new_error(Error::NUM, cell, "Invalid Fisher result".into())
            }
        })
    }

    // F.DIST(x, deg_freedom1, deg_freedom2, cumulative)
    pub(crate) fn fn_f_dist(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 4 {
            return CalcResult::new_args_number_error(cell);
        }

        let x = match self.get_formatted_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let df1 = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };
        let df2 = match self.get_formatted_argument_number(&args[2], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };

        let cumulative = match self.get_boolean(&args[3], cell) {
            Ok(b) => b,
            Err(e) => return e,
        };

        // Excel domain checks
        if x < 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "x must be >= 0 in F.DIST".to_string());
        }
        if !(1.0..=MAX_F_DEGREES_OF_FREEDOM).contains(&df1)
            || !(1.0..=MAX_F_DEGREES_OF_FREEDOM).contains(&df2)
        {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "degrees of freedom must be in [1, 10^10] in F.DIST".to_string(),
            );
        }
        if (df1 * x).is_infinite() {
            return CalcResult::new_error(
                if cumulative { Error::DIV } else { Error::NUM },
                cell,
                "Weighted F value exceeds the numeric range".into(),
            );
        }

        let dist = match FisherSnedecor::new(df1, df2) {
            Ok(d) => d,
            Err(_) => {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid parameters for F distribution".to_string(),
                )
            }
        };

        let result = if cumulative {
            if df1 == 2.0 {
                -f_two_df_log_tail(x, df2).exp_m1()
            } else if let Some(cdf) = f_large_df_probability(x, df1, df2, true) {
                cdf
            } else {
                dist.cdf(x)
            }
        } else if x == 0.0 {
            match df1 {
                1.0 => f64::INFINITY,
                2.0 => 1.0,
                _ => 0.0,
            }
        } else if df2 == 2.0 {
            f_two_denominator_density(x, df1)
        } else if df1 == 2.0 && df2 >= 1.0e9 {
            let ratio = x / (df2 / 2.0);
            (f_two_df_log_tail(x, df2) - ratio.ln_1p()).exp()
        } else if df1 == 1.0 {
            let root = x.sqrt();
            student_large_df_density(root, df2)
                .map_or_else(|| dist.pdf(x), |density| density / root)
        } else {
            dist.pdf(x)
        };

        if result.is_nan() || result.is_infinite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid result for F.DIST".to_string(),
            );
        }

        CalcResult::Number(result)
    }

    pub(crate) fn fn_f_dist_rt(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        // F.DIST.RT(x, deg_freedom1, deg_freedom2)
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let x = match self.get_formatted_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let df1 = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };
        let df2 = match self.get_formatted_argument_number(&args[2], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };

        if x < 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "x must be >= 0 in F.DIST.RT".to_string(),
            );
        }
        if !(1.0..=MAX_F_DEGREES_OF_FREEDOM).contains(&df1)
            || !(1.0..=MAX_F_DEGREES_OF_FREEDOM).contains(&df2)
        {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "degrees of freedom must be in [1, 10^10] in F.DIST.RT".to_string(),
            );
        }

        let weighted_x = df1 * x;
        if weighted_x.is_infinite() {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "Weighted F value exceeds the numeric range".into(),
            );
        }
        // Excel flushes the beta argument before it evaluates the right tail.
        if (df2 / (weighted_x + df2)).is_subnormal() {
            return CalcResult::Number(0.0);
        }
        let result = f_right_tail(x, df1, df2);

        if result.is_nan() || result.is_infinite() || result < 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid result for F.DIST.RT".to_string(),
            );
        }

        CalcResult::Number(result)
    }

    // F.INV(probability, deg_freedom1, deg_freedom2)
    pub(crate) fn fn_f_inv(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let p = match self.get_formatted_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        let df1 = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };
        let df2 = match self.get_formatted_argument_number(&args[2], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };

        // probability < 0 or > 1 → #NUM!
        if !(0.0..=1.0).contains(&p) {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "probability must be in [0,1] in F.INV".to_string(),
            );
        }
        if !(1.0..=MAX_F_DEGREES_OF_FREEDOM).contains(&df1)
            || !(1.0..=MAX_F_DEGREES_OF_FREEDOM).contains(&df2)
        {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "degrees of freedom must be in [1, 10^10] in F.INV".to_string(),
            );
        }

        let x = f_quantile(p, df1, df2, false);
        if x.is_nan() || x.is_infinite() || x < 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "Invalid result for F.INV".to_string());
        }

        CalcResult::Number(x)
    }

    // F.INV.RT(probability, deg_freedom1, deg_freedom2)
    pub(crate) fn fn_f_inv_rt(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let p = match self.get_formatted_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        let df1 = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };
        let df2 = match self.get_formatted_argument_number(&args[2], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };

        if p <= 0.0 || !(0.0..=1.0).contains(&p) {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "probability must be in (0,1] in F.INV.RT".to_string(),
            );
        }
        if !(1.0..=MAX_F_DEGREES_OF_FREEDOM).contains(&df1)
            || !(1.0..=MAX_F_DEGREES_OF_FREEDOM).contains(&df2)
        {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "degrees of freedom must be in [1, 10^10] in F.INV.RT".to_string(),
            );
        }

        let x = f_quantile(p, df1, df2, true);
        if x.is_nan() || x.is_infinite() || x < 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid result for F.INV.RT".to_string(),
            );
        }

        CalcResult::Number(x)
    }

    // F.TEST(array1, array2)
    pub(crate) fn fn_f_test(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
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

        // Get second sample as Vec<Option<f64>>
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

        let values1: Vec<f64> = values1_opts.into_iter().flatten().collect();
        let values2: Vec<f64> = values2_opts.into_iter().flatten().collect();

        let n1 = values1.len();
        let n2 = values2.len();

        // If fewer than 2 numeric values in either sample -> #DIV/0!
        if n1 < 2 || n2 < 2 {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "F.TEST requires at least two numeric values in each sample".to_string(),
            );
        }

        let v1 = sample_var(&values1);
        let v2 = sample_var(&values2);

        if v1 <= 0.0 || v2 <= 0.0 {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "Variance of one sample is zero in F.TEST".to_string(),
            );
        }

        // F ratio: larger variance / smaller variance
        let mut f = v1 / v2;
        let mut df1 = (n1 - 1) as f64;
        let mut df2 = (n2 - 1) as f64;

        if f < 1.0 {
            f = 1.0 / f;
            std::mem::swap(&mut df1, &mut df2);
        }

        let tail = f_right_tail(f, df1, df2);
        // F.TEST is two-tailed: p = 2 * tail (with F >= 1)
        let mut p = 2.0 * tail;

        // Clamp tiny FP noise
        if p < 0.0 && p > -1e-15 {
            p = 0.0;
        }
        if p > 1.0 && p < 1.0 + 1e-15 {
            p = 1.0;
        }

        CalcResult::Number(p)
    }
}
