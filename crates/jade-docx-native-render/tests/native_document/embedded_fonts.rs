use jade_docx_editor::word::embedding::{embed_fonts, Face};
use jade_docx_editor::word::new::{blank_document, Blank};
use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
use jade_docx_native_render::{FontFace, NativeDocument, PdfExportOptions, PdfRenderingMode};
use jade_opc::OpcPackage;
use std::path::PathBuf;

const FAMILY: &str = "Document Font Probe";
const WORD_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const PROBE_FONT: &[u8] = include_bytes!("../../../jade-docx-layout/tests/fixtures/math-font.ttf");

fn font_probe_document() -> Vec<u8> {
    let blank = blank_document(Blank::English);
    let mut package = OpcPackage::open(&blank).unwrap();
    package.replace(
        "word/document.xml",
        format!(
            r#"<w:document xmlns:w="{WORD_NS}"><w:body><w:p><w:r><w:rPr><w:rFonts w:ascii="{FAMILY}" w:hAnsi="{FAMILY}"/></w:rPr><w:t>xZ</w:t></w:r></w:p></w:body></w:document>"#,
        )
        .into_bytes(),
    );
    package.replace(
        "word/fontTable.xml",
        format!(r#"<w:fonts xmlns:w="{WORD_NS}"><w:font w:name="{FAMILY}"/></w:fonts>"#)
            .into_bytes(),
    );
    let (docx, report) = embed_fonts(&package.write().unwrap(), true, &|family| {
        assert_eq!(family, FAMILY);
        vec![Face {
            bold: false,
            italic: false,
            data: PROBE_FONT.to_vec(),
        }]
    })
    .unwrap();
    assert_eq!(report.families, [FAMILY]);
    assert_eq!(
        jade_docx_reader::docx_embedded_fonts(&docx).unwrap().len(),
        1
    );
    docx
}

/// Exports "xZ" with `faces` supplied by the host and returns the PDF's fonts
/// and the advance of "x".
fn draw(docx: &[u8], platform: WordLayoutPlatform, faces: &[FontFace]) -> (Vec<String>, f64) {
    set_word_layout_platform(platform);
    let mut document = NativeDocument::open_with_font_faces(docx, 816., 1056., faces).unwrap();
    let pdf = lopdf::Document::load_mem(
        &document
            .export_pdf_with_options(PdfExportOptions {
                rendering: PdfRenderingMode::Vector,
                ..PdfExportOptions::default()
            })
            .unwrap(),
    )
    .unwrap();
    let text = pdf.extract_text(&[1]).unwrap();
    assert_eq!(text.split_whitespace().collect::<String>(), "xZ");
    let names = pdf
        .get_page_fonts(pdf.get_pages()[&1])
        .unwrap()
        .values()
        .filter_map(|font| font.get(b"BaseFont").ok()?.as_name().ok())
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect();
    let x = document.place_caret(0, 0).unwrap().x;
    let z = document.place_caret(0, 1).unwrap().x;
    (names, z - x)
}

fn host_face(family: &str) -> FontFace {
    FontFace {
        family: family.to_owned(),
        weight: 400,
        italic: false,
        path: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf"),
        index: 0,
    }
}

fn x_advance(font: &[u8]) -> f64 {
    let face = ttf_parser::Face::parse(font, 0).unwrap();
    let glyph = face.glyph_index('x').unwrap();
    f64::from(face.glyph_hor_advance(glyph).unwrap()) / f64::from(face.units_per_em()) * 16.
}

fn assert_draws_the_embedded_font(names: &[String], advance: f64) {
    assert!(
        names.iter().any(|name| name.contains("JadeMathTest")),
        "embedded font missing in {names:?}"
    );
    assert!(
        names.iter().any(|name| name.contains("NotoSansJP")),
        "{names:?}"
    );
    let expected = x_advance(PROBE_FONT);
    assert!((advance - expected).abs() < 0.1, "{advance} != {expected}");
}

#[test]
fn package_font_keeps_missing_glyph_fallback_on_windows_when_its_family_is_unavailable() {
    let embedded = ttf_parser::Face::parse(PROBE_FONT, 0).unwrap();
    assert!(embedded.glyph_index('x').is_some());
    assert!(embedded.glyph_index('Z').is_none());
    let (names, advance) = draw(
        &font_probe_document(),
        WordLayoutPlatform::Windows,
        &[host_face("Noto Sans JP")],
    );
    assert_draws_the_embedded_font(&names, advance);
}

fn assert_installed_face_wins(platform: WordLayoutPlatform) {
    let installed = host_face(&FAMILY.to_uppercase());
    let expected = x_advance(&std::fs::read(&installed.path).unwrap());
    let (names, advance) = draw(&font_probe_document(), platform, &[installed]);
    assert!(
        !names.iter().any(|name| name.contains("JadeMathTest")),
        "embedded font used in {names:?}"
    );
    assert!((advance - expected).abs() < 0.1, "{advance} != {expected}");
}

#[test]
fn installed_face_wins_over_the_package_font_on_mac() {
    assert_installed_face_wins(WordLayoutPlatform::Mac);
}

#[test]
fn installed_face_wins_over_the_package_font_on_windows() {
    assert_installed_face_wins(WordLayoutPlatform::Windows);
}

#[test]
fn package_font_is_used_on_mac_when_its_family_is_not_installed() {
    let (names, advance) = draw(
        &font_probe_document(),
        WordLayoutPlatform::Mac,
        &[host_face("Noto Sans JP")],
    );
    assert_draws_the_embedded_font(&names, advance);
}
