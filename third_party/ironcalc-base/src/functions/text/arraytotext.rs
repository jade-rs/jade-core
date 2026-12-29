// DOLLAR, FIXED, NUMBERVALUE, PROPER, REPLACE, ARRAYTOTEXT

use crate::{
    calc_result::CalcResult,
    cast::{calc_result_to_array_node, number_to_formula_text},
    expressions::{parser::ArrayNode, parser::Node, token::Error, types::CellReferenceIndex},
    model::Model,
};

impl<'a> Model<'a> {
    /// ARRAYTOTEXT(array, [format])
    /// format=0 (default, concise): values joined with ", " in row order
    /// format=1 (strict): same but wrapped in {} and strings are quoted
    pub(crate) fn fn_arraytotext(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() || args.len() > 2 {
            return CalcResult::new_args_number_error(cell);
        }
        let format = if args.len() == 2 {
            match self.get_number(&args[1], cell) {
                Ok(f) => f,
                Err(e) => return e,
            }
        } else {
            0.0
        };
        if format != 0.0 && format != 1.0 {
            return CalcResult::new_error(Error::VALUE, cell, "format must be 0 or 1".to_string());
        }
        let strict = format == 1.0;

        let value = match self.evaluate_node_in_context(&args[0], cell) {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            value => value,
        };
        let array = match value {
            CalcResult::Range { left, right } => {
                if left.sheet != right.sheet {
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "3D ranges are unsupported".into(),
                    );
                }
                let mut output = ArrayText::new(strict);
                for row in left.row..=right.row {
                    for column in left.column..=right.column {
                        let value = self.evaluate_cell(CellReferenceIndex {
                            sheet: left.sheet,
                            row,
                            column,
                        });
                        let value = match value {
                            CalcResult::Number(n) => ArrayNode::Number(n),
                            CalcResult::String(s) => ArrayNode::String(s),
                            CalcResult::Boolean(b) => ArrayNode::Boolean(b),
                            CalcResult::Error { error, .. } => ArrayNode::Error(error),
                            CalcResult::EmptyCell | CalcResult::EmptyArg => ArrayNode::Empty,
                            _ => {
                                return CalcResult::new_error(
                                    Error::VALUE,
                                    cell,
                                    "Invalid array value".into(),
                                )
                            }
                        };
                        if !output.push(&value, column == left.column && row != left.row) {
                            return text_limit_error(cell);
                        }
                    }
                }
                return output.finish(cell);
            }
            CalcResult::Array(a) => a,
            value @ (CalcResult::Number(_) | CalcResult::String(_) | CalcResult::Boolean(_)) => {
                let mut output = ArrayText::new(strict);
                if !output.push(&calc_result_to_array_node(value), false) {
                    return text_limit_error(cell);
                }
                return output.finish(cell);
            }
            CalcResult::EmptyCell | CalcResult::EmptyArg => {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "ARRAYTOTEXT requires a value".into(),
                );
            }
            error @ CalcResult::Error { .. } => return error,
            CalcResult::ReferenceUnion(_) => return CalcResult::reference_union_value_error(cell),
            CalcResult::Lambda(_) => {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Lambda not supported".to_string(),
                );
            }
        };

        let mut output = ArrayText::new(strict);
        for (row_index, row) in array.iter().enumerate() {
            for (column_index, value) in row.iter().enumerate() {
                if !output.push(value, row_index != 0 && column_index == 0) {
                    return text_limit_error(cell);
                }
            }
        }
        output.finish(cell)
    }
}

fn text_limit_error(cell: CellReferenceIndex) -> CalcResult {
    CalcResult::new_error(
        Error::CALC,
        cell,
        "ARRAYTOTEXT exceeds the cell text limit".into(),
    )
}

fn checked_text(text: String, cell: CellReferenceIndex) -> CalcResult {
    if text.encode_utf16().count() > 32767 {
        text_limit_error(cell)
    } else {
        CalcResult::String(text)
    }
}

struct ArrayText {
    text: String,
    units: usize,
    strict: bool,
    first: bool,
}

impl ArrayText {
    fn new(strict: bool) -> Self {
        Self {
            text: if strict { "{".into() } else { String::new() },
            units: usize::from(strict),
            strict,
            first: true,
        }
    }

    fn push(&mut self, value: &ArrayNode, new_row: bool) -> bool {
        let separator = if self.first {
            ""
        } else if !self.strict {
            ", "
        } else if new_row {
            ";"
        } else {
            ","
        };
        let text = format_array_value(value, self.strict);
        let units = self.units + separator.len() + text.encode_utf16().count();
        // Reserve the closing brace while building strict output.
        if units + usize::from(self.strict) > 32767 {
            return false;
        }
        self.text.push_str(separator);
        self.text.push_str(&text);
        self.units = units;
        self.first = false;
        true
    }

    fn finish(mut self, cell: CellReferenceIndex) -> CalcResult {
        if self.strict {
            self.text.push('}');
        }
        checked_text(self.text, cell)
    }
}

fn format_array_value(node: &ArrayNode, strict: bool) -> String {
    match node {
        ArrayNode::Number(n) => number_to_formula_text(*n),
        ArrayNode::Boolean(b) => {
            if *b {
                "TRUE".to_string()
            } else {
                "FALSE".to_string()
            }
        }
        ArrayNode::String(s) => {
            if strict {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.clone()
            }
        }
        ArrayNode::Error(e @ (Error::CALC | Error::SPILL)) if strict => format!("\"{e}\""),
        ArrayNode::Error(e) => e.to_string(),
        ArrayNode::Empty => String::new(),
    }
}
