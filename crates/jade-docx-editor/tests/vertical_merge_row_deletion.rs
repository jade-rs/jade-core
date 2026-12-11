//! #1341: deleting the first row of a vertically merged cell keeps the
//! merged cell, its content and formatting, in the next row, which becomes
//! the merge's first row. This is not yet checked against Word. A merge
//! whose rows all go loses its content, tracked or not. Each edit is checked
//! live and after reopening, and undo and redo must give the XML back byte
//! for byte.

use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

mod common;

fn cell(merge: Option<&str>, content: &str) -> String {
    let merge = match merge {
        Some("restart") => r#"<w:vMerge w:val="restart"/>"#,
        Some(_) => "<w:vMerge/>",
        None => "",
    };
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/>{merge}</w:tcPr><w:p>{content}</w:p></w:tc>"#
    )
}

fn text(text: &str) -> String {
    format!("<w:r><w:t>{text}</w:t></w:r>")
}

/// "before", column A merged over the first `merged` of three rows (holding
/// "m"), column B b1…b3, "after".
fn body(merged: usize) -> String {
    let rows: String = (0..3)
        .map(|row| {
            let merge = match row {
                0 => Some("restart"),
                _ if row < merged => Some("continue"),
                _ => None,
            };
            let a = match row {
                0 => text("m"),
                _ if row < merged => String::new(),
                _ => text(&format!("a{}", row + 1)),
            };
            format!(
                "<w:tr>{}{}</w:tr>",
                cell(merge, &a),
                cell(None, &text(&format!("b{}", row + 1)))
            )
        })
        .collect();
    format!(
        r#"<w:p>{}</w:p><w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl><w:p>{}</w:p>"#,
        text("before"),
        text("after")
    )
}

/// Runs `commands`, checks the saved XML after reopening and undo and redo
/// byte for byte, and returns it.
fn edit(body: &str, tracked: bool, commands: Value) -> String {
    let mut document = common::load(&common::package(body, &[]));
    if tracked {
        let request: HeadlessEditRequest = serde_json::from_value(
            json!({ "commands": [{ "type": "start_change_tracking", "author": "A" }] }),
        )
        .unwrap();
        apply_headless_commands_with_executor_to_document(
            &mut document,
            &mut CommandExecutor::new(),
            None,
            &request,
        )
        .unwrap();
    }
    let mut executor = CommandExecutor::new();
    let before = common::document_xml(&document);
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(&mut document, &mut executor, None, &request)
        .unwrap_or_else(|error| panic!("{commands}: {error:?}"));
    let after = common::document_xml(&document);
    assert_eq!(
        common::document_xml(&common::load(&document.export_docx().unwrap())),
        after,
        "reopened"
    );
    let mut selection = None;
    let mut ctx = CommandContext::new(&mut document, &mut selection);
    while executor.can_undo() {
        executor.undo(&mut ctx).unwrap();
    }
    assert_eq!(common::document_xml(ctx.document), before, "undo");
    while executor.can_redo() {
        executor.redo(&mut ctx).unwrap();
    }
    assert_eq!(common::document_xml(ctx.document), after, "redo");
    after
}

/// The saved rows: each cell's text (deleted text in brackets), and whether
/// it restarts (`R`) or continues (`C`) a vertical merge.
fn rows(xml: &str) -> Vec<Vec<String>> {
    let table = &xml[xml.find("<w:tbl>").unwrap()..xml.find("</w:tbl>").unwrap()];
    let pieces: Vec<&str> = table.split("</w:tr>").collect();
    pieces[..pieces.len() - 1]
        .iter()
        .map(|row| {
            row.split("<w:tc>")
                .skip(1)
                .map(|cell| {
                    let mut out = String::new();
                    if cell.contains(r#"<w:vMerge w:val="restart"/>"#) {
                        out.push_str("R:");
                    } else if cell.contains("<w:vMerge/>")
                        || cell.contains(r#"<w:vMerge w:val="continue"/>"#)
                    {
                        out.push_str("C:");
                    }
                    for (tag, deleted) in [("<w:t>", false), ("<w:delText>", true)] {
                        for piece in cell.split(tag).skip(1) {
                            let text = &piece[..piece.find('<').unwrap()];
                            if deleted {
                                out.push_str(&format!("[{text}]"));
                            } else {
                                out.push_str(text);
                            }
                        }
                    }
                    out
                })
                .collect()
        })
        .collect()
}

fn delete_row(row: usize) -> Value {
    json!({ "type": "delete_table_row", "table_order_index": 0, "row_index": row })
}

#[test]
fn deleting_the_first_row_of_a_merge_moves_its_content_to_the_next_row() {
    for commands in [
        json!([delete_row(0)]),
        // Tracked, then accepted.
        json!([delete_row(0), { "type": "accept_revisions" }]),
        // be|fore to b|1: the first row only.
        json!([{
            "type": "replace_range", "start_paragraph": 0, "start_offset": 2,
            "end_paragraph": 2, "end_offset": 1, "text": "",
        }]),
    ] {
        let tracked = commands.as_array().unwrap().len() > 1;
        let after = edit(&body(3), tracked, commands.clone());
        assert_eq!(
            rows(&after),
            [vec!["R:m", "b2"], vec!["C:", "b3"]],
            "{commands}: {after}"
        );
    }
}

#[test]
fn deleting_the_first_of_two_merged_rows_leaves_an_unmerged_cell_with_the_content() {
    let after = edit(&body(2), false, json!([delete_row(0)]));
    assert_eq!(rows(&after), [vec!["m", "b2"], vec!["a3", "b3"]], "{after}");
}

#[test]
fn a_continuation_cell_with_its_own_text_keeps_it_after_the_moved_content() {
    let body = body(3).replacen(
        "<w:vMerge/></w:tcPr><w:p>",
        "<w:vMerge/></w:tcPr><w:p><w:r><w:t>c</w:t></w:r>",
        1,
    );
    let after = edit(&body, false, json!([delete_row(0)]));
    assert_eq!(
        rows(&after),
        [vec!["R:mc", "b2"], vec!["C:", "b3"]],
        "{after}"
    );
}

/// The merged cell's content is not marked deleted: accepting the deletion
/// keeps it.
#[test]
fn a_tracked_deletion_keeps_the_merge_until_it_is_accepted() {
    let after = edit(&body(3), true, json!([delete_row(0)]));
    assert_eq!(
        rows(&after),
        [vec!["R:m", "[b1]"], vec!["C:", "b2"], vec!["C:", "b3"]],
        "{after}"
    );
}

fn accept() -> Value {
    json!({ "type": "accept_revisions" })
}

/// Whether "m" is in the saved XML only as deleted text.
fn merged_text_marked_deleted(xml: &str) -> bool {
    !xml.contains("<w:t>m</w:t>") && xml.contains("<w:delText>m</w:delText>")
}

#[test]
fn a_tracked_deletion_of_the_whole_table_marks_the_merged_text_deleted() {
    for commands in [
        json!([{ "type": "delete_table", "table_order_index": 0 }]),
        // be|fore to af|ter.
        json!([{
            "type": "replace_range", "start_paragraph": 0, "start_offset": 2,
            "end_paragraph": 7, "end_offset": 2, "text": "",
        }]),
    ] {
        let after = edit(&body(3), true, commands.clone());
        assert!(merged_text_marked_deleted(&after), "{commands}: {after}");
    }
}

#[test]
fn deleting_every_row_of_a_merge_deletes_its_text_in_either_order() {
    for order in [[0, 1], [1, 0]] {
        let commands = json!([delete_row(order[0]), delete_row(order[1])]);
        let after = edit(&body(2), true, commands.clone());
        assert!(merged_text_marked_deleted(&after), "{order:?}: {after}");

        let mut accepted = commands.as_array().unwrap().clone();
        accepted.push(accept());
        let after = edit(&body(2), true, Value::Array(accepted));
        assert!(!after.contains(">m<"), "{order:?}: {after}");
        assert_eq!(rows(&after), [vec!["a3", "b3"]], "{order:?}: {after}");

        // Untracked, the rows go at once: the second is then row 0.
        let commands = json!([delete_row(order[0]), delete_row(0)]);
        let after = edit(&body(2), false, commands);
        assert_eq!(rows(&after), [vec!["a3", "b3"]], "{order:?}: {after}");
    }
}

#[test]
fn a_continuation_cell_with_a_bookmark_keeps_it() {
    let body = body(3).replacen(
        "<w:vMerge/></w:tcPr><w:p>",
        r#"<w:vMerge/></w:tcPr><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:bookmarkStart w:id="7" w:name="kept"/><w:bookmarkEnd w:id="7"/>"#,
        1,
    );
    let after = edit(&body, false, json!([delete_row(0)]));
    assert!(after.contains(r#"w:name="kept""#), "{after}");
    assert_eq!(
        rows(&after),
        [vec!["R:m", "b2"], vec!["C:", "b3"]],
        "{after}"
    );
}

#[test]
fn the_merged_cells_formatting_moves_with_it() {
    let formatting =
        r#"<w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/><w:vAlign w:val="center"/>"#;
    let body = body(3).replacen(
        r#"<w:vMerge w:val="restart"/></w:tcPr>"#,
        &format!(r#"<w:vMerge w:val="restart"/>{formatting}</w:tcPr>"#),
        1,
    );
    let after = edit(&body, false, json!([delete_row(0)]));
    let first_cell = &after[after.find("<w:tc>").unwrap()..after.find("</w:tc>").unwrap()];
    assert!(first_cell.contains(r#"w:fill="FFFF00""#), "{after}");
    assert!(
        first_cell.contains(r#"<w:vAlign w:val="center"/>"#),
        "{after}"
    );
    assert!(
        first_cell.contains(r#"<w:vMerge w:val="restart"/>"#),
        "{after}"
    );
    assert_eq!(
        rows(&after),
        [vec!["R:m", "b2"], vec!["C:", "b3"]],
        "{after}"
    );
}
