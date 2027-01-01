//! Removing a comment takes out its range markers and reference run and
//! nothing else: a VML shape, DrawingML anchor, OLE object, alternate content
//! or field in the same paragraph is saved exactly as it was read (#1391).

use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};

mod common;

const V: &str = "urn:schemas-microsoft-com:vml";

fn apply(session: &mut common::Session, command: HeadlessCommand) {
    session.selection = apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &HeadlessEditRequest {
            commands: vec![command],
        },
    )
    .unwrap();
}

/// Each object as Word writes it, in its own run (or runs, for a field).
fn objects() -> Vec<(&'static str, String)> {
    let pict = format!(
        r#"<w:r><w:pict><v:shape xmlns:v="{V}" id="comment-shape" style="position:absolute;margin-left:0;margin-top:0;width:72pt;height:36pt"><v:textbox><w:txbxContent><w:p><w:r><w:t>in the box</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r>"#
    );
    // As serialized: an empty `a:blip` is self-closed.
    let anchor = common::floating_picture("Picture 1", "", "").replace("\"></a:blip>", "\"/>");
    let object = format!(
        r#"<w:r><w:object w:dxaOrig="1440" w:dyaOrig="720"><v:shape xmlns:v="{V}" id="_x0000_i1025" style="width:72pt;height:36pt"><v:imagedata r:id="rId10"/></v:shape></w:object></w:r>"#
    );
    let alternate = format!(
        r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251660288" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/><wp:docPr id="7" name="Text Box 7"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:rect xmlns:v="{V}" id="Text Box 7" style="position:absolute;width:72pt;height:36pt;z-index:251660288"><v:textbox><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></v:textbox></v:rect></w:pict></mc:Fallback></mc:AlternateContent></w:r>"#
    );
    let field = concat!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> DATE \@ "yyyy" </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        "<w:r><w:t>2026</w:t></w:r>",
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
    )
    .to_string();
    let simple_field =
        r#"<w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple>"#.to_string();
    vec![
        ("VML text box", pict),
        ("DrawingML anchor", anchor),
        ("OLE object", object),
        ("alternate content", alternate),
        ("complex field", field),
        ("simple field", simple_field),
    ]
}

/// `xml` without the comment's range markers and the run holding its
/// reference: all a removal may change.
fn without_comment(xml: &str, id: &str) -> String {
    let mut out = xml
        .replace(&format!(r#"<w:commentRangeStart w:id="{id}"/>"#), "")
        .replace(&format!(r#"<w:commentRangeEnd w:id="{id}"/>"#), "");
    let reference = format!(r#"<w:commentReference w:id="{id}"/>"#);
    let at = out.find(&reference).expect("a comment reference");
    let start = [out[..at].rfind("<w:r>"), out[..at].rfind("<w:r ")]
        .into_iter()
        .flatten()
        .max()
        .expect("the reference's run");
    let end = at + out[at..].find("</w:r>").expect("the reference run's end") + "</w:r>".len();
    out.replace_range(start..end, "");
    out
}

fn text_len(session: &common::Session, paragraph: usize) -> usize {
    let paragraph = session.document.paragraph(paragraph).expect("a paragraph");
    paragraph.runs.iter().map(|run| run.text.len()).sum()
}

fn first_comment_id(session: &common::Session) -> String {
    session.document.comments.keys().next().unwrap().clone()
}

#[test]
fn deleting_a_comment_leaves_the_rest_of_its_paragraph_as_saved() {
    // The comment covers text before the object, then text on both sides of it.
    for (name, object) in objects() {
        for (start, end) in [(1, Some(3)), (2, None)] {
            let body =
                format!("<w:p><w:r><w:t>host</w:t></w:r>{object}<w:r><w:t>tail</w:t></w:r></w:p>");
            let mut session = common::Session::open(&body, &[("image1.png", common::png())]);
            // A date's result is text before the tail; a picture is not.
            let end = end.unwrap_or_else(|| text_len(&session, 0) - 1);
            apply(
                &mut session,
                HeadlessCommand::AddComment {
                    start_paragraph: 0,
                    start_offset: Some(start),
                    end_paragraph: 0,
                    end_offset: Some(end),
                    text: "Leave the object alone".into(),
                    author: Some("Reviewer".into()),
                    initials: None,
                    date: Some("2026-12-05T00:00:00Z".into()),
                },
            );
            let id = first_comment_id(&session);
            let commented = session.document.export_docx().unwrap();
            let commented_xml = common::part(&commented, "word/document.xml");
            assert!(
                commented_xml.contains(&object),
                "{name} {start}..{end}: {commented_xml}"
            );

            apply(
                &mut session,
                HeadlessCommand::DeleteComment {
                    comment_id: id.clone(),
                },
            );
            let deleted = session.document.export_docx().unwrap();
            let deleted_xml = common::part(&deleted, "word/document.xml");
            assert_eq!(
                deleted_xml,
                without_comment(&commented_xml, &id),
                "{name} {start}..{end}"
            );

            let reopened = common::load(&deleted);
            assert!(reopened.comments.is_empty(), "{name} {start}..{end}");
            assert_eq!(
                common::document_xml(&reopened),
                deleted_xml,
                "{name} {start}..{end}: after reopening"
            );

            session.undo();
            assert_eq!(
                session.document.export_docx().unwrap(),
                commented,
                "{name} {start}..{end}: undo"
            );
            session.redo();
            assert_eq!(
                session.document.export_docx().unwrap(),
                deleted,
                "{name} {start}..{end}: redo"
            );
        }
    }
}

#[test]
fn resolving_or_editing_a_comment_leaves_its_paragraph_as_saved() {
    for (name, object) in objects() {
        let body =
            format!("<w:p><w:r><w:t>host</w:t></w:r>{object}<w:r><w:t>tail</w:t></w:r></w:p>");
        let mut session = common::Session::open(&body, &[("image1.png", common::png())]);
        apply(
            &mut session,
            HeadlessCommand::AddComment {
                start_paragraph: 0,
                start_offset: Some(1),
                end_paragraph: 0,
                end_offset: Some(7),
                text: "Leave the object alone".into(),
                author: Some("Reviewer".into()),
                initials: None,
                date: Some("2026-12-05T00:00:00Z".into()),
            },
        );
        let id = first_comment_id(&session);
        let commented = session.document.export_docx().unwrap();
        let commented_xml = common::part(&commented, "word/document.xml");
        for command in [
            HeadlessCommand::ResolveComment {
                comment_id: id.clone(),
                resolved: true,
            },
            HeadlessCommand::UpdateComment {
                comment_id: id.clone(),
                text: "Edited".into(),
            },
        ] {
            apply(&mut session, command);
            let changed = session.document.export_docx().unwrap();
            assert_eq!(
                common::part(&changed, "word/document.xml"),
                commented_xml,
                "{name}"
            );
            session.undo();
            assert_eq!(session.document.export_docx().unwrap(), commented, "{name}");
            session.redo();
            assert_eq!(session.document.export_docx().unwrap(), changed, "{name}");
            session.undo();
        }
    }
}

#[test]
fn deleting_a_comment_ending_beside_an_object_leaves_that_paragraph_as_saved() {
    for (name, object) in objects() {
        let body = format!(
            "<w:p><w:r><w:t>before</w:t></w:r></w:p><w:p>{object}<w:r><w:t>host</w:t></w:r></w:p>"
        );
        let mut session = common::Session::open(&body, &[("image1.png", common::png())]);
        let end = text_len(&session, 1) - 1;
        apply(
            &mut session,
            HeadlessCommand::AddComment {
                start_paragraph: 0,
                start_offset: Some(3),
                end_paragraph: 1,
                end_offset: Some(end),
                text: "Across paragraphs".into(),
                author: Some("Reviewer".into()),
                initials: None,
                date: Some("2026-12-05T00:00:00Z".into()),
            },
        );
        let id = first_comment_id(&session);
        let commented = session.document.export_docx().unwrap();
        let commented_xml = common::part(&commented, "word/document.xml");
        assert!(commented_xml.contains(&object), "{name}: {commented_xml}");
        apply(
            &mut session,
            HeadlessCommand::DeleteComment {
                comment_id: id.clone(),
            },
        );
        let deleted = session.document.export_docx().unwrap();
        let deleted_xml = common::part(&deleted, "word/document.xml");
        assert_eq!(deleted_xml, without_comment(&commented_xml, &id), "{name}");
        assert_eq!(
            common::document_xml(&common::load(&deleted)),
            deleted_xml,
            "{name}"
        );
        session.undo();
        assert_eq!(
            session.document.export_docx().unwrap(),
            commented,
            "{name}: undo"
        );
        session.redo();
        assert_eq!(
            session.document.export_docx().unwrap(),
            deleted,
            "{name}: redo"
        );
    }
}
