//! Formulas evaluated at many cells from one parse, as conditional formats
//! evaluate theirs (jade addition).

use crate::{
    calc_result::{CalcResult, Range},
    expressions::{
        parser::{ArrayNode, Node},
        types::{CellReferenceIndex, CellReferenceRC},
    },
    functions::Function,
    implicit_intersection::implicit_intersection,
    model::Model,
};

/// A formula parsed against one anchor cell, as a conditional-formatting
/// rule's formula is: evaluated at another cell, its relative references
/// move along by the same offset.
pub struct AnchoredFormula(Node);

/// What an [`AnchoredFormula`] reads, wherever it is evaluated.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AnchoredReads {
    /// (sheet, column, last column) of each reference: 1-based, or offsets
    /// from the evaluated cell's column where `relative`.
    pub columns: Vec<AnchoredColumns>,
}

/// Some columns an [`AnchoredFormula`] reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnchoredColumns {
    pub sheet: u32,
    pub first: i32,
    pub first_relative: bool,
    pub last: i32,
    pub last_relative: bool,
}

impl AnchoredFormula {
    /// The columns the formula reads, when its references say so outright:
    /// `None` when it reaches cells some other way (names, tables, `OFFSET`),
    /// or by a function not known to read just its arguments.
    pub fn reads(&self) -> Option<AnchoredReads> {
        let mut reads = AnchoredReads::default();
        gather_reads(&self.0, &mut reads.columns).then_some(reads)
    }
}

fn gather_reads(node: &Node, columns: &mut Vec<AnchoredColumns>) -> bool {
    match node {
        Node::BooleanKind(_) | Node::NumberKind(_) | Node::StringKind(_) | Node::EmptyArgKind => {
            true
        }
        Node::ReferenceKind {
            sheet_index,
            absolute_column,
            column,
            ..
        } => {
            columns.push(AnchoredColumns {
                sheet: *sheet_index,
                first: *column,
                first_relative: !absolute_column,
                last: *column,
                last_relative: !absolute_column,
            });
            true
        }
        Node::RangeKind {
            sheet_index,
            absolute_column1,
            column1,
            absolute_column2,
            column2,
            ..
        } => {
            columns.push(AnchoredColumns {
                sheet: *sheet_index,
                first: *column1,
                first_relative: !absolute_column1,
                last: *column2,
                last_relative: !absolute_column2,
            });
            true
        }
        Node::OpConcatenateKind { left, right }
        | Node::OpSumKind { left, right, .. }
        | Node::OpProductKind { left, right, .. }
        | Node::OpPowerKind { left, right }
        | Node::CompareKind { left, right, .. } => {
            gather_reads(left, columns) && gather_reads(right, columns)
        }
        Node::UnaryKind { right, .. } => gather_reads(right, columns),
        Node::FunctionKind { kind, args } => {
            matches!(
                kind,
                Function::And
                    | Function::Or
                    | Function::Not
                    | Function::If
                    | Function::Iferror
                    | Function::Isblank
                    | Function::Isnumber
                    | Function::Istext
                    | Function::Iserror
                    | Function::Len
                    | Function::Left
                    | Function::Right
                    | Function::Mid
                    | Function::Find
                    | Function::Search
                    | Function::Exact
                    | Function::Trim
                    | Function::Upper
                    | Function::Lower
                    | Function::Abs
                    | Function::Int
                    | Function::Mod
                    | Function::Round
                    | Function::Rounddown
                    | Function::Floor
                    | Function::Today
                    | Function::Year
                    | Function::Month
                    | Function::Day
                    | Function::Weekday
                    | Function::Edate
                    | Function::Row
                    | Function::Sum
                    | Function::Average
                    | Function::Min
                    | Function::Max
                    | Function::Count
                    | Function::Counta
                    | Function::Countif
                    | Function::Countifs
            ) && args.iter().all(|arg| gather_reads(arg, columns))
        }
        _ => false,
    }
}

/// Public, typed result of a formula evaluated without adding a workbook cell.
#[derive(Debug, Clone, PartialEq)]
pub enum AnchoredValue {
    Number(f64),
    Text(String),
    Boolean(bool),
    Empty,
    Error(String),
    Range {
        left: CellReferenceIndex,
        right: CellReferenceIndex,
    },
    Array(Vec<Vec<AnchoredValue>>),
}

fn public_value(result: CalcResult) -> AnchoredValue {
    match result {
        CalcResult::Number(v) => AnchoredValue::Number(v),
        CalcResult::String(v) => AnchoredValue::Text(v),
        CalcResult::Boolean(v) => AnchoredValue::Boolean(v),
        CalcResult::EmptyCell | CalcResult::EmptyArg => AnchoredValue::Empty,
        CalcResult::Error { error, .. } => AnchoredValue::Error(error.to_string()),
        CalcResult::Range { left, right } => AnchoredValue::Range { left, right },
        CalcResult::ReferenceUnion(_) => AnchoredValue::Error("#VALUE!".into()),
        CalcResult::Lambda(_) => AnchoredValue::Error("#CALC!".into()),
        CalcResult::Array(rows) => AnchoredValue::Array(
            rows.into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|v| match v {
                            ArrayNode::Number(v) => AnchoredValue::Number(v),
                            ArrayNode::String(v) => AnchoredValue::Text(v),
                            ArrayNode::Boolean(v) => AnchoredValue::Boolean(v),
                            ArrayNode::Empty => AnchoredValue::Empty,
                            ArrayNode::Error(v) => AnchoredValue::Error(v.to_string()),
                        })
                        .collect()
                })
                .collect(),
        ),
    }
}

impl Model<'_> {
    /// Returns the formula's scalar, range or array result at this cell.
    pub fn anchored_formula_value(
        &mut self,
        formula: &AnchoredFormula,
        sheet: u32,
        row: i32,
        column: i32,
    ) -> AnchoredValue {
        public_value(
            self.evaluate_node_in_context(&formula.0, CellReferenceIndex { sheet, row, column }),
        )
    }
    /// Parses `formula` (English, with or without `=`) relative to the cell at
    /// (`sheet`, `row`, `column`), 1-based. `None` when it does not parse.
    pub fn parse_anchored_formula(
        &mut self,
        formula: &str,
        sheet: u32,
        row: i32,
        column: i32,
    ) -> Option<AnchoredFormula> {
        let body = formula.trim();
        let body = body.strip_prefix('=').unwrap_or(body);
        if body.is_empty() {
            return None;
        }
        let sheet_name = self.workbook.worksheets.get(sheet as usize)?.get_name();
        let context = CellReferenceRC {
            sheet: sheet_name,
            row,
            column,
        };
        let node = self.parse_internal_formula(body, &context);
        if matches!(node, Node::ParseErrorKind { .. }) {
            return None;
        }
        Some(AnchoredFormula(node))
    }

    /// Whether `formula` holds at (`sheet`, `row`, `column`) as Excel decides
    /// a conditional format's formula: a non-zero number or TRUE. Text,
    /// blanks and errors do not.
    pub fn anchored_formula_holds(
        &mut self,
        formula: &AnchoredFormula,
        sheet: u32,
        row: i32,
        column: i32,
    ) -> bool {
        let cell = CellReferenceIndex { sheet, row, column };
        let mut result = self.evaluate_node_in_context(&formula.0, cell);
        if let CalcResult::Range { left, right } = &result {
            let at = if left == right {
                Some(*left)
            } else {
                implicit_intersection(
                    &cell,
                    &Range {
                        left: *left,
                        right: *right,
                    },
                )
            };
            result = match at {
                Some(at) => self.evaluate_cell(at),
                None => return false,
            };
        }
        match result {
            CalcResult::Number(number) => number != 0.0 && number.is_finite(),
            CalcResult::Boolean(flag) => flag,
            CalcResult::Array(rows) => match rows.first().and_then(|row| row.first()) {
                Some(ArrayNode::Boolean(flag)) => *flag,
                Some(ArrayNode::Number(number)) => *number != 0.0,
                _ => false,
            },
            _ => false,
        }
    }
}
