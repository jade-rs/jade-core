use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::{
    calc_result::CalcResult,
    cast::array_node_to_string,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    model::Model,
};

use super::util::compare_values;

/// Compare two sort keys following Excel's rules:
///   Numbers < Strings < Booleans < Errors < Empty cells
/// Empty cells always sort last regardless of ascending/descending.
fn sort_key_cmp(
    a: &ArrayNode,
    b: &ArrayNode,
    ascending: bool,
    cell: CellReferenceIndex,
) -> Ordering {
    let a_empty = matches!(a, ArrayNode::Empty);
    let b_empty = matches!(b, ArrayNode::Empty);
    match (a_empty, b_empty) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            let key_a = array_node_to_calc_result(a, cell);
            let key_b = array_node_to_calc_result(b, cell);
            let cmp = compare_values(&key_a, &key_b);
            if ascending {
                cmp.cmp(&0)
            } else {
                0.cmp(&cmp)
            }
        }
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn array_node_to_calc_result(node: &ArrayNode, cell: CellReferenceIndex) -> CalcResult {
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

fn calc_result_to_array_node(result: CalcResult) -> ArrayNode {
    match result {
        CalcResult::Number(n) => ArrayNode::Number(n),
        CalcResult::Boolean(b) => ArrayNode::Boolean(b),
        CalcResult::String(s) => ArrayNode::String(s),
        CalcResult::Error { error, .. } => ArrayNode::Error(error),
        CalcResult::EmptyCell | CalcResult::EmptyArg => ArrayNode::Empty,
        _ => ArrayNode::Error(Error::VALUE),
    }
}

/// A hashable, equality-normalised representation of a single cell value.
/// Strings are uppercased (matching case-insensitive array_nodes_equal).
/// Numbers use bit-level identity (f64::to_bits), which is exact for all
/// values that actually appear in spreadsheet cells.
#[derive(Hash, Eq, PartialEq)]
enum CellKey {
    Number(u64),
    Boolean(bool),
    Str(String),
    Error(u8),
    Empty,
}

fn cell_key(node: &ArrayNode) -> CellKey {
    match node {
        ArrayNode::Number(n) => CellKey::Number(n.to_bits()),
        ArrayNode::Boolean(b) => CellKey::Boolean(*b),
        ArrayNode::String(s) => CellKey::Str(s.to_uppercase()),
        ArrayNode::Error(e) => CellKey::Error(error_discriminant(e)),
        ArrayNode::Empty => CellKey::Empty,
    }
}

fn error_discriminant(e: &crate::expressions::token::Error) -> u8 {
    use crate::expressions::token::Error;
    match e {
        Error::REF => 0,
        Error::NAME => 1,
        Error::VALUE => 2,
        Error::DIV => 3,
        Error::NA => 4,
        Error::NUM => 5,
        Error::ERROR => 6,
        Error::NIMPL => 7,
        Error::SPILL => 8,
        Error::CALC => 9,
        Error::CIRC => 10,
        Error::NULL => 11,
    }
}

fn row_key(row: &[ArrayNode]) -> Vec<CellKey> {
    row.iter().map(cell_key).collect()
}

fn unique_cell_key(node: &ArrayNode) -> CellKey {
    match node {
        ArrayNode::String(text) => CellKey::Str(super::japanese::unique_text_key(text)),
        _ => cell_key(node),
    }
}

fn unique_indices(data: &[Vec<ArrayNode>], by_col: bool, exactly_once: bool) -> Vec<usize> {
    let count = if by_col { data[0].len() } else { data.len() };
    let key = |index: usize| -> Vec<CellKey> {
        if by_col {
            data.iter()
                .map(|row| unique_cell_key(&row[index]))
                .collect()
        } else {
            data[index].iter().map(unique_cell_key).collect()
        }
    };
    if exactly_once {
        let mut counts = HashMap::with_capacity(count);
        for index in 0..count {
            *counts.entry(key(index)).or_insert(0) += 1;
        }
        (0..count)
            .filter(|&index| counts[&key(index)] == 1)
            .collect()
    } else {
        let mut seen = HashSet::with_capacity(count);
        (0..count)
            .filter(|&index| seen.insert(key(index)))
            .collect()
    }
}

impl<'a> Model<'a> {
    /// Evaluate a node and convert the result to a 2-D array of ArrayNodes.
    /// Handles Range references, inline Arrays, and scalar values.
    pub(crate) fn eval_to_array(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<Vec<Vec<ArrayNode>>, CalcResult> {
        let result = self.evaluate_node_in_context(node, cell);
        self.array_from_result(result, cell)
    }

    pub(crate) fn array_from_result(
        &mut self,
        result: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<Vec<Vec<ArrayNode>>, CalcResult> {
        match result {
            CalcResult::Range { left, right } => Ok(self.evaluate_range(left, right)),
            CalcResult::Array(arr) => Ok(arr),
            CalcResult::Number(n) => Ok(vec![vec![ArrayNode::Number(n)]]),
            CalcResult::Boolean(b) => Ok(vec![vec![ArrayNode::Boolean(b)]]),
            CalcResult::String(s) => Ok(vec![vec![ArrayNode::String(s)]]),
            CalcResult::EmptyCell | CalcResult::EmptyArg => Ok(vec![vec![ArrayNode::Number(0.0)]]),
            err @ CalcResult::Error { .. } => Err(err),
            CalcResult::ReferenceUnion(_) => Err(CalcResult::reference_union_value_error(cell)),
            CalcResult::Lambda(_) => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "LAMBDA cannot be used as an array".to_string(),
            )),
        }
    }

    // ── SORT ──────────────────────────────────────────────────────────────────

    /// `=SORT(array, [sort_index], [sort_order], [by_col])`
    pub(crate) fn fn_sort(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() || args.len() > 4 {
            return CalcResult::new_args_number_error(cell);
        }
        self.sort_array(args, cell).unwrap_or_else(|error| error)
    }

    fn sort_array(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> Result<CalcResult, CalcResult> {
        let source = self.evaluate_node_in_context(&args[0], cell);
        let data = match source {
            CalcResult::EmptyCell => vec![vec![ArrayNode::Empty]],
            source => self.array_from_result(source, cell)?,
        };
        if data.is_empty() || data[0].is_empty() {
            return Ok(CalcResult::Array(vec![]));
        }

        let indices = self.sort_option_values(args.get(1), cell)?;
        let orders = self.sort_option_values(args.get(2), cell)?;
        if orders.len() != 1 && orders.len() != indices.len() {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "SORT needs one order or an order for each sort index".to_string(),
            ));
        }
        let sort_orders = orders
            .into_iter()
            .map(|order| match order.floor() as i32 {
                1 => Ok(true),
                -1 => Ok(false),
                _ => Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "SORT order must be 1 or -1".to_string(),
                )),
            })
            .collect::<Result<Vec<_>, _>>()?;

        let sort_keys = indices
            .into_iter()
            .zip(sort_orders.into_iter().cycle())
            .map(|(index, ascending)| {
                (index as usize)
                    .checked_sub(1)
                    .map(|index| (index, ascending))
                    .ok_or_else(|| {
                        CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "SORT index is outside the array".to_string(),
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let last_key = sort_keys.iter().map(|&(index, _)| index).max().unwrap_or(0);
        let sort_positions = |by_col| {
            let (item_count, key_count) = if by_col {
                (data[0].len(), data.len())
            } else {
                (data.len(), data[0].len())
            };
            if last_key >= key_count {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "SORT index is outside the array".to_string(),
                ));
            }
            let mut positions = (0..item_count).collect::<Vec<_>>();
            positions.sort_by(|&a, &b| {
                for &(key, ascending) in &sort_keys {
                    let (first, second) = if by_col {
                        (&data[key][a], &data[key][b])
                    } else {
                        (&data[a][key], &data[b][key])
                    };
                    let order = sort_key_cmp(first, second, ascending, cell);
                    if order != Ordering::Equal {
                        return order;
                    }
                }
                Ordering::Equal
            });
            Ok(positions)
        };

        let by_col = self.evaluate_sort_argument(args.get(3), cell);
        let by_col = match by_col {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            CalcResult::Range { left, right } => {
                let rows = (right.row - left.row + 1) as usize;
                let columns = (right.column - left.column + 1) as usize;
                if let Some((error, message)) = super::check_array_size(rows, columns) {
                    return Err(CalcResult::new_error(error, cell, message));
                }
                CalcResult::Array(self.evaluate_range(left, right))
            }
            value => value,
        };
        if let CalcResult::Array(controls) = by_col {
            // Excel retains control errors and returns the top-left sorted value in the
            // first successful position. Other positions have no nested array result.
            let mut returned_value = false;
            let result = controls
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|control| {
                            let control = array_node_to_calc_result(control, cell);
                            let by_col = match self.cast_to_bool(control, cell) {
                                Ok(by_col) if !returned_value => by_col,
                                Ok(_) => return ArrayNode::Error(Error::VALUE),
                                Err(error) => return calc_result_to_array_node(error),
                            };
                            match sort_positions(by_col) {
                                Ok(positions) => {
                                    returned_value = true;
                                    if by_col {
                                        data[0][positions[0]].clone()
                                    } else {
                                        data[positions[0]][0].clone()
                                    }
                                }
                                Err(error) => calc_result_to_array_node(error),
                            }
                        })
                        .collect()
                })
                .collect();
            return Ok(CalcResult::Array(result));
        }

        let by_col = self.cast_to_bool(by_col, cell)?;
        let positions = sort_positions(by_col)?;
        let sorted = if by_col {
            data.iter()
                .map(|row| positions.iter().map(|&index| row[index].clone()).collect())
                .collect()
        } else {
            positions.iter().map(|&index| data[index].clone()).collect()
        };
        Ok(CalcResult::Array(sorted))
    }

    fn evaluate_sort_argument(
        &mut self,
        arg: Option<&Node>,
        cell: CellReferenceIndex,
    ) -> CalcResult {
        arg.map_or(CalcResult::EmptyArg, |node| {
            self.evaluate_node_in_context(node, cell)
        })
    }

    fn sort_option_values(
        &mut self,
        arg: Option<&Node>,
        cell: CellReferenceIndex,
    ) -> Result<Vec<f64>, CalcResult> {
        let value = self.evaluate_sort_argument(arg, cell);
        if matches!(value, CalcResult::EmptyArg) {
            return Ok(vec![1.0]);
        }
        self.sort_vector_array(
            value,
            "SORT index and order must be scalars or one-dimensional vectors",
            cell,
        )?
        .iter()
        .flatten()
        .map(|node| self.cast_to_number(array_node_to_calc_result(node, cell), cell))
        .collect()
    }

    fn sort_vector_array(
        &mut self,
        value: CalcResult,
        invalid_shape: &str,
        cell: CellReferenceIndex,
    ) -> Result<Vec<Vec<ArrayNode>>, CalcResult> {
        let shape_error = || CalcResult::new_error(Error::VALUE, cell, invalid_shape.to_string());
        if let CalcResult::Range { left, right } = &value {
            if left.sheet != right.sheet || left.row != right.row && left.column != right.column {
                return Err(shape_error());
            }
            let rows = (right.row - left.row + 1) as usize;
            let columns = (right.column - left.column + 1) as usize;
            if let Some((error, message)) = super::check_array_size(rows, columns) {
                return Err(CalcResult::new_error(error, cell, message));
            }
        }
        let array = self.array_from_result(value, cell)?;
        if array.first().is_none_or(Vec::is_empty) || array.len() > 1 && array[0].len() > 1 {
            return Err(shape_error());
        }
        Ok(array)
    }

    // ── SORTBY ────────────────────────────────────────────────────────────────

    /// `=SORTBY(array, by_array1, [sort_order1], [by_array2, sort_order2], ...)`
    ///
    /// Sorts array rows by column-vector keys or columns by row-vector keys.
    pub(crate) fn fn_sortby(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let n = args.len();
        // Valid: 2, 3, 5, 7, ... (n==2 || n==3 || n>=5 with odd count)
        if n < 2 || (n > 3 && n.is_multiple_of(2)) {
            return CalcResult::new_args_number_error(cell);
        }

        let data = match self.eval_to_array(&args[0], cell) {
            Ok(d) => d,
            Err(e) => return e,
        };

        if data.is_empty() || data[0].is_empty() {
            return CalcResult::Array(vec![]);
        }

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Axis {
            Rows,
            Columns,
        }

        let mut axis = None;
        let mut sort_keys: Vec<(Vec<ArrayNode>, bool)> = Vec::new();
        for pair in args[1..].chunks(2) {
            let key = match self.eval_to_array(&pair[0], cell) {
                Ok(d) => d,
                Err(e) => return e,
            };
            let key_axis = if key.len() == data.len() && key.iter().all(|row| row.len() == 1) {
                Axis::Rows
            } else if key.len() == 1 && key[0].len() == data[0].len() {
                Axis::Columns
            } else {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "by_array must be a vector matching a dimension of array".to_string(),
                );
            };
            if axis
                .replace(key_axis)
                .is_some_and(|previous| previous != key_axis)
            {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "by_arrays must sort the same dimension".to_string(),
                );
            }

            let order = pair.get(1).map_or(CalcResult::EmptyArg, |arg| {
                self.evaluate_node_in_context(arg, cell)
            });
            let ascending = match order {
                CalcResult::EmptyArg => true,
                value => match self.cast_to_number(value, cell).map(|n| n as i32) {
                    Ok(1) => true,
                    Ok(-1) => false,
                    Ok(_) => {
                        return CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "sort_order must be 1 or -1".to_string(),
                        );
                    }
                    Err(e) => return e,
                },
            };
            sort_keys.push((key.into_iter().flatten().collect(), ascending));
        }

        let mut indices: Vec<usize> = (0..sort_keys[0].0.len()).collect();
        indices.sort_by(|&a, &b| {
            for (keys, ascending) in &sort_keys {
                let ord = sort_key_cmp(&keys[a], &keys[b], *ascending, cell);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            Ordering::Equal
        });

        if axis == Some(Axis::Columns) {
            CalcResult::Array(
                data.iter()
                    .map(|row| indices.iter().map(|&c| row[c].clone()).collect())
                    .collect(),
            )
        } else {
            CalcResult::Array(indices.iter().map(|&r| data[r].clone()).collect())
        }
    }

    // ── UNIQUE ────────────────────────────────────────────────────────────────

    /// `=UNIQUE(array, [by_col], [exactly_once])`
    ///
    /// Returns the unique rows (or columns) from array.
    ///   * by_col       – FALSE = deduplicate rows, TRUE = deduplicate columns (default FALSE)
    ///   * exactly_once – FALSE = return one copy of every distinct value (default)
    ///     TRUE  = return only rows/columns that appear exactly once
    pub(crate) fn fn_unique(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() || args.len() > 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let data = match self.evaluate_node_in_context(&args[0], cell) {
            CalcResult::EmptyCell | CalcResult::EmptyArg => Ok(vec![vec![ArrayNode::Empty]]),
            value => self.array_from_result(value, cell),
        };
        if data
            .as_ref()
            .is_ok_and(|data| data.first().is_none_or(Vec::is_empty))
        {
            return CalcResult::Array(vec![]);
        }

        let mut used_controls = false;
        let mut selection = None;
        let first = self.map_scalar_arguments(&args[1..], cell, |model, values| {
            let data = match &data {
                Ok(data) => data,
                Err(error) => return error.clone(),
            };
            let mut controls = [false; 2];
            for (control, value) in controls.iter_mut().zip(values) {
                *control = match model.cast_to_bool(value.clone(), cell) {
                    Ok(value) => value,
                    Err(error) => return error,
                };
            }

            // When options spill, only the first valid slot gets a UNIQUE result.
            if used_controls {
                return CalcResult::EmptyCell;
            }
            used_controls = true;
            let [by_col, exactly_once] = controls;
            let indices = unique_indices(data, by_col, exactly_once);
            let Some(&index) = indices.first() else {
                return CalcResult::new_error(Error::CALC, cell, "UNIQUE found no matches".into());
            };
            let first = if by_col {
                &data[0][index]
            } else {
                &data[index][0]
            };
            selection = Some((by_col, indices));
            array_node_to_calc_result(first, cell)
        });
        if matches!(first, CalcResult::Array(_)) {
            return first;
        }
        let (Ok(mut data), Some((by_col, indices))) = (data, selection) else {
            return first;
        };

        let result = if by_col {
            data.iter_mut()
                .map(|row| {
                    indices
                        .iter()
                        .map(|&index| std::mem::replace(&mut row[index], ArrayNode::Empty))
                        .collect()
                })
                .collect()
        } else {
            indices
                .into_iter()
                .map(|index| std::mem::take(&mut data[index]))
                .collect()
        };
        CalcResult::Array(result)
    }

    // ── FILTER ────────────────────────────────────────────────────────────────

    /// `=FILTER(array, include, [if_empty])`
    ///
    /// A column mask selects rows and a row mask selects columns.
    /// Returns if_empty, or #CALC! when omitted, if no entries match.
    pub(crate) fn fn_filter(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() < 2 || args.len() > 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let data = match self.eval_to_array(&args[0], cell) {
            Ok(d) => d,
            Err(e) => return e,
        };

        if data.is_empty() || data[0].is_empty() {
            return CalcResult::Array(vec![]);
        }

        let num_rows = data.len();
        let num_cols = data[0].len();

        let include = self.evaluate_node_in_context(&args[1], cell);
        if matches!(include, CalcResult::EmptyArg) {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "FILTER requires an include argument".to_string(),
            );
        }
        let include = match self.array_from_result(include, cell) {
            Ok(d) => d,
            Err(e) => return e,
        };

        let filter_rows = if include.len() == num_rows && include.iter().all(|row| row.len() == 1) {
            true
        } else if matches!(include.as_slice(), [row] if row.len() == num_cols) {
            false
        } else {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "include array dimensions must match array rows or columns".to_string(),
            );
        };
        let include_flat = match include
            .iter()
            .flatten()
            .map(|node| self.cast_to_bool(array_node_to_calc_result(node, cell), cell))
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(mask) => mask,
            Err(error) => return error,
        };

        let filtered: Vec<Vec<ArrayNode>> = if filter_rows {
            data.into_iter()
                .enumerate()
                .filter_map(|(i, row)| if include_flat[i] { Some(row) } else { None })
                .collect()
        } else {
            let col_indices: Vec<usize> = include_flat
                .iter()
                .enumerate()
                .filter_map(|(i, &keep)| if keep { Some(i) } else { None })
                .collect();
            data.iter()
                .map(|row| col_indices.iter().map(|&c| row[c].clone()).collect())
                .collect()
        };

        let is_empty_result = filtered.is_empty() || filtered.first().is_none_or(|r| r.is_empty());

        if is_empty_result {
            let mut value = args.get(2).map_or(CalcResult::EmptyArg, |fallback| {
                self.evaluate_node_in_context(fallback, cell)
            });
            if matches!(value, CalcResult::EmptyArg) {
                return CalcResult::new_error(
                    Error::CALC,
                    cell,
                    "No data returned by FILTER".to_string(),
                );
            }
            if let CalcResult::Range { left, right } = value {
                if left.sheet != right.sheet {
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "FILTER if_empty must refer to a single sheet".to_string(),
                    );
                }
                if left == right {
                    value = self.evaluate_cell(left);
                } else {
                    let rows = (i64::from(right.row) - i64::from(left.row) + 1).max(0) as usize;
                    let cols =
                        (i64::from(right.column) - i64::from(left.column) + 1).max(0) as usize;
                    if let Some((error, message)) = super::check_array_size(rows, cols) {
                        return CalcResult::new_error(error, cell, message);
                    }
                    return CalcResult::Array(self.evaluate_range(left, right));
                }
            }
            if matches!(value, CalcResult::EmptyCell) {
                CalcResult::Number(0.0)
            } else {
                value
            }
        } else {
            CalcResult::Array(filtered)
        }
    }
}

// ── GROUPBY ───────────────────────────────────────────────────────────────────

/// A blank in a report GROUPBY or PIVOTBY lays out: an empty string, as a
/// spilled empty value would read as 0.
fn blank() -> ArrayNode {
    ArrayNode::String(String::new())
}

impl<'a> Model<'a> {
    fn report_filter(
        &mut self,
        filter: Option<&Node>,
        row_count: usize,
        first_data_row: usize,
        cell: CellReferenceIndex,
    ) -> Result<Option<Vec<bool>>, CalcResult> {
        let Some(filter) = filter else {
            return Ok(None);
        };
        let invalid = || {
            CalcResult::new_error(
                Error::VALUE,
                cell,
                "filter_array must have one logical value per row".to_string(),
            )
        };
        let value = self.evaluate_node_in_context(filter, cell);
        let rows = match value {
            CalcResult::EmptyArg => return Ok(None),
            error @ CalcResult::Error { .. } => return Err(error),
            CalcResult::Array(_) | CalcResult::Range { .. } => {
                self.array_from_result(value, cell)?
            }
            scalar => {
                let keep = self.cast_to_bool(scalar, cell).map_err(|_| invalid())?;
                return Ok((!keep).then(|| vec![false; row_count]));
            }
        };
        if rows.len() != row_count || rows.iter().any(|row| row.len() != 1) {
            return Err(invalid());
        }
        let mut mask = vec![false; first_data_row];
        for row in rows.iter().skip(first_data_row) {
            let value = array_node_to_calc_result(&row[0], cell);
            mask.push(self.cast_to_bool(value, cell).map_err(|_| invalid())?);
        }
        Ok(Some(mask))
    }

    fn groupby_sort_columns(
        &mut self,
        option: Option<&Node>,
        key_width: usize,
        value_width: usize,
        cell: CellReferenceIndex,
    ) -> Result<Vec<(usize, bool)>, CalcResult> {
        let invalid = || {
            CalcResult::new_error(
                Error::VALUE,
                cell,
                "sort_order must identify a field or value column or distinct field columns"
                    .to_string(),
            )
        };
        let orders = match self.evaluate_sort_argument(option, cell) {
            CalcResult::EmptyArg | CalcResult::EmptyCell => vec![1.0],
            array @ (CalcResult::Array(_) | CalcResult::Range { .. }) => self
                .sort_vector_array(
                    array,
                    "sort_order must be a scalar or one-dimensional vector",
                    cell,
                )?
                .into_iter()
                .flatten()
                .map(|item| match item {
                    ArrayNode::Number(order) => Ok(order),
                    _ => Err(invalid()),
                })
                .collect::<Result<Vec<_>, _>>()?,
            scalar => vec![self.cast_to_number(scalar, cell)?],
        };
        let width = if orders.len() == 1 {
            key_width + value_width
        } else {
            key_width
        };
        let mut columns = Vec::with_capacity(orders.len());
        for order in orders {
            let index = order.abs();
            if index.fract() != 0.0 || !(1.0..=width as f64).contains(&index) {
                return Err(invalid());
            }
            let column = index as usize - 1;
            if columns.iter().any(|&(previous, _)| previous == column) {
                return Err(invalid());
            }
            columns.push((column, order > 0.0));
        }
        Ok(columns)
    }

    /// `=GROUPBY(row_fields, values, function, [field_headers], [total_depth],
    /// [sort_order], [filter_array], [field_relationship])`
    ///
    /// One row per distinct value of `row_fields`, each with `function`
    /// applied to that group's `values`, column by column; a grand total.
    ///   * function      – a LAMBDA, or a function by name, as `SUM`
    ///   * field_headers – automatic by default, 0 none, 1 headers hidden, 2 generated, 3 shown
    ///   * total_depth   – 1 a grand total at the bottom (default), 0 none,
    ///     -1 at the top; 2 and more (or -2 and less) subtotals too, after (or
    ///     before) each run of the first keys, one level per step
    ///   * sort_order    – the column sorted by, 1 the first (default);
    ///     negative descending
    ///   * filter_array  – TRUE for the rows to group
    ///   * field_relationship – 0 hierarchy (default), 1 table with grand
    ///     totals but without subtotals
    pub(crate) fn fn_groupby(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() < 3 || args.len() > 8 {
            return CalcResult::new_args_number_error(cell);
        }
        let fields = match self.eval_to_array(&args[0], cell) {
            Ok(array) => array,
            Err(error) => return error,
        };
        let values = match self.eval_to_array(&args[1], cell) {
            Ok(array) => array,
            Err(error) => return error,
        };
        if fields.is_empty() || fields.len() != values.len() {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "row_fields and values must have as many rows".to_string(),
            );
        }
        let key_width = fields[0].len();
        let value_width = values[0].len();
        let headers = match self.report_field_headers(args.get(3), &values, cell) {
            Ok(headers) => headers,
            Err(error) => return error,
        };
        let mut option = |index: usize, default: f64| -> Result<f64, CalcResult> {
            if index >= args.len() {
                return Ok(default);
            }
            match self.evaluate_node_in_context(&args[index], cell) {
                CalcResult::EmptyArg | CalcResult::EmptyCell => Ok(default),
                _ => self.get_number(&args[index], cell),
            }
        };
        let total = match option(4, 1.0) {
            Ok(n) => n,
            Err(error) => return error,
        };
        let relationship = match option(7, 0.0) {
            Ok(n) => n,
            Err(error) => return error,
        };
        if relationship != 0.0 && relationship != 1.0 {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "field_relationship must be 0 or 1".to_string(),
            );
        }
        if total.fract() != 0.0
            || total.abs() > key_width as f64
            || relationship == 1.0 && total.abs() > 1.0
        {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "total_depth is not valid for these fields".to_string(),
            );
        }
        let mut sort_columns =
            match self.groupby_sort_columns(args.get(5), key_width, value_width, cell) {
                Ok(columns) => columns,
                Err(error) => return error,
            };
        let total = total as i64;
        let has_headers = headers == 1 || headers == 3;
        let first = usize::from(has_headers);
        let filter = match self.report_filter(args.get(6), fields.len(), first, cell) {
            Ok(mask) => mask,
            Err(error) => return error,
        };

        // The groups, in the order they first come.
        let mut index: HashMap<Vec<CellKey>, usize> = HashMap::new();
        let mut groups: Vec<(Vec<ArrayNode>, Vec<usize>)> = Vec::new();
        let mut all = Vec::new();
        for row in first..fields.len() {
            if filter.as_ref().is_some_and(|keep| !keep[row]) {
                continue;
            }
            all.push(row);
            let key = row_key(&fields[row]);
            match index.get(&key) {
                Some(&at) => groups[at].1.push(row),
                None => {
                    index.insert(key, groups.len());
                    groups.push((fields[row].clone(), vec![row]));
                }
            }
        }
        if groups.is_empty() {
            return CalcResult::new_error(Error::VALUE, cell, "nothing to group".to_string());
        }
        // A function of two arguments measures each group against the grand total.
        let aggregate_column = |model: &mut Self, rows: &[usize], column: usize| -> ArrayNode {
            let pick = |rows: &[usize]| -> Vec<ArrayNode> {
                rows.iter()
                    .map(|row| {
                        values[*row]
                            .get(column)
                            .cloned()
                            .unwrap_or(ArrayNode::Empty)
                    })
                    .collect()
            };
            model.groupby_apply(&args[2], pick(rows), pick(&all), cell)
        };
        let (first_column, ascending) = sort_columns[0];
        let measure = first_column.checked_sub(key_width);
        let hierarchical = relationship == 0.0;
        let mut sort_totals = HashMap::new();
        if let Some(column) = measure.filter(|_| hierarchical) {
            // Rank siblings by their aggregate at each level, even when the
            // parent totals are hidden by total_depth.
            sort_keys_by_total(
                &mut groups,
                ascending,
                key_width.saturating_sub(1),
                cell,
                |depth, rows| {
                    let summary = aggregate_column(self, rows, column);
                    sort_totals.insert((depth, rows[0]), summary.clone());
                    summary
                },
            );
        }
        let mut aggregate = |model: &mut Self, rows: &[usize], depth: usize| -> Vec<ArrayNode> {
            let sort_total = sort_totals.remove(&(depth, rows[0]));
            (0..value_width)
                .map(|column| {
                    if let Some(summary) = sort_total.as_ref().filter(|_| measure == Some(column)) {
                        return summary.clone();
                    }
                    aggregate_column(model, rows, column)
                })
                .collect()
        };
        let mut lines: Vec<_> = groups
            .into_iter()
            .map(|(key, rows)| {
                let summary = aggregate(self, &rows, key_width);
                (key, summary, rows)
            })
            .collect();
        // Subtotals |total_depth| - 1 levels deep, as far as there are key
        // columns to subtotal by.
        let levels = (total.unsigned_abs() as usize)
            .saturating_sub(1)
            .min(key_width.saturating_sub(1));
        if !hierarchical || measure.is_none() {
            let mut remaining_keys: Vec<_> = (0..key_width)
                .filter(|key| !sort_columns.iter().any(|(column, _)| column == key))
                .map(|column| (column, true))
                .collect();
            // Flat measure sorts break ties using the innermost field first.
            if measure.is_some() {
                remaining_keys.reverse();
            }
            sort_columns.extend(remaining_keys);
            if hierarchical {
                sort_columns.sort_unstable_by_key(|(column, _)| *column);
            }
            lines.sort_by(|a, b| {
                sort_columns
                    .iter()
                    .map(|&(column, ascending)| {
                        let (x, y) = if column < key_width {
                            (&a.0[column], &b.0[column])
                        } else {
                            (&a.1[column - key_width], &b.1[column - key_width])
                        };
                        sort_key_cmp(x, y, ascending, cell)
                    })
                    .find(|ordering| *ordering != Ordering::Equal)
                    .unwrap_or(Ordering::Equal)
            });
        }

        let mut out: Vec<Vec<ArrayNode>> = Vec::new();
        if headers == 2 {
            let heading = generated_header_names("Row Field", key_width)
                .into_iter()
                .chain(generated_header_names("Value", value_width))
                .map(ArrayNode::String)
                .collect();
            out.push(heading);
        } else if headers == 3 {
            let mut heading = fields[0].clone();
            heading.extend(values[0].iter().cloned());
            out.push(heading);
        }
        let total_row = if total != 0 {
            let mut row = vec![ArrayNode::String("Total".to_string())];
            row.extend(std::iter::repeat_n(blank(), key_width.saturating_sub(1)));
            row.extend(aggregate(self, &all, 0));
            Some(row)
        } else {
            None
        };
        if total < 0 {
            out.extend(total_row.clone());
        }
        // Whether lines `i` and `j` share their first `level` keys.
        let same = |i: usize, j: usize, level: usize| {
            row_key(&lines[i].0[..level]) == row_key(&lines[j].0[..level])
        };
        // The subtotal of the run of lines round `i` sharing its first
        // `level` keys: those keys, blanks, and the function over the run.
        let mut subtotal = |model: &mut Self, i: usize, level: usize| -> Vec<ArrayNode> {
            let mut rows: Vec<usize> = (0..lines.len())
                .filter(|j| same(i, *j, level))
                .flat_map(|j| lines[j].2.iter().copied())
                .collect();
            // Reducers receive source row order, independent of field sorting.
            rows.sort_unstable();
            let mut row = lines[i].0[..level].to_vec();
            row.extend(std::iter::repeat_n(blank(), key_width - level));
            row.extend(aggregate(model, &rows, level));
            row
        };
        for i in 0..lines.len() {
            if total < 0 {
                for level in 1..=levels {
                    if i == 0 || !same(i, i - 1, level) {
                        out.push(subtotal(self, i, level));
                    }
                }
            }
            let mut row = lines[i].0.clone();
            row.extend(lines[i].1.iter().cloned());
            out.push(row);
            if total > 0 {
                for level in (1..=levels).rev() {
                    if i + 1 == lines.len() || !same(i, i + 1, level) {
                        out.push(subtotal(self, i, level));
                    }
                }
            }
        }
        if total > 0 {
            out.extend(total_row);
        }
        CalcResult::Array(out)
    }

    /// `function` applied to one group's values: a LAMBDA called with them,
    /// or a function named bare (`SUM`, as Excel's eta-reduced form) given
    /// them as its one argument.
    ///
    /// A function of two arguments — PERCENTOF, or a LAMBDA of two
    /// parameters — is given `relative` too: the values the group's are
    /// measured against.
    fn groupby_apply(
        &mut self,
        function: &Node,
        column: Vec<ArrayNode>,
        relative: Vec<ArrayNode>,
        cell: CellReferenceIndex,
    ) -> ArrayNode {
        let as_column =
            |values: Vec<ArrayNode>| Node::ArrayKind(values.into_iter().map(|v| vec![v]).collect());
        let argument = as_column(column);
        let relative = as_column(relative);
        // Not a LAMBDA's or LET's own name (those have an id), nor a defined
        // name: a function's.
        let bare = match function {
            Node::NamedVariableKind { name, id: None } => Some(name),
            Node::DefinedNameKind((name, _, _), None) => Some(name),
            _ => None,
        };
        if let Some(name) = bare {
            const ETA_PREFIX: &str = "_xleta.";
            let name = if name
                .get(..ETA_PREFIX.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(ETA_PREFIX))
            {
                &name[ETA_PREFIX.len()..]
            } else {
                name
            };
            if let Some(kind) = self.language.functions.lookup(name) {
                let args = if kind == super::Function::Percentof {
                    vec![argument, relative]
                } else {
                    vec![argument]
                };
                let call = Node::FunctionKind { kind, args };
                return calc_result_to_array_node(self.evaluate_node_in_context(&call, cell));
            }
        }
        let lambda = self.evaluate_node_in_context(function, cell);
        let two = match &lambda {
            CalcResult::Lambda(id) => self
                .lambdas
                .get(id)
                .is_some_and(|(parameters, _)| parameters.len() == 2),
            _ => false,
        };
        let args = if two {
            vec![argument, relative]
        } else {
            vec![argument]
        };
        calc_result_to_array_node(self.call_lambda(lambda, &args, cell))
    }
}

// ── PIVOTBY ───────────────────────────────────────────────────────────────────

/// The distinct keys of `rows` of `fields`, in first-seen order, each with
/// the rows that have it.
fn distinct_keys(fields: &[Vec<ArrayNode>], rows: &[usize]) -> Vec<(Vec<ArrayNode>, Vec<usize>)> {
    let mut index: HashMap<Vec<CellKey>, usize> = HashMap::new();
    let mut keys: Vec<(Vec<ArrayNode>, Vec<usize>)> = Vec::new();
    for &row in rows {
        let key = row_key(&fields[row]);
        match index.get(&key) {
            Some(&at) => keys[at].1.push(row),
            None => {
                index.insert(key, keys.len());
                keys.push((fields[row].clone(), vec![row]));
            }
        }
    }
    keys
}

enum PivotSortOrder {
    Scalar(i64),
    Fields(Vec<Option<bool>>),
}

impl PivotSortOrder {
    fn scalar(&self) -> i64 {
        match self {
            Self::Scalar(order) => *order,
            Self::Fields(_) => 1,
        }
    }

    fn ascending(&self, index: usize, width: usize) -> bool {
        match self {
            Self::Scalar(order) => {
                let selector = order.unsigned_abs();
                *order > 0 || (selector <= width as u64 && selector != index as u64 + 1)
            }
            Self::Fields(descending) => !descending[index].unwrap_or(false),
        }
    }
}

fn pivot_key_cmp(
    left: &[ArrayNode],
    right: &[ArrayNode],
    order: &PivotSortOrder,
    cell: CellReferenceIndex,
) -> Ordering {
    left.iter()
        .zip(right)
        .enumerate()
        .map(|(index, (x, y))| sort_key_cmp(x, y, order.ascending(index, left.len()), cell))
        .find(|ordering| *ordering != Ordering::Equal)
        .unwrap_or(Ordering::Equal)
}

fn sort_keys(
    keys: &mut [(Vec<ArrayNode>, Vec<usize>)],
    order: &PivotSortOrder,
    cell: CellReferenceIndex,
) {
    if order.scalar() != 0 {
        keys.sort_by(|a, b| pivot_key_cmp(&a.0, &b.0, order, cell));
    }
}

struct PivotAxisGroup<'a> {
    depth: usize,
    rows: Cow<'a, [usize]>,
}

fn pivot_axis_groups<'a>(
    keys: &'a [(Vec<ArrayNode>, Vec<usize>)],
    all_rows: &'a [usize],
    depth: usize,
    total_depth: i64,
) -> Vec<PivotAxisGroup<'a>> {
    let levels = (total_depth.unsigned_abs() as usize).saturating_sub(1);
    let prefixes: Vec<_> = if levels == 0 {
        Vec::new()
    } else {
        keys.iter()
            .map(|(key, _)| row_key(&key[..levels]))
            .collect()
    };
    let shares_prefix =
        |a: usize, b: usize, level: usize| prefixes[a][..level] == prefixes[b][..level];
    let grand = || PivotAxisGroup {
        depth: 0,
        rows: Cow::Borrowed(all_rows),
    };
    let subtotal = |first: usize, end: usize, level: usize| {
        let mut rows: Vec<_> = keys[first..end]
            .iter()
            .flat_map(|(_, rows)| rows.iter().copied())
            .collect();
        // Field sort changes group order. Reducers receive the source order.
        rows.sort_unstable();
        PivotAxisGroup {
            depth: level,
            rows: Cow::Owned(rows),
        }
    };

    let mut groups = Vec::with_capacity(keys.len() + usize::from(total_depth != 0));
    if total_depth < 0 {
        groups.push(grand());
    }
    for (index, (_, rows)) in keys.iter().enumerate() {
        if total_depth < 0 {
            for level in 1..=levels {
                if index == 0 || !shares_prefix(index - 1, index, level) {
                    let end = (index + 1..keys.len())
                        .find(|next| !shares_prefix(index, *next, level))
                        .unwrap_or(keys.len());
                    groups.push(subtotal(index, end, level));
                }
            }
        }
        groups.push(PivotAxisGroup {
            depth,
            rows: Cow::Borrowed(rows),
        });
        if total_depth > 0 {
            for level in (1..=levels).rev() {
                if index + 1 == keys.len() || !shares_prefix(index, index + 1, level) {
                    let first = (0..index)
                        .rev()
                        .find(|previous| !shares_prefix(index, *previous, level))
                        .map_or(0, |previous| previous + 1);
                    groups.push(subtotal(first, index + 1, level));
                }
            }
        }
    }
    if total_depth > 0 {
        groups.push(grand());
    }
    groups
}

fn sort_keys_by_total(
    keys: &mut Vec<(Vec<ArrayNode>, Vec<usize>)>,
    ascending: bool,
    parent_levels: usize,
    cell: CellReferenceIndex,
    mut total: impl FnMut(usize, &[usize]) -> ArrayNode,
) {
    let mut parent_rows: HashMap<Vec<CellKey>, Vec<usize>> = HashMap::new();
    for (key, rows) in &*keys {
        for level in 1..=parent_levels {
            parent_rows
                .entry(row_key(&key[..level]))
                .or_default()
                .extend(rows);
        }
    }
    let parent_totals: HashMap<_, _> = parent_rows
        .into_iter()
        .map(|(key, mut rows)| {
            rows.sort_unstable();
            let summary = total(key.len(), &rows);
            (key, summary)
        })
        .collect();
    let mut ranked: Vec<_> = std::mem::take(keys)
        .into_iter()
        .map(|group| {
            let width = group.0.len();
            let mut totals: Vec<_> = (1..=parent_levels)
                .map(|level| Some(parent_totals[&row_key(&group.0[..level])].clone()))
                .collect();
            totals.resize(width.saturating_sub(1), None);
            totals.push(Some(total(width, &group.1)));
            (totals, group)
        })
        .collect();
    ranked.sort_by(|(a_totals, (a_key, _)), (b_totals, (b_key, _))| {
        a_key
            .iter()
            .zip(b_key)
            .enumerate()
            .map(|(index, (a, b))| {
                let keys = sort_key_cmp(a, b, true, cell);
                match (&a_totals[index], &b_totals[index]) {
                    (Some(x), Some(y)) => sort_key_cmp(x, y, ascending, cell).then(keys),
                    _ => keys,
                }
            })
            .find(|ordering| *ordering != Ordering::Equal)
            .unwrap_or(Ordering::Equal)
    });
    keys.extend(ranked.into_iter().map(|(_, group)| group));
}

fn generated_header_names(prefix: &str, width: usize) -> Vec<String> {
    (1..=width)
        .map(|index| format!("{prefix} {index}"))
        .collect()
}

fn report_has_inferred_headers(values: &[Vec<ArrayNode>]) -> Option<bool> {
    let Some(ArrayNode::String(_)) = values.first().and_then(|row| row.first()) else {
        return Some(false);
    };
    let mut text_rows = values
        .iter()
        .skip(1)
        .map(|row| matches!(row.first(), Some(ArrayNode::String(_))));
    let first_data_is_text = text_rows.next()?;
    text_rows
        .all(|is_text| is_text == first_data_is_text)
        .then_some(!first_data_is_text)
}

impl<'a> Model<'a> {
    fn report_field_headers(
        &mut self,
        option: Option<&Node>,
        values: &[Vec<ArrayNode>],
        cell: CellReferenceIndex,
    ) -> Result<i64, CalcResult> {
        match option.map(|arg| self.evaluate_node_in_context(arg, cell)) {
            None | Some(CalcResult::EmptyArg | CalcResult::EmptyCell) => {
                report_has_inferred_headers(values)
                    .map(i64::from)
                    .ok_or_else(|| {
                        CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "cannot infer field headers from the values".to_string(),
                        )
                    })
            }
            Some(value) => {
                let value = self.cast_to_number(value, cell)?;
                if value.fract() == 0.0 && (0.0..=3.0).contains(&value) {
                    Ok(value as i64)
                } else {
                    Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "field_headers must be an integer between 0 and 3".to_string(),
                    ))
                }
            }
        }
    }

    fn pivot_sort_order(
        &mut self,
        option: Option<&Node>,
        width: usize,
        cell: CellReferenceIndex,
    ) -> Result<PivotSortOrder, CalcResult> {
        let invalid = || {
            CalcResult::new_error(
                Error::VALUE,
                cell,
                "sort order vector must identify distinct numeric fields".to_string(),
            )
        };
        let array = match self.evaluate_sort_argument(option, cell) {
            CalcResult::EmptyArg | CalcResult::EmptyCell => return Ok(PivotSortOrder::Scalar(1)),
            array @ (CalcResult::Array(_) | CalcResult::Range { .. }) => self.sort_vector_array(
                array,
                "sort order must be a scalar or one-dimensional vector",
                cell,
            )?,
            scalar => {
                return self
                    .cast_to_number(scalar, cell)
                    .map(|order| PivotSortOrder::Scalar(order.trunc() as i64));
            }
        };
        let vector: Result<Vec<_>, _> = array
            .into_iter()
            .flatten()
            .map(|item| match item {
                ArrayNode::Number(order) => Ok(order),
                error @ ArrayNode::Error(_) => Err(array_node_to_calc_result(&error, cell)),
                _ => Err(invalid()),
            })
            .collect();
        let vector = vector?;
        if let [order] = vector.as_slice() {
            return Ok(PivotSortOrder::Scalar(order.trunc() as i64));
        }

        let mut descending = vec![None; width];
        for order in vector {
            let index = order.abs();
            if index.fract() != 0.0 || !(1.0..=width as f64).contains(&index) {
                return Err(invalid());
            }
            if descending[index as usize - 1]
                .replace(order < 0.0)
                .is_some()
            {
                return Err(invalid());
            }
        }
        Ok(PivotSortOrder::Fields(descending))
    }

    /// `=PIVOTBY(row_fields, col_fields, values, function, [field_headers],
    /// [row_total_depth], [row_sort_order], [col_total_depth],
    /// [col_sort_order], [filter_array])`
    ///
    /// The distinct `row_fields` down the side and `col_fields` across the
    /// top, `function` applied to the values each pair has; totals for each
    /// row and column and in all.
    ///   * function             – a LAMBDA, or a function by name, as `SUM`
    ///   * field_headers        – inferred from the first value column;
    ///     0 none, 1 headers not shown, 2 generated, 3 shown
    ///   * row/col_total_depth  – 0 none, 1 totals only (default), 2 or more
    ///     for subtotals. Positive puts totals after, negative before.
    ///   * row/col_sort_order   – a signed field or value selector, or a
    ///     vector of distinct signed field selectors (default 1)
    ///   * filter_array         – TRUE for the rows to take
    ///   * relative_to          – what a function of two arguments (as
    ///     PERCENTOF) measures against: 0 the column total (default), 1 the
    ///     row total, 2 the grand total, 3 the parent column total, and 4
    ///     the parent row total
    pub(crate) fn fn_pivotby(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() < 4 || args.len() > 11 {
            return CalcResult::new_args_number_error(cell);
        }
        let mut arrays = Vec::with_capacity(3);
        for node in &args[..3] {
            match self.eval_to_array(node, cell) {
                Ok(array) => arrays.push(array),
                Err(error) => return error,
            }
        }
        let values = arrays.pop().unwrap_or_default();
        let columns = arrays.pop().unwrap_or_default();
        let fields = arrays.pop().unwrap_or_default();
        if fields.is_empty() || fields.len() != values.len() || columns.len() != values.len() {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "row_fields, col_fields and values must have as many rows".to_string(),
            );
        }
        let headers = match self.report_field_headers(args.get(4), &values, cell) {
            Ok(headers) => headers,
            Err(error) => return error,
        };
        let key_width = fields[0].len();
        let depth = columns[0].len();
        let read_total = |model: &mut Self, index: usize| -> Result<f64, CalcResult> {
            let value = model.evaluate_sort_argument(args.get(index), cell);
            match value {
                CalcResult::EmptyArg | CalcResult::EmptyCell => Ok(1.0),
                _ => model.cast_to_number(value, cell),
            }
        };
        let (row_total, row_order, col_total, col_order) = match (
            read_total(self, 5),
            self.pivot_sort_order(args.get(6), key_width, cell),
            read_total(self, 7),
            self.pivot_sort_order(args.get(8), depth, cell),
        ) {
            (Ok(a), Ok(b), Ok(c), Ok(d)) => (a, b, c, d),
            (Err(error), ..)
            | (_, Err(error), ..)
            | (_, _, Err(error), ..)
            | (_, _, _, Err(error)) => return error,
        };
        let has_headers = headers == 1 || headers == 3;
        let generate_headers = headers == 2;
        let show_headers = generate_headers || headers == 3;
        let first = usize::from(has_headers);
        let filter = match self.report_filter(args.get(9), fields.len(), first, cell) {
            Ok(mask) => mask,
            Err(error) => return error,
        };
        let relative_to = if args.len() > 10 {
            match self.evaluate_node_in_context(&args[10], cell) {
                CalcResult::EmptyArg | CalcResult::EmptyCell => 0.0,
                _ => match self.get_number(&args[10], cell) {
                    Ok(n) => n,
                    Err(error) => return error,
                },
            }
        } else {
            0.0
        };
        if relative_to.fract() != 0.0 || !(0.0..=4.0).contains(&relative_to) {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "relative_to must be an integer between 0 and 4".to_string(),
            );
        }
        let relative_to = relative_to as i64;
        let taken: Vec<usize> = (first..fields.len())
            .filter(|row| filter.as_ref().is_none_or(|keep| keep[*row]))
            .collect();
        if taken.is_empty() {
            return CalcResult::new_error(Error::VALUE, cell, "nothing to pivot".to_string());
        }
        let mut row_keys = distinct_keys(&fields, &taken);
        let mut col_keys = distinct_keys(&columns, &taken);
        let value_width = values[0].len();
        let valid_total_depth =
            |total: f64, width: usize| total.fract() == 0.0 && total.abs() <= width as f64;
        if !valid_total_depth(row_total, key_width) || !valid_total_depth(col_total, depth) {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "total_depth is not valid for these fields".to_string(),
            );
        }
        let (row_total, col_total) = (row_total as i64, col_total as i64);
        let (row_sort, col_sort) = (row_order.scalar(), col_order.scalar());
        let single_field_axes = key_width == 1 && depth == 1;
        let row_sort_field = row_sort.unsigned_abs();
        let col_sort_field = col_sort.unsigned_abs();
        if ((single_field_axes || row_total.unsigned_abs() > 1)
            && !(1..=(key_width + value_width) as u64).contains(&row_sort_field))
            || ((single_field_axes || col_total.unsigned_abs() > 1)
                && !(1..=depth as u64 + 1).contains(&col_sort_field))
        {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "sort order must identify a field or value column".to_string(),
            );
        }

        let row_measure = row_sort_field
            .checked_sub(key_width as u64 + 1)
            .filter(|measure| *measure < value_width as u64)
            .map(|measure| measure as usize);
        let col_subtotal_levels = (col_total.unsigned_abs() as usize).saturating_sub(1);
        let row_subtotal_levels = (row_total.unsigned_abs() as usize).saturating_sub(1);
        let aggregate_value =
            |model: &mut Self, rows: &[usize], relative: &[usize], column: usize| -> ArrayNode {
                if rows.is_empty() {
                    return blank();
                }
                let pick = |rows: &[usize]| -> Vec<ArrayNode> {
                    rows.iter()
                        .map(|row| {
                            values[*row]
                                .get(column)
                                .cloned()
                                .unwrap_or(ArrayNode::Empty)
                        })
                        .collect()
                };
                model.groupby_apply(&args[3], pick(rows), pick(relative), cell)
            };
        let both = |a: &[usize], b: &[usize]| -> Vec<usize> {
            a.iter()
                .copied()
                .filter(|row| b.binary_search(row).is_ok())
                .collect()
        };
        let parent_fields = match relative_to {
            3 => Some((&columns, depth, col_subtotal_levels)),
            4 => {
                let levels = if row_measure.is_some() && col_total != 0 {
                    key_width.saturating_sub(1)
                } else {
                    row_subtotal_levels
                };
                Some((&fields, key_width, levels))
            }
            _ => None,
        };
        let mut parent_groups = HashMap::<_, Vec<usize>>::new();
        if let Some((parent_fields, width, levels)) = parent_fields {
            let parent_depths = (1..levels).chain((1 < width).then(|| width - 1));
            for level in parent_depths {
                for &row in &taken {
                    parent_groups
                        .entry(row_key(&parent_fields[row][..level]))
                        .or_default()
                        .push(row);
                }
            }
        }
        let parent_rows = |axis: &[Vec<ArrayNode>], depth: usize, rows: &[usize]| {
            if depth <= 1 {
                taken.as_slice()
            } else {
                parent_groups[&row_key(&axis[rows[0]][..depth - 1])].as_slice()
            }
        };
        let relative_rows = |row_depth: usize, rows: &[usize], col_depth: usize, cols: &[usize]| {
            match relative_to {
                0 => cols.to_vec(),
                1 => rows.to_vec(),
                3 => both(rows, parent_rows(&columns, col_depth, cols)),
                4 => both(parent_rows(&fields, row_depth, rows), cols),
                _ => taken.clone(),
            }
        };
        if let Some(measure) = row_measure {
            // When there is no column of row totals, Excel falls back to
            // ascending row keys for either direction of a value sort.
            if col_total == 0 {
                sort_keys(&mut row_keys, &PivotSortOrder::Scalar(1), cell);
            } else {
                sort_keys_by_total(
                    &mut row_keys,
                    row_sort > 0,
                    key_width.saturating_sub(1),
                    cell,
                    |level, rows| {
                        aggregate_value(self, rows, &relative_rows(level, rows, 0, &taken), measure)
                    },
                );
            }
        } else {
            sort_keys(&mut row_keys, &row_order, cell);
        }
        let sort_by_col_value = col_sort_field == depth as u64 + 1;
        // A value sort moves the column legend with the first field-sorted
        // leaf. A field sort draws it above the first leaf in that order.
        let legend_row = if show_headers && sort_by_col_value {
            col_keys
                .iter()
                .min_by(|a, b| pivot_key_cmp(&a.0, &b.0, &PivotSortOrder::Scalar(1), cell))
                .map(|(_, rows)| rows[0])
        } else {
            None
        };
        if sort_by_col_value {
            // A column hierarchy is ranked by its first measure. Parent
            // groups use their values only when the subtotal is displayed.
            sort_keys_by_total(
                &mut col_keys,
                col_sort > 0,
                col_subtotal_levels,
                cell,
                |level, rows| {
                    aggregate_value(self, rows, &relative_rows(0, &taken, level, rows), 0)
                },
            );
        } else {
            sort_keys(&mut col_keys, &col_order, cell);
        }
        let down = pivot_axis_groups(&row_keys, &taken, key_width, row_total);
        let across = pivot_axis_groups(&col_keys, &taken, depth, col_total);

        let mut out: Vec<Vec<ArrayNode>> = Vec::new();
        if show_headers {
            let title_names = if generate_headers {
                Ok(generated_header_names("Column Field", depth))
            } else {
                columns[0].iter().map(array_node_to_string).collect()
            };
            let title = match title_names {
                Ok(names) => ArrayNode::String(names.join(", ")),
                Err(error) => ArrayNode::Error(error),
            };
            let legend_group = across
                .iter()
                .position(|column| {
                    column.depth == depth && legend_row.is_none_or(|row| row == column.rows[0])
                })
                .unwrap_or(0);
            let mut row = vec![blank(); key_width + legend_group * value_width];
            row.push(title);
            row.resize(key_width + across.len() * value_width, blank());
            out.push(row);
        }
        for (level, _) in columns[0].iter().enumerate() {
            let mut row = vec![blank(); key_width];
            for column in &across {
                let label = if level < column.depth {
                    columns[column.rows[0]][level].clone()
                } else if level == 0 {
                    ArrayNode::String("Total".to_string())
                } else {
                    blank()
                };
                row.extend(std::iter::repeat_n(label, value_width));
            }
            out.push(row);
        }
        if show_headers {
            let (mut row, measures) = if generate_headers {
                let row = generated_header_names("Row Field", key_width)
                    .into_iter()
                    .map(ArrayNode::String)
                    .collect();
                let measures = generated_header_names("Value", value_width)
                    .into_iter()
                    .map(ArrayNode::String)
                    .collect();
                (row, measures)
            } else {
                (fields[0].clone(), values[0].clone())
            };
            for _ in &across {
                row.extend(measures.iter().cloned());
            }
            out.push(row);
        }
        for group in &down {
            let mut row = if group.depth == 0 {
                vec![ArrayNode::String("Total".to_string())]
            } else {
                fields[group.rows[0]][..group.depth].to_vec()
            };
            row.resize(key_width, blank());
            for column in &across {
                // Each row subtotal can show all measures. Across the report,
                // Excel leaves subtotal and grand-total measures blank.
                if value_width > 1 && column.depth < depth {
                    row.extend(std::iter::repeat_n(blank(), value_width));
                    continue;
                }
                let cells = if column.depth == 0 {
                    group.rows.to_vec()
                } else {
                    both(&group.rows, &column.rows)
                };
                let relative = relative_rows(group.depth, &group.rows, column.depth, &column.rows);
                row.extend(
                    (0..value_width).map(|column| aggregate_value(self, &cells, &relative, column)),
                );
            }
            out.push(row);
        }
        CalcResult::Array(out)
    }
}
