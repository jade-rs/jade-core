use super::array_node_to_calc_result;
use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    model::Model,
};

impl<'a> Model<'a> {
    pub(crate) fn fn_tocol(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.flatten_array(args, cell, true)
    }

    pub(crate) fn fn_torow(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.flatten_array(args, cell, false)
    }

    fn flatten_array(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        into_column: bool,
    ) -> CalcResult {
        if !(1..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let data = match self.evaluate_node_in_context(&args[0], cell) {
            CalcResult::EmptyCell => Ok(vec![vec![ArrayNode::Empty]]),
            value => self.array_from_result(value, cell),
        };

        let mut scalar_options = None;
        let first = self.map_scalar_arguments(&args[1..], cell, |model, values| {
            let data = match &data {
                Ok(data) => data,
                Err(error) => return error.clone(),
            };
            let ignore = match values.first() {
                Some(value) => match model.cast_to_number(value.clone(), cell) {
                    Ok(ignore) => ignore as i64,
                    Err(error) => return error,
                },
                None => 0,
            };
            if !(0..=3).contains(&ignore) {
                return CalcResult::new_error(Error::VALUE, cell, "Invalid ignore option".into());
            }
            let scan_by_col = match values.get(1) {
                Some(value) => match model.cast_to_bool(value.clone(), cell) {
                    Ok(scan) => scan,
                    Err(error) => return error,
                },
                None => false,
            };
            let keep = |node: &&ArrayNode| keep_flattened_value(node, ignore);
            let first = if scan_by_col {
                let columns = data.first().map_or(0, Vec::len);
                (0..columns).find_map(|column| data.iter().map(|row| &row[column]).find(keep))
            } else {
                data.iter().flatten().find(keep)
            };
            let Some(first) = first else {
                return CalcResult::new_error(
                    Error::CALC,
                    cell,
                    "No retained array elements".into(),
                );
            };
            scalar_options = Some((ignore, scan_by_col));
            array_node_to_calc_result(first, cell)
        });
        if matches!(first, CalcResult::Array(_)) {
            return first;
        }
        let (Ok(data), Some((ignore, scan_by_col))) = (data, scalar_options) else {
            return first;
        };

        let flat: Vec<_> = if scan_by_col {
            let columns = data.first().map_or(0, Vec::len);
            (0..columns)
                .flat_map(|column| data.iter().map(move |row| &row[column]))
                .filter(|node| keep_flattened_value(node, ignore))
                .cloned()
                .collect()
        } else {
            data.into_iter()
                .flatten()
                .filter(|node| keep_flattened_value(node, ignore))
                .collect()
        };
        let output = if into_column {
            flat.into_iter().map(|value| vec![value]).collect()
        } else {
            vec![flat]
        };
        CalcResult::Array(output)
    }
}

fn keep_flattened_value(value: &ArrayNode, ignore: i64) -> bool {
    match value {
        ArrayNode::Empty => ignore & 1 == 0,
        ArrayNode::Error(_) => ignore & 2 == 0,
        _ => true,
    }
}
