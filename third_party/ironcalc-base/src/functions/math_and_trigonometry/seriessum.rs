use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    functions::lookup_and_reference::array_node_to_calc_result,
    model::Model,
};

impl<'a> Model<'a> {
    /// `=SERIESSUM(x, n, m, coefficients)` sums coeff[i] * x^(n + i*m).
    pub(crate) fn fn_seriessum(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.seriessum(args, cell).unwrap_or_else(|error| error)
    }

    fn seriessum(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> Result<CalcResult, CalcResult> {
        let [x, n, m, coefficients] = args else {
            return Err(CalcResult::new_args_number_error(cell));
        };
        if args.iter().any(|arg| matches!(arg, Node::EmptyArgKind)) {
            return Err(CalcResult::new_error(
                Error::NA,
                cell,
                "SERIESSUM requires all four arguments".to_string(),
            ));
        }
        let x = self.seriessum_number(x, cell)?;
        let n = self.seriessum_number(n, cell)?;
        let m = self.seriessum_number(m, cell)?;

        let coefficients = self.evaluate_node_in_context(coefficients, cell);
        let coefficients = self.seriessum_single_cell(coefficients);
        let coefficients = match coefficients {
            data @ (CalcResult::Array(_) | CalcResult::Range { .. }) => {
                self.array_from_result(data, cell)?
            }
            scalar => vec![vec![ArrayNode::Number(
                self.seriessum_scalar_number(&scalar, cell)?,
            )]],
        };

        let mut sum = 0.0;
        let mut index = 0;
        let numeric_error = || {
            CalcResult::new_error(
                Error::NUM,
                cell,
                "SERIESSUM result is not finite".to_string(),
            )
        };
        for coefficient in coefficients.into_iter().flatten() {
            let coefficient = match coefficient {
                ArrayNode::Number(value) => value,
                ArrayNode::Empty => continue,
                ArrayNode::Boolean(_) | ArrayNode::String(_) => {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "SERIESSUM coefficients must be numeric".to_string(),
                    ));
                }
                ArrayNode::Error(error) => {
                    return Err(CalcResult::new_error(
                        error,
                        cell,
                        "SERIESSUM received an error value".to_string(),
                    ));
                }
            };
            let exponent = n + f64::from(index) * m;
            index += 1;
            if x == 0.0 && exponent <= 0.0 {
                return Err(numeric_error());
            }
            // Excel skips powers of a negative base with a nonintegral exponent.
            if x < 0.0 && exponent.is_finite() && exponent.fract() != 0.0 {
                continue;
            }
            sum += coefficient * x.powf(exponent);
            if !sum.is_finite() {
                return Err(numeric_error());
            }
        }
        Ok(CalcResult::Number(sum))
    }

    fn seriessum_number(
        &mut self,
        arg: &Node,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let value = self.evaluate_node_in_context(arg, cell);
        let value = match self.seriessum_single_cell(value) {
            CalcResult::Array(data) if data.len() == 1 && data[0].len() == 1 => {
                array_node_to_calc_result(&data[0][0], cell)
            }
            CalcResult::Array(_) | CalcResult::Range { .. } => {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "SERIESSUM expects a scalar number".to_string(),
                ));
            }
            scalar => scalar,
        };
        self.seriessum_scalar_number(&value, cell)
    }

    fn seriessum_scalar_number(
        &mut self,
        value: &CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match value {
            CalcResult::String(_) => self.cast_to_localized_argument_number(value, cell),
            _ => self.cast_to_formatted_argument_number_no_bools(value, cell),
        }
    }

    fn seriessum_single_cell(&mut self, value: CalcResult) -> CalcResult {
        match value {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            other => other,
        }
    }
}
