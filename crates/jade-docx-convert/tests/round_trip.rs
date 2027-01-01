//! What a document says about its headings and sections survives each format.

use jade_docx_convert::flow::*;
use jade_docx_convert::{html, odt, read_docx, rtf, write_docx, FlowDocument};

fn paragraph(kind: ParagraphKind, text: &str, bold: bool) -> Paragraph {
    let mut paragraph = Paragraph {
        kind,
        ..Paragraph::default()
    };
    let format = CharFormat {
        bold,
        ..CharFormat::default()
    };
    paragraph.push_text(text, &format);
    paragraph
}

fn section(blocks: Vec<Paragraph>) -> FlowSection {
    FlowSection {
        blocks: blocks.into_iter().map(Block::Paragraph).collect(),
        ..FlowSection::default()
    }
}

#[test]
fn styles_add_no_weight_slant_or_alignment() {
    let document = FlowDocument {
        sections: vec![section(vec![
            paragraph(ParagraphKind::Title, "題名", false),
            paragraph(ParagraphKind::Heading(1), "見出し", false),
            paragraph(ParagraphKind::Heading(2), "太い見出し", true),
            paragraph(ParagraphKind::Quote, "引用", false),
        ])],
        ..FlowDocument::default()
    };
    let html = html::write_html(&document);
    for (format, read) in [
        ("docx", read_docx(&write_docx(&document).unwrap()).unwrap()),
        (
            "odt",
            odt::read_odt(&odt::write_odt(&document).unwrap()).unwrap(),
        ),
        (
            "rtf",
            rtf::read_rtf(rtf::write_rtf(&document).as_bytes()).unwrap(),
        ),
        ("html", html::read_html(html.as_bytes(), &|_| None)),
    ] {
        let paragraphs = read.paragraphs();
        assert_eq!(paragraphs.len(), 4, "{format}");
        for (read, written) in paragraphs.iter().zip(document.paragraphs()) {
            assert_eq!(read.kind, written.kind, "{format}");
            assert_eq!(read.alignment, None, "{format} {}", read.text());
            let formats = |paragraph: &Paragraph| -> Vec<(bool, bool)> {
                paragraph
                    .inlines
                    .iter()
                    .map(|inline| match inline {
                        Inline::Text(_, format) => (format.bold, format.italic),
                        other => panic!("{format}: {other:?}"),
                    })
                    .collect()
            };
            assert_eq!(formats(read), formats(written), "{format} {}", read.text());
        }
    }
}

#[test]
fn headings_of_a_page_are_bold_unless_it_says_otherwise() {
    let read = html::read_html(b"<h1>a</h1><h2 style='font-weight: normal'>b</h2>", &|_| {
        None
    });
    let bold: Vec<bool> = read
        .paragraphs()
        .iter()
        .map(|p| matches!(&p.inlines[0], Inline::Text(_, format) if format.bold))
        .collect();
    assert_eq!(bold, [true, false]);
}

#[test]
fn a_section_ends_in_its_last_paragraph() {
    let document = FlowDocument {
        sections: vec![
            section(vec![paragraph(ParagraphKind::Normal, "一", false)]),
            section(vec![paragraph(ParagraphKind::Normal, "二", false)]),
        ],
        ..FlowDocument::default()
    };
    let read = read_docx(&write_docx(&document).unwrap()).unwrap();
    assert_eq!(read.sections.len(), 2);
    let texts: Vec<String> = read.paragraphs().iter().map(|p| p.text()).collect();
    assert_eq!(texts, ["一", "二"]);
}
