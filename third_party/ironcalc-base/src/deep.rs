//! Evaluating long chains of formulas without a stack frame for every link.
//!
//! A cell is evaluated by evaluating the cells it reads, so a column where
//! every row reads the row below it goes as deep as it has rows. Past
//! [`DEPTH_LIMIT`] the evaluation is taken down instead: the formulas that were
//! waiting for a cell are kept in a list, still marked as being evaluated, the
//! cell is evaluated on its own, and then each of them again from the last,
//! finding what it reads already there. That is the order, and for circular
//! references the outcome, of evaluating them inside one another.
use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    model::Model,
};

/// Cells and operands being evaluated, each inside the one before, from which
/// no further formula is started.
const DEPTH_LIMIT: usize = 128;

/// How deep an evaluation is, and what it has put off.
#[derive(Default)]
pub(crate) struct Depth {
    /// Cells and operands being evaluated, each inside the one before.
    pub(crate) nested: usize,
    /// How many of them are cells with a formula.
    cells: usize,
    /// The formula that was too deep. Until the evaluation has been taken down
    /// nothing else is evaluated and no result is kept.
    put_off: Option<CellReferenceIndex>,
    /// The formulas waiting for it, the one that reads it first.
    waiting: Vec<CellReferenceIndex>,
    /// The value of the operand about to be evaluated, and where its node is.
    operand: Option<(usize, CalcResult)>,
    /// Whether the formulas put off are being evaluated.
    resuming: bool,
}

impl Depth {
    /// Has `value` returned when `node` is evaluated, which has to be next.
    pub(crate) fn hand_operand(&mut self, node: &Node, value: CalcResult) {
        self.operand = Some((std::ptr::from_ref(node) as usize, value));
    }

    #[inline]
    pub(crate) fn take_operand(&mut self, node: &Node) -> Option<CalcResult> {
        let (of, value) = self.operand.take()?;
        debug_assert_eq!(of, std::ptr::from_ref(node) as usize);
        (of == std::ptr::from_ref(node) as usize).then_some(value)
    }
}

impl Model<'_> {
    /// Evaluates the formula put off and those waiting for it.
    fn evaluate_put_off(&mut self) {
        // The next one to evaluate is the last.
        let mut left = Vec::new();
        self.depth.resuming = true;
        // They are not read by the formula that is outermost here.
        let readers = self
            .read_trace
            .as_mut()
            .map(|trace| std::mem::take(&mut trace.stack));
        loop {
            if let Some(cell) = self.depth.put_off.take() {
                left.extend(self.depth.waiting.drain(..).rev());
                left.push(cell);
            }
            let Some(cell) = left.pop() else { break };
            self.cells.remove(&(cell.sheet, cell.row, cell.column));
            self.evaluate_cell(cell);
        }
        self.depth.resuming = false;
        if let (Some(trace), Some(readers)) = (self.read_trace.as_mut(), readers) {
            trace.stack = readers;
        }
    }

    /// Whether a formula about to be evaluated is too deep and is put off, or
    /// another has been. If not, [`Self::waits`] has to follow once it has been gone through.
    pub(crate) fn puts_off(&mut self, cell: CellReferenceIndex) -> bool {
        if self.depth.put_off.is_some() {
            return true;
        }
        // What the outermost formula reads is always started, or a formula
        // longer than the limit would be taken down for every operand.
        if self.depth.nested >= DEPTH_LIMIT && self.depth.cells > 1 {
            self.depth.put_off = Some(cell);
            return true;
        }
        self.depth.nested += 1;
        self.depth.cells += 1;
        false
    }

    /// What to return for the formula just gone through when it read one that
    /// was put off.
    pub(crate) fn waits(&mut self, cell: CellReferenceIndex) -> Option<CalcResult> {
        self.depth.nested -= 1;
        self.depth.cells -= 1;
        self.depth.put_off?;
        self.depth.waiting.push(cell);
        if self.depth.cells > 0 || self.depth.resuming {
            return Some(put_off(cell));
        }
        // The outermost formula, evaluated here as the last of them.
        self.evaluate_put_off();
        Some(self.evaluate_cell_inner(cell))
    }
}

/// What is returned while an evaluation is taken down; nothing keeps it.
pub(crate) fn put_off(cell: CellReferenceIndex) -> CalcResult {
    CalcResult::new_error(Error::ERROR, cell, String::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::CellValue;

    fn model(formulas: impl IntoIterator<Item = (i32, i32, String)>) -> Model<'static> {
        let mut model = Model::new_empty("model", "en", "UTC", "en").unwrap();
        for (row, column, formula) in formulas {
            model.set_user_input(0, row, column, formula).unwrap();
        }
        model
    }

    fn value(model: &Model<'_>, row: i32, column: i32) -> CellValue {
        model.get_cell_value_by_index(0, row, column).unwrap()
    }

    /// As little stack as a browser gives.
    fn on_a_small_stack(test: fn()) {
        // Frames of an unoptimized build are several times as large.
        let size = if cfg!(debug_assertions) { 8 } else { 1 };
        std::thread::Builder::new()
            .stack_size(size << 20)
            .spawn(test)
            .unwrap()
            .join()
            .unwrap();
    }

    const LAST: i32 = 5_000;

    #[test]
    fn every_row_may_read_the_row_below() {
        on_a_small_stack(|| {
            for formula in [
                |row| format!("=A{}+1", row + 1),
                |row| format!("=IF(B{row}=\"\",SUM(A{},1),0)", row + 1),
                |row| format!("=MAX(A{}:A{})+1", row + 1, row + 3),
                |row| format!("=INDIRECT(\"A{}\")+1", row + 1),
                |row| format!("=LET(v,A{},v+1)", row + 1),
            ] {
                let mut model = model((1..LAST).map(|row| (row, 1, formula(row))));
                model.set_user_input(0, LAST, 1, "1".to_string()).unwrap();
                model.set_user_input(0, 1, 3, "0".to_string()).unwrap();
                model.evaluate();
                for row in [1, 2, 30, 2_500, LAST - 1] {
                    assert_eq!(
                        value(&model, row, 1),
                        CellValue::Number(f64::from(LAST - row + 1))
                    );
                }
                assert!(!model.circular);
            }
        });
    }

    #[test]
    fn only_what_a_formula_reads_is_traced() {
        on_a_small_stack(|| {
            let mut model = model((1..LAST).map(|row| (row, 1, format!("=A{}+1", row + 1))));
            model.trace_value_reads(usize::MAX);
            model.evaluate();
            let reads = model.take_value_reads();
            assert_eq!(reads.cells.len(), LAST as usize - 1);
            for (cell, areas) in reads.cells {
                let rows: Vec<_> = areas.iter().map(|area| area.first_row).collect();
                assert_eq!(rows, [cell.row + 1]);
            }
        });
    }

    #[test]
    fn a_long_circle_is_circular_everywhere() {
        on_a_small_stack(|| {
            for last in [10, 100, LAST] {
                let mut model = model((1..=last).map(|row| {
                    let next = if row == last { 1 } else { row + 1 };
                    (row, 1, format!("=A{next}+1"))
                }));
                model.evaluate();
                for row in 1..=last {
                    assert_eq!(
                        value(&model, row, 1),
                        CellValue::String("#CIRC!".to_string()),
                        "{row} of {last}"
                    );
                }
                assert!(model.circular);
            }
        });
    }

    #[test]
    fn a_branch_not_taken_may_lead_back() {
        on_a_small_stack(|| {
            // The far end reads the start, and every tenth row the row above,
            // in branches that are not taken.
            let mut model = model((1..=LAST).map(|row| {
                let formula = match row {
                    LAST => "=IF(TRUE,1,A1)".to_string(),
                    row if row % 10 == 0 => format!("=IF(TRUE,A{}+1,A{})", row + 1, row - 1),
                    row => format!("=A{}+1", row + 1),
                };
                (row, 1, formula)
            }));
            model.evaluate();
            assert!(!model.circular);
            assert_eq!(value(&model, 1, 1), CellValue::Number(f64::from(LAST)));
        });
    }

    #[test]
    fn a_short_chain_to_a_circle_reads_as_it_did() {
        on_a_small_stack(|| {
            // A chain long enough to be evaluated ahead, ending in a circle
            // one of whose cells takes the error for a number.
            let rows = 60;
            let mut model = model((1..rows).map(|row| (row, 1, format!("=A{}+1", row + 1))));
            for (row, formula) in [(rows, "=IFERROR(B1,7)"), (rows + 1, "=5")] {
                model
                    .set_user_input(0, row, 1, formula.to_string())
                    .unwrap();
            }
            model
                .set_user_input(0, 1, 2, format!("=A{rows}+1"))
                .unwrap();
            model.evaluate();
            assert!(model.circular);
            assert_eq!(value(&model, rows, 1), CellValue::Number(7.0));
            assert_eq!(value(&model, 1, 1), CellValue::Number(66.0));
        });
    }

    #[test]
    fn a_formula_may_have_as_many_operators_as_excel_takes() {
        on_a_small_stack(|| {
            for (operators, parsed) in [(4_095, true), (4_097, false), (20_000, false)] {
                for operator in ["+A9", "-A9", "*A9", "&A9", "^A9", "=A9", "%"] {
                    let formula = format!("=A9{}", operator.repeat(operators));
                    let mut model = model([(9, 1, "1".to_string())]);
                    let _ = model.update_cell_with_formula(0, 1, 1, formula);
                    model.evaluate();
                    assert_eq!(
                        value(&model, 1, 1) != CellValue::String("#ERROR!".to_string()),
                        parsed,
                        "{operators} {operator}"
                    );
                }
            }
        });
    }

    #[test]
    fn a_formula_of_many_operators_is_evaluated_and_edited() {
        on_a_small_stack(|| {
            let long = |reference: &str, operator: &str| {
                format!(
                    "={reference}{}",
                    format!("{operator}{reference}").repeat(2_000)
                )
            };
            let percent = format!("=$A$9{}", "%".repeat(4_001));
            let mut model = model([
                (9, 1, "1".to_string()),
                (1, 1, long("$A$9", "+")),
                (2, 1, long("$A$9", "&")),
                (3, 1, percent),
                (4, 1, format!("=LET(x,$A$9,{})", &long("x", "-")[1..])),
                (5, 1, format!("=SUM({})", &long("$A$9", "*")[1..])),
            ]);
            model.new_sheet();
            model.evaluate();
            let check = |model: &Model<'_>| {
                assert_eq!(value(model, 1, 1), CellValue::Number(2_001.0));
                assert_eq!(value(model, 2, 1), CellValue::String("1".repeat(2_001)));
                assert_eq!(value(model, 3, 1), CellValue::Number(0.0));
                assert_eq!(value(model, 4, 1), CellValue::Number(-1_999.0));
                assert_eq!(value(model, 5, 1), CellValue::Number(1.0));
            };
            check(&model);
            let written = |model: &Model<'_>, row| model.get_cell_formula(0, row, 1).unwrap();
            assert_eq!(written(&model, 1), Some(long("$A$9", "+")));
            model.rename_sheet("Sheet1", "Renamed").unwrap();
            model.insert_rows(0, 8, 1).unwrap();
            model.delete_sheet(1).unwrap();
            model.evaluate();
            check(&model);
            assert_eq!(written(&model, 1), Some(long("$A$10", "+")));
            let mut model = self::model([(9, 1, "1".to_string()), (1, 1, long("$A$9", "+"))]);
            model.evaluate();
            assert!(model.formula_reads().is_some());
        });
    }

    #[test]
    fn expressions_nested_without_end_are_an_error() {
        on_a_small_stack(|| {
            for (open, close) in [("(", ")"), ("ABS(", ")"), ("IF(1,", ",2)"), ("-(", ")")] {
                let nested =
                    |depth: usize| format!("={}1{}", open.repeat(depth), close.repeat(depth));
                for (depth, parsed) in [(64, true), (127, true), (128, false), (20_000, false)] {
                    let mut model = Model::new_empty("model", "en", "UTC", "en").unwrap();
                    let _ = model.update_cell_with_formula(0, 1, 1, nested(depth));
                    model.evaluate();
                    assert_eq!(
                        matches!(value(&model, 1, 1), CellValue::Number(_)),
                        parsed,
                        "{depth} {open}"
                    );
                }
            }
        });
    }
}
