//! #1181: a decision that leaves a whole paragraph with nothing in it, and
//! whose mark has no paragraph after it to join (it sits directly above a
//! table), takes the paragraph out, as Word does: accepting a deleted
//! paragraph, rejecting an inserted one. A cell's last paragraph and the
//! body's last stay, as do a deleted paragraph that holds a section break, one
//! that holds a bookmark, and one between two tables, which Word would otherwise have
//! to merge.

use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

mod common;

const CHANGE: &str = r#"w:author="A" w:date="2026-01-01T00:00:00Z""#;

fn try_apply(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    commands: Value,
) -> Result<(), String> {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(document, executor, None, &request)
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
}

fn reload(document: &WordDocument) -> WordDocument {
    common::load(&document.export_docx().unwrap())
}

fn texts(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .map(|index| {
            document
                .paragraph(index)
                .unwrap()
                .runs
                .iter()
                .map(|run| run.text.as_str())
                .collect()
        })
        .collect()
}

fn plain(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

/// A whole paragraph inserted (`ins`) or deleted (`del`) with changes
/// tracked: its mark carries the change as id 91, its text as id 92.
/// `extra_p_pr` goes in its `w:pPr` before the mark, `extra` before the
/// text.
fn whole(change: &str, text: &str, extra_p_pr: &str, extra: &str) -> String {
    let run = if change == "del" {
        format!("<w:r><w:delText>{text}</w:delText></w:r>")
    } else {
        format!("<w:r><w:t>{text}</w:t></w:r>")
    };
    format!(
        r#"<w:p><w:pPr>{extra_p_pr}<w:rPr><w:{change} w:id="91" {CHANGE}/></w:rPr></w:pPr>{extra}<w:{change} w:id="92" {CHANGE}>{run}</w:{change}></w:p>"#
    )
}

fn table(cell: &str) -> String {
    format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc>{cell}</w:tc></w:tr></w:tbl>"#
    )
}

fn tracks_changes(xml: &str) -> bool {
    ["<w:ins ", "<w:del ", "<w:delText"]
        .iter()
        .any(|tag| xml.contains(tag))
}

/// Every tracked change saved has an id of its own.
fn assert_revision_ids_distinct(xml: &str) {
    let mut ids = Vec::new();
    for tag in ["<w:ins ", "<w:del ", "<w:moveFrom ", "<w:moveTo "] {
        for (at, _) in xml.match_indices(tag) {
            let element = &xml[at..at + xml[at..].find('>').unwrap()];
            let id = &element[element.find(r#"w:id=""#).unwrap() + 6..];
            ids.push(id[..id.find('"').unwrap()].to_owned());
        }
    }
    let mut distinct = ids.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), ids.len(), "{ids:?}: {xml}");
}

/// `command` on `body`, live and in a fresh session on the saved file: it
/// leaves the paragraphs `expected` and no tracked change, `check` holds
/// on the XML saved, live and reloaded, and undo and redo give the XML
/// back byte for byte.
fn decide(body: &str, command: Value, expected: &[&str], check: impl Fn(&str)) {
    let label = format!("{command}");
    let original = common::load(&common::package(body, &[]));
    for fresh in [false, true] {
        let mut document = if fresh {
            reload(&original)
        } else {
            common::load(&common::package(body, &[]))
        };
        let mut executor = CommandExecutor::new();
        let before = common::document_xml(&document);
        try_apply(&mut document, &mut executor, json!([command.clone()]))
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        let after = common::document_xml(&document);
        for document in [&document, &reload(&document)] {
            let xml = common::document_xml(document);
            assert_eq!(texts(document), expected, "{label}: {xml}");
            assert!(!tracks_changes(&xml), "{label}: {xml}");
            assert_revision_ids_distinct(&xml);
            check(&xml);
        }
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        assert!(executor.undo(&mut ctx).unwrap(), "{label}");
        assert_eq!(
            common::document_xml(ctx.document),
            before,
            "undo of {label}"
        );
        assert!(executor.redo(&mut ctx).unwrap(), "{label}");
        assert_eq!(common::document_xml(ctx.document), after, "redo of {label}");
    }
}

/// The decisions that empty a whole `change` paragraph: all of them, and
/// by the ids of its mark and text.
fn emptying(change: &str) -> [Value; 2] {
    let decision = if change == "del" {
        "accept_revisions"
    } else {
        "reject_revisions"
    };
    [
        json!({ "type": decision }),
        json!({ "type": decision, "revision_ids": ["91", "92"] }),
    ]
}

/// The paragraph `before` is followed directly by the table.
fn table_follows(before: &'static str) -> impl Fn(&str) {
    move |xml: &str| {
        assert!(
            xml.contains(&format!("{before}</w:t></w:r></w:p><w:tbl>")),
            "{xml}"
        );
    }
}

#[test]
fn a_deleted_or_inserted_paragraph_above_a_table_goes() {
    for change in ["del", "ins"] {
        let body = [
            plain("Keep"),
            whole(change, "Gone", "", ""),
            table(&plain("Cell")),
            plain("End"),
        ]
        .concat();
        for command in emptying(change) {
            decide(
                &body,
                command,
                &["Keep", "Cell", "End"],
                table_follows("Keep"),
            );
        }
    }
}

#[test]
fn consecutive_deleted_paragraphs_above_a_table_go() {
    let body = [
        plain("Keep"),
        whole("del", "First", "", ""),
        whole("del", "Second", "", "")
            .replace("w:id=\"91\"", "w:id=\"93\"")
            .replace("w:id=\"92\"", "w:id=\"94\""),
        table(&plain("Cell")),
        plain("End"),
    ]
    .concat();
    decide(
        &body,
        json!({"type": "accept_revisions"}),
        &["Keep", "Cell", "End"],
        table_follows("Keep"),
    );
}

/// The first paragraph of the body: the table becomes the first block.
#[test]
fn a_deleted_or_inserted_first_paragraph_above_a_table_goes() {
    for change in ["del", "ins"] {
        let body = [
            whole(change, "Gone", "", ""),
            table(&plain("Cell")),
            plain("End"),
        ]
        .concat();
        for command in emptying(change) {
            decide(&body, command, &["Cell", "End"], |xml| {
                assert!(xml.contains("<w:body><w:tbl>"), "{xml}");
            });
        }
    }
}

/// In a cell, above a table nested in it.
#[test]
fn a_deleted_or_inserted_paragraph_above_a_nested_table_goes() {
    for change in ["del", "ins"] {
        let body = [
            table(
                &[
                    plain("A"),
                    whole(change, "Gone", "", ""),
                    table(&plain("Inner")),
                    plain("B"),
                ]
                .concat(),
            ),
            plain("End"),
        ]
        .concat();
        for command in emptying(change) {
            decide(
                &body,
                command,
                &["A", "Inner", "B", "End"],
                table_follows("A"),
            );
        }
    }
}

/// Deciding the text alone leaves the mark and its change: the paragraph
/// is not decided whole, so it stays.
#[test]
fn deciding_the_text_alone_keeps_the_paragraph() {
    let body = [
        plain("Keep"),
        whole("del", "Gone", "", ""),
        table(&plain("Cell")),
        plain("End"),
    ]
    .concat();
    let mut document = common::load(&common::package(&body, &[]));
    try_apply(
        &mut document,
        &mut CommandExecutor::new(),
        json!([{ "type": "accept_revisions", "revision_id": "92" }]),
    )
    .unwrap();
    assert_eq!(texts(&document), ["Keep", "", "Cell", "End"]);
    assert!(common::document_xml(&document).contains(r#"<w:del w:id="91""#));
}

/// A paragraph with text left after the decision keeps it, and its mark
/// only loses the change.
#[test]
fn a_paragraph_with_text_left_stays() {
    for change in ["del", "ins"] {
        let body = [
            plain("Keep"),
            whole(change, "Gone", "", "<w:r><w:t>Kept</w:t></w:r>"),
            table(&plain("Cell")),
            plain("End"),
        ]
        .concat();
        for command in emptying(change) {
            decide(
                &body,
                command,
                &["Keep", "Kept", "Cell", "End"],
                table_follows("Kept"),
            );
        }
    }
}

/// A cell's last paragraph and the body's last cannot go.
#[test]
fn a_cells_last_and_the_bodys_last_paragraph_stay() {
    for change in ["del", "ins"] {
        let in_cell = [
            table(&[plain("A"), whole(change, "Gone", "", "")].concat()),
            plain("End"),
        ]
        .concat();
        let at_end = [plain("Keep"), whole(change, "Gone", "", "")].concat();
        for command in emptying(change) {
            decide(&in_cell, command.clone(), &["A", "", "End"], |_| {});
            decide(&at_end, command, &["Keep", ""], |_| {});
        }
    }
}

/// A bookmark in the paragraph has to stay somewhere: the paragraph keeps
/// it, emptied.
#[test]
fn a_paragraph_holding_a_bookmark_stays() {
    for change in ["del", "ins"] {
        let bookmark = r#"<w:bookmarkStart w:id="5" w:name="Here"/><w:bookmarkEnd w:id="5"/>"#;
        let body = [
            plain("Keep"),
            whole(change, "Gone", "", bookmark),
            table(&plain("Cell")),
            plain("End"),
        ]
        .concat();
        for command in emptying(change) {
            decide(&body, command, &["Keep", "", "Cell", "End"], |xml| {
                assert!(xml.contains(r#"w:name="Here""#), "{xml}");
            });
        }
    }
}

/// A deleted paragraph that ends a section keeps the section break. One that
/// was put in takes it along: the document is the one before it.
#[test]
fn a_paragraph_holding_a_section_break_stays_when_it_was_there() {
    let section = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr>"#;
    for (change, left, sections) in [
        ("del", &["Keep", "", "Cell", "End"][..], 2),
        ("ins", &["Keep", "Cell", "End"][..], 1),
    ] {
        let body = [
            plain("Keep"),
            whole(change, "Gone", section, ""),
            table(&plain("Cell")),
            plain("End"),
        ]
        .concat();
        for command in emptying(change) {
            decide(&body, command, left, |xml| {
                assert_eq!(xml.matches("<w:sectPr>").count(), sections, "{xml}");
            });
        }
    }
}

/// Between two tables the paragraph is all that keeps them apart: taking
/// it out would merge them, so it stays, emptied.
#[test]
fn a_paragraph_between_two_tables_stays() {
    for change in ["del", "ins"] {
        let body = [
            plain("Keep"),
            table(&plain("One")),
            whole(change, "Gone", "", ""),
            table(&plain("Two")),
            plain("End"),
        ]
        .concat();
        for command in emptying(change) {
            decide(&body, command, &["Keep", "One", "", "Two", "End"], |xml| {
                assert_eq!(xml.matches("<w:tbl>").count(), 2, "{xml}")
            });
        }
    }
}

/// Review of #1318: a bookmark's end between the first table and
/// the paragraph is not a block. The paragraph still keeps the two tables
/// apart, and stays.
#[test]
fn a_paragraph_after_a_table_and_a_bookmarks_end_stays() {
    for change in ["del", "ins"] {
        let body = [
            plain("Keep"),
            r#"<w:bookmarkStart w:id="5" w:name="Around"/>"#.to_owned(),
            table(&plain("One")),
            r#"<w:bookmarkEnd w:id="5"/>"#.to_owned(),
            whole(change, "Gone", "", ""),
            table(&plain("Two")),
            plain("End"),
        ]
        .concat();
        for command in emptying(change) {
            decide(&body, command, &["Keep", "One", "", "Two", "End"], |xml| {
                assert_eq!(xml.matches("<w:tbl>").count(), 2, "{xml}");
                assert!(!xml.contains("</w:tbl><w:tbl>"), "{xml}");
            });
        }
    }
}

/// A bookmark's end between the paragraph and the table after it: the
/// paragraph is still directly above the table, and goes. So does the
/// bookmark, as in Word when all the text it marked is gone.
#[test]
fn a_paragraph_above_a_bookmarks_end_and_a_table_goes() {
    for change in ["del", "ins"] {
        let body = [
            plain("Keep"),
            r#"<w:bookmarkStart w:id="5" w:name="Around"/>"#.to_owned(),
            whole(change, "Gone", "", ""),
            r#"<w:bookmarkEnd w:id="5"/>"#.to_owned(),
            table(&plain("Cell")),
            plain("End"),
        ]
        .concat();
        for command in emptying(change) {
            decide(&body, command, &["Keep", "Cell", "End"], |xml| {
                assert!(!xml.contains("<w:bookmark"), "{xml}");
            });
        }
    }
}
