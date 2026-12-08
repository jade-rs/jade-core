use chrono::{Datelike, NaiveDate};

use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    formatter::dates::{convert_to_serial_number, from_excel_date},
    model::Model,
};

fn last_day_of_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            // Gregorian leap-year rule
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

// ---------------------------------------------------------------------------
// ACCRINT day-count helpers
//
// Port of the ACCRINT algorithm as implemented in the
// `ExcelFinancialFunctions` library (bonds.fs / daycountbasis.fs)
// See https://github.com/fsprojects/ExcelFinancialFunctions
// ---------------------------------------------------------------------------

fn acc_is_last_day(d: NaiveDate) -> bool {
    d.day() == last_day_of_month(d.year(), d.month())
}

// .NET DateTime.AddMonths semantics: shift the month, clamping the
// day-of-month to the last day of the target month when it overflows
// (e.g. Jan 31 + 1 month = Feb 28).
fn acc_add_months(d: NaiveDate, n: i32) -> Result<NaiveDate, String> {
    let total = d.year() * 12 + (d.month() as i32 - 1) + n;
    let y = total.div_euclid(12);
    let m = (total.rem_euclid(12) + 1) as u32;
    let day = d.day().min(last_day_of_month(y, m));
    NaiveDate::from_ymd_opt(y, m, day).ok_or_else(|| "Invalid date".to_string())
}

// EFF `changeMonth`: AddMonths, then optionally snap to the last day of the
// target month. `return_last_day` is fixed for the whole coupon schedule
// (= whether `first_interest` is an end-of-month date).
fn acc_change_month(d: NaiveDate, n: i32, return_last_day: bool) -> Result<NaiveDate, String> {
    let nd = acc_add_months(d, n)?;
    if return_last_day {
        NaiveDate::from_ymd_opt(
            nd.year(),
            nd.month(),
            last_day_of_month(nd.year(), nd.month()),
        )
        .ok_or_else(|| "Invalid date".to_string())
    } else {
        Ok(nd)
    }
}

fn acc_days(after: NaiveDate, before: NaiveDate) -> f64 {
    (after - before).num_days() as f64
}

fn acc_date_diff_360(sd: i32, sm: i32, sy: i32, ed: i32, em: i32, ey: i32) -> f64 {
    ((ey - sy) * 360 + (em - sm) * 30 + (ed - sd)) as f64
}

// US (NASD) 30/360 day count, basis 0 and the denominator convention of the
// Actual/360 basis. `modify_both` selects Excel's `ModifyBothDates` variant.
fn acc_date_diff_360_us(start: NaiveDate, end: NaiveDate, modify_both: bool) -> f64 {
    acc_date_diff_360_us_parts(
        (start.year(), start.month(), start.day()),
        (end.year(), end.month(), end.day()),
        modify_both,
    )
}

pub(super) fn acc_date_diff_360_us_parts(
    (sy, sm, sd): (i32, u32, u32),
    (ey, em, ed): (i32, u32, u32),
    modify_both: bool,
) -> f64 {
    let start_last_feb = sm == 2 && sd == last_day_of_month(sy, sm);
    let end_last_feb = em == 2 && ed == last_day_of_month(ey, em);
    let (mut sd, mut ed) = (sd as i32, ed as i32);
    if end_last_feb && (start_last_feb || modify_both) {
        ed = 30;
    }
    if ed == 31 && (sd >= 30 || modify_both) {
        ed = 30;
    }
    if sd == 31 {
        sd = 30;
    }
    if start_last_feb {
        sd = 30;
    }
    acc_date_diff_360(sd, sm as i32, sy, ed, em as i32, ey)
}

// European 30/360 day count, basis 4.
fn acc_date_diff_360_eu(start: NaiveDate, end: NaiveDate) -> f64 {
    let sd = if start.day() == 31 {
        30
    } else {
        start.day() as i32
    };
    let ed = if end.day() == 31 {
        30
    } else {
        end.day() as i32
    };
    acc_date_diff_360(
        sd,
        start.month() as i32,
        start.year(),
        ed,
        end.month() as i32,
        end.year(),
    )
}

// Excel's Actual/365 denominator convention (basis 3).
fn acc_date_diff_365(start: NaiveDate, end: NaiveDate) -> Result<f64, String> {
    let sd = if start.day() > 28 && start.month() == 2 {
        28
    } else {
        start.day()
    };
    let ed = if end.day() > 28 && end.month() == 2 {
        28
    } else {
        end.day()
    };
    let startd = NaiveDate::from_ymd_opt(start.year(), start.month(), sd)
        .ok_or_else(|| "Invalid date".to_string())?;
    let endd = NaiveDate::from_ymd_opt(end.year(), end.month(), ed)
        .ok_or_else(|| "Invalid date".to_string())?;
    Ok(((end.year() - start.year()) * 365) as f64 + acc_days(endd, startd))
}

// EFF `findPcdNcd`: step coupon boundaries from `start` by `num_months` until
// `end` is reached, returning (front, trailing) at the stopping point.
fn acc_find_pcd_ncd(
    start: NaiveDate,
    end: NaiveDate,
    num_months: i32,
    return_last: bool,
) -> Result<(NaiveDate, NaiveDate), String> {
    let mut front = start;
    let mut trailing = end;
    loop {
        let stop = if num_months > 0 {
            front >= end
        } else {
            front <= end
        };
        if stop {
            return Ok((front, trailing));
        }
        trailing = front;
        front = acc_change_month(front, num_months, return_last)?;
        // The next coupon must fit in Excel's calendar even if settlement does.
        if front.year() > 9999 {
            return Err("Coupon date exceeds Excel's supported year range".into());
        }
    }
}

// EFF `DaysBetween` for a given basis. `numerator` selects the numerator vs
// denominator convention used by the Actual/360 and Actual/365 bases.
pub(super) fn acc_days_between(
    start: NaiveDate,
    end: NaiveDate,
    numerator: bool,
    basis: i32,
) -> Result<f64, String> {
    let days = match basis {
        0 => acc_date_diff_360_us(start, end, false),
        4 => acc_date_diff_360_eu(start, end),
        2 => {
            if numerator {
                acc_days(end, start)
            } else {
                acc_date_diff_360_us(start, end, false)
            }
        }
        3 => {
            if numerator {
                acc_days(end, start)
            } else {
                acc_date_diff_365(start, end)?
            }
        }
        _ => acc_days(end, start), // Actual/Actual (basis 1)
    };
    Ok(days)
}

// EFF `CoupDays`: the normal length of a coupon period. For Actual/Actual it
// is the actual length of the period bracketing `settl`, anchored on `mat`.
fn acc_coup_days(settl: NaiveDate, mat: NaiveDate, freq: i32, basis: i32) -> Result<f64, String> {
    let coup_days = match basis {
        0 | 2 | 4 => 360.0 / freq as f64,
        3 => 365.0 / freq as f64,
        _ => {
            let num_months = -(12 / freq);
            let (pcd, ncd) = acc_find_pcd_ncd(mat, settl, num_months, acc_is_last_day(mat))?;
            acc_days(ncd, pcd)
        }
    };
    Ok(coup_days)
}

// ACCRINT
//
// Accrued interest = par * rate / frequency * Σ contributionᵢ, summed over the
// quasi-coupon periods spanned by the accrual interval. The schedule is anchored
// on `first_interest` and stepped by 12/frequency months. The settlement (last)
// period contributes a prorated slice; each earlier full period contributes
// `calc_method` (1 for the default issue→settlement, 0 for
// first_interest→settlement); the issue-stub period contributes its own prorated
// slice.
#[allow(clippy::too_many_arguments)]
fn compute_accrint(
    issue: NaiveDate,
    first_interest: NaiveDate,
    first_interest_serial: i64,
    settlement: NaiveDate,
    settlement_serial: i64,
    rate: f64,
    par: f64,
    frequency: i32,
    basis: i32,
    calc_method: bool,
) -> Result<f64, String> {
    let num_months = 12 / frequency;
    let freq = frequency as f64;
    let end_month_bond = acc_is_last_day(first_interest);
    let calc = if calc_method { 1.0 } else { 0.0 };

    // Regular coupon period [reg_pcd, first_interest]; its length is the
    // denominator used for the settlement slice.
    let reg_pcd = acc_change_month(first_interest, -num_months, end_month_bond)?;
    let minimum_serial = crate::date_system::minimum_serial();
    let reg_pcd_is_valid = convert_to_serial_number(reg_pcd) >= minimum_serial;
    // Coupon date immediately before settlement. When settlement is past
    // first_interest (only meaningful for the default calc_method) walk the
    // schedule forward to find it; otherwise it is the regular coupon start.
    let pcd = if settlement_serial > first_interest_serial && calc_method {
        acc_find_pcd_ncd(first_interest, settlement, num_months, end_month_bond)?.1
    } else {
        if !reg_pcd_is_valid {
            return Err("Previous coupon date precedes Excel's calendar".into());
        }
        reg_pcd
    };

    let first_date = if issue > pcd { issue } else { pcd };
    let days0 = acc_days_between(first_date, settlement, true, basis)?;
    let coup_days0 = if basis == 1 && !reg_pcd_is_valid {
        // Excel measures this forward coupon from serial zero.
        first_interest_serial as f64
    } else {
        acc_coup_days(reg_pcd, first_interest, frequency, basis)?
    };
    let mut acc = days0 / coup_days0;

    // Walk coupon periods backward from `pcd` toward `issue`.
    let mut front = pcd;
    while front > issue {
        let period_end = front;
        front = acc_change_month(front, -num_months, end_month_bond)?;
        if convert_to_serial_number(front) < minimum_serial {
            return Ok(0.0);
        }
        let period_start = front;
        if issue <= period_start {
            // Full coupon period inside the accrual span.
            acc += calc;
        } else {
            // The issue falls inside this period (the issue stub).
            let numerator = if basis == 0 {
                acc_date_diff_360_us(issue, period_end, false)
            } else {
                acc_days_between(issue, period_end, true, basis)?
            };
            // Actual/360 uses the US 30/360 convention for the full stub period.
            let denominator = if matches!(basis, 0 | 2) {
                acc_date_diff_360_us(period_start, period_end, true)
            } else if basis == 3 {
                365.0 / freq
            } else {
                acc_days_between(period_start, period_end, false, basis)?
            };
            acc += numerator / denominator;
        }
    }

    Ok(par * rate / freq * acc)
}

impl<'a> Model<'a> {
    // ACCRINT(issue, first_interest, settlement, rate, par, frequency, [basis], [calc_method])
    //
    // Canonical specification: Mayle, *Standard Securities Calculation Methods*
    // (SIA / SIFMA), generalized by the Microsoft DAX `ACCRINT` documentation:
    //
    //   AI = par * (rate / frequency) * Σᵢ (Aᵢ / NLᵢ),  i = 1..NC
    //
    // where the sum runs over the NC quasi-coupon periods spanned by the
    // accrual interval. For each period i, `Aᵢ` is the number of accrued
    // days that fall inside the period under the given day-count basis,
    // and `NLᵢ` is the normal length of the period under the same basis.
    //
    // The quasi-coupon period boundaries are derived by walking backward
    // from `first_interest` (= Mayle's `CPNDT_1`, the first coupon date
    // after settlement) at intervals of 12/frequency months, snapped to
    // the end of the month when first_interest is itself an end-of-month
    // date. The walk stops once the period containing the accrual start
    // is reached.
    //
    // `calc_method` selects the accrual start:
    //   - TRUE  (default): accrue from `issue` to `settlement`
    //   - FALSE          : accrue from `first_interest` to `settlement`
    //
    // Boundary case: when `settlement` coincides with a coupon boundary
    // (issue = settlement, or accrual reduces to zero days), return 0.
    // The `issue >= settlement` case still errors per the MS spec.
    pub(crate) fn fn_accrint(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(6..=8).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let issue_serial = match self.get_accrued_interest_date(&args[0], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let first_interest_serial = match self.get_accrued_interest_date(&args[1], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let settlement_serial = match self.get_accrued_interest_date(&args[2], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let rate = match self.get_accrued_interest_number(&args[3], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let par = match &args[4] {
            Node::EmptyArgKind => 1000.0,
            node => match self.get_accrued_interest_number(node, cell) {
                Ok(f) => f,
                Err(s) => return s,
            },
        };
        let frequency = match self.get_accrued_interest_number(&args[5], cell) {
            Ok(f) => f.floor() as i32,
            Err(s) => return s,
        };
        let basis = match args.get(6) {
            None | Some(Node::EmptyArgKind) => 0,
            Some(node) => match self.get_accrued_interest_number(node, cell) {
                Ok(f) => f.floor() as i32,
                Err(s) => return s,
            },
        };
        let calc_method = match args.get(7) {
            None | Some(Node::EmptyArgKind) => true,
            Some(node) => match self.get_accrint_calc_method(node, cell) {
                Ok(method) => method,
                Err(error) => return error,
            },
        };
        if rate <= 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "rate must be > 0".to_string());
        }
        if par <= 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "par must be > 0".to_string());
        }
        if !matches!(frequency, 1 | 2 | 4) {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "frequency must be 1, 2, or 4".to_string(),
            );
        }
        if !(0..=4).contains(&basis) {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "basis must be between 0 and 4".to_string(),
            );
        }
        if issue_serial >= settlement_serial {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "issue must be before settlement".to_string(),
            );
        }

        // Excel applies the workbook epoch again when looking up coupon dates.
        let calendar_offset =
            i64::from(crate::date_system::base() - crate::constants::EXCEL_DATE_BASE);
        let issue_serial = issue_serial + calendar_offset;
        let first_interest_serial = first_interest_serial + calendar_offset;
        let settlement_serial = settlement_serial + calendar_offset;
        if [issue_serial, first_interest_serial, settlement_serial].contains(&0) {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Expected a positive coupon date".into(),
            );
        }
        let issue = match from_excel_date(issue_serial) {
            Ok(d) => d,
            Err(e) => return CalcResult::new_error(Error::NUM, cell, e),
        };
        let first_interest = match from_excel_date(first_interest_serial) {
            Ok(d) => d,
            Err(e) => return CalcResult::new_error(Error::NUM, cell, e),
        };
        let settlement = match from_excel_date(settlement_serial) {
            Ok(d) => d,
            Err(e) => return CalcResult::new_error(Error::NUM, cell, e),
        };

        match compute_accrint(
            issue,
            first_interest,
            first_interest_serial,
            settlement,
            settlement_serial,
            rate,
            par,
            frequency,
            basis,
            calc_method,
        ) {
            Ok(value) => CalcResult::Number(value),
            Err(e) => CalcResult::new_error(Error::NUM, cell, e),
        }
    }

    fn get_accrint_calc_method(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<bool, CalcResult> {
        let value = match self.evaluate_node_in_context(node, cell) {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            value => value,
        };
        if matches!(value, CalcResult::String(_)) {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected numeric or logical calc_method".into(),
            ));
        }
        self.cast_to_bool(value, cell)
    }
}
