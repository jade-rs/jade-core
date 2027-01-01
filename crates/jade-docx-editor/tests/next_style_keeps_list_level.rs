//! Enter at the end of a heading starts a paragraph of the style's next
//! style. What the copied `w:numPr` leaves out is that style's.

use jade_docx_editor::commands::insert_paragraph_break::InsertParagraphBreakCommand;
use jade_docx_editor::commands::set_paragraph_style::SetParagraphStyleCommand;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_layout::selection::{SelectionRange, TextPosition};

mod common;
use common::Session;

const STYLES: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="One"><w:name w:val="One"/><w:basedOn w:val="Normal"/><w:next w:val="Two"/><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Two"><w:name w:val="Two"/><w:basedOn w:val="Normal"/><w:pPr><w:numPr><w:ilvl w:val="2"/><w:numId w:val="2"/></w:numPr></w:pPr></w:style>"#;

fn list(document: &WordDocument, paragraph: usize) -> (Option<String>, Option<u32>) {
    document
        .paragraph(paragraph)
        .and_then(|paragraph| paragraph.properties.as_ref()?.numbering.clone())
        .map_or((None, None), |numbering| (numbering.id, numbering.level))
}

#[test]
fn the_level_or_list_a_paragraph_leaves_out_is_its_new_styles() {
    for (number, expected) in [
        (r#"<w:numId w:val="1"/>"#, ("1", 2)),
        (r#"<w:ilvl w:val="0"/>"#, ("2", 0)),
        (r#"<w:ilvl w:val="0"/><w:numId w:val="1"/>"#, ("1", 0)),
    ] {
        let body = format!(
            r#"<w:p><w:pPr><w:pStyle w:val="One"/><w:numPr>{number}</w:numPr></w:pPr><w:r><w:t>ab</w:t></w:r></w:p>"#
        );
        let mut session = Session::new(common::load(&common::styled_package(&body, STYLES)));
        session.run(Box::new(InsertParagraphBreakCommand::new(
            SelectionRange::collapsed(TextPosition::new(0, 2)),
        )));
        let expected = (Some(expected.0.to_string()), Some(expected.1));
        assert_eq!(list(&session.reopened(), 1), expected, "{number}");
        assert_eq!(list(&session.document, 1), expected, "{number}");

        let mut session = Session::new(common::load(&common::styled_package(&body, STYLES)));
        session.run(Box::new(SetParagraphStyleCommand::new(
            0,
            0,
            Some("Two".to_string()),
        )));
        assert_eq!(
            list(&session.document, 0),
            list(&session.reopened(), 0),
            "style {number}"
        );
    }
}
