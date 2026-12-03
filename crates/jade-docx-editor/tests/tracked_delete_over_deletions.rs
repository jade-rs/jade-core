//! #1151: with changes tracked, Backspace and Delete step over what review
//! already shows deleted (struck-out text and deleted paragraph marks) and
//! delete the next thing still there, as Word does. They never fail on a
//! mark that is already deleted.

use jade_docx_editor::commands::CommandExecutor;
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

mod common;

fn apply(document: &mut WordDocument, executor: &mut CommandExecutor, commands: Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(document, executor, None, &request).unwrap();
}

fn start_tracking(document: &mut WordDocument, executor: &mut CommandExecutor, author: &str) {
    apply(
        document,
        executor,
        json!([{ "type": "start_change_tracking", "author": author }]),
    );
}

fn paragraphs(texts: &[&str]) -> String {
    texts
        .iter()
        .map(|text| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"))
        .collect()
}

fn texts(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .map(|index| {
            document
                .paragraph(index)
                .unwrap()
                .runs
                .iter()
                .map(|run| run.text.as_str())
                .collect()
        })
        .collect()
}

fn reload(document: &WordDocument) -> WordDocument {
    common::load(&document.export_docx().unwrap())
}

fn decided(document: &WordDocument, decision: &str) -> WordDocument {
    let mut decided = reload(document);
    apply(
        &mut decided,
        &mut CommandExecutor::new(),
        json!([{ "type": decision }]),
    );
    decided
}

/// Every `w:ins` and `w:del` saved has an id of its own.
fn assert_revision_ids_distinct(xml: &str) {
    let mut ids = Vec::new();
    for tag in ["<w:ins ", "<w:del "] {
        let mut rest = xml;
        while let Some(at) = rest.find(tag) {
            rest = &rest[at + tag.len()..];
            let element = &rest[..rest.find('>').unwrap()];
            let id = &element[element.find(r#"w:id=""#).unwrap() + 6..];
            ids.push(id[..id.find('"').unwrap()].to_owned());
        }
    }
    let mut distinct = ids.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), ids.len(), "{ids:?}: {xml}");
}

/// How many paragraph marks of `xml` are tracked deletions.
fn deleted_marks(xml: &str) -> usize {
    xml.split("<w:pPr>")
        .skip(1)
        .filter(|rest| rest[..rest.find("</w:pPr>").unwrap()].contains("<w:del "))
        .count()
}

fn deleted_text(xml: &str) -> String {
    xml.split("<w:delText")
        .skip(1)
        .map(|rest| {
            let rest = &rest[rest.find('>').unwrap() + 1..];
            &rest[..rest.find("</w:delText>").unwrap()]
        })
        .collect()
}

/// Presses the key at `at` again and again, the caret put back there each
/// time (as after a click), and checks where each press leaves the caret.
fn press_at(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    at: (usize, usize),
    backward: bool,
    carets: &[(usize, usize)],
) {
    for (press, &caret) in carets.iter().enumerate() {
        assert_eq!(
            common::delete_key(document, executor, at, backward, &common::document_xml),
            caret,
            "press {press}"
        );
    }
}

/// "Aaa" / "Bbb" / "Ccc", Backspace at the start of "Ccc" six times. The
/// first deletes the mark before it; the next ones step over that mark and
/// the text they have deleted, taking "Bbb" letter by letter, then the mark
/// after "Aaa", then its last letter.
#[test]
fn repeated_tracked_backspace_steps_over_deleted_marks_and_text() {
    let mut executor = CommandExecutor::new();
    let mut document = common::load(&common::package(&paragraphs(&["Aaa", "Bbb", "Ccc"]), &[]));
    start_tracking(&mut document, &mut executor, "A");
    press_at(
        &mut document,
        &mut executor,
        (2, 0),
        true,
        &[(1, 3), (1, 2), (1, 1), (1, 0), (0, 3), (0, 2)],
    );
    for document in [&document, &reload(&document)] {
        let xml = common::document_xml(document);
        assert_eq!(texts(document), ["Aaa", "Bbb", "Ccc"], "{xml}");
        assert_eq!(deleted_marks(&xml), 2, "{xml}");
        assert_eq!(deleted_text(&xml), "aBbb", "{xml}");
        assert_revision_ids_distinct(&xml);
    }
    assert_eq!(texts(&decided(&document, "accept_revisions")), ["AaCcc"]);
    assert_eq!(
        texts(&decided(&document, "reject_revisions")),
        ["Aaa", "Bbb", "Ccc"]
    );
}

/// Delete at the end of "Aaa" six times: its mark, then "Bbb" letter by
/// letter past that mark, then the mark after "Bbb", then "C". Each press
/// leaves the caret after what it deleted, as Word does (#1153 follow-up).
#[test]
fn repeated_tracked_delete_steps_over_deleted_marks_and_text() {
    let mut executor = CommandExecutor::new();
    let mut document = common::load(&common::package(&paragraphs(&["Aaa", "Bbb", "Ccc"]), &[]));
    start_tracking(&mut document, &mut executor, "A");
    press_at(
        &mut document,
        &mut executor,
        (0, 3),
        false,
        &[(1, 0), (1, 1), (1, 2), (1, 3), (2, 0), (2, 1)],
    );
    for document in [&document, &reload(&document)] {
        let xml = common::document_xml(document);
        assert_eq!(texts(document), ["Aaa", "Bbb", "Ccc"], "{xml}");
        assert_eq!(deleted_marks(&xml), 2, "{xml}");
        assert_eq!(deleted_text(&xml), "BbbC", "{xml}");
        assert_revision_ids_distinct(&xml);
    }
    assert_eq!(texts(&decided(&document, "accept_revisions")), ["Aaacc"]);
    assert_eq!(
        texts(&decided(&document, "reject_revisions")),
        ["Aaa", "Bbb", "Ccc"]
    );
}

/// Following the caret each press leaves, as holding the key does.
#[test]
fn tracked_backspace_and_delete_from_the_caret_they_leave() {
    for backward in [true, false] {
        let mut executor = CommandExecutor::new();
        let mut document = common::load(&common::package(&paragraphs(&["Ab", "Cd", "Ef"]), &[]));
        start_tracking(&mut document, &mut executor, "A");
        let mut caret = if backward { (2, 0) } else { (0, 2) };
        for _ in 0..4 {
            caret = common::delete_key(
                &mut document,
                &mut executor,
                caret,
                backward,
                &common::document_xml,
            );
        }
        let xml = common::document_xml(&document);
        assert_eq!(deleted_marks(&xml), 2, "{xml}");
        assert_eq!(deleted_text(&xml), "Cd", "{xml}");
        assert_eq!(caret, if backward { (0, 2) } else { (2, 0) });
        assert_revision_ids_distinct(&xml);
        assert_eq!(texts(&decided(&document, "accept_revisions")), ["AbEf"]);
        assert_eq!(
            texts(&decided(&document, "reject_revisions")),
            ["Ab", "Cd", "Ef"]
        );
    }
}

/// Another author's deleted mark and text are stepped over; the text the
/// current author inserted goes outright, another author's insertion is
/// marked deleted.
#[test]
fn tracked_backspace_over_another_authors_deletion_into_insertions() {
    for (inserted_by, kept_inserted) in [("A", ""), ("C", "Xy")] {
        let body = format!(
            r#"<w:p><w:pPr><w:rPr><w:del w:id="1" w:author="B" w:date="2026-01-01T00:00:00Z"/></w:rPr></w:pPr><w:r><w:t>Aaa</w:t></w:r><w:ins w:id="2" w:author="{inserted_by}" w:date="2026-01-01T00:00:00Z"><w:r><w:t>Xy</w:t></w:r></w:ins><w:del w:id="3" w:author="B" w:date="2026-01-01T00:00:00Z"><w:r><w:delText>Zz</w:delText></w:r></w:del></w:p><w:p><w:r><w:t>Ccc</w:t></w:r></w:p>"#
        );
        let mut executor = CommandExecutor::new();
        let mut document = common::load(&common::package(&body, &[]));
        start_tracking(&mut document, &mut executor, "A");
        let carets = [(0, 4), (0, 3), (0, 2)];
        press_at(&mut document, &mut executor, (1, 0), true, &carets);
        for document in [&document, &reload(&document)] {
            let xml = common::document_xml(document);
            assert_eq!(deleted_marks(&xml), 1, "{xml}");
            assert_eq!(
                deleted_text(&xml),
                format!("a{kept_inserted}Zz"),
                "{inserted_by}: {xml}"
            );
            assert_revision_ids_distinct(&xml);
        }
        assert_eq!(
            texts(&decided(&document, "accept_revisions")),
            ["AaCcc"],
            "{inserted_by}"
        );
        assert_eq!(
            texts(&decided(&document, "reject_revisions")),
            ["AaaZz", "Ccc"],
            "{inserted_by}"
        );
    }
}

/// The current author's own inserted mark between "Aaa" and a paragraph
/// already deleted goes outright, joining them; the next Backspace steps
/// over the deleted paragraph to the "a" before it.
#[test]
fn tracked_backspace_over_a_deleted_paragraph_into_an_own_inserted_mark() {
    let date = r#"w:date="2026-01-01T00:00:00Z""#;
    let body = format!(
        r#"<w:p><w:pPr><w:rPr><w:ins w:id="1" w:author="A" {date}/></w:rPr></w:pPr><w:r><w:t>Aaa</w:t></w:r></w:p><w:p><w:pPr><w:rPr><w:del w:id="2" w:author="B" {date}/></w:rPr></w:pPr><w:del w:id="3" w:author="B" {date}><w:r><w:delText>Bbb</w:delText></w:r></w:del></w:p><w:p><w:r><w:t>Ccc</w:t></w:r></w:p>"#
    );
    let mut executor = CommandExecutor::new();
    let mut document = common::load(&common::package(&body, &[]));
    start_tracking(&mut document, &mut executor, "A");
    let caret = common::delete_key(
        &mut document,
        &mut executor,
        (2, 0),
        true,
        &common::document_xml,
    );
    assert_eq!(caret, (0, 3));
    assert_eq!(texts(&document), ["AaaBbb", "Ccc"]);
    let xml = common::document_xml(&document);
    assert!(!xml.contains("<w:ins "), "{xml}");
    let caret = common::delete_key(
        &mut document,
        &mut executor,
        (1, 0),
        true,
        &common::document_xml,
    );
    assert_eq!(caret, (0, 2));
    for document in [&document, &reload(&document)] {
        let xml = common::document_xml(document);
        assert_eq!(deleted_marks(&xml), 1, "{xml}");
        assert_eq!(deleted_text(&xml), "aBbb", "{xml}");
        assert_revision_ids_distinct(&xml);
    }
    assert_eq!(texts(&decided(&document, "accept_revisions")), ["AaCcc"]);
    assert_eq!(
        texts(&decided(&document, "reject_revisions")),
        ["AaaBbb", "Ccc"]
    );
}

/// In a table cell the key goes as far as the cell's edge and no further:
/// once everything before (or after) the caret in the cell is deleted,
/// pressing it again changes nothing, as in Word.
#[test]
fn repeated_tracked_backspace_and_delete_stop_at_a_cell_edge() {
    let cell = |texts: &[&str]| format!("<w:tc>{}</w:tc>", paragraphs(texts));
    let body = format!(
        r#"{}<w:tbl><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>{}"#,
        paragraphs(&["Before"]),
        cell(&["Ab", "Cd"]),
        cell(&["Ef"]),
        paragraphs(&["After"]),
    );
    for backward in [true, false] {
        let mut executor = CommandExecutor::new();
        let mut document = common::load(&common::package(&body, &[]));
        start_tracking(&mut document, &mut executor, "A");
        let (at, carets) = if backward {
            ((2, 0), [(1, 2), (1, 1), (1, 0), (1, 0), (1, 0)])
        } else {
            ((1, 2), [(2, 0), (2, 1), (2, 2), (2, 2), (2, 2)])
        };
        press_at(&mut document, &mut executor, at, backward, &carets);
        for document in [&document, &reload(&document)] {
            let xml = common::document_xml(document);
            assert_eq!(texts(document), ["Before", "Ab", "Cd", "Ef", "After"]);
            assert_eq!(deleted_marks(&xml), 1, "{xml}");
            assert_eq!(
                deleted_text(&xml),
                if backward { "Ab" } else { "Cd" },
                "{xml}"
            );
            assert_revision_ids_distinct(&xml);
        }
        assert_eq!(
            texts(&decided(&document, "accept_revisions")),
            ["Before", if backward { "Cd" } else { "Ab" }, "Ef", "After"]
        );
        assert_eq!(
            texts(&decided(&document, "reject_revisions")),
            ["Before", "Ab", "Cd", "Ef", "After"]
        );
    }
}

/// Tracked Delete leaves the caret after the character it marks deleted,
/// so holding Delete strikes the text out moving forward, as in Word. Text
/// the current author inserted goes outright and the caret stays; a mark
/// it deletes puts the caret at the start of the next paragraph.
#[test]
fn tracked_delete_moves_the_caret_past_what_it_deletes() {
    let date = r#"w:date="2026-01-01T00:00:00Z""#;
    let body = format!(
        r#"<w:p><w:ins w:id="1" w:author="A" {date}><w:r><w:t>Xy</w:t></w:r></w:ins><w:r><w:t>Zz</w:t></w:r></w:p><w:p><w:r><w:t>Cd</w:t></w:r></w:p>"#
    );
    let mut executor = CommandExecutor::new();
    let mut document = common::load(&common::package(&body, &[]));
    start_tracking(&mut document, &mut executor, "A");
    let mut caret = (0, 0);
    let mut carets = Vec::new();
    for _ in 0..6 {
        caret = common::delete_key(
            &mut document,
            &mut executor,
            caret,
            false,
            &common::document_xml,
        );
        carets.push(caret);
    }
    assert_eq!(carets, [(0, 0), (0, 0), (0, 1), (0, 2), (1, 0), (1, 1)]);
    for document in [&document, &reload(&document)] {
        let xml = common::document_xml(document);
        assert_eq!(texts(document), ["Zz", "Cd"], "{xml}");
        assert_eq!(deleted_marks(&xml), 1, "{xml}");
        assert_eq!(deleted_text(&xml), "ZzC", "{xml}");
        assert_revision_ids_distinct(&xml);
    }
    assert_eq!(texts(&decided(&document, "accept_revisions")), ["d"]);
    assert_eq!(texts(&decided(&document, "reject_revisions")), ["Zz", "Cd"]);
}
