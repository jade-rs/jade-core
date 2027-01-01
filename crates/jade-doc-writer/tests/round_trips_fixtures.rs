//! Documents written as `.doc` read back with the text, tables, sections and
//! pictures they were written with.

use jade_docx_convert::flow::{Block, FlowDocument, Inline};

fn fixture(name: &str) -> FlowDocument {
    let path = format!(
        "{}/../../public/fixtures/{name}.docx",
        env!("CARGO_MANIFEST_DIR")
    );
    jade_docx_convert::read_docx(&std::fs::read(path).unwrap()).unwrap()
}

fn words(document: &FlowDocument) -> Vec<String> {
    document
        .plain_text()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

fn pictures(document: &FlowDocument) -> usize {
    document
        .paragraphs()
        .iter()
        .flat_map(|paragraph| paragraph.inlines.iter())
        .filter(|inline| matches!(inline, Inline::Image(_)))
        .count()
}

fn tables(document: &FlowDocument) -> usize {
    document
        .blocks()
        .filter(|block| matches!(block, Block::Table(_)))
        .count()
}

#[test]
fn ruby_writes_a_legacy_word_field_and_keeps_its_base_in_the_result() {
    use std::io::{Cursor, Read};

    let original = fixture("word-mac-probe-ruby-nogrid");
    let bytes = jade_doc_writer::write_doc(&original).unwrap();
    let read = jade_doc_reader::read_doc(&bytes).unwrap();
    assert_eq!(words(&read), words(&original));

    let mut container = cfb::CompoundFile::open(Cursor::new(bytes)).unwrap();
    let mut stream = Vec::new();
    container
        .open_stream("/WordDocument")
        .unwrap()
        .read_to_end(&mut stream)
        .unwrap();
    let instruction: Vec<u8> = r"\o\ad(\s\up10(かんじ),漢字)"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert!(stream
        .windows(instruction.len())
        .any(|bytes| bytes == instruction));
}

#[test]
fn fixtures_survive_the_round_trip() {
    for name in [
        "contract",
        "hyperlink",
        "image-inline",
        "table3x2merged",
        "yokohama_table",
        "header-footer-sections",
        "numbering-restart",
        "toc-direct-outline-levels",
    ] {
        let original = fixture(name);
        let bytes = jade_doc_writer::write_doc(&original).unwrap();
        let read =
            jade_doc_reader::read_doc(&bytes).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(words(&read), words(&original), "{name}: the text");
        assert_eq!(
            read.sections.len(),
            original.sections.len(),
            "{name}: the sections"
        );
        assert_eq!(tables(&read), tables(&original), "{name}: the tables");
        assert_eq!(pictures(&read), pictures(&original), "{name}: the pictures");
        let lists = |document: &FlowDocument| -> Vec<_> {
            document
                .paragraphs()
                .iter()
                .map(|paragraph| paragraph.list)
                .collect()
        };
        assert_eq!(lists(&read), lists(&original), "{name}: the lists");
        for (written, back) in original.sections.iter().zip(&read.sections) {
            assert_eq!(written.page.width, back.page.width, "{name}: the page");
            assert_eq!(written.page.height, back.page.height, "{name}: the page");
            let text = |blocks: &[Block]| {
                FlowDocument::single(blocks.to_vec())
                    .plain_text()
                    .trim()
                    .to_string()
            };
            assert_eq!(
                text(&written.header),
                text(&back.header),
                "{name}: the header"
            );
            assert_eq!(
                text(&written.footer),
                text(&back.footer),
                "{name}: the footer"
            );
        }
    }
}

#[test]
fn a_title_and_shading_are_written() {
    use jade_docx_convert::flow::{CharFormat, FlowSection, Paragraph, ParagraphKind};

    let mut title = Paragraph {
        kind: ParagraphKind::Title,
        shading: Some("D9E2F3".into()),
        ..Paragraph::default()
    };
    title.push_text(
        "題名",
        &CharFormat {
            shading: Some("FFF2CC".into()),
            ..CharFormat::default()
        },
    );
    title.spell_out_defaults(21);
    let document = FlowDocument {
        default_font: Some("MS Mincho".into()),
        default_size: Some(21),
        sections: vec![FlowSection {
            blocks: vec![Block::Paragraph(title.clone())],
            ..FlowSection::default()
        }],
        ..FlowDocument::default()
    };
    let read = jade_doc_reader::read_doc(&jade_doc_writer::write_doc(&document).unwrap()).unwrap();
    assert_eq!(*read.paragraphs()[0], title);
}

#[test]
fn a_font_of_one_run_does_not_become_the_default_of_another() {
    use jade_docx_convert::flow::{CharFormat, FlowSection, Paragraph};

    let mut paragraph = Paragraph::default();
    paragraph.push_text(
        "a",
        &CharFormat {
            font: Some("Arial".into()),
            ..CharFormat::default()
        },
    );
    paragraph.push_text("b", &CharFormat::default());
    let document = FlowDocument {
        default_font: Some("Times New Roman".into()),
        sections: vec![FlowSection {
            blocks: vec![Block::Paragraph(paragraph)],
            ..FlowSection::default()
        }],
        ..FlowDocument::default()
    };
    let read = jade_doc_reader::read_doc(&jade_doc_writer::write_doc(&document).unwrap()).unwrap();
    let fonts: Vec<_> = read.paragraphs()[0]
        .inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(_, format) => (format.font.as_deref(), format.east_asian_font.as_deref()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(fonts, [(Some("Arial"), None), (None, None)]);
}
