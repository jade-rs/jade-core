//! #1368 follow-up: a floating drawing that shares its run with text stays
//! exactly once, where it was among the run's children, when an untracked
//! edit splits that run: typing, Enter, a partial deletion, or formatting
//! part of the text.

use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

mod common;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";

fn drawing() -> String {
    r#"<w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251659264" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="457200" cy="304800"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="1" name="Picture 1"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="1" name="Picture 1"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId10"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="457200" cy="304800"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing>"#.to_string()
}

/// `AB`, the drawing, `CD` in one run, then a run `EF`.
fn seed() -> Vec<u8> {
    let body = format!(
        r#"<w:p><w:r><w:t>AB</w:t>{}<w:t>CD</w:t></w:r><w:r><w:t>EF</w:t></w:r></w:p>"#,
        drawing()
    );
    common::package(&body, &[("a.png", common::png())])
}

fn export(document: &WordDocument) -> Vec<u8> {
    document.export_docx().expect("export")
}

/// The body's text with `|` where each anchor is, paragraph by paragraph.
fn layout(bytes: &[u8]) -> Vec<String> {
    let xml = common::part(bytes, "word/document.xml");
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    parsed
        .descendants()
        .filter(|node| node.has_tag_name((W, "p")))
        .map(|paragraph| {
            paragraph
                .descendants()
                .filter_map(|node| {
                    if node.has_tag_name((W, "t")) {
                        node.text().map(str::to_string)
                    } else if node.has_tag_name((WP, "anchor")) {
                        Some("|".to_string())
                    } else {
                        None
                    }
                })
                .collect()
        })
        .collect()
}

fn apply(session: &mut common::Session, commands: Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        None,
        &request,
    )
    .unwrap();
}

/// Applies `commands` to the seed and checks the drawing is saved once, at
/// `expected`, live and reopened, and that undo and redo give the package
/// back byte for byte.
fn check(context: &str, commands: Value, expected: &[&str]) {
    let mut session = common::Session::new(common::load(&seed()));
    let before = export(&session.document);
    assert_eq!(layout(&before), ["AB|CDEF"]);
    apply(&mut session, commands);
    let after = export(&session.document);
    assert_eq!(layout(&after), expected, "{context}: live");
    let reopened = export(&common::load(&after));
    assert_eq!(layout(&reopened), expected, "{context}: reopened");
    session.undo();
    assert!(export(&session.document) == before, "{context}: undo");
    session.redo();
    assert!(export(&session.document) == after, "{context}: redo");
}

#[test]
fn typing_in_the_run_keeps_the_drawing_once() {
    for (offset, expected) in [(1, "AxB|CDEF"), (3, "AB|CxDEF")] {
        check(
            &format!("typing at {offset}"),
            json!([{ "type": "insert_text", "paragraph": 0, "offset": offset, "text": "x" }]),
            &[expected],
        );
    }
}

#[test]
fn enter_in_the_run_keeps_the_drawing_once() {
    for (offset, expected) in [(1, ["A", "B|CDEF"]), (3, ["AB|C", "DEF"])] {
        check(
            &format!("Enter at {offset}"),
            json!([{ "type": "insert_paragraph_break", "paragraph": 0, "offset": offset }]),
            &expected,
        );
    }
}

#[test]
fn deleting_part_of_the_run_keeps_the_drawing_once() {
    for (from, to, expected) in [(0, 1, "B|CDEF"), (3, 4, "AB|CEF"), (0, 5, "|F")] {
        check(
            &format!("deleting [{from}, {to})"),
            json!([{
                "type": "replace_range", "start_paragraph": 0, "start_offset": from,
                "end_paragraph": 0, "end_offset": to, "text": "",
            }]),
            &[expected],
        );
    }
    check(
        "Backspace",
        json!([{ "type": "delete_text", "paragraph": 0, "offset": 1, "direction": "backward" }]),
        &["B|CDEF"],
    );
}

#[test]
fn formatting_part_of_the_run_keeps_the_drawing_once() {
    for (from, to) in [(0, 1), (3, 4), (1, 3)] {
        check(
            &format!("bold [{from}, {to})"),
            json!([{
                "type": "apply_bold", "start_paragraph": 0, "start_offset": from,
                "end_paragraph": 0, "end_offset": to,
            }]),
            &["AB|CDEF"],
        );
    }
}

fn decided(bytes: &[u8], accept: bool) -> Vec<String> {
    let mut document = common::load(bytes);
    if accept {
        document.accept_revisions(None, None, None, None).unwrap();
    } else {
        document.reject_revisions(None, None, None, None).unwrap();
    }
    layout(&export(&document))
}

/// Typing with changes tracked splits the run around the insertion: the
/// drawing stays once, in place, and accepting or rejecting keeps it there.
#[test]
fn tracked_typing_in_the_run_keeps_the_drawing_once() {
    for (offset, typed) in [(1, "AxB|CDEF"), (3, "AB|CxDEF")] {
        let context = format!("tracked typing at {offset}");
        let mut session = common::Session::new(common::load(&seed()));
        apply(
            &mut session,
            json!([{ "type": "start_change_tracking", "author": "Me" }]),
        );
        let before = export(&session.document);
        apply(
            &mut session,
            json!([{ "type": "insert_text", "paragraph": 0, "offset": offset, "text": "x" }]),
        );
        let after = export(&session.document);
        assert_eq!(layout(&after), [typed], "{context}: live");
        assert_eq!(
            layout(&export(&common::load(&after))),
            [typed],
            "{context}: reopened"
        );
        assert_eq!(decided(&after, true), [typed], "{context}: accepted");
        assert_eq!(decided(&after, false), ["AB|CDEF"], "{context}: rejected");
        session.undo();
        assert!(export(&session.document) == before, "{context}: undo");
        session.redo();
        assert!(export(&session.document) == after, "{context}: redo");
    }
}
