//! Decoration plugins see a paragraph's model text; their ranges are drawn on
//! the laid-out text.
//!
//! Hosts read paragraphs with `documentSnapshot` / `paragraph_text`: the runs'
//! text as stored. The layout's text differs where the view changes what is
//! drawn. A tab's layout segment carries no text, so the renderer used to pad
//! it with a space; a computed field (DOCPROPERTY, PAGE, ...) draws a result
//! the runs do not hold; No Markup and Original leave out one side of each
//! revision. Plugins are keyed on text, so a host that configured one from
//! `documentSnapshot` (proofreading marks, review marks)
//! matched nothing on those paragraphs and their marks never showed.
//!
//! The renderer now asks plugins with the model text and maps the ranges they
//! return onto layout offsets with [`ModelDecorationText::to_layout`]. A run
//! whose layout text is its model text byte for byte maps offset by offset; any
//! other run (a field result, a hidden revision, an object) maps to its edges,
//! so a mark that touches it covers what the run draws.
//!
//! Paragraphs drawn as one because the view hides the mark between them are
//! still separate paragraphs to a host, so each is asked about on its own
//! text; the joined text would match nothing the host configured.

use crate::document::Run;
use crate::plugins::DecoratedRange;

/// Where one model run's text sits in the model text and in the layout text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RunSpan {
    pub model: (usize, usize),
    pub layout: (usize, usize),
    /// The layout holds the run's model text unchanged, so offsets inside the
    /// run map one to one.
    pub verbatim: bool,
}

/// A paragraph's model text and how it lines up with its layout text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModelDecorationText {
    pub text: String,
    runs: Vec<RunSpan>,
    layout_len: usize,
}

impl ModelDecorationText {
    /// `layout_starts[i]` is the length of the layout text when the layout
    /// pass reached run `i`; `layout_end` is its length after the last run.
    pub fn from_runs<'a>(
        run_texts: impl IntoIterator<Item = &'a str>,
        layout_starts: &[usize],
        layout_end: usize,
        layout_text: &str,
    ) -> Self {
        let mut text = String::new();
        let mut runs = Vec::with_capacity(layout_starts.len());
        for (index, run_text) in run_texts.into_iter().enumerate() {
            let Some(&layout_start) = layout_starts.get(index) else {
                break;
            };
            let layout_finish = layout_starts
                .get(index + 1)
                .copied()
                .unwrap_or(layout_end)
                .max(layout_start);
            let model_start = text.len();
            text.push_str(run_text);
            runs.push(RunSpan {
                model: (model_start, text.len()),
                layout: (layout_start, layout_finish),
                verbatim: layout_text.get(layout_start..layout_finish) == Some(run_text),
            });
        }
        Self {
            text,
            runs,
            layout_len: layout_end,
        }
    }

    /// [`Self::from_runs`], or `None` when the layout shows the runs' text as
    /// it is and offsets need no mapping.
    pub fn unless_shown_as_is(
        runs: &[Run],
        layout_starts: &[usize],
        layout_text: &str,
    ) -> Option<Self> {
        let run_texts = || runs.iter().map(|run| run.text.as_str());
        let rest = run_texts().try_fold(layout_text, |rest, text| rest.strip_prefix(text));
        (rest != Some(""))
            .then(|| Self::from_runs(run_texts(), layout_starts, layout_text.len(), layout_text))
    }

    /// The text after its first `bytes`: a note's own, after the number the
    /// renderer puts before it.
    pub fn without_prefix(mut self, bytes: usize) -> Self {
        let bytes = bytes.min(self.text.len());
        self.text.drain(..bytes);
        for span in &mut self.runs {
            if span.verbatim && span.model.0 < bytes {
                span.layout.0 = (span.layout.0 + bytes - span.model.0).min(span.layout.1);
            }
            span.model.0 = span.model.0.saturating_sub(bytes);
            span.model.1 = span.model.1.saturating_sub(bytes);
        }
        self
    }

    fn layout_start(&self, offset: usize) -> usize {
        for span in &self.runs {
            if span.model.0 <= offset && offset < span.model.1 {
                return if span.verbatim {
                    span.layout.0 + (offset - span.model.0)
                } else {
                    span.layout.0
                };
            }
        }
        self.layout_len
    }

    fn layout_end(&self, offset: usize) -> usize {
        for span in &self.runs {
            if span.model.0 < offset && offset <= span.model.1 {
                return if span.verbatim {
                    span.layout.0 + (offset - span.model.0)
                } else {
                    span.layout.1
                };
            }
        }
        self.runs.first().map_or(0, |span| span.layout.0)
    }

    /// Moves ranges a plugin returned for [`Self::text`] onto layout offsets,
    /// dropping the ones that end up empty (a mark wholly inside a revision
    /// the view hides).
    pub fn to_layout(&self, ranges: Vec<DecoratedRange>) -> Vec<DecoratedRange> {
        ranges
            .into_iter()
            .filter_map(|range| {
                let start = self.layout_start(range.start);
                let end = self.layout_end(range.end);
                (start < end).then_some(DecoratedRange {
                    start,
                    end,
                    ..range
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::DecorationStyle;

    fn mark(start: usize, end: usize) -> DecoratedRange {
        DecoratedRange {
            start,
            end,
            style: DecorationStyle::Highlight {
                color: "#ffff00".into(),
            },
        }
    }

    fn spans(ranges: &[DecoratedRange]) -> Vec<(usize, usize)> {
        ranges
            .iter()
            .map(|range| (range.start, range.end))
            .collect()
    }

    #[test]
    fn a_tab_keeps_its_model_character_and_offsets() {
        // The layout keeps the tab in its text; the model text is what hosts read.
        let layout = "Hello\tWorld\t";
        let text = ModelDecorationText::from_runs(
            ["Hello", "\t", "World", "\t"],
            &[0, 5, 6, 11],
            12,
            layout,
        );
        assert_eq!(text.text, "Hello\tWorld\t");
        assert_eq!(
            spans(&text.to_layout(vec![mark(6, 11), mark(0, 12)])),
            [(6, 11), (0, 12)]
        );
    }

    #[test]
    fn text_after_a_computed_field_moves_past_the_result_the_runs_do_not_hold() {
        // "Title: " then a DOCPROPERTY field whose run holds no text but draws
        // "Live" in the layout, then " ok".
        let layout = "Title: Live ok";
        let text = ModelDecorationText::from_runs(["Title: ", "", " ok"], &[0, 7, 11], 14, layout);
        assert_eq!(text.text, "Title:  ok");
        // "ok" in the model (8..10) is "ok" in the layout (12..14).
        assert_eq!(spans(&text.to_layout(vec![mark(8, 10)])), [(12, 14)]);
        // "Title:" stays where it was.
        assert_eq!(spans(&text.to_layout(vec![mark(0, 6)])), [(0, 6)]);
        // A mark across the field covers its result.
        assert_eq!(spans(&text.to_layout(vec![mark(0, 10)])), [(0, 14)]);
    }

    #[test]
    fn a_note_leaves_out_its_number_and_the_separator_in_the_texts_run() {
        let text = ModelDecorationText::from_runs(
            ["12", " Hello", " World"],
            &[0, 2, 8],
            14,
            "12 Hello World",
        )
        .without_prefix(3);
        assert_eq!(text.text, "Hello World");
        assert_eq!(
            spans(&text.to_layout(vec![mark(0, 5), mark(6, 11), mark(2, 8)])),
            [(3, 8), (9, 14), (5, 11)]
        );
    }

    #[test]
    fn a_revision_the_view_hides_is_skipped_and_a_mark_inside_it_is_dropped() {
        // No Markup: the deleted run "old " is not laid out.
        let layout = "keep new";
        let text = ModelDecorationText::from_runs(["keep ", "old ", "new"], &[0, 5, 5], 8, layout);
        assert_eq!(text.text, "keep old new");
        assert_eq!(
            spans(&text.to_layout(vec![mark(9, 12)])),
            [(5, 8)],
            "\"new\" after the hidden run"
        );
        assert!(
            text.to_layout(vec![mark(5, 8)]).is_empty(),
            "wholly inside the hidden run"
        );
        assert_eq!(spans(&text.to_layout(vec![mark(0, 12)])), [(0, 8)]);
    }

    #[test]
    fn a_run_the_layout_rewrites_maps_to_its_edges() {
        // Caps: the layout draws "ABC" for the model's "abc".
        let layout = "x ABC y";
        let text = ModelDecorationText::from_runs(["x ", "abc", " y"], &[0, 2, 5], 7, layout);
        assert_eq!(spans(&text.to_layout(vec![mark(3, 4)])), [(2, 5)]);
        assert_eq!(
            spans(&text.to_layout(vec![mark(0, 1), mark(6, 7)])),
            [(0, 1), (6, 7)]
        );
    }

    #[test]
    fn identical_texts_map_identically() {
        let layout = "第1条　目的";
        let text =
            ModelDecorationText::from_runs(["第1条", "　目的"], &[0, 7], layout.len(), layout);
        assert_eq!(text.text, layout);
        assert_eq!(
            spans(&text.to_layout(vec![mark(0, 7), mark(10, 16)])),
            [(0, 7), (10, 16)]
        );
    }
}
