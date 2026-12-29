use std::ops::Range;

use super::array_node_to_calc_result;
use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    model::Model,
};

impl<'a> Model<'a> {
    pub(crate) fn fn_take(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.slice_array(args, cell, true)
    }

    pub(crate) fn fn_drop(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.slice_array(args, cell, false)
    }

    fn slice_array(&mut self, args: &[Node], cell: CellReferenceIndex, take: bool) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let source = self.evaluate_node_in_context(&args[0], cell);
        let blank_source = matches!(source, CalcResult::EmptyCell);
        let data = self.array_from_result(source, cell);

        // A vector count produces one top-left result per broadcast position.
        let mut scalar_extent = None;
        let first = self.map_scalar_arguments(&args[1..], cell, |model, values| {
            let data = match &data {
                Ok(data) => data,
                Err(error) => return error.clone(),
            };
            let rows = match model.slice_axis(values.first(), data.len(), cell, take) {
                Ok(rows) => rows,
                Err(error) => return error,
            };
            let columns =
                match model.slice_axis(values.get(1), data.first().map_or(0, Vec::len), cell, take)
                {
                    Ok(columns) => columns,
                    Err(error) => return error,
                };
            if rows.is_empty() || columns.is_empty() {
                return CalcResult::new_error(Error::CALC, cell, "Slice has no cells".into());
            }
            if blank_source {
                return CalcResult::new_error(Error::VALUE, cell, "Expected a source array".into());
            }
            let first = array_node_to_calc_result(&data[rows.start][columns.start], cell);
            scalar_extent = Some((rows, columns));
            first
        });
        if matches!(first, CalcResult::Array(_)) {
            return first;
        }
        let (Ok(data), Some((rows, columns))) = (data, scalar_extent) else {
            return first;
        };
        CalcResult::Array(
            data[rows]
                .iter()
                .map(|row| row[columns.clone()].to_vec())
                .collect(),
        )
    }

    fn slice_axis(
        &mut self,
        value: Option<&CalcResult>,
        total: usize,
        cell: CellReferenceIndex,
        take: bool,
    ) -> Result<Range<usize>, CalcResult> {
        let count = match value {
            None | Some(CalcResult::EmptyArg) => return Ok(0..total),
            Some(value) => self.cast_to_number(value.clone(), cell)?,
        };
        if !count.is_finite() {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected a finite slice count".into(),
            ));
        }
        let amount = count.abs().min(total as f64) as usize;
        Ok(match (take, count < 0.0) {
            (true, false) => 0..amount,
            (true, true) => (total - amount)..total,
            (false, false) => amount..total,
            (false, true) => 0..(total - amount),
        })
    }
}
