//! Word for Windows 16.0.19127 widens every word space of a justified line
//! that it breaks after a hyphen, a dash or a soft hyphen: the line ends
//! with no space, so its last space lies between words like the others.
//! A line ending with a space leaves that one space at its natural width.

mod common;

use common::open_bytes;
use jade_docx_native_render::NativeDocument;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn docx(paragraph: &str) -> Vec<u8> {
    use std::io::Write;
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body>{paragraph}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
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

/// The advance of each space on the paragraph's first line, and the text of
/// that line.
fn first_line_spaces(document: &mut NativeDocument, text: &str) -> (Vec<f64>, String) {
    let place = |document: &mut NativeDocument, offset: usize| {
        let rect = document.position_rect(0, offset).unwrap();
        (rect.x, rect.document_y)
    };
    let top = place(document, 0).1;
    let mut spaces = Vec::new();
    let mut end = text.len();
    for (offset, character) in text.char_indices() {
        let (x, y) = place(document, offset);
        if (y - top).abs() > 0.01 {
            break;
        }
        // A caret at the start of the next line is shown after this one's
        // last character.
        end = offset;
        if character == ' ' {
            let (after, after_y) = place(document, offset + 1);
            if (after_y - top).abs() < 0.01 {
                spaces.push(after - x);
            }
        }
    }
    (spaces, text[..end].to_owned())
}

fn spaces_of(alignment: &str, text: &str) -> (Vec<f64>, String) {
    let paragraph = format!(
        r#"<w:p><w:pPr><w:jc w:val="{alignment}"/></w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#
    );
    first_line_spaces(&mut open_bytes(&docx(&paragraph)), text)
}

fn chain(separator: &str) -> String {
    (0..12)
        .map(|index| format!("extra{separator}ordinary{index} syl{separator}la{separator}ble"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn a_justified_line_broken_after_a_hyphen_widens_its_last_space() {
    for separator in ["-", "\u{2013}"] {
        let text = chain(separator);
        let (natural, left_line) = spaces_of("left", &text);
        let (spaces, line) = spaces_of("both", &text);
        assert_eq!(line, left_line);
        assert!(
            line.ends_with(separator),
            "the first line {line:?} ends after {separator:?}"
        );
        assert!(spaces.len() > 3);
        assert_eq!(spaces.len(), natural.len());
        // Every space must expand, including the last one. At 600 dpi
        // Word can split an equal expansion between adjacent dot counts.
        // For example, with a 11680-twip page the hyphen case prints
        // 72, 72, 72, 73, 72, 73 dots in Times New Roman on Windows.
        const DOT: f64 = 96.0 / 600.0;
        let total_dots = (spaces.iter().sum::<f64>() / DOT).round();
        let mean = total_dots / spaces.len() as f64;
        for (&space, &original) in spaces.iter().zip(&natural) {
            assert!(
                space > original + 0.05,
                "after {separator:?}: {spaces:?} vs {natural:?}"
            );
            assert!(
                (space - mean.floor() * DOT).abs() < 0.01
                    || (space - mean.ceil() * DOT).abs() < 0.01,
                "{spaces:?}"
            );
        }
    }
}

#[test]
fn a_justified_line_ending_with_a_space_keeps_that_space() {
    let text = (0..40)
        .map(|index| format!("word{index}"))
        .collect::<Vec<_>>()
        .join(" ");
    let (natural, _) = spaces_of("left", &text);
    let (spaces, line) = spaces_of("both", &text);
    assert!(line.ends_with(' '), "{line:?}");
    let widened = spaces[0];
    assert!(widened > natural[0] + 0.05);
    for space in &spaces[..spaces.len() - 1] {
        assert!((space - widened).abs() < 0.01, "{spaces:?}");
    }
}
