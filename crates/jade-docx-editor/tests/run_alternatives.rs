use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use serde_json::{json, Value};

mod common;

const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const FALLBACK: &str = "<w:r><w:t>Fallback text</w:t></w:r>";

fn main_alternate() -> String {
    format!(
        r#"<mc:AlternateContent><mc:Choice Requires="w14"><w:r><w:t>Choice text</w:t></w:r></mc:Choice><mc:Fallback>{FALLBACK}</mc:Fallback></mc:AlternateContent>"#
    )
}

fn paragraph(middle: &str) -> String {
    format!("<w:p><w:r><w:t>AB</w:t></w:r>{middle}<w:r><w:t>CD</w:t></w:r></w:p>")
}

fn paragraphs(document: &WordDocument) -> Vec<String> {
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

fn apply(session: &mut common::Session, command: Value) {
    let request = serde_json::from_value(json!({ "commands": [command] })).unwrap();
    apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        None,
        &request,
    )
    .unwrap();
}

fn branch_text(xml: &str, branch: &str) -> Vec<String> {
    let document = roxmltree::Document::parse(xml).unwrap();
    document
        .descendants()
        .filter(|node| node.has_tag_name((MC, branch)))
        .map(|node| {
            node.descendants()
                .filter(|child| child.has_tag_name((W, "t")))
                .filter_map(|text| text.text())
                .collect()
        })
        .collect()
}

fn check_edit(command: Value, expected: &[&str], choices: &[&str]) -> String {
    let mut session = common::Session::open(&paragraph(&main_alternate()), &[]);
    assert_eq!(paragraphs(&session.document), ["ABChoice textCD"]);
    let before = session.document.export_docx().unwrap();
    apply(&mut session, command.clone());
    let after = session.document.export_docx().unwrap();
    let xml = session.xml();
    assert_eq!(paragraphs(&session.document), expected, "{command}");
    assert_eq!(
        paragraphs(&session.reopened()),
        expected,
        "{command}: {xml}"
    );
    assert_eq!(branch_text(&xml, "Choice"), choices, "{command}: {xml}");
    assert_eq!(xml.matches(FALLBACK).count(), 1, "{command}: {xml}");
    session.undo();
    assert_eq!(
        session.document.export_docx().unwrap(),
        before,
        "{command}: undo"
    );
    session.redo();
    assert_eq!(
        session.document.export_docx().unwrap(),
        after,
        "{command}: redo"
    );
    xml
}

#[test]
fn requires_uses_in_scope_namespaces_and_first_supported_choice() {
    let alternate = format!(
        r#"<m:AlternateContent xmlns:m="{MC}" xmlns:understood="{W14}" xmlns:unknown="urn:unsupported">
            <m:Choice Requires="understood unknown"><w:r><w:t>Unsupported</w:t></w:r></m:Choice>
            <m:Choice Requires="understood" xmlns:understood="urn:unsupported"><w:r><w:t>Shadowed</w:t></w:r></m:Choice>
            <m:Choice Requires="understood"><w:r><w:t>First</w:t></w:r></m:Choice>
            <m:Choice Requires="understood"><w:r><w:t>Second</w:t></w:r></m:Choice>
            <m:Fallback>{FALLBACK}</m:Fallback>
        </m:AlternateContent>"#
    );
    let mut session = common::Session::open(&paragraph(&alternate), &[]);
    assert_eq!(paragraphs(&session.document), ["ABFirstCD"]);
    apply(
        &mut session,
        json!({ "type": "insert_text", "paragraph": 0, "offset": 5, "text": "x" }),
    );
    let xml = session.xml();
    assert_eq!(
        branch_text(&xml, "Choice"),
        ["Unsupported", "Shadowed", "Firxst", "Second"]
    );
    assert_eq!(branch_text(&xml, "Fallback"), ["Fallback text"]);
    assert_eq!(paragraphs(&session.reopened()), ["ABFirxstCD"]);
}

#[test]
fn unsupported_choices_use_fallback_and_a_supported_empty_choice_stays_empty() {
    for (choices, shown) in [
        (
            r#"<mc:Choice Requires="unknown"><w:r><w:t>Unsupported</w:t></w:r></mc:Choice>"#,
            "Fallback text",
        ),
        (r#"<mc:Choice Requires="w14"/>"#, ""),
    ] {
        let body = paragraph(&format!(
            r#"<mc:AlternateContent xmlns:unknown="urn:unsupported">{choices}<mc:Fallback>{FALLBACK}</mc:Fallback></mc:AlternateContent>"#
        ));
        let mut session = common::Session::open(&body, &[]);
        assert_eq!(paragraphs(&session.document), [format!("AB{shown}CD")]);
        apply(
            &mut session,
            json!({ "type": "insert_text", "paragraph": 0, "offset": 1, "text": "x" }),
        );
        assert_eq!(paragraphs(&session.reopened()), [format!("AxB{shown}CD")]);
        assert_eq!(branch_text(&session.xml(), "Fallback"), ["Fallback text"]);
    }
}

#[test]
fn typing_and_deleting_around_and_inside_a_choice_keep_its_fallback() {
    check_edit(
        json!({ "type": "insert_text", "paragraph": 0, "offset": 1, "text": "x" }),
        &["AxBChoice textCD"],
        &["Choice text"],
    );
    check_edit(
        json!({ "type": "insert_text", "paragraph": 0, "offset": 5, "text": "x" }),
        &["ABChoxice textCD"],
        &["Choxice text"],
    );
    check_edit(
        json!({ "type": "delete_text", "paragraph": 0, "offset": 5, "direction": "backward" }),
        &["ABChice textCD"],
        &["Chice text"],
    );
    check_edit(
        json!({ "type": "replace_range", "start_paragraph": 0, "start_offset": 2,
            "end_paragraph": 0, "end_offset": 13, "text": "" }),
        &["ABCD"],
        &[""],
    );
    check_edit(
        json!({ "type": "replace_range", "start_paragraph": 0, "start_offset": 2,
            "end_paragraph": 0, "end_offset": 13, "text": "新しい" }),
        &["AB新しいCD"],
        &["新しい"],
    );
}

#[test]
fn formatting_splits_the_selected_choice_and_not_the_other_alternative() {
    let xml = check_edit(
        json!({ "type": "apply_bold", "start_paragraph": 0, "start_offset": 3,
            "end_paragraph": 0, "end_offset": 6 }),
        &["ABChoice textCD"],
        &["Choice text"],
    );
    assert!(xml.contains("<w:b/>"), "{xml}");
}

#[test]
fn paragraph_breaks_move_or_split_the_selected_choice_without_duplicating_the_fallback() {
    for (offset, paragraphs, choices) in [
        (1, ["A", "BChoice textCD"], vec!["Choice text"]),
        (5, ["ABCho", "ice textCD"], vec!["Cho", "ice text"]),
        (14, ["ABChoice textC", "D"], vec!["Choice text"]),
    ] {
        check_edit(
            json!({ "type": "insert_paragraph_break", "paragraph": 0, "offset": offset }),
            &paragraphs,
            &choices,
        );
    }
}

#[test]
fn editing_the_fallback_retains_the_unrecognized_choice() {
    let choice =
        r#"<mc:Choice Requires="later"><w:r><w:t>Other consumer's text</w:t></w:r></mc:Choice>"#;
    let body = paragraph(&format!(
        r#"<mc:AlternateContent xmlns:later="urn:later">{choice}<mc:Fallback>{FALLBACK}</mc:Fallback></mc:AlternateContent>"#
    ));
    let mut session = common::Session::open(&body, &[]);
    assert_eq!(paragraphs(&session.document), ["ABFallback textCD"]);
    let before = session.document.export_docx().unwrap();
    apply(
        &mut session,
        json!({ "type": "insert_text", "paragraph": 0, "offset": 6, "text": "x" }),
    );
    assert_eq!(paragraphs(&session.reopened()), ["ABFallxback textCD"]);
    assert!(session.xml().contains(choice));
    assert_eq!(branch_text(&session.xml(), "Fallback"), ["Fallxback text"]);
    session.undo();
    assert_eq!(session.document.export_docx().unwrap(), before);
}

#[test]
fn a_nested_choice_resolves_names_from_the_enclosing_branch() {
    let body = paragraph(&format!(
        r#"<mc:AlternateContent><mc:Choice Requires="w14" xmlns:inner="{W14}"><w:r><w:t>Outer</w:t></w:r><mc:AlternateContent><mc:Choice Requires="inner"><w:r><w:t>Inner</w:t></w:r></mc:Choice><mc:Fallback><w:r><w:t>Inner fallback</w:t></w:r></mc:Fallback></mc:AlternateContent></mc:Choice><mc:Fallback>{FALLBACK}</mc:Fallback></mc:AlternateContent>"#
    ));
    let mut session = common::Session::open(&body, &[]);
    assert_eq!(paragraphs(&session.document), ["ABOuterInnerCD"]);
    let before = session.document.export_docx().unwrap();
    apply(
        &mut session,
        json!({ "type": "replace_range", "start_paragraph": 0, "start_offset": 7,
            "end_paragraph": 0, "end_offset": 12, "text": "New" }),
    );
    let xml = session.xml();
    assert_eq!(paragraphs(&session.reopened()), ["ABOuterNewCD"], "{xml}");
    assert_eq!(
        branch_text(&xml, "Choice"),
        ["OuterNewInner fallback", "New"]
    );
    assert_eq!(
        branch_text(&xml, "Fallback"),
        ["Inner fallback", "Fallback text"]
    );
    session.undo();
    assert_eq!(session.document.export_docx().unwrap(), before);
}

#[test]
fn a_text_alternate_inside_a_run_keeps_its_style_scope_and_fallback() {
    let body = format!(
        r#"<w:p><w:r xmlns:local="{W14}"><w:rPr><w:i/></w:rPr><w:t>AB</w:t><mc:AlternateContent><mc:Choice Requires="local"><w:t>Choice text</w:t></mc:Choice><mc:Fallback><w:t>Fallback text</w:t></mc:Fallback></mc:AlternateContent><w:t>CD</w:t></w:r></w:p>"#
    );
    let mut session = common::Session::open(&body, &[]);
    assert_eq!(paragraphs(&session.document), ["ABChoice textCD"]);
    let before = session.document.export_docx().unwrap();
    apply(
        &mut session,
        json!({ "type": "insert_text", "paragraph": 0, "offset": 5, "text": "x" }),
    );
    let after = session.document.export_docx().unwrap();
    assert_eq!(paragraphs(&session.reopened()), ["ABChoxice textCD"]);
    let xml = session.xml();
    assert_eq!(branch_text(&xml, "Choice"), ["Choxice text"]);
    assert_eq!(branch_text(&xml, "Fallback"), ["Fallback text"]);
    assert_eq!(xml.matches("<w:i/>").count(), 4, "{xml}");
    session.undo();
    assert_eq!(session.document.export_docx().unwrap(), before);
    session.redo();
    assert_eq!(session.document.export_docx().unwrap(), after);
}
