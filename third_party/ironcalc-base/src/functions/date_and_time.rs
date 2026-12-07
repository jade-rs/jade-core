use super::lookup_and_reference::array_node_to_calc_result;
use crate::tz::Tz;
use chrono::DateTime;
use chrono::Datelike;
use chrono::Months;
use chrono::NaiveDateTime;
use chrono::NaiveTime;
use chrono::Timelike;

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

    let month_index = (i64::from(year) * 12).checked_add((month.floor() as i64).checked_sub(1)?)?;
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
fn excel_serial_to_ymd(serial: i64) -> Option<(i32, u32, u32)> {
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

// Converts a raw numeric argument to a date serial (date part) for DAYS360,
// rounding the time-of-day to the nearest second before discarding it. Excel
// rolls e.g. 46000.999999 up to 46001 when extracting the date part.
fn days360_serial(raw: f64) -> i64 {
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

    if day1 == 31 || (m1 == 2 && day1 == last_day_of_feb(y1) as i32) {
        day1 = 30;
    }
    if day2 == 31 && day1 == 30 {
        day2 = 30;
    }
    (360 * (y2 - y1) + 30 * (m2 as i32 - m1 as i32) + (day2 - day1)) as f64
}

// Days d1→d2 via the European 30/360 convention used by DAYS360 (method = TRUE):
// any day-of-month equal to 31 becomes 30, with no February handling.
fn days360_eu(start: (i32, u32, u32), end: (i32, u32, u32)) -> f64 {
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

// Port of `isFeb29BetweenConsecutiveYears` from ExcelFinancialFunctions. Only
// called for dates at most one year apart (`y1 == y2` or `y2 == y1 + 1`).
fn is_feb29_between_consecutive_years(start: chrono::NaiveDate, end: chrono::NaiveDate) -> bool {
    let (y1, m1) = (start.year(), start.month());
    let (y2, m2) = (end.year(), end.month());
    if y1 == y2 {
        is_leap_year(y1) && m1 <= 2 && m2 > 2
    } else if y2 == y1 + 1 {
        if is_leap_year(y1) {
            m1 <= 2
        } else if is_leap_year(y2) {
            m2 > 2
        } else {
            false
        }
    } else {
        false
    }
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
            // Read the serial as Excel does — 0 is 0 January 1900 and 60 the
            // fictional 29 February — and return the requested component.
            // Broadcasts element-wise over ranges/arrays.
            self.apply_number_unary(&args[0], cell, |f| {
                match excel_serial_to_ymd(f.floor() as i64) {
                    Some(ymd) => Ok(ymd.$part as f64),
                    None => Err(Error::NUM),
                }
            })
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
            self.map_scalar_values(&args[0], cell, |model, value| {
                if let CalcResult::String(text) = &value {
                    if let Some(seconds) = parse_time_component_text(text, model.locale) {
                        return CalcResult::Number(($extract)(seconds) as f64);
                    }
                }
                let value = match model.cast_to_number(value, cell) {
                    Ok(value) => value,
                    Err(error) => return error,
                };
                let maximum = f64::from(crate::date_system::maximum_serial()) + 1.0;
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

fn localized_date_time_clock<'a>(text: &'a str, locale: &crate::locale::Locale) -> Option<&'a str> {
    let text = text.trim();
    let colon = text.find(':')?;
    // The whitespace immediately before the clock separates it from a date
    // whose month name may itself be surrounded by spaces.
    let boundary = text[..colon].rfind(char::is_whitespace)?;
    let (date, clock) = text.split_at(boundary);
    parse_datevalue_text(date, locale).ok()?;
    Some(clock.trim_start())
}

fn parse_time_component_text(text: &str, locale: &crate::locale::Locale) -> Option<i64> {
    let text = text.trim();
    let clock = localized_date_time_clock(text, locale).unwrap_or(text);
    let serial = parse_component_clock_seconds(clock)
        .map(|seconds| seconds / SECONDS_PER_DAY_F64)
        .or_else(|| parse_time_string(clock))
        .or_else(|| parse_time_string(text))?;
    Some(rounded_seconds_of_day(serial))
}

fn rounded_seconds_of_day(serial: f64) -> i64 {
    // Add half a second to the serial before discarding its whole days.
    // Moving the addition across that subtraction changes half-second ties.
    let fraction = (serial + 0.5 / SECONDS_PER_DAY_F64).fract();
    (fraction * SECONDS_PER_DAY_F64) as i64 % i64::from(SECONDS_PER_DAY)
}

fn parse_component_clock_seconds(clock: &str) -> Option<f64> {
    // A fractional clock with one colon is minutes and seconds. With two
    // colons the first component is hours, which may extend past midnight.
    let mut components = clock.split(':');
    let first = components.next()?;
    let second = components.next()?;
    let (hours, minutes, seconds, elapsed_minutes) = match (components.next(), components.next()) {
        (Some(seconds), None) => (first, second, seconds, false),
        (None, None) if second.contains('.') => ("0", first, second, true),
        (None, None) => (first, second, "0", false),
        _ => return None,
    };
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

// Helper function to parse simple "N PM" / "N AM" formats (case-insensitive)
fn parse_simple_am_pm(text: &str) -> Option<(&str, bool)> {
    let (hour_part, suffix) = text.rsplit_once(char::is_whitespace)?;

    let suffix = suffix.strip_suffix('.').unwrap_or(suffix);

    let is_pm = if suffix.eq_ignore_ascii_case("pm") {
        true
    } else if suffix.eq_ignore_ascii_case("am") {
        false
    } else {
        return None;
    };

    let hour_part = hour_part.trim();

    if !hour_part.is_empty() && hour_part.chars().all(|c| c.is_ascii_digit()) {
        return Some((hour_part, is_pm));
    }
    None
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

pub(crate) fn parse_datevalue_text(
    value: &str,
    locale: &crate::locale::Locale,
) -> Result<i32, String> {
    // A month name can contain T and dates can contain spaces. Only remove
    // an ISO time separator or the whitespace preceding a clock value.
    let mut date_str = value.trim();
    if let Some(idx) = date_str
        .as_bytes()
        .windows(3)
        .position(|part| part[0].is_ascii_digit() && part[1] == b'T' && part[2].is_ascii_digit())
        .map(|idx| idx + 1)
    {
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
    if parts.len() != 3 {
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
    fn cast_date_serial(
        &mut self,
        result: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<i64, CalcResult> {
        match result {
            CalcResult::Number(f) if f.is_finite() => Ok(f.floor() as i64),
            CalcResult::Number(_) => Err(CalcResult::new_error(
                Error::NUM,
                cell,
                DATE_OUT_OF_RANGE_MESSAGE.into(),
            )),
            CalcResult::String(s) => match parse_datevalue_text(&s, self.locale) {
                Ok(n) => Ok(n as i64),
                Err(_) => Err(CalcResult::Error {
                    error: Error::VALUE,
                    origin: cell,
                    message: "Invalid date".to_string(),
                }),
            },
            CalcResult::Boolean(b) => {
                if b {
                    Ok(1)
                } else {
                    Ok(0)
                }
            }
            error @ CalcResult::Error { .. } => Err(error),
            CalcResult::Range { .. } => Err(CalcResult::Error {
                error: Error::NIMPL,
                origin: cell,
                message: "Arrays not supported yet".to_string(),
            }),
            CalcResult::EmptyCell | CalcResult::EmptyArg => Ok(0),
            CalcResult::Array(_) | CalcResult::Lambda(_) => Err(CalcResult::Error {
                error: Error::NIMPL,
                origin: cell,
                message: "Arrays not supported yet".to_string(),
            }),
        }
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

    fn month_shift(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        end_of_month: bool,
    ) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            use crate::constants::{EXCEL_DATE_BASE, MAXIMUM_DATE_SERIAL_NUMBER};
            use crate::date_system::{base, maximum_serial, with_date_system, DateSystem};
            use crate::formatter::dates::convert_to_serial_number;

            let out_of_range =
                || CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
            if matches!(values[0], CalcResult::Boolean(_)) {
                return CalcResult::new_error(Error::VALUE, cell, "Expected numeric date".into());
            }
            let start = match model.cast_to_number(values[0].clone(), cell) {
                Ok(number) => number.floor(),
                Err(error) => return error,
            };
            if start < 0.0
                && matches!(&values[0], CalcResult::String(text)
                    if crate::formatter::format::parse_date(text, model.locale).is_ok())
            {
                return CalcResult::new_error(Error::VALUE, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
            }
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
            if matches!(values[1], CalcResult::Boolean(_)) {
                return CalcResult::new_error(Error::VALUE, cell, "Expected numeric months".into());
            }
            let months = match model.cast_to_number(values[1].clone(), cell) {
                Ok(number) => number.trunc(),
                Err(error) => return error,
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
        self.map_scalar_arguments(args, cell, |model, values| {
            let mut components = [0.0; 3];
            for (index, value) in values.iter().enumerate() {
                components[index] = match model.cast_to_number(value.clone(), cell) {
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
        self.map_scalar_arguments(
            &args[..args.len().min(scalar_count)],
            cell,
            |model, values| {
                let numeric = |model: &mut Self, value: &CalcResult| match model
                    .cast_to_number(value.clone(), cell)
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
                model.networkdays_result(start, end, &weekend, holidays, cell)
            },
        )
    }

    fn networkdays_result(
        &self,
        start: i64,
        end: i64,
        weekend: &[bool; 7],
        holidays: &std::collections::HashSet<i64>,
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if !is_valid_calendar_serial(start) || !is_valid_calendar_serial(end) {
            return CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
        }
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

    fn excel_date(
        &self,
        serial: i64,
        cell: CellReferenceIndex,
    ) -> Result<chrono::NaiveDate, CalcResult> {
        match from_excel_date(serial) {
            Ok(date) => Ok(date),
            Err(_) => Err(CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Out of range parameters for date".to_string(),
            }),
        }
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
            CalcResult::Range { .. } => Err(CalcResult::Error {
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
        self.map_scalar_arguments(args, cell, |model, values| {
            let hour = match model.cast_to_number(values[0].clone(), cell) {
                Ok(f) => f,
                Err(e) => return e,
            };
            let minute = match model.cast_to_number(values[1].clone(), cell) {
                Ok(f) => f,
                Err(e) => return e,
            };
            let second = match model.cast_to_number(values[2].clone(), cell) {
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
        self.map_scalar_values(&args[0], cell, |model, value| {
            let text = match model.cast_to_string(value, cell) {
                Ok(text) => text,
                Err(error) => return error,
            };
            match parse_time_string(&text).or_else(|| {
                localized_date_time_clock(&text, model.locale).and_then(parse_time_string)
            }) {
                Some(value) => CalcResult::Number(value),
                None => CalcResult::Error {
                    error: Error::VALUE,
                    origin: cell,
                    message: "Invalid time".to_string(),
                },
            }
        })
    }

    pub(crate) fn fn_datevalue(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_values(&args[0], cell, |model, value| {
            let text = match model.cast_to_string(value, cell) {
                Ok(text) => text,
                Err(error) => return error,
            };
            match parse_datevalue_text(&text, model.locale) {
                Ok(n) => CalcResult::Number(n as f64),
                Err(_) => CalcResult::Error {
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

        self.map_scalar_arguments(args, cell, |model, values| {
            let start_serial = match model.cast_date_serial(values[0].clone(), cell) {
                Ok(v) => v,
                Err(e) => return e,
            };
            let end_serial = match model.cast_date_serial(values[1].clone(), cell) {
                Ok(v) => v,
                Err(e) => return e,
            };
            if end_serial < start_serial {
                return CalcResult::Error {
                    error: Error::NUM,
                    origin: cell,
                    message: "Start date greater than end date".to_string(),
                };
            }
            let start = match model.excel_date(start_serial, cell) {
                Ok(d) => d,
                Err(e) => return e,
            };
            let end = match model.excel_date(end_serial, cell) {
                Ok(d) => d,
                Err(e) => return e,
            };
            let unit = match model.cast_to_string(values[2].clone(), cell) {
                Ok(s) => s.to_uppercase(),
                Err(e) => return e,
            };

            let result = match unit.as_str() {
                "Y" => {
                    let mut years = end.year() - start.year();
                    if (end.month(), end.day()) < (start.month(), start.day()) {
                        years -= 1;
                    }
                    years as f64
                }
                "M" => {
                    let mut months = (end.year() - start.year()) * 12
                        + (end.month() as i32 - start.month() as i32);
                    if end.day() < start.day() {
                        months -= 1;
                    }
                    months as f64
                }
                "D" => (end_serial - start_serial) as f64,
                "YM" => {
                    let mut months = (end.year() - start.year()) * 12
                        + (end.month() as i32 - start.month() as i32);
                    if end.day() < start.day() {
                        months -= 1;
                    }
                    (months % 12).abs() as f64
                }
                "YD" => {
                    // Helper to create a date or early-return with #NUM! if impossible
                    let make_date =
                        |y: i32, m: u32, d: u32| -> Result<chrono::NaiveDate, CalcResult> {
                            match chrono::NaiveDate::from_ymd_opt(y, m, d) {
                                Some(dt) => Ok(dt),
                                None => Err(CalcResult::Error {
                                    error: Error::NUM,
                                    origin: cell,
                                    message: "Invalid date".to_string(),
                                }),
                            }
                        };

                    // Compute the last valid day of a given month/year.
                    let make_last_day_of_month =
                        |y: i32, m: u32| -> Result<chrono::NaiveDate, CalcResult> {
                            let (next_y, next_m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
                            let first_next = make_date(next_y, next_m, 1)?;
                            let last_day = first_next - chrono::Duration::days(1);
                            make_date(y, m, last_day.day())
                        };

                    // Attempt to build the anniversary date in the end year.
                    let mut start_adj = match chrono::NaiveDate::from_ymd_opt(
                        end.year(),
                        start.month(),
                        start.day(),
                    ) {
                        Some(d) => d,
                        None => match make_last_day_of_month(end.year(), start.month()) {
                            Ok(d) => d,
                            Err(e) => return e,
                        },
                    };

                    // If the adjusted date is after the end date, shift one year back.
                    if start_adj > end {
                        let shift_year = end.year() - 1;
                        start_adj = match chrono::NaiveDate::from_ymd_opt(
                            shift_year,
                            start.month(),
                            start.day(),
                        ) {
                            Some(d) => d,
                            None => match make_last_day_of_month(shift_year, start.month()) {
                                Ok(d) => d,
                                Err(e) => return e,
                            },
                        };
                    }

                    (end - start_adj).num_days() as f64
                }
                "MD" => {
                    let mut months = (end.year() - start.year()) * 12
                        + (end.month() as i32 - start.month() as i32);
                    if end.day() < start.day() {
                        months -= 1;
                    }
                    let start_shifted = if months >= 0 {
                        start + Months::new(months as u32)
                    } else {
                        start - Months::new((-months) as u32)
                    };
                    (end - start_shifted).num_days() as f64
                }
                _ => {
                    return CalcResult::Error {
                        error: Error::VALUE,
                        origin: cell,
                        message: "Invalid unit".to_string(),
                    };
                }
            };
            CalcResult::Number(result)
        })
    }

    pub(crate) fn fn_days(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let date_arg = |model: &mut Self, value: &CalcResult| -> Result<f64, CalcResult> {
                // Text follows DATEVALUE and discards its time component;
                // numeric serials retain their fractional time for subtraction.
                let number = match value {
                    CalcResult::String(text) => parse_datevalue_text(text, model.locale)
                        .map(f64::from)
                        .map_err(|message| CalcResult::new_error(Error::VALUE, cell, message))?,
                    value => model.cast_to_number(value.clone(), cell)?,
                };
                if !number.is_finite()
                    || !(0.0..=crate::date_system::maximum_serial() as f64)
                        .contains(&number.floor())
                {
                    return Err(CalcResult::new_error(
                        Error::NUM,
                        cell,
                        DATE_OUT_OF_RANGE_MESSAGE.into(),
                    ));
                }
                Ok(number)
            };
            let end = match date_arg(model, &values[0]) {
                Ok(number) => number,
                Err(error) => return error,
            };
            let start = match date_arg(model, &values[1]) {
                Ok(number) => number,
                Err(error) => return error,
            };
            CalcResult::Number(end - start)
        })
    }

    pub(crate) fn fn_days360(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let start_serial = match model.cast_to_number(values[0].clone(), cell) {
                Ok(c) if c.is_finite() => days360_serial(c),
                Ok(_) => {
                    return CalcResult::new_error(
                        Error::NUM,
                        cell,
                        DATE_OUT_OF_RANGE_MESSAGE.into(),
                    )
                }
                Err(s) => return s,
            };
            let end_serial = match model.cast_to_number(values[1].clone(), cell) {
                Ok(c) if c.is_finite() => days360_serial(c),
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
        self.map_scalar_arguments(args, cell, |model, values| {
            let serial = match model.cast_to_number(values[0].clone(), cell) {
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
            if !is_valid_calendar_serial(serial) {
                return CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
            }
            let return_type = if values.len() == 2 {
                match model.cast_to_number(values[1].clone(), cell) {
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
        self.map_scalar_arguments(args, cell, |model, values| {
            let serial = match model.cast_to_number(values[0].clone(), cell) {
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
            let Some((year, _, _)) = excel_serial_to_ymd(serial) else {
                return CalcResult::new_error(Error::NUM, cell, DATE_OUT_OF_RANGE_MESSAGE.into());
            };
            let return_type = if args.len() == 2 {
                match model.cast_to_number(values[1].clone(), cell) {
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
        })
    }

    pub(crate) fn fn_isoweeknum(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        // Broadcasts element-wise over a range/array date argument.
        self.apply_number_unary(&args[0], cell, |serial| {
            if !serial.is_finite() {
                return Err(Error::NUM);
            }
            iso_week_number(serial.floor() as i64)
        })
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
        self.map_scalar_arguments(operands, cell, |model, values| {
            let start_serial = match model.cast_to_number(values[0].clone(), cell) {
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
            if matches!(values[1], CalcResult::EmptyArg) {
                return CalcResult::new_error(Error::NA, cell, "Missing day offset".into());
            }
            let days = match model.cast_to_number_no_bools(values[1].clone(), cell) {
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
        })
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
        CalcResult::Number((start + direction * low) as f64)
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

    pub(crate) fn fn_yearfrac(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(2..=3).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let start_serial = match model.cast_to_number(values[0].clone(), cell) {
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
            let end_serial = match model.cast_to_number(values[1].clone(), cell) {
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
            let basis = if args.len() == 3 {
                match model.cast_to_number(values[2].clone(), cell) {
                    Ok(f) if f.is_finite() => f as i32,
                    Ok(_) => {
                        return CalcResult::new_error(Error::NUM, cell, "Invalid basis".into())
                    }
                    Err(s) => return s,
                }
            } else {
                0
            };
            // Day-count adjustments and Actual/Actual year spans operate on
            // chronological endpoints, even when callers provide reversed dates.
            let (start_serial, end_serial) = if start_serial > end_serial {
                (end_serial, start_serial)
            } else {
                (start_serial, end_serial)
            };
            let start_date = match model.excel_date(start_serial, cell) {
                Ok(d) => d,
                Err(e) => return e,
            };
            let end_date = match model.excel_date(end_serial, cell) {
                Ok(d) => d,
                Err(e) => return e,
            };
            let days = (end_date - start_date).num_days() as f64;
            let result = match basis {
                0 => {
                    // YEARFRAC basis 0 uses the financial US 30/360 convention
                    // (`dateDiff360Us`, ModifyStartDate), which differs from the
                    // DAYS360 worksheet function for February month-ends: a
                    // February-end *end* date only collapses to 30 when the *start*
                    // is also a February month-end, and the `end == 31` rule tests
                    // the original (un-normalised) start day.
                    let last_day_feb = |year: i32| if is_leap_year(year) { 29 } else { 28 };
                    let sd_is_feb_last = start_date.month() == 2
                        && start_date.day() == last_day_feb(start_date.year());
                    let ed_is_feb_last =
                        end_date.month() == 2 && end_date.day() == last_day_feb(end_date.year());
                    let mut sd_day = start_date.day() as i32;
                    let mut ed_day = end_date.day() as i32;

                    if ed_is_feb_last && sd_is_feb_last {
                        ed_day = 30;
                    }
                    if ed_day == 31 && sd_day >= 30 {
                        ed_day = 30;
                    }
                    if sd_day == 31 {
                        sd_day = 30;
                    }
                    if sd_is_feb_last {
                        sd_day = 30;
                    }
                    let d360 = (end_date.year() - start_date.year()) * 360
                        + (end_date.month() as i32 - start_date.month() as i32) * 30
                        + (ed_day - sd_day);
                    d360 as f64 / 360.0
                }
                1 => {
                    // Actual/Actual. Port of ExcelFinancialFunctions
                    // `ActualActual.DaysInYear`: yearfrac = actual_days / DaysInYear.
                    let (y1, m1, d1) = (start_date.year(), start_date.month(), start_date.day());
                    let (y2, m2, d2) = (end_date.year(), end_date.month(), end_date.day());

                    // lessOrEqualToAYearApart
                    let within_a_year =
                        y1 == y2 || (y2 == y1 + 1 && (m1 > m2 || (m1 == m2 && d1 >= d2)));

                    let days_in_year = if !within_a_year {
                        // Dates more than a year apart: average the calendar-year
                        // lengths spanned, inclusive of both end years.
                        let tot_days: i64 = (y1..=y2)
                            .map(|y| if is_leap_year(y) { 366 } else { 365 })
                            .sum();
                        tot_days as f64 / (y2 - y1 + 1) as f64
                    } else {
                        // considerAsBisestile
                        let consider = (y1 == y2 && is_leap_year(y1))
                            || (m2 == 2 && d2 == 29)
                            || is_feb29_between_consecutive_years(start_date, end_date);
                        if consider {
                            366.0
                        } else {
                            365.0
                        }
                    };
                    days / days_in_year
                }
                2 => days / 360.0,
                3 => days / 365.0,
                4 => {
                    let d360 = model.fn_days360(
                        &[
                            Node::NumberKind(start_serial as f64),
                            Node::NumberKind(end_serial as f64),
                            Node::NumberKind(1.0),
                        ],
                        cell,
                    );
                    if let CalcResult::Number(n) = d360 {
                        n / 360.0
                    } else {
                        return d360;
                    }
                }
                _ => return CalcResult::new_error(Error::NUM, cell, "Invalid basis".to_string()),
            };
            CalcResult::Number(result.abs())
        })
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
        let model = crate::test::util::new_empty_model();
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
                            let actual =
                                model.networkdays_result(start, end, &weekend, &holidays, cell);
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
    fn test_is_feb29_between_consecutive_years() {
        // Same leap year, spanning Feb 29.
        let d1 = chrono::NaiveDate::from_ymd_opt(2020, 2, 28).unwrap();
        let d2 = chrono::NaiveDate::from_ymd_opt(2020, 3, 1).unwrap();
        assert!(is_feb29_between_consecutive_years(d1, d2));
    }

    #[test]
    fn test_is_feb29_between_consecutive_years_false() {
        // Non-leap year, no Feb 29 in range.
        let d1 = chrono::NaiveDate::from_ymd_opt(2021, 2, 28).unwrap();
        let d2 = chrono::NaiveDate::from_ymd_opt(2021, 3, 1).unwrap();
        assert!(!is_feb29_between_consecutive_years(d1, d2));

        // Leap year, but the period starts after Feb 29 (March).
        let d3 = chrono::NaiveDate::from_ymd_opt(1992, 3, 4).unwrap();
        let d4 = chrono::NaiveDate::from_ymd_opt(1993, 3, 1).unwrap();
        assert!(!is_feb29_between_consecutive_years(d3, d4));
    }
}
