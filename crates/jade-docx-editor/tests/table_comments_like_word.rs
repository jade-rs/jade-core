//! #1338: deleting the table rows or the table that hold a comment's
//! reference mark deletes the comment, as Word does, rather than leaving it
//! in `comments.xml` with its range start orphaned before the table. Each
//! edit is checked live and after reopening, and undo and redo must give
//! back the document and comment parts byte for byte.

use std::io::Write;

use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

mod common;

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" xmlns:w16cid="http://schemas.microsoft.com/office/word/2016/wordml/cid""#;

/// The comment parts besides `word/comments.xml`, each keyed by the
/// comments' paragraph ids.
const SIDE_PARTS: [&str; 2] = ["word/commentsExtended.xml", "word/commentsIds.xml"];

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
    // Comment 2 is in the comment parts only when the body marks it.
    let late = body.contains(r#"w:id="2""#);
    let pick = |xml: &'static str| if late { xml } else { "" };
    let late_extended = pick(r#"<w15:commentEx w15:paraId="00000A02" w15:done="0"/>"#);
    let late_id =
        pick(r#"<w16cid:commentId w16cid:paraId="00000A02" w16cid:durableId="33333333"/>"#);
    let late = pick(
        r#"<w:comment w:id="2" w:author="R" w:initials="R"><w:p w14:paraId="00000A02"><w:r><w:t>late</w:t></w:r></w:p></w:comment>"#,
    );
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {}><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:body></w:document>"#,
        common::NAMESPACES
    );
    let comments = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments {W}><w:comment w:id="0" w:author="R" w:initials="R"><w:p w14:paraId="00000A00"><w:r><w:t>across</w:t></w:r></w:p></w:comment><w:comment w:id="1" w:author="R" w:initials="R"><w:p w14:paraId="00000A01"><w:r><w:t>inside</w:t></w:r></w:p></w:comment>{late}</w:comments>"#
    );
    let extended = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w15:commentsEx {W}><w15:commentEx w15:paraId="00000A00" w15:done="0"/><w15:commentEx w15:paraId="00000A01" w15:done="0"/>{late_extended}</w15:commentsEx>"#
    );
    let ids = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w16cid:commentsIds {W}><w16cid:commentId w16cid:paraId="00000A00" w16cid:durableId="11111111"/><w16cid:commentId w16cid:paraId="00000A01" w16cid:durableId="22222222"/>{late_id}</w16cid:commentsIds>"#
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
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/><Override PartName="/word/commentsExtended.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml"/><Override PartName="/word/commentsIds.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsIds+xml"/></Types>"#,
        );
        file(
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        );
        file("word/document.xml", document.as_bytes());
        file(
            "word/_rels/document.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/><Relationship Id="rId6" Type="http://schemas.microsoft.com/office/2011/relationships/commentsExtended" Target="commentsExtended.xml"/><Relationship Id="rId7" Type="http://schemas.microsoft.com/office/2016/09/relationships/commentsIds" Target="commentsIds.xml"/></Relationships>"#,
        );
        file("word/comments.xml", comments.as_bytes());
        file(SIDE_PARTS[0], extended.as_bytes());
        file(SIDE_PARTS[1], ids.as_bytes());
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

/// The saved parts: the document, the comments, and the comments' side
/// parts (empty when the package has none).
#[derive(Debug, PartialEq)]
struct Parts {
    document: String,
    comments: String,
    side: Vec<String>,
}

impl Parts {
    /// Whether comment `id` is gone from every part: no marker of it in the
    /// document, no entry for it in the comments or their side parts.
    fn lost(&self, id: u32) -> bool {
        let para_id = format!("00000A0{id}");
        !mentions(&self.document, id)
            && !mentions(&self.comments, id)
            && self.side.iter().all(|part| !part.contains(&para_id))
    }

    /// Whether comment `id` is in every part.
    fn kept(&self, id: u32) -> bool {
        let para_id = format!("00000A0{id}");
        mentions(&self.document, id)
            && mentions(&self.comments, id)
            && self.side.iter().all(|part| part.contains(&para_id))
    }
}

fn parts(document: &WordDocument) -> Parts {
    let bytes = document.export_docx().unwrap();
    let side = SIDE_PARTS
        .iter()
        .map(|name| {
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes[..])).unwrap();
            let mut text = String::new();
            if let Ok(mut file) = archive.by_name(name) {
                std::io::Read::read_to_string(&mut file, &mut text).unwrap();
            }
            text
        })
        .collect();
    Parts {
        document: common::part(&bytes, "word/document.xml"),
        comments: common::part(&bytes, "word/comments.xml"),
        side,
    }
}

/// Runs `commands`, checks every part after reopening and undo and redo
/// byte for byte, and returns the saved parts.
fn edit(tracked: bool, commands: Value) -> Parts {
    edit_body(&body(), tracked, commands)
}

/// [`edit`] on `body`.
fn edit_body(body: &str, tracked: bool, commands: Value) -> Parts {
    let mut document = common::load(&package(body));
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

/// Whether `xml` holds a marker of comment `id` (a document part) or the
/// comment itself (the comments part).
fn mentions(xml: &str, id: u32) -> bool {
    [
        "commentRangeStart",
        "commentRangeEnd",
        "commentReference",
        "comment",
    ]
    .iter()
    .any(|tag| xml.contains(&format!(r#"<w:{tag} w:id="{id}""#)))
}

fn delete_row(row: usize) -> Value {
    json!({ "type": "delete_table_row", "table_order_index": 0, "row_index": row })
}

fn replace(from: (usize, usize), to: (usize, usize)) -> Value {
    json!({
        "type": "replace_range", "start_paragraph": from.0, "start_offset": from.1,
        "end_paragraph": to.0, "end_offset": to.1, "text": "",
    })
}

fn accept() -> Value {
    json!({ "type": "accept_revisions" })
}

#[test]
fn deleting_the_row_with_a_comments_reference_deletes_the_comment() {
    let parts = edit(false, json!([delete_row(1)]));
    assert!(parts.lost(0), "{parts:?}");
    // The comment in another row stays.
    assert!(parts.kept(1), "{parts:?}");
    assert!(!parts.document.contains("a2"));
}

#[test]
fn deleting_the_table_deletes_the_comments_it_holds_the_references_of() {
    let parts = edit(
        false,
        json!([{ "type": "delete_table", "table_order_index": 0 }]),
    );
    assert!(parts.lost(0) && parts.lost(1), "{parts:?}");
    assert!(parts.document.contains("before") && parts.document.contains("after"));
}

#[test]
fn deleting_from_body_text_into_the_row_deletes_the_comment() {
    // "be|fore" to a2: rows 1 and 2 go.
    let parts = edit(false, json!([replace((0, 2), (3, 1))]));
    assert!(parts.lost(0), "{parts:?}");
    assert!(parts.kept(1), "{parts:?}");
}

#[test]
fn a_tracked_row_deletion_keeps_the_comment_until_it_is_accepted() {
    let parts = edit(true, json!([delete_row(1)]));
    assert!(parts.kept(0) && parts.kept(1), "{parts:?}");

    // Accepting the deletion takes the row, and the comment with its mark.
    let parts = edit(true, json!([delete_row(1), accept()]));
    assert!(parts.lost(0), "{parts:?}");
    assert!(parts.kept(1), "{parts:?}");
    assert!(!parts.document.contains("a2"), "{}", parts.document);
}

#[test]
fn accepting_a_tracked_deletion_from_body_text_into_the_row_deletes_the_comment() {
    let parts = edit(true, json!([replace((0, 2), (3, 1)), accept()]));
    assert!(parts.lost(0), "{parts:?}");
    assert!(parts.kept(1), "{parts:?}");
    assert!(!parts.document.contains("a2") && !parts.document.contains("fore"));
}

#[test]
fn rejecting_a_tracked_row_deletion_keeps_the_comment() {
    let parts = edit(true, json!([delete_row(1), { "type": "reject_revisions" }]));
    assert!(parts.kept(0) && parts.kept(1), "{parts:?}");
}

#[test]
fn emptying_cells_deletes_the_comments_whose_references_they_hold() {
    // a2:b3 holds the reference marks of both comments.
    let parts = edit(false, json!([replace((3, 1), (6, 1))]));
    assert!(parts.lost(0) && parts.lost(1), "{parts:?}");
    assert!(parts.document.contains("before") && parts.document.contains("b1"));

    // a1:b1 holds neither.
    let parts = edit(false, json!([replace((1, 1), (2, 1))]));
    assert!(parts.kept(0) && parts.kept(1), "{parts:?}");
}

#[test]
fn a_tracked_cell_deletion_keeps_the_comments() {
    let parts = edit(true, json!([replace((3, 1), (6, 1))]));
    assert!(parts.kept(0) && parts.kept(1), "{parts:?}");
}

/// [`body`], with comment 2 starting in a3 and ending, with its reference,
/// at the end of "after".
fn body_with_late_comment() -> String {
    body()
        .replacen(
            "<w:r><w:t>a3</w:t></w:r>",
            r#"<w:commentRangeStart w:id="2"/><w:r><w:t>a3</w:t></w:r>"#,
            1,
        )
        .replacen(
            "<w:r><w:t>after</w:t></w:r>",
            r#"<w:r><w:t>after</w:t></w:r><w:commentRangeEnd w:id="2"/><w:r><w:commentReference w:id="2"/></w:r>"#,
            1,
        )
}

/// The text of the paragraph comment 2 starts in, from its start marker.
fn late_start(document: &str) -> String {
    let marker = r#"<w:commentRangeStart w:id="2"/>"#;
    assert_eq!(document.matches(marker).count(), 1, "{document}");
    let (before, rest) = document.split_once(marker).unwrap();
    let (_, own) = before.rsplit_once("<w:p").unwrap();
    assert!(!own.contains("<w:t>"), "the start is not first: {document}");
    let (paragraph, _) = rest.split_once("</w:p>").unwrap();
    paragraph
        .split("<w:t>")
        .skip(1)
        .map(|piece| &piece[..piece.find('<').unwrap()])
        .collect()
}

#[test]
fn deleting_the_row_with_only_a_comments_start_moves_the_start_to_what_follows() {
    // The row with a3 goes: the start moves to "after", where the end and
    // the reference are.
    for (tracked, commands) in [
        (false, json!([delete_row(2)])),
        (true, json!([delete_row(2), accept()])),
    ] {
        let parts = edit_body(&body_with_late_comment(), tracked, commands);
        assert!(parts.kept(2), "{parts:?}");
        assert_eq!(late_start(&parts.document), "after");
    }
    // The middle row goes when comment 2 starts there: its start moves to a3.
    let body = body_with_late_comment()
        .replacen(r#"<w:commentRangeStart w:id="2"/>"#, "", 1)
        .replacen(
            "<w:r><w:t>b2</w:t></w:r>",
            r#"<w:commentRangeStart w:id="2"/><w:r><w:t>b2</w:t></w:r>"#,
            1,
        );
    let parts = edit_body(&body, false, json!([delete_row(1)]));
    // Comment 0's reference went with the row; comment 2 stays.
    assert!(parts.lost(0) && parts.kept(2), "{parts:?}");
    assert_eq!(late_start(&parts.document), "a3");
}

#[test]
fn deleting_from_a_row_end_through_the_row_with_a_comments_start_moves_the_start() {
    // b2| to af|ter: the last row and "af" go; the start moves to "ter".
    for (tracked, commands) in [
        (false, json!([replace((4, 2), (7, 2))])),
        (true, json!([replace((4, 2), (7, 2)), accept()])),
    ] {
        let parts = edit_body(&body_with_late_comment(), tracked, commands);
        assert!(parts.kept(2), "{parts:?}");
        assert_eq!(late_start(&parts.document), "ter");
    }
}
