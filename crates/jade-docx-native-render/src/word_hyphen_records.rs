//! The character Word for Windows records for a hyphen control.
//!
//! Word paints `w:softHyphen` at the end of a line and every
//! `w:noBreakHyphen` as U+002D. U+00AD and U+2011 typed as text in `w:t`
//! are painted as themselves. The document model keeps one character for
//! both forms, so a coordinate report reads the form from the source part.

/// How a soft or non-breaking hyphen is written in the document part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HyphenSource {
    /// `w:softHyphen`.
    SoftElement,
    /// U+00AD in `w:t`.
    SoftText,
    /// `w:noBreakHyphen`.
    NoBreakElement,
    /// U+2011 in `w:t`.
    NoBreakText,
}

impl HyphenSource {
    /// The model's character for this hyphen.
    pub fn character(self) -> char {
        match self {
            Self::SoftElement | Self::SoftText => '\u{ad}',
            Self::NoBreakElement | Self::NoBreakText => '\u{2011}',
        }
    }

    /// The text Word for Windows records where it paints this hyphen.
    pub fn word_record(self) -> &'static str {
        match self {
            Self::SoftElement | Self::NoBreakElement => "-",
            Self::SoftText => "\u{ad}",
            Self::NoBreakText => "\u{2011}",
        }
    }
}

/// The soft and non-breaking hyphens of a WordprocessingML part, in source
/// order.
pub fn hyphen_sources(part_xml: &str) -> Vec<HyphenSource> {
    let mut sources = Vec::new();
    let mut rest = part_xml;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find('>') else {
            break;
        };
        let tag = &rest[..close];
        rest = &rest[close + 1..];
        let name = tag
            .split(|character: char| character.is_whitespace() || character == '/')
            .next()
            .unwrap_or("");
        match name {
            "w:softHyphen" => sources.push(HyphenSource::SoftElement),
            "w:noBreakHyphen" => sources.push(HyphenSource::NoBreakElement),
            "w:t" if !tag.ends_with('/') => {
                let end = rest.find("</w:t>").unwrap_or(rest.len());
                sources.extend(rest[..end].chars().filter_map(|character| match character {
                    '\u{ad}' => Some(HyphenSource::SoftText),
                    '\u{2011}' => Some(HyphenSource::NoBreakText),
                    _ => None,
                }));
                rest = &rest[end..];
            }
            _ => {}
        }
    }
    sources
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyphen_sources_follow_the_part_in_order() {
        let xml = "<w:p><w:r><w:t xml:space=\"preserve\">a\u{ad}b\u{2011}c</w:t>\
                   <w:softHyphen/><w:t>d</w:t><w:noBreakHyphen /><w:tab/><w:t/>\
                   <w:instrText>\u{ad}</w:instrText></w:r></w:p>";
        let sources = hyphen_sources(xml);
        assert_eq!(
            sources,
            [
                HyphenSource::SoftText,
                HyphenSource::NoBreakText,
                HyphenSource::SoftElement,
                HyphenSource::NoBreakElement,
            ]
        );
        let records: Vec<_> = sources.iter().map(|source| source.word_record()).collect();
        assert_eq!(records, ["\u{ad}", "\u{2011}", "-", "-"]);
        let model: String = sources.iter().map(|source| source.character()).collect();
        assert_eq!(model, "\u{ad}\u{2011}\u{ad}\u{2011}");
    }
}
