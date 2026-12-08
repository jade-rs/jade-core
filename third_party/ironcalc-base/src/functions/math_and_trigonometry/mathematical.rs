use crate::constants::EXCEL_PRECISION;
use crate::expressions::parser::ArrayNode;
use crate::expressions::types::CellReferenceIndex;
use crate::functions::util::{excel_sin_cos, EXCEL_TRIG_ANGLE_LIMIT};
use crate::number_format::{round_decimal, to_excel_precision, DecimalRounding};
use crate::single_number_fn;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};
use std::f64::consts::{FRAC_PI_2, PI};

fn circular_trig(angle: f64, operation: fn((f64, f64)) -> f64) -> Result<f64, Error> {
    if angle.abs() >= EXCEL_TRIG_ANGLE_LIMIT {
        return Err(Error::NUM);
    }
    Ok(operation(excel_sin_cos(angle)))
}

fn flush_trig_underflow(value: f64) -> f64 {
    if value.is_subnormal() {
        0.0
    } else {
        value
    }
}

fn hyperbolic_exponential(value: f64, operation: fn(f64) -> f64) -> Result<f64, Error> {
    // Excel's SINH and COSH stop at the overflow boundary of EXP(abs(value)).
    if value.abs() > f64::MAX.ln() {
        return Err(Error::NUM);
    }
    Ok(flush_trig_underflow(operation(value)))
}

fn inverse_sine(value: f64) -> f64 {
    // Excel rounds the negative branch through the complement before evaluating ASIN.
    let value = if (-1.0..-0.5).contains(&value) {
        1.0 - (1.0 - value)
    } else {
        value
    };
    libm::asin(value)
}

fn round_extended_sum(larger: f64, smaller: f64) -> f64 {
    let sum = larger + smaller;
    if !sum.is_finite() || sum.to_bits() & 1 == 0 {
        return sum;
    }
    // Excel rounds to a 64-bit significand before rounding the sum to binary64.
    // Only an odd result within half an extended ULP of the midpoint can change.
    let residual = smaller - (sum - larger);
    let adjacent = if residual < 0.0 {
        sum.next_down()
    } else {
        sum.next_up()
    };
    if residual.abs() >= (adjacent - sum).abs() * (0.5 - 1.0 / 4096.0) {
        adjacent
    } else {
        sum
    }
}

fn round_formula_number(
    value: f64,
    decimals: f64,
    mode: DecimalRounding,
    cell: CellReferenceIndex,
) -> CalcResult {
    const DIGIT_COUNT_STEP: f64 = 2_147_483_648.0;
    let mut decimals = decimals.trunc();
    if value.is_finite() && decimals.is_finite() {
        match mode {
            DecimalRounding::Nearest if decimals >= DIGIT_COUNT_STEP - 1.0 => {
                return CalcResult::Number(0.0);
            }
            // The directed functions wrap once at the signed 32-bit boundary.
            DecimalRounding::AwayFromZero | DecimalRounding::TowardZero
                if decimals.abs() >= DIGIT_COUNT_STEP =>
            {
                decimals -= DIGIT_COUNT_STEP.copysign(decimals);
            }
            _ => {}
        }
    }
    let near_underflow = value.abs() <= f64::MIN_POSITIVE;
    if decimals.is_finite()
        && (crate::arithmetic::is_zero_for_sign(value)
            || (near_underflow && !matches!(mode, DecimalRounding::Nearest)))
    {
        return CalcResult::Number(value);
    }

    let mode = match mode {
        DecimalRounding::AwayFromZero if decimals >= f64::from(f64::MAX_10_EXP) => {
            DecimalRounding::TowardZero
        }
        mode => mode,
    };
    match round_decimal(value, decimals, mode) {
        Some(number) if number.is_subnormal() || (near_underflow && number == value) => {
            CalcResult::Number(0.0)
        }
        Some(number) => CalcResult::Number(number),
        None => CalcResult::new_error(Error::NUM, cell, "Rounding result out of range".into()),
    }
}

// Excel starts with the least significant digit and rounds each
// multiplication and addition in binary64.
fn decimal_integer(text: &str, radix: u32) -> Result<f64, Error> {
    let digits = text.trim_start_matches([' ', '\t']).trim_start_matches('0');
    let digits = match radix {
        2 if digits.len() > 1 => digits.strip_suffix(['b', 'B']).unwrap_or(digits),
        16 => {
            if let Some(digits) = digits.strip_prefix(['x', 'X']) {
                digits.strip_suffix(['h', 'H']).unwrap_or(digits)
            } else if digits.len() > 1 {
                digits.strip_suffix(['h', 'H']).unwrap_or(digits)
            } else {
                digits
            }
        }
        _ => digits,
    };
    // Excel limits the significant digit count to the largest complete radix
    // power that fits within the binary64 exponent range.
    let max_digits = (f64::from(f64::MAX_EXP) / f64::from(radix).log2()) as usize;
    if digits.len() > max_digits {
        return Err(Error::NUM);
    }
    let mut number = 0.0;
    let mut factor = 1.0;
    for digit in digits.chars().rev() {
        let digit = f64::from(digit.to_digit(radix).ok_or(Error::NUM)?);
        number += digit * factor;
        factor *= f64::from(radix);
    }
    if !number.is_finite() {
        return Err(Error::NUM);
    }
    Ok(number)
}

impl<'a> Model<'a> {
    pub(crate) fn fn_min(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.aggregate_extreme(args, cell, f64::min)
    }

    pub(crate) fn fn_max(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.aggregate_extreme(args, cell, f64::max)
    }

    fn aggregate_extreme(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        choose: fn(f64, f64) -> f64,
    ) -> CalcResult {
        let mut result = None;
        if let Err(error) = self.for_each_value(args, cell, |value| {
            result = Some(result.map_or(value, |current| choose(current, value)));
        }) {
            return error;
        }
        CalcResult::from_number(result.unwrap_or(0.0), cell)
    }

    pub(crate) fn fn_base(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let mut numbers = [0.0; 3];
            for (number, value) in numbers.iter_mut().zip(values) {
                *number = match model.cast_to_conversion_number(value, cell) {
                    Ok(number) => number,
                    Err(error) => return error,
                };
            }
            let [number, radix, min_length] = numbers;
            if !(0.0..9007199254740992.0).contains(&number)
                || !(2.0..37.0).contains(&radix)
                || !(0.0..256.0).contains(&min_length)
            {
                return CalcResult::new_error(Error::NUM, cell, "Invalid BASE parameters".into());
            }
            let mut number = number as u64;
            let radix = radix as u64;
            // At most 53 binary digits; padding is bounded to 255 characters.
            let mut digits = Vec::with_capacity(53);
            loop {
                let digit = (number % radix) as u8;
                digits.push(if digit < 10 {
                    b'0' + digit
                } else {
                    b'A' + digit - 10
                });
                number /= radix;
                if number == 0 {
                    break;
                }
            }
            let min_length = min_length as usize;
            let mut result = String::with_capacity(digits.len().max(min_length));
            for _ in digits.len()..min_length {
                result.push('0');
            }
            result.extend(digits.iter().rev().map(|digit| *digit as char));
            CalcResult::String(result)
        })
    }

    pub(crate) fn fn_decimal(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let text = match model.cast_to_string(values[0].clone(), cell) {
                Ok(text) => text,
                Err(error) => return error,
            };
            if text.encode_utf16().take(256).count() > 255 {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "DECIMAL text is too long".into(),
                );
            }
            let radix = match model.cast_to_conversion_number(&values[1], cell) {
                Ok(radix) if radix.is_finite() && (2.0..=36.0).contains(&radix.trunc()) => {
                    radix.trunc() as u32
                }
                Ok(_) => {
                    return CalcResult::new_error(Error::NUM, cell, "Invalid DECIMAL radix".into())
                }
                Err(error) => return error,
            };
            match decimal_integer(&text, radix) {
                Ok(number) => CalcResult::Number(number),
                Err(error) => CalcResult::new_error(error, cell, "Invalid DECIMAL text".into()),
            }
        })
    }

    /// SUM(number1, [number2], ...)
    ///
    /// The SUM function adds values. You can add individual values, cell references or ranges or a mix of all three.
    ///
    /// # Details
    /// Generally each argument is evaluated and the result is converted to a number. However there are some special
    /// cases:
    /// - **Args evaluating to CalcResult::Range**: The sum of all the numbers in the range is calculated. No
    ///   conversions are performed, non-numeric values are ignored and errors are propagated.
    /// - **Args evaluating to CalcResult::Error**: Errors are propagated.
    pub(crate) fn fn_sum(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        let mut result = 0.0;
        let mut last_addends = (0.0, 0.0);
        let mut add = |value| {
            last_addends = (result, value);
            result += value;
        };
        for arg in args {
            // A single-cell reference uses the same conversion rules as any range.
            let value = match arg {
                Node::ReferenceKind { .. }
                | Node::FunctionKind {
                    kind: crate::functions::Function::If | crate::functions::Function::Index,
                    ..
                } => self.evaluate_node_with_reference(arg, cell),
                _ => self.evaluate_node_in_context(arg, cell),
            };

            let value = match value.into_reference_areas() {
                Ok(areas) => {
                    if let Err(error) = self.visit_reference_values(areas, cell, |value| {
                        match value {
                            CalcResult::Number(value) => add(value),
                            error @ CalcResult::Error { .. } => return Err(error),
                            _ => {}
                        }
                        Ok(())
                    }) {
                        return error;
                    }
                    continue;
                }
                Err(value) => value,
            };
            match value {
                CalcResult::Array(array) => {
                    for row in array {
                        for value in row {
                            match value {
                                ArrayNode::Number(value) => {
                                    add(value);
                                }
                                ArrayNode::Error(error) => {
                                    return CalcResult::Error {
                                        error,
                                        origin: cell,
                                        message: "Error in array".to_string(),
                                    }
                                }
                                _ => {
                                    // We ignore booleans and strings
                                }
                            }
                        }
                    }
                }
                error @ CalcResult::Error { .. } => return error,
                calc_result => {
                    let cast_result = self.cast_to_number(calc_result, cell);
                    match cast_result {
                        Ok(f) => add(f),
                        Err(s) => return s,
                    }
                }
            };
        }
        CalcResult::from_number(
            crate::arithmetic::correct_cancellation(last_addends.0, last_addends.1, result),
            cell,
        )
    }

    pub(crate) fn fn_sumsq(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        let mut result = 0.0;
        if let Err(error) = self.for_each_value(args, cell, |value| result += value * value) {
            return error;
        }
        CalcResult::from_number(result, cell)
    }

    /// PRODUCT(number1, [number2], ...)
    ///
    /// The PRODUCT function multiplies values. You can add individual values, cell references or ranges or a mix of all
    /// three.
    ///
    /// # Details
    /// Generally each argument is evaluated and the result is converted to a number. However there are some special
    /// cases:
    /// - **Args evaluating to CalcResult::Range**: The product of all the numbers in the range is calculated. No
    ///   conversions are performed, non-numeric values are ignored and errors are propagated.
    /// - **Node::ReferenceKind args**: Similar to ranges, conversions are not performed on the evaulated value of the
    ///   referenced cell and errors are propagated.
    /// - **Args evaluating to CalcResult::Error**: Errors are propagated.
    ///
    /// Arrays follow the same non-numeric and error rules as ranges.
    pub(crate) fn fn_product(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }
        let mut result = 1.0;
        let mut seen_value = false;

        for arg in args {
            // Handle reference special case. Behaviour of a reference is equivalent to a range of one cell.
            let arg = match arg {
                Node::ReferenceKind {
                    column,
                    absolute_column,
                    row,
                    absolute_row,
                    sheet_index,
                    sheet_name,
                } => &Node::RangeKind {
                    sheet_name: sheet_name.clone(),
                    sheet_index: *sheet_index,
                    absolute_row1: *absolute_row,
                    absolute_column1: *absolute_column,
                    row1: *row,
                    column1: *column,
                    absolute_row2: *absolute_row,
                    absolute_column2: *absolute_column,
                    row2: *row,
                    column2: *column,
                },
                _ => arg,
            };
            let cell_value = self.evaluate_node_in_context(arg, cell);

            let value = match cell_value.into_reference_areas() {
                Ok(areas) => {
                    if let Err(error) = self.visit_reference_values(areas, cell, |value| {
                        match value {
                            CalcResult::Number(value) => {
                                seen_value = true;
                                result *= value;
                            }
                            error @ CalcResult::Error { .. } => return Err(error),
                            _ => {}
                        }
                        Ok(())
                    }) {
                        return error;
                    }
                    continue;
                }
                Err(value) => value,
            };
            match value {
                CalcResult::Array(values) => {
                    for value in values.into_iter().flatten() {
                        match value {
                            ArrayNode::Number(number) => {
                                seen_value = true;
                                result *= number;
                            }
                            ArrayNode::Error(error) => {
                                return CalcResult::new_error(error, cell, String::new());
                            }
                            _ => {}
                        }
                    }
                }
                error @ CalcResult::Error { .. } => return error,
                calc_result => {
                    seen_value = true;
                    let cast_result = self.cast_to_number(calc_result, cell);
                    match cast_result {
                        Ok(f) => result *= f,
                        Err(s) => return s,
                    }
                }
            };
        }
        if !seen_value {
            return CalcResult::Number(0.0);
        }
        CalcResult::from_number(result, cell)
    }

    pub(crate) fn fn_round(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.round_arguments(args, cell, DecimalRounding::Nearest)
    }

    pub(crate) fn fn_roundup(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.round_arguments(args, cell, DecimalRounding::AwayFromZero)
    }

    pub(crate) fn fn_rounddown(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.round_arguments(args, cell, DecimalRounding::TowardZero)
    }

    fn round_arguments(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        mode: DecimalRounding,
    ) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let value = match model.cast_to_conversion_number(&values[0], cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            let decimals = match model.cast_to_conversion_number(&values[1], cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            round_formula_number(value, decimals, mode, cell)
        })
    }

    // (number, divisor)
    pub(crate) fn fn_mod(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let value = match model.cast_to_formatted_argument_number(&values[0], cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            let divisor = match model.cast_to_formatted_argument_number(&values[1], cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            if crate::arithmetic::is_zero_for_sign(divisor) {
                return CalcResult::new_error(Error::DIV, cell, "Divide by zero".into());
            }
            let quotient = value / divisor;
            if quotient.abs() >= 1_125_900_000_000.0 {
                return CalcResult::new_error(Error::NUM, cell, "MOD quotient out of range".into());
            }

            let mut remainder = (-divisor).mul_add(quotient.floor(), value);
            // A division rounded up to an integer can put the remainder on the wrong side of zero.
            if remainder != 0.0 && remainder.is_sign_negative() != divisor.is_sign_negative() {
                remainder += divisor;
            }
            if remainder == divisor {
                remainder = 0.0;
            }
            if remainder.is_subnormal() {
                return CalcResult::new_error(Error::NUM, cell, "Remainder out of range".into());
            }
            CalcResult::from_number(remainder, cell)
        })
    }

    pub(crate) fn fn_quotient(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let number = |model: &mut Self, value: &CalcResult| match value {
                CalcResult::Boolean(_) => Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Expecting number".into(),
                )),
                CalcResult::EmptyArg => Err(CalcResult::new_error(
                    Error::NA,
                    cell,
                    "Missing operand".into(),
                )),
                value => model.cast_to_formatted_argument_number(value, cell),
            };
            let value = match number(model, &values[0]) {
                Ok(number) => number,
                Err(error) => return error,
            };
            let divisor = match number(model, &values[1]) {
                Ok(number) => number,
                Err(error) => return error,
            };
            if divisor == 0.0 {
                return CalcResult::new_error(Error::DIV, cell, "Divide by zero".into());
            }
            if divisor.is_subnormal() {
                return CalcResult::new_error(Error::NUM, cell, "Divisor out of range".into());
            }
            CalcResult::from_number((value / divisor).trunc(), cell)
        })
    }

    pub(crate) fn fn_floor(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.round_legacy_multiple(args, cell, false)
    }

    pub(crate) fn fn_ceiling(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.round_legacy_multiple(args, cell, true)
    }

    fn round_legacy_multiple(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        ceiling: bool,
    ) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let value = match model.cast_to_number(values[0].clone(), cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            let significance = match model.cast_to_number(values[1].clone(), cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            if !value.is_finite()
                || !significance.is_finite()
                || (value > 0.0 && significance < 0.0)
            {
                return CalcResult::new_error(Error::NUM, cell, "Invalid rounding operands".into());
            }
            if significance == 0.0 {
                return if ceiling || value == 0.0 {
                    CalcResult::Number(0.0)
                } else {
                    CalcResult::new_error(Error::DIV, cell, "Divide by 0".into())
                };
            }
            let ratio = to_excel_precision(value / significance, EXCEL_PRECISION);
            let result = if ceiling { ratio.ceil() } else { ratio.floor() } * significance;
            if result.is_finite() {
                CalcResult::Number(result)
            } else {
                CalcResult::new_error(Error::NUM, cell, "Rounded multiple out of range".into())
            }
        })
    }

    pub(crate) fn fn_ceiling_math(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.round_modern_multiple(args, cell, true, true)
    }

    pub(crate) fn fn_ceiling_precise(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.round_modern_multiple(args, cell, true, false)
    }

    pub(crate) fn fn_iso_ceiling(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.fn_ceiling_precise(args, cell)
    }

    pub(crate) fn fn_floor_math(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.round_modern_multiple(args, cell, false, true)
    }

    pub(crate) fn fn_floor_precise(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.round_modern_multiple(args, cell, false, false)
    }

    fn round_modern_multiple(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        ceiling: bool,
        allow_mode: bool,
    ) -> CalcResult {
        if !(1..=if allow_mode { 3 } else { 2 }).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let mut numbers = [0.0, 1.0, 0.0];
            for (index, value) in values.iter().enumerate() {
                if index == 1 && matches!(value, CalcResult::EmptyArg) {
                    continue;
                }
                numbers[index] = match model.cast_to_number(value.clone(), cell) {
                    Ok(number) => number,
                    Err(error) => return error,
                };
            }
            if numbers.iter().any(|number| !number.is_finite()) {
                return CalcResult::new_error(Error::NUM, cell, "Invalid rounding operands".into());
            }
            let [value, significance, mode] = numbers;
            let significance = significance.abs();
            if significance == 0.0 {
                return CalcResult::Number(0.0);
            }
            let ratio = to_excel_precision(value / significance, EXCEL_PRECISION);
            let round_up = ceiling ^ (value < 0.0 && mode != 0.0);
            let result = if round_up {
                ratio.ceil()
            } else {
                ratio.floor()
            } * significance;
            if result.is_finite() {
                CalcResult::Number(result)
            } else {
                CalcResult::new_error(Error::NUM, cell, "Rounded multiple out of range".into())
            }
        })
    }

    pub(crate) fn fn_mround(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        // MROUND(number, multiple)
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }

        self.map_scalar_arguments(args, cell, |model, values| {
            let value = values[0].clone();
            let multiple = values[1].clone();

            // if either is empty => #N/A
            if matches!(value, CalcResult::EmptyArg) || matches!(multiple, CalcResult::EmptyArg) {
                return CalcResult::Error {
                    error: Error::NA,
                    origin: cell,
                    message: "Bad argument for MROUND".to_string(),
                };
            }

            // Booleans are not cast
            if matches!(value, CalcResult::Boolean(_)) {
                return CalcResult::new_error(Error::VALUE, cell, "Expecting number".to_string());
            }

            if matches!(multiple, CalcResult::Boolean(_)) {
                return CalcResult::new_error(Error::VALUE, cell, "Expecting number".to_string());
            }

            let value = match model.cast_to_number(value, cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let multiple = match model.cast_to_number(multiple, cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            if multiple == 0.0 {
                return CalcResult::Number(0.0);
            }
            if (value > 0.0 && multiple < 0.0) || (value < 0.0 && multiple > 0.0) {
                return CalcResult::Error {
                    error: Error::NUM,
                    origin: cell,
                    message: "number and multiple must have the same sign".to_string(),
                };
            }
            if !value.is_finite() || !multiple.is_finite() {
                return CalcResult::new_error(Error::NUM, cell, "Invalid MROUND arguments".into());
            }
            let ratio = value / multiple;
            // Compare only the fractional part so the tolerance does not grow
            // with the size of the quotient.
            let rounded = ratio.floor() + f64::from(ratio.fract() >= 0.5 - 5e-15);
            CalcResult::from_number(rounded * multiple, cell)
        })
    }

    pub(crate) fn fn_trunc(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let value = match model.cast_to_conversion_number(&values[0], cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            let digits = if values.len() == 2 {
                match model.cast_to_conversion_number(&values[1], cell) {
                    Ok(number) => number,
                    Err(error) => return error,
                }
            } else {
                0.0
            };
            round_formula_number(value, digits, DecimalRounding::TowardZero, cell)
        })
    }

    pub(crate) fn fn_ln(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.logarithm_unary(args, cell, f64::ln)
    }

    pub(crate) fn fn_log10(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.logarithm_unary(args, cell, f64::log10)
    }

    fn logarithm_unary(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        logarithm: fn(f64) -> f64,
    ) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.apply_number_unary_with_coercion(
            &args[0],
            cell,
            |model, value, cell| model.cast_to_formatted_argument_number(&value, cell),
            |value| {
                if value <= 0.0 {
                    Err(Error::NUM)
                } else {
                    Ok(logarithm(value))
                }
            },
        )
    }

    single_number_fn!(fn_sin, |f| circular_trig(f, |(sine, _)| sine));
    single_number_fn!(fn_cos, |f| circular_trig(f, |(_, cosine)| cosine));
    single_number_fn!(fn_tan, |f| circular_trig(f, |(sine, cosine)| sine / cosine));
    single_number_fn!(fn_sinh, |f| hyperbolic_exponential(f, f64::sinh));
    single_number_fn!(fn_cosh, |f| hyperbolic_exponential(f, f64::cosh));
    single_number_fn!(fn_tanh, |f| Ok(flush_trig_underflow(f64::tanh(f))));
    single_number_fn!(fn_asin, |f| Ok(flush_trig_underflow(inverse_sine(f))));
    single_number_fn!(fn_acos, |f| Ok(FRAC_PI_2 - inverse_sine(f)));
    single_number_fn!(fn_atan, |f| Ok(f64::atan(f)));
    single_number_fn!(fn_asinh, |f: f64| {
        let magnitude = f.abs();
        let root = (magnitude * magnitude + 1.0).sqrt();
        Ok(round_extended_sum(root, magnitude).ln().copysign(f))
    });
    single_number_fn!(fn_acosh, |f: f64| {
        if f < 1.0 {
            return Err(Error::NUM);
        }
        let root = (f * f - 1.0).sqrt();
        Ok(round_extended_sum(f, root).ln())
    });
    single_number_fn!(fn_atanh, |f| Ok(libm::atanh(f)));
    single_number_fn!(fn_abs, |f| Ok(f64::abs(f)));
    single_number_fn!(fn_sqrt, |f| if f < 0.0 {
        Err(Error::NUM)
    } else {
        Ok(f64::sqrt(f))
    });
    pub(crate) fn fn_sqrtpi(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments_with_single_cells(args, cell, |model, values| {
            let value = values[0].clone();
            if matches!(value, CalcResult::Boolean(_)) {
                return CalcResult::new_error(Error::VALUE, cell, "Expecting number".to_string());
            }
            let number = match model.cast_to_number_with_finite_text(value, cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            CalcResult::from_number((number * PI).sqrt(), cell)
        })
    }

    single_number_fn!(fn_acot, |f| {
        let v = f64::atan(1.0 / f);
        if f >= 0.0 {
            Ok(v)
        } else {
            // To be compatible with Excel we need a different branch
            // when f < 0
            Ok(v + PI)
        }
    });
    single_number_fn!(fn_acoth, |f: f64| {
        let magnitude = f.abs();
        if magnitude <= 1.0 {
            return Err(Error::NUM);
        }
        let inverse = (2.0 / (magnitude - 1.0)).ln_1p() * 0.5;
        Ok(flush_trig_underflow(inverse.copysign(f)))
    });
    single_number_fn!(fn_cot, |f: f64| if f.abs() < f64::MIN_POSITIVE {
        Err(Error::DIV)
    } else {
        circular_trig(f, |(sine, cosine)| cosine / sine)
    });
    single_number_fn!(fn_coth, |f: f64| if f.abs() < f64::MIN_POSITIVE {
        Err(Error::DIV)
    } else if f.abs() > 20.0 {
        // for values > 20.0 this is exact in f64
        Ok(f.signum())
    } else {
        Ok(f64::cosh(f) / f64::sinh(f))
    });
    single_number_fn!(fn_csc, |f: f64| if f.abs() < f64::MIN_POSITIVE {
        Err(Error::DIV)
    } else {
        circular_trig(f, |(sine, _)| sine.recip())
    });
    single_number_fn!(fn_csch, |f: f64| if f.abs() < f64::MIN_POSITIVE {
        Err(Error::DIV)
    } else {
        Ok(flush_trig_underflow(f64::sinh(f).recip()))
    });
    single_number_fn!(fn_sec, |f| circular_trig(f, |(_, cosine)| cosine.recip()));
    single_number_fn!(fn_sech, |f| Ok(flush_trig_underflow(f64::cosh(f).recip())));
    single_number_fn!(fn_exp, |f: f64| Ok(f64::exp(f)));
    pub(crate) fn fn_fact(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.factorial_argument(args, cell, false)
    }

    pub(crate) fn fn_factdouble(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.factorial_argument(args, cell, true)
    }

    fn factorial_argument(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        double: bool,
    ) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_values(&args[0], cell, |model, value| {
            let number = if double {
                model.cast_to_number_no_bools(value, cell)
            } else {
                model.cast_to_number(value, cell)
            };
            let number = match number {
                Ok(number) => number.floor(),
                Err(error) => return error,
            };
            // 170! and 300!! are finite; the next respective integers overflow.
            let bounds = if double { -1.0..=300.0 } else { 0.0..=170.0 };
            if !bounds.contains(&number) {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid or overflowing factorial".into(),
                );
            }
            let mut result = 1.0;
            let step = if double { 2 } else { 1 };
            let first = if double && number as u32 % 2 == 1 {
                1
            } else {
                2
            };
            for factor in (first..=number as u32).step_by(step) {
                result *= factor as f64;
            }
            CalcResult::Number(result)
        })
    }

    single_number_fn!(fn_sign, |f| {
        if crate::arithmetic::is_zero_for_sign(f) {
            Ok(0.0)
        } else {
            Ok(f64::signum(f))
        }
    });
    single_number_fn!(fn_degrees, |f| Ok(flush_trig_underflow(f * (180.0 / PI))));
    single_number_fn!(fn_radians, |f| Ok(flush_trig_underflow(f * (PI / 180.0))));
    single_number_fn!(fn_odd, |f| {
        let sign = f64::signum(f);
        Ok(sign * (f64::ceil((f64::abs(f) - 1.0) / 2.0) * 2.0 + 1.0))
    });
    single_number_fn!(fn_even, |f| Ok(f64::signum(f)
        * f64::ceil(f64::abs(f) / 2.0)
        * 2.0));
    single_number_fn!(fn_int, |value: f64| {
        // Excel rounds away calculation residue near small integers but
        // preserves digits beyond the decimal precision at larger magnitudes.
        let value = if value.abs() < 1e15 && value.fract() != 0.0 {
            to_excel_precision(value, EXCEL_PRECISION)
        } else {
            value
        };
        Ok(value.floor())
    });

    pub(crate) fn fn_pi(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }
        CalcResult::Number(PI)
    }

    pub(crate) fn fn_atan2(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let x = match model.cast_to_number(values[0].clone(), cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let y = match model.cast_to_number(values[1].clone(), cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            if !x.is_finite() || !y.is_finite() {
                return CalcResult::new_error(Error::NUM, cell, "Invalid coordinates".into());
            }
            if x == 0.0 && y == 0.0 {
                return CalcResult::Error {
                    error: Error::DIV,
                    origin: cell,
                    message: "Arguments can't be both zero".to_string(),
                };
            }
            let angle = f64::atan2(y, x);
            // Excel's principal interval excludes -pi, including signed-zero y.
            CalcResult::Number(if angle == -PI { PI } else { angle })
        })
    }

    pub(crate) fn fn_log(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let n_args = args.len();
        if !(1..=2).contains(&n_args) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let x = match model.cast_to_formatted_argument_number(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let y = if n_args == 1 {
                10.0
            } else {
                match model.cast_to_formatted_argument_number(&values[1], cell) {
                    Ok(f) => f,
                    Err(s) => return s,
                }
            };
            if !x.is_finite() || !y.is_finite() || x <= 0.0 {
                return CalcResult::Error {
                    error: Error::NUM,
                    origin: cell,
                    message: "Number must be positive".to_string(),
                };
            }
            if y == 1.0 {
                return CalcResult::Error {
                    error: Error::DIV,
                    origin: cell,
                    message: "Logarithm base cannot be 1".to_string(),
                };
            }
            if y <= 0.0 {
                return CalcResult::Error {
                    error: Error::NUM,
                    origin: cell,
                    message: "Logarithm base must be positive".to_string(),
                };
            }
            let result = f64::log(x, y);
            if result.is_finite() {
                CalcResult::Number(result)
            } else {
                CalcResult::new_error(Error::NUM, cell, "Logarithm out of range".into())
            }
        })
    }

    pub(crate) fn fn_power(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let x = match model.cast_to_formatted_argument_number(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let y = match model.cast_to_formatted_argument_number(&values[1], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            match crate::arithmetic::checked_power(x, y) {
                Ok(value) if y.fract() != 0.0 => CalcResult::Number(value),
                Ok(value) => CalcResult::from_number(value, cell),
                Err(error) => CalcResult::new_error(error, cell, "Invalid POWER result".into()),
            }
        })
    }

    pub(crate) fn fn_combin(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.combination_arguments(args, cell, false)
    }

    fn combination_arguments(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        repetitions: bool,
    ) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let n = match model.cast_to_number(values[0].clone(), cell) {
                Ok(number) if repetitions => number.trunc(),
                Ok(number) => number.floor(),
                Err(error) => return error,
            };
            let k = match model.cast_to_number(values[1].clone(), cell) {
                Ok(number) => number.floor(),
                Err(error) => return error,
            };
            let invalid = || {
                CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid or overflowing combination".into(),
                )
            };
            let total = if repetitions { n + k - 1.0 } else { n };
            let limit = f64::from(i32::MAX);
            if !(0.0..limit).contains(&n)
                || !(0.0..limit).contains(&k)
                || total >= limit
                || (!repetitions && k > n)
                || (repetitions && n == 0.0 && k > 0.0)
            {
                return invalid();
            }
            if k == 0.0 || (repetitions && n == 1.0) {
                return CalcResult::Number(1.0);
            }
            if k == 1.0 {
                return CalcResult::Number(n);
            }
            let steps = if repetitions {
                k.min(n - 1.0)
            } else {
                k.min(n - k)
            };
            // Symmetry makes steps <= total/2, so C(total, steps) >= 2^steps.
            // At 1024 steps even that lower bound exceeds finite f64 range.
            if steps >= 1024.0 {
                return invalid();
            }
            let mut result = 1.0;
            let mut exact_result = Some(1_u128);
            for index in 0..steps as usize {
                let next_exact = exact_result.and_then(|previous| {
                    let mut numerator = total as u128 - index as u128;
                    let mut denominator = index as u128 + 1;
                    let (mut a, mut b) = (numerator, denominator);
                    while b != 0 {
                        (a, b) = (b, a % b);
                    }
                    numerator /= a;
                    denominator /= a;
                    // The remaining denominator divides the previous binomial.
                    (previous / denominator).checked_mul(numerator)
                });
                if let Some(integer) = next_exact {
                    result = integer as f64;
                } else {
                    result *= (total - index as f64) / (index as f64 + 1.0);
                }
                exact_result = next_exact;
                if !result.is_finite() {
                    return invalid();
                }
            }
            CalcResult::Number(result)
        })
    }

    // PERCENTOF(part, total) — returns SUM(part) / SUM(total) as a decimal fraction.
    pub(crate) fn fn_percentof(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        let part = match self.fn_sum(&args[0..1], cell) {
            CalcResult::Number(v) => v,
            other => return other,
        };
        let total = match self.fn_sum(&args[1..2], cell) {
            CalcResult::Number(v) => v,
            other => return other,
        };
        if total == 0.0 {
            return CalcResult::new_error(Error::DIV, cell, "Division by zero".to_string());
        }
        CalcResult::Number(part / total)
    }

    pub(crate) fn fn_combina(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.combination_arguments(args, cell, true)
    }
}

#[cfg(test)]
mod decimal_tests {
    use super::*;

    #[test]
    fn decimal_accepts_unsigned_values_beyond_i64() {
        let mut model = crate::test::util::new_empty_model();
        let cell = CellReferenceIndex {
            sheet: 0,
            row: 1,
            column: 1,
        };
        let result = model.fn_decimal(
            &[
                Node::StringKind("FFFFFFFFFFFFFFFF".into()),
                Node::NumberKind(16.0),
            ],
            cell,
        );
        assert!(matches!(result, CalcResult::Number(number) if number == 2.0_f64.powi(64)));
    }
    #[test]
    fn decimal_integer_is_exact_within_the_binary64_integer_range() {
        let mut values = vec![0, 1, (1_u128 << 53) - 1, 1_u128 << 53];
        let mut state = 0x123456789abcdef_u128;
        for _ in 0..128 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            values.push(state & ((1 << 53) - 1));
        }
        for radix in 2..=36_u32 {
            for &value in &values {
                let mut number = value;
                let mut digits = Vec::new();
                loop {
                    let digit = (number % u128::from(radix)) as u32;
                    digits.push(char::from_digit(digit, radix).unwrap_or('0'));
                    number /= u128::from(radix);
                    if number == 0 {
                        break;
                    }
                }
                let text: String = digits.into_iter().rev().collect();
                let actual = decimal_integer(&text, radix);
                assert!(
                    matches!(actual, Ok(number) if number.to_bits()==(value as f64).to_bits()),
                    "base={radix}, text={text}"
                );
            }
        }
    }

    #[test]
    fn decimal_integer_checks_overflow_and_wide_values() {
        assert_eq!(
            decimal_integer(&format!("1{}", "0".repeat(64)), 16),
            Ok(2.0_f64.powi(256))
        );
        assert_eq!(
            decimal_integer(&"F".repeat(255), 16),
            Ok(2.0_f64.powi(1020))
        );
        assert_eq!(decimal_integer(&"Z".repeat(255), 36), Err(Error::NUM));
        assert_eq!(decimal_integer("-FF", 16), Err(Error::NUM));
        assert_eq!(decimal_integer("G", 16), Err(Error::NUM));
        assert_eq!(decimal_integer("", 16), Ok(0.0));
    }
}
