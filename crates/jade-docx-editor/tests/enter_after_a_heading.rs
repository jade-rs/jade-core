//! Enter at the end of a heading starts the next style's paragraph, in the
//! saved file as on screen.

use jade_docx_editor::commands::insert_paragraph_break::InsertParagraphBreakCommand;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_layout::selection::{SelectionRange, TextPosition};

mod common;
use common::Session;

const STYLES: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading"><w:name w:val="heading 1"/><w:next w:val="Normal"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#;
const MARK: &str = r#"<w:sz w:val="72"/>"#;

fn mark(document: &WordDocument, index: usize) -> Option<f64> {
    let properties = document.paragraph(index)?.properties.as_ref()?;
    properties
        .mark_run_properties
        .as_ref()?
        .font_size
        .map(f64::from)
}

#[test]
fn the_new_paragraphs_mark_does_not_keep_the_headings_formatting() {
    let body = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading"/><w:rPr><w:ins w:id="4" w:author="A"/>{MARK}</w:rPr></w:pPr><w:r><w:rPr>{MARK}</w:rPr><w:t>Title</w:t></w:r></w:p><w:p/>"#
    );
    let mut session = Session::new(common::load(&common::styled_package(&body, STYLES)));
    let before = session.xml();
    session.run(Box::new(InsertParagraphBreakCommand::new(
        SelectionRange::collapsed(TextPosition::new(0, 5)),
    )));
    for document in [&session.document, &session.reopened()] {
        assert_eq!(mark(document, 0), Some(36.0));
        assert_eq!(mark(document, 1), None);
    }
    // The tracked insertion of the paragraph stays.
    assert_eq!(session.xml().matches("<w:ins ").count(), 1);
    session.undo();
    assert_eq!(session.xml(), before);
}
