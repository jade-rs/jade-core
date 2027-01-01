//! Where a place in the text is in the package a host edits, and back.
//!
//! The host counts elements in the bytes it was given, so each place is
//! checked against those bytes, and then found again in a document loaded
//! from them, as it is after a host's edit.

mod common;

use std::io::{Read, Write};

use common::open_bytes;
use jade_docx_editor::word_document::{PackageElement, PackagePosition, WordDocument};
use jade_docx_editor::Options;
use jade_docx_headless_api::{HeadlessCommand, HeadlessFieldKind};
use jade_docx_layout::selection::TextPosition;
use jade_docx_native_render::NativeDocument;

const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn package(body: &str) -> Vec<u8> {
    let types = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let relationships = "http://schemas.openxmlformats.org/package/2006/relationships";
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{types}.document.main+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{relationships}"><Relationship Id="rId1" Type="{office}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{WORD}"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:body></w:document>"#
            ),
        ),
    ];
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, xml) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn document_xml(bytes: &[u8]) -> String {
    let mut package = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    let mut part = package.by_name("word/document.xml").unwrap();
    part.read_to_string(&mut xml).unwrap();
    xml
}

fn open(body: &str) -> NativeDocument {
    let mut document = open_bytes(&package(body));
    document.ensure_roundtrip_xml().unwrap();
    document.set_formatting_marks(false).unwrap();
    document
}

fn load(bytes: &[u8]) -> WordDocument {
    let options = Options::default();
    futures::executor::block_on(WordDocument::load(bytes, &options)).unwrap()
}

/// The names of the elements in the `paragraph`th `w:p` of `xml`, in order.
fn elements(xml: &str, paragraph: usize) -> Vec<&str> {
    let start = (xml.match_indices("<w:p").map(|(at, _)| at))
        .filter(|&at| matches!(xml.as_bytes()[at + 4], b'>' | b' ' | b'/'))
        .nth(paragraph)
        .unwrap();
    let inside = &xml[start + 1..];
    let inside = &inside[..inside.find("</w:p>").unwrap()];
    inside
        .split('<')
        .skip(1)
        .filter(|tag| !tag.starts_with('/'))
        .map(|tag| tag.split([' ', '>', '/']).next().unwrap())
        .collect()
}

/// Every place in the first paragraph names an element of the bytes the
/// document saves, and is the same place in a document read from them.
fn assert_places(document: &mut NativeDocument, what: &str) {
    let bytes = document.export_docx().unwrap();
    document.ensure_roundtrip_xml().unwrap();
    let xml = document_xml(&bytes);
    let names = elements(&xml, 0);
    let reloaded = load(&bytes);
    let model = document.word_document();
    let len = model.rendered_paragraph_len(0);
    assert_eq!(reloaded.rendered_paragraph_len(0), len, "{what}");
    let runs = &model.paragraph(0).unwrap().runs;
    let text: String = runs.iter().map(|run| run.text.as_str()).collect();
    for offset in (0..=len).filter(|&at| at >= text.len() || text.is_char_boundary(at)) {
        let at = TextPosition::new(0, offset);
        let place = model.package_position(at).unwrap();
        if let Some(PackageElement {
            index: Some(index),
            name,
            ..
        }) = &place.element
        {
            assert_eq!(names.get(*index), Some(&name.as_str()), "{what} {offset}");
        }
        let found = reloaded.place_after_edit(&place, 0).unwrap();
        assert_eq!(reloaded.position_of(found), at, "{what} {place:?}");
    }
}

/// A file may have properties behind what they are of. They are saved first,
/// and that is the order a host counts in.
#[test]
fn elements_are_counted_in_the_order_they_are_saved() {
    let run = "<w:r><w:t>甲乙</w:t><w:rPr><w:b/></w:rPr></w:r><w:r><w:tab/><w:t>丙</w:t></w:r>";
    let late = r#"<w:pPr><w:ind w:left="200"/><w:jc w:val="right"/></w:pPr>"#;
    let paragraph = format!("<w:p>{run}{late}</w:p>");
    let table = format!(
        r#"<w:tbl><w:tr><w:tc>{paragraph}<w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr></w:tc><w:trPr><w:cantSplit/></w:trPr></w:tr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tblPr/></w:tbl><w:p/>"#
    );
    let section = format!(
        r#"<w:p>{run}<w:pPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr><w:jc w:val="right"/></w:pPr></w:p><w:p/>"#
    );
    for body in [paragraph, table, section] {
        assert_places(&mut open(&body), &body);
    }
}

#[test]
fn places_beside_text_of_any_spacing_are_found_again() {
    for text in [
        "<w:t>丙 </w:t></w:r><w:r><w:t> 丁</w:t>",
        "<w:t>\n   丙\n   丁\n </w:t>",
        "<w:t> </w:t></w:r><w:r><w:t>丙</w:t>",
        "<w:t xml:space=\"preserve\"> 丙&#13;&#10;丁\n</w:t>",
        "<w:t/></w:r><w:r><w:t>丙</w:t><w:lastRenderedPageBreak/><w:t>丁</w:t>",
    ] {
        let body =
            format!("<w:p><w:r><w:t>甲</w:t></w:r><w:r>{text}</w:r><w:r><w:t>乙</w:t></w:r></w:p>");
        assert_places(&mut open(&body), &body);
    }
}

#[test]
fn places_beside_a_field_inserted_just_now_are_found_again() {
    for kind in [
        HeadlessFieldKind::Date,
        HeadlessFieldKind::Time,
        HeadlessFieldKind::Page,
        HeadlessFieldKind::NumPages,
        HeadlessFieldKind::FileName,
    ] {
        let mut document = open("<w:p><w:r><w:t>甲乙</w:t></w:r></w:p>");
        let insert = HeadlessCommand::InsertField {
            start_paragraph: 0,
            start_offset: 3,
            end_paragraph: 0,
            end_offset: 3,
            kind,
            cached_text: "2020/01/01 1:00".into(),
        };
        document.apply_command(insert, false).unwrap();
        let bytes = document.export_docx().unwrap();
        document.ensure_roundtrip_xml().unwrap();
        // What the field shows may differ after a reload; the text beside it
        // and where that is may not.
        let reloaded = load(&bytes);
        let model = document.word_document();
        let (len, now) = (
            model.rendered_paragraph_len(0),
            reloaded.rendered_paragraph_len(0),
        );
        for (from_end, offset) in [(false, 0), (false, 3), (true, 3), (true, 0)] {
            let at =
                |len: usize| TextPosition::new(0, if from_end { len - offset } else { offset });
            let place = model.package_position(at(len)).unwrap();
            let found = reloaded.place_after_edit(&place, 0).unwrap();
            assert_eq!(reloaded.position_of(found), at(now), "{kind:?} {place:?}");
        }
    }
}

/// A host's caret is never a reason to refuse its edit.
#[test]
fn a_place_the_package_does_not_have_falls_back_to_the_offset() {
    let bytes = package("<w:p><w:r><w:t>甲乙</w:t></w:r></w:p><w:p><w:r><w:t>丙</w:t></w:r></w:p>");
    let document = load(&bytes);
    let element = |index: usize, name: &str| {
        Some(PackageElement {
            index: Some(index),
            name: name.into(),
            units: 0,
        })
    };
    for (paragraph, element, offset, expected) in [
        (0, element(9, "w:r"), 3, (0, 3)),
        (0, element(0, "w:hyperlink"), 4, (0, 3)),
        (0, element(9, "w:r"), 99, (0, 6)),
        (9, None, 0, (1, 3)),
    ] {
        let place = PackagePosition { paragraph, element };
        let found = document.place_after_edit(&place, offset).unwrap();
        let expected = TextPosition::new(expected.0, expected.1);
        assert_eq!(document.position_of(found), expected, "{place:?} {offset}");
    }
}
