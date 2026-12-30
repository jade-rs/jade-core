use jade_docx_editor::word::new::{blank_document, Blank};
use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
use jade_docx_native_render::{FontFace, NativeDocument};
use jade_opc::OpcPackage;
use std::path::PathBuf;

const FAMILY: &str = "Line Box Probe";
const SIZE_PX: f64 = 20.0 * 96.0 / 72.0;

/// An `hhea` box in quarters of an em: ascent, descent and line gap.
type HheaBox = [i32; 3];
const TWO_EM: HheaBox = [5, -2, 1];
/// `TWO_EM` with 0.75em more line gap.
const WIDE_GAP: HheaBox = [5, -2, 4];

/// A copy of the probe font with the given `hhea` box.
fn probe_font(name: &str, [ascent, descent, gap]: HheaBox) -> PathBuf {
    let source = include_bytes!("../../../jade-docx-layout/tests/fixtures/math-font.ttf");
    let face = ttf_parser::Face::parse(source, 0).unwrap();
    let em = i32::from(face.units_per_em());
    let mut font = source.to_vec();
    let tables = usize::from(u16::from_be_bytes([font[4], font[5]]));
    let record = (0..tables)
        .map(|index| 12 + index * 16)
        .find(|&at| &font[at..at + 4] == b"hhea")
        .unwrap();
    let hhea = u32::from_be_bytes(font[record + 8..record + 12].try_into().unwrap()) as usize;
    for (offset, units) in [(4, ascent), (6, descent), (8, gap)] {
        let units = i16::try_from(em * units / 4).unwrap().to_be_bytes();
        font[hhea + offset..hhea + offset + 2].copy_from_slice(&units);
    }
    let path =
        std::env::temp_dir().join(format!("jade-line-box-{}-{name}.ttf", std::process::id()));
    std::fs::write(&path, font).unwrap();
    path
}

/// The distance in px between two 20pt lines of `family`, drawn with a face of
/// the given `hhea` box.
fn line_pitch(platform: WordLayoutPlatform, family: &str, line: u32, hhea: HheaBox) -> f64 {
    set_word_layout_platform(platform);
    let mut package = OpcPackage::open(&blank_document(Blank::English)).unwrap();
    let paragraph = format!(
        r#"<w:p><w:pPr><w:snapToGrid w:val="0"/><w:spacing w:before="0" w:after="0" w:line="{line}" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="{family}" w:hAnsi="{family}"/><w:sz w:val="40"/></w:rPr><w:t>x</w:t></w:r></w:p>"#
    );
    package.replace(
        "word/document.xml",
        format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{}</w:body></w:document>"#,
            paragraph.repeat(3)
        )
        .into_bytes(),
    );
    let path = probe_font(&format!("{platform:?}-{family}-{line}-{}", hhea[0]), hhea);
    let faces = [FontFace {
        family: family.to_owned(),
        weight: 400,
        italic: false,
        path: path.clone(),
        index: 0,
    }];
    let mut document =
        NativeDocument::open_with_font_faces(&package.write().unwrap(), 816., 1056., &faces)
            .unwrap();
    let pitch = document.place_caret(2, 0).unwrap().document_y
        - document.place_caret(1, 0).unwrap().document_y;
    std::fs::remove_file(path).unwrap();
    pitch
}

#[test]
fn a_line_is_as_tall_as_its_own_face_says_on_mac() {
    let single = line_pitch(WordLayoutPlatform::Mac, FAMILY, 240, TWO_EM);
    assert!((single - 2.0 * SIZE_PX).abs() < 0.1, "{single}");
    let wide_gap = line_pitch(WordLayoutPlatform::Mac, FAMILY, 240, WIDE_GAP);
    assert!((wide_gap - 2.75 * SIZE_PX).abs() < 0.1, "{wide_gap}");
    let one_and_a_half = line_pitch(WordLayoutPlatform::Mac, FAMILY, 360, TWO_EM);
    assert!(
        (one_and_a_half - 3.0 * SIZE_PX).abs() < 0.1,
        "{one_and_a_half}"
    );
}

#[test]
fn a_line_leaves_out_the_line_gap_of_an_unknown_family_on_windows() {
    let [narrow, wide] =
        [TWO_EM, WIDE_GAP].map(|hhea| line_pitch(WordLayoutPlatform::Windows, FAMILY, 240, hhea));
    assert_eq!(narrow, wide);
}

/// Word has no face named `sans-serif`, so the host's line gap is left out.
#[test]
fn a_line_leaves_out_the_line_gap_of_a_generic_name_on_mac() {
    let [narrow, wide] =
        [TWO_EM, WIDE_GAP].map(|hhea| line_pitch(WordLayoutPlatform::Mac, "sans-serif", 240, hhea));
    assert_eq!(narrow, wide);
}
