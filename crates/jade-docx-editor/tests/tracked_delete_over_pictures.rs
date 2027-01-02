//! #1347: with changes tracked, deleting a range of text that holds a
//! picture, shape or text box puts the object's run into the same deletion
//! as the text, as Word does. The object stays, with the parts it refers to,
//! until the deletion is accepted; rejecting it gives everything back. An
//! object the author inserted with changes tracked goes outright, as own
//! inserted text does.

use jade_docx_editor::commands::delete_text::{DeleteDirection, DeleteTextCommand};
use jade_docx_editor::document::RevisionKind;
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::{RevisionSession, WordDocument};
use jade_docx_headless_api::HeadlessEditRequest;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use std::io::{Cursor, Read};

mod common;

const AUTHOR: &str = "Me";
const DATE: &str = "2026-12-05T00:00:00Z";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const PICTURE_FIELD_PARAGRAPH: usize = 4;

fn graphic(id: u32, embed: &str) -> String {
    format!(
        r#"<wp:docPr id="{id}" name="Picture {id}"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="Picture {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{embed}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="457200" cy="304800"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>"#
    )
}

fn inline_picture(id: u32, embed: &str) -> String {
    format!(
        r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="457200" cy="304800"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{}</wp:inline></w:drawing></w:r>"#,
        graphic(id, embed)
    )
}

fn floating_picture(id: u32, embed: &str) -> String {
    format!(
        r#"<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251661312" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="457200" cy="304800"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/>{}</wp:anchor></w:drawing></w:r>"#,
        graphic(id, embed)
    )
}

/// A text box as Word 2010+ saves one, with its VML copy.
fn text_box() -> String {
    r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251662336" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>3200400</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/><wp:docPr id="9" name="Text Box 9"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FFFF00"/></a:solidFill></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:rect xmlns:v="urn:schemas-microsoft-com:vml" id="Text Box 9" style="position:absolute;margin-left:252pt;width:72pt;height:36pt;z-index:251662336" fillcolor="yellow"><v:textbox><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></v:textbox></v:rect></w:pict></mc:Fallback></mc:AlternateContent></w:r>"#.to_string()
}

fn text(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

/// One paragraph per case, each with an object inside the text a case
/// deletes:
/// 0. an inline picture between words;
/// 1. a floating picture anchored at the paragraph's start;
/// 2. a text box (with its VML copy) anchored between words;
/// 3. an inline picture inside a hyperlink;
/// 4. an inline picture in a field's result;
/// 5. an inline picture the author inserted with changes tracked.
fn seed() -> Vec<u8> {
    let body = [
        format!(
            "<w:p>{}{}{}</w:p>",
            text("Alpha "),
            inline_picture(1, "rId10"),
            text(" beta")
        ),
        format!(
            "<w:p>{}{}</w:p>",
            floating_picture(2, "rId11"),
            text("Float text here")
        ),
        format!("<w:p>{}{}{}</w:p>", text("Box "), text_box(), text("here")),
        format!(
            r#"<w:p>{}<w:hyperlink w:anchor="target">{}{}</w:hyperlink>{}</w:p>"#,
            text("Link "),
            inline_picture(3, "rId12"),
            text("go"),
            text(" end")
        ),
        format!(
            r#"<w:p>{}<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> INCLUDEPICTURE "pic.png" \d </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r>{}</w:p>"#,
            text("Field "),
            inline_picture(4, "rId13"),
            text(" after")
        ),
        format!(
            r#"<w:p>{}<w:ins w:id="50" w:author="{AUTHOR}" w:date="2026-01-01T00:00:00Z">{}</w:ins>{}</w:p>"#,
            text("Own "),
            inline_picture(5, "rId14"),
            text(" end")
        ),
        r#"<w:p><w:bookmarkStart w:id="0" w:name="target"/><w:r><w:t>Target</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#.to_string(),
    ]
    .concat();
    common::package(
        &body,
        &[
            ("a.png", common::png()),
            ("b.png", common::png()),
            ("c.png", common::png()),
            ("d.png", common::png()),
            ("e.png", common::png()),
        ],
    )
}

fn tracking(bytes: &[u8]) -> WordDocument {
    let mut document = common::load(bytes);
    document.set_revision_session(Some(RevisionSession {
        author: Some(AUTHOR.into()),
        date: Some(DATE.into()),
        date_utc: None,
    }));
    document
}

fn export(document: &WordDocument) -> Vec<u8> {
    document.export_docx().expect("export")
}

fn document_xml(bytes: &[u8]) -> String {
    common::part(bytes, "word/document.xml")
}

/// The model's paragraph for body paragraph `index`: a text box's own
/// paragraphs come between the body's.
fn surface(document: &WordDocument, index: usize) -> usize {
    (0..document.paragraph_count())
        .filter(|&surface| document.is_body_paragraph_surface(surface))
        .nth(index)
        .unwrap()
}

/// Body paragraph `index`'s objects, each with its deletion id, if marked
/// deleted.
fn objects(document: &WordDocument, index: usize) -> Vec<Option<String>> {
    document
        .paragraph(surface(document, index))
        .unwrap()
        .runs
        .iter()
        .filter(|run| run.image.is_some() || run.text_box.is_some())
        .map(|run| {
            run.revision
                .as_ref()
                .filter(|mark| mark.kind == RevisionKind::Deleted)
                .map(|mark| mark.id.clone().unwrap_or_default())
        })
        .collect()
}

/// The ids of the deletions on body paragraph `index`'s text runs.
fn text_deletions(document: &WordDocument, index: usize) -> Vec<String> {
    document
        .paragraph(surface(document, index))
        .unwrap()
        .runs
        .iter()
        .filter(|run| !run.text.is_empty())
        .filter_map(|run| run.revision.as_ref())
        .filter(|mark| mark.kind == RevisionKind::Deleted)
        .map(|mark| mark.id.clone().unwrap_or_default())
        .collect()
}

fn body_paragraph<'a>(
    parsed: &'a roxmltree::Document<'a>,
    index: usize,
) -> roxmltree::Node<'a, 'a> {
    parsed
        .descendants()
        .find(|node| node.has_tag_name((W, "body")))
        .unwrap()
        .children()
        .filter(|node| node.has_tag_name((W, "p")))
        .nth(index)
        .unwrap()
}

/// Paragraph `index` as saved: whether each drawing (or VML copy) is inside
/// a deletion, the text still shown, the text deleted, and the deletions'
/// authors and dates.
struct Saved {
    drawings_deleted: Vec<bool>,
    drawings: Vec<String>,
    shown: String,
    deleted: String,
    authors: Vec<(String, String)>,
}

fn saved(xml: &str, index: usize) -> Saved {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    let paragraph = body_paragraph(&parsed, index);
    let in_deletion = |node: roxmltree::Node| {
        node.ancestors()
            .take_while(|ancestor| *ancestor != paragraph)
            .any(|ancestor| ancestor.has_tag_name((W, "del")))
    };
    let in_text_box = |node: roxmltree::Node| {
        node.ancestors()
            .any(|ancestor| ancestor.has_tag_name((W, "txbxContent")))
    };
    let drawings_deleted = paragraph
        .descendants()
        .filter(|node| node.has_tag_name((W, "drawing")) || node.has_tag_name((W, "pict")))
        .map(in_deletion)
        .collect();
    let drawings = paragraph
        .descendants()
        .filter(|node| node.has_tag_name((W, "drawing")) || node.has_tag_name((W, "pict")))
        .map(|node| xml[node.range()].to_string())
        .collect();
    let shown = paragraph
        .descendants()
        .filter(|node| node.has_tag_name((W, "t")) && !in_text_box(*node))
        .filter_map(|node| node.text())
        .collect();
    let deleted = paragraph
        .descendants()
        .filter(|node| node.has_tag_name((W, "delText")))
        .filter_map(|node| node.text())
        .collect();
    let authors = paragraph
        .descendants()
        .filter(|node| node.has_tag_name((W, "del")))
        .map(|node| {
            (
                node.attribute((W, "author"))
                    .unwrap_or_default()
                    .to_string(),
                node.attribute((W, "date")).unwrap_or_default().to_string(),
            )
        })
        .collect();
    Saved {
        drawings_deleted,
        drawings,
        shown,
        deleted,
        authors,
    }
}

/// Every `r:` reference in the body names a relationship of the document
/// part whose internal target is in the package.
fn assert_references_resolve(bytes: &[u8], context: &str) {
    let xml = document_xml(bytes);
    let rels = common::part(bytes, "word/_rels/document.xml.rels");
    let rels = roxmltree::Document::parse(&rels).unwrap();
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    for node in parsed.descendants() {
        for attribute in node.attributes() {
            if attribute.namespace() != Some(R) {
                continue;
            }
            let relationship = rels
                .descendants()
                .find(|rel| rel.attribute("Id") == Some(attribute.value()))
                .unwrap_or_else(|| panic!("{context}: {} is unrelated", attribute.value()));
            if relationship.attribute("TargetMode") != Some("External") {
                let target = format!("word/{}", relationship.attribute("Target").unwrap());
                let mut bytes = Vec::new();
                archive
                    .by_name(&target)
                    .unwrap_or_else(|_| panic!("{context}: {target} is missing"))
                    .read_to_end(&mut bytes)
                    .unwrap();
            }
        }
    }
}

fn decided(bytes: &[u8], accept: bool) -> Vec<u8> {
    let mut document = common::load(bytes);
    if accept {
        document.accept_revisions(None, None, None, None).unwrap();
    } else {
        document.reject_revisions(None, None, None, None).unwrap();
    }
    export(&document)
}

/// How a case deletes the range.
#[derive(Clone, Copy, Debug)]
enum How {
    /// Delete or Backspace over a selection.
    Delete,
    /// Typing over a selection with nothing (headless `replace_range`).
    Replace,
}

fn delete(session: &mut common::Session, range: SelectionRange, how: How) {
    match how {
        How::Delete => session.run(Box::new(DeleteTextCommand::new(
            range,
            DeleteDirection::Backward,
        ))),
        How::Replace => {
            let request: HeadlessEditRequest =
                serde_json::from_value(serde_json::json!({ "commands": [{
                    "type": "replace_range",
                    "start_paragraph": range.anchor.paragraph,
                    "start_offset": range.anchor.offset,
                    "end_paragraph": range.focus.paragraph,
                    "end_offset": range.focus.offset,
                    "text": "",
                }] }))
                .unwrap();
            apply_headless_commands_with_executor_to_document(
                &mut session.document,
                &mut session.executor,
                session.selection,
                &request,
            )
            .unwrap();
        }
    }
}

/// Deletes paragraph `index` from rendered offset `from` to one character
/// before its end, and checks the deletion takes the paragraph's object
/// with the text, everywhere. Returns the text left shown and deleted.
fn check(index: usize, from: usize, how: How) -> (String, String) {
    let seed = seed();
    let mut session = common::Session::new(tracking(&seed));
    let before = export(&session.document);
    let seeded = objects(&session.document, index);
    assert_eq!(seeded, [None], "paragraph {index} holds one object");
    let at = surface(&session.document, index);
    let end = session.document.rendered_paragraph_len(at) - 1;
    let range = SelectionRange::new(TextPosition::new(at, from), TextPosition::new(at, end));
    delete(&mut session, range, how);
    let after = export(&session.document);
    let context = format!("paragraph {index}, {how:?}");

    // Live: the object is in the deletion the text around it is in.
    let live = objects(&session.document, index);
    let ids = text_deletions(&session.document, index);
    assert_eq!(live.len(), 1, "{context}: the object stays");
    let object_id = live[0]
        .clone()
        .unwrap_or_else(|| panic!("{context}: the object is not marked deleted"));
    assert!(
        ids.contains(&object_id),
        "{context}: the object's deletion {object_id} is not the text's {ids:?}"
    );

    // Saved and reopened: the drawing, and its VML copy, are inside a w:del
    // of the author's, with the text. (Each deleted run is saved in a
    // `w:del` of its own, as the text's are.)
    let xml = document_xml(&after);
    let state = saved(&xml, index);
    assert!(
        !state.drawings_deleted.is_empty() && state.drawings_deleted.iter().all(|d| *d),
        "{context}: a drawing is outside the deletion: {xml}"
    );
    assert!(state
        .authors
        .iter()
        .all(|(author, date)| author == AUTHOR && date == DATE));
    assert_references_resolve(&after, &context);
    let reopened = common::load(&after);
    assert!(
        objects(&reopened, index)
            .iter()
            .all(|deleted| deleted.is_some()),
        "{context}: reopened"
    );
    let resaved = document_xml(&export(&reopened));
    assert_eq!(
        saved(&resaved, index).drawings_deleted,
        state.drawings_deleted,
        "{context}: reopened"
    );

    // Accepting takes the object with the text; rejecting gives the
    // document back as it was.
    let accepted = decided(&after, true);
    assert!(
        objects(&common::load(&accepted), index).is_empty(),
        "{context}: accepted"
    );
    assert!(
        saved(&document_xml(&accepted), index)
            .drawings_deleted
            .is_empty(),
        "{context}: accepted"
    );
    assert_references_resolve(&accepted, &format!("{context}: accepted"));
    let rejected_xml = document_xml(&decided(&after, false));
    let rejected = saved(&rejected_xml, index);
    let original = saved(&document_xml(&decided(&seed, false)), index);
    assert_eq!(rejected.drawings, original.drawings, "{context}: rejected");
    assert_eq!(rejected.shown, original.shown, "{context}: rejected");
    assert!(
        rejected.authors.is_empty() && rejected.deleted.is_empty(),
        "{context}: rejected"
    );
    if index == PICTURE_FIELD_PARAGRAPH {
        assert!(xml.contains("<w:delInstrText"), "{context}: {xml}");
        assert!(
            !document_xml(&accepted).contains("INCLUDEPICTURE"),
            "{context}: accepting leaves the picture field's instruction"
        );
        assert!(
            rejected_xml.contains("INCLUDEPICTURE") && !rejected_xml.contains("<w:delInstrText"),
            "{context}: {rejected_xml}"
        );
    }

    // Undo and redo, byte for byte.
    session.undo();
    assert!(export(&session.document) == before, "{context}: undo");
    session.redo();
    assert!(export(&session.document) == after, "{context}: redo");
    (state.shown, state.deleted)
}

#[test]
fn an_inline_picture_goes_with_the_text_around_it() {
    for how in [How::Delete, How::Replace] {
        assert_eq!(
            check(0, 2, how),
            ("Ala".into(), "pha  bet".into()),
            "{how:?}"
        );
    }
}

#[test]
fn a_floating_picture_anchored_in_the_range_goes_with_it() {
    for how in [How::Delete, How::Replace] {
        assert_eq!(
            check(1, 0, how),
            ("e".into(), "Float text her".into()),
            "{how:?}"
        );
    }
}

#[test]
fn a_text_box_and_its_vml_copy_go_with_the_text_around_them() {
    for how in [How::Delete, How::Replace] {
        assert_eq!(check(2, 1, how), ("Be".into(), "ox her".into()), "{how:?}");
    }
}

#[test]
fn a_picture_in_a_hyperlink_goes_with_it() {
    for how in [How::Delete, How::Replace] {
        let (shown, _) = check(3, 2, how);
        assert_eq!(shown, "Lid", "{how:?}");
    }
}

#[test]
fn a_picture_in_a_field_result_goes_with_it() {
    for how in [How::Delete, How::Replace] {
        let (shown, _) = check(PICTURE_FIELD_PARAGRAPH, 2, how);
        assert_eq!(shown, "Fir", "{how:?}");
    }
}

/// Word removes a picture the author inserted with changes tracked outright,
/// with own inserted text, and marks the rest of the range deleted.
#[test]
fn the_authors_own_inserted_picture_goes_outright() {
    for how in [How::Delete, How::Replace] {
        let seed = seed();
        let mut session = common::Session::new(tracking(&seed));
        let before = export(&session.document);
        let at = surface(&session.document, 5);
        let end = session.document.rendered_paragraph_len(at) - 1;
        let range = SelectionRange::new(TextPosition::new(at, 1), TextPosition::new(at, end));
        delete(&mut session, range, how);
        let after = export(&session.document);
        let xml = document_xml(&after);
        assert!(objects(&session.document, 5).is_empty(), "{how:?}: {xml}");
        let state = saved(&xml, 5);
        assert!(state.drawings_deleted.is_empty(), "{how:?}: {xml}");
        assert_eq!(
            (state.shown.as_str(), state.deleted.as_str()),
            ("Od", "wn  en"),
            "{how:?}"
        );
        assert!(!xml.contains(r#"w:id="50""#), "{how:?}: {xml}");
        assert_references_resolve(&after, "own insertion");
        assert!(objects(&common::load(&after), 5).is_empty());
        assert!(objects(&common::load(&decided(&after, false)), 5).is_empty());
        session.undo();
        assert!(export(&session.document) == before, "{how:?}: undo");
        session.redo();
        assert!(export(&session.document) == after, "{how:?}: redo");
    }
}

/// A range that ends right before an inline picture, or starts right after
/// one, leaves it alone.
#[test]
fn a_picture_at_the_edge_of_the_range_stays() {
    let mut session = common::Session::new(tracking(&seed()));
    let start = session
        .document
        .inline_object_rendered_starts(0)
        .first()
        .map(|(_, _, start)| *start)
        .unwrap();
    let object = '\u{fffc}'.len_utf8();
    for range in [
        SelectionRange::new(TextPosition::new(0, 1), TextPosition::new(0, start)),
        SelectionRange::new(
            TextPosition::new(0, start + object),
            TextPosition::new(0, start + object + 2),
        ),
    ] {
        delete(&mut session, range, How::Delete);
        assert_eq!(objects(&session.document, 0), [None], "{range:?}");
        session.undo();
    }
}

/// A floating picture where the range begins inside the text stays: the
/// deletion leaves the same objects whether changes are recorded or not.
#[test]
fn a_floating_picture_where_the_range_begins_stays() {
    let plain = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let table = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
        plain("cell")
    );
    let pictures = |document: &WordDocument| all_objects_deleted(document).len();
    for behind in ["", "after"] {
        for middle in ["", table.as_str()] {
            let host = format!(
                "<w:p>{}{}{}</w:p>",
                text("before"),
                floating_picture(1, "rId10"),
                text(behind)
            );
            let body = format!("{host}{middle}{}", plain("last"));
            let bytes = common::package(&body, &[("a.png", common::png())]);
            for how in [How::Delete, How::Replace] {
                let mut recorded = common::Session::new(tracking(&bytes));
                let last = recorded.document.paragraph_count() - 1;
                let range = at((0, "before".len()), (last, 1));
                delete(&mut recorded, range, how);
                let accepted = common::load(&decided(&export(&recorded.document), true));
                let mut unrecorded = common::Session::new(common::load(&bytes));
                delete(&mut unrecorded, range, how);
                let context = format!("{how:?} {behind:?} table: {}", !middle.is_empty());
                assert_eq!(pictures(&unrecorded.document), 1, "{context}");
                assert_eq!(pictures(&accepted), 1, "{context}");
            }
        }
    }
}

/// Rejecting a tracked deletion of text inside a link gives the text back
/// outside any `w:del`: the deletion's element stayed around the run, now
/// holding `w:t`, and the text read as deleted again once reopened.
#[test]
fn rejecting_a_deletion_inside_a_link_leaves_no_deletion() {
    let mut session = common::Session::new(tracking(&seed()));
    let at = surface(&session.document, 3);
    let end = session.document.rendered_paragraph_len(at);
    // "go", the link's text after its picture.
    let range = SelectionRange::new(
        TextPosition::new(at, end - 6),
        TextPosition::new(at, end - 4),
    );
    delete(&mut session, range, How::Delete);
    let after = export(&session.document);
    assert_eq!(saved(&document_xml(&after), 3).deleted, "go");
    let rejected = decided(&after, false);
    let state = saved(&document_xml(&rejected), 3);
    assert!(state.authors.is_empty(), "{}", document_xml(&rejected));
    assert_eq!(state.shown, "Link go end");
    let reopened = common::load(&rejected);
    assert!(text_deletions(&reopened, 3).is_empty());
}

// Ranges whose objects sit where the range has no text, objects inside
// other revisions and containers, and a selection of a picture alone.

const OTHER: &str = r#"w:author="Other" w:date="2026-01-01T00:00:00Z""#;

fn inserted_by_other(id: u32, inner: &str) -> String {
    format!(r#"<w:ins w:id="{id}" {OTHER}>{inner}</w:ins>"#)
}

fn paragraph(inner: &str) -> String {
    format!("<w:p>{inner}</w:p>")
}

fn at(start: (usize, usize), end: (usize, usize)) -> SelectionRange {
    SelectionRange::new(
        TextPosition::new(start.0, start.1),
        TextPosition::new(end.0, end.1),
    )
}

/// Each object in the body: whether a `w:del` holds it.
fn body_drawings_deleted(xml: &str) -> Vec<bool> {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    parsed
        .descendants()
        .filter(|node| node.has_tag_name((W, "drawing")))
        .map(|node| {
            node.ancestors()
                .any(|ancestor| ancestor.has_tag_name((W, "del")))
        })
        .collect()
}

/// No `w:del` sits inside another: a run is deleted once.
fn assert_no_nested_deletions(xml: &str) {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    for node in parsed
        .descendants()
        .filter(|node| node.has_tag_name((W, "del")))
    {
        assert!(
            !node
                .ancestors()
                .skip(1)
                .any(|ancestor| ancestor.has_tag_name((W, "del"))),
            "a w:del inside a w:del: {xml}"
        );
    }
}

/// Every object in the model's paragraphs, whether it is marked deleted.
fn all_objects_deleted(document: &WordDocument) -> Vec<bool> {
    (0..document.paragraph_count())
        .flat_map(|index| {
            document
                .paragraph(index)
                .unwrap()
                .runs
                .iter()
                .filter(|run| run.image.is_some() || run.text_box.is_some())
                .map(|run| run.revision.as_ref().is_some_and(|mark| mark.is_deletion()))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Deletes `range` of `body` with changes tracked, and checks every object
/// in the body is marked deleted, live and saved, without a deletion inside
/// another; that accepting takes them and rejecting gives them back; and
/// that undo and redo are byte for byte. Returns the saved document.
fn check_all_objects_deleted(body: &str, range: SelectionRange, how: How) -> Vec<u8> {
    let seed = common::package(body, &[("a.png", common::png())]);
    let mut session = common::Session::new(tracking(&seed));
    let before = export(&session.document);
    let objects = all_objects_deleted(&session.document).len();
    assert!(objects > 0);
    delete(&mut session, range, how);
    let after = export(&session.document);
    let xml = document_xml(&after);
    let context = format!("{how:?} {range:?}: {xml}");
    assert_eq!(
        all_objects_deleted(&session.document),
        vec![true; objects],
        "{context}"
    );
    assert_eq!(
        body_drawings_deleted(&xml),
        vec![true; objects],
        "{context}"
    );
    assert_no_nested_deletions(&xml);
    assert_references_resolve(&after, &context);
    assert_eq!(
        all_objects_deleted(&common::load(&after)),
        vec![true; objects],
        "{context}: reopened"
    );
    let accepted = decided(&after, true);
    assert!(
        body_drawings_deleted(&document_xml(&accepted)).is_empty(),
        "{context}: accepted"
    );
    // (An object in another author's insertion goes with it.)
    let rejected = document_xml(&decided(&after, false));
    assert!(
        body_drawings_deleted(&rejected)
            .iter()
            .all(|deleted| !deleted),
        "{context}: rejected {rejected}"
    );
    session.undo();
    assert!(export(&session.document) == before, "{context}: undo");
    session.redo();
    assert!(export(&session.document) == after, "{context}: redo");
    after
}

/// #1356 review: a paragraph of the range with no text in it still has its
/// objects marked: a picture alone in its paragraph, inline or floating.
#[test]
fn a_picture_alone_in_its_paragraph_goes_with_the_range() {
    for picture in [inline_picture(1, "rId10"), floating_picture(1, "rId10")] {
        let body = [
            paragraph(&text("AB")),
            paragraph(&picture),
            paragraph(&text("CD")),
        ]
        .concat();
        for how in [How::Delete, How::Replace] {
            let after = check_all_objects_deleted(&body, at((0, 1), (2, 1)), how);
            assert_eq!(saved(&document_xml(&after), 2).deleted, "C", "{how:?}");
        }
    }
}

/// An inline picture at the end of the first paragraph, after the range's
/// start, and one at the start of the last, before its end.
#[test]
fn a_picture_at_a_paragraph_edge_inside_the_range_goes_with_it() {
    let end_of_first = [
        paragraph(&format!("{}{}", text("AB"), inline_picture(1, "rId10"))),
        paragraph(&text("CD")),
    ]
    .concat();
    let start_of_last = [
        paragraph(&text("AB")),
        paragraph(&format!("{}{}", inline_picture(1, "rId10"), text("CD"))),
    ]
    .concat();
    for how in [How::Delete, How::Replace] {
        let after = check_all_objects_deleted(&end_of_first, at((0, 2), (1, 1)), how);
        assert_eq!(saved(&document_xml(&after), 0).shown, "AB", "{how:?}");
        // The range ends right after the picture: "CD" stays.
        let after = check_all_objects_deleted(&start_of_last, at((0, 1), (1, 3)), how);
        assert_eq!(saved(&document_xml(&after), 1).shown, "CD", "{how:?}");
    }
}

/// A picture in another author's insertion, in a link or not, goes into a
/// deletion inside that insertion (`w:ins > w:del > w:r`), as Word writes
/// it; rejecting the deletion leaves the insertion as it was.
#[test]
fn a_picture_in_another_authors_insertion_is_deleted_inside_it() {
    let inserted = inserted_by_other(7, &format!("{}{}", text("x"), inline_picture(1, "rId10")));
    for (name, inner) in [
        ("body", inserted.clone()),
        (
            "link",
            format!(r#"<w:hyperlink w:anchor="target">{inserted}</w:hyperlink>"#),
        ),
    ] {
        let body = paragraph(&format!("{}{}{}", text("AB"), inner, text("CD")));
        for how in [How::Delete, How::Replace] {
            let after = check_all_objects_deleted(&body, at((0, 1), (0, 8)), how);
            let xml = document_xml(&after);
            let parsed = roxmltree::Document::parse(&xml).unwrap();
            let drawing = parsed
                .descendants()
                .find(|node| node.has_tag_name((W, "drawing")))
                .unwrap();
            let revisions: Vec<&str> = drawing
                .ancestors()
                .filter(|node| node.has_tag_name((W, "ins")) || node.has_tag_name((W, "del")))
                .map(|node| node.tag_name().name())
                .collect();
            assert_eq!(revisions, ["del", "ins"], "{name} {how:?}: {xml}");
            let ins = drawing
                .ancestors()
                .find(|node| node.has_tag_name((W, "ins")))
                .unwrap();
            assert_eq!(ins.attribute((W, "author")), Some("Other"), "{name}");

            // Rejecting only the deletions gives back the insertion alone.
            for live in [false, true] {
                let mut document = common::load(&after);
                document
                    .reject_revisions(Some(RevisionKind::Deleted), None, None, None)
                    .unwrap();
                let rejected = if live {
                    common::document_xml(&document)
                } else {
                    common::document_xml(&common::load(&export(&document)))
                };
                assert_eq!(
                    body_drawings_deleted(&rejected),
                    [false],
                    "{name} {how:?}: {rejected}"
                );
                let parsed = roxmltree::Document::parse(&rejected).unwrap();
                let drawing = parsed
                    .descendants()
                    .find(|node| node.has_tag_name((W, "drawing")))
                    .unwrap();
                assert!(
                    drawing
                        .ancestors()
                        .any(|node| node.has_tag_name((W, "ins"))),
                    "{name} {how:?}: {rejected}"
                );
            }
        }
    }
}

/// Rejecting a deletion made inside another author's insertion in a link,
/// of a picture or of text, takes away the `w:del` and keeps the `w:ins`.
#[test]
fn rejecting_a_deletion_inside_an_insertion_in_a_link_unwraps_it() {
    let body = paragraph(&format!(
        r#"{}<w:hyperlink w:anchor="target">{}{}{}</w:hyperlink>{}"#,
        text("AB"),
        text("li"),
        inserted_by_other(7, &text("xy")),
        inserted_by_other(8, &inline_picture(1, "rId10")),
        text("CD")
    ));
    let seed = common::package(&body, &[("a.png", common::png())]);
    let mut session = common::Session::new(tracking(&seed));
    session.run(Box::new(DeleteTextCommand::new(
        at((0, 3), (0, 9)),
        DeleteDirection::Backward,
    )));
    let after = export(&session.document);
    assert_no_nested_deletions(&document_xml(&after));
    for live in [true, false] {
        let mut document = if live {
            session.document.clone()
        } else {
            common::load(&after)
        };
        document
            .reject_revisions(Some(RevisionKind::Deleted), None, None, None)
            .unwrap();
        let xml = common::document_xml(&document);
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        assert!(
            !parsed
                .descendants()
                .any(|node| node.has_tag_name((W, "del"))),
            "live {live}: {xml}"
        );
        let insertions: Vec<_> = parsed
            .descendants()
            .filter(|node| node.has_tag_name((W, "ins")))
            .map(|node| node.attribute((W, "id")).unwrap_or_default().to_string())
            .collect();
        assert_eq!(insertions, ["7", "8"], "live {live}: {xml}");
        assert_eq!(saved(&xml, 0).shown, "ABlixyCD", "live {live}");
    }
}

/// An object another author already deleted keeps that deletion; it is not
/// deleted again.
#[test]
fn an_already_deleted_picture_keeps_its_deletion() {
    let deleted = format!(
        r#"<w:del w:id="8" {OTHER}>{}</w:del>"#,
        inline_picture(1, "rId10")
    );
    for (name, inner) in [
        ("body", deleted.clone()),
        (
            "link",
            format!(r#"<w:hyperlink w:anchor="target">{deleted}</w:hyperlink>"#),
        ),
    ] {
        let body = paragraph(&format!("{}{}{}", text("AB"), inner, text("CD")));
        for how in [How::Delete, How::Replace] {
            let seed = common::package(&body, &[("a.png", common::png())]);
            let mut session = common::Session::new(tracking(&seed));
            delete(&mut session, at((0, 1), (0, 6)), how);
            let xml = common::document_xml(&session.document);
            assert_no_nested_deletions(&xml);
            let parsed = roxmltree::Document::parse(&xml).unwrap();
            let drawing = parsed
                .descendants()
                .find(|node| node.has_tag_name((W, "drawing")))
                .unwrap();
            let deletion = drawing
                .ancestors()
                .find(|node| node.has_tag_name((W, "del")))
                .unwrap_or_else(|| panic!("{name} {how:?}: {xml}"));
            assert_eq!(deletion.attribute((W, "author")), Some("Other"), "{name}");
            assert_eq!(deletion.attribute((W, "id")), Some("8"), "{name}");
            let state = saved(&xml, 0);
            assert_eq!((state.shown.as_str(), state.deleted.as_str()), ("AD", "BC"));
        }
    }
}

/// A picture in a smart tag or a content control goes with the text around
/// it, as in a link.
#[test]
fn a_picture_in_a_smart_tag_or_content_control_goes_with_it() {
    let inner = format!("{}{}{}", text("x"), inline_picture(1, "rId10"), text("y"));
    for (name, container) in [
        (
            "smartTag",
            format!(r#"<w:smartTag w:uri="u" w:element="e">{inner}</w:smartTag>"#),
        ),
        (
            "sdt",
            format!(
                r#"<w:sdt><w:sdtPr><w:id w:val="1"/></w:sdtPr><w:sdtContent>{inner}</w:sdtContent></w:sdt>"#
            ),
        ),
    ] {
        let body = paragraph(&format!("{}{}{}", text("AB"), container, text("CD")));
        for how in [How::Delete, How::Replace] {
            let after = check_all_objects_deleted(&body, at((0, 1), (0, 8)), how);
            let state = saved(&document_xml(&after), 0);
            assert_eq!(
                (state.shown.as_str(), state.deleted.as_str()),
                ("AD", "BxyC"),
                "{name} {how:?}"
            );
        }
    }
}

/// A selection of an inline picture and nothing else marks the picture
/// deleted and leaves the text beside it alone.
#[test]
fn a_selection_of_only_a_picture_deletes_only_it() {
    let body = paragraph(&format!(
        "{}{}{}",
        text("AB"),
        inline_picture(1, "rId10"),
        text("CD")
    ));
    let object = '\u{fffc}'.len_utf8();
    for how in [How::Delete, How::Replace] {
        let after = check_all_objects_deleted(&body, at((0, 2), (0, 2 + object)), how);
        let state = saved(&document_xml(&after), 0);
        assert_eq!(
            (state.shown.as_str(), state.deleted.as_str()),
            ("ABCD", ""),
            "{how:?}"
        );
    }
}

#[test]
fn tracked_deletion_splits_mixed_floating_picture_runs_without_duplicating_the_picture() {
    let picture = floating_picture(1, "rId10");
    let drawing = picture
        .strip_prefix("<w:r>")
        .unwrap()
        .strip_suffix("</w:r>")
        .unwrap();
    let body = format!(
        "<w:p><w:r><w:t>AB</w:t>{drawing}<w:t>CD</w:t></w:r>{}</w:p>",
        text("EF")
    );
    let seed = common::package(&body, &[("a.png", common::png())]);

    for how in [How::Delete, How::Replace] {
        for (from, to, removes_picture) in [(0, 1, false), (1, 3, true), (3, 4, false)] {
            let mut session = common::Session::new(tracking(&seed));
            let before = document_xml(&export(&session.document));
            let at = surface(&session.document, 0);
            delete(
                &mut session,
                SelectionRange::new(TextPosition::new(at, from), TextPosition::new(at, to)),
                how,
            );
            let after = export(&session.document);
            let after_xml = document_xml(&after);
            let context = format!("{how:?}, [{from}, {to})");
            assert_eq!(
                objects(&session.document, 0)
                    .into_iter()
                    .map(|revision| revision.is_some())
                    .collect::<Vec<_>>(),
                [removes_picture],
                "{context}: live model must contain one picture"
            );
            let output = saved(&after_xml, 0);
            assert_eq!(output.drawings_deleted, [removes_picture], "{context}");
            assert_eq!(output.drawings, saved(&before, 0).drawings, "{context}");
            assert_eq!(output.deleted, &"ABCD"[from..to], "{context}");
            let parsed = roxmltree::Document::parse(&after_xml).unwrap();
            let before_drawing: String = body_paragraph(&parsed, 0)
                .descendants()
                .take_while(|node| !node.has_tag_name((W, "drawing")))
                .filter(|node| node.has_tag_name((W, "t")) || node.has_tag_name((W, "delText")))
                .filter_map(|node| node.text())
                .collect();
            assert_eq!(before_drawing, "AB", "{context}: anchor order");

            let accepted = saved(&document_xml(&decided(&after, true)), 0);
            assert_eq!(
                accepted.drawings.len(),
                usize::from(!removes_picture),
                "{context}"
            );
            let rejected = saved(&document_xml(&decided(&after, false)), 0);
            assert_eq!(rejected.drawings, output.drawings, "{context}");
            assert_eq!(rejected.shown, "ABCDEF", "{context}");

            session.undo();
            assert_eq!(
                document_xml(&export(&session.document)),
                before,
                "{context}"
            );
            session.redo();
            assert_eq!(
                document_xml(&export(&session.document)),
                after_xml,
                "{context}"
            );
        }
    }
}
