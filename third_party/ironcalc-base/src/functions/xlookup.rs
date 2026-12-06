use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, cast::calc_result_to_array_node, expressions::parser::Node,
    expressions::token::Error, model::Model,
};

use super::lookup_and_reference::{
    array_node_to_calc_result,
    xmatch::{find_match, MatchVector},
    LookupTable,
};

struct XlookupPlan {
    keys: MatchVector,
    output: LookupTable,
    vertical: bool,
}

#[derive(Clone, Copy)]
enum ResultMode {
    Value,
    LiftedValue,
    Reference,
}

impl<'a> Model<'a> {
    /// The XLOOKUP function searches a range or an array, and then returns the item corresponding
    /// to the first match it finds. If no match exists, then XLOOKUP can return the closest (approximate) match.
    /// =XLOOKUP(lookup_value, lookup_array, return_array, [if_not_found], [match_mode], [search_mode])
    ///
    /// lookup_array must be a vector. return_array must have the same length along its lookup axis.
    /// Otherwise #VALUE! is returned
    /// [if_not_found]
    /// Where a valid match is not found, return the [if_not_found] text you supply.
    /// If a valid match is not found, and [if_not_found] is missing, #N/A is returned.
    ///
    /// [match_mode]
    /// Specify the match type:
    ///   *  0 - Exact match. If none found, return #N/A. This is the default.
    ///   * -1 - Exact match. If none found, return the next smaller item.
    ///   *  1 - Exact match. If none found, return the next larger item.
    ///   *  2 - A wildcard match where *, ?, and ~ have special meaning.
    ///   *  3 - A regular expression match.
    ///
    /// [search_mode]
    /// Specify the search mode to use:
    ///   *  1 - Perform a search starting at the first item. This is the default.
    ///   * -1 - Perform a reverse search starting at the last item.
    ///   *  2 - Perform a binary search that relies on lookup_array being sorted
    ///      in ascending order. If not sorted, invalid results will be returned.
    ///   * -2 - Perform a binary search that relies on lookup_array being sorted
    ///     in descending order. If not sorted, invalid results will be returned.
    pub(crate) fn fn_xlookup(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.xlookup(args, cell, false)
    }

    pub(crate) fn xlookup(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        preserve_reference: bool,
    ) -> CalcResult {
        if args.len() < 3 || args.len() > 6 {
            return CalcResult::new_args_number_error(cell);
        }
        let mut operands = vec![args[0].clone()];
        operands.extend(args.iter().skip(4).cloned());
        let mut plan = None;
        let mut fallback = None;
        let mut blank_fallback = false;
        let result = self.map_scalar_arguments_with_references(
            &operands,
            cell,
            true,
            |model, values, lifted| {
                let lookup_value = &values[0];
                if lookup_value.is_error() {
                    return lookup_value.clone();
                }
                let match_mode = match model.lookup_match_mode(values.get(1), cell) {
                    Ok(mode) => mode,
                    Err(error) => return error,
                };
                let search_mode = match model.lookup_search_mode(values.get(2), cell) {
                    Ok(mode) => mode,
                    Err(error) => return error,
                };
                let result_mode = match (lifted, preserve_reference) {
                    (true, _) => ResultMode::LiftedValue,
                    (false, true) => ResultMode::Reference,
                    (false, false) => ResultMode::Value,
                };
                let plan =
                    match plan.get_or_insert_with(|| model.xlookup_plan(args, cell, result_mode)) {
                        Ok(plan) => plan,
                        Err(error) => return error.clone(),
                    };
                match find_match(lookup_value, &plan.keys, search_mode, match_mode, cell) {
                    Ok(Some(index)) => plan.result_at(model, index as i32, cell, result_mode),
                    Ok(None) => {
                        let value = fallback.get_or_insert_with(|| {
                            model.xlookup_fallback(args.get(3), cell, result_mode)
                        });
                        blank_fallback |= lifted && matches!(value, CalcResult::EmptyCell);
                        value.clone()
                    }
                    Err(error) => error,
                }
            },
        );
        if blank_fallback {
            CalcResult::new_error(Error::CALC, cell, "Blank fallback in lookup array".into())
        } else {
            result
        }
    }

    fn xlookup_plan(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        result_mode: ResultMode,
    ) -> Result<XlookupPlan, CalcResult> {
        let lookup = lookup_table(self.evaluate_node_in_context(&args[1], cell), cell)?;
        let (lookup_rows, lookup_columns) = (lookup.rows(), lookup.columns());
        if lookup_rows <= 0
            || lookup_columns <= 0
            || (lookup_rows > 1 && lookup_columns > 1)
            || !rectangular(&lookup)
        {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Lookup array must be a vector".into(),
            ));
        }

        let output = if matches!(result_mode, ResultMode::Reference) {
            self.evaluate_node_with_reference(&args[2], cell)
        } else {
            self.evaluate_node_in_context(&args[2], cell)
        };
        let output = lookup_table(output, cell)?;
        let (return_rows, return_columns) = (output.rows(), output.columns());
        let vertical =
            lookup_columns == 1 && (lookup_rows > 1 || (return_rows == 1 && return_columns > 1));
        if return_rows <= 0
            || return_columns <= 0
            || !rectangular(&output)
            || (vertical && return_rows != lookup_rows)
            || (!vertical && return_columns != lookup_columns)
        {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Lookup and return arrays must have the same length along the lookup axis".into(),
            ));
        }

        let keys = match &lookup {
            LookupTable::Range { left, right } => self.lookup_match_range(*left, *right, cell)?,
            _ => {
                let length = if vertical {
                    lookup_rows
                } else {
                    lookup_columns
                };
                MatchVector::from_values((0..length).map(|i| {
                    let (row, column) = if vertical { (i, 0) } else { (0, i) };
                    lookup.get(self, row, column, cell)
                }))
            }
        };
        Ok(XlookupPlan {
            keys,
            output,
            vertical,
        })
    }

    fn xlookup_fallback(
        &mut self,
        argument: Option<&Node>,
        cell: CellReferenceIndex,
        result_mode: ResultMode,
    ) -> CalcResult {
        let argument = argument.map(|arg| {
            if matches!(result_mode, ResultMode::Reference) {
                self.evaluate_node_with_reference(arg, cell)
            } else {
                self.evaluate_node_in_context(arg, cell)
            }
        });
        match argument {
            None | Some(CalcResult::EmptyArg) => {
                CalcResult::new_error(Error::NA, cell, "Not found".into())
            }
            Some(CalcResult::Range { left, .. })
                if matches!(result_mode, ResultMode::LiftedValue) =>
            {
                self.evaluate_cell(left)
            }
            Some(CalcResult::Array(rows)) if matches!(result_mode, ResultMode::LiftedValue) => rows
                .first()
                .and_then(|row| row.first())
                .map_or(CalcResult::EmptyCell, |value| {
                    array_node_to_calc_result(value, cell)
                }),
            Some(value) => value,
        }
    }
}

impl XlookupPlan {
    fn result_at(
        &self,
        model: &mut Model,
        index: i32,
        cell: CellReferenceIndex,
        result_mode: ResultMode,
    ) -> CalcResult {
        let (row, column, height, width) = if self.vertical {
            (index, 0, 1, self.output.columns())
        } else {
            (0, index, self.output.rows(), 1)
        };
        if matches!(result_mode, ResultMode::Reference) {
            if let LookupTable::Range { left, .. } = &self.output {
                let left = CellReferenceIndex {
                    row: left.row + row,
                    column: left.column + column,
                    ..*left
                };
                let right = CellReferenceIndex {
                    row: left.row + height - 1,
                    column: left.column + width - 1,
                    ..left
                };
                return CalcResult::Range { left, right };
            }
        }
        if matches!(result_mode, ResultMode::LiftedValue) || height == 1 && width == 1 {
            return self.output.get(model, row, column, cell);
        }
        if let Some((error, message)) = super::check_array_size(height as usize, width as usize) {
            return CalcResult::new_error(error, cell, message);
        }
        CalcResult::Array(
            (row..row + height)
                .map(|r| {
                    (column..column + width)
                        .map(|c| calc_result_to_array_node(self.output.get(model, r, c, cell)))
                        .collect()
                })
                .collect(),
        )
    }
}

fn rectangular(table: &LookupTable) -> bool {
    match table {
        LookupTable::Range { .. } | LookupTable::Scalar(_) => true,
        LookupTable::Array(rows) => rows.iter().all(|row| row.len() == table.columns() as usize),
    }
}

fn lookup_table(result: CalcResult, cell: CellReferenceIndex) -> Result<LookupTable, CalcResult> {
    match result {
        CalcResult::Range { left, right } if left.sheet == right.sheet => {
            Ok(LookupTable::Range { left, right })
        }
        CalcResult::Array(rows) => Ok(LookupTable::Array(rows)),
        value @ (CalcResult::Number(_)
        | CalcResult::String(_)
        | CalcResult::Boolean(_)
        | CalcResult::EmptyCell) => Ok(LookupTable::Scalar(value)),
        error @ CalcResult::Error { .. } => Err(error),
        _ => Err(CalcResult::new_error(
            Error::VALUE,
            cell,
            "Range or array expected".into(),
        )),
    }
}
