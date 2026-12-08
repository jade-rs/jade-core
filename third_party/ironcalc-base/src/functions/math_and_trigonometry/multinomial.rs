use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    functions::lookup_and_reference::array_node_to_calc_result,
    model::Model,
};

impl<'a> Model<'a> {
    pub(crate) fn fn_multinomial(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        const MAX_TOTAL: u32 = 170;
        let mut total = 0;
        let mut result = 1.0;
        let mut invalid = false;
        let mut accept = |model: &mut Self, value| {
            let number = match value {
                CalcResult::String(_) => model.cast_to_localized_argument_number(&value, cell),
                value => model.cast_to_number_no_bools(value, cell),
            }?;
            if !number.is_finite() || number < 0.0 || number.trunc() > f64::from(MAX_TOTAL - total)
            {
                invalid = true;
            } else if !invalid {
                let part = number as u32;
                // Adding one group multiplies by C(total + part, part).
                for step in 1..=part {
                    result *= f64::from(total + step) / f64::from(step);
                }
                total += part;
            }
            Ok(())
        };

        // Coercion and cell errors take precedence over an invalid numeric domain.
        for arg in args {
            match self.evaluate_node_in_context(arg, cell) {
                CalcResult::Range { left, right } => {
                    if left.sheet != right.sheet {
                        return CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "Ranges are in different sheets".into(),
                        );
                    }
                    for row in left.row..=right.row {
                        for column in left.column..=right.column {
                            let value = self.evaluate_cell(CellReferenceIndex {
                                sheet: left.sheet,
                                row,
                                column,
                            });
                            if let Err(error) = accept(self, value) {
                                return error;
                            }
                        }
                    }
                }
                CalcResult::Array(rows) => {
                    for value in rows.into_iter().flatten() {
                        if let Err(error) = accept(self, array_node_to_calc_result(&value, cell)) {
                            return error;
                        }
                    }
                }
                value => {
                    if let Err(error) = accept(self, value) {
                        return error;
                    }
                }
            }
        }
        if invalid {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "MULTINOMIAL requires non-negative arguments totaling at most 170".into(),
            );
        }
        CalcResult::Number(result.round())
    }
}
