use super::lookup_and_reference::array_node_to_calc_result;
use crate::formatter::format::{parse_conversion_number_text, parse_mixed_fraction_text};
use crate::tz::Tz;
use chrono::DateTime;
use chrono::Datelike;
use chrono::Months;
use chrono::NaiveDateTime;
use chrono::NaiveTime;
use chrono::Timelike;
use std::borrow::Cow;

const SECONDS_PER_DAY: i32 = 86_400;
const SECONDS_PER_DAY_F64: f64 = SECONDS_PER_DAY as f64;

fn date_formula_serial([year, month, day]: [f64; 3]) -> Option<i32> {
    // Excel applies the year bounds after taking the low 31 bits of the
    // signed integer year. A cast also reproduces its observed saturation.
    let mut year = (year.floor() as i32) & i32::MAX;
    if year > 9999 {
        return None;
    }
    if year < 1900 {
        year += 1900;
    }

    let month = month.floor() as i64;
    if !(-32767..=32766).contains(&month) {
        return None;
    }
    let month_index = i64::from(year) * 12 + month - 1;
    let month_year = i32::try_from(month_index.div_euclid(12)).ok()?;
    let month_of_year = month_index.rem_euclid(12) as u32 + 1;
    let month_start = date_to_serial_number(1, month_of_year, month_year).ok()?;
    let maximum = crate::date_system::maximum_serial();
    if !(crate::date_system::minimum_serial()..=maximum).contains(&month_start) {
        return None;
    }

    let day = day.floor();
    let day = if (i16::MIN as f64..=i16::MAX as f64).contains(&day) {
        day as i32
    } else {
        i32::from(i16::MAX)
    };
    // Work in Excel serials so a rollover can land on the fictional 29 February 1900.
    let serial = month_start.checked_add(day.checked_sub(1)?)?;
    (0..=maximum).contains(&serial).then_some(serial)
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0) && (year % 100 != 0 || year % 400 == 0)
}

fn last_day_of_feb(year: i32) -> u32 {
    if is_leap_year(year) {
        29
    } else {
        28
    }
}

// Maps a date serial number (date part only) to the Excel (year, month, day) it
// represents, replicating Excel's fictional 29 February 1900 (the "1900
// leap-year bug") so DAYS360 matches Excel for early-1900 serials. Returns
// `None` when the serial is outside `0..=MAXIMUM_DATE_SERIAL_NUMBER`, which Excel
// reports as `#NUM!`.
pub(super) fn excel_serial_to_ymd(serial: i64) -> Option<(i32, u32, u32)> {
    if crate::date_system::is_1904() {
        let date = from_excel_date(serial).ok()?;
        return Some((date.year(), date.month(), date.day()));
    }
    if !(0..=crate::date_system::maximum_serial() as i64).contains(&serial) {
        return None;
    }
    // Excel renders serial 0 as "0 January 1900"; DAYS360 reads it as day 0 of
    // January 1900 (not 31 December 1899), which is what makes it antisymmetric.
    if serial == 0 {
        return Some((1900, 1, 0));
    }
    // Excel's non-existent 29 February 1900 (serial 60).
    if serial == 60 {
        return Some((1900, 2, 29));
    }
    let date = if serial < 60 {
        // Below the fictional leap day Excel counts serial 1 as 1900-01-01, so
        // serial N is N days after 1899-12-31 (serial 0).
        let base = chrono::NaiveDate::from_ymd_opt(1899, 12, 31)?;
        base + chrono::Duration::days(serial)
    } else {
        // From 1900-03-01 (serial 61) onwards IronCalc's serials match Excel.
        from_excel_date(serial).ok()?
    };
    Some((date.year(), date.month(), date.day()))
}

// DAYS360 and WEEKDAY round the time to the nearest second before taking the date.
fn rounded_calendar_serial(raw: f64) -> i64 {
    // Keep an out-of-range negative date below serial zero after rounding.
    if raw < 0.0 {
        return raw.floor() as i64;
    }
    ((raw * SECONDS_PER_DAY_F64).round() / SECONDS_PER_DAY_F64).floor() as i64
}

// Days d1→d2 via the US (NASD) 30/360 convention, as used by the worksheet
// DAYS360 function. Note this differs from the bond 30/360 (`days_30_360_us`):
// DAYS360 only promotes the *start* date when it is the last day of February,
// and never adjusts the end date for February (it touches the end date only
// when its day-of-month is literally 31).
fn days360_us(start: (i32, u32, u32), end: (i32, u32, u32)) -> f64 {
    let (y1, m1, day1) = start;
    let (y2, m2, day2) = end;
    let mut day1 = day1 as i32;
    let mut day2 = day2 as i32;

    let february_end = if y1 == 1900 { 29 } else { last_day_of_feb(y1) };
    if day1 == 31 || (m1 == 2 && day1 == february_end as i32) {
        day1 = 30;
    }
    if day2 == 31 && day1 == 30 {
        day2 = 30;
    }
    (360 * (y2 - y1) + 30 * (m2 as i32 - m1 as i32) + (day2 - day1)) as f64
}

// Days d1→d2 via the European 30/360 convention used by DAYS360 (method = TRUE):
// any day-of-month equal to 31 becomes 30, with no February handling.
pub(super) fn days360_eu(start: (i32, u32, u32), end: (i32, u32, u32)) -> f64 {
    let (y1, m1, day1) = start;
    let (y2, m2, day2) = end;
    let day1 = (day1 as i32).min(30);
    let day2 = (day2 as i32).min(30);
    (360 * (y2 - y1) + 30 * (m2 as i32 - m1 as i32) + (day2 - day1)) as f64
}

fn is_valid_calendar_serial(serial: i64) -> bool {
    (0..=i64::from(crate::date_system::maximum_serial())).contains(&serial)
}

/// Returns the weekday index of an Excel serial, with Monday at index zero.
fn serial_weekday(serial: i64) -> usize {
    // The 1900 calendar counts the fictitious February 29 as its own weekday.
    // Its serial zero is a Saturday. Serial zero in the 1904 calendar is a Friday.
    let offset = if crate::date_system::is_1904() { 4 } else { 5 };
    (serial + offset).rem_euclid(7) as usize
}

fn iso_week_number(serial: i64) -> Result<f64, Error> {
    if !is_valid_calendar_serial(serial) {
        return Err(Error::NUM);
    }
    let date = if !crate::date_system::is_1904() && serial < 61 {
        // ISO week boundaries follow the weekday sequence that includes serial 60.
        let january_first = chrono::NaiveDate::from_ymd_opt(1900, 1, 1).ok_or(Error::NUM)?;
        january_first + chrono::Duration::days(serial - 2)
    } else {
        from_excel_date(serial).map_err(|_| Error::NUM)?
    };
    Ok(f64::from(date.iso_week().week()))
}

/// Maps a Monday-based weekday index to the requested WEEKDAY numbering.
fn weekday_number(weekday: usize, return_type: i32) -> Result<f64, Error> {
    let num = match return_type {
        1 => (weekday + 1) % 7 + 1,
        2 => weekday + 1,
        3 => weekday,
        11..=17 => {
            let start = (return_type - 11) as usize;
            (weekday + 7 - start) % 7 + 1
        }
        _ => return Err(Error::NUM),
    };
    Ok(num as f64)
}

// ---------------------------------------------------------------------------
// Helper macros to eliminate boilerplate in date/time component extraction
// functions (DAY, MONTH, YEAR, HOUR, MINUTE, SECOND).
// ---------------------------------------------------------------------------

// Generate DAY / MONTH / YEAR helpers – simply convert the serial number to a
// NaiveDate and return the requested component as a number.
macro_rules! date_part_fn {
    ($name:ident, $part:tt) => {
        pub(crate) fn $name(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
            if args.len() != 1 {
                return CalcResult::new_args_number_error(cell);
            }
            self.apply_number_unary_with_coercion(
                &args[0],
                cell,
                true,
                |model, value, cell| model.cast_to_formatted_argument_number(&value, cell),
                |serial| {
                    if !serial.is_finite() || serial < 0.0 {
                        return Err(Error::NUM);
                    }
                    excel_serial_to_ymd(rounded_calendar_serial(serial))
                        .map(|ymd| ymd.$part as f64)
                        .ok_or(Error::NUM)
                },
            )
        }
    };
}

// Generate HOUR / MINUTE / SECOND helpers – extract the desired component from
// a day-fraction value. We pass an extraction closure so each helper can keep
// its own formula while sharing the surrounding boilerplate.
macro_rules! time_part_fn {
    ($name:ident, $extract:expr) => {
        pub(crate) fn $name(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
            if args.len() != 1 {
                return CalcResult::new_args_number_error(cell);
            }
            self.map_scalar_arguments_with_references(args, cell, true, |model, values, _| {
                let normalized = match &values[0] {
                    CalcResult::String(text) if !text.is_ascii() && text.contains([':', '：']) => {
                        Some(CalcResult::String(super::japanese::to_halfwidth(text)))
                    }
                    _ => None,
                };
                let value = normalized.as_ref().unwrap_or(&values[0]);
                let clock = match value {
                    CalcResult::String(text) if !text.starts_with(char::is_whitespace) => {
                        parse_timevalue_clock(text)
                    }
                    _ => None,
                };
                let number =
                    clock.map_or_else(|| model.cast_to_formatted_argument_number(value, cell), Ok);
                let value = match number {
                    Ok(value) => value,
                    Err(error) => return error,
                };
                // Rounding to a whole second can carry the last date past the limit.
                let maximum = f64::from(crate::date_system::maximum_serial()) + 1.0
                    - 0.5 / SECONDS_PER_DAY_F64;
                if !(0.0..maximum).contains(&value) {
                    return CalcResult::new_error(Error::NUM, cell, "Invalid time".into());
                }
                CalcResult::Number(($extract)(rounded_seconds_of_day(value)) as f64)
            })
        }
    };
}

use crate::expressions::types::CellReferenceIndex;
use crate::formatter::dates::date_to_serial_number;
use crate::formatter::dates::DATE_OUT_OF_RANGE_MESSAGE;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error,
    formatter::dates::from_excel_date, model::Model,
};

#[derive(Clone, Copy)]
enum HolidayArgument {
    Networkdays,
    NetworkdaysIntl,
    Workday,
}

#[derive(Debug, Clone, Copy)]
enum WeekendPattern {
    SatSun,
    SunMon,
    MonTue,
    TueWed,
    WedThu,
    ThuFri,
    FriSat,
    SunOnly,
    MonOnly,
    TueOnly,
    WedOnly,
    ThuOnly,
    FriOnly,
    SatOnly,
}

impl std::convert::TryFrom<i32> for WeekendPattern {
    type Error = ();
    fn try_from(code: i32) -> Result<Self, Self::Error> {
        Ok(match code {
            1 => Self::SatSun,
            2 => Self::SunMon,
            3 => Self::MonTue,
            4 => Self::TueWed,
            5 => Self::WedThu,
            6 => Self::ThuFri,
            7 => Self::FriSat,
            11 => Self::SunOnly,
            12 => Self::MonOnly,
            13 => Self::TueOnly,
            14 => Self::WedOnly,
            15 => Self::ThuOnly,
            16 => Self::FriOnly,
            17 => Self::SatOnly,
            _ => return Err(()),
        })
    }
}

impl WeekendPattern {
    fn to_mask(self) -> [bool; 7] {
        match self {
            Self::SatSun => [false, false, false, false, false, true, true],
            Self::SunMon => [true, false, false, false, false, false, true],
            Self::MonTue => [true, true, false, false, false, false, false],
            Self::TueWed => [false, true, true, false, false, false, false],
            Self::WedThu => [false, false, true, true, false, false, false],
            Self::ThuFri => [false, false, false, true, true, false, false],
            Self::FriSat => [false, false, false, false, true, true, false],
            Self::SunOnly => [false, false, false, false, false, false, true],
            Self::MonOnly => [true, false, false, false, false, false, false],
            Self::TueOnly => [false, true, false, false, false, false, false],
            Self::WedOnly => [false, false, true, false, false, false, false],
            Self::ThuOnly => [false, false, false, true, false, false, false],
            Self::FriOnly => [false, false, false, false, true, false, false],
            Self::SatOnly => [false, false, false, false, false, true, false],
        }
    }
}

fn parse_time_string(text: &str) -> Option<f64> {
    let text = text.trim();

    // First, try custom parsing for edge cases like "24:00:00", "23:60:00", "23:59:60"
    // that need normalization to match Excel behavior
    if let Some(time_fraction) = parse_time_with_normalization(text) {
        return Some(time_fraction);
    }

    // First, try manual parsing for simple "N PM" / "N AM" format (case-insensitive)
    if let Some((hour_str, is_pm)) = parse_simple_am_pm(text) {
        if let Ok(hour) = hour_str.parse::<u32>() {
            if (1..=12).contains(&hour) {
                let hour_24 = if is_pm {
                    if hour == 12 {
                        12
                    } else {
                        hour + 12
                    }
                } else if hour == 12 {
                    0
                } else {
                    hour
                };
                let time = NaiveTime::from_hms_opt(hour_24, 0, 0)?;
                return Some(time.num_seconds_from_midnight() as f64 / SECONDS_PER_DAY_F64);
            }
        }
    }

    // Standard patterns
    let patterns_time = ["%H:%M:%S", "%H:%M", "%I:%M %p", "%I %p", "%I:%M:%S %p"];
    for p in patterns_time {
        if let Ok(t) = NaiveTime::parse_from_str(text, p) {
            return Some(t.num_seconds_from_midnight() as f64 / SECONDS_PER_DAY_F64);
        }
    }

    parse_time_datetime(text)
}

fn parse_time_datetime(text: &str) -> Option<f64> {
    let patterns_dt = [
        // ISO formats
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        // Excel-style date formats with AM/PM
        "%d-%b-%Y %I:%M:%S %p", // "22-Aug-2011 6:35:00 AM"
        "%d-%b-%Y %I:%M %p",    // "22-Aug-2011 6:35 AM"
        "%d-%b-%Y %H:%M:%S",    // "22-Aug-2011 06:35:00"
        "%d-%b-%Y %H:%M",       // "22-Aug-2011 06:35"
        // US date formats with AM/PM
        "%m/%d/%Y %I:%M:%S %p", // "8/22/2011 6:35:00 AM"
        "%m/%d/%Y %I:%M %p",    // "8/22/2011 6:35 AM"
        "%m/%d/%Y %H:%M:%S",    // "8/22/2011 06:35:00"
        "%m/%d/%Y %H:%M",       // "8/22/2011 06:35"
        // European date formats with AM/PM
        "%d/%m/%Y %I:%M:%S %p", // "22/8/2011 6:35:00 AM"
        "%d/%m/%Y %I:%M %p",    // "22/8/2011 6:35 AM"
        "%d/%m/%Y %H:%M:%S",    // "22/8/2011 06:35:00"
        "%d/%m/%Y %H:%M",       // "22/8/2011 06:35"
    ];
    for p in patterns_dt {
        if let Ok(dt) = NaiveDateTime::parse_from_str(text, p) {
            return Some(dt.time().num_seconds_from_midnight() as f64 / SECONDS_PER_DAY_F64);
        }
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(text) {
        return Some(dt.time().num_seconds_from_midnight() as f64 / SECONDS_PER_DAY_F64);
    }
    None
}

fn split_worksheet_date_clock(text: &str) -> Option<(&str, &str)> {
    let clock_head = text
        .split_once(':')
        .map(|(head, _)| head)
        .or_else(|| split_clock_meridiem(text).map(|(clock, _)| clock))?;
    let boundary = clock_head.trim_end().rfind(' ')?;
    let (date, clock) = text.split_at(boundary);
    Some((date.trim_end(), clock.trim_start()))
}

fn rounded_seconds_of_day(serial: f64) -> i64 {
    // Add half a second to the serial before discarding its whole days.
    // Moving the addition across that subtraction changes half-second ties.
    let fraction = (serial + 0.5 / SECONDS_PER_DAY_F64).fract();
    (fraction * SECONDS_PER_DAY_F64) as i64 % i64::from(SECONDS_PER_DAY)
}

fn clock_fields(clock: &str) -> Option<(&str, &str, &str, bool)> {
    // A fractional clock with one colon is minutes and seconds. With two
    // colons the first component is hours, which may extend past midnight.
    let mut components = clock.split(':');
    let first = components.next()?;
    let second = components.next()?;
    match (components.next(), components.next()) {
        (Some(seconds), None) => Some((first, second, seconds, false)),
        (None, None) if second.contains('.') => Some(("0", first, second, true)),
        (None, None) => Some((first, second, "0", false)),
        _ => None,
    }
}

fn parse_component_clock_seconds(clock: &str) -> Option<f64> {
    let (hours, minutes, seconds, elapsed_minutes) = clock_fields(clock)?;
    let hours = hours.parse::<u32>().ok()?;
    let minutes = minutes.parse::<u32>().ok()?;
    if (!elapsed_minutes && minutes >= 60)
        || !seconds
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
    {
        return None;
    }
    let seconds = seconds.parse::<f64>().ok()?;
    if !(0.0..60.0).contains(&seconds) {
        return None;
    }
    let seconds = (seconds * 1000.0).round() / 1000.0;
    Some(f64::from(hours) * 3600.0 + f64::from(minutes) * 60.0 + seconds)
}

// Custom parser that handles time normalization like Excel does
fn parse_time_with_normalization(text: &str) -> Option<f64> {
    // Try to parse H:M:S format with potential overflow values
    let parts: Vec<&str> = text.split(':').collect();

    if parts.len() == 3 {
        // H:M:S format
        if let (Ok(h), Ok(m), Ok(s)) = (
            parts[0].parse::<i32>(),
            parts[1].parse::<i32>(),
            parts[2].parse::<i32>(),
        ) {
            // Only normalize specific edge cases that Excel handles
            // Don't normalize arbitrary large values like 25:00:00
            if should_normalize_time_components(h, m, s) {
                return Some(normalize_time_components(h, m, s));
            }
        }
    } else if parts.len() == 2 {
        // H:M format (assume seconds = 0)
        if let (Ok(h), Ok(m)) = (parts[0].parse::<i32>(), parts[1].parse::<i32>()) {
            // Only normalize specific edge cases
            if should_normalize_time_components(h, m, 0) {
                return Some(normalize_time_components(h, m, 0));
            }
        }
    }

    None
}

// Normalize time components with overflow handling (like Excel)
fn normalize_time_components(hour: i32, minute: i32, second: i32) -> f64 {
    // Convert everything to total seconds
    let mut total_seconds = hour * 3600 + minute * 60 + second;

    // Handle negative values by wrapping around
    if total_seconds < 0 {
        total_seconds = total_seconds.rem_euclid(SECONDS_PER_DAY);
    }

    // Normalize to within a day (0-86399 seconds)
    total_seconds %= SECONDS_PER_DAY;

    // Convert to fraction of a day
    total_seconds as f64 / SECONDS_PER_DAY_F64
}

// Check if time components should be normalized (only specific Excel edge cases)
fn should_normalize_time_components(hour: i32, minute: i32, second: i32) -> bool {
    // Only normalize these specific cases that Excel handles:
    // 1. Hour 24 with valid minutes/seconds
    // 2. Hour 23 with minute 60 (becomes 24:00)
    // 3. Any time with second 60 that normalizes to exactly 24:00

    if hour == 24 && (0..=59).contains(&minute) && (0..=59).contains(&second) {
        return true; // 24:MM:SS -> normalize to next day
    }

    if hour == 23 && minute == 60 && (0..=59).contains(&second) {
        return true; // 23:60:SS -> normalize to 24:00:SS
    }

    if (0..=23).contains(&hour) && (0..=59).contains(&minute) && second == 60 {
        // Check if this normalizes to exactly 24:00:00
        let total_seconds = hour * 3600 + minute * 60 + second;
        return total_seconds == SECONDS_PER_DAY; // Exactly 24:00:00
    }

    false
}

fn split_clock_meridiem(text: &str) -> Option<(&str, bool)> {
    let (clock, suffix) = text.rsplit_once(char::is_whitespace)?;
    let suffix = suffix.strip_suffix('.').unwrap_or(suffix);
    if suffix.eq_ignore_ascii_case("pm") {
        Some((clock.trim_end(), true))
    } else if suffix.eq_ignore_ascii_case("am") {
        Some((clock.trim_end(), false))
    } else {
        None
    }
}

fn parse_simple_am_pm(text: &str) -> Option<(&str, bool)> {
    let (hour_part, is_pm) = split_clock_meridiem(text)?;
    let hour_part = hour_part.trim_start();

    if !hour_part.is_empty() && hour_part.chars().all(|c| c.is_ascii_digit()) {
        return Some((hour_part, is_pm));
    }
    None
}

fn parse_conversion_clock_field(field: &str) -> Option<f64> {
    let field = field.trim_matches(' ');
    let (integer, fraction) = field.split_once('.').unwrap_or((field, ""));
    if integer.is_empty()
        || integer.len() > 4
        || (integer.len() > 2 && integer.starts_with('0'))
        || !integer.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    field.parse().ok()
}

enum ConversionClockContext {
    Standalone,
    Dated,
}

fn elapsed_clock_fields_overflow(hours: f64, minutes: f64, seconds: f64) -> bool {
    (hours >= 24.0 && (minutes >= 60.0 || seconds >= 60.0)) || (minutes >= 60.0 && seconds >= 60.0)
}

fn parse_conversion_clock(clock: &str, context: ConversionClockContext) -> Option<f64> {
    let (clock, meridiem) = match split_clock_meridiem(clock) {
        Some((clock, is_pm)) => (clock, Some(is_pm)),
        None => (clock, None),
    };
    let (hours, minutes, seconds, _) = if meridiem.is_some() && !clock.contains(':') {
        (clock, "0", "0", false)
    } else {
        clock_fields(clock)?
    };
    if hours.contains('.') || (minutes.contains('.') && seconds.contains('.')) {
        return None;
    }
    let integer_fields = !minutes.contains('.') && !seconds.contains('.');
    let mut hours = parse_conversion_clock_field(hours)?;
    let minutes = parse_conversion_clock_field(minutes)?;
    let seconds = parse_conversion_clock_field(seconds)?;
    if let Some(is_pm) = meridiem {
        if hours > 12.0 || minutes >= 60.0 || seconds >= 60.0 {
            return None;
        }
        hours = hours % 12.0 + if is_pm { 12.0 } else { 0.0 };
    } else if matches!(context, ConversionClockContext::Standalone)
        && integer_fields
        && elapsed_clock_fields_overflow(hours, minutes, seconds)
    {
        return None;
    }
    let total_seconds = hours * 3600.0 + minutes * 60.0 + seconds;
    if total_seconds >= 10_000.0 * 3600.0 {
        return None;
    }
    Some((total_seconds * 1000.0).round() / (1000.0 * SECONDS_PER_DAY_F64))
}

pub(super) fn parse_timevalue_clock(text: &str) -> Option<f64> {
    let text = super::japanese::to_halfwidth(text);
    let text = text.trim_matches(' ');
    if text
        .chars()
        .any(|character| character != ' ' && character.is_whitespace())
    {
        return None;
    }
    let (clock, meridiem) = split_clock_meridiem(text)
        .map(|(clock, is_pm)| (clock, Some(is_pm)))
        .unwrap_or((text, None));
    if meridiem.is_some() && clock.ends_with([':', '.']) {
        return None;
    }
    let mut fields = clock.split(':').map(|field| field.trim_matches(' '));
    let first = fields.next()?;
    let second = fields.next();
    let third = fields.next();
    if fields.next().is_some() {
        return None;
    }

    let has_fraction = |field: &str| {
        field
            .split_once('.')
            .is_some_and(|(_, fractional)| !fractional.is_empty())
    };
    let elapsed_minutes =
        matches!((second, third), (Some(field), None | Some("")) if has_fraction(field));
    let (hours, minutes, seconds) = match (second, third) {
        (None, None) if meridiem.is_some() => (first, "0", "0"),
        (Some(field), Some("")) if field.ends_with('.') => return None,
        (Some(second), _) if elapsed_minutes => ("0", first, second),
        (Some(""), None) => (first, "0", "0"),
        (Some(second), third) => (
            first,
            second,
            third.filter(|field| !field.is_empty()).unwrap_or("0"),
        ),
        _ => return None,
    };
    if hours.contains('.') || (minutes.contains('.') && has_fraction(seconds)) {
        return None;
    }
    let minutes_fraction = minutes
        .split_once('.')
        .map(|(_, fraction)| fraction)
        .filter(|fraction| !fraction.is_empty() || !matches!(third, None | Some("")));
    let mut hours = parse_conversion_clock_field(hours)?;
    let mut minutes = parse_conversion_clock_field(minutes)?;
    let mut seconds = parse_conversion_clock_field(seconds)?;
    if let Some(fraction) = minutes_fraction {
        // An explicit seconds field validates the syntax, but the minute fraction supplies the seconds.
        let whole = fraction.parse::<f64>().ok()?;
        seconds = whole + minutes.fract();
        minutes = minutes.trunc();
    }
    if let Some(is_pm) = meridiem {
        if hours > 12.0 || minutes >= 60.0 || seconds >= 60.0 {
            return None;
        }
        hours = hours % 12.0 + if is_pm { 12.0 } else { 0.0 };
    } else if elapsed_clock_fields_overflow(hours, minutes, seconds) {
        return None;
    }
    let seconds = hours * 3600.0 + minutes * 60.0 + seconds;
    Some((seconds * 1000.0).round() / (1000.0 * SECONDS_PER_DAY_F64))
}

fn parse_day_simple(day_str: &str) -> Result<u32, String> {
    let bytes_len = day_str.len();
    if bytes_len == 0 || bytes_len > 2 {
        return Err("Not a valid day".to_string());
    }
    match day_str.parse::<u32>() {
        Ok(y) => Ok(y),
        Err(_) => Err("Not a valid day".to_string()),
    }
}

fn parse_month_simple(month_str: &str) -> Result<u32, String> {
    let bytes_len = month_str.len();
    if bytes_len == 0 {
        return Err("Not a valid month".to_string());
    }
    if bytes_len <= 2 {
        // Numeric month representation. Ensure it is within the valid range 1-12.
        return match month_str.parse::<u32>() {
            Ok(m) if (1..=12).contains(&m) => Ok(m),
            _ => Err("Not a valid month".to_string()),
        };
    }

    // Textual month representations.
    // Use standard 3-letter abbreviations (e.g. "Sep") but also accept the legacy "Sept".
    let month_names_short = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month_names_long = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    if let Some(m) = month_names_short
        .iter()
        .position(|&r| r.eq_ignore_ascii_case(month_str))
    {
        return Ok(m as u32 + 1);
    }
    // Special-case the non-standard abbreviation "Sept" so older inputs still work.
    if month_str.eq_ignore_ascii_case("Sept") {
        return Ok(9);
    }

    if let Some(m) = month_names_long
        .iter()
        .position(|&r| r.eq_ignore_ascii_case(month_str))
    {
        return Ok(m as u32 + 1);
    }
    Err("Not a valid month".to_string())
}

fn parse_year_simple(year_str: &str) -> Result<i32, String> {
    let bytes_len = year_str.len();
    if bytes_len != 2 && bytes_len != 4 {
        return Err("Not a valid year".to_string());
    }
    let y = year_str
        .parse::<i32>()
        .map_err(|_| "Not a valid year".to_string())?;
    if y < 30 && bytes_len == 2 {
        Ok(2000 + y)
    } else if y < 100 && bytes_len == 2 {
        Ok(1900 + y)
    } else {
        Ok(y)
    }
}

fn iso_clock_separator(text: &str) -> Option<usize> {
    text.as_bytes()
        .windows(3)
        .position(|part| part[0].is_ascii_digit() && part[1] == b'T' && part[2].is_ascii_digit())
        .map(|idx| idx + 1)
}

pub(crate) fn parse_datevalue_text(
    value: &str,
    locale: &crate::locale::Locale,
) -> Result<i32, String> {
    // A month name can contain T and dates can contain spaces. Only remove
    // an ISO time separator or the whitespace preceding a clock value.
    let mut date_str = value.trim();
    if let Some(idx) = iso_clock_separator(date_str) {
        date_str = &date_str[..idx];
    }
    if let Some(idx) = date_str.find(':') {
        if let Some(start) = date_str[..idx].rfind(char::is_whitespace) {
            date_str = date_str[..start].trim_end();
        }
    }

    let separator = if date_str.contains('/') {
        '/'
    } else if date_str.contains('-') {
        '-'
    } else if date_str.contains('.') && !date_str.chars().any(char::is_whitespace) {
        '.'
    } else {
        ' '
    };

    let mut parts: Vec<&str> = if separator == ' ' {
        date_str
            .split_whitespace()
            .map(|s| s.trim_end_matches(','))
            .collect()
    } else {
        date_str.split(separator).map(|s| s.trim()).collect()
    };
    if parts.len() != 3 || parts.iter().any(|part| part.starts_with(['+', '-'])) {
        return Err("Not a valid date".to_string());
    }

    // Identify the year: prefer the one that is four-digit numeric, otherwise assume the third part.
    let mut year_idx: usize = 2;
    for (idx, p) in parts.iter().enumerate() {
        if p.len() == 4 && p.chars().all(char::is_numeric) {
            year_idx = idx;
            break;
        }
    }

    let year_str = parts[year_idx];
    // Remove the year from the remaining vector to process day / month.
    parts.remove(year_idx);
    let part1 = parts[0];
    let part2 = parts[1];

    // Helper closures
    let is_numeric = |s: &str| s.chars().all(char::is_numeric);

    // Determine month and day.
    let (month_str, day_str) = if !is_numeric(part1) {
        // textual month in first
        (part1, part2)
    } else if !is_numeric(part2) {
        // textual month in second
        (part2, part1)
    } else {
        // ISO dates are year/month/day; other numeric dates follow the
        // configured regional date order rather than guessing from values.
        if year_idx != 0 && locale.dates.date_formats.short.starts_with('d') {
            (part2, part1)
        } else {
            (part1, part2)
        }
    };

    let day = parse_day_simple(day_str)?;
    let month = locale
        .dates
        .months
        .iter()
        .position(|name| name.to_lowercase() == month_str.to_lowercase())
        .or_else(|| {
            locale
                .dates
                .months_short
                .iter()
                .position(|name| name.to_lowercase() == month_str.to_lowercase())
        })
        .map(|index| index as u32 + 1)
        .map(Ok)
        .unwrap_or_else(|| parse_month_simple(month_str))?;
    let year = parse_year_simple(year_str)?;

    // Excel 1900 leap-year bug: 29-Feb-1900 is treated as serial 60
    if !crate::date_system::is_1904() && year == 1900 && month == 2 && day == 29 {
        return Ok(60);
    }

    match date_to_serial_number(day, month, year) {
        Ok(n)
            if (crate::date_system::minimum_serial()..=crate::date_system::maximum_serial())
                .contains(&n) =>
        {
            Ok(n)
        }
        _ => Err("Not a valid date".to_string()),
    }
}

fn compact_numeric_date(text: &str) -> Cow<'_, str> {
    let mut normalized = String::new();
    let mut start = 0;
    for (at, separator) in text.match_indices(['/', '-']) {
        let left = &text[start..at];
        let right = &text[at + separator.len()..];
        let trimmed_left = left.trim_end_matches(' ');
        let trimmed_right = right.trim_start_matches(' ');
        if (trimmed_left.len() < left.len() || trimmed_right.len() < right.len())
            && trimmed_left.ends_with(|character: char| character.is_ascii_digit())
            && trimmed_right.starts_with(|character: char| character.is_ascii_digit())
        {
            normalized.push_str(trimmed_left);
            normalized.push_str(separator);
            start = text.len() - trimmed_right.len();
        }
    }
    if start == 0 {
        Cow::Borrowed(text)
    } else {
        normalized.push_str(&text[start..]);
        Cow::Owned(normalized)
    }
}

fn parse_holiday_date_text(text: &str, locale: &crate::locale::Locale) -> Option<f64> {
    let words: Vec<_> = text.split_whitespace().collect();
    let (date, clock) = match words.as_slice() {
        [date]
            if !date.contains(':')
                && !date.as_bytes().windows(3).any(|part| {
                    part[0].is_ascii_digit()
                        && matches!(part[1], b'T' | b't')
                        && part[2].is_ascii_digit()
                }) =>
        {
            (date.to_string(), &words[1..])
        }
        [date, clock @ ..]
            if date
                .get(..4)
                .is_some_and(|year| year.bytes().all(|b| b.is_ascii_digit()))
                && date
                    .as_bytes()
                    .get(4)
                    .is_some_and(|b| matches!(b, b'-' | b'/' | b'.'))
                && date
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'/' | b'.')) =>
        {
            (date.to_string(), clock)
        }
        [day, month, year, clock @ ..]
            if day.parse::<u32>().is_ok_and(|day| (1..=31).contains(&day))
                && month.chars().any(char::is_alphabetic)
                && !month.ends_with(',') =>
        {
            (format!("{day} {month} {year}"), clock)
        }
        [month, day, year, clock @ ..]
            if month.chars().any(char::is_alphabetic) && day.ends_with(',') =>
        {
            (format!("{month} {day} {year}"), clock)
        }
        _ => return None,
    };
    validate_holiday_clock(clock)?;
    parse_datevalue_text(&date, locale).ok().map(f64::from)
}

fn validate_holiday_clock(clock: &[&str]) -> Option<()> {
    if clock.is_empty() {
        return Some(());
    }
    let clock = clock.join(" ");
    if parse_time_string(&clock).is_some() {
        return Some(());
    }
    let (time, suffix) = clock.rsplit_once(' ')?;
    let minutes = time.strip_prefix("00:")?;
    if suffix.eq_ignore_ascii_case("AM") {
        parse_time_string(&format!("12:{minutes} AM"))?;
        return Some(());
    }
    None
}

fn parse_holiday_without_year(
    text: &str,
    locale: &crate::locale::Locale,
    timezone: &Tz,
) -> Option<f64> {
    let words: Vec<_> = text.split_whitespace().collect();
    let (first, rest) = words.split_first()?;
    let (date, separator, clock) = if let Some(separator) =
        first.chars().find(|c| matches!(c, '/' | '-'))
    {
        let (_, second) = first.split_once(separator)?;
        if second.contains(['/', '-']) {
            return None;
        }
        (first.to_string(), separator, rest)
    } else {
        let (second, clock) = rest.split_first()?;
        let is_named_date = first.chars().all(char::is_alphabetic) && second.parse::<u32>().is_ok()
            || first.parse::<u32>().is_ok() && second.chars().all(char::is_alphabetic);
        if !is_named_date {
            return None;
        }
        (format!("{first} {second}"), ' ', clock)
    };
    validate_holiday_clock(clock)?;
    let now = crate::tz::excel_serial_for_now(timezone)?;
    let (year, _, _) = excel_serial_to_ymd(now.floor() as i64)?;
    parse_datevalue_text(&format!("{date}{separator}{year}"), locale)
        .ok()
        .map(f64::from)
}

impl<'a> Model<'a> {
    pub(crate) fn conversion_temporal_number(&self, text: &str) -> Option<f64> {
        self.conversion_temporal_number_with_date_offset(text, 0.0)
    }

    pub(crate) fn conversion_temporal_number_with_date_offset(
        &self,
        text: &str,
        date_offset: f64,
    ) -> Option<f64> {
        if text.starts_with(' ')
            || text
                .chars()
                .any(|character| character != ' ' && character.is_whitespace())
        {
            return None;
        }
        let text = text.trim_end_matches(' ');
        if let Some(clock) = parse_conversion_clock(text, ConversionClockContext::Standalone) {
            return Some(clock);
        }

        let clock_head = if let Some(colon) = text.find(':') {
            Some(&text[..colon])
        } else {
            split_clock_meridiem(text).map(|(clock, _)| clock)
        };
        let (date, clock) = if let Some(clock_head) = clock_head {
            let (date, _) = clock_head.trim_end_matches(' ').rsplit_once(' ')?;
            let clock = parse_conversion_clock(
                text[date.len()..].trim_start_matches(' '),
                ConversionClockContext::Dated,
            )?;
            (date.trim_end_matches(' '), Some(clock))
        } else {
            (text, None)
        };
        if date.parse::<f64>().is_ok() {
            return None;
        }

        let date = compact_numeric_date(date);
        let date = date.as_ref();
        let japanese = date.contains('年') && date.contains('月');
        let normalized = if japanese {
            if clock.is_some() {
                return None;
            }
            Some(
                date.trim_end_matches(['月', '日'])
                    .replace(['年', '月'], "/"),
            )
        } else {
            None
        };
        let date = normalized.as_deref().unwrap_or(date);
        let full_month = date
            .split_once(['/', '-'])
            .filter(|(year, month)| {
                year.len() == 4
                    && year.bytes().all(|byte| byte.is_ascii_digit())
                    && (1..=2).contains(&month.len())
                    && month.bytes().all(|byte| byte.is_ascii_digit())
            })
            .map(|(year, month)| format!("{year}/{month}/1"));

        let date = self.worksheet_date_number(full_month.as_deref().unwrap_or(date))?;
        if date < 0.0 || (date == 0.0 && !crate::date_system::is_1904()) {
            return None;
        }
        Some(date + clock.unwrap_or(0.0) + date_offset)
    }

    fn worksheet_date_number(&self, text: &str) -> Option<f64> {
        let text = text.trim();
        if let Ok(number) = text.parse::<f64>() {
            return Some(number);
        }

        let (date, time) = if let Some(colon) = text.find(':') {
            let boundary = text[..colon].rfind(char::is_whitespace)?;
            let (date, clock) = text.split_at(boundary);
            let clock = clock.trim();
            let time = parse_component_clock_seconds(clock)
                .map(|seconds| seconds / SECONDS_PER_DAY_F64)
                .or_else(|| parse_time_string(clock))
                .or_else(|| {
                    validate_holiday_clock(&clock.split_whitespace().collect::<Vec<_>>())
                        .map(|_| 0.0)
                })?;
            (date.trim_end(), time)
        } else {
            (text, 0.0)
        };
        let normalized = date
            .strip_suffix('日')
            .filter(|date| date.contains('年') && date.contains('月'))
            .map(|date| date.replace(['年', '月'], "/"));
        let date = normalized.as_deref().unwrap_or(date);
        if date
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'/' | b'-' | b'.'))
        {
            let mut parts = date.split(['/', '-', '.']);
            let first = parts.next()?;
            if parts.count() >= 2 && (first.len() != 4 || date.contains('.')) {
                return None;
            }
        }
        parse_holiday_date_text(date, self.locale)
            .or_else(|| parse_holiday_without_year(date, self.locale, &self.tz))
            .map(|serial| serial + time)
    }

    fn cast_date_serial(
        &mut self,
        result: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<i64, CalcResult> {
        let number = match result {
            CalcResult::String(text) => self.worksheet_date_number(&text).ok_or_else(|| {
                CalcResult::new_error(Error::VALUE, cell, "Invalid date text".into())
            })?,
            value => self.cast_to_number(value, cell)?,
        };
        let serial = number.floor() as i64;
        if !number.is_finite() || !is_valid_calendar_serial(serial) {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                DATE_OUT_OF_RANGE_MESSAGE.into(),
            ));
        }
        Ok(serial)
    }

    fn cast_date_difference_serial(
        &mut self,
        value: CalcResult,
        trim_leading_spaces: bool,
        cell: CellReferenceIndex,
    ) -> Result<i64, CalcResult> {
        let value = if let CalcResult::String(text) = value {
            let normalized = super::japanese::to_halfwidth(&text);
            let text = if trim_leading_spaces {
                normalized.trim_start_matches(' ')
            } else {
                &normalized
            };
            let number = parse_conversion_number_text(text, self.locale)
                .or_else(|| parse_mixed_fraction_text(text))
                .or_else(|| self.formatted_calendar_number(text))
                .or_else(|| super::japanese::era_text_serial(text, self.locale))
                .or_else(|| {
                    if text.contains(':') && !text.starts_with(' ') {
                        parse_timevalue_clock(text)
                    } else {
                        None
                    }
                })
                .ok_or_else(|| {
                    CalcResult::new_error(Error::VALUE, cell, "Invalid date text".into())
                })?;
            CalcResult::Number(number)
        } else {
            value
        };
        self.cast_date_serial(value, cell)
    }

    pub(super) fn cast_to_localized_argument_number(
        &mut self,
        value: &CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match value {
            CalcResult::String(text) => self.formatted_scalar_number(text).ok_or_else(|| {
                CalcResult::new_error(Error::VALUE, cell, "Expecting number".into())
            }),
            value => self.cast_to_number(value.clone(), cell),
        }
    }

    pub(super) fn formatted_scalar_number(&self, text: &str) -> Option<f64> {
        let text = super::japanese::to_halfwidth(text);
        parse_conversion_number_text(&text, self.locale)
            .or_else(|| parse_mixed_fraction_text(&text))
            .or_else(|| self.formatted_calendar_number(&text))
            .or_else(|| super::japanese::era_text_serial(&text, self.locale))
            .or_else(|| {
                let clock = text.trim_end_matches(' ');
                if clock.ends_with(':') && !clock.starts_with(char::is_whitespace) {
                    parse_timevalue_clock(clock)
                } else {
                    None
                }
            })
    }

    pub(super) fn formatted_calendar_number(&self, text: &str) -> Option<f64> {
        let (date, suffix) = split_worksheet_date_clock(text)
            .map_or((text, ""), |(date, _)| (date, &text[date.len()..]));
        let partial = date.split_once(['/', '-']).and_then(|(first, month)| {
            Some((
                parse_day_simple(first.trim_end_matches(' ')).ok()?,
                month.trim_matches(' '),
            ))
        });
        self.conversion_temporal_number(text).or_else(|| {
            let (first, month) = partial?;
            if text.starts_with(' ')
                || month.len() > 2
                || !month.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            self.partial_day_or_year_number(
                first,
                parse_month_simple(month).ok()?,
                suffix,
                self.locale.dates.date_formats.short.starts_with('d'),
            )
        })
    }

    pub(super) fn partial_numeric_date_number(&self, text: &str, day_first: bool) -> Option<f64> {
        let (date, clock) = split_worksheet_date_clock(text)
            .map_or((text, ""), |(date, _)| (date, &text[date.len()..]));
        let date = compact_numeric_date(date);
        let (first, month) = date.split_once(['/', '-'])?;
        if ![first, month].into_iter().all(|part| {
            (1..=2).contains(&part.len()) && part.bytes().all(|digit| digit.is_ascii_digit())
        }) {
            return None;
        }
        self.partial_day_or_year_number(first.parse().ok()?, month.parse().ok()?, clock, day_first)
    }

    pub(crate) fn partial_day_or_year_number(
        &self,
        first: u32,
        month: u32,
        clock: &str,
        day_first: bool,
    ) -> Option<f64> {
        if !(1..=12).contains(&month) || !(13..=99).contains(&first) {
            return None;
        }
        if first <= 31 {
            let (first, second) = if day_first {
                (first, month)
            } else {
                (month, first)
            };
            if let Some(serial) =
                self.conversion_temporal_number(&format!("{first}/{second}{clock}"))
            {
                return Some(serial);
            }
        }
        let year = first + if first < 30 { 2000 } else { 1900 };
        self.conversion_temporal_number(&format!("{year}/{month}/1{clock}"))
    }

    // -----------------------------------------------------------------------
    // Auto-generated DATE part helpers (DAY / MONTH / YEAR)
    // -----------------------------------------------------------------------
    date_part_fn!(fn_day, 2);
    date_part_fn!(fn_month, 1);
    date_part_fn!(fn_year, 0);

    pub(crate) fn fn_eomonth(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.month_shift(args, cell, true)
    }

    fn month_shift_text_number(&self, text: &str) -> Option<f64> {
        parse_conversion_number_text(text, self.locale)
            .or_else(|| parse_mixed_fraction_text(text))
            .or_else(|| self.conversion_temporal_number(text))
            .or_else(|| {
                // The date helper also parses raw floats. Rejected numeric text must stay invalid.
                if text.trim().parse::<f64>().is_ok() {
                    return None;
                }
                self.worksheet_date_number(text)
            })
    }

    fn month_shift(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        end_of_month: bool,
    ) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments_with_references(args, cell, true, |model, values, _| {
            use crate::constants::{EXCEL_DATE_BASE, MAXIMUM_DATE_SERIAL_NUMBER};
            use crate::date_system::{base, maximum_serial, with_date_system, DateSystem};
            use crate::formatter::dates::convert_to_serial_number;

            let out_of_range =
                || CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
            let start = match &values[0] {
                CalcResult::EmptyArg => {
                    return CalcResult::new_error(Error::NA, cell, "Missing start date".into());
                }
                CalcResult::Boolean(_) => {
                    return CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Expected numeric date".into(),
                    );
                }
                CalcResult::String(text) => match model.month_shift_text_number(text) {
                    Some(number) => number.floor(),
                    None => {
                        return CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "Invalid date text".into(),
                        );
                    }
                },
                value => match model.cast_to_number(value.clone(), cell) {
                    Ok(number) => number.floor(),
                    Err(error) => return error,
                },
            };
            if !(0.0..=f64::from(maximum_serial())).contains(&start) {
                return out_of_range();
            }
            // These functions shift on the 1900 calendar even in a 1904
            // workbook, where a result before the workbook epoch is negative.
            let epoch_offset = base() - EXCEL_DATE_BASE;
            // Excel passes a coerced text date through as a 1900 serial.
            let start = start as i64
                + if matches!(values[0], CalcResult::String(_)) {
                    0
                } else {
                    i64::from(epoch_offset)
                };
            if matches!(values[1], CalcResult::EmptyArg) {
                return CalcResult::new_error(Error::NA, cell, "Missing month offset".into());
            }
            if matches!(values[1], CalcResult::Boolean(_)) {
                return CalcResult::new_error(Error::VALUE, cell, "Expected numeric months".into());
            }
            let months = match &values[1] {
                CalcResult::String(text) => match model.month_shift_text_number(text) {
                    Some(number) => number.trunc(),
                    None => {
                        return CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "Invalid month text".into(),
                        );
                    }
                },
                value => match model.cast_to_number(value.clone(), cell) {
                    Ok(number) => number.trunc(),
                    Err(error) => return error,
                },
            };
            if !months.is_finite() || months.abs() > f64::from(u32::MAX) {
                return out_of_range();
            }
            let offset = Months::new(months.abs() as u32);
            let serial = with_date_system(DateSystem::Excel1900, || {
                let (year, month, day) = excel_serial_to_ymd(start)?;
                let first = chrono::NaiveDate::from_ymd_opt(year, month, 1)?;
                let shifted = if months >= 0.0 {
                    first.checked_add_months(offset)?
                } else {
                    first.checked_sub_months(offset)?
                };
                if !end_of_month && day == 0 {
                    // EDATE retains January day zero. Moving it to March
                    // lands on the fictional leap day in the serial calendar.
                    return Some(convert_to_serial_number(shifted) - 1);
                }
                // Month ends use real calendar days. A start on serial 60
                // still carries day 29 when the target month can hold it.
                let last = shifted.checked_add_months(Months::new(1))?.pred_opt()?;
                let date = if end_of_month {
                    last
                } else {
                    shifted.with_day(day.min(last.day()))?
                };
                let serial = convert_to_serial_number(date);
                (serial > 0).then_some(serial)
            });
            match serial {
                Some(serial) if (0..=MAXIMUM_DATE_SERIAL_NUMBER).contains(&serial) => {
                    CalcResult::Number(f64::from(serial - epoch_offset))
                }
                _ => out_of_range(),
            }
        })
    }

    // year, month, day
    pub(crate) fn fn_date(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments_with_references(args, cell, true, |model, values, _| {
            let mut components = [0.0; 3];
            for (index, value) in values.iter().enumerate() {
                components[index] = match model.cast_to_formatted_argument_number(value, cell) {
                    Ok(number) => number,
                    Err(error) => return error,
                };
            }
            if components.iter().any(|number| !number.is_finite()) {
                return CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
            }
            match date_formula_serial(components) {
                Some(serial) => CalcResult::Number(serial as f64),
                None => CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into()),
            }
        })
    }

    // date, months
    pub(crate) fn fn_edate(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.month_shift(args, cell, false)
    }

    fn cast_holiday_text(&self, text: &str) -> Option<f64> {
        let text = text.trim();
        if let Some(inner) = text
            .strip_prefix('(')
            .and_then(|text| text.strip_suffix(')'))
        {
            let inner = inner.trim();
            if inner.starts_with(['-', '+']) || parse_datevalue_text(inner, self.locale).is_ok() {
                return None;
            }
            return self
                .cast_number(inner)
                .filter(|number| number.is_finite())
                .map(|number| -number);
        }
        self.cast_number(text)
            .filter(|number| number.is_finite())
            .or_else(|| parse_holiday_date_text(text, self.locale))
            .or_else(|| parse_holiday_without_year(text, self.locale, &self.tz))
    }

    fn holiday_serial(&self, number: f64, cell: CellReferenceIndex) -> Result<i64, CalcResult> {
        let serial = number.floor() as i64;
        if !number.is_finite() || !is_valid_calendar_serial(serial) {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid holiday date".into(),
            ));
        }
        Ok(serial)
    }

    fn accept_holiday<F>(
        &self,
        value: CalcResult,
        cell: CellReferenceIndex,
        text_epoch_shift: i64,
        handle: &mut F,
    ) -> Result<(), CalcResult>
    where
        F: FnMut(i64) -> Result<(), CalcResult>,
    {
        let invalid = || CalcResult::new_error(Error::VALUE, cell, "Invalid holiday date".into());
        let (number, shift) = match value {
            CalcResult::Number(number) => (number, 0),
            CalcResult::String(text) => (
                self.cast_holiday_text(&text).ok_or_else(invalid)?,
                text_epoch_shift,
            ),
            CalcResult::EmptyArg | CalcResult::EmptyCell => return Ok(()),
            error @ CalcResult::Error { .. } => return Err(error),
            _ => return Err(invalid()),
        };
        let serial = self.holiday_serial(number, cell)? - shift;
        if serial >= 0 {
            handle(serial)?;
        }
        Ok(())
    }

    /// Walk a scalar, range, or array and invoke the closure with each holiday serial.
    fn collect_serial_numbers<F>(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
        argument: HolidayArgument,
        mut handle: F,
    ) -> Result<(), CalcResult>
    where
        F: FnMut(i64) -> Result<(), CalcResult>,
    {
        // Excel applies the 1904 offset to parsed text only in NETWORKDAYS
        // scalars and WORKDAY arrays. Reference values keep their parsed serial.
        let epoch_shift = i64::from(crate::date_system::base() - crate::constants::EXCEL_DATE_BASE);
        let (scalar_shift, array_shift) = match argument {
            HolidayArgument::Workday => (0, epoch_shift),
            HolidayArgument::Networkdays | HolidayArgument::NetworkdaysIntl => (epoch_shift, 0),
        };
        match self.evaluate_node_with_reference(node, cell) {
            CalcResult::Range { left, right } => {
                if left.sheet != right.sheet {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Ranges are in different sheets".to_string(),
                    ));
                }
                for row in left.row..=right.row {
                    for column in left.column..=right.column {
                        let value = self.evaluate_cell(CellReferenceIndex {
                            sheet: left.sheet,
                            row,
                            column,
                        });
                        self.accept_holiday(value, cell, 0, &mut handle)?;
                    }
                }
            }
            CalcResult::Array(array) => {
                for value in array.iter().flatten() {
                    self.accept_holiday(
                        array_node_to_calc_result(value, cell),
                        cell,
                        array_shift,
                        &mut handle,
                    )?;
                }
            }
            value => self.accept_holiday(value, cell, scalar_shift, &mut |serial| {
                // NETWORKDAYS.INTL honors scalar holidays only on standard weekdays.
                // Holiday references and arrays use the specified weekend mask.
                if !matches!(argument, HolidayArgument::NetworkdaysIntl)
                    || serial_weekday(serial) < 5
                {
                    handle(serial)?;
                }
                Ok(())
            })?,
        }
        Ok(())
    }

    pub(crate) fn fn_networkdays(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.networkdays_arguments(args, cell, false)
    }

    fn networkdays_arguments(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        international: bool,
    ) -> CalcResult {
        let scalar_count = if international { 3 } else { 2 };
        if args.len() < 2 || args.len() > scalar_count + 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let argument = if international {
            HolidayArgument::NetworkdaysIntl
        } else {
            HolidayArgument::Networkdays
        };
        let holidays = self.get_holiday_set(args.get(scalar_count), cell, argument);
        if let Err(
            error @ CalcResult::Error {
                error: Error::CIRC, ..
            },
        ) = &holidays
        {
            return error.clone();
        }
        let operands = &args[..args.len().min(scalar_count)];
        let epoch_shift = i64::from(crate::date_system::base() - crate::constants::EXCEL_DATE_BASE);
        let calculate = |model: &mut Self, values: &[CalcResult], origins: &[bool]| {
            let numeric = |model: &mut Self, value: &CalcResult| match model
                .cast_to_formatted_argument_number_no_bools(value, cell)
            {
                Ok(number) if number.is_finite() => Ok(number.floor() as i64),
                Ok(_) => Err(CalcResult::new_error(
                    Error::NUM,
                    cell,
                    DATE_OUT_OF_RANGE_MESSAGE.into(),
                )),
                Err(error) => Err(error),
            };
            let start = match numeric(model, &values[0]) {
                Ok(value) => value,
                Err(error) => return error,
            };
            let end = match numeric(model, &values[1]) {
                Ok(value) => value,
                Err(error) => return error,
            };
            let weekend = match Self::weekend_mask_value(
                values.get(2).cloned().unwrap_or(CalcResult::EmptyArg),
                cell,
            ) {
                Ok(mask) => mask,
                Err(error) => return error,
            };
            let holidays = match &holidays {
                Ok(holidays) => holidays,
                Err(error) => return error.clone(),
            };
            if !is_valid_calendar_serial(start) || !is_valid_calendar_serial(end) {
                return CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
            }
            let adjust = |serial: i64, index: usize| {
                if !origins[index] && matches!(values[index], CalcResult::String(_)) {
                    serial - epoch_shift
                } else {
                    serial
                }
            };
            Self::networkdays_result(adjust(start, 0), adjust(end, 1), &weekend, holidays)
        };
        self.map_scalar_arguments_with_reference_origins(operands, cell, operands.len(), calculate)
    }

    fn networkdays_result(
        start: i64,
        end: i64,
        weekend: &[bool; 7],
        holidays: &std::collections::HashSet<i64>,
    ) -> CalcResult {
        let (from, to, sign) = if start <= end {
            (start, end, 1.0)
        } else {
            (end, start, -1.0)
        };
        let weekday = serial_weekday(from);
        let length = to - from + 1;
        let per_week = weekend.iter().filter(|day| !**day).count() as i64;
        let mut count = (length / 7) * per_week;
        for offset in 0..length % 7 {
            if !weekend[(weekday + offset as usize) % 7] {
                count += 1;
            }
        }
        for &holiday in holidays {
            if (from..=to).contains(&holiday) && !weekend[serial_weekday(holiday)] {
                count -= 1;
            }
        }
        CalcResult::Number(count as f64 * sign)
    }

    fn weekend_mask_value(
        value: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<[bool; 7], CalcResult> {
        let mut weekend = [false, false, false, false, false, true, true];
        let value = match value {
            CalcResult::Boolean(value) => CalcResult::Number(f64::from(u8::from(value))),
            value => value,
        };
        match value {
            CalcResult::Number(n) => {
                let code = n.trunc() as i32;
                if !n.is_finite() {
                    return Err(CalcResult::new_error(
                        Error::NUM,
                        cell,
                        "Invalid weekend".to_string(),
                    ));
                }
                weekend = match WeekendPattern::try_from(code) {
                    Ok(pattern) => pattern.to_mask(),
                    Err(_) => {
                        return Err(CalcResult::new_error(
                            Error::NUM,
                            cell,
                            "Invalid weekend".to_string(),
                        ))
                    }
                };
                Ok(weekend)
            }
            CalcResult::String(s) => {
                if s.len() != 7 {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Invalid weekend".to_string(),
                    ));
                }
                if !s.chars().all(|c| c == '0' || c == '1') {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Invalid weekend".to_string(),
                    ));
                }
                weekend = [false; 7];
                for (i, ch) in s.chars().enumerate() {
                    weekend[i] = ch == '1';
                }
                Ok(weekend)
            }
            CalcResult::Boolean(_) => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Invalid weekend".to_string(),
            )),
            e @ CalcResult::Error { .. } => Err(e),
            CalcResult::Range { .. } | CalcResult::ReferenceUnion(_) => Err(CalcResult::Error {
                error: Error::VALUE,
                origin: cell,
                message: "Invalid weekend".to_string(),
            }),
            CalcResult::EmptyCell | CalcResult::EmptyArg => Ok(weekend),
            CalcResult::Array(_) | CalcResult::Lambda(_) => Err(CalcResult::Error {
                error: Error::VALUE,
                origin: cell,
                message: "Invalid weekend".to_string(),
            }),
        }
    }

    pub(crate) fn fn_networkdays_intl(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.networkdays_arguments(args, cell, true)
    }

    // Extends the standard by adding an optional timezone parameter
    pub(crate) fn fn_today(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() > 1 {
            return CalcResult::Error {
                error: Error::ERROR,
                origin: cell,
                message: "Wrong number of arguments".to_string(),
            };
        }
        let tz_owned;
        let tz: &Tz = match args.first() {
            Some(arg0) => {
                let tz_str = match self.get_string(arg0, cell) {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                tz_owned = match Tz::parse(&tz_str) {
                    Ok(tz) => tz,
                    Err(_) => {
                        return CalcResult::Error {
                            error: Error::VALUE,
                            origin: cell,
                            message: format!("Invalid timezone: {}", tz_str),
                        }
                    }
                };
                &tz_owned
            }
            None => &self.tz,
        };
        match crate::tz::excel_serial_for_now(tz) {
            Some(serial) => CalcResult::Number(serial.floor()),
            None => CalcResult::Error {
                error: Error::ERROR,
                origin: cell,
                message: "Invalid date".to_string(),
            },
        }
    }

    // Extends the standard by adding an optional timezone parameter
    pub(crate) fn fn_now(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() > 1 {
            return CalcResult::Error {
                error: Error::ERROR,
                origin: cell,
                message: "Wrong number of arguments".to_string(),
            };
        }
        let tz_owned;
        let tz: &Tz = match args.first() {
            Some(arg0) => {
                let tz_str = match self.get_string(arg0, cell) {
                    Ok(s) => s,
                    Err(e) => return e,
                };
                tz_owned = match Tz::parse(&tz_str) {
                    Ok(tz) => tz,
                    Err(_) => {
                        return CalcResult::Error {
                            error: Error::VALUE,
                            origin: cell,
                            message: format!("Invalid timezone: {}", tz_str),
                        }
                    }
                };
                &tz_owned
            }
            None => &self.tz,
        };
        match crate::tz::excel_serial_for_now(tz) {
            Some(serial) => CalcResult::Number(serial),
            None => CalcResult::Error {
                error: Error::ERROR,
                origin: cell,
                message: "Invalid date".to_string(),
            },
        }
    }

    pub(crate) fn fn_time(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments_with_references(args, cell, true, |model, values, _| {
            let hour = match model.cast_to_formatted_argument_number(&values[0], cell) {
                Ok(f) => f,
                Err(e) => return e,
            };
            let minute = match model.cast_to_formatted_argument_number(&values[1], cell) {
                Ok(f) => f,
                Err(e) => return e,
            };
            let second = match model.cast_to_formatted_argument_number(&values[2], cell) {
                Ok(f) => f,
                Err(e) => return e,
            };
            if [hour, minute, second]
                .iter()
                .any(|value| !value.is_finite() || value.floor() > 32767.0)
            {
                return CalcResult::new_error(Error::NUM, cell, "Invalid time component".into());
            }
            // Excel narrows the floored integers to signed 16-bit components
            // after rejecting positive values above 32767.
            let [hour, minute, second] =
                [hour, minute, second].map(|component| i32::from(component.floor() as i32 as i16));
            let total_seconds = hour * 3600 + minute * 60 + second;
            if total_seconds < 0 {
                return CalcResult::Error {
                    error: Error::NUM,
                    origin: cell,
                    message: "Invalid time".to_string(),
                };
            }
            CalcResult::Number((f64::from(total_seconds) / SECONDS_PER_DAY_F64).fract())
        })
    }

    // -----------------------------------------------------------------------
    // Auto-generated TIME part helpers (HOUR / MINUTE / SECOND)
    // -----------------------------------------------------------------------

    time_part_fn!(fn_hour, |seconds: i64| seconds / 3600);
    time_part_fn!(fn_minute, |seconds: i64| seconds / 60 % 60);
    time_part_fn!(fn_second, |seconds: i64| seconds % 60);

    pub(crate) fn fn_timevalue(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_values_with_singleton_references(&args[0], cell, |model, value| {
            let text = match model.cast_to_string(value, cell) {
                Ok(text) => text,
                Err(error) => return error,
            };
            let normalized = super::japanese::to_halfwidth(&text);
            let normalized = normalized.trim();
            let time = parse_timevalue_clock(&text).map(f64::fract).or_else(|| {
                if let Some((date, clock)) = split_worksheet_date_clock(normalized) {
                    if date.contains('年') && date.contains('月') {
                        return None;
                    }
                    let serial = f64::from(model.datevalue_calendar_serial(date)?);
                    return Some((serial + parse_timevalue_clock(clock)?).fract());
                }
                if normalized.contains(':') {
                    return parse_time_datetime(normalized);
                }
                if split_clock_meridiem(normalized).is_some() {
                    return None;
                }
                model.conversion_temporal_number(normalized).map(|_| 0.0)
            });
            match time {
                Some(value) => CalcResult::Number(value),
                None => CalcResult::Error {
                    error: Error::VALUE,
                    origin: cell,
                    message: "Invalid time".to_string(),
                },
            }
        })
    }

    fn datevalue_serial(&self, text: &str) -> Option<i32> {
        let text = super::japanese::to_halfwidth(text);
        let text = text.trim();
        if iso_clock_separator(text).is_some() {
            return None;
        }
        if let Some(clock) = parse_timevalue_clock(text) {
            return Some(clock.floor() as i32);
        }
        let (date, extra_days) = match split_worksheet_date_clock(text) {
            Some((date, clock)) => (date, parse_timevalue_clock(clock)?.floor() as i32),
            None => (text, 0),
        };
        let date = compact_numeric_date(date);
        self.datevalue_calendar_serial(&date)
            .or_else(|| {
                parse_holiday_without_year(&date, self.locale, &self.tz).map(|serial| serial as i32)
            })
            .or_else(|| {
                let day_first = self.locale.dates.date_formats.short.starts_with('d');
                self.partial_numeric_date_number(&date, day_first)
                    .map(|serial| serial as i32)
            })?
            .checked_add(extra_days)
    }

    fn datevalue_calendar_serial(&self, date: &str) -> Option<i32> {
        parse_datevalue_text(date, self.locale).ok().or_else(|| {
            let year_and_month = date.split_once(['/', '-']).is_some_and(|(year, month)| {
                year.len() == 4
                    && year.bytes().all(|byte| byte.is_ascii_digit())
                    && (1..=2).contains(&month.len())
                    && month.bytes().all(|byte| byte.is_ascii_digit())
            });
            if year_and_month || (date.contains('年') && date.ends_with(['月', '日'])) {
                self.conversion_temporal_number(date)
                    .map(|serial| serial as i32)
            } else {
                None
            }
        })
    }

    pub(crate) fn fn_datevalue(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_values_with_singleton_references(&args[0], cell, |model, value| {
            let text = match model.cast_to_string(value, cell) {
                Ok(text) => text,
                Err(error) => return error,
            };
            match model.datevalue_serial(&text) {
                Some(serial) => CalcResult::Number(f64::from(serial)),
                None => CalcResult::Error {
                    error: Error::VALUE,
                    origin: cell,
                    message: "Invalid date".to_string(),
                },
            }
        })
    }

    pub(crate) fn fn_datedif(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        self.map_scalar_arguments_with_references(args, cell, true, |model, values, _| {
            let start = match model.cast_date_difference_serial(values[0].clone(), false, cell) {
                Ok(serial) => serial,
                Err(error) => return error,
            };
            let end = match model.cast_date_difference_serial(values[1].clone(), false, cell) {
                Ok(serial) => serial,
                Err(error) => return error,
            };
            let unit = match model.cast_to_string(values[2].clone(), cell) {
                Ok(unit) => unit.to_ascii_uppercase(),
                Err(error) => return error,
            };
            let invalid_date =
                || CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
            if end < start {
                return invalid_date();
            }
            let (Some((start_year, start_month, start_day)), Some((end_year, end_month, end_day))) =
                (excel_serial_to_ymd(start), excel_serial_to_ymd(end))
            else {
                return invalid_date();
            };

            let years = end_year - start_year;
            let months = years * 12 + end_month as i32 - start_month as i32;
            let before_day = end_day < start_day;
            let before_anniversary = (end_month, end_day) < (start_month, start_day);
            let difference = match unit.as_str() {
                "Y" => i64::from(years - i32::from(before_anniversary)),
                "M" => i64::from(months - i32::from(before_day)),
                "D" => end - start,
                "YM" => i64::from((months - i32::from(before_day)) % 12),
                "YD" if before_anniversary && start_month <= 2 => {
                    // A year remainder beginning before March uses the start year's leap day.
                    let Ok(month_start) = date_to_serial_number(1, end_month, start_year + 1)
                    else {
                        return invalid_date();
                    };
                    i64::from(month_start) + i64::from(end_day) - 1 - start
                }
                "YD" => {
                    let year = end_year - i32::from(before_anniversary);
                    let Ok(month_start) = date_to_serial_number(1, start_month, year) else {
                        return invalid_date();
                    };
                    // An anniversary on 29 February rolls into March in an ordinary year.
                    end - (i64::from(month_start) + i64::from(start_day) - 1)
                }
                "MD" if before_day => {
                    let month = (end_year * 12 + end_month as i32) - 2;
                    let year = month.div_euclid(12);
                    let month = month.rem_euclid(12) as u32 + 1;
                    let Ok(month_start) = date_to_serial_number(1, month, year) else {
                        return invalid_date();
                    };
                    // Excel rolls an out-of-month anniversary forward, which can make MD negative.
                    end - (i64::from(month_start) + i64::from(start_day) - 1)
                }
                "MD" => i64::from(end_day - start_day),
                _ => return CalcResult::new_error(Error::NUM, cell, "Invalid unit".into()),
            };
            CalcResult::Number(difference as f64)
        })
    }

    pub(crate) fn fn_days(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments_with_references(args, cell, true, |model, values, _| {
            let end = match model.cast_date_difference_serial(values[0].clone(), true, cell) {
                Ok(serial) => serial,
                Err(error) => return error,
            };
            let start = match model.cast_date_difference_serial(values[1].clone(), true, cell) {
                Ok(serial) => serial,
                Err(error) => return error,
            };
            CalcResult::Number((end - start) as f64)
        })
    }

    pub(crate) fn fn_days360(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments_with_references(args, cell, true, |model, values, _| {
            let start_serial = match model.cast_to_formatted_argument_number(&values[0], cell) {
                Ok(c) if c.is_finite() => rounded_calendar_serial(c),
                Ok(_) => {
                    return CalcResult::new_error(
                        Error::NUM,
                        cell,
                        DATE_OUT_OF_RANGE_MESSAGE.into(),
                    )
                }
                Err(s) => return s,
            };
            let end_serial = match model.cast_to_formatted_argument_number(&values[1], cell) {
                Ok(c) if c.is_finite() => rounded_calendar_serial(c),
                Ok(_) => {
                    return CalcResult::new_error(
                        Error::NUM,
                        cell,
                        DATE_OUT_OF_RANGE_MESSAGE.into(),
                    )
                }
                Err(s) => return s,
            };
            // The European-method flag follows Excel's logical coercion: numbers are
            // truthy when non-zero, and only the text "TRUE"/"FALSE" is accepted.
            let method = if args.len() == 3 {
                match model.cast_to_bool(values[2].clone(), cell) {
                    Ok(b) => b,
                    Err(s) => return s,
                }
            } else {
                false
            };
            let out_of_range = || {
                CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Out of range parameters for date".to_string(),
                )
            };
            let start = match excel_serial_to_ymd(start_serial) {
                Some(ymd) => ymd,
                None => return out_of_range(),
            };
            let end = match excel_serial_to_ymd(end_serial) {
                Some(ymd) => ymd,
                None => return out_of_range(),
            };
            let result = if !method {
                days360_us(start, end)
            } else {
                days360_eu(start, end)
            };
            CalcResult::Number(result)
        })
    }

    pub(crate) fn fn_weekday(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments_with_references(args, cell, true, |model, values, _| {
            let serial = match model.cast_to_formatted_argument_number(&values[0], cell) {
                Ok(number) if number.is_finite() && number >= 0.0 => {
                    rounded_calendar_serial(number)
                }
                Ok(_) => {
                    return CalcResult::new_error(
                        Error::NUM,
                        cell,
                        DATE_OUT_OF_RANGE_MESSAGE.into(),
                    )
                }
                Err(error) => return error,
            };
            if !is_valid_calendar_serial(serial) {
                return CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
            }
            let return_type = if values.len() == 2 {
                match model.cast_to_formatted_argument_number(&values[1], cell) {
                    Ok(number) if number.is_finite() => number as i32,
                    Ok(_) => {
                        return CalcResult::new_error(
                            Error::NUM,
                            cell,
                            "Invalid return_type".into(),
                        )
                    }
                    Err(error) => return error,
                }
            } else {
                1
            };
            match weekday_number(serial_weekday(serial), return_type) {
                Ok(number) => CalcResult::Number(number),
                Err(error) => CalcResult::new_error(error, cell, "Invalid return_type".into()),
            }
        })
    }

    pub(crate) fn fn_weeknum(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments_with_reference_origins(
            args,
            cell,
            args.len(),
            |model, values, origins| {
                let serial =
                    match model.cast_to_formatted_argument_number_no_bools(&values[0], cell) {
                        Ok(c) if c.is_finite() => c.floor() as i64,
                        Ok(_) => {
                            return CalcResult::new_error(
                                Error::NUM,
                                cell,
                                DATE_OUT_OF_RANGE_MESSAGE.into(),
                            )
                        }
                        Err(s) => return s,
                    };
                if !is_valid_calendar_serial(serial) {
                    return CalcResult::new_error(
                        Error::NUM,
                        cell,
                        DATE_OUT_OF_RANGE_MESSAGE.into(),
                    );
                }
                let return_type = if args.len() == 2 {
                    match model.cast_to_formatted_argument_number_no_bools(&values[1], cell) {
                        Ok(f) if f.is_finite() => f as i32,
                        Ok(_) => {
                            return CalcResult::new_error(
                                Error::NUM,
                                cell,
                                "Invalid return_type".into(),
                            )
                        }
                        Err(s) => return s,
                    }
                } else {
                    1
                };
                let calculate = || {
                    let Some((year, _, _)) = excel_serial_to_ymd(serial) else {
                        return CalcResult::new_error(
                            Error::NUM,
                            cell,
                            DATE_OUT_OF_RANGE_MESSAGE.into(),
                        );
                    };
                    if return_type == 21 {
                        return match iso_week_number(serial) {
                            Ok(week) => CalcResult::Number(week),
                            Err(error) => {
                                CalcResult::new_error(error, cell, DATE_OUT_OF_RANGE_MESSAGE.into())
                            }
                        };
                    }
                    let start_offset = match return_type {
                        1 => 6,
                        2 => 0,
                        11..=17 => i64::from(return_type - 11),
                        _ => {
                            return CalcResult::new_error(
                                Error::NUM,
                                cell,
                                "Invalid return_type".to_string(),
                            )
                        }
                    };
                    let first = match date_to_serial_number(1, 1, year) {
                        Ok(value) => i64::from(value),
                        Err(_) => {
                            return CalcResult::new_error(
                                Error::NUM,
                                cell,
                                DATE_OUT_OF_RANGE_MESSAGE.into(),
                            )
                        }
                    };
                    let offset = (serial_weekday(first) as i64 - start_offset).rem_euclid(7);
                    let week = (serial - first + offset).div_euclid(7) + 1;
                    CalcResult::Number(week as f64)
                };
                // Excel parses direct text in the workbook's epoch, then numbers
                // that serial's week on the 1900 calendar.
                if crate::date_system::is_1904()
                    && !origins[0]
                    && matches!(values[0], CalcResult::String(_))
                {
                    crate::date_system::with_date_system(
                        crate::date_system::DateSystem::Excel1900,
                        calculate,
                    )
                } else {
                    calculate()
                }
            },
        )
    }

    pub(crate) fn fn_isoweeknum(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        // Broadcasts element-wise over a range/array date argument.
        self.apply_number_unary_with_coercion(
            &args[0],
            cell,
            true,
            |model, value, cell| model.cast_to_formatted_argument_number(&value, cell),
            |serial| {
                if !serial.is_finite() {
                    return Err(Error::NUM);
                }
                iso_week_number(serial.floor() as i64)
            },
        )
    }

    pub(crate) fn fn_workday(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.workday_arguments(args, cell, false)
    }

    fn workday_arguments(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        international: bool,
    ) -> CalcResult {
        let scalar_count = if international { 3 } else { 2 };
        if args.len() < 2 || args.len() > scalar_count + 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let holidays = self.get_holiday_set(args.get(scalar_count), cell, HolidayArgument::Workday);
        if let Err(
            error @ CalcResult::Error {
                error: Error::CIRC, ..
            },
        ) = &holidays
        {
            return error.clone();
        }
        let operands = &args[..args.len().min(scalar_count)];
        let epoch_shift = i64::from(crate::date_system::base() - crate::constants::EXCEL_DATE_BASE);
        let calculate = |model: &mut Self, values: &[CalcResult], origins: &[bool]| {
            let start_serial =
                match model.cast_to_formatted_argument_number_no_bools(&values[0], cell) {
                    Ok(number) if number.is_finite() => number.floor() as i64,
                    Ok(_) => {
                        return CalcResult::new_error(
                            Error::NUM,
                            cell,
                            DATE_OUT_OF_RANGE_MESSAGE.into(),
                        )
                    }
                    Err(error) => return error,
                };
            if !is_valid_calendar_serial(start_serial) {
                return CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
            }
            let start_serial = if !origins[0] && matches!(values[0], CalcResult::String(_)) {
                start_serial - epoch_shift
            } else {
                start_serial
            };
            if matches!(values[1], CalcResult::EmptyArg) {
                return CalcResult::new_error(Error::NA, cell, "Missing day offset".into());
            }
            let days = match model.cast_to_formatted_argument_number_no_bools(&values[1], cell) {
                Ok(number) => number.floor(),
                Err(error) => return error,
            };
            if days == 0.0 {
                return CalcResult::Number(start_serial as f64);
            }
            let weekend = match Self::weekend_mask_value(
                values.get(2).cloned().unwrap_or(CalcResult::EmptyArg),
                cell,
            ) {
                Ok(mask) => mask,
                Err(error) => return error,
            };
            let holidays = match &holidays {
                Ok(holidays) => holidays,
                Err(error) => return error.clone(),
            };
            if weekend == [true; 7] {
                return CalcResult::new_error(Error::VALUE, cell, "Invalid weekend mask".into());
            }
            model.workday_result(start_serial, days, &weekend, holidays, cell)
        };
        self.map_scalar_arguments_with_reference_origins(operands, cell, operands.len(), calculate)
    }

    fn workday_result(
        &self,
        start: i64,
        days: f64,
        weekend: &[bool; 7],
        holidays: &std::collections::HashSet<i64>,
        cell: CellReferenceIndex,
    ) -> CalcResult {
        let invalid = || CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
        if !days.is_finite() {
            return invalid();
        }
        let direction = if days < 0.0 { -1 } else { 1 };
        let available = if direction < 0 {
            start
        } else {
            i64::from(crate::date_system::maximum_serial()) - start
        };
        if days.abs() > available as f64 {
            return invalid();
        }
        let wanted = days.abs() as i64;
        let workdays_per_week = weekend.iter().filter(|day| !**day).count() as i64;
        let start_weekday = serial_weekday(start) as i64;
        let holiday_offsets: Vec<i64> = holidays
            .iter()
            .filter(|&&serial| !weekend[serial_weekday(serial)])
            .map(|&serial| (serial - start) * direction)
            .filter(|offset| *offset > 0 && *offset <= available)
            .collect();
        // Count complete weeks, then at most six residual weekdays. The start
        // date is excluded in either direction; duplicate holidays are already
        // removed by the shared set and weekend holidays do not subtract twice.
        let count = |distance: i64| {
            let mut total = (distance / 7) * workdays_per_week;
            for offset in 1..=distance % 7 {
                let weekday = (start_weekday + direction * offset).rem_euclid(7) as usize;
                if !weekend[weekday] {
                    total += 1;
                }
            }
            total
                - holiday_offsets
                    .iter()
                    .filter(|offset| **offset <= distance)
                    .count() as i64
        };
        if count(available) < wanted {
            return invalid();
        }
        let (mut low, mut high) = (0, available);
        while low < high {
            let middle = low + (high - low) / 2;
            if count(middle) >= wanted {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        let serial = start + direction * low;
        if !is_valid_calendar_serial(serial) {
            return invalid();
        }
        CalcResult::Number(serial as f64)
    }

    fn get_holiday_set(
        &mut self,
        arg_option: Option<&Node>,
        cell: CellReferenceIndex,
        argument: HolidayArgument,
    ) -> Result<std::collections::HashSet<i64>, CalcResult> {
        let mut holiday_set = std::collections::HashSet::new();
        if let Some(arg) = arg_option {
            self.collect_serial_numbers(arg, cell, argument, |serial| {
                holiday_set.insert(serial);
                Ok(())
            })?;
        }
        Ok(holiday_set)
    }

    pub(crate) fn fn_workday_intl(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        self.workday_arguments(args, cell, true)
    }

    pub(super) fn cast_year_fraction_date(
        &mut self,
        value: CalcResult,
        from_reference: bool,
        cell: CellReferenceIndex,
    ) -> Result<i64, CalcResult> {
        match value {
            CalcResult::EmptyArg => Err(CalcResult::new_error(
                Error::NA,
                cell,
                "Missing date".into(),
            )),
            CalcResult::Boolean(_) => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected numeric date".into(),
            )),
            value => {
                let offset = if !from_reference && matches!(value, CalcResult::String(_)) {
                    // The serial is validated in the workbook epoch before text is shifted.
                    i64::from(crate::date_system::base() - crate::constants::EXCEL_DATE_BASE)
                } else {
                    0
                };
                self.cast_date_difference_serial(value, false, cell)
                    .map(|serial| serial - offset)
            }
        }
    }

    pub(super) fn year_fraction(
        start: i64,
        end: i64,
        basis: f64,
        cell: CellReferenceIndex,
    ) -> CalcResult {
        let invalid_basis = || CalcResult::new_error(Error::NUM, cell, "Invalid basis".into());
        if !(0.0..5.0).contains(&basis) {
            return invalid_basis();
        }
        let basis = basis as i32;
        let calendar_offset =
            i64::from(crate::date_system::base() - crate::constants::EXCEL_DATE_BASE);
        let days = (end - start) as f64;
        let invalid_date =
            || CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
        let fraction = match basis {
            0 | 4 => {
                if start == end {
                    return CalcResult::Number(0.0);
                }
                let (Some(early), Some(late)) = (
                    excel_serial_to_ymd(start + calendar_offset),
                    excel_serial_to_ymd(end + calendar_offset),
                ) else {
                    return invalid_date();
                };
                let count = if basis == 4 {
                    days360_eu(early, late)
                } else {
                    // YEARFRAC uses the bond convention, so the fictional
                    // 29 February 1900 is not a Gregorian February month-end.
                    let (y1, m1, mut d1) = early;
                    let (y2, m2, mut d2) = late;
                    let start_is_feb_end = m1 == 2 && d1 == last_day_of_feb(y1);
                    let end_is_feb_end = m2 == 2 && d2 == last_day_of_feb(y2);
                    if (start_is_feb_end && end_is_feb_end) || (d2 == 31 && d1 >= 30) {
                        d2 = 30;
                    }
                    if d1 == 31 || start_is_feb_end {
                        d1 = 30;
                    }
                    f64::from(
                        (y2 - y1) * 360 + (m2 as i32 - m1 as i32) * 30 + d2 as i32 - d1 as i32,
                    )
                };
                count / 360.0
            }
            1 => {
                let (Some((y1, m1, d1)), Some((y2, m2, d2))) = (
                    excel_serial_to_ymd(start + calendar_offset),
                    excel_serial_to_ymd(end + calendar_offset),
                ) else {
                    return invalid_date();
                };
                let within_a_year = y1 == y2 || (y2 == y1 + 1 && (m1, d1) >= (m2, d2));
                let days_in_year = if !within_a_year {
                    let total: i64 = (y1..=y2)
                        .map(|y| if is_leap_year(y) { 366 } else { 365 })
                        .sum();
                    total as f64 / f64::from(y2 - y1 + 1)
                } else if (is_leap_year(y1) && (y1 == y2 || m1 <= 2))
                    || (is_leap_year(y2) && (m2, d2) >= (2, 29))
                {
                    366.0
                } else {
                    365.0
                };
                days / days_in_year
            }
            2 => days / 360.0,
            3 => days / 365.0,
            _ => return invalid_basis(),
        };
        CalcResult::Number(fraction)
    }

    pub(crate) fn fn_yearfrac(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments_with_reference_origins(
            args,
            cell,
            args.len(),
            |model, values, origins| {
                let serial_a =
                    match model.cast_year_fraction_date(values[0].clone(), origins[0], cell) {
                        Ok(serial) => serial,
                        Err(error) => return error,
                    };
                let serial_b =
                    match model.cast_year_fraction_date(values[1].clone(), origins[1], cell) {
                        Ok(serial) => serial,
                        Err(error) => return error,
                    };
                let basis = match values.get(2) {
                    None => 0.0,
                    Some(value) => {
                        match model.cast_to_formatted_argument_number_no_bools(value, cell) {
                            Ok(number) => number,
                            Err(error) => return error,
                        }
                    }
                };
                Self::year_fraction(serial_a.min(serial_b), serial_a.max(serial_b), basis, cell)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::expressions::parser::ArrayNode;

    #[test]
    fn holiday_numbers_reject_nonfinite_values_in_both_date_systems() {
        let mut model = crate::test::util::new_empty_model();
        let cell = CellReferenceIndex {
            sheet: 0,
            row: 1,
            column: 1,
        };
        for system in [
            crate::date_system::DateSystem::Excel1900,
            crate::date_system::DateSystem::Excel1904,
        ] {
            crate::date_system::with_date_system(system, || {
                for number in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                    assert!(matches!(
                        model.holiday_serial(number, cell),
                        Err(CalcResult::Error {
                            error: Error::NUM,
                            ..
                        })
                    ));
                }
                let mut collected = Vec::new();
                assert!(model
                    .collect_serial_numbers(
                        &Node::ArrayKind(vec![vec![ArrayNode::Empty, ArrayNode::Number(45000.0)]]),
                        cell,
                        HolidayArgument::Workday,
                        |serial| {
                            collected.push(serial);
                            Ok(())
                        },
                    )
                    .is_ok());
                assert_eq!(collected, vec![45000]);
            });
        }
    }

    fn reference_weekday(serial: i64) -> usize {
        let date = if crate::date_system::is_1904() {
            chrono::NaiveDate::from_ymd_opt(1904, 1, 1).unwrap() + chrono::Duration::days(serial)
        } else {
            chrono::NaiveDate::from_ymd_opt(1900, 1, 1).unwrap()
                + chrono::Duration::days(serial - 2)
        };
        date.weekday().num_days_from_monday() as usize
    }

    #[test]
    fn networkdays_week_counts_match_daily_serial_iteration() {
        for system in [
            crate::date_system::DateSystem::Excel1900,
            crate::date_system::DateSystem::Excel1904,
        ] {
            crate::date_system::with_date_system(system, || {
                let holidays: std::collections::HashSet<i64> =
                    [58, 59, 60, 61, 45001, 45004, 45005, 45006, 45010]
                        .into_iter()
                        .collect();
                for bits in 0..128 {
                    let weekend = std::array::from_fn(|index| bits & (1 << index) != 0);
                    for start in [58, 59, 60, 45000, 45001, 45002, 45003, 45004, 45005, 45006] {
                        for delta in -30..=30 {
                            let end = start + delta;
                            let mut expected = 0;
                            for serial in start.min(end)..=start.max(end) {
                                if !weekend[reference_weekday(serial)]
                                    && !holidays.contains(&serial)
                                {
                                    expected += 1;
                                }
                            }
                            if start > end {
                                expected = -expected;
                            }
                            let actual = Model::networkdays_result(start, end, &weekend, &holidays);
                            assert!(
                                matches!(actual, CalcResult::Number(value) if value == expected as f64),
                                "mask={bits}, start={start}, end={end}"
                            );
                        }
                    }
                }
            });
        }
    }

    #[test]
    fn bounded_workday_search_matches_daily_count_for_all_weekend_patterns() {
        let model = crate::test::util::new_empty_model();
        let cell = CellReferenceIndex {
            sheet: 0,
            row: 1,
            column: 1,
        };
        let base = 57;
        let holidays: std::collections::HashSet<_> = [1, 4, 5, 6, 10, 28]
            .into_iter()
            .map(|offset| base + offset)
            .collect();
        for bits in 0..127 {
            let weekend = std::array::from_fn(|index| bits & (1 << index) != 0);
            for start_offset in 0..7 {
                let start = base + start_offset;
                for days in -30_i64..=30 {
                    let mut expected = start;
                    let mut remaining = days.abs();
                    while remaining > 0 {
                        expected += days.signum();
                        if !is_valid_calendar_serial(expected) {
                            break;
                        }
                        if !weekend[reference_weekday(expected)] && !holidays.contains(&expected) {
                            remaining -= 1;
                        }
                    }
                    let actual =
                        model.workday_result(start, days as f64, &weekend, &holidays, cell);
                    if remaining == 0 {
                        assert!(
                            matches!(actual, CalcResult::Number(number) if number == expected as f64),
                            "mask={bits}, start={start}, days={days}"
                        );
                    } else {
                        assert!(
                            matches!(
                                actual,
                                CalcResult::Error {
                                    error: Error::NUM,
                                    ..
                                }
                            ),
                            "mask={bits}, start={start}, days={days}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn test_is_leap_year() {
        assert!(is_leap_year(2000));
        assert!(!is_leap_year(1900));
        assert!(is_leap_year(2004));
        assert!(!is_leap_year(2001));
    }

    #[test]
    fn yearfrac_actual_actual_counts_leap_days() {
        let mut model = crate::test::util::new_empty_model();
        let cases = [
            (
                "A1",
                "=YEARFRAC(DATE(2020,2,28),DATE(2020,3,1),1)",
                2.0 / 366.0,
            ),
            (
                "A2",
                "=YEARFRAC(DATE(2021,2,28),DATE(2021,3,1),1)",
                1.0 / 365.0,
            ),
            (
                "A3",
                "=YEARFRAC(DATE(1992,3,4),DATE(1993,3,1),1)",
                362.0 / 365.0,
            ),
        ];
        for (address, formula, _) in cases {
            model._set(address, formula);
        }
        model.evaluate();
        for (address, _, expected) in cases {
            assert_eq!(
                model.get_cell_value_by_ref(&format!("Sheet1!{address}")),
                Ok(crate::cell::CellValue::Number(expected)),
            );
        }
    }
}
