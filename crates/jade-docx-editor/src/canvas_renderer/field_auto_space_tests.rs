//! Word 16 omits automatic spacing at legacy field results on both platforms.

use super::recording_host::recording_renderer;
use super::*;
use crate::word_document::WordDocument;
use jade_docx_layout::line_metrics::{
    set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
};
use jade_painter::recording::Op;

struct RestorePlatform(WordLayoutPlatform);

impl RestorePlatform {
    fn after_setting(platform: WordLayoutPlatform) -> Self {
        let restore = Self(word_layout_platform());
        set_word_layout_platform(platform);
        restore
    }
}

impl Drop for RestorePlatform {
    fn drop(&mut self) {
        set_word_layout_platform(self.0);
    }
}

const FLAG: &str = "<w:useWord97LineBreakRules/>";

fn load(body: &str, option: &str, mode: u32) -> WordDocument {
    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const P: &str =
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#;
    const T: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="{T}.document.main+xml"/><Override PartName="/word/settings.xml" ContentType="{T}.settings+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"{P}<Relationship Id="rId1" Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"{P}<Relationship Id="rId1" Type="{R}/settings" Target="settings.xml"/></Relationships>"#
            ),
        ),
        (
            "word/settings.xml",
            format!(
                r#"<w:settings {W}><w:compat>{option}<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat></w:settings>"#
            ),
        ),
        (
            "word/document.xml",
            format!(r#"<w:document {W}><w:body>{body}<w:sectPr/></w:body></w:document>"#),
        ),
    ];
    let mut cursor = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut cursor);
    for (path, content) in parts {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, content.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    futures::executor::block_on(WordDocument::load(
        &cursor.into_inner(),
        &Options::default(),
    ))
    .unwrap()
}

fn text(text: &str) -> String {
    format!(r#"<w:r><w:t>{text}</w:t></w:r>"#)
}

fn field(result: &str) -> String {
    let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    format!(
        r#"{}<w:r><w:instrText xml:space="preserve"> MERGEFIELD Name </w:instrText></w:r>{}{result}{}"#,
        mark("begin"),
        mark("separate"),
        mark("end")
    )
}

fn paragraph(runs: &str) -> String {
    format!("<w:p>{runs}</w:p>")
}

/// How far each of `marks` is drawn from the start of `あ`.
fn offsets(body: &str, option: &str, mode: u32, marks: &[&str]) -> Vec<f64> {
    let document = load(body, option, mode);
    let mut renderer = recording_renderer();
    renderer
        .render(
            document.document.as_ref().expect("document"),
            &Options::default(),
        )
        .unwrap();
    let ops = renderer.host.painter().inner().ops();
    let x = |mark: &str| {
        ops.iter()
            .find_map(|op| match op {
                Op::FillText(value, x, _) if value == mark => Some(*x),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {mark}"))
    };
    marks.iter().map(|mark| x(mark) - x("あ")).collect()
}

/// The auto spacing Word for Mac leaves out of `body`: how much further left
/// each mark stands than without the compatibility option.
fn omitted(body: &str, marks: &[&str]) -> Vec<f64> {
    offsets(body, "", 11, marks)
        .iter()
        .zip(offsets(body, FLAG, 11, marks))
        .map(|(spaced, unspaced)| spaced - unspaced)
        .collect()
}

#[test]
fn mac_word97_rules_leave_field_results_unspaced() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let whole = text("あ5いaう");
    let marks = ["5", "い", "a", "う"];
    assert_eq!(omitted(&paragraph(&whole), &marks), [0.0; 4]);
    for wrapped in [
        field(&whole),
        field(&format!("{}{}{}", text("あ"), text("5い"), text("aう"))),
        format!(r#"<w:fldSimple w:instr=" MERGEFIELD Name ">{whole}</w:fldSimple>"#),
        format!(r#"<w:hyperlink w:anchor="mark">{whole}</w:hyperlink>"#),
    ] {
        let shifts = omitted(&paragraph(&wrapped), &marks);
        assert!(
            shifts[0] > 1.0 && shifts.windows(2).all(|pair| pair[1] > pair[0] + 1.0),
            "{wrapped}: {shifts:?}"
        );
        for (option, mode) in [(FLAG, 15), ("", 15)] {
            assert_eq!(
                offsets(&paragraph(&wrapped), option, mode, &marks),
                offsets(&paragraph(&whole), option, mode, &marks),
                "{wrapped} {option} {mode}"
            );
        }
    }
}

#[test]
fn mac_word97_rules_keep_the_spacing_outside_a_field() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    for in_paragraph in [
        // `7え` and `え8` lie outside; the field's edges touch `い` and `7`.
        paragraph(&format!(
            "{}{}{}",
            text("あ5"),
            field(&text("い")),
            text("7え8お")
        )),
        format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>{}"#,
            paragraph(&format!(
                "{}{}{}",
                text("あ5"),
                field(&text("い")),
                text("7え8お")
            )),
            paragraph("")
        ),
    ] {
        let shifts = omitted(&in_paragraph, &["5", "い", "7", "え", "8", "お"]);
        assert_eq!(shifts[0], 0.0, "{shifts:?}");
        assert!(shifts[1] > 1.0, "{shifts:?}");
        assert!(shifts[2] > shifts[1] + 1.0, "{shifts:?}");
        for shift in &shifts[3..] {
            assert!((shift - shifts[2]).abs() < 1e-6, "{shifts:?}");
        }
    }
}

#[test]
fn a_field_result_reaches_over_paragraphs_and_lines() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    // Not justified: Word would stretch the line that ends in the break.
    let left = r#"<w:pPr><w:jc w:val="left"/></w:pPr>"#;
    let whole = field(&format!(
        "{}</w:p><w:p>{left}{}<w:r><w:br/></w:r>{}",
        text("あ"),
        text("い5う"),
        text("え7お")
    ));
    let shifts = omitted(
        &paragraph(&format!("{left}{whole}")),
        &["い", "5", "う", "え", "7", "お"],
    );
    assert!(shifts[1] > 1.0 && shifts[2] > shifts[1] + 1.0, "{shifts:?}");
    assert!(shifts[4] > 1.0 && shifts[5] > shifts[4] + 1.0, "{shifts:?}");
}

#[test]
fn marked_field_results_save_the_same_xml() {
    let body = format!(
        r#"<w:p><w:hyperlink w:anchor="mark">{}</w:hyperlink></w:p>{}"#,
        text("あ5い"),
        paragraph(&field(&text("う6え")))
    );
    let edited = |platform| {
        let _platform = RestorePlatform::after_setting(platform);
        let mut document = load(&body, FLAG, 11);
        assert!(document.paragraph(0).unwrap().runs[0].is_in_field_result());
        for (mode, flag) in [(15, FLAG), (11, "")] {
            assert_eq!(
                load(&body, flag, mode).paragraph(0).unwrap().runs[0].is_in_field_result(),
                platform == WordLayoutPlatform::Windows
            );
        }
        for (index, offset) in [(1, "う6え".len()), (0, "あ".len())] {
            assert!(document.split_paragraph_at(index, offset));
        }
        let saved = document.export_docx().unwrap();
        futures::executor::block_on(WordDocument::load(&saved, &Options::default()))
            .unwrap()
            .document_part
            .unwrap()
            .content
    };
    assert_eq!(
        edited(WordLayoutPlatform::Mac),
        edited(WordLayoutPlatform::Windows)
    );
}
