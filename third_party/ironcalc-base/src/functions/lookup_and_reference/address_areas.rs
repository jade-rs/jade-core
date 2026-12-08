use crate::{
    calc_result::CalcResult,
    constants::{LAST_COLUMN, LAST_ROW},
    expressions::{
        parser::Node, token::Error, types::CellReferenceIndex, utils::parse_reference_a1,
    },
    formatter::format::{number_text_exponent_in_range, parse_mixed_fraction_text},
    functions::{date_and_time::parse_timevalue_clock, japanese::to_halfwidth},
    model::Model,
};

use crate::expressions::utils::number_to_column;

fn address_integer(number: f64) -> i32 {
    // Excel rounds up just below an integer, with a narrower interval on the negative side.
    const POSITIVE_THRESHOLD: f64 = 2049.0 / (1_u64 << 33) as f64;
    let threshold = if number > 0.0 {
        POSITIVE_THRESHOLD
    } else {
        POSITIVE_THRESHOLD / 2.0
    };
    let ceiling = number.ceil();
    if number >= ceiling - threshold {
        ceiling as i32
    } else {
        number.floor() as i32
    }
}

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

    fn address_date_number(&self, text: &str) -> Option<f64> {
        let text = text.trim_end_matches(' ');
        let (date, clock) = text
            .split_once(' ')
            .map_or((text, None), |(date, clock)| (date, Some(clock)));
        let separator = if date.contains('/') { '/' } else { '-' };
        let mut parts = date.split(separator);
        let year = parts.next()?;
        let month = parts.next()?;
        let day = parts.next();
        let month_or_day = |part: &str| {
            (1..=2).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
        };
        if year.len() != 4
            || !year.bytes().all(|byte| byte.is_ascii_digit())
            || !month_or_day(month)
            || day.is_some_and(|day| clock.is_none() || !month_or_day(day))
            || parts.next().is_some()
        {
            return None;
        }
        let time = match clock {
            Some(clock) => parse_timevalue_clock(clock)?,
            None => 0.0,
        };
        Some(self.conversion_temporal_number(date)? + time)
    }

    fn get_address_number(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let value = self.evaluate_node_in_context(node, cell);
        if let CalcResult::String(text) = &value {
            let normalized = to_halfwidth(text);
            let scientific = normalized.trim_matches(' ');
            if let Some((coefficient, exponent)) = scientific.split_once(['e', 'E']) {
                if let Ok(number) = scientific.parse::<f64>() {
                    if !number_text_exponent_in_range(coefficient, exponent) {
                        return Err(CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "Number is out of range".into(),
                        ));
                    }
                    return Ok(if number.is_subnormal() { 0.0 } else { number });
                }
            }
            let number = parse_mixed_fraction_text(text).or_else(|| {
                if text.starts_with(char::is_whitespace) {
                    return None;
                }
                parse_timevalue_clock(text).or_else(|| self.address_date_number(&normalized))
            });
            if let Some(number) = number {
                return Ok(number);
            }
        }
        self.cast_to_number_with_finite_text(value, cell)
    }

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

        let row_num = match self.get_address_number(&args[0], cell) {
            Ok(n) => n,
            Err(e) => return e,
        };
        let col_num = match self.get_address_number(&args[1], cell) {
            Ok(n) => n,
            Err(e) => return e,
        };
        let abs_num = match args.get(2) {
            None | Some(Node::EmptyArgKind) => 1,
            Some(arg) => match self.get_address_number(arg, cell) {
                Ok(n) => address_integer(n),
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
        let relative_row = !use_a1 && matches!(abs_num, 3 | 4);
        let relative_col = !use_a1 && matches!(abs_num, 2 | 4);
        let row_range = if relative_row {
            (1 - LAST_ROW)..=(LAST_ROW - 1)
        } else {
            1..=LAST_ROW
        };
        let col_range = if relative_col {
            (1 - LAST_COLUMN)..=(LAST_COLUMN - 1)
        } else {
            1..=LAST_COLUMN
        };
        let finite_coordinates = row_num.is_finite() && col_num.is_finite();
        let row_num = address_integer(row_num);
        let col_num = address_integer(col_num);
        if !finite_coordinates
            || !row_range.contains(&row_num)
            || !col_range.contains(&col_num)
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
            let format_axis = |axis: char, number: i32, relative: bool| match (relative, number) {
                (true, 0) => axis.to_string(),
                (true, _) => format!("{axis}[{number}]"),
                (false, _) => format!("{axis}{number}"),
            };
            let row_part = format_axis('R', row_num, relative_row);
            let col_part = format_axis('C', col_num, relative_col);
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
