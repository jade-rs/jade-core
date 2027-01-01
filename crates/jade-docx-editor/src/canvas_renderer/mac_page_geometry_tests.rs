//! Where Word for Mac 16.118 starts text on facing pages, inside a bordered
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
#[test]
fn mac_cell_text_starts_past_half_its_border() {
    let cell = |border: u32, margin: u32| {
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/><w:tblLayout w:type="fixed"/><w:tblBorders><w:left w:val="single" w:sz="{border}"/><w:right w:val="single" w:sz="{border}"/><w:insideV w:val="single" w:sz="{border}"/></w:tblBorders><w:tblCellMar><w:left w:w="{margin}" w:type="dxa"/><w:right w:w="{margin}" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#
        );
        let starts = text_starts(WordLayoutPlatform::Mac, &body, |_| {});
        start(&starts, "B")
    };
    let past_margin = |border, margin| cell(border, margin) - cell(4, 0);
    // Against the quarter point inset of a half-point rule.
    let inset = |pt: f64| (pt - 0.25) * 96.0 / 72.0;
    assert!((past_margin(48, 20) - inset(3.0)).abs() < 1e-3);
    assert!((past_margin(48, 100) - inset(5.0)).abs() < 1e-3);
}

/// A nested table fills the text extent of its cell: Word for Mac 16.118 adds
/// nothing for the parent's border, in modes 12, 14 and 15.
#[test]
fn mac_nested_table_starts_where_its_cells_text_does() {
    for (mode, border, margin) in [(14, 48, 0), (15, 48, 0), (15, 48, 100), (15, 96, 100)] {
        let nested = r#"<w:tbl><w:tblPr><w:tblW w:w="1000" w:type="dxa"/><w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="1000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/><w:tblLayout w:type="fixed"/><w:tblBorders><w:left w:val="single" w:sz="{border}"/><w:right w:val="single" w:sz="{border}"/></w:tblBorders><w:tblCellMar><w:left w:w="{margin}" w:type="dxa"/><w:right w:w="{margin}" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p>{nested}<w:p/></w:tc></w:tr></w:tbl><w:p/>"#
        );
        let starts = text_starts(WordLayoutPlatform::Mac, &body, |document| {
            document.east_asian_line_breaking.compatibility_mode = Some(mode);
        });
        let (text, nested) = (start(&starts, "A"), start(&starts, "B"));
        assert!(
            (text - nested).abs() < 1e-3,
            "{mode} {border} {margin}: {starts:?}"
        );
    }
}

/// `w:numId w:val="0"` on a paragraph takes away the left and first-line
/// indent of its style, and not the paragraph's own.
#[test]
fn numbering_taken_off_drops_the_indent_of_the_style_on_both_platforms() {
    let styles = StylesPart::from_xml(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:styleId="Indented"><w:pPr><w:ind w:left="1620" w:hanging="1260" w:right="200"/></w:pPr></w:style></w:styles>"#,
    )
    .expect("styles");
    let data = super::section_tests::build_docx_with_body("<w:p><w:r><w:t>Body</w:t></w:r></w:p>");
    let document = futures::executor::block_on(crate::word_document::WordDocument::load(
        &data,
        &Options::default(),
    ))
    .expect("load");
    let indent = |platform, own: Option<Indent>| {
        let mut paragraph = document.paragraph(0).cloned().expect("paragraph");
        paragraph.properties = Some(ParagraphProperties {
            style: Some("Indented".into()),
            numbering: Some(crate::document::Numbering {
                id: Some("0".into()),
                level: Some(0),
            }),
            indent: own,
            ..ParagraphProperties::default()
        });
        let previous = word_layout_platform();
        set_word_layout_platform(platform);
        crate::word_document::WordDocument::apply_style_paragraph_defaults_to_paragraph(
            &mut paragraph,
            &styles,
            None,
            false,
        );
        set_word_layout_platform(previous);
        let indent = paragraph.properties.unwrap().indent.unwrap();
        (indent.left, indent.hanging, indent.right)
    };
    assert_eq!(
        indent(WordLayoutPlatform::Mac, None),
        (None, None, Some(10.0))
    );
    let own = Indent {
        left: Some(18.0),
        ..Indent::default()
    };
    assert_eq!(
        indent(WordLayoutPlatform::Mac, Some(own)),
        (Some(18.0), None, Some(10.0))
    );
    assert_eq!(
        indent(WordLayoutPlatform::Windows, None),
        (None, None, Some(10.0))
    );
    assert_eq!(
        indent(
            WordLayoutPlatform::Windows,
            Some(Indent {
                left: Some(18.0),
                ..Indent::default()
            }),
        ),
        (Some(18.0), None, Some(10.0))
    );
}

/// A cell's text takes the document's ligature setting as body text does. Word
/// for Mac 16.114 puts the full stop of 12pt Yu Mincho "す。" 10.2pt on with
/// ligatures, 1.8pt less than the whole cell it keeps without them, in a table
/// as outside one.
#[test]
fn mac_cell_text_takes_the_ligatures_of_the_document() {
    let styles = Rc::new(
        StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:docDefaults><w:rPrDefault><w:rPr><w14:ligatures w14:val="standardContextual"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"/><w:style w:type="paragraph" w:styleId="Off"><w:rPr><w14:ligatures w14:val="none"/></w:rPr></w:style><w:style w:type="character" w:styleId="On"><w:rPr><w14:ligatures w14:val="standardContextual"/></w:rPr></w:style></w:styles>"#,
        )
        .expect("styles"),
    );
    let paragraph = |style: &str, character: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr><w:r><w:rPr><w:rStyle w:val="{character}"/><w:rFonts w:ascii="Yu Mincho" w:hAnsi="Yu Mincho" w:eastAsia="Yu Mincho"/><w:kern w:val="2"/><w:sz w:val="24"/></w:rPr><w:t>す。本</w:t></w:r></w:p>"#
        )
    };
    let cell = |content: &str| {
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc>{content}</w:tc></w:tr></w:tbl><w:p/>"#
        )
    };
    // How much closer than a whole cell the full stop is drawn, in points.
    // Every character is 7.5pt wide here; the pair closes by the font size.
    let closed_by = |platform, body: &str| {
        let _restore = super::windows_layout_rule_tests::Platform;
        set_word_layout_platform(platform);
        let model = futures::executor::block_on(crate::word_document::WordDocument::load(
            &super::windows_layout_rule_tests::package(body, "", "", Some(15)),
            &Options::default(),
        ))
        .expect("load");
        let painter = RecordingPainter::with_width_per_char(10.0);
        let mut renderer = CanvasRenderer::with_host(
            Box::new(RecordingHost {
                painter: painter.clone(),
            }),
            false,
        )
        .expect("recording renderer");
        renderer.set_style_context(Some(Rc::clone(&styles)), None);
        renderer
            .render(
                model.document.as_ref().expect("document"),
                &Options::default(),
            )
            .expect("render");
        let mut drawn: Vec<(char, f64)> = Vec::new();
        for op in painter.ops() {
            match op {
                Op::FillText(text, x, _) => drawn.extend(text.chars().next().map(|ch| (ch, x))),
                Op::FillShapedText(text, clusters, _) => drawn.extend(
                    (clusters.iter()).filter_map(|(at, x)| Some((text[*at..].chars().next()?, *x))),
                ),
                _ => {}
            }
        }
        let x = |mark| {
            (drawn.iter())
                .find(|(ch, _)| *ch == mark)
                .unwrap_or_else(|| panic!("{mark} in {drawn:?}"))
                .1
        };
        7.5 - (x('。') - x('す')) * 0.75
    };
    for (style, character, word) in [("Normal", "", 1.8), ("Off", "", 0.0), ("Off", "On", 1.8)] {
        let text = paragraph(style, character);
        for (place, body) in [("body", text.clone()), ("cell", cell(&text))] {
            let closed = closed_by(WordLayoutPlatform::Mac, &body);
            assert!(
                (closed - word).abs() < 0.01,
                "{place} {style} {character}: closed by {closed}pt, Word by {word}pt"
            );
        }
    }
}
