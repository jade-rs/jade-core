//! A row's own justification (`w:trPr/w:jc`, ECMA-376 Part 1 §17.4.28)
//! places that row within the table's frame, in place of the table's
//! `w:tblPr/w:jc`. The tests render on a recording painter.

use super::recording_host::RecordingHost;
use super::section_tests::build_docx_with_body;
use super::*;
use crate::word_document::WordDocument;
use jade_painter::recording::{Op, RecordingPainter};

/// A 2 x 144pt table on a 468pt (624px) text column: 432px is left free.
fn three_row_table(middle_row_properties: &str) -> Vec<u8> {
    let border =
        |side: &str| format!(r#"<w:{side} w:val="single" w:sz="4" w:space="0" w:color="000000"/>"#);
    let borders: String = ["top", "left", "bottom", "right", "insideH", "insideV"]
        .iter()
        .map(|side| border(side))
        .collect();
    let row = |properties: &str, label: &str| {
        format!(
            r#"<w:tr>{properties}<w:tc><w:tcPr><w:tcW w:w="1440" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{label}1</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="1440" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{label}2</w:t></w:r></w:p></w:tc></w:tr>"#
        )
    };
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="2880" w:type="dxa"/><w:tblBorders>{borders}</w:tblBorders><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="1440"/><w:gridCol w:w="1440"/></w:tblGrid>{}{}{}</w:tbl><w:p/><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#,
        row("", "A"),
        row(middle_row_properties, "B"),
        row("", "C"),
    );
    build_docx_with_body(&body)
}

struct Rendered {
    renderer: CanvasRenderer<RecordingPainter>,
    ops: Vec<Op>,
}

fn render(data: &[u8]) -> (WordDocument, Rendered) {
    let word_doc =
        futures::executor::block_on(WordDocument::load(data, &Options::default())).expect("load");
    let painter = RecordingPainter::new();
    let mut renderer = CanvasRenderer::with_host(
        Box::new(RecordingHost {
            painter: painter.clone(),
        }),
        false,
    )
    .expect("paged recording renderer");
    renderer
        .render(
            word_doc.document.as_ref().expect("document"),
            &Options::default(),
        )
        .expect("render");
    let ops = painter.ops();
    (word_doc, Rendered { renderer, ops })
}

/// The left edge of each row's first cell, in row order.
fn row_lefts(rendered: &Rendered) -> Vec<f64> {
    let mut cells = rendered.renderer.cell_layouts_debug();
    cells.retain(|cell| cell.column == 0);
    cells.sort_by_key(|cell| cell.row);
    cells.iter().map(|cell| cell.left).collect()
}

/// The x of every vertical border stroke crossing the band `top..bottom`.
fn vertical_strokes(ops: &[Op], top: f64, bottom: f64) -> Vec<f64> {
    let mut strokes = Vec::new();
    let mut from = None;
    for op in ops {
        match *op {
            Op::MoveTo(x, y) => from = Some((x, y)),
            Op::LineTo(x, y) => {
                if let Some((x0, y0)) = from {
                    let (low, high) = (y0.min(y), y0.max(y));
                    if (x0 - x).abs() < 0.01 && low < bottom && high > top {
                        strokes.push(x);
                    }
                }
                from = Some((x, y));
            }
            _ => {}
        }
    }
    strokes
}

#[test]
fn a_centred_row_moves_alone_within_a_left_aligned_table() {
    let (word_doc, rendered) = render(&three_row_table(
        r#"<w:trPr><w:jc w:val="center"/></w:trPr>"#,
    ));
    let table = word_doc
        .document
        .as_ref()
        .and_then(|document| document.body.as_ref())
        .and_then(|body| body.elements.iter().find_map(BodyElement::as_table))
        .expect("table");
    assert_eq!(table.rows[1].alignment, Some(TableRowAlignment::Center));
    assert_eq!(table.rows[0].alignment, None);

    let lefts = row_lefts(&rendered);
    assert_eq!(lefts.len(), 3);
    let (_, plain) = render(&three_row_table(""));
    let plain_lefts = row_lefts(&plain);
    // The rows without their own justification stay where the table puts them.
    assert_eq!(lefts[0], plain_lefts[0]);
    assert_eq!(lefts[2], plain_lefts[2]);
    // The centred row takes half of the 432px the table leaves free.
    assert!(
        (lefts[1] - lefts[0] - 216.0).abs() < 0.01,
        "centred row at {} against {}",
        lefts[1],
        lefts[0]
    );

    // Its borders move with it, and the other rows' borders do not.
    let cells = rendered.renderer.cell_layouts_debug();
    let band = |row: usize| {
        let cell = cells
            .iter()
            .find(|cell| cell.row == row && cell.column == 0)
            .unwrap();
        (cell.top + 2.0, cell.bottom - 2.0)
    };
    let strokes_near = |row: usize, x: f64| {
        let (top, bottom) = band(row);
        vertical_strokes(&rendered.ops, top, bottom)
            .into_iter()
            .any(|stroke| (stroke - x).abs() < 1.5)
    };
    assert!(strokes_near(1, lefts[1]), "centred row's leading border");
    assert!(
        !strokes_near(1, lefts[0]),
        "no border left behind at the table's edge"
    );
    assert!(strokes_near(0, lefts[0]) && strokes_near(2, lefts[2]));

    // A click in the moved row lands in its cell: "B1" is paragraph 2.
    let (_, top) = band(1);
    let position = rendered
        .renderer
        .hit_test_position(lefts[1] + 20.0, top - 4.0)
        .expect("hit");
    assert_eq!(position.paragraph, 2);
}

#[test]
fn a_row_aligned_like_its_table_does_not_move() {
    let (_, plain) = render(&three_row_table(""));
    let (_, left) = render(&three_row_table(r#"<w:trPr><w:jc w:val="left"/></w:trPr>"#));
    assert_eq!(row_lefts(&plain), row_lefts(&left));
}
