//! A picture, link or note that an edit took out is not in the saved file,
//! where whoever receives it could find it. Undo still brings it back.

mod common;

use common::{load, package, png, with_part, Session};
use jade_docx_editor::commands::hyperlink::InsertHyperlinkCommand;
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::RevisionSession;
use jade_docx_headless_api::HeadlessEditRequest;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use serde_json::{json, Value};

fn run(session: &mut Session, command: Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": [command] })).unwrap();
    session.selection = apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &request,
    )
    .unwrap();
}

fn record(session: &mut Session, on: bool) {
    session
        .document
        .set_revision_session(on.then(|| RevisionSession {
            author: Some("Reviewer".into()),
            ..RevisionSession::default()
        }));
}

/// Every part of the saved file that contains `needle`, by name or content.
fn holding(session: &Session, needle: &str) -> Vec<String> {
    let bytes = session.document.export_docx().unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut found = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut content = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut content).unwrap();
        if name.contains(needle) || String::from_utf8_lossy(&content).contains(needle) {
            found.push(name);
        }
    }
    found
}

fn delete(paragraph: usize, length: usize) -> Value {
    json!({ "type": "replace_range", "start_paragraph": paragraph, "start_offset": 0,
            "end_paragraph": paragraph, "end_offset": length, "text": "" })
}

/// Removes with and without recording, and checks that `needle` is in the
/// file until the text it was on is gone for good.
fn leaves(
    body: &str,
    media: &[(&str, Vec<u8>)],
    setup: impl Fn(&mut Session),
    deletion: Value,
    needle: &str,
) {
    package_leaves(&package(body, media), setup, deletion, needle);
}

fn package_leaves(file: &[u8], setup: impl Fn(&mut Session), deletion: Value, needle: &str) {
    for recording in [false, true] {
        let mut session = Session::new(load(file));
        setup(&mut session);
        record(&mut session, recording);
        let before = holding(&session, needle);
        assert!(!before.is_empty(), "{needle} is there to begin with");
        run(&mut session, deletion.clone());
        if recording {
            assert_eq!(
                holding(&session, needle),
                before,
                "a recorded deletion keeps it"
            );
            run(&mut session, json!({ "type": "accept_revisions" }));
        }
        assert_eq!(
            holding(&session, needle),
            Vec::<String>::new(),
            "recording {recording}: {}",
            session.xml()
        );
        session.undo();
        assert_eq!(
            holding(&session, needle),
            before,
            "undo, recording {recording}"
        );
    }
}

const TEXT: &str = "<w:p><w:r><w:t>Text</w:t></w:r></w:p><w:p><w:r><w:t>Stays</w:t></w:r></w:p>";

#[test]
fn a_deleted_picture_leaves_the_file() {
    let picture = r#"<w:r><w:drawing><wp:inline><wp:extent cx="952500" cy="476250"/><wp:docPr id="1" name="p"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="1" name="p"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId10"/></pic:blipFill><pic:spPr/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;
    let body = format!("<w:p>{picture}</w:p><w:p><w:r><w:t>Stays</w:t></w:r></w:p>");
    let deletion = json!({ "type": "delete_text", "paragraph": 0, "offset": 0,
                           "direction": "forward", "count": 1 });
    leaves(
        &body,
        &[("secret.png", png())],
        |_| {},
        deletion,
        "secret.png",
    );
}

/// The data of a diagram names its drawing by a relationship of the document,
/// which the document itself does not name.
#[test]
fn the_drawing_of_a_deleted_diagram_leaves_the_file() {
    let diagram = r#"<w:r><w:drawing><wp:inline><wp:extent cx="952500" cy="476250"/><wp:docPr id="1" name="d"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/diagram"><dgm:relIds xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" r:dm="rId10" r:lo="rId12" r:qs="rId12" r:cs="rId12"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;
    let body = format!("<w:p>{diagram}</w:p><w:p><w:r><w:t>Stays</w:t></w:r></w:p>");
    let data = r#"<dgm:dataModel xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><dgm:ptLst/><dgm:extLst><a:ext uri="http://schemas.microsoft.com/office/drawing/2008/diagram"><dsp:dataModelExt xmlns:dsp="http://schemas.microsoft.com/office/drawing/2008/diagram" relId="rId11"/></a:ext></dgm:extLst></dgm:dataModel>"#;
    let media = [
        ("data.xml", data.into()),
        ("secret.xml", b"<drawing/>".to_vec()),
        ("layout.xml", b"<layout/>".to_vec()),
    ];
    let file = with_part(
        &package(&body, &media),
        "word/_rels/document.xml.rels",
        |rels| {
            rels.replace(
                r#"/image" Target="media/data"#,
                r#"/diagramData" Target="media/data"#,
            )
            .replace(
                r#"/image" Target="media/secret"#,
                r#"/diagramDrawing" Target="media/secret"#,
            )
            .replace(
                r#"/image" Target="media/layout"#,
                r#"/diagramLayout" Target="media/layout"#,
            )
        },
    );
    let deletion = json!({ "type": "delete_text", "paragraph": 0, "offset": 0,
                           "direction": "forward", "count": 1 });
    package_leaves(&file, |_| {}, deletion, "secret.xml");
}

#[test]
fn the_address_of_a_deleted_link_leaves_the_file() {
    let link = |session: &mut Session| {
        let range = SelectionRange::new(TextPosition::new(0, 0), TextPosition::new(0, 4));
        let target = "https://internal.example/".to_string();
        session.run(Box::new(InsertHyperlinkCommand::new(
            range, None, target, None,
        )));
    };
    leaves(TEXT, &[], link, delete(0, 4), "internal.example");
}

#[test]
fn the_body_of_a_deleted_note_leaves_the_file() {
    let note = |session: &mut Session| {
        run(
            session,
            json!({ "type": "insert_footnote", "paragraph": 0, "offset": 4, "text": "privileged" }),
        )
    };
    leaves(TEXT, &[], note, delete(0, 5), "privileged");
}

#[test]
fn what_nothing_used_when_the_file_was_opened_stays() {
    let mut session = Session::open(TEXT, &[("unused.png", png())]);
    let before = holding(&session, "unused.png");
    assert!(!before.is_empty());
    run(&mut session, delete(0, 4));
    assert_eq!(holding(&session, "unused.png"), before);
}
