//! Tracked paragraph marks inside a text box (#1139).

use jade_docx_editor::commands::CommandExecutor;
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

mod common;

fn apply(document: &mut WordDocument, executor: &mut CommandExecutor, commands: Value) {
    try_apply(document, executor, commands).unwrap();
}

fn try_apply(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    commands: Value,
) -> Result<(), String> {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(document, executor, None, &request)
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
}

/// A body paragraph "Host" holding a text box with `paragraphs`, written
/// as Word writes it: a DrawingML box with a VML fallback.
fn text_box_document(paragraphs: &[&str], host_mark: &str) -> WordDocument {
    let content: String = paragraphs
        .iter()
        .map(|text| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"))
        .collect();
    let host_properties = if host_mark.is_empty() {
        String::new()
    } else {
        format!("<w:pPr><w:rPr>{host_mark}</w:rPr></w:pPr>")
    };
    let body = format!(
        r#"<w:p>{host_properties}<w:r><w:t>Host</w:t></w:r><w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:inline><wp:extent cx="914400" cy="457200"/><wp:docPr id="1" name="Box 1"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{content}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></mc:Choice><mc:Fallback><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape id="Box1" style="width:72pt;height:36pt"><v:textbox><w:txbxContent>{content}</w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p><w:p><w:r><w:t>After</w:t></w:r></w:p>"#
    );
    common::load(&common::package(&body, &[]))
}

fn reload(document: &WordDocument) -> WordDocument {
    common::load(&document.export_docx().unwrap())
}

fn xml(document: &WordDocument) -> String {
    common::document_xml(document)
}

/// The `w:txbxContent` copies of `xml`, DrawingML first.
fn copies(xml: &str) -> Vec<&str> {
    xml.split("<w:txbxContent>")
        .skip(1)
        .map(|rest| &rest[..rest.find("</w:txbxContent>").unwrap()])
        .collect()
}

/// The text of each text box paragraph, as the editor holds it.
fn box_texts(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .filter(|&index| document.is_text_box_paragraph_surface(index))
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

fn first_box_paragraph(document: &WordDocument) -> usize {
    (0..document.paragraph_count())
        .find(|&index| document.is_text_box_paragraph_surface(index))
        .unwrap()
}

/// `xml` without its `w:id` attributes: the two copies of a box hold the
/// same changes under ids of their own.
fn without_ids(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(at) = rest.find(r#" w:id=""#) {
        out.push_str(&rest[..at]);
        rest = &rest[at + 7..];
        rest = &rest[rest.find('"').unwrap() + 1..];
    }
    out.push_str(rest);
    out
}

/// The text box as saved, after checking that its DrawingML copy and its
/// VML fallback hold the same paragraphs and changes.
fn text_box_xml(document: &WordDocument) -> String {
    let xml = xml(document);
    let copies = copies(&xml);
    assert_eq!(copies.len(), 2, "{xml}");
    assert_eq!(without_ids(copies[0]), without_ids(copies[1]), "{xml}");
    copies[0].to_owned()
}

/// How many paragraph marks of `xml` are tracked deletions, and how many
/// tracked insertions.
fn tracked_marks(xml: &str) -> (usize, usize) {
    let marks: Vec<&str> = xml
        .split("<w:pPr>")
        .skip(1)
        .map(|rest| &rest[..rest.find("</w:pPr>").unwrap()])
        .collect();
    (
        marks.iter().filter(|mark| mark.contains("<w:del ")).count(),
        marks.iter().filter(|mark| mark.contains("<w:ins ")).count(),
    )
}

fn tracks_changes(xml: &str) -> bool {
    ["<w:del ", "<w:ins ", "<w:delText"]
        .iter()
        .any(|tag| xml.contains(tag))
}

/// Every tracked change saved has an id of its own.
fn assert_revision_ids_distinct(document: &WordDocument) {
    let xml = xml(document);
    let mut ids = Vec::new();
    for tag in ["<w:ins ", "<w:del "] {
        let mut rest = xml.as_str();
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

fn start_tracking(document: &mut WordDocument, executor: &mut CommandExecutor, author: &str) {
    apply(
        document,
        executor,
        json!([{ "type": "start_change_tracking", "author": author }]),
    );
}

fn undo(document: &mut WordDocument, executor: &mut CommandExecutor) {
    let mut selection = None;
    let mut context = jade_docx_editor::commands::CommandContext::new(document, &mut selection);
    assert!(executor.undo(&mut context).unwrap());
}

fn redo(document: &mut WordDocument, executor: &mut CommandExecutor) {
    let mut selection = None;
    let mut context = jade_docx_editor::commands::CommandContext::new(document, &mut selection);
    assert!(executor.redo(&mut context).unwrap());
}

/// `decision` (`accept_revisions` or `reject_revisions`, with `extra`
/// fields) taken on `document` by a fresh session.
fn decided(document: &WordDocument, decision: &str, extra: Value) -> WordDocument {
    let mut decided = reload(document);
    let mut command = json!({ "type": decision });
    command
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    apply(&mut decided, &mut CommandExecutor::new(), json!([command]));
    decided
}

const WORDS: [&str; 3] = ["one", "two", "three"];

/// #1139: a range from the second letter of a text box's first paragraph
/// to the third letter of its last, replaced by `typed` with changes
/// tracked. Word marks the text and the marks between the paragraphs
/// deleted; accepting joins the paragraphs and rejecting restores them,
/// in both copies of the box.
fn replacing_across_text_box_paragraphs(count: usize, typed: &str) {
    let mut executor = CommandExecutor::new();
    let mut document = text_box_document(&WORDS[..count], "");
    start_tracking(&mut document, &mut executor, "A");
    let original = text_box_xml(&document);
    let original_texts = box_texts(&document);
    let joined = vec![format!("o{typed}{}", &WORDS[count - 1][2..])];
    let first = first_box_paragraph(&document);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": first, "start_offset": 1,
                 "end_paragraph": first + count - 1, "end_offset": 2, "text": typed }]),
    );

    for document in [&document, &reload(&document)] {
        let xml = text_box_xml(document);
        assert_eq!(box_texts(document).len(), count, "{xml}");
        assert_eq!(tracked_marks(&xml), (count - 1, 0), "{xml}");
        assert!(xml.contains("<w:delText>ne</w:delText>"), "{xml}");
        if !typed.is_empty() {
            assert!(xml.contains(&format!("<w:t>{typed}</w:t>")), "{xml}");
        }
        assert_revision_ids_distinct(document);
    }

    for decided_document in [
        decided(&document, "accept_revisions", json!({})),
        reload(&decided(&document, "accept_revisions", json!({}))),
    ] {
        let xml = text_box_xml(&decided_document);
        assert!(!tracks_changes(&xml), "{xml}");
        assert_eq!(box_texts(&decided_document), joined, "{xml}");
    }
    for decided_document in [
        decided(&document, "reject_revisions", json!({})),
        reload(&decided(&document, "reject_revisions", json!({}))),
    ] {
        let xml = text_box_xml(&decided_document);
        assert!(!tracks_changes(&xml), "{xml}");
        assert_eq!(box_texts(&decided_document), original_texts, "{xml}");
    }

    let replaced = text_box_xml(&document);
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), original);
    assert_eq!(box_texts(&document), original_texts);
    redo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), replaced);

    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "accept_revisions" }]),
    );
    let xml = text_box_xml(&document);
    assert!(!tracks_changes(&xml), "{xml}");
    assert_eq!(box_texts(&document), joined);
    assert_eq!(box_texts(&reload(&document)), joined);
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), replaced);
    redo(&mut document, &mut executor);
    assert_eq!(box_texts(&document), joined);
    undo(&mut document, &mut executor);

    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "reject_revisions" }]),
    );
    let xml = text_box_xml(&document);
    assert!(!tracks_changes(&xml), "{xml}");
    assert_eq!(box_texts(&document), original_texts);
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), replaced);
}

#[test]
fn deleting_across_two_text_box_paragraphs_is_decided() {
    replacing_across_text_box_paragraphs(2, "");
}

#[test]
fn replacing_across_two_text_box_paragraphs_is_decided() {
    replacing_across_text_box_paragraphs(2, "X");
}

#[test]
fn deleting_across_three_text_box_paragraphs_is_decided() {
    replacing_across_text_box_paragraphs(3, "");
}

#[test]
fn replacing_across_three_text_box_paragraphs_is_decided() {
    replacing_across_text_box_paragraphs(3, "X");
}

/// The text of each body paragraph.
fn body_texts(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .filter(|&index| document.is_body_paragraph_surface(index))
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

/// The host paragraph's own mark is deleted too: deciding everything
/// decides both, and deciding one by its id leaves the other.
#[test]
fn a_text_box_and_its_host_paragraph_marks_are_decided_apart() {
    let mut executor = CommandExecutor::new();
    let mut document = text_box_document(
        &WORDS[..2],
        r#"<w:del w:id="90" w:author="B" w:date="2026-01-01T00:00:00Z"/>"#,
    );
    start_tracking(&mut document, &mut executor, "A");
    let first = first_box_paragraph(&document);
    let original_body = body_texts(&document);
    assert_eq!(original_body, ["Host", "After"]);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": first, "start_offset": 1,
                 "end_paragraph": first + 1, "end_offset": 2, "text": "X" }]),
    );
    let host_mark = |document: &WordDocument| {
        let xml = xml(document);
        let host = &xml[..xml.find("<w:r>").unwrap()];
        tracked_marks(host)
    };
    for document in [&document, &reload(&document)] {
        assert_eq!(host_mark(document), (1, 0));
        assert_eq!(tracked_marks(&text_box_xml(document)), (1, 0));
    }

    let accepted = decided(&document, "accept_revisions", json!({}));
    for accepted in [&accepted, &reload(&accepted)] {
        assert_eq!(body_texts(accepted), ["HostAfter"]);
        assert_eq!(box_texts(accepted), ["oXo"]);
        assert!(!tracks_changes(&xml(accepted)), "{}", xml(accepted));
        text_box_xml(accepted);
    }
    let rejected = decided(&document, "reject_revisions", json!({}));
    for rejected in [&rejected, &reload(&rejected)] {
        assert_eq!(body_texts(rejected), original_body);
        assert_eq!(box_texts(rejected), ["one", "two"]);
        assert!(!tracks_changes(&xml(rejected)), "{}", xml(rejected));
        text_box_xml(rejected);
    }

    let host_only = decided(
        &document,
        "accept_revisions",
        json!({ "revision_id": "90" }),
    );
    for host_only in [&host_only, &reload(&host_only)] {
        assert_eq!(body_texts(host_only), ["HostAfter"]);
        assert_eq!(box_texts(host_only).len(), 2);
        assert_eq!(tracked_marks(&text_box_xml(host_only)), (1, 0));
    }

    let box_mark = {
        let reloaded = reload(&document);
        let xml = xml(&reloaded);
        let marks = &xml[xml.find("<w:txbxContent>").unwrap()..];
        let mark = &marks[marks.find("<w:pPr><w:rPr><w:del ").unwrap()..];
        let id = &mark[mark.find(r#"w:id=""#).unwrap() + 6..];
        id[..id.find('"').unwrap()].to_owned()
    };
    let box_only = decided(
        &document,
        "accept_revisions",
        json!({ "revision_id": box_mark }),
    );
    for box_only in [&box_only, &reload(&box_only)] {
        assert_eq!(body_texts(box_only), original_body);
        assert_eq!(host_mark(box_only), (1, 0));
        assert_eq!(box_texts(box_only).len(), 1, "{}", xml(box_only));
        assert_eq!(tracked_marks(&text_box_xml(box_only)), (0, 0));
    }
}

/// Enter in a text box with changes tracked records an inserted mark;
/// Backspace by another author at the start of a box paragraph records a
/// deleted one. Both copies of the box hold them, and deciding them
/// splits or joins both.
#[test]
fn tracked_enter_and_backspace_in_a_text_box() {
    let mut executor = CommandExecutor::new();
    let mut document = text_box_document(&WORDS[..2], "");
    start_tracking(&mut document, &mut executor, "A");
    let original = text_box_xml(&document);
    let first = first_box_paragraph(&document);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_paragraph_break", "paragraph": first, "offset": 1 }]),
    );
    for document in [&document, &reload(&document)] {
        let xml = text_box_xml(document);
        assert_eq!(box_texts(document), ["o", "ne", "two"], "{xml}");
        assert_eq!(tracked_marks(&xml), (0, 1), "{xml}");
        assert_revision_ids_distinct(document);
    }
    let split = text_box_xml(&document);
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), original);
    redo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), split);

    let rejected = decided(&document, "reject_revisions", json!({}));
    assert_eq!(box_texts(&rejected), ["one", "two"]);
    assert!(!tracks_changes(&text_box_xml(&rejected)));
    let accepted = decided(&document, "accept_revisions", json!({}));
    assert_eq!(box_texts(&accepted), ["o", "ne", "two"]);
    assert!(!tracks_changes(&text_box_xml(&accepted)));
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "reject_revisions" }]),
    );
    assert_eq!(box_texts(&document), ["one", "two"]);
    assert!(!tracks_changes(&text_box_xml(&document)));
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), split);

    // Another author deletes the mark between "ne" and "two".
    let mut document = reload(&document);
    let mut executor = CommandExecutor::new();
    start_tracking(&mut document, &mut executor, "B");
    let before = text_box_xml(&document);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "delete_text", "paragraph": first + 2, "offset": 0,
                 "direction": "backward", "count": 1 }]),
    );
    for document in [&document, &reload(&document)] {
        let xml = text_box_xml(document);
        assert_eq!(box_texts(document).len(), 3, "{xml}");
        assert_eq!(tracked_marks(&xml), (1, 1), "{xml}");
        assert_revision_ids_distinct(document);
    }
    let marked = text_box_xml(&document);
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), before);
    redo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), marked);

    let accepted = decided(&document, "accept_revisions", json!({}));
    for accepted in [&accepted, &reload(&accepted)] {
        assert_eq!(box_texts(accepted), ["o", "netwo"]);
        assert!(!tracks_changes(&text_box_xml(accepted)));
    }
    let rejected = decided(&document, "reject_revisions", json!({}));
    for rejected in [&rejected, &reload(&rejected)] {
        assert_eq!(box_texts(rejected), ["one", "two"]);
        assert!(!tracks_changes(&text_box_xml(rejected)));
    }
}
