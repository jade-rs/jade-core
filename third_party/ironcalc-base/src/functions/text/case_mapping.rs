//! The Windows Excel mappings preserve one UTF-16 code unit per character.
//! Tables captured with UPPER, LOWER and PROPER over the BMP in build 19127.
//! Each range records first code unit, last code unit, stride and signed offset.

type Mapping = (u16, u16, u16, i32);

fn mapped(c: char, table: &[Mapping]) -> Option<char> {
    let code = u16::try_from(u32::from(c)).ok()?;
    let index = table
        .partition_point(|&(start, _, _, _)| start <= code)
        .checked_sub(1)?;
    let (start, end, stride, delta) = table[index];
    if code > end || (code - start) % stride != 0 {
        return None;
    }
    char::from_u32((i32::from(code) + delta) as u32)
}

pub(super) fn excel_uppercase(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_uppercase();
    }
    text.chars()
        .map(|c| mapped(c, UPPER).unwrap_or(c))
        .collect()
}

pub(super) fn excel_lowercase(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    excel_lowercase_chars(text)
        .map(|(_, _, lower)| lower)
        .collect()
}

pub(super) fn excel_lowercase_chars(text: &str) -> impl Iterator<Item = (usize, char, char)> + '_ {
    let mut chars = text.char_indices().peekable();
    std::iter::from_fn(move || {
        let (offset, original) = chars.next()?;
        let lower = match original {
            'Σ' if chars.peek().is_none_or(|(_, next)| {
                matches!(
                    *next,
                    '\t' | '\n' | '\r'
                        | ' '..='\''
                        | '+'..='/'
                        | ':'..='@'
                        | '['..=']'
                        | '_'
                        | '{'..='}'
                )
            }) =>
            {
                'ς'
            }
            'Σ' => 'σ',
            ascii if ascii.is_ascii() => ascii.to_ascii_lowercase(),
            other => mapped(other, LOWER).unwrap_or(other),
        };
        Some((offset, original, lower))
    })
}

pub(super) fn proper_case(text: &str) -> String {
    let mut title = true;
    excel_lowercase_chars(text)
        .map(|(_, original, lower)| {
            let result = if title {
                if original.is_ascii() {
                    original.to_ascii_uppercase()
                } else {
                    mapped(original, TITLE_OVERRIDES)
                        .or_else(|| mapped(original, UPPER))
                        .unwrap_or(original)
                }
            } else {
                lower
            };
            title = match original {
                // Windows Excel treats these Thai and Mongolian marks as alphabetic.
                '\u{0e31}'
                | '\u{0e34}'..='\u{0e3a}'
                | '\u{0e47}'..='\u{0e4e}'
                | '\u{1885}'..='\u{1886}' => false,
                _ => {
                    original.len_utf16() > 1
                        || !original.is_alphabetic()
                        || unicode_normalization::char::is_combining_mark(original)
                }
            };
            result
        })
        .collect()
}

const UPPER: &[Mapping] = &[
    (0x0061, 0x007A, 1, -32),
    (0x00E0, 0x00F6, 1, -32),
    (0x00F8, 0x00FE, 1, -32),
    (0x00FF, 0x00FF, 1, 121),
    (0x0101, 0x012F, 2, -1),
    (0x0131, 0x0131, 1, -232),
    (0x0133, 0x0137, 2, -1),
    (0x013A, 0x0148, 2, -1),
    (0x014B, 0x0177, 2, -1),
    (0x017A, 0x017E, 2, -1),
    (0x0180, 0x0180, 1, 195),
    (0x0183, 0x0185, 2, -1),
    (0x0188, 0x018C, 4, -1),
    (0x0192, 0x0192, 1, -1),
    (0x0195, 0x0195, 1, 97),
    (0x0199, 0x0199, 1, -1),
    (0x019A, 0x019A, 1, 163),
    (0x019E, 0x019E, 1, 130),
    (0x01A1, 0x01A5, 2, -1),
    (0x01A8, 0x01AD, 5, -1),
    (0x01B0, 0x01B4, 4, -1),
    (0x01B6, 0x01B9, 3, -1),
    (0x01BD, 0x01BD, 1, -1),
    (0x01BF, 0x01BF, 1, 56),
    (0x01C5, 0x01C5, 1, -1),
    (0x01C6, 0x01C6, 1, -2),
    (0x01C8, 0x01C8, 1, -1),
    (0x01C9, 0x01C9, 1, -2),
    (0x01CB, 0x01CB, 1, -1),
    (0x01CC, 0x01CC, 1, -2),
    (0x01CE, 0x01DC, 2, -1),
    (0x01DD, 0x01DD, 1, -79),
    (0x01DF, 0x01EF, 2, -1),
    (0x01F2, 0x01F2, 1, -1),
    (0x01F3, 0x01F3, 1, -2),
    (0x01F5, 0x01F9, 4, -1),
    (0x01FB, 0x021F, 2, -1),
    (0x0223, 0x0233, 2, -1),
    (0x023C, 0x0242, 6, -1),
    (0x0247, 0x024F, 2, -1),
    (0x0253, 0x0253, 1, -210),
    (0x0254, 0x0254, 1, -206),
    (0x0256, 0x0257, 1, -205),
    (0x0259, 0x0259, 1, -202),
    (0x025B, 0x025B, 1, -203),
    (0x0260, 0x0260, 1, -205),
    (0x0263, 0x0263, 1, -207),
    (0x0268, 0x0268, 1, -209),
    (0x0269, 0x0269, 1, -211),
    (0x026B, 0x026B, 1, 10743),
    (0x026F, 0x026F, 1, -211),
    (0x0272, 0x0272, 1, -213),
    (0x0275, 0x0275, 1, -214),
    (0x027D, 0x027D, 1, 10727),
    (0x0280, 0x0283, 3, -218),
    (0x0288, 0x0288, 1, -218),
    (0x0289, 0x0289, 1, -69),
    (0x028A, 0x028B, 1, -217),
    (0x028C, 0x028C, 1, -71),
    (0x0292, 0x0292, 1, -219),
    (0x0390, 0x0390, 1, 26),
    (0x03AC, 0x03AC, 1, -27),
    (0x03AD, 0x03AD, 1, -24),
    (0x03AE, 0x03AE, 1, -23),
    (0x03AF, 0x03AF, 1, -22),
    (0x03B0, 0x03B0, 1, -5),
    (0x03B1, 0x03C1, 1, -32),
    (0x03C2, 0x03C2, 1, -31),
    (0x03C3, 0x03CB, 1, -32),
    (0x03CC, 0x03CC, 1, -45),
    (0x03CD, 0x03CD, 1, -40),
    (0x03CE, 0x03CE, 1, -37),
    (0x03D0, 0x03D0, 1, -62),
    (0x03D1, 0x03D1, 1, -57),
    (0x03D5, 0x03D5, 1, -47),
    (0x03D6, 0x03D6, 1, -54),
    (0x03DB, 0x03EF, 2, -1),
    (0x03F0, 0x03F0, 1, -86),
    (0x03F1, 0x03F1, 1, -80),
    (0x0430, 0x044F, 1, -32),
    (0x0450, 0x045F, 1, -80),
    (0x0461, 0x0481, 2, -1),
    (0x048B, 0x04BF, 2, -1),
    (0x04C2, 0x04CE, 2, -1),
    (0x04CF, 0x04CF, 1, -15),
    (0x04D1, 0x0513, 2, -1),
    (0x0561, 0x0586, 1, -48),
    (0x1D7D, 0x1D7D, 1, 3814),
    (0x1E01, 0x1E95, 2, -1),
    (0x1EA1, 0x1EF9, 2, -1),
    (0x214E, 0x214E, 1, -28),
    (0x2184, 0x2184, 1, -1),
    (0x24D0, 0x24E9, 1, -26),
    (0x2C61, 0x2C61, 1, -1),
    (0x2C65, 0x2C65, 1, -10795),
    (0x2C66, 0x2C66, 1, -10792),
    (0x2C68, 0x2C6C, 2, -1),
    (0x2C76, 0x2C76, 1, -1),
    (0xFF41, 0xFF5A, 1, -32),
];

const LOWER: &[Mapping] = &[
    (0x0041, 0x005A, 1, 32),
    (0x00C0, 0x00D6, 1, 32),
    (0x00D8, 0x00DE, 1, 32),
    (0x0100, 0x012E, 2, 1),
    (0x0130, 0x0130, 1, -199),
    (0x0132, 0x0136, 2, 1),
    (0x0139, 0x0147, 2, 1),
    (0x014A, 0x0176, 2, 1),
    (0x0178, 0x0178, 1, -121),
    (0x0179, 0x017D, 2, 1),
    (0x0181, 0x0181, 1, 210),
    (0x0182, 0x0184, 2, 1),
    (0x0186, 0x0186, 1, 206),
    (0x0187, 0x0187, 1, 1),
    (0x0189, 0x018A, 1, 205),
    (0x018B, 0x018B, 1, 1),
    (0x018E, 0x018E, 1, 79),
    (0x018F, 0x018F, 1, 202),
    (0x0190, 0x0190, 1, 203),
    (0x0191, 0x0191, 1, 1),
    (0x0193, 0x0193, 1, 205),
    (0x0194, 0x0194, 1, 207),
    (0x0196, 0x0196, 1, 211),
    (0x0197, 0x0197, 1, 209),
    (0x0198, 0x0198, 1, 1),
    (0x019C, 0x019C, 1, 211),
    (0x019D, 0x019D, 1, 213),
    (0x019F, 0x019F, 1, 214),
    (0x01A0, 0x01A4, 2, 1),
    (0x01A6, 0x01A6, 1, 218),
    (0x01A7, 0x01A7, 1, 1),
    (0x01A9, 0x01A9, 1, 218),
    (0x01AC, 0x01AC, 1, 1),
    (0x01AE, 0x01AE, 1, 218),
    (0x01AF, 0x01AF, 1, 1),
    (0x01B1, 0x01B2, 1, 217),
    (0x01B3, 0x01B5, 2, 1),
    (0x01B7, 0x01B7, 1, 219),
    (0x01B8, 0x01BC, 4, 1),
    (0x01C4, 0x01C4, 1, 2),
    (0x01C5, 0x01C5, 1, 1),
    (0x01C7, 0x01C7, 1, 2),
    (0x01C8, 0x01C8, 1, 1),
    (0x01CA, 0x01CA, 1, 2),
    (0x01CB, 0x01DB, 2, 1),
    (0x01DE, 0x01EE, 2, 1),
    (0x01F1, 0x01F1, 1, 2),
    (0x01F2, 0x01F4, 2, 1),
    (0x01F6, 0x01F6, 1, -97),
    (0x01F7, 0x01F7, 1, -56),
    (0x01F8, 0x021E, 2, 1),
    (0x0220, 0x0220, 1, -130),
    (0x0222, 0x0232, 2, 1),
    (0x023A, 0x023A, 1, 10795),
    (0x023B, 0x023B, 1, 1),
    (0x023D, 0x023D, 1, -163),
    (0x023E, 0x023E, 1, 10792),
    (0x0241, 0x0241, 1, 1),
    (0x0243, 0x0243, 1, -195),
    (0x0244, 0x0244, 1, 69),
    (0x0245, 0x0245, 1, 71),
    (0x0246, 0x024E, 2, 1),
    (0x0386, 0x0386, 1, 38),
    (0x0388, 0x038A, 1, 37),
    (0x038C, 0x038C, 1, 64),
    (0x038E, 0x038F, 1, 63),
    (0x0391, 0x03A1, 1, 32),
    (0x03A3, 0x03A3, 1, 31),
    (0x03A4, 0x03AB, 1, 32),
    (0x03D2, 0x03D2, 1, -13),
    (0x03D3, 0x03D3, 1, -6),
    (0x03D4, 0x03D4, 1, -9),
    (0x03DA, 0x03EE, 2, 1),
    (0x0400, 0x040F, 1, 80),
    (0x0410, 0x042F, 1, 32),
    (0x0460, 0x0480, 2, 1),
    (0x048A, 0x04BE, 2, 1),
    (0x04C0, 0x04C0, 1, 15),
    (0x04C1, 0x04CD, 2, 1),
    (0x04D0, 0x0512, 2, 1),
    (0x0531, 0x0556, 1, 48),
    (0x10A0, 0x10C5, 1, 48),
    (0x1E00, 0x1E94, 2, 1),
    (0x1EA0, 0x1EF8, 2, 1),
    (0x2132, 0x2132, 1, 28),
    (0x2183, 0x2183, 1, 1),
    (0x24B6, 0x24CF, 1, 26),
    (0x2C60, 0x2C60, 1, 1),
    (0x2C62, 0x2C62, 1, -10743),
    (0x2C63, 0x2C63, 1, -3814),
    (0x2C64, 0x2C64, 1, -10727),
    (0x2C67, 0x2C6B, 2, 1),
    (0x2C75, 0x2C75, 1, 1),
    (0xFF21, 0xFF3A, 1, 32),
];

const TITLE_OVERRIDES: &[Mapping] = &[
    (0x0130, 0x0130, 1, -231),
    (0x03AC, 0x03AC, 1, -38),
    (0x03AD, 0x03AF, 1, -37),
    (0x03CC, 0x03CC, 1, -64),
    (0x03CD, 0x03CE, 1, -63),
    (0x03D2, 0x03D2, 1, -45),
    (0x03D3, 0x03D3, 1, -69),
    (0x03D4, 0x03D4, 1, -41),
    (0x10A0, 0x10C5, 1, 48),
    (0x24B6, 0x24CF, 1, 26),
    (0x24D0, 0x24E9, 1, 0),
];
