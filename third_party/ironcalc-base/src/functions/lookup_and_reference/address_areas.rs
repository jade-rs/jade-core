use crate::{
    calc_result::CalcResult,
    constants::{LAST_COLUMN, LAST_ROW},
    expressions::{
        parser::Node, token::Error, types::CellReferenceIndex, utils::parse_reference_a1,
    },
    model::Model,
};

use crate::expressions::utils::number_to_column;

fn address_sheet_prefix(name: &str) -> String {
    let safe_char = |ch: char| {
        !ch.is_whitespace()
            && (!ch.is_ascii()
                || ch.is_ascii_alphanumeric()
                || matches!(ch, '_' | '.' | '\\' | '?'))
    };
    let needs_quotes =
        if let Some((book, sheet)) = name.strip_prefix('[').and_then(|name| name.split_once(']')) {
            !book.chars().chain(sheet.chars()).all(safe_char)
        } else {
            let upper = name.to_ascii_uppercase();
            let r1c1 = upper
                .strip_prefix('R')
                .and_then(|reference| reference.split_once('C'))
                .is_some_and(|(row, column)| {
                    (row.is_empty()
                        || row
                            .parse::<i32>()
                            .is_ok_and(|row| (1..=LAST_ROW).contains(&row)))
                        && (column.is_empty()
                            || column
                                .parse::<i32>()
                                .is_ok_and(|column| (1..=LAST_COLUMN).contains(&column)))
                });
            name.chars()
                .next()
                .is_some_and(|ch| ch.is_numeric() || ch == '.')
                || !name.chars().all(safe_char)
                || matches!(upper.as_str(), "R" | "C" | "TRUE" | "FALSE")
                || parse_reference_a1(&upper).is_some()
                || r1c1
        };
    if needs_quotes {
        format!("'{}'!", name.replace('\'', "''"))
    } else {
        format!("{name}!")
    }
}

impl<'a> Model<'a> {
    // ── ADDRESS ───────────────────────────────────────────────────────────────

    /// `=ADDRESS(row_num, col_num, [abs_num], [a1], [sheet_text])`
    ///
    /// Returns a cell address as text.
    ///   * abs_num: 1=absolute $A$1 (default), 2=row-abs/col-rel A$1, 3=row-rel/col-abs $A1, 4=relative A1
    ///   * a1: TRUE=A1 style (default), FALSE=R1C1 style
    ///   * sheet_text: optional sheet name prefix
    pub(crate) fn fn_address(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() < 2 || args.len() > 5 {
            return CalcResult::new_args_number_error(cell);
        }

        let row_num = match self.get_number(&args[0], cell) {
            Ok(n) => n as i32,
            Err(e) => return e,
        };
        let col_num = match self.get_number(&args[1], cell) {
            Ok(n) => n as i32,
            Err(e) => return e,
        };
        let abs_num = match args.get(2) {
            None | Some(Node::EmptyArgKind) => 1,
            Some(arg) => match self.get_number(arg, cell) {
                Ok(n) => n as i32,
                Err(e) => return e,
            },
        };
        let use_a1 = match args.get(3) {
            None | Some(Node::EmptyArgKind) => true,
            Some(arg) => match self.get_boolean(arg, cell) {
                Ok(b) => b,
                Err(e) => return e,
            },
        };

        // A supplied empty string still contributes the sheet separator.
        let sheet_prefix = match args.get(4) {
            None | Some(Node::EmptyArgKind) => String::new(),
            Some(arg) => match self.get_string(arg, cell) {
                Ok(s) => address_sheet_prefix(&s),
                Err(e) => return e,
            },
        };
        let max_row = LAST_ROW - i32::from(!use_a1 && matches!(abs_num, 3 | 4));
        let max_column = LAST_COLUMN - i32::from(!use_a1 && matches!(abs_num, 2 | 4));
        if !(1..=max_row).contains(&row_num)
            || !(1..=max_column).contains(&col_num)
            || !(1..=4).contains(&abs_num)
        {
            return CalcResult::new_error(Error::VALUE, cell, "Invalid address".to_string());
        }

        let address = if use_a1 {
            let col_letter = match number_to_column(col_num) {
                Some(s) => s,
                None => {
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "col_num out of range".to_string(),
                    )
                }
            };
            match abs_num {
                1 => format!("{}${}${}", sheet_prefix, col_letter, row_num),
                2 => format!("{}{}${}", sheet_prefix, col_letter, row_num),
                3 => format!("{}${}{}", sheet_prefix, col_letter, row_num),
                4 => format!("{}{}{}", sheet_prefix, col_letter, row_num),
                _ => {
                    // This should never happen due to the earlier check
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "invalid abs_num".to_string(),
                    );
                }
            }
        } else {
            // R1C1 style
            let row_part = if abs_num == 1 || abs_num == 2 {
                format!("R{}", row_num)
            } else {
                format!("R[{}]", row_num)
            };
            let col_part = if abs_num == 1 || abs_num == 3 {
                format!("C{}", col_num)
            } else {
                format!("C[{}]", col_num)
            };
            format!("{}{}{}", sheet_prefix, row_part, col_part)
        };

        CalcResult::String(address)
    }

    // ── AREAS ─────────────────────────────────────────────────────────────────

    /// `=AREAS(reference)`
    ///
    /// Returns the number of areas in a reference.
    pub(crate) fn fn_areas(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        match self.evaluate_node_with_reference(&args[0], cell) {
            CalcResult::Range { .. } => CalcResult::Number(1.0),
            CalcResult::ReferenceUnion(areas) => CalcResult::Number(areas.len() as f64),
            error @ CalcResult::Error { .. } => error,
            _ => CalcResult::new_error(Error::VALUE, cell, "Expected a reference".into()),
        }
    }
}
