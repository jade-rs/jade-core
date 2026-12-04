use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::RevisionSession;
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};

mod common;

const BODY: &str = concat!(
    "<w:p><w:r><w:t>before</w:t></w:r></w:p>",
    r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid>"#,
    "<w:tr><w:tc><w:p><w:r><w:t>first</w:t></w:r></w:p></w:tc></w:tr>",
    "<w:tr><w:tc><w:p><w:r><w:t>second</w:t></w:r></w:p></w:tc></w:tr>",
    "</w:tbl><w:p><w:r><w:t>after</w:t></w:r></w:p>"
);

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

fn comment(start_paragraph: usize, end_paragraph: usize, text: &str) -> HeadlessCommand {
    HeadlessCommand::AddComment {
        start_paragraph,
        start_offset: Some(1),
        end_paragraph,
        end_offset: Some(3),
        text: text.into(),
        author: Some("Reviewer".into()),
        initials: None,
        date: Some("2026-12-05T00:00:00Z".into()),
    }
}

#[test]
fn removing_a_table_reference_removes_its_cross_boundary_comment() {
    for (whole_table, tracked_row) in [(false, false), (true, false), (false, true)] {
        let mut session = common::Session::open(BODY, &[]);
        apply(&mut session, comment(0, 1, "spans the table boundary"));
        let removed_id = session.document.comments.keys().next().unwrap().clone();
        apply(&mut session, comment(3, 3, "keep me"));
        let kept_id = session
            .document
            .comments
            .keys()
            .find(|id| **id != removed_id)
            .unwrap()
            .clone();
        let removed_start = format!(r#"<w:commentRangeStart w:id="{removed_id}""#);
        let removed_reference = format!(r#"<w:commentReference w:id="{removed_id}""#);
        let kept_reference = format!(r#"<w:commentReference w:id="{kept_id}""#);
        let initial = session.document.export_docx().unwrap();
        let initial_xml = common::document_xml(&session.document);
        assert!(initial_xml.contains(&removed_start));
        assert!(initial_xml.contains(&removed_reference));
        assert_eq!(session.document.comments.len(), 2);
        if tracked_row {
            session.document.set_revision_session(Some(RevisionSession {
                author: Some("Reviewer".into()),
                date: Some("2026-12-05T00:00:00Z".into()),
                ..Default::default()
            }));
        }
        let command = if whole_table {
            HeadlessCommand::DeleteTable {
                table_order_index: 0,
            }
        } else {
            HeadlessCommand::DeleteTableRow {
                table_order_index: 0,
                row_index: 0,
            }
        };
        apply(&mut session, command);
        if tracked_row {
            assert_eq!(session.document.comments.len(), 2);
        }
        let before_review = session.document.export_docx().unwrap();
        if tracked_row {
            apply(
                &mut session,
                serde_json::from_str(r#"{"type":"accept_revisions"}"#).unwrap(),
            );
        }
        let after = session.document.export_docx().unwrap();
        let reopened = common::load(&after);
        assert_eq!(
            reopened.comments.len(),
            1,
            "whole_table={whole_table} tracked_row={tracked_row}"
        );
        let after_xml = common::document_xml(&reopened);
        assert!(!after_xml.contains(&removed_start), "{after_xml}");
        assert!(after_xml.contains(&kept_reference), "{after_xml}");
        session.undo();
        assert_eq!(
            session.document.export_docx().unwrap(),
            if tracked_row { before_review } else { initial }
        );
        session.redo();
        assert_eq!(session.document.export_docx().unwrap(), after);
    }
}
