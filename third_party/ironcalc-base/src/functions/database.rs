#[cfg(target_arch = "wasm32")]
use regex_lite as regex;

use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{stringify::to_english_string, Node},
        token::{get_error_by_english_name, get_error_by_name, Error},
        types::{CellReferenceIndex, CellReferenceRC},
    },
    formatter::format::parse_formatted_number,
    Model,
};

use super::{
    statistical::variance::Dispersion,
    util::{compare_values, from_wildcard_to_regex, result_matches_regex},
};

struct DatabaseCriteria {
    first: CellReferenceIndex,
    last_row: i32,
    columns: Vec<(i32, Option<i32>)>,
}

impl<'a> Model<'a> {
    // =DAVERAGE(database, field, criteria)
    pub(crate) fn fn_daverage(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let (db_left, db_right) = match self.get_reference(&args[0], cell) {
            Ok(r) => (r.left, r.right),
            Err(e) => return e,
        };

        let field_col = match self.resolve_db_field_column(db_left, db_right, &args[1], cell) {
            Ok(c) => c,
            Err(e) => return e,
        };

        let criteria = match self.prepare_database_criteria(db_left, db_right, &args[2], cell) {
            Ok(criteria) => criteria,
            Err(e) => return e,
        };

        if db_right.row <= db_left.row {
            // no data rows
            return CalcResult::Error {
                error: Error::VALUE,
                origin: cell,
                message: "No data rows in database".to_string(),
            };
        }

        let mut sum = 0.0f64;
        let mut count = 0usize;

        let mut row = db_left.row + 1; // skip header
        while row <= db_right.row {
            if self.db_row_matches_criteria(db_left, row, &criteria, cell) {
                let v = self.evaluate_cell(CellReferenceIndex {
                    sheet: db_left.sheet,
                    row,
                    column: field_col,
                });
                if v.is_error() {
                    return v;
                }
                if let CalcResult::Number(n) = v {
                    if n.is_finite() {
                        sum += n;
                        count += 1;
                    }
                }
            }
            row += 1;
        }

        if count == 0 {
            return CalcResult::Error {
                error: Error::DIV,
                origin: cell,
                message: "No numeric values matched criteria".to_string(),
            };
        }

        CalcResult::Number(sum / count as f64)
    }

    // =DCOUNT(database, field, criteria)
    // Counts numeric entries in the field for rows that match criteria
    pub(crate) fn fn_dcount(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let (db_left, db_right) = match self.get_reference(&args[0], cell) {
            Ok(r) => (r.left, r.right),
            Err(e) => return e,
        };

        let field_col = if matches!(args[1], Node::EmptyArgKind) {
            None
        } else {
            match self.resolve_db_field_column(db_left, db_right, &args[1], cell) {
                Ok(c) => Some(c),
                Err(e) => return e,
            }
        };

        let criteria = match self.prepare_database_criteria(db_left, db_right, &args[2], cell) {
            Ok(criteria) => criteria,
            Err(e) => return e,
        };

        if db_right.row <= db_left.row {
            // no data rows
            return CalcResult::Error {
                error: Error::VALUE,
                origin: cell,
                message: "No data rows in database".to_string(),
            };
        }

        let mut count = 0usize;
        let mut row = db_left.row + 1; // skip header
        while row <= db_right.row {
            if self.db_row_matches_criteria(db_left, row, &criteria, cell)
                && field_col.is_none_or(|column| {
                    matches!(
                        self.evaluate_cell(CellReferenceIndex {
                            sheet: db_left.sheet,
                            row,
                            column,
                        }),
                        CalcResult::Number(_)
                    )
                })
            {
                count += 1;
            }
            row += 1;
        }

        CalcResult::Number(count as f64)
    }

    // =DGET(database, field, criteria)
    // Returns the (single) field value for the unique matching row
    pub(crate) fn fn_dget(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let (db_left, db_right) = match self.get_reference(&args[0], cell) {
            Ok(r) => (r.left, r.right),
            Err(e) => return e,
        };

        let field_col = match self.resolve_db_field_column(db_left, db_right, &args[1], cell) {
            Ok(c) => c,
            Err(e) => return e,
        };

        let criteria = match self.prepare_database_criteria(db_left, db_right, &args[2], cell) {
            Ok(criteria) => criteria,
            Err(e) => return e,
        };

        if db_right.row <= db_left.row {
            // no data rows
            return CalcResult::Error {
                error: Error::VALUE,
                origin: cell,
                message: "No data rows in database".to_string(),
            };
        }

        let mut result: Option<CalcResult> = None;
        let mut matches = 0usize;

        let mut row = db_left.row + 1;
        while row <= db_right.row {
            if self.db_row_matches_criteria(db_left, row, &criteria, cell) {
                matches += 1;
                if matches > 1 {
                    return CalcResult::Error {
                        error: Error::NUM,
                        origin: cell,
                        message: "More than one matching record".to_string(),
                    };
                }
                result = Some(self.evaluate_cell(CellReferenceIndex {
                    sheet: db_left.sheet,
                    row,
                    column: field_col,
                }));
            }
            row += 1;
        }

        match result {
            None | Some(CalcResult::EmptyCell | CalcResult::EmptyArg) => CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected one matching record with data in the selected field".to_string(),
            ),
            Some(v) => v,
        }
    }

    // =DMAX(database, field, criteria)
    pub(crate) fn fn_dmax(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.db_extreme(args, cell, true)
    }

    // =DMIN(database, field, criteria)
    pub(crate) fn fn_dmin(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.db_extreme(args, cell, false)
    }

    // =DSUM(database, field, criteria)
    pub(crate) fn fn_dsum(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let (db_left, db_right) = match self.get_reference(&args[0], cell) {
            Ok(r) => (r.left, r.right),
            Err(e) => return e,
        };

        let field_col = match self.resolve_db_field_column(db_left, db_right, &args[1], cell) {
            Ok(c) => c,
            Err(e) => return e,
        };

        let criteria = match self.prepare_database_criteria(db_left, db_right, &args[2], cell) {
            Ok(criteria) => criteria,
            Err(e) => return e,
        };

        if db_right.row <= db_left.row {
            // no data rows
            return CalcResult::Error {
                error: Error::VALUE,
                origin: cell,
                message: "No data rows in database".to_string(),
            };
        }

        let mut sum = 0.0;

        // skip header
        let mut row = db_left.row + 1;
        while row <= db_right.row {
            if self.db_row_matches_criteria(db_left, row, &criteria, cell) {
                let v = self.evaluate_cell(CellReferenceIndex {
                    sheet: db_left.sheet,
                    row,
                    column: field_col,
                });
                if v.is_error() {
                    return v;
                }
                if let CalcResult::Number(n) = v {
                    if n.is_finite() {
                        sum += n;
                    }
                }
            }
            row += 1;
        }

        CalcResult::Number(sum)
    }

    // =DCOUNTA(database, field, criteria)
    // Counts non-empty entries (any type) in the field for rows that match criteria
    pub(crate) fn fn_dcounta(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let (db_left, db_right) = match self.get_reference(&args[0], cell) {
            Ok(r) => (r.left, r.right),
            Err(e) => return e,
        };

        let field_col = if matches!(args[1], Node::EmptyArgKind) {
            None
        } else {
            match self.resolve_db_field_column(db_left, db_right, &args[1], cell) {
                Ok(c) => Some(c),
                Err(e) => return e,
            }
        };

        let criteria = match self.prepare_database_criteria(db_left, db_right, &args[2], cell) {
            Ok(criteria) => criteria,
            Err(e) => return e,
        };

        if db_right.row <= db_left.row {
            // no data rows
            return CalcResult::Error {
                error: Error::VALUE,
                origin: cell,
                message: "No data rows in database".to_string(),
            };
        }

        let mut count = 0;
        for row in (db_left.row + 1)..=db_right.row {
            if self.db_row_matches_criteria(db_left, row, &criteria, cell)
                && field_col.is_none_or(|column| {
                    !matches!(
                        self.evaluate_cell(CellReferenceIndex {
                            sheet: db_left.sheet,
                            row,
                            column,
                        }),
                        CalcResult::EmptyCell | CalcResult::EmptyArg
                    )
                })
            {
                count += 1;
            }
        }

        CalcResult::Number(count as f64)
    }

    // =DPRODUCT(database, field, criteria)
    pub(crate) fn fn_dproduct(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let (db_left, db_right) = match self.get_reference(&args[0], cell) {
            Ok(r) => (r.left, r.right),
            Err(e) => return e,
        };

        let field_col = match self.resolve_db_field_column(db_left, db_right, &args[1], cell) {
            Ok(c) => c,
            Err(e) => return e,
        };

        let criteria = match self.prepare_database_criteria(db_left, db_right, &args[2], cell) {
            Ok(criteria) => criteria,
            Err(e) => return e,
        };

        if db_right.row <= db_left.row {
            // no data rows
            return CalcResult::Error {
                error: Error::VALUE,
                origin: cell,
                message: "No data rows in database".to_string(),
            };
        }

        let mut product = 1.0f64;
        let mut has_numeric = false;

        let mut row = db_left.row + 1; // skip header
        while row <= db_right.row {
            if self.db_row_matches_criteria(db_left, row, &criteria, cell) {
                let v = self.evaluate_cell(CellReferenceIndex {
                    sheet: db_left.sheet,
                    row,
                    column: field_col,
                });
                if v.is_error() {
                    return v;
                }
                if let CalcResult::Number(n) = v {
                    if n.is_finite() {
                        product *= n;
                        has_numeric = true;
                    }
                }
            }
            row += 1;
        }

        // Excel returns 0 when no rows / no numeric values match for DPRODUCT
        if has_numeric {
            CalcResult::Number(product)
        } else {
            CalcResult::Number(0.0)
        }
    }

    fn db_numeric_stats(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> Result<Dispersion, CalcResult> {
        if args.len() != 3 {
            return Err(CalcResult::new_args_number_error(cell));
        }

        let (db_left, db_right) = {
            let r = self.get_reference(&args[0], cell)?;
            (r.left, r.right)
        };

        let field_col = self.resolve_db_field_column(db_left, db_right, &args[1], cell)?;

        let criteria = self.prepare_database_criteria(db_left, db_right, &args[2], cell)?;

        if db_right.row <= db_left.row {
            // no data rows
            return Err(CalcResult::Error {
                error: Error::VALUE,
                origin: cell,
                message: "No data rows in database".to_string(),
            });
        }

        let mut stats = Dispersion::default();

        let mut row = db_left.row + 1; // skip header
        while row <= db_right.row {
            if self.db_row_matches_criteria(db_left, row, &criteria, cell) {
                let v = self.evaluate_cell(CellReferenceIndex {
                    sheet: db_left.sheet,
                    row,
                    column: field_col,
                });
                if v.is_error() {
                    return Err(v);
                }
                if let CalcResult::Number(n) = v {
                    if n.is_finite() {
                        stats.add(n);
                    }
                }
            }
            row += 1;
        }

        Ok(stats)
    }

    pub(crate) fn fn_dstdev(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        match self.db_numeric_stats(args, cell) {
            Ok(stats) => stats.finish_database(true, cell, f64::sqrt),
            Err(error) => error,
        }
    }

    pub(crate) fn fn_dvar(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        match self.db_numeric_stats(args, cell) {
            Ok(stats) => stats.finish_database(true, cell, |variance| variance),
            Err(error) => error,
        }
    }

    pub(crate) fn fn_dstdevp(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        match self.db_numeric_stats(args, cell) {
            Ok(stats) => stats.finish_database(false, cell, f64::sqrt),
            Err(error) => error,
        }
    }

    pub(crate) fn fn_dvarp(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        match self.db_numeric_stats(args, cell) {
            Ok(stats) => stats.finish_database(false, cell, |variance| variance),
            Err(error) => error,
        }
    }

    /// Resolve the "field" (2nd arg) to an absolute column index (i32) within the sheet.
    /// Field can be a number (1-based index) or a header name (case-insensitive).
    /// Returns the absolute column index, not a 1-based offset within the database range.
    fn resolve_db_field_column(
        &mut self,
        db_left: CellReferenceIndex,
        db_right: CellReferenceIndex,
        field_arg: &Node,
        cell: CellReferenceIndex,
    ) -> Result<i32, CalcResult> {
        let field_column_name = match self.evaluate_node_in_context(field_arg, cell) {
            CalcResult::String(s) => s.to_lowercase(),
            CalcResult::Number(index) => {
                let index = index.floor() as i32;
                if index < 1 || index > db_right.column - db_left.column + 1 {
                    return Err(CalcResult::Error {
                        error: Error::VALUE,
                        origin: cell,
                        message: "Field index out of range".to_string(),
                    });
                }
                return Ok(db_left.column + index - 1);
            }
            CalcResult::Boolean(b) => {
                return if b {
                    Ok(db_left.column)
                } else {
                    // Index 0 is out of range
                    Err(CalcResult::Error {
                        error: Error::VALUE,
                        origin: cell,
                        message: "Invalid field specifier".to_string(),
                    })
                };
            }
            error @ CalcResult::Error { .. } => {
                return Err(error);
            }
            CalcResult::Range { .. }
            | CalcResult::ReferenceUnion(_)
            | CalcResult::EmptyCell
            | CalcResult::EmptyArg => {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Expected a field number or header name".to_string(),
                ));
            }
            CalcResult::Array(_) | CalcResult::Lambda(_) => {
                return Err(CalcResult::Error {
                    error: Error::NIMPL,
                    origin: cell,
                    message: "Arrays not supported yet".to_string(),
                })
            }
        };

        // We search in the database a column whose header matches field_column_name
        for column in db_left.column..=db_right.column {
            let v = self.evaluate_cell(CellReferenceIndex {
                sheet: db_left.sheet,
                row: db_left.row,
                column,
            });
            match &v {
                CalcResult::String(s) => {
                    if s.to_lowercase() == field_column_name {
                        return Ok(column);
                    }
                }
                CalcResult::Number(n) => {
                    if field_column_name == n.to_string() {
                        return Ok(column);
                    }
                }
                CalcResult::Boolean(b) => {
                    if field_column_name == b.to_string() {
                        return Ok(column);
                    }
                }
                CalcResult::Error { .. }
                | CalcResult::Range { .. }
                | CalcResult::ReferenceUnion(_)
                | CalcResult::EmptyCell
                | CalcResult::EmptyArg
                | CalcResult::Array(_)
                | CalcResult::Lambda(_) => {}
            }
        }

        Err(CalcResult::Error {
            error: Error::VALUE,
            origin: cell,
            message: "Field header not found".to_string(),
        })
    }

    fn prepare_database_criteria(
        &mut self,
        db_left: CellReferenceIndex,
        db_right: CellReferenceIndex,
        arg: &Node,
        cell: CellReferenceIndex,
    ) -> Result<DatabaseCriteria, CalcResult> {
        let reference = self.get_reference(arg, cell)?;
        if reference.right.row <= reference.left.row {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Criteria require a header and at least one row".to_string(),
            ));
        }

        let mut database_columns = std::collections::HashMap::new();
        for column in db_left.column..=db_right.column {
            let header = CellReferenceIndex { column, ..db_left };
            let value = self.evaluate_cell(header);
            if let Ok(name) = self.cast_to_string(value, header) {
                database_columns
                    .entry(name.to_lowercase())
                    .or_insert(column);
            }
        }

        let first = reference.left;
        let columns = (first.column..=reference.right.column)
            .map(|column| {
                let header = CellReferenceIndex { column, ..first };
                let value = self.evaluate_cell(header);
                let field = self.cast_to_string(value, header).ok().and_then(|name| {
                    if name.is_empty() {
                        None
                    } else {
                        database_columns.get(&name.to_lowercase()).copied()
                    }
                });
                (column, field)
            })
            .collect();
        Ok(DatabaseCriteria {
            first,
            last_row: reference.right.row,
            columns,
        })
    }

    fn db_row_matches_criteria(
        &mut self,
        db_left: CellReferenceIndex,
        row: i32,
        criteria: &DatabaseCriteria,
        caller: CellReferenceIndex,
    ) -> bool {
        let row_offset = row - db_left.row - 1;
        (criteria.first.row + 1..=criteria.last_row).any(|criteria_row| {
            criteria.columns.iter().all(|&(column, database_column)| {
                let source = CellReferenceIndex {
                    row: criteria_row,
                    column,
                    ..criteria.first
                };
                if let Some(column) = database_column {
                    let condition = self.evaluate_cell(source);
                    if matches!(condition, CalcResult::EmptyCell | CalcResult::EmptyArg) {
                        return true;
                    }
                    let value = self.evaluate_cell(CellReferenceIndex {
                        row,
                        column,
                        ..db_left
                    });
                    self.criteria_cell_matches(&value, &condition)
                } else {
                    let condition = self.evaluate_database_predicate(source, row_offset, caller);
                    match condition {
                        CalcResult::EmptyCell | CalcResult::EmptyArg => true,
                        CalcResult::Boolean(value) => value,
                        CalcResult::Number(value) => value != 0.0,
                        CalcResult::String(value) => value.eq_ignore_ascii_case("TRUE"),
                        _ => false,
                    }
                }
            })
        })
    }

    fn evaluate_database_predicate(
        &mut self,
        source: CellReferenceIndex,
        row_offset: i32,
        caller: CellReferenceIndex,
    ) -> CalcResult {
        if row_offset == 0 {
            return self.evaluate_cell(source);
        }
        let Ok(worksheet) = self.workbook.worksheet(source.sheet) else {
            return CalcResult::EmptyCell;
        };
        let Some(index) = worksheet
            .cell(source.row, source.column)
            .and_then(|cell| cell.get_formula())
        else {
            return self.evaluate_cell(source);
        };
        let Some((node, _)) = self.parsed_formulas[source.sheet as usize].get(index as usize)
        else {
            return self.evaluate_cell(source);
        };
        let mut context = CellReferenceRC {
            sheet: worksheet.get_name(),
            row: source.row + row_offset,
            column: source.column,
        };
        // Shift relative references while functions such as ROW still see the criteria cell.
        let formula = to_english_string(node, &context);
        context.row = source.row;
        let node = self.parse_internal_formula(&formula, &context);
        let support_start = self.support.get(&source).map_or(0, Vec::len);
        let value = self.evaluate_node_in_context(&node, source);
        if source != caller {
            if let Some(shifted_reads) = self
                .support
                .get(&source)
                .and_then(|support| support.get(support_start..))
                .filter(|reads| !reads.is_empty())
            {
                let shifted_reads = shifted_reads.to_vec();
                self.support
                    .entry(caller)
                    .or_default()
                    .extend(shifted_reads);
            }
        }
        value
    }

    /// Implements Excel-like criteria matching for a single value.
    /// Supports prefixes: <>, >=, <=, >, <, = ; wildcards * and ? for string equals.
    fn criteria_cell_matches(&self, db_val: &CalcResult, crit_cell: &CalcResult) -> bool {
        // Convert the criteria cell to a string for operator parsing if possible,
        // otherwise fall back to equality via compare_values.

        let criteria = match crit_cell {
            CalcResult::String(s) => s.as_str(),
            CalcResult::Number(n) => {
                // treat as equality with number
                return super::util::result_is_equal_to_number(db_val, *n, self.locale);
            }
            CalcResult::Boolean(b) => {
                // check equality with boolean
                return match db_val {
                    CalcResult::Boolean(v) => *v == *b,
                    _ => false,
                };
            }
            CalcResult::EmptyCell | CalcResult::EmptyArg => "",
            CalcResult::Error { error, .. } => {
                return matches!(db_val, CalcResult::Error { error: value, .. } if value == error);
            }
            CalcResult::Range { .. }
            | CalcResult::ReferenceUnion(_)
            | CalcResult::Array(_)
            | CalcResult::Lambda(_) => return false,
        };

        let (op, criteria) = ["<>", ">=", "<=", ">", "<", "="]
            .iter()
            .find_map(|&op| criteria.strip_prefix(op).map(|text| (op, text)))
            .unwrap_or(("", criteria));
        if criteria.is_empty() && matches!(op, "=" | "<>") {
            let blank = matches!(db_val, CalcResult::EmptyCell | CalcResult::EmptyArg);
            return blank == (op == "=");
        }

        let boolean = if criteria.eq_ignore_ascii_case("TRUE") {
            Some(true)
        } else if criteria.eq_ignore_ascii_case("FALSE") {
            Some(false)
        } else {
            None
        };
        if let Some(target) = boolean {
            let CalcResult::Boolean(value) = db_val else {
                return op == "<>";
            };
            return match op {
                "<>" => *value != target,
                ">" => *value && !target,
                ">=" => *value || !target,
                "<" => !*value && target,
                "<=" => !*value || target,
                _ => *value == target,
            };
        }
        if criteria.starts_with('#') && matches!(op, "" | "=" | "<>") {
            let name = criteria.to_uppercase();
            if let Some(target) =
                get_error_by_name(&name, self.language).or_else(|| get_error_by_english_name(&name))
            {
                let equal = matches!(db_val, CalcResult::Error { error, .. } if *error == target);
                return equal != (op == "<>");
            }
        }

        let formatted_number = parse_formatted_number(criteria, &[], self.locale);

        match op {
            ">" | ">=" | "<" | "<=" => {
                if let Ok((t, _)) = formatted_number {
                    // numeric comparison
                    if let CalcResult::Number(n) = db_val {
                        match op {
                            ">" => *n > t,
                            ">=" => *n >= t,
                            "<" => *n < t,
                            "<=" => *n <= t,
                            _ => false,
                        }
                    } else {
                        false
                    }
                } else {
                    // string comparison (case-insensitive) using compare_values semantics
                    let rhs = CalcResult::String(criteria.to_lowercase());
                    let CalcResult::String(text) = db_val else {
                        return false;
                    };
                    let lhs = CalcResult::String(text.to_lowercase());
                    let c = compare_values(&lhs, &rhs);
                    match op {
                        ">" => c > 0,
                        ">=" => c >= 0,
                        "<" => c < 0,
                        "<=" => c <= 0,
                        _ => false,
                    }
                }
            }
            "<>" => {
                // not equal (with wildcard semantics for strings)
                // If rhs has wildcards and db_val is string, do regex; else use compare_values != 0
                if let CalcResult::String(s) = db_val {
                    if criteria.contains('*') || criteria.contains('?') {
                        if let Ok(re) = from_wildcard_to_regex(&criteria.to_lowercase(), true) {
                            return !result_matches_regex(
                                &CalcResult::String(s.to_lowercase()),
                                &re,
                            );
                        }
                    }
                }
                if let Ok((number, _)) = formatted_number {
                    return super::util::result_is_not_equal_to_number(db_val, number);
                }
                let rhs = CalcResult::String(criteria.to_lowercase());
                let lhs = match db_val {
                    CalcResult::String(s) => CalcResult::String(s.to_lowercase()),
                    x => x.clone(),
                };
                compare_values(&lhs, &rhs) != 0
            }
            _ => {
                // equality. For strings, support wildcards (*, ?)
                if let Ok((n, _)) = formatted_number {
                    // numeric equals
                    super::util::result_is_equal_to_number(db_val, n, self.locale)
                } else {
                    match db_val {
                        CalcResult::String(text) => {
                            let text = text.to_lowercase();
                            let criterion = criteria.to_lowercase();
                            if criterion.contains('*') || criterion.contains('?') {
                                let pattern = if op.is_empty() {
                                    regex::Regex::new(&format!(
                                        "^{}",
                                        super::util::wildcard_regex_pattern(&criterion, false)
                                    ))
                                } else {
                                    from_wildcard_to_regex(&criterion, true)
                                };
                                if let Ok(pattern) = pattern {
                                    return pattern.is_match(&text);
                                }
                            }
                            if op.is_empty() {
                                text.starts_with(&criterion)
                            } else {
                                text == criterion
                            }
                        }
                        _ => false,
                    }
                }
            }
        }
    }

    /// Shared implementation for DMAX/DMIN
    fn db_extreme(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        want_max: bool,
    ) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        let (db_left, db_right) = match self.get_reference(&args[0], cell) {
            Ok(r) => (r.left, r.right),
            Err(e) => return e,
        };

        let field_col = match self.resolve_db_field_column(db_left, db_right, &args[1], cell) {
            Ok(c) => c,
            Err(e) => return e,
        };

        let criteria = match self.prepare_database_criteria(db_left, db_right, &args[2], cell) {
            Ok(criteria) => criteria,
            Err(e) => return e,
        };

        if db_right.row <= db_left.row {
            // no data rows
            return CalcResult::Error {
                error: Error::VALUE,
                origin: cell,
                message: "No data rows in database".to_string(),
            };
        }

        let mut best: Option<f64> = None;

        let mut row = db_left.row + 1;
        while row <= db_right.row {
            if self.db_row_matches_criteria(db_left, row, &criteria, cell) {
                let v = self.evaluate_cell(CellReferenceIndex {
                    sheet: db_left.sheet,
                    row,
                    column: field_col,
                });
                if v.is_error() {
                    return v;
                }
                if let CalcResult::Number(value) = v {
                    if value.is_finite() {
                        best = Some(match best {
                            None => value,
                            Some(cur) => {
                                if want_max {
                                    value.max(cur)
                                } else {
                                    value.min(cur)
                                }
                            }
                        });
                    }
                }
            }
            row += 1;
        }

        match best {
            Some(v) => CalcResult::Number(v),
            None => CalcResult::Number(0.0),
        }
    }
}
