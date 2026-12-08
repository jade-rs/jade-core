use super::normal::standard_normal_cdf;

use crate::expressions::token::Error;
use crate::expressions::types::CellReferenceIndex;
use crate::{calc_result::CalcResult, expressions::parser::Node, model::Model};

impl<'a> Model<'a> {
    pub(crate) fn fn_gauss(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_values(&args[0], cell, |model, value| {
            let z = match model.cast_to_formatted_argument_number(&value, cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            if !z.is_finite() {
                return CalcResult::new_error(Error::NUM, cell, "Invalid GAUSS parameter".into());
            }
            // Excel uses the density at zero near the origin. Subtracting
            // 0.5 from the CDF there loses the small result.
            let result = if z.abs() <= 1e-15 {
                z / std::f64::consts::TAU.sqrt()
            } else {
                standard_normal_cdf(z) - 0.5
            };
            CalcResult::from_number(result, cell)
        })
    }
}
