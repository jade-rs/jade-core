use chrono::{Datelike, NaiveDate};

use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    formatter::dates::{convert_to_serial_number, from_excel_date},
    model::Model,
};

// Keep serial 60 distinct from February 28 in the 1900 date system. Excel
// counts it when measuring elapsed days and reads it as February 29 for
// 30/360, while generated coupons use Gregorian month lengths.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct AccrualDate {
    serial: i64,
    date: NaiveDate,
}

impl AccrualDate {
    fn from_serial(serial: i64) -> Result<Self, String> {
        let date = from_excel_date(serial)?;
        Ok(Self { serial, date })
    }

    fn day(self) -> u32 {
        if self.serial == 60 && !crate::date_system::is_1904() {
            29
        } else {
            self.date.day()
        }
    }

    fn parts(self) -> (i32, u32, u32) {
        (self.date.year(), self.date.month(), self.day())
    }
}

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

fn acc_is_last_day(d: AccrualDate) -> bool {
    let (year, month, day) = d.parts();
    day == last_day_of_month(year, month)
}

// Shift the coupon month, clamping the day to the Gregorian end of month.
// An end-of-month anchor also snaps each generated coupon to month end.
fn acc_change_month(d: AccrualDate, n: i32, return_last_day: bool) -> Result<AccrualDate, String> {
    let (year, month, day) = d.parts();
    let total = year * 12 + (month as i32 - 1) + n;
    let year = total.div_euclid(12);
    let month = (total.rem_euclid(12) + 1) as u32;
    let last = last_day_of_month(year, month);
    let day = if return_last_day { last } else { day.min(last) };
    let date =
        NaiveDate::from_ymd_opt(year, month, day).ok_or_else(|| "Invalid date".to_string())?;
    let serial = i64::from(convert_to_serial_number(date));
    Ok(AccrualDate { serial, date })
}

fn acc_days(after: AccrualDate, before: AccrualDate) -> f64 {
    (after.serial - before.serial) as f64
}

fn acc_date_diff_360(sd: i32, sm: i32, sy: i32, ed: i32, em: i32, ey: i32) -> f64 {
    ((ey - sy) * 360 + (em - sm) * 30 + (ed - sd)) as f64
}

// US (NASD) 30/360 day count, basis 0 and the denominator convention of the
// Actual/360 basis. `modify_both` selects Excel's `ModifyBothDates` variant.
fn acc_date_diff_360_us(start: AccrualDate, end: AccrualDate, modify_both: bool) -> f64 {
    acc_date_diff_360_us_parts(start.parts(), end.parts(), modify_both)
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
fn acc_date_diff_360_eu(start: AccrualDate, end: AccrualDate) -> f64 {
    let (sy, sm, sd) = start.parts();
    let (ey, em, ed) = end.parts();
    acc_date_diff_360(
        sd.min(30) as i32,
        sm as i32,
        sy,
        ed.min(30) as i32,
        em as i32,
        ey,
    )
}

// EFF `findPcdNcd`: step coupon boundaries from `start` by `num_months` until
// `end` is reached, returning (front, trailing) at the stopping point.
fn acc_find_pcd_ncd(
    start: AccrualDate,
    end: AccrualDate,
    num_months: i32,
    return_last: bool,
) -> Result<(AccrualDate, AccrualDate), String> {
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
        if front.date.year() > 9999 {
            return Err("Coupon date exceeds Excel's supported year range".into());
        }
    }
}

// The Actual/360 and Actual/365 denominators are handled at the call site.
fn acc_days_between(start: AccrualDate, end: AccrualDate, basis: i32) -> f64 {
    match basis {
        0 => acc_date_diff_360_us(start, end, false),
        4 => acc_date_diff_360_eu(start, end),
        _ => acc_days(end, start),
    }
}

// EFF `CoupDays`: the normal length of a coupon period. For Actual/Actual it
// is the actual length of the period bracketing `settl`, anchored on `mat`.
fn acc_coup_days(
    settl: AccrualDate,
    mat: AccrualDate,
    freq: i32,
    basis: i32,
) -> Result<f64, String> {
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
    issue: AccrualDate,
    first_interest: AccrualDate,
    settlement: AccrualDate,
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
    let minimum_serial = i64::from(crate::date_system::minimum_serial());
    let reg_pcd_is_valid = reg_pcd.serial >= minimum_serial;
    // Coupon date immediately before settlement. When settlement is past
    // first_interest (only meaningful for the default calc_method) walk the
    // schedule forward to find it; otherwise it is the regular coupon start.
    let pcd = if settlement > first_interest && calc_method {
        acc_find_pcd_ncd(first_interest, settlement, num_months, end_month_bond)?.1
    } else {
        if !reg_pcd_is_valid {
            return Err("Previous coupon date precedes Excel's calendar".into());
        }
        reg_pcd
    };

    let first_date = if issue > pcd { issue } else { pcd };
    let days0 = acc_days_between(first_date, settlement, basis);
    let coup_days0 = if basis == 1 && !reg_pcd_is_valid {
        // Excel measures this forward coupon from serial zero.
        first_interest.serial as f64
    } else {
        acc_coup_days(reg_pcd, first_interest, frequency, basis)?
    };
    let mut acc = days0 / coup_days0;

    // Walk coupon periods backward from `pcd` toward `issue`.
    let mut front = pcd;
    while front > issue {
        let period_end = front;
        front = acc_change_month(front, -num_months, end_month_bond)?;
        if front.serial < minimum_serial {
            return Ok(0.0);
        }
        let period_start = front;
        if issue <= period_start {
            // Full coupon period inside the accrual span.
            acc += calc;
        } else {
            // The issue falls inside this period (the issue stub).
            let numerator = acc_days_between(issue, period_end, basis);
            // Actual/360 uses the US 30/360 convention for the full stub period.
            let denominator = if matches!(basis, 0 | 2) {
                acc_date_diff_360_us(period_start, period_end, true)
            } else if basis == 3 {
                365.0 / freq
            } else {
                acc_days_between(period_start, period_end, basis)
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
        let issue = match AccrualDate::from_serial(issue_serial) {
            Ok(d) => d,
            Err(e) => return CalcResult::new_error(Error::NUM, cell, e),
        };
        let first_interest = match AccrualDate::from_serial(first_interest_serial) {
            Ok(d) => d,
            Err(e) => return CalcResult::new_error(Error::NUM, cell, e),
        };
        let settlement = match AccrualDate::from_serial(settlement_serial) {
            Ok(d) => d,
            Err(e) => return CalcResult::new_error(Error::NUM, cell, e),
        };

        match compute_accrint(
            issue,
            first_interest,
            settlement,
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
