#[cfg(not(target_arch = "wasm32"))]
use regex::Regex;
#[cfg(target_arch = "wasm32")]
use regex_lite::Regex;
use std::cmp::Ordering;

use crate::constants::{LAST_COLUMN, LAST_ROW};
use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error},
    model::Model,
};

use crate::functions::util::{compare_lookup_values, from_wildcard_to_regex, result_matches_regex};

use super::ascii_word_order;

#[derive(PartialEq)]
pub(in crate::functions) enum SearchMode {
    FirstToLast = 1,
    LastToFirst = -1,
    BinaryAscending = 2,
    BinaryDescending = -2,
}

#[derive(PartialEq, Clone, Copy)]
pub(in crate::functions) enum MatchMode {
    ExactMatchSmaller = -1,
    Exact = 0,
    ExactMatchLarger = 1,
    Wildcard = 2,
    Regex = 3,
}

struct MatchKey(CalcResult);

enum VectorDialect {
    Match,
    Xmatch,
}

impl MatchKey {
    fn is_blank(&self) -> bool {
        matches!(self.0, CalcResult::EmptyCell | CalcResult::EmptyArg)
    }
}

impl Ord for MatchKey {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.is_blank(), other.is_blank()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => compare_lookup_values(&self.0, &other.0).cmp(&0),
        }
    }
}

impl PartialOrd for MatchKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for MatchKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for MatchKey {}

/// A one-dimensional lookup vector. Missing entries are true blank cells.
/// The length still includes the physical worksheet end for whole-axis ranges.
pub(in crate::functions) struct MatchVector {
    keys: Vec<(usize, MatchKey)>,
    length: usize,
}

struct LegacyMatchVector {
    vector: MatchVector,
    typed_positions: Option<[Vec<usize>; 3]>,
    ascii_words: Option<bool>,
}

impl LegacyMatchVector {
    fn new(vector: MatchVector) -> Self {
        Self {
            vector,
            typed_positions: None,
            ascii_words: None,
        }
    }

    fn approximate(&mut self, lookup_value: &CalcResult, descending: bool) -> Option<usize> {
        let kind = match_kind(lookup_value)?;
        let keys = &self.vector.keys;
        // Approximate MATCH searches only cells of the lookup value's type.
        // Cache the physical ordering so broadcast lookups share the same index.
        let positions = &self.typed_positions.get_or_insert_with(|| {
            let mut positions = [Vec::new(), Vec::new(), Vec::new()];
            for (position, (_, key)) in keys.iter().enumerate() {
                if let Some(kind) = match_kind(&key.0) {
                    positions[kind].push(position);
                }
            }
            positions
        })[kind];
        let ascii_target = match lookup_value {
            CalcResult::String(text)
                if ascii_word_order::supports(text)
                    && *self.ascii_words.get_or_insert_with(|| {
                        positions
                            .iter()
                            .all(|&position| match &keys[position].1 .0 {
                                CalcResult::String(key) => ascii_word_order::supports(key),
                                _ => false,
                            })
                    }) =>
            {
                Some(text.as_str())
            }
            _ => None,
        };
        let compare = |position: usize| match (ascii_target, &keys[position].1 .0) {
            (Some(text), CalcResult::String(key)) => ascii_word_order::compare(key, text) as i32,
            (_, key) => compare_lookup_values(key, lookup_value),
        };
        let boundary = positions.partition_point(|&position| {
            if descending {
                compare(position) > 0
            } else {
                compare(position) <= 0
            }
        });
        if descending {
            if let Some(&position) = positions.get(boundary) {
                if compare(position) == 0 {
                    return Some(keys[position].0);
                }
            }
        }
        boundary
            .checked_sub(1)
            .map(|index| keys[positions[index]].0)
    }
}

fn match_kind(value: &CalcResult) -> Option<usize> {
    match value {
        CalcResult::Number(_) => Some(0),
        CalcResult::String(_) => Some(1),
        CalcResult::Boolean(_) => Some(2),
        _ => None,
    }
}

impl MatchVector {
    pub(in crate::functions) fn from_values(
        values: impl ExactSizeIterator<Item = CalcResult>,
    ) -> Self {
        let length = values.len();
        let keys = values
            .enumerate()
            .filter_map(|(index, value)| present_key(index, value))
            .collect();
        Self { keys, length }
    }

    fn key_at(&self, index: usize) -> &MatchKey {
        static BLANK: MatchKey = MatchKey(CalcResult::EmptyCell);
        if self.keys.len() == self.length {
            return &self.keys[index].1;
        }
        self.keys
            .binary_search_by_key(&index, |(i, _)| *i)
            .map_or(&BLANK, |position| &self.keys[position].1)
    }

    fn blank_index(&self, reverse: bool) -> Option<usize> {
        if self.keys.len() == self.length {
            return None;
        }
        if reverse {
            let last = self.length - 1;
            let occupied = self
                .keys
                .iter()
                .rev()
                .enumerate()
                .take_while(|(offset, (index, _))| last - offset == *index)
                .count();
            Some(last - occupied)
        } else {
            Some(
                self.keys
                    .iter()
                    .enumerate()
                    .take_while(|(offset, (index, _))| offset == index)
                    .count(),
            )
        }
    }
}

fn present_key(index: usize, value: CalcResult) -> Option<(usize, MatchKey)> {
    let key = MatchKey(value);
    (!key.is_blank()).then_some((index, key))
}

/// Searches `array` for `lookup_value` and returns the 0-based index of the match,
/// or `None` if not found.
fn linear_search(
    lookup_value: &MatchKey,
    array: &MatchVector,
    search_mode: &SearchMode,
    match_mode: MatchMode,
) -> Option<usize> {
    let len = array.keys.len();
    let reverse = *search_mode == SearchMode::LastToFirst;
    let matching_blank = (lookup_value.is_blank() && match_mode != MatchMode::Regex)
        .then(|| array.blank_index(reverse))
        .flatten();
    if matching_blank.is_some() {
        return matching_blank;
    }

    let item = |i: usize| -> usize {
        if reverse {
            len - i - 1
        } else {
            i
        }
    };

    match match_mode {
        MatchMode::Exact => {
            for i in 0..len {
                let (index, key) = &array.keys[item(i)];
                if key == lookup_value {
                    return Some(*index);
                }
            }
            None
        }
        MatchMode::ExactMatchSmaller | MatchMode::ExactMatchLarger => {
            let m = match_mode as i32;
            let mut best_idx: Option<usize> = None;
            for i in 0..len {
                let idx = item(i);
                let (index, v) = &array.keys[idx];
                let c = v.cmp(lookup_value) as i32;
                if c == 0 {
                    return Some(*index);
                } else if c == m
                    && best_idx.is_none_or(|best| array.keys[best].1.cmp(v) as i32 == m)
                {
                    best_idx = Some(idx);
                }
            }
            best_idx.map(|best| array.keys[best].0).or_else(|| {
                if match_mode == MatchMode::ExactMatchLarger && !lookup_value.is_blank() {
                    array.blank_index(reverse)
                } else {
                    None
                }
            })
        }
        MatchMode::Wildcard => {
            let matches: Box<dyn Fn(&MatchKey) -> bool> =
                if let CalcResult::String(s) = &lookup_value.0 {
                    if let Ok(reg) = from_wildcard_to_regex(&s.to_lowercase(), true) {
                        Box::new(move |x| result_matches_regex(&x.0, &reg))
                    } else {
                        Box::new(|_| false)
                    }
                } else {
                    Box::new(move |x| x == lookup_value)
                };
            for i in 0..len {
                let (index, key) = &array.keys[item(i)];
                if matches(key) {
                    return Some(*index);
                }
            }
            None
        }
        MatchMode::Regex => {
            let pattern = match &lookup_value.0 {
                CalcResult::String(s) => s.as_str(),
                _ => return None,
            };
            let re = match Regex::new(pattern) {
                Ok(r) => r,
                Err(_) => return None,
            };
            for i in 0..len {
                let (index, key) = &array.keys[item(i)];
                let text = match &key.0 {
                    CalcResult::String(s) => s.clone(),
                    CalcResult::Number(n) => n.to_string(),
                    CalcResult::Boolean(b) => b.to_string(),
                    _ => continue,
                };
                if re.is_match(&text) {
                    return Some(*index);
                }
            }
            None
        }
    }
}

impl<'a> Model<'a> {
    /// `=MATCH(lookup_value, lookup_array, [match_type])`
    pub(crate) fn fn_match(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let mut operands = vec![args[0].clone()];
        operands.extend_from_slice(&args[2..]);
        let mut lookup_array = None;
        let mut search_vector = None;
        self.map_scalar_arguments_with_references(&operands, cell, true, |model, values, _| {
            let zero = CalcResult::Number(0.0);
            let lookup_value = match &values[0] {
                CalcResult::EmptyCell | CalcResult::EmptyArg => &zero,
                error if error.is_error() => return error.clone(),
                value => value,
            };
            let vector = lookup_array
                .get_or_insert_with(|| model.evaluate_node_with_reference(&args[1], cell));
            match vector {
                error @ CalcResult::Error { .. } => return error.clone(),
                CalcResult::Range { left, right } if left.sheet != right.sheet => {
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "MATCH does not accept a 3-D lookup array".into(),
                    );
                }
                _ => {}
            }
            let match_type = match values.get(1) {
                None => 1.0,
                Some(value) => match model.cast_to_formatted_argument_number(value, cell) {
                    Ok(number) => number,
                    Err(error) => return error,
                },
            };
            let array = match search_vector.get_or_insert_with(|| {
                model
                    .lookup_vector(vector, VectorDialect::Match, cell)
                    .map(LegacyMatchVector::new)
            }) {
                Ok(array) => array,
                Err(error) => return error.clone(),
            };
            let index = if match_type == 0.0 {
                match find_match(
                    lookup_value,
                    &array.vector,
                    SearchMode::FirstToLast,
                    MatchMode::Wildcard,
                    cell,
                ) {
                    Ok(index) => index,
                    Err(error) => return error,
                }
            } else {
                array.approximate(lookup_value, match_type < 0.0)
            };
            match index {
                Some(index) => CalcResult::Number(index as f64 + 1.0),
                None => CalcResult::new_error(Error::NA, cell, "Not found".into()),
            }
        })
    }

    /// `=XMATCH(lookup_value, lookup_array, [match_mode], [search_mode])`
    ///
    /// Returns the relative position (1-based) of an item in a row or column array.
    ///
    /// match_mode:
    ///   *  0 – exact match (default)
    ///   * -1 – exact match or next smaller
    ///   *  1 – exact match or next larger
    ///   *  2 – wildcard match (* ? ~)
    ///
    /// search_mode:
    ///   *  1 – first to last (default)
    ///   * -1 – last to first
    ///   *  2 – binary search ascending
    ///   * -2 – binary search descending
    pub(crate) fn fn_xmatch(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=4).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }

        let mut operands = vec![args[0].clone()];
        operands.extend_from_slice(&args[2..]);
        let mut lookup_array = None;
        self.map_scalar_arguments_with_references(&operands, cell, true, |model, values, _| {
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

            // The table is shared by every broadcast lookup and mode.
            let array = match lookup_array.get_or_insert_with(|| {
                let vector = model.evaluate_node_in_context(&args[1], cell);
                model.lookup_vector(&vector, VectorDialect::Xmatch, cell)
            }) {
                Ok(array) => array,
                Err(error) => return error.clone(),
            };
            match find_match(lookup_value, array, search_mode, match_mode, cell) {
                Ok(Some(index)) => CalcResult::Number(index as f64 + 1.0),
                Ok(None) => CalcResult::new_error(Error::NA, cell, "Not found".into()),
                Err(error) => error,
            }
        })
    }

    pub(in crate::functions) fn lookup_match_mode(
        &mut self,
        value: Option<&CalcResult>,
        cell: CellReferenceIndex,
    ) -> Result<MatchMode, CalcResult> {
        match self.lookup_mode(value, 0.0, cell)? {
            -1.0 => Ok(MatchMode::ExactMatchSmaller),
            0.0 => Ok(MatchMode::Exact),
            1.0 => Ok(MatchMode::ExactMatchLarger),
            2.0 => Ok(MatchMode::Wildcard),
            3.0 => Ok(MatchMode::Regex),
            _ => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Invalid match_mode".into(),
            )),
        }
    }

    pub(in crate::functions) fn lookup_search_mode(
        &mut self,
        value: Option<&CalcResult>,
        cell: CellReferenceIndex,
    ) -> Result<SearchMode, CalcResult> {
        match self.lookup_mode(value, 1.0, cell)? {
            1.0 => Ok(SearchMode::FirstToLast),
            -1.0 => Ok(SearchMode::LastToFirst),
            2.0 => Ok(SearchMode::BinaryAscending),
            -2.0 => Ok(SearchMode::BinaryDescending),
            _ => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Invalid search_mode".into(),
            )),
        }
    }

    fn lookup_mode(
        &mut self,
        value: Option<&CalcResult>,
        default: f64,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match value {
            None | Some(CalcResult::EmptyArg) => Ok(default),
            Some(value) => self.cast_to_number(value.clone(), cell).map(f64::floor),
        }
    }

    fn lookup_vector(
        &mut self,
        result: &CalcResult,
        dialect: VectorDialect,
        cell: CellReferenceIndex,
    ) -> Result<MatchVector, CalcResult> {
        let invalid_shape = || {
            CalcResult::new_error(
                match dialect {
                    VectorDialect::Match => Error::NA,
                    VectorDialect::Xmatch => Error::VALUE,
                },
                cell,
                "lookup_array must be a single row or column".into(),
            )
        };
        let values = match result {
            CalcResult::Range { left, right } => {
                let is_col_vec = left.column == right.column;
                let is_row_vec = left.row == right.row;
                if left.sheet != right.sheet || (!is_col_vec && !is_row_vec) {
                    return Err(invalid_shape());
                }

                return self.lookup_match_range(*left, *right, cell);
            }
            CalcResult::Array(rows) => {
                let columns = rows.first().map_or(0, Vec::len);
                if columns == 0
                    || (rows.len() > 1 && columns > 1)
                    || rows.iter().any(|row| row.len() != columns)
                {
                    return Err(invalid_shape());
                }
                rows.iter()
                    .flatten()
                    .map(|node| super::array_node_to_calc_result(node, cell))
                    .collect()
            }
            value @ (CalcResult::Number(_)
            | CalcResult::String(_)
            | CalcResult::Boolean(_)
            | CalcResult::EmptyCell)
                if matches!(dialect, VectorDialect::Xmatch) =>
            {
                vec![value.clone()]
            }
            error @ CalcResult::Error { .. } => return Err(error.clone()),
            _ => return Err(invalid_shape()),
        };
        Ok(MatchVector::from_values(values.into_iter()))
    }

    pub(in crate::functions) fn lookup_match_range(
        &mut self,
        start: CellReferenceIndex,
        end: CellReferenceIndex,
        cell: CellReferenceIndex,
    ) -> Result<MatchVector, CalcResult> {
        let whole_column = start.row == 1 && end.row == LAST_ROW;
        let whole_row = start.column == 1 && end.column == LAST_COLUMN;
        if !whole_column && !whole_row {
            let values = self.prepare_array(&start, &end, start.column == end.column);
            return Ok(MatchVector::from_values(values.into_iter()));
        }
        let sheet = self.workbook.worksheet(start.sheet).map_err(|_| {
            CalcResult::new_error(
                Error::ERROR,
                cell,
                format!("Invalid worksheet index: '{}'", start.sheet),
            )
        })?;
        let (length, mut positions): (i32, Vec<i32>) = if whole_column {
            let rows = sheet
                .sheet_data
                .iter()
                .filter_map(|(&row, columns)| columns.contains_key(&start.column).then_some(row))
                .collect();
            (LAST_ROW, rows)
        } else {
            let columns = sheet
                .sheet_data
                .get(&start.row)
                .into_iter()
                .flat_map(|columns| columns.keys().copied())
                .collect();
            (LAST_COLUMN, columns)
        };
        positions.sort_unstable();
        let keys = positions
            .into_iter()
            .filter_map(|position| {
                let mut at = start;
                if whole_column {
                    at.row = position;
                } else {
                    at.column = position;
                }
                present_key((position - 1) as usize, self.evaluate_cell(at))
            })
            .collect();
        Ok(MatchVector {
            length: length as usize,
            keys,
        })
    }
}

/// Search an ascending view. A descending vector is read from the other end,
/// which selects the last physical duplicate in that direction.
fn binary_match(
    lookup_value: &MatchKey,
    array: &MatchVector,
    reverse: bool,
    match_mode: MatchMode,
) -> Option<usize> {
    let physical = |position| {
        if reverse {
            array.length - position - 1
        } else {
            position
        }
    };
    let mut left = 0;
    let mut right = array.length;
    while left < right {
        let middle = left + (right - left) / 2;
        if array.key_at(physical(middle)) < lookup_value {
            left = middle + 1;
        } else {
            right = middle;
        }
    }
    if left < array.length {
        let candidate = physical(left);
        if array.key_at(candidate) == lookup_value || match_mode == MatchMode::ExactMatchLarger {
            return Some(candidate);
        }
    }
    if match_mode == MatchMode::ExactMatchSmaller && left > 0 {
        return Some(physical(left - 1));
    }
    None
}

pub(in crate::functions) fn find_match(
    lookup_value: &CalcResult,
    array: &MatchVector,
    search_mode: SearchMode,
    match_mode: MatchMode,
    cell: CellReferenceIndex,
) -> Result<Option<usize>, CalcResult> {
    let key = MatchKey(lookup_value.clone());
    match search_mode {
        SearchMode::FirstToLast | SearchMode::LastToFirst => {
            if match_mode == MatchMode::Regex {
                if let CalcResult::String(pattern) = lookup_value {
                    if Regex::new(pattern).is_err() {
                        return Err(CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "Invalid regular expression".into(),
                        ));
                    }
                }
            }
            Ok(linear_search(&key, array, &search_mode, match_mode))
        }
        SearchMode::BinaryAscending | SearchMode::BinaryDescending => {
            if matches!(match_mode, MatchMode::Wildcard | MatchMode::Regex) {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Wildcard/regex match cannot be used with binary search".into(),
                ));
            }
            Ok(binary_match(
                &key,
                array,
                search_mode == SearchMode::BinaryDescending,
                match_mode,
            ))
        }
    }
}
