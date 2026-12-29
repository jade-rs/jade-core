use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

impl<'a> Model<'a> {
    pub(crate) fn fn_devsq(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        let values = match self.numeric_statistical_values(args, cell) {
            Ok(values) => values,
            Err(error) => return error,
        };
        if values.is_empty() {
            return CalcResult::new_error(Error::NUM, cell, "DEVSQ with no numeric data".into());
        }

        let mean = values.iter().sum::<f64>() / values.len() as f64;
        let sum = values.iter().map(|value| (value - mean).powi(2)).sum();
        CalcResult::Number(sum)
    }
}
