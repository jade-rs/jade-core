//! #1155: with changes tracked, Backspace or Delete by one author onto a
//! paragraph mark another author inserted stacks a deletion on that
//! insertion, as Word does:
//! `<w:pPr><w:rPr><w:ins w:author="A"/><w:del w:author="B"/></w:rPr></w:pPr>`.
//! Accepting the deletion or rejecting the insertion joins the paragraphs;
//! rejecting the deletion leaves the inserted mark, and accepting the
//! insertion leaves the deletion pending.

use jade_docx_editor::commands::delete_text::{DeleteDirection, DeleteTextCommand};
use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use jade_docx_reader::RevisionKind;
use serde_json::{json, Value};

mod common;

const DATE: &str = r#"w:date="2026-01-01T00:00:00Z""#;

fn try_apply(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    commands: Value,
) -> Result<Option<(usize, usize)>, String> {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(document, executor, None, &request)
        .map(|selection| selection.map(|range| (range.focus.paragraph, range.focus.offset)))
        .map_err(|error| format!("{error:?}"))
}

fn apply(document: &mut WordDocument, executor: &mut CommandExecutor, commands: Value) {
    try_apply(document, executor, commands).unwrap();
}

fn start_tracking(document: &mut WordDocument, executor: &mut CommandExecutor, author: &str) {
    apply(
        document,
        executor,
        json!([{ "type": "start_change_tracking", "author": author }]),
    );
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

fn reload(document: &WordDocument) -> WordDocument {
    common::load(&document.export_docx().unwrap())
}

/// The tracked changes on each paragraph mark of `xml` that has any, as
/// (`ins` or `del`, author, id), in the order saved.
fn mark_changes(xml: &str) -> Vec<Vec<(String, String, String)>> {
    let attribute = |element: &str, name: &str| {
        let at = element.find(&format!(r#"{name}=""#)).unwrap() + name.len() + 2;
        element[at..at + element[at..].find('"').unwrap()].to_owned()
    };
    xml.split("<w:pPr>")
        .skip(1)
        .map(|rest| &rest[..rest.find("</w:pPr>").unwrap()])
        .filter_map(|p_pr| {
            let r_pr = &p_pr[p_pr.find("<w:rPr>")? + 7..];
            let r_pr = &r_pr[..r_pr.find("</w:rPr>").unwrap()];
            let changes: Vec<_> = r_pr
                .split('<')
                .filter_map(|tag| {
                    let tag = tag.strip_prefix("w:")?;
                    let kind = ["ins ", "del "]
                        .into_iter()
                        .find(|kind| tag.starts_with(kind))?;
                    Some((
                        kind.trim().to_owned(),
                        attribute(tag, "w:author"),
                        attribute(tag, "w:id"),
                    ))
                })
                .collect();
            (!changes.is_empty()).then_some(changes)
        })
        .collect()
}

/// Every `w:ins` and `w:del` saved has an id of its own.
fn assert_revision_ids_distinct(xml: &str) {
    let mut ids = Vec::new();
    for tag in ["<w:ins ", "<w:del "] {
        let mut rest = xml;
        while let Some(at) = rest.find(tag) {
            rest = &rest[at + tag.len()..];
            let element = &rest[..rest.find('>').unwrap()];
            let id = &element[element.find(r#"w:id=""#).unwrap() + 6..];
            ids.push(id[..id.find('"').unwrap()].to_owned());
        }
    }
    let mut distinct = ids.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), ids.len(), "{ids:?}: {xml}");
}

/// The one stacked mark of `xml`: A's insertion with B's deletion after it.
/// Returns their ids.
fn assert_stacked(xml: &str) -> (String, String) {
    let marks = mark_changes(xml);
    assert_eq!(marks.len(), 1, "{xml}");
    let [(ins, ins_author, ins_id), (del, del_author, del_id)] = &marks[0][..] else {
        panic!("{xml}");
    };
    assert_eq!(
        (
            ins.as_str(),
            ins_author.as_str(),
            del.as_str(),
            del_author.as_str()
        ),
        ("ins", "A", "del", "B"),
        "{xml}"
    );
    assert_ne!(ins_id, del_id, "{xml}");
    assert_revision_ids_distinct(xml);
    (ins_id.clone(), del_id.clone())
}

fn delete_key(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    at: (usize, usize),
    backward: bool,
) -> (usize, usize) {
    common::delete_key(document, executor, at, backward, &common::document_xml)
}

/// "Aaa" / "Bbb", the mark between them inserted by A, as A's tracked
/// Enter leaves it.
fn body_by_a() -> WordDocument {
    let mut executor = CommandExecutor::new();
    let mut document = common::load(&common::package(
        "<w:p><w:r><w:t>AaaBbb</w:t></w:r></w:p>",
        &[],
    ));
    start_tracking(&mut document, &mut executor, "A");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_paragraph_break", "paragraph": 0, "offset": 3 }]),
    );
    let document = reload(&document);
    assert_eq!(texts(&document), ["Aaa", "Bbb"]);
    document
}

/// A table cell holding "Aaa" / "Bbb", the mark between them inserted by A,
/// between body paragraphs "Before" and "After".
fn cell_by_a() -> WordDocument {
    let body = format!(
        r#"<w:p><w:r><w:t>Before</w:t></w:r></w:p><w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:p><w:pPr><w:rPr><w:ins w:id="1" w:author="A" {DATE}/></w:rPr></w:pPr><w:r><w:t>Aaa</w:t></w:r></w:p><w:p><w:r><w:t>Bbb</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>After</w:t></w:r></w:p>"#
    );
    common::load(&common::package(&body, &[]))
}

/// B's key onto A's mark: Backspace at the start of "Bbb" or Delete at the
/// end of "Aaa" (`first` is "Aaa"'s paragraph).
fn press(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    first: usize,
    backward: bool,
) {
    let at = if backward { (first + 1, 0) } else { (first, 3) };
    let caret = delete_key(document, executor, at, backward);
    // Word puts the caret after a tracked Backspace before what it deleted,
    // and after a tracked Delete past it.
    assert_eq!(caret, if backward { (first, 3) } else { (first + 1, 0) });
}

fn joined(texts: &[String], first: usize) -> bool {
    texts[first] == "AaaBbb"
}

/// One decision taken on the stacked mark, its paragraphs after it, and the
/// changes left on the mark.
struct Case {
    command: Value,
    joins: bool,
    left: Option<(&'static str, &'static str)>,
}

fn cases(first: usize, ins_id: &str, del_id: &str) -> Vec<Case> {
    let target = |id: &str| {
        json!([{ "paragraph": first, "start_offset": 3, "end_offset": 3,
                 "paragraph_mark": true, "id": id }])
    };
    let joins = |command| Case {
        command,
        joins: true,
        left: None,
    };
    let leaves = |command, left| Case {
        command,
        joins: false,
        left: Some(left),
    };
    vec![
        joins(json!({ "type": "accept_revisions" })),
        joins(json!({ "type": "reject_revisions" })),
        joins(json!({ "type": "accept_revisions", "revision_id": del_id })),
        joins(json!({ "type": "reject_revisions", "revision_id": ins_id })),
        leaves(
            json!({ "type": "reject_revisions", "revision_id": del_id }),
            ("ins", "A"),
        ),
        leaves(
            json!({ "type": "accept_revisions", "revision_id": ins_id }),
            ("del", "B"),
        ),
        joins(json!({ "type": "accept_revisions", "revision_ids": [del_id] })),
        leaves(
            json!({ "type": "accept_revisions", "revision_ids": [ins_id] }),
            ("del", "B"),
        ),
        joins(json!({ "type": "accept_revisions", "revision_targets": target(del_id) })),
        joins(json!({ "type": "reject_revisions", "revision_targets": target(ins_id) })),
        leaves(
            json!({ "type": "reject_revisions", "revision_targets": target(del_id) }),
            ("ins", "A"),
        ),
        leaves(
            json!({ "type": "accept_revisions", "revision_targets": target(ins_id) }),
            ("del", "B"),
        ),
        joins(
            json!({ "type": "accept_revisions", "start_paragraph": first, "end_paragraph": first }),
        ),
        joins(
            json!({ "type": "reject_revisions", "start_paragraph": first, "end_paragraph": first + 1 }),
        ),
        joins(json!({ "type": "accept_revisions", "kind": "deleted" })),
        joins(json!({ "type": "reject_revisions", "kind": "inserted" })),
        leaves(
            json!({ "type": "reject_revisions", "kind": "deleted" }),
            ("ins", "A"),
        ),
        leaves(
            json!({ "type": "accept_revisions", "kind": "inserted" }),
            ("del", "B"),
        ),
    ]
}

/// Takes every decision of [`cases`] on `stacked`, both in the session that
/// stacked it (`live`, by replaying `make`) and on a saved copy opened by a
/// fresh session, and checks undo puts the live document back byte for
/// byte.
fn check_decisions(
    stacked: &WordDocument,
    first: usize,
    make: &dyn Fn() -> (WordDocument, CommandExecutor),
) {
    let (ins_id, del_id) = assert_stacked(&common::document_xml(stacked));
    let before = texts(stacked);
    for case in cases(first, &ins_id, &del_id) {
        let (mut live, mut executor) = make();
        let live_xml = common::document_xml(&live);
        let mut reloaded = reload(stacked);
        for (document, executor, label) in [
            (&mut live, &mut executor, "live"),
            (&mut reloaded, &mut CommandExecutor::new(), "reloaded"),
        ] {
            let label = format!("{label} {}", case.command);
            try_apply(document, executor, json!([case.command.clone()]))
                .unwrap_or_else(|error| panic!("{label}: {error}"));
            for document in [&*document, &reload(document)] {
                let xml = common::document_xml(document);
                let texts = texts(document);
                assert_eq!(
                    joined(&texts, first),
                    case.joins,
                    "{label}: {texts:?} {xml}"
                );
                if !case.joins {
                    assert_eq!(texts, before, "{label}: {xml}");
                }
                let left: Vec<_> = mark_changes(&xml)
                    .into_iter()
                    .flatten()
                    .map(|(kind, author, _)| (kind, author))
                    .collect();
                let expected: Vec<_> = case
                    .left
                    .iter()
                    .map(|(kind, author)| (kind.to_string(), author.to_string()))
                    .collect();
                assert_eq!(left, expected, "{label}: {xml}");
            }
        }
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut live, &mut selection);
        assert!(executor.undo(&mut ctx).unwrap());
        assert_eq!(
            common::document_xml(&live),
            live_xml,
            "undo of {}",
            case.command
        );
    }
}

#[test]
fn tracked_backspace_and_delete_stack_on_another_authors_inserted_body_mark() {
    for backward in [true, false] {
        let make = || {
            let mut document = body_by_a();
            let mut executor = CommandExecutor::new();
            start_tracking(&mut document, &mut executor, "B");
            press(&mut document, &mut executor, 0, backward);
            (document, executor)
        };
        let (document, _) = make();
        for document in [&document, &reload(&document)] {
            assert_eq!(texts(document), ["Aaa", "Bbb"]);
            assert_stacked(&common::document_xml(document));
            // The editor holds B's deletion with A's insertion as its layer,
            // so the mark reads as deleted, joining the paragraphs in the
            // final view, and is in neither view.
            let mark = document
                .paragraph(0)
                .and_then(|paragraph| paragraph.properties.as_ref())
                .and_then(|properties| properties.mark_revision.as_deref())
                .unwrap();
            assert_eq!(mark.kind, RevisionKind::Deleted);
            assert_eq!(mark.author.as_deref(), Some("B"));
            let insertion = mark.insertion.as_deref().unwrap();
            assert_eq!(insertion.kind, RevisionKind::Inserted);
            assert_eq!(insertion.author.as_deref(), Some("A"));
        }
        check_decisions(&document, 0, &make);
    }
}

#[test]
fn tracked_backspace_and_delete_stack_on_another_authors_inserted_cell_mark() {
    for backward in [true, false] {
        let make = || {
            let mut document = cell_by_a();
            let mut executor = CommandExecutor::new();
            start_tracking(&mut document, &mut executor, "B");
            press(&mut document, &mut executor, 1, backward);
            (document, executor)
        };
        let (document, _) = make();
        for document in [&document, &reload(&document)] {
            assert_eq!(texts(document), ["Before", "Aaa", "Bbb", "After"]);
            assert_stacked(&common::document_xml(document));
        }
        check_decisions(&document, 1, &make);
    }
}

/// A count-2 Backspace from after "B" deletes "B", then stacks a deletion
/// on A's mark; a count-2 Delete from the end of "Aaa" stacks on the mark,
/// then deletes "B". One undo step takes both back.
#[test]
fn count_two_keys_cross_another_authors_inserted_mark() {
    for backward in [true, false] {
        let mut document = body_by_a();
        let mut executor = CommandExecutor::new();
        start_tracking(&mut document, &mut executor, "B");
        let before = common::document_xml(&document);
        let (paragraph, offset) = if backward { (1, 1) } else { (0, 3) };
        let caret = try_apply(
            &mut document,
            &mut executor,
            json!([{ "type": "delete_text", "paragraph": paragraph, "offset": offset,
                     "direction": if backward { "backward" } else { "forward" },
                     "count": 2 }]),
        )
        .unwrap();
        assert_eq!(caret, Some(if backward { (0, 3) } else { (1, 1) }));
        let after = common::document_xml(&document);
        for document in [&document, &reload(&document)] {
            let xml = common::document_xml(document);
            assert_eq!(texts(document), ["Aaa", "Bbb"], "{xml}");
            assert_stacked(&xml);
            assert!(xml.contains("<w:delText>B</w:delText>"), "{xml}");
        }
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        assert!(executor.undo(&mut ctx).unwrap());
        assert_eq!(common::document_xml(ctx.document), before);
        assert!(executor.redo(&mut ctx).unwrap());
        assert_eq!(common::document_xml(ctx.document), after);
        let mut accepted = reload(&document);
        apply(
            &mut accepted,
            &mut CommandExecutor::new(),
            json!([{ "type": "accept_revisions" }]),
        );
        assert_eq!(texts(&accepted), ["Aaabb"]);
    }
}

/// The current author's own inserted mark still goes outright, joining
/// the paragraphs with nothing tracked.
#[test]
fn tracked_backspace_removes_the_authors_own_inserted_mark() {
    for backward in [true, false] {
        let mut document = body_by_a();
        let mut executor = CommandExecutor::new();
        start_tracking(&mut document, &mut executor, "A");
        let at = if backward { (1, 0) } else { (0, 3) };
        assert_eq!(
            delete_key(&mut document, &mut executor, at, backward),
            (0, 3)
        );
        for document in [&document, &reload(&document)] {
            let xml = common::document_xml(document);
            assert_eq!(texts(document), ["AaaBbb"], "{xml}");
            assert!(mark_changes(&xml).is_empty(), "{xml}");
        }
    }
}

/// Deleting a selection across another author's inserted mark stacks the
/// deletion on it; the current author's own inserted mark goes outright.
#[test]
fn tracked_range_deletion_stacks_on_another_authors_inserted_mark() {
    for (author, stacks) in [("B", true), ("A", false)] {
        for direction in [DeleteDirection::Backward, DeleteDirection::Forward] {
            let mut document = body_by_a();
            let mut executor = CommandExecutor::new();
            start_tracking(&mut document, &mut executor, author);
            let before = common::document_xml(&document);
            let range = SelectionRange::new(TextPosition::new(0, 2), TextPosition::new(1, 1));
            let mut selection = Some(range);
            executor
                .execute(
                    Box::new(DeleteTextCommand::new(range, direction)),
                    &mut CommandContext::new(&mut document, &mut selection),
                )
                .unwrap();
            let after = common::document_xml(&document);
            for document in [&document, &reload(&document)] {
                let xml = common::document_xml(document);
                if stacks {
                    assert_eq!(texts(document), ["Aaa", "Bbb"], "{xml}");
                    assert_stacked(&xml);
                } else {
                    assert_eq!(texts(document), ["AaaBbb"], "{xml}");
                    assert!(mark_changes(&xml).is_empty(), "{xml}");
                }
                assert_revision_ids_distinct(&xml);
            }
            let mut selection = None;
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            assert!(executor.undo(&mut ctx).unwrap());
            assert_eq!(common::document_xml(ctx.document), before);
            assert!(executor.redo(&mut ctx).unwrap());
            assert_eq!(common::document_xml(ctx.document), after);
            let mut accepted = reload(&document);
            apply(
                &mut accepted,
                &mut CommandExecutor::new(),
                json!([{ "type": "accept_revisions" }]),
            );
            assert_eq!(texts(&accepted), ["Aabb"]);
            let mut rejected = reload(&document);
            apply(
                &mut rejected,
                &mut CommandExecutor::new(),
                json!([{ "type": "reject_revisions" }]),
            );
            // Rejecting A's insertion joins the paragraphs too.
            assert_eq!(texts(&rejected), ["AaaBbb"]);
        }
    }
}

/// The paragraph mark of "Aaa", and the text, moved there by A
/// (`w:moveTo`), then "Bbb".
fn moved_by_a() -> WordDocument {
    common::load(&common::package(
        &format!(
            r#"<w:p><w:pPr><w:rPr><w:moveTo w:id="1" w:author="A" {DATE}/></w:rPr></w:pPr><w:moveTo w:id="2" w:author="A" {DATE}><w:r><w:t>Aaa</w:t></w:r></w:moveTo></w:p><w:p><w:r><w:t>Bbb</w:t></w:r></w:p>"#
        ),
        &[],
    ))
}

/// The changes on the first paragraph mark of `xml`, as (element, author).
fn first_mark_changes(xml: &str) -> Vec<(String, String)> {
    let p_pr = &xml[xml.find("<w:pPr>").unwrap()..];
    let r_pr = &p_pr[p_pr.find("<w:rPr>").unwrap() + 7..p_pr.find("</w:rPr>").unwrap()];
    r_pr.split('<')
        .filter_map(|tag| {
            let name = tag.strip_prefix("w:")?.split(' ').next()?.to_owned();
            let at = tag.find(r#"w:author=""#)? + 10;
            Some((name, tag[at..at + tag[at..].find('"')?].to_owned()))
        })
        .collect()
}

/// #1153 follow-up: Backspace or Delete onto a paragraph mark a move put
/// there (`w:moveTo`) stacks a deletion on the move, as it does on an
/// insertion, and as a deletion of the moved text is saved inside its
/// `w:moveTo`. The current author's own moved mark too: unlike an own
/// insertion it is not taken out, which would leave the move's source
/// without its destination. Accepting the deletion joins the paragraphs;
/// rejecting it leaves the move.
#[test]
fn tracked_backspace_and_delete_stack_on_a_moved_paragraph_mark() {
    for author in ["B", "A"] {
        for backward in [true, false] {
            let case = format!("{author} backward={backward}");
            let make = || {
                let mut document = moved_by_a();
                let mut executor = CommandExecutor::new();
                start_tracking(&mut document, &mut executor, author);
                let at = if backward { (1, 0) } else { (0, 3) };
                let caret = delete_key(&mut document, &mut executor, at, backward);
                assert_eq!(caret, if backward { (0, 3) } else { (1, 0) }, "{case}");
                (document, executor)
            };
            let (document, _) = make();
            for document in [&document, &reload(&document)] {
                let xml = common::document_xml(document);
                assert_eq!(texts(document), ["Aaa", "Bbb"], "{case}: {xml}");
                assert_eq!(
                    first_mark_changes(&xml),
                    // The schema's order (`CT_ParaRPr`): ins, del, moveFrom,
                    // moveTo. The reader layers them either way.
                    [
                        ("del".to_owned(), author.to_owned()),
                        ("moveTo".to_owned(), "A".to_owned())
                    ],
                    "{case}: {xml}"
                );
                assert_revision_ids_distinct(&xml);
                // The deletion's id is none of the move's.
                let ids: Vec<&str> = ["<w:del ", "<w:moveTo "]
                    .iter()
                    .flat_map(|tag| xml.match_indices(tag))
                    .map(|(at, _)| {
                        let id = &xml[at..][xml[at..].find(r#"w:id=""#).unwrap() + 6..];
                        &id[..id.find('"').unwrap()]
                    })
                    .collect();
                let mut distinct = ids.clone();
                distinct.sort();
                distinct.dedup();
                assert_eq!(distinct.len(), ids.len(), "{case}: {xml}");
                let mark = document
                    .paragraph(0)
                    .and_then(|paragraph| paragraph.properties.as_ref())
                    .and_then(|properties| properties.mark_revision.as_deref())
                    .unwrap();
                assert_eq!(mark.kind, RevisionKind::Deleted, "{case}");
                assert_eq!(
                    mark.insertion.as_deref().map(|layer| &layer.kind),
                    Some(&RevisionKind::MovedTo),
                    "{case}"
                );
            }
            let xml = common::document_xml(&document);
            let del = &xml[xml.find("<w:del ").unwrap()..];
            let del_id = &del[del.find(r#"w:id=""#).unwrap() + 6..];
            let del_id = &del_id[..del_id.find('"').unwrap()];
            for (command, joins) in [
                (
                    json!({ "type": "accept_revisions", "revision_id": del_id }),
                    true,
                ),
                (
                    json!({ "type": "reject_revisions", "revision_id": del_id }),
                    false,
                ),
                (
                    json!({ "type": "accept_revisions", "kind": "deleted" }),
                    true,
                ),
                (
                    json!({ "type": "reject_revisions", "kind": "deleted" }),
                    false,
                ),
            ] {
                let label = format!("{case} {command}");
                let (mut live, mut executor) = make();
                let live_xml = common::document_xml(&live);
                try_apply(&mut live, &mut executor, json!([command]))
                    .unwrap_or_else(|error| panic!("{label}: {error}"));
                for document in [&live, &reload(&live)] {
                    let xml = common::document_xml(document);
                    let texts = texts(document);
                    assert_eq!(texts[0] == "AaaBbb", joins, "{label}: {xml}");
                    if !joins {
                        assert_eq!(
                            first_mark_changes(&xml),
                            [("moveTo".to_owned(), "A".to_owned())],
                            "{label}: {xml}"
                        );
                    }
                }
                let mut selection = None;
                let mut ctx = CommandContext::new(&mut live, &mut selection);
                assert!(executor.undo(&mut ctx).unwrap());
                assert_eq!(common::document_xml(&live), live_xml, "undo of {label}");
            }
        }
    }
}

/// The moved text itself: a tracked deletion of it is saved inside its
/// `w:moveTo`, the layering the moved mark's deletion follows.
#[test]
fn a_tracked_deletion_of_moved_text_stays_inside_the_move() {
    let mut document = moved_by_a();
    let mut executor = CommandExecutor::new();
    start_tracking(&mut document, &mut executor, "B");
    delete_key(&mut document, &mut executor, (0, 3), true);
    let xml = common::document_xml(&document);
    let body = &xml[xml.find("</w:pPr>").unwrap()..];
    let deleted = body.find("<w:del ").unwrap();
    let before = &body[..deleted];
    assert!(
        before.rfind("<w:moveTo ") > before.rfind("</w:moveTo>"),
        "{xml}"
    );
    assert!(
        body[deleted..].find("<w:delText>a</w:delText>") < body[deleted..].find("</w:moveTo>"),
        "{xml}"
    );
}

/// A decision, the texts after it and the changes left on the first mark.
type Decided = (
    Value,
    &'static [&'static str],
    &'static [(&'static str, &'static str)],
);

/// #1165: a deletion stacked on a moved paragraph mark is decided with
/// its move. Accepting both, or rejecting the deletion, keeps what the
/// move put there; rejecting the move takes the mark out, and the
/// deletion with it, as rejecting an insertion does. Accepting the move
/// alone leaves the deletion pending.
#[test]
fn a_deletion_stacked_on_a_moved_mark_is_decided_with_the_move() {
    for backward in [true, false] {
        let make = || {
            let mut document = moved_by_a();
            let mut executor = CommandExecutor::new();
            start_tracking(&mut document, &mut executor, "B");
            let at = if backward { (1, 0) } else { (0, 3) };
            delete_key(&mut document, &mut executor, at, backward);
            (document, executor)
        };
        let cases: [Decided; 5] = [
            (json!({ "type": "accept_revisions" }), &["AaaBbb"], &[]),
            (json!({ "type": "reject_revisions" }), &["Bbb"], &[]),
            (
                json!({ "type": "accept_revisions", "revision_id": "1" }),
                &["Aaa", "Bbb"],
                &[("del", "B")],
            ),
            // The mark's move alone: the moved text stays, joined.
            (
                json!({ "type": "reject_revisions", "revision_id": "1" }),
                &["AaaBbb"],
                &[],
            ),
            (
                json!({ "type": "reject_revisions", "revision_ids": ["1", "2"] }),
                &["Bbb"],
                &[],
            ),
        ];
        for (command, expected, left) in cases {
            let label = format!("backward={backward} {command}");
            for fresh in [false, true] {
                let (mut document, mut executor) = make();
                if fresh {
                    document = reload(&document);
                    executor = CommandExecutor::new();
                }
                let before = common::document_xml(&document);
                try_apply(&mut document, &mut executor, json!([command.clone()]))
                    .unwrap_or_else(|error| panic!("{label}: {error}"));
                let after = common::document_xml(&document);
                for document in [&document, &reload(&document)] {
                    let xml = common::document_xml(document);
                    assert_eq!(texts(document), expected, "{label}: {xml}");
                    let marks: Vec<(String, String)> = mark_changes(&xml)
                        .into_iter()
                        .flatten()
                        .map(|(name, author, _)| (name, author))
                        .collect();
                    let left: Vec<(String, String)> = left
                        .iter()
                        .map(|(name, author)| (name.to_string(), author.to_string()))
                        .collect();
                    assert_eq!(marks, left, "{label}: {xml}");
                    assert!(!xml.contains(r#"<w:moveTo w:id="1""#), "{label}: {xml}");
                    assert_revision_ids_distinct(&xml);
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
    }
}
