//! Deleting paragraphs that hold one end of a bookmark keeps the bookmark,
//! with that end at the place of the deleted text, as Word does.

use jade_docx_editor::commands::insert_text::InsertTextCommand;
use jade_docx_layout::selection::{SelectionRange, TextPosition};

mod common;
use common::Session;

const BODY: &str = r#"<w:p><w:bookmarkStart w:id="1" w:name="into"/><w:r><w:t>zero</w:t></w:r></w:p><w:p><w:bookmarkStart w:id="2" w:name="first"/><w:r><w:t>one</w:t></w:r></w:p><w:p><w:bookmarkStart w:id="3" w:name="whole"/><w:r><w:t>two</w:t></w:r><w:bookmarkEnd w:id="1"/><w:bookmarkEnd w:id="2"/><w:bookmarkEnd w:id="3"/><w:bookmarkStart w:id="4" w:name="out"/><w:permStart w:id="9" w:edGrp="everyone"/></w:p><w:p><w:bookmarkStart w:id="5" w:name="cut"/><w:r><w:t>three</w:t></w:r></w:p><w:p><w:r><w:t>four</w:t></w:r><w:bookmarkEnd w:id="4"/><w:permEnd w:id="9"/><w:bookmarkEnd w:id="5"/></w:p>"#;

#[test]
fn a_bookmark_that_reaches_out_of_the_deleted_text_stays() {
    let mut session = Session::open(BODY, &[]);
    let opened = session.xml();
    session.run(Box::new(InsertTextCommand::new(
        SelectionRange::new(TextPosition::new(1, 1), TextPosition::new(3, 2)),
        "x".to_string(),
        None,
    )));
    let xml = session.xml();
    for (id, kept) in [(1, 1), (2, 1), (3, 0), (4, 1), (5, 1)] {
        for tag in ["bookmarkStart", "bookmarkEnd"] {
            let count = xml.matches(&format!(r#"<w:{tag} w:id="{id}""#)).count();
            assert_eq!(count, kept, "{tag} {id}: {xml}");
        }
    }
    assert_eq!(xml.matches("<w:permStart ").count(), 1, "{xml}");
    let reopened = session.reopened();
    for name in ["into", "first", "out", "cut"] {
        let live = session.document.bookmark_position(name);
        assert!(live.is_some(), "{name}");
        assert_eq!(live, reopened.bookmark_position(name), "{name}");
    }
    session.undo();
    assert_eq!(session.xml(), opened);
}
