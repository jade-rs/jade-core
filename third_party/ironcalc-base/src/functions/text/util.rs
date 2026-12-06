use std::{borrow::Cow, ops::Range};

fn excel_lowercase_chars(text: &str) -> impl Iterator<Item = (usize, char, char)> + '_ {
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
            'K' | 'ẞ' => original,
            other => other.to_lowercase().next().unwrap_or(other),
        };
        Some((offset, original, lower))
    })
}

pub(super) fn excel_lowercase(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    excel_lowercase_chars(text)
        .map(|(_, _, lower)| lower)
        .collect()
}

/// Comparison text retains offsets to its source when case conversion changes
/// a character's UTF-8 width.
pub(super) struct DelimiterText<'a> {
    source: &'a str,
    comparable: Cow<'a, str>,
    offsets: Vec<(usize, usize)>,
}

impl<'a> DelimiterText<'a> {
    pub(super) fn new(source: &'a str, ignore_case: bool) -> Self {
        let mut offsets = Vec::new();
        let comparable = if !ignore_case {
            Cow::Borrowed(source)
        } else if source.is_ascii() {
            Cow::Owned(source.to_ascii_lowercase())
        } else {
            let mut folded = String::with_capacity(source.len());
            for (at, original, lower) in excel_lowercase_chars(source) {
                folded.push(lower);
                if original.len_utf8() != lower.len_utf8() {
                    offsets.push((folded.len(), at + original.len_utf8()));
                }
            }
            Cow::Owned(folded)
        };
        Self {
            source,
            comparable,
            offsets,
        }
    }

    pub(super) fn comparable(&self) -> &str {
        &self.comparable
    }

    fn source_offset(&self, at: usize) -> usize {
        let count = self.offsets.partition_point(|(folded, _)| *folded <= at);
        let Some(index) = count.checked_sub(1) else {
            return at;
        };
        let (folded, source) = self.offsets[index];
        source + (at - folded)
    }

    pub(super) fn source_slice(&self, range: Range<usize>) -> &'a str {
        &self.source[self.source_offset(range.start)..self.source_offset(range.end)]
    }
}

/// Locates a literal delimiter in the original string, in the order of search.
pub(super) fn match_delimiter(
    text: &str,
    delimiter: &str,
    instance: isize,
    ignore_case: bool,
    match_end: bool,
) -> Option<Range<usize>> {
    let forward = instance > 0;
    let index = instance.unsigned_abs() - 1;
    if delimiter.is_empty() {
        let boundary = if forward { 0 } else { text.len() };
        return Some(boundary..boundary);
    }
    if ignore_case {
        let text = DelimiterText::new(text, true);
        let delimiter = excel_lowercase(delimiter);
        let span = delimiter_span(text.comparable(), &delimiter, forward, index, match_end)?;
        return Some(text.source_offset(span.start)..text.source_offset(span.end));
    }
    delimiter_span(text, delimiter, forward, index, match_end)
}

fn delimiter_span(
    text: &str,
    delimiter: &str,
    forward: bool,
    index: usize,
    match_end: bool,
) -> Option<Range<usize>> {
    let match_span = |(start, found): (usize, &str)| start..start + found.len();
    if forward {
        text.match_indices(delimiter)
            .map(match_span)
            .chain(match_end.then_some(text.len()..text.len()))
            .nth(index)
    } else {
        text.rmatch_indices(delimiter)
            .map(match_span)
            .chain(match_end.then_some(0..0))
            .nth(index)
    }
}

pub(crate) fn substitute(
    text: &str,
    old_text: &str,
    new_text: &str,
    instance: Option<usize>,
) -> Result<String, crate::expressions::token::Error> {
    use crate::expressions::token::Error;
    let mut result = String::new();
    let mut units = 0usize;
    let mut append = |part: &str| -> Result<(), Error> {
        units = units.saturating_add(part.encode_utf16().count());
        if units > 32767 {
            return Err(Error::VALUE);
        }
        result.push_str(part);
        Ok(())
    };
    let mut cursor = 0;
    if !old_text.is_empty() {
        let mut replace_at = |start| -> Result<(), Error> {
            append(&text[cursor..start])?;
            append(new_text)?;
            cursor = start + old_text.len();
            Ok(())
        };
        if let Some(instance) = instance {
            // A requested occurrence counts every matching start, including
            // overlaps. Replacing all matches consumes each match in turn.
            if let Some((start, _)) = text
                .char_indices()
                .filter(|(start, _)| text[*start..].starts_with(old_text))
                .nth(instance - 1)
            {
                replace_at(start)?;
            }
        } else {
            for (start, _) in text.match_indices(old_text) {
                replace_at(start)?;
            }
        }
    }
    append(&text[cursor..])?;
    Ok(result)
}

#[cfg(test)]
mod tests {

    use super::match_delimiter;

    enum Case {
        Sensitive,
        Insensitive,
    }

    fn text_after(text: &str, delimiter: &str, instance: isize, case: Case) -> Option<String> {
        let span = match_delimiter(
            text,
            delimiter,
            instance,
            matches!(case, Case::Insensitive),
            false,
        )?;
        Some(text[span.end..].to_owned())
    }

    fn text_before(text: &str, delimiter: &str, instance: isize, case: Case) -> Option<String> {
        let span = match_delimiter(
            text,
            delimiter,
            instance,
            matches!(case, Case::Insensitive),
            false,
        )?;
        Some(text[..span.start].to_owned())
    }

    #[test]
    fn test_text_after_sensitive() {
        assert_eq!(
            text_after("One element", "ele", 1, Case::Sensitive),
            Some("ment".to_string())
        );
        assert_eq!(
            text_after("One element", "e", 1, Case::Sensitive),
            Some(" element".to_string())
        );
        assert_eq!(
            text_after("One element", "e", 4, Case::Sensitive),
            Some("nt".to_string())
        );
        assert_eq!(text_after("One element", "e", 5, Case::Sensitive), None);
        assert_eq!(
            text_after("長壽相等！", "相", 1, Case::Sensitive),
            Some("等！".to_string())
        );
    }
    #[test]
    fn test_text_before_sensitive() {
        assert_eq!(
            text_before("One element", "ele", 1, Case::Sensitive),
            Some("One ".to_string())
        );
        assert_eq!(
            text_before("One element", "e", 1, Case::Sensitive),
            Some("On".to_string())
        );
        assert_eq!(
            text_before("One element", "e", 4, Case::Sensitive),
            Some("One elem".to_string())
        );
        assert_eq!(text_before("One element", "e", 5, Case::Sensitive), None);
        assert_eq!(
            text_before("長壽相等！", "相", 1, Case::Sensitive),
            Some("長壽".to_string())
        );
    }
    #[test]
    fn test_text_after_insensitive() {
        assert_eq!(
            text_after("One element", "eLe", 1, Case::Insensitive),
            Some("ment".to_string())
        );
        assert_eq!(
            text_after("One element", "E", 1, Case::Insensitive),
            Some(" element".to_string())
        );
        assert_eq!(
            text_after("One element", "E", 4, Case::Insensitive),
            Some("nt".to_string())
        );
        assert_eq!(text_after("One element", "E", 5, Case::Insensitive), None);
        assert_eq!(
            text_after("長壽相等！", "相", 1, Case::Insensitive),
            Some("等！".to_string())
        );
    }
    #[test]
    fn test_text_before_insensitive() {
        assert_eq!(
            text_before("One element", "eLe", 1, Case::Insensitive),
            Some("One ".to_string())
        );
        assert_eq!(
            text_before("One element", "E", 1, Case::Insensitive),
            Some("On".to_string())
        );
        assert_eq!(
            text_before("One element", "E", 4, Case::Insensitive),
            Some("One elem".to_string())
        );
        assert_eq!(text_before("One element", "E", 5, Case::Insensitive), None);
        assert_eq!(
            text_before("長壽相等！", "相", 1, Case::Insensitive),
            Some("長壽".to_string())
        );
    }
}
