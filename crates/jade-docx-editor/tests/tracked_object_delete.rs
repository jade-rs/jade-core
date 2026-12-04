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
    let _ = session.try_run(Box::new(DeleteObjectCommand::new(target)));
    assert!(export(&session.document) == once);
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
