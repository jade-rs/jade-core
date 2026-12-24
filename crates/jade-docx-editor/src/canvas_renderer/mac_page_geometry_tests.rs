//! Where Word for Mac 16.114 starts text on facing pages, inside a bordered
//! cell and in a paragraph whose numbering is taken off.

use super::recording_host::RecordingHost;
use super::*;
use jade_docx_layout::line_metrics::{
    set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
};
use jade_painter::recording::{Op, RecordingPainter};

/// The x of each text painted for `body_xml`, whose characters are 10px wide.
fn text_starts(
    platform: WordLayoutPlatform,
    body_xml: &str,
    set_up: impl Fn(&mut Document),
) -> Vec<(String, f64)> {
    let data = super::section_tests::build_docx_with_body(body_xml);
    let previous = word_layout_platform();
    set_word_layout_platform(platform);
    let word_doc = futures::executor::block_on(crate::word_document::WordDocument::load(
        &data,
        &Options::default(),
    ))
    .expect("load");
    let mut document = word_doc
        .document
        .as_ref()
        .expect("document")
        .as_ref()
        .clone();
    set_up(&mut document);
    let painter = RecordingPainter::new();
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: painter.clone(),
        }),
        false,
    )
    .expect("recording renderer");
    let result = renderer.render(&document, &Options::default());
    set_word_layout_platform(previous);
    result.expect("render");
    painter
        .ops()
        .into_iter()
        .filter_map(|op| match op {
            Op::FillText(text, x, _) => Some((text, x)),
            _ => None,
        })
        .collect()
}

fn start(starts: &[(String, f64)], letter: &str) -> f64 {
    starts
        .iter()
        .find(|(text, _)| text.starts_with(letter))
        .unwrap_or_else(|| panic!("{letter} in {starts:?}"))
        .1
}

/// Two landscape pages to a sheet lie side by side: odd pages are the left
/// ones and take `w:right` as their left margin.
#[test]
fn mac_two_landscape_pages_on_a_sheet_face_each_other() {
    for (orientation, first, second) in [("landscape", 40.0, 20.0), ("portrait", 20.0, 20.0)] {
        let body = format!(
            r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:br w:type="page"/><w:t>B</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="8000" w:h="6000" w:orient="{orientation}"/><w:pgMar w:left="300" w:right="600" w:top="600" w:bottom="600" w:header="300" w:footer="300" w:gutter="0"/></w:sectPr>"#
        );
        let starts = text_starts(WordLayoutPlatform::Mac, &body, |document| {
            document.print_two_on_one = true;
        });
        assert!((start(&starts, "A") - first).abs() < 1e-3, "{starts:?}");
        assert!((start(&starts, "B") - second).abs() < 1e-3, "{starts:?}");
    }
}

/// The text of a cell clears the half of its border that lies inside: a 6pt
/// rule moves it past a 1pt margin, not past a 5pt one.
