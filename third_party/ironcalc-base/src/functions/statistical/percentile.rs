use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

impl<'a> Model<'a> {
    pub(super) fn sorted_values_source(
        &mut self,
        arg: &Node,
        cell: CellReferenceIndex,
    ) -> Result<CalcResult, CalcResult> {
        match self.evaluate_node_with_reference(arg, cell) {
            value @ (CalcResult::Boolean(_) | CalcResult::String(_) | CalcResult::EmptyArg) => {
                self.cast_to_number(value, cell).map(CalcResult::Number)
            }
            error @ CalcResult::Error { .. } => Err(error),
            source => Ok(source),
        }
    }

    pub(crate) fn collect_sorted_values(
        &mut self,
        source: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<Vec<f64>, CalcResult> {
        let values = match source {
            CalcResult::Range { left, right } if left.sheet == right.sheet => {
                self.values_from_range(left, right)?
            }
            CalcResult::Array(array) => self.values_from_array(array).map_err(|error| {
                CalcResult::new_error(error, cell, "Error in data array".into())
            })?,
            CalcResult::Number(number) => vec![Some(number)],
            CalcResult::EmptyCell => vec![],
            _ => {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Expected numeric range".into(),
                ));
            }
        };
        let mut sorted: Vec<_> = values.into_iter().flatten().collect();
        if sorted.iter().any(|number| !number.is_finite()) {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid data number".into(),
            ));
        }
        sorted.sort_by(f64::total_cmp);
        Ok(sorted)
    }

    pub(crate) fn fn_percentile_inc(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.percentile_arguments(args, cell, false, false)
    }

    pub(crate) fn fn_percentile_exc(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.percentile_arguments(args, cell, true, false)
    }

    pub(crate) fn percentile_arguments(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        exclusive: bool,
        quartile: bool,
    ) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        let source = match self.sorted_values_source(&args[0], cell) {
            Ok(source) => source,
            Err(
                error @ CalcResult::Error {
                    error: Error::CIRC, ..
                },
            ) => return error,
            Err(error) => return self.map_scalar_values(&args[1], cell, |_, _| error.clone()),
        };
        let sorted = self.collect_sorted_values(source, cell);
        if let Err(
            error @ CalcResult::Error {
                error: Error::CIRC, ..
            },
        ) = &sorted
        {
            return error.clone();
        }
        self.map_scalar_values(&args[1], cell, |model, value| {
            let mut k = match model.cast_to_localized_argument_number(&value, cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            let sorted = match &sorted {
                Ok(values) => values,
                Err(error) => return error.clone(),
            };
            let invalid =
                || CalcResult::new_error(Error::NUM, cell, "Percentile outside data bounds".into());
            if sorted.is_empty() || !k.is_finite() {
                return invalid();
            }
            if quartile {
                let quart = k.floor();
                let valid = if exclusive {
                    (1.0..=3.0).contains(&quart)
                } else {
                    (0.0..=4.0).contains(&quart)
                };
                if !valid {
                    return invalid();
                }
                k = quart / 4.0;
            }
            let result = if exclusive {
                let n = sorted.len() as f64;
                if k <= 0.0 || k >= 1.0 || k < 1.0 / (n + 1.0) || k > n / (n + 1.0) {
                    return invalid();
                }
                let rank = (k * (n + 1.0) - 1.0).clamp(0.0, n - 1.0);
                let low = (rank.floor() as usize).min(sorted.len() - 1);
                let high = (low + 1).min(sorted.len() - 1);
                let fraction = rank - rank.floor();
                interpolate_percentile(sorted[low], sorted[high], fraction)
            } else {
                if !(0.0..=1.0).contains(&k) {
                    return invalid();
                }
                percentile_inc_impl(sorted, k)
            };
            if result.is_finite() {
                CalcResult::Number(result)
            } else {
                invalid()
            }
        })
    }

    pub(crate) fn fn_percentrank_inc(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.percentrank_arguments(args, cell, false)
    }

    pub(crate) fn fn_percentrank_exc(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.percentrank_arguments(args, cell, true)
    }

    fn percentrank_arguments(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        exclusive: bool,
    ) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let operands = &args[1..];
        let source = match self.sorted_values_source(&args[0], cell) {
            Ok(source) => source,
            Err(
                error @ CalcResult::Error {
                    error: Error::CIRC, ..
                },
            ) => return error,
            Err(error) => return self.map_scalar_arguments(operands, cell, |_, _| error.clone()),
        };
        let sorted = self.collect_sorted_values(source, cell);
        if let Err(
            error @ CalcResult::Error {
                error: Error::CIRC, ..
            },
        ) = &sorted
        {
            return error.clone();
        }
        self.map_scalar_arguments(operands, cell, |model, values| {
            let x = match model.cast_to_localized_argument_number(&values[0], cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            let significance = match values.get(1) {
                None | Some(CalcResult::EmptyArg) => 3.0,
                Some(value) => match model.cast_to_localized_argument_number(value, cell) {
                    Ok(number) => number.trunc(),
                    Err(error) => return error,
                },
            };
            let sorted = match &sorted {
                Ok(values) => values,
                Err(error) => return error.clone(),
            };
            if sorted.is_empty() || x < sorted[0] || x > sorted[sorted.len() - 1] {
                return CalcResult::new_error(Error::NA, cell, "Value outside data range".into());
            }
            if sorted.len() == 1 && x == sorted[0] {
                return CalcResult::Number(1.0);
            }
            if !x.is_finite() || !significance.is_finite() || significance < 1.0 {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid percentile-rank arguments".into(),
                );
            }
            if significance > f64::from(f64::MAX_10_EXP) {
                return CalcResult::new_error(
                    Error::DIV,
                    cell,
                    "Percentile-rank significance exceeds the decimal scale".into(),
                );
            }
            let position = match percentrank_position(sorted, x) {
                Ok(position) => position,
                Err(error) => {
                    return CalcResult::new_error(
                        error,
                        cell,
                        "Percentile rank out of range".into(),
                    );
                }
            };
            let rank = if exclusive {
                (position + 1.0) / (sorted.len() as f64 + 1.0)
            } else {
                position / (sorted.len() as f64 - 1.0)
            };
            match crate::number_format::round_decimal(
                rank,
                significance,
                crate::number_format::DecimalRounding::TowardZero,
            ) {
                Some(number) => CalcResult::Number(number),
                None => {
                    CalcResult::new_error(Error::NUM, cell, "Percentile rank out of range".into())
                }
            }
        })
    }
}

/// PERCENTILE.INC interpolation: rank = k*(n-1) in 0-indexed sorted array.
pub(crate) fn percentile_inc_impl(sorted: &[f64], k: f64) -> f64 {
    let n = sorted.len();
    if n == 1 {
        return sorted[0];
    }
    let rank = k * (n - 1) as f64;
    let low = rank.floor() as usize;
    let high = (low + 1).min(n - 1);
    let frac = rank - rank.floor();
    interpolate_percentile(sorted[low], sorted[high], frac)
}

fn interpolate_percentile(low: f64, high: f64, fraction: f64) -> f64 {
    if fraction == 0.0 || low == high {
        return low;
    }
    if fraction == 1.0 {
        return high;
    }
    low + fraction * (high - low)
}

fn percentrank_position(sorted: &[f64], x: f64) -> Result<f64, Error> {
    let first = sorted.partition_point(|&value| value < x);
    if sorted[first] == x {
        let after = first + sorted[first..].partition_point(|&value| value == x);
        // Exact matches report an unrepresentable adjacent gap as #NUM!.
        let lower_overflow = first > 0 && !(x - sorted[first - 1]).is_finite();
        let upper_overflow = after < sorted.len() && !(sorted[after] - x).is_finite();
        if lower_overflow || upper_overflow {
            return Err(Error::NUM);
        }
        return Ok(first as f64);
    }
    let low = sorted[first - 1];
    let span = sorted[first] - low;
    if !span.is_finite() {
        return Err(Error::DIV);
    }
    Ok(first as f64 - 1.0 + (x - low) / span)
}
