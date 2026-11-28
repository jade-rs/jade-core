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

#[test]
fn package_font_wins_over_installed_face_and_keeps_missing_glyph_fallback() {
    let embedded = ttf_parser::Face::parse(PROBE_FONT, 0).unwrap();
    assert!(embedded.glyph_index('x').is_some());
    assert!(embedded.glyph_index('Z').is_none());
    let docx = font_probe_document();
    let installed = FontFace {
        family: FAMILY.to_owned(),
        weight: 400,
        italic: false,
        path: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf"),
        index: 0,
    };
    for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
        set_word_layout_platform(platform);
        let mut document = NativeDocument::open_with_font_faces(
            &docx,
            816.,
            1056.,
            std::slice::from_ref(&installed),
        )
        .unwrap();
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
        let names: Vec<_> = pdf
            .get_page_fonts(pdf.get_pages()[&1])
            .unwrap()
            .values()
            .filter_map(|font| font.get(b"BaseFont").ok()?.as_name().ok())
            .map(String::from_utf8_lossy)
            .collect();
        assert!(
            names.iter().any(|name| name.contains("JadeMathTest")),
            "{platform:?}: embedded font missing in {names:?}"
        );
        assert!(
            names.iter().any(|name| name.contains("NotoSansJP")),
            "{names:?}"
        );
        let glyph = embedded.glyph_index('x').unwrap();
        let expected_px = f64::from(embedded.glyph_hor_advance(glyph).unwrap())
            / f64::from(embedded.units_per_em())
            * 16.;
        let x = document.place_caret(0, 0).unwrap().x;
        let z = document.place_caret(0, 1).unwrap().x;
        assert!(
            (z - x - expected_px).abs() < 0.1,
            "{platform:?}: advance {} != {expected_px}",
            z - x
        );
    }
}
