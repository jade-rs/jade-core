use crate::expressions::types::CellReferenceIndex;

use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

type TwoMatricesResult = (i32, i32, Vec<Option<f64>>, Vec<Option<f64>>);

// Helper to check if two shapes are the same or compatible 1D shapes
fn is_same_shape_or_1d(rows1: i32, cols1: i32, rows2: i32, cols2: i32) -> bool {
    (rows1 == rows2 && cols1 == cols2)
        || (rows1 == 1 && cols2 == 1 && cols1 == rows2)
        || (rows2 == 1 && cols1 == 1 && cols2 == rows1)
}

fn excel_square(value: f64) -> f64 {
    let square = value * value;
    if square.is_subnormal() {
        0.0
    } else {
        square
    }
}

fn paired_argument_length(value: &CalcResult) -> u64 {
    match value {
        CalcResult::Range { left, right } => {
            let rows = (right.row - left.row + 1) as u64;
            let columns = (right.column - left.column + 1) as u64;
            rows * columns
        }
        CalcResult::Array(rows) => rows.iter().map(|row| row.len() as u64).sum(),
        _ => 1,
    }
}

impl<'a> Model<'a> {
    pub(crate) fn fn_sumx2my2(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.sum_paired_values(args, cell, |x, y| excel_square(x) - excel_square(y))
            .unwrap_or_else(|error| error)
    }

    pub(crate) fn fn_sumx2py2(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.sum_paired_values(args, cell, |x, y| excel_square(x) + excel_square(y))
            .unwrap_or_else(|error| error)
    }

    pub(crate) fn fn_sumxmy2(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.sum_paired_values(args, cell, |x, y| excel_square(x - y))
            .unwrap_or_else(|error| error)
    }

    fn sum_paired_values(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        contribution: impl Fn(f64, f64) -> f64,
    ) -> Result<CalcResult, CalcResult> {
        let [first, second] = args else {
            return Err(CalcResult::new_args_number_error(cell));
        };
        let left = self.evaluate_paired_argument(first, cell);
        if let error @ CalcResult::Error { .. } = left {
            return Err(error);
        }
        let right = self.evaluate_paired_argument(second, cell);
        if let error @ CalcResult::Error { .. } = right {
            return Err(error);
        }

        if paired_argument_length(&left) != paired_argument_length(&right) {
            return Err(CalcResult::new_error(
                Error::NA,
                cell,
                "Paired arrays must have the same number of entries".into(),
            ));
        }

        let left = self.paired_numeric_values(left, cell)?;
        let right = self.paired_numeric_values(right, cell)?;
        let mut sum = 0.0;
        let mut any_number = false;
        for (left, right) in left.into_iter().zip(right) {
            if let (Some(x), Some(y)) = (left, right) {
                any_number = true;
                sum += contribution(x, y);
            }
        }
        if !any_number {
            return Err(CalcResult::new_error(
                Error::DIV,
                cell,
                "No pairs of numeric entries".into(),
            ));
        }

        Ok(CalcResult::from_number(sum, cell))
    }

    fn evaluate_paired_argument(&mut self, arg: &Node, cell: CellReferenceIndex) -> CalcResult {
        let value = match self.evaluate_node_in_context(arg, cell) {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            value => value,
        };
        match value {
            CalcResult::Number(_) | CalcResult::Array(_) | CalcResult::Error { .. } => value,
            CalcResult::Range { left, right } if left.sheet == right.sheet => value,
            _ => CalcResult::new_error(Error::VALUE, cell, "Expected numeric data".into()),
        }
    }

    fn paired_numeric_values(
        &mut self,
        arg: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<Vec<Option<f64>>, CalcResult> {
        match arg {
            CalcResult::Number(value) => Ok(vec![Some(value)]),
            CalcResult::Range { left, right } => self.values_from_range(left, right),
            CalcResult::Array(values) => self
                .values_from_array(values)
                .map_err(|error| CalcResult::new_error(error, cell, String::new())),
            error => Err(error),
        }
    }

    // Helper function to extract and validate two matrices (ranges or arrays) with compatible shapes.
    // Returns (rows, cols, values_left, values_right) or an error.
    pub(crate) fn fn_get_two_matrices(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> Result<TwoMatricesResult, CalcResult> {
        if args.len() != 2 {
            return Err(CalcResult::new_args_number_error(cell));
        }
        let x_range = self.evaluate_node_in_context(&args[0], cell);
        let y_range = self.evaluate_node_in_context(&args[1], cell);

        let result = match (x_range, y_range) {
            (
                CalcResult::Range {
                    left: l1,
                    right: r1,
                },
                CalcResult::Range {
                    left: l2,
                    right: r2,
                },
            ) => {
                if l1.sheet != l2.sheet {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Ranges are in different sheets".to_string(),
                    ));
                }
                let rows1 = r1.row - l1.row + 1;
                let cols1 = r1.column - l1.column + 1;
                let rows2 = r2.row - l2.row + 1;
                let cols2 = r2.column - l2.column + 1;
                if !is_same_shape_or_1d(rows1, cols1, rows2, cols2) {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Ranges must be of the same shape".to_string(),
                    ));
                }
                let values_left = self.values_from_range(l1, r1)?;
                let values_right = self.values_from_range(l2, r2)?;
                (rows1, cols1, values_left, values_right)
            }
            (
                CalcResult::Array(left),
                CalcResult::Range {
                    left: l2,
                    right: r2,
                },
            ) => {
                let rows2 = r2.row - l2.row + 1;
                let cols2 = r2.column - l2.column + 1;

                let rows1 = left.len() as i32;
                let cols1 = if rows1 > 0 { left[0].len() as i32 } else { 0 };
                if !is_same_shape_or_1d(rows1, cols1, rows2, cols2) {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Array and range must be of the same shape".to_string(),
                    ));
                }
                let values_left = match self.values_from_array(left) {
                    Err(error) => {
                        return Err(CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            format!("Error in first array: {:?}", error),
                        ));
                    }
                    Ok(v) => v,
                };
                let values_right = self.values_from_range(l2, r2)?;
                (rows2, cols2, values_left, values_right)
            }
            (
                CalcResult::Range {
                    left: l1,
                    right: r1,
                },
                CalcResult::Array(right),
            ) => {
                let rows1 = r1.row - l1.row + 1;
                let cols1 = r1.column - l1.column + 1;

                let rows2 = right.len() as i32;
                let cols2 = if rows2 > 0 { right[0].len() as i32 } else { 0 };
                if !is_same_shape_or_1d(rows1, cols1, rows2, cols2) {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Range and array must be of the same shape".to_string(),
                    ));
                }
                let values_left = self.values_from_range(l1, r1)?;
                let values_right = match self.values_from_array(right) {
                    Err(error) => {
                        return Err(CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            format!("Error in second array: {:?}", error),
                        ));
                    }
                    Ok(v) => v,
                };
                (rows1, cols1, values_left, values_right)
            }
            (CalcResult::Array(left), CalcResult::Array(right)) => {
                let rows1 = left.len() as i32;
                let rows2 = right.len() as i32;
                let cols1 = if rows1 > 0 { left[0].len() as i32 } else { 0 };
                let cols2 = if rows2 > 0 { right[0].len() as i32 } else { 0 };

                if !is_same_shape_or_1d(rows1, cols1, rows2, cols2) {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Arrays must be of the same shape".to_string(),
                    ));
                }
                let values_left = match self.values_from_array(left) {
                    Err(error) => {
                        return Err(CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            format!("Error in first array: {:?}", error),
                        ));
                    }
                    Ok(v) => v,
                };
                let values_right = match self.values_from_array(right) {
                    Err(error) => {
                        return Err(CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            format!("Error in second array: {:?}", error),
                        ));
                    }
                    Ok(v) => v,
                };
                (rows1, cols1, values_left, values_right)
            }
            _ => {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Both arguments must be ranges or arrays".to_string(),
                ));
            }
        };
        Ok(result)
    }
}
