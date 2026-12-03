//! Compare real Word row insertion saves with the public headless edit path.
#[path = "support/package_integrity.rs"]
mod package_integrity;

use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
use jade_docx_headless_editor::apply_headless_commands;
use roxmltree::Node;
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;
use zip::ZipArchive;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

#[derive(Debug, PartialEq, Eq)]
struct TableState {
    grid: Vec<u32>,
    rows: Vec<RowState>,
}

#[derive(Debug, PartialEq, Eq)]
struct RowState {
    height: Option<(u32, String)>,
    cells: Vec<(u32, String)>,
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|item| item.has_tag_name((W, name)))
}

fn width(node: Node<'_, '_>) -> u32 {
    node.attribute((W, "w")).unwrap().parse().unwrap()
}

fn table_state(docx: &[u8]) -> TableState {
    let mut package = ZipArchive::new(Cursor::new(docx)).unwrap();
    let mut xml = String::new();
    package
        .by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let body = child(doc.root_element(), "body").unwrap();
    let table = child(body, "tbl").unwrap();
    let grid = child(table, "tblGrid")
        .unwrap()
        .children()
        .filter(|column| column.has_tag_name((W, "gridCol")))
        .map(width)
        .collect();
    let rows = table
        .children()
        .filter(|row| row.has_tag_name((W, "tr")))
        .map(|row| {
            let height = child(row, "trPr")
                .and_then(|properties| child(properties, "trHeight"))
                .and_then(|value| {
                    let rule = value.attribute((W, "hRule")).unwrap_or("atLeast");
                    (rule != "auto").then(|| {
                        (
                            value.attribute((W, "val")).unwrap().parse().unwrap(),
                            rule.to_owned(),
                        )
                    })
                });
            let cells = row
                .children()
                .filter(|cell| cell.has_tag_name((W, "tc")))
                .map(|cell| {
                    let properties = child(cell, "tcPr").unwrap();
                    let cell_width = width(child(properties, "tcW").unwrap());
                    let text: String = cell
                        .descendants()
                        .filter(|node| node.has_tag_name((W, "t")))
                        .filter_map(|node| node.text())
                        .collect();
                    (cell_width, text)
                })
                .collect();
            RowState { height, cells }
        })
        .collect();
    TableState { grid, rows }
}

#[test]
fn inserting_rows_preserves_the_geometry_and_text_from_word_saves() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../public/fixtures");
    for mode in [12, 14, 15] {
        for row in 1..=3 {
            for (side, index) in [("above", row - 1), ("below", row)] {
                let name = format!("word-windows-edge-row-edit-{side}-{row}-compat{mode}");
                let original = fs::read(fixtures.join(format!("{name}-before.docx"))).unwrap();
                let word = fs::read(fixtures.join(format!("{name}.docx"))).unwrap();
                let jade = apply_headless_commands(
                    &original,
                    &HeadlessEditRequest {
                        commands: vec![HeadlessCommand::InsertTableRow {
                            table_order_index: 0,
                            row_index: index,
                            template_row: Some(row - 1),
                        }],
                    },
                )
                .unwrap_or_else(|error| panic!("{name}: {error}"));
                assert_eq!(table_state(&jade), table_state(&word), "{name}");
                package_integrity::assert_valid_package(&jade);
            }
        }
    }
}
