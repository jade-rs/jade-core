//! Text in a table cell flows around the text boxes that cell anchors, at the
//! coordinates Word for Mac 16.118 prints.

use super::recording_host::RecordingHost;
use super::windows_layout_rule_tests::{package, Platform};
use super::*;
use crate::word_document::WordDocument;
use jade_docx_reader::word_platform::{set_word_layout_platform, WordLayoutPlatform};
use jade_painter::recording::{Op, RecordingPainter};

const WORDS: &str = "Axx Bxx Cxx Dxx Exx Fxx Gxx Hxx Ixx Jxx Kxx Lxx";
/// The cell's text is 180.7pt wide.
const LANE_BESIDE_40PT: f64 = (180.7 - 40.0) / 2.0;

/// A cell paragraph of `text` anchoring a `width` x `height` pt box, `top` pt
/// below its own top, placed horizontally by `position`.
fn boxed(wrap: &str, position: &str, (width, height): (i64, i64), top: i64, text: &str) -> String {
    let emu = |points: i64| points * 12_700;
    format!(
        r#"<w:p><w:r><w:drawing><wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column">{position}</wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>{}</wp:posOffset></wp:positionV><wp:extent cx="{cx}" cy="{cy}"/>{wrap}<wp:docPr id="1" name="Box"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>o</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r><w:r><w:t>{text}</w:t></w:r></w:p>"#,
        emu(top),
        cx = emu(width),
        cy = emu(height),
    )
}

fn paragraph(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn square(side: &str) -> String {
    format!(r#"<wp:wrapSquare wrapText="{side}"/>"#)
}

const CENTER: &str = "<wp:align>center</wp:align>";

/// A one-column table of `cells`, a row each, then a paragraph "Zxx".
fn table(cells: &[String], cell_properties: &str) -> String {
    let rows: String = cells
        .iter()
        .map(|cell| {
            format!(r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="3830" w:type="dxa"/>{cell_properties}</w:tcPr>{cell}</w:tc></w:tr>"#)
        })
        .collect();
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="3830" w:type="dxa"/><w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="108" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="3830"/></w:tblGrid>{rows}</w:tbl>{}"#,
        paragraph("Zxx")
    )
}

/// Where each word starts, in points from the first word of the same table
/// without a box, which has the same first line. Characters are 7.5pt wide.
fn words(
    platform: WordLayoutPlatform,
    mode: u32,
    body: &str,
    marks: &str,
) -> Vec<(char, f64, f64)> {
    let _restore = Platform;
    set_word_layout_platform(platform);
    let model = futures::executor::block_on(WordDocument::load(
        &package(body, "", "", Some(mode)),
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
                    Op::FillText(text, x, y) => text
                        .find(mark)
                        .map(|index| (mark, (x + index as f64 * 10.0) * 0.75, y * 0.75)),
                    Op::FillShapedText(text, clusters, y) => {
                        let index = text.find(mark)?;
                        Some((mark, clusters[index].1 * 0.75, y * 0.75))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{platform:?}: no {mark:?} in {ops:?}"))
        })
        .collect()
}

/// The positions in the table without a box: its first word and line pitch.
fn plain(platform: WordLayoutPlatform, mode: u32) -> (f64, f64, f64) {
    let at = words(platform, mode, &table(&[paragraph(WORDS)], ""), "AG");
    (at[0].1, at[0].2, at[1].2 - at[0].2)
}

/// Checks `(word, x, lines below the first)` of the first cell on the Mac.
#[track_caller]
fn assert_lanes(mode: u32, body: &str, expected: &[(char, f64, f64)]) {
    let (x, y, pitch) = plain(WordLayoutPlatform::Mac, mode);
    let marks: String = expected.iter().map(|(mark, ..)| mark).collect();
    for ((mark, at_x, at_y), (_, to_x, line)) in words(WordLayoutPlatform::Mac, mode, body, &marks)
        .into_iter()
        .zip(expected)
    {
        assert!(
            (at_x - x - to_x).abs() < 0.1 && (at_y - y - line * pitch).abs() < 0.1,
            "{mark}: {:.2} {:.2}, not {to_x:.2} {:.2}",
            at_x - x,
            at_y - y,
            line * pitch
        );
    }
}

#[test]
fn mac_cell_text_fills_the_larger_lane_beside_a_box() {
    let body = |position: &str| {
        table(
            &[boxed(&square("largest"), position, (40, 20), 0, WORDS)],
            "",
        )
    };
    let right = LANE_BESIDE_40PT + 40.0;
    let beside = |start: f64| {
        [
            ('A', start, 0.0),
            ('B', start + 30.0, 0.0),
            ('C', start, 1.0),
            ('E', 0.0, 2.0),
            ('K', 0.0, 3.0),
        ]
    };
    // Equal lanes: the right one, or the left one before mode 15.
    assert_lanes(15, &body(CENTER), &beside(right));
    assert_lanes(14, &body(CENTER), &beside(0.0));
    let offset = "<wp:posOffset>901700</wp:posOffset>";
    assert_lanes(15, &body(offset), &beside(0.0));
}

#[test]
fn mac_cell_text_continues_past_a_box_wrapped_on_both_sides() {
    let right = LANE_BESIDE_40PT + 40.0;
    assert_lanes(
        15,
        &table(
            &[
                boxed(&square("bothSides"), CENTER, (40, 20), 0, WORDS),
                paragraph("Yxx"),
            ],
            "",
        ),
        &[
            ('A', 0.0, 0.0),
            ('C', right, 0.0),
            ('E', 0.0, 1.0),
            ('G', right, 1.0),
            ('I', 0.0, 2.0),
            ('Y', 0.0, 3.0),
        ],
    );
}

#[test]
fn mac_cell_text_leaves_a_lane_under_18pt_empty() {
    let body = |offset: i64| {
        let position = format!("<wp:posOffset>{}</wp:posOffset>", offset * 12_700);
        let text = "A B C D E F G H I J K L M N O P";
        table(
            &[boxed(&square("bothSides"), &position, (60, 20), 0, text)],
            "",
        )
    };
    assert_lanes(15, &body(17), &[('A', 77.0, 0.0)]);
    assert_lanes(15, &body(19), &[('A', 0.0, 0.0), ('B', 79.0, 0.0)]);
}

#[test]
fn mac_row_holds_the_box_its_text_wraps_around() {
    let (x, y, pitch) = plain(WordLayoutPlatform::Mac, 15);
    let at = |body: &str, marks: &str| words(WordLayoutPlatform::Mac, 15, body, marks);
    let offset = "<wp:posOffset>0</wp:posOffset>";
    let short = boxed(&square("bothSides"), offset, (60, 60), 0, "Axx");
    // The next row starts below the box, and so does bottom-aligned content.
    let next = at(&table(&[short.clone(), paragraph("Yxx")], ""), "AY");
    assert!((next[0].1 - x - 60.0).abs() < 0.1, "{next:?}");
    assert!((next[1].2 - y - 60.0).abs() < 0.1, "{next:?}");
    // A later paragraph of the cell wraps around it too.
    let later = at(&table(&[short + &paragraph("Bxx Cxx")], ""), "BZ");
    assert!((later[0].1 - x - 60.0).abs() < 0.1, "{later:?}");
    assert!((later[0].2 - y - pitch).abs() < 0.1, "{later:?}");
    assert!((later[1].2 - y - 60.0).abs() < 0.1, "{later:?}");
    // Top and bottom wrapping starts the text below the box.
    let below = at(
        &table(
            &[boxed("<wp:wrapTopAndBottom/>", offset, (30, 30), 0, "Axx")],
            "",
        ),
        "AZ",
    );
    assert!((below[0].2 - y - 30.0).abs() < 0.1, "{below:?}");
    assert!((below[1].2 - y - 30.0 - pitch).abs() < 0.1, "{below:?}");
}

/// A 100pt table of three 20pt rows with 1pt rules, floating in its cell.
fn floating_table(position: &str) -> String {
    let border = |side: &str| format!(r#"<w:{side} w:val="single" w:sz="8"/>"#);
    let rows = ["Nxx", "Oxx", "Pxx"].map(|text| {
        format!(r#"<w:tr><w:trPr><w:trHeight w:val="400" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr>"#, paragraph(text))
    });
    format!(
        r#"<w:tbl><w:tblPr><w:tblpPr w:vertAnchor="text" {position}/><w:tblW w:w="2000" w:type="dxa"/><w:tblBorders>{}{}</w:tblBorders><w:tblLayout w:type="fixed"/><w:tblCellMar><w:left w:w="0" w:type="dxa"/><w:right w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>{}</w:tbl>"#,
        border("left"),
        border("right"),
        rows.concat()
    )
}

/// Word for Mac 16.118 counts the position from the cell's text edges whatever
/// `w:horzAnchor` names, and runs the cell's text beside the table.
#[test]
fn mac_cell_text_runs_beside_a_table_floating_in_the_cell() {
    let (x, y, pitch) = plain(WordLayoutPlatform::Mac, 15);
    let at = |cell: &str, marks: &str| {
        words(
            WordLayoutPlatform::Mac,
            15,
            &table(&[cell.into()], ""),
            marks,
        )
    };
    for anchor in ["margin", "page", "text"] {
        for (align, left) in [("left", 1.0), ("center", 40.85), ("right", 80.7)] {
            let position = format!(r#"w:horzAnchor="{anchor}" w:tblpXSpec="{align}""#);
            let placed = at(&(floating_table(&position) + &paragraph("Axx")), "N");
            assert!(
                (placed[0].1 - x - left).abs() < 0.1,
                "{anchor} {align}: {placed:?}"
            );
        }
    }
    let right = floating_table(r#"w:horzAnchor="margin" w:tblpXSpec="right""#);
    let beside = at(
        &(right.clone() + &paragraph("Axx") + &paragraph("Bxx")),
        "ABZ",
    );
    assert_eq!((beside[0].1, beside[0].2), (x, y), "{beside:?}");
    assert!((beside[1].2 - y - pitch).abs() < 0.1, "{beside:?}");
    // The row holds the table.
    assert!((beside[2].2 - y - 60.0).abs() < 1.1, "{beside:?}");
    let longer = right + &paragraph("Axx").repeat(8);
    let after = at(&longer, "Z");
    assert!((after[0].2 - y - 8.0 * pitch).abs() < 0.1, "{after:?}");
}

/// The rows of such a table that fit stay on the page, and the text goes with
/// the rest.
#[test]
fn mac_table_floating_in_a_cell_breaks_across_pages() {
    let (.., pitch) = plain(WordLayoutPlatform::Mac, 15);
    let nested = floating_table(r#"w:horzAnchor="margin" w:tblpXSpec="right""#);
    let cell = nested + &["Axx", "Bxx", "Cxx"].map(paragraph).concat();
    let mut broken = 0;
    for space in (11_400..12_900).step_by(100) {
        let spacer = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{space}" w:lineRule="exact"/></w:pPr></w:p>"#
        );
        let body = spacer + &table(std::slice::from_ref(&cell), "");
        let at = words(WordLayoutPlatform::Mac, 15, &body, "NOPAC");
        let Some(first) = (1..3).find(|&row| at[row].2 < at[row - 1].2) else {
            continue;
        };
        broken += 1;
        assert!((at[3].2 - at[first].2).abs() < 3.0, "{space}: {at:?}");
        assert!(
            (at[4].2 - at[3].2 - 2.0 * pitch).abs() < 0.1,
            "{space}: {at:?}"
        );
    }
    assert!(broken > 0, "the table never broke");
}

#[test]
fn mac_page_break_keeps_the_parts_of_a_line_beside_a_box_together() {
    let cell = boxed(&square("bothSides"), CENTER, (40, 20), 0, WORDS);
    let table = table(&[cell], "");
    let mut broken = 0;
    // From a table that fits on the page to one that starts on the next.
    for space in (11_400..12_900).step_by(60) {
        let spacer = format!(
            r#"<w:p><w:pPr><w:spacing w:before="0" w:after="0" w:line="{space}" w:lineRule="exact"/></w:pPr></w:p>"#
        );
        let at = words(WordLayoutPlatform::Mac, 15, &(spacer + &table), "ACEGIL");
        for pair in at.chunks(2) {
            assert_eq!(pair[0].2, pair[1].2, "{space}: {at:?}");
        }
        broken += usize::from(at[4].2 < at[0].2);
    }
    assert!(broken > 0, "no table broke inside the paragraph");
}

#[test]
fn windows_cell_text_flows_around_a_nested_table_in_its_anchor_frame() {
    // Word 16.0.19127 at 600 dpi, relative to the unoccupied cell's
    // text origin. The page frame extends under both 5.4pt margins.
    let windows = WordLayoutPlatform::Windows;
    for mode in [14, 15] {
        let (x, y, _) = plain(windows, mode);
        for anchor in ["page", "text", "margin"] {
            let inset = if anchor == "page" { 5.4 } else { 0.0 };
            for (align, left, text) in [
                ("left", 1.0 - inset, 101.0 - inset),
                ("center", 40.85, 0.0),
                ("right", 80.7 + inset, 0.0),
            ] {
                let position = format!(r#"w:horzAnchor="{anchor}" w:tblpXSpec="{align}""#);
                let content = floating_table(&position) + &paragraph("Axx") + &paragraph("Bxx");
                let at = words(windows, mode, &table(&[content], ""), "NABZ");
                for (i, expected) in [left, text, text].into_iter().enumerate() {
                    assert!(
                        (at[i].1 - x - expected).abs() < 0.1,
                        "{mode} {anchor} {align} x={x} index={i} {at:?}"
                    );
                }
                assert!(
                    (at[0].2 - y).abs() < 0.1 && (at[1].2 - y).abs() < 0.1,
                    "{mode} {anchor} {align} y={y} {at:?}"
                );
                assert!(
                    (at[3].2 - y - 60.0).abs() < 0.1,
                    "{mode} {anchor} {align} y={y} {at:?}"
                );
            }
        }
    }
}

#[test]
fn windows_cell_text_uses_the_word_wrap_side_for_a_centered_box() {
    // First A in Word 16.0.19127.20936 at 600 dpi. Equal lanes switch
    // from left to right for "largest" in compatibility mode 15.
    let dot = |pt: f64| (pt * 600.0 / 72.0).round() as i32;
    let windows = WordLayoutPlatform::Windows;
    for (mode, largest) in [(14, 645), (15, 1565)] {
        let (x, y, _) = plain(windows, mode);
        assert_eq!((dot(x), dot(y)), (645, 693));
        for (side, expected_x) in [
            ("largest", largest),
            ("left", 645),
            ("right", 1565),
            ("bothSides", 645),
        ] {
            let body = table(&[boxed(&square(side), CENTER, (40, 20), 0, WORDS)], "");
            let first = words(windows, mode, &body, "A")[0];
            assert_eq!(
                (dot(first.1), dot(first.2)),
                (expected_x, 693),
                "{mode} {side}"
            );
        }
        let body = table(&[boxed("<wp:wrapNone/>", CENTER, (40, 20), 0, WORDS)], "");
        let first = words(windows, mode, &body, "A")[0];
        assert_eq!((first.1, first.2), (x, y));
    }
}
