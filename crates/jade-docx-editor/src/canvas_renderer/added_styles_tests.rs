//! The first table of a document adds its style without laying the text out
//! again.
use super::recording_host::RecordingHost;
use super::*;
use crate::word_document::WordDocument;
use jade_painter::recording::RecordingPainter;

fn hello() -> WordDocument {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../public/fixtures/hello.docx"
    );
    futures::executor::block_on(WordDocument::load(
        &std::fs::read(path).unwrap(),
        &Options::default(),
    ))
    .unwrap()
}

#[test]
fn a_style_nothing_used_keeps_what_is_laid_out() {
    let mut document = hello();
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: RecordingPainter::new(),
        }),
        false,
    )
    .unwrap();
    renderer.sync_word_document(&document);
    renderer
        .render_with_numbering(
            document.document.as_ref().unwrap(),
            &Options::default(),
            document.numbering_part.as_ref(),
            None,
            None,
            None,
        )
        .unwrap();
    let painted = |renderer: &CanvasRenderer<RecordingPainter>| {
        let cache = renderer.paragraph_render_cache.borrow();
        cache.entries.iter().flatten().count()
    };
    let before = painted(&renderer);
    assert!(before > 0);

    document.ensure_builtin_table_style("Table Grid").unwrap();
    assert!(renderer.take_unused_styles(&document));
    assert_eq!(painted(&renderer), before);
    let styles = renderer.styles_part.as_ref().unwrap();
    assert!(styles.resolve_table_style_id("Table Grid").is_some());

    // A style changed in place restyles text, so it is not taken this way.
    document.styles_part = Some(StylesPart::word_default());
    assert!(!renderer.take_unused_styles(&document));
}
