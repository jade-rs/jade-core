//! #1343: with changes tracked, deleting a picture, shape or text box marks
//! its run deleted, as Word does: the drawing goes into a `w:del` with an id,
//! author and date of its own and stays, with its relationship and media,
//! until the deletion is accepted. Rejecting it gives the object back as it
//! was. An object that is still the author's own tracked insertion goes
//! outright, as own inserted text does.

use jade_docx_editor::commands::delete_object::DeleteObjectCommand;
use jade_docx_editor::document::RevisionKind;
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::{
    FloatingObjectKind, FloatingObjectTarget, RevisionSession, WordDocument,
};
use jade_docx_headless_api::HeadlessEditRequest;
use std::collections::HashSet;
use std::io::{Cursor, Read};

mod common;

const AUTHOR: &str = "Me";
const DATE: &str = "2026-12-05T00:00:00Z";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn inline_picture(id: u32, embed: &str) -> String {
    format!(
        r#"<w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="457200" cy="304800"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:docPr id="{id}" name="Picture {id}" descr="Inline {id}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="Picture {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{embed}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="457200" cy="304800"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

/// A picture-filled shape as Word 2010+ saves one: DrawingML, and a VML
/// copy for older readers that refers to the same image. The model reads it
/// as a picture.
fn picture_shape(embed: &str) -> String {
    format!(
        r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251660288" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>2286000</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/><wp:docPr id="2" name="Text Box 2"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:blipFill><a:blip r:embed="{embed}"/><a:stretch><a:fillRect/></a:stretch></a:blipFill></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:rect xmlns:v="urn:schemas-microsoft-com:vml" id="Text Box 2" style="position:absolute;margin-left:180pt;width:72pt;height:36pt;z-index:251660288"><v:fill r:id="{embed}" type="frame"/><v:textbox><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></v:textbox></v:rect></w:pict></mc:Fallback></mc:AlternateContent></w:r>"#
    )
}

fn floating_picture(id: u32, embed: &str) -> String {
    format!(
        r#"<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251661312" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="952500" cy="476250"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="{id}" name="Picture {id}"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="Picture {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{embed}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="476250"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#
    )
}

/// A text box as Word 2010+ saves one, with its VML copy.
fn text_box() -> String {
    r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251662336" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>3200400</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/><wp:docPr id="5" name="Text Box 5"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="FFFF00"/></a:solidFill></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:rect xmlns:v="urn:schemas-microsoft-com:vml" id="Text Box 5" style="position:absolute;margin-left:252pt;width:72pt;height:36pt;z-index:251662336" fillcolor="yellow"><v:textbox><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></v:textbox></v:rect></w:pict></mc:Fallback></mc:AlternateContent></w:r>"#.to_string()
}

/// An inline picture, a picture-filled shape with its VML copy, a floating
/// picture, an inline picture the author inserted with changes tracked, and
/// a text box with its VML copy.
fn seed() -> Vec<u8> {
    let body = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">Alpha </w:t></w:r>{}<w:r><w:t xml:space="preserve"> beta</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Box </w:t></w:r>{}<w:r><w:t>here</w:t></w:r></w:p><w:p>{}<w:r><w:t>Float</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Own </w:t></w:r><w:ins w:id="50" w:author="{AUTHOR}" w:date="2026-01-01T00:00:00Z">{}</w:ins><w:r><w:t xml:space="preserve"> end</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">Text </w:t></w:r>{}<w:r><w:t>box</w:t></w:r></w:p>"#,
        inline_picture(1, "rId10"),
        picture_shape("rId11"),
        floating_picture(3, "rId12"),
        inline_picture(4, "rId13"),
        text_box(),
    );
    common::package(
        &body,
        &[
            ("inline.png", common::png()),
            ("box.png", common::png()),
            ("float.png", common::png()),
            ("own.png", common::png()),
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

fn part(bytes: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut file = archive.by_name(name).ok()?;
    let mut out = Vec::new();
    file.read_to_end(&mut out).unwrap();
    Some(out)
}

fn document_xml(bytes: &[u8]) -> String {
    common::part(bytes, "word/document.xml")
}

/// The body objects, in document order, with whether each is marked deleted.
fn objects(document: &WordDocument) -> Vec<(FloatingObjectTarget, bool)> {
    let mut found = Vec::new();
    for paragraph_index in 0..document.paragraph_count() {
        if !document.is_body_paragraph_surface(paragraph_index) {
            continue;
        }
        let Some(paragraph) = document.paragraph(paragraph_index) else {
            continue;
        };
        for (run_index, run) in paragraph.runs.iter().enumerate() {
            let kind = if run.image.is_some() {
                FloatingObjectKind::Image
            } else if run.text_box.is_some() {
                FloatingObjectKind::TextBox
            } else {
                continue;
            };
            let deleted = run
                .revision
                .as_ref()
                .is_some_and(|mark| mark.kind == RevisionKind::Deleted);
            found.push((
                FloatingObjectTarget {
                    paragraph_index,
                    run_index,
                    kind,
                },
                deleted,
            ));
        }
    }
    found
}

/// The `w:del` elements that hold runs, as (id, author, date, their XML).
fn deletions(xml: &str) -> Vec<(String, String, String, String)> {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    parsed
        .descendants()
        .filter(|node| node.has_tag_name((W, "del")))
        .filter(|node| node.children().any(|child| child.has_tag_name((W, "r"))))
        .map(|node| {
            let attribute = |name| node.attribute((W, name)).unwrap_or_default().to_string();
            (
                attribute("id"),
                attribute("author"),
                attribute("date"),
                xml[node.range()].to_string(),
            )
        })
        .collect()
}

/// Every `r:` reference in the body names a relationship of the document
/// part, and every internal target is in the package.
fn assert_references_resolve(bytes: &[u8], context: &str) {
    let xml = document_xml(bytes);
    let rels = common::part(bytes, "word/_rels/document.xml.rels");
    let rels = roxmltree::Document::parse(&rels).unwrap();
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    for node in parsed.descendants() {
        for attribute in node.attributes() {
            if attribute.namespace() != Some(R) {
                continue;
            }
            let relationship = rels
                .descendants()
                .find(|rel| rel.attribute("Id") == Some(attribute.value()))
                .unwrap_or_else(|| panic!("{context}: {} has no relationship", attribute.value()));
            if relationship.attribute("TargetMode") != Some("External") {
                let target = format!("word/{}", relationship.attribute("Target").unwrap());
                assert!(
                    part(bytes, &target).is_some(),
                    "{context}: {target} is missing"
                );
            }
        }
    }
}

fn embeds(xml: &str) -> HashSet<String> {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    parsed
        .descendants()
        .flat_map(|node| node.attributes().collect::<Vec<_>>())
        .filter(|attribute| attribute.namespace() == Some(R))
        .map(|attribute| attribute.value().to_string())
        .collect()
}

fn accepted(bytes: &[u8]) -> WordDocument {
    let mut document = common::load(bytes);
    document.accept_revisions(None, None, None, None).unwrap();
    document
}

fn rejected(bytes: &[u8]) -> WordDocument {
    let mut document = common::load(bytes);
    document.reject_revisions(None, None, None, None).unwrap();
    document
}

/// Checks a tracked deletion of the object at `index` (in [`objects`]
/// order) whose drawing refers to `embed`, if to anything, made by `delete`.
fn check_tracked_deletion(
    index: usize,
    embed: Option<&str>,
    delete: impl FnOnce(&mut common::Session, FloatingObjectTarget),
) {
    let seed = seed();
    let mut session = common::Session::new(tracking(&seed));
    let before = export(&session.document);
    let seeded = objects(&session.document);
    let (target, deleted) = seeded[index];
    assert!(!deleted);
    delete(&mut session, target);
    let after = export(&session.document);
    let context = format!("object {index}");

    // Live: the object is still there, marked deleted; nothing else is.
    let live = objects(&session.document);
    assert_eq!(live.len(), seeded.len(), "{context}: the object stays");
    for (position, (_, deleted)) in live.iter().enumerate() {
        assert_eq!(
            *deleted,
            position == index,
            "{context}: only the object is marked deleted: {live:?}"
        );
    }

    // Saved: one new w:del of the author's, holding the drawing (and its
    // VML copy), with a fresh id; the image stays related.
    let xml = document_xml(&after);
    let deleted = deletions(&xml);
    assert_eq!(deleted.len(), 1, "{context}: {xml}");
    let (id, author, date, element) = &deleted[0];
    assert_eq!((author.as_str(), date.as_str()), (AUTHOR, DATE));
    assert!(id != "50" && !id.is_empty(), "{context}: id {id}");
    assert!(
        element.contains("<w:drawing>"),
        "{context}: the drawing is in the deletion: {element}"
    );
    if let Some(embed) = embed {
        assert!(
            element.contains(&format!(r#"r:embed="{embed}""#)),
            "{context}: the drawing's image is in the deletion: {element}"
        );
        assert!(embeds(&xml).contains(embed));
    }
    if element.contains("mc:AlternateContent") {
        assert!(
            element.contains("<mc:Fallback><w:pict>"),
            "{context}: the VML copy is in the deletion with the drawing: {element}"
        );
        if let Some(embed) = embed {
            assert!(
                element.contains(&format!(r#"r:id="{embed}""#)),
                "{context}: the VML copy's image is in the deletion: {element}"
            );
        }
    }
    assert_references_resolve(&after, &context);

    // Reopened: the same.
    let reopened = common::load(&after);
    assert_eq!(objects(&reopened), live, "{context}: reopened");
    assert_eq!(
        deletions(&document_xml(&export(&reopened))),
        deleted,
        "{context}: reopened"
    );

    // Accepting removes the object, and leaves nothing referring to a
    // relationship that is not there.
    let accepted = export(&accepted(&after));
    let accepted_xml = document_xml(&accepted);
    assert!(deletions(&accepted_xml).is_empty(), "{context}: accepted");
    if let Some(embed) = embed {
        assert!(
            !embeds(&accepted_xml).contains(embed),
            "{context}: accepted: {accepted_xml}"
        );
    }
    assert_eq!(
        objects(&common::load(&accepted)).len(),
        seeded.len() - 1,
        "{context}: accepted"
    );
    assert_references_resolve(&accepted, &format!("{context}: accepted"));

    // Rejecting gives the document back as it was.
    let rejected = export(&rejected(&after));
    assert_eq!(
        document_xml(&rejected),
        document_xml(&export(&rejected_seed(&seed))),
        "{context}: rejected"
    );

    // Undo and redo, byte for byte.
    session.undo();
    assert!(export(&session.document) == before, "{context}: undo");
    session.redo();
    assert!(export(&session.document) == after, "{context}: redo");
}

/// The seed with its own tracked insertion rejected, as rejecting every
/// change after the deletion also rejects that.
fn rejected_seed(seed: &[u8]) -> WordDocument {
    rejected(seed)
}

fn delete_object(session: &mut common::Session, target: FloatingObjectTarget) {
    session.run(Box::new(DeleteObjectCommand::new(target)));
}

#[test]
fn deleting_a_selected_inline_picture_is_tracked() {
    check_tracked_deletion(0, Some("rId10"), delete_object);
}

#[test]
fn deleting_a_selected_picture_shape_is_tracked_with_its_vml_copy() {
    check_tracked_deletion(1, Some("rId11"), delete_object);
}

#[test]
fn deleting_a_selected_text_box_is_tracked_with_its_vml_copy() {
    check_tracked_deletion(4, None, delete_object);
}

#[test]
fn deleting_a_selected_floating_picture_is_tracked() {
    check_tracked_deletion(2, Some("rId12"), delete_object);
}

fn headless(session: &mut common::Session, commands: serde_json::Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(serde_json::json!({ "commands": commands })).unwrap();
    session.selection = apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &request,
    )
    .unwrap();
}

#[test]
fn headless_delete_text_box_is_tracked() {
    check_tracked_deletion(4, None, |session, target| {
        headless(
            session,
            serde_json::json!([{
                "type": "delete_text_box",
                "paragraph": target.paragraph_index,
                "text_box": 0,
            }]),
        );
    });
}

/// Where the inline picture's character starts, rendered.
fn inline_start(document: &WordDocument, target: FloatingObjectTarget) -> usize {
    document
        .inline_object_rendered_starts(target.paragraph_index)
        .into_iter()
        .find(|(object, _, _)| *object == target)
        .map(|(_, _, start)| start)
        .expect("the inline picture's character")
}

#[test]
fn backspace_after_an_inline_picture_is_tracked() {
    check_tracked_deletion(0, Some("rId10"), |session, target| {
        let start = inline_start(&session.document, target);
        headless(
            session,
            serde_json::json!([{
                "type": "delete_text", "paragraph": target.paragraph_index,
                "offset": start + '\u{fffc}'.len_utf8(), "direction": "backward", "count": 1,
            }]),
        );
    });
}

#[test]
fn delete_before_an_inline_picture_is_tracked() {
    check_tracked_deletion(0, Some("rId10"), |session, target| {
        let start = inline_start(&session.document, target);
        headless(
            session,
            serde_json::json!([{
                "type": "delete_text", "paragraph": target.paragraph_index,
                "offset": start, "direction": "forward", "count": 1,
            }]),
        );
    });
}

/// Word removes an object the author inserted with changes tracked outright,
/// as it does the author's own inserted text.
#[test]
fn deleting_the_authors_own_inserted_picture_removes_it() {
    let seed = seed();
    let mut session = common::Session::new(tracking(&seed));
    let before = export(&session.document);
    let seeded = objects(&session.document);
    let (target, _) = seeded[3];
    delete_object(&mut session, target);
    let after = export(&session.document);
    let xml = document_xml(&after);
    assert_eq!(objects(&session.document).len(), seeded.len() - 1);
    assert!(deletions(&xml).is_empty(), "{xml}");
    assert!(!embeds(&xml).contains("rId13"), "{xml}");
    assert!(
        !xml.contains(r#"w:id="50""#),
        "the emptied insertion goes: {xml}"
    );
    assert_references_resolve(&after, "own insertion");
    assert_eq!(objects(&common::load(&after)).len(), seeded.len() - 1);
    session.undo();
    assert!(export(&session.document) == before, "undo");
    session.redo();
    assert!(export(&session.document) == after, "redo");
}

/// Deleting an object again that is already marked deleted changes nothing.
#[test]
fn deleting_an_object_already_deleted_changes_nothing() {
    let mut session = common::Session::new(tracking(&seed()));
    let (target, _) = objects(&session.document)[2];
    delete_object(&mut session, target);
    let once = export(&session.document);
    let (target, deleted) = objects(&session.document)[2];
    assert!(deleted);
    let error = session
        .try_run(Box::new(DeleteObjectCommand::new(target)))
        .expect_err("already deleted");
    assert!(error.contains("already marked deleted"), "{error}");
    assert!(export(&session.document) == once);
}

fn text(text: &str) -> String {
    if text.trim() == text {
        format!("<w:r><w:t>{text}</w:t></w:r>")
    } else {
        format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    }
}

/// A session over `body`, whose pictures refer to `rId10` on, tracking.
fn open_tracking(body: &str, pictures: usize) -> common::Session {
    let media: Vec<(String, Vec<u8>)> = (0..pictures)
        .map(|index| (format!("m{index}.png"), common::png()))
        .collect();
    let media: Vec<(&str, Vec<u8>)> = media
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.clone()))
        .collect();
    common::Session::new(tracking(&common::package(body, &media)))
}

/// Deletes the only picture of `body` (`rId10`), tracked, and checks it is
/// saved as a deletion, reopens as one, goes on accepting and comes back on
/// rejecting, live and reopened, and that undo and redo give back each state.
fn check_single_picture_deletion(body: &str, context: &str) {
    let seed = common::package(body, &[("m0.png", common::png())]);
    let mut session = common::Session::new(tracking(&seed));
    let before = export(&session.document);
    let [(target, false)] = objects(&session.document)[..] else {
        panic!("{context}: one picture, not deleted");
    };
    session.run(Box::new(DeleteObjectCommand::new(target)));
    let after = export(&session.document);
    assert_eq!(
        objects(&session.document),
        vec![(target, true)],
        "{context}: live"
    );

    let xml = document_xml(&after);
    let deleted = deletions(&xml);
    assert_eq!(deleted.len(), 1, "{context}: {xml}");
    let (_, author, _, element) = &deleted[0];
    assert_eq!(author, AUTHOR, "{context}");
    assert!(
        element.contains(r#"r:embed="rId10""#),
        "{context}: the drawing is in the deletion: {xml}"
    );
    assert_references_resolve(&after, context);
    assert_eq!(
        objects(&common::load(&after)),
        vec![(target, true)],
        "{context}: reopened"
    );

    // Accepting removes it, live and reopened; rejecting gives the document
    // back as it was, the container's runs out of the deletion.
    let mut live = common::load(&after);
    live.accept_revisions(None, None, None, None).unwrap();
    for (how, document) in [("live", live), ("reopened", accepted(&after))] {
        let saved = export(&document);
        assert!(objects(&document).is_empty(), "{context}: accepted {how}");
        assert!(
            objects(&common::load(&saved)).is_empty(),
            "{context}: accepted {how}, saved"
        );
        assert!(
            !embeds(&document_xml(&saved)).contains("rId10"),
            "{context}: accepted {how}"
        );
        assert_references_resolve(&saved, &format!("{context}: accepted {how}"));
    }
    let mut live_rejected = session.reopened();
    live_rejected
        .reject_revisions(None, None, None, None)
        .unwrap();
    session
        .document
        .reject_revisions(None, None, None, None)
        .unwrap();
    let expected = document_xml(&before);
    for (how, document) in [
        ("live", &session.document),
        ("reloaded, live", &live_rejected),
        ("reopened", &rejected(&after)),
    ] {
        assert_eq!(objects(document), vec![(target, false)], "{context}: {how}");
        assert_eq!(
            document_xml(&export(document)),
            expected,
            "{context}: rejected {how}"
        );
    }

    let mut session = common::Session::new(tracking(&seed));
    session.run(Box::new(DeleteObjectCommand::new(target)));
    session.undo();
    assert!(export(&session.document) == before, "{context}: undo");
    session.redo();
    assert!(export(&session.document) == after, "{context}: redo");
}

/// A picture in a hyperlink, a content control, a smart tag, custom XML or
/// a simple field keeps its run in that container, which a text edit
/// updates in place: its deletion still has to be written, as a tracked
/// deletion of text there is.
#[test]
fn deleting_a_picture_in_a_run_container_is_saved() {
    let containers = [
        (r#"<w:hyperlink w:anchor="x">"#, "</w:hyperlink>"),
        (
            r#"<w:sdt><w:sdtPr><w:id w:val="1"/></w:sdtPr><w:sdtContent>"#,
            "</w:sdtContent></w:sdt>",
        ),
        (r#"<w:smartTag w:uri="u" w:element="e">"#, "</w:smartTag>"),
        (r#"<w:customXml w:element="e">"#, "</w:customXml>"),
        (r#"<w:fldSimple w:instr=" QUOTE x ">"#, "</w:fldSimple>"),
        (
            r#"<w:hyperlink w:anchor="x"><w:sdt><w:sdtContent>"#,
            "</w:sdtContent></w:sdt></w:hyperlink>",
        ),
    ];
    for (open, close) in containers {
        let body = format!(
            "<w:p>{}{open}{}{}{close}{}</w:p>",
            text("A "),
            text("link"),
            inline_picture(1, "rId10"),
            text(" B"),
        );
        check_single_picture_deletion(&body, open);
    }
}

/// A picture still another author's tracked insertion is marked deleted
/// inside that insertion, as Word nests it: rejecting the deletion gives the
/// insertion back, and rejecting every change removes the picture.
#[test]
fn deleting_a_picture_another_author_inserted_is_tracked_inside_the_insertion() {
    let insertion = r#"<w:ins w:id="7" w:author="Other" w:date="2026-01-01T00:00:00Z">"#;
    for (open, close) in [
        ("", ""),
        (r#"<w:hyperlink w:anchor="x">"#, "</w:hyperlink>"),
    ] {
        let body = format!(
            "<w:p>{}{open}{insertion}{}{}{}</w:ins>{close}{}</w:p>",
            text("A"),
            text("x"),
            inline_picture(1, "rId10"),
            text("y"),
            text("B"),
        );
        let mut session = open_tracking(&body, 1);
        let before = export(&session.document);
        let [(target, false)] = objects(&session.document)[..] else {
            panic!("one picture");
        };
        session.run(Box::new(DeleteObjectCommand::new(target)));
        let after = export(&session.document);
        let xml = document_xml(&after);
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        let drawing = parsed
            .descendants()
            .find(|node| node.has_tag_name((W, "drawing")))
            .unwrap();
        let wrappers: Vec<_> = drawing
            .ancestors()
            .filter(|node| node.has_tag_name((W, "del")) || node.has_tag_name((W, "ins")))
            .map(|node| {
                (
                    node.tag_name().name().to_string(),
                    node.attribute((W, "author")).unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(
            wrappers,
            [
                ("del".into(), AUTHOR.into()),
                ("ins".into(), "Other".into())
            ],
            "{open}: {xml}"
        );
        let reopened = common::load(&after);
        assert_eq!(objects(&reopened), vec![(target, true)], "{open}");
        // Rejecting the deletion alone leaves the other author's insertion.
        let mut rejected_deletion = common::load(&after);
        rejected_deletion
            .reject_revisions(Some(RevisionKind::Deleted), None, None, None)
            .unwrap();
        let mark = rejected_deletion.paragraph(0).unwrap().runs[target.run_index]
            .revision
            .clone()
            .expect("still inserted");
        assert_eq!(
            (mark.kind, mark.author.as_deref()),
            (RevisionKind::Inserted, Some("Other")),
            "{open}"
        );
        // Rejecting every change removes it.
        assert!(objects(&rejected(&after)).is_empty(), "{open}");
        assert!(objects(&accepted(&after)).is_empty(), "{open}");
        session.undo();
        assert!(export(&session.document) == before, "{open}: undo");
        session.redo();
        assert!(export(&session.document) == after, "{open}: redo");
    }
}
/// A decided revision inside a hyperlink lets go of its runs, also when it
/// holds more than one: rejected, a deletion there was saved still around
/// them, now ordinary text.
#[test]
fn a_decided_revision_in_a_hyperlink_lets_go_of_its_runs() {
    let body = format!(
        r#"<w:p><w:hyperlink w:anchor="x">{}<w:del w:id="3" w:author="O" w:date="2026-01-01T00:00:00Z"><w:r><w:delText>go</w:delText></w:r><w:r><w:rPr><w:b/></w:rPr><w:delText>ne</w:delText></w:r></w:del><w:ins w:id="4" w:author="O" w:date="2026-01-01T00:00:00Z">{}</w:ins>{}</w:hyperlink></w:p>"#,
        text("link"),
        text("new"),
        inline_picture(1, "rId10"),
    );
    let bytes = common::package(&body, &[("m0.png", common::png())]);
    let mut document = common::load(&bytes);
    document
        .reject_revisions(Some(RevisionKind::Deleted), None, None, None)
        .unwrap();
    document
        .accept_revisions(Some(RevisionKind::Inserted), None, None, None)
        .unwrap();
    let xml = document_xml(&export(&document));
    assert!(
        !xml.contains("<w:del ") && !xml.contains("<w:ins "),
        "{xml}"
    );
    let text: String = common::load(&export(&document))
        .paragraph(0)
        .unwrap()
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert!(text.starts_with("linkgonenew"), "{text:?}");
}

#[test]
fn accepting_a_picture_field_result_deletion_keeps_the_picture_removed() {
    let picture = inline_picture(1, "rId10");
    let field = format!(
        r#"<w:fldSimple w:instr=" INCLUDEPICTURE &quot;inline.png&quot; ">{picture}</w:fldSimple>"#,
    );
    let tc = r#"<w:fldSimple w:instr=" TC &quot;Heading&quot; "><w:r><w:t/></w:r></w:fldSimple>"#;
    for content in [
        field.clone(),
        format!(r#"<w:hyperlink w:anchor="Target">{field}</w:hyperlink>"#),
        format!("<w:sdt><w:sdtPr/><w:sdtContent>{field}</w:sdtContent></w:sdt>"),
    ] {
        let input = format!("<w:p><w:r><w:t>Heading</w:t></w:r>{content}{tc}</w:p>");
        let bytes = common::package(&input, &[("inline.png", common::png())]);
        let mut session = common::Session::new(tracking(&bytes));
        let [(target, was_deleted)] = objects(&session.document).try_into().unwrap();
        assert!(!was_deleted, "{content}");
        delete_object(&mut session, target);
        let edited = export(&session.document);
        assert!(objects(&common::load(&edited))[0].1, "{content}");

        let accepted = export(&accepted(&edited));
        let xml = document_xml(&accepted);
        assert!(
            !xml.contains("<w:drawing") && !xml.contains("<w:del "),
            "{xml}"
        );
        assert!(objects(&common::load(&accepted)).is_empty(), "{xml}");
        assert_eq!(xml.matches(" TC ").count(), 1, "{xml}");

        let rejected = export(&rejected(&edited));
        let xml = document_xml(&rejected);
        assert_eq!(xml.matches("<w:drawing").count(), 1, "{xml}");
        assert!(!objects(&common::load(&rejected))[0].1, "{xml}");
        assert_eq!(xml.matches(" INCLUDEPICTURE ").count(), 1, "{xml}");
    }
}

#[test]
fn rejecting_a_multi_run_deletion_keeps_the_word_hyperlink() {
    let body = concat!(
        r#"<w:p><w:r><w:t>X</w:t></w:r><w:hyperlink w:anchor="Target"><w:del w:id="2" w:author="Me" w:date="2026-12-05T00:00:00Z">"#,
        r#"<w:r><w:delText>0</w:delText></w:r><w:r><w:delText>1</w:delText></w:r>"#,
        r#"</w:del></w:hyperlink><w:r><w:t>Y</w:t></w:r></w:p>"#,
    );
    let mut document = common::load(&common::package(body, &[]));
    assert!(document.reject_revisions(None, None, None, None).unwrap() > 0);
    let saved = export(&document);
    let xml = document_xml(&saved);
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let hyperlink = parsed
        .descendants()
        .find(|node| node.has_tag_name((W, "hyperlink")))
        .unwrap();
    assert_eq!(hyperlink.attribute((W, "anchor")), Some("Target"));
    let text: String = hyperlink
        .descendants()
        .filter(|node| node.has_tag_name((W, "t")))
        .filter_map(|node| node.text())
        .collect();
    assert_eq!(text, "01", "{xml}");
    assert!(
        !parsed
            .descendants()
            .any(|node| node.has_tag_name((W, "del"))),
        "{xml}"
    );
    let read_back = reopened_marks(&saved);
    assert!(read_back.iter().all(|(_, mark, _)| mark.is_none()));
    assert_eq!(
        read_back
            .iter()
            .map(|(text, _, _)| text.as_str())
            .collect::<String>(),
        "X01Y"
    );
}

mod grouping {
    use super::*;
    use jade_docx_editor::commands::Command;
    use jade_docx_editor::word::group::WordGroups;
    use jade_docx_editor::word::picture::PlacedObject;
    use jade_docx_editor::word::{CellLayout, WordSession};
    use jade_docx_headless_api::HeadlessCommand;
    use jade_selection::SelectionRange;

    impl WordSession for common::Session {
        fn word_document(&self) -> &WordDocument {
            &self.document
        }
        fn selection_range(&self) -> Option<SelectionRange> {
            self.selection
        }
        fn set_selection_range(&mut self, range: Option<SelectionRange>) {
            self.selection = range;
        }
        fn apply_command(&mut self, command: HeadlessCommand, keep: bool) -> Result<(), String> {
            self.apply_commands(vec![command], keep)
        }
        fn apply_commands(
            &mut self,
            commands: Vec<HeadlessCommand>,
            _keep: bool,
        ) -> Result<(), String> {
            jade_docx_editor::headless_api::apply_headless_commands_to_document(
                &mut self.document,
                &HeadlessEditRequest { commands },
            )
            .map(|_| ())
            .map_err(|error| format!("{error:?}"))
        }
        fn execute_command(&mut self, command: Box<dyn Command>, keep: bool) -> Result<(), String> {
            let before = self.selection;
            self.try_run(command)?;
            if keep {
                self.selection = before;
            }
            Ok(())
        }
        fn cell_id_for_paragraph(&self, _paragraph: usize) -> Option<usize> {
            None
        }
        fn cell_layout(&self, _cell_id: usize) -> Option<&CellLayout> {
            None
        }
        fn cell_layouts(&self) -> &[CellLayout] {
            &[]
        }
        fn table_order_for(&self, _table_id: usize) -> Option<usize> {
            None
        }
        fn hyperlink_regions(&self) -> Vec<jade_docx_editor::canvas_renderer::HyperlinkRegion> {
            Vec::new()
        }
        fn select_cells(&mut self, _anchor: usize, _focus: usize) -> Result<(), String> {
            Err("no tables in this session".into())
        }
    }

    /// A floating picture's drawing, its own `w:r` left to the caller.
    fn floating_drawing(id: u32, embed: &str, x: i64) -> String {
        let run = floating_picture(id, embed).replace(
            "<wp:posOffset>0</wp:posOffset></wp:positionH>",
            &format!("<wp:posOffset>{x}</wp:posOffset></wp:positionH>"),
        );
        run["<w:r>".len()..run.len() - "</w:r>".len()].to_string()
    }

    /// The names of the drawings in `xml`, and how many `w:del` and `w:ins`
    /// it has.
    fn drawings(xml: &str) -> (Vec<String>, usize, usize) {
        let parsed = roxmltree::Document::parse(xml).unwrap();
        let names = parsed
            .descendants()
            .filter(|node| node.tag_name().name() == "docPr")
            .map(|node| node.attribute("name").unwrap().to_string())
            .collect();
        let count = |name| {
            parsed
                .descendants()
                .filter(|node| node.has_tag_name((W, name)))
                .count()
        };
        (names, count("del"), count("ins"))
    }

    fn placed(session: &common::Session) -> Vec<PlacedObject> {
        objects(&session.document)
            .into_iter()
            .enumerate()
            .map(|(index, (target, _))| PlacedObject {
                target,
                page: 0,
                x: 96.0 + 160.0 * index as f64,
                y: 96.0,
                width: 100.0,
                height: 50.0,
            })
            .collect()
    }

    /// Grouping and ungrouping only move objects, which Word does not record
    /// as revisions: with changes tracked, the members that went into the
    /// group, and the group that came apart, go outright. Marked deleted,
    /// each stayed beside its new copy, and rejecting every change gave the
    /// objects back twice. A member that shares its run with text groups as
    /// one with a run of its own does.
    #[test]
    fn grouping_and_ungrouping_while_tracking_leave_no_copies() {
        for shares_run in [false, true] {
            let second = if shares_run {
                format!(
                    "<w:r><w:t>x</w:t>{}</w:r>",
                    floating_drawing(2, "rId11", 1500000)
                )
            } else {
                format!("<w:r>{}</w:r>", floating_drawing(2, "rId11", 1500000))
            };
            let body = format!(
                "<w:p><w:r>{}</w:r>{second}{}</w:p>",
                floating_drawing(1, "rId10", 0),
                text("text"),
            );
            let context = format!("shares run: {shares_run}");
            let mut session = open_tracking(&body, 2);
            let before = export(&session.document);
            let members = placed(&session);
            assert_eq!(members.len(), 2, "{context}");

            session.group_objects(&members).expect("group");
            let grouped = export(&session.document);
            let (names, deleted, inserted) = drawings(&document_xml(&grouped));
            assert_eq!(names.len(), 1, "{context}: one group: {names:?}");
            assert_eq!((deleted, inserted), (0, 0), "{context}");
            let (rejected_names, ..) = drawings(&document_xml(&export(&rejected(&grouped))));
            assert_eq!(rejected_names, names, "{context}: grouped, rejected");
            if shares_run {
                let text: String = session
                    .document
                    .paragraph(0)
                    .unwrap()
                    .runs
                    .iter()
                    .map(|run| run.text.as_str())
                    .collect();
                assert_eq!(text, "xtext", "{context}: the member's text stays");
            }

            let group = placed(&session);
            assert_eq!(group.len(), 1, "{context}");
            session.ungroup_object(group[0]).expect("ungroup");
            let ungrouped = export(&session.document);
            let (names, deleted, inserted) = drawings(&document_xml(&ungrouped));
            assert_eq!(names.len(), 2, "{context}: two members: {names:?}");
            assert_eq!((deleted, inserted), (0, 0), "{context}");
            let (rejected_names, ..) = drawings(&document_xml(&export(&rejected(&ungrouped))));
            assert_eq!(rejected_names, names, "{context}: ungrouped, rejected");

            session.undo();
            assert!(
                export(&session.document) == grouped,
                "{context}: undo ungroup"
            );
            session.undo();
            assert!(export(&session.document) == before, "{context}: undo group");
        }
    }
}
fn delete_key(
    session: &mut common::Session,
    paragraph: usize,
    offset: usize,
    direction: &str,
) -> Result<(), String> {
    let request: HeadlessEditRequest = serde_json::from_value(serde_json::json!({ "commands": [{
        "type": "delete_text", "paragraph": paragraph, "offset": offset,
        "direction": direction, "count": 1,
    }] }))
    .unwrap();
    apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &request,
    )
    .map(|selection| session.selection = selection)
    .map_err(|error| format!("{error:?}"))
}

fn caret(session: &common::Session) -> (usize, usize) {
    let selection = session.selection.expect("a caret");
    assert!(selection.is_collapsed());
    (selection.focus.paragraph, selection.focus.offset)
}

/// The text of paragraph 0 that is not marked deleted.
fn kept_text(document: &WordDocument) -> String {
    document
        .paragraph(0)
        .unwrap()
        .runs
        .iter()
        .filter(|run| !run.revision.as_ref().is_some_and(|mark| mark.is_deletion()))
        .map(|run| run.text.as_str())
        .collect()
}

/// A tracked Delete marks the picture and leaves the caret after it, as
/// Word does; the caret then steps over the deleted picture as over deleted
/// text, both ways. Deleting beside it was an error, and Delete stuck there.
#[test]
fn the_caret_steps_over_a_picture_marked_deleted() {
    const PICTURE: usize = '\u{fffc}'.len_utf8();
    let body = format!(
        "<w:p>{}{}{}</w:p>",
        text("AB"),
        inline_picture(1, "rId10"),
        text("CD")
    );
    let mut session = open_tracking(&body, 1);
    let start = inline_start(&session.document, objects(&session.document)[0].0);
    assert_eq!(start, 2);

    delete_key(&mut session, 0, start, "forward").expect("Delete");
    assert!(objects(&session.document)[0].1, "marked deleted");
    assert_eq!(caret(&session), (0, start + PICTURE), "after the picture");

    // Delete again takes the text after it.
    delete_key(&mut session, 0, start + PICTURE, "forward").expect("Delete again");
    assert_eq!(kept_text(&session.document), "ABD");
    assert_eq!(caret(&session), (0, start + PICTURE + 1));

    // Delete in front of it, and Backspace after it, take the text beyond.
    let mut session = open_tracking(&body, 1);
    let target = objects(&session.document)[0].0;
    session.run(Box::new(DeleteObjectCommand::new(target)));
    delete_key(&mut session, 0, start, "forward").expect("Delete in front");
    assert_eq!(kept_text(&session.document), "ABD");
    delete_key(&mut session, 0, start + PICTURE, "backward").expect("Backspace after");
    assert_eq!(kept_text(&session.document), "AD");
    assert_eq!(caret(&session), (0, 1));
    let deleted = |document: &WordDocument| {
        objects(document)
            .into_iter()
            .map(|(_, deleted)| deleted)
            .collect::<Vec<_>>()
    };
    assert_eq!(deleted(&session.document), [true]);
    let reopened = session.reopened();
    assert_eq!(deleted(&reopened), [true]);
    assert_eq!(kept_text(&reopened), "AD");
}

/// A picture in a table cell, and one inside a text box, are marked deleted
/// as one in the body is, and saved so.
#[test]
fn deleting_a_picture_in_a_table_cell_or_a_text_box_is_tracked() {
    let cell = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p>{}{}</w:p></w:tc></w:tr></w:tbl><w:p/>"#,
        text("cell"),
        inline_picture(1, "rId10"),
    );
    check_single_picture_deletion(&cell, "table cell");

    let content = format!("<w:p>{}{}</w:p>", text("Boxed"), inline_picture(9, "rId10"));
    let body = format!(
        r#"<w:p>{}<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251662336" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>3200400</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/><wp:docPr id="5" name="Text Box 5"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{content}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:rect xmlns:v="urn:schemas-microsoft-com:vml" id="Text Box 5" style="position:absolute;margin-left:252pt;width:72pt;height:36pt;z-index:251662336"><v:textbox><w:txbxContent>{content}</w:txbxContent></v:textbox></v:rect></w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p>"#,
        text("A"),
    );
    let mut session = open_tracking(&body, 1);
    let before = export(&session.document);
    let inner = (0..session.document.paragraph_count())
        .filter(|&index| !session.document.is_body_paragraph_surface(index))
        .find_map(|paragraph_index| {
            let runs = &session.document.paragraph(paragraph_index)?.runs;
            let run_index = runs.iter().position(|run| run.image.is_some())?;
            Some(FloatingObjectTarget {
                paragraph_index,
                run_index,
                kind: FloatingObjectKind::Image,
            })
        })
        .expect("the picture in the text box");
    session.run(Box::new(DeleteObjectCommand::new(inner)));
    let after = export(&session.document);
    let xml = document_xml(&after);
    let deleted = deletions(&xml);
    assert!(!deleted.is_empty(), "{xml}");
    assert!(
        deleted
            .iter()
            .all(|(_, author, _, element)| author == AUTHOR && element.contains("rId10")),
        "{xml}"
    );
    let choice = &xml[..xml.find("<mc:Fallback>").unwrap()];
    assert!(
        choice.contains("<w:del "),
        "the DrawingML box has it: {xml}"
    );
    let reopened = common::load(&after);
    let run = &reopened.paragraph(inner.paragraph_index).unwrap().runs[inner.run_index];
    assert!(run.image.is_some());
    assert!(
        run.revision.as_ref().is_some_and(|mark| mark.is_deletion()),
        "reopened"
    );
    assert!(objects(&accepted(&after)).len() == 1, "the box stays");
    session.undo();
    assert!(export(&session.document) == before, "undo");
    session.redo();
    assert!(export(&session.document) == after, "redo");
}

/// A selected picture in a link, or in another author's insertion in a link,
/// is saved inside a `w:del` (within that `w:ins`, as Word writes it), never
/// in a deletion nested in another; rejecting gives the link back as it was.
#[test]
fn deleting_a_selected_picture_in_a_link_is_saved_in_a_deletion() {
    let inserted = format!(
        r#"<w:ins w:id="7" w:author="Other" w:date="2026-01-01T00:00:00Z">{}</w:ins>"#,
        inline_picture(1, "rId10")
    );
    for (name, inner, revisions) in [
        ("link", inline_picture(1, "rId10"), vec!["del"]),
        ("insertion in a link", inserted, vec!["del", "ins"]),
    ] {
        let body = format!(
            r#"<w:p><w:r><w:t>AB</w:t></w:r><w:hyperlink w:anchor="x"><w:r><w:t>li</w:t></w:r>{inner}<w:r><w:t>nk</w:t></w:r></w:hyperlink><w:r><w:t>CD</w:t></w:r></w:p>"#
        );
        let seed = common::package(&body, &[("inline.png", common::png())]);
        let mut session = common::Session::new(tracking(&seed));
        let before = export(&session.document);
        let (target, _) = objects(&session.document)[0];
        delete_object(&mut session, target);
        let after = export(&session.document);
        let xml = document_xml(&after);
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        let drawing = parsed
            .descendants()
            .find(|node| node.has_tag_name((W, "drawing")))
            .unwrap();
        let around: Vec<&str> = drawing
            .ancestors()
            .filter(|node| node.has_tag_name((W, "ins")) || node.has_tag_name((W, "del")))
            .map(|node| node.tag_name().name())
            .collect();
        assert_eq!(around, revisions, "{name}: {xml}");
        assert!(
            drawing
                .ancestors()
                .any(|node| node.has_tag_name((W, "hyperlink"))),
            "{name}: {xml}"
        );
        let deletion = drawing
            .ancestors()
            .find(|node| node.has_tag_name((W, "del")))
            .unwrap();
        assert_eq!(deletion.attribute((W, "author")), Some(AUTHOR), "{name}");
        assert!(
            !deletion
                .ancestors()
                .skip(1)
                .any(|node| node.has_tag_name((W, "del"))),
            "{name}: a w:del inside a w:del: {xml}"
        );
        assert_references_resolve(&after, name);
        assert_eq!(
            objects(&common::load(&after))
                .iter()
                .map(|(_, deleted)| *deleted)
                .collect::<Vec<_>>(),
            [true],
            "{name}: reopened"
        );

        // Rejecting only the deletion leaves the link as it was.
        let mut document = common::load(&after);
        document
            .reject_revisions(Some(RevisionKind::Deleted), None, None, None)
            .unwrap();
        let mut original = common::load(&seed);
        original
            .reject_revisions(Some(RevisionKind::Deleted), None, None, None)
            .unwrap();
        assert_eq!(
            common::document_xml(&document),
            common::document_xml(&original),
            "{name}: rejected"
        );

        session.undo();
        assert!(export(&session.document) == before, "{name}: undo");
        session.redo();
        assert!(export(&session.document) == after, "{name}: redo");
    }
}

const PICTURE_CHAR: usize = '\u{fffc}'.len_utf8();

/// A picture marked deleted by another author, `<w:del>` around its run.
fn deleted_picture(id: u32, embed: &str) -> String {
    format!(
        r#"<w:del w:id="9{id}" w:author="Other" w:date="2026-01-01T00:00:00Z">{}</w:del>"#,
        inline_picture(id, embed)
    )
}

/// Untracked, Backspace and Delete remove a picture marked deleted as any
/// other: struck text is stepped over only while changes are tracked, and so
/// is a struck picture. Stepping over it deleted the text beyond instead.
#[test]
fn untracked_keys_remove_a_picture_marked_deleted() {
    let body = format!(
        "<w:p>{}{}{}</w:p>",
        text("AB"),
        deleted_picture(1, "rId10"),
        text("CD")
    );
    let bytes = common::package(&body, &[("m0.png", common::png())]);
    for (offset, direction) in [(2, "forward"), (2 + PICTURE_CHAR, "backward")] {
        let mut session = common::Session::new(common::load(&bytes));
        assert_eq!(objects(&session.document).len(), 1);
        delete_key(&mut session, 0, offset, direction).expect(direction);
        assert!(
            objects(&session.document).is_empty(),
            "{direction}: removed"
        );
        assert_eq!(kept_text(&session.document), "ABCD", "{direction}");
    }
    let document = common::load(&bytes);
    let target = objects(&document)[0].0;
    let found = jade_docx_editor::canvas_view::OffscreenDocumentView::inline_image_delete_target(
        &document,
        jade_selection::SelectionRange::collapsed(jade_selection::TextPosition::new(0, 2)),
        jade_docx_editor::commands::delete_text::DeleteDirection::Forward,
    );
    assert_eq!(found.map(|(object, _)| object), Some(target), "canvas");
}

/// Tracked, the caret steps over every picture already marked deleted, not
/// just the first, and takes the next one still there, as Word does.
#[test]
fn the_caret_steps_over_consecutive_deleted_pictures() {
    let media = [("m0.png", common::png()), ("m1.png", common::png())];
    // Delete before [P1 deleted][P2] marks P2.
    let body = format!(
        "<w:p>{}{}{}{}</w:p>",
        text("AB"),
        deleted_picture(1, "rId10"),
        inline_picture(2, "rId11"),
        text("CD")
    );
    let bytes = common::package(&body, &media);
    let mut session = common::Session::new(tracking(&bytes));
    delete_key(&mut session, 0, 2, "forward").expect("Delete");
    let marked: Vec<bool> = objects(&session.document).iter().map(|o| o.1).collect();
    assert_eq!(marked, [true, true], "P2 marked");
    assert_eq!(kept_text(&session.document), "ABCD");
    // The canvas pre-check: Backspace at AB| does not reach P2 after it.
    let document = tracking(&bytes);
    let found = jade_docx_editor::canvas_view::OffscreenDocumentView::inline_image_delete_target(
        &document,
        jade_selection::SelectionRange::collapsed(jade_selection::TextPosition::new(0, 2)),
        jade_docx_editor::commands::delete_text::DeleteDirection::Backward,
    );
    assert_eq!(found, None, "canvas Backspace");

    // Backspace after [P1][P2 deleted] marks P1.
    let body = format!(
        "<w:p>{}{}{}{}</w:p>",
        text("AB"),
        inline_picture(1, "rId10"),
        deleted_picture(2, "rId11"),
        text("CD")
    );
    let bytes = common::package(&body, &media);
    let mut session = common::Session::new(tracking(&bytes));
    delete_key(&mut session, 0, 2 + 2 * PICTURE_CHAR, "backward").expect("Backspace");
    let marked: Vec<bool> = objects(&session.document).iter().map(|o| o.1).collect();
    assert_eq!(marked, [true, true], "P1 marked");
    assert_eq!(kept_text(&session.document), "ABCD");
}

#[test]
fn a_tracked_delete_finds_the_picture_across_a_deleted_paragraph_mark() {
    use jade_docx_editor::commands::inline_objects::inline_object_beside_caret;
    use jade_selection::TextPosition;

    let body = format!(
        r#"<w:p><w:pPr><w:rPr><w:del w:id="20" w:author="B" w:date="2026-01-01T00:00:00Z"/></w:rPr></w:pPr>{}{}</w:p><w:p>{}{}</w:p>"#,
        text("AB"),
        inline_picture(1, "rId10"),
        inline_picture(2, "rId11"),
        text("CD"),
    );
    let session = open_tracking(&body, 2);
    let document = &session.document;
    let found = objects(document);
    assert_eq!(
        inline_object_beside_caret(document, TextPosition::new(0, 2 + PICTURE_CHAR), false),
        Some((found[1].0, TextPosition::new(1, PICTURE_CHAR))),
    );
    assert_eq!(
        inline_object_beside_caret(document, TextPosition::new(1, 0), true),
        Some((found[0].0, TextPosition::new(0, 2))),
    );
}

/// The revision marks of paragraph 0's runs, reopened, as (text, kind,
/// whether a deletion keeps an insertion layer).
fn reopened_marks(bytes: &[u8]) -> Vec<(String, Option<RevisionKind>, bool)> {
    common::load(bytes)
        .paragraph(0)
        .unwrap()
        .runs
        .iter()
        .filter(|run| !run.text.is_empty())
        .map(|run| {
            (
                run.text.clone(),
                run.revision.as_ref().map(|mark| mark.kind.clone()),
                run.revision
                    .as_ref()
                    .is_some_and(|mark| mark.is_deletion() && mark.insertion.is_some()),
            )
        })
        .collect()
}

/// Decides the revision `id` of `kind` on the model `span` of paragraph 0.
fn decide_span(
    document: &mut WordDocument,
    accept: bool,
    kind: RevisionKind,
    id: &str,
    span: (usize, usize),
) {
    let mut targets = jade_docx_editor::word_document::RevisionTargets::default();
    targets.add_run(0, span.0, span.1, Some(id.into()));
    document
        .decide_revisions(accept, Some(kind), None, None, None, Some(&targets))
        .unwrap();
}

#[test]
fn accepting_part_of_an_inserted_control_is_preserved_on_reopen() {
    let inserted = r#"<w:ins w:id="1" w:author="O"><w:sdt><w:sdtPr><w:alias w:val="Inner"/><w:id w:val="77"/></w:sdtPr><w:sdtContent><w:r><w:t>abcdef</w:t></w:r></w:sdtContent></w:sdt></w:ins>"#;
    for body in [
        format!("<w:p>{inserted}</w:p>"),
        format!(r#"<w:p><w:hyperlink w:anchor="x">{inserted}</w:hyperlink></w:p>"#),
        format!(
            r#"<w:p><w:hyperlink w:anchor="x"><w:sdt><w:sdtPr/><w:sdtContent>{inserted}</w:sdtContent></w:sdt></w:hyperlink></w:p>"#
        ),
    ] {
        let source = common::package(&body, &[]);
        for (span, expected) in [
            ((0, 2), [("ab", false), ("cdef", true)].as_slice()),
            (
                (2, 4),
                [("ab", true), ("cd", false), ("ef", true)].as_slice(),
            ),
            ((4, 6), [("abcd", true), ("ef", false)].as_slice()),
        ] {
            let mut document = common::load(&source);
            decide_span(&mut document, true, RevisionKind::Inserted, "1", span);
            let saved = export(&document);
            let xml = document_xml(&saved);
            let expected: Vec<_> = expected
                .iter()
                .map(|&(text, inserted)| {
                    (
                        text.to_string(),
                        inserted.then_some(RevisionKind::Inserted),
                        false,
                    )
                })
                .collect();
            assert_eq!(reopened_marks(&saved), expected, "{span:?}: {xml}");
            let parsed = roxmltree::Document::parse(&xml).unwrap();
            for node in parsed
                .descendants()
                .filter(|node| node.has_tag_name((W, "t")))
            {
                let control = node
                    .ancestors()
                    .find(|parent| parent.has_tag_name((W, "sdt")))
                    .unwrap_or_else(|| panic!("{span:?}: {xml}"));
                let label = control
                    .children()
                    .find(|child| child.has_tag_name((W, "sdtPr")))
                    .and_then(|properties| {
                        properties
                            .children()
                            .find(|child| child.has_tag_name((W, "alias")))
                    })
                    .and_then(|alias| alias.attribute((W, "val")));
                assert_eq!(label, Some("Inner"), "{span:?}: {xml}");
                assert!(
                    node.ancestors()
                        .filter(|parent| parent.has_tag_name((W, "ins")))
                        .count()
                        <= 1,
                    "{span:?}: {xml}"
                );
            }
        }
    }
}

/// Deciding one run's revision in a container takes only that run out of
/// the wrapper it no longer belongs in, not the wrapper's other runs with it.
#[test]
fn deciding_one_run_in_a_container_leaves_its_neighbours_revisions() {
    // (A) Accepting the insertion of a1 alone: a2 is still inserted.
    let body = r#"<w:p><w:hyperlink w:anchor="x"><w:ins w:id="1" w:author="O" w:date="2026-01-01T00:00:00Z"><w:r><w:t>b</w:t></w:r><w:del w:id="2" w:author="O" w:date="2026-01-01T00:00:00Z"><w:r><w:delText>a1</w:delText></w:r><w:r><w:rPr><w:b/></w:rPr><w:delText>a2</w:delText></w:r></w:del></w:ins></w:hyperlink></w:p>"#;
    let mut document = common::load(&common::package(body, &[]));
    decide_span(&mut document, true, RevisionKind::Inserted, "1", (1, 3));
    let live: Vec<_> = document
        .paragraph(0)
        .unwrap()
        .runs
        .iter()
        .map(|run| {
            (
                run.text.clone(),
                run.revision.as_ref().map(|mark| mark.kind.clone()),
                run.revision
                    .as_ref()
                    .is_some_and(|mark| mark.is_deletion() && mark.insertion.is_some()),
            )
        })
        .collect();
    assert_eq!(
        reopened_marks(&export(&document)),
        live,
        "(A): {}",
        document_xml(&export(&document))
    );

    // (B) Rejecting the deletion of a alone: b is still deleted.
    let body = r#"<w:p><w:hyperlink w:anchor="x"><w:del w:id="2" w:author="O" w:date="2026-01-01T00:00:00Z"><w:smartTag w:uri="u" w:element="e"><w:r><w:delText>b</w:delText></w:r><w:r><w:rPr><w:b/></w:rPr><w:delText>a</w:delText></w:r></w:smartTag></w:del></w:hyperlink></w:p>"#;
    let mut document = common::load(&common::package(body, &[]));
    decide_span(&mut document, false, RevisionKind::Deleted, "2", (1, 2));
    let saved = export(&document);
    assert_eq!(
        reopened_marks(&saved),
        [
            ("b".to_string(), Some(RevisionKind::Deleted), false),
            ("a".to_string(), None, false)
        ],
        "(B): {}",
        document_xml(&saved)
    );
}

/// A decided wrapper left with no runs, only markers, goes; the markers stay.
#[test]
fn a_decided_wrapper_keeps_no_markers_alone() {
    let body = r#"<w:p><w:hyperlink w:anchor="x"><w:r><w:t>link</w:t></w:r><w:del w:id="3" w:author="O" w:date="2026-01-01T00:00:00Z"><w:bookmarkStart w:id="0" w:name="bm"/><w:r><w:delText>gone</w:delText></w:r><w:bookmarkEnd w:id="0"/></w:del></w:hyperlink></w:p>"#;
    let mut document = common::load(&common::package(body, &[]));
    document
        .reject_revisions(Some(RevisionKind::Deleted), None, None, None)
        .unwrap();
    let xml = document_xml(&export(&document));
    assert!(!xml.contains("<w:del "), "{xml}");
    assert!(
        xml.contains(r#"<w:bookmarkStart w:id="0" w:name="bm"/>"#),
        "{xml}"
    );
    assert!(xml.contains(r#"<w:bookmarkEnd w:id="0"/>"#), "{xml}");
}

#[test]
fn deciding_one_run_preserves_the_properties_of_both_smart_tag_fragments() {
    let body = r#"<w:p><w:hyperlink w:anchor="x"><w:del w:id="2" w:author="O" w:date="2026-01-01T00:00:00Z"><w:smartTag w:uri="u" w:element="e"><w:smartTagPr><w:attr w:name="role" w:val="definition"/></w:smartTagPr><w:r><w:delText>b</w:delText></w:r><w:r><w:rPr><w:b/></w:rPr><w:delText>a</w:delText></w:r></w:smartTag></w:del></w:hyperlink></w:p>"#;
    for (start, end) in [(0, 1), (1, 2)] {
        let mut document = common::load(&common::package(body, &[]));
        decide_span(
            &mut document,
            false,
            RevisionKind::Deleted,
            "2",
            (start, end),
        );
        let xml = common::document_xml(&document);
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        let tags: Vec<_> = parsed
            .descendants()
            .filter(|node| node.has_tag_name((W, "smartTag")))
            .collect();
        assert_eq!(tags.len(), 2, "{xml}");
        for tag in tags {
            let properties = tag.first_element_child().unwrap();
            assert!(properties.has_tag_name((W, "smartTagPr")), "{xml}");
            let attr = properties.first_element_child().unwrap();
            assert!(attr.has_tag_name((W, "attr")), "{xml}");
            assert_eq!(attr.attribute((W, "val")), Some("definition"), "{xml}");
        }
        assert_eq!(
            parsed
                .descendants()
                .filter(|node| node.has_tag_name((W, "smartTagPr")))
                .count(),
            2,
            "{xml}"
        );
    }
}

#[test]
fn deciding_one_run_preserves_inline_content_control_properties() {
    let body = r#"<w:p><w:hyperlink w:anchor="x"><w:del w:id="2" w:author="O" w:date="2026-01-01T00:00:00Z"><w:sdt><w:sdtPr><w:id w:val="17"/><w:alias w:val="Legend"/></w:sdtPr><w:sdtContent><w:r><w:delText>b</w:delText></w:r><w:r><w:rPr><w:b/></w:rPr><w:delText>a</w:delText></w:r></w:sdtContent></w:sdt></w:del></w:hyperlink></w:p>"#;
    for (start, end) in [(0, 1), (1, 2)] {
        let mut document = common::load(&common::package(body, &[]));
        decide_span(
            &mut document,
            false,
            RevisionKind::Deleted,
            "2",
            (start, end),
        );
        let xml = common::document_xml(&document);
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        let tags: Vec<_> = parsed
            .descendants()
            .filter(|node| node.has_tag_name((W, "sdt")))
            .collect();
        assert_eq!(tags.len(), 2, "{xml}");
        for tag in tags {
            let properties = tag.first_element_child().unwrap();
            assert!(properties.has_tag_name((W, "sdtPr")), "{xml}");
            let alias = properties
                .children()
                .find(|node| node.has_tag_name((W, "alias")))
                .unwrap();
            assert_eq!(alias.attribute((W, "val")), Some("Legend"), "{xml}");
        }
        assert_eq!(
            parsed
                .descendants()
                .filter(|node| node.has_tag_name((W, "sdtPr")))
                .count(),
            2,
            "{xml}"
        );
        assert_eq!(
            parsed
                .descendants()
                .filter(
                    |node| node.has_tag_name((W, "id")) && node.attribute((W, "val")) == Some("17")
                )
                .count(),
            1,
            "{xml}"
        );
    }
}

mod grouping_revisions {
    use super::*;
    use jade_docx_editor::word::group::WordGroups;
    use jade_docx_editor::word::picture::PlacedObject;

    fn floating(id: u32, embed: &str, x: i64) -> String {
        floating_picture(id, embed).replace(
            "<wp:posOffset>0</wp:posOffset></wp:positionH>",
            &format!("<wp:posOffset>{x}</wp:posOffset></wp:positionH>"),
        )
    }

    fn placed(session: &common::Session) -> Vec<PlacedObject> {
        objects(&session.document)
            .into_iter()
            .enumerate()
            .map(|(index, (target, _))| PlacedObject {
                target,
                page: 0,
                x: 96.0 + 160.0 * index as f64,
                y: 96.0,
                width: 100.0,
                height: 50.0,
            })
            .collect()
    }

    /// A member, or a group, still carrying a revision is not grouped or
    /// ungrouped: removing it outright dropped the revision silently.
    #[test]
    fn objects_with_a_revision_are_not_grouped_or_ungrouped() {
        let media = [("m0.png", common::png()), ("m1.png", common::png())];
        for (name, second) in [
            (
                "inserted",
                format!(
                    r#"<w:ins w:id="7" w:author="Other" w:date="2026-01-01T00:00:00Z">{}</w:ins>"#,
                    floating(2, "rId11", 1500000)
                ),
            ),
            (
                "deleted",
                format!(
                    r#"<w:del w:id="7" w:author="Other" w:date="2026-01-01T00:00:00Z">{}</w:del>"#,
                    floating(2, "rId11", 1500000)
                ),
            ),
        ] {
            let body = format!(
                "<w:p>{}{second}{}</w:p>",
                floating(1, "rId10", 0),
                text("t")
            );
            for tracked in [false, true] {
                let bytes = common::package(&body, &media);
                let document = if tracked {
                    tracking(&bytes)
                } else {
                    common::load(&bytes)
                };
                let mut session = common::Session::new(document);
                let before = export(&session.document);
                let members = placed(&session);
                assert_eq!(members.len(), 2, "{name}");
                assert!(
                    session.group_objects(&members).is_err(),
                    "{name}, tracked {tracked}: refused"
                );
                assert!(export(&session.document) == before, "{name}: unchanged");
            }
        }

        // A group marked deleted is not ungrouped.
        let body = format!(
            "<w:p>{}{}{}</w:p>",
            floating(1, "rId10", 0),
            floating(2, "rId11", 1500000),
            text("t")
        );
        let mut session = common::Session::new(common::load(&common::package(&body, &media)));
        let members = placed(&session);
        session.group_objects(&members).expect("group");
        let grouped = export(&session.document);
        let mut session = common::Session::new(tracking(&grouped));
        let group = placed(&session)[0];
        session.run(Box::new(DeleteObjectCommand::new(group.target)));
        assert!(objects(&session.document)[0].1, "marked deleted");
        let before = export(&session.document);
        assert!(session.ungroup_object(group).is_err(), "ungroup refused");
        assert!(export(&session.document) == before, "unchanged");
    }
}

/// A content control, smart tag or custom XML element between a decided
/// revision and its runs keeps its properties and stays one element when
/// every run in it is decided alike; decided for some runs only, it is cut
/// with its properties in each piece. Split as a plain run list, its
/// properties went loose into the link and each run became a bare control.
#[test]
fn deciding_runs_in_a_control_keeps_the_control_whole() {
    let sdt = |runs: &str| {
        format!(
            r#"<w:sdt><w:sdtPr><w:alias w:val="cc"/><w:id w:val="77"/></w:sdtPr><w:sdtContent>{runs}</w:sdtContent></w:sdt>"#
        )
    };
    let smart_tag = |runs: &str| {
        format!(
            r#"<w:smartTag w:uri="u" w:element="e"><w:smartTagPr><w:attr w:name="n" w:val="v"/></w:smartTagPr>{runs}</w:smartTag>"#
        )
    };
    let custom_xml = |runs: &str| {
        format!(
            r#"<w:customXml w:element="e"><w:customXmlPr><w:attr w:name="n" w:val="v"/></w:customXmlPr>{runs}</w:customXml>"#
        )
    };
    type Wrap<'a> = &'a dyn Fn(&str) -> String;
    let cases: [(&str, &str, &str, RevisionKind, Wrap); 4] = [
        ("ins > sdt", "ins", "sdt", RevisionKind::Inserted, &sdt),
        ("del > sdt", "del", "sdt", RevisionKind::Deleted, &sdt),
        (
            "del > smartTag",
            "del",
            "smartTag",
            RevisionKind::Deleted,
            &smart_tag,
        ),
        (
            "ins > customXml",
            "ins",
            "customXml",
            RevisionKind::Inserted,
            &custom_xml,
        ),
    ];
    for (name, revision, control, kind, wrap) in cases {
        let text = if revision == "del" { "delText" } else { "t" };
        let runs = format!(
            r#"<w:r><w:{text}>a</w:{text}></w:r><w:r><w:rPr><w:b/></w:rPr><w:{text}>b</w:{text}></w:r>"#
        );
        let body = format!(
            r#"<w:p><w:hyperlink w:anchor="x"><w:{revision} w:id="1" w:author="O" w:date="2026-01-01T00:00:00Z">{}</w:{revision}></w:hyperlink></w:p>"#,
            wrap(&runs)
        );
        let bytes = common::package(&body, &[]);
        // Each `*Pr` sits in its control, and there are `count` controls.
        let check = |document: &WordDocument, count: usize, how: &str| {
            let xml = document_xml(&export(document));
            let parsed = roxmltree::Document::parse(&xml).unwrap();
            let controls = parsed
                .descendants()
                .filter(|node| node.has_tag_name((W, control)))
                .count();
            assert_eq!(controls, count, "{name}, {how}: {xml}");
            let properties: Vec<_> = parsed
                .descendants()
                .filter(|node| node.has_tag_name((W, format!("{control}Pr").as_str())))
                .collect();
            assert_eq!(properties.len(), count, "{name}, {how}: {xml}");
            assert!(
                properties
                    .iter()
                    .all(|node| node.parent().unwrap().has_tag_name((W, control))),
                "{name}, {how}: {xml}"
            );
            xml
        };

        // Accept All / Reject All.
        let mut document = common::load(&bytes);
        document
            .decide_revisions(kind == RevisionKind::Inserted, None, None, None, None, None)
            .unwrap();
        let xml = check(&document, 1, "whole");
        assert!(
            !xml.contains("<w:ins ") && !xml.contains("<w:del "),
            "{name}: {xml}"
        );
        assert_eq!(
            reopened_marks(&export(&document)),
            [("a".into(), None, false), ("b".into(), None, false)],
            "{name}, whole"
        );

        // Deciding a alone.
        let mut document = common::load(&bytes);
        decide_span(
            &mut document,
            kind == RevisionKind::Inserted,
            kind.clone(),
            "1",
            (0, 1),
        );
        check(&document, 2, "partial");
        assert_eq!(
            reopened_marks(&export(&document)),
            [("a".into(), None, false), ("b".into(), Some(kind), false)],
            "{name}, partial"
        );
    }
}

#[test]
fn accepting_all_revisions_keeps_nested_controls_whole() {
    let plain = r#"<w:r><w:t>b</w:t></w:r>"#;
    let ruby = concat!(
        r#"<w:r><w:ruby><w:rubyPr><w:hps w:val="10"/></w:rubyPr>"#,
        r#"<w:rt><w:r><w:t>bee</w:t></w:r></w:rt>"#,
        r#"<w:rubyBase><w:r><w:t>b</w:t></w:r></w:rubyBase></w:ruby></w:r>"#,
    );
    for (base, annotated) in [(plain, false), (ruby, true)] {
        let body = format!(
            concat!(
                r#"<w:p><w:hyperlink w:anchor="x"><w:ins w:id="1" w:author="O">"#,
                r#"<w:sdt><w:sdtPr><w:alias w:val="Outer"/><w:id w:val="77"/></w:sdtPr><w:sdtContent>"#,
                r#"<w:r><w:t>a</w:t></w:r><w:sdt><w:sdtPr><w:alias w:val="Inner"/><w:id w:val="88"/></w:sdtPr><w:sdtContent>"#,
                r#"{}<w:del w:id="2" w:author="O"><w:r><w:delText>c</w:delText></w:r></w:del>"#,
                r#"</w:sdtContent></w:sdt></w:sdtContent></w:sdt></w:ins></w:hyperlink></w:p>"#,
            ),
            base
        );
        let mut document = common::load(&common::package(&body, &[]));
        assert!(document.accept_revisions(None, None, None, None).unwrap() > 0);
        let saved = export(&document);
        let xml = document_xml(&saved);
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        let controls: Vec<_> = parsed
            .descendants()
            .filter(|node| node.has_tag_name((W, "sdt")))
            .collect();
        assert_eq!(controls.len(), 2, "{xml}");
        assert!(
            controls[1].ancestors().any(|node| node == controls[0]),
            "{xml}"
        );
        assert_eq!(
            xml.contains("<w:rt><w:r><w:t>bee</w:t>"),
            annotated,
            "{xml}"
        );
        assert_eq!(
            reopened_marks(&saved),
            vec![
                ("a".to_string(), None, false),
                ("b".to_string(), None, false)
            ],
            "{xml}"
        );
    }
}

/// The pieces a decision cuts from one revision, side by side again, are
/// one element, as the file had them: three runs left three `w:del`s.
#[test]
fn deciding_a_container_revision_leaves_one_piece_per_run_of_runs() {
    let body = r#"<w:p><w:hyperlink w:anchor="x"><w:ins w:id="1" w:author="O" w:date="2026-01-01T00:00:00Z"><w:r><w:t>b</w:t></w:r><w:del w:id="2" w:author="O" w:date="2026-01-01T00:00:00Z"><w:r><w:delText>a1</w:delText></w:r><w:r><w:rPr><w:b/></w:rPr><w:delText>a2</w:delText></w:r><w:r><w:rPr><w:i/></w:rPr><w:delText>a3</w:delText></w:r></w:del></w:ins></w:hyperlink></w:p>"#;
    let mut document = common::load(&common::package(body, &[]));
    document
        .accept_revisions(Some(RevisionKind::Inserted), None, None, None)
        .unwrap();
    let xml = document_xml(&export(&document));
    assert_eq!(xml.matches("<w:del ").count(), 1, "{xml}");
    assert!(!xml.contains("<w:ins "), "{xml}");
}

#[test]
fn a_partly_decided_control_keeps_the_bookmark_around_its_text() {
    let body = concat!(
        r#"<w:p><w:hyperlink w:anchor="kept"><w:ins w:id="1" w:author="O">"#,
        r#"<w:sdt><w:sdtPr><w:alias w:val="tag"/><w:id w:val="77"/></w:sdtPr><w:sdtContent>"#,
        r#"<w:bookmarkStart w:id="42" w:name="kept"/><w:r><w:t>a</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:b/></w:rPr><w:t>b</w:t></w:r><w:bookmarkEnd w:id="42"/>"#,
        r#"</w:sdtContent></w:sdt></w:ins></w:hyperlink></w:p>"#,
    );
    let bytes = common::package(body, &[]);
    for (start, end) in [(0, 1), (1, 2)] {
        let mut document = common::load(&bytes);
        decide_span(
            &mut document,
            true,
            RevisionKind::Inserted,
            "1",
            (start, end),
        );
        let saved = export(&document);
        let xml = document_xml(&saved);
        let opening = xml
            .find(r#"<w:bookmarkStart w:id="42""#)
            .unwrap_or_else(|| panic!("{xml}"));
        let closing = xml
            .find(r#"<w:bookmarkEnd w:id="42""#)
            .unwrap_or_else(|| panic!("{xml}"));
        assert!(xml[opening..closing].contains("<w:t>a</w:t>"), "{xml}");
        assert!(xml[opening..closing].contains("<w:t>b</w:t>"), "{xml}");
        let reopened = common::load(&saved);
        assert_eq!(document_xml(&export(&reopened)), xml);
    }
}

/// Untracked, the canvas takes the same picture the headless path does:
/// none for Delete in front of a space before one, or for Backspace before
/// one, which is after the caret.
#[test]
fn the_canvas_takes_the_picture_the_headless_path_does() {
    let body = format!(
        "<w:p>{}{}{}{}</w:p>",
        text("AB "),
        inline_picture(1, "rId10"),
        text("CD"),
        inline_picture(2, "rId11"),
    );
    let document = common::load(&common::package(
        &body,
        &[("m0.png", common::png()), ("m1.png", common::png())],
    ));
    for (offset, direction) in [
        (
            2,
            jade_docx_editor::commands::delete_text::DeleteDirection::Forward,
        ),
        (
            3,
            jade_docx_editor::commands::delete_text::DeleteDirection::Backward,
        ),
    ] {
        let found =
            jade_docx_editor::canvas_view::OffscreenDocumentView::inline_image_delete_target(
                &document,
                jade_selection::SelectionRange::collapsed(jade_selection::TextPosition::new(
                    0, offset,
                )),
                direction,
            );
        assert_eq!(found, None, "{offset} {direction:?}");
    }
}
