use jade_docx_editor::word::new::{blank_document, Blank};
use jade_docx_layout::line_metrics::{
    set_word_layout_platform, word_font_vertical_metrics_px, WordLayoutPlatform,
};
use jade_docx_native_render::{FontFace, NativeDocument};
use jade_opc::OpcPackage;
use std::path::PathBuf;

/// The distance in px between two lines set in MS Mincho, for a face standing
/// for MS Mincho that has only `x`.
fn line_pitch(text: &str) -> f64 {
    let mut package = OpcPackage::open(&blank_document(Blank::English)).unwrap();
    let paragraph = format!(
        r#"<w:p><w:pPr><w:snapToGrid w:val="0"/><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="MS Mincho" w:eastAsia="MS Mincho" w:hAnsi="MS Mincho"/><w:sz w:val="21"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
    );
    package.replace(
        "word/document.xml",
        format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{}</w:body></w:document>"#,
            paragraph.repeat(3)
        )
        .into_bytes(),
    );
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let face = |family: &str, path: &str| FontFace {
        family: family.to_owned(),
        weight: 400,
        italic: false,
        path: root.join(path),
        index: 0,
    };
    let faces = [
        face(
            "Noto Sans JP",
            "../../fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf",
        ),
        face(
            "MS Mincho",
            "../jade-docx-layout/tests/fixtures/math-font.ttf",
        ),
    ];
    let mut document =
        NativeDocument::open_with_font_faces(&package.write().unwrap(), 816., 1056., &faces)
            .unwrap();
    document.place_caret(2, 0).unwrap().document_y - document.place_caret(1, 0).unwrap().document_y
}

#[test]
fn a_character_drawn_in_another_face_sizes_its_line_from_that_face_on_mac() {
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let height = |family: &str| {
        let (ascent, descent) =
            word_font_vertical_metrics_px(&format!("10.50pt '{family}'")).unwrap();
        ascent + descent
    };
    let (requested, drawing) = (height("MS Mincho"), height("Noto Sans JP"));
    assert!(drawing > requested + 5.0);
    let pitch = line_pitch("\u{326e}");
    assert!((pitch - drawing).abs() < 0.1, "{pitch} != {drawing}");
}
