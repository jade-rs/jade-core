use crate::{
    calc_result::CalcResult,
    constants::EXCEL_PRECISION,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    functions::lookup_and_reference::array_node_to_calc_result,
    model::Model,
    number_format::to_precision,
};

enum ProbabilityInput {
    Number(f64),
    Array(Vec<ArrayNode>),
    Range {
        first: CellReferenceIndex,
        rows: usize,
        columns: usize,
    },
}

impl ProbabilityInput {
    fn new(
        value: CalcResult,
        model: &mut Model<'_>,
        cell: CellReferenceIndex,
    ) -> Result<Self, CalcResult> {
        let value = match value {
            CalcResult::Range { left, right } if left == right => model.evaluate_cell(left),
            value => value,
        };
        match value {
            CalcResult::Number(value) => Ok(Self::Number(value)),
            CalcResult::Array(value) => Ok(Self::Array(value.into_iter().flatten().collect())),
            CalcResult::Range { left, right } if left.sheet == right.sheet => Ok(Self::Range {
                first: left,
                rows: (right.row - left.row + 1).max(0) as usize,
                columns: (right.column - left.column + 1).max(0) as usize,
            }),
            error @ CalcResult::Error { .. } => Err(error),
            _ => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected a numeric scalar or range".to_string(),
            )),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Number(_) => 1,
            Self::Array(values) => values.len(),
            Self::Range { rows, columns, .. } => rows.saturating_mul(*columns),
        }
    }

    fn number_at(
        &self,
        index: usize,
        model: &mut Model<'_>,
        cell: CellReferenceIndex,
    ) -> Result<Option<f64>, CalcResult> {
        let value = match self {
            Self::Number(value) => return Ok(Some(*value)),
            Self::Array(values) => array_node_to_calc_result(&values[index], cell),
            Self::Range { first, columns, .. } => model.evaluate_cell(CellReferenceIndex {
                sheet: first.sheet,
                row: first.row + (index / columns) as i32,
                column: first.column + (index % columns) as i32,
            }),
        };
        match value {
            CalcResult::Number(value) => Ok(Some(value)),
            error @ CalcResult::Error { .. } => Err(error),
            _ => Ok(None),
        }
    }
}

impl<'a> Model<'a> {
    pub(crate) fn fn_prob(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(3..=4).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }

        let calculate = |model: &mut Self| -> Result<f64, CalcResult> {
            let samples = model.evaluate_node_in_context(&args[0], cell);
            let samples = ProbabilityInput::new(samples, model, cell)?;
            let weights = model.evaluate_node_in_context(&args[1], cell);
            let weights = ProbabilityInput::new(weights, model, cell)?;

            let lower = model.get_formatted_argument_number(&args[2], cell)?;
            let upper = match args.get(3) {
                None | Some(Node::EmptyArgKind) => lower,
                Some(arg) => model.get_formatted_argument_number(arg, cell)?,
            };
            if samples.len() != weights.len() {
                return Err(CalcResult::new_error(
                    Error::NA,
                    cell,
                    "PROB ranges must have the same number of cells".to_string(),
                ));
            }

            // Excel reads sample errors before errors inside the weights.
            let samples = (0..samples.len())
                .map(|index| samples.number_at(index, model, cell))
                .collect::<Result<Vec<_>, _>>()?;
            let mut total = 0.0;
            let mut selected = 0.0;
            let mut has_samples = false;
            let mut has_weights = false;
            let mut invalid_sample = false;
            for (index, sample) in samples.into_iter().enumerate() {
                let weight = weights.number_at(index, model, cell)?;
                has_samples |= sample.is_some();
                has_weights |= weight.is_some();
                let weight = weight.unwrap_or(0.0);
                total += weight;
                match sample {
                    Some(value) if value >= lower && value <= upper => selected += weight,
                    None if weight != 0.0 => invalid_sample = true,
                    _ => {}
                }
            }

            if !has_samples || !has_weights {
                return Err(CalcResult::new_error(
                    Error::DIV,
                    cell,
                    "PROB requires numeric data in both ranges".to_string(),
                ));
            }
            if invalid_sample || to_precision(total, EXCEL_PRECISION) != 1.0 {
                return Err(CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "PROB requires numeric samples for nonzero weights and a total weight of one"
                        .to_string(),
                ));
            }

            Ok(selected)
        };

        match calculate(self) {
            Ok(value) => CalcResult::from_number(value, cell),
            Err(error) => error,
        }
    }
}
