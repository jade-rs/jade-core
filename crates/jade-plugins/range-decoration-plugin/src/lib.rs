//! Draws underlines and highlights that the host chose on ranges of
//! paragraphs: proofreading hits, defined terms, search results.
//!
//! The plugin finds nothing by itself. Whatever analysed the document hands
//! it the ranges through `plugin_configure`, and this crate's whole job is to
//! look up a paragraph's text and return how to draw those ranges.
//!
//! ## Why a plugin instead of host overlays
//!
//! A host can also place its own elements over the page with
//! `getRangeClientRects`, but that costs one worker request per range on
//! every scroll and relayout. With a thousand marks the requests queue ahead
//! of page bitmaps and edits, and pages stay blank after scrolling. A plugin
//! is asked while the page is drawn, its answer is cached per paragraph
//! text, and the marks move with the text for free.
//!
//! ## Why the configuration is keyed on text
//!
//! The host caches decoration results per paragraph *text* and shares one
//! entry between two paragraphs with the same body, so the plugin is only
//! ever asked "what should this string look like". Two paragraphs with
//! byte-identical text therefore get the union of their ranges. For marks
//! computed from the text (proofreading) the two sets are the same anyway.
//!
//! ## Configuration format
//!
//! ```json
//! {
//!   "paragraphs": [
//!     {
//!       "text": "委託料は月額 550,000 円とする。",
//!       "ranges": [
//!         { "start": 0, "end": 9, "style": "underline", "color": "#E53935", "thickness": 2 },
//!         { "start": 18, "end": 25, "style": "highlight", "color": "rgba(30,136,229,0.15)" }
//!       ]
//!     }
//!   ]
//! }
//! ```
//!
//! `start` / `end` are UTF-8 byte offsets into `text`. `style` is one of
//! `underline` (optional `thickness` in CSS px), `highlight`, `squiggly` and
//! `double_underline`; `color` is any CSS color. Ranges that are empty, run
//! past the text or split a character are dropped rather than failing the
//! whole configuration, because a stale range on one paragraph should not
//! hide the marks on every other.

use std::cell::RefCell;
use std::collections::HashMap;

use jade_preview_plugin_api::{DecoratedRange, DecorationStyle, export_plugin};
use serde::Deserialize;

/// How one range is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    Underline,
    Highlight,
    Squiggly,
    DoubleUnderline,
}

/// One decorated span within a paragraph.
#[derive(Debug, Clone, Deserialize)]
pub struct Range {
    pub start: usize,
    pub end: usize,
    pub style: Style,
    pub color: String,
    /// Stroke width in CSS px for `underline`. Ignored by the other styles.
    #[serde(default)]
    pub thickness: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Paragraph {
    pub text: String,
    #[serde(default)]
    pub ranges: Vec<Range>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub paragraphs: Vec<Paragraph>,
}

thread_local! {
    // The guest is single-threaded (wasm32-unknown-unknown). The host asks on
    // the render path one paragraph at a time, so look the text up by hash.
    static BY_TEXT: RefCell<HashMap<String, Vec<DecoratedRange>>> = RefCell::new(HashMap::new());
}

fn decorated(text: &str, range: &Range) -> Option<DecoratedRange> {
    if range.start >= range.end
        || range.end > text.len()
        || !text.is_char_boundary(range.start)
        || !text.is_char_boundary(range.end)
        || range.color.is_empty()
    {
        return None;
    }
    let color = range.color.clone();
    let style = match range.style {
        Style::Underline => DecorationStyle::Underline {
            color,
            thickness_px: range
                .thickness
                .filter(|width| width.is_finite() && *width > 0.0),
        },
        Style::Highlight => DecorationStyle::Highlight { color },
        Style::Squiggly => DecorationStyle::Squiggly { color },
        Style::DoubleUnderline => DecorationStyle::DoubleUnderline { color },
    };
    Some(DecoratedRange {
        start: range.start,
        end: range.end,
        style,
    })
}

/// Accepts a configuration blob from the host.
///
/// A blob that does not parse is rejected and the previous configuration
/// stays in place, so a broken update never wipes the marks already drawn.
pub fn configure(payload: &str) -> bool {
    let Ok(config) = serde_json::from_str::<Config>(payload) else {
        return false;
    };
    let mut by_text: HashMap<String, Vec<DecoratedRange>> = HashMap::new();
    for paragraph in config.paragraphs {
        let ranges: Vec<DecoratedRange> = paragraph
            .ranges
            .iter()
            .filter_map(|range| decorated(&paragraph.text, range))
            .collect();
        if ranges.is_empty() {
            continue;
        }
        // Identical paragraphs in different places share one cache entry on the
        // host side; merge rather than overwrite so neither loses its marks.
        by_text.entry(paragraph.text).or_default().extend(ranges);
    }
    BY_TEXT.with(|current| *current.borrow_mut() = by_text);
    true
}

/// Returns how to draw the configured ranges within `text`.
pub fn decorate(text: &str) -> Vec<DecoratedRange> {
    BY_TEXT.with(|current| current.borrow().get(text).cloned().unwrap_or_default())
}

export_plugin!(decorate, configure);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_each_style_with_its_color() {
        assert!(configure(
            r##"{"paragraphs":[{"text":"委託料は月額 550,000 円","ranges":[
                 {"start":0,"end":9,"style":"underline","color":"#E53935","thickness":2},
                 {"start":9,"end":18,"style":"highlight","color":"rgba(30,136,229,0.15)"},
                 {"start":19,"end":26,"style":"squiggly","color":"#43A047"},
                 {"start":27,"end":30,"style":"double_underline","color":"#6D4C41"}]}]}"##
        ));
        let ranges = decorate("委託料は月額 550,000 円");
        assert_eq!(ranges.len(), 4);
        assert_eq!(
            ranges[0].style,
            DecorationStyle::Underline {
                color: "#E53935".into(),
                thickness_px: Some(2.0)
            }
        );
        assert_eq!(
            ranges[1].style,
            DecorationStyle::Highlight {
                color: "rgba(30,136,229,0.15)".into()
            }
        );
        assert_eq!(
            ranges[2].style,
            DecorationStyle::Squiggly {
                color: "#43A047".into()
            }
        );
        assert_eq!(
            ranges[3].style,
            DecorationStyle::DoubleUnderline {
                color: "#6D4C41".into()
            }
        );
        assert_eq!((ranges[0].start, ranges[0].end), (0, 9));
    }

    #[test]
    fn leaves_unconfigured_text_alone() {
        assert!(configure(r#"{"paragraphs":[]}"#));
        assert!(decorate("何も設定されていない段落").is_empty());
    }

    #[test]
    fn an_underline_without_a_usable_thickness_uses_the_host_default() {
        assert!(configure(
            r##"{"paragraphs":[{"text":"abc","ranges":[
                 {"start":0,"end":1,"style":"underline","color":"#000000"},
                 {"start":1,"end":2,"style":"underline","color":"#000000","thickness":0}]}]}"##
        ));
        for range in decorate("abc") {
            assert_eq!(
                range.style,
                DecorationStyle::Underline {
                    color: "#000000".into(),
                    thickness_px: None
                }
            );
        }
    }

    #[test]
    fn a_stale_range_is_dropped_and_the_rest_still_drawn() {
        // 設定と実際の本文が食い違うことはある（解析のあとに編集された段落など）。
        // 1 つの範囲が壊れていても、ほかの段落・範囲の印は残す。
        assert!(configure(
            r##"{"paragraphs":[
                 {"text":"abc","ranges":[{"start":0,"end":99,"style":"highlight","color":"#ffff00"},
                                         {"start":1,"end":2,"style":"highlight","color":"#ffff00"}]},
                 {"text":"あい","ranges":[{"start":1,"end":3,"style":"underline","color":"#ff0000"}]},
                 {"text":"xyz","ranges":[{"start":2,"end":2,"style":"underline","color":"#ff0000"},
                                         {"start":0,"end":1,"style":"underline","color":""}]},
                 {"text":"ok","ranges":[{"start":0,"end":2,"style":"squiggly","color":"red"}]}]}"##
        ));
        assert_eq!(decorate("abc").len(), 1, "範囲外の 1 件だけ落とす");
        assert!(decorate("あい").is_empty(), "文字の途中で切る範囲は落とす");
        assert!(decorate("xyz").is_empty(), "空の範囲・色の無い範囲は落とす");
        assert_eq!(decorate("ok").len(), 1);
    }

    #[test]
    fn identical_paragraphs_merge_rather_than_overwrite() {
        assert!(configure(
            r##"{"paragraphs":[
                 {"text":"同じ本文","ranges":[{"start":0,"end":3,"style":"underline","color":"#ff0000"}]},
                 {"text":"同じ本文","ranges":[{"start":6,"end":9,"style":"highlight","color":"#ffff00"}]}]}"##
        ));
        assert_eq!(decorate("同じ本文").len(), 2);
    }

    #[test]
    fn a_blob_that_does_not_parse_keeps_the_previous_configuration() {
        assert!(configure(
            r##"{"paragraphs":[{"text":"abc","ranges":[{"start":0,"end":1,"style":"highlight","color":"#ffff00"}]}]}"##
        ));
        assert!(!configure("{ これは JSON ではない"));
        assert!(!configure(
            r##"{"paragraphs":[{"text":"abc","ranges":[{"start":0,"end":1,"style":"wavy","color":"#ff0000"}]}]}"##
        ));
        assert_eq!(decorate("abc").len(), 1, "前の設定が残っていること");
    }
}
