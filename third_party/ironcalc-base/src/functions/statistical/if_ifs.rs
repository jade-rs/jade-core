use crate::constants::{LAST_COLUMN, LAST_ROW};
use crate::expressions::types::CellReferenceIndex;
use crate::functions::util::build_criteria;
use crate::{
    calc_result::{CalcResult, Range},
    expressions::parser::Node,
    expressions::token::Error,
    model::Model,
};

#[derive(Clone, Copy)]
enum Reduction {
    Count,
    Sum,
    Average,
    Min,
    Max,
}

fn dimensions(range: &Range) -> (i32, i32) {
    (
        range.right.row - range.left.row + 1,
        range.right.column - range.left.column + 1,
    )
}

fn cell_at(range: &Range, row: i32, column: i32) -> CellReferenceIndex {
    CellReferenceIndex {
        sheet: range.left.sheet,
        row: range.left.row + row,
        column: range.left.column + column,
    }
}

impl Model<'_> {
    pub(crate) fn fn_countif(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.fn_countifs(args, cell)
    }

    pub(crate) fn fn_sumif(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.anchored_if(args, cell, Reduction::Sum)
    }

    pub(crate) fn fn_averageif(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.anchored_if(args, cell, Reduction::Average)
    }

    pub(crate) fn fn_countifs(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.congruent_ifs(args, cell, Reduction::Count)
    }

    pub(crate) fn fn_sumifs(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.congruent_ifs(args, cell, Reduction::Sum)
    }

    pub(crate) fn fn_averageifs(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.congruent_ifs(args, cell, Reduction::Average)
    }

    pub(crate) fn fn_minifs(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.congruent_ifs(args, cell, Reduction::Min)
    }

    pub(crate) fn fn_maxifs(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.congruent_ifs(args, cell, Reduction::Max)
    }

    fn anchored_if(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        reduction: Reduction,
    ) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let criteria_range = match self.node_to_range(&args[0], cell) {
            Ok(range) => range,
            Err(error) => return error,
        };
        let value_range = if let Some(value) = args.get(2) {
            let mut range = match self.node_to_range(value, cell) {
                Ok(range) => range,
                Err(error) => return error,
            };
            let (rows, columns) = dimensions(&criteria_range);
            // SUMIF and AVERAGEIF take only the top-left cell of the
            // optional value range and extend it by the criteria dimensions.
            range.right.row = (range.left.row + rows - 1).min(LAST_ROW);
            range.right.column = (range.left.column + columns - 1).min(LAST_COLUMN);
            self.trace_range_result(
                cell,
                &CalcResult::Range {
                    left: range.left,
                    right: range.right,
                },
            );
            range
        } else {
            criteria_range.clone()
        };
        self.criteria_results(
            std::slice::from_ref(&args[1]),
            &[criteria_range],
            Some(&value_range),
            cell,
            reduction,
        )
    }

    fn congruent_ifs(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        reduction: Reduction,
    ) -> CalcResult {
        let (value_arg, pairs) = if matches!(reduction, Reduction::Count) {
            (None, args)
        } else if let Some((value, pairs)) = args.split_first() {
            (Some(value), pairs)
        } else {
            return CalcResult::new_args_number_error(cell);
        };
        if pairs.is_empty() || !pairs.len().is_multiple_of(2) {
            return CalcResult::new_args_number_error(cell);
        }

        let value_range = match value_arg
            .map(|value| self.node_to_range(value, cell))
            .transpose()
        {
            Ok(range) => range,
            Err(error) => return error,
        };
        let mut criteria_ranges = Vec::with_capacity(pairs.len() / 2);
        let mut criteria = Vec::with_capacity(pairs.len() / 2);
        for pair in pairs.chunks_exact(2) {
            match self.node_to_range(&pair[0], cell) {
                Ok(range) => criteria_ranges.push(range),
                Err(error) => return error,
            }
            criteria.push(pair[1].clone());
        }
        let shape = dimensions(value_range.as_ref().unwrap_or(&criteria_ranges[0]));
        if criteria_ranges
            .iter()
            .any(|range| dimensions(range) != shape)
        {
            let error =
                CalcResult::new_error(Error::VALUE, cell, "Ranges must have the same size".into());
            return self.map_scalar_arguments(&criteria, cell, |_, _| error.clone());
        }
        self.criteria_results(
            &criteria,
            &criteria_ranges,
            value_range.as_ref(),
            cell,
            reduction,
        )
    }

    fn node_to_range(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<Range, CalcResult> {
        match self.evaluate_node_with_reference(node, cell) {
            CalcResult::Range {
                mut left,
                mut right,
            } if left.sheet == right.sheet => {
                if left.row > right.row {
                    std::mem::swap(&mut left.row, &mut right.row);
                }
                if left.column > right.column {
                    std::mem::swap(&mut left.column, &mut right.column);
                }
                Ok(Range { left, right })
            }
            error @ CalcResult::Error { .. } => Err(error),
            _ => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected a single-sheet range".into(),
            )),
        }
    }

    fn criteria_results(
        &mut self,
        criteria: &[Node],
        criteria_ranges: &[Range],
        value_range: Option<&Range>,
        cell: CellReferenceIndex,
        reduction: Reduction,
    ) -> CalcResult {
        let relevant = value_range.map_or(criteria_ranges, std::slice::from_ref);
        let (rows, columns) = dimensions(&relevant[0]);
        let open_rows = relevant.iter().any(|range| range.right.row == LAST_ROW);
        let open_columns = relevant
            .iter()
            .any(|range| range.right.column == LAST_COLUMN);
        let (mut scan_rows, mut scan_columns) = (rows, columns);
        if open_rows || open_columns {
            // Aggregate values outside their used bounds are empty. For
            // COUNTIFS the offset must be translated for every criteria range.
            let (mut used_rows, mut used_columns) = (0, 0);
            for range in relevant {
                let dimension = match self.workbook.worksheet(range.left.sheet) {
                    Ok(sheet) => sheet.dimension(),
                    Err(_) => {
                        return CalcResult::new_error(Error::REF, cell, "Invalid worksheet".into())
                    }
                };
                used_rows = used_rows.max(dimension.max_row - range.left.row + 1);
                used_columns = used_columns.max(dimension.max_column - range.left.column + 1);
            }
            if open_rows {
                scan_rows = rows.min(used_rows);
            }
            if open_columns {
                scan_columns = columns.min(used_columns);
            }
        }
        let omitted =
            i64::from(rows) * i64::from(columns) - i64::from(scan_rows) * i64::from(scan_columns);
        self.map_scalar_arguments(criteria, cell, |model, values| {
            let predicates: Vec<_> = values
                .iter()
                .map(|value| build_criteria(value, model.locale))
                .collect();
            let mut count = 0_i64;
            if value_range.is_none()
                && omitted > 0
                && predicates.iter().all(|test| test(&CalcResult::EmptyCell))
            {
                count = omitted;
            }
            let mut sum = 0.0;
            let mut extreme: Option<f64> = None;
            for row in 0..scan_rows {
                for column in 0..scan_columns {
                    if !criteria_ranges
                        .iter()
                        .zip(&predicates)
                        .all(|(range, test)| {
                            test(&model.evaluate_cell(cell_at(range, row, column)))
                        })
                    {
                        continue;
                    }
                    let Some(values) = value_range else {
                        count += 1;
                        continue;
                    };
                    match model.evaluate_cell(cell_at(values, row, column)) {
                        CalcResult::Number(value) => match reduction {
                            Reduction::Sum | Reduction::Average => {
                                sum += value;
                                count += 1;
                            }
                            Reduction::Min => {
                                extreme = Some(extreme.map_or(value, |old| old.min(value)))
                            }
                            Reduction::Max => {
                                extreme = Some(extreme.map_or(value, |old| old.max(value)))
                            }
                            Reduction::Count => {
                                unreachable!("COUNTIFS does not have a value range")
                            }
                        },
                        error @ CalcResult::Error { .. } => return error,
                        _ => {}
                    }
                }
            }
            match reduction {
                Reduction::Count => CalcResult::Number(count as f64),
                Reduction::Sum => CalcResult::from_number(sum, cell),
                Reduction::Average if count == 0 => {
                    CalcResult::new_error(Error::DIV, cell, "No matching values".into())
                }
                Reduction::Average => CalcResult::from_number(sum / count as f64, cell),
                Reduction::Min | Reduction::Max => CalcResult::Number(extreme.unwrap_or(0.0)),
            }
        })
    }
}
