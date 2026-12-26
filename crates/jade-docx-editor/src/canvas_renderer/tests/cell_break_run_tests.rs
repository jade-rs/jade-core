//! A page or column break in a table cell stays in the editable text, but it
//! has no glyph. Word for Windows keeps the text around it on one line and
//! prints nothing for the break.

use jade_docx_layout::line_metrics::{
    set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
};
use jade_painter::recording::{Op, RecordingPainter};

use super::*;

/// What a one-cell table holding `runs` paints.
fn painted_cell(direction: &str, runs: &str) -> Vec<Op> {
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tblPr><w:tblW w:w="4140" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="4140"/></w:tblGrid><w:tr><w:trPr><w:trHeight w:val="4000" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="4140" w:type="dxa"/>{direction}</w:tcPr><w:p>{runs}</w:p></w:tc></w:tr></w:tbl><w:p/></w:body></w:document>"#
    );
    let document = jade_docx_reader::DocumentParser::new()
        .parse_document_xml(&xml)
        .unwrap();
    let painter = RecordingPainter::with_width_per_char(7.0);
    let mut renderer = CanvasRenderer::with_host(
        Box::new(recording_host::RecordingHost {
            painter: painter.clone(),
        }),
        false,
    )
    .unwrap();
    renderer
        .render(&document, &crate::Options::default())
        .unwrap();
    painter.ops()
}

/// Each drawn text with its origin, without the paragraph marks.
fn text_draws(ops: &[Op]) -> Vec<(&str, f64, f64)> {
    ops.iter()
        .filter_map(|op| match op {
            Op::FillText(text, x, y) => Some((text.as_str(), *x, *y)),
            Op::FillShapedText(text, clusters, y) => Some((text.as_str(), clusters.first()?.1, *y)),
            _ => None,
        })
        .filter(|(text, ..)| *text != "↵")
        .collect()
}

#[test]
fn a_break_in_its_own_run_of_a_cell_is_not_painted() {
    let previous = word_layout_platform();
    set_word_layout_platform(WordLayoutPlatform::Windows);
    let mut painted = Vec::new();
    for direction in [
        "",
        r#"<w:textDirection w:val="tbRl"/>"#,
        r#"<w:textDirection w:val="btLr"/>"#,
        r#"<w:textDirection w:val="tbLrV"/>"#,
        r#"<w:textDirection w:val="lrTbV"/>"#,
    ] {
        for kind in ["page", "column"] {
            for (before, after) in [("PRE", "TARGET"), ("PRE", ""), ("", "TARGET"), ("", "")] {
                let run = |text: &str| match text {
                    "" => String::new(),
                    text => format!("<w:r><w:t>{text}</w:t></w:r>"),
                };
                let ops = painted_cell(
                    direction,
                    &format!(
                        r#"{}<w:r><w:br w:type="{kind}"/></w:r>{}"#,
                        run(before),
                        run(after)
                    ),
                );
                let text: String = text_draws(&ops).iter().map(|(text, ..)| *text).collect();
                if text != format!("{before}{after}") {
                    painted.push(format!("{direction} {kind} {before}|{after}: {text:?}"));
                }
            }
        }
    }
    set_word_layout_platform(previous);
    assert!(painted.is_empty(), "{painted:#?}");
}

#[test]
fn a_break_run_leaves_no_ink_of_its_own_formatting() {
    let previous = word_layout_platform();
    set_word_layout_platform(WordLayoutPlatform::Windows);
    let cell = |properties: &str| {
        painted_cell(
            "",
            &format!(
                r#"<w:r><w:t>PRE</w:t></w:r><w:r>{properties}<w:br w:type="page"/></w:r><w:r><w:t>TARGET</w:t></w:r>"#
            ),
        )
    };
    let fills = |ops: &[Op]| {
        ops.iter()
            .filter(|op| matches!(op, Op::FillRect(..) | Op::Stroke))
            .count()
    };
    let plain = cell("");
    let formatted =
        cell(r#"<w:rPr><w:strike/><w:highlight w:val="yellow"/><w:u w:val="single"/></w:rPr>"#);
    set_word_layout_platform(previous);
    assert_eq!(text_draws(&formatted), text_draws(&plain));
    assert_eq!(fills(&formatted), fills(&plain));
}
