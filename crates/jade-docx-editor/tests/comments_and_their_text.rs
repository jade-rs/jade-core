//! A comment stays on its text, and what it says goes with the last of it:
//! left in its part, it would reach whoever the file is sent to.

mod common;

use common::{load, Session};
use jade_docx_editor::commands::delete_text::{DeleteDirection, DeleteTextCommand};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::RevisionSession;
use jade_docx_headless_api::HeadlessEditRequest;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use serde_json::{json, Value};

/// "Hello comment", with comment 0 and its reply on all of it.
fn open(recording: bool) -> Session {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../public/fixtures/comment.docx");
    let mut session = Session::new(load(&std::fs::read(path).unwrap()));
    record(&mut session, recording);
    session
}

fn record(session: &mut Session, on: bool) {
    session
        .document
        .set_revision_session(on.then(|| RevisionSession {
            author: Some("Reviewer".into()),
            ..RevisionSession::default()
        }));
}

fn run(session: &mut Session, command: Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": [command] })).unwrap();
    session.selection = apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &request,
    )
    .unwrap();
}

fn part(session: &Session, path: &str) -> String {
    common::part(&session.document.export_docx().unwrap(), path)
}

/// The entries of the four comment parts and the anchors in the body.
fn traces(session: &Session) -> usize {
    [
        ("word/comments.xml", "<w:comment "),
        ("word/commentsExtended.xml", "<w15:commentEx "),
        ("word/commentsIds.xml", "<w16cid:commentId "),
        ("word/commentsExtensible.xml", "<w16cex:commentExtensible "),
        ("word/document.xml", "<w:comment"),
    ]
    .iter()
    .map(|(path, tag)| part(session, path).matches(tag).count())
    .sum()
}

fn all_text() -> Value {
    json!({ "type": "replace_range", "start_paragraph": 0, "start_offset": 0,
            "end_paragraph": 0, "end_offset": "Hello comment".len(), "text": "" })
}

/// Undo brings the thread back whole, and redo takes it away again.
fn comes_back(session: &mut Session, traces_before: usize, name: &str) {
    assert_eq!(traces(session), 0, "{name}");
    session.undo();
    assert_eq!(traces(session), traces_before, "{name}: undo");
    session.redo();
    assert_eq!(traces(session), 0, "{name}: redo");
}

#[test]
fn accepting_a_deletion_takes_the_comments_on_it() {
    let mut session = open(true);
    let before = traces(&session);
    assert!(before > 0);
    run(&mut session, all_text());
    assert_eq!(traces(&session), before, "a recorded deletion keeps them");
    run(&mut session, json!({ "type": "accept_revisions" }));
    comes_back(&mut session, before, "accept");
}

#[test]
fn deleting_without_recording_takes_the_comments_on_the_text() {
    let mut session = open(false);
    let before = traces(&session);
    run(&mut session, all_text());
    comes_back(&mut session, before, "delete");
}

#[test]
fn rejecting_an_insertion_takes_the_comments_on_it() {
    let mut session = open(true);
    run(
        &mut session,
        json!({ "type": "insert_text", "paragraph": 0, "offset": 0, "text": "Added " }),
    );
    let before = traces(&session);
    run(
        &mut session,
        json!({ "type": "add_comment", "start_paragraph": 0, "start_offset": 0,
                "end_paragraph": 0, "end_offset": 5, "text": "internal", "author": "Reviewer" }),
    );
    assert!(part(&session, "word/comments.xml").contains("internal"));
    run(&mut session, json!({ "type": "reject_revisions" }));
    assert_eq!(traces(&session), before);
    assert!(!part(&session, "word/comments.xml").contains("internal"));
    session.undo();
    assert!(part(&session, "word/comments.xml").contains("internal"));
}

#[test]
fn a_comment_on_text_that_stays_is_kept() {
    let mut session = open(true);
    let before = traces(&session);
    run(
        &mut session,
        json!({ "type": "replace_range", "start_paragraph": 0, "start_offset": 0,
                "end_paragraph": 0, "end_offset": 5, "text": "" }),
    );
    run(&mut session, json!({ "type": "accept_revisions" }));
    assert_eq!(traces(&session), before);
}

#[test]
fn a_paragraph_split_behind_a_field_and_a_comment_leaves_the_comment() {
    let run_of = |content: &str| format!("<w:r>{content}</w:r>");
    let mut body = String::from("<w:p>");
    for content in [
        "<w:t>ab</w:t>",
        r#"<w:fldChar w:fldCharType="begin"/>"#,
        "<w:instrText> DATE </w:instrText>",
        r#"<w:fldChar w:fldCharType="separate"/>"#,
        "<w:t>2026</w:t>",
        r#"<w:fldChar w:fldCharType="end"/>"#,
        "<w:t>xshall</w:t>",
    ] {
        body += &run_of(content);
    }
    let mut session = Session::open(&(body + "</w:p>"), &[]);
    run(
        &mut session,
        json!({ "type": "add_comment", "start_paragraph": 0, "start_offset": 2,
                "end_paragraph": 0, "end_offset": 3, "text": "note" }),
    );
    run(
        &mut session,
        json!({ "type": "insert_paragraph_break", "paragraph": 0, "offset": 5, "count": 1 }),
    );
    let xml = session.xml();
    let (first, second) = xml.split_once("</w:p>").unwrap();
    let place = |needle: &str| first.find(needle).unwrap();
    assert!(place("commentRangeStart") < place(">x</w:t>"));
    assert!(place(">x</w:t>") < place("commentRangeEnd"));
    assert!(place("commentReference") < place(">sh</w:t>"));
    assert!(!second.contains("comment"));
}

#[test]
fn a_comment_stays_when_its_text_is_replaced() {
    let body = "<w:p><w:r><w:t>fee alpha end</w:t></w:r></w:p>";
    for recording in [false, true] {
        let mut session = Session::open(body, &[]);
        run(
            &mut session,
            json!({ "type": "add_comment", "start_paragraph": 0, "start_offset": 4,
                    "end_paragraph": 0, "end_offset": 9, "text": "why?" }),
        );
        record(&mut session, recording);
        let marks = |session: &Session| {
            [
                part(session, "word/document.xml")
                    .matches("<w:comment")
                    .count(),
                part(session, "word/comments.xml").matches("why?").count(),
            ]
        };
        run(
            &mut session,
            json!({ "type": "replace_range", "start_paragraph": 0, "start_offset": 4,
                    "end_paragraph": 0, "end_offset": 9, "text": "b" }),
        );
        assert_eq!(marks(&session), [3, 1], "recording {recording}");
        if recording {
            run(&mut session, json!({ "type": "accept_revisions" }));
            assert_eq!(marks(&session), [3, 1], "accepted");
        }
    }
}

/// A deletion looks for comments in the paragraphs it reaches only.
#[test]
fn deleting_the_last_text_of_a_comment_over_several_paragraphs_takes_it() {
    let paragraph = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let body = ["one", "two", "three", "four", "five"]
        .map(paragraph)
        .concat();
    let mut session = Session::open(&body, &[]);
    run(
        &mut session,
        json!({ "type": "add_comment", "start_paragraph": 1, "start_offset": 0,
                "end_paragraph": 3, "end_offset": 4, "text": "note" }),
    );
    let delete = |session: &mut Session, at: usize, from: usize, to: usize| {
        run(
            session,
            json!({ "type": "replace_range", "start_paragraph": at, "start_offset": from,
                    "end_paragraph": at, "end_offset": to, "text": "" }),
        );
    };
    let is_there = |session: &Session| part(session, "word/comments.xml").contains("note");
    delete(&mut session, 0, 0, 3);
    delete(&mut session, 1, 0, 3);
    delete(&mut session, 3, 0, 4);
    delete(&mut session, 2, 1, 5);
    assert!(is_there(&session), "its last letter is left");
    // Neither end of the comment is in this paragraph.
    delete(&mut session, 2, 0, 1);
    assert!(!is_there(&session));
    assert!(!session.xml().contains("w:comment"));
    session.undo();
    assert!(is_there(&session));
    assert_eq!(session.xml().matches("<w:comment").count(), 3);
}

#[test]
fn backspace_over_the_last_letter_of_a_comment_takes_it() {
    let body = "<w:p><w:r><w:t>abc</w:t></w:r></w:p>";
    let mut session = Session::open(body, &[]);
    run(
        &mut session,
        json!({ "type": "add_comment", "start_paragraph": 0, "start_offset": 1,
                "end_paragraph": 0, "end_offset": 2, "text": "note" }),
    );
    let caret = SelectionRange::collapsed(TextPosition::new(0, 2));
    session.run(Box::new(DeleteTextCommand::new(
        caret,
        DeleteDirection::Backward,
    )));
    assert!(!session.xml().contains("w:comment"));
    session.undo();
    assert_eq!(session.xml().matches("<w:comment").count(), 3);
}
