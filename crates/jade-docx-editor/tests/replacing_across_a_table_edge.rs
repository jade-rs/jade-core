//! A selection from inside a table to the text behind it, which begins right
//! behind an object. What is put in its place is never struck, or taken away,
//! with the row.

use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
use serde_json::json;

mod common;
use common::Session;

const PICTURE: &str = r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="190500" cy="190500"/><wp:docPr id="1" name="p"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="p"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId10"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="190500" cy="190500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;

fn text(text: &str) -> String {
    format!("<w:r><w:t>{text}</w:t></w:r>")
}

fn send(session: &mut Session, command: serde_json::Value) {
    let commands: Vec<HeadlessCommand> = vec![serde_json::from_value(command).expect("a command")];
    session.selection = apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &HeadlessEditRequest { commands },
    )
    .expect("applied");
}

/// The text of each paragraph, a picture as `▣`.
fn shown(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .map(|index| (document.rendered_paragraph_text(index).to_string()).replace('\u{fffc}', "▣"))
        .collect()
}

/// 前, a table of a picture and 丙, and 丁戊, with
/// the selection from behind the picture to 戊 replaced.
fn replaced(recording: bool, new: &str) -> (Session, String) {
    let cell = |content: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p>{content}</w:p></w:tc>"#
        )
    };
    let body = format!(
        r#"<w:p>{}</w:p><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl><w:p>{}</w:p>"#,
        text("前"),
        cell(PICTURE),
        cell(&text("丙")),
        text("丁戊"),
    );
    let mut session = Session::open(&body, &[("p.png", common::png())]);
    let before = session.xml();
    if recording {
        let track = json!({ "type": "start_change_tracking", "author": "甲" });
        send(&mut session, track);
    }
    assert_eq!(shown(&session.document), ["前", "▣", "丙", "丁戊"]);
    send(
        &mut session,
        json!({
            "type": "replace_range", "text": new,
            "start_paragraph": 1, "start_offset": "\u{fffc}".len(),
            "end_paragraph": 3, "end_offset": "丁".len(),
        }),
    );
    (session, before)
}

fn accepted(session: &Session) -> Vec<String> {
    let mut accepted = Session::new(session.reopened());
    send(&mut accepted, json!({ "type": "accept_revisions" }));
    shown(&accepted.document)
}

#[test]
fn text_over_a_selection_out_of_a_table_is_kept_when_the_changes_are_accepted() {
    for recording in [false, true] {
        let (mut session, before) = replaced(recording, "新");
        assert_eq!(accepted(&session), ["前", "▣新", "", "戊"], "{recording}");
        session.undo();
        assert_eq!(session.xml(), before);
    }
}

/// Enter deletes the selection and breaks the paragraph at the caret left.
#[test]
fn a_paragraph_break_over_a_selection_out_of_a_table_is_kept() {
    for recording in [false, true] {
        let (mut session, _) = replaced(recording, "");
        assert_eq!(accepted(&session), ["前", "戊"], "{recording}");
        let caret = session.selection.expect("a caret").focus;
        send(
            &mut session,
            json!({
                "type": "insert_paragraph_break", "count": 1,
                "paragraph": caret.paragraph, "offset": caret.offset,
            }),
        );
        assert_eq!(accepted(&session), ["前", "", "戊"], "{recording}");
    }
}
