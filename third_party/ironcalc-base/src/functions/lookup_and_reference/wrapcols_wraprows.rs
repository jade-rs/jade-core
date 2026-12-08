use super::array_node_to_calc_result;
use crate::{
    calc_result::CalcResult,
    cast::calc_result_to_array_node,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    functions::check_array_size,
    model::Model,
};

impl<'a> Model<'a> {
    pub(crate) fn fn_wrapcols(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.wrap_vector(args, cell, true)
    }

    pub(crate) fn fn_wraprows(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.wrap_vector(args, cell, false)
    }

    fn wrap_vector(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        by_column: bool,
    ) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let vector = self.wrap_input(&args[0], cell);

        // With array arguments Excel returns the first element of each wrapped
        // result. Keep the dimensions and pad for the ordinary scalar call.
        let mut scalar_options = None;
        let first = self.map_scalar_arguments(&args[1..], cell, |model, values| {
            let vector = match &vector {
                Ok(vector) => vector,
                Err(error) => return error.clone(),
            };
            let count = match model.cast_to_number(values[0].clone(), cell) {
                Ok(count) => count.trunc(),
                Err(error) => return error,
            };
            if !(1.0..=f64::from(i32::MAX)).contains(&count) {
                return CalcResult::new_error(Error::NUM, cell, "Invalid wrap count".into());
            }
            let pad = match values.get(1) {
                None | Some(CalcResult::EmptyArg) => ArrayNode::Error(Error::NA),
                Some(value) => calc_result_to_array_node(value.clone()),
            };
            scalar_options = Some((count as usize, pad));
            array_node_to_calc_result(&vector[0], cell)
        });
        if matches!(first, CalcResult::Array(_)) {
            return first;
        }
        let (Ok(vector), Some((count, pad))) = (vector, scalar_options) else {
            return first;
        };

        let count = count.min(vector.len());
        let blocks = vector.len().div_ceil(count);
        let (rows, columns) = if by_column {
            (count, blocks)
        } else {
            (blocks, count)
        };
        if let Some((error, message)) = check_array_size(rows, columns) {
            return CalcResult::new_error(error, cell, message);
        }
        let mut result: Vec<Vec<ArrayNode>> = Vec::with_capacity(rows);
        result.resize_with(rows, || Vec::with_capacity(columns));
        for (index, value) in vector.into_iter().enumerate() {
            let row = if by_column {
                index % count
            } else {
                index / count
            };
            result[row].push(value);
        }
        for row in &mut result {
            row.resize_with(columns, || pad.clone());
        }
        CalcResult::Array(result)
    }

    fn wrap_input(
        &mut self,
        arg: &Node,
        cell: CellReferenceIndex,
    ) -> Result<Vec<ArrayNode>, CalcResult> {
        let data = match self.evaluate_node_in_context(arg, cell) {
            CalcResult::Array(data) => data,
            CalcResult::Range { left, right } => self.evaluate_range(left, right),
            error @ CalcResult::Error { .. } => return Err(error),
            CalcResult::Lambda(_) => {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Expected a vector".into(),
                ));
            }
            value => vec![vec![calc_result_to_array_node(value)]],
        };
        if data.len() > 1 && data.iter().any(|row| row.len() != 1) {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "First argument must be a one-dimensional vector".into(),
            ));
        }
        let vector: Vec<_> = data.into_iter().flatten().collect();
        if matches!(vector.as_slice(), [] | [ArrayNode::Empty]) {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected a vector".into(),
            ));
        }
        Ok(vector)
    }
}
