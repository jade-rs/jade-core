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
use jade_docx_native_render::{CaretAffinity, NativeDocument};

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

/// `probe-dropcap-auto-spacing`: without the exact line height the 58.5pt
/// letter's line is 1.15 x 58.5 = 67.3pt tall, and Word wraps the five 13.8pt
/// lines that start above its bottom.
#[test]
fn a_dropped_cap_on_an_automatic_line_wraps_the_lines_beside_its_line() {
    let plain = plain_lines();
    let lead =
        drop_cap("D", DROPPED, 827).replace(r#"<w:spacing w:line="827" w:lineRule="exact"/>"#, "");
    assert!(!lead.contains("w:spacing"));
    let (count, indent) = indented(&lines_after(&lead), &plain);
    assert_eq!(count, 5);
    assert!(indent > 40.0, "the lines beside the cap start after it");
}

/// `probe-dropcap-whole-paragraph`: a drop cap frame around running text is
/// as wide as the column, so the paragraph sits where an ordinary one would
/// and no letter is enlarged.
#[test]
fn a_drop_cap_frame_of_running_text_is_an_ordinary_paragraph() {
    let text = "alpha theta omicron chi epsilon mu tau beta iota pi psi zeta nu upsilon gamma \
                kappa rho omega eta xi phi delta lambda sigma alpha theta omicron chi epsilon";
    let paragraph = |properties: &str| {
        format!("<w:p><w:pPr>{properties}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
    };
    let framed = paragraph(&format!(
        r#"<w:framePr {DROPPED} w:lines="3" w:wrap="around" w:vAnchor="text"/>"#
    ));
    let lines = lines_after(&framed);
    let reference = lines_after(&paragraph(""));
    assert!(
        reference[0].1 > plain_lines()[0].1 + 20.0,
        "two lines of text"
    );
    // The text after the frame starts below its wrap region, which ends a
    // fraction of a twip under the frame.
    for (line, reference) in lines.iter().zip(&reference) {
        assert!(
            (line.0 - reference.0).abs() < 0.01,
            "{lines:?} {reference:?}"
        );
        assert!(
            (line.1 - reference.1).abs() < 0.07,
            "{lines:?} {reference:?}"
        );
    }
    let start = |lead: &str| {
        let mut document = open_bytes(&docx(lead));
        let first = document.position_rect(0, 0).unwrap();
        let second = document.position_rect(0, 1).unwrap();
        (first.x, first.document_y, second.x - first.x)
    };
    let (framed, plain) = (start(&framed), start(&paragraph("")));
    assert!((framed.0 - plain.0).abs() < 0.01, "{framed:?} {plain:?}");
    assert!((framed.1 - plain.1).abs() < 0.01, "{framed:?} {plain:?}");
    assert!((framed.2 - plain.2).abs() < 0.01, "{framed:?} {plain:?}");
}

#[test]
fn word_for_mac_layout_keeps_its_in_flow_drop_cap() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let plain = plain_lines();
    let lines = lines_after(&drop_cap("A", DROPPED, 827));
    assert!(lines[0].1 > plain[0].1 + 20.0);
    set_word_layout_platform(WordLayoutPlatform::Windows);
}

/// The command's own drop caps, reopened from the saved file: the letter's
/// frame ends inside the last of its lines, whatever the text's size.
#[test]
fn a_cap_the_editor_sets_wraps_exactly_its_lines() {
    use futures::executor::block_on;
    use jade_docx_editor::headless_api::apply_headless_commands_to_document;
    use jade_docx_editor::word_document::WordDocument;
    use jade_docx_editor::Options;

    let plain = plain_lines();
    let words = "alpha aorta amber actor adapt arena ankle abbey ";
    for size in [21, 24, 28] {
        let lead = format!(
            r#"<w:p><w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>A{}</w:t></w:r></w:p>"#,
            words.repeat(20)
        );
        for lines in 1..=6 {
            let mut word = block_on(WordDocument::load(&docx(&lead), &Options::default())).unwrap();
            let request = serde_json::from_value(serde_json::json!({"commands": [
                {"type": "set_drop_cap", "start_paragraph": 0, "end_paragraph": 0,
                 "kind": "drop", "lines": lines}
            ]}))
            .unwrap();
            apply_headless_commands_to_document(&mut word, &request).unwrap();
            let mut document = open_bytes(&word.export_docx().unwrap());
            let length = document.paragraph_text(1).unwrap().len();
            let first = document.position_rect(1, 0).unwrap();
            // Ask for the actual start of the next line at a soft wrap.
            // Subtracting the first letter's advance would assume the
            // same printer-dot rounding beside the cap and at the margin.
            let mut starts = vec![(first.x, first.document_y)];
            for offset in 1..length {
                let rect = document
                    .place_caret_with_affinity(1, offset, CaretAffinity::Downstream)
                    .unwrap();
                if rect.document_y > starts[starts.len() - 1].1 + 1.0 {
                    starts.push((rect.x, rect.document_y));
                }
            }
            assert!(starts.len() > lines + 1, "{} lines of text", starts.len());
            let beside = starts
                .iter()
                .take_while(|start| start.0 > plain[0].0 + 5.0)
                .count();
            assert_eq!(
                beside, lines,
                "{size} half-points, {lines} lines: {starts:?}"
            );
            for start in &starts[beside..] {
                assert!((start.0 - plain[0].0).abs() < 0.01, "{starts:?}");
            }
            let letter = document.position_rect(0, 0).unwrap();
            assert!((letter.x - plain[0].0).abs() < 0.01);
            let after = document.position_rect(0, 1).unwrap();
            assert!(
                (starts[0].0 - after.x).abs() < 0.5,
                "text starts after the letter"
            );
        }
    }
}
