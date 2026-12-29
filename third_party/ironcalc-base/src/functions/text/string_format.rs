// DOLLAR, FIXED, NUMBERVALUE, PROPER, REPLACE, ARRAYTOTEXT

use crate::{
    calc_result::CalcResult,
    cast::array_node_to_string,
    constants::EXCEL_PRECISION,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    locale::Locale,
    model::Model,
};

use super::common::{broadcast_text, TextArg};

fn format_thousands(s: &str) -> String {
    let mut result = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            result.push(',');
        }
        result.push(c);
    }
    result.chars().rev().collect()
}

/// Round decimal digits directly, without narrowing large integers to u64 or
/// scaling a floating-point number beyond its finite range.
fn format_abs(value: f64, decimals: i32, use_thousands: bool) -> String {
    let decimal = crate::number_format::format_decimal_abs(value, decimals);
    if !use_thousands {
        return decimal;
    }
    match decimal.split_once('.') {
        Some((integer, fraction)) => format!("{}.{}", format_thousands(integer), fraction),
        None => format_thousands(&decimal),
    }
}

fn decimal_places(value: f64) -> Option<i32> {
    if !value.is_finite() || value.trunc() > 127.0 {
        return None;
    }
    // Every finite Excel number rounds to zero below this decimal position.
    Some(value.trunc().max(-309.0) as i32)
}
impl<'a> Model<'a> {
    /// DOLLAR(number, [decimals])
    pub(crate) fn fn_dollar(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.fixed_text(args, cell, true)
    }

    /// FIXED(number, [decimals], [no_commas])
    pub(crate) fn fn_fixed(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.fixed_text(args, cell, false)
    }

    fn fixed_text(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        currency: bool,
    ) -> CalcResult {
        if args.is_empty() || args.len() > if currency { 2 } else { 3 } {
            return CalcResult::new_args_number_error(cell);
        }
        let mut operands = Vec::with_capacity(3);
        for index in 0..3 {
            let value = match args.get(index) {
                Some(arg) if index != 1 || !matches!(arg, Node::EmptyArgKind) => {
                    match self.text_arg(arg, cell) {
                        Ok(value) => value,
                        Err(error) => return error,
                    }
                }
                _ if index == 1 => TextArg::Scalar(ArrayNode::Number(2.0)),
                _ => TextArg::Scalar(ArrayNode::Boolean(false)),
            };
            operands.push(value);
        }
        let refs: Vec<_> = operands.iter().collect();
        broadcast_text(cell, &refs, |i, j| {
            let values: Option<Vec<_>> = operands.iter().map(|arg| arg.elem(i, j)).collect();
            let values = values.ok_or(Error::NA)?;
            let number = |value: &ArrayNode| -> Result<f64, Error> {
                match value {
                    ArrayNode::Number(n) => Ok(*n),
                    ArrayNode::Boolean(b) => Ok(if *b { 1.0 } else { 0.0 }),
                    ArrayNode::Empty => Ok(0.0),
                    ArrayNode::String(s) => self.text_position_number(s).ok_or(Error::VALUE),
                    ArrayNode::Error(error) => Err(error.clone()),
                }
            };
            let value = number(values[0])?;
            let decimals = decimal_places(number(values[1])?).ok_or(Error::VALUE)?;
            let no_commas = match values[2] {
                ArrayNode::Boolean(b) => *b,
                ArrayNode::Number(n) => *n != 0.0,
                ArrayNode::Empty => false,
                ArrayNode::String(s) if s.eq_ignore_ascii_case("true") => true,
                ArrayNode::String(s) if s.eq_ignore_ascii_case("false") => false,
                ArrayNode::String(_) => return Err(Error::VALUE),
                ArrayNode::Error(error) => return Err(error.clone()),
            };
            if !value.is_finite() {
                return Err(Error::VALUE);
            }
            let text = format_abs(value.abs(), decimals, !no_commas);
            Ok(ArrayNode::String(if currency {
                if value < 0.0 {
                    format!("(${text})")
                } else {
                    format!("${text}")
                }
            } else if value < 0.0 && text.bytes().any(|byte| matches!(byte, b'1'..=b'9')) {
                format!("-{text}")
            } else {
                text
            }))
        })
    }
    /// NUMBERVALUE(text, [decimal_separator], [group_separator])
    /// Converts text to a number using the given separators.
    pub(crate) fn fn_numbervalue(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.is_empty() || args.len() > 3 {
            return CalcResult::new_args_number_error(cell);
        }
        let mut operands = Vec::with_capacity(args.len());
        for arg in args {
            let value = match self.text_arg(arg, cell) {
                Ok(value) => value,
                Err(error) => return error,
            };
            operands.push(value);
        }
        let refs: Vec<_> = operands.iter().collect();
        broadcast_text(cell, &refs, |i, j| {
            let values: Option<Vec<_>> = operands.iter().map(|arg| arg.elem(i, j)).collect();
            let values = values.ok_or(Error::NA)?;
            let text = array_node_to_string(values[0])?;
            let decimal = values
                .get(1)
                .map(|value| array_node_to_string(value))
                .transpose()?;
            let group = values
                .get(2)
                .map(|value| array_node_to_string(value))
                .transpose()?;
            Ok(crate::cast::calc_result_to_array_node(parse_numbervalue(
                text,
                decimal.as_deref(),
                group.as_deref(),
                self.locale,
                cell,
            )))
        })
    }
    /// PROPER(text) — Converts text to title case (first letter of each word uppercase).
    pub(crate) fn fn_proper(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.apply_text_unary(args, cell, super::case_mapping::proper_case)
    }

    /// REPLACE(old_text, start_num, num_chars, new_text)
    /// Replaces num_chars characters starting at start_num (1-indexed) with new_text.
    pub(crate) fn fn_replace(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 4 {
            return CalcResult::new_args_number_error(cell);
        }
        let mut operands = Vec::with_capacity(4);
        for arg in args {
            match self.text_arg(arg, cell) {
                Ok(value) => operands.push(value),
                Err(error) => return error,
            }
        }
        let refs: Vec<_> = operands.iter().collect();
        broadcast_text(cell, &refs, |i, j| {
            let values: Option<Vec<_>> = operands.iter().map(|arg| arg.elem(i, j)).collect();
            let values = values.ok_or(Error::NA)?;
            let old = array_node_to_string(values[0])?;
            let number = |value: &ArrayNode| -> Result<f64, Error> {
                match value {
                    ArrayNode::Number(n) => Ok(*n),
                    ArrayNode::Boolean(b) => Ok(if *b { 1.0 } else { 0.0 }),
                    ArrayNode::Empty => Ok(0.0),
                    ArrayNode::String(s) => self.text_position_number(s).ok_or(Error::VALUE),
                    ArrayNode::Error(error) => Err(error.clone()),
                }
            };
            let start = number(values[1])?.floor();
            let count = number(values[2])?.floor();
            let new = array_node_to_string(values[3])?;
            if !(1.0..=32767.0).contains(&start) || !(0.0..=32767.0).contains(&count) {
                return Err(Error::VALUE);
            }
            let offset = start as usize - 1;
            let count = count as usize;
            let result = if self.calculation.utf16_text_indices {
                let mut units: Vec<_> = old.encode_utf16().collect();
                let start = offset.min(units.len());
                let end = start.saturating_add(count).min(units.len());
                units.splice(start..end, new.encode_utf16());
                String::from_utf16_lossy(&units)
            } else {
                let mut chars: Vec<_> = old.chars().collect();
                let start = offset.min(chars.len());
                let end = start.saturating_add(count).min(chars.len());
                chars.splice(start..end, new.chars());
                chars.into_iter().collect()
            };
            if result.encode_utf16().count() > 32767 {
                return Err(Error::VALUE);
            }
            Ok(ArrayNode::String(result))
        })
    }
}
fn parse_numbervalue(
    text: String,
    decimal_sep: Option<&str>,
    group_sep: Option<&str>,
    locale: &Locale,
    cell: CellReferenceIndex,
) -> CalcResult {
    let symbols = &locale.numbers.symbols;
    let decimal = symbols
        .decimal
        .encode_utf16()
        .next()
        .unwrap_or(u16::from(b'.'));
    let group = symbols
        .group
        .encode_utf16()
        .next()
        .unwrap_or(u16::from(b','));
    let Some(decimal_sep) = decimal_sep.map_or(Some(decimal), |s| s.encode_utf16().next()) else {
        return CalcResult::new_error(Error::VALUE, cell, "Invalid separators".into());
    };
    let Some(group_sep) = group_sep.map_or_else(
        || Some(if decimal_sep == group { decimal } else { group }),
        |s| s.encode_utf16().next(),
    ) else {
        return CalcResult::new_error(Error::VALUE, cell, "Invalid separators".into());
    };
    if decimal_sep == group_sep {
        return CalcResult::new_error(Error::VALUE, cell, "Invalid separators".to_string());
    }

    match normalize_numbervalue(&text, decimal_sep, group_sep, group)
        .and_then(|text| parse_numbervalue_text(&text))
    {
        Some(value) => CalcResult::Number(value),
        None => CalcResult::new_error(Error::VALUE, cell, "Cannot parse number".into()),
    }
}

fn normalize_numbervalue(
    text: &str,
    decimal_sep: u16,
    group_sep: u16,
    locale_group: u16,
) -> Option<String> {
    let mut cleaned = String::with_capacity(text.len());
    let mut decimal_seen = false;
    for c in text.chars() {
        if matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{3000}') {
            continue;
        }
        let unit = u16::try_from(u32::from(c)).ok()?;
        if unit == decimal_sep || (c == '．' && decimal_sep == u16::from(b'.')) {
            if decimal_seen {
                return None;
            }
            decimal_seen = true;
            cleaned.push('.');
        } else if unit == group_sep || (c == '，' && group_sep == u16::from(b',')) {
            if decimal_seen {
                return None;
            }
        } else if unit == locale_group || (c == '，' && locale_group == u16::from(b',')) {
            cleaned.push(',');
        } else {
            // The numeric parser also accepts a period after custom
            // separators have been processed.
            cleaned.push(match c {
                '.' | '+' | '-' | 'E' | 'e' | '%' | '(' | ')' | '0'..='9' => c,
                '．' => '.',
                '＋' => '+',
                '－' => '-',
                'Ｅ' | 'ｅ' => 'E',
                '％' => '%',
                '（' => '(',
                '）' => ')',
                _ => decimal_digit(unit)?,
            });
        }
    }
    Some(cleaned)
}

fn decimal_digit(unit: u16) -> Option<char> {
    // Non-ASCII digit blocks accepted by Excel's numeric text parser.
    const ZEROES: &[u16] = &[
        0x0660, 0x06f0, 0x0966, 0x09e6, 0x0a66, 0x0ae6, 0x0b66, 0x0be6, 0x0c66, 0x0ce6, 0x0d66,
        0x0e50, 0x0ed0, 0x0f20, 0x1040, 0x17e0, 0x1810, 0xff10,
    ];
    let index = ZEROES
        .partition_point(|zero| *zero <= unit)
        .checked_sub(1)?;
    let digit = unit - ZEROES[index];
    (digit < 10).then(|| char::from(b'0' + digit as u8))
}

fn parse_numbervalue_text(text: &str) -> Option<f64> {
    let core = text.trim_end_matches('%');
    if core.is_empty() {
        return Some(0.0);
    }
    let mut percents = text.len() - core.len();
    let (core, leading_percent) = if let Some(unsigned) = core.strip_prefix('%') {
        percents += 1;
        (unsigned, true)
    } else {
        (core, false)
    };

    let (magnitude, negative) = if let Some(accounting) = core
        .strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
    {
        let inside_percent = accounting
            .strip_prefix('%')
            .or_else(|| accounting.strip_suffix('%'));
        let magnitude = if let Some(stripped) = inside_percent {
            if leading_percent {
                return None;
            }
            percents += 1;
            stripped
        } else {
            accounting
        };
        (magnitude, true)
    } else {
        let negative = core.starts_with('-');
        let unsigned = core.strip_prefix(['+', '-']).unwrap_or(core);
        if let Some(magnitude) = unsigned.strip_prefix('%').filter(|_| !leading_percent) {
            percents += 1;
            (magnitude, negative)
        } else {
            (unsigned, negative)
        }
    };

    let mut value = parse_numbervalue_magnitude(magnitude)?;
    for _ in 0..percents {
        value /= 100.0;
        if value < f64::MIN_POSITIVE {
            return Some(0.0);
        }
    }
    Some(if negative && value != 0.0 {
        -value
    } else {
        value
    })
}

fn parse_numbervalue_magnitude(magnitude: &str) -> Option<f64> {
    let (mantissa, exponent) = match magnitude.split_once(['e', 'E']) {
        Some((m, e)) => (m, e.parse::<i64>().ok()?),
        None => (magnitude, 0),
    };
    if exponent > 308 {
        return None;
    }
    let integer = mantissa
        .split_once('.')
        .map_or(mantissa, |(integer, _)| integer);
    if integer.split_once(',').is_some_and(|(first, groups)| {
        first.bytes().all(|byte| byte == b'0') || groups.split(',').any(|group| group.len() < 3)
    }) {
        return None;
    }
    let mut digits = 0_i64;
    let mut decimal = None;
    let mut first_nonzero = None;
    let mut significand = 0_u64;
    let mut significant_digits = 0;
    for byte in mantissa.bytes() {
        match byte {
            b'.' if decimal.is_none() => decimal = Some(digits),
            b',' if decimal.is_none() => {}
            b'0'..=b'9' => {
                if byte != b'0' && first_nonzero.is_none() {
                    first_nonzero = Some(digits);
                }
                if first_nonzero.is_some() && significant_digits < EXCEL_PRECISION {
                    significand = significand * 10 + u64::from(byte - b'0');
                    significant_digits += 1;
                }
                digits += 1;
            }
            _ => return None,
        }
    }
    if digits == 0 {
        return None;
    }
    let Some(first_nonzero) = first_nonzero else {
        return (exponent >= -308).then_some(0.0);
    };
    let order = exponent.checked_add(decimal.unwrap_or(digits) - first_nonzero - 1)?;
    if !(-309..=307).contains(&order) {
        return None;
    }
    // Excel reads at most 15 significant decimal digits and flushes subnormals
    // to zero. Parse once to avoid a second rounding from multiplying by 10^n.
    let scale = order + 1 - significant_digits as i64;
    let value = format!("{significand}e{scale}").parse::<f64>().ok()?;
    Some(if value < f64::MIN_POSITIVE {
        0.0
    } else {
        value
    })
}
