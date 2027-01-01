//! What the pages leave out: hidden text in cells and text boxes on screen and
//! in an export, and the marks of comments in an export.

use super::recording_host::RecordingHost;
use super::*;
use jade_docx_layout::line_metrics::{
    set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
};
use jade_docx_reader::document::BodyElement;
use jade_docx_reader::styles::StylesPart;
use jade_painter::recording::{Op, RecordingPainter};

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

fn run(text: &str, properties: &str) -> String {
    format!(r#"<w:r><w:rPr>{properties}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn paragraph(properties: &str, runs: &[String]) -> String {
    format!("<w:p><w:pPr>{properties}</w:pPr>{}</w:p>", runs.concat())
}

fn table(style: &str, layout: &str, rows: &[&[String]]) -> String {
    let rows: String = rows
        .iter()
        .map(|cells| {
            let cells: String = cells
                .iter()
                .map(|cell| {
                    format!(
                        r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{cell}</w:tc>"#
                    )
                })
                .collect();
            format!("<w:tr>{cells}</w:tr>")
        })
        .collect();
    format!(
        r#"<w:tbl><w:tblPr>{style}<w:tblW w:w="8000" w:type="dxa"/><w:tblLayout w:type="{layout}"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>{rows}</w:tbl>"#
    )
}

fn resolve_styles(blocks: &mut [BodyElement], styles: &StylesPart) {
    for block in blocks {
        if let BodyElement::Table(table) = block {
            table.resolved_style = table
                .style_name
                .as_deref()
                .and_then(|name| styles.resolve_table_style(name));
            for cell in table.rows.iter_mut().flat_map(|row| &mut row.cells) {
                resolve_styles(&mut cell.blocks, styles);
            }
        }
    }
}

/// Without formatting marks, which show hidden text.
fn options() -> Options {
    Options {
        show_formatting_marks: false,
        ..Options::default()
    }
}

/// What is drawn on screen and in an export.
fn rendered(styles: &str, body: &str, options: &Options) -> [Vec<Op>; 2] {
    let styles = StylesPart::from_xml(&format!("<w:styles {W}>{styles}</w:styles>")).unwrap();
    let mut document = jade_docx_reader::DocumentParser::new()
        .parse_document_xml(&format!(
            r#"<w:document {W}><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:left="1440" w:top="1440" w:right="1440" w:bottom="1440"/></w:sectPr></w:body></w:document>"#
        ))
        .unwrap();
    resolve_styles(&mut document.body.as_mut().unwrap().elements, &styles);
    let painter = RecordingPainter::with_width_per_char(7.0);
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: painter.clone(),
        }),
        false,
    )
    .unwrap();
    renderer.set_style_context(Some(Rc::new(styles)), None);
    [false, true].map(|exporting| {
        renderer.set_page_export_mode(exporting);
        renderer.set_formatting_mark_kinds_flag(crate::FormattingMarkKinds::default());
        let before = painter.ops().len();
        renderer.render(&document, options).unwrap();
        painter.ops()[before..].to_vec()
    })
}

fn drawn(styles: &str, body: &str) -> [String; 2] {
    rendered(styles, body, &options()).map(|ops| {
        ops.into_iter()
            .filter_map(|op| match op {
                Op::FillText(text, _, _) | Op::FillShapedText(text, _, _) => Some(text),
                _ => None,
            })
            .collect()
    })
}

const HIDDEN: &str = "<w:vanish/>";

fn style(kind: &str, id: &str, content: &str) -> String {
    format!(r#"<w:style w:type="{kind}" w:styleId="{id}">{content}</w:style>"#)
}

fn text_box(content: &str) -> String {
    format!(
        r#"<w:p><w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="1800000" cy="540000"/><wp:wrapTopAndBottom/><wp:docPr id="1" name="box"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1800000" cy="540000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{content}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#
    )
}

#[test]
fn hidden_text_in_text_boxes_is_not_drawn() {
    let styles = style("paragraph", "HidP", "<w:rPr><w:vanish/></w:rPr>");
    let content = paragraph("", &[run("ab", ""), run("Xrun", HIDDEN)])
        + &paragraph(
            r#"<w:pStyle w:val="HidP"/>"#,
            &[run("Xpar", ""), run("cd", r#"<w:vanish w:val="0"/>"#)],
        );
    let in_body = text_box(&content);
    let in_cell = table(
        "",
        "fixed",
        &[&[in_body.clone() + "<w:p/>", "<w:p/>".to_owned()]],
    );
    for body in [in_body, in_cell] {
        let [screen, paper] = drawn(&styles, &body);
        assert_eq!((screen, paper), ("abcd".into(), "abcd".into()));
    }
}

#[test]
fn hidden_text_in_cells_is_not_drawn() {
    let previous = word_layout_platform();
    let styles = [
        style("character", "HidC", "<w:rPr><w:vanish/></w:rPr>"),
        style("paragraph", "HidP", "<w:rPr><w:vanish/></w:rPr>"),
        style("paragraph", "HidChild", r#"<w:basedOn w:val="HidP"/>"#),
        style("table", "HidT", "<w:rPr><w:vanish/></w:rPr>"),
        style(
            "table",
            "HidRow",
            r#"<w:tblStylePr w:type="firstRow"><w:rPr><w:vanish/></w:rPr></w:tblStylePr>"#,
        ),
    ]
    .concat();
    let plain = |text: &str| paragraph("", &[run(text, "")]);
    let of =
        |style: &str, runs: &[String]| paragraph(&format!(r#"<w:pStyle w:val="{style}"/>"#), runs);
    let character = r#"<w:rStyle w:val="HidC"/>"#;
    let shown = r#"<w:vanish w:val="0"/>"#;
    let nested = table(
        "",
        "autofit",
        &[&[
            paragraph("", &[run("n1", ""), run("Xnested", HIDDEN)]),
            plain("n2"),
        ]],
    );
    let cases = [
        // (name, cells, what is shown)
        (
            "run",
            table(
                "",
                "fixed",
                &[&[
                    paragraph("", &[run("ab", ""), run("Xrun", HIDDEN), run("cd", "")]),
                    plain("ef"),
                ]],
            ),
            "abcdef",
        ),
        (
            "whole paragraph",
            table(
                "",
                "autofit",
                &[&[
                    plain("ab")
                        + &paragraph(&format!("<w:rPr>{HIDDEN}</w:rPr>"), &[run("Xall", HIDDEN)]),
                    plain("cd"),
                ]],
            ),
            "abcd",
        ),
        (
            "off, on",
            table(
                "",
                "autofit",
                &[&[
                    paragraph(
                        "",
                        &[run("ab", shown), run("Xon", r#"<w:vanish w:val="1"/>"#)],
                    ),
                    paragraph("", &[run("Xspec", "<w:specVanish/>"), run("cd", "")]),
                ]],
            ),
            "abcd",
        ),
        (
            "character style",
            table(
                "",
                "autofit",
                &[&[
                    paragraph("", &[run("ab", ""), run("Xchar", character)]),
                    paragraph("", &[run("cd", &format!("{character}{shown}"))]),
                ]],
            ),
            "abcd",
        ),
        (
            "paragraph style",
            table(
                "",
                "autofit",
                &[&[
                    of("HidP", &[run("Xpar", ""), run("ab", shown)]),
                    // The two styles toggle each other.
                    of("HidChild", &[run("Xbased", ""), run("cd", character)]),
                ]],
            ),
            "abcd",
        ),
        (
            "table style",
            table(
                r#"<w:tblStyle w:val="HidT"/>"#,
                "autofit",
                &[&[
                    paragraph("", &[run("Xtable", ""), run("ab", shown)]),
                    of("HidP", &[run("cd", "")]),
                ]],
            ),
            "abcd",
        ),
        (
            "first row",
            table(
                r#"<w:tblStyle w:val="HidRow"/>"#,
                "autofit",
                &[
                    &[plain("Xfirst"), plain("Xrow")],
                    &[plain("ab"), plain("cd")],
                ],
            ),
            "abcd",
        ),
        (
            "nested",
            table(
                "",
                "autofit",
                &[&[plain("ab") + &nested + "<w:p/>", plain("cd")]],
            ),
            "abn1n2cd",
        ),
    ];
    for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
        set_word_layout_platform(platform);
        for (name, body, expected) in &cases {
            let [screen, paper] = drawn(&styles, body);
            assert_eq!(&screen, expected, "{name} on {platform:?}");
            assert_eq!(&paper, expected, "{name} in an export on {platform:?}");
        }
        let defaults = format!(
            "<w:docDefaults><w:rPrDefault><w:rPr>{HIDDEN}</w:rPr></w:rPrDefault></w:docDefaults>"
        );
        let body = table(
            "",
            "autofit",
            &[&[plain("Xdefault"), paragraph("", &[run("ab", shown)])]],
        );
        assert_eq!(drawn(&defaults, &body), ["ab"; 2], "document defaults");
    }
    set_word_layout_platform(previous);
}

#[test]
fn an_export_leaves_out_the_marks_of_a_comment() {
    let body = format!(
        r#"<w:p><w:commentRangeStart w:id="1"/>{}<w:commentRangeEnd w:id="1"/></w:p>"#,
        run("noted", "")
    );
    let options = Options {
        render_comments: true,
        ..options()
    };
    let marks = rendered("", &body, &options).map(|ops| {
        ops.iter()
            .filter(|op| matches!(op, Op::SetStrokeStyle(style) if style == COMMENT_HIGHLIGHT_EDGE_STYLE))
            .count()
    });
    assert!(marks[0] > 0);
    assert_eq!(marks[1], 0);
}
