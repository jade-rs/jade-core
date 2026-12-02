//! A row's own justification (`w:trPr/w:jc`, ECMA-376 Part 1 §17.4.27).
//! Windows Word uses row justification in compatibility modes before 15.
//! The recording-painter tests check placement, borders, and hit testing.

use super::recording_host::RecordingHost;
use super::*;
use crate::word_document::WordDocument;
use jade_docx_reader::word_platform::{set_word_layout_platform, WordLayoutPlatform};
use jade_painter::recording::{Op, RecordingPainter};
use std::io::Write;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const ROW_BY_ROW: &str = "<w:alignTablesRowByRow/>";

/// A package with `body_xml` on a Letter page with 1in margins, in
/// compatibility `mode`, with `compat` among the `w:compat` options.
fn package(body_xml: &str, mode: u32, compat: &str) -> Vec<u8> {
    use zip::write::SimpleFileOptions;
    let settings = format!(
        r#"<w:settings xmlns:w="{W}"><w:compat>{compat}<w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat></w:settings>"#
    );
    let document = format!(
        r#"<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body_xml}<w:p/><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let parts = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/></Types>"#.to_string(),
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
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rS" Type="{R}/settings" Target="settings.xml"/></Relationships>"#
            ),
        ),
        ("word/settings.xml", settings),
        ("word/document.xml", document),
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

fn borders() -> String {
    ["top", "left", "bottom", "right", "insideH", "insideV"]
        .iter()
        .map(|side| format!(r#"<w:{side} w:val="single" w:sz="4" w:space="0" w:color="000000"/>"#))
        .collect()
}

/// A table of two 1in columns (with `table_properties` in its `w:tblPr`)
/// whose rows carry the given `w:trPr` children.
fn table(table_properties: &str, rows: &[&str]) -> String {
    let rows: String = rows
        .iter()
        .enumerate()
        .map(|(index, properties)| {
            let properties = if properties.is_empty() {
                String::new()
            } else {
                format!("<w:trPr>{properties}</w:trPr>")
            };
            format!(
                r#"<w:tr>{properties}<w:tc><w:tcPr><w:tcW w:w="1440" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>R{index}a</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="1440" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>R{index}b</w:t></w:r></w:p></w:tc></w:tr>"#
            )
        })
        .collect();
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="2880" w:type="dxa"/>{table_properties}<w:tblBorders>{}</w:tblBorders><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="1440"/><w:gridCol w:w="1440"/></w:tblGrid>{rows}</w:tbl>"#,
        borders()
    )
}

fn jc(value: &str) -> String {
    format!(r#"<w:jc w:val="{value}"/>"#)
}

struct Rendered {
    ops: Vec<Op>,
    cells: Vec<CellLayout>,
}

impl Rendered {
    /// The horizontal extent of every cell of `row` in table `table_id`.
    fn row(&self, table_id: usize, row: usize) -> Vec<(f64, f64)> {
        let mut cells = self
            .cells
            .iter()
            .filter(|cell| cell.table_id == table_id && cell.row == row)
            .collect::<Vec<_>>();
        cells.sort_by_key(|cell| cell.column);
        cells.iter().map(|cell| (cell.left, cell.right)).collect()
    }

    /// The x of every vertical stroke crossing the inside of `row`.
    fn strokes(&self, table_id: usize, row: usize) -> Vec<f64> {
        let cell = self
            .cells
            .iter()
            .find(|cell| cell.table_id == table_id && cell.row == row)
            .expect("row");
        let (top, bottom) = (cell.top + 2.0, cell.bottom - 2.0);
        let mut strokes = Vec::new();
        let mut from = None;
        for op in &self.ops {
            match *op {
                Op::MoveTo(x, y) => from = Some((x, y)),
                Op::LineTo(x, y) => {
                    if let Some((x0, y0)) = from {
                        if (x0 - x).abs() < 0.01 && y0.min(y) < bottom && y0.max(y) > top {
                            strokes.push((x * 100.0).round() / 100.0);
                        }
                    }
                    from = Some((x, y));
                }
                _ => {}
            }
        }
        strokes.sort_by(f64::total_cmp);
        strokes.dedup();
        strokes
    }
}

fn render_document(word_doc: &WordDocument) -> Rendered {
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
    Rendered {
        ops: painter.ops(),
        cells: renderer.cell_layouts_debug(),
    }
}

fn load(data: &[u8]) -> WordDocument {
    futures::executor::block_on(WordDocument::load(data, &Options::default())).expect("load")
}

fn render(body_xml: &str, mode: u32, compat: &str) -> Rendered {
    render_document(&load(&package(body_xml, mode, compat)))
}

/// Restores Windows, the thread's default, when a test ends or fails.
struct Platform;

impl Platform {
    fn set(platform: WordLayoutPlatform) -> Self {
        set_word_layout_platform(platform);
        Platform
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        set_word_layout_platform(WordLayoutPlatform::Windows);
    }
}

/// Under `alignTablesRowByRow` the middle row, justified `value`, sits
/// where the whole table justified `value` does; the other rows stay where
/// the table puts them.
fn assert_row_goes_where_the_table_would(table_properties: &str, value: &str, mode: u32) {
    let mixed = render(
        &table(table_properties, &["", &jc(value), ""]),
        mode,
        ROW_BY_ROW,
    );
    let whole = render(
        &table(&format!("{table_properties}{}", jc(value)), &["", "", ""]),
        mode,
        ROW_BY_ROW,
    );
    let plain = render(&table(table_properties, &["", "", ""]), mode, ROW_BY_ROW);
    let context = format!("{table_properties} row jc={value} mode {mode}");
    assert_ne!(mixed.row(0, 1), plain.row(0, 1), "{context}: the row moves");
    assert_eq!(mixed.row(0, 1), whole.row(0, 1), "{context}: cells");
    assert_eq!(
        mixed.strokes(0, 1),
        whole.strokes(0, 1),
        "{context}: borders"
    );
    for row in [0, 2] {
        assert_eq!(mixed.row(0, row), plain.row(0, row), "{context}: row {row}");
        assert_eq!(
            mixed.strokes(0, row),
            plain.strokes(0, row),
            "{context}: row {row} borders"
        );
    }
}

#[test]
fn rows_go_where_the_table_would_on_mac_mode_14() {
    let _platform = Platform::set(WordLayoutPlatform::Mac);
    for value in ["center", "right"] {
        assert_row_goes_where_the_table_would("", value, 14);
    }
}

#[test]
fn rows_go_where_the_table_would_on_windows_mode_14_with_an_indent() {
    let _platform = Platform::set(WordLayoutPlatform::Windows);
    for value in ["center", "right"] {
        assert_row_goes_where_the_table_would(r#"<w:tblInd w:w="720" w:type="dxa"/>"#, value, 14);
    }
}

#[test]
fn rows_go_where_the_table_would_on_mac_mode_15() {
    let _platform = Platform::set(WordLayoutPlatform::Mac);
    for value in ["center", "right"] {
        assert_row_goes_where_the_table_would("", value, 15);
    }
}

#[test]
fn rows_of_a_right_to_left_table_go_where_the_table_would() {
    for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
        let _platform = Platform::set(platform);
        let mode = if platform == WordLayoutPlatform::Windows {
            14
        } else {
            15
        };
        for value in ["center", "right"] {
            assert_row_goes_where_the_table_would("<w:bidiVisual/>", value, mode);
        }
        assert_row_goes_where_the_table_would("<w:bidiVisual/>", "center", 14);
    }
}

#[test]
fn a_nested_row_goes_where_the_nested_table_would() {
    let _platform = Platform::set(WordLayoutPlatform::Mac);
    let outer = |inner: &str| {
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="7200"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="7200" w:type="dxa"/></w:tcPr>{inner}<w:p/></w:tc></w:tr></w:tbl>"#
        )
    };
    let mixed = render(&outer(&table("", &["", &jc("center"), ""])), 15, ROW_BY_ROW);
    let whole = render(&outer(&table(&jc("center"), &["", "", ""])), 15, ROW_BY_ROW);
    let plain = render(&outer(&table("", &["", "", ""])), 15, ROW_BY_ROW);
    let nested = mixed
        .cells
        .iter()
        .map(|cell| cell.table_id)
        .find(|&id| mixed.row(id, 2).len() == 2)
        .expect("nested table");
    assert_ne!(mixed.row(nested, 1), plain.row(nested, 1));
    assert_eq!(mixed.row(nested, 1), whole.row(nested, 1));
    assert_eq!(mixed.strokes(nested, 1), whole.strokes(nested, 1));
    assert_eq!(mixed.row(nested, 0), plain.row(nested, 0));
    assert_eq!(mixed.row(nested, 2), plain.row(nested, 2));
}

#[test]
fn effective_compatibility_uses_the_expected_alignment() {
    for platform in [WordLayoutPlatform::Windows, WordLayoutPlatform::Mac] {
        let _platform = Platform::set(platform);
        for mode in [11, 12, 14, 15] {
            for (option, authored) in [
                ("", false),
                (ROW_BY_ROW, true),
                (r#"<w:alignTablesRowByRow w:val="0"/>"#, false),
            ] {
                let mixed = render(&table("", &["", &jc("center"), ""]), mode, option);
                let plain = render(&table("", &["", "", ""]), mode, option);
                let moves = match platform {
                    WordLayoutPlatform::Windows => mode < 15,
                    WordLayoutPlatform::Mac => authored,
                };
                assert_eq!(
                    mixed.row(0, 1) != plain.row(0, 1),
                    moves,
                    "{platform:?} mode {mode} {option}"
                );
                if !moves {
                    assert_eq!(mixed.ops, plain.ops, "{platform:?} mode {mode} {option}");
                }
            }
        }
    }
}

/// A click in a moved row lands in that row's cell.
#[test]
fn a_click_in_a_moved_row_lands_in_its_cell() {
    let _platform = Platform::set(WordLayoutPlatform::Windows);
    let word_doc = load(&package(
        &table("", &["", &jc("center"), ""]),
        14,
        ROW_BY_ROW,
    ));
    let painter = RecordingPainter::new();
    let mut renderer = CanvasRenderer::with_host(Box::new(RecordingHost { painter }), false)
        .expect("paged recording renderer");
    renderer
        .render(
            word_doc.document.as_ref().expect("document"),
            &Options::default(),
        )
        .expect("render");
    let cells = renderer.cell_layouts_debug();
    let moved = cells
        .iter()
        .find(|cell| cell.row == 1 && cell.column == 0)
        .expect("moved cell");
    let first = cells
        .iter()
        .find(|cell| cell.row == 0 && cell.column == 0)
        .expect("first cell");
    assert!(moved.left > first.right, "the centred row clears the first");
    let position = renderer
        .hit_test_position(moved.left + 20.0, (moved.top + moved.bottom) / 2.0)
        .expect("hit");
    // "R1a" is the third paragraph.
    assert_eq!(position.paragraph, 2);
}

/// Word writes a centred table's `w:jc` into every row too. Realigning the
/// table realigns those rows, so the table moves as a unit and saves so.
#[test]
fn realigning_a_table_realigns_rows_that_carry_its_jc() {
    let centred = table(&jc("center"), &[&jc("center"), &jc("center"), ""]);
    let mut word_doc = load(&package(&centred, 15, ROW_BY_ROW));
    word_doc.set_table_alignment(0, "left").expect("align");
    let alignments = |word_doc: &WordDocument| {
        word_doc
            .table_by_order(0)
            .expect("table")
            .rows
            .iter()
            .map(|row| row.alignment)
            .collect::<Vec<_>>()
    };
    let left = Some(TableRowAlignment::Left);
    assert_eq!(alignments(&word_doc), vec![left, left, None]);

    let plain = render(&table(&jc("left"), &["", "", ""]), 15, ROW_BY_ROW);
    let edited = render_document(&word_doc);
    let reloaded = load(&word_doc.export_docx().expect("export"));
    assert_eq!(alignments(&reloaded), vec![left, left, None]);
    let reloaded = render_document(&reloaded);
    for row in 0..3 {
        assert_eq!(edited.row(0, row), plain.row(0, row), "edited row {row}");
        assert_eq!(
            reloaded.row(0, row),
            plain.row(0, row),
            "reloaded row {row}"
        );
    }
}
