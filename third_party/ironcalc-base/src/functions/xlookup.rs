use crate::constants::{LAST_COLUMN, LAST_ROW};
use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, cast::calc_result_to_array_node, expressions::parser::Node,
    expressions::token::Error, model::Model,
};

use super::{
    binary_search::{
        binary_search_descending_or_greater, binary_search_descending_or_smaller,
        binary_search_or_greater, binary_search_or_smaller,
    },
    lookup_and_reference::LookupTable,
    util::{compare_lookup_values, from_wildcard_to_regex, result_matches_regex},
};

#[derive(PartialEq)]
enum SearchMode {
    StartAtFirstItem = 1,
    StartAtLastItem = -1,
    BinarySearchDescending = -2,
    BinarySearchAscending = 2,
}

#[derive(PartialEq)]
enum MatchMode {
    ExactMatchSmaller = -1,
    ExactMatch = 0,
    ExactMatchLarger = 1,
    WildcardMatch = 2,
}

// lookup_value in array, match_mode search_mode
fn linear_search(
    lookup_value: &CalcResult,
    array: &[CalcResult],
    search_mode: SearchMode,
    match_mode: MatchMode,
) -> Option<usize> {
    let length = array.len();

    match match_mode {
        MatchMode::ExactMatch => {
            // exact match
            for l in 0..length {
                let index = if search_mode == SearchMode::StartAtFirstItem {
                    l
                } else {
                    length - l - 1
                };

                let value = &array[index];
                if compare_lookup_values(value, lookup_value) == 0 {
                    return Some(index);
                }
            }
            return None;
        }
        MatchMode::ExactMatchSmaller | MatchMode::ExactMatchLarger => {
            // exact match, if none found return the next smaller/larger item
            let mut found_index = 0;
            let mut approx = None;
            let m_mode = match_mode as i32;
            for l in 0..length {
                let index = if search_mode == SearchMode::StartAtFirstItem {
                    l
                } else {
                    length - l - 1
                };

                let value = &array[index];
                let c = compare_lookup_values(value, lookup_value);
                if c == 0 {
                    return Some(index);
                } else if c == m_mode {
                    match approx {
                        None => {
                            approx = Some(value.clone());
                            found_index = index;
                        }
                        Some(ref p) => {
                            if compare_lookup_values(p, value) == m_mode {
                                approx = Some(value.clone());
                                found_index = index;
                            }
                        }
                    }
                }
            }
            if approx.is_none() {
                return None;
            } else {
                return Some(found_index);
            }
        }
        MatchMode::WildcardMatch => {
            let result_matches: Box<dyn Fn(&CalcResult) -> bool> =
                if let CalcResult::String(s) = &lookup_value {
                    if let Ok(reg) = from_wildcard_to_regex(&s.to_lowercase(), true) {
                        Box::new(move |x| result_matches_regex(x, &reg))
                    } else {
                        Box::new(move |_| false)
                    }
                } else {
                    Box::new(move |x| compare_lookup_values(x, lookup_value) == 0)
                };
            for l in 0..length {
                let index = if search_mode == SearchMode::StartAtFirstItem {
                    l
                } else {
                    length - l - 1
                };
                let value = &array[index];
                if result_matches(value) {
                    return Some(index);
                }
            }
        }
    }
    None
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
        if args.len() < 3 || args.len() > 6 {
            return CalcResult::new_args_number_error(cell);
        }
        let lookup_value = self.evaluate_node_in_context(&args[0], cell);
        if lookup_value.is_error() {
            return lookup_value;
        }
        // Get optional arguments
        let if_not_found = if args.len() >= 4 {
            let v = self.evaluate_node_in_context(&args[3], cell);
            match v {
                CalcResult::EmptyArg => CalcResult::Error {
                    error: Error::NA,
                    origin: cell,
                    message: "Not found".to_string(),
                },
                _ => v,
            }
        } else {
            // default
            CalcResult::Error {
                error: Error::NA,
                origin: cell,
                message: "Not found".to_string(),
            }
        };
        let match_mode = if args.len() >= 5 {
            match self.get_number(&args[4], cell) {
                Ok(c) => match c.floor() as i32 {
                    -1 => MatchMode::ExactMatchSmaller,
                    1 => MatchMode::ExactMatchLarger,
                    0 => MatchMode::ExactMatch,
                    2 => MatchMode::WildcardMatch,
                    _ => {
                        return CalcResult::Error {
                            error: Error::VALUE,
                            origin: cell,
                            message: "Unexpected number".to_string(),
                        };
                    }
                },
                Err(s) => return s,
            }
        } else {
            // default
            MatchMode::ExactMatch
        };
        let search_mode = if args.len() == 6 {
            match self.get_number(&args[5], cell) {
                Ok(c) => match c.floor() as i32 {
                    1 => SearchMode::StartAtFirstItem,
                    -1 => SearchMode::StartAtLastItem,
                    -2 => SearchMode::BinarySearchDescending,
                    2 => SearchMode::BinarySearchAscending,
                    _ => {
                        return CalcResult::Error {
                            error: Error::ERROR,
                            origin: cell,
                            message: "Unexpected number".to_string(),
                        };
                    }
                },
                Err(s) => return s,
            }
        } else {
            // default
            SearchMode::StartAtFirstItem
        };
        let mut lookup = match self.evaluate_node_in_context(&args[1], cell) {
            CalcResult::Range { left, right } => LookupTable::Range { left, right },
            CalcResult::Array(rows) => LookupTable::Array(rows),
            error @ CalcResult::Error { .. } => return error,
            _ => return CalcResult::new_error(Error::NA, cell, "Range or array expected".into()),
        };
        let (lookup_rows, lookup_columns) = (lookup.rows(), lookup.columns());
        if lookup_rows <= 0
            || lookup_columns <= 0
            || (lookup_rows > 1 && lookup_columns > 1)
            || !rectangular(&lookup)
        {
            let error = if matches!(lookup, LookupTable::Range { .. }) {
                Error::ERROR
            } else {
                Error::VALUE
            };
            return CalcResult::new_error(error, cell, "Lookup array must be a vector".into());
        }

        let output = match self.evaluate_node_in_context(&args[2], cell) {
            CalcResult::Range { left, right } => LookupTable::Range { left, right },
            CalcResult::Array(rows) => LookupTable::Array(rows),
            error @ CalcResult::Error { .. } => return error,
            _ => {
                return CalcResult::new_error(Error::VALUE, cell, "Range or array expected".into())
            }
        };
        let (return_rows, return_columns) = (output.rows(), output.columns());
        let vertical =
            lookup_columns == 1 && (lookup_rows > 1 || (return_rows == 1 && return_columns > 1));
        if return_rows <= 0
            || return_columns <= 0
            || !rectangular(&output)
            || (vertical && return_rows != lookup_rows)
            || (!vertical && return_columns != lookup_columns)
        {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "Lookup and return arrays must have the same length along the lookup axis".into(),
            );
        }
        let wrap_scalar =
            matches!(lookup, LookupTable::Array(_)) || matches!(output, LookupTable::Array(_));

        if let LookupTable::Range { left, right } = &mut lookup {
            let whole_column = left.row == 1 && right.row == LAST_ROW;
            let whole_row = left.column == 1 && right.column == LAST_COLUMN;
            if whole_column || whole_row {
                let sheet = match self.workbook.worksheet(left.sheet) {
                    Ok(sheet) => sheet,
                    Err(_) => {
                        return CalcResult::new_error(
                            Error::ERROR,
                            cell,
                            format!("Invalid worksheet index: '{}'", left.sheet),
                        );
                    }
                };
                if whole_column {
                    right.row = sheet.dimension().max_row;
                }
                if whole_row {
                    right.column = sheet.dimension().max_column;
                }
            }
        }
        let lookup_length = if vertical {
            lookup.rows()
        } else {
            lookup.columns()
        };
        let keys: Vec<_> = (0..lookup_length)
            .map(|i| {
                let (row, column) = if vertical { (i, 0) } else { (0, i) };
                lookup.get(self, row, column, cell)
            })
            .collect();
        let index = match find_index(&lookup_value, &keys, search_mode, match_mode, cell) {
            Ok(Some(index)) => index as i32,
            Ok(None) => return array_scalar(if_not_found, wrap_scalar),
            Err(error) => return error,
        };

        let (row, column, height, width) = if vertical {
            (index, 0, 1, return_columns)
        } else {
            (0, index, return_rows, 1)
        };
        if height == 1 && width == 1 {
            return array_scalar(output.get(self, row, column, cell), wrap_scalar);
        }
        if let Some((error, message)) = super::check_array_size(height as usize, width as usize) {
            return CalcResult::new_error(error, cell, message);
        }
        CalcResult::Array(
            (row..row + height)
                .map(|r| {
                    (column..column + width)
                        .map(|c| calc_result_to_array_node(output.get(self, r, c, cell)))
                        .collect()
                })
                .collect(),
        )
    }
}

fn rectangular(table: &LookupTable) -> bool {
    match table {
        LookupTable::Range { .. } => true,
        LookupTable::Array(rows) => rows.iter().all(|row| row.len() == table.columns() as usize),
    }
}

fn array_scalar(value: CalcResult, wrap_scalar: bool) -> CalcResult {
    if wrap_scalar
        && matches!(
            value,
            CalcResult::Number(_)
                | CalcResult::String(_)
                | CalcResult::Boolean(_)
                | CalcResult::EmptyCell
                | CalcResult::EmptyArg
        )
    {
        CalcResult::Array(vec![vec![calc_result_to_array_node(value)]])
    } else {
        value
    }
}

fn find_index(
    lookup_value: &CalcResult,
    keys: &[CalcResult],
    search_mode: SearchMode,
    match_mode: MatchMode,
    cell: CellReferenceIndex,
) -> Result<Option<usize>, CalcResult> {
    if matches!(
        search_mode,
        SearchMode::StartAtFirstItem | SearchMode::StartAtLastItem
    ) {
        return Ok(linear_search(lookup_value, keys, search_mode, match_mode));
    }
    if keys.is_empty() {
        return Ok(None);
    }
    let index = match (search_mode, &match_mode) {
        (SearchMode::BinarySearchAscending, MatchMode::ExactMatchLarger) => {
            binary_search_or_greater(lookup_value, keys)
        }
        (SearchMode::BinarySearchDescending, MatchMode::ExactMatchLarger) => {
            binary_search_descending_or_greater(lookup_value, keys)
        }
        (SearchMode::BinarySearchAscending, _) => binary_search_or_smaller(lookup_value, keys),
        (SearchMode::BinarySearchDescending, _) => {
            binary_search_descending_or_smaller(lookup_value, keys)
        }
        _ => unreachable!(),
    };
    match (index, match_mode) {
        (None, _) => Ok(None),
        (Some(_), MatchMode::WildcardMatch) => Err(CalcResult::new_error(
            Error::VALUE,
            cell,
            "Cannot use wildcard in binary search".into(),
        )),
        (Some(index), MatchMode::ExactMatch)
            if compare_lookup_values(&keys[index as usize], lookup_value) != 0 =>
        {
            Ok(None)
        }
        (Some(index), _) => Ok(Some(index as usize)),
    }
}
