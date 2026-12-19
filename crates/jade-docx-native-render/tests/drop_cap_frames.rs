//! A drop cap written by Word is a paragraph of its own: the enlarged letter
//! on a line of exact height, in a `w:framePr w:dropCap` frame as wide as the
//! letter, with the paragraphs after it wrapping around. Word for Windows
//! 16.0.19127 starts the body text at the frame's own top, indents the lines
//! beside a dropped cap by the letter's advance plus `w:hSpace`, and puts a
//! cap in the margin left of the text, which keeps its whole column
//! (`frame-drop-cap-*` of the frame feature probes).

mod common;

use common::open_bytes;
use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
use jade_docx_native_render::NativeDocument;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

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

/// The paragraph Word writes for a drop cap of `letters`: `frame` is the
/// rest of its `w:framePr`, `line` its exact line height in twentieths of a
/// point (Word writes one less than the lines beside it are tall together).
fn drop_cap(letters: &str, frame: &str, line: u32) -> String {
    format!(
        r#"<w:p><w:pPr><w:keepNext/><w:framePr {frame} w:lines="3" w:wrap="around" w:vAnchor="text"/><w:spacing w:line="{line}" w:lineRule="exact"/><w:textAlignment w:val="baseline"/></w:pPr><w:r><w:rPr><w:position w:val="-10"/><w:sz w:val="117"/></w:rPr><w:t>{letters}</w:t></w:r></w:p>"#
    )
}

const DROPPED: &str = r#"w:dropCap="drop" w:hAnchor="text""#;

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

fn plain_lines() -> Vec<(f64, f64)> {
    body_lines(&mut open_bytes(&docx("")), 0)
}

fn lines_after(lead: &str) -> Vec<(f64, f64)> {
    body_lines(&mut open_bytes(&docx(lead)), 1)
}

/// How many leading body lines are indented, and by how much. Every line
/// keeps the top it has without the drop cap, and the rest their left edge.
fn indented(lines: &[(f64, f64)], plain: &[(f64, f64)]) -> (usize, f64) {
    for (line, reference) in lines.iter().zip(plain) {
        assert!(
            (line.1 - reference.1).abs() < 0.01,
            "the drop cap moved a line from {} to {}",
            reference.1,
            line.1
        );
    }
    let indent = lines[0].0 - plain[0].0;
    let count = lines
        .iter()
        .zip(plain)
        .take_while(|(line, reference)| ((line.0 - reference.0) - indent).abs() < 0.01)
        .count();
    for (line, reference) in lines.iter().zip(plain).skip(count) {
        assert!((line.0 - reference.0).abs() < 0.01);
    }
    (count, indent)
}

#[test]
fn text_wraps_beside_a_dropped_cap_from_the_caps_own_top() {
    let plain = plain_lines();
    // 827 twips: one short of three 276-twip lines.
    let (count, narrow) = indented(&lines_after(&drop_cap("I", DROPPED, 827)), &plain);
    assert_eq!(count, 3);
    assert!(narrow > 5.0, "the lines beside the cap start after it");
    // The frame is as wide as its letters.
    let (count, wide) = indented(&lines_after(&drop_cap("W", DROPPED, 827)), &plain);
    assert_eq!(count, 3);
    assert!(wide > narrow + 10.0);
    let (_, two) = indented(&lines_after(&drop_cap("IW", DROPPED, 827)), &plain);
    assert!((two - narrow - wide).abs() < 0.5);
}

#[test]
fn a_line_starting_at_the_caps_bottom_edge_still_wraps() {
    let plain = plain_lines();
    let pitch = ((plain[1].1 - plain[0].1) * 15.0).round() as u32;
    for (line, expected) in [
        (2 * pitch, 3),
        (3 * pitch - 1, 3),
        (3 * pitch, 4),
        (4 * pitch, 5),
    ] {
        let (count, _) = indented(&lines_after(&drop_cap("A", DROPPED, line)), &plain);
        assert_eq!(count, expected, "a cap {line} twips tall");
    }
}

#[test]
fn h_space_widens_the_gap_beside_a_dropped_cap() {
    let plain = plain_lines();
    let (_, close) = indented(&lines_after(&drop_cap("A", DROPPED, 827)), &plain);
    let spaced = format!(r#"{DROPPED} w:hSpace="284""#);
    let (count, far) = indented(&lines_after(&drop_cap("A", &spaced, 827)), &plain);
    assert_eq!(count, 3);
    assert!((far - close - 284.0 / 15.0).abs() < 0.01, "{close} {far}");
}

#[test]
fn a_cap_in_the_margin_leaves_the_text_its_column() {
    let plain = plain_lines();
    let margin = r#"w:dropCap="margin" w:hAnchor="page""#;
    let lines = lines_after(&drop_cap("B", margin, 827));
    for (line, reference) in lines.iter().zip(&plain) {
        assert!((line.0 - reference.0).abs() < 0.01);
        assert!((line.1 - reference.1).abs() < 0.01);
    }
}

#[test]
fn word_for_mac_layout_keeps_its_in_flow_drop_cap() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let plain = plain_lines();
    let lines = lines_after(&drop_cap("A", DROPPED, 827));
    assert!(lines[0].1 > plain[0].1 + 20.0);
    set_word_layout_platform(WordLayoutPlatform::Windows);
}
