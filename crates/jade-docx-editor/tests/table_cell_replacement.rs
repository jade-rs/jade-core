use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
use jade_docx_layout::selection::{SelectionRange, TextPosition};

use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::{RevisionSession, WordDocument};

mod common;

fn paragraph(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn cell(text: &str) -> String {
    format!("<w:tc>{}</w:tc>", paragraph(text))
}

fn table(rows: &[String]) -> String {
    format!(
        "<w:tbl><w:tblGrid>{}</w:tblGrid>{}</w:tbl>",
        r#"<w:gridCol w:w="2000"/>"#.repeat(3),
        rows.iter()
            .map(|row| format!("<w:tr>{row}</w:tr>"))
            .collect::<String>()
    )
}

fn three_by_three() -> String {
    table(
        &(1..=3)
            .map(|row| {
                ['a', 'b', 'c']
                    .into_iter()
                    .map(|column| cell(&format!("{column}{row}")))
                    .collect()
            })
            .collect::<Vec<_>>(),
    )
}

fn replacement(start: (usize, usize), end: (usize, usize), text: &str) -> HeadlessCommand {
    HeadlessCommand::ReplaceRange {
        start_paragraph: start.0,
        start_offset: start.1,
        end_paragraph: end.0,
        end_offset: end.1,
        text: text.into(),
    }
}

fn contents(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .map(|index| {
            document
                .paragraph(index)
                .unwrap()
                .runs
                .iter()
                .filter(|run| !run.revision.as_ref().is_some_and(|mark| mark.is_deletion()))
                .map(|run| run.text.as_str())
                .collect()
        })
        .collect()
}

fn edit(
    body: &str,
    start: (usize, usize),
    end: (usize, usize),
    text: &str,
    tracking: bool,
) -> WordDocument {
    let mut session = common::Session::open(body, &[]);
    if tracking {
        session.document.set_revision_session(Some(RevisionSession {
            author: Some("Reviewer".into()),
            ..Default::default()
        }));
    }
    let before = common::document_xml(&session.document);
    let range = SelectionRange::new(
        TextPosition::new(start.0, start.1),
        TextPosition::new(end.0, end.1),
    );
    session.selection = apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        Some(range),
        &HeadlessEditRequest {
            commands: vec![replacement(start, end, text)],
        },
    )
    .unwrap();
    assert_eq!(session.executor.undo_depth(), 1);
    let after = common::document_xml(&session.document);
    let after_selection = session.selection;
    assert_eq!(
        common::document_xml(&common::load(&session.document.export_docx().unwrap())),
        after
    );
    session.undo();
    assert_eq!(common::document_xml(&session.document), before);
    assert_eq!(session.selection, Some(range));
    session.redo();
    assert_eq!(common::document_xml(&session.document), after);
    assert_eq!(session.selection, after_selection);
    session.document
}

#[test]
fn replacing_a_rectangle_leaves_the_other_cells_untouched() {
    for (start, end) in [((0, 1), (4, 1)), ((4, 1), (0, 1)), ((1, 1), (3, 1))] {
        let document = edit(&three_by_three(), start, end, "X", false);
        assert_eq!(
            contents(&document),
            ["X", "", "c1", "", "", "c2", "a3", "b3", "c3"]
        );
    }
}

#[test]
fn tracked_replacement_deletes_only_the_rectangles_original_text() {
    let document = edit(&three_by_three(), (0, 1), (4, 1), "X", true);
    assert_eq!(
        contents(&document),
        ["X", "", "c1", "", "", "c2", "a3", "b3", "c3"]
    );
    let xml = common::document_xml(&document);
    for text in ["a1", "b1", "a2", "b2"] {
        assert!(xml.contains(&format!("<w:delText>{text}</w:delText>")));
    }
    assert!(xml.contains("<w:t>c1</w:t>"));
}

#[test]
fn deleting_inside_a_table_clears_whole_cells_and_keeps_the_table() {
    let document = edit(&three_by_three(), (0, 0), (8, 2), "", false);
    assert_eq!(document.table_dimensions(0), Some((3, 3)));
    assert_eq!(contents(&document), [""; 9]);
}

#[test]
fn cutting_the_text_inside_a_one_cell_table_keeps_its_grid() {
    let body = format!(
        "<w:tbl><w:tr>{}</w:tr></w:tbl>{}",
        cell("inside"),
        paragraph("after")
    );
    for tracked in [false, true] {
        let document = edit(&body, (0, 0), (0, "inside".len()), "", tracked);
        assert_eq!(document.table_dimensions(0), Some((1, 1)));
        assert_eq!(contents(&document), ["", "after"]);
        assert!(document.table_row_revisions().is_empty());
    }
}

#[test]
fn rectangle_uses_grid_columns_and_keeps_one_paragraph_per_cleared_cell() {
    let merged = format!(
        r#"<w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr>{}{}</w:tc>"#,
        paragraph("first"),
        paragraph("second")
    );
    let body = table(&[
        format!("{merged}{}", cell("right1")),
        [cell("left2"), cell("mid2"), cell("right2")].concat(),
        [cell("left3"), cell("mid3"), cell("right3")].concat(),
    ]);
    let document = edit(&body, (1, 1), (4, 1), "X", false);
    assert_eq!(
        contents(&document),
        ["X", "right1", "", "", "right2", "left3", "mid3", "right3"]
    );
}

#[test]
fn clearing_an_outer_cell_removes_its_nested_table() {
    let nested = table(&[cell("inside")]);
    let body = table(&[
        format!("<w:tc>{nested}<w:p/></w:tc>{}{}", cell("b1"), cell("c1")),
        [cell("a2"), cell("b2"), cell("c2")].concat(),
    ]);
    let document = edit(&body, (0, 1), (5, 1), "X", false);
    assert!(document.table_by_order(1).is_none());
    assert_eq!(contents(&document), ["X", "", "c1", "", "", "c2"]);
}

#[test]
fn clearing_an_outer_cell_removes_its_nested_table_ending_in_an_empty_cell() {
    let nested = table(&[format!("{}{}", cell("inside"), cell(""))]);
    let untouched = format!("<w:tbl><w:tr>{}</w:tr></w:tbl>", cell("keep nested"));
    let body = table(&[
        format!(
            "<w:tc>{}{nested}</w:tc>{}<w:tc>{untouched}<w:p/></w:tc>",
            paragraph("before"),
            cell("b1")
        ),
        [cell("a2"), cell("b2"), cell("c2")].concat(),
    ]);
    let document = edit(&body, (0, 1), (7, 1), "X", false);
    assert_eq!(document.table_dimensions(0), Some((2, 3)));
    assert_eq!(document.table_dimensions(1), Some((1, 1)));
    assert!(document.table_by_order(2).is_none());
    assert_eq!(
        contents(&document),
        ["X", "", "keep nested", "", "", "", "c2"]
    );
}

#[test]
fn snapshot_edits_can_follow_a_rectangle_without_touching_its_cells() {
    use jade_docx_editor::headless_api::apply_snapshot_headless_commands_with_executor_to_document;

    let wide = format!("<w:tc>{}{}</w:tc>", paragraph("a1"), paragraph("extra"));
    let body = table(&[
        format!("{wide}{}{}", cell("b1"), cell("c1")),
        [cell("a2"), cell("b2"), cell("c2")].concat(),
    ]);
    let mut session = common::Session::open(&body, &[]);
    let request = HeadlessEditRequest {
        commands: vec![
            replacement((0, 1), (5, 1), "X"),
            replacement((3, 1), (3, 1), "!"),
            replacement((6, 1), (6, 1), "?"),
        ],
    };
    apply_snapshot_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &request,
    )
    .unwrap();
    assert_eq!(contents(&session.document), ["X", "", "c!1", "", "", "c?2"]);

    let mut session = common::Session::open(&body, &[]);
    let before = common::document_xml(&session.document);
    let request = HeadlessEditRequest {
        commands: vec![
            replacement((2, 1), (4, 1), "X"),
            replacement((0, 1), (0, 1), "!"),
        ],
    };
    assert!(apply_snapshot_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &request,
    )
    .is_err());
    assert_eq!(common::document_xml(&session.document), before);
}

#[test]
fn an_expanded_rectangle_respects_selected_locked_controls() {
    let locked = format!(
        r#"<w:sdt><w:sdtPr><w:id w:val="1"/><w:lock w:val="contentLocked"/></w:sdtPr><w:sdtContent>{}</w:sdtContent></w:sdt>"#,
        cell("locked")
    );
    let outside = table(&[
        format!("{}{}{locked}", cell("a1"), cell("b1")),
        [cell("a2"), cell("b2"), cell("c2")].concat(),
    ]);
    assert_eq!(
        contents(&edit(&outside, (1, 1), (3, 1), "X", false)),
        ["X", "", "locked", "", "", "c2"]
    );

    let inside = table(&[
        format!("{locked}{}{}", cell("b1"), cell("c1")),
        [cell("a2"), cell("b2"), cell("c2")].concat(),
    ]);
    let mut session = common::Session::open(&inside, &[]);
    let before = common::document_xml(&session.document);
    assert!(apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &HeadlessEditRequest {
            commands: vec![replacement((1, 1), (3, 1), "X")],
        },
    )
    .is_err());
    assert_eq!(common::document_xml(&session.document), before);
    assert_eq!(session.executor.undo_depth(), 0);
}

#[test]
fn a_rectangle_removes_only_footnotes_anchored_in_its_cells() {
    let mut session = common::Session::open(&three_by_three(), &[]);
    session.document.insert_footnote_at(2, 1, "keep").unwrap();
    session.document.insert_footnote_at(0, 1, "remove").unwrap();
    let before = session.document.export_docx().unwrap();
    assert_eq!(session.document.footnote_infos().len(), 2);
    session.selection = apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &HeadlessEditRequest {
            commands: vec![replacement((0, 1), (6, 1), "X")],
        },
    )
    .unwrap();
    let after = session.document.export_docx().unwrap();
    let reopened = common::load(&after);
    let note_texts: Vec<_> = reopened
        .footnote_infos()
        .into_iter()
        .map(|note| note.text)
        .collect();
    assert_eq!(note_texts, ["keep"]);
    assert_eq!(
        contents(&reopened),
        ["X", "", "c1", " keep", "", "", "c2", "a3", "b3", "c3"]
    );
    assert_eq!(
        session.selection,
        Some(SelectionRange::collapsed(TextPosition::new(0, 1)))
    );
    session.undo();
    assert_eq!(session.document.export_docx().unwrap(), before);
    session.redo();
    assert_eq!(session.document.export_docx().unwrap(), after);
}

#[test]
fn a_rectangle_leaves_pictures_in_neighbouring_cells() {
    use jade_docx_editor::commands::insert_image::InsertImageCommand;

    for tracked in [false, true] {
        let mut session = common::Session::open(&three_by_three(), &[]);
        for paragraph in [1, 2] {
            let caret = SelectionRange::collapsed(TextPosition::new(paragraph, 1));
            session.run(Box::new(InsertImageCommand::new(
                caret,
                common::png(),
                "image/png".into(),
                15.0,
                10.0,
                None,
                None,
            )));
        }
        if tracked {
            session.document.set_revision_session(Some(RevisionSession {
                author: Some("Reviewer".into()),
                ..Default::default()
            }));
        }
        let before = common::document_xml(&session.document);
        apply_headless_commands_with_executor_to_document(
            &mut session.document,
            &mut session.executor,
            session.selection,
            &HeadlessEditRequest {
                commands: vec![replacement((0, 1), (4, 1), "X")],
            },
        )
        .unwrap();
        let after = common::document_xml(&session.document);
        let reopened = common::load(&session.document.export_docx().unwrap());
        let drawings = |paragraph| {
            reopened
                .paragraph(paragraph)
                .unwrap()
                .runs
                .iter()
                .filter_map(|run| {
                    run.image.as_ref()?;
                    Some(run.revision.as_ref().is_some_and(|mark| mark.is_deletion()))
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(drawings(1), if tracked { vec![true] } else { vec![] });
        assert_eq!(drawings(2), [false]);
        session.undo();
        assert_eq!(common::document_xml(&session.document), before);
        session.redo();
        assert_eq!(common::document_xml(&session.document), after);
    }
}

#[test]
fn deleting_a_column_selection_ending_in_an_empty_cell_keeps_its_neighbors() {
    let body = table(&[
        [cell("a1"), cell("b1"), cell("c1")].concat(),
        [cell(""), cell("b2"), cell("c2")].concat(),
    ]);
    let document = edit(&body, (0, 0), (3, 0), "", false);
    assert_eq!(contents(&document), ["", "b1", "c1", "", "b2", "c2"]);
}

/// Accepting the deletion of a nested table takes everything in it, so the new
/// text must stand beside the table.
#[test]
fn text_over_a_nested_table_is_kept_when_the_changes_are_accepted() {
    let nested = table(&[cell("n1")]);
    let after = format!("{nested}{}", paragraph("t"));
    let around = format!("{}{after}", paragraph("s"));
    for (content, last) in [(after, 2), (around, 3)] {
        let body = table(&[format!("<w:tc>{content}</w:tc>{}", cell("b1"))]);
        let accepted = |tracking| {
            let mut document = edit(&body, (0, 0), (last, 1), "X", tracking);
            document.set_revision_session(None);
            document.accept_revisions(None, None, None, None).unwrap();
            contents(&document)
        };
        assert_eq!(accepted(true), ["X", ""], "{body}");
        assert_eq!(accepted(false), ["X", ""], "{body}");
    }
}
