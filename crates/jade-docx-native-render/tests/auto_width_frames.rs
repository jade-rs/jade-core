//! A text frame without `w:w` sizes itself to its text. Word for Windows
//! 16.0.19127 adds half a twip per single-line frame before rounding to the
//! printer grid. With 12pt Times New Roman and `w:hSpace="180"`, the text
//! beside "alpha theta omicron" starts 104.28pt after the left margin.
//! A frame that holds more than one line (two paragraphs,
//! a line break, text that wraps) takes the whole text column instead: its
//! text starts at the column's left edge even when the frame is aligned
//! right, and the text after it continues below it.

mod common;

use common::open_bytes;
use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
use jade_docx_native_render::NativeDocument;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

const FRAME: &str = r#"w:hSpace="180" w:wrap="around" w:vAnchor="text" w:hAnchor="margin""#;

/// Six one-line body paragraphs on a Letter page, after `lead`.
fn docx(lead: &str) -> Vec<u8> {
    use std::io::Write;
    let body: String = (1..=6)
        .map(|index| format!("<w:p><w:r><w:t>Line {index:03}</w:t></w:r></w:p>"))
        .collect();
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body>{lead}{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="24"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#
    );
    let mut bytes = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
        let options = zip::write::SimpleFileOptions::default();
        for (name, content) in [
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#.to_string(),
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_string(),
            ),
            (
                "word/_rels/document.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#.to_string(),
            ),
            ("word/document.xml", document),
            ("word/styles.xml", styles),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }
    bytes
}

/// A frame paragraph holding `content` (runs), with `frame` as its
/// `w:framePr` attributes.
fn framed(frame: &str, content: &str) -> String {
    format!(r#"<w:p><w:pPr><w:framePr {frame}/></w:pPr>{content}</w:p>"#)
}

fn text(text: &str) -> String {
    format!("<w:r><w:t>{text}</w:t></w:r>")
}

/// Where each of the six body lines starts: its left edge and its top on
/// the page, in CSS px. `first` is the index of the first body paragraph.
fn body_lines(document: &mut NativeDocument, first: usize) -> Vec<(f64, f64)> {
    (first..first + 6)
        .map(|paragraph| {
            let rect = document.position_rect(paragraph, 0).unwrap();
            let (page, top) = document.page_and_offset(rect.document_y);
            assert_eq!(page, 0);
            (rect.x, top)
        })
        .collect()
}

fn lines_after(lead: &str, frame_paragraphs: usize) -> Vec<(f64, f64)> {
    body_lines(&mut open_bytes(&docx(lead)), frame_paragraphs)
}

/// The text after a frame that takes the whole column: it keeps the
/// column's left edge and continues `frame_lines` lines further down.
fn assert_continues_below(lines: &[(f64, f64)], plain: &[(f64, f64)], frame_lines: f64) {
    let pitch = plain[1].1 - plain[0].1;
    for (line, reference) in lines.iter().zip(plain) {
        assert!(
            (line.0 - reference.0).abs() < 0.01,
            "text beside the frame starts at {}",
            line.0
        );
        assert!(
            (line.1 - reference.1 - frame_lines * pitch).abs() < 0.5,
            "a line at {} moved to {}",
            reference.1,
            line.1
        );
    }
}

#[test]
fn a_one_line_frame_includes_half_a_twip_once() {
    let plain = lines_after("", 0);
    let space = 180.0 / 15.0;
    let frame = |words: &str| {
        let lines = lines_after(&framed(FRAME, &text(words)), 1);
        assert!((lines[0].1 - plain[0].1).abs() < 0.01);
        assert!((lines[1].0 - plain[1].0).abs() < 0.01);
        lines[0].0 - plain[0].0 - space
    };
    // Word 16.0.19127.20936, 600 dpi, hSpace from 180 through 191 twips:
    // the following text moves one dot at different points for each
    // string. Two frames have one more half-twip allowance than one
    // combined frame, independent of the font installed on the host.
    let half_twip = 0.5 / 15.0;
    let (one, two, both) = (frame("alpha"), frame("omicron"), frame("alphaomicron"));
    assert!(one > 10.0 && two > one);
    assert!(
        (one + two - both - half_twip).abs() < 0.01,
        "expected {one} + {two} - {both} to be {half_twip}"
    );
    assert!(
        [one, two, both]
            .iter()
            .any(|width| (width - width.round()).abs() > 0.01),
        "no width shows whether it was rounded: {one} {two} {both}"
    );
}

#[test]
fn a_frame_of_several_lines_takes_the_whole_column() {
    let plain = lines_after("", 0);
    let two = format!(
        "{}{}",
        framed(FRAME, &text("alpha theta")),
        framed(FRAME, &text("gamma kappa rho"))
    );
    assert_continues_below(&lines_after(&two, 2), &plain, 2.0);

    let right = format!(r#"{FRAME} w:xAlign="right""#);
    let two_right = format!(
        "{}{}",
        framed(&right, &text("alpha theta")),
        framed(&right, &text("gamma kappa rho"))
    );
    assert_continues_below(&lines_after(&two_right, 2), &plain, 2.0);

    let broken = framed(
        FRAME,
        &format!("{}<w:r><w:br/></w:r>{}", text("alpha theta"), text("gamma")),
    );
    assert_continues_below(&lines_after(&broken, 1), &plain, 2.0);
}

#[test]
fn word_for_mac_layout_keeps_the_widest_line() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let plain = lines_after("", 0);
    let two = format!(
        "{}{}",
        framed(FRAME, &text("alpha theta")),
        framed(FRAME, &text("gamma kappa rho"))
    );
    let lines = lines_after(&two, 2);
    assert!((lines[0].1 - plain[0].1).abs() < 0.5);
    assert!(lines[0].0 > plain[0].0 + 20.0);
    set_word_layout_platform(WordLayoutPlatform::Windows);
}
