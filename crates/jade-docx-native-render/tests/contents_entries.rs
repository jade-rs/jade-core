//! Entries of a table of contents the engine makes, as they are laid out: the
//! heading's text starts at the stop after its number, and the page number ends
//! at the right stop on the entry's last line, however many lines it wraps to.

mod common;

use std::io::Write;

use common::open_bytes;
use jade_docx_editor::document::TocOptions;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// An A4 page of `headings`, numbered by a level with `suffix`.
fn package(headings: &[&str], suffix: &str, level_text: &str) -> Vec<u8> {
    let body: String = headings
        .iter()
        .map(|heading| {
            format!(
                r#"<w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t>{heading}</w:t></w:r></w:p>"#
            )
        })
        .collect();
    let content = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{content}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="{content}.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="{content}.numbering+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{R}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="{R}/numbering" Target="numbering.xml"/></Relationships>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{W}"><w:body><w:p/>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1985" w:right="1701" w:bottom="1701" w:left="1701" w:header="851" w:footer="992" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            ),
        ),
        (
            "word/styles.xml",
            format!(
                r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="ＭＳ 明朝"/><w:sz w:val="21"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="a"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="1"><w:name w:val="heading 1"/><w:basedOn w:val="a"/><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:outlineLvl w:val="0"/></w:pPr></w:style></w:styles>"#
            ),
        ),
        (
            "word/numbering.xml",
            format!(
                r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/>{suffix}<w:lvlText w:val="{level_text}"/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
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

/// The laid-out lines of the first `entries` paragraphs of a table of contents
/// put before `headings`: each line's glyphs with their left and right edges in
/// twips from the page's edge.
fn entry_lines(
    headings: &[&str],
    suffix: &str,
    level_text: &str,
) -> Vec<Vec<Vec<(String, f64, f64)>>> {
    let bytes = package(headings, suffix, level_text);
    let mut document =
        futures::executor::block_on(WordDocument::load(&bytes, &Default::default())).unwrap();
    document
        .insert_table_of_contents(0, &TocOptions::headings(1, 3))
        .unwrap();
    let mut view = open_bytes(&document.export_docx().unwrap());
    let snapshot = view.capture_full_layout_debug().unwrap();
    let mut entries = vec![Vec::new(); headings.len()];
    for line in snapshot.body_lines {
        let Some(entry) = line
            .paragraph
            .checked_sub(1)
            .and_then(|at| entries.get_mut(at))
        else {
            continue;
        };
        entry.push(
            line.fragments
                .iter()
                .flat_map(|fragment| {
                    fragment.glyphs.iter().map(|glyph| {
                        let left = fragment.x + glyph.x - 2.0 * line.report_x_offset;
                        (glyph.text.clone(), left * 15.0, (left + glyph.width) * 15.0)
                    })
                })
                .filter(|(text, ..)| !text.chars().all(char::is_control))
                .collect(),
        );
    }
    entries
}

const HEADINGS: [&str; 5] = [
    "総則",
    // Three lines, the last ending in kana, a mark and a word.
    "受託者は、委託者が別に定める仕様書に従って業務を実施し、期日までに成果物を納入しなければならず、これに違反した場合には委託者は何らの催告なしに直ちに本契約を解除することができる",
    "受託者は、委託者が別に定める仕様書に従って業務を実施し、期日までに成果物を納入しなければならず、これに違反した場合には委託者は何らの催告なしに直ちに本契約を解除するものとする。",
    "受託者は、委託者が別に定めるspecificationに従って業務を実施し、期日までに成果物を納入しなければならず、これに違反した場合には委託者は催告なしに直ちに本契約を解除しなければならないagreementとする",
    "雑則",
];

#[test]
fn a_page_number_ends_at_the_right_stop_of_the_last_line() {
    for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
        set_word_layout_platform(platform);
        for (suffix, level_text) in [("", "%1."), (r#"<w:suff w:val="nothing"/>"#, "%1.\u{3000}")] {
            let entries = entry_lines(&HEADINGS, suffix, level_text);
            for (heading, lines) in HEADINGS.iter().zip(&entries) {
                let expected = if heading.chars().count() < 5 { 1 } else { 3 };
                assert_eq!(lines.len(), expected, "{platform:?} {heading}");
                let last = lines.last().unwrap();
                let (number, _, right) = last.last().unwrap();
                assert_eq!(number, "1", "{platform:?} {heading}");
                assert!(last.len() > 1, "{platform:?} {heading}: the number alone");
                // The stop is 8494 twips from the margin, at 1701.
                assert!(
                    (right - 1701.0 - 8494.0).abs() < 5.0,
                    "{platform:?} {heading}: ends at {right}"
                );
            }
        }
    }
    set_word_layout_platform(WordLayoutPlatform::Windows);
}

#[test]
fn a_headings_text_is_apart_from_its_number() {
    for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
        set_word_layout_platform(platform);
        for (suffix, level_text) in [("", "%1."), (r#"<w:suff w:val="nothing"/>"#, "%1.\u{3000}")] {
            let entries = entry_lines(&HEADINGS, suffix, level_text);
            for (heading, lines) in HEADINGS.iter().zip(&entries) {
                let dot = lines[0].iter().position(|(text, ..)| text == ".").unwrap();
                let first = lines[0][dot + 1..]
                    .iter()
                    .find(|(text, ..)| text != "\u{3000}")
                    .unwrap();
                assert!(heading.starts_with(&first.0), "{platform:?} {heading}");
                let gap = first.1 - lines[0][dot].2;
                if suffix.is_empty() {
                    // The stop two characters in, which clears the number.
                    assert!(
                        (first.1 - 1701.0 - 420.0).abs() < 5.0,
                        "{platform:?} {heading}: starts at {}",
                        first.1
                    );
                    assert!(gap > 0.0, "{platform:?} {heading}");
                } else {
                    assert!((gap - 210.0).abs() < 5.0, "{platform:?} {heading}: {gap}");
                }
            }
        }
    }
    set_word_layout_platform(WordLayoutPlatform::Windows);
}
