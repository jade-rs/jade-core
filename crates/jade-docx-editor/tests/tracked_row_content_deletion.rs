use jade_docx_editor::headless_api::{
    apply_headless_commands_with_executor_to_document, execute_headless_queries_on_document,
};
use jade_docx_editor::word_document::RevisionSession;
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest, HeadlessQueryRequest};

mod common;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn tracked_table_edit(row_only: bool, first_cell_content: &str) -> common::Session {
    tracked_table_edit_with_media(row_only, first_cell_content, &[])
}

fn tracked_table_edit_with_media(
    row_only: bool,
    first_cell_content: &str,
    media: &[(&str, Vec<u8>)],
) -> common::Session {
    let body = format!(
        r#"<w:tbl>
<w:tblPr/>
<w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>
<w:tr><w:tc><w:p><w:r><w:t>first</w:t></w:r>{first_cell_content}</w:p></w:tc></w:tr>
<w:tr><w:tc><w:p><w:r><w:t>second</w:t></w:r></w:p></w:tc></w:tr>
</w:tbl><w:p><w:r><w:t>after</w:t></w:r></w:p>"#
    );
    let mut session = common::Session::open(&body, media);
    session.document.set_revision_session(Some(RevisionSession {
        author: Some("Reviewer".into()),
        date: Some("2026-12-05T00:00:00Z".into()),
        ..Default::default()
    }));
    let command = if row_only {
        HeadlessCommand::DeleteTableRow {
            table_order_index: 0,
            row_index: 0,
        }
    } else {
        HeadlessCommand::DeleteTable {
            table_order_index: 0,
        }
    };
    apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &HeadlessEditRequest {
            commands: vec![command],
        },
    )
    .unwrap();
    session
}

fn assert_deleted_rows(xml: &str, expected: &[&str]) {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    let deleted_rows: Vec<_> = parsed
        .descendants()
        .filter(|row| {
            row.has_tag_name((W, "tr"))
                && row.children().any(|child| {
                    child.has_tag_name((W, "trPr"))
                        && child.children().any(|mark| mark.has_tag_name((W, "del")))
                })
        })
        .collect();
    assert_eq!(deleted_rows.len(), expected.len(), "{xml}");
    for (row, expected_text) in deleted_rows.into_iter().zip(expected) {
        assert!(
            row.descendants().any(|node| {
                node.has_tag_name((W, "delText"))
                    && node.text() == Some(expected_text)
                    && node
                        .ancestors()
                        .any(|parent| parent.has_tag_name((W, "del")))
            }),
            "{xml}"
        );
        assert!(
            row.descendants().any(|node| {
                node.has_tag_name((W, "del"))
                    && node.parent().is_some_and(|p| p.has_tag_name((W, "rPr")))
                    && node
                        .parent()
                        .and_then(|p| p.parent())
                        .is_some_and(|p| p.has_tag_name((W, "pPr")))
            }),
            "{xml}"
        );
    }
}

#[test]
fn deleting_a_row_tracks_its_text_and_paragraph_mark() {
    let xml = common::document_xml(&tracked_table_edit(true, "").document);
    assert!(xml.contains("<w:t>second</w:t>"), "{xml}");
    assert_deleted_rows(&xml, &["first"]);
}

#[test]
fn deleting_a_table_tracks_all_rows_text_and_marks() {
    let xml = common::document_xml(&tracked_table_edit(false, "").document);
    assert_deleted_rows(&xml, &["first", "second"]);
}

#[test]
fn deleting_a_row_cancels_the_reviewers_inserted_text() {
    let session = tracked_table_edit(
        true,
        r#"<w:ins w:id="20" w:author="Reviewer"><w:r><w:t>own added text</w:t></w:r></w:ins>"#,
    );
    let xml = common::document_xml(&session.document);
    assert!(!xml.contains("own added text"), "{xml}");
    assert_deleted_rows(&xml, &["first"]);
}

#[test]
fn deciding_a_reloaded_row_leaves_earlier_changes_independent() {
    let session = tracked_table_edit(
        true,
        concat!(
            r#"<w:del w:id="20" w:author="Reviewer" w:date="2026-12-05T00:00:00Z"><w:r><w:delText>older deletion</w:delText></w:r></w:del>"#,
            r#"<w:ins w:id="21" w:author="Other"><w:r><w:t>other insertion</w:t></w:r></w:ins>"#,
        ),
    );
    let saved = session.document.export_docx().unwrap();
    let mut rejected = common::load(&saved);
    let query: HeadlessQueryRequest = serde_json::from_str(
        r#"{"queries":[{"type":"revisions","start_revision":0,"max_revisions":20}]}"#,
    )
    .unwrap();
    let response =
        serde_json::to_value(execute_headless_queries_on_document(&rejected, &query).unwrap())
            .unwrap();
    let revisions = response["results"][0]["revisions"].as_array().unwrap();
    assert_eq!(revisions.len(), 3, "{response}");
    for kind in ["deletedRow", "deleted", "inserted"] {
        assert!(
            revisions.iter().any(|revision| revision["kind"] == kind),
            "{response}"
        );
    }
    let row_id = rejected.table_row_revisions()[0].mark.id.clone().unwrap();
    rejected
        .reject_revisions(None, None, None, Some(&row_id))
        .unwrap();
    let xml = common::document_xml(&rejected);
    assert!(rejected.table_row_revisions().is_empty(), "{xml}");
    assert!(xml.contains("<w:t>first</w:t>"), "{xml}");
    assert!(
        xml.contains("<w:delText>older deletion</w:delText>"),
        "{xml}"
    );
    assert!(xml.contains("<w:t>other insertion</w:t>"), "{xml}");
    assert!(xml.contains("w:author=\"Other\""), "{xml}");
    assert!(!xml.contains("<w:delText>first"), "{xml}");
    assert!(!xml.contains("jrow:row"), "{xml}");

    let mut accepted = common::load(&saved);
    accepted
        .accept_revisions(None, None, None, Some(&row_id))
        .unwrap();
    let xml = common::document_xml(&accepted);
    assert!(accepted.table_row_revisions().is_empty(), "{xml}");
    assert!(xml.contains("<w:t>second</w:t>"), "{xml}");
    assert!(!xml.contains("first"), "{xml}");
    assert!(!xml.contains("older deletion"), "{xml}");
    assert!(!xml.contains("other insertion"), "{xml}");
}

#[test]
fn undo_and_redo_keep_row_content_marks_byte_exact() {
    let mut session = tracked_table_edit(true, "");
    let deleted = session.document.export_docx().unwrap();
    session.undo();
    let xml = session.xml();
    assert!(xml.contains("<w:t>first</w:t>"), "{xml}");
    assert!(!xml.contains("jrow:row"), "{xml}");
    session.redo();
    assert_eq!(session.document.export_docx().unwrap(), deleted);
}

#[test]
fn a_drawing_in_a_deleted_row_is_kept_under_the_deletion_until_review() {
    let picture = common::floating_picture("TrackedRowPicture", "", "");
    let session = tracked_table_edit_with_media(true, &picture, &[("pixel.png", common::png())]);
    let saved = session.document.export_docx().unwrap();
    let xml = common::part(&saved, "word/document.xml");
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let drawing = parsed
        .descendants()
        .find(|node| node.has_tag_name((W, "drawing")))
        .unwrap();
    assert!(
        drawing
            .ancestors()
            .any(|node| node.has_tag_name((W, "del"))),
        "{xml}"
    );

    let mut rejected = common::load(&saved);
    let row_id = rejected.table_row_revisions()[0].mark.id.clone().unwrap();
    rejected
        .reject_revisions(None, None, None, Some(&row_id))
        .unwrap();
    let xml = common::document_xml(&rejected);
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let drawing = parsed
        .descendants()
        .find(|node| node.has_tag_name((W, "drawing")))
        .unwrap();
    assert!(
        !drawing
            .ancestors()
            .any(|node| node.has_tag_name((W, "del"))),
        "{xml}"
    );
    assert!(xml.contains("TrackedRowPicture"), "{xml}");
}

#[test]
fn deciding_all_changes_in_a_deleted_table_keeps_body_paragraphs_separate() {
    let saved = tracked_table_edit(false, "")
        .document
        .export_docx()
        .unwrap();
    for accept in [false, true] {
        let mut document = common::load(&saved);
        document
            .decide_revisions(accept, None, None, None, None, None)
            .unwrap();
        let xml = common::document_xml(&document);
        assert!(document.table_row_revisions().is_empty(), "{xml}");
        assert!(
            xml.contains("<w:p><w:r><w:t>after</w:t></w:r></w:p>"),
            "{xml}"
        );
        assert_eq!(xml.contains("<w:tbl>"), !accept, "{xml}");
        assert_eq!(xml.contains("<w:t>first</w:t>"), !accept, "{xml}");
        assert_eq!(xml.contains("<w:t>second</w:t>"), !accept, "{xml}");
    }
}
