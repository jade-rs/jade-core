//! Extended grapheme clusters, with a fast path for text where every
//! character is a cluster of its own.
//!
//! Line wrapping and measuring walk every run's clusters, and
//! `unicode-segmentation`'s state machine was a large share of laying out a
//! long Japanese document. Most such text holds only characters that never
//! join a neighbour into one cluster (UAX #29: no Extend, ZWJ, SpacingMark,
//! Prepend, Regional Indicator or Hangul syllable, and no CR to pair with an
//! LF), and there clusters are characters.

use unicode_segmentation::{GraphemeIndices, UnicodeSegmentation};

/// Whether `ch` always forms a cluster on its own, whatever surrounds it.
/// Conservative: a character left out only costs the slow path.
fn stands_alone(ch: char) -> bool {
    matches!(
        ch as u32,
        // Controls break on both sides (GB4, GB5) except CR before LF.
        0x00..=0x0C | 0x0E..=0x1F
            | 0x20..=0x7E
            // Latin-1, less the soft hyphen (a control).
            | 0xA0..=0xAC
            | 0xAE..=0xFF
            // General punctuation, less zero-width and format characters.
            | 0x2010..=0x2027
            | 0x2030..=0x205E
            // CJK symbols and punctuation, less the combining tone marks.
            | 0x3000..=0x3029
            | 0x3030..=0x303F
            // Hiragana, less the combining voiced sound marks.
            | 0x3041..=0x3096
            | 0x309B..=0x309F
            | 0x30A0..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            // Full-width forms and half-width katakana, less the half-width
            // voiced sound marks (Extend).
            | 0xFF01..=0xFF9D
    )
}

/// Layout clusters with byte offsets. Word for Windows 16.0.19127 and Mac
/// 16.118 give a spacing half-width voicing mark (`ﾞ`, `ﾟ`) a glyph origin
/// and advance of its own. Combining dakuten still belong to their base.
pub fn grapheme_indices(text: &str) -> Clusters<'_> {
    if text.chars().all(stands_alone) {
        Clusters::Chars(0, text)
    } else if text.contains(HALF_WIDTH_VOICING_MARKS) {
        Clusters::SplitVoicing(text.grapheme_indices(true), None)
    } else {
        Clusters::Segmented(text.grapheme_indices(true))
    }
}

const HALF_WIDTH_VOICING_MARKS: [char; 2] = ['\u{ff9e}', '\u{ff9f}'];

pub enum Clusters<'a> {
    /// Every character a cluster: where the rest of the text starts, and it.
    Chars(usize, &'a str),
    Segmented(GraphemeIndices<'a>),
    /// Clusters, and the voicing mark split off the last one.
    SplitVoicing(GraphemeIndices<'a>, Option<(usize, &'a str)>),
}

impl<'a> Iterator for Clusters<'a> {
    type Item = (usize, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Clusters::Chars(at, rest) => {
                // The first byte of a character tells its length.
                let len = match *rest.as_bytes().first()? {
                    0x00..=0x7F => 1,
                    0x80..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    _ => 4,
                };
                let (cluster, after) = rest.split_at(len);
                let start = *at;
                (*at, *rest) = (start + len, after);
                Some((start, cluster))
            }
            Clusters::Segmented(graphemes) => graphemes.next(),
            Clusters::SplitVoicing(graphemes, mark) => mark.take().or_else(|| {
                let (start, cluster) = graphemes.next()?;
                let kana = cluster
                    .strip_suffix(HALF_WIDTH_VOICING_MARKS)
                    .filter(|kana| !kana.is_empty());
                let Some(kana) = kana else {
                    return Some((start, cluster));
                };
                *mark = Some((start + kana.len(), &cluster[kana.len()..]));
                Some((start, kana))
            }),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Clusters::Chars(_, rest) => (rest.len().div_ceil(4), Some(rest.len())),
            Clusters::Segmented(graphemes) => graphemes.size_hint(),
            Clusters::SplitVoicing(graphemes, _) => (graphemes.size_hint().0, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn standalone_char() -> impl Strategy<Value = char> {
        prop_oneof![
            (0x00u32..=0x7Fu32),
            (0xA0u32..=0xFFu32),
            (0x2000u32..=0x206Fu32),
            (0x3000u32..=0x30FFu32),
            (0x4E00u32..=0x4E40u32),
            (0xFF00u32..=0xFFA0u32),
        ]
        .prop_filter_map("assigned", char::from_u32)
    }

    #[test]
    fn half_width_voicing_marks_are_characters_of_their_own() {
        assert_eq!(
            grapheme_indices("ｶﾞあﾊﾟか\u{3099}").collect::<Vec<_>>(),
            [
                (0, "ｶ"),
                (3, "ﾞ"),
                (6, "あ"),
                (9, "ﾊ"),
                (12, "ﾟ"),
                (15, "か\u{3099}")
            ]
        );
    }

    proptest! {
        /// The fast path yields what `unicode-segmentation` does, for text it
        /// takes and text it hands back.
        #[test]
        fn clusters_match_unicode_segmentation(text in proptest::collection::vec(standalone_char(), 0..40)) {
            let text: String = text.into_iter().collect();
            let fast: Vec<_> = grapheme_indices(&text).collect();
            let mut full = Vec::new();
            for (start, cluster) in text.grapheme_indices(true) {
                let (last, ch) = cluster.char_indices().next_back().unwrap();
                if last > 0 && matches!(ch, 'ﾞ' | 'ﾟ') {
                    full.push((start, &cluster[..last]));
                    full.push((start + last, &cluster[last..]));
                } else {
                    full.push((start, cluster));
                }
            }
            prop_assert_eq!(fast, full);
        }
    }

    #[test]
    fn joining_characters_take_the_slow_path() {
        for text in ["か\u{3099}", "a\u{301}", "\r\n", "👍🏽", "e\u{200D}"] {
            assert!(
                matches!(grapheme_indices(text), Clusters::Segmented(_)),
                "{text:?}"
            );
        }
        assert!(matches!(
            grapheme_indices("漢字かな、ABC\t"),
            Clusters::Chars(..)
        ));
    }
}
