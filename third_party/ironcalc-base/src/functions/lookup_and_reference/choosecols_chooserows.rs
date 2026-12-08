use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    functions::check_array_size,
    model::Model,
};

impl<'a> Model<'a> {
    /// Returns the requested columns, with negative indices counting from the right.
    pub(crate) fn fn_choosecols(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() < 2 {
            return CalcResult::new_args_number_error(cell);
        }

        let data = match self.selection_input(&args[0], cell) {
            Ok(data) => data,
            Err(error) => return error,
        };
        if data.is_empty() || data[0].is_empty() {
            return CalcResult::Array(vec![]);
        }

        let indices = match self.selection_indices(&args[1..], data[0].len(), cell) {
            Ok(indices) => indices,
            Err(error) => return error,
        };
        if let Some((error, message)) = check_array_size(data.len(), indices.len()) {
            return CalcResult::new_error(error, cell, message);
        }

        let result = data
            .iter()
            .map(|row| indices.iter().map(|&index| row[index].clone()).collect())
            .collect();
        CalcResult::Array(result)
    }

    /// Returns the requested rows, with negative indices counting from the bottom.
    pub(crate) fn fn_chooserows(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() < 2 {
            return CalcResult::new_args_number_error(cell);
        }

        let data = match self.selection_input(&args[0], cell) {
            Ok(data) => data,
            Err(error) => return error,
        };
        if data.is_empty() {
            return CalcResult::Array(vec![]);
        }

        let indices = match self.selection_indices(&args[1..], data.len(), cell) {
            Ok(indices) => indices,
            Err(error) => return error,
        };
        if let Some((error, message)) = check_array_size(indices.len(), data[0].len()) {
            return CalcResult::new_error(error, cell, message);
        }

        CalcResult::Array(
            indices
                .into_iter()
                .map(|index| data[index].clone())
                .collect(),
        )
    }

    fn selection_input(
        &mut self,
        source: &Node,
        cell: CellReferenceIndex,
    ) -> Result<Vec<Vec<ArrayNode>>, CalcResult> {
        match self.evaluate_node_in_context(source, cell) {
            CalcResult::EmptyCell => Ok(vec![vec![ArrayNode::Empty]]),
            CalcResult::EmptyArg => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Selection requires an array".into(),
            )),
            result => self.array_from_result(result, cell),
        }
    }

    fn selection_indices(
        &mut self,
        selectors: &[Node],
        axis_len: usize,
        cell: CellReferenceIndex,
    ) -> Result<Vec<usize>, CalcResult> {
        let axis_len = axis_len as i64;
        let offset = |number: f64| {
            let index = number as i64;
            if index == 0 || !(-axis_len..=axis_len).contains(&index) {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Selection index out of range".into(),
                ));
            }
            let index = if index > 0 {
                index - 1
            } else {
                axis_len + index
            };
            Ok(index as usize)
        };

        let mut indices = Vec::with_capacity(selectors.len());
        for selector in selectors {
            let selector = match self.evaluate_node_in_context(selector, cell) {
                CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
                result => result,
            };
            let values = match selector {
                CalcResult::Range { left, right }
                    if left.row != right.row && left.column != right.column =>
                {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Each selector must be a single row or column".into(),
                    ));
                }
                CalcResult::Range { left, right } => self.evaluate_range(left, right),
                CalcResult::Array(values) => values,
                scalar => {
                    let number = self.cast_to_number(scalar, cell)?;
                    indices.push(offset(number)?);
                    continue;
                }
            };
            if values.len() > 1 && values.iter().any(|row| row.len() != 1) {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Each selector must be a single row or column".into(),
                ));
            }
            for value in values.into_iter().flatten() {
                let number = match value {
                    ArrayNode::Number(number) => number,
                    ArrayNode::Error(error) => {
                        return Err(CalcResult::new_error(
                            error,
                            cell,
                            "Error in selection indices".into(),
                        ));
                    }
                    _ => {
                        return Err(CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "Selection indices in a vector must be numbers".into(),
                        ));
                    }
                };
                indices.push(offset(number)?);
            }
        }
        Ok(indices)
    }
}
