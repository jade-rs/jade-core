//! 変更履歴の記録 is a setting of the document: undo and redo leave it, and
//! the name it records, as the user last set them.

mod common;

use common::{load, package, Session};
use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::{RevisionSession, WordDocument};
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

fn open() -> Session {
    Session::new(load(&package(
        "<w:p><w:r><w:t>Hello</w:t></w:r></w:p><w:p><w:r><w:t>World</w:t></w:r></w:p>",
        &[],
    )))
}

fn run(document: &mut WordDocument, executor: &mut CommandExecutor, command: Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": [command] })).unwrap();
    apply_headless_commands_with_executor_to_document(document, executor, None, &request).unwrap();
}

/// What a host's recording toggle does to the document.
fn record(document: &mut WordDocument, author: Option<&str>) {
    document.set_revision_session(author.map(|author| RevisionSession {
        author: Some(author.into()),
        ..RevisionSession::default()
    }));
}

/// The authors of the insertions recorded in the document.
fn recorded(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .filter_map(|index| document.paragraph(index))
        .flat_map(|paragraph| &paragraph.runs)
        .filter_map(|run| run.revision.as_ref()?.author.clone())
        .collect()
}

/// Formatting set at the caret reaches the typed text as commands after the
/// insertion, which already says all of it is new.
#[test]
fn formatting_text_that_is_an_insertion_records_no_change() {
    let mut session = open();
    record(&mut session.document, Some("A"));
    let range =
        json!({ "start_paragraph": 0, "start_offset": 2, "end_paragraph": 0, "end_offset": 5 });
    let over = |command: Value| {
        let mut command = command;
        let fields = command.as_object_mut().unwrap();
        fields.extend(range.as_object().unwrap().clone());
        command
    };
    let edits = [
        json!({ "type": "insert_text", "paragraph": 0, "offset": 2, "text": "new" }),
        over(json!({ "type": "apply_bold", "enabled": true })),
        over(json!({ "type": "clear_formatting" })),
        over(json!({ "type": "set_run_format", "format": { "scale": 50.0 } })),
    ];
    let [typed, formats @ ..] = edits;
    session.executor.begin_group();
    run(&mut session.document, &mut session.executor, typed);
    session.executor.formatting_new_text(|executor| {
        for format in formats {
            run(&mut session.document, executor, format);
        }
    });
    session.executor.end_group();
    let typed = session.xml();
    assert!(typed.contains("<w:ins "), "{typed}");
    assert!(
        typed.contains(r#"<w:rPr><w:w w:val="50"/></w:rPr><w:t>new</w:t>"#),
        "{typed}"
    );
    assert!(!typed.contains("w:rPrChange"), "{typed}");
    session.undo();
    session.redo();
    assert_eq!(session.xml(), typed);

    // The text that was there has a change to record.
    let edit = json!({ "type": "apply_bold", "enabled": true,
        "start_paragraph": 1, "start_offset": 0, "end_paragraph": 1, "end_offset": 5 });
    run(&mut session.document, &mut session.executor, edit);
    assert_eq!(session.xml().matches("<w:rPrChange ").count(), 1);
}

#[test]
fn undo_and_redo_leave_the_recording_switch_alone() {
    let edits = [
        json!({ "type": "insert_table", "after_paragraph": 0, "rows": 2, "columns": 2 }),
        json!({ "type": "insert_footnote", "paragraph": 0, "offset": 1, "text": "note" }),
        json!({ "type": "add_comment", "start_paragraph": 0, "end_paragraph": 0, "text": "c", "author": "A" }),
        json!({ "type": "insert_text", "paragraph": 0, "offset": 0, "text": "x" }),
        json!({ "type": "set_page_orientation", "landscape": true }),
        json!({ "type": "set_document_protection", "protection": { "edit": "readOnly", "enforced": false } }),
    ];
    for edit in edits {
        for on in [true, false] {
            let Session {
                mut document,
                mut executor,
                mut selection,
            } = open();
            record(&mut document, (!on).then_some("Earlier"));
            run(&mut document, &mut executor, edit.clone());
            record(&mut document, on.then_some("Now"));
            for step in ["undo", "redo", "undo"] {
                let mut ctx = CommandContext::new(&mut document, &mut selection);
                let stepped = if step == "undo" {
                    executor.undo(&mut ctx)
                } else {
                    executor.redo(&mut ctx)
                };
                assert!(stepped.unwrap());
                assert_eq!(
                    document
                        .revision_session()
                        .and_then(|session| session.author.as_deref()),
                    on.then_some("Now"),
                    "{step} of {edit}"
                );
            }
            run(
                &mut document,
                &mut executor,
                json!({ "type": "insert_text", "paragraph": 0, "offset": 2, "text": "later" }),
            );
            assert_eq!(
                recorded(&document),
                if on { vec!["Now"] } else { Vec::new() },
                "typing after undoing {edit}"
            );
        }
    }
}

#[test]
fn a_new_author_is_on_the_next_change() {
    let Session {
        mut document,
        mut executor,
        ..
    } = open();
    document.set_recording_author("Nobody".into());
    assert!(document.revision_session().is_none());
    record(&mut document, Some("First"));
    let insert = |offset: usize| json!({ "type": "insert_text", "paragraph": 1, "offset": offset, "text": "x" });
    run(&mut document, &mut executor, insert(0));
    document.set_recording_author("Second".into());
    run(&mut document, &mut executor, insert(3));
    assert_eq!(recorded(&document), ["First", "Second"]);
}

/// The text of the document's runs, each with how it is marked.
fn marked(document: &WordDocument) -> Vec<(String, char)> {
    (0..document.paragraph_count())
        .filter_map(|index| document.paragraph(index))
        .flat_map(|paragraph| &paragraph.runs)
        .filter(|run| !run.text.is_empty())
        .map(|run| {
            let mark = match &run.revision {
                None => ' ',
                Some(mark) if mark.is_deletion() => '-',
                Some(_) => '+',
            };
            (run.text.clone(), mark)
        })
        .collect()
}

/// A letter and the accent on it are one character, and what has no case is
/// no change, in a field's result cut by the selection too.
#[test]
fn a_changed_case_is_recorded_for_the_characters_it_changes() {
    let field = |result: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> REF _Ref1 \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{result}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    for (body, end, wanted) in [
        (
            "<w:r><w:t>e\u{301}</w:t></w:r>".to_string(),
            3,
            vec![("e\u{301}", '-'), ("E\u{301}", '+')],
        ),
        (field("第１条"), 6, vec![("第１条", ' ')]),
        (
            format!("<w:r><w:t>b</w:t></w:r>{}", field("第１条")),
            7,
            vec![("b", '-'), ("B", '+'), ("第１条", ' ')],
        ),
    ] {
        let mut session = Session::new(load(&package(&format!("<w:p>{body}</w:p>"), &[])));
        record(&mut session.document, Some("B"));
        run(
            &mut session.document,
            &mut session.executor,
            json!({
                "type": "change_case", "mode": "upper",
                "start_paragraph": 0, "start_offset": 0, "end_paragraph": 0, "end_offset": end,
            }),
        );
        let wanted: Vec<(String, char)> = (wanted.into_iter())
            .map(|(text, mark)| (text.to_string(), mark))
            .collect();
        assert_eq!(marked(&session.document), wanted);
    }
}
