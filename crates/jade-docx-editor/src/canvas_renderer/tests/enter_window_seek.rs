//! Enter and its undo in lazy mode resume at the first visible page. Every visible page
//! must then look as it does when the document is laid out from its start.
use super::*;
use jade_painter::recording::{Op, RecordingPainter};
use proptest::prelude::*;

const HOST_PAGES: usize = 120;

/// Where Enter lands: a paragraph counted from the first one that starts on
/// the visible window, and how far into its text, in quarters.
#[derive(Clone, Copy, Debug)]
struct Enter {
    paragraph: usize,
    quarter: usize,
    then_undo: bool,
}

fn numbering() -> NumberingPart {
    NumberingPart::from_xml(r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#).unwrap()
}

fn paragraphs(document: &mut Document) -> &mut Vec<BodyElement> {
    &mut document.body.as_mut().unwrap().elements
}

fn paragraph(document: &mut Document, index: usize) -> &mut Paragraph {
    let BodyElement::Paragraph(paragraph) = &mut paragraphs(document)[index] else {
        unreachable!("the test document has only paragraphs")
    };
    paragraph
}

/// Paragraphs of one to about thirty lines, so that pages break both between
/// paragraphs and inside them; every third one is numbered.
fn document() -> Document {
    let texts: Vec<_> = (0..90)
        .map(|index| format!("paragraph {index} ").repeat([1, 40, 3, 120, 8][index % 5]))
        .collect();
    let mut document =
        doc_with_paragraph_texts(&texts.iter().map(String::as_str).collect::<Vec<_>>());
    for index in (0..texts.len()).step_by(3) {
        paragraph(&mut document, index).properties = Some(ParagraphProperties {
            numbering: Some(Numbering {
                id: Some("1".into()),
                level: Some(0),
            }),
            ..Default::default()
        });
    }
    document
}

fn painted(page: &RecordingPainter) -> Vec<Op> {
    page.ops()
        .into_iter()
        .filter(|op| {
            matches!(
                op,
                Op::FillText(..) | Op::FillShapedText(..) | Op::FillRect(..)
            )
        })
        .collect()
}

struct Editor {
    document: Document,
    numbering: NumberingPart,
    options: Options,
    renderer: CanvasRenderer<RecordingPainter>,
    pages: Vec<RecordingPainter>,
    window: std::ops::RangeInclusive<usize>,
}

impl Editor {
    fn new(visible: usize) -> Self {
        let options = Options {
            show_crop_marks: false,
            ..options_for_seek_tests()
        };
        let numbering = numbering();
        let document = document();
        let (host, pages) = PerPageRecordingHost::new(HOST_PAGES);
        let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
        renderer
            .render_with_numbering(&document, &options, Some(&numbering), None, None, None)
            .unwrap();
        renderer.clear_dirty_regions();
        let window = visible..=visible + 2;
        renderer.set_visible_page_range(Some(window.clone()));
        Self {
            document,
            numbering,
            options,
            renderer,
            pages,
            window,
        }
    }

    fn first_visible_paragraph(&mut self) -> usize {
        (0..paragraphs(&mut self.document).len())
            .find(|&index| {
                self.renderer
                    .cached_paragraph_start_page(index)
                    .is_some_and(|page| page >= *self.window.start())
            })
            .expect("a paragraph starts in the window")
    }

    fn is_numbered(&mut self, index: usize) -> bool {
        paragraph(&mut self.document, index)
            .properties
            .as_ref()
            .is_some_and(|properties| properties.numbering.is_some())
    }

    fn enter(&mut self, edited: usize, quarter: usize) {
        let height = self.renderer.cached_paragraph_height(edited);
        let mut second = paragraph(&mut self.document, edited).clone();
        let text = &mut paragraph(&mut self.document, edited).runs[0].text;
        let offset = text.len() * quarter / 4;
        second.runs[0].text = text.split_off(offset);
        let at_end = second.runs[0].text.is_empty();
        paragraphs(&mut self.document).insert(edited + 1, BodyElement::from_paragraph(second));

        self.renderer.set_incremental_dirty_from(edited);
        if self.is_numbered(edited) {
            self.renderer
                .apply_paragraph_break_cache_shift_batch(edited, 1);
            self.renderer
                .invalidate_layout_from_keep_render_cache(edited);
            let after: Vec<_> = (edited..paragraphs(&mut self.document).len()).collect();
            self.renderer
                .invalidate_paragraph_render_cache_indices(&after);
            self.renderer.invalidate_paragraph_wrap_cache_from(edited);
        } else {
            self.renderer
                .set_paragraph_break_optimizations(edited, at_end, height);
        }
    }

    fn undo_enter(&mut self, edited: usize) {
        let BodyElement::Paragraph(second) = paragraphs(&mut self.document).remove(edited + 1)
        else {
            unreachable!("the test document has only paragraphs")
        };
        paragraph(&mut self.document, edited).runs[0]
            .text
            .push_str(&second.runs[0].text);
        self.renderer.set_incremental_dirty_from(edited);
        self.renderer
            .set_band_redraw_suppressed_for_structural_edit(true);
        self.renderer.mark_paragraph_dirty(edited);
        self.renderer.invalidate_layout_from(edited);
        self.renderer.invalidate_paragraph_wrap_cache_from(edited);
    }

    /// Renders the edit from the first visible page and compares the pages
    /// from the edited one on with a layout from the start.
    fn render_and_compare(&mut self, edited: usize, anchor: usize, label: &str) {
        let resumes = |renderer: &CanvasRenderer<RecordingPainter>| {
            let (exact, earlier, _) = renderer.window_seek_stats();
            exact + earlier + renderer.span_seek_consumed.get()
        };
        for page in &self.pages {
            page.clear();
        }
        let before = resumes(&self.renderer);
        let end = *self.window.end();
        self.renderer.prefer_visible_window_seek_once();
        self.renderer
            .mark_dirty_from_paragraph_to_end_bounded(edited, end);
        self.renderer.set_layout_page_limit(Some(end));
        self.renderer
            .render_with_numbering(
                &self.document,
                &self.options,
                Some(&self.numbering),
                None,
                None,
                None,
            )
            .unwrap();
        self.renderer.clear_dirty_regions();
        assert!(
            resumes(&self.renderer) > before,
            "{label}: walked from the start"
        );

        let (host, expected) = PerPageRecordingHost::new(HOST_PAGES);
        let mut fresh = CanvasRenderer::with_host(Box::new(host), false).unwrap();
        fresh.set_visible_page_range(Some(self.window.clone()));
        fresh.set_layout_page_limit(Some(end));
        fresh
            .render_with_numbering(
                &self.document,
                &self.options,
                Some(&self.numbering),
                None,
                None,
                None,
            )
            .unwrap();
        for page in anchor..=end {
            let actual = painted(&self.pages[page - 1]);
            assert!(!actual.is_empty(), "{label}: page {page} is blank");
            assert_eq!(
                actual,
                painted(&expected[page - 1]),
                "{label}: paragraph {edited}, page {page}"
            );
        }
        // Paragraphs past the window keep the page of an earlier layout.
        for index in 0..paragraphs(&mut self.document).len() {
            let Some(page) = fresh.cached_paragraph_start_page(index) else {
                continue;
            };
            assert_eq!(
                self.renderer.cached_paragraph_start_page(index),
                Some(page),
                "{label}: start page of paragraph {index}"
            );
        }
    }
}

fn check(visible: usize, history: &[Enter]) {
    let mut editor = Editor::new(visible);
    for (step, enter) in history.iter().enumerate() {
        let edited = editor.first_visible_paragraph() + enter.paragraph;
        let page_of = |editor: &Editor| {
            editor
                .renderer
                .cached_paragraph_start_page(edited)
                .filter(|page| editor.window.contains(page))
        };
        let Some(anchor) = page_of(&editor) else {
            continue;
        };
        editor.enter(edited, enter.quarter);
        editor.render_and_compare(edited, anchor, &format!("step {step} {enter:?}"));
        if enter.then_undo {
            let anchor = page_of(&editor).expect("the split paragraph stays in the window");
            editor.undo_enter(edited);
            editor.render_and_compare(edited, anchor, &format!("step {step} undo of {enter:?}"));
        }
    }
}

#[test]
fn enter_at_the_start_middle_and_end_matches_a_full_layout() {
    for paragraph in [0, 1, 4] {
        for then_undo in [false, true] {
            let history = [0, 2, 4, 0].map(|quarter| Enter {
                paragraph,
                quarter,
                then_undo,
            });
            check(6, &history);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]
    #[test]
    fn enter_histories_match_a_full_layout(
        visible in 2usize..12,
        history in proptest::collection::vec(
            (0usize..8, 0usize..=4, any::<bool>()).prop_map(|(paragraph, quarter, then_undo)| Enter {
                paragraph,
                quarter,
                then_undo,
            }),
            1..6,
        ),
    ) {
        check(visible, &history);
    }
}
