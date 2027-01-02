//! Files that are not quite what the formats' own writers make: what other
//! programs leave out, and what a reader must not fall over on.

use jade_docx_convert::{
    flow::{Alignment, Block, CharFormat, FlowDocument, Paragraph},
    html::read_html,
    odt::write_odt,
    read_docx,
    rtf::{read_rtf, write_rtf},
    text::read_text,
    write_docx,
};

fn rtf(source: &str) -> FlowDocument {
    read_rtf(source.as_bytes()).unwrap()
}

fn html(source: &str) -> FlowDocument {
    read_html(source.as_bytes(), &|_| None)
}

#[test]
fn an_rtf_paragraph_ended_by_the_file_keeps_its_formatting() {
    for source in [
        r"{\rtf1\ansi\pard\qc\sb120 first\par second}",
        // Cut short, without even the closing brace.
        r"{\rtf1\ansi\pard\qc\sb120 first\par second",
    ] {
        let document = rtf(source);
        let paragraphs = document.paragraphs();
        assert_eq!(paragraphs.len(), 2);
        assert_eq!(paragraphs[1].text(), "second");
        assert_eq!(paragraphs[1].alignment, Some(Alignment::Center));
        assert_eq!(paragraphs[1].space_before, Some(120));
    }
}

#[test]
fn rtf_text_left_over_after_a_table_follows_it() {
    for end in [r"\pard\qr end", r"\qr end"] {
        let document = rtf(&format!(
            r"{{\rtf1\trowd\cellx1000\pard\intbl a\cell\row{end}}}"
        ));
        let blocks: Vec<&Block> = document.blocks().collect();
        let [Block::Table(_), Block::Paragraph(last)] = blocks[..] else {
            panic!("{end}: a table, then a paragraph: {blocks:?}");
        };
        assert_eq!(last.text(), "end");
        assert_eq!(last.alignment, Some(Alignment::Right));
    }
}

#[test]
fn what_follows_the_rtf_document_is_not_text() {
    assert_eq!(rtf("{\\rtf1 a\\par}\r\n\0").plain_text(), "a\n");
}

#[test]
fn a_color_that_is_not_hexadecimal_does_not_stop_a_writer() {
    for color in ["F00", "auto", "赤色", "zzzzzz", ""] {
        let mut paragraph = Paragraph::default();
        paragraph.push_text(
            "x",
            &CharFormat {
                color: Some(color.into()),
                ..CharFormat::default()
            },
        );
        let document = FlowDocument::single(vec![Block::Paragraph(paragraph)]);
        assert_eq!(rtf(&write_rtf(&document)).plain_text(), "x\n");
        // Word's format takes the attribute as it is; reading must not.
        let read = read_docx(&write_docx(&document).unwrap()).unwrap();
        let kept = read.paragraphs()[0].inlines.iter().any(
            |inline| matches!(inline, jade_docx_convert::flow::Inline::Text(_, format) if format.color.is_some()),
        );
        assert!(!kept, "{color}");
    }
}

#[test]
fn a_slash_ending_an_unquoted_attribute_does_not_close_the_element() {
    let document = html("<p><a href=https://example.com/>link</a> after</p>");
    let paragraph = document.paragraphs()[0];
    assert_eq!(paragraph.text(), "link after");
    assert_eq!(paragraph.inlines[0].link(), Some("https://example.com/"));
    // Quoted, the slash is the tag's.
    let document = html(r#"<p><span class="a"/>one<br clear=all/>two</p>"#);
    assert_eq!(document.plain_text(), "one\ntwo\n");
}

#[test]
fn a_page_declared_as_utf_16_in_ascii_is_read_as_what_it_is() {
    let page = r#"<html><head><meta charset="utf-16"></head><body><p>héllo</p></body></html>"#;
    assert_eq!(html(page).plain_text(), "héllo\n");
}

#[test]
fn raw_text_ends_at_its_own_closing_tag_in_any_case() {
    let page = "<p>a</p><STYLE>p{}</b></Style ><script>'日本'</SCRIPT><p>b</p><style>x";
    assert_eq!(html(page).plain_text(), "a\nb\n");
}

#[test]
fn deeply_nested_html_is_read_without_exhausting_the_stack() {
    for (open, close) in [
        ("<div>", "</div>"),
        ("<span>", "</span>"),
        ("<ul><li>", "</ul>"),
        ("<table><tr><td>", "</table>"),
    ] {
        let page = format!("{}x{}", open.repeat(20_000), close.repeat(20_000));
        assert_eq!(html(&page).plain_text().matches('x').count(), 1, "{open}");
    }
}

#[test]
fn characters_xml_cannot_carry_are_left_out_of_a_docx() {
    let document = read_text("a\u{ffff}b\u{fffe}c".as_bytes(), None);
    let read = read_docx(&write_docx(&document).unwrap()).unwrap();
    assert_eq!(read.plain_text(), "abc\n");
}

/// A DOCX whose body is `body`.
fn docx(body: &str) -> Vec<u8> {
    use std::io::Write;

    let source = write_docx(&read_text(b"x", None)).unwrap();
    let mut source = zip::ZipArchive::new(std::io::Cursor::new(source)).unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let mut part = source.by_index(index).unwrap();
        let name = part.name().unwrap().into_owned();
        out.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .unwrap();
        if name == "word/document.xml" {
            write!(out, r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#).unwrap();
        } else {
            std::io::copy(&mut part, &mut out).unwrap();
        }
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn a_table_as_wide_as_a_number_can_say_is_still_written() {
    let cell = |span: u32| {
        format!(
            r#"<w:tc><w:tcPr><w:gridSpan w:val="{span}"/></w:tcPr><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc>"#
        )
    };
    let wide = r#"<w:gridCol w:w="4294967295"/>"#.repeat(2);
    for (grid, row) in [
        (wide, cell(1) + &cell(1)),
        (String::new(), cell(u32::MAX) + &cell(u32::MAX)),
    ] {
        let document = read_docx(&docx(&format!(
            "<w:tbl><w:tblGrid>{grid}</w:tblGrid><w:tr>{row}</w:tr></w:tbl>"
        )))
        .unwrap();
        assert_eq!(
            rtf(&write_rtf(&document)).plain_text().matches('x').count(),
            2
        );
        assert!(write_docx(&document).is_ok());
        assert!(write_odt(&document).is_ok());
    }
}

#[test]
fn a_docx_nested_without_end_is_an_error() {
    let deep = 20_000;
    let body = format!(
        "{}<w:p/>{}",
        "<w:tbl><w:tr><w:tc>".repeat(deep),
        "</w:tc></w:tr></w:tbl>".repeat(deep)
    );
    assert!(read_docx(&docx(&body)).is_err());
}
