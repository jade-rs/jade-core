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
