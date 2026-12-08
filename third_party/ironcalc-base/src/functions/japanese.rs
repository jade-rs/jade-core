//! Japanese Excel (Jade addition): what a ja-JP Excel computes for its
//! double-byte text and its Japanese-only functions.
//!
//! - ASC / JIS turn full-width text half-width and back, katakana included
//!   (ガ ⇄ ｶﾞ).
//! - The *B functions count bytes as Shift_JIS does: one for ASCII and
//!   half-width katakana, two for everything else.
//! - DATESTRING writes a date in its era (令和06年01月15日); NUMBERSTRING
//!   writes a number in kanji (百二十三, 壱百弐拾参, 一二三).

use std::borrow::Cow;
use unicode_normalization::{
    char::{canonical_combining_class, decompose_canonical},
    is_nfc, UnicodeNormalization,
};
use unicode_script::{Script, UnicodeScript};

use super::date_and_time::{excel_serial_to_ymd, parse_datevalue_text};
use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    formatter::JAPANESE_ERAS,
    locale::Locale,
    model::Model,
    number_format::format_decimal_abs,
    types::Cell,
};

/// Full-width katakana and their half-width spelling (with ﾞ/ﾟ).
const KATAKANA: &[(char, &str)] = &[
    ('ァ', "ｧ"),
    ('ア', "ｱ"),
    ('ィ', "ｨ"),
    ('イ', "ｲ"),
    ('ゥ', "ｩ"),
    ('ウ', "ｳ"),
    ('ェ', "ｪ"),
    ('エ', "ｴ"),
    ('ォ', "ｫ"),
    ('オ', "ｵ"),
    ('カ', "ｶ"),
    ('ガ', "ｶﾞ"),
    ('キ', "ｷ"),
    ('ギ', "ｷﾞ"),
    ('ク', "ｸ"),
    ('グ', "ｸﾞ"),
    ('ケ', "ｹ"),
    ('ゲ', "ｹﾞ"),
    ('コ', "ｺ"),
    ('ゴ', "ｺﾞ"),
    ('サ', "ｻ"),
    ('ザ', "ｻﾞ"),
    ('シ', "ｼ"),
    ('ジ', "ｼﾞ"),
    ('ス', "ｽ"),
    ('ズ', "ｽﾞ"),
    ('セ', "ｾ"),
    ('ゼ', "ｾﾞ"),
    ('ソ', "ｿ"),
    ('ゾ', "ｿﾞ"),
    ('タ', "ﾀ"),
    ('ダ', "ﾀﾞ"),
    ('チ', "ﾁ"),
    ('ヂ', "ﾁﾞ"),
    ('ッ', "ｯ"),
    ('ツ', "ﾂ"),
    ('ヅ', "ﾂﾞ"),
    ('テ', "ﾃ"),
    ('デ', "ﾃﾞ"),
    ('ト', "ﾄ"),
    ('ド', "ﾄﾞ"),
    ('ナ', "ﾅ"),
    ('ニ', "ﾆ"),
    ('ヌ', "ﾇ"),
    ('ネ', "ﾈ"),
    ('ノ', "ﾉ"),
    ('ハ', "ﾊ"),
    ('バ', "ﾊﾞ"),
    ('パ', "ﾊﾟ"),
    ('ヒ', "ﾋ"),
    ('ビ', "ﾋﾞ"),
    ('ピ', "ﾋﾟ"),
    ('フ', "ﾌ"),
    ('ブ', "ﾌﾞ"),
    ('プ', "ﾌﾟ"),
    ('ヘ', "ﾍ"),
    ('ベ', "ﾍﾞ"),
    ('ペ', "ﾍﾟ"),
    ('ホ', "ﾎ"),
    ('ボ', "ﾎﾞ"),
    ('ポ', "ﾎﾟ"),
    ('マ', "ﾏ"),
    ('ミ', "ﾐ"),
    ('ム', "ﾑ"),
    ('メ', "ﾒ"),
    ('モ', "ﾓ"),
    ('ャ', "ｬ"),
    ('ヤ', "ﾔ"),
    ('ュ', "ｭ"),
    ('ユ', "ﾕ"),
    ('ョ', "ｮ"),
    ('ヨ', "ﾖ"),
    ('ラ', "ﾗ"),
    ('リ', "ﾘ"),
    ('ル', "ﾙ"),
    ('レ', "ﾚ"),
    ('ロ', "ﾛ"),
    ('ワ', "ﾜ"),
    ('ヲ', "ｦ"),
    ('ン', "ﾝ"),
    ('ヴ', "ｳﾞ"),
    ('ー', "ｰ"),
    ('。', "｡"),
    ('「', "｢"),
    ('」', "｣"),
    ('、', "､"),
    ('・', "･"),
    ('゛', "ﾞ"),
    ('゜', "ﾟ"),
];

fn push_halfwidth(out: &mut String, c: char) {
    match c {
        '\u{3000}' => out.push(' '),
        '！'..='～' => out.push(char::from_u32(c as u32 - 0xFEE0).unwrap_or(c)),
        '、' | '。' | '「' | '」' | '゛'..='ー' => {
            if let Some((_, half)) = KATAKANA.iter().find(|(full, _)| *full == c) {
                out.push_str(half);
            } else {
                out.push(c);
            }
        }
        _ => out.push(c),
    }
}

/// ASC: full-width letters, digits, symbols, space and katakana half-width.
pub(crate) fn to_halfwidth(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_halfwidth(&mut out, c);
    }
    out
}

// Excel equates canonical spellings for these starters.
fn unique_canonical_starter(c: char) -> Option<char> {
    let mut starter = None;
    decompose_canonical(c, |part| {
        starter.get_or_insert(part);
    });
    starter.filter(|part| {
        // Bengali Rra/Rha match Excel's Dda/Ddha plus nukta.
        matches!(
            part.script(),
            Script::Latin
                | Script::Greek
                | Script::Cyrillic
                | Script::Hebrew
                | Script::Devanagari
                | Script::Tibetan
                | Script::Hiragana
                | Script::Katakana
        ) || matches!(*part, '\u{09a1}' | '\u{09a2}')
            || matches!(c, '\u{037e}' | '\u{0387}')
    })
}

fn append_unique_accents(result: &mut String, segment: &str, script: Script) {
    // These above marks compare alike in either order within a Latin or Greek letter.
    let reorderable = |mark| match script {
        Script::Latin => matches!(mark, '\u{0300}' | '\u{0301}' | '\u{0302}' | '\u{0308}'),
        Script::Greek => matches!(mark, '\u{0301}' | '\u{0313}'),
        _ => false,
    };

    let mut accents = Vec::new();
    for c in segment.nfd() {
        if reorderable(c) {
            accents.push(c);
        } else {
            accents.sort_unstable();
            result.extend(accents.drain(..));
            result.push(c);
        }
    }
    accents.sort_unstable();
    result.extend(accents);
}

fn normalize_unique_text(text: &str, order_accents: bool) -> Cow<'_, str> {
    if text.is_ascii() || (!order_accents && is_nfc(text)) {
        return Cow::Borrowed(text);
    }
    let mut result = String::with_capacity(text.len());
    let append = |result: &mut String, segment: &str, starter: Option<char>| {
        if segment.is_ascii() {
            result.push_str(segment);
            return;
        }
        match starter.map(|c| c.script()) {
            Some(script @ (Script::Latin | Script::Greek)) if order_accents => {
                append_unique_accents(result, segment, script);
            }
            Some(_) => result.extend(segment.nfc()),
            None => result.push_str(segment),
        }
    };

    let mut start = 0;
    let mut starter = None;
    for (offset, c) in text.char_indices() {
        if canonical_combining_class(c) == 0 {
            append(&mut result, &text[start..offset], starter);
            start = offset;
            starter = unique_canonical_starter(c);
        }
    }
    append(&mut result, &text[start..], starter);
    Cow::Owned(result)
}

fn unique_digit(c: char) -> Option<char> {
    // Excel compares these single-digit spellings with their ASCII digits.
    let digit = match c {
        '\u{2070}' | '\u{24ea}' => 0,
        '\u{00b9}' => 1,
        '\u{00b2}' => 2,
        '\u{00b3}' => 3,
        '\u{2074}'..='\u{2079}' => u32::from(c) - 0x2070,
        '\u{2080}'..='\u{2089}' => u32::from(c) - 0x2080,
        '\u{2460}'..='\u{2468}' => u32::from(c) - 0x2460 + 1,
        '\u{24f5}'..='\u{24fd}' => u32::from(c) - 0x24f5 + 1,
        '\u{2776}'..='\u{277e}' => u32::from(c) - 0x2776 + 1,
        _ => return None,
    };
    char::from_digit(digit, 10)
}

fn unique_hangul_jamo(c: char) -> Option<char> {
    // Halfwidth jamo compare like their Hangul Compatibility Jamo counterparts.
    let cp = u32::from(c);
    let jamo = match cp {
        // The modern leading Giyeok also belongs to this group in Excel.
        0x1100 => 0x3131,
        0xffa0 => 0x3164,
        0xffa1..=0xffbe => cp - 0xffa1 + 0x3131,
        0xffc2..=0xffc7 => cp - 0xffc2 + 0x314f,
        0xffca..=0xffcf => cp - 0xffca + 0x3155,
        0xffd2..=0xffd7 => cp - 0xffd2 + 0x315b,
        0xffda..=0xffdc => cp - 0xffda + 0x3161,
        _ => return None,
    };
    char::from_u32(jamo)
}

fn push_unique_character(key: &mut String, c: char) {
    match c {
        // Variation selectors do not change the compared spelling.
        '\u{180b}'..='\u{180d}'
        | '\u{180f}'
        | '\u{fe00}'..='\u{fe0f}'
        | '\u{e0100}'..='\u{e01ef}' => return,
        'Æ' | 'æ' => return key.push_str("AE"),
        'Œ' | 'œ' => return key.push_str("OE"),
        // Long s stays distinct from ordinary S, including in the historical ligature.
        'ſ' | 'ẛ' => return key.push(c),
        'ﬅ' => return key.push_str("ſT"),
        _ => {}
    }
    if let Some(folded) = unique_digit(c).or_else(|| unique_hangul_jamo(c)) {
        key.push(folded);
        return;
    }
    for c in c.to_uppercase() {
        match c {
            '\u{3099}' => key.push('ﾞ'),
            '\u{309a}' => key.push('ﾟ'),
            // A fullwidth reverse solidus stays distinct from ASCII in UNIQUE.
            '＼' => key.push(c),
            '¥' | '￥' => key.push('\\'),
            '￦' => key.push('₩'),
            _ => push_halfwidth(key, c),
        }
    }
}

/// Excel’s UNIQUE groups text by case, width and selected equivalent spellings.
pub(super) fn unique_text_key(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_uppercase();
    }

    let text = normalize_unique_text(text, false);
    let mut key = String::with_capacity(text.len());
    for c in text.chars() {
        push_unique_character(&mut key, c);
    }
    // Width folding can bring a Latin letter next to a combining mark.
    match normalize_unique_text(&key, true) {
        Cow::Borrowed(_) => key,
        Cow::Owned(normalized) => normalized,
    }
}

/// JIS: the reverse, a half-width kana and its sound mark becoming one
/// full-width kana.
pub(crate) fn to_fullwidth(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() * 3);
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        let code = c as u32;
        // A kana with its voiced or semi-voiced mark first, then alone.
        if let Some(&next) = chars.get(index + 1) {
            if matches!(next, 'ﾞ' | 'ﾟ') {
                let pair: String = [c, next].iter().collect();
                if let Some((full, _)) = KATAKANA.iter().find(|(_, half)| *half == pair) {
                    out.push(*full);
                    index += 2;
                    continue;
                }
            }
        }
        if c == ' ' {
            out.push('\u{3000}');
        } else if (0x21..=0x7E).contains(&code) {
            out.push(char::from_u32(code - 0x21 + 0xFF01).unwrap_or(c));
        } else if let Some((full, _)) = KATAKANA
            .iter()
            .find(|(_, half)| half.chars().count() == 1 && half.starts_with(c))
        {
            out.push(*full);
        } else {
            out.push(c);
        }
        index += 1;
    }
    out
}

/// A character's width in Shift_JIS bytes.
pub(crate) fn byte_width(c: char) -> usize {
    let code = c as u32;
    if code <= 0x7F || (0xFF61..=0xFF9F).contains(&code) {
        1
    } else {
        2
    }
}

pub(crate) fn byte_length(text: &str) -> usize {
    text.chars().map(byte_width).sum()
}

/// Extract a byte range and substitute a space where its boundary splits a
/// double-width BMP character. Byte positions count from 1.
fn byte_slice(text: &str, first: usize, count: usize) -> String {
    let last = first.saturating_add(count);
    let mut position = 1;
    let mut out = String::new();
    for c in text.chars() {
        let end = position + byte_width(c);
        if position >= first && end <= last {
            out.push(c);
        } else if c.len_utf16() == 1 && position < last && end > first {
            out.push(' ');
        }
        position = end;
    }
    out
}

/// The eras a date serial can reach: first day, name.
fn datestring(value: f64) -> Option<String> {
    let negative = value < 0.0;
    if !value.is_finite() || (negative && !crate::date_system::is_1904()) {
        return None;
    }
    let serial = ((value.abs() * 86_400.0).round() / 86_400.0).floor() as i64;
    let key @ (year, month, day) = excel_serial_to_ymd(serial)?;
    let (start, _, _, name) = JAPANESE_ERAS
        .iter()
        .rev()
        .find(|(start, ..)| key >= *start)?;
    let sign = if negative { "-" } else { "" };
    Some(format!(
        "{sign}{name}{:02}年{month:02}月{day:02}日",
        year - start.0 + 1
    ))
}

pub(super) fn era_text_serial(text: &str, locale: &Locale) -> Option<f64> {
    let text = text.trim_matches(' ');
    let named_era = JAPANESE_ERAS
        .iter()
        .find_map(|(start, _, _, name)| text.strip_prefix(*name).map(|rest| (start.0, rest)));
    let (first_year, [year, month, day]) = if let Some((first_year, rest)) = named_era {
        let (year, rest) = rest.split_once('年')?;
        let (month, day) = rest.split_once('月')?;
        (first_year, [year, month, day.strip_suffix('日')?])
    } else {
        let initial = text.get(..1)?;
        let (start, ..) = JAPANESE_ERAS
            .iter()
            .find(|(_, latin, ..)| latin.eq_ignore_ascii_case(initial))?;
        let mut parts = text[1..].split(['/', '-', '.']);
        let fields = [parts.next()?, parts.next()?, parts.next()?];
        if parts.next().is_some() {
            return None;
        }
        (start.0, fields)
    };
    let component = |part: &str| {
        if !part.bytes().all(|digit| digit.is_ascii_digit()) {
            return None;
        }
        part.parse::<u32>().ok()
    };
    let year = component(year).filter(|year| (1..=99).contains(year))?;
    let year = first_year + year as i32 - 1;
    let month = component(month)?;
    let day = component(day)?;
    parse_datevalue_text(&format!("{year}/{month}/{day}"), locale)
        .ok()
        .map(f64::from)
}

/// NUMBERSTRING's three styles: kanji with units (1), the formal numerals
/// of contracts and receipts (2), and digit by digit (3).
fn numberstring(value: &str, style: u8) -> String {
    const DIGITS: [&str; 10] = ["〇", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    const FORMAL: [&str; 10] = ["〇", "壱", "弐", "参", "四", "伍", "六", "七", "八", "九"];
    let spell_digits = |value: &str, digits: &[&str; 10]| {
        value
            .bytes()
            .map(|digit| digits[(digit - b'0') as usize])
            .collect::<String>()
    };
    if style == 3 {
        return spell_digits(value, &DIGITS);
    }
    if value == "0" {
        return "〇".to_string();
    }
    let (digits, small, large): (&[&str; 10], [&str; 3], [&str; 4]) = if style == 2 {
        (&FORMAL, ["拾", "百", "阡"], ["", "萬", "億", "兆"])
    } else {
        (&DIGITS, ["十", "百", "千"], ["", "万", "億", "兆"])
    };
    let mut out = String::new();
    let mut groups = Vec::new();
    let value = if value.len() > 16 {
        let (trillions, remaining) = value.split_at(value.len() - 12);
        out.push_str(&spell_digits(trillions, digits));
        out.push('兆');
        remaining
    } else {
        value
    };
    let mut rest: u64 = value.parse().expect("at most sixteen decimal digits");
    while rest > 0 {
        groups.push((rest % 10_000) as usize);
        rest /= 10_000;
    }
    for (power, group) in groups.iter().enumerate().rev() {
        if *group == 0 {
            continue;
        }
        let places = [group / 1000, group / 100 % 10, group / 10 % 10, group % 10];
        for (place, digit) in places.iter().enumerate() {
            if *digit == 0 {
                continue;
            }
            let unit = 3 - place;
            // Plain style drops the 一 before 十, 百 and 千.
            if !(style != 2 && *digit == 1 && unit > 0) {
                out.push_str(digits[*digit]);
            }
            if unit > 0 {
                out.push_str(small[unit - 1]);
            }
        }
        out.push_str(large.get(power).copied().unwrap_or(""));
    }
    out
}

impl<'a> Model<'a> {
    pub(crate) fn fn_jis(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.apply_text_unary(args, cell, to_fullwidth)
    }

    /// Join the saved readings or literal text of the referenced cells.
    /// Formula results and other cell types contribute nothing.
    pub(crate) fn fn_phonetic(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let (left, right) = match self.evaluate_node_with_reference(&args[0], cell) {
            CalcResult::Range { left, right } if left.sheet == right.sheet => (left, right),
            error @ CalcResult::Error { .. } => return error,
            CalcResult::ReferenceUnion(_) => {
                return CalcResult::new_error(Error::NA, cell, "Expected one reference area".into())
            }
            _ => return CalcResult::new_error(Error::VALUE, cell, "Expected reference".into()),
        };
        let Some(sheet) = self.workbook.worksheets.get(left.sheet as usize) else {
            return CalcResult::new_error(Error::REF, cell, "Invalid worksheet".into());
        };
        let mut text = String::new();
        for row in left.row..=right.row {
            for column in left.column..=right.column {
                let Some(Cell::SharedString { si, .. }) = sheet.cell(row, column) else {
                    continue;
                };
                if let Some(reading) = crate::phonetic::reading(left.sheet, row, column) {
                    text.push_str(&reading);
                } else if let Some(value) = self.workbook.shared_strings.get(*si as usize) {
                    text.push_str(value);
                }
            }
        }
        CalcResult::String(text)
    }

    pub(crate) fn fn_datestring(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let argument = match self.evaluate_node_in_context(&args[0], cell) {
            CalcResult::String(text) => {
                let text = to_halfwidth(&text);
                era_text_serial(&text, self.locale)
                    .map_or_else(|| CalcResult::String(text), CalcResult::Number)
            }
            value => value,
        };
        let value = match self.cast_to_formatted_argument_number(&argument, cell) {
            Ok(value) => value,
            Err(error) => return error,
        };
        match datestring(value) {
            Some(text) => CalcResult::String(text),
            None => CalcResult::new_error(Error::VALUE, cell, "Not a date".to_string()),
        }
    }

    pub(crate) fn fn_numberstring(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        let value = match self.get_formatted_argument_number(&args[0], cell) {
            Ok(value) => value,
            Err(error) => return error,
        };
        let style = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(style) => style.trunc(),
            Err(error) => return error,
        };
        if !(1.0..=3.0).contains(&style) || !value.is_finite() || value < 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "Out of range".to_string());
        }
        let digits = if (1e14..1e16).contains(&value) {
            let unit = if value < 1e15 { 1.0 } else { 10.0 };
            let lower = (value / unit).floor() * unit;
            let rounded = if value - lower > unit / 2.0 {
                lower + unit
            } else {
                lower
            };
            format!("{rounded:.0}")
        } else {
            format_decimal_abs(value, 0)
        };
        if digits.len() > 255 {
            if style == 3.0 {
                return CalcResult::new_error(Error::VALUE, cell, "Too many digits".to_string());
            }
            let scientific = format!("{value:.14E}");
            let (coefficient, exponent) = scientific
                .split_once('E')
                .expect("finite scientific number");
            let coefficient = coefficient.trim_end_matches('0').trim_end_matches('.');
            return CalcResult::String(format!("{coefficient}E+{exponent}"));
        }
        CalcResult::String(numberstring(&digits, style as u8))
    }

    /// LENB: Shift_JIS bytes.
    pub(crate) fn dbcs_lenb(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_values(&args[0], cell, |model, value| {
            match model.cast_to_string(value, cell) {
                Ok(text) => CalcResult::Number(byte_length(&text) as f64),
                Err(error) => error,
            }
        })
    }

    /// LEFTB, RIGHTB, MIDB: a byte range with padding at split boundaries.
    pub(crate) fn dbcs_slice(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        which: char,
    ) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            model.dbcs_slice_values(values, cell, which)
        })
    }

    fn dbcs_slice_values(
        &mut self,
        values: &[CalcResult],
        cell: CellReferenceIndex,
        which: char,
    ) -> CalcResult {
        let (text_arg, rest) = values.split_first().unwrap();
        let text = match self.cast_to_string(text_arg.clone(), cell) {
            Ok(text) => text,
            Err(error) => return error,
        };
        let mut numbers = Vec::new();
        for arg in rest {
            match self.cast_to_localized_argument_number(arg, cell) {
                Ok(value) if value >= 0.0 => numbers.push(value.trunc() as usize),
                Ok(_) => return CalcResult::new_error(Error::VALUE, cell, "Negative count".into()),
                Err(error) => return error,
            }
        }
        let total = byte_length(&text);
        let slice = match (which, numbers.as_slice()) {
            ('L', []) => byte_slice(&text, 1, 1),
            ('L', [count]) => byte_slice(&text, 1, *count),
            ('R', []) => byte_slice(&text, total, 1),
            ('R', [count]) => byte_slice(&text, total.saturating_sub(*count) + 1, *count),
            ('M', [start, count])
                if (1..=i32::MAX as usize).contains(start) && *count <= i32::MAX as usize =>
            {
                byte_slice(&text, *start, *count)
            }
            ('M', [_, _]) => {
                return CalcResult::new_error(Error::VALUE, cell, "Invalid byte range".into())
            }
            _ => return CalcResult::new_args_number_error(cell),
        };
        CalcResult::String(slice)
    }

    /// REPLACEB: replace a byte range with split-boundary padding.
    pub(crate) fn dbcs_replace(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 4 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            model.dbcs_replace_values(values, cell)
        })
    }

    fn dbcs_replace_values(
        &mut self,
        values: &[CalcResult],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        let text = match self.cast_to_string(values[0].clone(), cell) {
            Ok(text) => text,
            Err(error) => return error,
        };
        const REPLACE_BYTE_LIMIT: f64 = 32_768.0;
        let start = match self.cast_to_localized_argument_number(&values[1], cell) {
            Ok(value) if (1.0..REPLACE_BYTE_LIMIT).contains(&value) => value.trunc() as usize,
            Ok(_) => return CalcResult::new_error(Error::VALUE, cell, "Invalid byte start".into()),
            Err(error) => return error,
        };
        let count = match self.cast_to_localized_argument_number(&values[2], cell) {
            Ok(value) if (0.0..REPLACE_BYTE_LIMIT).contains(&value) => value.trunc() as usize,
            Ok(_) => return CalcResult::new_error(Error::VALUE, cell, "Invalid byte count".into()),
            Err(error) => return error,
        };
        let new_text = match self.cast_to_string(values[3].clone(), cell) {
            Ok(text) => text,
            Err(error) => return error,
        };
        let end = start + count;
        let mut prefix_count = start - 1;
        let mut suffix_start = Some(end);
        let mut position = 1;
        for (offset, c) in text.char_indices() {
            if position >= start {
                break;
            }
            let next = position + byte_width(c);
            if next > start {
                // A start inside the final character appends after it.
                // Keep supplementary characters whole at a split insertion.
                if offset + c.len_utf8() == text.len() || c.len_utf16() > 1 {
                    prefix_count = next - 1;
                    suffix_start = Some(end.max(next));
                } else if count == 0 {
                    // A zero-length splice after a lead byte retains the padded prefix.
                    suffix_start = None;
                }
                break;
            }
            position = next;
        }

        let mut out = byte_slice(&text, 1, prefix_count);
        out.push_str(&new_text);
        if let Some(suffix_start) = suffix_start {
            out.push_str(&byte_slice(&text, suffix_start, usize::MAX));
        }
        CalcResult::String(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_round_trip() {
        assert_eq!(to_halfwidth("ＡＢＣ　ガパー"), "ABC ｶﾞﾊﾟｰ");
        assert_eq!(to_fullwidth("ABC ｶﾞﾊﾟｰ"), "ＡＢＣ　ガパー");
        assert_eq!(byte_length("aあｱ"), 4);
        assert_eq!(byte_slice("あいう", 1, 4), "あい");
    }

    #[test]
    fn numbers_in_kanji() {
        assert_eq!(numberstring("123456", 1), "十二万三千四百五十六");
        assert_eq!(numberstring("123456", 2), "壱拾弐萬参阡四百伍拾六");
        assert_eq!(numberstring("100000000", 1), "一億");
        assert_eq!(numberstring("1010", 1), "千十");
        assert_eq!(numberstring("0", 1), "〇");
    }
}
