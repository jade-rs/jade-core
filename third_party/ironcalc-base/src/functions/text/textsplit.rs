use crate::{
    calc_result::CalcResult,
    cast::{array_node_to_string, calc_result_to_array_node},
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    functions::check_array_size,
    model::Model,
};

use super::{case_mapping::excel_lowercase, util::DelimiterText};

impl<'a> Model<'a> {
    /// TEXTSPLIT(text, col_delimiter, [row_delimiter], [ignore_empty], [match_mode], [pad_with])
    pub(crate) fn fn_textsplit(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=6).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let text = match self.get_string(&args[0], cell) {
            Ok(text) => text,
            Err(error) => return error,
        };
        let columns = match self.extract_delimiters(Some(&args[1]), cell) {
            Ok(delimiters) => delimiters,
            Err(error) => return error,
        };
        let rows = match self.extract_delimiters(args.get(2), cell) {
            Ok(delimiters) => delimiters,
            Err(error) => return error,
        };
        if columns.is_empty() && rows.is_empty() {
            return invalid_delimiter(cell);
        }
        let ignore_empty = match args.get(3).map(|arg| self.get_boolean(arg, cell)) {
            Some(Ok(value)) => value,
            Some(Err(error)) => return error,
            None => false,
        };
        let ignore_case = if let Some(arg) = args.get(4) {
            match self.get_number(arg, cell).map(f64::trunc) {
                Ok(0.0) => false,
                Ok(1.0) => true,
                Ok(_) => {
                    return CalcResult::new_error(Error::VALUE, cell, "Invalid match mode".into())
                }
                Err(error) => return error,
            }
        } else {
            false
        };
        let pad = match args
            .get(5)
            .map(|arg| self.evaluate_node_in_context(arg, cell))
        {
            Some(
                value @ (CalcResult::String(_)
                | CalcResult::Number(_)
                | CalcResult::Boolean(_)
                | CalcResult::EmptyCell
                | CalcResult::Error { .. }),
            ) => calc_result_to_array_node(value),
            _ => ArrayNode::Error(Error::NA),
        };

        let text = DelimiterText::new(&text, ignore_case);
        let mut split = split_text(&text, columns, rows, ignore_empty, ignore_case);
        let Some(width) = split.iter().map(Vec::len).max() else {
            let error = if text.comparable().is_empty() {
                Error::VALUE
            } else {
                Error::CALC
            };
            return CalcResult::new_error(error, cell, "TEXTSPLIT produced no output".into());
        };
        if let Some((error, message)) = check_array_size(split.len(), width) {
            return CalcResult::new_error(error, cell, message);
        }
        for row in &mut split {
            row.resize(width, pad.clone());
        }
        CalcResult::Array(split)
    }

    fn extract_delimiters(
        &mut self,
        node: Option<&Node>,
        cell: CellReferenceIndex,
    ) -> Result<Vec<String>, CalcResult> {
        let Some(node) = node else {
            return Ok(Vec::new());
        };
        let values = match self.evaluate_node_in_context(node, cell) {
            CalcResult::EmptyArg => return Ok(Vec::new()),
            CalcResult::Array(values) => values,
            CalcResult::Range { left, right } => {
                let rows = (i64::from(right.row) - i64::from(left.row) + 1).max(0) as usize;
                let cols = (i64::from(right.column) - i64::from(left.column) + 1).max(0) as usize;
                if let Some((error, message)) = check_array_size(rows, cols) {
                    return Err(CalcResult::new_error(error, cell, message));
                }
                self.evaluate_range(left, right)
            }
            scalar => {
                let delimiter = self.cast_to_string(scalar, cell)?;
                return if delimiter.is_empty() {
                    Err(invalid_delimiter(cell))
                } else {
                    Ok(vec![delimiter])
                };
            }
        };
        values
            .iter()
            .flatten()
            .map(|value| match array_node_to_string(value) {
                Ok(delimiter) if !delimiter.is_empty() => Ok(delimiter),
                _ => Err(invalid_delimiter(cell)),
            })
            .collect()
    }
}

fn invalid_delimiter(cell: CellReferenceIndex) -> CalcResult {
    CalcResult::new_error(
        Error::VALUE,
        cell,
        "TEXTSPLIT requires a nonempty delimiter".into(),
    )
}

fn split_text(
    text: &DelimiterText<'_>,
    mut columns: Vec<String>,
    mut rows: Vec<String>,
    ignore_empty: bool,
    ignore_case: bool,
) -> Vec<Vec<ArrayNode>> {
    let comparable = text.comparable();
    if comparable.is_empty() {
        return Vec::new();
    }
    if ignore_case {
        for delimiter in columns.iter_mut().chain(&mut rows) {
            *delimiter = excel_lowercase(delimiter);
        }
    }
    let mut output = Vec::new();
    let mut row = Vec::new();
    let mut start = 0;
    for (at, _) in comparable.char_indices() {
        if at < start {
            continue;
        }
        let tail = &comparable[at..];
        // When both axes match here, Excel uses the column delimiter.
        let delimiter = longest_delimiter(tail, &columns)
            .map(|len| (len, false))
            .or_else(|| longest_delimiter(tail, &rows).map(|len| (len, true)));
        let Some((len, new_row)) = delimiter else {
            continue;
        };
        push_field(&mut row, text.source_slice(start..at), ignore_empty);
        if new_row && !row.is_empty() {
            output.push(std::mem::take(&mut row));
        }
        start = at + len;
    }
    push_field(
        &mut row,
        text.source_slice(start..comparable.len()),
        ignore_empty,
    );
    if !row.is_empty() {
        output.push(row);
    }
    output
}

fn longest_delimiter(text: &str, delimiters: &[String]) -> Option<usize> {
    delimiters
        .iter()
        .filter(|delimiter| text.starts_with(delimiter.as_str()))
        .map(String::len)
        .max()
}

fn push_field(row: &mut Vec<ArrayNode>, field: &str, ignore_empty: bool) {
    if !ignore_empty || !field.is_empty() {
        row.push(ArrayNode::String(field.to_owned()));
    }
}
