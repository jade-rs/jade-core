//! Enter in lazy mode resumes at the first visible page. Every visible page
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

fn check(visible: usize, history: &[Enter]) {
    let options = Options {
        show_crop_marks: false,
        ..options_for_seek_tests()
    };
    let numbering = numbering();
    let mut document = document();
    let (host, pages) = PerPageRecordingHost::new(HOST_PAGES);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    renderer
        .render_with_numbering(&document, &options, Some(&numbering), None, None, None)
        .unwrap();
    renderer.clear_dirty_regions();
    let window = visible..=visible + 2;
    renderer.set_visible_page_range(Some(window.clone()));
    for (step, enter) in history.iter().enumerate() {
        let first = (0..paragraphs(&mut document).len())
            .find(|&index| {
                renderer
                    .cached_paragraph_start_page(index)
                    .is_some_and(|page| page >= visible)
            })
            .expect("a paragraph starts in the window");
        let edited = first + enter.paragraph;
        let Some(anchor) = renderer
            .cached_paragraph_start_page(edited)
            .filter(|page| window.contains(page))
        else {
            continue;
        };
        let height = renderer.cached_paragraph_height(edited);
        let numbered = paragraph(&mut document, edited)
            .properties
            .as_ref()
            .is_some_and(|properties| properties.numbering.is_some());
        let mut second = paragraph(&mut document, edited).clone();
        let text = &mut paragraph(&mut document, edited).runs[0].text;
        let offset = text.len() * enter.quarter / 4;
        second.runs[0].text = text.split_off(offset);
        let at_end = second.runs[0].text.is_empty();
        paragraphs(&mut document).insert(edited + 1, BodyElement::from_paragraph(second));

        for page in &pages {
            page.clear();
        }
        let resumed = {
            let (exact, earlier, _) = renderer.window_seek_stats();
            exact + earlier + renderer.span_seek_consumed.get()
        };
        renderer.set_incremental_dirty_from(edited);
        if numbered {
            renderer.apply_paragraph_break_cache_shift_batch(edited, 1);
            renderer.invalidate_layout_from_keep_render_cache(edited);
            let after: Vec<_> = (edited..paragraphs(&mut document).len()).collect();
            renderer.invalidate_paragraph_render_cache_indices(&after);
            renderer.invalidate_paragraph_wrap_cache_from(edited);
        } else {
            renderer.set_paragraph_break_optimizations(edited, at_end, height);
        }
        renderer.prefer_visible_window_seek_once();
        renderer.mark_dirty_from_paragraph_to_end_bounded(edited, *window.end());
        renderer.set_layout_page_limit(Some(*window.end()));
        renderer
            .render_with_numbering(&document, &options, Some(&numbering), None, None, None)
            .unwrap();
        renderer.clear_dirty_regions();
        let (exact, earlier, _) = renderer.window_seek_stats();
        assert!(
            exact + earlier + renderer.span_seek_consumed.get() > resumed,
            "step {step}: {enter:?} walked from the start"
        );

        let (host, expected) = PerPageRecordingHost::new(HOST_PAGES);
        let mut fresh = CanvasRenderer::with_host(Box::new(host), false).unwrap();
        fresh.set_visible_page_range(Some(window.clone()));
        fresh.set_layout_page_limit(Some(*window.end()));
        fresh
            .render_with_numbering(&document, &options, Some(&numbering), None, None, None)
            .unwrap();
        for page in anchor..=*window.end() {
            let actual = painted(&pages[page - 1]);
            assert!(!actual.is_empty(), "step {step}: page {page} is blank");
            assert_eq!(
                actual,
                painted(&expected[page - 1]),
                "step {step}: {enter:?} at paragraph {edited} (numbered {numbered}), page {page}"
            );
        }
        // Paragraphs past the window keep the page of an earlier layout.
        for index in first..paragraphs(&mut document).len() {
            if let Some(page) = fresh.cached_paragraph_start_page(index) {
                assert_eq!(
                    renderer.cached_paragraph_start_page(index),
                    Some(page),
                    "step {step}: start page of paragraph {index}"
                );
            }
        }
    }
}

#[test]
fn enter_at_the_start_middle_and_end_matches_a_full_layout() {
    for paragraph in [0, 1, 4] {
        let history = [0, 2, 4, 0].map(|quarter| Enter { paragraph, quarter });
        check(6, &history);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]
    #[test]
    fn enter_histories_match_a_full_layout(
        visible in 2usize..12,
        history in proptest::collection::vec(
            (0usize..8, 0usize..=4).prop_map(|(paragraph, quarter)| Enter { paragraph, quarter }),
            1..6,
        ),
    ) {
        check(visible, &history);
    }
}
