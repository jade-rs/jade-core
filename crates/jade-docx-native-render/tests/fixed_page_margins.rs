//! A negative top or bottom page margin (`w:pgMar/@w:top`, `@w:bottom`,
//! ECMA-376 Part 1 §17.6.11) is that distance, fixed: the body keeps the
//! margin and a header or footer taller than it overlaps the body text.
//! A positive margin grows instead, moving the body past the story.
//! Word for Windows 16.0.19127 lays `header-fixed-top` and
//! `footer-fixed-bottom` of the page-setup feature probes out this way.

mod common;

use common::open_bytes;
use jade_docx_native_render::NativeDocument;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn lines(label: &str, count: usize) -> String {
    (1..=count)
        .map(|index| format!("<w:p><w:r><w:t>{label} {index:03}</w:t></w:r></w:p>"))
        .collect()
}

/// A Letter page of 70 one-line paragraphs with a header and a footer of
/// `header_lines` and `footer_lines` lines; margins in twentieths of a point.
fn docx(top: i32, bottom: i32, header_lines: usize, footer_lines: usize) -> Vec<u8> {
    use std::io::Write;
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>{}<w:sectPr><w:headerReference w:type="default" r:id="rId2"/><w:footerReference w:type="default" r:id="rId3"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="{top}" w:right="1440" w:bottom="{bottom}" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#,
        lines("Line", 70)
    );
    let header = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:hdr xmlns:w="{W}">{}</w:hdr>"#,
        lines("Header", header_lines)
    );
    let footer = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:ftr xmlns:w="{W}">{}</w:ftr>"#,
        lines("Footer", footer_lines)
    );
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style></w:styles>"#
    );
    let mut bytes = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
        let options = zip::write::SimpleFileOptions::default();
        for (name, content) in [
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/></Types>"#.to_string(),
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_string(),
            ),
            (
                "word/_rels/document.xml.rels",
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#.to_string(),
            ),
            ("word/document.xml", document),
            ("word/header1.xml", header),
            ("word/footer1.xml", footer),
            ("word/styles.xml", styles),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }
    bytes
}

/// The page and the offset from that page's top of body paragraph `paragraph`.
fn place(document: &mut NativeDocument, paragraph: usize) -> (usize, f64) {
    let rect = document.position_rect(paragraph, 0).unwrap();
    document.page_and_offset(rect.document_y)
}

/// How many body paragraphs the first page holds.
fn first_page_paragraphs(document: &mut NativeDocument) -> usize {
    (0..70)
        .find(|paragraph| place(document, *paragraph).0 > 0)
        .unwrap_or(70)
}

#[test]
fn a_negative_top_margin_keeps_the_body_under_a_tall_header() {
    let mut short = open_bytes(&docx(1440, 1440, 1, 1));
    let mut grown = open_bytes(&docx(1440, 1440, 8, 1));
    let mut fixed = open_bytes(&docx(-1440, 1440, 8, 1));
    let margin = place(&mut short, 0);
    assert_eq!(margin.0, 0);
    // The eight-line header ends below the one-inch margin.
    assert!(
        place(&mut grown, 0).1 > margin.1 + 20.0,
        "a positive top margin grows for the header"
    );
    let first = place(&mut fixed, 0);
    assert_eq!(first.0, 0);
    assert!(
        (first.1 - margin.1).abs() < 0.01,
        "the fixed margin starts the body at {} not {}",
        margin.1,
        first.1
    );
    assert_eq!(
        first_page_paragraphs(&mut fixed),
        first_page_paragraphs(&mut short)
    );
}

#[test]
fn a_negative_bottom_margin_keeps_the_body_over_a_tall_footer() {
    let mut short = open_bytes(&docx(1440, 1440, 1, 1));
    let mut grown = open_bytes(&docx(1440, 1440, 1, 8));
    let mut fixed = open_bytes(&docx(1440, -1440, 1, 8));
    let full = first_page_paragraphs(&mut short);
    assert!(
        first_page_paragraphs(&mut grown) < full,
        "a positive bottom margin grows for the footer"
    );
    assert_eq!(first_page_paragraphs(&mut fixed), full);
    assert_eq!(place(&mut fixed, 0), place(&mut short, 0));
}

#[test]
fn fixed_margins_without_a_header_or_footer_are_their_distance() {
    let mut plain = open_bytes(&docx(1440, 1440, 0, 0));
    let mut fixed = open_bytes(&docx(-1440, -1440, 0, 0));
    assert_eq!(place(&mut fixed, 0), place(&mut plain, 0));
    assert_eq!(
        first_page_paragraphs(&mut fixed),
        first_page_paragraphs(&mut plain)
    );
}
