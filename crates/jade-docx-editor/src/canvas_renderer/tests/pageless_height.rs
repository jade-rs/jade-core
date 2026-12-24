//! A pageless view is as tall as its document, however little of it a pass
//! lays out afresh.
use super::*;

#[test]
fn a_repaint_keeps_the_height_of_the_document() {
    let texts: Vec<_> = (0..60).map(|index| format!("paragraph {index}")).collect();
    let texts: Vec<_> = texts.iter().map(String::as_str).collect();
    let document = doc_with_paragraph_texts(&texts);
    let options = options_for_seek_tests();
    let (host, pages) = PerPageRecordingHost::new(1);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), true).unwrap();
    renderer.render(&document, &options).unwrap();
    let (_, height) = renderer.canvas_size_css();
    let drawn = |pages: &[jade_painter::recording::RecordingPainter]| {
        pages[0]
            .ops()
            .into_iter()
            .filter(|op| matches!(op, jade_painter::recording::Op::FillText(..)))
            .count()
    };
    let first = drawn(&pages);
    assert!(height > 600.0, "{height}");

    // Scrolling repaints the same layout.
    renderer.mark_full_repaint();
    renderer.skip_change_detection_once();
    renderer.rerender_with_cached_state().unwrap();
    assert_eq!(renderer.canvas_size_css().1, height);
    assert_eq!(drawn(&pages), first * 2);

    // Typing into the first line lays out only that line.
    let mut edited = document.clone();
    let mut typed = texts.clone();
    typed[0] = "paragraph 0, edited";
    edited.body = doc_with_paragraph_texts(&typed).body;
    renderer.render(&edited, &options).unwrap();
    assert_eq!(renderer.canvas_size_css().1, height);
}
