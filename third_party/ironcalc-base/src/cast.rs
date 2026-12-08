use crate::{
    arithmetic::bcast_idx,
    calc_result::{CalcResult, Range},
    constants::EXCEL_PRECISION,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    formatter::format::{parse_conversion_number_text, parse_formatted_number},
    model::Model,
};

pub(crate) enum NumberOrArray {
    Number(f64),
    Array(Vec<Vec<ArrayNode>>),
}

/// A scalar CalcResult or a 2-D array, used for element-wise comparison.
pub(crate) enum ValueOrArray {
    Value(CalcResult),
    Array(Vec<Vec<ArrayNode>>),
}

/// A scalar string or a 2-D array, used for element-wise text operations.
pub(crate) enum StringOrArray {
    String(String),
    Array(Vec<Vec<ArrayNode>>),
}

#[derive(Clone, Copy)]
enum BroadcastReferences {
    Arrays,
    NumericArrays { scalar_singletons: bool },
    ScalarSingletons,
    SingleCellOnly,
    ReferenceOrigin,
}

/// Collapses a scalar [`CalcResult`] into a single array element.
/// Ranges, arrays and lambdas cannot be a single element, so they become `#VALUE!`.
pub(crate) fn calc_result_to_array_node(result: CalcResult) -> ArrayNode {
    match result {
        CalcResult::Number(n) => ArrayNode::Number(n),
        CalcResult::Boolean(b) => ArrayNode::Boolean(b),
        CalcResult::String(s) => ArrayNode::String(s),
        CalcResult::Error { error, .. } => ArrayNode::Error(error),
        CalcResult::EmptyCell | CalcResult::EmptyArg => ArrayNode::Empty,
        _ => ArrayNode::Error(Error::VALUE),
    }
}

/// Converts a single array element to a string using the same rules as
/// [`Model::cast_to_string`]. Errors propagate.
pub(crate) fn array_node_to_string(node: &ArrayNode) -> Result<String, Error> {
    match node {
        ArrayNode::Number(f) => Ok(number_to_formula_text(*f)),
        ArrayNode::String(s) => Ok(s.clone()),
        ArrayNode::Boolean(b) => Ok(if *b {
            "TRUE".to_string()
        } else {
            "FALSE".to_string()
        }),
        ArrayNode::Empty => Ok("".to_string()),
        ArrayNode::Error(e) => Err(e.clone()),
    }
}

pub(crate) fn number_to_formula_text(value: f64) -> String {
    if value == 0.0 || value.is_subnormal() {
        return "0".to_owned();
    }
    let magnitude = value.abs();
    if !value.is_finite() || (magnitude < 1e15 && value.fract() == 0.0) {
        return value.to_string();
    }

    let scientific = format!("{:.*e}", EXCEL_PRECISION - 1, magnitude);
    let (coefficient, exponent) = scientific
        .split_once('e')
        .expect("finite scientific number");
    let exponent: i32 = exponent.parse().expect("decimal exponent");
    let coefficient = coefficient.trim_end_matches('0').trim_end_matches('.');
    let digits = coefficient.replace('.', "");
    let sign = if value.is_sign_negative() { "-" } else { "" };
    // Excel reserves space for a three-digit exponent when its exponent
    // limit may be crossed. Round the 15 decimal digits before formatting.
    if exponent.unsigned_abs() >= 99 && digits.len() == EXCEL_PRECISION {
        let significant: u64 = digits.parse().expect("decimal coefficient digits");
        let rounded = ((significant + 5) / 10).to_string();
        let exponent = exponent + i32::from(rounded.len() == EXCEL_PRECISION);
        let (first, rest) = rounded.split_at(1);
        let rest = rest.trim_end_matches('0');
        return if rest.is_empty() {
            format!("{sign}{first}E{exponent:+03}")
        } else {
            format!("{sign}{first}.{rest}E{exponent:+03}")
        };
    }
    let point = exponent + 1;
    let width = if point <= 0 {
        2 + (-point) as usize + digits.len()
    } else if (point as usize) < digits.len() {
        digits.len() + 1
    } else {
        point as usize
    };
    // Excel's fixed-form limit counts the decimal point and excludes the sign.
    if width > 20 {
        return format!("{sign}{coefficient}E{exponent:+03}");
    }

    if point <= 0 {
        return format!("{sign}0.{}{digits}", "0".repeat((-point) as usize));
    }
    let point = point as usize;
    if point < digits.len() {
        let (whole, fraction) = digits.split_at(point);
        format!("{sign}{whole}.{fraction}")
    } else {
        format!("{sign}{digits}{}", "0".repeat(point - digits.len()))
    }
}

impl<'a> Model<'a> {
    fn evaluate_broadcast_operand(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
        references: BroadcastReferences,
    ) -> Result<CalcResult, CalcResult> {
        let value = self.evaluate_node_in_context(node, cell);
        self.normalize_broadcast_operand(value, cell, references)
    }

    fn normalize_broadcast_operand(
        &mut self,
        value: CalcResult,
        cell: CellReferenceIndex,
        references: BroadcastReferences,
    ) -> Result<CalcResult, CalcResult> {
        match value {
            CalcResult::Range { left, right }
                if matches!(
                    references,
                    BroadcastReferences::ScalarSingletons
                        | BroadcastReferences::SingleCellOnly
                        | BroadcastReferences::NumericArrays {
                            scalar_singletons: true
                        }
                ) && left == right =>
            {
                Ok(self.evaluate_cell(left))
            }
            CalcResult::Range { .. }
                if matches!(references, BroadcastReferences::SingleCellOnly) =>
            {
                Ok(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Expected a single-cell reference".into(),
                ))
            }
            CalcResult::Range { left, right }
                if matches!(references, BroadcastReferences::NumericArrays { .. }) =>
            {
                if left.sheet != right.sheet {
                    return Err(CalcResult::new_error(
                        Error::ERROR,
                        cell,
                        "3D ranges are not allowed".into(),
                    ));
                }
                Ok(CalcResult::Array(self.evaluate_range(left, right)))
            }
            CalcResult::Range { left, right } => {
                if left.sheet != right.sheet {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "3D ranges are not allowed".into(),
                    ));
                }
                if matches!(references, BroadcastReferences::ReferenceOrigin) {
                    return Ok(self.evaluate_cell(left));
                }
                let rows = (i64::from(right.row) - i64::from(left.row) + 1).max(0) as usize;
                let columns =
                    (i64::from(right.column) - i64::from(left.column) + 1).max(0) as usize;
                if let Some((error, message)) = crate::functions::check_array_size(rows, columns) {
                    return Err(CalcResult::new_error(error, cell, message));
                }
                Ok(CalcResult::Array(self.evaluate_range(left, right)))
            }
            value => Ok(value),
        }
    }

    /// Apply a scalar operation to a value or each element of an array/range.
    /// Unlike coercing casts, this lets the operation inspect scalar errors,
    /// empty cells and original value types. The operation must return scalars.
    pub(crate) fn map_scalar_values(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
        map: impl FnMut(&mut Self, CalcResult) -> CalcResult,
    ) -> CalcResult {
        self.map_scalar_values_with_references(node, cell, BroadcastReferences::Arrays, map)
    }

    pub(crate) fn map_scalar_values_with_singleton_references(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
        map: impl FnMut(&mut Self, CalcResult) -> CalcResult,
    ) -> CalcResult {
        self.map_scalar_values_with_references(
            node,
            cell,
            BroadcastReferences::ScalarSingletons,
            map,
        )
    }

    pub(crate) fn map_scalar_values_at_reference_origin(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
        map: impl FnMut(&mut Self, CalcResult) -> CalcResult,
    ) -> CalcResult {
        self.map_scalar_values_with_references(
            node,
            cell,
            BroadcastReferences::ReferenceOrigin,
            map,
        )
    }

    fn map_scalar_values_with_references(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
        references: BroadcastReferences,
        mut map: impl FnMut(&mut Self, CalcResult) -> CalcResult,
    ) -> CalcResult {
        let array = match self.evaluate_broadcast_operand(node, cell, references) {
            Ok(CalcResult::Array(array)) => array,
            Ok(value) => return map(self, value),
            Err(error) => return error,
        };
        CalcResult::Array(
            array
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|item| {
                            let value = match item {
                                ArrayNode::Number(n) => CalcResult::Number(n),
                                ArrayNode::String(s) => CalcResult::String(s),
                                ArrayNode::Boolean(b) => CalcResult::Boolean(b),
                                ArrayNode::Empty => CalcResult::EmptyCell,
                                ArrayNode::Error(error) => {
                                    CalcResult::new_error(error, cell, String::new())
                                }
                            };
                            calc_result_to_array_node(map(self, value))
                        })
                        .collect()
                })
                .collect(),
        )
    }

    /// Lift a scalar operation over multiple typed operands. Singleton axes
    /// broadcast; missing positions yield NA. Scalar errors retain the shape
    /// supplied by other operands, while cycles and resource guards stop early.
    pub(crate) fn map_scalar_arguments(
        &mut self,
        nodes: &[Node],
        cell: CellReferenceIndex,
        mut map: impl FnMut(&mut Self, &[CalcResult]) -> CalcResult,
    ) -> CalcResult {
        self.map_scalar_arguments_with_references(nodes, cell, false, |model, values, _| {
            map(model, values)
        })
    }

    /// Lift scalar arguments, optionally treating a one-cell reference as a
    /// scalar while keeping an explicit 1×1 array an array.
    /// The callback receives whether any operand is lifted so it can produce one
    /// result per output position instead of returning a nested array.
    pub(crate) fn map_scalar_arguments_with_references(
        &mut self,
        nodes: &[Node],
        cell: CellReferenceIndex,
        scalar_singleton_references: bool,
        mut map: impl FnMut(&mut Self, &[CalcResult], bool) -> CalcResult,
    ) -> CalcResult {
        let references = if scalar_singleton_references {
            BroadcastReferences::ScalarSingletons
        } else {
            BroadcastReferences::Arrays
        };
        self.map_scalar_operands(nodes, cell, references, 0, |model, values, lifted, _| {
            map(model, values, lifted)
        })
    }

    pub(crate) fn map_scalar_arguments_with_reference_origins(
        &mut self,
        nodes: &[Node],
        cell: CellReferenceIndex,
        tracked_operands: usize,
        mut map: impl FnMut(&mut Self, &[CalcResult], &[bool]) -> CalcResult,
    ) -> CalcResult {
        self.map_scalar_operands(
            nodes,
            cell,
            BroadcastReferences::Arrays,
            tracked_operands,
            |model, values, _, origins| map(model, values, origins),
        )
    }

    pub(crate) fn map_scalar_arguments_with_single_cells(
        &mut self,
        nodes: &[Node],
        cell: CellReferenceIndex,
        mut map: impl FnMut(&mut Self, &[CalcResult]) -> CalcResult,
    ) -> CalcResult {
        self.map_scalar_operands(
            nodes,
            cell,
            BroadcastReferences::SingleCellOnly,
            0,
            |model, values, _, _| map(model, values),
        )
    }

    fn map_scalar_operands(
        &mut self,
        nodes: &[Node],
        cell: CellReferenceIndex,
        references: BroadcastReferences,
        tracked_operands: usize,
        mut map: impl FnMut(&mut Self, &[CalcResult], bool, &[bool]) -> CalcResult,
    ) -> CalcResult {
        let mut values = Vec::with_capacity(nodes.len());
        let mut reference_origins = Vec::with_capacity(tracked_operands.min(nodes.len()));
        let (mut rows, mut columns) = (1, 1);
        let mut has_array = false;
        for node in nodes {
            let operand = if reference_origins.len() < tracked_operands {
                let (value, is_reference) = self.evaluate_operand_with_reference_origin(node, cell);
                reference_origins.push(is_reference);
                self.normalize_broadcast_operand(value, cell, BroadcastReferences::ScalarSingletons)
            } else {
                self.evaluate_broadcast_operand(node, cell, references)
            };
            let value = match operand {
                Ok(value) => value,
                Err(error) => return error,
            };
            if matches!(
                &value,
                CalcResult::Error {
                    error: Error::CIRC,
                    ..
                }
            ) {
                return value;
            }
            if let CalcResult::Array(array) = &value {
                has_array = true;
                rows = rows.max(array.len());
                columns = columns.max(array.first().map_or(0, Vec::len));
            }
            values.push(value);
        }
        if !has_array {
            return map(self, &values, false, &reference_origins);
        }
        if let Some((error, message)) = crate::functions::check_array_size(rows, columns) {
            return CalcResult::new_error(error, cell, message);
        }
        let mut result = Vec::with_capacity(rows);
        let mut elements = Vec::with_capacity(values.len());
        for row in 0..rows {
            let mut output = Vec::with_capacity(columns);
            for column in 0..columns {
                elements.clear();
                for value in &values {
                    let value = match value {
                        CalcResult::Array(array) => {
                            let item = bcast_idx(array.len(), row)
                                .and_then(|r| array.get(r))
                                .and_then(|r| {
                                    bcast_idx(array.first().map_or(0, Vec::len), column)
                                        .and_then(|c| r.get(c))
                                });
                            match item {
                                Some(ArrayNode::Number(n)) => CalcResult::Number(*n),
                                Some(ArrayNode::String(s)) => CalcResult::String(s.clone()),
                                Some(ArrayNode::Boolean(b)) => CalcResult::Boolean(*b),
                                Some(ArrayNode::Empty) => CalcResult::EmptyCell,
                                Some(ArrayNode::Error(error)) => {
                                    CalcResult::new_error(error.clone(), cell, String::new())
                                }
                                None => CalcResult::new_error(Error::NA, cell, String::new()),
                            }
                        }
                        value => value.clone(),
                    };
                    elements.push(value);
                }
                output.push(calc_result_to_array_node(map(
                    self,
                    &elements,
                    true,
                    &reference_origins,
                )));
            }
            result.push(output);
        }
        CalcResult::Array(result)
    }

    pub(crate) fn cast_number(&self, s: &str) -> Option<f64> {
        match s.trim().parse::<f64>() {
            Ok(f) => Some(f),
            _ => {
                let currency = &self.locale.currency.symbol;
                let mut currencies = vec!["$", "€"];
                if !currencies.iter().any(|e| *e == currency) {
                    currencies.push(currency);
                }
                // Try to parse as a formatted number (e.g., dates, currencies, percentages)
                if let Ok((v, _number_format)) = parse_formatted_number(s, &currencies, self.locale)
                {
                    return Some(v);
                }
                None
            }
        }
    }
    pub(crate) fn get_number_or_array(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<NumberOrArray, CalcResult> {
        let value = self.evaluate_node_in_context(node, cell);
        if matches!(value, CalcResult::String(_)) {
            return self
                .cast_to_localized_argument_number(&value, cell)
                .map(NumberOrArray::Number);
        }
        self.as_number_or_array(value, cell)
    }

    pub(crate) fn as_number_or_array(
        &mut self,
        value: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<NumberOrArray, CalcResult> {
        match value {
            CalcResult::Number(f) => Ok(NumberOrArray::Number(f)),
            CalcResult::String(s) => match self.cast_number(&s) {
                Some(f) => Ok(NumberOrArray::Number(f)),
                None => Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Expecting number".to_string(),
                )),
            },
            CalcResult::Boolean(f) => {
                if f {
                    Ok(NumberOrArray::Number(1.0))
                } else {
                    Ok(NumberOrArray::Number(0.0))
                }
            }
            CalcResult::EmptyCell | CalcResult::EmptyArg => Ok(NumberOrArray::Number(0.0)),
            CalcResult::Range { left, right } => {
                let sheet = left.sheet;
                if sheet != right.sheet {
                    return Err(CalcResult::Error {
                        error: Error::ERROR,
                        origin: cell,
                        message: "3D ranges are not allowed".to_string(),
                    });
                }
                // we need to convert the range into an array
                let mut array = Vec::new();
                for row in left.row..=right.row {
                    let mut row_data = Vec::new();
                    for column in left.column..=right.column {
                        let value =
                            match self.evaluate_cell(CellReferenceIndex { sheet, column, row }) {
                                CalcResult::String(s) => ArrayNode::String(s),
                                CalcResult::Number(f) => ArrayNode::Number(f),
                                CalcResult::Boolean(b) => ArrayNode::Boolean(b),
                                CalcResult::Error { error, .. } => ArrayNode::Error(error),
                                CalcResult::Range { .. } | CalcResult::ReferenceUnion(_) => {
                                    // if we do things right this can never happen.
                                    // the evaluation of a cell should never return a range
                                    ArrayNode::Number(0.0)
                                }
                                CalcResult::EmptyCell => ArrayNode::Empty,
                                CalcResult::EmptyArg => ArrayNode::Empty,
                                CalcResult::Array(_) | CalcResult::Lambda(_) => {
                                    // if we do things right this can never happen.
                                    // the evaluation of a cell should never return an array or lambda
                                    ArrayNode::Number(0.0)
                                }
                            };
                        row_data.push(value);
                    }
                    array.push(row_data);
                }
                Ok(NumberOrArray::Array(array))
            }
            CalcResult::ReferenceUnion(_) => Err(CalcResult::reference_union_value_error(cell)),
            CalcResult::Array(s) => Ok(NumberOrArray::Array(s)),
            error @ CalcResult::Error { .. } => Err(error),
            CalcResult::Lambda(_) => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "LAMBDA cannot be used as a number".to_string(),
            )),
        }
    }

    /// Like `get_number_or_array` but preserves the full CalcResult type (no coercion to f64).
    /// Used for element-wise comparison operators.
    pub(crate) fn get_value_or_array(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<ValueOrArray, CalcResult> {
        match self.evaluate_node_in_context(node, cell) {
            error @ CalcResult::Error { .. } => Err(error),
            CalcResult::Range { left, right } => {
                Ok(ValueOrArray::Array(self.evaluate_range(left, right)))
            }
            CalcResult::ReferenceUnion(_) => Err(CalcResult::reference_union_value_error(cell)),
            CalcResult::Array(arr) => Ok(ValueOrArray::Array(arr)),
            other => Ok(ValueOrArray::Value(other)),
        }
    }

    /// Like `get_number_or_array` but for text: scalars are coerced to a `String`,
    /// ranges and arrays are returned as a 2-D array (to be processed element-wise).
    pub(crate) fn get_string_or_array(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<StringOrArray, CalcResult> {
        match self.evaluate_node_in_context(node, cell) {
            error @ CalcResult::Error { .. } => Err(error),
            CalcResult::Range { left, right } => {
                Ok(StringOrArray::Array(self.evaluate_range(left, right)))
            }
            CalcResult::Array(arr) => Ok(StringOrArray::Array(arr)),
            other => Ok(StringOrArray::String(self.cast_to_string(other, cell)?)),
        }
    }

    /// Applies a scalar numeric transform to values from a scalar, array, or range.
    pub(crate) fn apply_number_unary_with_coercion(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
        scalar_singleton_references: bool,
        cast: impl Fn(&mut Self, CalcResult, CellReferenceIndex) -> Result<f64, CalcResult>,
        op: impl Fn(f64) -> Result<f64, Error>,
    ) -> CalcResult {
        self.map_scalar_values_with_references(
            node,
            cell,
            BroadcastReferences::NumericArrays {
                scalar_singletons: scalar_singleton_references,
            },
            |model, value| {
                if matches!(value, CalcResult::Lambda(_)) {
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "LAMBDA cannot be used as a number".to_string(),
                    );
                }
                let number = match cast(model, value, cell) {
                    Ok(number) => number,
                    Err(error) => return error,
                };
                match op(number) {
                    Ok(number) => CalcResult::Number(number),
                    Err(error) => CalcResult::new_error(error, cell, String::new()),
                }
            },
        )
    }

    pub(crate) fn get_number(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let result = self.evaluate_node_in_context(node, cell);
        self.cast_to_number(result, cell)
    }

    pub(crate) fn cast_to_number_with_finite_text(
        &mut self,
        value: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let is_text = matches!(value, CalcResult::String(_));
        let number = self.cast_to_number(value, cell)?;
        if is_text && !number.is_finite() {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expecting finite number text".into(),
            ));
        }
        Ok(number)
    }

    pub(crate) fn cast_to_number(
        &mut self,
        result: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match result {
            CalcResult::Number(f) => Ok(f),
            CalcResult::String(s) => match self.cast_number(&s) {
                Some(f) => Ok(f),
                None => Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Expecting number".to_string(),
                )),
            },
            CalcResult::Boolean(f) => {
                if f {
                    Ok(1.0)
                } else {
                    Ok(0.0)
                }
            }
            CalcResult::EmptyCell | CalcResult::EmptyArg => Ok(0.0),
            error @ CalcResult::Error { .. } => Err(error),
            CalcResult::ReferenceUnion(_) => Err(CalcResult::reference_union_value_error(cell)),
            CalcResult::Range { .. } => Err(CalcResult::Error {
                error: Error::NIMPL,
                origin: cell,
                message: "Arrays not supported yet".to_string(),
            }),
            CalcResult::Array(_) | CalcResult::Lambda(_) => Err(CalcResult::Error {
                error: Error::NIMPL,
                origin: cell,
                message: "Arrays not supported yet".to_string(),
            }),
        }
    }

    pub(crate) fn cast_to_conversion_number(
        &mut self,
        result: &CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        if let CalcResult::String(text) = result {
            parse_conversion_number_text(text, self.locale)
                .or_else(|| self.conversion_temporal_number(text))
                .ok_or_else(|| CalcResult::new_error(Error::VALUE, cell, "Expecting number".into()))
        } else {
            self.cast_to_number(result.clone(), cell)
        }
    }

    pub(crate) fn get_localized_argument_number(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let value = self.evaluate_node_in_context(node, cell);
        self.cast_to_localized_argument_number(&value, cell)
    }

    pub(crate) fn get_formatted_argument_number(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let value = self.evaluate_node_in_context(node, cell);
        self.cast_to_formatted_argument_number(&value, cell)
    }

    pub(crate) fn cast_to_formatted_argument_number(
        &mut self,
        value: &CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match value {
            CalcResult::String(text) => self.text_position_number(text).ok_or_else(|| {
                CalcResult::new_error(Error::VALUE, cell, "Expecting number".into())
            }),
            value => self.cast_to_number(value.clone(), cell),
        }
    }

    pub(crate) fn cast_to_formatted_argument_number_no_bools(
        &mut self,
        value: &CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        if matches!(value, CalcResult::Boolean(_)) {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expecting number".to_string(),
            ));
        }
        self.cast_to_formatted_argument_number(value, cell)
    }

    pub(crate) fn get_number_no_bools(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let result = self.evaluate_node_in_context(node, cell);
        self.cast_to_number_no_bools(result, cell)
    }

    pub(crate) fn cast_to_number_no_bools(
        &mut self,
        result: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        if matches!(result, CalcResult::Boolean(_)) {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expecting number".to_string(),
            ));
        }
        self.cast_to_number(result, cell)
    }

    pub(crate) fn get_string(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<String, CalcResult> {
        let result = self.evaluate_node_in_context(node, cell);
        self.cast_to_string(result, cell)
    }

    pub(crate) fn cast_to_string(
        &mut self,
        result: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<String, CalcResult> {
        match result {
            CalcResult::Number(f) => Ok(number_to_formula_text(f)),
            CalcResult::String(s) => Ok(s),
            CalcResult::Boolean(f) => {
                if f {
                    Ok("TRUE".to_string())
                } else {
                    Ok("FALSE".to_string())
                }
            }
            CalcResult::EmptyCell | CalcResult::EmptyArg => Ok("".to_string()),
            error @ CalcResult::Error { .. } => Err(error),
            CalcResult::ReferenceUnion(_) => Err(CalcResult::reference_union_value_error(cell)),
            CalcResult::Range { .. } => Err(CalcResult::Error {
                error: Error::NIMPL,
                origin: cell,
                message: "Arrays not supported yet".to_string(),
            }),
            CalcResult::Array(_) | CalcResult::Lambda(_) => Err(CalcResult::Error {
                error: Error::NIMPL,
                origin: cell,
                message: "Arrays not supported yet".to_string(),
            }),
        }
    }

    pub(crate) fn get_boolean(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<bool, CalcResult> {
        let result = self.evaluate_node_in_context(node, cell);
        self.cast_to_bool(result, cell)
    }

    pub(crate) fn cast_to_bool(
        &mut self,
        result: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<bool, CalcResult> {
        match result {
            CalcResult::Number(f) => Ok(!crate::arithmetic::is_zero_for_sign(f)),
            CalcResult::String(s) => {
                if s.to_lowercase() == *"true" {
                    return Ok(true);
                } else if s.to_lowercase() == *"false" {
                    return Ok(false);
                }
                Err(CalcResult::Error {
                    error: Error::VALUE,
                    origin: cell,
                    message: "Expected boolean".to_string(),
                })
            }
            CalcResult::Boolean(b) => Ok(b),
            CalcResult::EmptyCell | CalcResult::EmptyArg => Ok(false),
            error @ CalcResult::Error { .. } => Err(error),
            CalcResult::ReferenceUnion(_) => Err(CalcResult::reference_union_value_error(cell)),
            CalcResult::Range { .. } => Err(CalcResult::Error {
                error: Error::NIMPL,
                origin: cell,
                message: "Arrays not supported yet".to_string(),
            }),
            CalcResult::Array(_) | CalcResult::Lambda(_) => Err(CalcResult::Error {
                error: Error::NIMPL,
                origin: cell,
                message: "Arrays not supported yet".to_string(),
            }),
        }
    }

    // tries to return a reference. That is either a reference or a formula that evaluates to a range/reference
    pub(crate) fn get_reference(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<Range, CalcResult> {
        match node {
            Node::ReferenceKind {
                column,
                absolute_column,
                row,
                absolute_row,
                sheet_index,
                sheet_name: _,
            } => {
                let left = CellReferenceIndex {
                    sheet: *sheet_index,
                    row: if *absolute_row { *row } else { *row + cell.row },
                    column: if *absolute_column {
                        *column
                    } else {
                        *column + cell.column
                    },
                };

                Ok(Range { left, right: left })
            }
            _ => {
                let value = if matches!(
                    node,
                    Node::FunctionKind {
                        kind: crate::functions::Function::If
                            | crate::functions::Function::Index
                            | crate::functions::Function::Xlookup,
                        ..
                    }
                ) {
                    self.evaluate_node_with_reference(node, cell)
                } else {
                    self.evaluate_node_in_context(node, cell)
                };
                if value.is_error() {
                    return Err(value);
                }
                match value {
                    CalcResult::Range { left, right } => Ok(Range { left, right }),
                    CalcResult::ReferenceUnion(_) => Err(CalcResult::new_error(
                        Error::REF,
                        cell,
                        "Expected a single reference area".into(),
                    )),
                    _ => Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Expected reference".into(),
                    )),
                }
            }
        }
    }
}
