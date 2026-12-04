//! #1153: Enter next to items that take up no model text — a picture, a note
//! reference mark, a comment reference — splits where the caret is drawn,
//! as Word does.

use std::io::Write;

use jade_docx_editor::commands::insert_paragraph_break::{
    InsertParagraphBreakCommand, InsertParagraphBreaksCommand,
};
use jade_docx_editor::commands::Command;
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use serde_json::json;

mod common;

const OBJECT: char = '\u{fffc}';

const PICTURE: &str = r#"<w:r><w:drawing><wp:inline><wp:extent cx="190500" cy="95250"/><wp:docPr id="7" name="Picture 7"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="7" name="Picture 7"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId10"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="190500" cy="95250"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;

const NOTE_MARK: &str = r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#;

const COMMENT_REFERENCE: &str = r#"<w:r><w:commentReference w:id="0"/></w:r>"#;

/// A package whose body is `body` (then "After"), with a picture as `rId10`,
/// a Heading1 style whose `w:next` is Normal, footnote 1 and comment 0.
fn package(body: &str) -> Vec<u8> {
    let ns = common::NAMESPACES;
    let w = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {ns}><w:body>{body}<w:p><w:r><w:t>After</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles {w}><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/></w:rPr></w:style></w:styles>"#
    );
    let footnotes = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:footnotes {w}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote><w:footnote w:id="1"><w:p><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> Note</w:t></w:r></w:p></w:footnote></w:footnotes>"#
    );
    let comments = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments {w}><w:comment w:id="0" w:author="A" w:date="2026-01-01T00:00:00Z" w:initials="A"><w:p><w:r><w:t>Comment</w:t></w:r></w:p></w:comment></w:comments>"#
    );
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/><Relationship Id="rId10" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#;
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
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/><Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/></Types>"#,
        );
        file(
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        );
        file("word/document.xml", document.as_bytes());
        file("word/styles.xml", styles.as_bytes());
        file("word/footnotes.xml", footnotes.as_bytes());
        file("word/comments.xml", comments.as_bytes());
        file("word/_rels/document.xml.rels", rels.as_bytes());
        file("word/media/image1.png", &common::png());
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

fn reload(document: &WordDocument) -> WordDocument {
    common::load(&document.export_docx().unwrap())
}

fn start_tracking(session: &mut common::Session) {
    let request: HeadlessEditRequest = serde_json::from_value(json!({ "commands": [
        { "type": "start_change_tracking", "author": "A" }
    ] }))
    .unwrap();
    apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        None,
        &request,
    )
    .unwrap();
}

/// The body's `w:p` elements in `xml`.
fn body_paragraphs(xml: &str) -> Vec<&str> {
    let body = &xml[xml.find("<w:body>").unwrap() + "<w:body>".len()..];
    let mut paragraphs = Vec::new();
    let mut rest = body;
    while let Some(start) = ["<w:p>", "<w:p ", "<w:p/>"]
        .iter()
        .filter_map(|tag| rest.find(tag))
        .min()
    {
        let tag_end = start + rest[start..].find('>').unwrap();
        let end = if rest.as_bytes()[tag_end - 1] == b'/' {
            tag_end + 1
        } else {
            start + rest[start..].find("</w:p>").unwrap() + "</w:p>".len()
        };
        paragraphs.push(&rest[start..end]);
        rest = &rest[end..];
    }
    paragraphs
}

/// The first body paragraph whose rendered text starts with `prefix`.
fn paragraph_starting(document: &WordDocument, prefix: &str) -> usize {
    (0..document.paragraph_count())
        .find(|&index| {
            document.is_body_paragraph_surface(index)
                && document.rendered_paragraph_text(index).starts_with(prefix)
        })
        .unwrap_or_else(|| panic!("a paragraph starting {prefix:?}"))
}

/// The `w:id`s of the tracked changes in `xml`, each once.
fn assert_distinct_revision_ids(xml: &str, case: &str) {
    let mut ids = Vec::new();
    for tag in ["<w:ins ", "<w:del "] {
        for (at, _) in xml.match_indices(tag) {
            let element = &xml[at..at + xml[at..].find('>').unwrap()];
            let id_at = element.find(r#"w:id=""#).unwrap() + 6;
            ids.push(element[id_at..id_at + element[id_at..].find('"').unwrap()].to_owned());
        }
    }
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(
        unique.len(),
        ids.len(),
        "{case}: revision ids {ids:?}: {xml}"
    );
}

/// Presses Enter (the batched command when `batched`) at rendered
/// `offset` of `paragraph`, checks the caret is at the start of the next
/// paragraph, that undo and redo give the XML back byte for byte, and
/// returns the XML after the split.
fn enter(
    session: &mut common::Session,
    paragraph: usize,
    offset: usize,
    batched: bool,
    case: &str,
) -> String {
    let before = session.xml();
    let at = SelectionRange::collapsed(TextPosition::new(paragraph, offset));
    session.selection = Some(at);
    let command: Box<dyn Command> = if batched {
        Box::new(InsertParagraphBreaksCommand::new(at, 1))
    } else {
        Box::new(InsertParagraphBreakCommand::new(at))
    };
    session.run(command);
    let caret = session.selection.unwrap();
    assert!(caret.is_collapsed(), "{case}");
    // The new paragraph is the next one of the body: a note's paragraphs
    // are listed after the paragraph that references it.
    let next = (paragraph + 1..session.document.paragraph_count())
        .find(|&index| session.document.is_body_paragraph_surface(index));
    assert_eq!(
        (Some(caret.focus.paragraph), caret.focus.offset),
        (next, 0),
        "{case}: the caret starts the new paragraph"
    );
    let after = session.xml();
    session.undo();
    assert_eq!(session.xml(), before, "{case}: undo");
    session.redo();
    assert_eq!(session.xml(), after, "{case}: redo");
    after
}

/// #1153 (1): with the caret between a note's reference mark and a picture
/// ("AB¹|🖼CD"), Enter leaves the mark in the first paragraph and moves the
/// picture down ("AB¹" / "🖼CD"). With the caret after the picture
/// ("AB¹🖼|CD") both stay.
#[test]
fn enter_between_a_note_mark_and_a_picture_moves_the_picture_down() {
    let body =
        format!("<w:p><w:r><w:t>AB</w:t></w:r>{NOTE_MARK}{PICTURE}<w:r><w:t>CD</w:t></w:r></w:p>");
    for tracked in [false, true] {
        for picture_first in [false, true] {
            let case = format!("tracked={tracked} picture_first={picture_first}");
            let mut session = common::Session::new(common::load(&package(&body)));
            if tracked {
                start_tracking(&mut session);
            }
            let paragraph = paragraph_starting(&session.document, "AB");
            let shown = session.document.rendered_paragraph_text(paragraph);
            let object = shown.find(OBJECT).unwrap();
            let offset = if picture_first {
                object + OBJECT.len_utf8()
            } else {
                object
            };
            let saved = enter(&mut session, paragraph, offset, false, &case);
            assert_distinct_revision_ids(&saved, &case);
            for xml in [
                saved.clone(),
                common::document_xml(&reload(&session.document)),
            ] {
                let paragraphs = body_paragraphs(&xml);
                assert_eq!(paragraphs.len(), 3, "{case}: {xml}");
                assert!(
                    paragraphs[0].contains("<w:footnoteReference "),
                    "{case}: {xml}"
                );
                assert_eq!(
                    paragraphs[0].contains("<w:drawing>"),
                    picture_first,
                    "{case}: {xml}"
                );
                assert_eq!(
                    paragraphs[1].contains("<w:drawing>"),
                    !picture_first,
                    "{case}: {xml}"
                );
                assert!(paragraphs[1].contains(">CD</w:t>"), "{case}: {xml}");
            }
            let reloaded = reload(&session.document);
            let first = paragraph_starting(&reloaded, "AB");
            let second = (first + 1..reloaded.paragraph_count())
                .find(|&index| reloaded.is_body_paragraph_surface(index))
                .map(|index| reloaded.rendered_paragraph_text(index))
                .unwrap();
            assert_eq!(second.starts_with(OBJECT), !picture_first, "{case}");
            assert!(second.ends_with("CD"), "{case}: {second:?}");
        }
    }
}

/// #1153 (2): Enter at the end of a heading starts its style's `w:next`
/// paragraph, but with the caret before a picture that ends the heading
/// ("Heading|🖼") the caret is not at the end: the new paragraph, which
/// gets the picture, stays a heading, as Word does. After the picture it is
/// at the end again.
#[test]
fn enter_before_a_trailing_picture_keeps_the_heading_style() {
    let body = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Heading</w:t></w:r>{PICTURE}</w:p>"#
    );
    for batched in [false, true] {
        for tracked in [false, true] {
            for after_picture in [false, true] {
                let case =
                    format!("batched={batched} tracked={tracked} after_picture={after_picture}");
                let mut session = common::Session::new(common::load(&package(&body)));
                if tracked {
                    start_tracking(&mut session);
                }
                let paragraph = paragraph_starting(&session.document, "Heading");
                let offset = "Heading".len() + if after_picture { OBJECT.len_utf8() } else { 0 };
                let saved = enter(&mut session, paragraph, offset, batched, &case);
                assert_distinct_revision_ids(&saved, &case);
                let style = if after_picture { "Normal" } else { "Heading1" };
                let reloaded = reload(&session.document);
                for document in [&session.document, &reloaded] {
                    let style_of = |index: usize| {
                        document
                            .paragraph(index)
                            .and_then(|paragraph| paragraph.properties.as_ref())
                            .and_then(|props| props.style.as_deref().map(str::to_owned))
                    };
                    assert_eq!(style_of(paragraph).as_deref(), Some("Heading1"), "{case}");
                    assert_eq!(style_of(paragraph + 1).as_deref(), Some(style), "{case}");
                    assert_eq!(
                        document
                            .rendered_paragraph_text(paragraph + 1)
                            .contains(OBJECT),
                        !after_picture,
                        "{case}"
                    );
                }
                let paragraphs = body_paragraphs(&saved);
                assert!(
                    paragraphs[1].contains(&format!(r#"<w:pStyle w:val="{style}"/>"#)),
                    "{case}: {saved}"
                );
            }
        }
    }
}

/// #1153 (3): Enter right after the item a comment's range ends with keeps
/// the comment's reference next to its range end in the first paragraph,
/// as Word does: after a picture ("AB🖼]※|CD") and after text ("AB]※|CD"),
/// and at the end of the paragraph ("AB🖼]※|").
#[test]
fn enter_after_a_comment_range_end_keeps_the_reference_with_it() {
    for picture in [false, true] {
        for after in ["CD", ""] {
            for tracked in [false, true] {
                let case = format!("picture={picture} after={after:?} tracked={tracked}");
                let last = if picture { PICTURE } else { "" };
                let after_run = if after.is_empty() {
                    String::new()
                } else {
                    format!("<w:r><w:t>{after}</w:t></w:r>")
                };
                let body = format!(
                    r#"<w:p><w:r><w:t>A</w:t></w:r><w:commentRangeStart w:id="0"/><w:r><w:t>B</w:t></w:r>{last}<w:commentRangeEnd w:id="0"/>{COMMENT_REFERENCE}{after_run}</w:p>"#
                );
                let mut session = common::Session::new(common::load(&package(&body)));
                if tracked {
                    start_tracking(&mut session);
                }
                let paragraph = paragraph_starting(&session.document, "AB");
                let offset = "AB".len() + if picture { OBJECT.len_utf8() } else { 0 };
                let saved = enter(&mut session, paragraph, offset, false, &case);
                assert_distinct_revision_ids(&saved, &case);
                for xml in [
                    saved.clone(),
                    common::document_xml(&reload(&session.document)),
                ] {
                    let paragraphs = body_paragraphs(&xml);
                    assert_eq!(paragraphs.len(), 3, "{case}: {xml}");
                    let first = paragraphs[0];
                    for marker in [
                        "<w:commentRangeStart ",
                        "<w:commentRangeEnd ",
                        "<w:commentReference ",
                    ] {
                        assert_eq!(first.matches(marker).count(), 1, "{case} {marker}: {xml}");
                        assert_eq!(xml.matches(marker).count(), 1, "{case} {marker}: {xml}");
                    }
                    assert!(
                        first.find("<w:commentRangeEnd ").unwrap()
                            < first.find("<w:commentReference ").unwrap(),
                        "{case}: {xml}"
                    );
                    assert_eq!(first.contains("<w:drawing>"), picture, "{case}: {xml}");
                    assert!(!paragraphs[1].contains("w:comment"), "{case}: {xml}");
                    assert_eq!(
                        paragraphs[1].contains(">CD</w:t>"),
                        !after.is_empty(),
                        "{case}: {xml}"
                    );
                }
            }
        }
    }
}

/// Enter before the picture a comment's range holds ("AB|[🖼]※CD") moves
/// the whole range, its reference with it, to the new paragraph.
#[test]
fn enter_before_a_commented_picture_moves_the_comment_with_it() {
    let body = format!(
        r#"<w:p><w:r><w:t>AB</w:t></w:r><w:commentRangeStart w:id="0"/>{PICTURE}<w:commentRangeEnd w:id="0"/>{COMMENT_REFERENCE}<w:r><w:t>CD</w:t></w:r></w:p>"#
    );
    for (offset, moved) in [(2, true), (2 + OBJECT.len_utf8(), false)] {
        let case = format!("at {offset}");
        let mut session = common::Session::new(common::load(&package(&body)));
        let paragraph = paragraph_starting(&session.document, "AB");
        let saved = enter(&mut session, paragraph, offset, false, &case);
        for xml in [
            saved.clone(),
            common::document_xml(&reload(&session.document)),
        ] {
            let paragraphs = body_paragraphs(&xml);
            let holder = paragraphs[usize::from(moved)];
            for marker in [
                "<w:commentRangeStart ",
                "<w:drawing>",
                "<w:commentRangeEnd ",
                "<w:commentReference ",
            ] {
                assert_eq!(holder.matches(marker).count(), 1, "{case} {marker}: {xml}");
                assert_eq!(xml.matches(marker).count(), 1, "{case} {marker}: {xml}");
            }
        }
    }
}

/// Enter with the caret right after a note's reference mark that follows a
/// picture ("AB🖼¹|CD") leaves both in the first paragraph, as after a mark
/// alone ("AB¹|CD"); between the picture and the mark ("AB🖼|¹CD") the mark
/// goes down. At the end of the paragraph too, in the body and in a table
/// cell.
#[test]
fn enter_after_a_note_mark_that_follows_a_picture_keeps_both() {
    for cell in [false, true] {
        for after in ["CD", ""] {
            for tracked in [false, true] {
                for after_mark in [true, false] {
                    let case = format!(
                        "cell={cell} after={after:?} tracked={tracked} after_mark={after_mark}"
                    );
                    let after_run = if after.is_empty() {
                        String::new()
                    } else {
                        format!("<w:r><w:t>{after}</w:t></w:r>")
                    };
                    let paragraph = format!(
                        "<w:p><w:r><w:t>AB</w:t></w:r>{PICTURE}{NOTE_MARK}{after_run}</w:p>"
                    );
                    let body = if cell {
                        format!(
                            r#"<w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc>{paragraph}</w:tc></w:tr></w:tbl>"#
                        )
                    } else {
                        paragraph
                    };
                    let mut session = common::Session::new(common::load(&package(&body)));
                    if tracked {
                        start_tracking(&mut session);
                    }
                    let paragraph = paragraph_starting(&session.document, "AB");
                    let shown = session.document.rendered_paragraph_text(paragraph);
                    let object_end = shown.find(OBJECT).unwrap() + OBJECT.len_utf8();
                    let offset = if after_mark {
                        object_end + "1".len()
                    } else {
                        object_end
                    };
                    assert_eq!(&shown[object_end..], format!("1{after}"), "{case}");
                    let saved = enter(&mut session, paragraph, offset, false, &case);
                    assert_distinct_revision_ids(&saved, &case);
                    for xml in [
                        saved.clone(),
                        common::document_xml(&reload(&session.document)),
                    ] {
                        let paragraphs = body_paragraphs(&xml);
                        assert_eq!(paragraphs.len(), 3, "{case}: {xml}");
                        assert!(paragraphs[0].contains("<w:drawing>"), "{case}: {xml}");
                        assert!(!paragraphs[1].contains("<w:drawing>"), "{case}: {xml}");
                        assert_eq!(
                            paragraphs[0].contains("<w:footnoteReference "),
                            after_mark,
                            "{case}: {xml}"
                        );
                        assert_eq!(
                            paragraphs[1].contains("<w:footnoteReference "),
                            !after_mark,
                            "{case}: {xml}"
                        );
                        assert_eq!(
                            paragraphs[1].contains(">CD</w:t>"),
                            !after.is_empty(),
                            "{case}: {xml}"
                        );
                    }
                }
            }
        }
    }
}

/// What sits between the picture and the note mark in
/// [`enter_beside_a_picture_and_a_note_mark_with_runs_between`].
#[derive(Clone, Copy, Debug)]
enum Between {
    /// The picture is a comment's whole range; its reference follows.
    Comment,
    /// An XE entry: a field with no result.
    IndexEntry,
}

/// Enter right after a note mark that follows a picture, with a comment's
/// reference or an XE field between them ("AB🖼※¹|CD"), keeps all of it in
/// the first paragraph, as after the mark alone; between the picture and
/// the rest ("AB🖼|※¹CD") the mark goes down, and a comment's reference
/// stays with its range end. Body and table cell, tracked and untracked.
#[test]
fn enter_beside_a_picture_and_a_note_mark_with_runs_between() {
    const XE: &str = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> XE "Entry" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    for between in [Between::IndexEntry, Between::Comment] {
        for cell in [false, true] {
            for tracked in [false, true] {
                for after_mark in [true, false] {
                    let case = format!(
                        "{between:?} cell={cell} tracked={tracked} after_mark={after_mark}"
                    );
                    let (picture, marker) = match between {
                        Between::Comment => (
                            format!(
                                r#"<w:commentRangeStart w:id="0"/>{PICTURE}<w:commentRangeEnd w:id="0"/>{COMMENT_REFERENCE}"#
                            ),
                            "<w:commentReference ",
                        ),
                        Between::IndexEntry => (format!("{PICTURE}{XE}"), "<w:instrText"),
                    };
                    let paragraph = format!(
                        "<w:p><w:r><w:t>AB</w:t></w:r>{picture}{NOTE_MARK}<w:r><w:t>CD</w:t></w:r></w:p>"
                    );
                    let body = if cell {
                        format!(
                            r#"<w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc>{paragraph}</w:tc></w:tr></w:tbl>"#
                        )
                    } else {
                        paragraph
                    };
                    let mut session = common::Session::new(common::load(&package(&body)));
                    if tracked {
                        start_tracking(&mut session);
                    }
                    let paragraph = paragraph_starting(&session.document, "AB");
                    let shown = session.document.rendered_paragraph_text(paragraph);
                    let object_end = shown.find(OBJECT).unwrap() + OBJECT.len_utf8();
                    let mark = object_end + shown[object_end..].find('1').unwrap();
                    assert!(shown.ends_with("1CD"), "{case}: {shown:?}");
                    let offset = if after_mark { mark + 1 } else { object_end };
                    let saved = enter(&mut session, paragraph, offset, false, &case);
                    assert_distinct_revision_ids(&saved, &case);
                    for xml in [
                        saved.clone(),
                        common::document_xml(&reload(&session.document)),
                    ] {
                        let paragraphs = body_paragraphs(&xml);
                        assert_eq!(paragraphs.len(), 3, "{case}: {xml}");
                        let (first, second) = (paragraphs[0], paragraphs[1]);
                        assert!(first.contains("<w:drawing>"), "{case}: {xml}");
                        assert!(second.contains(">CD</w:t>"), "{case}: {xml}");
                        assert_eq!(
                            first.contains("<w:footnoteReference "),
                            after_mark,
                            "{case}: {xml}"
                        );
                        assert_eq!(
                            second.contains("<w:footnoteReference "),
                            !after_mark,
                            "{case}: {xml}"
                        );
                        assert_eq!(xml.matches(marker).count(), 1, "{case}: {xml}");
                        if after_mark || matches!(between, Between::Comment) {
                            assert!(first.contains(marker), "{case}: {xml}");
                        }
                        if matches!(between, Between::Comment) {
                            assert!(first.contains("<w:commentRangeEnd "), "{case}: {xml}");
                        }
                    }
                }
            }
        }
    }
}
