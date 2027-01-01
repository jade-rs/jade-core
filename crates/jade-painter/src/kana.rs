//! Kana that a Windows font can print as a single voiced glyph.
//! The two spellings are canonically equivalent. Keeping the original
//! spelling matters for text extraction, selection and undo.

/// Microsoft Japanese families that combine a kana and its voicing mark
/// when printing. Yu Mincho and Yu Gothic retain separate glyphs.
pub fn combines_marks(family: &str) -> bool {
    matches!(
        family,
        "MS Mincho"
            | "MS Gothic"
            | "MS PMincho"
            | "MS PGothic"
            | "ＭＳ 明朝"
            | "ＭＳ ゴシック"
            | "ＭＳ Ｐ明朝"
            | "ＭＳ Ｐゴシック"
    )
}

/// The precomposed and decomposed forms of one hiragana or katakana.
/// Spacing marks and arbitrary base + mark pairs stay separate.
pub fn spellings(text: &str) -> Option<(&'static str, &'static str)> {
    macro_rules! pairs {
        ($($one:literal => $two:literal),+ $(,)?) => {
            match text {
                $($one | $two => Some(($one, $two)),)+
                _ => None,
            }
        };
    }
    pairs! {
        "が" => "か\u{3099}", "ぎ" => "き\u{3099}", "ぐ" => "く\u{3099}",
        "げ" => "け\u{3099}", "ご" => "こ\u{3099}", "ざ" => "さ\u{3099}",
        "じ" => "し\u{3099}", "ず" => "す\u{3099}", "ぜ" => "せ\u{3099}",
        "ぞ" => "そ\u{3099}", "だ" => "た\u{3099}", "ぢ" => "ち\u{3099}",
        "づ" => "つ\u{3099}", "で" => "て\u{3099}", "ど" => "と\u{3099}",
        "ば" => "は\u{3099}", "ぱ" => "は\u{309a}", "び" => "ひ\u{3099}",
        "ぴ" => "ひ\u{309a}", "ぶ" => "ふ\u{3099}", "ぷ" => "ふ\u{309a}",
        "べ" => "へ\u{3099}", "ぺ" => "へ\u{309a}", "ぼ" => "ほ\u{3099}",
        "ぽ" => "ほ\u{309a}", "ゔ" => "う\u{3099}", "ゞ" => "ゝ\u{3099}",
        "ガ" => "カ\u{3099}", "ギ" => "キ\u{3099}", "グ" => "ク\u{3099}",
        "ゲ" => "ケ\u{3099}", "ゴ" => "コ\u{3099}", "ザ" => "サ\u{3099}",
        "ジ" => "シ\u{3099}", "ズ" => "ス\u{3099}", "ゼ" => "セ\u{3099}",
        "ゾ" => "ソ\u{3099}", "ダ" => "タ\u{3099}", "ヂ" => "チ\u{3099}",
        "ヅ" => "ツ\u{3099}", "デ" => "テ\u{3099}", "ド" => "ト\u{3099}",
        "バ" => "ハ\u{3099}", "パ" => "ハ\u{309a}", "ビ" => "ヒ\u{3099}",
        "ピ" => "ヒ\u{309a}", "ブ" => "フ\u{3099}", "プ" => "フ\u{309a}",
        "ベ" => "ヘ\u{3099}", "ペ" => "ヘ\u{309a}", "ボ" => "ホ\u{3099}",
        "ポ" => "ホ\u{309a}", "ヴ" => "ウ\u{3099}", "ヷ" => "ワ\u{3099}",
        "ヸ" => "ヰ\u{3099}", "ヹ" => "ヱ\u{3099}", "ヺ" => "ヲ\u{3099}",
        "ヾ" => "ヽ\u{3099}",
    }
}

#[cfg(test)]
mod tests {
    use super::spellings;

    #[test]
    fn canonical_voicing_pairs_round_trip() {
        let mut count = 0;
        for c in '\u{3040}'..='\u{30ff}' {
            if let Some((joined, split)) = spellings(c.encode_utf8(&mut [0; 4])) {
                assert_eq!(joined.chars().next(), Some(c));
                assert_eq!(split.chars().count(), 2);
                assert_eq!(spellings(split), Some((joined, split)));
                count += 1;
            }
        }
        assert_eq!(count, 58);
        for other in ["か", "か゛", "ｶﾞ", "か\u{309a}", "山\u{3099}"] {
            assert!(spellings(other).is_none());
        }
    }
}
