use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

impl<'a> Model<'a> {
    // WEIBULL.DIST(x, alpha, beta, cumulative)
    pub(crate) fn fn_weibull_dist(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if args.len() != 4 {
            return CalcResult::new_args_number_error(cell);
        }

        let x = match self.get_formatted_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let alpha = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let beta = match self.get_formatted_argument_number(&args[2], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        let cumulative = match self.get_boolean(&args[3], cell) {
            Ok(b) => b,
            Err(e) => return e,
        };

        if x < 0.0
            || alpha <= 0.0
            || beta <= 0.0
            || !x.is_finite()
            || !alpha.is_finite()
            || !beta.is_finite()
        {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid parameters for WEIBULL.DIST".to_string(),
            };
        }

        let standardized_power = (x / beta).powf(alpha);
        let result = if x == 0.0 {
            0.0
        } else if cumulative {
            -(-standardized_power).exp_m1()
        } else {
            // Excel validates the scale power for a density even though the
            // cumulative distribution only needs the standardized input.
            let scale_power = beta.powf(alpha);
            if scale_power == 0.0 {
                return CalcResult::new_error(
                    Error::DIV,
                    cell,
                    "WEIBULL.DIST scale power is zero".to_string(),
                );
            }
            if !scale_power.is_finite() {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "WEIBULL.DIST scale power is not finite".to_string(),
                );
            }
            alpha * ((alpha - 1.0) * x.ln() - alpha * beta.ln() - standardized_power).exp()
        };

        if !result.is_finite() {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid result for WEIBULL.DIST".to_string(),
            };
        }

        CalcResult::Number(result)
    }
}
