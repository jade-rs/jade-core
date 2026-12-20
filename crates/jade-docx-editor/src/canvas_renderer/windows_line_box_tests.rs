//! Line boxes of Windows Word paragraphs that mix font sizes or move text
//! off the baseline, as Word 16.0.19127.20936 lays them out.

use super::recording_host::recording_renderer;
use super::*;
use crate::word_document::WordDocument;
use jade_docx_layout::line_metrics::{
    set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
};

const TIMES: &str =
    r#"<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:cs="Times New Roman"/>"#;

fn run(text: &str, properties: &str) -> String {
    format!(
        r#"<w:r><w:rPr>{TIMES}<w:sz w:val="24"/>{properties}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#
    )
}

fn paragraph(line: u32, content: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{line}" w:lineRule="auto"/><w:rPr>{TIMES}<w:sz w:val="24"/></w:rPr></w:pPr>{content}</w:p>"#
    )
}

/// A package like the oracle's documents: a Letter section without a
/// document grid, saved in Word 2013 mode.
fn build_docx(body: &str) -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const TYPES: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let content_types = format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{TYPES}.document.main+xml"/><Override PartName="/word/settings.xml" ContentType="{TYPES}.settings+xml"/></Types>"#
    );
    let package_rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{RELS}/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let document_rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{RELS}/settings" Target="settings.xml"/></Relationships>"#
    );
    let document = format!(
        r#"<w:document xmlns:w="{W}"><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let settings = format!(
        r#"<w:settings xmlns:w="{W}"><w:compat><w:useFELayout/><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#
    );
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        for (path, content) in [
            ("[Content_Types].xml", &content_types),
            ("_rels/.rels", &package_rels),
            ("word/_rels/document.xml.rels", &document_rels),
            ("word/document.xml", &document),
            ("word/settings.xml", &settings),
        ] {
            zip.start_file(path, SimpleFileOptions::default())
                .expect("start entry");
            zip.write_all(content.as_bytes()).expect("write entry");
        }
        zip.finish().expect("finish package");
    }
    cursor.into_inner()
}

/// Top of the first line of every paragraph, in points.
fn paragraph_tops(body: &str, platform: WordLayoutPlatform) -> Vec<f64> {
    first_lines(body, platform, |line| line.absolute_top)
}

/// A value of the first line of every paragraph, in points.
fn first_lines(
    body: &str,
    platform: WordLayoutPlatform,
    value: fn(&SelectionLineLayout) -> f64,
) -> Vec<f64> {
    let saved = word_layout_platform();
    set_word_layout_platform(platform);
    let data = build_docx(body);
    let options = Options {
        show_formatting_marks: false,
        ..Options::default()
    };
    let doc = futures::executor::block_on(WordDocument::load(&data, &options)).expect("load");
    let mut renderer = recording_renderer();
    renderer
        .render(doc.document.as_ref().expect("document"), &options)
        .expect("render");
    let tops = renderer
        .selection
        .paragraphs()
        .iter()
        .map(|paragraph| value(&paragraph.lines[0]) * 72.0 / 96.0)
        .collect();
    set_word_layout_platform(saved);
    tops
}

fn heights(body: &str) -> Vec<f64> {
    paragraph_tops(body, WordLayoutPlatform::Windows)
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .collect()
}

/// A 12pt line after a 36pt one in the same paragraph is 13.8pt tall, not
/// the 41.4pt of the paragraph's tallest run
/// (`word-windows-feature-character-mixed-sizes`).
#[test]
fn windows_auto_lines_take_the_fonts_set_on_them() {
    let big = r#"<w:sz w:val="72"/>"#;
    let mixed = format!(
        "{}<w:r><w:br/></w:r>{}<w:r><w:br/></w:r>{}",
        run("Large", big),
        run("small", ""),
        run("small again", "")
    );
    let body = format!(
        "{}{}{}{}",
        paragraph(240, &mixed),
        paragraph(240, &run("Plain", "")),
        paragraph(360, &mixed),
        paragraph(240, &run("Plain", ""))
    );
    let heights = heights(&body);
    assert!(
        (heights[0] - (41.4 + 2.0 * 13.8)).abs() < 0.1,
        "{heights:?}"
    );
    assert!((heights[1] - 13.8).abs() < 0.1, "{heights:?}");
    assert!(
        (heights[2] - 1.5 * (41.4 + 2.0 * 13.8)).abs() < 0.1,
        "{heights:?}"
    );
}

/// `w:position` grows a line by what leaves the unshifted box, keeps the
/// baseline inside the line, and is not scaled by the line multiple
/// (probe-pos-whole-line, probe-pos-line-rules: 23.2pt, 14.6pt, 39.6pt).
#[test]
fn windows_positioned_text_grows_the_line_outside_the_multiple() {
    let raised = r#"<w:position w:val="24"/>"#;
    let lowered = r#"<w:position w:val="-24"/>"#;
    let plain = paragraph(240, &run("Plain", ""));
    let body = format!(
        "{plain}{}{}{}{}{plain}",
        paragraph(240, &run("Raised", raised)),
        paragraph(240, &run("Lowered", lowered)),
        paragraph(
            480,
            &format!("{}{}", run("Raised ", raised), run("plain", ""))
        ),
        paragraph(
            480,
            &format!("{}{}", run("Lowered ", lowered), run("plain", ""))
        ),
    );
    let heights = heights(&body);
    let single = heights[0];
    assert!((single - 13.8).abs() < 0.1, "{heights:?}");
    // Times New Roman 12pt: 11.2pt above the baseline, 2.6pt below.
    assert!(
        (heights[1] - (single + 12.0 - 2.6)).abs() < 0.15,
        "{heights:?}"
    );
    assert!((heights[2] - (12.0 + 2.6)).abs() < 0.15, "{heights:?}");
    assert!(
        (heights[3] - (2.0 * single + 12.0)).abs() < 0.15,
        "{heights:?}"
    );
    assert!(
        (heights[4] - (2.0 * single + 12.0)).abs() < 0.15,
        "{heights:?}"
    );
}

/// Word for Mac keeps its own line box: the raised text adds its whole
/// shift to the line.
#[test]
fn mac_lines_do_not_take_the_windows_positioned_box() {
    let raised = r#"<w:position w:val="24"/>"#;
    let body = format!(
        "{}{}{}",
        paragraph(240, &run("Raised", raised)),
        paragraph(240, &run("Plain", "")),
        paragraph(240, &run("Plain", ""))
    );
    let mac = paragraph_tops(&body, WordLayoutPlatform::Mac);
    let windows = paragraph_tops(&body, WordLayoutPlatform::Windows);
    assert!((mac[1] - mac[0] - (13.8 + 12.0)).abs() < 0.1, "{mac:?}");
    assert!(
        (windows[1] - windows[0] - (13.8 + 12.0 - 2.6)).abs() < 0.15,
        "{windows:?}"
    );
}

#[test]
fn visible_text_scan_agrees_with_unicode_white_space() {
    let mut samples: Vec<String> = (0u32..0x3100)
        .chain(0xfe00..0xff10)
        .filter_map(char::from_u32)
        .flat_map(|ch| [ch.to_string(), format!(" {ch}"), format!("\u{3000}{ch}\t")])
        .collect();
    samples.extend(["", " \t\r\n", "\u{3000}\u{a0}", "漢", " 漢", "\u{2003}a"].map(String::from));
    for text in samples {
        assert_eq!(
            super::text_has_visible_char(&text),
            text.chars().any(|ch| !ch.is_whitespace()),
            "{text:?}"
        );
    }
}

/// A line of nothing but small capitals keeps the baseline of the run's own
/// size: 13.8pt below the 12pt line before it, like the plain line after it
/// (probe-sc-line-height). Word for Mac sets it by the reduced capitals.
#[test]
fn windows_small_capitals_keep_the_baseline_of_the_runs_size() {
    let small_caps = "<w:smallCaps/>";
    let body = format!(
        "{}{}{}{}",
        paragraph(240, &run("Plain line", "")),
        paragraph(240, &run("lower only", small_caps)),
        paragraph(240, &run("lower only", small_caps)),
        paragraph(240, &run("Plain line", "")),
    );
    let steps = |platform| {
        first_lines(&body, platform, |line| line.baseline)
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .collect::<Vec<_>>()
    };
    let windows = steps(WordLayoutPlatform::Windows);
    for step in &windows {
        assert!((step - 13.8).abs() < 0.05, "{windows:?}");
    }
    let mac = steps(WordLayoutPlatform::Mac);
    assert!(mac[0] < 13.0, "{mac:?}");
}
