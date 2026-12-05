//! The pasted table takes its hierarchy from the copy and its paragraph
//! XML, including relationship IDs, from the destination.
mod common;

use jade_docx_layout::selection::{SelectionRange, TextPosition};

const SOURCE: &str = concat!(
    r#"<w:tbl><w:tblGrid><w:gridCol w:w="1800"/><w:gridCol w:w="2200"/></w:tblGrid><w:tr>"#,
    r#"<w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p>"#,
    r#"<w:tbl><w:tblGrid><w:gridCol w:w="1500"/></w:tblGrid><w:tr>"#,
    r#"<w:tc><w:tcPr><w:shd w:fill="FFEEDD"/></w:tcPr><w:p><w:r><w:t>C</w:t></w:r></w:p></w:tc>"#,
    r#"</w:tr></w:tbl><w:p><w:r><w:t>D</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    r#"<w:p/>"#,
);
const TARGET: &str = concat!(
    r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:t>B</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>C</w:t></w:r></w:p><w:p><w:r><w:t>D</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>After</w:t></w:r></w:p>"#,
);

#[test]
fn wrapping_the_clipboard_paragraphs_keeps_their_xml_and_nested_geometry() {
    let source = common::Session::open(SOURCE, &[]);
    let rectangle = source
        .document
        .table_cell_rectangle(SelectionRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(3, 1),
        ))
        .expect("whole table rectangle");
    let fragment = source.document.copy_nested_table(&rectangle).unwrap();
    assert_eq!(rectangle.table_order(&source.document), Some(0));
    assert_eq!(fragment.paragraph_count(), 4);

    let mut target = common::Session::open(TARGET, &[]);
    let paragraph_ids = |document: &jade_docx_editor::word_document::WordDocument| {
        (0..5)
            .map(|index| document.paragraph(index).unwrap().node_id.unwrap())
            .collect::<Vec<_>>()
    };
    let before = target.xml();
    let ids = paragraph_ids(&target.document);
    target.run(Box::new(fragment.wrap_paragraphs(0)));
    assert_eq!(paragraph_ids(&target.document), ids);
    let after = target.xml();
    let inner = after.find("FFEEDD").unwrap();
    assert!(after[inner..].contains("<w:b"));
    let reopened = target.reopened();
    assert_eq!(reopened.table_dimensions(0), Some((1, 2)));
    assert_eq!(reopened.table_dimensions(1), Some((1, 1)));
    assert_eq!(reopened.paragraph(4).unwrap().runs[0].text, "After");
    target.undo();
    assert_eq!(target.xml(), before);
    target.redo();
    assert_eq!(target.xml(), after);

    assert!(target
        .try_run(Box::new(fragment.wrap_paragraphs(3)))
        .is_err());
    assert_eq!(target.xml(), after);
}

#[test]
fn copying_an_offset_rectangle_keeps_nested_grids_and_vertical_merges() {
    let source = common::Session::open(
        concat!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/></w:tblPr>"#,
            r#"<w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="2000"/><w:gridCol w:w="3000"/></w:tblGrid>"#,
            r#"<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>"#,
            r#"<w:tr><w:tc><w:p/></w:tc><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc>"#,
            r#"<w:tc><w:p><w:r><w:t>C</w:t></w:r></w:p><w:tbl><w:tblGrid><w:gridCol w:w="1500"/></w:tblGrid>"#,
            r#"<w:tr><w:tc><w:p><w:r><w:t>D</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>E</w:t></w:r></w:p></w:tc></w:tr>"#,
            r#"<w:tr><w:tc><w:p/></w:tc><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>"#,
            r#"<w:tc><w:p><w:r><w:t>F</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#,
        ),
        &[],
    );
    let rectangle = source
        .document
        .table_cell_rectangle(SelectionRange::new(
            TextPosition::new(4, 0),
            TextPosition::new(10, 1),
        ))
        .expect("rectangle ending below the nested table");
    assert_eq!(rectangle.cells(), [(1, 1), (1, 2), (2, 1), (2, 2)]);
    let fragment = source.document.copy_nested_table(&rectangle).unwrap();
    assert_eq!(fragment.paragraph_count(), 6);

    let mut target = common::Session::open(
        concat!(
            r#"<w:p><w:r><w:t>B</w:t></w:r></w:p><w:p><w:r><w:t>C</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>D</w:t></w:r></w:p><w:p><w:r><w:t>E</w:t></w:r></w:p>"#,
            r#"<w:p/><w:p><w:r><w:t>F</w:t></w:r></w:p><w:p/>"#,
        ),
        &[],
    );
    let original = target.xml();
    target.run(Box::new(fragment.wrap_paragraphs(0)));
    let pasted = target.xml();
    let reopened = target.reopened();
    let outer = reopened.table_by_order(0).unwrap();
    assert_eq!(reopened.table_dimensions(0), Some((2, 2)));
    assert_eq!(reopened.table_dimensions(1), Some((1, 1)));
    assert_eq!(
        outer
            .columns
            .iter()
            .map(|col| col.width)
            .collect::<Vec<_>>(),
        [Some(100.0), Some(150.0)]
    );
    assert!(!outer.rows[0].is_header);
    assert_eq!(
        outer.rows[0].cells[0].vertical_merge.as_deref(),
        Some("restart")
    );
    assert_eq!(
        outer.rows[1].cells[0].vertical_merge.as_deref(),
        Some("continue")
    );
    assert!(!pasted.contains("w:w=\"6000\""));
    target.undo();
    assert_eq!(target.xml(), original);
    target.redo();
    assert_eq!(target.xml(), pasted);
}

#[test]
fn a_nested_layout_constructs_a_grid_for_pasted_paragraphs() {
    use jade_docx_editor::word_document::NestedTableClipboard;

    let source = common::Session::open(SOURCE, &[]);
    let layout = source.document.table_by_order(0).unwrap().clone();
    let grid = NestedTableClipboard::from_layout(layout).unwrap();
    assert_eq!(grid.paragraph_count(), 4);
    assert_eq!(grid.layout().rows[0].cells.len(), 2);

    let mut target = common::Session::open(TARGET, &[]);
    target.run(Box::new(grid.wrap_paragraphs(0)));
    let reopened = target.reopened();
    assert_eq!(reopened.table_dimensions(0), Some((1, 2)));
    assert_eq!(reopened.table_dimensions(1), Some((1, 1)));
    assert_eq!(
        reopened.table_by_order(1).unwrap().columns[0].width,
        Some(75.0)
    );
    let inner = reopened.table_by_order(1).unwrap();
    assert_eq!(
        inner.rows[0].cells[0]
            .style
            .get("background-color")
            .map(String::as_str),
        Some("#FFEEDD")
    );
    assert_eq!(reopened.paragraph(2).unwrap().runs[0].text, "C");
}
