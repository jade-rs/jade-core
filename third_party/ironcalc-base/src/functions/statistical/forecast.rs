use statrs::distribution::{ContinuousCDF, Normal};

use super::ets;
use crate::expressions::types::CellReferenceIndex;
use crate::functions::lookup_and_reference::array_node_to_calc_result;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

fn ets_datum(value: CalcResult) -> Result<ets::Datum, CalcResult> {
    match value {
        CalcResult::Number(value) => Ok(ets::Datum::Number(value)),
        CalcResult::EmptyCell | CalcResult::EmptyArg => Ok(ets::Datum::Empty),
        error @ CalcResult::Error { .. } => Err(error),
        _ => Ok(ets::Datum::NonNumeric),
    }
}

impl<'a> Model<'a> {
    // FORECAST(x, known_y's, known_x's) / FORECAST.LINEAR(x, known_y's, known_x's)
    // Returns the predicted y value for a given x using simple linear regression.
    fn fn_forecast_linear_impl(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let mut moments = None;
        self.map_scalar_values(&args[0], cell, |model, value| {
            let x = match model.cast_to_formatted_argument_number(&value, cell) {
                Ok(x) => x,
                Err(error) => return error,
            };
            let moments = moments.get_or_insert_with(|| model.paired_moments(&args[1..], cell));
            match moments {
                Ok(moments) => match moments.forecast(x, cell) {
                    Ok(value) => CalcResult::from_number(value, cell),
                    Err(error) => error,
                },
                Err(error) => error.clone(),
            }
        })
    }

    pub(crate) fn fn_forecast(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.fn_forecast_linear_impl(args, cell)
    }

    pub(crate) fn fn_forecast_linear(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.fn_forecast_linear_impl(args, cell)
    }

    /// Preserve the difference between blank and nonnumeric cells for COUNTA.
    fn ets_vector(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<Vec<ets::Datum>, CalcResult> {
        match self.evaluate_node_with_reference(node, cell) {
            CalcResult::Range { left, right } => {
                if left.sheet != right.sheet {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Ranges are in different sheets".to_string(),
                    ));
                }
                let mut values = Vec::new();
                for row in left.row..=right.row {
                    for column in left.column..=right.column {
                        values.push(ets_datum(self.evaluate_cell(CellReferenceIndex {
                            sheet: left.sheet,
                            row,
                            column,
                        }))?);
                    }
                }
                Ok(values)
            }
            CalcResult::Array(array) => array
                .iter()
                .flatten()
                .map(|value| ets_datum(array_node_to_calc_result(value, cell)))
                .collect(),
            CalcResult::Number(value) => Ok(vec![ets::Datum::Number(value)]),
            error @ CalcResult::Error { .. } => Err(error),
            _ => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected numbers".to_string(),
            )),
        }
    }

    fn ets_number(&mut self, node: &Node, cell: CellReferenceIndex) -> Result<f64, CalcResult> {
        let value = self.evaluate_node_in_context(node, cell);
        self.cast_to_localized_argument_number(&value, cell)
    }

    /// The optional number at `index`, `default` when left out.
    fn ets_option(
        &mut self,
        args: &[Node],
        index: usize,
        default: f64,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match args.get(index) {
            None | Some(Node::EmptyArgKind) => Ok(default),
            Some(node) => self.ets_number(node, cell),
        }
    }

    /// The series and its smoothing from `values`, `timeline` and the
    /// seasonality, data completion and aggregation arguments at `options`.
    fn ets_smoothed(
        &mut self,
        args: &[Node],
        (values, timeline): (usize, usize),
        options: Option<usize>,
        completion_at: usize,
        cell: CellReferenceIndex,
    ) -> Result<(ets::Series, ets::Smoothed), CalcResult> {
        let number_error =
            |message: &str| CalcResult::new_error(Error::NUM, cell, message.to_string());
        let values = self.ets_vector(&args[values], cell)?;
        let timeline = self.ets_vector(&args[timeline], cell)?;
        let seasonality = match options {
            Some(index) => self.ets_option(args, index, 1.0, cell)?,
            None => 1.0,
        };
        let completion = self.ets_option(args, completion_at, 1.0, cell)?;
        let aggregation = self.ets_option(args, completion_at + 1, 1.0, cell)?;
        if !(0.0..=8784.0).contains(&seasonality) || seasonality.fract() != 0.0 {
            return Err(number_error(
                "Seasonality must be an integer between 0 and 8784",
            ));
        }
        if completion != 0.0 && completion != 1.0 {
            return Err(number_error("Data completion must be 0 or 1"));
        }
        let Some(aggregation) = ets::Aggregation::from_code(aggregation) else {
            return Err(number_error(
                "Aggregation must be an integer between 1 and 7",
            ));
        };
        let series = match ets::Series::new(&values, &timeline, completion == 1.0, aggregation) {
            Ok(series) => series,
            Err(ets::EtsError::Size) => {
                return Err(CalcResult::new_error(
                    Error::NA,
                    cell,
                    "Values and timeline must be the same size".to_string(),
                ))
            }
            Err(ets::EtsError::InsufficientObservations) => {
                return Err(CalcResult::new_error(
                    Error::DIV,
                    cell,
                    "At least two observations are needed".to_string(),
                ))
            }
            Err(ets::EtsError::Number) => {
                return Err(number_error("The timeline needs a constant step"))
            }
        };
        let season = if seasonality == 1.0 {
            ets::detect_seasonality(&series.values)
        } else {
            seasonality as usize
        };
        let smoothed = ets::smooth(&series.values, season);
        Ok((series, smoothed))
    }

    /// Where `target` falls on the series; before its start is `#NUM!`.
    fn ets_target(
        &mut self,
        node: &Node,
        series: &ets::Series,
        cell: CellReferenceIndex,
    ) -> Result<(f64, f64), CalcResult> {
        let target = self.ets_number(node, cell)?;
        match series.position(target) {
            Some(position) if series.accepts_target_position(position) => Ok((target, position)),
            _ => Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "The target date is before the timeline".to_string(),
            )),
        }
    }

    // FORECAST.ETS(target_date, values, timeline, [seasonality], [data_completion], [aggregation])
    pub(crate) fn fn_forecast_ets(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if !(3..=6).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let (series, smoothed) = match self.ets_smoothed(args, (1, 2), Some(3), 4, cell) {
            Ok(result) => result,
            Err(error) => return error,
        };
        match self.ets_target(&args[0], &series, cell) {
            Ok((_, position)) => CalcResult::Number(smoothed.forecast(position)),
            Err(error) => error,
        }
    }

    // FORECAST.ETS.CONFINT(target_date, values, timeline, [confidence_level], [seasonality],
    //                      [data_completion], [aggregation])
    pub(crate) fn fn_forecast_ets_confint(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if !(3..=7).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let confidence = match args.get(3) {
            None | Some(Node::EmptyArgKind) => 0.95,
            Some(argument) => match self.ets_number(argument, cell) {
                Ok(confidence) => confidence,
                Err(error) => return error,
            },
        };
        if !(0.0..1.0).contains(&confidence) {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "The confidence level must be at least 0 and less than 1".to_string(),
            );
        }
        let (series, smoothed) = match self.ets_smoothed(args, (1, 2), Some(4), 5, cell) {
            Ok(result) => result,
            Err(error) => return error,
        };
        let position = match self.ets_target(&args[0], &series, cell) {
            Ok((target, position)) if series.accepts_confidence_target(target) => position,
            Ok(_) => {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "The confidence interval is unavailable at the target date".to_string(),
                );
            }
            Err(error) => return error,
        };
        let z = match Normal::new(0.0, 1.0) {
            Ok(normal) => normal.inverse_cdf((1.0 + confidence) / 2.0),
            Err(_) => return CalcResult::new_error(Error::NUM, cell, "Normal".to_string()),
        };
        CalcResult::Number(smoothed.interval(position, z))
    }

    // FORECAST.ETS.SEASONALITY(values, timeline, [data_completion], [aggregation])
    pub(crate) fn fn_forecast_ets_seasonality(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if !(2..=4).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        match self.ets_smoothed(args, (0, 1), None, 2, cell) {
            Ok((_, smoothed)) => CalcResult::Number(smoothed.season as f64),
            Err(error) => error,
        }
    }

    // FORECAST.ETS.STAT(values, timeline, statistic_type, [seasonality], [data_completion],
    //                   [aggregation])
    pub(crate) fn fn_forecast_ets_stat(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if !(3..=6).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let statistic = match self.ets_number(&args[2], cell) {
            Ok(statistic) => statistic,
            Err(error) => return error,
        };
        if !(1.0..=8.0).contains(&statistic) || statistic.fract() != 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "The statistic type must be an integer between 1 and 8".to_string(),
            );
        }
        let (series, smoothed) = match self.ets_smoothed(args, (0, 1), Some(3), 4, cell) {
            Ok(result) => result,
            Err(error) => return error,
        };
        CalcResult::Number(match statistic as i32 {
            1 => smoothed.alpha,
            2 => smoothed.beta,
            3 => smoothed.gamma,
            4 => smoothed.mase(),
            5 => smoothed.smape(),
            6 => smoothed.mae(),
            7 => smoothed.rmse(),
            _ => series.step_size,
        })
    }
}
