use std::fmt;

use crate::{
    calc_result::CalcResult,
    constants::{LAST_COLUMN, LAST_ROW},
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    formatter::format::parse_conversion_number_text,
    functions::util::excel_sin_cos,
    locale::Locale,
    model::Model,
    number_format::to_precision,
};

use super::super::lookup_and_reference::array_node_to_calc_result;

/// This implements all functions with complex arguments in the standard
/// NOTE: If performance is ever needed we should have a new entry in CalcResult,
/// So this functions will return CalcResult::Complex(x,y, Suffix)
/// and not having to parse it over and over again.

#[derive(PartialEq, Debug)]
enum Suffix {
    I,
    J,
}

impl fmt::Display for Suffix {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Suffix::I => write!(f, "i"),
            Suffix::J => write!(f, "j"),
        }
    }
}

type ComplexOperands = ((f64, f64), (f64, f64), Suffix);

struct Complex {
    x: f64,
    y: f64,
    suffix: Suffix,
}

impl Complex {
    fn into_result(self, cell: CellReferenceIndex) -> CalcResult {
        if !self.x.is_finite() || !self.y.is_finite() {
            return CalcResult::new_error(Error::NUM, cell, "Invalid operation".into());
        }
        CalcResult::String(self.to_string())
    }
}

impl fmt::Display for Complex {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let x = to_precision(self.x, 15);
        let y = to_precision(self.y, 15);
        let suffix = &self.suffix;
        let y_str = if y == 1.0 {
            String::new()
        } else if y == -1.0 {
            "-".to_string()
        } else {
            format_complex_component(y)
        };
        let x_str = format_complex_component(x);
        if y == 0.0 && x == 0.0 {
            write!(f, "0")
        } else if y == 0.0 {
            write!(f, "{x_str}")
        } else if x == 0.0 {
            write!(f, "{y_str}{suffix}")
        } else if y > 0.0 {
            write!(f, "{x_str}+{y_str}{suffix}")
        } else {
            write!(f, "{x_str}{y_str}{suffix}")
        }
    }
}

fn format_complex_component(value: f64) -> String {
    let fixed = value.to_string();
    if fixed.trim_start_matches('-').len() <= 21 {
        return fixed;
    }

    let scientific = format!("{value:E}");
    if scientific.contains("E-") {
        scientific
    } else {
        scientific.replacen('E', "E+", 1)
    }
}

fn magnitude_from_squares(x: f64, y: f64) -> f64 {
    let square = |component: f64| {
        let squared = component * component;
        if squared.is_subnormal() {
            0.0
        } else {
            squared
        }
    };
    (square(x) + square(y)).sqrt()
}

fn logarithm_magnitude(x: f64, y: f64) -> f64 {
    if x == 0.0 || y == 0.0 {
        x.abs().max(y.abs())
    } else {
        magnitude_from_squares(x, y)
    }
}

fn parse_complex_number_with_suffix(
    text: &str,
    locale: &Locale,
) -> Result<(f64, f64, Option<Suffix>), String> {
    let s = text.trim_matches(' ');
    let error = || format!("Not a complex number: {text}");
    let number = |component| parse_conversion_number_text(component, locale).ok_or_else(error);
    let (body, suffix) = if let Some(body) = s.strip_suffix('i') {
        (body, Suffix::I)
    } else if let Some(body) = s.strip_suffix('j') {
        (body, Suffix::J)
    } else {
        return Ok((number(s)?, 0.0, None));
    };

    // With a suffix, the first sign outside an exponent separates the
    // real part from the imaginary part. A leading sign belongs to a coefficient.
    let bytes = body.as_bytes();
    let split = bytes.iter().enumerate().skip(1).find_map(|(index, byte)| {
        (matches!(byte, b'+' | b'-') && !matches!(bytes[index - 1], b'e' | b'E')).then_some(index)
    });
    let (real, imaginary) = if let Some(index) = split {
        let sign = if bytes[index] == b'-' { -1.0 } else { 1.0 };
        let coefficient = &body[index + 1..];
        let magnitude = if coefficient.is_empty() {
            1.0
        } else {
            number(coefficient)?
        };
        (number(&body[..index])?, sign * magnitude)
    } else {
        let imaginary = match body {
            "" | "+" => 1.0,
            "-" => -1.0,
            coefficient => number(coefficient)?,
        };
        (0.0, imaginary)
    };

    // A written '-0i' represents the same axis as '+0i'.
    let imaginary = if imaginary == 0.0 { 0.0 } else { imaginary };
    Ok((real, imaginary, Some(suffix)))
}

impl<'a> Model<'a> {
    fn cast_complex_number(
        &mut self,
        value: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<(f64, f64, Suffix), CalcResult> {
        self.cast_complex_number_with_suffix(value, cell)
            .map(|(x, y, suffix)| (x, y, suffix.unwrap_or(Suffix::I)))
    }

    fn cast_complex_number_with_suffix(
        &mut self,
        value: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<(f64, f64, Option<Suffix>), CalcResult> {
        match value {
            CalcResult::EmptyCell | CalcResult::EmptyArg => return Ok((0.0, 0.0, None)),
            CalcResult::Boolean(_) => {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Expected a complex number".into(),
                ));
            }
            _ => {}
        }
        let text = self.cast_to_string(value, cell)?;
        parse_complex_number_with_suffix(&text, self.locale)
            .map_err(|message| CalcResult::new_error(Error::NUM, cell, message))
    }

    fn cast_complex_operands(
        &mut self,
        values: &[CalcResult],
        cell: CellReferenceIndex,
    ) -> Result<ComplexOperands, CalcResult> {
        let (x1, y1, left) = self.cast_complex_number_with_suffix(values[0].clone(), cell)?;
        let (x2, y2, right) = self.cast_complex_number_with_suffix(values[1].clone(), cell)?;
        if left
            .as_ref()
            .zip(right.as_ref())
            .is_some_and(|(l, r)| l != r)
        {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Different suffixes".into(),
            ));
        }
        Ok(((x1, y1), (x2, y2), left.or(right).unwrap_or(Suffix::I)))
    }

    // COMPLEX(real_num, i_num, [suffix])
    pub(crate) fn fn_complex(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let mut cast_component = |value: &CalcResult| {
                if matches!(value, CalcResult::Boolean(_)) {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Expecting number".into(),
                    ));
                }
                model.cast_to_conversion_number(value, cell)
            };
            let x = match cast_component(&values[0]) {
                Ok(s) => s,
                Err(s) => return s,
            };
            let y = match cast_component(&values[1]) {
                Ok(s) => s,
                Err(s) => return s,
            };
            let suffix = if args.len() == 3 {
                match model.cast_to_string(values[2].clone(), cell) {
                    Ok(s) => {
                        if s == "i" || s.is_empty() {
                            Suffix::I
                        } else if s == "j" {
                            Suffix::J
                        } else {
                            return CalcResult::new_error(
                                Error::VALUE,
                                cell,
                                "Invalid suffix".to_string(),
                            );
                        }
                    }
                    Err(s) => return s,
                }
            } else {
                Suffix::I
            };

            let complex = Complex { x, y, suffix };
            complex.into_result(cell)
        })
    }

    pub(crate) fn fn_imabs(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, _) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };
            CalcResult::Number(x.hypot(y))
        })
    }

    pub(crate) fn fn_imaginary(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (_, y, _) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };
            CalcResult::Number(y)
        })
    }
    pub(crate) fn fn_imargument(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, _) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };
            if x == 0.0 && y == 0.0 {
                return CalcResult::new_error(Error::DIV, cell, "Division by zero".to_string());
            }
            let angle = f64::atan2(y, x);
            CalcResult::Number(angle)
        })
    }
    pub(crate) fn fn_imconjugate(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };
            let complex = Complex { x, y: -y, suffix };
            complex.into_result(cell)
        })
    }
    pub(crate) fn fn_imcos(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            let complex = Complex {
                x: x.cos() * y.cosh(),
                y: -x.sin() * y.sinh(),
                suffix,
            };
            complex.into_result(cell)
        })
    }
    pub(crate) fn fn_imcosh(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            let complex = Complex {
                x: x.cosh() * y.cos(),
                y: x.sinh() * y.sin(),
                suffix,
            };
            complex.into_result(cell)
        })
    }
    pub(crate) fn fn_imcot(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            if x == 0.0 && y != 0.0 {
                let complex = Complex {
                    x: 0.0,
                    y: -1.0 / y.tanh(),
                    suffix,
                };
                return complex.into_result(cell);
            } else if y == 0.0 {
                let complex = Complex {
                    x: 1.0 / x.tan(),
                    y: 0.0,
                    suffix,
                };
                return complex.into_result(cell);
            }

            let x_cot = 1.0 / x.tan();
            let y_coth = 1.0 / y.tanh();

            let t = x_cot * x_cot + y_coth * y_coth;
            let x = (x_cot * y_coth * y_coth - x_cot) / t;
            let y = (-x_cot * x_cot * y_coth - y_coth) / t;

            let complex = Complex { x, y, suffix };
            complex.into_result(cell)
        })
    }

    pub(crate) fn fn_imcsc(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };
            let x_cos = x.cos();
            let x_sin = x.sin();

            let y_cosh = y.cosh();
            let y_sinh = y.sinh();

            let t = x_sin * x_sin * y_cosh * y_cosh + x_cos * x_cos * y_sinh * y_sinh;

            let complex = Complex {
                x: x_sin * y_cosh / t,
                y: -x_cos * y_sinh / t,
                suffix,
            };
            complex.into_result(cell)
        })
    }

    pub(crate) fn fn_imcsch(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };
            let x_cosh = x.cosh();
            let x_sinh = x.sinh();

            let y_cos = y.cos();
            let y_sin = y.sin();

            let t = x_sinh * x_sinh * y_cos * y_cos + x_cosh * x_cosh * y_sin * y_sin;

            let complex = Complex {
                x: x_sinh * y_cos / t,
                y: -x_cosh * y_sin / t,
                suffix,
            };
            complex.into_result(cell)
        })
    }

    pub(crate) fn fn_imdiv(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let ((x1, y1), (x2, y2), suffix) = match model.cast_complex_operands(values, cell) {
                Ok(operands) => operands,
                Err(error) => return error,
            };
            if x2 == 0.0 && y2 == 0.0 {
                return CalcResult::new_error(Error::NUM, cell, "Division by zero".into());
            }

            // Use a ratio whose magnitude is at most one so the denominator
            // does not square away extremely large or small components.
            let (x, y) = if x2.abs() >= y2.abs() {
                let ratio = y2 / x2;
                let denominator = x2 + y2 * ratio;
                (
                    (x1 + y1 * ratio) / denominator,
                    (y1 - x1 * ratio) / denominator,
                )
            } else {
                let ratio = x2 / y2;
                let denominator = y2 + x2 * ratio;
                (
                    (x1 * ratio + y1) / denominator,
                    (y1 * ratio - x1) / denominator,
                )
            };
            Complex { x, y, suffix }.into_result(cell)
        })
    }

    pub(crate) fn fn_imexp(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            let complex = Complex {
                x: x.exp() * y.cos(),
                y: x.exp() * y.sin(),
                suffix,
            };
            complex.into_result(cell)
        })
    }
    pub(crate) fn fn_imln(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            let r = logarithm_magnitude(x, y);
            let a = f64::atan2(y, x);

            let complex = Complex {
                x: r.ln(),
                y: a,
                suffix,
            };
            complex.into_result(cell)
        })
    }
    pub(crate) fn fn_imlog10(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            let r = logarithm_magnitude(x, y);
            let a = f64::atan2(y, x);

            let complex = Complex {
                x: r.log10(),
                y: a * f64::log10(f64::exp(1.0)),
                suffix,
            };
            complex.into_result(cell)
        })
    }
    pub(crate) fn fn_imlog2(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            let r = logarithm_magnitude(x, y);
            let a = f64::atan2(y, x);

            let complex = Complex {
                x: r.log2(),
                y: a * f64::log2(f64::exp(1.0)),
                suffix,
            };
            complex.into_result(cell)
        })
    }

    // IMPOWER(imnumber, power)
    // If $(r, \theta)$ is the polar representation the formula is:
    //  $$ x = r^n*\cos(n\dot\theta), y = r^n*\csin(n\dot\theta) $
    pub(crate) fn fn_impower(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            let n = match model.cast_to_number_no_bools(values[1].clone(), cell) {
                Ok(f) => f,
                Err(s) => return s,
            };

            // if n == n.trunc() && n < 10.0 {
            //     // for small powers we compute manually
            //     let (mut x0, mut y0) = (x, y);
            //     for _ in 1..(n.trunc() as i32) {
            //         (x0, y0) = (x0 * x - y0 * y, x0 * y + y0 * x);
            //     }
            //     let complex = Complex {
            //         x: x0,
            //         y: y0,
            //         suffix,
            //     };
            //     return complex.into_result(cell);
            // };

            let r = if x == 0.0 || (x > 0.0 && y == 0.0) {
                x.abs().max(y.abs())
            } else {
                magnitude_from_squares(x, y)
            };
            if !r.is_finite() || (r == 0.0 && n <= 0.0) {
                return CalcResult::new_error(Error::NUM, cell, "Invalid operation".into());
            }

            let magnitude = r.powf(n);
            let (sine, cosine) = excel_sin_cos(f64::atan2(y, x) * n);
            let x = magnitude * cosine;
            let y = magnitude * sine;

            let complex = Complex { x, y, suffix };
            complex.into_result(cell)
        })
    }

    pub(crate) fn fn_improduct(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.complex_aggregate(args, cell, true)
    }
    pub(crate) fn fn_imreal(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, _, _) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };
            CalcResult::Number(x)
        })
    }
    pub(crate) fn fn_imsec(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };
            let x_cos = x.cos();
            let x_sin = x.sin();

            let y_cosh = y.cosh();
            let y_sinh = y.sinh();

            let t = x_cos * x_cos * y_cosh * y_cosh + x_sin * x_sin * y_sinh * y_sinh;

            let complex = Complex {
                x: x_cos * y_cosh / t,
                y: x_sin * y_sinh / t,
                suffix,
            };
            complex.into_result(cell)
        })
    }
    pub(crate) fn fn_imsech(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };
            let x_cosh = x.cosh();
            let x_sinh = x.sinh();

            let y_cos = y.cos();
            let y_sin = y.sin();

            let t = x_cosh * x_cosh * y_cos * y_cos + x_sinh * x_sinh * y_sin * y_sin;

            let complex = Complex {
                x: x_cosh * y_cos / t,
                y: -x_sinh * y_sin / t,
                suffix,
            };
            complex.into_result(cell)
        })
    }
    pub(crate) fn fn_imsin(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            let complex = Complex {
                x: x.sin() * y.cosh(),
                y: x.cos() * y.sinh(),
                suffix,
            };
            complex.into_result(cell)
        })
    }
    pub(crate) fn fn_imsinh(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            let complex = Complex {
                x: x.sinh() * y.cos(),
                y: x.cosh() * y.sin(),
                suffix,
            };
            complex.into_result(cell)
        })
    }
    pub(crate) fn fn_imsqrt(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            let r = magnitude_from_squares(x, y).sqrt();
            let (sine, cosine) = excel_sin_cos(f64::atan2(y, x) / 2.0);

            let complex = Complex {
                x: r * cosine,
                y: r * sine,
                suffix,
            };
            complex.into_result(cell)
        })
    }
    pub(crate) fn fn_imsub(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let ((x1, y1), (x2, y2), suffix) = match model.cast_complex_operands(values, cell) {
                Ok(operands) => operands,
                Err(error) => return error,
            };
            let complex = Complex {
                x: x1 - x2,
                y: y1 - y2,
                suffix,
            };
            complex.into_result(cell)
        })
    }

    pub(crate) fn fn_imsum(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.complex_aggregate(args, cell, false)
    }

    fn complex_aggregate(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        product: bool,
    ) -> CalcResult {
        if !(1..=255).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let (mut x, mut y) = (f64::from(product), 0.0);
        let mut suffix = None;
        let locale = self.locale;
        let mut accumulate = |value| -> Result<(), CalcResult> {
            let (next_x, next_y, next_suffix) = match value {
                CalcResult::Number(value) => (value, 0.0, None),
                CalcResult::String(value) => parse_complex_number_with_suffix(&value, locale)
                    .map_err(|message| CalcResult::new_error(Error::NUM, cell, message))?,
                CalcResult::EmptyCell | CalcResult::EmptyArg => (0.0, 0.0, None),
                error @ CalcResult::Error { .. } => return Err(error),
                _ => {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Expected a complex number".into(),
                    ));
                }
            };
            if let Some(next_suffix) = next_suffix {
                if suffix.as_ref().is_some_and(|suffix| *suffix != next_suffix) {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Different suffixes".into(),
                    ));
                }
                suffix = Some(next_suffix);
            }
            (x, y) = if product {
                (x * next_x - y * next_y, x * next_y + y * next_x)
            } else {
                (x + next_x, y + next_y)
            };
            Ok(())
        };
        for arg in args {
            let result = match self.evaluate_node_with_reference(arg, cell) {
                CalcResult::Array(array) => array
                    .iter()
                    .flatten()
                    .try_for_each(|node| accumulate(array_node_to_calc_result(node, cell))),
                CalcResult::Range { left, right } => {
                    if left.sheet != right.sheet {
                        return CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "Ranges are in different sheets".into(),
                        );
                    }
                    let (mut last_row, mut last_column) = (right.row, right.column);
                    let whole_columns = left.row == 1 && right.row == LAST_ROW;
                    let whole_rows = left.column == 1 && right.column == LAST_COLUMN;
                    if whole_columns || whole_rows {
                        let Ok(sheet) = self.workbook.worksheet(left.sheet) else {
                            return CalcResult::new_error(Error::REF, cell, "Invalid sheet".into());
                        };
                        let dimension = sheet.dimension();
                        if whole_columns {
                            last_row = dimension.max_row;
                        }
                        if whole_rows {
                            last_column = dimension.max_column;
                        }
                    }
                    for row in left.row..=last_row {
                        for column in left.column..=last_column {
                            let value = self.evaluate_cell(CellReferenceIndex {
                                sheet: left.sheet,
                                row,
                                column,
                            });
                            if let Err(error) = accumulate(value) {
                                return error;
                            }
                        }
                    }
                    // Blank cells beyond the used dimension still contribute zero.
                    if last_row < right.row || last_column < right.column {
                        accumulate(CalcResult::EmptyCell)
                    } else {
                        Ok(())
                    }
                }
                value => accumulate(value),
            };
            if let Err(error) = result {
                return error;
            }
        }
        Complex {
            x,
            y,
            suffix: suffix.unwrap_or(Suffix::I),
        }
        .into_result(cell)
    }

    pub(crate) fn fn_imtan(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let (x, y, suffix) = match model.cast_complex_number(values[0].clone(), cell) {
                Ok(s) => s,
                Err(error) => return error,
            };

            let x_tan = x.tan();
            let y_tanh = y.tanh();

            let t = 1.0 + x_tan * x_tan * y_tanh * y_tanh;

            let complex = Complex {
                x: (x_tan - x_tan * y_tanh * y_tanh) / t,
                y: (y_tanh + x_tan * x_tan * y_tanh) / t,
                suffix,
            };
            complex.into_result(cell)
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::functions::engineering::complex::Suffix;

    use super::parse_complex_number_with_suffix;

    fn parse(text: &str) -> Result<(f64, f64, Suffix), String> {
        let locale = crate::locale::get_locale("en").unwrap();
        parse_complex_number_with_suffix(text, locale)
            .map(|(x, y, suffix)| (x, y, suffix.unwrap_or(Suffix::I)))
    }

    #[test]
    fn test_parse_complex() {
        assert_eq!(parse("1+2i"), Ok((1.0, 2.0, Suffix::I)));
        assert_eq!(parse("2i"), Ok((0.0, 2.0, Suffix::I)));
        assert_eq!(parse("7.5"), Ok((7.5, 0.0, Suffix::I)));
        assert_eq!(parse("-7.5"), Ok((-7.5, 0.0, Suffix::I)));
        assert_eq!(parse("7-5i"), Ok((7.0, -5.0, Suffix::I)));
        assert_eq!(parse("i"), Ok((0.0, 1.0, Suffix::I)));
        assert_eq!(parse("7+i"), Ok((7.0, 1.0, Suffix::I)));
        assert_eq!(parse("7-i"), Ok((7.0, -1.0, Suffix::I)));
        assert_eq!(parse("-i"), Ok((0.0, -1.0, Suffix::I)));
        assert_eq!(parse("0"), Ok((0.0, 0.0, Suffix::I)));
    }
}
