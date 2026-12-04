//! #1338: deleting the table rows or the table that hold a comment's
//! reference mark deletes the comment, as Word does, rather than leaving it
//! in `comments.xml` with its range start orphaned before the table. Each
//! edit is checked live and after reopening, and undo and redo must give
//! back both parts byte for byte.

use std::io::Write;

use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

mod common;

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

fn cell(content: &str) -> String {
    format!(r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p>{content}</w:p></w:tc>"#)
}

fn text(text: &str) -> String {
    format!("<w:r><w:t>{text}</w:t></w:r>")
}

/// Comment 0 runs from "before" into a2; comment 1 is wholly in a3.
fn body() -> String {
    format!(
        r#"<w:p><w:commentRangeStart w:id="0"/>{}</w:p><w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl><w:p>{}</w:p>"#,
        text("before"),
        cell(&text("a1")),
        cell(&text("b1")),
        cell(&format!(
            r#"{}<w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>"#,
            text("a2")
        )),
        cell(&text("b2")),
        cell(&format!(
            r#"<w:commentRangeStart w:id="1"/>{}<w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r>"#,
            text("a3")
        )),
        cell(&text("b3")),
        text("after"),
    )
}

fn package(body: &str) -> Vec<u8> {
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {}><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:body></w:document>"#,
        common::NAMESPACES
    );
    let comments = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments {W}><w:comment w:id="0" w:author="R" w:initials="R"><w:p><w:r><w:t>across</w:t></w:r></w:p></w:comment><w:comment w:id="1" w:author="R" w:initials="R"><w:p><w:r><w:t>inside</w:t></w:r></w:p></w:comment></w:comments>"#
    );
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default();
        let mut file = |name: &str, bytes: &[u8]| {
            zip.start_file(name, options).unwrap();
            zip.write_all(bytes).unwrap();
        };
        file(
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/></Types>"#,
        );
        file(
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        );
        file("word/document.xml", document.as_bytes());
        file(
            "word/_rels/document.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/></Relationships>"#,
        );
        file("word/comments.xml", comments.as_bytes());
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

/// The document and comments parts as saved.
fn parts(document: &WordDocument) -> (String, String) {
    let bytes = document.export_docx().unwrap();
    (
        common::part(&bytes, "word/document.xml"),
        common::part(&bytes, "word/comments.xml"),
    )
}

/// Runs `commands`, checks both parts after reopening and undo and redo byte
/// for byte, and returns the saved parts.
fn edit(tracked: bool, commands: Value) -> (String, String) {
    let mut document = common::load(&package(&body()));
    if tracked {
        let request: HeadlessEditRequest = serde_json::from_value(
            json!({ "commands": [{ "type": "start_change_tracking", "author": "A" }] }),
        )
        .unwrap();
        apply_headless_commands_with_executor_to_document(
            &mut document,
            &mut CommandExecutor::new(),
            None,
            &request,
        )
        .unwrap();
    }
    let mut executor = CommandExecutor::new();
    let before = parts(&document);
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(&mut document, &mut executor, None, &request)
        .unwrap_or_else(|error| panic!("{commands}: {error:?}"));
    let after = parts(&document);
    assert_eq!(
        parts(&common::load(&document.export_docx().unwrap())),
        after,
        "reopened"
    );
    let mut selection = None;
    let mut ctx = CommandContext::new(&mut document, &mut selection);
    while executor.can_undo() {
        executor.undo(&mut ctx).unwrap();
    }
    assert_eq!(parts(ctx.document), before, "undo");
    while executor.can_redo() {
        executor.redo(&mut ctx).unwrap();
    }
    assert_eq!(parts(ctx.document), after, "redo");
    after
}

fn mentions(xml: &str, id: u32) -> bool {
    xml.contains(&format!(r#"w:id="{id}""#))
}

#[test]
fn deleting_the_row_with_a_comments_reference_deletes_the_comment() {
    let (document, comments) = edit(
        false,
        json!([{ "type": "delete_table_row", "table_order_index": 0, "row_index": 1 }]),
    );
    assert!(!mentions(&document, 0), "{document}");
    assert!(!mentions(&comments, 0), "{comments}");
    // The comment in another row stays.
    assert!(mentions(&document, 1) && mentions(&comments, 1));
    assert!(!document.contains("a2"));
}

#[test]
fn deleting_the_table_deletes_the_comments_it_holds_the_references_of() {
    let (document, comments) = edit(
        false,
        json!([{ "type": "delete_table", "table_order_index": 0 }]),
    );
    assert!(
        !mentions(&document, 0) && !mentions(&document, 1),
        "{document}"
    );
    assert!(
        !mentions(&comments, 0) && !mentions(&comments, 1),
        "{comments}"
    );
    assert!(document.contains("before") && document.contains("after"));
}

#[test]
fn deleting_from_body_text_into_the_row_deletes_the_comment() {
    // "be|fore" to a2: rows 1 and 2 go.
    let (document, comments) = edit(
        false,
        json!([{
            "type": "replace_range", "start_paragraph": 0, "start_offset": 2,
            "end_paragraph": 3, "end_offset": 1, "text": "",
        }]),
    );
    assert!(!mentions(&document, 0), "{document}");
    assert!(!mentions(&comments, 0), "{comments}");
    assert!(mentions(&comments, 1));
}

#[test]
fn a_tracked_row_deletion_keeps_the_comment_until_it_is_accepted() {
    let (document, comments) = edit(
        true,
        json!([{ "type": "delete_table_row", "table_order_index": 0, "row_index": 1 }]),
    );
    assert!(mentions(&document, 0) && mentions(&comments, 0));
}
