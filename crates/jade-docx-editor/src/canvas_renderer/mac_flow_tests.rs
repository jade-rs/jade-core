//! Where Word for Mac 16.118 puts rows, tables and drawings that share a page.

use super::windows_layout_rule_tests::{filled, styled_origins};
use jade_docx_reader::word_platform::WordLayoutPlatform::{self, Mac, Windows};

fn paragraph(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn table(properties: &str, row_properties: &str, content: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr>{properties}<w:tblW w:w="2000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:trPr>{row_properties}</w:trPr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{content}</w:tc></w:tr></w:tbl>"#
    )
}

/// A `width` x `height` pt text box holding `mark`, `placement` its anchor.
fn text_box(placement: &str, tag: &str, (width, height): (i64, i64), mark: &str) -> String {
    let (name, _) = tag.split_once(' ').unwrap_or((tag, ""));
    format!(
        r#"<w:r><w:drawing><wp:{tag} xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" distT="0" distB="0" distL="0" distR="0">{placement}<wp:docPr id="1" name="Box"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx><wps:bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/></wps:wsp></a:graphicData></a:graphic></wp:{name}></w:drawing></w:r>"#,
        paragraph(mark),
        cx = width * 12_700,
        cy = height * 12_700,
    )
}

/// A square-wrapped box `x` pt right of the column.
fn floating_box(x: i64, size: (i64, i64), mark: &str) -> String {
    let placement = format!(
        r#"<wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="{}" cy="{}"/><wp:wrapSquare wrapText="bothSides"/>"#,
        x * 12_700,
        size.0 * 12_700,
        size.1 * 12_700,
    );
    let tag = r#"anchor simplePos="0" relativeHeight="1" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1""#;
    text_box(&placement, tag, size, mark)
}

fn origins(platform: WordLayoutPlatform, body: &str, marks: &str) -> Vec<(f64, f64)> {
    styled_origins(platform, body, "", "", Some(15), marks)
}

/// A row that breaks applies its least height to each of its parts.
#[test]
fn a_continued_row_keeps_its_least_height() {
    let text: String = ["A", "B", "C", "D", "E", "F", "G", "H"]
        .map(paragraph)
        .concat();
    let height = r#"<w:trHeight w:val="1200" w:hRule="atLeast"/>"#;
    let body = [filled(28), table("", height, &text), paragraph("Z")].concat();
    let below = |platform| {
        let found = origins(platform, &body, "FGZ");
        assert!(found[0].1 > 600.0 && found[1].1 < 100.0, "{found:?}");
        found[2].1 - found[1].1
    };
    for platform in [Mac, Windows] {
        let height = below(platform);
        assert!((height - 60.0).abs() < 0.2, "{platform:?}: {height}");
    }
}

/// So does one whose other cell runs on into the rows below.
#[test]
fn a_continued_row_with_a_merged_cell_keeps_its_least_height() {
    let text: String = ["A", "B", "C", "D", "E", "F", "G", "H"]
        .map(paragraph)
        .concat();
    let cell = |properties: &str, content: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/>{properties}</w:tcPr>{content}</w:tc>"#
        )
    };
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:trPr><w:trHeight w:val="1200" w:hRule="atLeast"/></w:trPr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>"#,
        cell("", &text),
        cell(r#"<w:vMerge w:val="restart"/>"#, &paragraph("m")),
        cell("", &paragraph("Z")),
        cell("<w:vMerge/>", "<w:p/>"),
    );
    let found = origins(Mac, &(filled(28) + &table), "FGZ");
    assert!(found[0].1 > 600.0 && found[1].1 < 100.0, "{found:?}");
    assert!((found[2].1 - found[1].1 - 60.0).abs() < 0.2, "{found:?}");
}

/// The least height of the rest never asks for more than the page it is on.
#[test]
fn a_continued_row_as_high_as_a_page_leaves_none_blank() {
    let text: String = ["A"; 46].map(paragraph).concat() + &paragraph("G") + &paragraph("H");
    let height = r#"<w:trHeight w:val="12960" w:hRule="atLeast"/>"#;
    let body = table("", height, &text) + &paragraph("Z");
    let found = origins(Mac, &body, "GHZ");
    assert!(found.iter().all(|mark| mark.1 < 120.0), "{found:?}");
}

/// A drawing goes beside a floating table that may not be overlapped.
#[test]
fn a_drawing_moves_beside_a_table_that_forbids_overlap() {
    let left = |overlap: &str| {
        let position = format!(
            r#"<w:tblpPr w:leftFromText="0" w:rightFromText="0" w:vertAnchor="text" w:horzAnchor="text" w:tblpX="1" w:tblpY="1"/>{overlap}"#
        );
        let body = format!(
            "{}<w:p>{}<w:r><w:t>A</w:t></w:r></w:p>",
            table(&position, "", &paragraph("T").repeat(4)),
            floating_box(20, (60, 30), "Q"),
        );
        origins(Mac, &body, "Q")[0].0
    };
    assert!((left("") - 92.0).abs() < 1.0, "{}", left(""));
    let moved = left(r#"<w:tblOverlap w:val="never"/>"#);
    assert!(moved > 170.0, "{moved}");
}

/// Text above a drawing wraps where the drawing ends up beside such a table.
#[test]
fn text_above_a_drawing_wraps_at_its_place_beside_the_table() {
    let position = r#"<w:tblpPr w:leftFromText="0" w:rightFromText="0" w:vertAnchor="page" w:horzAnchor="page" w:tblpX="1440" w:tblpY="1440"/><w:tblOverlap w:val="never"/>"#;
    let drawing = |x: i64| {
        floating_box(x, (60, 60), "Q")
            .replace(r#"relativeFrom="column""#, r#"relativeFrom="page""#)
            .replace(r#"relativeFrom="paragraph""#, r#"relativeFrom="page""#)
            .replace(
                r#"<wp:positionV relativeFrom="page"><wp:posOffset>0<"#,
                r#"<wp:positionV relativeFrom="page"><wp:posOffset>914400<"#,
            )
    };
    let body = |x: i64| {
        format!(
            "{}<w:p><w:r><w:t>B</w:t></w:r></w:p><w:p>{}<w:r><w:t>C</w:t></w:r></w:p>",
            table(position, "", &paragraph("T").repeat(6)),
            drawing(x),
        )
    };
    let over_table = origins(Mac, &body(100), "BQ");
    let beside_table = origins(Mac, &body(172), "BQ");
    for (over, beside) in over_table.iter().zip(&beside_table) {
        assert!(
            (over.0 - beside.0).abs() < 0.01 && (over.1 - beside.1).abs() < 0.01,
            "{over_table:?} {beside_table:?}"
        );
    }
}

/// The parts of a line on both sides of a drawing share a baseline.
#[test]
fn a_picture_lowers_the_line_on_both_sides_of_a_drawing() {
    let inline = text_box(
        r#"<wp:extent cx="254000" cy="508000"/>"#,
        "inline",
        (20, 40),
        "q",
    );
    let body = format!(
        "<w:p>{}<w:r><w:t>Axxxxxxxxx xxxxxxxxxx </w:t></w:r>{inline}<w:r><w:t>B</w:t></w:r></w:p>",
        floating_box(100, (60, 60), "Q"),
    );
    let found = origins(Mac, &body, "AB");
    assert!(found[1].0 > 230.0, "{found:?}");
    assert!((found[0].1 - found[1].1).abs() < 0.01, "{found:?}");
}

/// A word too wide for the gap beside a drawing starts below the drawing.
#[test]
fn a_word_too_wide_for_the_gap_beside_a_drawing_goes_below_it() {
    let body = format!(
        "<w:p>{}<w:r><w:t>A WXYZWORD B</w:t></w:r></w:p>",
        floating_box(0, (440, 50), "Q"),
    );
    let found = origins(Mac, &body, "AW");
    assert!((found[0].0 - 512.0).abs() < 0.5, "{found:?}");
    assert!((found[1].0 - 72.0).abs() < 0.5, "{found:?}");
    assert!((found[1].1 - found[0].1 - 50.0).abs() < 0.2, "{found:?}");
}

#[track_caller]
fn assert_near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 0.2, "{actual} {expected}");
}

/// A line is as tall as the line of the face its low picture is set in. What
/// that adds goes above the text, and a line multiple counts it too.
#[test]
fn a_low_picture_takes_the_line_height_of_its_face() {
    let steps = |platform, size: u32, line: u32| {
        let inline = text_box(
            r#"<wp:extent cx="25400" cy="63500"/>"#,
            "inline",
            (2, 5),
            "q",
        )
        .replacen(
            "<w:r>",
            &format!(r#"<w:r><w:rPr><w:sz w:val="{size}"/></w:rPr>"#),
            1,
        );
        let body = format!(
            r#"{}<w:p><w:pPr><w:spacing w:line="{line}" w:lineRule="auto"/></w:pPr><w:r><w:t>B</w:t></w:r>{inline}</w:p>{}"#,
            paragraph("A"),
            paragraph("C"),
        );
        let found = origins(platform, &body, "ABC");
        [found[1].1 - found[0].1, found[2].1 - found[1].1]
    };
    // Times New Roman takes 1.149 times its size.
    let [above, below] = steps(Mac, 24, 240);
    assert_near(above, 13.8);
    assert_near(below, 13.8);
    let [above, below] = steps(Mac, 48, 240);
    assert_near(above, 27.6);
    assert_near(below, 13.8);
    let [above, below] = steps(Mac, 48, 360);
    assert_near(above, 27.6);
    assert_near(below, 27.6);
    assert_near(steps(Windows, 48, 240)[1], 13.8);
}

/// Text with no space to widen is set flush right where it stands right of a
/// drawing, and left of it stays at the start.
#[test]
fn a_justified_word_right_of_a_drawing_ends_at_the_margin() {
    let body = format!(
        r#"<w:p><w:pPr><w:jc w:val="both"/></w:pPr>{}<w:r><w:t xml:space="preserve">Axxxxxxxxxxxxxxxxxxx Rxxxxxxxxx Nxxxxxxxxxxxxxxxxxxxxx xxx</w:t></w:r></w:p>"#,
        floating_box(200, (60, 12), "Q"),
    );
    let found = origins(Mac, &body, "ARN");
    assert_near(found[0].0, 72.0);
    assert_near(found[1].0, 540.0 - 75.0);
    assert_near(found[1].1, found[0].1);
    assert_near(found[2].0, 72.0);
}

/// The outside of a floating table's rules stands where the table is placed.
#[test]
fn a_floating_tables_rules_stay_inside_its_place() {
    let left = |place: &str, rule: u32, mode: u32| {
        let borders = ["left", "right"].map(|side| {
            format!(r#"<w:{side} w:val="single" w:sz="{rule}" w:space="0" w:color="auto"/>"#)
        });
        let properties = format!(
            r#"<w:tblpPr w:leftFromText="0" w:rightFromText="0" w:vertAnchor="text" w:horzAnchor="margin" w:tblpXSpec="{place}" w:tblpY="1"/><w:tblBorders>{}</w:tblBorders><w:tblCellMar><w:left w:w="200" w:type="dxa"/><w:right w:w="200" w:type="dxa"/></w:tblCellMar>"#,
            borders.concat()
        );
        let body = table(&properties, "", &paragraph("T")) + &paragraph("Z");
        styled_origins(Mac, &body, "", "", Some(mode), "T")[0].0
    };
    // Rules of 1pt and 6pt: half of each more.
    assert_near(left("left", 48, 15) - left("left", 8, 15), 2.5);
    assert_near(left("right", 48, 15) - left("right", 8, 15), -2.5);
    assert_near(left("center", 48, 15) - left("center", 8, 15), 0.0);
}

/// A drawing is painted on the page of the line that holds its anchor, from
/// the top of the paragraph's part there.
#[test]
fn a_drawing_goes_to_the_page_of_its_anchors_line() {
    let line = "Mxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx ";
    let drawing = floating_box(100, (60, 30), "Q")
        .replace(r#"<wp:wrapSquare wrapText="bothSides"/>"#, "<wp:wrapNone/>");
    let body = |before: usize| {
        format!(
            "{}<w:p><w:pPr><w:widowControl w:val=\"0\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>{drawing}<w:r><w:t>E</w:t></w:r></w:p>",
            filled(before),
            line.repeat(4),
        )
    };
    let together = origins(Mac, &body(2), "QME");
    let split = origins(Mac, &body(30), "QME");
    assert!(split[2].1 < 120.0, "{split:?}");
    assert!(split[1].1 > 600.0, "{split:?}");
    // From the paragraph's top on one page, from the page's on the next.
    assert_near(together[0].1, together[1].1);
    assert!(split[0].1 < 90.0, "{split:?}");
}

/// A field at a centre stop is centred with the picture in it.
#[test]
fn a_picture_counts_at_a_center_tab() {
    let inline = text_box(
        r#"<wp:extent cx="762000" cy="127000"/>"#,
        "inline",
        (60, 10),
        "q",
    );
    let line = |picture: &str| {
        let body = format!(
            r#"<w:p><w:pPr><w:tabs><w:tab w:val="center" w:pos="4000"/></w:tabs></w:pPr><w:r><w:t>A</w:t></w:r><w:r><w:tab/><w:t>B</w:t></w:r>{picture}</w:p>"#
        );
        origins(Mac, &body, "B")[0].0
    };
    assert_near(line("") - line(&inline), 30.0);
}

/// An autofit column grows to the drawing in its cell and takes the width from
/// the other column. Before Word 2013 a negative left indent offsets a right one.
#[test]
fn an_autofit_column_holds_the_drawing_in_its_cell() {
    let next_cell = |width: i64, indent: i32, mode: u32| {
        let inline = text_box(
            &format!(r#"<wp:extent cx="{}" cy="127000"/>"#, width * 12_700),
            "inline",
            (width, 10),
            "q",
        );
        let cell = |content: &str| {
            format!(r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{content}</w:tc>"#)
        };
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>{}"#,
            cell(&format!(
                r#"<w:p><w:pPr><w:ind w:left="{indent}" w:right="200"/></w:pPr>{inline}</w:p>"#
            )),
            cell(&paragraph("Z")),
            paragraph("z"),
        );
        styled_origins(Mac, &body, "", "", Some(mode), "Z")[0].0
    };
    for mode in [14, 15] {
        assert_near(next_cell(70, 0, mode) - next_cell(60, 0, mode), 0.0);
        assert_near(next_cell(150, 0, mode) - next_cell(130, 0, mode), 20.0);
    }
    assert_near(next_cell(150, -200, 15) - next_cell(150, 0, 15), 0.0);
    assert_near(next_cell(150, -200, 14) - next_cell(150, 0, 14), -10.0);
}

/// Modes 12 and 14 need room above a drawing for the extra of a line multiple,
/// and below the last line for the space after the paragraph.
#[test]
fn a_line_above_a_drawing_needs_room_for_its_spacing_before_word_2013() {
    let above = |mode: u32, spacing: &str, lines: &str, from_top: i64| {
        let drawing = floating_box(0, (400, 40), "Q")
            .replace(
                r#"<wp:wrapSquare wrapText="bothSides"/>"#,
                "<wp:wrapTopAndBottom/>",
            )
            .replace(
                r#"relativeFrom="paragraph"><wp:posOffset>0<"#,
                &format!(
                    r#"relativeFrom="paragraph"><wp:posOffset>{}<"#,
                    from_top * 12_700
                ),
            );
        let body = format!(
            r#"<w:p><w:pPr><w:spacing {spacing}/></w:pPr>{drawing}<w:r><w:t>{lines}</w:t></w:r></w:p>"#
        );
        let found = styled_origins(Mac, &body, "", "", Some(mode), "QME");
        let of = |index: usize| found[index].1 < found[0].1;
        (of(1), of(2))
    };
    let multiple = r#"w:line="480" w:lineRule="auto""#;
    let after = r#"w:after="600""#;
    let two_lines = "M</w:t><w:br/><w:t>E";
    for mode in [12, 14] {
        assert_eq!(above(mode, multiple, "ME", 18), (false, false), "{mode}");
        assert_eq!(above(mode, multiple, "ME", 36), (true, true), "{mode}");
        assert_eq!(above(mode, after, "ME", 18), (false, false), "{mode}");
        assert_eq!(above(mode, after, "ME", 50), (true, true), "{mode}");
        // The space counts for the last line alone.
        assert_eq!(above(mode, after, two_lines, 36), (true, false), "{mode}");
    }
    assert_eq!(above(15, multiple, "ME", 18), (true, true));
    assert_eq!(above(15, after, "ME", 18), (true, true));
    assert_eq!(above(15, after, two_lines, 36), (true, true));
}
