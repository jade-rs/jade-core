use chrono::Datelike;

use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    formatter::dates::from_excel_date,
    model::Model,
};

use super::super::date_and_time::{days360_eu, excel_serial_to_ymd};
use super::accrint::acc_date_diff_360_us_parts;

struct AmorArguments {
    cost: f64,
    first_fraction: f64,
    salvage: f64,
    period: f64,
    rate: f64,
}

// ---------------------------------------------------------------------------
// VDB / AMORDEGRC / AMORLINC
//
// Port of the depreciation calculations as implemented in the
// `ExcelFinancialFunctions` library (depreciation.fs).
// See https://github.com/fsprojects/ExcelFinancialFunctions
// ---------------------------------------------------------------------------

enum VdbMethod {
    DecliningOnly,
    Switchable,
    StraightLine(f64),
}

fn vdb_annual_depreciation(
    book_value: f64,
    remaining: f64,
    life: f64,
    rate: f64,
    method: &mut VdbMethod,
) -> f64 {
    if let VdbMethod::StraightLine(annual) = *method {
        return annual;
    }
    let declining = book_value * rate.min(1.0);
    let linear = remaining / life;
    // Keep declining balance in a partial final period if the uncapped charge exceeds the balance.
    if matches!(method, VdbMethod::Switchable)
        && linear > declining
        && (life >= 1.0 || book_value * rate <= remaining)
    {
        *method = VdbMethod::StraightLine(linear);
        linear
    } else {
        declining.min(remaining)
    }
}

fn vdb_schedule(
    cost: f64,
    salvage: f64,
    life: f64,
    period: f64,
    rate: f64,
    method: &mut VdbMethod,
) -> (f64, f64) {
    let mut book_value = cost;
    let mut total = 0.0;
    for index in 0..period.ceil() as i64 {
        let start = index as f64;
        let remaining = book_value - salvage;
        if remaining <= 0.0 {
            break;
        }

        let depreciation =
            vdb_annual_depreciation(book_value, remaining, life - start, rate, method);
        if matches!(method, VdbMethod::StraightLine(_)) {
            let amount = depreciation * (period - start);
            return (book_value - amount, total + amount);
        }
        if depreciation == 0.0 {
            break;
        }
        let amount = depreciation * (period - start).min(1.0);
        book_value -= amount;
        total += amount;
    }
    (book_value, total)
}

fn vdb_depr_between(
    cost: f64,
    salvage: f64,
    life: f64,
    start_period: f64,
    end_period: f64,
    factor: f64,
    straight_line: bool,
) -> f64 {
    let remaining = cost - salvage;
    if remaining < 0.0 {
        // A window starting in the first period can carry at most one correction.
        return if straight_line && start_period < 1.0 {
            remaining * (end_period - start_period).min(1.0)
        } else {
            0.0
        };
    }
    if straight_line && life < 1.0 {
        return (remaining / life) * (end_period - start_period);
    }

    let rate = factor / life;
    if !straight_line {
        let mut method = VdbMethod::DecliningOnly;
        let (_, previous) = vdb_schedule(cost, salvage, life, start_period, rate, &mut method);
        let (_, through_end) = vdb_schedule(cost, salvage, life, end_period, rate, &mut method);
        return through_end - previous;
    }

    // The fractional part of the starting period precedes whole periods in the prefix.
    // This can change the book value and remaining life at the straight-line switch.
    let whole_periods = start_period.floor();
    let fraction = start_period - whole_periods;
    let mut method = VdbMethod::Switchable;
    let initial_depreciation = if fraction > 0.0 {
        let annual = vdb_annual_depreciation(cost, remaining, life, rate, &mut method);
        (annual * fraction).min(remaining)
    } else {
        0.0
    };
    let (book_at_start, _) = vdb_schedule(
        cost - initial_depreciation,
        salvage,
        life - fraction,
        whole_periods,
        rate,
        &mut method,
    );
    let (_, depreciation) = vdb_schedule(
        book_at_start,
        salvage,
        life - start_period,
        end_period - start_period,
        rate,
        &mut method,
    );
    depreciation
}

// `db`: fixed-declining-balance depreciation for a single `period`.
pub(super) fn db_depreciation(cost: f64, salvage: f64, life: f64, period: f64, month: f64) -> f64 {
    // The depreciation rate, rounded to three decimal places.
    let rate = ((1.0 - (salvage / cost).powf(1.0 / life)) * 1000.0).round() / 1000.0;
    let int_period = period.trunc() as i64;
    let int_life = life.trunc() as i64;

    // With a life below one period, period 1 is the terminal partial period.
    let mut accumulated = cost * rate * month / 12.0;
    if int_period < 1 || (int_period == 1 && int_life > 0) {
        return accumulated;
    }
    // Accumulate the declining balance through the period before the one asked.
    for _ in 2..int_period {
        accumulated += (cost - accumulated) * rate;
    }
    if int_period - 1 == int_life {
        (cost - accumulated) * rate * (12.0 - month) / 12.0
    } else {
        (cost - accumulated) * rate
    }
}

// `ddb`: double-declining-balance depreciation for a single `period`.
// (see LibreOffice's `ScGetDDB`)
pub(super) fn ddb_depreciation(cost: f64, salvage: f64, period: f64, rate: f64) -> f64 {
    // Excel special-cases a fractional period in (0, 1), treating it as period 1
    // (`period` is already guaranteed > 0 by the caller's validation).
    let period = if period < 1.0 { 1.0 } else { period };

    // Excel flushes a subnormal rate before applying it to the book value.
    if rate.is_subnormal() {
        return 0.0;
    }
    let old_value = if rate >= 1.0 {
        if period == 1.0 {
            cost
        } else {
            0.0
        }
    } else {
        cost * (1.0 - rate).powf(period - 1.0)
    };
    // Apply the rate directly to avoid subtracting nearly equal book values.
    let depreciation = old_value * rate;
    if !depreciation.is_finite() {
        return depreciation;
    }
    depreciation.min(old_value - salvage).max(0.0)
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn amor_calendar_date(serial: i64) -> Option<(i32, u32, u32)> {
    if crate::date_system::is_1904() {
        // The AMOR calculations use calendar components one day ahead in the 1904 system.
        let date = from_excel_date(serial).ok()?.succ_opt()?;
        Some((date.year(), date.month(), date.day()))
    } else {
        excel_serial_to_ymd(serial)
    }
}

fn amor_first_period_fraction(purchase: i64, first: i64, basis: i32) -> Option<f64> {
    let start = amor_calendar_date(purchase)?;
    let end = amor_calendar_date(first)?;
    let epoch_offset = crate::date_system::base() - crate::constants::EXCEL_DATE_BASE;
    let calculation_max = i64::from(crate::date_system::maximum_serial() - epoch_offset);
    // Excel applies the active date bound after shifting the serial to the 1900 epoch.
    if basis == 1 && purchase > calculation_max {
        return None;
    }
    if first > calculation_max {
        return Some(0.0);
    }
    let fraction = match basis {
        0 => acc_date_diff_360_us_parts(start, end, false) / 360.0,
        4 => days360_eu(start, end) / 360.0,
        _ => {
            let leap_day = |(year, month, day)| is_leap_year(year) && month == 2 && day == 29;
            // Basis 1 and 3 count serial days and treat a real February 29 as February 28.
            let days = first - i64::from(leap_day(end)) - purchase + i64::from(leap_day(start));
            let days_in_year = if basis == 1 && is_leap_year(start.0) {
                366.0
            } else {
                365.0
            };
            days as f64 / days_in_year
        }
    };
    Some(fraction)
}

// `firstDeprLinc`: depreciation of the (possibly partial) first period and the
// resulting asset life. Returns `(first_depreciation, asset_life)`.
fn amor_first_depr_linc(
    cost: f64,
    first_fraction: f64,
    salvage: f64,
    rate: f64,
    ass_life: f64,
) -> (f64, f64) {
    let first_depr_temp = first_fraction * rate * cost;
    let first_depr = if first_depr_temp == 0.0 {
        cost * rate
    } else {
        first_depr_temp
    };
    let asset_life = if first_depr_temp == 0.0 {
        ass_life
    } else {
        ass_life + 1.0
    };
    let avail_depr = cost - salvage;
    if first_depr > avail_depr {
        (avail_depr, asset_life)
    } else {
        (first_depr, asset_life)
    }
}

fn amor_linc(cost: f64, first_fraction: f64, salvage: f64, period: f64, rate: f64) -> f64 {
    let asset_life_temp = (1.0 / rate).ceil();
    if cost == salvage || period > asset_life_temp {
        return 0.0;
    }
    let (first_depr, _) =
        amor_first_depr_linc(cost, first_fraction, salvage, rate, asset_life_temp);
    if period == 0.0 {
        return first_depr;
    }
    // findDepr: clamp the constant `rate * cost` depreciation to whatever is
    // still available, period after period.
    let mut depr = rate * cost;
    let mut avail = cost - salvage - first_depr;
    let mut counted = 1.0;
    while counted <= period {
        if depr > avail {
            depr = avail;
        }
        let avail_temp = avail - depr;
        avail = if avail_temp < 0.0 { 0.0 } else { avail_temp };
        counted += 1.0;
    }
    depr
}

// Depreciation coefficient as a function of asset life (in years).
fn amor_depr_coeff(asset_life: f64) -> f64 {
    if (3.0..=4.0).contains(&asset_life) {
        1.5
    } else if (5.0..=6.0).contains(&asset_life) {
        2.0
    } else if asset_life > 6.0 {
        2.5
    } else {
        1.0
    }
}

fn amor_are_equal(x: f64, y: f64) -> bool {
    (x - y).abs() < 0.0001
}

// `round excelComplaint`: pre-round to 13 significant digits (Excel's internal
// precision) then round to the nearest integer, ties away from zero.
fn amor_round(x: f64) -> f64 {
    let k = (x * 1e13).round() / 1e13;
    k.round()
}

fn amor_degrc(cost: f64, first_fraction: f64, salvage: f64, period: f64, rate: f64) -> f64 {
    let ass_life = (1.0 / rate).ceil();
    if cost == salvage || period > ass_life {
        return 0.0;
    }
    let depr_coeff = amor_depr_coeff(ass_life);
    let depr_r = rate * depr_coeff;
    let (first_depr_linc, asset_life) =
        amor_first_depr_linc(cost, first_fraction, salvage, depr_r, ass_life);
    let first_depr = amor_round(first_depr_linc);
    if period == 0.0 {
        return first_depr;
    }
    let mut counted = 1.0;
    let mut depr = 0.0;
    let mut depr_rate = depr_r;
    let mut remain_cost = cost - first_depr;
    while counted <= period {
        counted += 1.0;
        let calc_t = asset_life - counted;
        let depr_temp = if amor_are_equal(calc_t, 2.0) {
            remain_cost * 0.5
        } else {
            depr_rate * remain_cost
        };
        if amor_are_equal(calc_t, 2.0) {
            depr_rate = 1.0;
        }
        depr = if remain_cost < salvage {
            if remain_cost - salvage < 0.0 {
                0.0
            } else {
                remain_cost - salvage
            }
        } else {
            depr_temp
        };
        remain_cost -= depr;
    }
    amor_round(depr)
}

impl<'a> Model<'a> {
    // VDB(cost, salvage, life, start_period, end_period, [factor], [no_switch])
    //
    // Variable declining balance depreciation between `start_period` and
    // `end_period`. By default (no_switch = FALSE) the calculation switches to
    // straight-line depreciation when that is more advantageous; passing
    // no_switch = TRUE keeps it on declining balance throughout.
    pub(crate) fn fn_vdb(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(5..=7).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let cost = match self.get_formatted_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let salvage = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let life = match self.get_formatted_argument_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let start_period = match self.get_formatted_argument_number(&args[3], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let end_period = match self.get_formatted_argument_number(&args[4], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let factor = if arg_count > 5 {
            match self.get_formatted_argument_number(&args[5], cell) {
                Ok(f) => f,
                Err(s) => return s,
            }
        } else {
            2.0
        };
        // no_switch defaults to FALSE => switch to straight line.
        let no_switch = if arg_count > 6 {
            match self.get_boolean(&args[6], cell) {
                Ok(value) => value,
                Err(s) => return s,
            }
        } else {
            false
        };
        if cost < 0.0
            || salvage < 0.0
            || life < 0.0
            || factor < 0.0
            || start_period < 0.0
            || start_period > life
            || end_period > life
            || start_period > end_period
        {
            return CalcResult::new_error(Error::NUM, cell, "invalid parameters".to_string());
        }
        if life == 0.0 {
            return CalcResult::new_error(Error::DIV, cell, "Zero useful life".to_string());
        }
        if start_period == end_period {
            return CalcResult::Number(0.0);
        }
        let straight_line = !no_switch;
        let result = vdb_depr_between(
            cost,
            salvage,
            life,
            start_period,
            end_period,
            factor,
            straight_line,
        );
        CalcResult::Number(result)
    }

    fn amor_arguments(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> Result<AmorArguments, CalcResult> {
        if !(6..=7).contains(&args.len()) {
            return Err(CalcResult::new_args_number_error(cell));
        }
        let mut values = [0.0; 7];
        for (index, arg) in args.iter().enumerate() {
            let argument = self.evaluate_node_in_context(arg, cell);
            if matches!(argument, CalcResult::EmptyArg) && index < 6 {
                return Err(CalcResult::new_error(
                    Error::NA,
                    cell,
                    "Missing argument".into(),
                ));
            }
            if matches!(argument, CalcResult::Boolean(_)) {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Expecting number".into(),
                ));
            }
            values[index] = self.cast_to_number_with_finite_text(argument, cell)?;
        }
        let [cost, purchase, first, salvage, period, rate, basis] = values;
        let date_purchased = purchase.floor() as i64;
        let first_period = first.floor() as i64;
        if cost <= 0.0
            || salvage < 0.0
            || salvage > cost
            || period < 0.0
            || rate <= 0.0
            || date_purchased > first_period
        {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid depreciation arguments".into(),
            ));
        }
        if !(0.0..5.0).contains(&basis) || basis.trunc() == 2.0 {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid basis".into(),
            ));
        }
        let first_fraction = amor_first_period_fraction(date_purchased, first_period, basis as i32)
            .ok_or_else(|| {
                CalcResult::new_error(Error::NUM, cell, "Invalid depreciation date".into())
            })?;
        Ok(AmorArguments {
            cost,
            first_fraction,
            salvage,
            period,
            rate,
        })
    }

    // AMORLINC(cost, date_purchased, first_period, salvage, period, rate, [basis])
    //
    // French linear depreciation: a (possibly prorated) first period followed
    // by a constant `rate * cost` charge each subsequent period.
    pub(crate) fn fn_amorlinc(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let values = match self.amor_arguments(args, cell) {
            Ok(values) => values,
            Err(error) => return error,
        };
        CalcResult::Number(amor_linc(
            values.cost,
            values.first_fraction,
            values.salvage,
            values.period,
            values.rate,
        ))
    }

    // AMORDEGRC(cost, date_purchased, first_period, salvage, period, rate, [basis])
    //
    // French degressive depreciation: like AMORLINC but the rate is scaled by a
    // coefficient that depends on the asset life and the result of each period
    // is rounded to the nearest integer.
    pub(crate) fn fn_amordegrc(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let values = match self.amor_arguments(args, cell) {
            Ok(values) => values,
            Err(error) => return error,
        };
        if (1.0 / values.rate).ceil() < 3.0 {
            return CalcResult::new_error(Error::NUM, cell, "Asset life is too short".into());
        }
        CalcResult::Number(amor_degrc(
            values.cost,
            values.first_fraction,
            values.salvage,
            values.period,
            values.rate,
        ))
    }
}
