//! Fractions (Jade addition): `# ?/?`, `?/??`, `# ?/8` and the like, as the
//! TEXT function and the display print them. Excel picks the closest
//! fraction whose denominator fits the placeholders (or the fixed one),
//! pads `?` with spaces and `0` with zeros, and drops a zero whole part under
//! `#`.

use crate::locale::Locale;

use super::{
    format::{conditional_number_value, format_number, select_conditional_section, Formatted},
    lexer::{split_sections, Compare, Lexer, Token},
};

/// One section of `format` laid out for `value`, when the section that
/// applies is a fraction; `None` sends the format to the general path.
pub(crate) fn format_fraction(value: f64, format: &str, locale: &Locale) -> Option<Formatted> {
    let sections = split_sections(format);
    if sections.len() > 4 {
        return None;
    }
    let metadata = sections
        .iter()
        .map(|section| prefix(section))
        .collect::<Vec<_>>();
    let patterns = metadata
        .iter()
        .map(|(body, _, _)| Pattern::parse(body))
        .collect::<Vec<_>>();
    if !patterns.iter().take(3).any(Option::is_some) {
        return None;
    }
    if sections.iter().any(|section| {
        section.matches("[$").nth(1).is_some() && Lexer::new(section).has_repeated_currency()
    }) {
        return Some(Formatted {
            text: "#VALUE!".into(),
            color: None,
            error: Some("Problem parsing format string".into()),
        });
    }
    let conditional = sections.len() > 1
        && metadata
            .iter()
            .take(2)
            .any(|(_, condition, _)| condition.is_some());
    let (index, signed_value) = if conditional {
        let conditions = metadata
            .iter()
            .map(|(_, condition, _)| condition.as_ref())
            .collect::<Vec<_>>();
        let index = select_conditional_section(&conditions, value)?;
        (index, value)
    } else {
        match sections.len() {
            2..=4 if value < 0.0 => (1, -value),
            3 | 4 if value == 0.0 => (2, 0.0),
            _ => (0, value),
        }
    };
    let Some(pattern) = &patterns[index] else {
        // A mixed format may select a decimal, date, literal or General section.
        // Pass only that section so it cannot be selected again by sign.
        return Some(format_number(signed_value, &sections[index], locale));
    };
    let signed_value = conditional_number_value(signed_value, metadata[index].1.as_ref());
    let mut text = pattern.render(signed_value.abs());
    if signed_value < 0.0 {
        text.insert(0, '-');
    }
    Some(Formatted {
        text,
        color: metadata[index].2,
        error: None,
    })
}

/// Remove only recognized condition/color prefixes. Unknown bracket codes and
/// quoted or escaped text remain part of the pattern and must not be discarded.
fn prefix(mut section: &str) -> (&str, Option<(Compare, f64)>, Option<i32>) {
    let (mut condition, mut color) = (None, None);
    while section.starts_with('[') {
        let Some(end) = section.find(']') else { break };
        let mut lexer = Lexer::new(&section[..=end]);
        match lexer.next_token() {
            Token::Condition(compare, threshold) => condition = Some((compare, threshold)),
            Token::Color(index) => color = Some(index),
            _ => break,
        }
        section = &section[end + 1..];
    }
    (section, condition, color)
}

struct Pattern {
    prefix: String,
    suffix: String,
    /// Placeholders for the whole part and the spaces before the numerator.
    whole: Option<(String, usize)>,
    numerator: String,
    denominator: Denominator,
}

enum Denominator {
    /// The most digits a denominator may have, and the placeholders.
    Placeholders(String),
    Fixed(u64),
}

fn placeholder(c: char) -> bool {
    matches!(c, '#' | '0' | '?')
}

impl Pattern {
    fn parse(section: &str) -> Option<Pattern> {
        let (section, prefix, suffix) = currency_affixes(section)?;
        let (left, right) = section.split_once('/')?;
        let denominator = if !right.is_empty() && right.chars().all(placeholder) {
            Denominator::Placeholders(right.to_string())
        } else if !right.is_empty() && right.chars().all(|c| c.is_ascii_digit()) {
            Denominator::Fixed(right.parse().ok().filter(|d| *d > 0)?)
        } else {
            return None;
        };
        let left = left.trim_end();
        let (whole, numerator) = match left.rsplit_once(' ') {
            Some((whole, numerator)) => {
                let places = whole.trim_end_matches(' ');
                (
                    Some((places.to_owned(), whole.len() - places.len() + 1)),
                    numerator,
                )
            }
            None => (None, left),
        };
        if numerator.is_empty()
            || !numerator.chars().all(placeholder)
            || whole
                .as_ref()
                .is_some_and(|(places, _)| places.is_empty() || !places.chars().all(placeholder))
        {
            return None;
        }
        Some(Pattern {
            prefix,
            suffix,
            whole,
            numerator: numerator.to_string(),
            denominator,
        })
    }

    fn render(&self, value: f64) -> String {
        let (mut whole, fraction) = if self.whole.is_some() {
            (value.trunc() as u64, value.fract())
        } else {
            (0, value)
        };
        let (mut numerator, denominator) = match &self.denominator {
            Denominator::Fixed(denominator) => (
                (fraction * *denominator as f64).round() as u64,
                *denominator,
            ),
            Denominator::Placeholders(places) => {
                closest(fraction, 10u64.pow(places.len().min(6) as u32) - 1)
            }
        };
        if self.whole.is_some() && numerator >= denominator {
            whole += numerator / denominator;
            numerator %= denominator;
        }
        let mut out = self.prefix.clone();
        if let Some((places, separator_width)) = &self.whole {
            out.push_str(&pad_left(whole, places, numerator != 0));
            out.push_str(&" ".repeat(*separator_width));
        }
        if numerator == 0 && self.whole.is_some() {
            // A whole number shows its whole part and blanks for the rest.
            let width = self.numerator.len() + 1 + self.denominator_width();
            out.push_str(&" ".repeat(width));
            out.push_str(&self.suffix);
            return out;
        }
        out.push_str(&pad_left(numerator, &self.numerator, false));
        out.push('/');
        let denominator_text = denominator.to_string();
        out.push_str(&denominator_text);
        if let Denominator::Placeholders(places) = &self.denominator {
            for c in places.chars().skip(denominator_text.len()) {
                if c == '?' {
                    out.push(' ');
                }
            }
        }
        out.push_str(&self.suffix);
        out
    }

    fn denominator_width(&self) -> usize {
        match &self.denominator {
            Denominator::Placeholders(places) => places.len(),
            Denominator::Fixed(denominator) => denominator.to_string().len(),
        }
    }
}

fn currency_affixes(section: &str) -> Option<(&str, String, String)> {
    const LEADING_AFFIX: [char; 2] = [' ', '('];
    const TRAILING_AFFIX: [char; 2] = [' ', ')'];

    let Some(start) = section.find("[$") else {
        return Some((section.trim(), String::new(), String::new()));
    };
    let (before, tag_and_after) = section.split_at(start);
    let end = tag_and_after.find(']')? + 1;
    let (tag, after) = tag_and_after.split_at(end);
    let Token::Currency(symbol) = Lexer::new(tag).next_token() else {
        return None;
    };
    let (body, mut prefix, mut suffix) = if before.trim_matches(LEADING_AFFIX).is_empty() {
        (after, format!("{before}{symbol}"), String::new())
    } else if after.trim_matches(TRAILING_AFFIX).is_empty() {
        (before, String::new(), format!("{symbol}{after}"))
    } else {
        return None;
    };
    let start = body.len() - body.trim_start_matches(LEADING_AFFIX).len();
    let end = body.trim_end_matches(TRAILING_AFFIX).len().max(start);
    prefix.push_str(&body[..start]);
    suffix.insert_str(0, &body[end..]);
    Some((&body[start..end], prefix, suffix))
}

/// `value` right-aligned in `places`: `0` pads with a zero, `?` with a
/// space, `#` with nothing. A zero whole part is blank beside a nonzero fraction.
fn pad_left(value: u64, places: &str, hide_zero: bool) -> String {
    let digits = if value == 0 && hide_zero && !places.contains('0') {
        String::new()
    } else {
        value.to_string()
    };
    let mut out = String::new();
    let missing = places.chars().count().saturating_sub(digits.len());
    for c in places.chars().take(missing) {
        match c {
            '0' => out.push('0'),
            '?' => out.push(' '),
            _ => {}
        }
    }
    out.push_str(&digits);
    out
}

/// The fraction closest to `value` with a denominator up to `limit`.
fn closest(value: f64, limit: u64) -> (u64, u64) {
    let mut best = (value.round() as u64, 1);
    let mut best_error = (value - best.0 as f64).abs();
    for denominator in 2..=limit.max(1) {
        let numerator = (value * denominator as f64).round() as u64;
        let error = (value - numerator as f64 / denominator as f64).abs();
        if error < best_error - 1e-12 {
            best = (numerator, denominator);
            best_error = error;
        }
    }
    best
}
