use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    model::Model,
};

enum PairedInput {
    Range {
        left: CellReferenceIndex,
        rows: u64,
        columns: u64,
    },
    Array(Vec<ArrayNode>),
    Scalar(f64),
}

impl PairedInput {
    fn len(&self) -> u64 {
        match self {
            Self::Range { rows, columns, .. } => rows * columns,
            Self::Array(values) => values.len() as u64,
            Self::Scalar(_) => 1,
        }
    }

    fn number_at(
        &self,
        index: u64,
        model: &mut Model<'_>,
        cell: CellReferenceIndex,
    ) -> Result<Option<f64>, CalcResult> {
        let value = match self {
            Self::Range { left, columns, .. } => model.evaluate_cell(CellReferenceIndex {
                row: left.row + (index / columns) as i32,
                column: left.column + (index % columns) as i32,
                ..*left
            }),
            Self::Array(values) => {
                return match &values[index as usize] {
                    ArrayNode::Number(value) => Ok(Some(*value)),
                    ArrayNode::Error(error) => Err(CalcResult::new_error(
                        error.clone(),
                        cell,
                        "Error in paired input".into(),
                    )),
                    _ => Ok(None),
                };
            }
            Self::Scalar(value) => return Ok(Some(*value)),
        };
        match value {
            CalcResult::Number(value) => Ok(Some(value)),
            error @ CalcResult::Error { .. } => Err(error),
            _ => Ok(None),
        }
    }
}

pub(super) struct PairedMoments {
    count: usize,
    left_mean: f64,
    right_mean: f64,
    left_squares: f64,
    right_squares: f64,
    products: f64,
}

impl PairedMoments {
    fn covariance(&self, sample: bool, cell: CellReferenceIndex) -> Result<f64, CalcResult> {
        let adjustment = usize::from(sample);
        if self.count <= adjustment {
            return Err(CalcResult::new_error(
                Error::DIV,
                cell,
                "Insufficient numeric pairs".into(),
            ));
        }
        Ok(self.products / (self.count - adjustment) as f64)
    }

    pub(super) fn correlation(&self, cell: CellReferenceIndex) -> Result<f64, CalcResult> {
        // Take the roots separately so a finite correlation does not require
        // squaring the scale of the centered sums.
        let left = self.left_squares;
        let right = self.right_squares;
        self.check_divisors(&[left, right], cell)?;
        Ok(self.products / (left.sqrt() * right.sqrt()))
    }

    pub(super) fn slope(&self, cell: CellReferenceIndex) -> Result<f64, CalcResult> {
        self.check_divisors(&[self.right_squares], cell)?;
        Ok(self.products / self.right_squares)
    }

    pub(super) fn intercept(&self, cell: CellReferenceIndex) -> Result<f64, CalcResult> {
        Ok(self.left_mean - self.slope(cell)? * self.right_mean)
    }

    pub(super) fn forecast(&self, x: f64, cell: CellReferenceIndex) -> Result<f64, CalcResult> {
        let slope = self.slope(cell)?;
        let intercept = self.left_mean - slope * self.right_mean;
        Ok(intercept + slope * x)
    }

    pub(super) fn standard_error(&self, cell: CellReferenceIndex) -> Result<f64, CalcResult> {
        if self.count < 3 {
            return Err(CalcResult::new_error(
                Error::DIV,
                cell,
                "Insufficient numeric pairs".into(),
            ));
        }
        self.check_finite_variances(&[self.left_squares], cell)?;
        self.check_divisors(&[self.right_squares], cell)?;
        let explained_squares = paired_product(self.products, self.products) / self.right_squares;
        let residual_squares = self.left_squares - explained_squares;
        Ok((residual_squares / (self.count - 2) as f64).sqrt())
    }

    fn check_finite_variances(
        &self,
        values: &[f64],
        cell: CellReferenceIndex,
    ) -> Result<(), CalcResult> {
        if values.iter().any(|value| !value.is_finite()) || !self.products.is_finite() {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Paired moments out of range".into(),
            ));
        }
        Ok(())
    }

    fn check_divisors(&self, values: &[f64], cell: CellReferenceIndex) -> Result<(), CalcResult> {
        self.check_finite_variances(values, cell)?;
        if self.count < 2 || values.contains(&0.0) {
            return Err(CalcResult::new_error(
                Error::DIV,
                cell,
                "Zero variance or insufficient pairs".into(),
            ));
        }
        Ok(())
    }
}

fn paired_product(left: f64, right: f64) -> f64 {
    let value = left * right;
    if value.is_subnormal() {
        0.0
    } else {
        value
    }
}

impl<'a> Model<'a> {
    fn paired_input(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<PairedInput, CalcResult> {
        let value = match self.evaluate_node_in_context(node, cell) {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            value => value,
        };
        match value {
            CalcResult::Range { left, right } if left.sheet == right.sheet => {
                Ok(PairedInput::Range {
                    left,
                    rows: (right.row - left.row + 1) as u64,
                    columns: (right.column - left.column + 1) as u64,
                })
            }
            CalcResult::Array(values) => {
                Ok(PairedInput::Array(values.into_iter().flatten().collect()))
            }
            CalcResult::Number(value) => Ok(PairedInput::Scalar(value)),
            error @ CalcResult::Error { .. } => Err(error),
            _ => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected paired data".into(),
            )),
        }
    }

    pub(super) fn paired_moments(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> Result<PairedMoments, CalcResult> {
        if args.len() != 2 {
            return Err(CalcResult::new_args_number_error(cell));
        }
        let left = self.paired_input(&args[0], cell)?;
        let right = self.paired_input(&args[1], cell)?;
        let len = left.len();
        if len != right.len() {
            return Err(CalcResult::new_error(
                Error::NA,
                cell,
                "Paired inputs must contain the same number of positions".into(),
            ));
        }

        let mut pairs = Vec::new();
        let mut left_sum = 0.0;
        let mut right_sum = 0.0;
        for index in 0..len {
            let left = left.number_at(index, self, cell)?;
            let right = right.number_at(index, self, cell)?;
            if let (Some(x), Some(y)) = (left, right) {
                left_sum += x;
                right_sum += y;
                pairs.push((x, y));
            }
        }

        let count = pairs.len();
        let mut moments = PairedMoments {
            count,
            left_mean: left_sum / count as f64,
            right_mean: right_sum / count as f64,
            left_squares: 0.0,
            right_squares: 0.0,
            products: 0.0,
        };
        // Excel centers its second pass on the rounded, unshifted means.
        for (x, y) in pairs {
            let dx = x - moments.left_mean;
            let dy = y - moments.right_mean;
            moments.left_squares += paired_product(dx, dx);
            moments.right_squares += paired_product(dy, dy);
            moments.products += paired_product(dx, dy);
        }
        Ok(moments)
    }

    pub(super) fn calculate_paired(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        finish: impl FnOnce(PairedMoments) -> Result<f64, CalcResult>,
    ) -> CalcResult {
        match self.paired_moments(args, cell).and_then(finish) {
            Ok(value) => CalcResult::from_number(value, cell),
            Err(error) => error,
        }
    }

    pub(crate) fn fn_covariance_p(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.calculate_paired(args, cell, |moments| moments.covariance(false, cell))
    }

    pub(crate) fn fn_covariance_s(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.calculate_paired(args, cell, |moments| moments.covariance(true, cell))
    }
}
