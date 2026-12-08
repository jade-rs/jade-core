use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

impl<'a> Model<'a> {
    // TRIMMEAN(array, percent)
    // Returns the mean of the interior of a data set, after removing percent/2 from each tail.
    pub(crate) fn fn_trimmean(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }

        let data = self.evaluate_node_with_reference(&args[0], cell);
        if data.is_error() {
            return data;
        }
        let percent = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(v) => v,
            Err(e) => return e,
        };

        let values = match data {
            CalcResult::Range { left, right } => self.values_from_range(left, right),
            CalcResult::Array(array) => self.values_from_array(array).map_err(|error| {
                CalcResult::new_error(error, cell, "Invalid TRIMMEAN data".to_string())
            }),
            CalcResult::String(text) => self
                .formatted_scalar_number(&text)
                .map(|number| vec![Some(number)])
                .ok_or_else(|| {
                    CalcResult::new_error(Error::VALUE, cell, "Invalid TRIMMEAN data".into())
                }),
            scalar => self
                .cast_to_number(scalar, cell)
                .map(|value| vec![Some(value)]),
        };
        let values: Vec<_> = match values {
            Ok(values) => values.into_iter().flatten().collect(),
            Err(error) => return error,
        };

        if !(0.0..1.0).contains(&percent) {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "TRIMMEAN: percent must be in [0, 1)".to_string(),
            );
        }

        if values.is_empty() {
            return CalcResult::new_error(Error::NUM, cell, "TRIMMEAN: empty array".to_string());
        }

        let n = values.len();
        // Number of values to remove from each end (floored)
        let trim = (n as f64 * percent / 2.0).floor() as usize;

        if trim == 0 {
            return CalcResult::Number(values.into_iter().sum::<f64>() / n as f64);
        }

        let mut ranked = values.clone();
        ranked.sort_unstable_by(f64::total_cmp);
        let end = n - trim;
        let lower = ranked[trim];
        let upper = ranked[end - 1];
        let duplicate_lows = trim - ranked.partition_point(|&value| value < lower);
        let duplicate_highs = ranked.partition_point(|&value| value <= upper) - end;

        // Excel sums the inclusive interval in input order, then removes excess
        // boundary ties one value at a time, starting at the lower boundary.
        let sum = values
            .into_iter()
            .filter(|value| (lower..=upper).contains(value))
            .chain(std::iter::repeat_n(-lower, duplicate_lows))
            .chain(std::iter::repeat_n(-upper, duplicate_highs))
            .sum::<f64>();
        CalcResult::Number(sum / (end - trim) as f64)
    }
}
