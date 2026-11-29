use jade_docx_convert::{read_docx, write_docx};
use std::io::{Cursor, Read};

fn body_xml(docx: &[u8]) -> String {
    package_text(docx, "word/document.xml")
}

fn package_text(bytes: &[u8], name: &str) -> String {
    let mut text = String::new();
    zip::ZipArchive::new(Cursor::new(bytes))
        .unwrap()
        .by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

#[test]
fn word_ruby_is_written_with_a_guide_in_other_export_formats() {
    let document = read_docx(include_bytes!(
        "../../../public/fixtures/word-mac-probe-ruby-nogrid.docx"
    ))
    .unwrap();
    let html = jade_docx_convert::html::write_html(&document);
    let odt = package_text(
        &jade_docx_convert::odt::write_odt(&document).unwrap(),
        "content.xml",
    );
    let rtf = jade_docx_convert::rtf::write_rtf(&document);
    assert_eq!(html.matches("<ruby>").count(), 15);
    assert_eq!(odt.matches("<text:ruby>").count(), 15);
    assert_eq!(rtf.matches(" EQ ").count(), 15);
    assert!(html.contains("かんじ") && odt.contains("かんじ"));
}

#[test]
fn authored_word_ruby_keeps_the_base_and_reading_through_docx_conversion() {
    let source = include_bytes!("../../../public/fixtures/word-mac-probe-ruby-nogrid.docx");
    let document = read_docx(source).unwrap();
    let text = document.plain_text();
    assert!(text.contains("かきくけこ漢字さしすせそ"), "{text}");
    let xml = body_xml(&write_docx(&document).unwrap());
    assert_eq!(xml.matches("<w:ruby>").count(), 15);
    assert!(xml.contains(">かんじ</w:t>"));
    assert!(xml.contains("w:val=\"distributeSpace\""));
}

#[cfg(feature = "pdf")]
fn pdf(contents: &[u8]) -> Vec<u8> {
    use lopdf::{dictionary, Dictionary, Document, Stream};

    let mut document = Document::with_version("1.4");
    let pages = document.new_object_id();
    let font = document.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let contents = document.add_object(Stream::new(Dictionary::new(), contents.to_vec()));
    let page = document.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages,
        "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F" => font } },
        "Contents" => contents,
    });
    document.objects.insert(
        pages,
        dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }.into(),
    );
    let catalog = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    document.trailer.set("Root", catalog);
    let mut bytes = Vec::new();
    document.save_to(&mut bytes).unwrap();
    bytes
}

#[cfg(feature = "pdf")]
#[test]
fn pdf_reflow_keeps_raised_readings_anchored_to_their_base() {
    for show in ["[(ABC) -2000] TJ", "5 Tc (ABC) Tj 0 Tc"] {
        let source = pdf(format!(
            "BT /F 12 Tf 20 340 Td (before:) Tj ET \
          BT /F 12 Tf 62 340 Td (BASE) Tj ET \
          BT /F 8 Tf 62 355 Td {show} ET \
          BT /F 12 Tf 86 340 Td (tail) Tj ET \
          BT /F 12 Tf 20 270 Td (Draft) Tj ET \
          BT /F 8 Tf 52 275 Td (note) Tj ET"
        )
        .as_bytes());
        let document = jade_docx_convert::pdf::read_pdf(&source).unwrap();
        let xml = body_xml(&write_docx(&document).unwrap());
        let (before, annotation) = xml.split_once("<w:ruby>").expect("editable ruby");
        let (annotation, after) = annotation.split_once("</w:ruby>").unwrap();
        assert!(before.contains("before:") && after.contains("tail"));
        let (guide, base) = annotation.split_once("</w:rt>").unwrap();
        assert!(guide.contains("ABC") && base.contains("BASE"));
        assert_eq!(xml.matches(">ABC</w:t>").count(), 1);
        assert_eq!(xml.matches("<w:ruby>").count(), 1);
        assert!(xml.contains("note"));
    }
}

#[cfg(feature = "pdf")]
#[test]
fn word_pdf_keeps_kana_ruby_drawn_in_a_different_font() {
    let source = include_bytes!(
        "../../../tests/word-oracle/mac-glyph-corpus-20261019/pdf/noto-yokohama_page6.pdf"
    );
    let document = jade_docx_convert::pdf::read_pdf(source).unwrap();
    let xml = body_xml(&write_docx(&document).unwrap());
    assert_eq!(xml.matches("<w:ruby>").count(), 1);
    let (_, ruby) = xml.split_once("<w:ruby>").unwrap();
    let (ruby, _) = ruby.split_once("</w:ruby>").unwrap();
    let (guide, base) = ruby.split_once("</w:rt>").unwrap();
    assert!(guide.contains(">じゆん</w:t>") && guide.contains("YuMincho"));
    assert!(base.contains(">閏</w:t>") && base.contains("MS Mincho"));
}
