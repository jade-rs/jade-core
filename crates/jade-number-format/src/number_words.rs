//! German and French number words as Word for Windows 16.0.19127 writes them
//! for the `cardinalText` and `ordinalText` numbering formats. The words are
//! lower-case; Word starts a numbering label with a capital. Word writes
//! nothing from one million on, so these return `None` there and for zero.

const WORDED: std::ops::Range<u32> = 1..1_000_000;

const GERMAN_ONES: [&str; 20] = [
    "",
    "ein",
    "zwei",
    "drei",
    "vier",
    "fünf",
    "sechs",
    "sieben",
    "acht",
    "neun",
    "zehn",
    "elf",
    "zwölf",
    "dreizehn",
    "vierzehn",
    "fünfzehn",
    "sechzehn",
    "siebzehn",
    "achtzehn",
    "neunzehn",
];
const GERMAN_TENS: [&str; 10] = [
    "", "", "zwanzig", "dreißig", "vierzig", "fünfzig", "sechzig", "siebzig", "achtzig", "neunzig",
];

fn push_german_under_thousand(result: &mut String, value: u32) {
    let (hundreds, remainder) = (value / 100, value % 100);
    if hundreds > 0 {
        result.push_str(GERMAN_ONES[hundreds as usize]);
        result.push_str("hundert");
    }
    if remainder < 20 {
        result.push_str(GERMAN_ONES[remainder as usize]);
    } else {
        if !remainder.is_multiple_of(10) {
            result.push_str(GERMAN_ONES[(remainder % 10) as usize]);
            result.push_str("und");
        }
        result.push_str(GERMAN_TENS[(remainder / 10) as usize]);
    }
}

/// The stem of a German number: `einundzwanzig`, `eintausendeinhundert`, and
/// `ein` where the number ends in one. Word drops the `ein` of a leading
/// `einhundert` (`hundert`, `hunderttausend`) but keeps it in `eintausend`
/// and inside the number (`eintausendeinhundert`).
fn german_stem(value: u32) -> String {
    let mut result = String::new();
    if value >= 1_000 {
        push_german_under_thousand(&mut result, value / 1_000);
        result.push_str("tausend");
    }
    push_german_under_thousand(&mut result, value % 1_000);
    match result.strip_prefix("einhundert") {
        Some(rest) => format!("hundert{rest}"),
        None => result,
    }
}

/// `eins`, `einundzwanzig`, `hunderteins`, `eintausend`.
pub fn to_german_cardinal(value: u32) -> Option<String> {
    WORDED.contains(&value).then(|| {
        let mut words = german_stem(value);
        if value % 100 == 1 {
            words.push('s');
        }
        words
    })
}

/// `erste`, `siebente`, `zwanzigste`, `hunderterste`, `eintausendste`.
pub fn to_german_ordinal_text(value: u32) -> Option<String> {
    WORDED.contains(&value).then(|| {
        let mut words = german_stem(value);
        let irregular = match value % 100 {
            1 => Some(("ein", "erste")),
            3 => Some(("drei", "dritte")),
            7 => Some(("sieben", "siebente")),
            8 => Some(("acht", "achte")),
            _ => None,
        };
        match irregular {
            Some((stem, ordinal)) => {
                words.truncate(words.len() - stem.len());
                words.push_str(ordinal);
            }
            // Two to nineteen take `-te`; tens, hundreds and thousands `-ste`.
            None if (2..20).contains(&(value % 100)) => words.push_str("te"),
            None => words.push_str("ste"),
        }
        words
    })
}

const FRENCH_ONES: [&str; 20] = [
    "", "un", "deux", "trois", "quatre", "cinq", "six", "sept", "huit", "neuf", "dix", "onze",
    "douze", "treize", "quatorze", "quinze", "seize", "dix-sept", "dix-huit", "dix-neuf",
];
const FRENCH_TENS: [&str; 7] = [
    "",
    "",
    "vingt",
    "trente",
    "quarante",
    "cinquante",
    "soixante",
];

/// Words below one thousand. `plural` writes the `s` of `quatre-vingts` and
/// of `deux cents` when nothing follows them in the group.
fn push_french_under_thousand(result: &mut String, value: u32, plural_cent: bool, plural: bool) {
    let (hundreds, remainder) = (value / 100, value % 100);
    if hundreds > 0 {
        if hundreds > 1 {
            result.push_str(FRENCH_ONES[hundreds as usize]);
            result.push(' ');
        }
        result.push_str("cent");
        if hundreds > 1 && remainder == 0 && plural_cent {
            result.push('s');
        }
        if remainder > 0 {
            result.push(' ');
        }
    }
    match remainder {
        0..20 => result.push_str(FRENCH_ONES[remainder as usize]),
        80 => result.push_str(if plural {
            "quatre-vingts"
        } else {
            "quatre-vingt"
        }),
        81..100 => {
            result.push_str("quatre-vingt-");
            result.push_str(FRENCH_ONES[(remainder - 80) as usize]);
        }
        _ => {
            // Seventy counts on from sixty: soixante-dix, soixante et onze.
            let tens = (remainder / 10).min(6);
            let ones = remainder - tens * 10;
            result.push_str(FRENCH_TENS[tens as usize]);
            match ones {
                0 => {}
                1 | 11 => {
                    result.push_str(" et ");
                    result.push_str(FRENCH_ONES[ones as usize]);
                }
                _ => {
                    result.push('-');
                    result.push_str(FRENCH_ONES[ones as usize]);
                }
            }
        }
    }
}

/// `plural` is false for the stem of an ordinal, which has no plural `s`.
fn french_words(value: u32, plural: bool) -> String {
    let mut result = String::new();
    let (thousands, units) = (value / 1_000, value % 1_000);
    if thousands > 0 {
        if thousands > 1 {
            // Word keeps the `s` of `quatre-vingts` before `mille`
            // (`quatre-vingts mille`) but not that of `cents` (`deux cent mille`).
            push_french_under_thousand(&mut result, thousands, false, plural);
            result.push(' ');
        }
        result.push_str("mille");
        if units > 0 {
            result.push(' ');
        }
    }
    push_french_under_thousand(&mut result, units, plural, plural);
    result
}

/// `un`, `vingt et un`, `quatre-vingts`, `deux cents`, `mille un`.
pub fn to_french_cardinal(value: u32) -> Option<String> {
    WORDED.contains(&value).then(|| french_words(value, true))
}

/// `premier`, `neuvième`, `vingt et unième`, `quatre-vingtième`, `millième`.
pub fn to_french_ordinal_text(value: u32) -> Option<String> {
    if !WORDED.contains(&value) {
        return None;
    }
    if value == 1 {
        return Some("premier".to_string());
    }
    let mut words = french_words(value, false);
    if words.ends_with('e') {
        words.pop();
    } else if words.ends_with("cinq") {
        words.push('u');
    } else if words.ends_with("neuf") {
        words.pop();
        words.push('v');
    }
    words.push_str("ième");
    Some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn each(convert: fn(u32) -> Option<String>, cases: &[(u32, &str)]) {
        for &(value, expected) in cases {
            assert_eq!(convert(value).as_deref(), Some(expected), "{value}");
        }
    }

    /// Labels Word for Windows 16.0.19127 wrote for `cardinalText` levels
    /// in a German paragraph.
    #[test]
    fn german_cardinals_follow_word_for_windows() {
        each(
            to_german_cardinal,
            &[
                (1, "eins"),
                (7, "sieben"),
                (12, "zwölf"),
                (16, "sechzehn"),
                (17, "siebzehn"),
                (21, "einundzwanzig"),
                (30, "dreißig"),
                (67, "siebenundsechzig"),
                (100, "hundert"),
                (101, "hunderteins"),
                (111, "hundertelf"),
                (121, "hunderteinundzwanzig"),
                (200, "zweihundert"),
                (201, "zweihunderteins"),
                (1_000, "eintausend"),
                (1_001, "eintausendeins"),
                (1_100, "eintausendeinhundert"),
                (1_101, "eintausendeinhunderteins"),
                (7_000, "siebentausend"),
                (21_000, "einundzwanzigtausend"),
                (21_001, "einundzwanzigtausendeins"),
                (100_000, "hunderttausend"),
                (100_100, "hunderttausendeinhundert"),
                (101_000, "hunderteintausend"),
                (111_111, "hundertelftausendeinhundertelf"),
                (201_101, "zweihunderteintausendeinhunderteins"),
            ],
        );
        assert_eq!(to_german_cardinal(1_000_000), None);
        assert_eq!(to_german_cardinal(0), None);
    }

    #[test]
    fn german_ordinal_words_follow_word_for_windows() {
        each(
            to_german_ordinal_text,
            &[
                (1, "erste"),
                (2, "zweite"),
                (3, "dritte"),
                (7, "siebente"),
                (8, "achte"),
                (12, "zwölfte"),
                (17, "siebzehnte"),
                (19, "neunzehnte"),
                (20, "zwanzigste"),
                (21, "einundzwanzigste"),
                (23, "dreiundzwanzigste"),
                (100, "hundertste"),
                (101, "hunderterste"),
                (107, "hundertsiebente"),
                (111, "hundertelfte"),
                (1_000, "eintausendste"),
                (1_001, "eintausenderste"),
                (1_100, "eintausendeinhundertste"),
                (21_001, "einundzwanzigtausenderste"),
                (101_000, "hunderteintausendste"),
                (111_111, "hundertelftausendeinhundertelfte"),
            ],
        );
        assert_eq!(to_german_ordinal_text(1_000_000), None);
    }

    /// Word writes the same French words for France, Canada, Belgium,
    /// Switzerland and Luxembourg.
    #[test]
    fn french_cardinals_follow_word_for_windows() {
        each(
            to_french_cardinal,
            &[
                (1, "un"),
                (17, "dix-sept"),
                (21, "vingt et un"),
                (22, "vingt-deux"),
                (61, "soixante et un"),
                (70, "soixante-dix"),
                (71, "soixante et onze"),
                (72, "soixante-douze"),
                (77, "soixante-dix-sept"),
                (80, "quatre-vingts"),
                (81, "quatre-vingt-un"),
                (91, "quatre-vingt-onze"),
                (99, "quatre-vingt-dix-neuf"),
                (100, "cent"),
                (101, "cent un"),
                (180, "cent quatre-vingts"),
                (200, "deux cents"),
                (201, "deux cent un"),
                (1_000, "mille"),
                (1_001, "mille un"),
                (1_080, "mille quatre-vingts"),
                (1_100, "mille cent"),
                (1_200, "mille deux cents"),
                (2_000, "deux mille"),
                (21_000, "vingt et un mille"),
                (80_000, "quatre-vingts mille"),
                (80_080, "quatre-vingts mille quatre-vingts"),
                (200_000, "deux cent mille"),
                (200_200, "deux cent mille deux cents"),
                (201_101, "deux cent un mille cent un"),
            ],
        );
        assert_eq!(to_french_cardinal(1_000_000), None);
    }

    #[test]
    fn french_ordinal_words_follow_word_for_windows() {
        each(
            to_french_ordinal_text,
            &[
                (1, "premier"),
                (2, "deuxième"),
                (4, "quatrième"),
                (5, "cinquième"),
                (9, "neuvième"),
                (11, "onzième"),
                (19, "dix-neuvième"),
                (21, "vingt et unième"),
                (30, "trentième"),
                (71, "soixante et onzième"),
                (80, "quatre-vingtième"),
                (81, "quatre-vingt-unième"),
                (100, "centième"),
                (101, "cent unième"),
                (200, "deux centième"),
                (1_000, "millième"),
                (1_001, "mille unième"),
                (2_000, "deux millième"),
                (32_768, "trente-deux mille sept cent soixante-huitième"),
                (180_000, "cent quatre-vingt millième"),
                (380_080, "trois cent quatre-vingt mille quatre-vingtième"),
            ],
        );
        assert_eq!(to_french_ordinal_text(1_000_000), None);
    }
}
