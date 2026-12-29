use crate::{
    calc_result::CalcResult,
    cast::{array_node_to_string, NumberOrArray, StringOrArray, ValueOrArray},
    expressions::{
        parser::{ArrayNode, Node},
        token::{Error, OpCompare},
        types::CellReferenceIndex,
    },
    functions::util::compare_values,
    model::Model,
    number_format::to_excel_precision,
};

pub(crate) fn checked_power(base: f64, exponent: f64) -> Result<f64, Error> {
    if !base.is_finite() || !exponent.is_finite() {
        return Err(Error::NUM);
    }
    if base == 0.0 && exponent <= 0.0 {
        return Err(if exponent == 0.0 {
            Error::NUM
        } else {
            Error::DIV
        });
    }
    let fractional = exponent.fract() != 0.0;
    let power = exponent.abs();
    let integer_power = !fractional && power < f64::from(u32::MAX);
    let negative = if base < 0.0 && !integer_power {
        // Outside the integer path, Excel accepts only unit fractions with
        // an odd signed 32-bit denominator for negative bases.
        let denominator = to_excel_precision(exponent.abs().recip(), 15);
        if denominator >= f64::from(i32::MAX) || denominator % 2.0 != 1.0 {
            return Err(Error::NUM);
        }
        true
    } else {
        base < 0.0 && exponent % 2.0 != 0.0
    };

    let magnitude = base.abs();
    let mut value = if power == 0.5 {
        magnitude.sqrt()
    } else if fractional {
        (magnitude.ln() * power).exp()
    } else if integer_power {
        // Excel uses exponentiation by squaring below the unsigned 32-bit limit.
        let mut result = 1.0;
        let mut factor = magnitude;
        let mut remaining = power as u32;
        while remaining != 0 {
            if remaining & 1 != 0 {
                result *= factor;
            }
            factor *= factor;
            remaining >>= 1;
        }
        result
    } else {
        magnitude.powf(power)
    };
    if exponent < 0.0 {
        // Excel treats subnormal denominators as zero when taking a reciprocal.
        if value < f64::MIN_POSITIVE {
            return Err(Error::DIV);
        }
        value = value.recip();
        if value.is_subnormal() {
            value = 0.0;
        }
    }
    checked_arithmetic_result(if negative { -value } else { value })
}

fn checked_arithmetic_result(value: f64) -> Result<f64, Error> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Error::NUM)
    }
}

pub(crate) fn correct_cancellation(left: f64, right: f64, result: f64) -> f64 {
    if left.is_sign_positive() == right.is_sign_positive() || left == 0.0 || right == 0.0 {
        return result;
    }
    // The threshold is eight ULPs at the magnitude of the left operand.
    let exponent = left.to_bits() & 0x7ff0_0000_0000_0000;
    let unit = f64::from_bits(exponent | 1) - f64::from_bits(exponent);
    if result.abs() < 8.0 * unit {
        0.0
    } else {
        result
    }
}

pub(crate) fn is_zero_for_sign(value: f64) -> bool {
    // 2^-1026, smaller than the minimum normal number.
    value.abs() < f64::from_bits(1 << 48)
}

/// Maps an output index `i` back to the source array index, applying Excel's
/// size-1 broadcasting rule: a length-1 dimension repeats its only element, an
/// equal-length dimension maps one-to-one, and any other mismatch is out of range.
pub(crate) fn bcast_idx(len: usize, i: usize) -> Option<usize> {
    if len == 1 {
        Some(0)
    } else if i < len {
        Some(i)
    } else {
        None
    }
}

/// Unify how we map booleans/strings to f64
fn to_f64(model: &Model<'_>, value: &ArrayNode) -> Result<f64, Error> {
    match value {
        ArrayNode::Number(f) => Ok(*f),
        ArrayNode::Boolean(b) => Ok(if *b { 1.0 } else { 0.0 }),
        ArrayNode::String(text) => model.formatted_scalar_number(text).ok_or(Error::VALUE),
        ArrayNode::Error(err) => Err(err.clone()),
        ArrayNode::Empty => Ok(0.0),
    }
}

impl<'a> Model<'a> {
    /// Applies `op` element‐wise for arrays/numbers.
    pub(crate) fn handle_arithmetic(
        &mut self,
        left: &Node,
        right: &Node,
        cell: CellReferenceIndex,
        op: &dyn Fn(f64, f64) -> Result<f64, Error>,
    ) -> CalcResult {
        let evaluate = |left, right| op(left, right).and_then(checked_arithmetic_result);
        let to_node = |value| match value {
            Ok(value) => ArrayNode::Number(value),
            Err(error) => ArrayNode::Error(error),
        };
        let l = match self.get_number_or_array(left, cell) {
            Ok(f) => f,
            Err(s) => {
                return s;
            }
        };
        let r = match self.get_number_or_array(right, cell) {
            Ok(f) => f,
            Err(s) => {
                return s;
            }
        };
        match (l, r) {
            // -----------------------------------------------------
            // Case 1: Both are numbers
            // -----------------------------------------------------
            (NumberOrArray::Number(f1), NumberOrArray::Number(f2)) => match evaluate(f1, f2) {
                Ok(x) => CalcResult::Number(x),
                Err(Error::DIV) => CalcResult::Error {
                    error: Error::DIV,
                    origin: cell,
                    message: "Divide by 0".to_string(),
                },
                Err(Error::VALUE) => CalcResult::Error {
                    error: Error::VALUE,
                    origin: cell,
                    message: "Invalid number".to_string(),
                },
                Err(e) => CalcResult::Error {
                    error: e,
                    origin: cell,
                    message: "Unknown error".to_string(),
                },
            },

            // -----------------------------------------------------
            // Case 2: left is Number, right is Array
            // -----------------------------------------------------
            (NumberOrArray::Number(f1), NumberOrArray::Array(a2)) => {
                let mut array = Vec::new();
                for row in a2 {
                    let mut data_row = Vec::new();
                    for node in row {
                        data_row.push(to_node(to_f64(self, &node).and_then(|f2| evaluate(f1, f2))));
                    }
                    array.push(data_row);
                }
                CalcResult::Array(array)
            }

            // -----------------------------------------------------
            // Case 3: left is Array, right is Number
            // -----------------------------------------------------
            (NumberOrArray::Array(a1), NumberOrArray::Number(f2)) => {
                let mut array = Vec::new();
                for row in a1 {
                    let mut data_row = Vec::new();
                    for node in row {
                        data_row.push(to_node(to_f64(self, &node).and_then(|f1| evaluate(f1, f2))));
                    }
                    array.push(data_row);
                }
                CalcResult::Array(array)
            }

            // -----------------------------------------------------
            // Case 4: Both are arrays
            // -----------------------------------------------------
            (NumberOrArray::Array(a1), NumberOrArray::Array(a2)) => {
                let n1 = a1.len();
                let m1 = a1.first().map(|r| r.len()).unwrap_or(0);
                let n2 = a2.len();
                let m2 = a2.first().map(|r| r.len()).unwrap_or(0);
                let n = n1.max(n2);
                let m = m1.max(m2);

                let mut array = Vec::new();
                for i in 0..n {
                    let row1 = bcast_idx(n1, i).and_then(|ri| a1.get(ri));
                    let row2 = bcast_idx(n2, i).and_then(|ri| a2.get(ri));

                    let mut data_row = Vec::new();
                    for j in 0..m {
                        let val1 = row1.and_then(|r| bcast_idx(m1, j).and_then(|cj| r.get(cj)));
                        let val2 = row2.and_then(|r| bcast_idx(m2, j).and_then(|cj| r.get(cj)));

                        let result = match (val1, val2) {
                            (Some(v1), Some(v2)) => {
                                to_f64(self, v1).and_then(|f1| evaluate(f1, to_f64(self, v2)?))
                            }
                            _ => Err(Error::NA),
                        };
                        data_row.push(to_node(result));
                    }
                    array.push(data_row);
                }
                CalcResult::Array(array)
            }
        }
    }

    /// Applies the concatenation operator (`&`) element-wise.
    /// When either operand is a range or array the result is an array of strings;
    /// when both are scalars the result is a single String.
    pub(crate) fn handle_concatenate(
        &mut self,
        left: &Node,
        right: &Node,
        cell: CellReferenceIndex,
    ) -> CalcResult {
        let l = match self.get_string_or_array(left, cell) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let r = match self.get_string_or_array(right, cell) {
            Ok(v) => v,
            Err(e) => return e,
        };

        // Concatenates two array elements, propagating errors as error nodes.
        let concat_nodes = |a: &ArrayNode, b: &ArrayNode| -> ArrayNode {
            match (array_node_to_string(a), array_node_to_string(b)) {
                (Ok(sa), Ok(sb)) => ArrayNode::String(format!("{sa}{sb}")),
                (Err(e), _) | (_, Err(e)) => ArrayNode::Error(e),
            }
        };

        match (l, r) {
            (StringOrArray::String(s1), StringOrArray::String(s2)) => {
                CalcResult::String(format!("{s1}{s2}"))
            }
            (StringOrArray::String(s1), StringOrArray::Array(a2)) => CalcResult::Array(
                a2.iter()
                    .map(|row| {
                        row.iter()
                            .map(|n| concat_nodes(&ArrayNode::String(s1.clone()), n))
                            .collect()
                    })
                    .collect(),
            ),
            (StringOrArray::Array(a1), StringOrArray::String(s2)) => CalcResult::Array(
                a1.iter()
                    .map(|row| {
                        row.iter()
                            .map(|n| concat_nodes(n, &ArrayNode::String(s2.clone())))
                            .collect()
                    })
                    .collect(),
            ),
            (StringOrArray::Array(a1), StringOrArray::Array(a2)) => {
                let n1 = a1.len();
                let m1 = a1.first().map(|r| r.len()).unwrap_or(0);
                let n2 = a2.len();
                let m2 = a2.first().map(|r| r.len()).unwrap_or(0);
                let rows = n1.max(n2);
                let cols = m1.max(m2);
                let mut array = Vec::with_capacity(rows);
                for ri in 0..rows {
                    let row1 = bcast_idx(n1, ri).and_then(|i| a1.get(i));
                    let row2 = bcast_idx(n2, ri).and_then(|i| a2.get(i));
                    let mut data_row = Vec::with_capacity(cols);
                    for ci in 0..cols {
                        let v1 = row1.and_then(|r| bcast_idx(m1, ci).and_then(|j| r.get(j)));
                        let v2 = row2.and_then(|r| bcast_idx(m2, ci).and_then(|j| r.get(j)));
                        let node = match (v1, v2) {
                            (Some(v1), Some(v2)) => concat_nodes(v1, v2),
                            _ => ArrayNode::Error(Error::NA),
                        };
                        data_row.push(node);
                    }
                    array.push(data_row);
                }
                CalcResult::Array(array)
            }
        }
    }

    /// Applies a comparison operator element-wise.
    /// When either operand is a range or array the result is an array of booleans;
    /// when both are scalars the result is a single Boolean.
    pub(crate) fn handle_comparison(
        &mut self,
        left: &Node,
        right: &Node,
        cell: CellReferenceIndex,
        kind: &OpCompare,
    ) -> CalcResult {
        let l = match self.get_value_or_array(left, cell) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let r = match self.get_value_or_array(right, cell) {
            Ok(v) => v,
            Err(e) => return e,
        };

        let apply = |lv: &CalcResult, rv: &CalcResult| -> bool {
            let cmp = compare_values(lv, rv);
            match kind {
                OpCompare::Equal => cmp == 0,
                OpCompare::LessThan => cmp == -1,
                OpCompare::GreaterThan => cmp == 1,
                OpCompare::LessOrEqualThan => cmp < 1,
                OpCompare::GreaterOrEqualThan => cmp > -1,
                OpCompare::NonEqual => cmp != 0,
            }
        };

        let node_to_calc = |node: &ArrayNode| -> CalcResult {
            match node {
                ArrayNode::Number(n) => CalcResult::Number(*n),
                ArrayNode::Boolean(b) => CalcResult::Boolean(*b),
                ArrayNode::String(s) => CalcResult::String(s.clone()),
                ArrayNode::Error(e) => CalcResult::Error {
                    error: e.clone(),
                    origin: cell,
                    message: String::new(),
                },
                ArrayNode::Empty => CalcResult::EmptyCell,
            }
        };
        let compare_elements = |left: &CalcResult, right: &CalcResult| match (left, right) {
            (CalcResult::Error { error, .. }, _) | (_, CalcResult::Error { error, .. }) => {
                ArrayNode::Error(error.clone())
            }
            _ => ArrayNode::Boolean(apply(left, right)),
        };

        match (l, r) {
            (ValueOrArray::Value(lv), ValueOrArray::Value(rv)) => {
                CalcResult::Boolean(apply(&lv, &rv))
            }
            (ValueOrArray::Array(la), ValueOrArray::Value(rv)) => CalcResult::Array(
                la.iter()
                    .map(|row| {
                        row.iter()
                            .map(|n| compare_elements(&node_to_calc(n), &rv))
                            .collect()
                    })
                    .collect(),
            ),
            (ValueOrArray::Value(lv), ValueOrArray::Array(ra)) => CalcResult::Array(
                ra.iter()
                    .map(|row| {
                        row.iter()
                            .map(|n| compare_elements(&lv, &node_to_calc(n)))
                            .collect()
                    })
                    .collect(),
            ),
            (ValueOrArray::Array(la), ValueOrArray::Array(ra)) => {
                let n1 = la.len();
                let m1 = la.first().map(|r| r.len()).unwrap_or(0);
                let n2 = ra.len();
                let m2 = ra.first().map(|r| r.len()).unwrap_or(0);
                let rows = n1.max(n2);
                let cols = m1.max(m2);
                let mut array = Vec::with_capacity(rows);
                for ri in 0..rows {
                    let lrow = bcast_idx(n1, ri).and_then(|i| la.get(i));
                    let rrow = bcast_idx(n2, ri).and_then(|i| ra.get(i));
                    let mut data_row = Vec::with_capacity(cols);
                    for ci in 0..cols {
                        let lv = lrow
                            .and_then(|r| bcast_idx(m1, ci).and_then(|j| r.get(j)))
                            .map(node_to_calc);
                        let rv = rrow
                            .and_then(|r| bcast_idx(m2, ci).and_then(|j| r.get(j)))
                            .map(node_to_calc);
                        let node = match (lv, rv) {
                            (Some(lv), Some(rv)) => compare_elements(&lv, &rv),
                            _ => ArrayNode::Error(Error::NA),
                        };
                        data_row.push(node);
                    }
                    array.push(data_row);
                }
                CalcResult::Array(array)
            }
        }
    }
}
