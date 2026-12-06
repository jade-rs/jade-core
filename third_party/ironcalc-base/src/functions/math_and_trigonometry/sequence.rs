use super::array_size::check_array_element_count;
use crate::constants::LAST_ROW;
use crate::expressions::parser::ArrayNode;
use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

impl<'a> Model<'a> {
    /// `=SEQUENCE(rows, [cols], [start], [step])`
    ///
    /// Returns a 2-D array of sequential numbers.
    ///   * rows  – number of rows (required, ≥ 1)
    ///   * cols  – number of columns (default 1)
    ///   * start – first value (default 1)
    ///   * step  – increment between values (default 1)
    pub(crate) fn fn_sequence(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() || args.len() > 4 {
            return CalcResult::new_args_number_error(cell);
        }

        let mut numbers = [1.0; 4];
        for (number, arg) in numbers.iter_mut().zip(args) {
            let value = self.evaluate_node_in_context(arg, cell);
            if !matches!(value, CalcResult::EmptyArg) {
                *number = match self.cast_to_number(value, cell) {
                    Ok(number) => number,
                    Err(error) => return error,
                };
            }
        }
        let [rows, columns, start, step] = numbers;
        let (rows, columns) = (rows.floor() as i64, columns.floor() as i64);
        if rows < 0 || columns < 0 {
            return CalcResult::new_error(Error::VALUE, cell, "Negative array dimensions".into());
        }
        if rows == 0 || columns == 0 {
            return CalcResult::new_error(Error::CALC, cell, "Empty sequence".into());
        }

        // A nested sequence can be wider than a worksheet. Physical bounds
        // are checked if the result is later written as a spill.
        if rows > i64::from(LAST_ROW) || columns > i64::from(LAST_ROW) {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "Sequence dimensions out of range".into(),
            );
        }
        let (rows, columns) = (rows as usize, columns as usize);
        if let Some((error, message)) = check_array_element_count(rows, columns) {
            return CalcResult::new_error(error, cell, message);
        }

        let mut result = Vec::with_capacity(rows);
        let mut number = start;
        for _ in 0..rows {
            let mut row = Vec::with_capacity(columns);
            for _ in 0..columns {
                row.push(if number.is_finite() {
                    ArrayNode::Number(number)
                } else {
                    ArrayNode::Error(Error::NUM)
                });
                // Excel rounds after each addition, including between rows.
                number += step;
            }
            result.push(row);
        }

        CalcResult::Array(result)
    }
}
