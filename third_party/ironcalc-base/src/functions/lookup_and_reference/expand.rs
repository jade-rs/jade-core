use super::array_node_to_calc_result;
use crate::{
    calc_result::CalcResult,
    cast::calc_result_to_array_node,
    constants::{LAST_COLUMN, LAST_ROW},
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    functions::check_array_size,
    model::Model,
};

impl<'a> Model<'a> {
    /// Expands an array to the requested dimensions and pads any added cells.
    pub(crate) fn fn_expand(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=4).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }

        let data = match self.evaluate_node_in_context(&args[0], cell) {
            CalcResult::EmptyCell => Ok(vec![vec![ArrayNode::Empty]]),
            value => self.array_from_result(value, cell),
        };
        let pad = match args
            .get(3)
            .map(|node| self.evaluate_node_in_context(node, cell))
        {
            None => Ok(ArrayNode::Error(Error::NA)),
            Some(CalcResult::Range { left, right }) if left == right => {
                Ok(calc_result_to_array_node(self.evaluate_cell(left)))
            }
            Some(CalcResult::Range { .. } | CalcResult::Array(_) | CalcResult::Lambda(_)) => Err(
                CalcResult::new_error(Error::VALUE, cell, "Expected a scalar pad".into()),
            ),
            Some(value) => Ok(calc_result_to_array_node(value)),
        };

        let mut scalar_dimensions = None;
        let first =
            self.map_scalar_arguments(&args[1..args.len().min(3)], cell, |model, values| {
                let data = match &data {
                    Ok(data) => data,
                    Err(error) => return error.clone(),
                };
                let rows = match model.expand_dimension(values.first(), data.len(), cell) {
                    Ok(rows) => rows,
                    Err(error) => return error,
                };
                let source_columns = data.first().map_or(0, Vec::len);
                let columns = match model.expand_dimension(values.get(1), source_columns, cell) {
                    Ok(columns) => columns,
                    Err(error) => return error,
                };
                if rows > LAST_ROW as usize || columns > LAST_ROW as usize {
                    return CalcResult::new_error(
                        Error::NUM,
                        cell,
                        "Expanded array is too large".into(),
                    );
                }
                if columns > LAST_COLUMN as usize {
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Expanded array is too wide".into(),
                    );
                }
                let pad = match &pad {
                    Ok(pad) => pad,
                    Err(error) => return error.clone(),
                };
                scalar_dimensions = Some((rows, columns));
                let first = data.first().and_then(|row| row.first()).unwrap_or(pad);
                array_node_to_calc_result(first, cell)
            });
        if matches!(first, CalcResult::Array(_)) {
            return first;
        }
        let (Ok(mut data), Ok(pad), Some((rows, columns))) = (data, pad, scalar_dimensions) else {
            return first;
        };
        if let Some((error, message)) = check_array_size(rows, columns) {
            return CalcResult::new_error(error, cell, message);
        }

        for row in &mut data {
            row.resize_with(columns, || pad.clone());
        }
        data.resize_with(rows, || vec![pad.clone(); columns]);
        CalcResult::Array(data)
    }

    fn expand_dimension(
        &mut self,
        value: Option<&CalcResult>,
        source: usize,
        cell: CellReferenceIndex,
    ) -> Result<usize, CalcResult> {
        let value = match value {
            None | Some(CalcResult::EmptyArg) => return Ok(source),
            Some(value) => self.cast_to_number(value.clone(), cell)?.trunc(),
        };
        if !(source as f64..=f64::from(i32::MAX)).contains(&value) {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Invalid expanded array dimension".into(),
            ));
        }
        Ok(value as usize)
    }
}
