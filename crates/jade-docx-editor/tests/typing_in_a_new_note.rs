//! What is typed after inserting a footnote or endnote is the note's text,
//! as in Word: the caret moves from the body into the note.

use jade_docx_editor::commands::insert_endnote::{delete_endnote_command, InsertEndnoteCommand};
use jade_docx_editor::commands::insert_footnote::{delete_footnote_command, InsertFootnoteCommand};
use jade_docx_editor::commands::insert_text::InsertTextCommand;
use jade_docx_editor::commands::Command;
use jade_docx_editor::word_document::RevisionSession;
use jade_docx_layout::selection::{SelectionRange, TextPosition};

mod common;
use common::{part, Session};

const BODY: &str = r#"<w:p><w:r><w:t>first</w:t></w:r></w:p><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>last</w:t></w:r></w:p>"#;

fn insert(session: &mut Session, paragraph: usize, offset: usize, endnote: bool) {
    let at = SelectionRange::collapsed(TextPosition::new(paragraph, offset));
    session.selection = Some(at);
    let note: Box<dyn Command> = if endnote {
        Box::new(InsertEndnoteCommand::new(at, String::new()))
    } else {
        Box::new(InsertFootnoteCommand::new(at, String::new()))
    };
    session.run(note);
}

/// Types where the caret is.
fn type_text(session: &mut Session, text: &str) {
    let at = session.selection.expect("a caret");
    session.run(Box::new(InsertTextCommand::new(at, text.into(), None)));
}

/// The text of each note, in the order of the file.
fn notes(session: &Session, endnote: bool) -> Vec<String> {
    let (name, tag) = if endnote {
        ("word/endnotes.xml", "<w:endnote ")
    } else {
        ("word/footnotes.xml", "<w:footnote ")
    };
    let xml = part(&session.document.export_docx().expect("export"), name);
    xml.split(tag)
        .skip(1)
        .filter(|note| !note.contains("eparator"))
        .map(text)
        .collect()
}

fn text(xml: &str) -> String {
    xml.split("<w:t")
        .skip(1)
        .filter(|rest| rest.starts_with(['>', ' ']))
        .map(|rest| {
            let start = rest.find('>').expect("a tag") + 1;
            &rest[start..rest.find("</w:t>").expect("text")]
        })
        .collect()
}

#[test]
fn text_typed_after_a_note_is_inserted_goes_into_it() {
    for endnote in [false, true] {
        for record in [false, true] {
            // A paragraph, a table cell and the last paragraph.
            for paragraph in 0..3 {
                let case = format!("endnote {endnote}, record {record}, paragraph {paragraph}");
                let mut session = Session::open(BODY, &[]);
                if record {
                    session
                        .document
                        .set_revision_session(Some(RevisionSession::default()));
                }
                insert(&mut session, paragraph, 2, endnote);
                let caret = session.selection;
                let inserted = session.xml();
                type_text(&mut session, "typed");
                let typed = notes(&session, endnote);
                assert_eq!(typed.len(), 1, "{case}");
                assert_eq!(typed[0].trim(), "typed", "{case}");
                assert_eq!(session.xml(), inserted, "{case}");

                session.undo();
                session.undo();
                assert_eq!(
                    session.selection,
                    Some(SelectionRange::collapsed(TextPosition::new(paragraph, 2))),
                    "{case}"
                );
                assert_eq!(text(&session.xml()), "firstcelllast", "{case}");
                session.redo();
                assert_eq!(session.selection, caret, "{case}");
                type_text(&mut session, "again");
                assert_eq!(notes(&session, endnote)[0].trim(), "again", "{case}");
                assert_eq!(text(&session.xml()), "firstcelllast", "{case}");
            }
        }
    }
}

#[test]
fn each_of_several_notes_gets_the_text_typed_after_it() {
    for endnote in [false, true] {
        let mut session = Session::open(BODY, &[]);
        // The second note stands in front of the first, the third behind it.
        for (offset, name) in [(3, "one"), (1, "two"), (5, "three")] {
            insert(&mut session, 0, offset, endnote);
            type_text(&mut session, name);
        }
        let mut typed: Vec<String> = notes(&session, endnote)
            .iter()
            .map(|note| note.trim().to_owned())
            .collect();
        typed.sort();
        assert_eq!(typed, ["one", "three", "two"], "endnote {endnote}");
        assert_eq!(text(&session.xml()), "firstcelllast", "endnote {endnote}");
    }
}

#[test]
fn deleting_a_note_leaves_a_caret_in_it_where_its_mark_was() {
    for endnote in [false, true] {
        let mut session = Session::open(BODY, &[]);
        insert(&mut session, 0, 2, endnote);
        type_text(&mut session, "typed");
        session.run(if endnote {
            Box::new(delete_endnote_command("2".into()))
        } else {
            Box::new(delete_footnote_command("2".into()))
        });
        assert_eq!(
            session.selection,
            Some(SelectionRange::collapsed(TextPosition::new(0, 2))),
            "endnote {endnote}"
        );
        type_text(&mut session, "X");
        assert_eq!(text(&session.xml()), "fiXrstcelllast", "endnote {endnote}");
    }
}
