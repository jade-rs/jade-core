use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    model::Model,
};

impl<'a> Model<'a> {
    /// Multiplies corresponding elements and sums their products.
    pub(crate) fn fn_sumproduct(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        let mut arrays = Vec::with_capacity(args.len());
        for arg in args {
            let operand = self.with_formula_query_array_caller(Some(cell), |model| {
                model.evaluate_node_in_context(arg, cell)
            });
            let value = match operand {
                CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
                value => value,
            };
            if matches!(
                value,
                CalcResult::Boolean(_)
                    | CalcResult::String(_)
                    | CalcResult::EmptyCell
                    | CalcResult::EmptyArg
            ) {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "SUMPRODUCT requires a number or an array".into(),
                );
            }
            match self.array_from_result(value, cell) {
                Ok(array) => arrays.push(array),
                Err(error) => return error,
            }
        }

        for value in arrays.iter().flatten().flatten() {
            if let ArrayNode::Error(error) = value {
                return CalcResult::new_error(error.clone(), cell, String::new());
            }
        }

        let first = &arrays[0];
        let rows = first.len();
        let columns = first.first().map_or(0, Vec::len);
        if arrays
            .iter()
            .any(|array| array.len() != rows || array.first().map_or(0, Vec::len) != columns)
        {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "SUMPRODUCT requires arrays of the same dimensions".into(),
            );
        }

        let mut total = 0.0;
        for (row_index, row) in first.iter().enumerate() {
            for (column, _) in row.iter().enumerate() {
                let mut product: f64 = 1.0;
                for array in &arrays {
                    let value = match array[row_index][column] {
                        ArrayNode::Number(value) => value,
                        _ => 0.0,
                    };
                    product *= value;
                    if product.is_subnormal() {
                        product = 0.0;
                    }
                }
                total += product;
            }
        }
        CalcResult::from_number(total, cell)
    }
}
