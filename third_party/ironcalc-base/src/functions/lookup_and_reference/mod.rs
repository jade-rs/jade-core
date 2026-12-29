use crate::arithmetic::bcast_idx;
use crate::calc_result::{CalcResult, Range};
use crate::cast::{calc_result_to_array_node, NumberOrArray};
use crate::constants::{LAST_COLUMN, LAST_ROW};
use crate::expressions::parser::ArrayNode;
use crate::expressions::types::CellReferenceIndex;
use crate::formatter::format::parse_mixed_fraction_text;
use crate::implicit_intersection::implicit_intersection;
use crate::{
    expressions::parser::Node, expressions::token::Error, model::Model, utils::ParsedReference,
};

use super::date_and_time::parse_timevalue_clock;
use super::japanese::to_halfwidth;
use super::util::{compare_lookup_values, from_wildcard_to_regex, result_matches_regex};

mod address_areas;
mod ascii_word_order;
mod choosecols_chooserows;
mod drop_take;
mod expand;
mod hstack_vstack;
mod indirect;
mod tocol_torow;
mod transpose;
mod trimrange;
mod wrapcols_wraprows;
pub(super) mod xmatch;

fn floor_integer_argument(number: f64) -> f64 {
    // Excel rounds up just below an integer, with a narrower interval on the negative side.
    const POSITIVE_THRESHOLD: f64 = 2049.0 / (1_u64 << 33) as f64;
    let threshold = if number > 0.0 {
        POSITIVE_THRESHOLD
    } else {
        POSITIVE_THRESHOLD / 2.0
    };
    let ceiling = number.ceil();
    if number >= ceiling - threshold {
        ceiling
    } else {
        number.floor()
    }
}

fn coerce_choose_index(index: CalcResult) -> CalcResult {
    match index {
        CalcResult::String(text) => {
            let number = parse_mixed_fraction_text(&to_halfwidth(&text)).or_else(|| {
                if text.starts_with(char::is_whitespace) {
                    return None;
                }
                parse_timevalue_clock(&text)
            });
            number.map_or(CalcResult::String(text), CalcResult::Number)
        }
        value => value,
    }
}

/// Converts a single array element into a scalar [`CalcResult`].
pub(super) fn array_node_to_calc_result(node: &ArrayNode, cell: CellReferenceIndex) -> CalcResult {
    match node {
        ArrayNode::Number(n) => CalcResult::Number(*n),
        ArrayNode::Boolean(b) => CalcResult::Boolean(*b),
        ArrayNode::String(s) => CalcResult::String(s.clone()),
        ArrayNode::Error(e) => CalcResult::Error {
            error: e.clone(),
            origin: cell,
            message: "".to_string(),
        },
        ArrayNode::Empty => CalcResult::EmptyCell,
    }
}

/// A two dimensional table for the LOOKUP family of functions. It abstracts over
/// ranges, in-formula arrays, and scalar inputs, so callers can use the same indexing.
pub(super) enum LookupTable {
    Range {
        left: CellReferenceIndex,
        right: CellReferenceIndex,
    },
    Array(Vec<Vec<ArrayNode>>),
    Scalar(CalcResult),
}

impl LookupTable {
    pub(super) fn rows(&self) -> i32 {
        match self {
            LookupTable::Range { left, right } => right.row - left.row + 1,
            LookupTable::Array(array) => array.len() as i32,
            LookupTable::Scalar(_) => 1,
        }
    }

    pub(super) fn columns(&self) -> i32 {
        match self {
            LookupTable::Range { left, right } => right.column - left.column + 1,
            LookupTable::Array(array) => array.first().map_or(0, |row| row.len()) as i32,
            LookupTable::Scalar(_) => 1,
        }
    }

    /// Returns the value at the 0-based `(row, column)` offset within the table.
    /// Callers must ensure the offsets are within bounds.
    pub(super) fn get(
        &self,
        model: &mut Model,
        row: i32,
        column: i32,
        cell: CellReferenceIndex,
    ) -> CalcResult {
        match self {
            LookupTable::Range { left, .. } => model.evaluate_cell(CellReferenceIndex {
                sheet: left.sheet,
                row: left.row + row,
                column: left.column + column,
            }),
            LookupTable::Array(array) => {
                array_node_to_calc_result(&array[row as usize][column as usize], cell)
            }
            LookupTable::Scalar(value) => value.clone(),
        }
    }

    fn get_broadcast(
        &self,
        model: &mut Model,
        row: usize,
        column: usize,
        cell: CellReferenceIndex,
    ) -> CalcResult {
        match (
            bcast_idx(self.rows() as usize, row),
            bcast_idx(self.columns() as usize, column),
        ) {
            (Some(row), Some(column)) => self.get(model, row as i32, column as i32, cell),
            _ => CalcResult::new_error(Error::NA, cell, "Outside array bounds".into()),
        }
    }

    /// Materializes the first row of the table (the search vector for HLOOKUP).
    fn first_row(&self, model: &mut Model, cell: CellReferenceIndex) -> Vec<CalcResult> {
        (0..self.columns())
            .map(|column| self.get(model, 0, column, cell))
            .collect()
    }

    /// Materializes the first column of the table (the search vector for VLOOKUP).
    fn first_column(&self, model: &mut Model, cell: CellReferenceIndex) -> Vec<CalcResult> {
        (0..self.rows())
            .map(|row| self.get(model, row, 0, cell))
            .collect()
    }
}

/// Finds the 0-based index of `lookup_value` within `search_vector`.
/// When `is_sorted` is true a binary search over compatible keys is used
/// returning the largest value smaller than or equal to the target; otherwise a
/// linear search for an exact match (supporting wildcards for text) is used.
/// Returns `None` when the value is not found.
fn lookup_index(
    lookup_value: &CalcResult,
    search_vector: &[CalcResult],
    is_sorted: bool,
) -> Option<usize> {
    if is_sorted {
        lookup_approximate_index(lookup_value, search_vector)
    } else {
        let result_matches: Box<dyn Fn(&CalcResult) -> bool> =
            if let CalcResult::String(s) = lookup_value {
                if let Ok(reg) = from_wildcard_to_regex(&s.to_lowercase(), true) {
                    Box::new(move |x| result_matches_regex(x, &reg))
                } else {
                    Box::new(move |_| false)
                }
            } else {
                let lookup_value = lookup_value.clone();
                Box::new(move |x| compare_lookup_values(x, &lookup_value) == 0)
            };
        search_vector.iter().position(|key| {
            !matches!(key, CalcResult::EmptyCell | CalcResult::EmptyArg) && result_matches(key)
        })
    }
}

fn lookup_approximate_index(target: &CalcResult, keys: &[CalcResult]) -> Option<usize> {
    let positions: Vec<_> = keys
        .iter()
        .enumerate()
        .filter(|(_, key)| {
            matches!(
                (target, key),
                (CalcResult::Number(_), CalcResult::Number(_))
                    | (CalcResult::String(_), CalcResult::String(_))
                    | (CalcResult::Boolean(_), CalcResult::Boolean(_))
            )
        })
        .collect();
    let ascii_target = match target {
        CalcResult::String(text)
            if ascii_word_order::supports(text)
                && positions.iter().all(|(_, key)| match key {
                    CalcResult::String(key) => ascii_word_order::supports(key),
                    _ => false,
                }) =>
        {
            Some(text.as_str())
        }
        _ => None,
    };
    let position = positions
        .partition_point(|(_, key)| match (ascii_target, key) {
            (Some(text), CalcResult::String(key)) => ascii_word_order::compare(key, text).is_le(),
            _ => compare_lookup_values(key, target) <= 0,
        })
        .checked_sub(1)
        .map(|position| positions[position].0);
    if ascii_target.is_some() {
        return position;
    }
    let CalcResult::String(text) = target else {
        return position;
    };

    // Excel sorts fullwidth text alongside ASCII. Ordinal search can miss an
    // exact hit in such a sorted table, even though width distinguishes keys.
    if !width_order_text(text)
        || position.is_some_and(|index| compare_lookup_values(&keys[index], target) == 0)
    {
        return position;
    }
    if text.is_ascii()
        && !positions.iter().any(|(_, key)| {
            matches!(key, CalcResult::String(key) if !key.is_ascii() && key.chars().any(is_fullwidth_ascii))
        })
    {
        return position;
    }
    let exact = positions.iter().rev().find_map(|(index, key)| {
        let CalcResult::String(key) = key else {
            return None;
        };
        key.chars()
            .flat_map(char::to_uppercase)
            .eq(text.chars().flat_map(char::to_uppercase))
            .then_some(*index)
    });
    if exact.is_some()
        && positions
            .iter()
            .all(|(_, key)| matches!(key, CalcResult::String(key) if width_order_text(key)))
    {
        return exact;
    }
    position
}

fn width_order_text(text: &str) -> bool {
    text.chars()
        .all(|c| matches!(c, ' '..='~') || is_fullwidth_ascii(c))
}

fn is_fullwidth_ascii(c: char) -> bool {
    matches!(c, '　' | '！'..='～')
}

fn offset_bounds(origin: i32, offset: f64, extent: f64, limit: i32) -> Option<(i32, i32)> {
    if extent == 0.0 {
        return None;
    }
    let anchor = f64::from(origin) + offset.trunc();
    let endpoint = anchor + extent.trunc() - extent.signum();
    let grid = 1.0..=f64::from(limit);
    if !grid.contains(&anchor) || !grid.contains(&endpoint) {
        return None;
    }
    Some((anchor.min(endpoint) as i32, anchor.max(endpoint) as i32))
}

/// Resolves the effective (row, column) indices for INDEX, where `0` means "the
/// whole row/column" (used to spill an entire row, column or array).
///
/// In the two-argument form `INDEX(array, num)` the single index is interpreted
/// based on the shape of the source: for a single-row source it is a column
/// index (all rows), otherwise it is a row index (all columns — i.e. a whole row
/// for a 2-D source, or a single element for a column vector).
fn index_effective_indices(
    num_rows: usize,
    row_num: usize,
    col_num: usize,
    two_arg: bool,
) -> (usize, usize) {
    if two_arg {
        if num_rows == 1 {
            (0, row_num)
        } else {
            (row_num, 0)
        }
    } else {
        (row_num, col_num)
    }
}

/// Extracts the requested cell, row, column or whole array from `arr`.
/// `row_eff`/`col_eff` of `0` select every row/column respectively. A selection
/// that resolves to a single cell is returned as a scalar; otherwise an array.
fn index_from_array(
    arr: &[Vec<ArrayNode>],
    row_eff: usize,
    col_eff: usize,
    cell: CellReferenceIndex,
) -> CalcResult {
    let num_rows = arr.len();
    let num_cols = arr[0].len();
    if row_eff > num_rows || col_eff > num_cols {
        return CalcResult::Error {
            error: Error::REF,
            origin: cell,
            message: "Wrong reference".to_string(),
        };
    }
    let (row_start, row_end) = if row_eff == 0 {
        (1, num_rows)
    } else {
        (row_eff, row_eff)
    };
    let (col_start, col_end) = if col_eff == 0 {
        (1, num_cols)
    } else {
        (col_eff, col_eff)
    };
    if row_start == row_end && col_start == col_end {
        return array_node_to_calc_result(&arr[row_start - 1][col_start - 1], cell);
    }
    let mut result = Vec::with_capacity(row_end - row_start + 1);
    for r in row_start..=row_end {
        let mut data_row = Vec::with_capacity(col_end - col_start + 1);
        for c in col_start..=col_end {
            data_row.push(arr[r - 1][c - 1].clone());
        }
        result.push(data_row);
    }
    CalcResult::Array(result)
}

impl<'a> Model<'a> {
    /// Materializes a value that is expected to be a vector (a single row or a
    /// single column) into a flat list of values. Accepts both range references
    /// and in-formula array literals. Used by the vector-based lookup functions
    /// (MATCH, LOOKUP). Returns the appropriate error `CalcResult` when the value
    /// is not a vector or not a valid source.
    fn as_vector(
        &mut self,
        value: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<Vec<CalcResult>, CalcResult> {
        match value {
            CalcResult::Range { left, right } => {
                let is_row_vector = if left.row == right.row {
                    false
                } else if left.column == right.column {
                    true
                } else {
                    return Err(CalcResult::Error {
                        error: Error::ERROR,
                        origin: cell,
                        message: "Argument must be a vector".to_string(),
                    });
                };
                Ok(self.prepare_array(&left, &right, is_row_vector))
            }
            CalcResult::Array(array) => {
                // An array is a vector if it is a single row or a single column.
                let is_vector = array.len() == 1 || array.iter().all(|row| row.len() == 1);
                if !is_vector {
                    return Err(CalcResult::Error {
                        error: Error::ERROR,
                        origin: cell,
                        message: "Argument must be a vector".to_string(),
                    });
                }
                Ok(array
                    .iter()
                    .flatten()
                    .map(|node| array_node_to_calc_result(node, cell))
                    .collect())
            }
            error @ CalcResult::Error { .. } => Err(error),
            _ => Err(CalcResult::Error {
                error: Error::NA,
                origin: cell,
                message: "Invalid".to_string(),
            }),
        }
    }

    // INDEX(array, row_num, [column_num])
    // INDEX(range, row_num, [column_num], [area_num])

    pub(crate) fn fn_index(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.index(args, cell, false)
    }

    fn get_reference_position_number(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let value = self.evaluate_node_in_context(node, cell);
        if let CalcResult::String(text) = &value {
            return self.formatted_scalar_number(text).ok_or_else(|| {
                CalcResult::new_error(Error::VALUE, cell, "Expecting number".into())
            });
        }
        self.cast_to_number(value, cell)
    }

    pub(crate) fn index(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        preserve_reference: bool,
    ) -> CalcResult {
        if !(2..=4).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let source = self.with_formula_query_array_caller(Some(cell), |model| {
            model.evaluate_node_with_reference(&args[0], cell)
        });
        match &source {
            CalcResult::Range { left, right } if left.sheet != right.sheet => {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "INDEX does not take a 3-D reference".into(),
                )
            }
            CalcResult::Range { .. }
            | CalcResult::ReferenceUnion(_)
            | CalcResult::Array(_)
            | CalcResult::Number(_) => {}
            CalcResult::Error { .. } => return source,
            _ => {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Expected an array or reference".into(),
                )
            }
        }

        let row_num = match self.get_reference_position_number(&args[1], cell) {
            Ok(number) => floor_integer_argument(number),
            Err(error) => return error,
        };
        let two_arg = args.len() == 2;
        let col_num = if let Some(column) = args.get(2) {
            match self.get_reference_position_number(column, cell) {
                Ok(number) => floor_integer_argument(number),
                Err(error) => return error,
            }
        } else {
            0.0
        };
        let area_num = if let Some(area) = args.get(3) {
            match self.get_reference_position_number(area, cell) {
                Ok(number) => floor_integer_argument(number) as i64,
                Err(error) => return error,
            }
        } else {
            1
        };
        if row_num < 0.0 || col_num < 0.0 {
            return CalcResult::new_error(Error::VALUE, cell, "Argument must be >= 0".into());
        }
        if area_num < 1 {
            return CalcResult::new_error(Error::VALUE, cell, "Argument must be >= 1".into());
        }
        let row_num = row_num as usize;
        let col_num = col_num as usize;
        let area_num = area_num as usize;

        let source = match source {
            CalcResult::ReferenceUnion(areas) => match areas.get(area_num - 1) {
                Some(area) => CalcResult::Range {
                    left: area.left,
                    right: area.right,
                },
                None => return CalcResult::new_error(Error::REF, cell, "Area out of range".into()),
            },
            error @ CalcResult::Error { .. } => return error,
            source if area_num == 1 => source,
            _ => return CalcResult::new_error(Error::REF, cell, "Area out of range".into()),
        };
        match source {
            CalcResult::Range { left, right } => {
                let num_rows = (right.row - left.row + 1) as usize;
                let num_cols = (right.column - left.column + 1) as usize;
                let (row_eff, col_eff) =
                    index_effective_indices(num_rows, row_num, col_num, two_arg);
                if row_eff > num_rows
                    || col_eff > num_cols
                    || (two_arg
                        && num_rows > 1
                        && num_cols > 1
                        && self.is_legacy_array_formula(cell))
                {
                    return CalcResult::Error {
                        error: Error::REF,
                        origin: cell,
                        message: "Wrong reference".to_string(),
                    };
                }
                let (row_start, row_end) = if row_eff == 0 {
                    (left.row, right.row)
                } else {
                    let r = left.row + row_eff as i32 - 1;
                    (r, r)
                };
                let (col_start, col_end) = if col_eff == 0 {
                    (left.column, right.column)
                } else {
                    let c = left.column + col_eff as i32 - 1;
                    (c, c)
                };
                if !preserve_reference && row_start == row_end && col_start == col_end {
                    self.evaluate_cell(CellReferenceIndex {
                        sheet: left.sheet,
                        row: row_start,
                        column: col_start,
                    })
                } else {
                    CalcResult::Range {
                        left: CellReferenceIndex {
                            sheet: left.sheet,
                            row: row_start,
                            column: col_start,
                        },
                        right: CellReferenceIndex {
                            sheet: left.sheet,
                            row: row_end,
                            column: col_end,
                        },
                    }
                }
            }
            CalcResult::Array(arr) => {
                if arr.is_empty() || arr[0].is_empty() {
                    return CalcResult::Error {
                        error: Error::REF,
                        origin: cell,
                        message: "Empty array".to_string(),
                    };
                }
                let (row_eff, col_eff) =
                    index_effective_indices(arr.len(), row_num, col_num, two_arg);
                index_from_array(&arr, row_eff, col_eff, cell)
            }
            value @ CalcResult::Number(_) => {
                if row_num > 1 || col_num > 1 {
                    return CalcResult::new_error(
                        Error::REF,
                        cell,
                        "Index outside the source".into(),
                    );
                }
                value
            }
            error @ CalcResult::Error { .. } => error,
            _ => CalcResult::Error {
                error: Error::VALUE,
                origin: cell,
                message: "Expecting a Range".to_string(),
            },
        }
    }

    pub(crate) fn fn_hlookup(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.table_lookup(args, cell, true)
    }

    pub(crate) fn fn_vlookup(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.table_lookup(args, cell, false)
    }

    fn legacy_lookup_scalar_operand(
        &mut self,
        argument: &Node,
        cell: CellReferenceIndex,
    ) -> (Option<CalcResult>, bool) {
        let (value, referenced) = self.evaluate_operand_with_reference_origin(argument, cell);
        let collection = referenced || matches!(value, CalcResult::Array(_));
        let value = match value {
            CalcResult::Range { left, right } => {
                implicit_intersection(&cell, &Range { left, right })
                    .map(|at| self.evaluate_cell(at))
            }
            CalcResult::Array(values) => values
                .first()
                .and_then(|row| row.first())
                .map(|item| array_node_to_calc_result(item, cell)),
            value => Some(value),
        };
        (value, collection)
    }

    fn table_lookup_index(
        &mut self,
        argument: &Node,
        cell: CellReferenceIndex,
    ) -> Result<Option<i32>, CalcResult> {
        let (value, collection) = self.legacy_lookup_scalar_operand(argument, cell);
        let Some(value) = value else {
            return Ok(None);
        };
        match self.cast_to_localized_argument_number(&value, cell) {
            // Excel rounds up just below an integer before truncating the index.
            Ok(value) => Ok(Some((value + 0.000_000_238_42).floor() as i32)),
            Err(
                error @ CalcResult::Error {
                    error: Error::CIRC, ..
                },
            ) => Err(error),
            // A failed collection conversion is reported only after a key matches.
            Err(_) if collection => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn legacy_lookup_key(
        &mut self,
        argument: &Node,
        cell: CellReferenceIndex,
    ) -> Result<CalcResult, CalcResult> {
        let (value, _) = self.legacy_lookup_scalar_operand(argument, cell);
        match value {
            Some(error @ CalcResult::Error { .. }) => Err(error),
            Some(CalcResult::EmptyCell | CalcResult::EmptyArg) => Ok(CalcResult::Number(0.0)),
            Some(value) => Ok(value),
            None => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected a single lookup value".into(),
            )),
        }
    }

    fn table_lookup(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        horizontal: bool,
    ) -> CalcResult {
        if !(3..=4).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let lookup_value = match self.legacy_lookup_key(&args[0], cell) {
            Ok(target) => target,
            Err(error) => return error,
        };
        let table = match self.evaluate_node_with_reference(&args[1], cell) {
            CalcResult::Range { left, right } => Some(LookupTable::Range { left, right }),
            CalcResult::Array(array) => Some(LookupTable::Array(array)),
            error @ CalcResult::Error { .. } => return error,
            CalcResult::String(text) if self.formatted_scalar_number(&text).is_none() => {
                return CalcResult::new_error(Error::VALUE, cell, "Range expected".into());
            }
            _ => None,
        };
        let index = match self.table_lookup_index(&args[2], cell) {
            Ok(index) => index,
            Err(error) => return error,
        };
        let approximate = if let Some(argument) = args.get(3) {
            let (value, _) = self.legacy_lookup_scalar_operand(argument, cell);
            let Some(value) = value else {
                return CalcResult::new_error(Error::VALUE, cell, "Expected boolean".into());
            };
            match self.cast_to_bool(value, cell) {
                Ok(value) => value,
                Err(error) => return error,
            }
        } else {
            true
        };

        let not_found = CalcResult::new_error(Error::NA, cell, "Not found".into());
        let Some(table) = table else {
            return not_found;
        };
        let (keys, extent) = if horizontal {
            (table.first_row(self, cell), table.rows())
        } else {
            (table.first_column(self, cell), table.columns())
        };
        let Some(position) = lookup_index(&lookup_value, &keys, approximate) else {
            return not_found;
        };

        let Some(index) = index else {
            return CalcResult::new_error(
                Error::REF,
                cell,
                "Invalid index in a reference or array".into(),
            );
        };
        if index < 1 {
            return CalcResult::new_error(Error::VALUE, cell, "Index must be positive".into());
        }
        if index > extent {
            return CalcResult::new_error(Error::REF, cell, "Index outside the table".into());
        }
        if horizontal {
            table.get(self, index - 1, position as i32, cell)
        } else {
            table.get(self, position as i32, index - 1, cell)
        }
    }

    // LOOKUP has two forms:
    //   * Vector form: LOOKUP(lookup_value, lookup_vector, result_vector)
    //     Searches a one-row/one-column `lookup_vector` and returns the value at
    //     the same position in `result_vector`.
    //   * Array form: LOOKUP(lookup_value, array)
    //     If `array` has more columns than rows it searches the first row and
    //     returns from the last row; otherwise it searches the first column and
    //     returns from the last column. (This subsumes the vector case where the
    //     "first" and "last" row/column coincide.)
    // Important: The values being searched must be placed in ascending order:
    // ..., -2, -1, 0, 1, 2, ..., A-Z, FALSE, TRUE;
    // otherwise, LOOKUP might not return the correct value.
    // Uppercase and lowercase text are equivalent.
    // NOTE: Please read the caveat above in binary search
    pub(crate) fn fn_lookup(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let target = match self.legacy_lookup_key(&args[0], cell) {
            Ok(target) => target,
            Err(error) => return error,
        };
        let not_found = CalcResult::new_error(Error::NA, cell, "Not found".into());
        let invalid = CalcResult::new_error(Error::VALUE, cell, "Invalid lookup argument".into());
        let table = match self.evaluate_node_with_reference(&args[1], cell) {
            CalcResult::Range { left, right } => LookupTable::Range { left, right },
            CalcResult::Array(array) => LookupTable::Array(array),
            CalcResult::Number(number) => LookupTable::Array(vec![vec![ArrayNode::Number(number)]]),
            error @ CalcResult::Error { .. } => return error,
            _ => return invalid,
        };
        let horizontal = table.columns() > table.rows();
        let keys = if horizontal {
            table.first_row(self, cell)
        } else {
            table.first_column(self, cell)
        };
        let position = lookup_approximate_index(&target, &keys);
        let result = if let Some(argument) = args.get(2) {
            match self.evaluate_node_with_reference(argument, cell) {
                CalcResult::Range { left, right } => {
                    let Some(index) = position else {
                        return not_found;
                    };
                    // An Excel result reference can extend from its first cell
                    // beyond the declared range. Its own direction determines
                    // which cell to read, including horizontal single cells.
                    let (row, column) = if left.row == right.row {
                        (left.row, left.column + index as i32)
                    } else if left.column == right.column {
                        (left.row + index as i32, left.column)
                    } else {
                        return not_found;
                    };
                    if row > LAST_ROW || column > LAST_COLUMN {
                        CalcResult::EmptyCell
                    } else {
                        self.evaluate_cell(CellReferenceIndex {
                            row,
                            column,
                            sheet: left.sheet,
                        })
                    }
                }
                value @ CalcResult::Array(_) => {
                    let Ok(results) = self.as_vector(value, cell) else {
                        return not_found;
                    };
                    position
                        .and_then(|index| results.into_iter().nth(index))
                        .unwrap_or(not_found)
                }
                value @ CalcResult::Number(_) => {
                    if position == Some(0) {
                        value
                    } else {
                        not_found
                    }
                }
                error @ CalcResult::Error { .. } => return error,
                _ => return invalid,
            }
        } else {
            match position {
                Some(index) if horizontal => table.get(self, table.rows() - 1, index as i32, cell),
                Some(index) => table.get(self, index as i32, table.columns() - 1, cell),
                None => not_found,
            }
        };
        match result {
            CalcResult::EmptyCell | CalcResult::EmptyArg => CalcResult::Number(0.0),
            other => other,
        }
    }

    pub(crate) fn fn_row(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.reference_coordinates(args, cell, true, false)
    }

    pub(crate) fn reference_coordinates(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        by_row: bool,
        intersect: bool,
    ) -> CalcResult {
        if args.len() > 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let coordinate = |reference: CellReferenceIndex| {
            if by_row {
                reference.row
            } else {
                reference.column
            }
        };
        let Some(reference) = args.first() else {
            return CalcResult::Number(coordinate(cell) as f64);
        };
        let (left, right) = match self.evaluate_node_with_reference(reference, cell) {
            CalcResult::Range { left, right } if left.sheet == right.sheet => (left, right),
            CalcResult::ReferenceUnion(_) => {
                return CalcResult::new_error(
                    Error::REF,
                    cell,
                    "Expected a single reference area".into(),
                )
            }
            error @ CalcResult::Error { .. } => return error,
            _ => {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Expected a reference on one worksheet".into(),
                )
            }
        };
        let left = coordinate(left);
        let right = coordinate(right);
        let first = left.min(right);
        let last = left.max(right);
        if intersect || first == last {
            return CalcResult::Number(first as f64);
        }
        let len = (last - first + 1) as usize;
        let (rows, columns) = if by_row { (len, 1) } else { (1, len) };
        if let Some((error, message)) = super::check_array_size(rows, columns) {
            return CalcResult::new_error(error, cell, message);
        }
        let numbers = (first..=last).map(|number| ArrayNode::Number(number as f64));
        CalcResult::Array(if by_row {
            numbers.map(|number| vec![number]).collect()
        } else {
            vec![numbers.collect()]
        })
    }

    // ROWS(range)
    // Returns the number of rows in range
    pub(crate) fn fn_rows(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.array_extent(args, cell, |rows, _| rows)
    }

    fn array_extent(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        pick: fn(usize, usize) -> usize,
    ) -> CalcResult {
        let [node] = args else {
            return CalcResult::new_args_number_error(cell);
        };
        let value = self.with_formula_query_array_caller(Some(cell), |model| {
            model.evaluate_node_with_reference(node, cell)
        });
        match value {
            CalcResult::Range { left, right } if left.sheet == right.sheet => {
                let rows = left.row.abs_diff(right.row) as usize + 1;
                let columns = left.column.abs_diff(right.column) as usize + 1;
                CalcResult::Number(pick(rows, columns) as f64)
            }
            CalcResult::Array(rows) => {
                let columns = rows.first().map_or(0, |row| row.len());
                CalcResult::Number(pick(rows.len(), columns) as f64)
            }
            CalcResult::Number(_) => CalcResult::Number(1.0),
            CalcResult::ReferenceUnion(_) => {
                CalcResult::new_error(Error::REF, cell, "Expected a single reference area".into())
            }
            error @ CalcResult::Error { .. } => error,
            _ => CalcResult::new_error(Error::VALUE, cell, "Expected an array".into()),
        }
    }

    pub(crate) fn fn_column(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.reference_coordinates(args, cell, false, false)
    }

    /// CHOOSE(index_num, value1, [value2], ...)
    /// Uses index_num to return a value from the list of value arguments.
    pub(crate) fn fn_choose(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() < 2 {
            return CalcResult::new_args_number_error(cell);
        }

        let index = match self.evaluate_node_in_context(&args[0], cell) {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            value => value,
        };
        // A scalar selects the whole value or reference without evaluating the other choices.
        match self.as_number_or_array(coerce_choose_index(index), cell) {
            Ok(NumberOrArray::Number(index_num)) => {
                let index_num = index_num as usize;
                if index_num < 1 || index_num > (args.len() - 1) {
                    return CalcResult::new_error(Error::VALUE, cell, "Invalid index".to_string());
                }
                self.evaluate_node_with_reference(&args[index_num], cell)
            }
            Ok(NumberOrArray::Array(index_array)) => {
                self.choose_array(index_array, &args[1..], cell)
            }
            Err(calc_err) => calc_err,
        }
    }

    fn choose_array(
        &mut self,
        index_array: Vec<Vec<ArrayNode>>,
        choices: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        let indices = LookupTable::Array(index_array);
        let choices: Vec<_> = choices
            .iter()
            .map(
                |choice| match self.evaluate_node_with_reference(choice, cell) {
                    CalcResult::Range { left, right } if left.sheet == right.sheet => {
                        LookupTable::Range { left, right }
                    }
                    CalcResult::Array(array) => LookupTable::Array(array),
                    value => LookupTable::Scalar(value),
                },
            )
            .collect();
        // All choices contribute to the shape, even when no index selects one.
        let (rows, columns) = std::iter::once(&indices)
            .chain(&choices)
            .fold((1, 1), |(rows, columns), table| {
                (rows.max(table.rows()), columns.max(table.columns()))
            });
        let (rows, columns) = (rows as usize, columns as usize);
        if let Some((error, message)) = super::check_array_size(rows, columns) {
            return CalcResult::new_error(error, cell, message);
        }

        let mut output = Vec::with_capacity(rows);
        for row in 0..rows {
            let mut elements = Vec::with_capacity(columns);
            for column in 0..columns {
                let index = indices.get_broadcast(self, row, column, cell);
                let result = match self.cast_to_number(coerce_choose_index(index), cell) {
                    Ok(index) => match (index as usize).checked_sub(1).and_then(|i| choices.get(i))
                    {
                        Some(choice) => choice.get_broadcast(self, row, column, cell),
                        None => CalcResult::new_error(Error::VALUE, cell, "Invalid index".into()),
                    },
                    Err(error) => error,
                };
                elements.push(match result {
                    CalcResult::EmptyCell | CalcResult::EmptyArg => ArrayNode::Number(0.0),
                    value => calc_result_to_array_node(value),
                });
            }
            output.push(elements);
        }
        CalcResult::Array(output)
    }

    // COLUMNS(range)
    // Returns the number of columns in range
    pub(crate) fn fn_columns(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.array_extent(args, cell, |_, columns| columns)
    }

    fn indirect_argument(&mut self, node: &Node, cell: CellReferenceIndex) -> CalcResult {
        match self.evaluate_node_in_context(node, cell) {
            CalcResult::Range { left, right } => {
                // Legacy array formulas use the first cell; regular formulas intersect the range.
                let at = if left.sheet == right.sheet && self.is_legacy_array_formula(cell) {
                    Some(left)
                } else {
                    implicit_intersection(&cell, &Range { left, right })
                };
                match at {
                    Some(at) => self.evaluate_cell(at),
                    None => CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "No single-cell intersection".into(),
                    ),
                }
            }
            CalcResult::Array(values) => match values.first().and_then(|row| row.first()) {
                Some(value) => array_node_to_calc_result(value, cell),
                None => CalcResult::new_error(Error::VALUE, cell, "Empty INDIRECT argument".into()),
            },
            value => value,
        }
    }

    // INDIRECT(ref_text, [a1])
    pub(crate) fn fn_indirect(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() > 2 || args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }
        let reference_text = self.indirect_argument(&args[0], cell);
        let mut text = match self.cast_to_string(reference_text, cell) {
            Ok(text) => text,
            Err(error) => return error,
        };
        let use_a1 = match args.get(1) {
            None => true,
            Some(mode) => {
                let mode = self.indirect_argument(mode, cell);
                match self.cast_to_bool(mode, cell) {
                    Ok(value) => value,
                    Err(error) => return error,
                }
            }
        };
        if !indirect::normalize_reference_padding(&mut text) {
            return CalcResult::new_error(Error::REF, cell, "Invalid reference".into());
        }

        let (left, right) = if use_a1 {
            match ParsedReference::parse_reference_formula(
                Some(cell.sheet),
                &text,
                self.locale,
                |name| self.get_sheet_index_by_name(name),
            ) {
                Ok(ParsedReference::CellReference(reference)) => (reference, reference),
                Ok(ParsedReference::Range(left, right)) => (left, right),
                Err(message) => match self.indirect_defined_name(&text, cell) {
                    Some(range) => range,
                    None => return CalcResult::new_error(Error::REF, cell, message),
                },
            }
        } else {
            let range =
                indirect::r1c1_range(&text, cell, |name| self.get_sheet_index_by_name(name))
                    .or_else(|| self.indirect_defined_name(&text, cell));
            match range {
                Some(bounds) => bounds,
                None => return CalcResult::new_error(Error::REF, cell, "Invalid reference".into()),
            }
        };
        if [left, right].iter().any(|reference| {
            !(1..=LAST_ROW).contains(&reference.row)
                || !(1..=LAST_COLUMN).contains(&reference.column)
        }) {
            return CalcResult::new_error(Error::REF, cell, "Invalid reference".into());
        }
        CalcResult::Range {
            left: CellReferenceIndex {
                row: left.row.min(right.row),
                column: left.column.min(right.column),
                ..left
            },
            right: CellReferenceIndex {
                row: left.row.max(right.row),
                column: left.column.max(right.column),
                ..right
            },
        }
    }

    // OFFSET(reference, rows, cols, [height], [width])
    // Returns a reference to a range that is a specified number of rows and columns from a cell or range of cells.
    // The reference that is returned can be a single cell or a range of cells.
    // You can specify the number of rows and the number of columns to be returned.
    pub(crate) fn fn_offset(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let l = args.len();
        if !(3..=5).contains(&l) {
            return CalcResult::new_args_number_error(cell);
        }
        let reference = match self.get_reference(&args[0], cell) {
            Ok(c) => c,
            Err(s) => return s,
        };
        let rows = match self.get_reference_position_number(&args[1], cell) {
            Ok(value) => value,
            Err(error) => return error,
        };
        let columns = match self.get_reference_position_number(&args[2], cell) {
            Ok(value) => value,
            Err(error) => return error,
        };
        let mut extent = |index: usize, default: i32| match args.get(index) {
            None | Some(Node::EmptyArgKind) => Ok(f64::from(default)),
            Some(arg) => self.get_reference_position_number(arg, cell),
        };
        let height = match extent(3, reference.right.row - reference.left.row + 1) {
            Ok(value) => value,
            Err(error) => return error,
        };
        let width = match extent(4, reference.right.column - reference.left.column + 1) {
            Ok(value) => value,
            Err(error) => return error,
        };

        let row_bounds = offset_bounds(reference.left.row, rows, height, LAST_ROW);
        let column_bounds = offset_bounds(reference.left.column, columns, width, LAST_COLUMN);
        let (Some((row_start, row_end)), Some((column_start, column_end))) =
            (row_bounds, column_bounds)
        else {
            return CalcResult::new_error(Error::REF, cell, "Invalid reference".to_string());
        };
        let left = CellReferenceIndex {
            sheet: reference.left.sheet,
            row: row_start,
            column: column_start,
        };
        let right = CellReferenceIndex {
            sheet: reference.right.sheet,
            row: row_end,
            column: column_end,
        };
        CalcResult::Range { left, right }
    }

    // FORMULATEXT(reference)
    // Returns host-provided source text when available, with the canonical
    // English formula as the fallback for engine-only cells.
    pub(crate) fn fn_formulatext(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_formula_query(&args[0], cell, |model, left| {
            if crate::host::cell_look(left.sheet, left.row, left.column)
                .flatten()
                .is_some_and(|look| look.formula_hidden)
            {
                return CalcResult::new_error(
                    Error::NA,
                    cell,
                    "Formula is hidden by worksheet protection".into(),
                );
            }
            let (formula_row, formula_column) =
                model.formula_information_reference(left.sheet, left.row, left.column);
            let formula = model
                .source_formulas
                .get(&(left.sheet, formula_row, formula_column))
                .cloned()
                .or_else(|| {
                    model
                        .get_english_cell_formula(left.sheet, formula_row, formula_column)
                        .ok()
                        .flatten()
                        .map(|formula| {
                            if model
                                .workbook
                                .worksheet(left.sheet)
                                .ok()
                                .is_some_and(|sheet| {
                                    matches!(
                                        sheet.cell(formula_row, formula_column),
                                        Some(crate::types::Cell::ArrayFormula {
                                            kind: crate::types::ArrayKind::Cse,
                                            ..
                                        })
                                    )
                                })
                            {
                                format!("{{{formula}}}")
                            } else {
                                formula
                            }
                        })
                });
            if let Some(f) = formula {
                if f.encode_utf16().count() > 8192 {
                    CalcResult::new_error(Error::NA, cell, "Formula exceeds 8192 characters".into())
                } else {
                    CalcResult::String(f)
                }
            } else {
                CalcResult::Error {
                    error: Error::NA,
                    origin: cell,
                    message: "Reference does not have a formula".to_string(),
                }
            }
        })
    }
}
