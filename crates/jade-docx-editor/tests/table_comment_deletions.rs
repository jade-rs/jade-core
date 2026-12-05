use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::{RevisionSession, WordDocument};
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

#[test]
fn removing_a_row_with_the_comment_start_moves_it_to_surviving_content() {
    for (row, expected_first_text) in [(0, "second"), (1, "aft")] {
        for tracked in [false, true] {
            let mut session = common::Session::open(BODY, &[]);
            apply(&mut session, comment(row + 1, 3, "keep the comment"));
            let id = session.document.comments.keys().next().unwrap().clone();
            let start = format!(r#"<w:commentRangeStart w:id="{id}""#);
            let end = format!(r#"<w:commentRangeEnd w:id="{id}""#);
            let reference = format!(r#"<w:commentReference w:id="{id}""#);
            let initial = session.document.export_docx().unwrap();
            if tracked {
                session.document.set_revision_session(Some(RevisionSession {
                    author: Some("Reviewer".into()),
                    date: Some("2026-12-05T00:00:00Z".into()),
                    ..Default::default()
                }));
            }
            apply(
                &mut session,
                HeadlessCommand::DeleteTableRow {
                    table_order_index: 0,
                    row_index: row,
                },
            );
            let before_review = session.document.export_docx().unwrap();
            if tracked {
                assert!(common::document_xml(&session.document).contains(&start));
                apply(
                    &mut session,
                    serde_json::from_str(r#"{"type":"accept_revisions"}"#).unwrap(),
                );
            }
            let after = session.document.export_docx().unwrap();
            let reopened = common::load(&after);
            assert!(reopened.comments.contains_key(&id));
            let anchors = |document: &WordDocument| {
                (0..document.paragraph_count())
                    .filter_map(|index| {
                        let range = document
                            .paragraph(index)?
                            .comment_ranges
                            .iter()
                            .find(|range| range.id == id)?;
                        Some((index, range.start, range.end))
                    })
                    .collect::<Vec<_>>()
            };
            let live = anchors(&session.document);
            assert_eq!(
                live.first().map(|&(index, start, _)| (index, start)),
                Some((row + 1, 0))
            );
            assert_eq!(anchors(&reopened), live);
            let xml = common::document_xml(&reopened);
            assert_eq!(
                xml.matches(&start).count(),
                1,
                "row={row} tracked={tracked}: {xml}"
            );
            let (before_start, after_start) = xml.split_once(&start).unwrap();
            let (_, before_start_in_paragraph) = before_start.rsplit_once("<w:p").unwrap();
            assert!(!before_start_in_paragraph.contains("<w:t>"), "{xml}");
            let (rest_of_paragraph, _) = after_start.split_once("</w:p>").unwrap();
            assert!(
                rest_of_paragraph.contains(&format!("<w:t>{expected_first_text}</w:t>")),
                "{xml}"
            );
            assert!(after_start.contains(&end), "{xml}");
            assert!(after_start.contains(&reference), "{xml}");
            session.undo();
            assert_eq!(
                session.document.export_docx().unwrap(),
                if tracked { before_review } else { initial }
            );
            session.redo();
            assert_eq!(session.document.export_docx().unwrap(), after);
        }
    }
}
