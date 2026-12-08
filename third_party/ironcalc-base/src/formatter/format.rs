use chrono::Datelike;

use crate::{constants::EXCEL_PRECISION, locale::Locale, number_format::format_decimal_abs};

use super::{
    dates::{date_to_serial_number, from_excel_date},
    lexer::Compare,
    parser::{ParsePart, Parser, TextToken},
};

pub struct Formatted {
    pub color: Option<i32>,
    pub text: String,
    pub error: Option<String>,
}

// Shared by token-based formats and the raw fraction-pattern renderer.
pub(super) fn select_conditional_section(
    conditions: &[Option<&(Compare, f64)>],
    value: f64,
) -> Option<usize> {
    let mut fallback = None;
    for (index, condition) in conditions.iter().take(3).enumerate() {
        let matches = match condition {
            Some((Compare::Equal, threshold)) => value == *threshold,
            Some((Compare::NotEqual, threshold)) => value != *threshold,
            Some((Compare::LessThan, threshold)) => value < *threshold,
            Some((Compare::GreaterThan, threshold)) => value > *threshold,
            Some((Compare::LessOrEqualThan, threshold)) => value <= *threshold,
            Some((Compare::GreaterOrEqualThan, threshold)) => value >= *threshold,
            None => {
                fallback.get_or_insert(index);
                false
            }
        };
        if matches {
            return Some(index);
        }
    }
    fallback
}

pub(super) fn conditional_number_value(value: f64, condition: Option<&(Compare, f64)>) -> f64 {
    let matches_negative_only = match condition {
        Some((Compare::LessThan, limit)) => *limit <= 0.0 && value < *limit,
        Some((Compare::LessOrEqualThan, limit)) => *limit < 0.0 && value <= *limit,
        Some((Compare::Equal, limit)) => *limit < 0.0 && value == *limit,
        _ => false,
    };
    if matches_negative_only {
        value.abs()
    } else {
        value
    }
}

fn scientific_parts(value: f64, precision: usize, integer_digits: i32) -> Option<(f64, i32)> {
    let step = integer_digits.max(1);
    // Preserve input precision until the coefficient's decimal position is
    // known, then apply the same decimal rounding as fixed-point formats.
    let scientific = format!("{value:e}");
    let (coefficient, exponent) = scientific.split_once('e')?;
    let mut coefficient = coefficient.parse::<f64>().ok()?;
    let mut exponent = exponent.parse::<i32>().ok()?;
    let shift = exponent.rem_euclid(step);
    coefficient *= 10.0_f64.powi(shift);
    exponent -= shift;
    if !coefficient.is_finite() {
        return None;
    }
    coefficient = format_decimal_abs(coefficient.abs(), precision as i32)
        .parse::<f64>()
        .ok()?
        .copysign(coefficient);
    let limit = 10.0_f64.powi(step);
    if coefficient.abs() >= limit {
        coefficient /= limit;
        exponent += step;
    }
    coefficient.is_finite().then_some((coefficient, exponent))
}

/// Return true if we need to add a separator in position digit_index
/// It normally happens if if digit_index -1 is 3, 6, 9,... digit_index ≡ 1 mod 3
fn use_group_separator(use_thousands: bool, digit_index: i32, group_sizes: &str) -> bool {
    if use_thousands {
        if group_sizes == "#,##0.###" {
            if digit_index > 1 && (digit_index - 1) % 3 == 0 {
                return true;
            }
        } else if group_sizes == "#,##,##0.###"
            && (digit_index == 3 || (digit_index > 3 && digit_index % 2 == 0))
        {
            return true;
        }
    }
    false
}

pub fn format_number(value_original: f64, format: &str, locale: &Locale) -> Formatted {
    // Jade: fractions (`# ?/?`, `?/8`), which the token parser does not model.
    if let Some(formatted) = super::fraction::format_fraction(value_original, format, locale) {
        return formatted;
    }
    let mut parser = Parser::new(format);
    parser.parse();
    let parts = parser.parts;
    // There are four parts:
    // 1) Positive numbers
    // 2) Negative numbers
    // 3) Zero
    // 4) Text
    // If you specify only one section of format code, the code in that section is used for all numbers.
    // If you specify two sections of format code, the first section of code is used
    // for positive numbers and zeros, and the second section of code is used for negative numbers.
    // When you skip code sections in your number format,
    // you must include a semicolon for each of the missing sections of code.
    // You can use the ampersand (&) text operator to join, or concatenate, two values.
    let mut value = value_original;
    let part;
    let conditional = parts.iter().take(2).any(|part| part.condition().is_some());
    if conditional && (2..=4).contains(&parts.len()) {
        // Select using the signed input before formatting the chosen section.
        let conditions = parts.iter().map(ParsePart::condition).collect::<Vec<_>>();
        let Some(selected) = select_conditional_section(&conditions, value) else {
            return Formatted {
                text: "#VALUE!".into(),
                color: None,
                error: Some("No matching number format section".into()),
            };
        };
        part = &parts[selected];
    } else {
        match parts.len() {
            1 => {
                part = &parts[0];
            }
            2 => {
                if value >= 0.0 {
                    part = &parts[0]
                } else {
                    value = -value;
                    part = &parts[1];
                }
            }
            3 => {
                if value > 0.0 {
                    part = &parts[0]
                } else if value < 0.0 {
                    value = -value;
                    part = &parts[1];
                } else {
                    value = 0.0;
                    part = &parts[2];
                }
            }
            4 => {
                if value > 0.0 {
                    part = &parts[0]
                } else if value < 0.0 {
                    value = -value;
                    part = &parts[1];
                } else {
                    value = 0.0;
                    part = &parts[2];
                }
            }
            _ => {
                return Formatted {
                    text: "#VALUE!".to_owned(),
                    color: None,
                    error: Some("Too many parts".to_owned()),
                };
            }
        }
    }
    match part {
        ParsePart::Error(..) => Formatted {
            text: "#VALUE!".to_owned(),
            color: None,
            error: Some("Problem parsing format string".to_owned()),
        },
        ParsePart::General(..) => {
            // FIXME: This is "General formatting"
            // We should have different codepaths for general formatting and errors
            let value_abs = value.abs();
            if (1.0e-8..1.0e+11).contains(&value_abs) {
                let mut text = format!("{value:.9}");
                text = text.trim_end_matches('0').trim_end_matches('.').to_string();
                if locale.numbers.symbols.decimal != "." {
                    text = text.replace('.', &locale.numbers.symbols.decimal.to_string());
                }
                Formatted {
                    text,
                    color: None,
                    error: None,
                }
            } else {
                if value_abs == 0.0 {
                    return Formatted {
                        text: "0".to_string(),
                        color: None,
                        error: None,
                    };
                }
                // Let decimal formatting normalize any carry into the
                // exponent; scaling manually could produce 10E+11 or overflow.
                let scientific = format!("{value:.5e}");
                let Some((s, exponent)) = scientific.split_once('e') else {
                    return Formatted {
                        text: "#VALUE!".into(),
                        color: None,
                        error: Some("Invalid numeric value".into()),
                    };
                };
                let exponent: i32 = exponent.parse().unwrap_or(0);
                let sign = if exponent < 0 { '-' } else { '+' };
                let mut text = format!(
                    "{}E{}{:02}",
                    s.trim_end_matches('0').trim_end_matches('.'),
                    sign,
                    exponent.unsigned_abs()
                );
                if locale.numbers.symbols.decimal != "." {
                    text = text.replace('.', &locale.numbers.symbols.decimal.to_string());
                }
                Formatted {
                    text,
                    color: None,
                    error: None,
                }
            }
        }
        ParsePart::Date(p) => {
            let tokens = &p.tokens;
            let mut text = "".to_string();
            // Round once before extracting components, so binary serials never
            // format an exact minute as 02:29:60 and midnight carries the date.
            let precision = tokens
                .iter()
                .filter_map(|token| match token {
                    TextToken::FractionalSecond(places) => Some(*places),
                    _ => None,
                })
                .max()
                .unwrap_or(0);
            let scale = 10u32.pow(precision as u32);
            let ticks = (value * 86400.0 * f64::from(scale)).round();
            let total_seconds = (ticks / f64::from(scale)).floor() as i64;
            let fraction = ticks.rem_euclid(f64::from(scale)) as u32;
            let clock_seconds = total_seconds.rem_euclid(86400);
            let hours = (clock_seconds / 3600) as f64;
            let minutes = ((clock_seconds % 3600) / 60) as f64;
            let seconds = (clock_seconds % 60) as f64;
            let has_clock = tokens.iter().any(|token| {
                matches!(
                    token,
                    TextToken::Hour
                        | TextToken::HourPadded
                        | TextToken::Minute
                        | TextToken::MinutePadded
                        | TextToken::Second
                        | TextToken::SecondPadded
                        | TextToken::AMPM(_, _)
                        | TextToken::ElapsedHour
                        | TextToken::ElapsedHourPadded
                        | TextToken::ElapsedMinute
                        | TextToken::ElapsedMinutePadded
                        | TextToken::ElapsedSecond
                        | TextToken::ElapsedSecondPadded
                )
            });
            let serial = if has_clock {
                total_seconds.div_euclid(86400)
            } else {
                value as i64
            };
            let date = from_excel_date(serial).ok();
            // Excel's fictional 29 February 1900 reads as the 28th's month
            // and year, and as the 29th.
            let leap_day_1900 = serial == 60 && !crate::date_system::is_1904();
            for token in tokens {
                match token {
                    TextToken::Literal(c) => {
                        text = format!("{text}{c}");
                    }
                    TextToken::Text(t) => {
                        text = format!("{text}{t}");
                    }
                    TextToken::Ghost(_) => {
                        // we just leave a whitespace
                        // This is what the TEXT function does
                        text = format!("{text} ");
                    }
                    TextToken::Spacer(_) => {
                        // we just leave a whitespace
                        // This is what the TEXT function does
                        text = format!("{text} ");
                    }
                    TextToken::Raw => {
                        text = format!("{text}{value}");
                    }
                    TextToken::Digit(_) => {}
                    TextToken::Period => {}
                    TextToken::Day => match date {
                        Some(date) => {
                            let day = if leap_day_1900 {
                                29
                            } else {
                                date.day() as usize
                            };
                            text = format!("{text}{day}");
                        }
                        None => {
                            return Formatted {
                                text: "#VALUE!".to_owned(),
                                color: None,
                                error: Some(format!("Invalid date value: '{value}'")),
                            }
                        }
                    },
                    TextToken::DayPadded => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let day = if leap_day_1900 {
                            29
                        } else {
                            date.day() as usize
                        };
                        text = format!("{text}{day:02}");
                    }
                    TextToken::DayNameShort => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let mut day = date.weekday().number_from_monday() as usize;
                        if day == 7 {
                            day = 0;
                        }
                        text = format!("{}{}", text, locale.dates.day_names_short[day]);
                    }
                    TextToken::Era(_) | TextToken::EraYear(_) | TextToken::JapaneseWeekday(_) => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        text.push_str(&super::japanese::render(token, date));
                    }
                    TextToken::DayName => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let mut day = date.weekday().number_from_monday() as usize;
                        if day == 7 {
                            day = 0;
                        }
                        text = format!("{}{}", text, locale.dates.day_names[day]);
                    }
                    TextToken::Month => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let month = date.month() as usize;
                        text = format!("{text}{month}");
                    }
                    TextToken::MonthPadded => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let month = date.month() as usize;
                        text = format!("{text}{month:02}");
                    }
                    TextToken::MonthNameShort => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let month = date.month() as usize;
                        text = format!("{}{}", text, locale.dates.months_short[month - 1]);
                    }
                    TextToken::MonthName => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let month = date.month() as usize;
                        text = format!("{}{}", text, locale.dates.months[month - 1]);
                    }
                    TextToken::MonthLetter => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        let month = date.month() as usize;
                        let months_letter = &locale.dates.months_letter[month - 1];
                        text = format!("{text}{months_letter}");
                    }
                    TextToken::YearShort => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        text = format!("{}{}", text, date.format("%y"));
                    }
                    TextToken::Year => {
                        let date = match date {
                            Some(d) => d,
                            None => {
                                return Formatted {
                                    text: "#VALUE!".to_owned(),
                                    color: None,
                                    error: Some(format!("Invalid date value: '{value}'")),
                                }
                            }
                        };
                        text = format!("{}{}", text, date.year());
                    }
                    TextToken::Hour => {
                        let mut hour = hours as i32;
                        if p.use_ampm {
                            if hour == 0 {
                                hour = 12;
                            } else if hour > 12 {
                                hour -= 12;
                            }
                        }
                        text = format!("{text}{hour}");
                    }
                    TextToken::HourPadded => {
                        let mut hour = hours as i32;
                        if p.use_ampm {
                            if hour == 0 {
                                hour = 12;
                            } else if hour > 12 {
                                hour -= 12;
                            }
                        }
                        text = format!("{text}{hour:02}");
                    }
                    TextToken::Second => {
                        let second = seconds as i32;
                        text = format!("{text}{second}");
                    }
                    TextToken::SecondPadded => {
                        let second = seconds as i32;
                        text = format!("{text}{second:02}");
                    }
                    TextToken::FractionalSecond(places) => {
                        let digits = fraction / 10u32.pow((precision - places) as u32);
                        text = format!("{text}.{digits:0width$}", width = *places);
                    }
                    TextToken::AMPM(am, pm) => {
                        let ampm = if hours < 12.0 { am } else { pm };
                        text = format!("{text}{ampm}");
                    }
                    TextToken::Minute => {
                        let minute = minutes as i32;
                        text = format!("{text}{minute}");
                    }
                    TextToken::MinutePadded => {
                        let minute = minutes as i32;
                        text = format!("{text}{minute:02}");
                    }
                    TextToken::ElapsedHour => {
                        let hour = total_seconds / 3600;
                        text = format!("{text}{hour}");
                    }
                    TextToken::ElapsedHourPadded => {
                        let hour = total_seconds / 3600;
                        text = format!("{text}{hour:02}");
                    }
                    TextToken::ElapsedMinute => {
                        let minute = total_seconds / 60;
                        text = format!("{text}{minute}");
                    }
                    TextToken::ElapsedMinutePadded => {
                        let minute = total_seconds / 60;
                        text = format!("{text}{minute:02}");
                    }
                    TextToken::ElapsedSecond => {
                        let second = total_seconds;
                        text = format!("{text}{second}");
                    }
                    TextToken::ElapsedSecondPadded => {
                        let second = total_seconds;
                        text = format!("{text}{second:02}");
                    }
                }
            }
            Formatted {
                text,
                color: p.color,
                error: None,
            }
        }
        ParsePart::Number(p) => {
            value = conditional_number_value(value, p.condition.as_ref());
            let mut text = "".to_string();
            if p.currency_literal_only && value < 0.0 {
                text.push('-');
            }
            let tokens = &p.tokens;
            value = value * 100.0_f64.powi(p.percent) / (1000.0_f64.powi(p.comma));
            if !value.is_finite() {
                return Formatted {
                    text: "#VALUE!".into(),
                    color: p.color,
                    error: Some("Invalid numeric value".into()),
                };
            }
            let mut exponent_part: Vec<char> = vec![];
            let mut exponent_is_negative = false;
            if p.is_scientific {
                // Round and normalize the coefficient together with the
                // exponent. Separate log/power scaling loses carries and can
                // overflow/underflow for otherwise finite input values.
                let parsed = scientific_parts(value, p.precision as usize, p.digit_count);
                let Some((coefficient, exponent)) = parsed else {
                    return Formatted {
                        text: "#VALUE!".into(),
                        color: p.color,
                        error: Some("Invalid scientific value".into()),
                    };
                };
                exponent_part = exponent.unsigned_abs().to_string().chars().collect();
                exponent_is_negative = exponent < 0;
                value = coefficient;
            }
            let l_exp = exponent_part.len() as i32;
            // Keep decimal carry and fractional digits together, avoiding a
            // second binary-float rounding after the integer/fraction split.
            let decimal = format_decimal_abs(value.abs(), p.precision);
            let (integer, fraction) = decimal.split_once('.').unwrap_or((&decimal, ""));
            let int_part: Vec<char> = if integer == "0" {
                Vec::new()
            } else {
                integer.chars().collect()
            };
            let fract_part: Vec<char> = fraction.trim_end_matches('0').chars().collect();
            // ln is the number of digits of the integer part of the value
            let ln = int_part.len() as i32;
            // digit count is the number of digit tokens ('0', '?' and '#') to the left of the decimal point
            let digit_count = p.digit_count;
            // digit_index points to the digit index in value that we have already formatted
            let mut digit_index = 0;
            let mut exponent_digit_index = 0;

            let symbols = &locale.numbers.symbols;
            let group_sizes = locale.numbers.decimal_formats.standard.to_owned();
            let group_separator = symbols.group.to_owned();
            let decimal_separator = symbols.decimal.to_owned();
            // Section selection already removes the sign for an ordinary
            // negative section. Decide from the rounded display digits rather
            // than comparing to one unit at the requested precision. Retain
            // the existing unsigned-zero policy until native captures resolve
            // the exact TEXT behavior of negative values rounded to zero.
            let mut sign_pending = value < 0.0 && (!int_part.is_empty() || !fract_part.is_empty());

            for token in tokens {
                match token {
                    TextToken::Literal(c) => {
                        text = format!("{text}{c}");
                    }
                    TextToken::Text(t) => {
                        text = format!("{text}{t}");
                    }
                    TextToken::Ghost(_) => {
                        // we just leave a whitespace
                        // This is what the TEXT function does
                        text = format!("{text} ");
                    }
                    TextToken::Spacer(_) => {
                        // we just leave a whitespace
                        // This is what the TEXT function does
                        text = format!("{text} ");
                    }
                    TextToken::Raw => {
                        text = format!("{text}{value}");
                    }
                    TextToken::Period => {
                        // A decimal point is visible at its specified position,
                        // even without following placeholders or before literals.
                        // `.00` omits a leading-zero placeholder, not actual
                        // nonzero integer digits.
                        if digit_count == 0 {
                            text.extend(int_part.iter());
                        }
                        text.push_str(&decimal_separator);
                    }
                    TextToken::Digit(digit) => {
                        if sign_pending && !digit.number.is_exponent() {
                            text = format!("-{text}");
                            sign_pending = false;
                        }
                        if digit.number.is_integer() {
                            // 1. Integer part
                            let index = digit.index;
                            let number_index = ln - digit_count + index;
                            if ln <= digit_count {
                                // The number of digits is less or equal than the number of digit tokens
                                // i.e. the value is 123 and the format_code is ##### (ln = 3 and digit_count = 5)
                                if !(number_index < 0 && digit.kind == '#') {
                                    let c = if number_index < 0 {
                                        if digit.kind == '0' {
                                            '0'
                                        } else {
                                            // digit.kind = '?'
                                            ' '
                                        }
                                    } else {
                                        int_part[number_index as usize]
                                    };
                                    let sep = if use_group_separator(
                                        p.use_thousands,
                                        // Suppressed leading `#` placeholders
                                        // do not consume actual integer digits.
                                        ln - number_index,
                                        &group_sizes,
                                    ) {
                                        &group_separator
                                    } else {
                                        ""
                                    };
                                    text = format!("{text}{c}{sep}");
                                }
                                digit_index += 1;
                            } else {
                                // The number is larger than the formatting code 12345 and 0##
                                // We just hit the first formatting digit (0 in the example above) so we write as many digits as we can (123 in the example)
                                for i in digit_index..number_index + 1 {
                                    let sep = if use_group_separator(
                                        p.use_thousands,
                                        ln - i,
                                        &group_sizes,
                                    ) {
                                        &group_separator
                                    } else {
                                        ""
                                    };
                                    text = format!("{}{}{}", text, int_part[i as usize], sep);
                                }
                                digit_index = number_index + 1;
                            }
                        } else if digit.number.is_decimal() {
                            // 2. After the decimal point
                            let index = digit.index as usize;
                            if index < fract_part.len() {
                                text.push(fract_part[index]);
                            } else if digit.kind == '0' {
                                text.push('0');
                            } else if digit.kind == '?' {
                                text.push(' ');
                            }
                        } else if digit.number.is_exponent() {
                            // 3. Exponent part
                            let index = digit.index;
                            if index == 0 {
                                if exponent_is_negative {
                                    text = format!("{text}E-");
                                } else if p.scientific_minus {
                                    text = format!("{text}E");
                                } else {
                                    text = format!("{text}E+");
                                }
                            }
                            let number_index = l_exp - (p.exponent_digit_count - index);
                            if l_exp <= p.exponent_digit_count {
                                if !(number_index < 0 && digit.kind == '#') {
                                    let c = if number_index < 0 {
                                        if digit.kind == '?' {
                                            ' '
                                        } else {
                                            '0'
                                        }
                                    } else {
                                        exponent_part[number_index as usize]
                                    };

                                    text = format!("{text}{c}");
                                }
                            } else {
                                for i in exponent_digit_index..number_index + 1 {
                                    text = format!("{}{}", text, exponent_part[i as usize]);
                                }
                                exponent_digit_index = number_index + 1;
                                digit_index += number_index + 1;
                            }
                        }
                    }
                    // Date tokens should not be present
                    TextToken::Day => {}
                    TextToken::DayPadded => {}
                    TextToken::DayNameShort => {}
                    TextToken::DayName => {}
                    TextToken::Era(_) => {}
                    TextToken::EraYear(_) => {}
                    TextToken::JapaneseWeekday(_) => {}
                    TextToken::Month => {}
                    TextToken::MonthPadded => {}
                    TextToken::MonthNameShort => {}
                    TextToken::MonthName => {}
                    TextToken::MonthLetter => {}
                    TextToken::YearShort => {}
                    TextToken::Year => {}
                    TextToken::Hour => {}
                    TextToken::HourPadded => {}
                    TextToken::Minute => {}
                    TextToken::MinutePadded => {}
                    TextToken::Second => {}
                    TextToken::SecondPadded => {}
                    TextToken::FractionalSecond(_) => {}
                    TextToken::AMPM(_, _) => {}
                    TextToken::ElapsedHour => {}
                    TextToken::ElapsedHourPadded => {}
                    TextToken::ElapsedMinute => {}
                    TextToken::ElapsedMinutePadded => {}
                    TextToken::ElapsedSecond => {}
                    TextToken::ElapsedSecondPadded => {}
                }
            }
            Formatted {
                text,
                color: p.color,
                error: None,
            }
        }
    }
}

fn parse_day(day_str: &str) -> Result<(u32, String), String> {
    let bytes = day_str.bytes();
    let bytes_len = bytes.len();
    if bytes_len <= 2 {
        match day_str.parse::<u32>() {
            Ok(y) => {
                if bytes_len == 2 {
                    return Ok((y, "dd".to_string()));
                } else {
                    return Ok((y, "d".to_string()));
                }
            }
            Err(_) => return Err("Not a valid day".to_string()),
        }
    }
    Err("Not a valid day".to_string())
}

fn parse_month(month_str: &str, locale: &Locale) -> Result<(u32, String), String> {
    let bytes = month_str.bytes();
    let bytes_len = bytes.len();
    if bytes_len <= 2 {
        match month_str.parse::<u32>() {
            Ok(y) => {
                if bytes_len == 2 {
                    return Ok((y, "mm".to_string()));
                } else {
                    return Ok((y, "m".to_string()));
                }
            }
            Err(_) => return Err("Not a valid month".to_string()),
        }
    }

    let month_names_short = &locale.dates.months_short;
    let month_names_long = &locale.dates.months;
    if let Some(m) = month_names_short.iter().position(|r| r == month_str) {
        return Ok((m as u32 + 1, "mmm".to_string()));
    }
    if let Some(m) = month_names_long.iter().position(|r| r == month_str) {
        return Ok((m as u32 + 1, "mmmm".to_string()));
    }
    Err("Not a valid month".to_string())
}

fn parse_year(year_str: &str) -> Result<(i32, String), String> {
    // year is either 2 digits or 4 digits
    // 23 -> 2023
    // 75 -> 1975
    // 30 is the split number (yeah, that's not going to be a problem any time soon)
    // 30 => 1930
    // 29 => 2029
    let bytes = year_str.bytes();
    let bytes_len = bytes.len();
    if bytes_len != 2 && bytes_len != 4 {
        return Err("Not a valid year".to_string());
    }
    match year_str.parse::<i32>() {
        Ok(y) => {
            if y < 30 {
                Ok((2000 + y, "yy".to_string()))
            } else if y < 100 {
                Ok((1900 + y, "yy".to_string()))
            } else {
                Ok((y, "yyyy".to_string()))
            }
        }
        Err(_) => Err("Not a valid year".to_string()),
    }
}

// Check if it is a date. Other spreadsheet engines support a wide variety of dates formats
// Here we support a small subset of them.
//
// The grammar is:
//
// date -> long_date | short_date | iso-date
// short_date -> month separator year
// long_date -> day separator month separator year
// iso_date -> long_year separator number_month separator number_day
// separator -> "/" | "-" | "."
// day -> number | padded number
// month -> number_month | name_month
// number_month -> number | padded number |
// name_month -> short name | full name
// year -> short_year | long year
//
// NOTE 1: The separator has to be the same
// NOTE 2: In some engines "2/3" is implemented ad "2/March of the present year"
// NOTE 3: I did not implement the "short date"
pub(crate) fn parse_date(value: &str, locale: &Locale) -> Result<(i32, String), String> {
    let separator = if value.contains('/') {
        '/'
    } else if value.contains('-') {
        '-'
    } else if value.contains('.') {
        '.'
    } else {
        return Err("Not a valid date".to_string());
    };

    let parts: Vec<&str> = value.split(separator).collect();
    if parts.iter().any(|part| part.starts_with(['+', '-'])) {
        return Err("Not a valid date".to_string());
    }
    let mut is_iso_date = false;
    let mut day_first = true;
    let (day_str, month_str, year_str) = if parts.len() == 3 {
        if parts[0].len() == 4 {
            // ISO date  yyyy-mm-dd
            if !parts[1].chars().all(char::is_numeric) {
                return Err("Not a valid date".to_string());
            }
            if !parts[2].chars().all(char::is_numeric) {
                return Err("Not a valid date".to_string());
            }
            is_iso_date = true;
            (parts[2], parts[1], parts[0])
        } else {
            //  localized date dd-mm-yyyy or mm-dd-yyyy
            // TODO: A bit hacky, but works for now
            if locale.dates.date_formats.short.starts_with('d') {
                (parts[0], parts[1], parts[2])
            } else {
                day_first = false;
                (parts[1], parts[0], parts[2])
            }
        }
    } else {
        return Err("Not a valid date".to_string());
    };
    let (day, day_format) = parse_day(day_str)?;
    let (month, month_format) = parse_month(month_str, locale)?;
    let (year, year_format) = parse_year(year_str)?;
    let serial_number = match date_to_serial_number(day, month, year) {
        Ok(n) => n,
        Err(_) => return Err("Not a valid date".to_string()),
    };
    if is_iso_date {
        Ok((
            serial_number,
            format!("yyyy{separator}{month_format}{separator}{day_format}"),
        ))
    } else if !day_first {
        Ok((
            serial_number,
            format!("{month_format}{separator}{day_format}{separator}{year_format}"),
        ))
    } else {
        Ok((
            serial_number,
            format!("{day_format}{separator}{month_format}{separator}{year_format}"),
        ))
    }
}

/// Parses a formatted number, returning the numeric value together with the format
/// Uses heuristics to guess the format string
/// "$ 123,345.678" => (123345.678, "$#,##0.00")
/// "30.34%" => (0.3034, "0.00%")
/// 100€ => (100, "100€")
pub(crate) fn parse_formatted_number(
    original: &str,
    currencies: &[&str],
    locale: &Locale,
) -> Result<(f64, Option<String>), String> {
    let value = original.trim();
    let scientific_format = "0.00E+00";

    let symbols = &locale.numbers.symbols;
    let decimal_separator = symbols.decimal.chars().next().unwrap_or('.');
    let group_separator = symbols.group.chars().next().unwrap_or(',');
    let parse_number = |text| parse_number(text, decimal_separator, group_separator, None, 0);

    // Check if it is a percentage
    if let Some(p) = value.strip_suffix('%') {
        let (f, options) = parse_number(p.trim())?;
        if options.is_scientific {
            return Ok((f / 100.0, Some(scientific_format.to_string())));
        }
        // We ignore the separator
        if options.decimal_digits > 0 {
            // Percentage format with decimals
            return Ok((f / 100.0, Some("#,##0.00%".to_string())));
        }
        // Percentage format standard
        return Ok((f / 100.0, Some("#,##0%".to_string())));
    }

    // check if it is a currency in currencies
    for currency in currencies {
        if let Some(p) = value.strip_prefix(&format!("-{currency}")) {
            let (f, options) = parse_number(p.trim())?;
            if options.is_scientific {
                return Ok((f, Some(scientific_format.to_string())));
            }
            if options.decimal_digits > 0 {
                return Ok((-f, Some(format!("{currency}#,##0.00"))));
            }
            return Ok((-f, Some(format!("{currency}#,##0"))));
        } else if let Some(p) = value.strip_prefix(currency) {
            let (f, options) = parse_number(p.trim())?;
            if options.is_scientific {
                return Ok((f, Some(scientific_format.to_string())));
            }
            if options.decimal_digits > 0 {
                return Ok((f, Some(format!("{currency}#,##0.00"))));
            }
            return Ok((f, Some(format!("{currency}#,##0"))));
        } else if let Some(p) = value.strip_suffix(currency) {
            let (f, options) = parse_number(p.trim())?;
            if options.is_scientific {
                return Ok((f, Some(scientific_format.to_string())));
            }
            if options.decimal_digits > 0 {
                let currency_format = &format!("#,##0.00{currency}");
                return Ok((f, Some(currency_format.to_string())));
            }
            let currency_format = &format!("#,##0{currency}");
            return Ok((f, Some(currency_format.to_string())));
        }
    }

    // check if it is a date. NOTE: we don't trim the original here
    if let Ok((serial_number, format)) = parse_date(original, locale) {
        return Ok((serial_number as f64, Some(format)));
    }

    // Lastly we check if it is a number
    let (f, options) = parse_number(value)?;
    if options.is_scientific {
        return Ok((f, Some(scientific_format.to_string())));
    }
    if options.has_commas {
        if options.decimal_digits > 0 {
            // group separator and two decimal points
            return Ok((f, Some("#,##0.00".to_string())));
        }
        // Group separator and no decimal points
        return Ok((f, Some("#,##0".to_string())));
    }
    Ok((f, None))
}

fn strip_sign(text: &str) -> (Option<bool>, &str) {
    match text.as_bytes().first() {
        Some(b'+') => (Some(false), text[1..].trim_start_matches(' ')),
        Some(b'-') => (Some(true), text[1..].trim_start_matches(' ')),
        _ => (None, text),
    }
}

fn strip_accounting(text: &str) -> (bool, &str) {
    match text
        .strip_prefix('(')
        .and_then(|text| text.strip_suffix(')'))
    {
        Some(inner) => (true, inner.trim_matches(' ')),
        None => (false, text),
    }
}

pub(crate) fn parse_prefixed_percent_number_text(original: &str, locale: &Locale) -> Option<f64> {
    let (outer_accounting, text) = strip_accounting(original.trim_matches(' '));
    let (leading_sign, text) = strip_sign(text);
    let text = text.strip_prefix(['%', '％'])?.trim_start_matches(' ');
    let (inner_accounting, text) = strip_accounting(text);
    let (inner_sign, text) = strip_sign(text);
    let signs = [
        outer_accounting,
        inner_accounting,
        leading_sign.is_some(),
        inner_sign.is_some(),
    ];
    if signs.into_iter().filter(|signed| *signed).count() > 1 || text.starts_with(['+', '-']) {
        return None;
    }

    let digits: String = text
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            _ => c,
        })
        .collect();
    let group = locale.numbers.symbols.group.chars().next().unwrap_or(',');
    let decimal = locale.numbers.symbols.decimal.chars().next().unwrap_or('.');
    let number = parse_number(&digits, decimal, group, Some(EXCEL_PRECISION), -2)
        .ok()
        .map(|(number, _)| number)
        .or_else(|| parse_percent_fraction(original, &digits))?;
    if !number.is_finite() {
        return None;
    }
    if number.is_subnormal() {
        return Some(0.0);
    }
    let negative =
        outer_accounting || inner_accounting || leading_sign.or(inner_sign) == Some(true);
    Some(if negative { -number } else { number })
}

/// Parse the number text accepted by BASE, DECIMAL, and the bit functions.
/// Cell input uses the general formatting parser above.
pub(crate) fn parse_conversion_number_text(original: &str, locale: &Locale) -> Option<f64> {
    if let Some(number) = parse_prefixed_percent_number_text(original, locale) {
        return Some(number);
    }

    let group_separator = locale.numbers.symbols.group.chars().next().unwrap_or(',');
    let decimal_separator = locale.numbers.symbols.decimal.chars().next().unwrap_or('.');
    let bytes = original.as_bytes();
    if original.char_indices().any(|(index, character)| {
        character != ' '
            && character.is_whitespace()
            && !(character == group_separator
                && index > 0
                && bytes[index - 1].is_ascii_digit()
                && bytes
                    .get(index + character.len_utf8())
                    .is_some_and(u8::is_ascii_digit))
    }) {
        return None;
    }

    let original = original.trim_matches(' ');
    let (text, suffix_percent) = original
        .strip_suffix('%')
        .map_or((original, false), |text| (text.trim_end_matches(' '), true));
    let (outer_accounting, text) = strip_accounting(text);
    let (leading_sign, text) = strip_sign(text);
    if outer_accounting && leading_sign.is_some() {
        return None;
    }
    let locale_currency = locale.currency.symbol.as_str();
    let currency = ["$", "＄", "€", "¥", "￥", locale_currency]
        .into_iter()
        .filter(|prefix| !prefix.is_empty())
        .find_map(|prefix| text.strip_prefix(prefix));
    let (inner_accounting, inner_sign, text, has_currency) = if let Some(text) = currency {
        let (inner_accounting, text) = strip_accounting(text.trim_start_matches(' '));
        let (inner_sign, text) = strip_sign(text);
        let already_signed = outer_accounting || leading_sign.is_some();
        if (already_signed && (inner_accounting || inner_sign.is_some()))
            || (inner_accounting && inner_sign.is_some())
        {
            return None;
        }
        (inner_accounting, inner_sign, text, true)
    } else {
        let localized_suffix =
            (!matches!(locale_currency, "" | "$" | "＄" | "¥" | "￥")).then_some(locale_currency);
        let suffix = text
            .strip_suffix('€')
            .or_else(|| localized_suffix.and_then(|currency| text.strip_suffix(currency)));
        (
            false,
            None,
            suffix.unwrap_or(text).trim_end_matches(' '),
            suffix.is_some(),
        )
    };
    if text.starts_with(['+', '-']) {
        return None;
    }
    let (text, percent) = match text.strip_suffix('%') {
        Some(_) if suffix_percent => return None,
        Some(text) => (text.trim_end_matches(' '), true),
        None => (text, suffix_percent),
    };
    if percent && has_currency {
        return None;
    }

    let number = parse_number(
        text,
        decimal_separator,
        group_separator,
        Some(EXCEL_PRECISION),
        if percent { -2 } else { 0 },
    )
    .ok()
    .map(|(number, _)| number)
    .or_else(|| {
        if percent {
            parse_percent_fraction(original, text)
        } else {
            None
        }
    })?;
    if number.is_subnormal() {
        return Some(0.0);
    }
    let negative =
        outer_accounting || inner_accounting || leading_sign.or(inner_sign) == Some(true);
    Some(if negative { -number } else { number })
}

const MAX_FRACTION_TEXT_LENGTH: usize = 255;

fn parse_percent_fraction(original: &str, fraction: &str) -> Option<f64> {
    if original.len() > MAX_FRACTION_TEXT_LENGTH {
        return None;
    }
    parse_fraction(fraction, true)
}

pub(crate) fn parse_mixed_fraction_text(text: &str) -> Option<f64> {
    parse_fraction(text, false)
}

fn parse_fraction(text: &str, percent: bool) -> Option<f64> {
    if text.len() > MAX_FRACTION_TEXT_LENGTH {
        return None;
    }
    let (whole, fraction) = text.trim_matches(' ').split_once(' ')?;
    let (numerator, denominator) = fraction.split_once('/')?;
    let component = |part: &str| {
        if part.len() > 5 || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        part.parse::<i16>().ok().map(f64::from)
    };
    let denominator = component(denominator)?;
    if denominator == 0.0 {
        return None;
    }
    let negative = whole.starts_with('-');
    let whole = whole.strip_prefix(['+', '-']).unwrap_or(whole);
    if !whole.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (whole, _) = parse_number(
        whole,
        '.',
        ',',
        Some(EXCEL_PRECISION),
        if percent { -2 } else { 0 },
    )
    .ok()?;
    let fraction = component(numerator)? / denominator;
    // Excel scales both parts before adding them, which can affect rounding.
    let value = whole + if percent { fraction / 100.0 } else { fraction };
    Some(if negative { -value } else { value })
}

struct NumberOptions {
    has_commas: bool,
    is_scientific: bool,
    decimal_digits: usize,
}

pub(crate) fn number_text_exponent_in_range(coefficient: &str, exponent: &str) -> bool {
    exponent
        .parse::<i32>()
        .is_ok_and(|exponent| decimal_exponent_in_range(coefficient, exponent))
}

fn decimal_exponent_in_range(coefficient: &str, exponent: i32) -> bool {
    let coefficient = coefficient.trim_start_matches(['+', '-']);
    let point = coefficient.find('.').unwrap_or(coefficient.len()) as i32;
    let leading_zeros = coefficient
        .bytes()
        .filter(|&digit| digit != b'.')
        .take_while(|&digit| digit == b'0')
        .count() as i32;
    // Excel validates the decimal exponent after shifting the point
    // past the first significant digit, even for a zero coefficient.
    let adjustment = point - leading_zeros - 1;
    (-309..=307).contains(&exponent.saturating_add(adjustment))
}

// tries to parse 'value' as a number.
// If it is a number it either uses commas as thousands separator or it does not
fn parse_number(
    value: &str,
    decimal_separator: char,
    group_separator: char,
    text_precision: Option<usize>,
    exponent_adjustment: i32,
) -> Result<(f64, NumberOptions), String> {
    let mut position = 0;
    let characters: Vec<char> = value.chars().collect();
    let len = characters.len();
    if len == 0 {
        return Err("Cannot parse number".to_string());
    }
    let mut chars = String::from("");
    let mut group_separator_index = Vec::new();
    // get the sign
    let sign = if characters[0] == '-' {
        position += 1;
        -1.0
    } else if characters[0] == '+' {
        position += 1;
        1.0
    } else {
        1.0
    };

    if position >= len {
        return Err("Cannot parse number".to_string());
    }

    if characters[position] == group_separator {
        return Err("Cannot parse number".to_string());
    }

    // Count significant decimal digits before converting to binary64. A
    // rounded float no longer identifies which digits were present in the text.
    let mut significant_digits = 0;
    let mut append_digit = |digits: &mut String, digit| {
        if digit != '0' || significant_digits > 0 {
            significant_digits += 1;
        }
        digits.push(
            if text_precision.is_some_and(|limit| significant_digits > limit) {
                '0'
            } else {
                digit
            },
        );
    };
    // numbers before the decimal point
    while position < len {
        let x = characters[position];
        if x.is_ascii_digit() {
            append_digit(&mut chars, x);
        } else if x == group_separator {
            group_separator_index.push(chars.len());
        } else {
            break;
        }
        position += 1;
    }
    if text_precision.is_some()
        && (group_separator_index
            .first()
            .is_some_and(|&first| chars.as_bytes()[..first].iter().all(|&digit| digit == b'0'))
            || group_separator_index.last() == Some(&chars.len())
            || group_separator_index
                .windows(2)
                .any(|group| group[0] == group[1]))
    {
        return Err("Invalid grouping".to_string());
    }
    // Check the group separator is in multiples of three
    for index in &group_separator_index {
        if (chars.len() - index) % 3 != 0 {
            return Err("Cannot parse number".to_string());
        }
    }
    let mut decimal_digits = 0;
    if position < len && characters[position] == decimal_separator {
        // numbers after the decimal point
        chars.push('.');
        position += 1;
        let start_position = 0;
        while position < len {
            let x = characters[position];
            if x.is_ascii_digit() {
                append_digit(&mut chars, x);
            } else {
                break;
            }
            position += 1;
        }
        decimal_digits = position - start_position;
    }
    let mut is_scientific = false;
    if position + 1 < len && (characters[position] == 'e' || characters[position] == 'E') {
        // exponential side
        is_scientific = true;
        let x = characters[position + 1];
        if x == '-' || x == '+' || x.is_ascii_digit() {
            chars.push('e');
            chars.push(x);
            position += 2;
            while position < len {
                let x = characters[position];
                if x.is_ascii_digit() {
                    chars.push(x);
                } else {
                    break;
                }
                position += 1;
            }
        }
    }
    if position != len {
        return Err("Could not parse number".to_string());
    };
    if text_precision.is_some() {
        let (coefficient, exponent) = chars.split_once('e').unwrap_or((&chars, "0"));
        // Formula text applies the percent shift before validating the range
        // or converting to binary64, including values such as 1E309%.
        let exponent = exponent
            .parse::<i32>()
            .map_err(|_| "Number is out of range".to_string())?
            .saturating_add(exponent_adjustment);
        if !decimal_exponent_in_range(coefficient, exponent) {
            return Err("Number is out of range".to_string());
        }
        if exponent_adjustment != 0 {
            chars = format!("{coefficient}e{exponent}");
        }
    }
    let number = chars
        .parse::<f64>()
        .map_err(|_| "Failed to parse to double".to_string())?;
    Ok((
        sign * number,
        NumberOptions {
            has_commas: !group_separator_index.is_empty(),
            is_scientific,
            decimal_digits,
        },
    ))
}
