// CHAR, CODE, UNICHAR, CLEAN, ASC

use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    model::Model,
};

// Windows-1252 codepoints for the range 0x80..=0x9F (positions 128-159).
// Unicode has C1 control characters there; Windows-1252 has printable symbols.
// https://en.wikipedia.org/wiki/Windows-1252
const WIN1252_128_159: [char; 32] = [
    '\u{20AC}', // 128  €
    '',        // 129  '\u{FFFD}' undefined → replacement character
    '\u{201A}', // 130  ‚
    '\u{0192}', // 131  ƒ
    '\u{201E}', // 132  „
    '\u{2026}', // 133  …
    '\u{2020}', // 134  †
    '\u{2021}', // 135  ‡
    '\u{02C6}', // 136  ˆ
    '\u{2030}', // 137  ‰
    '\u{0160}', // 138  Š
    '\u{2039}', // 139  ‹
    '\u{0152}', // 140  Œ
    '',        // 141  undefined
    '\u{017D}', // 142  Ž
    '',        // 143  undefined
    '',        // 144  undefined
    '\u{2018}', // 145  '
    '\u{2019}', // 146  '
    '\u{201C}', // 147  "
    '\u{201D}', // 148  "
    '\u{2022}', // 149  •
    '\u{2013}', // 150  –
    '\u{2014}', // 151  —
    '\u{02DC}', // 152  ˜
    '\u{2122}', // 153  ™
    '\u{0161}', // 154  š
    '\u{203A}', // 155  ›
    '\u{0153}', // 156  œ
    '',        // 157  undefined
    '\u{017E}', // 158  ž
    '\u{0178}', // 159  Ÿ
];

fn win1252_to_char(n: u32) -> Option<char> {
    match n {
        0 => None,
        1..=127 => char::from_u32(n),
        128..=159 => {
            let c = WIN1252_128_159[(n - 128) as usize];
            if c == '\u{FFFD}' {
                None
            } else {
                Some(c)
            }
        }
        160..=255 => char::from_u32(n),
        _ => None,
    }
}

fn char_to_win1252(c: char) -> Option<u32> {
    let cp = c as u32;
    match cp {
        1..=127 => Some(cp),
        160..=255 => Some(cp),
        _ => {
            // Search the 128-159 table
            for (i, &wc) in WIN1252_128_159.iter().enumerate() {
                if wc == c {
                    return Some(128 + i as u32);
                }
            }
            None
        }
    }
}

impl<'a> Model<'a> {
    /// CHAR(number) — Returns the character specified by the Windows-1252 code number.
    pub(crate) fn fn_char(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_values(&args[0], cell, |model, value| {
            let number = match model.cast_to_formatted_argument_number(&value, cell) {
                Ok(number) => number.floor(),
                Err(error) => return error,
            };
            if !number.is_finite() || !(1.0..=255.0).contains(&number) {
                return CalcResult::new_error(Error::VALUE, cell, "Invalid character code".into());
            }
            match win1252_to_char(number as u32) {
                Some(c) => CalcResult::String(c.to_string()),
                None => CalcResult::new_error(Error::VALUE, cell, "Invalid character code".into()),
            }
        })
    }

    /// CODE(text) — Returns the Windows-1252 numeric code for the first character of text.
    pub(crate) fn fn_code(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_values(&args[0], cell, |model, value| {
            let s = match model.cast_to_string(value, cell) {
                Ok(s) => s,
                Err(error) => return error,
            };
            match s.chars().next() {
                None => CalcResult::new_error(Error::VALUE, cell, "Empty string".to_string()),
                Some(c) => match char_to_win1252(c) {
                    Some(n) => CalcResult::Number(n as f64),
                    None => CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Character has no Windows-1252 code".to_string(),
                    ),
                },
            }
        })
    }

    /// UNICHAR(number) — Returns the Unicode character for the given code point.
    pub(crate) fn fn_unichar(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_values(&args[0], cell, |model, value| {
            let number = match model.cast_to_formatted_argument_number(&value, cell) {
                Ok(number) => number.floor(),
                Err(error) => return error,
            };
            if !(1.0..=f64::from(i32::MAX)).contains(&number) {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Invalid Unicode code point".into(),
                );
            }
            let code = number as u32;
            // Excel checks noncharacters before checking the Unicode upper bound.
            if (0xfdd0..=0xfdef).contains(&code) || (code & 0xffff) >= 0xfffe {
                return CalcResult::new_error(Error::NA, cell, "Unicode noncharacter".into());
            }
            if code > 0x10ffff {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Invalid Unicode code point".into(),
                );
            }
            match char::from_u32(code) {
                Some(c) => CalcResult::String(c.to_string()),
                None => CalcResult::new_error(Error::NA, cell, "Partial surrogate".into()),
            }
        })
    }

    /// CLEAN(text) — Removes the C0 and C1 control ranges from text.
    pub(crate) fn fn_clean(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_values(&args[0], cell, |model, value| {
            let text = match model.cast_to_string(value, cell) {
                Ok(text) => text,
                Err(error) => return error,
            };
            CalcResult::String(
                text.chars()
                    .filter(|&character| !matches!(character, '\0'..='\u{001f}' | '\u{0080}'..='\u{009f}'))
                    .collect(),
            )
        })
    }

    /// ASC(text) — For non-DBCS locales, returns text unchanged.
    /// Full-width to half-width conversion is only meaningful in DBCS locales.
    pub(crate) fn fn_asc(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.apply_text_unary(args, cell, crate::functions::japanese::to_halfwidth)
    }
}
