//! #1355: with changes tracked, deleting a range that covers a whole field
//! marks all of it deleted, as Word does: the field characters' runs, the
//! instruction (saved as `w:delInstrText`) and the result, under one review
//! ID. Accepting leaves no field; rejecting gives the field back as it was.
//! This holds for a simple field (`w:fldSimple`), one Word computes (PAGE),
//! one whose result holds proofing marks, bookmarks or a hyperlink, and a
//! field inside a hyperlink or a content control. A deletion inside the
//! result leaves the field, and undo gives a note's field back.

use jade_docx_editor::commands::delete_text::{DeleteDirection, DeleteTextCommand};
use jade_docx_editor::commands::insert_text::InsertTextCommand;
use jade_docx_editor::commands::HistoryRenderFootprint;
use jade_docx_editor::word_document::{RevisionSession, WordDocument};
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use std::io::Write as _;

mod common;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

const COMPLEX: &str = concat!(
    r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
    r#"<w:r><w:instrText xml:space="preserve"> REF Target </w:instrText></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
    r#"<w:r><w:t>0123</w:t></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
);

const SIMPLE: &str =
    r#"<w:fldSimple w:instr=" REF Target "><w:r><w:t>0123</w:t></w:r></w:fldSimple>"#;

/// A field whose result Word computes: the model does not read its text.
const PAGE: &str = r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t>7</w:t></w:r></w:fldSimple>"#;

const SIMPLE_PROOFING: &str = concat!(
    r#"<w:fldSimple w:instr=" REF Target "><w:proofErr w:type="spellStart"/>"#,
    r#"<w:r><w:t>0123</w:t></w:r><w:proofErr w:type="spellEnd"/></w:fldSimple>"#,
);

const SIMPLE_BOOKMARK: &str = concat!(
    r#"<w:fldSimple w:instr=" REF Target "><w:bookmarkStart w:id="5" w:name="Inner"/>"#,
    r#"<w:r><w:t>0123</w:t></w:r><w:bookmarkEnd w:id="5"/></w:fldSimple>"#,
);

const SIMPLE_LINK: &str = concat!(
    r#"<w:fldSimple w:instr=" REF Target "><w:hyperlink w:anchor="Target">"#,
    r#"<w:r><w:t>0123</w:t></w:r></w:hyperlink></w:fldSimple>"#,
);

const COMPLEX_MARKS: &str = concat!(
    r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
    r#"<w:r><w:instrText xml:space="preserve"> REF Target </w:instrText></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
    r#"<w:bookmarkStart w:id="5" w:name="Inner"/><w:proofErr w:type="spellStart"/>"#,
    r#"<w:r><w:t>0123</w:t></w:r>"#,
    r#"<w:proofErr w:type="spellEnd"/><w:bookmarkEnd w:id="5"/>"#,
    r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
);

#[derive(Clone, Copy, Debug)]
enum Wrap {
    None,
    Hyperlink,
    Sdt,
}

fn wrapped(field: &str, wrap: Wrap) -> String {
    match wrap {
        Wrap::None => field.to_string(),
        Wrap::Hyperlink => format!(r#"<w:hyperlink w:anchor="Target">{field}</w:hyperlink>"#),
        Wrap::Sdt => format!(
            r#"<w:sdt><w:sdtPr><w:id w:val="9"/></w:sdtPr><w:sdtContent>{field}</w:sdtContent></w:sdt>"#
        ),
    }
}

/// The paragraph "Xa", `field`, "bY", with `field` wrapped by `wrap`.
fn body(field: &str, wrap: Wrap) -> String {
    let field = wrapped(field, wrap);
    format!(
        r#"<w:p><w:r><w:t>Xa</w:t></w:r>{field}<w:r><w:t>bY</w:t></w:r></w:p><w:p><w:bookmarkStart w:id="0" w:name="Target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#
    )
}

fn tracking(bytes: &[u8]) -> WordDocument {
    let mut document = common::load(bytes);
    start_tracking(&mut document);
    document
}

fn start_tracking(document: &mut WordDocument) {
    document.set_revision_session(Some(RevisionSession {
        author: Some("Me".into()),
        date: Some("2026-12-05T00:00:00Z".into()),
        date_utc: None,
    }));
}

fn export(document: &WordDocument) -> Vec<u8> {
    document.export_docx().expect("export")
}

fn decided(bytes: &[u8], accept: bool, id: Option<&str>) -> String {
    let mut document = common::load(bytes);
    if accept {
        document.accept_revisions(None, None, None, id).unwrap();
    } else {
        document.reject_revisions(None, None, None, id).unwrap();
    }
    common::document_xml(&document)
}

fn first_paragraph(xml: &str) -> String {
    let start = xml.find("<w:p>").or_else(|| xml.find("<w:p ")).unwrap();
    let end = xml[start..].find("</w:p>").unwrap() + start;
    xml[start..end].to_string()
}

fn parse(paragraph: &str) -> roxmltree::Document<'static> {
    let xml = format!(r#"<root xmlns:w="{W}">{paragraph}</w:p></root>"#);
    roxmltree::Document::parse(Box::leak(xml.into_boxed_str())).unwrap()
}

fn shown_text(parsed: &roxmltree::Document<'_>) -> String {
    parsed
        .descendants()
        .filter(|node| node.has_tag_name("t"))
        .filter_map(|node| node.text())
        .collect()
}

fn deletion_id(node: roxmltree::Node<'_, '_>) -> Option<String> {
    node.ancestors()
        .find(|parent| parent.has_tag_name("del"))
        .and_then(|parent| parent.attribute((W, "id")))
        .map(str::to_owned)
}

fn is_field_part(node: &roxmltree::Node<'_, '_>) -> bool {
    node.has_tag_name("fldChar")
        || node.has_tag_name("instrText")
        || node.has_tag_name("delInstrText")
        || node.has_tag_name("fldSimple")
}

/// The model range from after "X" to after "b" in paragraph `index`, as
/// rendered positions.
fn whole_field_range(document: &WordDocument, index: usize) -> SelectionRange {
    let text: String = document
        .paragraph(index)
        .unwrap()
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    let start = text.find("Xa").unwrap() + 1;
    let end = text.find("bY").unwrap() + 1;
    SelectionRange::new(
        document.model_to_rendered_text_position(TextPosition::new(index, start)),
        document.model_to_rendered_text_position(TextPosition::new(index, end)),
    )
}

/// Checks that rejecting gave the field back: the same text, the same
/// instruction in the same container, and no revision left. A simple field
/// comes back as the complex field Word saves it as; runs may split.
fn check_restored(rejected: &str, instruction: &str, shown: &str, wrap: Wrap, context: &str) {
    let parsed = parse(rejected);
    assert_eq!(
        shown_text(&parsed),
        format!("Xa{shown}bY"),
        "{context}: reject: {rejected}"
    );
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
    assert_eq!(instructions[0].text(), Some(instruction), "{context}");
    let kinds: Vec<_> = parsed
        .descendants()
        .filter(|node| node.has_tag_name("fldChar"))
        .map(|node| node.attribute((W, "fldCharType")).unwrap())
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

/// Checks that accepting removed the field and the selected text.
fn check_accepted(accepted: &str, context: &str) {
    let parsed = parse(accepted);
    assert!(
        !parsed.descendants().any(|node| is_field_part(&node)),
        "{context}: accept leaves the field: {accepted}"
    );
    assert_eq!(shown_text(&parsed), "XY", "{context}: accept: {accepted}");
}

/// Deletes "a" + the field + "b" with changes tracked and checks the saved
/// deletion, accept, reject (all, or by the field's review ID), a save and
/// reopen, and undo and redo.
fn check_whole_field(field: &str, wrap: Wrap, instruction: &str, shown: &str) {
    let context = format!("{wrap:?} {field}");
    let source = common::package(&body(field, wrap), &[]);
    let mut session = common::Session::new(tracking(&source));
    let before = export(&session.document);
    let range = whole_field_range(&session.document, 0);
    session.run(Box::new(DeleteTextCommand::new(
        range,
        DeleteDirection::Backward,
    )));
    let after = export(&session.document);

    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    assert!(saved.contains("<w:delInstrText"), "{context}: {saved}");
    assert!(!saved.contains("<w:instrText"), "{context}: {saved}");
    assert!(!saved.contains("<w:fldSimple"), "{context}: {saved}");
    let parsed = parse(&saved);
    for node in parsed.descendants().filter(|node| {
        node.has_tag_name("fldChar")
            || node.has_tag_name("delInstrText")
            || node.has_tag_name("delText")
    }) {
        assert!(
            deletion_id(node).is_some(),
            "{context}: {:?} outside w:del in {saved}",
            node.tag_name().name()
        );
    }

    for (label, bytes) in [
        ("saved", after.clone()),
        ("reopened", export(&common::load(&after))),
    ] {
        let context = format!("{context} {label}");
        check_accepted(&first_paragraph(&decided(&bytes, true, None)), &context);
        let rejected = first_paragraph(&decided(&bytes, false, None));
        check_restored(&rejected, instruction, shown, wrap, &context);

        // Saving gives new IDs, so take them from these bytes.
        let saved = first_paragraph(&common::part(&bytes, "word/document.xml"));
        let parsed = parse(&saved);
        let mut ids: Vec<String> = parsed
            .descendants()
            .filter(|node| node.has_tag_name("fldChar") || node.has_tag_name("delInstrText"))
            .filter_map(deletion_id)
            .collect();
        ids.dedup();
        assert!(!ids.is_empty(), "{context}: {saved}");
        for field_id in ids {
            let accepted = first_paragraph(&decided(&bytes, true, Some(&field_id)));
            let parsed = parse(&accepted);
            assert!(
                !parsed.descendants().any(|node| is_field_part(&node))
                    && !shown_text(&parsed).contains(shown),
                "{context}: accepting {field_id} leaves field parts: {accepted}"
            );
            let rejected = first_paragraph(&decided(&bytes, false, Some(&field_id)));
            let parsed = parse(&rejected);
            assert!(
                parsed
                    .descendants()
                    .filter(|node| is_field_part(node))
                    .all(|node| deletion_id(node).is_none())
                    && !parsed
                        .descendants()
                        .any(|node| node.has_tag_name("delInstrText"))
                    && shown_text(&parsed).contains(shown),
                "{context}: rejecting {field_id} leaves field parts deleted: {rejected}"
            );
        }
    }

    session.undo();
    assert!(export(&session.document) == before, "{context}: undo");
    session.redo();
    assert!(export(&session.document) == after, "{context}: redo");
}

#[test]
fn a_whole_complex_field_is_deleted_with_its_code() {
    check_whole_field(COMPLEX, Wrap::None, " REF Target ", "0123");
}

#[test]
fn a_whole_simple_field_is_deleted_with_its_code() {
    check_whole_field(SIMPLE, Wrap::None, " REF Target ", "0123");
}

#[test]
fn a_whole_complex_field_in_a_hyperlink_is_deleted_with_its_code() {
    check_whole_field(COMPLEX, Wrap::Hyperlink, " REF Target ", "0123");
}

#[test]
fn a_whole_simple_field_in_a_hyperlink_is_deleted_with_its_code() {
    check_whole_field(SIMPLE, Wrap::Hyperlink, " REF Target ", "0123");
}

#[test]
fn a_whole_complex_field_in_a_content_control_is_deleted_with_its_code() {
    check_whole_field(COMPLEX, Wrap::Sdt, " REF Target ", "0123");
}

#[test]
fn a_whole_simple_field_in_a_content_control_is_deleted_with_its_code() {
    check_whole_field(SIMPLE, Wrap::Sdt, " REF Target ", "0123");
}

#[test]
fn a_whole_computed_simple_field_is_deleted_with_its_code() {
    check_whole_field(PAGE, Wrap::None, " PAGE ", "7");
}

/// A complex field Word computes keeps its result run in the deletion: it
/// is not authored again as a simple field outside it.
#[test]
fn a_whole_computed_complex_field_is_deleted_with_its_code() {
    let page = COMPLEX
        .replace(" REF Target ", " PAGE ")
        .replace("0123", "7");
    check_whole_field(&page, Wrap::None, " PAGE ", "7");
    check_whole_field(&page, Wrap::Hyperlink, " PAGE ", "7");
}

#[test]
fn a_whole_field_with_proofing_marks_and_bookmarks_is_deleted_with_its_code() {
    check_whole_field(SIMPLE_PROOFING, Wrap::None, " REF Target ", "0123");
    check_whole_field(SIMPLE_BOOKMARK, Wrap::None, " REF Target ", "0123");
    check_whole_field(COMPLEX_MARKS, Wrap::None, " REF Target ", "0123");
}

#[test]
fn a_whole_simple_field_with_a_linked_result_is_deleted_with_its_code() {
    check_whole_field(SIMPLE_LINK, Wrap::None, " REF Target ", "0123");

    let after = delete_whole_field(SIMPLE_LINK);
    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    let rejected = first_paragraph(&decided(&after, false, None));
    for (xml, tag) in [(&saved, "delText"), (&rejected, "t")] {
        let parsed = parse(xml);
        let result = parsed
            .descendants()
            .find(|node| node.has_tag_name(tag) && node.text() == Some("0123"))
            .expect("field result");
        assert!(
            result.ancestors().any(|node| {
                node.has_tag_name("hyperlink") && node.attribute((W, "anchor")) == Some("Target")
            }),
            "{xml}"
        );
    }
}

#[test]
fn tracked_deletion_keeps_an_interior_bookmark_boundary() {
    let start = r#"<w:bookmarkStart w:id="5" w:name="Span"/>"#;
    let end = r#"<w:bookmarkEnd w:id="5"/>"#;
    for (before, inside, after, marker, field) in [
        ("", start, end, "bookmarkStart", false),
        (start, end, "", "bookmarkEnd", false),
        ("", start, end, "bookmarkStart", true),
    ] {
        let result = format!("<w:r><w:t>01</w:t></w:r>{inside}<w:r><w:t>23</w:t></w:r>");
        let result = if field {
            format!(r#"<w:fldSimple w:instr=" REF Target ">{result}</w:fldSimple>"#)
        } else {
            result
        };
        let body = format!(
            r#"<w:p>{before}<w:r><w:t>Xa</w:t></w:r>{result}<w:r><w:t>bY</w:t></w:r>{after}</w:p><w:p><w:bookmarkStart w:id="0" w:name="Target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#
        );
        let mut session = common::Session::new(tracking(&common::package(&body, &[])));
        let original = export(&session.document);
        let range = SelectionRange::new(TextPosition::new(0, 1), TextPosition::new(0, 7));
        session.run(Box::new(DeleteTextCommand::new(
            range,
            DeleteDirection::Backward,
        )));
        let deleted = export(&session.document);
        let saved = common::part(&deleted, "word/document.xml");
        let rejected = decided(&deleted, false, None);
        for (xml, text_tag) in [(&saved, "delText"), (&rejected, "t")] {
            let first = xml
                .find(&format!("<w:{text_tag}>01</w:{text_tag}>"))
                .expect(xml);
            let boundary = xml.find(&format!("<w:{marker} ")).expect(xml);
            let following = xml
                .find(&format!("<w:{text_tag}>23</w:{text_tag}>"))
                .expect(xml);
            assert!(first < boundary && boundary < following, "{xml}");
        }
        session.undo();
        assert!(
            export(&session.document) == original,
            "{marker} field={field}: undo"
        );
        session.redo();
        assert!(
            export(&session.document) == deleted,
            "{marker} field={field}: redo"
        );
    }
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
            let accepted = first_paragraph(&decided(&after, true, None));
            assert!(accepted.contains("REF Target"), "{context}: {accepted}");
            assert!(!accepted.contains("12"), "{context}: {accepted}");
        }
    }
}

#[test]
fn a_tracked_deletion_entering_a_simple_field_keeps_it_reviewable() {
    for wrap in [Wrap::None, Wrap::Hyperlink, Wrap::Sdt] {
        let source = common::package(&body(SIMPLE, wrap), &[]);
        let mut session = common::Session::new(tracking(&source));
        let before = export(&session.document);
        let range = SelectionRange::new(TextPosition::new(0, 1), TextPosition::new(0, 4));
        session.run(Box::new(DeleteTextCommand::new(
            range,
            DeleteDirection::Backward,
        )));
        let tracked = export(&session.document);
        let saved = first_paragraph(&common::part(&tracked, "word/document.xml"));
        let xml = parse(&saved);
        let deleted: Vec<_> = xml
            .descendants()
            .filter(|node| node.has_tag_name("delText"))
            .collect();
        let deleted_text: String = deleted.iter().filter_map(|node| node.text()).collect();
        assert_eq!(deleted_text, "a01", "{wrap:?}: {saved}");
        assert!(
            deleted.iter().all(|&node| deletion_id(node).is_some()),
            "{wrap:?}: {saved}"
        );
        assert!(!saved.contains("delInstrText"), "{wrap:?}: {saved}");
        for (accept, visible) in [(true, "X23bY"), (false, "Xa0123bY")] {
            let decided = first_paragraph(&decided(&tracked, accept, None));
            let xml = parse(&decided);
            assert_eq!(shown_text(&xml), visible, "{wrap:?}: {decided}");
            let fields = xml.descendants().filter(|node| {
                node.attribute((W, "instr")) == Some(" REF Target ")
                    || (node.has_tag_name("instrText") && node.text() == Some(" REF Target "))
            });
            assert_eq!(fields.count(), 1, "{wrap:?}: {decided}");
            assert!(!decided.contains("<w:del"), "{wrap:?}: {decided}");
        }
        session.undo();
        assert_eq!(export(&session.document), before, "{wrap:?}");
        session.redo();
        assert_eq!(export(&session.document), tracked, "{wrap:?}");
    }
}

#[test]
fn tracking_a_deletion_beside_an_empty_tc_keeps_the_entry() {
    let text = "<w:r><w:t>Heading</w:t></w:r>";
    let field = r#"<w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 "/>"#;
    for (content, start, end) in [
        (format!("{text}{field}"), 6, 7),
        (format!("{field}{text}"), 0, 1),
    ] {
        let source = common::package(&format!("<w:p>{content}</w:p>"), &[]);
        let mut session = common::Session::new(tracking(&source));
        let before = export(&session.document);
        session.run(Box::new(DeleteTextCommand::new(
            SelectionRange::new(TextPosition::new(0, start), TextPosition::new(0, end)),
            DeleteDirection::Backward,
        )));
        let after = export(&session.document);
        let saved = first_paragraph(&common::part(&after, "word/document.xml"));
        assert!(saved.contains("<w:del "), "{saved}");
        let rejected = first_paragraph(&decided(&after, false, None));
        let xml = parse(&rejected);
        assert_eq!(shown_text(&xml), "Heading", "{rejected}");
        assert!(
            xml.descendants().any(|node| {
                node.has_tag_name("fldSimple")
                    && node.attribute((W, "instr")) == Some(r#" TC "Heading" \l 1 "#)
            }),
            "{rejected}"
        );
        session.undo();
        assert_eq!(export(&session.document), before);
    }
}

/// Another author's tracked insertion holds the whole result: deleting it
/// keeps that insertion around the deletion, and accepting every change
/// leaves neither the field nor its text.
#[test]
fn a_whole_field_whose_result_is_another_authors_insertion() {
    let field = concat!(
        r#"<w:fldSimple w:instr=" REF Target "><w:ins w:id="50" w:author="Other" w:date="2026-01-01T00:00:00Z">"#,
        r#"<w:r><w:t>0123</w:t></w:r></w:ins></w:fldSimple>"#,
    );
    let source = common::package(&body(field, Wrap::None), &[]);
    let mut session = common::Session::new(tracking(&source));
    let before = export(&session.document);
    let range = whole_field_range(&session.document, 0);
    session.run(Box::new(DeleteTextCommand::new(
        range,
        DeleteDirection::Backward,
    )));
    let after = export(&session.document);
    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    assert!(saved.contains("w:author=\"Other\""), "{saved}");
    for bytes in [after.clone(), export(&common::load(&after))] {
        check_accepted(&first_paragraph(&decided(&bytes, true, None)), "accept");
        // Rejecting every change rejects the insertion too.
        let rejected = first_paragraph(&decided(&bytes, false, None));
        assert_eq!(shown_text(&parse(&rejected)), "XabY", "{rejected}");
    }
    session.undo();
    assert!(export(&session.document) == before, "undo");
}

/// A package whose footnote 1 is "Xa", `field`, "bY".
fn footnote_package(field: &str) -> Vec<u8> {
    note_package("footnote", field)
}

fn note_package(kind: &str, field: &str) -> Vec<u8> {
    let w = format!(r#"xmlns:w="{W}""#);
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {w}><w:body><w:p><w:r><w:t>Body</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p><w:p><w:bookmarkStart w:id="0" w:name="Target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p><w:sectPr/></w:body></w:document>"#
    );
    let footnotes = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:footnotes {w}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote><w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>Xa</w:t></w:r>{field}<w:r><w:t>bY</w:t></w:r></w:p></w:footnote></w:footnotes>"#
    );
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default();
        let mut file = |name: &str, bytes: &[u8]| {
            zip.start_file(name.replace("footnote", kind), options)
                .unwrap();
            let xml = std::str::from_utf8(bytes)
                .unwrap()
                .replace("footnote", kind);
            zip.write_all(xml.as_bytes()).unwrap();
        };
        file(
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#,
        );
        file(
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        );
        file("word/document.xml", document.as_bytes());
        file("word/footnotes.xml", footnotes.as_bytes());
        file(
            "word/_rels/document.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#,
        );
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

/// The note paragraph without the field's update flag for content checks.
fn note_paragraph(bytes: &[u8], kind: &str) -> String {
    let xml = common::part(bytes, &format!("word/{kind}s.xml"));
    let start = xml.find(&format!(r#"<w:{kind} w:id="1">"#)).unwrap();
    first_paragraph(&xml[start..]).replace(r#" w:dirty="true""#, "")
}

#[test]
fn tracked_deletion_inside_a_note_field_can_be_reviewed() {
    for kind in ["footnote", "endnote"] {
        check_note_field_deletion(kind, SIMPLE, "", 1);
    }
    // A neighboring field with identical code is still a separate field.
    let neighbor = SIMPLE.replace("0123", "4567");
    check_note_field_deletion("footnote", &format!("{SIMPLE}{neighbor}"), "4567", 2);
    // Splitting the simple field's text must not discard the empty runs
    // holding the code of a neighboring complex field.
    let complex = COMPLEX.replace("0123", "7890");
    check_note_field_deletion("footnote", &format!("{SIMPLE}{complex}"), "7890", 2);
}

fn check_note_field_deletion(kind: &str, fields: &str, following: &str, field_count: usize) {
    let mut document = tracking(&note_package(kind, fields));
    let index = (0..document.paragraph_count())
        .find(|&index| document.is_note_paragraph_surface(index))
        .unwrap();
    let text: String = document
        .paragraph(index)
        .unwrap()
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    let start = text.find("0123").unwrap() + 1;
    let position =
        |offset| document.model_to_rendered_text_position(TextPosition::new(index, offset));
    let range = SelectionRange::new(position(start), position(start + 2));
    let before = export(&document);
    let mut session = common::Session::new(document);
    session.run(Box::new(DeleteTextCommand::new(
        range,
        DeleteDirection::Backward,
    )));
    let tracked = export(&session.document);
    let saved = note_paragraph(&tracked, kind);
    let xml = parse(&saved);
    let deleted: Vec<_> = xml
        .descendants()
        .filter(|node| node.has_tag_name("delText"))
        .collect();
    assert_eq!(deleted.len(), 1, "{saved}");
    assert_eq!(deleted[0].text(), Some("12"), "{saved}");
    let id = deletion_id(deleted[0]).unwrap_or_else(|| panic!("untracked deleted text: {saved}"));
    assert_eq!(shown_text(&xml), format!("Xa03{following}bY"), "{saved}");

    for (accept, result) in [(true, "03"), (false, "0123")] {
        document = common::load(&tracked);
        let count = if accept {
            document
                .accept_revisions(None, None, None, Some(&id))
                .unwrap()
        } else {
            document
                .reject_revisions(None, None, None, Some(&id))
                .unwrap()
        };
        assert!(count > 0);
        let decided = note_paragraph(&export(&document), kind);
        let xml = parse(&decided);
        assert_eq!(
            shown_text(&xml),
            format!("Xa{result}{following}bY"),
            "{decided}"
        );
        assert!(
            !xml.descendants()
                .any(|node| node.has_tag_name("del") || node.has_tag_name("delText")),
            "{decided}"
        );
        let instructions: Vec<_> = xml
            .descendants()
            .filter_map(|node| {
                if node.has_tag_name("fldSimple") {
                    node.attribute((W, "instr"))
                } else if node.has_tag_name("instrText") {
                    node.text()
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(instructions, vec![" REF Target "; field_count], "{decided}");
    }

    session.undo();
    assert_eq!(
        note_paragraph(&export(&session.document), kind),
        note_paragraph(&before, kind)
    );
    session.redo();
    assert_eq!(note_paragraph(&export(&session.document), kind), saved);
}

#[test]
fn a_whole_note_field_is_deleted_with_its_code() {
    let mut failures = Vec::new();
    for kind in ["footnote", "endnote"] {
        for field in [SIMPLE, COMPLEX, SIMPLE_BOOKMARK, COMPLEX_MARKS] {
            let document = tracking(&note_package(kind, field));
            let index = (0..document.paragraph_count())
                .find(|&index| document.is_note_paragraph_surface(index))
                .unwrap();
            let range = whole_field_range(&document, index);
            let mut session = common::Session::new(document);
            let before = export(&session.document);
            session.run(Box::new(DeleteTextCommand::new(
                range,
                DeleteDirection::Backward,
            )));
            let tracked = export(&session.document);
            let saved = note_paragraph(&tracked, kind);
            let xml = parse(&saved);
            let field_parts: Vec<_> = xml.descendants().filter(is_field_part).collect();
            if field_parts.len() != 4
                || field_parts.iter().any(|&node| deletion_id(node).is_none())
                || !saved.contains("<w:delInstrText")
            {
                failures.push(format!("{kind} {field}: {saved}"));
                continue;
            }
            let mut accepted = common::load(&tracked);
            accepted.accept_revisions(None, None, None, None).unwrap();
            check_accepted(&note_paragraph(&export(&accepted), kind), kind);
            let mut rejected = common::load(&tracked);
            rejected.reject_revisions(None, None, None, None).unwrap();
            check_restored(
                &note_paragraph(&export(&rejected), kind),
                " REF Target ",
                "0123",
                Wrap::None,
                kind,
            );
            let ids: std::collections::BTreeSet<_> =
                field_parts.into_iter().filter_map(deletion_id).collect();
            for id in ids {
                let mut accepted = common::load(&tracked);
                assert!(
                    accepted
                        .accept_revisions(None, None, None, Some(&id))
                        .unwrap()
                        > 0
                );
                let accepted = note_paragraph(&export(&accepted), kind);
                let xml = parse(&accepted);
                assert!(
                    !xml.descendants().any(|node| is_field_part(&node)),
                    "{accepted}"
                );
                assert!(!shown_text(&xml).contains("0123"), "{accepted}");

                let mut rejected = common::load(&tracked);
                assert!(
                    rejected
                        .reject_revisions(None, None, None, Some(&id))
                        .unwrap()
                        > 0
                );
                let rejected = note_paragraph(&export(&rejected), kind);
                let xml = parse(&rejected);
                assert_eq!(
                    xml.descendants()
                        .filter(|node| node.has_tag_name("instrText"))
                        .count(),
                    1,
                    "{rejected}"
                );
                assert!(
                    xml.descendants()
                        .filter(is_field_part)
                        .all(|node| deletion_id(node).is_none()),
                    "{rejected}"
                );
                assert!(shown_text(&xml).contains("0123"), "{rejected}");
            }
            session.undo();
            assert_eq!(
                note_paragraph(&export(&session.document), kind),
                note_paragraph(&before, kind)
            );
            session.redo();
            assert_eq!(note_paragraph(&export(&session.document), kind), saved);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Undo of an edit in a footnote's field gives the footnote back byte for
/// byte, tracked or not: Backspace inside the result, or a deletion of the
/// whole field.
#[test]
fn undo_restores_a_footnotes_field() {
    let mut failures = Vec::new();
    for field in [SIMPLE, COMPLEX] {
        for tracked in [false, true] {
            for whole in [false, true] {
                let context = format!("tracked {tracked}, whole {whole}: {field}");
                let mut document = common::load(&footnote_package(field));
                if tracked {
                    start_tracking(&mut document);
                }
                let index = document.footnote_paragraph_index("1").unwrap();
                let mut session = common::Session::new(document);
                let before = common::part(&export(&session.document), "word/footnotes.xml");
                let range = if whole {
                    whole_field_range(&session.document, index)
                } else {
                    let text: String = session
                        .document
                        .paragraph(index)
                        .unwrap()
                        .runs
                        .iter()
                        .map(|run| run.text.as_str())
                        .collect();
                    // The caret after "1".
                    let at = session
                        .document
                        .model_to_rendered_text_position(TextPosition::new(
                            index,
                            text.find("0123").unwrap() + 2,
                        ));
                    SelectionRange::collapsed(at)
                };
                session.run(Box::new(DeleteTextCommand::new(
                    range,
                    DeleteDirection::Backward,
                )));
                let after = common::part(&export(&session.document), "word/footnotes.xml");
                assert_ne!(after, before, "{context}");
                session.undo();
                let undone = common::part(&export(&session.document), "word/footnotes.xml");
                if undone != before {
                    failures.push(format!("{context}: undo\n{undone}\n{before}"));
                }
                session.redo();
                let redone = common::part(&export(&session.document), "word/footnotes.xml");
                if redone != after {
                    failures.push(format!("{context}: redo\n{redone}\n{after}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

fn del(id: u32, author: &str, inner: &str) -> String {
    format!(
        r#"<w:del w:id="{id}" w:author="{author}" w:date="2026-01-01T00:00:00Z">{inner}</w:del>"#
    )
}

fn ins(id: u32, author: &str, inner: &str) -> String {
    format!(
        r#"<w:ins w:id="{id}" w:author="{author}" w:date="2026-01-01T00:00:00Z">{inner}</w:ins>"#
    )
}

/// A complex field's `begin`, deleted instruction and `separate`.
const DELETED_CODE: &str = concat!(
    r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
    r#"<w:r><w:delInstrText xml:space="preserve"> REF Target </w:delInstrText></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
);

const FIELD_END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;

fn deleted_text(text: &str) -> String {
    format!(r#"<w:r><w:delText>{text}</w:delText></w:r>"#)
}

/// The authors of the deletions around each node `tag` of `paragraph`.
fn deleting_authors(paragraph: &str, tag: &str) -> Vec<Option<String>> {
    let parsed = parse(paragraph);
    parsed
        .descendants()
        .filter(|node| node.has_tag_name(tag))
        .map(|node| {
            node.ancestors()
                .find(|parent| parent.has_tag_name("del"))
                .and_then(|parent| parent.attribute((W, "author")))
                .map(str::to_owned)
        })
        .collect()
}

/// #1432 review: a field whose code Me deleted and whose result Other
/// deleted is two changes. Deciding one author's deletion by its ID leaves
/// the other author's alone, whichever of Me's IDs is named.
#[test]
fn a_field_deleted_by_two_authors_is_decided_per_author() {
    let paragraph = format!(
        "<w:r><w:t>Xa</w:t></w:r>{}{}{}<w:r><w:t>bY</w:t></w:r>",
        del(60, "Me", DELETED_CODE),
        del(50, "Other", &deleted_text("0123")),
        del(60, "Me", FIELD_END),
    );
    let body = format!(
        r#"<w:p>{paragraph}</w:p><w:p><w:bookmarkStart w:id="0" w:name="Target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#
    );
    // Saved, Me's second deletion takes its own ID.
    let bytes = export(&common::load(&common::package(&body, &[])));
    let saved = first_paragraph(&common::part(&bytes, "word/document.xml"));
    assert!(saved.contains(r#"w:id="61""#), "{saved}");

    for me in ["60", "61"] {
        let rejected = first_paragraph(&decided(&bytes, false, Some(me)));
        assert_eq!(
            deleting_authors(&rejected, "delText"),
            [Some("Other".to_string())],
            "rejecting {me} rejects Other's deletion: {rejected}"
        );
        assert_eq!(
            deleting_authors(&rejected, "instrText"),
            [None],
            "{rejected}"
        );

        let accepted = first_paragraph(&decided(&bytes, true, Some(me)));
        assert_eq!(
            deleting_authors(&accepted, "delText"),
            [Some("Other".to_string())],
            "accepting {me} accepts Other's deletion: {accepted}"
        );
        assert!(!accepted.contains("delInstrText"), "{accepted}");
    }

    let accepted = first_paragraph(&decided(&bytes, true, Some("50")));
    assert!(!accepted.contains("0123"), "{accepted}");
    assert_eq!(
        deleting_authors(&accepted, "delInstrText"),
        [Some("Me".to_string())],
        "accepting 50 accepts Me's deletion: {accepted}"
    );
    assert_eq!(
        deleting_authors(&accepted, "fldChar").len(),
        3,
        "{accepted}"
    );
    assert!(
        deleting_authors(&accepted, "fldChar")
            .iter()
            .all(|author| author.as_deref() == Some("Me")),
        "{accepted}"
    );
    let rejected = first_paragraph(&decided(&bytes, false, Some("50")));
    assert_eq!(
        deleting_authors(&rejected, "delInstrText"),
        [Some("Me".to_string())],
        "rejecting 50 rejects Me's deletion: {rejected}"
    );
    assert_eq!(deleting_authors(&rejected, "t").len(), 3, "{rejected}");
}

/// An inner field Other deleted whole, in the result of an outer field Me
/// deleted whole: each author's deletion is decided alone.
#[test]
fn a_nested_field_deleted_by_another_author_is_decided_alone() {
    let inner = format!("{DELETED_CODE}{}{FIELD_END}", deleted_text("in"));
    let paragraph = format!(
        "<w:r><w:t>Xa</w:t></w:r>{}{}{}<w:r><w:t>bY</w:t></w:r>",
        del(60, "Me", &format!("{DELETED_CODE}{}", deleted_text("01"))),
        del(50, "Other", &inner),
        del(60, "Me", &format!("{}{FIELD_END}", deleted_text("23"))),
    );
    let body = format!(
        r#"<w:p>{paragraph}</w:p><w:p><w:bookmarkStart w:id="0" w:name="Target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#
    );
    let bytes = export(&common::load(&common::package(&body, &[])));

    let rejected = first_paragraph(&decided(&bytes, false, Some("50")));
    assert_eq!(
        deleting_authors(&rejected, "delInstrText"),
        [Some("Me".to_string())],
        "rejecting 50 rejects the outer field's deletion: {rejected}"
    );
    assert_eq!(
        deleting_authors(&rejected, "instrText"),
        [None],
        "{rejected}"
    );

    let accepted = first_paragraph(&decided(&bytes, true, Some("60")));
    assert_eq!(
        deleting_authors(&accepted, "delInstrText"),
        [Some("Other".to_string())],
        "accepting 60 accepts the inner field's deletion: {accepted}"
    );
    assert_eq!(
        deleting_authors(&accepted, "delText"),
        [Some("Other".to_string())]
    );
}

/// A field whose result holds a bookmark is saved in two deletions, around
/// it. Deciding by target (the review pane) the deletion of its text alone
/// decides all of the field, not half of it.
#[test]
fn a_target_decision_takes_a_whole_field_in_several_deletions() {
    use jade_docx_editor::commands::CommandExecutor;
    use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
    use jade_docx_headless_api::HeadlessEditRequest;

    let source = common::package(&body(COMPLEX_MARKS, Wrap::None), &[]);
    let mut session = common::Session::new(tracking(&source));
    let range = whole_field_range(&session.document, 0);
    session.run(Box::new(DeleteTextCommand::new(
        range,
        DeleteDirection::Backward,
    )));
    let after = export(&session.document);
    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    let parsed = parse(&saved);
    let mut ids: Vec<String> = parsed
        .descendants()
        .filter(|node| is_field_part(node) || node.has_tag_name("delText"))
        .filter_map(deletion_id)
        .collect();
    ids.dedup();
    assert!(ids.len() > 1, "one deletion: {saved}");
    let text_id = parsed
        .descendants()
        .find(|node| node.has_tag_name("delText") && node.text() == Some("0123"))
        .and_then(deletion_id)
        .unwrap();
    for (decision, accept) in [("accept_revisions", true), ("reject_revisions", false)] {
        let mut document = common::load(&after);
        let mut executor = CommandExecutor::new();
        let request: HeadlessEditRequest = serde_json::from_value(serde_json::json!({
            "commands": [{
                "type": decision,
                "revision_targets": [
                    { "paragraph": 0, "start_offset": 2, "end_offset": 6, "id": text_id }
                ]
            }]
        }))
        .unwrap();
        apply_headless_commands_with_executor_to_document(
            &mut document,
            &mut executor,
            None,
            &request,
        )
        .unwrap();
        let decided = first_paragraph(&common::document_xml(&document));
        let parsed = parse(&decided);
        if accept {
            assert!(
                !parsed.descendants().any(|node| is_field_part(&node)),
                "accepting the text's deletion leaves field parts: {decided}"
            );
        } else {
            assert!(
                !decided.contains("delInstrText")
                    && parsed
                        .descendants()
                        .filter(|node| is_field_part(node))
                        .all(|node| deletion_id(node).is_none()),
                "rejecting the text's deletion leaves field parts deleted: {decided}"
            );
        }
    }
}

/// Deletes "a" + the field + "b" with changes tracked as Me and returns
/// the saved package.
fn delete_whole_field(field: &str) -> Vec<u8> {
    let source = common::package(&body(field, Wrap::None), &[]);
    let mut session = common::Session::new(tracking(&source));
    let before = export(&session.document);
    let range = whole_field_range(&session.document, 0);
    session.run(Box::new(DeleteTextCommand::new(
        range,
        DeleteDirection::Backward,
    )));
    let after = export(&session.document);
    session.undo();
    assert!(export(&session.document) == before, "{field}: undo");
    session.redo();
    assert!(export(&session.document) == after, "{field}: redo");
    after
}

/// Accepting or rejecting every change in `bytes`, saved and reopened,
/// leaves no field and the text `accepted` or `rejected`.
fn check_no_field_either_way(bytes: &[u8], accepted: &str, rejected: &str, context: &str) {
    for (label, bytes) in [
        ("saved", bytes.to_vec()),
        ("reopened", export(&common::load(bytes))),
    ] {
        for (accept, shown) in [(true, accepted), (false, rejected)] {
            let decided = first_paragraph(&decided(&bytes, accept, None));
            let parsed = parse(&decided);
            assert!(
                !parsed.descendants().any(|node| is_field_part(&node)),
                "{context} {label}: {} leaves a field: {decided}",
                if accept { "accept" } else { "reject" }
            );
            assert_eq!(shown_text(&parsed), shown, "{context} {label}: {decided}");
        }
    }
}

const COMPUTED_COMPLEX: &str = concat!(
    r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
    r#"<w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
    r#"<w:r><w:t>7</w:t></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
);

/// Each field inserted by `author` in one insertion, and each complex
/// field in one insertion per run, as jade saves an inserted complex field
/// once its paragraph is edited.
fn inserted_fields(author: &str) -> Vec<String> {
    let mut fields: Vec<_> = [SIMPLE, PAGE, COMPLEX, COMPUTED_COMPLEX]
        .into_iter()
        .map(|field| ins(50, author, field))
        .collect();
    for field in [COMPLEX, COMPUTED_COMPLEX] {
        fields.push(
            field
                .split_inclusive("</w:r>")
                .zip(50..)
                .map(|(run, id)| ins(id, author, run))
                .collect(),
        );
    }
    fields
}

/// A whole field that is still my own tracked insertion goes outright, as
/// my own inserted text does: nothing of it is left to review.
#[test]
fn a_whole_field_i_inserted_goes_outright() {
    for field in inserted_fields("Me") {
        let field = field.as_str();
        let after = delete_whole_field(field);
        let saved = first_paragraph(&common::part(&after, "word/document.xml"));
        let parsed = parse(&saved);
        assert!(
            !parsed.descendants().any(|node| is_field_part(&node))
                && !parsed.descendants().any(|node| node.has_tag_name("ins")),
            "{field}: {saved}"
        );
        check_no_field_either_way(&after, "XY", "XabY", field);
    }
}

#[test]
fn editing_next_to_an_inserted_complex_field_keeps_its_single_wrapper() {
    for author in ["Me", "Other"] {
        let inserted = ins(50, author, COMPLEX);
        let input = format!(
            r#"<w:p><w:r><w:t>Xa</w:t></w:r>{inserted}<w:r><w:t>bY</w:t></w:r></w:p><w:p><w:bookmarkStart w:id="0" w:name="Target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#
        );
        let mut session = common::Session::new(tracking(&common::package(&input, &[])));
        let before = export(&session.document);
        session.run(Box::new(InsertTextCommand::new(
            SelectionRange::collapsed(TextPosition::new(0, 1)),
            "k".into(),
            None,
        )));
        let edited = export(&session.document);
        session.undo();
        let undone = export(&session.document);
        let original = common::part(&before, "word/document.xml");
        let restored = common::part(&undone, "word/document.xml");
        assert_eq!(
            restored, original,
            "undo of an edit beside {author}'s field"
        );
        assert!(undone == before, "undo changed other package parts");

        let edited_xml = common::part(&edited, "word/document.xml");
        let parsed = roxmltree::Document::parse(&edited_xml).unwrap();
        let original_insertion = parsed
            .descendants()
            .find(|node| node.has_tag_name("ins") && node.attribute((W, "id")) == Some("50"))
            .unwrap();
        assert_eq!(
            original_insertion
                .descendants()
                .filter(is_field_part)
                .count(),
            4,
            "{edited_xml}"
        );
        session.redo();
        assert!(
            export(&session.document) == edited,
            "redo changes the field wrapper"
        );
    }
}

#[test]
fn a_whole_field_inside_a_container_i_inserted_goes_outright() {
    for wrap in [Wrap::Hyperlink, Wrap::Sdt] {
        let inserted = ins(50, "Me", &wrapped(SIMPLE, wrap));
        let after = delete_whole_field(&inserted);
        let saved = first_paragraph(&common::part(&after, "word/document.xml"));
        let parsed = parse(&saved);
        assert!(
            !parsed.descendants().any(|node| is_field_part(&node)),
            "{wrap:?}: {saved}"
        );
        check_no_field_either_way(&after, "XY", "XabY", &inserted);
    }
}

/// A whole field another author inserted stays that insertion, deleted:
/// every part of it is saved in a deletion inside the insertion, and
/// neither accepting nor rejecting every change leaves the field.
#[test]
fn a_whole_field_another_author_inserted_is_deleted_inside_the_insertion() {
    for field in inserted_fields("Other") {
        let field = field.as_str();
        let after = delete_whole_field(field);
        let saved = first_paragraph(&common::part(&after, "word/document.xml"));
        assert!(!saved.contains("<w:instrText"), "{field}: {saved}");
        let parsed = parse(&saved);
        let parts: Vec<_> = parsed
            .descendants()
            .filter(|node| {
                node.has_tag_name("fldChar")
                    || node.has_tag_name("delInstrText")
                    || (node.has_tag_name("delText") && !matches!(node.text(), Some("a" | "b")))
            })
            .collect();
        assert_eq!(parts.len(), 5, "{field}: {saved}");
        for node in parts {
            let deletion = node.ancestors().find(|parent| parent.has_tag_name("del"));
            let insertion = deletion.and_then(|deletion| {
                deletion
                    .ancestors()
                    .find(|parent| parent.has_tag_name("ins"))
            });
            assert!(
                insertion.and_then(|ins| ins.attribute((W, "author"))) == Some("Other"),
                "{field}: {:?} not in a deletion inside Other's insertion: {saved}",
                node.tag_name().name()
            );
        }
        check_no_field_either_way(&after, "XY", "XabY", field);
    }
}

/// A tracked deletion from inside one paragraph into the next takes a
/// field Word computes (PAGE) whole, as it takes one with text.
#[test]
fn a_deletion_across_paragraphs_takes_a_computed_field() {
    let body = format!(
        r#"<w:p><w:r><w:t>Xa</w:t></w:r>{PAGE}<w:r><w:t>bY</w:t></w:r></w:p><w:p><w:r><w:t>Pq</w:t></w:r>{PAGE}<w:r><w:t>rS</w:t></w:r></w:p>"#
    );
    let mut session = common::Session::new(tracking(&common::package(&body, &[])));
    let before = export(&session.document);
    let range = SelectionRange::new(
        session
            .document
            .model_to_rendered_text_position(TextPosition::new(0, 1)),
        session
            .document
            .model_to_rendered_text_position(TextPosition::new(1, 1)),
    );
    session.run(Box::new(DeleteTextCommand::new(
        range,
        DeleteDirection::Backward,
    )));
    let after = export(&session.document);
    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    assert!(!saved.contains("<w:fldSimple"), "{saved}");
    assert!(!saved.contains("<w:instrText"), "{saved}");
    let parsed = parse(&saved);
    for node in parsed.descendants().filter(|node| {
        node.has_tag_name("fldChar")
            || node.has_tag_name("delInstrText")
            || node.has_tag_name("delText")
    }) {
        assert!(deletion_id(node).is_some(), "{saved}");
    }
    let mut ids: Vec<_> = parsed
        .descendants()
        .filter(|node| node.has_tag_name("delText") || node.has_tag_name("fldChar"))
        .filter_map(deletion_id)
        .collect();
    ids.dedup();
    assert_eq!(ids.len(), 1, "one deletion: {saved}");

    let accepted = common::document_xml(&{
        let mut document = common::load(&after);
        document.accept_revisions(None, None, None, None).unwrap();
        document
    });
    assert_eq!(accepted.matches(" PAGE ").count(), 1, "{accepted}");
    let rejected = common::document_xml(&{
        let mut document = common::load(&after);
        document.reject_revisions(None, None, None, None).unwrap();
        document
    });
    assert_eq!(rejected.matches(" PAGE ").count(), 2, "{rejected}");
    assert!(!rejected.contains("delInstrText"), "{rejected}");

    session.undo();
    assert!(export(&session.document) == before, "undo");
}

#[test]
fn a_whole_complex_field_across_paragraphs_is_deleted_with_its_code() {
    use jade_docx_editor::commands::CommandExecutor;
    use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
    use jade_docx_headless_api::HeadlessEditRequest;

    let body = concat!(
        r#"<w:p><w:r><w:t>Xa</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> REF Target </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>01</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>23</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>bY</w:t></w:r></w:p>"#,
    );
    let source = common::package(body, &[]);
    for replacement in ["", "New"] {
        let mut session = common::Session::new(tracking(&source));
        let before = export(&session.document);
        let range = SelectionRange::new(TextPosition::new(0, 1), TextPosition::new(1, 3));
        if replacement.is_empty() {
            session.run(Box::new(DeleteTextCommand::new(
                range,
                DeleteDirection::Backward,
            )));
        } else {
            session.run(Box::new(InsertTextCommand::new(
                range,
                replacement.into(),
                None,
            )));
        }
        let tracked = export(&session.document);
        let saved = common::part(&tracked, "word/document.xml");
        let xml = roxmltree::Document::parse(&saved).unwrap();
        let field: Vec<_> = xml.descendants().filter(is_field_part).collect();
        assert_eq!(field.len(), 4, "{saved}");
        assert!(saved.contains("<w:delInstrText"), "{saved}");
        assert!(
            field.iter().all(|&node| deletion_id(node).is_some()),
            "{saved}"
        );
        if replacement.is_empty() {
            let end_id = deletion_id(*field.last().unwrap()).unwrap();
            for (command, accept) in [("accept_revisions", true), ("reject_revisions", false)] {
                let by_id = decided(&tracked, accept, Some(&end_id));
                check_cross_paragraph_field_decision(&by_id, accept);

                let result_id = xml
                    .descendants()
                    .find(|node| node.has_tag_name("delText") && node.text() == Some("23"))
                    .and_then(deletion_id)
                    .unwrap();
                let request: HeadlessEditRequest = serde_json::from_value(serde_json::json!({
                    "commands": [{
                        "type": command,
                        "revision_targets": [
                            { "paragraph": 1, "start_offset": 0, "end_offset": 2, "id": result_id }
                        ]
                    }]
                }))
                .unwrap();
                let mut document = common::load(&tracked);
                apply_headless_commands_with_executor_to_document(
                    &mut document,
                    &mut CommandExecutor::new(),
                    None,
                    &request,
                )
                .unwrap();
                check_cross_paragraph_field_decision(&common::document_xml(&document), accept);
            }
        }

        let accepted = decided(&tracked, true, None);
        let xml = roxmltree::Document::parse(&accepted).unwrap();
        assert!(
            !xml.descendants().any(|node| is_field_part(&node)),
            "{accepted}"
        );
        assert_eq!(shown_text(&xml), format!("X{replacement}Y"), "{accepted}");

        let rejected = decided(&tracked, false, None);
        let xml = roxmltree::Document::parse(&rejected).unwrap();
        assert_eq!(shown_text(&xml), "Xa0123bY", "{rejected}");
        assert_eq!(
            xml.descendants().filter(is_field_part).count(),
            4,
            "{rejected}"
        );
        assert!(rejected.contains(" REF Target "), "{rejected}");
        assert!(!rejected.contains("<w:del"), "{rejected}");

        session.undo();
        assert_eq!(export(&session.document), before);
        session.redo();
        assert_eq!(export(&session.document), tracked);
    }
}

fn check_cross_paragraph_field_decision(saved: &str, accept: bool) {
    let xml = roxmltree::Document::parse(saved).unwrap();
    let parts: Vec<_> = xml.descendants().filter(is_field_part).collect();
    if accept {
        assert!(parts.is_empty(), "{saved}");
    } else {
        assert_eq!(parts.len(), 4, "{saved}");
        assert!(
            parts.iter().all(|&node| deletion_id(node).is_none()),
            "{saved}"
        );
        assert!(shown_text(&xml).contains("0123"), "{saved}");
    }
}

#[test]
fn a_cross_paragraph_field_keeps_an_existing_instruction_deletion() {
    let instruction = del(
        70,
        "Other",
        r#"<w:r><w:delInstrText xml:space="preserve"> REF Target </w:delInstrText></w:r>"#,
    );
    let body = format!(
        concat!(
            r#"<w:p><w:r><w:t>Xa</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r>{}"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>01</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>23</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>bY</w:t></w:r></w:p>"#,
        ),
        instruction
    );
    let mut session = common::Session::new(tracking(&common::package(&body, &[])));
    let range = SelectionRange::new(TextPosition::new(0, 1), TextPosition::new(1, 3));
    session.run(Box::new(DeleteTextCommand::new(
        range,
        DeleteDirection::Backward,
    )));
    let tracked = export(&session.document);
    let saved = common::part(&tracked, "word/document.xml");
    let xml = roxmltree::Document::parse(&saved).unwrap();
    let instruction = xml
        .descendants()
        .find(|node| node.has_tag_name("delInstrText"))
        .unwrap();
    assert_eq!(deletion_id(instruction).as_deref(), Some("70"), "{saved}");
    assert!(
        xml.descendants()
            .filter(is_field_part)
            .all(|node| deletion_id(node).is_some()),
        "{saved}"
    );

    let accepted = decided(&tracked, true, None);
    let xml = roxmltree::Document::parse(&accepted).unwrap();
    assert!(
        !xml.descendants().any(|node| is_field_part(&node)),
        "{accepted}"
    );
    assert_eq!(shown_text(&xml), "XY", "{accepted}");
}

#[test]
fn a_cross_paragraph_field_at_the_selection_edges_is_deleted_only_when_whole() {
    let body = concat!(
        r#"<w:p><w:r><w:t>X</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> REF Target </w:instrText></w:r></w:p>"#,
        r#"<w:p><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>23</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>Y</w:t></w:r></w:p>"#,
    );
    let source = common::package(body, &[]);
    for (start, whole, surviving) in [
        (TextPosition::new(0, 1), true, "XY"),
        (TextPosition::new(1, 1), false, "X2Y"),
    ] {
        let mut session = common::Session::new(tracking(&source));
        session.run(Box::new(DeleteTextCommand::new(
            SelectionRange::new(start, TextPosition::new(2, 0)),
            DeleteDirection::Forward,
        )));
        let tracked = export(&session.document);
        let saved = common::part(&tracked, "word/document.xml");
        let xml = roxmltree::Document::parse(&saved).unwrap();
        let parts: Vec<_> = xml.descendants().filter(is_field_part).collect();
        assert_eq!(parts.len(), 4, "{saved}");
        assert!(
            parts
                .iter()
                .all(|&node| deletion_id(node).is_some() == whole),
            "{saved}"
        );

        let accepted = decided(&tracked, true, None);
        let xml = roxmltree::Document::parse(&accepted).unwrap();
        assert_eq!(
            xml.descendants().filter(is_field_part).count(),
            if whole { 0 } else { 4 },
            "{accepted}"
        );
        assert_eq!(shown_text(&xml), surviving, "{accepted}");
        let rejected = decided(&tracked, false, None);
        let xml = roxmltree::Document::parse(&rejected).unwrap();
        assert_eq!(shown_text(&xml), "X23Y", "{rejected}");
        assert_eq!(
            xml.descendants().filter(is_field_part).count(),
            4,
            "{rejected}"
        );
    }
}

/// A tracked deletion takes a field Word computes (PAGE) that sits next to
/// another author's deletion inside the range, and leaves that deletion as
/// it was.
#[test]
fn a_deletion_takes_a_computed_field_next_to_an_existing_deletion() {
    let other = del(70, "Other", &deleted_text("zz"));
    for field in [format!("{other}{PAGE}"), format!("{PAGE}{other}")] {
        let after = delete_whole_field(&field);
        let saved = first_paragraph(&common::part(&after, "word/document.xml"));
        assert!(!saved.contains("<w:fldSimple"), "{field}: {saved}");
        assert!(!saved.contains("<w:instrText"), "{field}: {saved}");
        let parsed = parse(&saved);
        let authors: Vec<_> = parsed
            .descendants()
            .filter(|node| {
                node.has_tag_name("fldChar")
                    || node.has_tag_name("delInstrText")
                    || node.has_tag_name("delText")
            })
            .map(|node| {
                let deletion = node.ancestors().find(|parent| parent.has_tag_name("del"));
                (
                    node.text().unwrap_or_default().to_owned(),
                    deletion.and_then(|deletion| deletion.attribute((W, "author"))),
                )
            })
            .collect();
        for (text, author) in &authors {
            let expected = if text == "zz" { "Other" } else { "Me" };
            assert_eq!(*author, Some(expected), "{field}: {text:?} in {saved}");
        }
        assert_eq!(
            authors.iter().filter(|(text, _)| text == "zz").count(),
            1,
            "{field}: {saved}"
        );
        check_page_deletion_decisions(&after, &field);
    }
}

/// Accepting every change leaves "XY" and no field; rejecting every change
/// gives back "XazzbY" and the PAGE field.
fn check_page_deletion_decisions(bytes: &[u8], context: &str) {
    let accepted = first_paragraph(&decided(bytes, true, None));
    let parsed = parse(&accepted);
    assert!(
        !parsed.descendants().any(|node| is_field_part(&node)),
        "{context}: accept leaves a field: {accepted}"
    );
    assert_eq!(shown_text(&parsed), "XY", "{context}: {accepted}");
    let rejected = first_paragraph(&decided(bytes, false, None));
    assert_eq!(
        rejected.matches(" PAGE ").count(),
        1,
        "{context}: {rejected}"
    );
    assert!(!rejected.contains("delInstrText"), "{context}: {rejected}");
    assert!(!rejected.contains("<w:del "), "{context}: {rejected}");
}

/// Deleting part of the result of a simple field I inserted takes that
/// text outright and leaves the rest of the field my insertion, so
/// rejecting every change leaves no field.
#[test]
fn a_partial_deletion_inside_my_inserted_simple_field_keeps_the_insertion() {
    let source = common::package(&body(&ins(50, "Me", SIMPLE), Wrap::None), &[]);
    let mut session = common::Session::new(tracking(&source));
    let before = export(&session.document);
    // "Xa0123bY": delete "12".
    let range = SelectionRange::new(
        session
            .document
            .model_to_rendered_text_position(TextPosition::new(0, 3)),
        session
            .document
            .model_to_rendered_text_position(TextPosition::new(0, 5)),
    );
    session.run(Box::new(DeleteTextCommand::new(
        range,
        DeleteDirection::Backward,
    )));
    let after = export(&session.document);
    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    let parsed = parse(&saved);
    for node in parsed.descendants().filter(|node| {
        is_field_part(node) || (node.has_tag_name("t") && matches!(node.text(), Some("0" | "3")))
    }) {
        assert!(
            node.ancestors().any(|parent| parent.has_tag_name("ins")),
            "{:?} outside my insertion: {saved}",
            node.tag_name().name()
        );
    }
    assert!(!saved.contains("<w:del "), "{saved}");
    assert_eq!(shown_text(&parsed), "Xa03bY", "{saved}");

    let rejected = first_paragraph(&decided(&after, false, None));
    let parsed = parse(&rejected);
    assert!(
        !parsed.descendants().any(|node| is_field_part(&node)),
        "reject leaves a field: {rejected}"
    );
    assert_eq!(shown_text(&parsed), "XabY", "{rejected}");
    let accepted = first_paragraph(&decided(&after, true, None));
    assert!(!accepted.contains("<w:ins "), "{accepted}");
    assert_eq!(shown_text(&parse(&accepted)), "Xa03bY", "{accepted}");

    session.undo();
    assert!(export(&session.document) == before, "undo");
    session.redo();
    assert!(export(&session.document) == after, "redo");
}

/// Deletes model offsets `from..to` of paragraph 0 with changes tracked.
fn delete_range(session: &mut common::Session, from: usize, to: usize) {
    let range = SelectionRange::new(
        session
            .document
            .model_to_rendered_text_position(TextPosition::new(0, from)),
        session
            .document
            .model_to_rendered_text_position(TextPosition::new(0, to)),
    );
    session.run(Box::new(DeleteTextCommand::new(
        range,
        DeleteDirection::Backward,
    )));
}

/// The IDs of the `w:del` elements of `paragraph`, in order, without
/// repeats.
fn deletion_ids(paragraph: &str) -> Vec<String> {
    let parsed = parse(paragraph);
    let mut ids: Vec<String> = parsed
        .descendants()
        .filter(|node| node.has_tag_name("del"))
        .filter_map(|node| node.attribute((W, "id")).map(str::to_owned))
        .collect();
    ids.dedup();
    ids
}

/// #1501 review: deleting across a field I deleted earlier in this session
/// joins that deletion. It stays one change, as on main, not the field's
/// code in one deletion and everything else in another.
#[test]
fn deleting_across_my_deleted_field_keeps_one_deletion() {
    let body = format!(
        r#"<w:p><w:r><w:t>Xab</w:t></w:r>{COMPLEX}<w:r><w:t>cdY</w:t></w:r></w:p><w:p><w:bookmarkStart w:id="0" w:name="Target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#
    );
    let mut session = common::Session::new(tracking(&common::package(&body, &[])));
    let before = export(&session.document);
    // "Xab0123cdY": the field, then "ab" + the field + "cd".
    delete_range(&mut session, 3, 7);
    let middle = export(&session.document);
    delete_range(&mut session, 1, 9);
    let after = export(&session.document);
    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    assert_eq!(deletion_ids(&saved).len(), 1, "one deletion: {saved}");
    assert_eq!(saved.matches("<w:del ").count(), 1, "one wrapper: {saved}");

    let accepted = first_paragraph(&decided(&after, true, None));
    let parsed = parse(&accepted);
    assert!(
        !parsed.descendants().any(|node| is_field_part(&node)),
        "{accepted}"
    );
    assert_eq!(shown_text(&parsed), "XY", "{accepted}");
    let rejected = first_paragraph(&decided(&after, false, None));
    let parsed = parse(&rejected);
    assert_eq!(shown_text(&parsed), "Xab0123cdY", "{rejected}");
    assert!(
        !rejected.contains("<w:del") && rejected.contains("<w:instrText"),
        "{rejected}"
    );

    session.undo();
    assert!(export(&session.document) == middle, "undo");
    session.undo();
    assert!(export(&session.document) == before, "undo");
    session.redo();
    session.redo();
    assert!(export(&session.document) == after, "redo");
}

/// #1501 review: deleting part of the result of a simple field another
/// author inserted saves that piece as a deletion inside the insertion.
/// Accepting every change keeps the deletion's text out, rejecting every
/// change takes the field out, and each change decides alone, after a save
/// and reopen too.
#[test]
fn a_partial_deletion_inside_another_authors_inserted_simple_field_is_saved() {
    let source = common::package(&body(&ins(50, "Other", SIMPLE), Wrap::None), &[]);
    let mut session = common::Session::new(tracking(&source));
    let before = export(&session.document);
    // "Xa0123bY": delete "12".
    delete_range(&mut session, 3, 5);
    let after = export(&session.document);
    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    let parsed = parse(&saved);
    for node in parsed
        .descendants()
        .filter(|node| node.has_tag_name("delText") || node.has_tag_name("delInstrText"))
    {
        let deletion = node.ancestors().find(|parent| parent.has_tag_name("del"));
        assert_eq!(
            deletion.and_then(|del| del.attribute((W, "author"))),
            Some("Me"),
            "{:?} outside my deletion: {saved}",
            node.text()
        );
        assert!(
            node.ancestors().any(|parent| parent.has_tag_name("ins")
                && parent.attribute((W, "author")) == Some("Other")),
            "{:?} outside Other's insertion: {saved}",
            node.text()
        );
    }
    for node in parsed.descendants().filter(|node| {
        is_field_part(node) || (node.has_tag_name("t") && matches!(node.text(), Some("0" | "3")))
    }) {
        assert!(
            node.ancestors().any(|parent| parent.has_tag_name("ins")),
            "{:?} outside Other's insertion: {saved}",
            node.tag_name().name()
        );
    }
    assert!(saved.contains(">12</w:delText>"), "{saved}");

    for (label, bytes) in [
        ("saved", after.clone()),
        ("reopened", export(&common::load(&after))),
    ] {
        let accepted = first_paragraph(&decided(&bytes, true, None));
        let parsed = parse(&accepted);
        assert_eq!(shown_text(&parsed), "Xa03bY", "{label}: {accepted}");
        assert!(!accepted.contains("delText"), "{label}: {accepted}");
        assert!(
            parsed.descendants().any(|node| is_field_part(&node)),
            "{label}: {accepted}"
        );
        let rejected = first_paragraph(&decided(&bytes, false, None));
        let parsed = parse(&rejected);
        assert_eq!(shown_text(&parsed), "XabY", "{label}: {rejected}");
        assert!(
            !parsed.descendants().any(|node| is_field_part(&node)),
            "{label}: {rejected}"
        );

        let saved = first_paragraph(&common::part(&bytes, "word/document.xml"));
        let ids = deletion_ids(&saved);
        assert_eq!(ids.len(), 1, "{label}: {saved}");
        let accepted = first_paragraph(&decided(&bytes, true, Some(&ids[0])));
        let parsed = parse(&accepted);
        assert_eq!(shown_text(&parsed), "Xa03bY", "{label}: {accepted}");
        assert!(
            accepted.contains("w:author=\"Other\""),
            "{label}: {accepted}"
        );
        let rejected = first_paragraph(&decided(&bytes, false, Some(&ids[0])));
        let parsed = parse(&rejected);
        assert_eq!(shown_text(&parsed), "Xa0123bY", "{label}: {rejected}");
        assert!(!rejected.contains("delText"), "{label}: {rejected}");
        assert!(
            rejected.contains("w:author=\"Other\""),
            "{label}: {rejected}"
        );
    }

    session.undo();
    assert!(export(&session.document) == before, "undo");
    session.redo();
    assert!(export(&session.document) == after, "redo");
}

/// #1501 review: rejecting only my deletion of a whole field another author
/// inserted gives the field's code back as code, whichever of the
/// deletion's IDs is named, after a save and reopen too. Accepting it by
/// any of them takes the whole field.
#[test]
fn rejecting_my_deletion_of_another_authors_inserted_field_restores_its_code() {
    for field in inserted_fields("Other") {
        let field = field.as_str();
        let after = delete_whole_field(field);
        for (label, bytes) in [
            ("saved", after.clone()),
            ("reopened", export(&common::load(&after))),
        ] {
            let saved = first_paragraph(&common::part(&bytes, "word/document.xml"));
            let parsed = parse(&saved);
            let mut ids: Vec<String> = parsed
                .descendants()
                .filter(|node| is_field_part(node))
                .filter_map(deletion_id)
                .collect();
            ids.sort();
            ids.dedup();
            assert!(!ids.is_empty(), "{field} {label}: {saved}");
            for id in ids {
                let rejected = first_paragraph(&decided(&bytes, false, Some(&id)));
                let parsed = parse(&rejected);
                assert!(
                    !rejected.contains("delInstrText")
                        && parsed
                            .descendants()
                            .any(|node| node.has_tag_name("instrText")),
                    "{field} {label}: rejecting {id} leaves the code deleted: {rejected}"
                );
                for node in parsed.descendants().filter(|node| is_field_part(node)) {
                    assert!(
                        deletion_id(node).is_none()
                            && node.ancestors().any(|parent| parent.has_tag_name("ins")),
                        "{field} {label}: rejecting {id} takes the field out of Other's insertion: {rejected}"
                    );
                }
                let accepted = first_paragraph(&decided(&bytes, true, Some(&id)));
                let parsed = parse(&accepted);
                assert!(
                    !parsed.descendants().any(|node| is_field_part(&node)),
                    "{field} {label}: accepting {id} leaves field parts: {accepted}"
                );
            }
        }
    }
}

/// #1501 review: a field whose result is already partly deleted, by
/// another author or by me earlier, is still taken whole. The earlier
/// deletion stays its author's change.
#[test]
fn a_whole_field_with_a_partly_deleted_result_is_deleted_with_its_code() {
    let begin = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF Target </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
    for author in ["Other", "Me"] {
        let field = format!(
            "{begin}<w:r><w:t>0</w:t></w:r>{}<w:r><w:t>3</w:t></w:r>{FIELD_END}",
            del(70, author, &deleted_text("12"))
        );
        let after = delete_whole_field(&field);
        let saved = first_paragraph(&common::part(&after, "word/document.xml"));
        let context = format!("{author}: {saved}");
        assert!(!saved.contains("<w:instrText"), "{context}");
        let parsed = parse(&saved);
        for node in parsed.descendants().filter(|node| {
            node.has_tag_name("fldChar")
                || node.has_tag_name("delInstrText")
                || node.has_tag_name("delText")
        }) {
            let deletion = node.ancestors().find(|parent| parent.has_tag_name("del"));
            assert!(
                deletion.is_some(),
                "{:?} live: {context}",
                node.tag_name().name()
            );
            let date = deletion.and_then(|del| del.attribute((W, "date")));
            let expected = if node.text() == Some("12") {
                (author, "2026-01-01T00:00:00Z")
            } else {
                ("Me", "2026-12-05T00:00:00Z")
            };
            assert_eq!(
                (deletion.and_then(|del| del.attribute((W, "author"))), date),
                (Some(expected.0), Some(expected.1)),
                "{:?}: {context}",
                node.text()
            );
        }
        for (label, bytes) in [
            ("saved", after.clone()),
            ("reopened", export(&common::load(&after))),
        ] {
            check_accepted(
                &first_paragraph(&decided(&bytes, true, None)),
                &format!("{author} {label}"),
            );
            let rejected = first_paragraph(&decided(&bytes, false, None));
            check_restored(
                &rejected,
                " REF Target ",
                "0123",
                Wrap::None,
                &format!("{author} {label}"),
            );
        }
    }
}

/// The paragraph "Xab", `field`, "cdY", and the bookmark paragraph.
fn wide_body(field: &str) -> String {
    format!(
        r#"<w:p><w:r><w:t>Xab</w:t></w:r>{field}<w:r><w:t>cdY</w:t></w:r></w:p><w:p><w:bookmarkStart w:id="0" w:name="Target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#
    )
}

/// Checks that every part of the field in `bytes` is deleted, that
/// accepting every change leaves "XabcdY" and no field, and that rejecting
/// every change gives the field back, saved and reopened.
fn check_exact_field_deleted(bytes: &[u8], context: &str) {
    let saved = first_paragraph(&common::part(bytes, "word/document.xml"));
    assert!(!saved.contains("<w:instrText"), "{context}: {saved}");
    let parsed = parse(&saved);
    for node in parsed.descendants().filter(|node| {
        node.has_tag_name("fldChar")
            || node.has_tag_name("delInstrText")
            || node.has_tag_name("delText")
    }) {
        assert!(
            deletion_id(node).is_some(),
            "{context}: {:?} live: {saved}",
            node.tag_name().name()
        );
    }
    for (label, bytes) in [
        ("saved", bytes.to_vec()),
        ("reopened", export(&common::load(bytes))),
    ] {
        let accepted = first_paragraph(&decided(&bytes, true, None));
        let parsed = parse(&accepted);
        assert!(
            !parsed.descendants().any(|node| is_field_part(&node)),
            "{context} {label}: accept leaves the field: {accepted}"
        );
        assert_eq!(shown_text(&parsed), "XabcdY", "{context} {label}");
        let rejected = first_paragraph(&decided(&bytes, false, None));
        let parsed = parse(&rejected);
        assert_eq!(shown_text(&parsed), "Xab0123cdY", "{context} {label}");
        assert!(
            !rejected.contains("<w:del") && rejected.contains("<w:instrText"),
            "{context} {label}: {rejected}"
        );
    }
}

/// #1512 review: selecting exactly a field whose result starts or ends
/// with text already deleted (by another author, by me earlier, or earlier
/// in this session) takes the whole field, code too.
#[test]
fn an_exact_field_selection_takes_a_result_deleted_at_its_edge() {
    let begin = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF Target </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
    for author in ["Other", "Me"] {
        for (deleted, live, deleted_first) in [("01", "23", true), ("23", "01", false)] {
            let result = if deleted_first {
                format!(
                    "{}<w:r><w:t>{live}</w:t></w:r>",
                    del(70, author, &deleted_text(deleted))
                )
            } else {
                format!(
                    "<w:r><w:t>{live}</w:t></w:r>{}",
                    del(70, author, &deleted_text(deleted))
                )
            };
            let field = format!("{begin}{result}{FIELD_END}");
            let source = common::package(&wide_body(&field), &[]);
            let mut session = common::Session::new(tracking(&source));
            let before = export(&session.document);
            // "Xab0123cdY": exactly the field.
            delete_range(&mut session, 3, 7);
            let after = export(&session.document);
            let context = format!("{author} deleted {deleted}");
            check_exact_field_deleted(&after, &context);
            let saved = first_paragraph(&common::part(&after, "word/document.xml"));
            assert_eq!(
                deleting_authors(&saved, "delText"),
                if deleted_first {
                    vec![Some(author.to_owned()), Some("Me".to_owned())]
                } else {
                    vec![Some("Me".to_owned()), Some(author.to_owned())]
                },
                "{context}: {saved}"
            );
            session.undo();
            assert!(export(&session.document) == before, "{context}: undo");
            session.redo();
            assert!(export(&session.document) == after, "{context}: redo");
        }
    }

    // The same session: the result's first characters, then the field.
    let source = common::package(&wide_body(COMPLEX), &[]);
    let mut session = common::Session::new(tracking(&source));
    delete_range(&mut session, 3, 5);
    delete_range(&mut session, 3, 7);
    let after = export(&session.document);
    check_exact_field_deleted(&after, "session");
    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    assert_eq!(deletion_ids(&saved).len(), 1, "one deletion: {saved}");
}

/// #1512 review: a second partial deletion inside a simple field another
/// author inserted saves as the first does: the pieces of the field in
/// Other's insertion, each deleted piece in my deletion inside it, and no
/// insertion inside another. Deciding any one change leaves no empty
/// insertion behind.
#[test]
fn a_second_partial_deletion_inside_another_authors_inserted_simple_field() {
    let source = common::package(&body(&ins(50, "Other", SIMPLE), Wrap::None), &[]);
    let mut session = common::Session::new(tracking(&source));
    let before = export(&session.document);
    // "Xa0123bY": delete "1", then "2".
    delete_range(&mut session, 3, 4);
    let middle = export(&session.document);
    delete_range(&mut session, 4, 5);
    let after = export(&session.document);
    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    let parsed = parse(&saved);
    for node in parsed.descendants().filter(|node| node.has_tag_name("ins")) {
        assert!(
            !node
                .ancestors()
                .skip(1)
                .any(|parent| parent.has_tag_name("ins")),
            "an insertion inside another: {saved}"
        );
    }
    for node in parsed
        .descendants()
        .filter(|node| node.has_tag_name("fldSimple") || node.has_tag_name("delText"))
    {
        assert!(
            node.ancestors().any(|parent| parent.has_tag_name("ins")
                && parent.attribute((W, "author")) == Some("Other")),
            "{:?} outside Other's insertion: {saved}",
            node.tag_name().name()
        );
    }
    for node in parsed
        .descendants()
        .filter(|node| node.has_tag_name("delText"))
    {
        assert!(
            !node
                .ancestors()
                .any(|parent| parent.has_tag_name("fldSimple")),
            "deleted text in a field: {saved}"
        );
    }
    assert_eq!(shown_text(&parsed), "Xa03bY", "{saved}");

    for (label, bytes) in [
        ("saved", after.clone()),
        ("reopened", export(&common::load(&after))),
    ] {
        let accepted = first_paragraph(&decided(&bytes, true, None));
        assert_eq!(
            shown_text(&parse(&accepted)),
            "Xa03bY",
            "{label}: {accepted}"
        );
        assert!(!accepted.contains("delText"), "{label}: {accepted}");
        let rejected = first_paragraph(&decided(&bytes, false, None));
        let parsed = parse(&rejected);
        assert_eq!(shown_text(&parsed), "XabY", "{label}: {rejected}");
        assert!(
            !parsed.descendants().any(|node| is_field_part(&node)),
            "{label}: {rejected}"
        );
        let saved = first_paragraph(&common::part(&bytes, "word/document.xml"));
        let parsed = parse(&saved);
        let mut ids: Vec<String> = parsed
            .descendants()
            .filter(|node| node.has_tag_name("ins") || node.has_tag_name("del"))
            .filter_map(|node| node.attribute((W, "id")).map(str::to_owned))
            .collect();
        ids.sort();
        ids.dedup();
        for id in ids {
            for accept in [true, false] {
                let decided = first_paragraph(&decided(&bytes, accept, Some(&id)));
                let parsed = parse(&decided);
                for node in parsed
                    .descendants()
                    .filter(|node| node.has_tag_name("ins") || node.has_tag_name("del"))
                {
                    assert!(
                        node.descendants()
                            .any(|inner| inner.has_tag_name("t") || inner.has_tag_name("delText")),
                        "{label}: deciding {id} ({accept}) leaves an empty {:?}: {decided}",
                        node.tag_name().name()
                    );
                }
            }
        }
    }

    session.undo();
    assert!(export(&session.document) == middle, "undo");
    session.undo();
    assert!(export(&session.document) == before, "undo");
    session.redo();
    session.redo();
    assert!(export(&session.document) == after, "redo");
}

/// The kinds of the field characters of `paragraph`, in order.
fn field_char_kinds(paragraph: &str) -> Vec<String> {
    parse(paragraph)
        .descendants()
        .filter(|node| node.has_tag_name("fldChar"))
        .map(|node| node.attribute((W, "fldCharType")).unwrap().to_owned())
        .collect()
}

/// Checks that `paragraph` holds no field, or one whole complex field.
fn check_balanced_field(paragraph: &str, context: &str) {
    let kinds = field_char_kinds(paragraph);
    assert!(
        kinds.is_empty() || kinds == ["begin", "separate", "end"],
        "{context}: field characters {kinds:?}: {paragraph}"
    );
    let parsed = parse(paragraph);
    let codes = parsed
        .descendants()
        .filter(|node| node.has_tag_name("instrText") || node.has_tag_name("delInstrText"))
        .count();
    assert_eq!(
        codes,
        usize::from(!kinds.is_empty()),
        "{context}: field code: {paragraph}"
    );
}

/// #1525 review: after deleting the first characters of the result of a
/// simple field another author inserted, deleting the rest of the field,
/// exactly or with the text around it, takes its whole code too: no field
/// character or code is lost or left alone, whichever change is decided.
#[test]
fn deleting_the_rest_of_a_split_inserted_simple_field_keeps_its_code() {
    for (first, second, shown) in [
        ((2, 3), (2, 6), "XabY"),
        ((2, 3), (1, 7), "XY"),
        ((2, 4), (2, 6), "XabY"),
        ((2, 4), (1, 7), "XY"),
    ] {
        let context = format!("delete {first:?} then {second:?}");
        let source = common::package(&body(&ins(50, "Other", SIMPLE), Wrap::None), &[]);
        let mut session = common::Session::new(tracking(&source));
        let before = export(&session.document);
        delete_range(&mut session, first.0, first.1);
        let middle = export(&session.document);
        delete_range(&mut session, second.0, second.1);
        let after = export(&session.document);
        let saved = first_paragraph(&common::part(&after, "word/document.xml"));
        assert_eq!(
            field_char_kinds(&saved),
            ["begin", "separate", "end"],
            "{context}: {saved}"
        );
        check_balanced_field(&saved, &context);
        assert!(!saved.contains("<w:instrText"), "{context}: {saved}");
        let parsed = parse(&saved);
        for node in parsed.descendants().filter(|node| {
            node.has_tag_name("fldChar")
                || node.has_tag_name("delInstrText")
                || node.has_tag_name("delText")
        }) {
            assert!(
                deletion_id(node).is_some(),
                "{context}: {:?} live: {saved}",
                node.tag_name().name()
            );
        }

        for (label, bytes) in [
            ("saved", after.clone()),
            ("reopened", export(&common::load(&after))),
        ] {
            let context = format!("{context} {label}");
            for (accept, text) in [(true, shown), (false, "XabY")] {
                let decided = first_paragraph(&decided(&bytes, accept, None));
                let parsed = parse(&decided);
                assert!(
                    !parsed.descendants().any(|node| is_field_part(&node)),
                    "{context}: {accept} leaves a field: {decided}"
                );
                assert_eq!(shown_text(&parsed), text, "{context}: {decided}");
            }
            let saved = first_paragraph(&common::part(&bytes, "word/document.xml"));
            let parsed = parse(&saved);
            let mut ids: Vec<String> = parsed
                .descendants()
                .filter(|node| node.has_tag_name("ins") || node.has_tag_name("del"))
                .filter_map(|node| node.attribute((W, "id")).map(str::to_owned))
                .collect();
            ids.sort();
            ids.dedup();
            for id in ids {
                for accept in [true, false] {
                    let decided = first_paragraph(&decided(&bytes, accept, Some(&id)));
                    check_balanced_field(&decided, &format!("{context}: {accept} {id}"));
                }
            }
        }

        session.undo();
        assert!(export(&session.document) == middle, "{context}: undo");
        session.undo();
        assert!(export(&session.document) == before, "{context}: undo");
        session.redo();
        session.redo();
        assert!(export(&session.document) == after, "{context}: redo");
    }
}

/// The text inside bookmark "BM" of `paragraph`, deleted or not.
fn bookmarked_text(paragraph: &str) -> String {
    let parsed = parse(paragraph);
    let mut inside = false;
    let mut text = String::new();
    for node in parsed.descendants() {
        if node.has_tag_name("bookmarkStart") && node.attribute((W, "name")) == Some("BM") {
            inside = true;
        } else if node.has_tag_name("bookmarkEnd") && node.attribute((W, "id")) == Some("9") {
            inside = false;
        } else if inside && (node.has_tag_name("t") || node.has_tag_name("delText")) {
            text.push_str(node.text().unwrap_or_default());
        }
    }
    text
}

/// #1525 review: a bookmark inside the result of a simple field another
/// author inserted stays around its text when part of the result is
/// deleted, and after each change is decided.
#[test]
fn a_split_inserted_simple_field_keeps_a_bookmark_in_place() {
    let field = concat!(
        r#"<w:fldSimple w:instr=" REF Target "><w:r><w:rPr><w:b/></w:rPr><w:t>01</w:t></w:r>"#,
        r#"<w:bookmarkStart w:id="9" w:name="BM"/><w:r><w:t>23</w:t></w:r><w:bookmarkEnd w:id="9"/></w:fldSimple>"#,
    );
    let source = common::package(&body(&ins(50, "Other", field), Wrap::None), &[]);
    let mut session = common::Session::new(tracking(&source));
    let before = export(&session.document);
    // "Xa0123bY": delete "1", then "2".
    delete_range(&mut session, 3, 4);
    let middle = export(&session.document);
    let saved = first_paragraph(&common::part(&middle, "word/document.xml"));
    assert_eq!(bookmarked_text(&saved), "23", "{saved}");
    delete_range(&mut session, 4, 5);
    let after = export(&session.document);
    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    assert_eq!(bookmarked_text(&saved), "23", "{saved}");

    for bytes in [&middle, &after] {
        for (label, bytes) in [
            ("saved", bytes.clone()),
            ("reopened", export(&common::load(bytes))),
        ] {
            let saved = first_paragraph(&common::part(&bytes, "word/document.xml"));
            let parsed = parse(&saved);
            let mut ids: Vec<String> = parsed
                .descendants()
                .filter(|node| node.has_tag_name("ins") || node.has_tag_name("del"))
                .filter_map(|node| node.attribute((W, "id")).map(str::to_owned))
                .collect();
            ids.sort();
            ids.dedup();
            for id in ids {
                for accept in [true, false] {
                    let decided = first_paragraph(&decided(&bytes, accept, Some(&id)));
                    let shown = shown_text(&parse(&decided));
                    // The bookmark holds what is left of "23".
                    let expected: String = bookmarked_text(&saved)
                        .chars()
                        .filter(|c| decided.contains(&format!(">{c}<")) || shown.contains(*c))
                        .collect();
                    assert_eq!(
                        bookmarked_text(&decided),
                        expected,
                        "{label}: {accept} {id}: {decided}"
                    );
                }
            }
        }
    }

    session.undo();
    assert!(export(&session.document) == middle, "undo");
    session.undo();
    assert!(export(&session.document) == before, "undo");
    session.redo();
    session.redo();
    assert!(export(&session.document) == after, "redo");
}

#[test]
fn rejecting_a_split_inserted_field_does_not_leave_half_a_bookmark() {
    let field = concat!(
        r#"<w:fldSimple w:instr=" REF Target "><w:bookmarkStart w:id="8" w:name="Outer"/>"#,
        r#"<w:r><w:t>0</w:t></w:r><w:bookmarkStart w:id="9" w:name="BM"/><w:r><w:t>12</w:t></w:r>"#,
        r#"<w:bookmarkEnd w:id="9"/><w:r><w:t>3</w:t></w:r><w:bookmarkEnd w:id="8"/></w:fldSimple>"#,
    );
    let source = common::package(&body(&ins(50, "Other", field), Wrap::None), &[]);
    for (from, to) in [(3, 4), (5, 6)] {
        let mut session = common::Session::new(tracking(&source));
        delete_range(&mut session, from, to);
        let saved = export(&session.document);
        let saved_paragraph = first_paragraph(&common::part(&saved, "word/document.xml"));
        assert_eq!(bookmarked_text(&saved_paragraph), "12", "{saved_paragraph}");
        let parsed = parse(&saved_paragraph);
        for node in parsed.descendants().filter(|node| {
            (node.has_tag_name("bookmarkStart") || node.has_tag_name("bookmarkEnd"))
                && matches!(node.attribute((W, "id")), Some("8" | "9"))
        }) {
            assert!(
                !node.ancestors().any(|parent| parent.has_tag_name("ins")),
                "{saved_paragraph}"
            );
        }
        let rejected = first_paragraph(&decided(&saved, false, None));
        let parsed = parse(&rejected);
        assert_eq!(shown_text(&parsed), "XabY", "{rejected}");
        for id in ["8", "9"] {
            let markers = |name| {
                parsed
                    .descendants()
                    .filter(|node| node.has_tag_name(name) && node.attribute((W, "id")) == Some(id))
                    .count()
            };
            assert_eq!(
                markers("bookmarkStart"),
                markers("bookmarkEnd"),
                "{rejected}"
            );
        }
    }
}

#[test]
fn splitting_the_fields_only_result_run_keeps_the_full_bookmark_range() {
    let field = concat!(
        r#"<w:fldSimple w:instr=" REF Target "><w:bookmarkStart w:id="9" w:name="BM"/>"#,
        r#"<w:r><w:t>0123</w:t></w:r><w:bookmarkEnd w:id="9"/></w:fldSimple>"#,
    );
    let source = common::package(&body(&ins(50, "Other", field), Wrap::None), &[]);
    let mut session = common::Session::new(tracking(&source));
    delete_range(&mut session, 3, 5);
    let saved = export(&session.document);
    let paragraph = first_paragraph(&common::part(&saved, "word/document.xml"));
    assert_eq!(bookmarked_text(&paragraph), "0123", "{paragraph}");
}

#[test]
fn splitting_an_inserted_field_keeps_a_marker_before_a_skipped_empty_run() {
    let field = concat!(
        r#"<w:fldSimple w:instr=" REF Target "><w:r><w:t>01</w:t></w:r>"#,
        r#"<w:bookmarkStart w:id="9" w:name="BM"/><w:r><w:t/></w:r><w:r><w:t>23</w:t></w:r>"#,
        r#"<w:bookmarkEnd w:id="9"/></w:fldSimple>"#,
    );
    let source = common::package(&body(&ins(50, "Other", field), Wrap::None), &[]);
    let mut session = common::Session::new(tracking(&source));
    delete_range(&mut session, 3, 4);
    let saved = export(&session.document);
    let paragraph = first_paragraph(&common::part(&saved, "word/document.xml"));
    assert_eq!(bookmarked_text(&paragraph), "23", "{paragraph}");
}

/// #1422: zero-width fields with an empty result: a TC or XE entry, or an
/// empty REF, with no runs, an empty `w:r`, or an empty `w:t`.
const EMPTY_RESULT_FIELDS: [&str; 8] = [
    r#"<w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 "><w:r><w:t/></w:r></w:fldSimple>"#,
    r#"<w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 "><w:r><w:rPr><w:b/></w:rPr><w:t/></w:r></w:fldSimple>"#,
    r#"<w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 "><w:r/></w:fldSimple>"#,
    r#"<w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 "></w:fldSimple>"#,
    r#"<w:fldSimple w:instr=" XE &quot;Heading&quot; "/>"#,
    r#"<w:fldSimple w:instr=" XE &quot;Heading&quot; "><w:r><w:t/></w:r></w:fldSimple>"#,
    r#"<w:fldSimple w:instr=" REF Target "/>"#,
    r#"<w:fldSimple w:instr=" REF Target "><w:r><w:t/></w:r></w:fldSimple>"#,
];

fn instruction_of(field: &str) -> String {
    let xml = format!(r#"<root xmlns:w="{W}">{field}</root>"#);
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    parsed
        .descendants()
        .find_map(|node| node.attribute((W, "instr")))
        .unwrap()
        .to_string()
}

/// Whether `paragraph` holds the live field `instruction`, as a simple
/// field or as a complex one, with no deleted field code.
fn has_live_field(paragraph: &str, instruction: &str) -> bool {
    let parsed = parse(paragraph);
    let simple = parsed.descendants().any(|node| {
        node.has_tag_name("fldSimple") && node.attribute((W, "instr")) == Some(instruction)
    });
    let complex = parsed
        .descendants()
        .any(|node| node.has_tag_name("instrText") && node.text() == Some(instruction));
    (simple || complex)
        && !parsed
            .descendants()
            .any(|node| node.has_tag_name("delInstrText"))
}

/// A package whose first paragraph is `content`, and a second paragraph
/// with the bookmark a REF names.
fn empty_field_package(content: &str) -> Vec<u8> {
    common::package(
        &format!(
            r#"<w:p>{content}</w:p><w:p><w:bookmarkStart w:id="0" w:name="Target"/><w:r><w:t>T</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#
        ),
        &[],
    )
}

/// Tracks deleting `start..end` of the first paragraph of `source` and
/// checks undo and redo; returns the saved bytes.
fn track_deletion(source: &[u8], start: usize, end: usize, context: &str) -> Vec<u8> {
    let mut session = common::Session::new(tracking(source));
    let before = export(&session.document);
    session.run(Box::new(DeleteTextCommand::new(
        SelectionRange::new(TextPosition::new(0, start), TextPosition::new(0, end)),
        DeleteDirection::Backward,
    )));
    let after = export(&session.document);
    session.undo();
    assert!(export(&session.document) == before, "{context}: undo");
    session.redo();
    assert!(export(&session.document) == after, "{context}: redo");
    session.undo();
    assert!(export(&session.document) == before, "{context}: undo again");
    after
}

#[test]
fn tracked_deletions_beside_an_empty_result_field_keep_it() {
    let text = "<w:r><w:t>Heading</w:t></w:r>";
    let tail = "<w:r><w:t>Tail</w:t></w:r>";
    for field in EMPTY_RESULT_FIELDS {
        let instruction = instruction_of(field);
        for (content, start, end, shown) in [
            (format!("{text}{field}"), 6, 7, "Heading"),
            (format!("{field}{text}"), 0, 1, "Heading"),
            (format!("{text}{field}{tail}"), 6, 7, "HeadingTail"),
            (format!("{text}{field}{tail}"), 7, 8, "HeadingTail"),
        ] {
            let context = format!("{content} [{start}, {end})");
            let after = track_deletion(&empty_field_package(&content), start, end, &context);
            let saved = first_paragraph(&common::part(&after, "word/document.xml"));
            assert!(saved.contains("<w:del "), "{context}: {saved}");
            assert!(has_live_field(&saved, &instruction), "{context}: {saved}");
            for (label, bytes) in [
                ("saved", after.clone()),
                ("reopened", export(&common::load(&after))),
            ] {
                let reopened = first_paragraph(&common::part(&bytes, "word/document.xml"));
                assert!(
                    has_live_field(&reopened, &instruction),
                    "{context} {label}: {reopened}"
                );
                let rejected = first_paragraph(&decided(&bytes, false, None));
                assert_eq!(
                    shown_text(&parse(&rejected)),
                    shown,
                    "{context} {label}: {rejected}"
                );
                assert!(
                    has_live_field(&rejected, &instruction),
                    "{context} {label}: reject: {rejected}"
                );
                let accepted = first_paragraph(&decided(&bytes, true, None));
                assert!(
                    has_live_field(&accepted, &instruction),
                    "{context} {label}: accept: {accepted}"
                );
            }
        }
    }
}

/// A deletion over the text on both sides of an empty XE or REF takes the
/// field whole: accepting leaves no field, rejecting gives it back.
#[test]
fn a_tracked_deletion_over_an_empty_result_field_takes_it_whole() {
    let text = "<w:r><w:t>Heading</w:t></w:r>";
    let tail = "<w:r><w:t>Tail</w:t></w:r>";
    for field in &EMPTY_RESULT_FIELDS[4..] {
        let instruction = instruction_of(field);
        let content = format!("{text}{field}{tail}");
        let context = format!("{content} [6, 8)");
        let after = track_deletion(&empty_field_package(&content), 6, 8, &context);
        let saved = first_paragraph(&common::part(&after, "word/document.xml"));
        assert!(saved.contains("<w:delInstrText"), "{context}: {saved}");
        assert!(!saved.contains("<w:fldSimple"), "{context}: {saved}");
        for (label, bytes) in [
            ("saved", after.clone()),
            ("reopened", export(&common::load(&after))),
        ] {
            let accepted = first_paragraph(&decided(&bytes, true, None));
            let parsed = parse(&accepted);
            assert!(
                !parsed.descendants().any(|node| is_field_part(&node)),
                "{context} {label}: accept: {accepted}"
            );
            assert_eq!(shown_text(&parsed), "Headinail", "{context} {label}");
            let rejected = first_paragraph(&decided(&bytes, false, None));
            assert_eq!(
                shown_text(&parse(&rejected)),
                "HeadingTail",
                "{context} {label}: {rejected}"
            );
            assert!(
                has_live_field(&rejected, &instruction),
                "{context} {label}: reject: {rejected}"
            );
        }
    }
}

/// An empty TC result run in another author's revision: deciding that
/// revision after a tracked deletion beside the field takes its wrapper.
#[test]
fn deciding_a_revision_in_an_empty_tc_result_takes_its_wrapper() {
    let tc = r#" TC &quot;Heading&quot; \l 1 "#;
    let date = r#"w:id="77" w:author="A" w:date="2020-01-01T00:00:00Z""#;
    for (inner, accept, gone) in [
        (
            format!("<w:del {date}><w:r><w:delText/></w:r></w:del>"),
            false,
            "<w:del ",
        ),
        (
            format!("<w:ins {date}><w:r><w:t/></w:r></w:ins>"),
            true,
            "<w:ins ",
        ),
    ] {
        let content = format!(
            r#"<w:r><w:t>Heading</w:t></w:r><w:fldSimple w:instr="{tc}">{inner}</w:fldSimple><w:r><w:t>Tail</w:t></w:r>"#
        );
        let after = track_deletion(&empty_field_package(&content), 6, 7, &content);
        for (label, bytes) in [
            ("saved", after.clone()),
            ("reopened", export(&common::load(&after))),
        ] {
            let decided = first_paragraph(&decided(&bytes, accept, None));
            assert!(!decided.contains(gone), "{content} {label}: {decided}");
            assert!(
                !decided.contains("<w:delText"),
                "{content} {label}: {decided}"
            );
            assert!(
                has_live_field(&decided, r#" TC "Heading" \l 1 "#),
                "{content} {label}: {decided}"
            );
        }
    }
}

/// An empty TC inside a link, a content control or a smart tag keeps its
/// container through a tracked deletion beside it, reject and undo.
#[test]
fn a_nested_empty_tc_keeps_its_container() {
    let tc =
        r#"<w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 "><w:r><w:t/></w:r></w:fldSimple>"#;
    for (wrapper, nested) in [
        (
            "w:hyperlink",
            format!(r#"<w:hyperlink w:anchor="Target">{tc}</w:hyperlink>"#),
        ),
        (
            "w:sdt",
            format!(
                r#"<w:sdt><w:sdtPr><w:id w:val="9"/></w:sdtPr><w:sdtContent>{tc}</w:sdtContent></w:sdt>"#
            ),
        ),
        (
            "w:smartTag",
            format!(r#"<w:smartTag w:uri="u" w:element="e">{tc}</w:smartTag>"#),
        ),
    ] {
        let content = format!("<w:r><w:t>Heading</w:t></w:r>{nested}<w:r><w:t>Tail</w:t></w:r>");
        let after = track_deletion(&empty_field_package(&content), 6, 7, &content);
        let saved = first_paragraph(&common::part(&after, "word/document.xml"));
        let instruction = r#" TC "Heading" \l 1 "#;
        assert!(saved.contains(&format!("<{wrapper}")), "{content}: {saved}");
        assert!(has_live_field(&saved, instruction), "{content}: {saved}");
        let rejected = first_paragraph(&decided(&after, false, None));
        assert!(
            rejected.contains(&format!("<{wrapper}")),
            "{content}: {rejected}"
        );
        assert!(
            has_live_field(&rejected, instruction),
            "{content}: {rejected}"
        );
    }
}

const FIELD_PICTURE: &str = r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="457200" cy="304800"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:docPr id="5" name="P"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="5" name="P"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId10"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="457200" cy="304800"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;

/// The `w:r` elements inside the first `w:fldSimple` of `paragraph`.
fn field_runs(paragraph: &str) -> Vec<String> {
    let start = paragraph.find("<w:fldSimple").expect(paragraph);
    let end = paragraph[start..].find("</w:fldSimple>").expect(paragraph) + start;
    let field = &paragraph[start..end];
    field
        .match_indices("<w:r>")
        .map(|(at, _)| {
            let close = field[at..]
                .find("</w:r>")
                .map_or(field.len(), |end| at + end);
            field[at..close].to_string()
        })
        .collect()
}

/// Bold over an empty field result or a picture in a simple field is
/// written there (and recorded, with changes tracked): the run is rebuilt,
/// not kept as written. An empty result keeps its `w:t`.
#[test]
fn bold_reaches_an_empty_field_result_and_a_field_picture() {
    let text = "<w:r><w:t>Heading</w:t></w:r>";
    let tail = "<w:r><w:t>Tail</w:t></w:r>";
    let page = r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t/></w:r></w:fldSimple>"#.to_string();
    let picture = format!(
        r#"<w:fldSimple w:instr=" INCLUDEPICTURE &quot;a.png&quot; ">{FIELD_PICTURE}</w:fldSimple>"#
    );
    for (field, empty_text) in [(page, true), (picture, false)] {
        for tracked in [false, true] {
            let content = format!("{text}{field}{tail}");
            let context = format!("tracked={tracked} {content}");
            let source = common::package(
                &format!("<w:p>{content}</w:p>"),
                &[("a.png", common::png())],
            );
            let document = if tracked {
                tracking(&source)
            } else {
                common::load(&source)
            };
            let mut session = common::Session::new(document);
            let before = export(&session.document);
            let length: usize = session
                .document
                .paragraph(0)
                .unwrap()
                .runs
                .iter()
                .map(|run| run.text.len())
                .sum();
            session.run(Box::new(
                jade_docx_editor::commands::set_bold::SetBoldCommand::new(
                    SelectionRange::new(TextPosition::new(0, 0), TextPosition::new(0, length)),
                    true,
                ),
            ));
            let after = export(&session.document);
            let saved = first_paragraph(&common::part(&after, "word/document.xml"));
            let runs = field_runs(&saved);
            assert_eq!(runs.len(), 1, "{context}: {saved}");
            assert!(runs[0].contains("<w:b/>"), "{context}: {saved}");
            assert_eq!(
                runs[0].contains("<w:rPrChange"),
                tracked,
                "{context}: {saved}"
            );
            assert_eq!(runs[0].contains("<w:t/>"), empty_text, "{context}: {saved}");
            assert_eq!(
                runs[0].contains("<w:drawing>"),
                !empty_text,
                "{context}: {saved}"
            );
            session.undo();
            assert!(export(&session.document) == before, "{context}: undo");
            session.redo();
            assert!(export(&session.document) == after, "{context}: redo");
        }
    }
}

/// A link holding a run that is not empty (a break) beside an empty TC is
/// not kept whole: deleting the break takes it out of the file, and the
/// link keeps the TC.
#[test]
fn deleting_a_break_beside_an_empty_tc_in_a_link_takes_it() {
    let content = r#"<w:r><w:t>Heading</w:t></w:r><w:hyperlink w:anchor="Target"><w:r><w:br/></w:r><w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 "><w:r><w:t/></w:r></w:fldSimple></w:hyperlink><w:r><w:t>Tail</w:t></w:r>"#;
    let mut session = common::Session::new(common::load(&empty_field_package(content)));
    let before = export(&session.document);
    session.run(Box::new(DeleteTextCommand::new(
        SelectionRange::new(TextPosition::new(0, 7), TextPosition::new(0, 8)),
        DeleteDirection::Backward,
    )));
    let after = export(&session.document);
    let saved = first_paragraph(&common::part(&after, "word/document.xml"));
    assert!(!saved.contains("<w:br/>"), "{saved}");
    assert!(has_live_field(&saved, r#" TC "Heading" \l 1 "#), "{saved}");
    assert_eq!(shown_text(&parse(&saved)), "HeadingTail", "{saved}");
    // Undo writes the break back in a link of its own, as it does for a
    // break deleted from the start of any link.
    session.undo();
    let undone = first_paragraph(&common::part(
        &export(&session.document),
        "word/document.xml",
    ));
    assert!(undone.contains("<w:br"), "{undone}");
    assert!(
        has_live_field(&undone, r#" TC "Heading" \l 1 "#),
        "{undone}"
    );
    session.redo();
    assert!(export(&session.document) == after, "redo");
    drop(before);
}

/// An empty run beside an empty TC in a link: an edit before the link is
/// undone and redone byte for byte.
#[test]
fn an_edit_beside_a_link_with_an_empty_run_and_tc_undoes_exactly() {
    let content = r#"<w:r><w:t>Heading</w:t></w:r><w:hyperlink w:anchor="Target"><w:r><w:t/></w:r><w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 "><w:r><w:t/></w:r></w:fldSimple></w:hyperlink><w:r><w:t>Tail</w:t></w:r>"#;
    for tracked in [false, true] {
        let source = empty_field_package(content);
        let document = if tracked {
            tracking(&source)
        } else {
            common::load(&source)
        };
        let mut session = common::Session::new(document);
        let before = export(&session.document);
        session.run(Box::new(DeleteTextCommand::new(
            SelectionRange::new(TextPosition::new(0, 6), TextPosition::new(0, 7)),
            DeleteDirection::Backward,
        )));
        let after = export(&session.document);
        let saved = first_paragraph(&common::part(&after, "word/document.xml"));
        assert!(
            has_live_field(&saved, r#" TC "Heading" \l 1 "#),
            "tracked={tracked}: {saved}"
        );
        session.undo();
        assert!(
            export(&session.document) == before,
            "tracked={tracked}: undo"
        );
        session.redo();
        assert!(
            export(&session.document) == after,
            "tracked={tracked}: redo"
        );
    }
}

#[test]
fn undo_restores_authored_link_and_content_control_runs() {
    let tc =
        r#"<w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 "><w:r><w:t/></w:r></w:fldSimple>"#;
    let text = "<w:r><w:t>L</w:t></w:r>";
    let line_break = "<w:r><w:br/></w:r>";
    let sdt = |content: &str| {
        format!(
            r#"<w:sdt><w:sdtPr><w:id w:val="9"/></w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt>"#
        )
    };
    let link = |content: &str| format!(r#"<w:hyperlink w:anchor="Target">{content}</w:hyperlink>"#);
    let cases = [
        (
            "link with break and text",
            link(&format!("{line_break}{text}")),
        ),
        ("link with break and TC", link(&format!("{line_break}{tc}"))),
        ("link with text before TC", link(&format!("{text}{tc}"))),
        ("link with text after TC", link(&format!("{tc}{text}"))),
        (
            "content control with text and TC",
            sdt(&format!("{text}{tc}")),
        ),
    ];
    let mut failures = Vec::new();
    for (label, container) in cases {
        for tracked in [false, true] {
            for range_start in [6, 7] {
                let content =
                    format!("<w:r><w:t>Heading</w:t></w:r>{container}<w:r><w:t>Tail</w:t></w:r>");
                let source = empty_field_package(&content);
                let document = if tracked {
                    tracking(&source)
                } else {
                    common::load(&source)
                };
                let mut session = common::Session::new(document);
                let before = export(&session.document);
                let context = format!("{label}, tracked={tracked}, selection={range_start}..8");
                session.run(Box::new(DeleteTextCommand::new(
                    SelectionRange::new(TextPosition::new(0, range_start), TextPosition::new(0, 8)),
                    DeleteDirection::Backward,
                )));
                let after = export(&session.document);
                assert_ne!(after, before, "{context}: delete changed no XML");
                session.undo();
                let restored = export(&session.document);
                if restored != before {
                    let restored_xml = common::part(&restored, "word/document.xml");
                    failures.push(format!(
                        "{context} undo: {}",
                        first_paragraph(&restored_xml)
                    ));
                }
                session.redo();
                if export(&session.document) != after {
                    failures.push(format!("{context} redo"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn typing_in_a_link_with_an_empty_tc_result_keeps_the_field_after_the_text() {
    let source = empty_field_package(concat!(
        r#"<w:hyperlink w:anchor="Target"><w:r><w:t>Link</w:t></w:r>"#,
        r#"<w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 "><w:r><w:t/></w:r></w:fldSimple>"#,
        "</w:hyperlink><w:r><w:t>Tail</w:t></w:r>",
    ));
    for tracked in [false, true] {
        let document = if tracked {
            tracking(&source)
        } else {
            common::load(&source)
        };
        let mut session = common::Session::new(document);
        session.run(Box::new(InsertTextCommand::new(
            SelectionRange::collapsed(TextPosition::new(0, 2)),
            "New".into(),
            None,
        )));
        let saved = first_paragraph(&session.xml());
        assert!(has_live_field(&saved, r#" TC "Heading" \l 1 "#), "{saved}");
        assert!(
            saved.find("New").unwrap() < saved.find("<w:fldSimple").unwrap(),
            "{saved}"
        );
    }
}

#[test]
fn tracked_typing_keeps_authored_breaks_and_empty_field_metadata_in_order() {
    let field = concat!(
        r#"<w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 " w:dirty="true">"#,
        "<w:fldData>AQID</w:fldData><w:r><w:rPr><w:b/></w:rPr><w:t/></w:r></w:fldSimple>",
    );
    for line_break in [
        "<w:cr/>",
        r#"<w:br w:clear="all"/>"#,
        r#"<w:br w:type="page"/>"#,
        r#"<w:br w:type="column"/>"#,
    ] {
        let body = format!(
            r#"<w:hyperlink w:anchor="Target"><w:r>{line_break}</w:r>{field}</w:hyperlink><w:r><w:t>Tail</w:t></w:r>"#,
        );
        let mut session = common::Session::new(tracking(&empty_field_package(&body)));
        let original = first_paragraph(&session.xml());
        session.run(Box::new(InsertTextCommand::new(
            SelectionRange::collapsed(TextPosition::new(0, 0)),
            "New".into(),
            None,
        )));
        let inserted = export(&session.document);
        let saved = first_paragraph(&common::part(&inserted, "word/document.xml"));
        assert!(
            saved.contains(&format!("{line_break}</w:r>{field}")),
            "{saved}"
        );
        assert!(
            saved.find("New").unwrap() < saved.find(line_break).unwrap(),
            "{saved}"
        );
        let rejected = decided(&inserted, false, None);
        assert_eq!(first_paragraph(&rejected), original, "{line_break}");
    }
}

#[test]
fn undo_restores_link_break_and_field_after_insertion_then_deletion() {
    let content = concat!(
        r#"<w:hyperlink w:anchor="Target"><w:r><w:br/></w:r>"#,
        r#"<w:fldSimple w:instr=" TC &quot;Heading&quot; \l 1 "><w:r><w:t/></w:r></w:fldSimple>"#,
        "</w:hyperlink><w:r><w:t>Tail</w:t></w:r>",
    );
    let source = common::package(&format!("<w:p>{content}</w:p>"), &[]);
    for tracked in [false, true] {
        let document = if tracked {
            tracking(&source)
        } else {
            common::load(&source)
        };
        let mut session = common::Session::new(document);
        let before = export(&session.document);
        session.run(Box::new(InsertTextCommand::new(
            SelectionRange::collapsed(TextPosition::new(0, 0)),
            "New".into(),
            None,
        )));
        let inserted = export(&session.document);
        let inserted_xml = common::part(&inserted, "word/document.xml");
        let saved = first_paragraph(&inserted_xml);
        assert!(has_live_field(&saved, r#" TC "Heading" \l 1 "#), "{saved}");
        assert!(
            saved.find("New").unwrap() < saved.find("<w:br").unwrap(),
            "{saved}"
        );
        assert!(
            saved.find("<w:br").unwrap() < saved.find("<w:fldSimple").unwrap(),
            "{saved}"
        );
        if tracked {
            let rejected_xml = decided(&inserted, false, None);
            let original_xml = common::part(&before, "word/document.xml");
            assert_eq!(
                first_paragraph(&rejected_xml),
                first_paragraph(&original_xml)
            );
        }
        session.run(Box::new(DeleteTextCommand::new(
            SelectionRange::new(TextPosition::new(0, 1), TextPosition::new(0, 4)),
            DeleteDirection::Backward,
        )));
        let deleted = export(&session.document);
        let footprint = Some(HistoryRenderFootprint::SingleParagraph { index: 0 });
        assert_eq!(session.executor.next_undo_render_footprint(), footprint);
        session.undo();
        assert!(
            export(&session.document) == inserted,
            "tracked={tracked}: undo delete"
        );
        session.undo();
        assert!(
            export(&session.document) == before,
            "tracked={tracked}: undo insert"
        );
        session.redo();
        assert!(
            export(&session.document) == inserted,
            "tracked={tracked}: redo insert"
        );
        assert_eq!(session.executor.next_redo_render_footprint(), footprint);
        session.redo();
        assert!(
            export(&session.document) == deleted,
            "tracked={tracked}: redo delete"
        );
    }
}
