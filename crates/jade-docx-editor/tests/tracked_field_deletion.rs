//! #1355: with changes tracked, deleting a range that covers a whole field
//! marks all of it deleted, as Word does: the field characters' runs, the
//! instruction (saved as `w:delInstrText`) and the result. Accepting leaves
//! no field; rejecting gives the field back as it was. This holds for a
//! simple field (`w:fldSimple`) and for a field inside a hyperlink or a
//! content control, and a deletion inside the result leaves the field.

use jade_docx_editor::commands::delete_text::{DeleteDirection, DeleteTextCommand};
use jade_docx_editor::word_document::{RevisionSession, WordDocument};
use jade_docx_layout::selection::{SelectionRange, TextPosition};

mod common;

const COMPLEX: &str = concat!(
    r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
    r#"<w:r><w:instrText xml:space="preserve"> REF Target </w:instrText></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
    r#"<w:r><w:t>0123</w:t></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
);

const SIMPLE: &str =
    r#"<w:fldSimple w:instr=" REF Target "><w:r><w:t>0123</w:t></w:r></w:fldSimple>"#;

/// The paragraph "Xa", `field`, "bY", with `field` wrapped by `wrap`.
fn body(field: &str, wrap: Wrap) -> String {
    let field = match wrap {
        Wrap::None => field.to_string(),
        Wrap::Hyperlink => format!(r#"<w:hyperlink w:anchor="Target">{field}</w:hyperlink>"#),
        Wrap::Sdt => format!(
            r#"<w:sdt><w:sdtPr><w:id w:val="7"/></w:sdtPr><w:sdtContent>{field}</w:sdtContent></w:sdt>"#
        ),
    };
    format!(
        r#"<w:p><w:r><w:t>Xa</w:t></w:r>{field}<w:r><w:t>bY</w:t></w:r></w:p><w:p><w:bookmarkStart w:id="0" w:name="Target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#
    )
}

#[derive(Clone, Copy, Debug)]
enum Wrap {
    None,
    Hyperlink,
    Sdt,
}

fn tracking(bytes: &[u8]) -> WordDocument {
    let mut document = common::load(bytes);
    document.set_revision_session(Some(RevisionSession {
        author: Some("Me".into()),
        date: Some("2026-12-05T00:00:00Z".into()),
        date_utc: None,
    }));
    document
}

fn export(document: &WordDocument) -> Vec<u8> {
    document.export_docx().expect("export")
}

fn decided(bytes: &[u8], accept: bool) -> String {
    let mut document = common::load(bytes);
    if accept {
        document.accept_revisions(None, None, None, None).unwrap();
    } else {
        document.reject_revisions(None, None, None, None).unwrap();
    }
    common::document_xml(&document)
}

/// Checks that rejecting gave the field back: the same text, the same
/// instruction in the same container, and no revision left. A simple field
/// comes back as the complex field Word saves it as; runs may split.
fn check_restored(rejected: &str, original: &str, field: &str, wrap: Wrap, context: &str) {
    let joined = |xml: &str| xml.replace("</w:t></w:r><w:r><w:t>", "");
    if field == COMPLEX && matches!(wrap, Wrap::None) {
        assert_eq!(joined(rejected), joined(original), "{context}: reject");
        return;
    }
    let wrapped = format!(
        r#"<root xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{rejected}</w:p></root>"#
    );
    let parsed = roxmltree::Document::parse(&wrapped).unwrap();
    let text: String = parsed
        .descendants()
        .filter(|node| node.has_tag_name("t"))
        .filter_map(|node| node.text())
        .collect();
    assert_eq!(text, "Xa0123bY", "{context}: reject: {rejected}");
    for gone in ["del", "ins", "delText", "delInstrText"] {
        assert!(
            !parsed.descendants().any(|node| node.has_tag_name(gone)),
            "{context}: reject leaves {gone}: {rejected}"
        );
    }
    let instructions: Vec<_> = parsed
        .descendants()
        .filter(|node| node.has_tag_name("instrText"))
        .collect();
    assert_eq!(instructions.len(), 1, "{context}: reject: {rejected}");
    assert_eq!(instructions[0].text(), Some(" REF Target "), "{context}");
    let kinds: Vec<_> = parsed
        .descendants()
        .filter(|node| node.has_tag_name("fldChar"))
        .map(|node| {
            node.attribute((
                "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
                "fldCharType",
            ))
            .unwrap()
        })
        .collect();
    assert_eq!(
        kinds,
        ["begin", "separate", "end"],
        "{context}: reject: {rejected}"
    );
    let container = match wrap {
        Wrap::None => "p",
        Wrap::Hyperlink => "hyperlink",
        Wrap::Sdt => "sdtContent",
    };
    for node in parsed
        .descendants()
        .filter(|node| node.has_tag_name("fldChar") || node.has_tag_name("instrText"))
    {
        let parent = node.parent().and_then(|run| run.parent()).unwrap();
        assert!(
            parent.has_tag_name(container),
            "{context}: reject: {rejected}"
        );
    }
}

fn first_paragraph(xml: &str) -> String {
    let start = xml.find("<w:p>").or_else(|| xml.find("<w:p ")).unwrap();
    let end = xml[start..].find("</w:p>").unwrap() + start;
    xml[start..end].to_string()
}

/// Deletes "a" + the field + "b" with changes tracked and checks the saved
/// deletion, accept, reject, a save and reopen, and undo and redo.
fn check_whole_field(field: &str, wrap: Wrap) {
    let context = format!("{wrap:?} {field}");
    let source = common::package(&body(field, wrap), &[]);
    let original = first_paragraph(&common::document_xml(&common::load(&source)));
    let mut session = common::Session::new(tracking(&source));
    let before = export(&session.document);
    // "Xa" + "0123" + "bY": the range covers "a0123b".
    let range = SelectionRange::new(TextPosition::new(0, 1), TextPosition::new(0, 7));
    session.run(Box::new(DeleteTextCommand::new(
        range,
        DeleteDirection::Backward,
    )));
    let after = export(&session.document);

    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    assert!(saved.contains("<w:delInstrText"), "{context}: {saved}");
    assert!(!saved.contains("<w:instrText"), "{context}: {saved}");
    let wrapped = format!(
        r#"<root xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{saved}</w:p></root>"#
    );
    let parsed = roxmltree::Document::parse(&wrapped).unwrap();
    for node in parsed.descendants().filter(|node| {
        node.has_tag_name("fldChar")
            || node.has_tag_name("delInstrText")
            || node.has_tag_name("delText")
    }) {
        assert!(
            node.ancestors().any(|parent| parent.has_tag_name("del")),
            "{context}: {:?} outside w:del in {saved}",
            node.tag_name().name()
        );
    }

    for (label, bytes) in [
        ("saved", after.clone()),
        ("reopened", export(&common::load(&after))),
    ] {
        let accepted = first_paragraph(&decided(&bytes, true));
        assert!(
            !accepted.contains("fldChar")
                && !accepted.contains("instrText")
                && !accepted.contains("InstrText")
                && !accepted.contains("fldSimple")
                && !accepted.contains("REF Target")
                && !accepted.contains("0123"),
            "{context} {label}: accept leaves the field: {accepted}"
        );
        assert!(
            accepted.contains("X") && accepted.contains("Y"),
            "{context} {label}: {accepted}"
        );
        let rejected = first_paragraph(&decided(&bytes, false));
        check_restored(
            &rejected,
            &original,
            field,
            wrap,
            &format!("{context} {label}"),
        );
    }

    session.undo();
    assert!(export(&session.document) == before, "{context}: undo");
    session.redo();
    assert!(export(&session.document) == after, "{context}: redo");
}

#[test]
fn a_whole_complex_field_is_deleted_with_its_code() {
    check_whole_field(COMPLEX, Wrap::None);
}

#[test]
fn a_whole_simple_field_is_deleted_with_its_code() {
    check_whole_field(SIMPLE, Wrap::None);
}

#[test]
fn a_whole_complex_field_in_a_hyperlink_is_deleted_with_its_code() {
    check_whole_field(COMPLEX, Wrap::Hyperlink);
}

#[test]
fn a_whole_simple_field_in_a_hyperlink_is_deleted_with_its_code() {
    check_whole_field(SIMPLE, Wrap::Hyperlink);
}

#[test]
fn a_whole_complex_field_in_a_content_control_is_deleted_with_its_code() {
    check_whole_field(COMPLEX, Wrap::Sdt);
}

#[test]
fn a_whole_simple_field_in_a_content_control_is_deleted_with_its_code() {
    check_whole_field(SIMPLE, Wrap::Sdt);
}

/// Deleting inside the result leaves the field's code alone.
#[test]
fn a_deletion_inside_the_result_keeps_the_field() {
    for field in [COMPLEX, SIMPLE] {
        for wrap in [Wrap::None, Wrap::Hyperlink, Wrap::Sdt] {
            let context = format!("{wrap:?} {field}");
            let source = common::package(&body(field, wrap), &[]);
            let mut session = common::Session::new(tracking(&source));
            let range = SelectionRange::new(TextPosition::new(0, 3), TextPosition::new(0, 5));
            session.run(Box::new(DeleteTextCommand::new(
                range,
                DeleteDirection::Backward,
            )));
            let after = export(&session.document);
            let saved = first_paragraph(&common::part(&after, "word/document.xml"));
            assert!(!saved.contains("delInstrText"), "{context}: {saved}");
            let accepted = first_paragraph(&decided(&after, true));
            assert!(accepted.contains("REF Target"), "{context}: {accepted}");
            assert!(!accepted.contains("12"), "{context}: {accepted}");
        }
    }
}
