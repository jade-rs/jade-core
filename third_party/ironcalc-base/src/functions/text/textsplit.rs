use std::cell::OnceCell;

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

        let columns = self.textsplit_argument(args.get(1), cell);
        let rows = self.textsplit_argument(args.get(2), cell);
        let scalar_delimiter_error = [&columns, &rows]
            .into_iter()
            .find(|value| value.is_error())
            .cloned();
        let delimiters = self.extract_delimiters(columns, cell).and_then(|columns| {
            let rows = self.extract_delimiters(rows, cell)?;
            if columns.is_empty() && rows.is_empty() {
                return Err(invalid_delimiter(cell));
            }
            Ok([columns, rows])
        });
        let folded_delimiters = OnceCell::new();
        let pad = match self.textsplit_argument(args.get(5), cell) {
            CalcResult::Array(_) | CalcResult::Range { .. } | CalcResult::Lambda(_) => {
                Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "TEXTSPLIT padding must be a scalar".into(),
                ))
            }
            CalcResult::EmptyArg => Ok(None),
            scalar => Ok(Some(calc_result_to_array_node(scalar))),
        };

        let mut operands = vec![args[0].clone()];
        operands.extend(args.iter().skip(3).take(2).cloned());
        self.map_scalar_arguments_with_references(&operands, cell, true, |model, values, lifted| {
            let result = (|| {
                let text = model.cast_to_string(values[0].clone(), cell)?;
                if let Some(error) = &scalar_delimiter_error {
                    return Err(error.clone());
                }

                let ignore_empty = values
                    .get(1)
                    .map(|value| model.cast_to_bool(value.clone(), cell))
                    .transpose()?
                    .unwrap_or(false);
                let mode = values
                    .get(2)
                    .map(|value| model.cast_to_number(value.clone(), cell))
                    .transpose()?
                    .unwrap_or(0.0)
                    .trunc();
                let delimiters = delimiters.as_ref().map_err(Clone::clone)?;
                if !matches!(mode, 0.0 | 1.0) {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Invalid match mode".into(),
                    ));
                }
                let pad = pad.as_ref().map_err(Clone::clone)?.as_ref();
                let ignore_case = mode == 1.0;
                let delimiters = if ignore_case {
                    folded_delimiters.get_or_init(|| {
                        delimiters
                            .each_ref()
                            .map(|axis| axis.iter().map(|value| excel_lowercase(value)).collect())
                    })
                } else {
                    delimiters
                };
                Ok(split_text(
                    &text,
                    delimiters,
                    ignore_empty,
                    ignore_case,
                    pad,
                    lifted,
                    cell,
                ))
            })();
            result.unwrap_or_else(|error| error)
        })
    }

    fn textsplit_argument(&mut self, node: Option<&Node>, cell: CellReferenceIndex) -> CalcResult {
        let Some(node) = node else {
            return CalcResult::EmptyArg;
        };
        match self.evaluate_node_in_context(node, cell) {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            value => value,
        }
    }

    fn extract_delimiters(
        &mut self,
        value: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<Vec<String>, CalcResult> {
        let values = match value {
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
            .map(|value| {
                let delimiter = array_node_to_string(value)
                    .map_err(|error| CalcResult::new_error(error, cell, String::new()))?;
                if delimiter.is_empty() {
                    Err(invalid_delimiter(cell))
                } else {
                    Ok(delimiter)
                }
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
    source: &str,
    delimiters: &[Vec<String>; 2],
    ignore_empty: bool,
    ignore_case: bool,
    pad: Option<&ArrayNode>,
    lifted: bool,
    cell: CellReferenceIndex,
) -> CalcResult {
    let text = DelimiterText::new(source, ignore_case);
    let empty_error = || {
        let error = if text.comparable().is_empty() {
            Error::VALUE
        } else {
            Error::CALC
        };
        CalcResult::new_error(error, cell, "TEXTSPLIT produced no output".into())
    };

    let [columns, rows] = delimiters;
    let mut fields = split_fields(&text, columns, rows);
    if lifted {
        // Each lifted position can return only its first split cell.
        return fields
            .find(|(field, _)| !ignore_empty || !field.is_empty())
            .map_or_else(empty_error, |(field, _)| {
                CalcResult::String(field.to_owned())
            });
    }

    let mut output = Vec::new();
    let mut row = Vec::new();
    for (field, new_row) in fields {
        if !ignore_empty || !field.is_empty() {
            row.push(ArrayNode::String(field.to_owned()));
        }
        if new_row && !row.is_empty() {
            output.push(std::mem::take(&mut row));
        }
    }
    if !row.is_empty() {
        output.push(row);
    }

    let Some(width) = output.iter().map(Vec::len).max() else {
        return empty_error();
    };
    if let Some((error, message)) = check_array_size(output.len(), width) {
        return CalcResult::new_error(error, cell, message);
    }
    let default_pad = ArrayNode::Error(Error::NA);
    let pad = pad.unwrap_or(&default_pad);
    for row in &mut output {
        row.resize(width, pad.clone());
    }
    CalcResult::Array(output)
}

fn split_fields<'a>(
    text: &'a DelimiterText<'a>,
    columns: &'a [String],
    rows: &'a [String],
) -> impl Iterator<Item = (&'a str, bool)> + 'a {
    let comparable = text.comparable();
    let mut chars = comparable.char_indices();
    let mut start = 0;
    let mut has_final_field = !comparable.is_empty();
    std::iter::from_fn(move || {
        for (at, _) in chars.by_ref() {
            if at < start {
                continue;
            }
            let tail = &comparable[at..];
            // When both axes match here, Excel uses the column delimiter.
            let delimiter = longest_delimiter(tail, columns)
                .map(|len| (len, false))
                .or_else(|| longest_delimiter(tail, rows).map(|len| (len, true)));
            if let Some((len, new_row)) = delimiter {
                let field = text.source_slice(start..at);
                start = at + len;
                return Some((field, new_row));
            }
        }
        std::mem::take(&mut has_final_field)
            .then(|| (text.source_slice(start..comparable.len()), false))
    })
}

fn longest_delimiter(text: &str, delimiters: &[String]) -> Option<usize> {
    delimiters
        .iter()
        .filter(|delimiter| text.starts_with(delimiter.as_str()))
        .map(String::len)
        .max()
}
