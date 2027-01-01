use std::cmp::Ordering;

use crate::constants::{LAST_COLUMN, LAST_ROW};

use crate::expressions::parser::ArrayNode;
use crate::expressions::types::CellReferenceIndex;
use crate::functions::Function;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

#[derive(PartialEq)]
pub(in crate::functions) enum StatisticalArgumentMode {
    NumericCollections,
    Sum,
    Product,
    SumOfSquares,
    ExtremaA,
    AverageA,
}

enum StatisticalNumberOrigin {
    Argument,
    CoercedCollection,
}

fn standard_deviation_for_moments(
    values: &[f64],
    mean: f64,
    degrees_of_freedom: f64,
) -> Result<f64, Error> {
    let mut squared_deviations = 0.0;
    let mut overflowed = false;
    for value in values {
        let squared = (value - mean).powi(2);
        if !squared.is_finite() {
            overflowed = true;
        } else if squared >= f64::MIN_POSITIVE {
            squared_deviations += squared;
            // Excel continues the variance sum from zero after an overflowing addition.
            if !squared_deviations.is_finite() {
                squared_deviations = 0.0;
                overflowed = true;
            }
        }
    }
    let variance = squared_deviations / degrees_of_freedom;
    if variance < f64::MIN_POSITIVE {
        return Err(Error::DIV);
    }
    if overflowed {
        return Err(Error::NUM);
    }
    Ok(variance.sqrt())
}

impl<'a> Model<'a> {
    pub(super) fn for_each_value_with_reference_coercion<F>(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        coerce_referenced_text_and_booleans: bool,
        mut f: F,
    ) -> Result<(), CalcResult>
    where
        F: FnMut(f64),
    {
        for arg in args {
            let value = match self
                .evaluate_node_with_reference(arg, cell)
                .into_reference_areas()
            {
                Ok(areas) => {
                    self.visit_reference_values(areas, cell, |value| {
                        match value {
                            CalcResult::Number(value) => f(value),
                            CalcResult::Boolean(value) if coerce_referenced_text_and_booleans => {
                                f(f64::from(value));
                            }
                            CalcResult::String(_) if coerce_referenced_text_and_booleans => f(0.0),
                            error @ CalcResult::Error { .. } => return Err(error),
                            _ => {}
                        }
                        Ok(())
                    })?;
                    continue;
                }
                Err(value) => value,
            };
            match value {
                value @ (CalcResult::Number(_)
                | CalcResult::Boolean(_)
                | CalcResult::String(_)
                | CalcResult::EmptyArg) => {
                    f(self.cast_to_number(value, cell)?);
                }
                CalcResult::Array(array) => {
                    for row in array {
                        for value in row {
                            match value {
                                ArrayNode::Number(value) => {
                                    f(value);
                                }
                                ArrayNode::Error(error) => {
                                    return Err(CalcResult::Error {
                                        error,
                                        origin: cell,
                                        message: "Error in array".to_string(),
                                    });
                                }
                                _ => {
                                    // ignore non-numeric
                                }
                            }
                        }
                    }
                }
                error @ CalcResult::Error { .. } => return Err(error),
                // Everything else is ignored
                _ => {}
            }
        }

        Ok(())
    }

    pub(in crate::functions) fn for_each_statistical_argument_value<F>(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        mode: StatisticalArgumentMode,
        mut f: F,
    ) -> Result<(), CalcResult>
    where
        F: FnMut(f64),
    {
        self.for_each_statistical_argument_with_origin(args, cell, mode, |value, _| f(value))
    }

    fn for_each_statistical_argument_with_origin<F>(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        mode: StatisticalArgumentMode,
        mut f: F,
    ) -> Result<(), CalcResult>
    where
        F: FnMut(f64, StatisticalNumberOrigin),
    {
        let coerce_reference_values = matches!(
            mode,
            StatisticalArgumentMode::ExtremaA | StatisticalArgumentMode::AverageA
        );
        let skip_omitted_arguments = matches!(
            mode,
            StatisticalArgumentMode::Product | StatisticalArgumentMode::SumOfSquares
        );
        let count_array_text = mode == StatisticalArgumentMode::AverageA;
        let mut collection_error = None;
        let mut defer_collection_error = |error| {
            if matches!(
                error,
                CalcResult::Error {
                    error: Error::CIRC,
                    ..
                }
            ) {
                return Err(error);
            }
            collection_error.get_or_insert(error);
            Ok(())
        };
        for arg in args {
            let preserve_reference = mode != StatisticalArgumentMode::Sum
                || matches!(
                    arg,
                    Node::ReferenceKind { .. }
                        | Node::FunctionKind {
                            kind: Function::If | Function::Index,
                            ..
                        }
                );
            let value = if preserve_reference {
                self.evaluate_node_with_reference(arg, cell)
            } else {
                self.evaluate_node_in_context(arg, cell)
            };
            let value = match value.into_reference_areas() {
                Ok(areas) => {
                    if let Err(error) = self.visit_reference_values(areas, cell, |value| {
                        match value {
                            CalcResult::Number(value) => {
                                f(value, StatisticalNumberOrigin::Argument);
                            }
                            CalcResult::Boolean(value) if coerce_reference_values => {
                                f(f64::from(value), StatisticalNumberOrigin::CoercedCollection);
                            }
                            CalcResult::String(_) if coerce_reference_values => {
                                f(0.0, StatisticalNumberOrigin::CoercedCollection);
                            }
                            error @ CalcResult::Error { .. } => return Err(error),
                            _ => {}
                        }
                        Ok(())
                    }) {
                        defer_collection_error(error)?;
                    }
                    continue;
                }
                Err(value) => value,
            };
            match value {
                CalcResult::EmptyArg if skip_omitted_arguments => {}
                value @ (CalcResult::Number(_)
                | CalcResult::Boolean(_)
                | CalcResult::String(_)
                | CalcResult::EmptyCell
                | CalcResult::EmptyArg) => {
                    f(
                        self.cast_to_localized_argument_number(&value, cell)?,
                        StatisticalNumberOrigin::Argument,
                    );
                }
                value @ CalcResult::Lambda(_)
                    if matches!(
                        mode,
                        StatisticalArgumentMode::Sum | StatisticalArgumentMode::Product
                    ) =>
                {
                    f(
                        self.cast_to_number(value, cell)?,
                        StatisticalNumberOrigin::Argument,
                    );
                }
                CalcResult::Array(array) => {
                    for value in array.into_iter().flatten() {
                        match value {
                            ArrayNode::Number(value) => {
                                f(value, StatisticalNumberOrigin::Argument);
                            }
                            ArrayNode::String(_) if count_array_text => {
                                f(0.0, StatisticalNumberOrigin::CoercedCollection);
                            }
                            ArrayNode::Error(error) => {
                                defer_collection_error(CalcResult::new_error(
                                    error,
                                    cell,
                                    "Error in array".into(),
                                ))?;
                                break;
                            }
                            _ => {}
                        }
                    }
                }
                error @ CalcResult::Error { .. } => return Err(error),
                CalcResult::Lambda(_) if count_array_text => {
                    return Err(CalcResult::new_error(
                        Error::NIMPL,
                        cell,
                        "Lambda argument is not supported".into(),
                    ));
                }
                _ => {}
            }
        }

        // Errors in scalar arguments take precedence over errors in a range or array.
        collection_error.map_or(Ok(()), Err)
    }

    pub(crate) fn fn_average(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.statistical_average(args, cell, StatisticalArgumentMode::NumericCollections)
    }

    pub(crate) fn fn_averagea(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.statistical_average(args, cell, StatisticalArgumentMode::AverageA)
    }

    fn statistical_average(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        mode: StatisticalArgumentMode,
    ) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }
        let mut count = 0.0;
        let mut sum = 0.0;
        let mut last_addends = (0.0, 0.0);
        if let Err(error) =
            self.for_each_statistical_argument_with_origin(args, cell, mode, |value, origin| {
                // AVERAGEA includes coerced collection elements in the total,
                // but they do not replace the final addends used for cancellation.
                if matches!(origin, StatisticalNumberOrigin::Argument) {
                    last_addends = (sum, value);
                }
                count += 1.0;
                sum += value;
            })
        {
            return error;
        }
        if count == 0.0 {
            return CalcResult::new_error(Error::DIV, cell, "Division by Zero".into());
        }
        let sum = crate::arithmetic::correct_cancellation(last_addends.0, last_addends.1, sum);
        CalcResult::from_number(sum / count, cell)
    }

    pub(crate) fn fn_count(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }
        let mut result = 0.0;
        for arg in args {
            let value = match self
                .evaluate_node_with_reference(arg, cell)
                .into_reference_areas()
            {
                Ok(areas) => {
                    if let Err(error) = self.visit_reference_values(areas, cell, |value| {
                        if matches!(value, CalcResult::Number(_)) {
                            result += 1.0;
                        }
                        Ok(())
                    }) {
                        return error;
                    }
                    continue;
                }
                Err(value) => value,
            };
            match value {
                CalcResult::Number(_)
                | CalcResult::Boolean(_)
                | CalcResult::EmptyCell
                | CalcResult::EmptyArg => {
                    result += 1.0;
                }
                value @ CalcResult::String(_) => {
                    if self.cast_to_localized_argument_number(&value, cell).is_ok() {
                        result += 1.0;
                    }
                }
                // In an array only numbers count, as in a range.
                CalcResult::Array(array) => {
                    result += array
                        .iter()
                        .flatten()
                        .filter(|node| {
                            matches!(node, crate::expressions::parser::ArrayNode::Number(_))
                        })
                        .count() as f64;
                }
                _ => {
                    // Ignore everything else
                }
            };
        }
        CalcResult::Number(result)
    }

    pub(crate) fn fn_counta(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }
        let mut result = 0.0;
        for arg in args {
            let value = match self
                .evaluate_node_with_reference(arg, cell)
                .into_reference_areas()
            {
                Ok(areas) => {
                    if let Err(error) = self.visit_reference_values(areas, cell, |value| {
                        if !matches!(value, CalcResult::EmptyCell | CalcResult::EmptyArg) {
                            result += 1.0;
                        }
                        Ok(())
                    }) {
                        return error;
                    }
                    continue;
                }
                Err(value) => value,
            };
            match value {
                CalcResult::Array(a) => {
                    for row in a {
                        for node in row {
                            if !matches!(node, crate::expressions::parser::ArrayNode::Empty) {
                                result += 1.0;
                            }
                        }
                    }
                }
                _ => {
                    result += 1.0;
                }
            };
        }
        CalcResult::Number(result)
    }

    pub(crate) fn fn_countblank(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let (left, right) = match self.evaluate_node_with_reference(&args[0], cell) {
            CalcResult::Range { left, right } if left.sheet == right.sheet => (left, right),
            error @ CalcResult::Error { .. } => return error,
            _ => return CalcResult::new_error(Error::VALUE, cell, "Expected a reference".into()),
        };

        // Past the used cells a whole row or column is blank.
        let (mut last_row, mut last_column) = (right.row, right.column);
        if last_row == LAST_ROW || last_column == LAST_COLUMN {
            if let Ok(sheet) = self.workbook.worksheet(left.sheet) {
                let used = sheet.dimension();
                last_row = last_row.min(used.max_row).max(left.row - 1);
                last_column = last_column.min(used.max_column).max(left.column - 1);
            }
        }
        let area = |last_row: i32, last_column: i32| {
            i64::from(last_row - left.row + 1) * i64::from(last_column - left.column + 1)
        };
        let mut result = (area(right.row, right.column) - area(last_row, last_column)) as f64;
        for row in left.row..=last_row {
            for column in left.column..=last_column {
                match self.evaluate_cell(CellReferenceIndex {
                    sheet: left.sheet,
                    row,
                    column,
                }) {
                    CalcResult::EmptyCell | CalcResult::EmptyArg => result += 1.0,
                    CalcResult::String(s) if s.is_empty() => result += 1.0,
                    _ => {}
                }
            }
        }
        CalcResult::Number(result)
    }

    pub(crate) fn fn_avedev(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }
        let mut values = Vec::new();
        if let Err(error) = self.for_each_statistical_argument_value(
            args,
            cell,
            StatisticalArgumentMode::NumericCollections,
            |value| values.push(value),
        ) {
            return error;
        }
        if values.is_empty() {
            return CalcResult::new_error(Error::NUM, cell, "No numeric values for AVEDEV".into());
        }

        let count = values.len() as f64;
        let mean = values.iter().sum::<f64>() / count;
        let total_deviation = values.iter().map(|value| (value - mean).abs()).sum::<f64>();
        CalcResult::Number(total_deviation / count)
    }

    pub(crate) fn fn_median(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        let mut values: Vec<f64> = Vec::new();
        if let Err(e) = self.for_each_statistical_argument_value(
            args,
            cell,
            StatisticalArgumentMode::NumericCollections,
            |value| values.push(value),
        ) {
            return e;
        }

        if values.is_empty() {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "No numeric values for MEDIAN".to_string(),
            };
        }

        values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));

        let n = values.len();
        let median = if n % 2 == 1 {
            // odd
            values[n / 2]
        } else {
            // even: average of the two middle values
            let a = values[(n / 2) - 1];
            let b = values[n / 2];
            let half_gap = (b - a) * 0.5;
            // Excel flushes the half-gap before adding it to the lower value.
            if half_gap.is_subnormal() {
                a
            } else {
                a + half_gap
            }
        };

        if !median.is_finite() {
            return CalcResult::new_error(Error::NUM, cell, "MEDIAN result is out of range".into());
        }
        CalcResult::Number(median)
    }

    pub(super) fn numeric_statistical_values(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> Result<Vec<f64>, CalcResult> {
        let mut values = Vec::new();
        self.for_each_statistical_argument_value(
            args,
            cell,
            StatisticalArgumentMode::NumericCollections,
            |value| values.push(value),
        )?;
        Ok(values)
    }

    pub(crate) fn fn_harmean(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        let values = match self.numeric_statistical_values(args, cell) {
            Ok(values) => values,
            Err(error) => return error,
        };

        if values.is_empty() {
            return CalcResult::Error {
                error: Error::NA,
                origin: cell,
                message: "HARMEAN requires at least one numeric value".to_string(),
            };
        }

        if values
            .iter()
            .any(|&v| !v.is_finite() || v <= 0.0 || crate::arithmetic::is_zero_for_sign(v))
        {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "HARMEAN requires strictly positive values".to_string(),
            );
        }

        // Excel flushes subnormal terms and denominators in the reciprocal
        // average. A subnormal input reaches the first division as zero.
        if values.iter().any(|&v| v < f64::MIN_POSITIVE) {
            return CalcResult::new_error(Error::DIV, cell, "Division by Zero".to_string());
        }
        let average = values
            .iter()
            .map(|v| v.recip())
            .filter(|&reciprocal| reciprocal >= f64::MIN_POSITIVE)
            .sum::<f64>()
            / values.len() as f64;

        if !average.is_finite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "HARMEAN reciprocal sum overflowed".to_string(),
            );
        }
        if average < f64::MIN_POSITIVE {
            return CalcResult::new_error(Error::DIV, cell, "Division by Zero".to_string());
        }

        CalcResult::Number(average.recip())
    }

    pub(crate) fn fn_mina(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }
        let mut mina: Option<f64> = None;
        if let Err(e) = self.for_each_statistical_argument_value(
            args,
            cell,
            StatisticalArgumentMode::ExtremaA,
            |f| {
                if let Some(m) = mina {
                    mina = Some(m.min(f));
                } else {
                    mina = Some(f);
                }
            },
        ) {
            return e;
        }
        CalcResult::Number(mina.unwrap_or(0.0))
    }

    pub(crate) fn fn_maxa(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }
        let mut maxa: Option<f64> = None;
        if let Err(e) = self.for_each_statistical_argument_value(
            args,
            cell,
            StatisticalArgumentMode::ExtremaA,
            |f| {
                if let Some(m) = maxa {
                    maxa = Some(m.max(f));
                } else {
                    maxa = Some(f);
                }
            },
        ) {
            return e;
        }
        CalcResult::Number(maxa.unwrap_or(0.0))
    }

    pub(crate) fn fn_skew(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        // Sample skewness (Excel SKEW)
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        let values = match self.numeric_statistical_values(args, cell) {
            Ok(values) => values,
            Err(error) => return error,
        };

        let n = values.len();
        if n < 3 {
            return CalcResult::Error {
                error: Error::DIV,
                origin: cell,
                message: "SKEW requires at least 3 data points".to_string(),
            };
        }

        let n_f = n as f64;
        let mean = values.iter().sum::<f64>() / n_f;

        let s = match standard_deviation_for_moments(&values, mean, n_f - 1.0) {
            Ok(deviation) => deviation,
            Err(error) => return CalcResult::new_error(error, cell, "Invalid variance".into()),
        };

        let mut sum_cubed = 0.0;
        for &x in &values {
            let z = (x - mean) / s;
            sum_cubed += z * z * z;
        }

        let skew = (n_f / ((n_f - 1.0) * (n_f - 2.0))) * sum_cubed;
        CalcResult::Number(skew)
    }

    pub(crate) fn fn_skew_p(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        // Population skewness (Excel SKEW.P)
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        let values = match self.numeric_statistical_values(args, cell) {
            Ok(values) => values,
            Err(error) => return error,
        };

        let n = values.len();
        if n < 3 {
            return CalcResult::Error {
                error: Error::DIV,
                origin: cell,
                message: "SKEW.P requires at least 3 data points".to_string(),
            };
        }

        let n_f = n as f64;
        let mean = values.iter().sum::<f64>() / n_f;

        let sigma = match standard_deviation_for_moments(&values, mean, n_f) {
            Ok(deviation) => deviation,
            Err(error) => return CalcResult::new_error(error, cell, "Invalid variance".into()),
        };

        let mut sum_cubed = 0.0;
        for &x in &values {
            let z = (x - mean) / sigma;
            sum_cubed += z * z * z;
        }

        let skew_p = sum_cubed / n_f;
        CalcResult::Number(skew_p)
    }

    pub(crate) fn fn_kurt(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        let values = match self.numeric_statistical_values(args, cell) {
            Ok(values) => values,
            Err(error) => return error,
        };

        let n = values.len();
        if n < 4 {
            return CalcResult::Error {
                error: Error::DIV,
                origin: cell,
                message: "KURT requires at least 4 data points".to_string(),
            };
        }

        let n_f = n as f64;
        let mean = values.iter().sum::<f64>() / n_f;

        let s = match standard_deviation_for_moments(&values, mean, n_f - 1.0) {
            Ok(deviation) => deviation,
            Err(error) => return CalcResult::new_error(error, cell, "Invalid variance".into()),
        };

        let mut sum_fourth = 0.0;
        for &x in &values {
            let z = (x - mean) / s;
            sum_fourth += z * z * z * z;
        }

        let term1 = (n_f * (n_f + 1.0)) / ((n_f - 1.0) * (n_f - 2.0) * (n_f - 3.0)) * sum_fourth;
        let term2 = 3.0 * (n_f - 1.0) * (n_f - 1.0) / ((n_f - 2.0) * (n_f - 3.0));

        let kurt = term1 - term2;
        CalcResult::Number(kurt)
    }

    pub(crate) fn fn_large(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.order_statistic(args, cell, true)
    }

    pub(crate) fn fn_small(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.order_statistic(args, cell, false)
    }

    fn order_statistic(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        largest: bool,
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
        let data = self.collect_sorted_values(source, cell);
        if let Err(
            error @ CalcResult::Error {
                error: Error::CIRC, ..
            },
        ) = &data
        {
            return error.clone();
        }
        self.map_scalar_values(&args[1], cell, |model, value| {
            let rank = match model.cast_to_localized_argument_number(&value, cell) {
                Ok(number) => number,
                Err(error) => return error,
            };
            let values = match &data {
                Ok(values) => values,
                Err(error) => return error.clone(),
            };
            if !(1.0..=values.len() as f64).contains(&rank) {
                return CalcResult::new_error(Error::NUM, cell, "Rank outside data bounds".into());
            }
            let index = if largest {
                values.len() - rank.ceil() as usize
            } else {
                rank.floor() as usize - 1
            };
            CalcResult::Number(values[index])
        })
    }
}
