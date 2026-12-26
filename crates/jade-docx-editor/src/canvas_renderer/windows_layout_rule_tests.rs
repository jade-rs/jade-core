//! Layout rules of Word for Windows 16.0.19127 that Word for Mac was not seen
//! to share: every test also pins the layout the Mac mode keeps. The distances
//! are Word's own, in points, from printed test documents.

use super::recording_host::RecordingHost;
use super::*;
use crate::word_document::WordDocument;
use jade_docx_reader::word_platform::{set_word_layout_platform, WordLayoutPlatform};
use jade_painter::recording::{Op, RecordingPainter};
use std::io::Write;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";

/// A 12pt Times New Roman document on a Letter page with 1in margins, whose
/// list 1 has `level` as the content of its first level.
pub(super) fn package(body: &str, level: &str, styles: &str, mode: Option<u32>) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    let part = |name: &str, kind: &str| {
        format!(
            r#"<Override PartName="/word/{name}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#
        )
    };
    let relation = |id: &str, name: &str, target: &str| {
        format!(r#"<Relationship Id="{id}" Type="{R}/{name}" Target="{target}"/>"#)
    };
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="{PACKAGE}/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>{}{}{}</Types>"#,
                part("document", "document.main"),
                part("styles", "styles"),
                part("numbering", "numbering") + &part("settings", "settings"),
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{PACKAGE}/relationships">{}</Relationships>"#,
                relation("r1", "officeDocument", "word/document.xml")
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="{PACKAGE}/relationships">{}{}</Relationships>"#,
                relation("r1", "styles", "styles.xml"),
                relation("r2", "numbering", "numbering.xml")
                    + &relation("r3", "settings", "settings.xml"),
            ),
        ),
        (
            "word/styles.xml",
            format!(
                r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="24"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>{styles}</w:styles>"#
            ),
        ),
        (
            "word/numbering.xml",
            format!(
                r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/>{level}</w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
            ),
        ),
        (
            "word/settings.xml",
            format!(
                r#"<w:settings xmlns:w="{W}">{}</w:settings>"#,
                mode.map_or(String::new(), |mode| format!(
                    r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>"#
                )),
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document xmlns:w="{W}"><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            ),
        ),
    ];
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        for (path, content) in parts {
            zip.start_file(path, SimpleFileOptions::default())
                .expect("start entry");
            zip.write_all(content.as_bytes()).expect("write entry");
        }
        zip.finish().expect("finish package");
    }
    cursor.into_inner()
}

/// Restores Windows, the thread's default, when a test ends or fails.
pub(super) struct Platform;

impl Drop for Platform {
    fn drop(&mut self) {
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }
}

/// The origin, in points, of the first glyph drawn as each of `marks` on
/// `platform`. Every character is 7.5pt wide.
fn origins(platform: WordLayoutPlatform, body: &str, level: &str, marks: &str) -> Vec<(f64, f64)> {
    styled_origins(platform, body, level, "", None, marks)
}

/// [`origins`] in a document that also defines `styles` and may declare a
/// compatibility mode.
pub(super) fn styled_origins(
    platform: WordLayoutPlatform,
    body: &str,
    level: &str,
    styles: &str,
    mode: Option<u32>,
    marks: &str,
) -> Vec<(f64, f64)> {
    let _restore = Platform;
    set_word_layout_platform(platform);
    let model = futures::executor::block_on(WordDocument::load(
        &package(body, level, styles, mode),
        &Options::default(),
    ))
    .expect("load");
    let painter = RecordingPainter::with_width_per_char(10.0);
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: painter.clone(),
        }),
        false,
    )
    .expect("paged recording renderer");
    renderer.set_style_context(model.styles_part.clone().map(Rc::new), None);
    renderer.mark_full_repaint();
    renderer
        .render_with_numbering(
            model.document.as_ref().expect("document"),
            &Options::default(),
            model.numbering_part.as_ref(),
            None,
            None,
            None,
        )
        .expect("render");
    let ops = painter.ops();
    marks
        .chars()
        .map(|mark| {
            ops.iter()
                .find_map(|op| match op {
                    Op::FillText(text, x, y) if text.starts_with(mark) => {
                        Some((x * 0.75, y * 0.75))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{platform:?}: no {mark:?}"))
        })
        .collect()
}

/// The distances between the baselines of successive `marks`.
fn line_steps(platform: WordLayoutPlatform, body: &str, level: &str, marks: &str) -> Vec<f64> {
    origins(platform, body, level, marks)
        .windows(2)
        .map(|pair| pair[1].1 - pair[0].1)
        .collect()
}

#[track_caller]
fn assert_near(actual: &[f64], expected: &[f64]) {
    assert!(
        actual.len() == expected.len()
            && actual
                .iter()
                .zip(expected)
                .all(|(actual, expected)| (actual - expected).abs() <= 0.2),
        "{actual:?}, expected {expected:?}"
    );
}

const WINDOWS: WordLayoutPlatform = WordLayoutPlatform::Windows;
const MAC: WordLayoutPlatform = WordLayoutPlatform::Mac;

fn paragraph(properties: &str, text: &str) -> String {
    format!("<w:p><w:pPr>{properties}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn cell(width: u32, properties: &str, content: &str) -> String {
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>{properties}</w:tcPr>{content}</w:tc>"#
    )
}

/// A fixed-layout table over a grid of 100pt columns, with `properties` in
/// its `w:tblPr` and single rules of `size` eighths of a point.
fn table(properties: &str, size: u32, rows: &[Vec<String>]) -> String {
    let borders: String = ["top", "left", "bottom", "right", "insideH", "insideV"]
        .iter()
        .filter(|_| size > 0)
        .map(|side| {
            format!(r#"<w:{side} w:val="single" w:sz="{size}" w:space="0" w:color="auto"/>"#)
        })
        .collect();
    let grid = r#"<w:gridCol w:w="2000"/>"#.repeat(rows[0].len());
    let rows: String = rows
        .iter()
        .map(|cells| format!("<w:tr>{}</w:tr>", cells.concat()))
        .collect();
    format!(
        r#"<w:tbl><w:tblPr>{properties}<w:tblBorders>{borders}</w:tblBorders><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>"#
    )
}

fn texts(widths: &[u32], marks: &str) -> Vec<String> {
    widths
        .iter()
        .zip(marks.chars())
        .map(|(width, mark)| cell(*width, "", &paragraph("", &mark.to_string())))
        .collect()
}

#[test]
fn an_empty_label_keeps_its_suffix_space() {
    let item = paragraph(
        r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#,
        "A",
    );
    let level = r#"<w:numFmt w:val="none"/><w:suff w:val="space"/><w:lvlText w:val=""/>"#;
    for (platform, x) in [(WINDOWS, 79.5), (MAC, 72.0)] {
        assert_near(&[origins(platform, &item, level, "A")[0].0], &[x]);
    }
}

/// The bottom rule and its space have to fit the page with the last line.
#[test]
fn a_bottom_border_past_the_page_foot_moves_its_line() {
    let exact = r#"<w:spacing w:line="400" w:lineRule="exact"/>"#;
    let fill = |count: usize| paragraph(exact, "x").repeat(count);
    let ruled = format!(
        r#"<w:pBdr><w:bottom w:val="single" w:sz="48" w:space="4" w:color="auto"/></w:pBdr>{exact}"#
    );
    // 31 lines leave 28pt: 20pt for the line, and 10 for the rule.
    let late = [fill(31), paragraph(&ruled, "A")].concat();
    assert!(origins(WINDOWS, &late, "", "A")[0].1 < 100.0);
    assert!(origins(MAC, &late, "", "A")[0].1 > 690.0);
    // Without the rule it stays, and so does a ruled line one line earlier.
    let plain = [fill(31), paragraph(exact, "A")].concat();
    assert!(origins(WINDOWS, &plain, "", "A")[0].1 > 690.0);
    let early = [fill(30), paragraph(&ruled, "A")].concat();
    assert!(origins(WINDOWS, &early, "", "A")[0].1 > 670.0);
}

/// The top rule of a paragraph that opens a page after an automatic break
/// pushes its text down like anywhere else.
#[test]
fn a_top_border_takes_its_room_after_an_automatic_page_break() {
    let exact = r#"<w:spacing w:line="400" w:lineRule="exact"/>"#;
    let ruled = format!(
        r#"<w:pBdr><w:top w:val="single" w:sz="48" w:space="4" w:color="auto"/></w:pBdr>{exact}"#
    );
    let opening =
        |properties: &str| [paragraph(exact, "x").repeat(32), paragraph(properties, "A")].concat();
    for (platform, room) in [(WINDOWS, 10.0), (MAC, 0.0)] {
        let ruled = origins(platform, &opening(&ruled), "", "A")[0].1;
        let plain = origins(platform, &opening(exact), "", "A")[0].1;
        assert!(plain < 100.0, "{platform:?}: {plain}");
        assert_near(&[ruled - plain], &[room]);
    }
}

/// A cell's paragraphs take the neighbours of `w:contextualSpacing` in
/// document order: the paragraphs around the table and the cells beside them.
#[test]
fn contextual_spacing_reaches_across_cells_and_tables() {
    let spaced = |mark: &str| {
        paragraph(
            r#"<w:spacing w:before="240" w:after="240"/><w:contextualSpacing/>"#,
            mark,
        )
    };
    let rows = |marks: [&str; 4]| {
        marks
            .chunks(2)
            .map(|row| {
                row.iter()
                    .map(|mark| cell(2000, "", &spaced(mark)))
                    .collect()
            })
            .collect::<Vec<_>>()
    };
    let body = [
        spaced("A"),
        table("", 0, &rows(["B", "C", "D", "E"])),
        spaced("F"),
    ]
    .concat();
    assert_near(&line_steps(WINDOWS, &body, "", "ABDF"), &[13.8, 13.8, 13.8]);
    assert_near(&line_steps(MAC, &body, "", "ABDF"), &[37.8, 37.8, 37.8]);

    // A paragraph of another style after B restores B's space. D follows the
    // mark that ends the row, not that paragraph.
    let mut cells = rows(["B", "C", "D", "E"]);
    cells[0][1] = cell(2000, "", &paragraph(r#"<w:pStyle w:val="Other"/>"#, "C"));
    let body = [spaced("A"), table("", 0, &cells), spaced("F")].concat();
    assert_near(&line_steps(WINDOWS, &body, "", "ABDF"), &[13.8, 25.8, 13.8]);

    // That mark has the default style, so styled paragraphs keep their space
    // between rows and below the table. D's own space after is still dropped
    // before E, and E's stands beside D's space before.
    let styled = [
        spaced("A"),
        table("", 0, &rows(["B", "C", "D", "E"])),
        spaced("F"),
    ]
    .concat()
    .replace("<w:spacing", r#"<w:pStyle w:val="Other"/><w:spacing"#);
    assert_near(
        &line_steps(WINDOWS, &styled, "", "ABDF"),
        &[13.8, 37.8, 25.8],
    );
}

/// Two tables in direct succession draw one rule, as wide as the wider one.
#[test]
fn tables_in_succession_share_the_rule_between_them() {
    let body = |upper: u32, lower: u32| {
        [
            table("", upper, &[texts(&[2000], "A")]),
            table("", lower, &[texts(&[2000], "B")]),
            paragraph("", "C"),
        ]
        .concat()
    };
    for (upper, lower, step) in [(24, 24, 16.8), (24, 4, 16.8), (4, 24, 16.8), (48, 8, 19.8)] {
        assert_near(&line_steps(WINDOWS, &body(upper, lower), "", "AB"), &[step]);
    }
    let mac = line_steps(MAC, &body(24, 24), "", "AB")[0];
    assert!(mac > 18.0, "Mac keeps both rules: {mac}");
    // A paragraph between the tables keeps both rules too.
    let apart = [
        table("", 24, &[texts(&[2000], "A")]),
        paragraph("", "X"),
        table("", 24, &[texts(&[2000], "B")]),
        paragraph("", "C"),
    ]
    .concat();
    assert_near(&line_steps(WINDOWS, &apart, "", "AXB"), &[16.8, 16.8]);
}

/// The vertical `w:tcMar` of one cell holds for its whole row.
#[test]
fn one_cells_vertical_margins_apply_to_the_row() {
    let row = |margins: &str| {
        let margins = format!("<w:tcMar>{margins}</w:tcMar>");
        let cells = vec![
            cell(2000, "", &paragraph("", "A")),
            cell(2000, &margins, &paragraph("", "B")),
        ];
        [
            table("", 0, &[cells, texts(&[2000; 2], "CD")]),
            paragraph("", "E"),
        ]
        .concat()
    };
    let top = row(r#"<w:top w:w="200" w:type="dxa"/>"#);
    let bottom = row(r#"<w:bottom w:w="300" w:type="dxa"/>"#);
    assert_near(&line_steps(WINDOWS, &top, "", "ABC"), &[0.0, 13.8]);
    assert_near(&line_steps(WINDOWS, &bottom, "", "ABC"), &[0.0, 28.8]);
}

/// `w:tcW` sizes the columns of a fixed-layout table of automatic width where
/// the saved grid disagrees.
#[test]
fn cell_widths_replace_a_stale_fixed_grid() {
    let body = table("", 0, &[texts(&[1500, 3000, 1500], "ABC")]);
    let steps = |platform| {
        origins(platform, &body, "", "ABC")
            .windows(2)
            .map(|pair| pair[1].0 - pair[0].0)
            .collect::<Vec<_>>()
    };
    assert_near(&steps(WINDOWS), &[75.0, 150.0]);
    assert_near(&steps(MAC), &[100.0, 100.0]);
}

/// A percentage `w:tblW` resolves against the text width without the outer
/// halves of the table's side rules, and scales a fixed grid to it.
#[test]
fn percentage_tables_scale_to_the_text_width_inside_their_rules() {
    let steps = |platform, percent: u32, size| {
        let width = format!(r#"<w:tblW w:w="{percent}" w:type="pct"/>"#);
        let body = table(&width, size, &[texts(&[2000; 3], "ABC")]);
        origins(platform, &body, "", "ABC")
            .windows(2)
            .map(|pair| pair[1].0 - pair[0].0)
            .collect::<Vec<_>>()
    };
    for (percent, size, column) in [
        (5000, 0, 156.0),
        (5000, 24, 155.0),
        (5000, 48, 154.0),
        (2500, 0, 78.0),
        (2500, 48, 77.0),
    ] {
        assert_near(&steps(WINDOWS, percent, size), &[column; 2]);
    }
    assert_near(&steps(MAC, 5000, 24), &[100.0; 2]);
}

/// Without a `w:tblW`, `w:tblCellSpacing` widens the table and leaves every
/// cell its `w:tcW`.
#[test]
fn cell_spacing_widens_a_table_of_automatic_width() {
    let steps = |platform, width: &str, spacing: u32, widths: &[u32]| {
        let properties = format!(r#"{width}<w:tblCellSpacing w:w="{spacing}" w:type="dxa"/>"#);
        let body = table(&properties, 4, &[texts(widths, "ABC")]);
        origins(platform, &body, "", "ABC")
            .windows(2)
            .map(|pair| pair[1].0 - pair[0].0)
            .collect::<Vec<_>>()
    };
    assert_near(&steps(WINDOWS, "", 60, &[2000; 3]), &[106.0; 2]);
    assert_near(
        &steps(WINDOWS, "", 120, &[1500, 3000, 2000]),
        &[87.0, 162.0],
    );
    // An absolute width keeps the table and narrows the cells instead.
    let fixed = r#"<w:tblW w:w="6000" w:type="dxa"/>"#;
    assert_near(&steps(WINDOWS, fixed, 60, &[2000; 3]), &[98.0; 2]);
    assert!(steps(MAC, "", 60, &[2000; 3])[0] < 101.0);
}

/// A label taller than its text lowers the first line by the difference of
/// the two ascents, once, whatever the line spacing; its descent adds nothing.
#[test]
fn a_tall_label_lowers_the_first_line() {
    let list = |spacing: &str| {
        let item = |mark| {
            paragraph(
                &format!(r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>{spacing}"#),
                mark,
            )
        };
        [paragraph(spacing, "A"), item("B"), paragraph(spacing, "C")].concat()
    };
    let level = |size: u32| {
        format!(
            r#"<w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:rPr><w:sz w:val="{size}"/></w:rPr>"#
        )
    };
    let wide = r#"<w:spacing w:line="360" w:lineRule="auto"/>"#;
    for (size, spacing, steps) in [
        (28, "", [15.7, 13.8]),
        (36, "", [19.4, 13.8]),
        (48, "", [25.0, 13.8]),
        (24, "", [13.8, 13.8]),
        (36, wide, [26.3, 20.7]),
        (
            36,
            r#"<w:spacing w:line="480" w:lineRule="atLeast"/>"#,
            [24.0, 24.0],
        ),
        (
            36,
            r#"<w:spacing w:line="280" w:lineRule="exact"/>"#,
            [14.0, 14.0],
        ),
    ] {
        assert_near(
            &line_steps(WINDOWS, &list(spacing), &level(size), "ABC"),
            &steps,
        );
    }
}

/// The same in a table cell, and for a paragraph without text.
#[test]
fn a_tall_label_lowers_cell_text_and_empty_paragraphs() {
    let item = |mark| {
        paragraph(
            r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#,
            mark,
        )
    };
    let level =
        r#"<w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:rPr><w:sz w:val="36"/></w:rPr>"#;
    let cells = vec![
        cell(3000, "", &[item("B"), paragraph("", "C")].concat()),
        cell(3000, "", &paragraph("", "D")),
    ];
    let body = [table("", 0, &[cells]), paragraph("", "E")].concat();
    assert_near(
        &line_steps(WINDOWS, &body, level, "DBCE"),
        &[5.6, 13.8, 13.8],
    );
    let empty = [paragraph("", "A"), item(""), item(""), paragraph("", "B")].concat();
    assert_near(
        &line_steps(WINDOWS, &empty, level, "A12B"),
        &[19.4, 19.4, 13.8],
    );
}

/// Word for Mac 16.118 counts the character spacing after the last character
/// when it aligns a line of a cell: 6pt condensed ends 6pt past the edge.
#[test]
fn mac_cell_alignment_counts_the_last_characters_spacing() {
    let x = |alignment: &str, spacing: i32| {
        let text = format!(
            r#"<w:p><w:pPr><w:jc w:val="{alignment}"/></w:pPr><w:r><w:rPr><w:spacing w:val="{spacing}"/></w:rPr><w:t>A</w:t></w:r></w:p>"#
        );
        let body = [
            table("", 0, &[vec![cell(2000, "", &text)]]),
            paragraph("", "z"),
        ]
        .concat();
        origins(MAC, &body, "", "A")[0].0
    };
    assert_near(
        &[
            x("right", -120) - x("right", 0),
            x("center", -120) - x("center", 0),
            x("left", -120) - x("left", 0),
        ],
        &[6.0, 3.0, 0.0],
    );
}

/// Word for Mac 16.118 widens a column whose `w:tcW` is too narrow for text
/// that may not break, and for the indent before it.
#[test]
fn mac_autofit_column_holds_bracketed_text_and_its_indent() {
    let next_cell = |text: &str, indent: u32| {
        let text = paragraph(
            &format!(r#"<w:ind w:left="{indent}" w:hanging="{indent}"/>"#),
            text,
        );
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="300"/><w:gridCol w:w="1000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>"#,
            cell(300, "", &text),
            cell(1000, "", &paragraph("", "Z"))
        );
        origins(MAC, &[body, paragraph("", "z")].concat(), "", "Z")[0].0
    };
    // Two characters may not break in `（ああ）` and three in `（あ）`, 7.5pt each.
    let two = next_cell("（ああ）", 0);
    let three = next_cell("（あ）", 0);
    let indented = next_cell("（あ）", 200);
    assert_near(&[three - two, indented - three], &[7.5, 10.0]);
}

const EXACT: &str = r#"<w:spacing w:line="400" w:lineRule="exact"/>"#;

/// `count` lines of 20pt; 32 of them fill a page to its last 8pt.
pub(super) fn filled(count: usize) -> String {
    paragraph(EXACT, "x").repeat(count)
}

/// Rows stay with the next while the first paragraph of their first cell has
/// `w:keepNext`, whatever the other cells say.
#[test]
fn rows_keep_with_the_next_by_their_first_cell() {
    let row = |keep: [&str; 2], mark: char| {
        vec![
            cell(2000, "", &paragraph(keep[0], &mark.to_string())),
            cell(2000, "", &paragraph(keep[1], "y")),
        ]
    };
    let body = |keep: [&str; 2]| {
        let rows: Vec<_> = "ABC"
            .chars()
            .map(|mark| row(keep, mark))
            .chain([row(["", ""], 'D')])
            .collect();
        [filled(30), table("", 4, &rows), paragraph("", "z")].concat()
    };
    // Four rows of 14.3pt do not fit in the last 48pt.
    let first = body(["<w:keepNext/>", ""]);
    assert!(origins(WINDOWS, &first, "", "A")[0].1 < 100.0);
    assert!(origins(MAC, &first, "", "A")[0].1 > 670.0);
    let second = body(["", "<w:keepNext/>"]);
    assert!(origins(WINDOWS, &second, "", "A")[0].1 > 670.0);
}

/// The text of a merged cell goes on beside the rows of the next page.
#[test]
fn a_merged_cell_continues_on_the_next_page_with_its_rows() {
    let merged: String = "ABCDEF"
        .chars()
        .map(|mark| paragraph("", &mark.to_string()))
        .collect();
    let rows: Vec<_> = "12345"
        .chars()
        .map(|mark| {
            let owner = if mark == '1' {
                cell(2000, r#"<w:vMerge w:val="restart"/>"#, &merged)
            } else {
                cell(2000, "<w:vMerge/>", "<w:p/>")
            };
            vec![owner, cell(2000, "", &paragraph("", &mark.to_string()))]
        })
        .collect();
    let body = [filled(30), table("", 4, &rows), paragraph("", "z")].concat();
    let found = origins(WINDOWS, &body, "", "ACDF1345z");
    // Word for Mac 16.118 lets the text run beside the rows as well.
    let mac = origins(MAC, &body, "", "ACDF1345z");
    assert!(mac[1].1 > 690.0 && mac[2].1 < 100.0, "{mac:?}");
    assert_near(&[mac[0].1 - mac[4].1, mac[2].1 - mac[6].1], &[0.0, 0.0]);
    let y = |index: usize| found[index].1;
    assert!(y(1) > 690.0 && y(5) > 690.0, "three rows stay: {found:?}");
    assert_near(&[y(0) - y(4), y(2) - y(6)], &[0.0, 0.0]);
    assert!(y(2) < 100.0, "{found:?}");
    // Two rows hold the last three lines: the last row grows for them.
    assert_near(
        &[y(3) - y(2), y(7) - y(6), y(8) - y(3)],
        &[27.6, 14.3, 14.3],
    );
}

/// Text takes the space beside a floating table from 18pt on, and an anchor
/// to the text column is one to the margins.
#[test]
fn text_beside_a_floating_table_needs_eighteen_points() {
    let body = |anchor: &str, x: u32| {
        let position = format!(
            r#"<w:tblpPr w:vertAnchor="text" w:horzAnchor="{anchor}" w:tblpX="{x}" w:tblpY="1"/>"#
        );
        [
            table(&position, 4, &[texts(&[2000], "T")]),
            paragraph("", "A b c d e f g h i j k l m n o p q r s t u v w x y z"),
        ]
        .concat()
    };
    for anchor in ["margin", "text"] {
        assert_near(
            &[origins(WINDOWS, &body(anchor, 700), "", "A")[0].0],
            &[72.0],
        );
        assert!(origins(WINDOWS, &body(anchor, 300), "", "A")[0].0 > 180.0);
    }
    assert_eq!(
        origins(WINDOWS, &body("margin", 700), "", "T"),
        origins(WINDOWS, &body("text", 700), "", "T"),
    );
}

/// A table at the page foot narrows no line of the next page.
#[test]
fn a_table_at_the_page_foot_leaves_the_next_page_alone() {
    let position = r#"<w:tblpPr w:vertAnchor="margin" w:horzAnchor="margin" w:tblpX="1" w:tblpYSpec="bottom"/>"#;
    let lines = "<w:r><w:t>x</w:t><w:br/></w:r>".repeat(33);
    let body = format!(
        r#"{}<w:p><w:pPr>{EXACT}</w:pPr>{lines}<w:r><w:t>A</w:t></w:r></w:p>"#,
        table(position, 4, &[texts(&[2000], "T")]),
    );
    let found = origins(WINDOWS, &body, "", "TA");
    assert!(found[0].1 > 690.0 && found[1].1 < 130.0, "{found:?}");
    assert_near(&[found[1].0], &[72.0]);
}

/// The space after the last paragraph counts when a page is justified.
#[test]
fn a_justified_page_keeps_the_last_space_after() {
    let body = |after: u32| {
        let section = format!(
            r#"<w:spacing w:after="{after}"/><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:vAlign w:val="both"/></w:sectPr>"#
        );
        [
            paragraph("", "A"),
            paragraph(&section, "B"),
            paragraph("", "C"),
        ]
        .concat()
    };
    let step = |platform, after| line_steps(platform, &body(after), "", "AB")[0];
    assert_near(&[step(WINDOWS, 0) - step(WINDOWS, 400)], &[20.0]);
    assert_near(&[step(MAC, 0) - step(MAC, 400)], &[0.0]);
}

/// Half of a nested table's outer rule moves its text once more.
#[test]
fn a_nested_tables_wide_rule_moves_its_text() {
    let x = |platform, size: u32| {
        let inner = table("", size, &[texts(&[1000], "A")]);
        let outer = vec![vec![cell(4000, "", &(inner + "<w:p/>"))]];
        let body = [table("", 4, &outer), paragraph("", "z")].concat();
        styled_origins(platform, &body, "", "", Some(15), "A")[0].0
    };
    assert_near(&[x(WINDOWS, 36) - x(WINDOWS, 4)], &[3.75]);
}

/// Two columns share a table between its rows, and lines that stay together
/// move together.
#[test]
fn balanced_columns_split_tables_and_keep_lines() {
    let balanced = |content: &str| {
        let section = |columns: &str| {
            format!(
                r#"<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>{columns}</w:sectPr>"#
            )
        };
        format!(
            "{content}<w:p><w:pPr>{}</w:pPr></w:p>{}{}",
            section(r#"<w:cols w:num="2" w:space="720"/>"#),
            paragraph(&section(""), "Z"),
            paragraph("", "z"),
        )
    };
    let rows: Vec<_> = "ABCD"
        .chars()
        .map(|mark| texts(&[2000], &mark.to_string()))
        .collect();
    let found = origins(WINDOWS, &balanced(&table("", 4, &rows)), "", "ABCD");
    assert!(found[1].0 < 100.0 && found[2].0 > 300.0, "{found:?}");
    assert_near(
        &[found[0].1 - found[2].1, found[1].1 - found[3].1],
        &[0.0, 0.0],
    );

    let kept = [
        paragraph("", "A"),
        paragraph("<w:keepNext/>", "B"),
        paragraph("<w:keepNext/>", "C"),
        paragraph("<w:keepNext/>", "D"),
        paragraph("", "E"),
    ]
    .concat();
    let found = origins(WINDOWS, &balanced(&kept), "", "ABE");
    assert!(
        found[0].0 < 100.0 && found[1].0 > 300.0 && found[2].0 > 300.0,
        "{found:?}"
    );
    assert_near(&[found[0].1 - found[1].1], &[0.0]);
}

/// A numbering without a level prints no number and leaves the paragraph its
/// own hanging indent.
#[test]
fn a_numbering_without_a_level_keeps_the_hanging_indent() {
    let level = r#"<w:pStyle w:val="Other"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/>"#;
    let styles = r#"<w:style w:type="paragraph" w:styleId="Other"><w:name w:val="Other"/><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Own"><w:name w:val="Own"/><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:style>"#;
    let body = paragraph(r#"<w:pStyle w:val="Own"/>"#, "A");
    for (platform, x) in [(WINDOWS, 90.0), (MAC, 108.0)] {
        assert_near(
            &[styled_origins(platform, &body, level, styles, None, "A")[0].0],
            &[x],
        );
    }
}

/// A table style's size sets the height of the lines in its cells, unless
/// the Normal style names a size.
#[test]
fn a_table_styles_size_sets_the_line_height() {
    let style = |normal: &str| {
        format!(
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Body"><w:name w:val="Body"/>{normal}</w:style><w:style w:type="table" w:styleId="Large"><w:name w:val="Large"/><w:rPr><w:sz w:val="48"/></w:rPr></w:style>"#
        )
    };
    let body = [
        table(
            r#"<w:tblStyle w:val="Large"/>"#,
            4,
            &[texts(&[2000], "A"), texts(&[2000], "B")],
        ),
        paragraph("", "z"),
    ]
    .concat();
    let step = |normal: &str| {
        let found = styled_origins(WINDOWS, &body, "", &style(normal), None, "AB");
        found[1].1 - found[0].1
    };
    assert_near(&[step("")], &[28.1]);
    assert_near(&[step(r#"<w:rPr><w:sz w:val="22"/></w:rPr>"#)], &[13.1]);
}

/// An automatic table sizes its columns from their contents, whatever its
/// saved grid: here each column is its text and its 5.4pt side margins.
#[test]
fn automatic_tables_size_columns_from_their_contents() {
    let cell = |text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
        )
    };
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblCellMar><w:left w:w="108" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}{}</w:tr></w:tbl>{}"#,
        cell("Axx"),
        cell("Byyyyy"),
        cell("C"),
        paragraph("", "z"),
    );
    let steps = |platform| {
        origins(platform, &body, "", "ABC")
            .windows(2)
            .map(|pair| pair[1].0 - pair[0].0)
            .collect::<Vec<_>>()
    };
    assert_near(&steps(WINDOWS), &[33.3, 55.8]);
    assert_near(&steps(MAC), &[100.0, 100.0]);
}

/// A continuous section of columns starting down the page: its first
/// paragraph's before spacing collapses against the after spacing of the
/// empty paragraph ending the previous section, and a paragraph that
/// balancing moves to the next column keeps its before spacing there.
#[test]
fn a_column_section_keeps_before_spacing_at_each_column_top() {
    let section = |kind: &str, columns: &str| {
        format!(
            r#"<w:sectPr>{kind}<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/>{columns}</w:sectPr>"#
        )
    };
    let before = r#"<w:spacing w:before="240" w:after="0"/>"#;
    let body = [
        paragraph(r#"<w:spacing w:after="200"/>"#, "A"),
        format!(
            r#"<w:p><w:pPr><w:spacing w:after="120"/>{}</w:pPr></w:p>"#,
            section("", "")
        ),
        paragraph(before, "B"),
        paragraph(before, "C"),
        paragraph(before, "D"),
        paragraph(before, "E"),
        format!(
            r#"<w:p><w:pPr>{}</w:pPr></w:p>"#,
            section(
                r#"<w:type w:val="continuous"/>"#,
                r#"<w:cols w:num="2" w:space="720"/>"#
            )
        ),
        // A continuous section after them balances the columns.
        format!(
            r#"<w:p><w:pPr>{}</w:pPr><w:r><w:t>z</w:t></w:r></w:p>"#,
            section(r#"<w:type w:val="continuous"/>"#, "")
        ),
    ]
    .concat();
    let found = origins(WINDOWS, &body, "", "ABCDE");
    assert!(found[3].0 > 300.0 && found[2].0 < 100.0, "{found:?}");
    // 13.8pt of line, 10pt after A and the 6pt of before left after the
    // mark's 6pt; the next column's first paragraph takes all of its 12pt.
    assert_near(
        &[found[1].1 - found[0].1, found[3].1 - found[1].1],
        &[29.8, 6.0],
    );
}

/// The rows of a row-level content control holding two or more rows stand
/// apart from the rows around them by the rule between.
#[test]
fn a_row_level_control_of_rows_sets_them_apart() {
    let row = |mark: &str| format!("<w:tr>{}</w:tr>", texts(&[2000], mark)[0]);
    let control =
        |rows: &str| format!("<w:sdt><w:sdtPr/><w:sdtContent>{rows}</w:sdtContent></w:sdt>");
    let body = |rows: String| {
        let table = table("", 4, &[texts(&[2000], "@")])
            .replace(&format!("<w:tr>{}</w:tr>", texts(&[2000], "@")[0]), &rows);
        [table, paragraph("", "z")].concat()
    };
    let grouped = body(row("A") + &control(&(row("B") + &row("C"))) + &row("D"));
    let single = body(row("A") + &control(&row("B")) + &row("C") + &row("D"));
    let plain = line_steps(
        WINDOWS,
        &body(row("A") + &row("B") + &row("C") + &row("D")),
        "",
        "ABCD",
    );
    let step = plain[0];
    assert_near(
        &line_steps(WINDOWS, &grouped, "", "ABCD"),
        &[step + 0.5, step, step + 0.5],
    );
    assert_near(&line_steps(WINDOWS, &single, "", "ABCD"), &[step; 3]);
    assert_near(
        &line_steps(MAC, &grouped, "", "ABCD"),
        &line_steps(
            MAC,
            &body(row("A") + &row("B") + &row("C") + &row("D")),
            "",
            "ABCD",
        ),
    );
}

/// Beside a centred floating table, a word that neither narrow side holds
/// leaves the words before it in the first side and goes on below the table.
#[test]
fn a_word_too_wide_for_both_sides_of_a_floating_table_goes_below_it() {
    let cell = |mark: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="4140" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{mark}</w:t></w:r></w:p></w:tc>"#
        )
    };
    let rows: String = (0..3)
        .map(|_| format!("<w:tr>{}{}</w:tr>", cell("R"), cell("S")))
        .collect();
    let body = format!(
        r#"<w:p><w:r><w:t>H</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblW w:w="8280" w:type="dxa"/><w:tblLayout w:type="fixed"/><w:tblpPr w:horzAnchor="margin" w:vertAnchor="text" w:tblpXSpec="center" w:tblpY="0" w:leftFromText="0" w:rightFromText="0"/><w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="4140"/><w:gridCol w:w="4140"/></w:tblGrid>{rows}</w:tbl><w:p><w:r><w:t>A WXYZWORD B</w:t></w:r></w:p><w:p><w:r><w:t>N</w:t></w:r></w:p>"#
    );
    for mode in [Some(12), Some(15)] {
        let found = styled_origins(WINDOWS, &body, "", "", mode, "RAWN");
        // "A" shares the first row's line in the 27pt on the left.
        assert_near(&[found[1].0, found[1].1 - found[0].1], &[72.0, 0.0]);
        // The word starts the line below the table's three rows.
        assert_near(&[found[2].0, found[2].1 - found[0].1], &[72.0, 41.4]);
    }
}
