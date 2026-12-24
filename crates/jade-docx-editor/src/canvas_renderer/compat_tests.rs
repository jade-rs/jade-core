//! Legacy layout options of `w:compat` the renderer honours.

use super::recording_host::recording_renderer;
use super::*;
use jade_docx_layout::line_metrics::{
    set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
};
use jade_docx_reader::settings::CompatOptions;
use jade_painter::recording::Op;

fn run(text: &str, properties: Option<RunProperties>) -> Run {
    Run {
        text: text.into(),
        properties,
        image: None,
        text_box: None,
        math: None,
        field: None,
        hyperlink: None,
        node_id: None,
        text_node_id: None,
        text_controls: None,
        revision_node_id: None,
        comment_reference_ids: Vec::new(),
        footnote_reference_ids: Vec::new(),
        endnote_reference_ids: Vec::new(),
        note_separator: None,
        has_footnote_ref: false,
        has_endnote_ref: false,
        revision: None,
    }
}

fn document(paragraph: Paragraph, options: &[&str]) -> Document {
    Document {
        body: Some(Body {
            elements: vec![BodyElement::from_paragraph(paragraph)],
        }),
        compat: CompatOptions {
            settings: Vec::new(),
            options: options
                .iter()
                .map(|name| (name.to_string(), true))
                .collect(),
        },
        ..Document::default()
    }
}

fn ops(document: &Document) -> Vec<Op> {
    let mut renderer = recording_renderer();
    renderer.render(document, &Options::default()).unwrap();
    renderer.host.painter().inner().ops()
}

/// x of the first glyph drawn as `text`.
fn glyph_x(ops: &[Op], text: &str) -> f64 {
    ops.iter()
        .find_map(|op| match op {
            Op::FillText(value, x, _) if value == text => Some(*x),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {text}"))
}

#[test]
fn a_justified_line_ending_in_a_manual_break_is_spread_unless_the_document_says_not_to() {
    let paragraph = Paragraph {
        runs: vec![run("aa bb\ncc", None)],
        properties: Some(ParagraphProperties {
            alignment: Some("both".into()),
            ..ParagraphProperties::default()
        }),
        node_id: None,
        comment_ranges: Vec::new(),
        comment_markers: Vec::new(),
    };
    let spread = glyph_x(&ops(&document(paragraph.clone(), &[])), "b");
    let kept = glyph_x(&ops(&document(paragraph, &["doNotExpandShiftReturn"])), "b");
    assert!(spread > kept + 100.0, "spread {spread} vs kept {kept}");
}

/// The right end of the underline under `text`'s line.
fn underline_end(ops: &[Op]) -> f64 {
    let mut stroking = false;
    let mut end: f64 = 0.0;
    let mut points = Vec::new();
    for op in ops {
        match op {
            Op::SetStrokeStyle(color) => stroking = color.eq_ignore_ascii_case("#ff0000"),
            Op::MoveTo(x, _) | Op::LineTo(x, _) if stroking => points.push(*x),
            Op::Stroke if stroking => {
                end = points.iter().copied().fold(end, f64::max);
                points.clear();
            }
            _ => {}
        }
    }
    end
}

#[test]
fn trailing_spaces_are_underlined_only_under_ul_trail_space() {
    let underlined = RunProperties {
        font_family: Some("Recording Test".into()),
        underline: Some(true),
        underline_color: Some("#ff0000".into()),
        ..RunProperties::default()
    };
    let paragraph = Paragraph {
        runs: vec![run("ab   ", Some(underlined))],
        properties: None,
        node_id: None,
        comment_ranges: Vec::new(),
        comment_markers: Vec::new(),
    };
    let start = glyph_x(&ops(&document(paragraph.clone(), &[])), "a");
    let without = underline_end(&ops(&document(paragraph.clone(), &[]))) - start;
    let with = underline_end(&ops(&document(paragraph, &["ulTrailSpace"]))) - start;
    assert!(
        (without - 20.0).abs() < 0.5,
        "only the ink is underlined: {without}"
    );
    assert!((with - 50.0).abs() < 0.5, "the spaces are too: {with}");
}

/// y of the first glyph drawn as `text`.
fn glyph_y(ops: &[Op], text: &str) -> f64 {
    ops.iter()
        .find_map(|op| match op {
            Op::FillText(value, _, y) if value == text => Some(*y),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {text}"))
}

/// Two MS Mincho paragraphs, the first underlined with `kind`: how far the
/// second one's baseline sits below the first's.
fn underlined_pitch(kind: &str, options: &[&str]) -> f64 {
    let mincho = |underline: Option<&str>| RunProperties {
        font_size: Some(10.5),
        fonts: Some(jade_docx_reader::document::RunFonts {
            ascii: Some("ＭＳ 明朝".into()),
            h_ansi: Some("ＭＳ 明朝".into()),
            east_asia: Some("ＭＳ 明朝".into()),
            ..Default::default()
        }),
        underline: underline.map(|_| true),
        underline_kind: underline.map(Into::into),
        ..RunProperties::default()
    };
    let paragraph = |text: &str, underline: Option<&str>| Paragraph {
        runs: vec![run(text, Some(mincho(underline)))],
        properties: None,
        node_id: None,
        comment_ranges: Vec::new(),
        comment_markers: Vec::new(),
    };
    let mut document = document(paragraph("横浜", Some(kind)), options);
    document.east_asian_line_breaking.use_east_asian_layout = true;
    document
        .body
        .as_mut()
        .unwrap()
        .elements
        .push(BodyElement::from_paragraph(paragraph("市税", None)));
    let ops = ops(&document);
    glyph_y(&ops, "市") - glyph_y(&ops, "横")
}

#[test]
fn space_for_ul_deepens_only_a_line_whose_underline_leaves_its_descent() {
    let plain = underlined_pitch("single", &[]);
    // A single rule fits in MS Mincho's descent: Word keeps `yokohama_page1`'s
    // underlined lines at the 13.5pt pitch of the others.
    assert!(
        (underlined_pitch("single", &["spaceForUL"]) - plain).abs() < 0.01,
        "single underline"
    );
    // A double one does not, and the line grows to hold it.
    let double = underlined_pitch("double", &[]);
    assert!((double - plain).abs() < 0.01, "no room without spaceForUL");
    let spaced = underlined_pitch("double", &["spaceForUL"]);
    let font_px = 10.5 * 96.0 / 72.0;
    let descent_px = 74.0 / 256.0 * font_px;
    let expected =
        jade_docx_layout::line_metrics::underline_depth_px(font_px, Some("double")) - descent_px;
    assert!(expected > 0.5, "{expected}");
    assert!(
        (spaced - plain - expected).abs() < 0.6,
        "plain {plain}, spaced {spaced}, expected +{expected}"
    );
}

/// Renders `body_xml`, with `doNotUseHTMLParagraphAutoSpacing` when `fixed`,
/// and returns the baseline of every glyph drawn as one of `marks`.
fn auto_spacing_baselines(body_xml: &str, fixed: bool, marks: &[&str]) -> Vec<f64> {
    let data = super::section_tests::build_docx_with_body(body_xml);
    let word_doc = futures::executor::block_on(crate::word_document::WordDocument::load(
        &data,
        &Options::default(),
    ))
    .expect("load");
    let mut document = word_doc
        .document
        .as_ref()
        .expect("document")
        .as_ref()
        .clone();
    if fixed {
        document
            .compat
            .options
            .push(("doNotUseHTMLParagraphAutoSpacing".into(), true));
    }
    let ops = ops(&document);
    marks.iter().map(|mark| glyph_y(&ops, mark)).collect()
}

/// Restores the thread's platform when a test that set another one ends.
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

const AUTO_SPACING: &str =
    r#"<w:spacing w:before="100" w:beforeAutospacing="1" w:after="100" w:afterAutospacing="1"/>"#;

#[test]
fn html_auto_spacing_leaves_no_space_between_list_items() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let item = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>{AUTO_SPACING}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let plain = |text: &str| {
        format!(r#"<w:p><w:pPr>{AUTO_SPACING}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
    };
    let body = [plain("A"), item("B"), item("C"), plain("D"), plain("E")].concat();
    let html = auto_spacing_baselines(&body, false, &["A", "B", "C", "D", "E"]);
    let fixed = auto_spacing_baselines(&body, true, &["A", "B", "C", "D", "E"]);
    let auto_px = 14.0 * 96.0 / 72.0;
    let line = html[4] - html[3] - auto_px;
    // Between two list items the auto spacing goes, as between HTML <li>s…
    assert!((html[2] - html[1] - line).abs() < 0.5, "{html:?}");
    // …but the list keeps it above and below, as other paragraphs do.
    assert!((html[1] - html[0] - line - auto_px).abs() < 0.5, "{html:?}");
    assert!((html[3] - html[2] - line - auto_px).abs() < 0.5, "{html:?}");
    // doNotUseHTMLParagraphAutoSpacing takes the 5pt beside the flags and adds
    // the space after one paragraph to the space before the next.
    assert!(
        (fixed[2] - fixed[1] - line - 10.0 * 96.0 / 72.0).abs() < 0.5,
        "{fixed:?}"
    );
}

#[test]
fn html_auto_spacing_drops_at_the_top_and_bottom_of_a_table_cell() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let cell_paragraph = |text: &str| {
        format!(r#"<w:p><w:pPr>{AUTO_SPACING}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
    };
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr>{}{}</w:tc></w:tr></w:tbl><w:p><w:r><w:t>Z</w:t></w:r></w:p>"#,
        cell_paragraph("P"),
        cell_paragraph("Q")
    );
    let html = auto_spacing_baselines(&body, false, &["P", "Q", "Z"]);
    let fixed = auto_spacing_baselines(&body, true, &["P", "Q", "Z"]);
    // Word for Mac 16.114 leaves only the 14pt between the two paragraphs.
    // With doNotUseHTMLParagraphAutoSpacing the numbers count: 5pt above the
    // first, 10pt between the two and 5pt below the last.
    let shifts_pt = [0, 1, 2].map(|index| (fixed[index] - html[index]) * 72.0 / 96.0);
    for (shift, expected) in shifts_pt.into_iter().zip([5.0, 1.0, 6.0]) {
        assert!((shift - expected).abs() < 0.3, "{html:?} vs {fixed:?}");
    }
}

/// Word for Windows 16.0.19127.20936 with `doNotUseHTMLParagraphAutoSpacing`:
/// the space after a paragraph and the space before the next one add up, and
/// the auto flags give way to the numbers beside them, 0 when there are none.
/// Word for Mac 16.114 does the same.
#[test]
fn paragraph_spacing_adds_up_without_html_auto_spacing() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Windows);
    let paragraph = |text: &str, spacing: &str| {
        format!(r#"<w:p><w:pPr><w:spacing {spacing}/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
    };
    let paragraphs = [
        paragraph("P", r#"w:before="0" w:after="300""#),
        paragraph("Q", r#"w:before="150" w:after="0""#),
        paragraph(
            "R",
            r#"w:before="450" w:beforeAutospacing="1" w:after="0" w:afterAutospacing="1""#,
        ),
        paragraph("S", r#"w:beforeAutospacing="1" w:after="0""#),
        paragraph("T", r#"w:before="0" w:after="0""#),
    ]
    .concat();
    let cell = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr>{paragraphs}</w:tc></w:tr></w:tbl><w:p/>"#
    );
    let gaps = |body: &str, fixed: bool| {
        let y = auto_spacing_baselines(body, fixed, &["P", "Q", "R", "S", "T"]);
        let line = y[4] - y[3];
        [1, 2, 3]
            .map(|index| ((y[index] - y[index - 1] - line) * 72.0 / 96.0 * 10.0).round() / 10.0)
    };
    for body in [&paragraphs, &cell] {
        assert_eq!(gaps(body, false), [15.0, 14.0, 14.0]);
        assert_eq!(gaps(body, true), [22.5, 22.5, 0.0]);
        assert_eq!(gaps(body, false), [15.0, 14.0, 14.0]);
    }
    set_word_layout_platform(WordLayoutPlatform::Mac);
    assert_eq!(gaps(&paragraphs, false), [15.0, 14.0, 14.0]);
    assert_eq!(gaps(&paragraphs, true), [22.5, 22.5, 0.0]);
}

/// The baselines, in points, of the glyphs drawn as `marks` when Word for
/// Windows lays `body_xml` out with the legacy switch `option`.
fn legacy_option_baselines(body_xml: &str, option: &str, mode: u32, marks: &[&str]) -> Vec<f64> {
    let data = super::section_tests::build_docx_with_body(body_xml);
    let word_doc = futures::executor::block_on(crate::word_document::WordDocument::load(
        &data,
        &Options::default(),
    ))
    .expect("load");
    let mut document = word_doc
        .document
        .as_ref()
        .expect("document")
        .as_ref()
        .clone();
    document.compat.options.push((option.into(), true));
    document.east_asian_line_breaking.compatibility_mode = Some(mode);
    let ops = ops(&document);
    marks
        .iter()
        .map(|mark| (glyph_y(&ops, mark) * 7.5).round() / 10.0)
        .collect()
}

/// Word for Windows 16.0.19127.20936 with `splitPgBreakAndParaMark`: the mark
/// after a paragraph's last page break is an empty line of the new page.
#[test]
fn windows_split_page_break_leaves_the_paragraph_mark_on_the_new_page() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Windows);
    let spacing = r#"<w:pPr><w:spacing w:before="0" w:after="200"/></w:pPr>"#;
    let body = format!(
        r#"<w:p>{spacing}<w:r><w:t>P</w:t></w:r></w:p><w:p>{spacing}<w:r><w:t>Q</w:t><w:br w:type="page"/></w:r></w:p><w:p>{spacing}<w:r><w:t>R</w:t></w:r></w:p><w:p>{spacing}<w:r><w:br w:type="page"/><w:t>S</w:t></w:r></w:p>"#
    );
    let marks = ["P", "Q", "R", "S"];
    let plain = legacy_option_baselines(&body, "otherOption", 14, &marks);
    let split = legacy_option_baselines(&body, "splitPgBreakAndParaMark", 14, &marks);
    let pitch = plain[1] - plain[0];
    assert_eq!(split[..2], plain[..2]);
    assert!(
        (split[2] - plain[2] - pitch).abs() < 0.2,
        "{plain:?} {split:?}"
    );
    // Text after the break is not a lone mark.
    assert_eq!(split[3], plain[3]);
    assert_eq!(
        legacy_option_baselines(&body, "splitPgBreakAndParaMark", 15, &marks),
        plain
    );
}

/// Word for Windows 16.0.19127.20936 with `allowSpaceOfSameStyleInTable`:
/// contextual spacing drops nothing in a table cell, only outside tables.
#[test]
fn windows_allowed_same_style_space_stays_in_table_cells() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Windows);
    let paragraph = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:spacing w:before="200" w:after="200"/><w:contextualSpacing/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let body = format!(
        r#"{}{}<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr>{}{}</w:tc></w:tr></w:tbl><w:p/>"#,
        paragraph("P"),
        paragraph("Q"),
        paragraph("R"),
        paragraph("S")
    );
    let gaps = |option: &str, mode| {
        let y = legacy_option_baselines(&body, option, mode, &["P", "Q", "R", "S"]);
        let line = y[1] - y[0];
        [y[2] - y[1] - line, y[3] - y[2] - line].map(f64::round)
    };
    assert_eq!(gaps("otherOption", 14), [0.0, 0.0]);
    assert_eq!(gaps("allowSpaceOfSameStyleInTable", 14), [10.0, 10.0]);
    assert_eq!(gaps("allowSpaceOfSameStyleInTable", 15), [0.0, 0.0]);
}

/// Where `marks` are painted, with tracked changes applied or, for `original`,
/// undone. A list is `w:numId` 1.
fn revision_view_positions(body_xml: &str, original: bool, marks: &[&str]) -> Vec<(f64, f64)> {
    let data = super::section_tests::build_docx_with_body(body_xml);
    let word_doc = futures::executor::block_on(crate::word_document::WordDocument::load(
        &data,
        &Options::default(),
    ))
    .expect("load");
    let mut renderer = recording_renderer();
    let options = Options {
        render_original: original,
        render_changes: false,
        ..Options::default()
    };
    renderer
        .render(word_doc.document.as_ref().expect("document"), &options)
        .expect("render");
    let ops = renderer.host.painter().inner().ops();
    marks
        .iter()
        .map(|mark| (glyph_x(&ops, mark).round(), glyph_y(&ops, mark)))
        .collect()
}

/// Word for Windows 16.0.19127.20936 gives paragraphs joined by a removed
/// mark the properties of the one whose mark remains.
#[test]
fn windows_paragraphs_joined_by_a_removed_mark_take_the_remaining_marks_properties() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Windows);
    let paragraph = |text: &str, properties: &str| {
        format!("<w:p><w:pPr>{properties}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
    };
    let gone = |text: &str, mark: &str| {
        paragraph(
            text,
            &format!(
                r#"<w:spacing w:before="600" w:after="600"/><w:ind w:left="2880"/><w:rPr><w:{mark} w:id="1" w:author="A"/></w:rPr>"#
            ),
        )
    };
    let table = r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:ind w:left="1440"/></w:pPr><w:r><w:t>R</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let kept = r#"<w:spacing w:before="300" w:after="0"/><w:ind w:left="1440"/>"#;
    let top = paragraph("P", "");
    let left = revision_view_positions(&top, false, &["P"])[0].0;
    for (mark, original) in [("del", false), ("ins", true)] {
        let joined = format!("{top}{}{}", gone("Q", mark), paragraph("R", kept));
        let alone = format!("{top}{}", paragraph("Q", kept));
        assert_eq!(
            revision_view_positions(&joined, original, &["Q"]),
            revision_view_positions(&alone, original, &["Q"]),
            "{mark}"
        );
        // Before a table, and before a paragraph that starts a page, the
        // group stays apart with the properties of what follows.
        for next in [
            table.to_string(),
            paragraph("R", r#"<w:pageBreakBefore/><w:ind w:left="1440"/>"#),
        ] {
            let body = format!("{top}{}{next}<w:p/>", gone("Q", mark));
            let at = revision_view_positions(&body, original, &["P", "Q", "R"]);
            let pitch = revision_view_positions(
                &format!("{top}{}", paragraph("Q", "")),
                original,
                &["P", "Q"],
            );
            assert_eq!(at[1].0, left + 96.0, "{mark}");
            assert_eq!(at[1].1, pitch[1].1, "{mark}");
        }
    }
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let joined = format!("{top}{}{}", gone("Q", "del"), paragraph("R", kept));
    assert_eq!(
        revision_view_positions(&joined, false, &["Q"])[0].0,
        left + 192.0
    );
}

/// Word for Windows 16.0.19127.20936 shows the original document with the
/// formatting it had before its tracked formatting changes.
#[test]
fn windows_original_view_undoes_formatting_changes() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Windows);
    let body = r#"<w:p><w:r><w:t>P</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="600"/><w:ind w:left="2880"/><w:pPrChange w:id="1" w:author="A"><w:pPr><w:ind w:left="1440"/></w:pPr></w:pPrChange></w:pPr><w:r><w:rPr><w:sz w:val="72"/><w:rPrChange w:id="2" w:author="A"><w:rPr/></w:rPrChange></w:rPr><w:t>Q</w:t></w:r><w:r><w:t>R</w:t></w:r></w:p>"#;
    let plain = r#"<w:p><w:r><w:t>P</w:t></w:r></w:p><w:p><w:pPr><w:ind w:left="1440"/></w:pPr><w:r><w:t>Q</w:t></w:r><w:r><w:t>R</w:t></w:r></w:p>"#;
    let marks = ["P", "Q", "R"];
    let expected = revision_view_positions(plain, true, &marks);
    assert_eq!(revision_view_positions(body, true, &marks), expected);
    assert_ne!(revision_view_positions(body, false, &marks), expected);
    set_word_layout_platform(WordLayoutPlatform::Mac);
    assert_eq!(
        revision_view_positions(body, true, &marks),
        revision_view_positions(body, false, &marks)
    );
}

/// A list item whose text is deleted keeps its number in the original view of
/// Word for Windows 16.0.19127.20936; applied, the deletion takes it away.
#[test]
fn windows_original_view_numbers_a_deleted_list_item() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Windows);
    let item = |content: &str, mark: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>{mark}</w:pPr>{content}</w:p>"#
        )
    };
    let body = [
        item("<w:r><w:t>P</w:t></w:r>", ""),
        item(
            r#"<w:del w:id="1" w:author="A"><w:r><w:delText>Q</w:delText></w:r></w:del>"#,
            r#"<w:rPr><w:del w:id="2" w:author="A"/></w:rPr>"#,
        ),
        item("<w:r><w:t>R</w:t></w:r>", ""),
    ]
    .concat();
    let document = jade_docx_reader::DocumentParser::new()
        .parse_document_xml(&format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
        ))
        .expect("document");
    let numbering = NumberingPart::from_xml(
        r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#,
    )
    .expect("numbering");
    let document = Rc::new(document);
    let labels = |original: bool| {
        let mut renderer = recording_renderer();
        let options = Options {
            render_original: original,
            render_changes: false,
            ..Options::default()
        };
        renderer
            .render_with_numbering_rc(
                Rc::clone(&document),
                &options,
                Some(&numbering),
                None,
                None,
                None,
            )
            .expect("render");
        renderer
            .host
            .painter()
            .inner()
            .ops()
            .into_iter()
            .filter_map(|op| match op {
                Op::FillText(text, _, _) => Some(text),
                _ => None,
            })
            .collect::<String>()
            .replace(['\t', ' ', '\u{21b5}'], "")
    };
    assert_eq!(labels(true), "1.P2.Q3.R");
    assert_eq!(labels(false), "1.P2.R");
}

/// Character borders are drawn in table cells too, in their line style.
#[test]
fn a_character_border_in_a_table_cell_is_drawn_in_its_line_style() {
    let fills = |style: &str| {
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p><w:r><w:rPr><w:bdr w:val="{style}" w:sz="12" w:space="0" w:color="00FF00"/></w:rPr><w:t>boxed</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#
        );
        let data = super::section_tests::build_docx_with_body(&body);
        let word_doc = futures::executor::block_on(crate::word_document::WordDocument::load(
            &data,
            &Options::default(),
        ))
        .expect("load");
        let ops = ops(word_doc.document.as_ref().expect("document"));
        let mut green = false;
        ops.iter()
            .filter(|op| {
                if let Op::SetFillStyle(color) = op {
                    green = color.eq_ignore_ascii_case("#00ff00");
                }
                green && matches!(op, Op::FillRect(..))
            })
            .count()
    };
    assert_eq!(fills("single"), 4);
    assert_eq!(fills("double"), 8);
}

/// The baselines, in points, of the glyphs Word for Mac draws as `marks` when
/// it lays `body_xml` out.
fn mac_baselines(body_xml: &str, marks: &[&str]) -> Vec<f64> {
    auto_spacing_baselines(body_xml, false, marks)
        .iter()
        .map(|y| (y * 7.5).round() / 10.0)
        .collect()
}

fn times_12pt(text: &str, paragraph: &str) -> String {
    format!(
        r#"<w:p><w:pPr>{paragraph}</w:pPr><w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="24"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
    )
}

const GRIDLESS_SECTION: &str = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>"#;

/// Word for Mac 16.114 starts a document whose first paragraph has
/// `w:beforeAutospacing` at the top of the body.
#[test]
fn mac_document_opens_without_auto_space_before() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let top = |spacing: &str| {
        let body = format!("{}{GRIDLESS_SECTION}", times_12pt("A", spacing));
        mac_baselines(&body, &["A"])[0]
    };
    assert_eq!(top(AUTO_SPACING), top(""));
    assert!((top(r#"<w:spacing w:before="280"/>"#) - top("") - 14.0).abs() < 0.1);
}

/// Word for Mac 16.114 sizes a paragraph of blanks by its mark.
#[test]
fn mac_blank_paragraph_takes_its_marks_line() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let gap = |mark: &str, run: &str, blanks: &str| {
        let face = |properties: &str| format!("<w:rPr>{properties}</w:rPr>");
        let body = format!(
            r#"{}<w:p><w:pPr>{}</w:pPr><w:r>{}<w:t xml:space="preserve">{blanks}</w:t></w:r></w:p>{}{GRIDLESS_SECTION}"#,
            times_12pt("A", ""),
            face(mark),
            face(run),
            times_12pt("B", ""),
        );
        let y = mac_baselines(&body, &["A", "B"]);
        y[1] - y[0] - 13.8
    };
    let century =
        r#"<w:rFonts w:ascii="Century" w:hAnsi="Century" w:eastAsia="Century"/><w:sz w:val="21"/>"#;
    let mincho = r#"<w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/><w:sz w:val="21"/>"#;
    let gap_of = gap(century, mincho, "\u{3000}\u{3000}");
    assert!((gap_of - 12.6).abs() < 0.15, "{gap_of}");
    let calibri = |size: u32| {
        format!(r#"<w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="{size}"/>"#)
    };
    let gap_of = gap(&calibri(20), &calibri(48), " ");
    assert!((gap_of - 12.2).abs() < 0.15, "{gap_of}");
}

/// Word for Mac 16.114 takes what a line below single spacing loses from above
/// its text.
#[test]
fn mac_line_below_single_spacing_raises_its_text() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let baselines = |line: u32| {
        let spacing = format!(r#"<w:spacing w:line="{line}" w:lineRule="auto"/>"#);
        let body = format!(
            "{}{}{GRIDLESS_SECTION}",
            times_12pt("A", &spacing),
            times_12pt("B", &spacing)
        );
        mac_baselines(&body, &["A", "B"])
    };
    let (single, shrunk) = (baselines(240), baselines(180));
    let ascent = single[0] - 72.0;
    assert!(
        (shrunk[0] - 72.0 - 0.75 * ascent).abs() < 0.15,
        "{single:?} {shrunk:?}"
    );
    assert!((shrunk[1] - shrunk[0] - 0.75 * (single[1] - single[0])).abs() < 0.15);
    let in_cell = |line: u32| {
        let spacing = format!(r#"<w:pPr><w:spacing w:line="{line}" w:lineRule="auto"/></w:pPr>"#);
        let rows = table_row([("", "A"), ("", "")]).replace("<w:pPr></w:pPr>", &spacing);
        mac_baselines(
            &format!("{}{GRIDLESS_SECTION}", bordered_table(8, &rows)),
            &["A"],
        )[0]
    };
    assert!((in_cell(240) - in_cell(180) - 0.25 * ascent).abs() < 0.15);
}

/// A page break inside a table cell does not break its line.
#[test]
fn mac_table_cell_ignores_a_page_break() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let baseline = |control: &str| {
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p><w:r>{control}</w:r><w:r><w:t>A</w:t></w:r></w:p></w:tc></w:tr></w:tbl>{}"#,
            times_12pt("B", "")
        );
        mac_baselines(&body, &["A", "B"])
    };
    assert_eq!(baseline(r#"<w:br w:type="page"/>"#), baseline(""));
}

/// Word for Mac 16.114 keeps a table anchored to the page above the body when
/// no text comes before it.
#[test]
fn mac_page_anchored_table_may_start_above_the_body() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let baseline = |y: u32| {
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblpPr w:vertAnchor="page" w:horzAnchor="margin" w:tblpY="{y}"/><w:tblW w:w="3000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>{}{GRIDLESS_SECTION}"#,
            times_12pt("A", ""),
            times_12pt("B", "")
        );
        mac_baselines(&body, &["A"])[0]
    };
    assert!((baseline(1440) - baseline(1240) - 10.0).abs() < 0.1);
}

fn bordered_table(border_eighths: u32, rows: &str) -> String {
    let edge = |name: &str| {
        format!(r#"<w:{name} w:val="single" w:sz="{border_eighths}" w:space="0" w:color="auto"/>"#)
    };
    let edges = ["top", "left", "bottom", "right", "insideH", "insideV"]
        .map(edge)
        .concat();
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/><w:tblBorders>{edges}</w:tblBorders><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl>{}"#,
        times_12pt("Z", "")
    )
}

/// `cells` are each cell's `w:vMerge` element and text.
fn table_row(cells: [(&str, &str); 2]) -> String {
    let cells = cells
        .map(|(merge, text)| {
            format!(
                r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/>{merge}</w:tcPr>{}</w:tc>"#,
                times_12pt(text, "")
            )
        })
        .concat();
    format!(r#"<w:tr><w:trPr><w:trHeight w:val="600" w:hRule="exact"/></w:trPr>{cells}</w:tr>"#)
}

/// Word for Mac 16.114 draws a `w:sz="0"` single border without giving it room:
/// a 1pt border starts the text 1pt lower. The rows stay 30pt apart either way.
#[test]
fn mac_zero_width_border_takes_no_room() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let baselines = |border: u32| {
        let rows = [
            table_row([("", "A"), ("", "")]),
            table_row([("", "B"), ("", "")]),
        ]
        .concat();
        mac_baselines(&bordered_table(border, &rows), &["A", "B"])
    };
    let (hairline, one_point) = (baselines(0), baselines(8));
    assert!((one_point[0] - hairline[0] - 1.0).abs() < 0.1);
    for y in [&hairline, &one_point] {
        assert!((y[1] - y[0] - 30.0).abs() < 0.1, "{y:?}");
    }
}

/// A row Word for Mac 16.114 merges down in every cell keeps the height of its
/// bottom border.
#[test]
fn mac_row_merged_down_throughout_keeps_its_bottom_border() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let restart = r#"<w:vMerge w:val="restart"/>"#;
    let height = |merges: [&str; 2]| {
        let rows = [
            table_row([(merges[0], "A"), (merges[0], "")]),
            table_row([(merges[1], ""), (merges[1], "")]),
        ]
        .concat();
        let y = mac_baselines(&bordered_table(8, &rows), &["A", "Z"]);
        y[1] - y[0]
    };
    let (merged, plain) = (height([restart, "<w:vMerge/>"]), height(["", ""]));
    assert!((merged - plain).abs() < 0.1, "{merged} {plain}");
}

/// So does the row that ends such a merge, whose cells are all continuations.
#[test]
fn mac_row_of_continuations_adds_its_bottom_border_to_its_minimum() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let restart = r#"<w:vMerge w:val="restart"/>"#;
    let height = |merges: [&str; 2]| {
        let rows = [
            table_row([(merges[0], "A"), (merges[0], "")]),
            table_row([(merges[1], ""), (merges[1], "")]),
        ]
        .concat()
        .replace("exact", "atLeast");
        let y = mac_baselines(&bordered_table(8, &rows), &["A", "Z"]);
        y[1] - y[0]
    };
    let (merged, plain) = (height([restart, "<w:vMerge/>"]), height(["", ""]));
    assert!((merged - plain).abs() < 0.1, "{merged} {plain}");
}

/// Word for Mac 16.114 leaves a justified line without a space or an East
/// Asian gap to widen at its natural width, even where two runs meet.
#[test]
fn mac_justification_leaves_the_seam_of_two_runs_alone() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let body = format!(
        r#"<w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:t>H</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Q </w:t></w:r><w:r><w:t>{}</w:t></w:r></w:p>{GRIDLESS_SECTION}"#,
        "m".repeat(50)
    );
    let data = super::section_tests::build_docx_with_body(&body);
    let word_doc = futures::executor::block_on(crate::word_document::WordDocument::load(
        &data,
        &Options::default(),
    ))
    .expect("load");
    let ops = ops(word_doc.document.as_ref().expect("document"));
    let seam = glyph_x(&ops, "Q") - glyph_x(&ops, "H");
    assert!(seam < 20.0, "{seam}");
}

/// Word for Mac 16.114 hangs the ideographic spaces at the end of a justified
/// line: the text before them fills the line, however many there are.
#[test]
fn mac_justification_hangs_trailing_ideographic_spaces() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let gap = |spaces: usize| {
        let body = format!(
            r#"<w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:t>山川{}{}</w:t></w:r></w:p>{GRIDLESS_SECTION}"#,
            "\u{3000}".repeat(spaces),
            "m".repeat(50)
        );
        let data = super::section_tests::build_docx_with_body(&body);
        let word_doc = futures::executor::block_on(crate::word_document::WordDocument::load(
            &data,
            &Options::default(),
        ))
        .expect("load");
        let ops = ops(word_doc.document.as_ref().expect("document"));
        glyph_x(&ops, "川") - glyph_x(&ops, "山")
    };
    let (few, many) = (gap(2), gap(9));
    assert!(few > 100.0, "{few}");
    assert!((few - many).abs() < 0.1, "{few} {many}");
}

/// Word for Mac 16.114 keeps a line's spare height where it is whatever its
/// `w:textAlignment`.
#[test]
fn mac_text_alignment_leaves_uniform_text_in_place() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let baseline = |alignment: &str| {
        let body = format!(
            r#"<w:p><w:pPr><w:spacing w:line="480" w:lineRule="auto"/>{alignment}</w:pPr><w:r><w:t>Q</w:t></w:r></w:p>{GRIDLESS_SECTION}"#
        );
        let data = super::section_tests::build_docx_with_body(&body);
        let word_doc = futures::executor::block_on(crate::word_document::WordDocument::load(
            &data,
            &Options::default(),
        ))
        .expect("load");
        let ops = ops(word_doc.document.as_ref().expect("document"));
        glyph_y(&ops, "Q")
    };
    for value in ["top", "center", "baseline", "bottom"] {
        let aligned = baseline(&format!(r#"<w:textAlignment w:val="{value}"/>"#));
        assert!((aligned - baseline("")).abs() < 0.1, "{value} {aligned}");
    }
}

/// Word for Mac 16.114 gives an empty list item whose label is taller than its
/// mark the line that text in the mark's face would have.
#[test]
fn mac_empty_item_with_a_tall_label_is_as_tall_as_one_with_text() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let numbering = NumberingPart::from_xml(
        r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1"/><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="48"/></w:rPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#,
    )
    .expect("numbering");
    let gap = |run: &str| {
        let face = r#"<w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="22"/></w:rPr>"#;
        let run = if run.is_empty() {
            String::new()
        } else {
            format!("<w:r>{face}<w:t>{run}</w:t></w:r>")
        };
        let body = format!(
            r#"{}<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>{face}</w:pPr>{run}</w:p>{}{GRIDLESS_SECTION}"#,
            times_12pt("A", ""),
            times_12pt("B", ""),
        );
        let document = jade_docx_reader::DocumentParser::new()
            .parse_document_xml(&format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
            ))
            .expect("document");
        let mut renderer = recording_renderer();
        renderer
            .render_with_numbering_rc(
                Rc::new(document),
                &Options::default(),
                Some(&numbering),
                None,
                None,
                None,
            )
            .expect("render");
        let ops = renderer.host.painter().inner().ops();
        glyph_y(&ops, "B") - glyph_y(&ops, "A")
    };
    let (empty, text) = (gap(""), gap("Q"));
    assert!((empty - text).abs() < 0.1, "{empty} {text}");
}

/// Word for Mac 16.114 gives the ideographic space beside a picture no box, and
/// sizes the line break before it by its own face.
#[test]
fn mac_ideographic_space_beside_a_picture_takes_no_height() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let face = r#"<w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="ＭＳ 明朝"/><w:sz w:val="24"/></w:rPr>"#;
    let body = format!(
        "{}<w:p><w:pPr>{face}</w:pPr><w:r>{face}<w:cr/></w:r><w:r>{face}<w:t>\u{3000}</w:t></w:r></w:p>{}{GRIDLESS_SECTION}",
        times_12pt("A", ""),
        times_12pt("B", ""),
    );
    let mut document = jade_docx_reader::DocumentParser::new()
        .parse_document_xml(&format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
        ))
        .expect("document");
    let Some(BodyElement::Paragraph(paragraph)) = document
        .body
        .as_mut()
        .and_then(|body| body.elements.get_mut(1))
    else {
        panic!("paragraph")
    };
    let mut picture = run("", paragraph.runs[0].properties.clone());
    let mut image = RunImage {
        width_px: Some(48.0),
        height_px: Some(40.0 * 96.0 / 72.0),
        ..RunImage::default()
    };
    image.layout.kind = RunImageKind::Inline;
    picture.image = Some(image);
    paragraph.runs.insert(1, picture);
    let ops = ops(&document);
    let gap = (glyph_y(&ops, "B") - glyph_y(&ops, "A")) * 0.75;
    assert!((gap - 2.0 * 13.8 - 40.0).abs() < 0.2, "{gap}");
}

/// Word for Mac 16.114 gives a last line that ends in blanks of the mark's font
/// the height of its text alone.
#[test]
fn mac_trailing_blanks_do_not_bring_the_mark_into_the_last_line() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let run = |family: &str, size: u32, text: &str| {
        format!(
            r#"<w:r><w:rPr><w:rFonts w:ascii="{family}" w:hAnsi="{family}"/><w:sz w:val="{size}"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#
        )
    };
    let gap = |blanks: &str| {
        let mark = r#"<w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="24"/></w:rPr>"#;
        let body = format!(
            "{}<w:p><w:pPr>{mark}</w:pPr>{}{blanks}</w:p>{}{GRIDLESS_SECTION}",
            times_12pt("A", ""),
            run("Arial", 21, "M"),
            times_12pt("B", ""),
        );
        let y = mac_baselines(&body, &["A", "B"]);
        y[1] - y[0]
    };
    let (plain, blank) = (gap(""), gap(&run("Times New Roman", 24, "  ")));
    assert!((plain - blank).abs() < 0.1, "{plain} {blank}");
}
