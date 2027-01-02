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

/// A date put in with its result holds it as text. Broken or typed into, each
/// piece showed the whole date again, and the typed character not at all.
#[test]
fn an_inserted_date_shows_its_text_once_when_broken_or_typed_into() {
    use crate::headless_api::apply_headless_commands_to_document;
    use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
    let cell = r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:p/>"#;
    for body in ["<w:p/>", cell] {
        for time in [false, true] {
            let mut word_doc =
                futures::executor::block_on(crate::word_document::WordDocument::load(
                    &super::section_tests::build_docx_with_body(body),
                    &Options::default(),
                ))
                .expect("load");
            let commands = vec![
                HeadlessCommand::InsertDateTimeField {
                    start_paragraph: 0,
                    start_offset: 0,
                    end_paragraph: 0,
                    end_offset: 0,
                    time,
                    format: "yyyy/MM/dd".into(),
                    cached_text: "2026/01/09".into(),
                },
                HeadlessCommand::InsertText {
                    paragraph: 0,
                    offset: 9,
                    text: "x".into(),
                },
                HeadlessCommand::InsertParagraphBreak {
                    paragraph: 0,
                    offset: 6,
                    count: 1,
                },
            ];
            apply_headless_commands_to_document(&mut word_doc, &HeadlessEditRequest { commands })
                .expect("edit");
            let document = word_doc
                .document
                .as_ref()
                .expect("document")
                .as_ref()
                .clone();
            for print in [false, true] {
                let mut renderer = recording_renderer();
                renderer.set_spelling_export_mode(print);
                renderer.set_current_datetime(Some(FieldDateTime {
                    year: 2031,
                    month: 5,
                    day: 30,
                    hour: 9,
                    minute: 5,
                    second: 0,
                    weekday: 5,
                }));
                renderer.render(&document, &Options::default()).unwrap();
                let drawn = renderer.host.painter().inner().ops();
                let shown: String = (drawn.iter())
                    .filter_map(|op| match op {
                        Op::FillText(text, ..) => Some(text.replace('↵', "")),
                        _ => None,
                    })
                    .collect();
                let what = format!("time {time}, print {print}, in {body}");
                assert_eq!(shown, "2026/01/0x9", "{what}");
            }
            let paragraphs = |document: &crate::word_document::WordDocument| {
                [0, 1].map(|index| {
                    let runs = &document.paragraph(index).unwrap().runs;
                    runs.iter()
                        .map(|run| run.saved_result())
                        .collect::<String>()
                })
            };
            assert_eq!(
                paragraphs(&word_doc),
                ["2026/0", "1/0x9"],
                "time {time} in {body}"
            );
            let saved = word_doc.export_docx().expect("export");
            let reopened = futures::executor::block_on(crate::word_document::WordDocument::load(
                &saved,
                &Options::default(),
            ))
            .expect("reopen");
            assert_eq!(
                paragraphs(&reopened),
                ["2026/0", "1/0x9"],
                "time {time} in {body}"
            );
        }
    }
}

/// One result saved in two runs shows once, in a cell as in the body: the
/// clock's date over both, or each run's piece without a clock.
#[test]
fn a_saved_field_result_in_two_runs_shows_once() {
    let paragraph = r#"<w:p><w:fldSimple w:instr=" DATE \@ &quot;yyyy/MM/dd&quot; "><w:r><w:t>2026/</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>01/09</w:t></w:r></w:fldSimple></w:p>"#;
    let cell = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr>{paragraph}</w:tc></w:tr></w:tbl><w:p/>"#
    );
    for body in [paragraph, &cell] {
        let word_doc = futures::executor::block_on(crate::word_document::WordDocument::load(
            &super::section_tests::build_docx_with_body(body),
            &Options::default(),
        ))
        .expect("load");
        for clock in [false, true] {
            let mut renderer = recording_renderer();
            if clock {
                renderer.set_current_datetime(Some(FieldDateTime {
                    year: 2031,
                    month: 5,
                    day: 30,
                    hour: 9,
                    minute: 5,
                    second: 0,
                    weekday: 5,
                }));
            }
            let document = word_doc.document.as_ref().expect("document");
            renderer.render(document, &Options::default()).unwrap();
            let shown: String = renderer
                .host
                .painter()
                .inner()
                .ops()
                .iter()
                .filter_map(|op| match op {
                    Op::FillText(text, ..) => Some(text.replace('↵', "")),
                    _ => None,
                })
                .collect();
            let wanted = if clock { "2031/05/30" } else { "2026/01/09" };
            assert_eq!(shown, wanted, "{body}");
        }
    }
}

/// Word for Mac 16.118 does the same in a table cell.
#[test]
fn a_justified_cell_line_ending_in_a_manual_break_is_spread() {
    let body = r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:t>P Q</w:t><w:br/><w:t>R</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#;
    for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
        let _platform = RestorePlatform::after_setting(platform);
        let x = |option| glyph_x(&legacy_option_ops(body, option, 14), "Q");
        let (spread, kept) = (x("otherOption"), x("doNotExpandShiftReturn"));
        assert!(spread > kept + 100.0, "spread {spread} vs kept {kept}");
    }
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
    // Word for Mac 16.118 leaves only the 14pt between the two paragraphs.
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
/// Word for Mac 16.118 does the same.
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

/// What is drawn for `body_xml` with the legacy switch `option`.
fn legacy_option_ops(body_xml: &str, option: &str, mode: u32) -> Vec<Op> {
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
    ops(&document)
}

/// The baselines, in points, of the glyphs drawn as `marks` when
/// `body_xml` is laid out with the legacy switch `option`.
fn legacy_option_baselines(body_xml: &str, option: &str, mode: u32, marks: &[&str]) -> Vec<f64> {
    let ops = legacy_option_ops(body_xml, option, mode);
    marks
        .iter()
        .map(|mark| (glyph_y(&ops, mark) * 7.5).round() / 10.0)
        .collect()
}

/// Word for Mac 16.118 gives the text behind a leading page break its space
/// before in mode 14 and not in mode 15.
#[test]
fn mac_text_behind_a_leading_page_break_has_its_space_before_in_old_modes() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let broken = |before: u32| {
        format!(
            r#"<w:p><w:r><w:t>P</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before="{before}"/></w:pPr><w:r><w:br w:type="page"/><w:t>Q</w:t></w:r></w:p>"#
        )
    };
    let moved = |mode| {
        let top = |before| legacy_option_baselines(&broken(before), "otherOption", mode, &["Q"])[0];
        top(360) - top(0)
    };
    assert!((moved(14) - 18.0).abs() < 0.1, "{}", moved(14));
    assert!(moved(15).abs() < 0.1, "{}", moved(15));
}

/// Word for Windows 16.0.19127.20936 and Word for Mac 16.118 with
/// `splitPgBreakAndParaMark`: the mark after a paragraph's last page break is
/// an empty line of the new page.
#[test]
fn split_page_break_leaves_the_paragraph_mark_on_the_new_page() {
    for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
        let _platform = RestorePlatform::after_setting(platform);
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

/// Word for Mac 16.118 starts a document whose first paragraph has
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

/// Word for Mac 16.118 sizes a paragraph of blanks by its mark.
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

/// Word for Mac 16.118 takes what a line below single spacing loses from above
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

/// Word for Mac 16.118 keeps a table anchored to the page above the body when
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

/// Word for Mac 16.118 draws a `w:sz="0"` single border without giving it room:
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

/// A row Word for Mac 16.118 merges down in every cell keeps the height of its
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

/// Rows Word for Mac 16.118 merges down in every cell stay at a declared
/// minimum below the usual line height that their own exact lines fit.
#[test]
fn mac_rows_of_merges_keep_a_minimum_their_lines_fit() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let height = |merges: [&str; 2]| {
        let rows = [
            table_row([("", "A"), ("", "")]),
            table_row([(merges[0], ""), (merges[0], "")]),
            table_row([(merges[1], ""), (merges[1], "")]),
        ]
        .concat()
        .replace(r#"w:val="600" w:hRule="exact""#, r#"w:val="200""#)
        .replace(
            "<w:pPr></w:pPr>",
            r#"<w:pPr><w:spacing w:line="160" w:lineRule="exact"/></w:pPr>"#,
        );
        let y = mac_baselines(&bordered_table(4, &rows), &["A", "Z"]);
        y[1] - y[0]
    };
    let merged = height([r#"<w:vMerge w:val="restart"/>"#, "<w:vMerge/>"]);
    let plain = height(["", ""]);
    assert!((merged - plain).abs() < 0.1, "{merged} {plain}");
}

/// Word for Mac 16.118 leaves a justified line without a space or an East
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

/// Word for Mac 16.118 hangs the ideographic spaces at the end of a justified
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

/// Word for Mac 16.118 keeps a line's spare height where it is whatever its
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

/// Word for Mac 16.118 gives an empty list item whose label is taller than its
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

/// Word for Mac 16.118 gives the ideographic space beside a picture no box, and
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

/// Word for Mac 16.118 gives a last line that ends in blanks of the mark's font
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

/// The recorded operations of `body_xml` laid out as Word for Mac does.
fn mac_ops(body_xml: &str, numbering: Option<&NumberingPart>) -> Vec<Op> {
    mac_ops_in_mode(body_xml, numbering, None)
}

fn mac_ops_in_mode(
    body_xml: &str,
    numbering: Option<&NumberingPart>,
    mode: Option<u32>,
) -> Vec<Op> {
    let mut document = jade_docx_reader::DocumentParser::new()
        .parse_document_xml(&format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><w:body>{body_xml}{GRIDLESS_SECTION}</w:body></w:document>"#
        ))
        .expect("document");
    document.east_asian_line_breaking.compatibility_mode = mode;
    let mut renderer = recording_renderer();
    renderer
        .render_with_numbering_rc(
            Rc::new(document),
            &Options::default(),
            numbering,
            None,
            None,
            None,
        )
        .expect("render");
    renderer.host.painter().inner().ops()
}

/// Beside other text Word for Mac 16.118 sizes a line by a no-break space but
/// not by a space, an em space or an ideographic one.
#[test]
fn mac_no_break_space_sizes_its_line() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let run = |size: u32, text: &str| {
        format!(
            r#"<w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="{size}"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#
        )
    };
    let gap = |blank: &str| {
        let body = format!(
            "{}<w:p>{}{}{}</w:p>{}{GRIDLESS_SECTION}",
            times_12pt("A", ""),
            run(24, "M"),
            run(48, blank),
            run(24, "M"),
            times_12pt("B", ""),
        );
        let y = mac_baselines(&body, &["A", "B"]);
        y[1] - y[0]
    };
    let plain = gap("");
    for blank in [" ", "\u{2003}", "\u{3000}"] {
        assert!((gap(blank) - plain).abs() < 0.1, "{blank:?}");
    }
    assert!(
        (gap("\u{a0}") - plain - 13.8).abs() < 0.2,
        "{}",
        gap("\u{a0}")
    );
}

/// Word for Mac 16.118 sets a line of nothing but a picture on its bottom edge,
/// whatever the descent of the paragraph mark.
#[test]
fn mac_picture_only_line_has_no_descent() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let body = format!(
        "{}<w:p><w:r><w:t>P</w:t></w:r></w:p>{}{GRIDLESS_SECTION}",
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
    let mut image = RunImage {
        width_px: Some(48.0),
        height_px: Some(40.0 * 96.0 / 72.0),
        ..RunImage::default()
    };
    image.layout.kind = RunImageKind::Inline;
    paragraph.runs[0].text.clear();
    paragraph.runs[0].image = Some(image);
    let ops = ops(&document);
    let gap = (glyph_y(&ops, "B") - glyph_y(&ops, "A")) * 0.75;
    assert!((gap - 13.8 - 40.0).abs() < 0.2, "{gap}");
}

/// Word for Mac 16.118 neither draws nor counts the number of an empty
/// paragraph that only ends a section.
#[test]
fn mac_section_mark_in_a_list_takes_no_number() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let numbering = NumberingPart::from_xml(
        r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#,
    )
    .expect("numbering");
    let item = r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#;
    let section =
        GRIDLESS_SECTION.replace("<w:sectPr>", r#"<w:sectPr><w:type w:val="continuous"/>"#);
    let ops = mac_ops(
        &format!(
            "{}<w:p><w:pPr>{item}{section}</w:pPr></w:p>{}",
            times_12pt("A", item),
            times_12pt("B", item)
        ),
        Some(&numbering),
    );
    let labels: Vec<&str> = ops
        .iter()
        .filter_map(|op| match op {
            Op::FillText(text, ..) if text.chars().all(|ch| ch.is_ascii_digit()) => {
                Some(text.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["1", "2"]);
}

/// Word for Mac 16.118 places text on an exact line by `w:textAlignment`: the
/// top alignment puts the ascent below the line's top.
#[test]
fn mac_exact_line_follows_text_alignment() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let baseline = |alignment: &str| {
        let paragraph = format!(
            r#"<w:spacing w:line="800" w:lineRule="exact"/><w:textAlignment w:val="{alignment}"/>"#
        );
        let body = format!("{}{GRIDLESS_SECTION}", times_12pt("A", &paragraph));
        mac_baselines(&body, &["A"])[0] - 72.0
    };
    let (top, center, base, bottom) = (
        baseline("top"),
        baseline("center"),
        baseline("baseline"),
        baseline("bottom"),
    );
    assert!((base - 32.0).abs() < 0.2, "{base}");
    // `top` hangs the text's box below that baseline.
    assert!((top - base - 10.7).abs() < 0.3, "{top}");
    assert!(
        bottom < base && base < center && center < top,
        "{center} {bottom}"
    );
}

/// A multiple below one shrinks East Asian lines in a table cell of Word for
/// Mac 16.118 as it does in the body.
#[test]
fn mac_table_cell_line_below_single_spacing_matches_the_body() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let paragraph = |line: u32, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:snapToGrid w:val="0"/><w:spacing w:line="{line}" w:lineRule="auto"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let baselines = |line: u32, in_cell: bool| {
        let text = format!("{}{}", paragraph(line, "あ"), paragraph(line, "い"));
        let body = if in_cell {
            format!(
                r#"<w:tbl><w:tblPr><w:tblW w:w="3000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{text}</w:tc></w:tr></w:tbl><w:p/>{GRIDLESS_SECTION}"#
            )
        } else {
            format!("{text}{GRIDLESS_SECTION}")
        };
        mac_baselines(&body, &["あ", "い"])
    };
    for line in [160, 180, 200] {
        let (cell, body) = (baselines(line, true), baselines(line, false));
        assert!(
            cell.iter().zip(&body).all(|(a, b)| (a - b).abs() < 0.15),
            "{line}: {cell:?} {body:?}"
        );
    }
}

/// A run anchoring a rectangle at a place on the page, in points.
fn page_drawing(wrap: &str, (x, y): (f64, f64), (width, height): (f64, f64)) -> String {
    let [x, y, width, height] = [x, y, width, height].map(|points| (points * 12700.0) as i64);
    format!(
        r#"<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="2" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="page"><wp:posOffset>{x}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="page"><wp:posOffset>{y}</wp:posOffset></wp:positionV><wp:extent cx="{width}" cy="{height}"/>{wrap}<wp:docPr id="9" name="Shape"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{width}" cy="{height}"/></a:xfrm><a:prstGeom prst="rect"/></wps:spPr><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#
    )
}

/// A drawing at the foot of a page that the next paragraph has no room below
/// takes no room on the page Word for Mac 16.118 moves that paragraph to.
#[test]
fn mac_paragraph_moved_past_a_page_foot_drawing_starts_the_next_page() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let baseline = |wrap: &str, second: &str| {
        let drawing = format!(
            r#"<w:p><w:pPr><w:spacing w:after="11400"/></w:pPr>{}</w:p>"#,
            page_drawing(wrap, (72.0, 650.0), (200.0, 100.0))
        );
        glyph_y(
            &mac_ops(&format!("{drawing}{}", times_12pt("B", second)), None),
            "B",
        ) * 0.75
    };
    let moved = baseline("<wp:wrapTopAndBottom/>", "");
    let next_page = baseline("<wp:wrapNone/>", "<w:pageBreakBefore/>");
    assert!((moved - next_page).abs() < 0.1, "{moved} {next_page}");
}

/// The first row of a merged cell is as tall as its other cells in a nested
/// table of Word for Mac 16.118 too.
#[test]
fn mac_nested_merged_cell_does_not_size_its_first_row() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let cell = |width: u32, properties: &str, content: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>{properties}</w:tcPr>{content}</w:tc>"#
        )
    };
    let row = |merge: &str, merged: &str, text: &str| {
        format!(
            "<w:tr>{}{}</w:tr>",
            cell(2000, merge, merged),
            cell(3000, "", &times_12pt(text, ""))
        )
    };
    let table = |rows: &str| {
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="3000"/></w:tblGrid>{rows}</w:tbl>"#
        )
    };
    let inner = table(&format!(
        "{}{}{}",
        row(
            r#"<w:vMerge w:val="restart"/>"#,
            &format!("{}{}", times_12pt("M", ""), times_12pt("N", "")),
            "A"
        ),
        row("<w:vMerge/>", "<w:p/>", "B"),
        row("<w:vMerge/>", "<w:p/>", "C"),
    ));
    let outer = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr>{}</w:tr></w:tbl><w:p/>{GRIDLESS_SECTION}"#,
        cell(6000, "", &format!("{inner}<w:p/>"))
    );
    let y = mac_baselines(&outer, &["A", "B", "C"]);
    assert!((y[1] - y[0] - 13.8).abs() < 0.2, "{y:?}");
    assert!((y[2] - y[1] - 13.8).abs() < 0.2, "{y:?}");
}

/// Word for Mac 16.118 wraps a page around a drawing placed on it also when the
/// drawing is anchored to a later paragraph of the page. If that paragraph no
/// longer fits, it starts the next page and the drawing goes with it.
#[test]
fn mac_page_wraps_around_a_drawing_anchored_further_down() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let baselines = |wrap: &str, lines_before: usize, anchor_first: bool, marks: &[&str]| {
        let drawing = page_drawing(wrap, (72.0, 150.0), (200.0, 60.0));
        let anchored = |text: &str| {
            times_12pt(text, "").replacen("</w:pPr>", &format!("</w:pPr>{drawing}"), 1)
        };
        let (first, last) = if anchor_first {
            (anchored("A"), times_12pt("Z", ""))
        } else {
            (times_12pt("A", ""), anchored("Z"))
        };
        let body = format!(
            "{first}{}{}{last}{GRIDLESS_SECTION}",
            times_12pt("X", "").repeat(lines_before),
            times_12pt("B", ""),
        );
        let ops = mac_ops(&body, None);
        marks
            .iter()
            .map(|mark| glyph_y(&ops, mark) * 0.75)
            .collect::<Vec<_>>()
    };
    let (around, none) = ("<wp:wrapTopAndBottom/>", "<wp:wrapNone/>");
    let marks = ["A", "B", "Z"];
    let free = baselines(none, 6, false, &marks);
    let late = baselines(around, 6, false, &marks);
    let early = baselines(around, 6, true, &marks);
    assert!(late[1] - free[1] > 50.0, "{late:?} {free:?}");
    for (late, early) in late.iter().zip(&early) {
        assert!((late - early).abs() < 0.1, "{late} {early}");
    }
    let free = baselines(none, 43, false, &marks);
    let moved = baselines(around, 43, false, &marks);
    assert!((moved[1] - free[1]).abs() < 0.1, "{moved:?} {free:?}");
    assert!(moved[2] < 90.0 || moved[2] > 800.0, "{moved:?} {free:?}");
}

/// Word for Mac 16.118 keeps the space before a paragraph below a
/// top-and-bottom drawing that its line, or only that space, runs into.
#[test]
fn mac_space_before_is_kept_below_a_top_and_bottom_drawing() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let baseline = |height: f64, before: &str| {
        let body = format!(
            "<w:p>{}</w:p>{}{GRIDLESS_SECTION}",
            page_drawing("<wp:wrapTopAndBottom/>", (72.0, 90.0), (200.0, height)),
            times_12pt("B", before)
        );
        glyph_y(&mac_ops(&body, None), "B") * 0.75
    };
    for height in [60.0, 5.0] {
        let plain = 90.0 + height + baseline(60.0, "") - 150.0;
        let spaced = baseline(height, r#"<w:spacing w:before="900"/>"#);
        assert!(
            (spaced - plain - 45.0).abs() < 0.1,
            "{height}: {spaced} {plain}"
        );
    }
}

/// Word for Mac 16.118 moves nothing for a top-and-bottom drawing beside the
/// column, and starts a table that would run into one in the column below it.
#[test]
fn mac_table_starts_below_a_drawing_it_would_run_into() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let row = |text: &str| {
        format!(
            r#"<w:tr><w:trPr><w:trHeight w:val="400"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#,
            times_12pt(text, "")
        )
    };
    let rows = format!("{}{}{}", row("A"), row("B").repeat(31), row("Z"));
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="3000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>{rows}</w:tbl>"#
    );
    let ops = |wrap: &str, x: f64, y: f64| {
        mac_ops(
            &format!(
                "<w:p>{}</w:p>{table}<w:p/>{GRIDLESS_SECTION}",
                page_drawing(wrap, (x, y), (20.0, 60.0))
            ),
            None,
        )
    };
    let first = |wrap: &str, x: f64, y: f64| glyph_y(&ops(wrap, x, y), "A") * 0.75;
    let free = first("<wp:wrapNone/>", 300.0, 200.0);
    let top_and_bottom = "<wp:wrapTopAndBottom/>";
    let square = r#"<wp:wrapSquare wrapText="bothSides"/>"#;
    assert!((first(top_and_bottom, 560.0, 200.0) - free).abs() < 0.1);
    assert!((first(square, 300.0, 200.0) - free).abs() < 0.1);
    let below = first(top_and_bottom, 300.0, 200.0);
    assert!((first(square, 100.0, 200.0) - below).abs() < 0.1);
    assert!(below > 260.0 && below < 280.0, "{below}");
    // Without room for a row below the drawing, the rows stop above it.
    let last = |wrap: &str| glyph_y(&ops(wrap, 300.0, 700.0), "Z") * 0.75;
    assert!((first(top_and_bottom, 300.0, 700.0) - free).abs() < 0.1);
    let row_later = last(top_and_bottom) - last("<wp:wrapNone/>");
    assert!((row_later - 20.0).abs() < 0.1, "{row_later}");
}

/// The x and y of `B`, in the paragraph of drawings placed from it.
fn beside_drawings(mode: u32, drawings: &[(f64, bool, f64)]) -> (f64, f64) {
    let drawings: String = drawings
        .iter()
        .map(|&(y, allow_overlap, width)| {
            page_drawing(
                r#"<wp:wrapSquare wrapText="bothSides"/>"#,
                (72.0, y),
                (width, 60.0),
            )
            .replace(
                r#"positionV relativeFrom="page""#,
                r#"positionV relativeFrom="paragraph""#,
            )
            .replace(
                r#"allowOverlap="1""#,
                &format!(r#"allowOverlap="{}""#, u8::from(allow_overlap)),
            )
        })
        .collect();
    let body = format!(
        "{}<w:p>{drawings}<w:r><w:t>B</w:t></w:r></w:p>{GRIDLESS_SECTION}",
        times_12pt("A", "")
    );
    let ops = mac_ops_in_mode(&body, None, Some(mode));
    (glyph_x(&ops, "B") * 0.75, glyph_y(&ops, "B") * 0.75)
}

/// Compatibility mode 15 of Word for Mac 16.118 keeps a drawing that text
/// wraps on the page's body when its paragraph is too far up for its offset.
#[test]
fn mac_wrapped_drawing_does_not_rise_above_the_body() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let free = beside_drawings(15, &[]).0;
    assert!((beside_drawings(15, &[(-400.0, true, 100.0)]).0 - free - 100.0).abs() < 0.1);
    assert!((beside_drawings(14, &[(-400.0, true, 100.0)]).0 - free).abs() < 0.1);
}

/// Word for Mac 16.118 sets a drawing with `allowOverlap="0"` beside the one
/// it would cover.
#[test]
fn mac_drawing_that_may_not_overlap_moves_beside_the_other() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let text_x = |allow: bool| beside_drawings(15, &[(0.0, allow, 100.0), (0.0, allow, 150.0)]).0;
    assert!((text_x(false) - text_x(true) - 100.0).abs() < 0.1);
}

/// Word for Mac 16.118 starts a new page with a paragraph whose drawing may
/// not overlap another and would leave the page below it.
#[test]
fn mac_displaced_drawing_without_room_takes_its_paragraph_to_the_next_page() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let baselines = |height: f64, allow_overlap: u8| {
        let drawing = |width: f64, height: f64| {
            page_drawing(
                r#"<wp:wrapSquare wrapText="bothSides"/>"#,
                (72.0, 20.0),
                (width, height),
            )
            .replace(
                r#"positionV relativeFrom="page""#,
                r#"positionV relativeFrom="paragraph""#,
            )
        };
        let second = drawing(460.0, height).replace(
            r#"allowOverlap="1""#,
            &format!(r#"allowOverlap="{allow_overlap}""#),
        );
        let body = format!(
            "{}<w:p>{}{second}<w:r><w:t>B</w:t></w:r></w:p>{GRIDLESS_SECTION}",
            times_12pt("A", r#"<w:spacing w:after="3000"/>"#),
            drawing(400.0, 200.0),
        );
        let ops = mac_ops_in_mode(&body, None, Some(15));
        (glyph_y(&ops, "A") * 0.75, glyph_y(&ops, "B") * 0.75)
    };
    let below = |(first, second): (f64, f64)| second - first;
    assert!((below(baselines(450.0, 1)) - below(baselines(200.0, 0))).abs() < 0.1);
    let (first, moved) = baselines(450.0, 0);
    assert!(
        (moved - first).abs() < 3.0 || moved > 792.0,
        "{first} {moved}"
    );
}

/// Rendering the unchanged document again keeps the pages found before.
#[test]
fn mac_repeated_render_keeps_a_page_wrapped_around_a_later_drawing() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let drawing = page_drawing("<wp:wrapTopAndBottom/>", (72.0, 150.0), (200.0, 60.0));
    let anchor = times_12pt("Z", "").replacen("</w:pPr>", &format!("</w:pPr>{drawing}"), 1);
    let document = jade_docx_reader::DocumentParser::new()
        .parse_document_xml(&format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><w:body>{}{anchor}{GRIDLESS_SECTION}</w:body></w:document>"#,
            times_12pt("X", "").repeat(8),
        ))
        .expect("document");
    let mut renderer = recording_renderer();
    renderer
        .render_with_numbering_rc(
            Rc::new(document),
            &Options::default(),
            None,
            None,
            None,
            None,
        )
        .expect("render");
    let tops = |renderer: &CanvasRenderer<_>| {
        renderer
            .selection
            .paragraphs()
            .iter()
            .flat_map(|paragraph| &paragraph.lines)
            .map(|line| line.absolute_top)
            .collect::<Vec<_>>()
    };
    let first = tops(&renderer);
    assert!(first[8] - first[0] > 200.0, "{first:?}");
    renderer.rerender_with_cached_state().expect("render again");
    assert_eq!(tops(&renderer), first);
}

/// Word for Mac 16.118 sets a picture on its own line below a top-and-bottom
/// drawing it would run into, also when the line starts above the drawing.
#[test]
fn mac_picture_line_clears_a_drawing_below_its_top() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let picture = r#"<w:p><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="1270000" cy="2540000"/><wp:docPr id="9" name="Picture 9"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:blipFill><a:blip r:embed="rId10" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"/></pic:blipFill><pic:spPr/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let text_below = |wrap: &str| {
        let body = format!(
            "<w:p>{}</w:p>{picture}{}{GRIDLESS_SECTION}",
            page_drawing(wrap, (72.0, 150.0), (200.0, 60.0)),
            times_12pt("B", ""),
        );
        glyph_y(&mac_ops(&body, None), "B") * 0.75
    };
    let (below, free) = (
        text_below("<wp:wrapTopAndBottom/>"),
        text_below("<wp:wrapNone/>"),
    );
    assert!(free > 280.0 && free < 310.0, "{free}");
    assert!((below - 210.0 - 200.0 - 11.0).abs() < 3.0, "{below} {free}");
}

/// The line after a break that ends a paragraph is as tall as an empty
/// paragraph in Word for Mac 16.118, whatever the font of the text.
#[test]
fn mac_empty_line_after_a_final_break_is_sized_by_the_paragraph_mark() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let mark = r#"<w:pPr><w:rPr><w:sz w:val="16"/></w:rPr></w:pPr>"#;
    let text = |content: &str| {
        format!(r#"<w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:t>{content}</w:t></w:r>"#)
    };
    let line_break = r#"<w:r><w:rPr><w:sz w:val="40"/></w:rPr><w:br/></w:r>"#;
    let pitch = |first: &str| {
        let body = format!("{first}<w:p>{}</w:p>{GRIDLESS_SECTION}", text("B"));
        let y = mac_baselines(&body, &["A", "B"]);
        y[1] - y[0]
    };
    let broken = pitch(&format!("<w:p>{mark}{}{line_break}</w:p>", text("A")));
    let empty = pitch(&format!("<w:p>{mark}{}</w:p><w:p>{mark}</w:p>", text("A")));
    assert!((broken - empty).abs() < 0.1, "{broken} {empty}");
}

/// Word for Mac 16.118 sizes a line for the size a superscript run is set in,
/// not for the reduced size it is drawn at.
#[test]
fn mac_script_run_sizes_its_line_at_its_own_size() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let pitch = |script: &str, multiple: u32| {
        let line = format!(
            r#"<w:p><w:pPr><w:spacing w:line="{multiple}" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="40"/>{script}</w:rPr><w:t>Note</w:t></w:r></w:p>"#
        );
        let body = format!(
            "{}{line}{}{GRIDLESS_SECTION}",
            times_12pt("A", ""),
            times_12pt("B", "")
        );
        let y = mac_baselines(&body, &["A", "B"]);
        y[1] - y[0]
    };
    for multiple in [180, 240, 360] {
        let plain = pitch("", multiple);
        for script in ["superscript", "subscript"] {
            let shifted = pitch(&format!(r#"<w:vertAlign w:val="{script}"/>"#), multiple);
            assert!(
                (shifted - plain).abs() < 0.1,
                "{script} {multiple}: {shifted} {plain}"
            );
        }
    }
}

/// Word for Mac 16.118 sizes each line of a cell paragraph by its own text.
#[test]
fn mac_cell_lines_take_their_own_heights() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let run = |size: u32, content: &str| {
        format!(
            r#"<w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="{size}"/></w:rPr>{content}</w:r>"#
        )
    };
    let text = [
        run(24, "<w:t>A</w:t><w:br/>"),
        run(48, "<w:t>B</w:t><w:br/>"),
        run(24, "<w:t>C</w:t>"),
    ]
    .concat();
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:spacing w:line="240" w:lineRule="auto"/></w:pPr>{text}</w:p></w:tc></w:tr></w:tbl><w:p/>{GRIDLESS_SECTION}"#
    );
    let y = mac_baselines(&body, &["A", "B", "C"]);
    assert!((y[1] - y[0] - 25.0).abs() < 0.2, "{y:?}");
    assert!((y[2] - y[1] - 16.4).abs() < 0.2, "{y:?}");
}

/// Word for Mac 16.118: a character grid does not change the height of the
/// lines of a table cell, 13pt for 10pt MS Mincho.
#[test]
fn mac_character_grid_leaves_cell_lines_alone() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let props = r#"<w:rPr><w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝"/><w:sz w:val="20"/></w:rPr>"#;
    let run = |text: &str| format!("<w:r>{props}{text}</w:r>");
    let text = run("<w:t>あ</w:t><w:br/>") + &run("<w:t>い</w:t>");
    for grid in [
        r#"w:type="lines""#,
        r#"w:type="linesAndChars" w:charSpace="8192""#,
    ] {
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:rPr><w:sz w:val="20"/></w:rPr></w:pPr>{text}</w:p></w:tc></w:tr></w:tbl><w:p/><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:docGrid {grid} w:linePitch="360"/></w:sectPr>"#
        );
        let y = mac_baselines(&body, &["あ", "い"]);
        assert!((y[1] - y[0] - 12.97).abs() < 0.1, "{grid}: {y:?}");
    }
}

/// Word for Mac 16.118 sets the arguments of an enclosure at their own sizes
/// and positions, and the line holds both: a 15.5pt circle 2pt down round a
/// 10.5pt character takes two lines of a 17.1pt grid.
#[test]
fn mac_enclosure_sizes_its_line() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let props = |size: u32, rest: &str| {
        format!(
            r#"<w:rPr><w:rFonts w:ascii="ＭＳ 明朝" w:hAnsi="ＭＳ 明朝" w:eastAsia="ＭＳ 明朝" w:hint="eastAsia"/>{rest}<w:sz w:val="{size}"/></w:rPr>"#
        )
    };
    let text = |text: &str| format!(r#"<w:r>{}<w:t>{text}</w:t></w:r>"#, props(21, ""));
    let code = |size: u32, rest: &str, code: &str| {
        format!(
            r#"<w:r>{}<w:instrText xml:space="preserve">{code}</w:instrText></w:r>"#,
            props(size, rest)
        )
    };
    let paragraph = |runs: String| format!(r#"<w:p>{runs}</w:p>"#);
    let field = [
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#.to_string(),
        code(21, "", r" eq \o\ac("),
        code(31, r#"<w:position w:val="-4"/>"#, "○"),
        code(21, "", ","),
        code(21, "", "印"),
        code(21, "", ")"),
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#.to_string(),
    ]
    .concat();
    let body = [
        paragraph(text("あ")),
        paragraph(text("い") + &field + &text("う")),
        paragraph(text("え")),
        r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:docGrid w:type="lines" w:linePitch="342"/></w:sectPr>"#.to_string(),
    ]
    .concat();
    let y = mac_baselines(&body, &["あ", "い", "え"]);
    assert!((y[2] - y[0] - 3.0 * 17.1).abs() < 0.2, "{y:?}");
}

/// A table that goes on over a page takes the next page's mirrored margins in
/// Word for Mac 16.114.
#[test]
fn mac_table_takes_the_mirrored_margins_of_its_next_page() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let row = |text: &str| {
        format!(
            r#"<w:tr><w:trPr><w:trHeight w:val="8000"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#,
            times_12pt(text, "")
        )
    };
    let mut document = jade_docx_reader::DocumentParser::new()
        .parse_document_xml(&format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tblPr><w:tblW w:w="3000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid>{}{}{}</w:tbl><w:p/>{}</w:body></w:document>"#,
            row("A"),
            row("B"),
            row("C"),
            GRIDLESS_SECTION.replace(r#"w:left="1440""#, r#"w:left="2880""#)
        ))
        .expect("document");
    document.mirror_margins = true;
    let ops = ops(&document);
    let x = |text: &str| glyph_x(&ops, text) * 0.75;
    assert!((x("A") - x("B") - 72.0).abs() < 0.1);
    assert!((x("C") - x("A")).abs() < 0.1);
}

/// Word for Mac 16.118 gives an auto `w:line` of 0 no height. Text with space
/// around it stands with its baseline at the top of that line. A height of
/// `exact` 0 is single spacing.
#[test]
fn mac_lines_of_zero_height() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let zero = r#"<w:spacing w:line="0" w:lineRule="auto"/>"#;
    let cell = |paragraphs: &str| {
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{paragraphs}</w:tc></w:tr></w:tbl>"#
        )
    };
    let grid = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:docGrid w:type="lines" w:linePitch="360"/></w:sectPr>"#;
    for (section, line) in [(GRIDLESS_SECTION, 13.8), (grid, 18.0)] {
        let body = [
            times_12pt("A", ""),
            times_12pt("X", zero),
            times_12pt("X", zero),
            times_12pt("B", ""),
            section.to_string(),
        ]
        .concat();
        let y = mac_baselines(&body, &["A", "B"]);
        assert!((y[1] - y[0] - line).abs() < 0.2, "{y:?}");
    }
    let table = [
        cell(&(times_12pt("X", zero) + &times_12pt("A", ""))),
        times_12pt("B", ""),
        GRIDLESS_SECTION.to_string(),
    ]
    .concat();
    let y = mac_baselines(&table, &["A", "B"]);
    assert!((y[1] - y[0] - 13.8).abs() < 0.8, "{y:?}");

    // A row of nothing else takes no room.
    let row = |paragraphs: &str| {
        let body = [paragraphs, &times_12pt("B", ""), GRIDLESS_SECTION].concat();
        mac_baselines(&body, &["B"])[0]
    };
    assert!((row(&cell(&times_12pt("X", zero))) - row("")).abs() < 0.8);

    let between = |section: &str, spacing: &str| {
        let body = [
            times_12pt("A", ""),
            times_12pt("X", spacing),
            times_12pt("B", ""),
            section.to_string(),
        ]
        .concat();
        let y = mac_baselines(&body, &["A", "X", "B"]);
        [y[1] - y[0], y[2] - y[1]]
    };
    let around = r#"<w:spacing w:before="200" w:after="100" w:line="0"/>"#;
    let spaced = between(GRIDLESS_SECTION, around);
    let single = between(GRIDLESS_SECTION, "");
    // The first line of the page starts at its 72pt margin.
    let ascent = mac_baselines(&(times_12pt("A", "") + GRIDLESS_SECTION), &["A"])[0] - 72.0;
    for (gap, expected) in spaced
        .into_iter()
        .zip([single[0] - ascent + 10.0, 5.0 + ascent])
    {
        assert!((gap - expected).abs() < 0.2, "{spaced:?}");
    }
    let characters = grid.replace("lines", "linesAndChars");
    assert_eq!(between(&characters, around), between(grid, around));
    let exact = between(
        GRIDLESS_SECTION,
        r#"<w:spacing w:line="0" w:lineRule="exact"/>"#,
    );
    assert_eq!(exact, single);
}

/// Word for Mac 16.118 kerns text under `w:kern`, but not automatic numbers.
#[test]
fn mac_automatic_numbers_do_not_take_the_kerning_of_the_mark() {
    let mark = RunProperties {
        kerning: Some(1.0),
        ..RunProperties::default()
    };
    for (platform, kerning) in [
        (WordLayoutPlatform::Mac, None),
        (WordLayoutPlatform::Windows, Some(1.0)),
    ] {
        let _platform = RestorePlatform::after_setting(platform);
        for level in [None, Some(RunProperties::default())] {
            let label = <CanvasRenderer>::merge_numbering_run_props(level, Some(&mark));
            assert_eq!(label.unwrap().kerning, kerning, "{platform:?}");
        }
    }
}

#[test]
fn scaled_yu_mincho_lines_are_as_tall_as_word_for_mac_sets_them() {
    let _platform = RestorePlatform::after_setting(WordLayoutPlatform::Mac);
    let height = |scale: &str| {
        let body = format!(
            r#"{}<w:p><w:r><w:rPr><w:rFonts w:ascii="游明朝" w:hAnsi="游明朝" w:eastAsia="游明朝"/>{scale}<w:sz w:val="20"/></w:rPr><w:t>あ</w:t></w:r></w:p>{}{GRIDLESS_SECTION}"#,
            times_12pt("A", ""),
            times_12pt("B", ""),
        );
        let y = mac_baselines(&body, &["A", "B"]);
        y[1] - y[0] - 13.8
    };
    let plain = height("");
    let scaled = height(r#"<w:w w:val="85"/>"#);
    assert!((plain - 14.33).abs() < 0.15, "{plain}");
    assert!((scaled - 16.73).abs() < 0.15, "{scaled}");
}

/// A long word set in two runs has no gap to widen: neither platform parts it
/// between the runs.
#[test]
fn justified_line_without_a_gap_keeps_its_runs_together() {
    for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
        let _platform = RestorePlatform::after_setting(platform);
        let end_of_line = |alignment: &str| {
            let run = |bold: &str, text: &str| {
                format!(
                    r#"<w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/>{bold}<w:sz w:val="24"/></w:rPr><w:t>{text}</w:t></w:r>"#
                )
            };
            let body = format!(
                r#"<w:p><w:pPr><w:jc w:val="{alignment}"/></w:pPr>{}{}</w:p>{GRIDLESS_SECTION}"#,
                run("", &"m".repeat(20)),
                run("<w:b/>", &"w".repeat(80)),
            );
            let data = super::section_tests::build_docx_with_body(&body);
            let document = futures::executor::block_on(crate::word_document::WordDocument::load(
                &data,
                &Options::default(),
            ))
            .expect("load");
            ops(document.document.as_ref().expect("document"))
                .iter()
                .find_map(|op| match op {
                    Op::FillText(text, x, _) if text.starts_with('w') => Some(*x),
                    _ => None,
                })
                .expect("the second run")
        };
        assert!((end_of_line("both") - end_of_line("left")).abs() < 0.01);
    }
}

/// Word for Windows prints a table of contents' links in the text's colour,
/// without the underline of their Hyperlink style
/// (tests/word-oracle/windows/feature-probe-w6-fields-7: every text record of
/// toc-current's page 1 is black and no rule is drawn, while the same export
/// has coloured text and drawn underlines in other probes).
#[test]
fn a_table_of_contents_is_drawn_as_text_not_as_links() {
    let colors = |data: &[u8], text: &str| {
        let document = futures::executor::block_on(crate::word_document::WordDocument::load(
            data,
            &Options::default(),
        ))
        .expect("load");
        let mut renderer = recording_renderer();
        renderer.sync_word_document(&document);
        renderer
            .render(
                document.document.as_ref().expect("document"),
                &Options::default(),
            )
            .expect("render");
        let mut color = String::new();
        let mut drawn = String::new();
        let mut colors = std::collections::BTreeSet::new();
        for op in renderer.host.painter().inner().ops() {
            match op {
                Op::SetFillStyle(value) | Op::SetStrokeStyle(value) => color = value,
                Op::FillText(value, ..) | Op::FillShapedText(value, ..) => {
                    drawn.push_str(&value);
                    colors.insert(color.to_ascii_lowercase());
                }
                Op::Stroke | Op::FillRect(..) => {
                    colors.insert(color.to_ascii_lowercase());
                }
                _ => {}
            }
        }
        assert!(drawn.contains(text), "{drawn}");
        colors
    };
    let fixture = |name: &str| {
        std::fs::read(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../public/fixtures")
                .join(name),
        )
        .expect("read fixture")
    };
    let blue = |colors: &std::collections::BTreeSet<String>| {
        colors
            .iter()
            .any(|color| ["#0563c1", "#467886"].contains(&color.as_str()))
    };
    for name in [
        "word-windows-feature-probe-w6-fields-w6-fields-toc-current.docx",
        "toc.docx",
    ] {
        let drawn = colors(&fixture(name), "1");
        assert!(!blue(&drawn), "{name}: {drawn:?}");
    }
    // Any other link keeps its colour.
    let ordinary =
        r#"<w:p><w:hyperlink w:anchor="part"><w:r><w:t>Test</w:t></w:r></w:hyperlink></w:p>"#;
    let drawn = colors(&super::section_tests::build_docx_with_body(ordinary), "T");
    assert!(blue(&drawn), "{drawn:?}");
}

/// With field codes shown, a table of contents is its code once, on one line
/// with what follows the field: its entries and their marks are hidden.
#[test]
fn a_table_of_contents_shows_its_code_once() {
    let data = std::fs::read(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../public/fixtures/toc.docx"),
    )
    .expect("read fixture");
    let document = futures::executor::block_on(crate::word_document::WordDocument::load(
        &data,
        &Options::default(),
    ))
    .expect("load");
    let mut renderer = recording_renderer();
    renderer.sync_word_document(&document);
    renderer.set_field_code_display(Some(crate::fields::field_code_display(
        &document,
        &crate::fields::FieldCodeView {
            all: true,
            ..Default::default()
        },
    )));
    renderer
        .render(
            document.document.as_ref().expect("document"),
            &Options::default(),
        )
        .expect("render");
    let mut lines: Vec<(f64, String)> = Vec::new();
    for op in renderer.host.painter().inner().ops() {
        if let Op::FillText(text, _, y) | Op::FillShapedText(text, _, y) = op {
            match lines.last_mut() {
                Some((line, drawn)) if (*line - y).abs() < 1.0 => drawn.push_str(&text),
                _ => lines.push((y, text)),
            }
        }
    }
    let codes: Vec<&String> = lines
        .iter()
        .map(|(_, line)| line)
        .filter(|line| line.contains("TOC"))
        .collect();
    assert_eq!(codes.len(), 1, "{lines:?}");
    assert!(codes[0].contains('i'), "{lines:?}");
    assert!(!lines
        .iter()
        .any(|(_, line)| line.contains("bbb1") || line.contains("....")));
}

/// A comment on a formula or date put in with its result leaves a run of the
/// field holding only the comment's mark. It drew the result once more.
#[test]
fn a_comment_on_an_inserted_field_does_not_repeat_its_result() {
    use crate::headless_api::apply_headless_commands_to_document;
    use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
    let body = r#"<w:p/><w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:p/>"#;
    let date = |paragraph| HeadlessCommand::InsertDateTimeField {
        start_paragraph: paragraph,
        start_offset: 0,
        end_paragraph: paragraph,
        end_offset: 0,
        time: false,
        format: "yyyy/MM/dd".into(),
        cached_text: "7".into(),
    };
    let formula = HeadlessCommand::InsertTableFormula {
        paragraph: 1,
        offset: 0,
        formula: "=3+4".into(),
        number_format: None,
    };
    for (paragraph, insert) in [(0, date(0)), (1, date(1)), (1, formula)] {
        let mut word_doc = futures::executor::block_on(crate::word_document::WordDocument::load(
            &super::section_tests::build_docx_with_body(body),
            &Options::default(),
        ))
        .expect("load");
        let name = format!("{insert:?}");
        let commands = vec![
            insert,
            HeadlessCommand::AddComment {
                start_paragraph: paragraph,
                start_offset: Some(0),
                end_paragraph: paragraph,
                end_offset: Some(1),
                text: "c".into(),
                author: None,
                initials: None,
                date: None,
            },
        ];
        apply_headless_commands_to_document(&mut word_doc, &HeadlessEditRequest { commands })
            .expect("edit");
        let shown = ops(word_doc.document.as_ref().expect("document"))
            .iter()
            .filter(|op| matches!(op, Op::FillText(text, ..) if text == "7"))
            .count();
        assert_eq!(shown, 1, "{name}");
    }
}

/// A field whose result is not in its run sizes its line by that result, as
/// the same characters typed do: beside Japanese text in a shorter face, a
/// Calibri date was cut off at the bottom of its table row.
#[test]
fn a_fields_result_sizes_its_line_as_typed_text_does() {
    const FACE: &str = r#"<w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="ＭＳ 明朝"/><w:sz w:val="40"/></w:rPr>"#;
    let typed = format!(r#"<w:r>{FACE}<w:t>8/9</w:t></w:r>"#);
    let fields = [
        format!(r#"<w:fldSimple w:instr=" AUTHOR ">{typed}</w:fldSimple>"#),
        format!(r#"<w:fldSimple w:instr=" AUTHOR " w:fldLock="true">{typed}</w:fldSimple>"#),
        format!(
            r#"<w:r>{FACE}<w:fldChar w:fldCharType="begin"/></w:r><w:r>{FACE}<w:instrText> SAVEDATE </w:instrText></w:r><w:r>{FACE}<w:fldChar w:fldCharType="separate"/></w:r>{typed}<w:r>{FACE}<w:fldChar w:fldCharType="end"/></w:r>"#
        ),
    ];
    for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
        let _platform = RestorePlatform::after_setting(platform);
        for before in [format!(r#"<w:r>{FACE}<w:t>あ</w:t></w:r>"#), String::new()] {
            let below = |content: &str| {
                let paragraph = format!("<w:p>{before}{content}</w:p>");
                let cell = format!(
                    r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr>{paragraph}</w:tc></w:tr></w:tbl><w:p><w:r><w:t>Q</w:t></w:r></w:p>"#
                );
                let body = format!("{paragraph}<w:p><w:r><w:t>Q</w:t></w:r></w:p>");
                [cell, body].map(|xml| legacy_option_baselines(&xml, "otherOption", 15, &["Q"])[0])
            };
            let wanted = below(&typed);
            for field in &fields {
                assert_eq!(below(field), wanted, "{platform:?} {before:?} {field}");
            }
        }
    }
}
