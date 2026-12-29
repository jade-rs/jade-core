use crate::arithmetic::is_zero_for_sign;
use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

impl<'a> Model<'a> {
    pub(crate) fn fn_geomean(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        let values = match self.numeric_statistical_values(args, cell) {
            Ok(values) => values,
            Err(error) => return error,
        };

        if values.is_empty() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "GEOMEAN requires at least one numeric value".to_string(),
            );
        }

        if values
            .iter()
            .any(|&v| !v.is_finite() || v <= 0.0 || is_zero_for_sign(v))
        {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "GEOMEAN requires all values to be positive".to_string(),
            );
        }

        // Average binary exponents separately to avoid overflow and preserve
        // precision when magnitudes are very large or small. In Excel's
        // geometric mean, the implicit leading bit also applies to subnormals.
        const FRACTION_MASK: u64 = (1_u64 << 52) - 1;
        let mut exponent_sum = 0_i64;
        let mut log_sum = 0.0;
        let mut correction = 0.0;
        for value in &values {
            let bits = value.to_bits();
            exponent_sum += (bits >> 52) as i64 - 1023;
            let significand = f64::from_bits(1.0_f64.to_bits() | (bits & FRACTION_MASK));
            let term = significand.ln() - correction;
            let total = log_sum + term;
            correction = (total - log_sum) - term;
            log_sum = total;
        }

        let count = values.len() as i64;
        let exponent = exponent_sum.div_euclid(count);
        let remainder = exponent_sum.rem_euclid(count);
        let significand =
            ((log_sum + remainder as f64 * std::f64::consts::LN_2) / count as f64).exp();
        let result = if exponent == -1023 && significand < 2.0 {
            f64::from_bits(significand.to_bits() & FRACTION_MASK)
        } else {
            libm::scalbn(significand, exponent as i32)
        };
        CalcResult::Number(result)
    }
}
