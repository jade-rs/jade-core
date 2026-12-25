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
    let mac = below(Mac);
    assert!((mac - 60.0).abs() < 0.2, "{mac}");
    assert!(below(Windows) < 50.0);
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
