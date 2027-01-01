//! A bookmark is where its markers are in the document, also in a paragraph
//! an edit has written anew; and a note set inside a ruby leaves the ruby
//! over the whole of its text.

use jade_docx_editor::commands::insert_endnote::InsertEndnoteCommand;
use jade_docx_editor::commands::insert_equation::InsertEquationCommand;
use jade_docx_editor::commands::insert_paragraph_break::InsertParagraphBreakCommand;
use jade_docx_editor::commands::set_ruby::SetRubyCommand;
use jade_docx_editor::word_document::{EquationPlacement, WordDocument};
use jade_docx_headless_api::HeadlessRuby;
use jade_docx_layout::selection::{SelectionRange, TextPosition};

mod common;
use common::Session;

const BODY: &str = r#"<w:p><w:r><w:t>zero</w:t></w:r></w:p><w:p><w:bookmarkStart w:id="1" w:name="one"/><w:r><w:t>one</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p><w:p><w:bookmarkStart w:id="2" w:name="empty"/><w:bookmarkEnd w:id="2"/></w:p><w:p><w:r><w:t>three </w:t></w:r><w:bookmarkStart w:id="3" w:name="three"/><w:r><w:t>more</w:t></w:r><w:bookmarkEnd w:id="3"/></w:p>"#;

fn at(paragraph: usize, offset: usize) -> SelectionRange {
    SelectionRange::collapsed(TextPosition::new(paragraph, offset))
}

fn bookmarks(document: &WordDocument) -> Vec<Option<TextPosition>> {
    ["one", "empty", "three"]
        .map(|name| document.bookmark_position(name))
        .to_vec()
}

/// Opens [`BODY`] and presses Enter in the first paragraph, which moves every
/// bookmark away from where the file had it.
fn moved() -> Session {
    let mut session = Session::open(BODY, &[]);
    session.run(Box::new(InsertParagraphBreakCommand::new(at(0, 2))));
    session
}

#[test]
fn a_bookmark_moves_with_its_paragraph_beside_an_equation() {
    let mut session = moved();
    let omml = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x+1</m:t></m:r></m:oMath>"#;
    for position in [at(2, 1), at(4, 8)] {
        session.run(Box::new(InsertEquationCommand::new(
            position,
            omml.to_string(),
            EquationPlacement::Inline,
        )));
    }
    let live = bookmarks(&session.document);
    assert_eq!(live[1], Some(TextPosition::new(3, 0)));
    assert_eq!(live, bookmarks(&session.reopened()));
}

#[test]
fn a_bookmark_moves_with_its_paragraph_into_a_table() {
    let mut session = moved();
    session
        .document
        .convert_text_to_table(1, 2, "\t", None)
        .unwrap();
    let live = bookmarks(&session.document);
    assert!(live.iter().all(Option::is_some));
    assert_eq!(live, bookmarks(&session.reopened()));
}

#[test]
fn a_note_in_a_ruby_leaves_the_ruby_over_all_of_its_text() {
    let mut session = Session::open(BODY, &[]);
    session.run(Box::new(SetRubyCommand::new(
        0,
        0,
        4,
        Some(HeadlessRuby {
            text: "るび".to_string(),
            ..HeadlessRuby::default()
        }),
    )));
    session.run(Box::new(InsertEndnoteCommand::new(
        at(0, 2),
        "note".to_string(),
    )));
    // Whether each run is in the base, and whether it starts it.
    let base = |document: &WordDocument| {
        let paragraph = document.paragraph(0).unwrap();
        paragraph
            .runs
            .iter()
            .map(|run| {
                let ruby = run.properties.as_ref()?.ruby.as_ref()?;
                Some(ruby.continuation)
            })
            .collect::<Vec<_>>()
    };
    let live = base(&session.document);
    assert_eq!(live, [Some(false), Some(true), Some(true)]);
    assert_eq!(live, base(&session.reopened()));
}

#[test]
fn a_bookmark_in_a_table_is_in_its_cell_before_the_first_edit() {
    let cell = |content: &str| {
        format!(r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{content}</w:tc>"#)
    };
    let body = format!(
        r#"<w:p><w:r><w:t>before</w:t></w:r></w:p><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>{}"#,
        cell("<w:p/><w:p><w:r><w:t>a</w:t></w:r></w:p>"),
        cell(
            r#"<w:p><w:bookmarkStart w:id="1" w:name="one"/><w:r><w:t>b</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#
        ),
        cell(
            r#"<w:p><w:r><w:t>c</w:t></w:r><w:bookmarkStart w:id="2" w:name="empty"/><w:bookmarkEnd w:id="2"/></w:p>"#
        ),
        cell("<w:p/>"),
        r#"<w:p><w:bookmarkStart w:id="3" w:name="three"/><w:r><w:t>after</w:t></w:r><w:bookmarkEnd w:id="3"/></w:p>"#,
    );
    let bytes = common::package(&body, &[]);
    let opened = futures::executor::block_on(WordDocument::load_for_initial_render(
        &bytes,
        &Default::default(),
    ))
    .unwrap();
    let expected = [(3, 0), (4, 1), (6, 0)]
        .map(|(paragraph, offset)| Some(TextPosition::new(paragraph, offset)))
        .to_vec();
    assert_eq!(bookmarks(&common::load(&bytes)), expected);
    assert_eq!(bookmarks(&opened), expected);
}
