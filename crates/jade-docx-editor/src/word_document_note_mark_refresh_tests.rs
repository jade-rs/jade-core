use super::*;
use crate::commands::CommandExecutor;
use crate::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

fn apply(document: &mut WordDocument, executor: &mut CommandExecutor, commands: Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(document, executor, None, &request).unwrap();
}

/// How many times the notes part is parsed while Backspace cancels a
/// tracked Enter in the body of "Hello" with `notes` footnotes.
fn note_part_parses_for_body_marks(notes: usize) -> usize {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../public/fixtures/hello.docx");
    let mut document = executor::block_on(WordDocument::load(
        &std::fs::read(path).unwrap(),
        &Default::default(),
    ))
    .unwrap();
    let mut executor = CommandExecutor::new();
    let body = (0..document.paragraph_count())
        .find(|&index| document.is_body_paragraph_surface(index))
        .unwrap();
    for _ in 0..notes {
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "insert_footnote", "paragraph": body, "offset": 2,
                     "text": "one" }]),
        );
    }
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "start_change_tracking", "author": "A" }]),
    );
    let before = NOTE_PART_PARSES.with(|parses| parses.get());
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_paragraph_break", "paragraph": body, "offset": 1 },
               { "type": "delete_text", "paragraph": body + 1, "offset": 0,
                 "direction": "backward", "count": 1 }]),
    );
    NOTE_PART_PARSES.with(|parses| parses.get()) - before
}

/// Cancelling a tracked Enter in the body decides its mark without reading
/// every note paragraph's mark back from the notes part (#1138 review:
/// with 300 footnotes, that Backspace went from 7.5 ms to 2.3 s).
#[test]
fn deciding_a_body_mark_does_not_parse_the_notes_part_per_note() {
    assert_eq!(
        note_part_parses_for_body_marks(2),
        note_part_parses_for_body_marks(12)
    );
}
