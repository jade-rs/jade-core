//! Tracked paragraph marks inside a text box (#1139).

use jade_docx_editor::commands::insert_paragraph_break::InsertParagraphBreakCommand;
use jade_docx_editor::commands::CommandExecutor;
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use serde_json::{json, Value};

mod common;

fn apply(document: &mut WordDocument, executor: &mut CommandExecutor, commands: Value) {
    try_apply(document, executor, commands).unwrap();
}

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

/// A body paragraph "Host" holding a text box with `paragraphs`, written
/// as Word writes it: a DrawingML box with a VML fallback.
fn text_box_document(paragraphs: &[&str], host_mark: &str) -> WordDocument {
    let content: String = paragraphs
        .iter()
        .map(|text| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"))
        .collect();
    let host_properties = if host_mark.is_empty() {
        String::new()
    } else {
        format!("<w:pPr><w:rPr>{host_mark}</w:rPr></w:pPr>")
    };
    let body = format!(
        r#"<w:p>{host_properties}<w:r><w:t>Host</w:t></w:r>{}</w:p><w:p><w:r><w:t>After</w:t></w:r></w:p>"#,
        text_box_run(&content, Some(&content))
    );
    common::load(&common::package(&body, &[]))
}

fn reload(document: &WordDocument) -> WordDocument {
    common::load(&document.export_docx().unwrap())
}

fn xml(document: &WordDocument) -> String {
    common::document_xml(document)
}

/// The `w:txbxContent` copies of `xml`, DrawingML first.
fn copies(xml: &str) -> Vec<&str> {
    xml.split("<w:txbxContent>")
        .skip(1)
        .map(|rest| &rest[..rest.find("</w:txbxContent>").unwrap()])
        .collect()
}

/// The text of each text box paragraph, as the editor holds it.
fn box_texts(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .filter(|&index| document.is_text_box_paragraph_surface(index))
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

fn first_box_paragraph(document: &WordDocument) -> usize {
    (0..document.paragraph_count())
        .find(|&index| document.is_text_box_paragraph_surface(index))
        .unwrap()
}

/// `xml` without its `w:id` attributes: the two copies of a box hold the
/// same changes under ids of their own.
fn without_ids(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(at) = rest.find(r#" w:id=""#) {
        out.push_str(&rest[..at]);
        rest = &rest[at + 7..];
        rest = &rest[rest.find('"').unwrap() + 1..];
    }
    out.push_str(rest);
    out
}

/// The text box as saved, after checking that its DrawingML copy and its
/// VML fallback hold the same paragraphs and changes.
fn text_box_xml(document: &WordDocument) -> String {
    let xml = xml(document);
    let copies = copies(&xml);
    assert_eq!(copies.len(), 2, "{xml}");
    assert_eq!(without_ids(copies[0]), without_ids(copies[1]), "{xml}");
    copies[0].to_owned()
}

/// How many paragraph marks of `xml` are tracked deletions, and how many
/// tracked insertions.
fn tracked_marks(xml: &str) -> (usize, usize) {
    let marks: Vec<&str> = xml
        .split("<w:pPr>")
        .skip(1)
        .map(|rest| &rest[..rest.find("</w:pPr>").unwrap()])
        .collect();
    (
        marks.iter().filter(|mark| mark.contains("<w:del ")).count(),
        marks.iter().filter(|mark| mark.contains("<w:ins ")).count(),
    )
}

fn tracks_changes(xml: &str) -> bool {
    ["<w:del ", "<w:ins ", "<w:delText"]
        .iter()
        .any(|tag| xml.contains(tag))
}

/// Every tracked change saved has an id of its own.
fn assert_revision_ids_distinct(document: &WordDocument) {
    let xml = xml(document);
    let mut ids = Vec::new();
    for tag in ["<w:ins ", "<w:del "] {
        let mut rest = xml.as_str();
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

fn start_tracking(document: &mut WordDocument, executor: &mut CommandExecutor, author: &str) {
    apply(
        document,
        executor,
        json!([{ "type": "start_change_tracking", "author": author }]),
    );
}

fn undo(document: &mut WordDocument, executor: &mut CommandExecutor) {
    let mut selection = None;
    let mut context = jade_docx_editor::commands::CommandContext::new(document, &mut selection);
    assert!(executor.undo(&mut context).unwrap());
}

fn redo(document: &mut WordDocument, executor: &mut CommandExecutor) {
    let mut selection = None;
    let mut context = jade_docx_editor::commands::CommandContext::new(document, &mut selection);
    assert!(executor.redo(&mut context).unwrap());
}

/// `decision` (`accept_revisions` or `reject_revisions`, with `extra`
/// fields) taken on `document` by a fresh session.
fn decided(document: &WordDocument, decision: &str, extra: Value) -> WordDocument {
    let mut decided = reload(document);
    let mut command = json!({ "type": decision });
    command
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    apply(&mut decided, &mut CommandExecutor::new(), json!([command]));
    decided
}

const WORDS: [&str; 3] = ["one", "two", "three"];

/// #1139: a range from the second letter of a text box's first paragraph
/// to the third letter of its last, replaced by `typed` with changes
/// tracked. Word marks the text and the marks between the paragraphs
/// deleted; accepting joins the paragraphs and rejecting restores them,
/// in both copies of the box.
fn replacing_across_text_box_paragraphs(count: usize, typed: &str) {
    let mut executor = CommandExecutor::new();
    let mut document = text_box_document(&WORDS[..count], "");
    start_tracking(&mut document, &mut executor, "A");
    let original = text_box_xml(&document);
    let original_texts = box_texts(&document);
    let joined = vec![format!("o{typed}{}", &WORDS[count - 1][2..])];
    let first = first_box_paragraph(&document);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": first, "start_offset": 1,
                 "end_paragraph": first + count - 1, "end_offset": 2, "text": typed }]),
    );

    for document in [&document, &reload(&document)] {
        let xml = text_box_xml(document);
        assert_eq!(box_texts(document).len(), count, "{xml}");
        assert_eq!(tracked_marks(&xml), (count - 1, 0), "{xml}");
        assert!(xml.contains("<w:delText>ne</w:delText>"), "{xml}");
        if !typed.is_empty() {
            assert!(xml.contains(&format!("<w:t>{typed}</w:t>")), "{xml}");
        }
        assert_revision_ids_distinct(document);
    }

    for decided_document in [
        decided(&document, "accept_revisions", json!({})),
        reload(&decided(&document, "accept_revisions", json!({}))),
    ] {
        let xml = text_box_xml(&decided_document);
        assert!(!tracks_changes(&xml), "{xml}");
        assert_eq!(box_texts(&decided_document), joined, "{xml}");
    }
    for decided_document in [
        decided(&document, "reject_revisions", json!({})),
        reload(&decided(&document, "reject_revisions", json!({}))),
    ] {
        let xml = text_box_xml(&decided_document);
        assert!(!tracks_changes(&xml), "{xml}");
        assert_eq!(box_texts(&decided_document), original_texts, "{xml}");
    }

    let replaced = text_box_xml(&document);
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), original);
    assert_eq!(box_texts(&document), original_texts);
    redo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), replaced);

    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "accept_revisions" }]),
    );
    let xml = text_box_xml(&document);
    assert!(!tracks_changes(&xml), "{xml}");
    assert_eq!(box_texts(&document), joined);
    assert_eq!(box_texts(&reload(&document)), joined);
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), replaced);
    redo(&mut document, &mut executor);
    assert_eq!(box_texts(&document), joined);
    undo(&mut document, &mut executor);

    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "reject_revisions" }]),
    );
    let xml = text_box_xml(&document);
    assert!(!tracks_changes(&xml), "{xml}");
    assert_eq!(box_texts(&document), original_texts);
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), replaced);
}

#[test]
fn deleting_across_two_text_box_paragraphs_is_decided() {
    replacing_across_text_box_paragraphs(2, "");
}

#[test]
fn replacing_across_two_text_box_paragraphs_is_decided() {
    replacing_across_text_box_paragraphs(2, "X");
}

#[test]
fn deleting_across_three_text_box_paragraphs_is_decided() {
    replacing_across_text_box_paragraphs(3, "");
}

#[test]
fn replacing_across_three_text_box_paragraphs_is_decided() {
    replacing_across_text_box_paragraphs(3, "X");
}

/// The text of each body paragraph.
fn body_texts(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .filter(|&index| document.is_body_paragraph_surface(index))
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

/// The host paragraph's own mark is deleted too: deciding everything
/// decides both, and deciding one by its id leaves the other.
#[test]
fn a_text_box_and_its_host_paragraph_marks_are_decided_apart() {
    let mut executor = CommandExecutor::new();
    let mut document = text_box_document(
        &WORDS[..2],
        r#"<w:del w:id="90" w:author="B" w:date="2026-01-01T00:00:00Z"/>"#,
    );
    start_tracking(&mut document, &mut executor, "A");
    let first = first_box_paragraph(&document);
    let original_body = body_texts(&document);
    assert_eq!(original_body, ["Host", "After"]);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": first, "start_offset": 1,
                 "end_paragraph": first + 1, "end_offset": 2, "text": "X" }]),
    );
    let host_mark = |document: &WordDocument| {
        let xml = xml(document);
        let host = &xml[..xml.find("<w:r>").unwrap()];
        tracked_marks(host)
    };
    for document in [&document, &reload(&document)] {
        assert_eq!(host_mark(document), (1, 0));
        assert_eq!(tracked_marks(&text_box_xml(document)), (1, 0));
    }

    let accepted = decided(&document, "accept_revisions", json!({}));
    for accepted in [&accepted, &reload(&accepted)] {
        assert_eq!(body_texts(accepted), ["HostAfter"]);
        assert_eq!(box_texts(accepted), ["oXo"]);
        assert!(!tracks_changes(&xml(accepted)), "{}", xml(accepted));
        text_box_xml(accepted);
    }
    let rejected = decided(&document, "reject_revisions", json!({}));
    for rejected in [&rejected, &reload(&rejected)] {
        assert_eq!(body_texts(rejected), original_body);
        assert_eq!(box_texts(rejected), ["one", "two"]);
        assert!(!tracks_changes(&xml(rejected)), "{}", xml(rejected));
        text_box_xml(rejected);
    }

    let host_only = decided(
        &document,
        "accept_revisions",
        json!({ "revision_id": "90" }),
    );
    for host_only in [&host_only, &reload(&host_only)] {
        assert_eq!(body_texts(host_only), ["HostAfter"]);
        assert_eq!(box_texts(host_only).len(), 2);
        assert_eq!(tracked_marks(&text_box_xml(host_only)), (1, 0));
    }

    let box_mark = {
        let reloaded = reload(&document);
        let xml = xml(&reloaded);
        let marks = &xml[xml.find("<w:txbxContent>").unwrap()..];
        let mark = &marks[marks.find("<w:pPr><w:rPr><w:del ").unwrap()..];
        let id = &mark[mark.find(r#"w:id=""#).unwrap() + 6..];
        id[..id.find('"').unwrap()].to_owned()
    };
    let box_only = decided(
        &document,
        "accept_revisions",
        json!({ "revision_id": box_mark }),
    );
    for box_only in [&box_only, &reload(&box_only)] {
        assert_eq!(body_texts(box_only), original_body);
        assert_eq!(host_mark(box_only), (1, 0));
        assert_eq!(box_texts(box_only).len(), 1, "{}", xml(box_only));
        assert_eq!(tracked_marks(&text_box_xml(box_only)), (0, 0));
    }
}

/// Enter in a text box with changes tracked records an inserted mark;
/// Backspace by another author at the start of a box paragraph records a
/// deleted one. Both copies of the box hold them, and deciding them
/// splits or joins both.
#[test]
fn tracked_enter_and_backspace_in_a_text_box() {
    let mut executor = CommandExecutor::new();
    let mut document = text_box_document(&WORDS[..2], "");
    start_tracking(&mut document, &mut executor, "A");
    let original = text_box_xml(&document);
    let first = first_box_paragraph(&document);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_paragraph_break", "paragraph": first, "offset": 1 }]),
    );
    for document in [&document, &reload(&document)] {
        let xml = text_box_xml(document);
        assert_eq!(box_texts(document), ["o", "ne", "two"], "{xml}");
        assert_eq!(tracked_marks(&xml), (0, 1), "{xml}");
        assert_revision_ids_distinct(document);
    }
    let split = text_box_xml(&document);
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), original);
    redo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), split);

    let rejected = decided(&document, "reject_revisions", json!({}));
    assert_eq!(box_texts(&rejected), ["one", "two"]);
    assert!(!tracks_changes(&text_box_xml(&rejected)));
    let accepted = decided(&document, "accept_revisions", json!({}));
    assert_eq!(box_texts(&accepted), ["o", "ne", "two"]);
    assert!(!tracks_changes(&text_box_xml(&accepted)));
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "reject_revisions" }]),
    );
    assert_eq!(box_texts(&document), ["one", "two"]);
    assert!(!tracks_changes(&text_box_xml(&document)));
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), split);

    // Another author deletes the mark between "ne" and "two".
    let mut document = reload(&document);
    let mut executor = CommandExecutor::new();
    start_tracking(&mut document, &mut executor, "B");
    let before = text_box_xml(&document);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "delete_text", "paragraph": first + 2, "offset": 0,
                 "direction": "backward", "count": 1 }]),
    );
    for document in [&document, &reload(&document)] {
        let xml = text_box_xml(document);
        assert_eq!(box_texts(document).len(), 3, "{xml}");
        assert_eq!(tracked_marks(&xml), (1, 1), "{xml}");
        assert_revision_ids_distinct(document);
    }
    let marked = text_box_xml(&document);
    undo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), before);
    redo(&mut document, &mut executor);
    assert_eq!(text_box_xml(&document), marked);

    let accepted = decided(&document, "accept_revisions", json!({}));
    for accepted in [&accepted, &reload(&accepted)] {
        assert_eq!(box_texts(accepted), ["o", "netwo"]);
        assert!(!tracks_changes(&text_box_xml(accepted)));
    }
    let rejected = decided(&document, "reject_revisions", json!({}));
    for rejected in [&rejected, &reload(&rejected)] {
        assert_eq!(box_texts(rejected), ["one", "two"]);
        assert!(!tracks_changes(&text_box_xml(rejected)));
    }
}

/// A DrawingML text box around `content`, with a VML fallback around
/// `fallback` when there is one.
fn text_box_run(content: &str, fallback: Option<&str>) -> String {
    let drawing = format!(
        r#"<w:drawing><wp:inline><wp:extent cx="914400" cy="457200"/><wp:docPr id="1" name="Box 1"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{content}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing>"#
    );
    match fallback {
        Some(fallback) => format!(
            r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps">{drawing}</mc:Choice><mc:Fallback><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape id="Box1" style="width:72pt;height:36pt"><v:textbox><w:txbxContent>{fallback}</w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>"#
        ),
        None => format!("<w:r>{drawing}</w:r>"),
    }
}

#[test]
fn enter_keeps_a_bookmarked_simple_field_in_both_text_box_copies() {
    for instruction in ["AUTHOR", "QUOTE &quot;q&quot;"] {
        let content = |bookmark_id: u32| {
            format!(
                r#"<w:p><w:r><w:t>ab</w:t></w:r><w:fldSimple w:instr=" {instruction} "><w:r><w:t>pqr</w:t></w:r></w:fldSimple><w:fldSimple w:instr=" {instruction} "><w:bookmarkStart w:id="{bookmark_id}" w:name="mark"/><w:r><w:t>uvw</w:t></w:r><w:bookmarkEnd w:id="{bookmark_id}"/></w:fldSimple><w:r><w:t>cd</w:t></w:r></w:p>"#
            )
        };
        let body = format!(
            "<w:p>{}</w:p>",
            text_box_run(&content(7), Some(&content(8)))
        );
        let data = common::package(&body, &[]);
        for tracked in [false, true] {
            for after_field in [false, true] {
                let mut document = common::load(&data);
                let paragraph = first_box_paragraph(&document);
                let runs = &document.paragraph(paragraph).unwrap().runs;
                // A live AUTHOR field can have no model text even when its
                // cached result is nonempty. Use the plain text on each side
                // to choose caret offsets that distinguish the two cases.
                let length: usize = runs.iter().map(|run| run.text.len()).sum();
                let offset = if after_field { length - 1 } else { 2 };
                let rendered_offset = document
                    .model_to_rendered_text_position(TextPosition::new(paragraph, offset))
                    .offset;
                let mut executor = CommandExecutor::new();
                if tracked {
                    apply(
                        &mut document,
                        &mut executor,
                        json!([{ "type": "start_change_tracking", "author": "reviewer" }]),
                    );
                }
                let before = xml(&document);
                apply(
                    &mut document,
                    &mut executor,
                    json!([{ "type": "insert_paragraph_break", "paragraph": paragraph, "offset": rendered_offset }]),
                );
                let check = |document: &WordDocument| {
                    let saved = xml(document);
                    let parts = copies(&saved);
                    assert_eq!(parts.len(), 2);
                    for (part, id) in parts.into_iter().zip([7, 8]) {
                        assert_eq!(part.matches("<w:fldSimple ").count(), 2, "{part}");
                        let paragraphs: Vec<_> = part.split_terminator("</w:p>").collect();
                        assert_eq!(paragraphs.len(), 2, "{part}");
                        let anchor = format!(r#"<w:bookmarkStart w:id="{id}" w:name="mark"/>"#);
                        assert_eq!(part.matches(&anchor).count(), 1, "{part}");
                        assert!(
                            paragraphs[usize::from(!after_field)]
                                .split("<w:fldSimple ")
                                .skip(1)
                                .any(|field| field.split_once("</w:fldSimple>").is_some_and(
                                    |(field, _)| {
                                        field.contains(&anchor)
                                            && field.contains(&format!(
                                                r#"<w:bookmarkEnd w:id="{id}"/>"#
                                            ))
                                    }
                                )),
                            "{instruction} tracked={tracked} after_field={after_field} \
                             offset={offset} rendered_offset={rendered_offset}: {part}"
                        );
                    }
                };
                check(&document);
                let after = xml(&document);
                let reopened = reload(&document);
                check(&reopened);
                assert_eq!(box_texts(&reopened), box_texts(&document));
                undo(&mut document, &mut executor);
                assert_eq!(xml(&document), before);
                redo(&mut document, &mut executor);
                assert_eq!(xml(&document), after);
            }
        }
    }
}

/// How many `w:p` elements `copy` holds.
fn paragraph_count(copy: &str) -> usize {
    ["<w:p>", "<w:p ", "<w:p/>"]
        .iter()
        .map(|tag| copy.matches(tag).count())
        .sum()
}

/// The bookmark tags inside each field of `copy`, field by field: in a
/// `w:fldSimple`, or, when Enter went into its result, between its `begin`
/// and `end`.
fn bookmarks_by_field(copy: &str) -> Vec<Vec<&str>> {
    let forms = [
        ("<w:fldSimple ", "</w:fldSimple>"),
        (
            r#"<w:fldChar w:fldCharType="begin""#,
            r#"<w:fldChar w:fldCharType="end""#,
        ),
    ];
    let mut fields = Vec::new();
    let mut rest = copy;
    while let Some((start, close)) = (forms.iter())
        .filter_map(|(open, close)| Some((rest.find(open)?, close)))
        .min()
    {
        let from = &rest[start..];
        let field = &from[..from.find(close).unwrap()];
        fields.push(
            field
                .match_indices("<w:bookmark")
                .map(|(at, _)| &field[at..at + field[at..].find("/>").unwrap() + 2])
                .collect(),
        );
        rest = &from[field.len()..];
    }
    fields
}

/// Enter at every offset of a text box paragraph holding a simple field
/// with a bookmark in it, alone or after a plain simple field, and two
/// plain fields as a control, as AUTHOR and QUOTE, tracked or not, then
/// Backspace to join the paragraphs again. In both copies of the box each
/// field stays a field, holding its own bookmark, written once, over both
/// paragraphs when Enter went into its result; a reload
/// gives back the same XML and text, and undo and redo are byte-exact.
#[test]
fn enter_and_backspace_keep_simple_fields_and_their_markers_in_both_text_box_copies() {
    let bookmarked = |instr: &str, id: u32| {
        format!(
            r#"<w:fldSimple w:instr=" {instr} "><w:bookmarkStart w:id="{id}" w:name="mark"/><w:r><w:t>uvw</w:t></w:r><w:bookmarkEnd w:id="{id}"/></w:fldSimple>"#
        )
    };
    let plain = |instr: &str| {
        format!(r#"<w:fldSimple w:instr=" {instr} "><w:r><w:t>pqr</w:t></w:r></w:fldSimple>"#)
    };
    let text = |text: &str| format!(r#"<w:r><w:t>{text}</w:t></w:r>"#);
    for instr in ["AUTHOR", "QUOTE &quot;q&quot;"] {
        let shapes: [&dyn Fn(u32) -> String; 3] = [
            &|id| [text("ab"), bookmarked(instr, id), text("cd")].concat(),
            &|id| [text("ab"), plain(instr), bookmarked(instr, id), text("cd")].concat(),
            &|_| [text("ab"), plain(instr), plain(instr), text("cd")].concat(),
        ];
        for shape in shapes {
            let body = format!(
                "<w:p><w:r><w:t>Host</w:t></w:r>{}</w:p>",
                text_box_run(
                    &format!("<w:p>{}</w:p>", shape(7)),
                    Some(&format!("<w:p>{}</w:p>", shape(8)))
                )
            );
            let data = common::package(&body, &[]);
            let loaded = common::load(&data);
            let original = xml(&loaded);
            let original_fields: Vec<_> = copies(&original)
                .into_iter()
                .map(|copy| {
                    bookmarks_by_field(copy)
                        .into_iter()
                        .map(|tags| tags.into_iter().map(str::to_owned).collect::<Vec<_>>())
                        .collect::<Vec<_>>()
                })
                .collect();
            assert_eq!(original_fields.len(), 2);
            let original_texts = box_texts(&loaded);
            let first = first_box_paragraph(&loaded);
            let length: usize = loaded
                .paragraph(first)
                .unwrap()
                .runs
                .iter()
                .map(|run| run.text.len())
                .sum();
            let check = |document: &WordDocument, paragraphs: usize, at: &str| {
                let saved = xml(document);
                let parts = copies(&saved);
                assert_eq!(parts.len(), 2, "{at}: {saved}");
                for (part, fields) in parts.iter().zip(&original_fields) {
                    assert_eq!(paragraph_count(part), paragraphs, "{at}: {part}");
                    assert_eq!(&bookmarks_by_field(part), fields, "{at}: {part}");
                    for tag in fields.iter().flatten() {
                        assert_eq!(part.matches(tag.as_str()).count(), 1, "{at}: {part}");
                    }
                }
                let reopened = reload(document);
                assert_eq!(xml(&reopened), saved, "{at}: reload");
                assert_eq!(box_texts(&reopened), box_texts(document), "{at}: reload");
            };
            for tracked in [false, true] {
                for offset in 0..=length {
                    let at = format!("{} tracked={tracked} Enter at {offset}", shape(7));
                    let mut document = common::load(&data);
                    let mut executor = CommandExecutor::new();
                    if tracked {
                        start_tracking(&mut document, &mut executor, "reviewer");
                    }
                    let before = xml(&document);
                    let rendered = document
                        .model_to_rendered_text_position(TextPosition::new(first, offset))
                        .offset;
                    apply(
                        &mut document,
                        &mut executor,
                        json!([{ "type": "insert_paragraph_break", "paragraph": first, "offset": rendered }]),
                    );
                    check(&document, 2, &at);
                    let after = xml(&document);
                    undo(&mut document, &mut executor);
                    assert_eq!(xml(&document), before, "{at}: undo");
                    redo(&mut document, &mut executor);
                    assert_eq!(xml(&document), after, "{at}: redo");

                    apply(
                        &mut document,
                        &mut executor,
                        json!([{ "type": "delete_text", "paragraph": first + 1, "offset": 0,
                                 "direction": "backward", "count": 1 }]),
                    );
                    let joined = format!("{at} and Backspace");
                    if tracked {
                        // A tracked Backspace may mark the new paragraph mark
                        // deleted rather than remove it.
                        let paragraphs = paragraph_count(copies(&xml(&document))[0]);
                        check(&document, paragraphs, &joined);
                    } else {
                        check(&document, 1, &joined);
                        assert_eq!(box_texts(&document), original_texts, "{joined}");
                    }
                }
            }
        }
    }
}

/// A group of one text box around `content`, with a VML group around
/// `fallback`: the editor gives its paragraphs no surface of their own.
fn grouped_box_run(content: &str, fallback: &str) -> String {
    format!(
        r#"<w:r><mc:AlternateContent><mc:Choice Requires="wpg"><w:drawing><wp:inline><wp:extent cx="914400" cy="457200"/><wp:docPr id="2" name="Group 2"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"><wpg:wgp><wpg:cNvGrpSpPr/><wpg:grpSpPr/><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{content}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></wpg:wgp></a:graphicData></a:graphic></wp:inline></w:drawing></mc:Choice><mc:Fallback><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:group id="Group2" style="width:72pt;height:36pt"><v:shape id="Box3" style="width:72pt;height:36pt"><v:textbox><w:txbxContent>{fallback}</w:txbxContent></v:textbox></v:shape></v:group></w:pict></mc:Fallback></mc:AlternateContent></w:r>"#
    )
}

/// Three paragraphs as another author's review leaves them: "one" with its
/// mark deleted and "+" inserted, "two" with its mark inserted and "-"
/// deleted, then "three". The changes carry ids `base` to `base + 3`, in
/// that order.
fn reviewed_paragraphs(base: u32) -> String {
    let attributes = |offset: u32| {
        format!(
            r#"w:id="{}" w:author="B" w:date="2026-01-01T00:00:00Z""#,
            base + offset
        )
    };
    format!(
        "<w:p><w:pPr><w:rPr><w:del {}/></w:rPr></w:pPr><w:r><w:t>one</w:t></w:r><w:ins {}><w:r><w:t>+</w:t></w:r></w:ins></w:p>\
         <w:p><w:pPr><w:rPr><w:ins {}/></w:rPr></w:pPr><w:r><w:t>two</w:t></w:r><w:del {}><w:r><w:delText>-</w:delText></w:r></w:del></w:p>\
         <w:p><w:r><w:t>three</w:t></w:r></w:p>",
        attributes(0),
        attributes(1),
        attributes(2),
        attributes(3),
    )
}

/// A text box the editor gives no surface of its own.
#[derive(Clone, Copy, Debug)]
enum Unsurfaced {
    /// One of a `wpg:wgp` group, with a `v:group` fallback.
    Grouped,
    /// Inside a text box (with a VML fallback) of the paragraph.
    Nested,
}

#[derive(Clone, Copy, Debug)]
enum Container {
    /// The body; the paragraph holding the box has its own mark deleted and
    /// the next one an inserted "!".
    Body,
    /// The only cell of a table.
    Cell,
}

/// A paragraph "Host" holding an `Unsurfaced` box of
/// [`reviewed_paragraphs`], ids 80 on in its DrawingML copy and 90 on in
/// its VML one, followed by a paragraph "After".
fn unsurfaced_box_document(shape: Unsurfaced, container: Container) -> WordDocument {
    let boxed = match shape {
        Unsurfaced::Grouped => grouped_box_run(&reviewed_paragraphs(80), &reviewed_paragraphs(90)),
        Unsurfaced::Nested => {
            let outer = |base| {
                format!(
                    "<w:p><w:r><w:t>Outer</w:t></w:r>{}</w:p>",
                    text_box_run(&reviewed_paragraphs(base), None)
                )
            };
            text_box_run(&outer(80), Some(&outer(90)))
        }
    };
    let changes = r#"w:author="C" w:date="2026-01-01T00:00:00Z""#;
    let body = match container {
        Container::Body => format!(
            r#"<w:p><w:pPr><w:rPr><w:del w:id="70" {changes}/></w:rPr></w:pPr><w:r><w:t>Host</w:t></w:r>{boxed}</w:p><w:p><w:r><w:t>After</w:t></w:r><w:ins w:id="71" {changes}><w:r><w:t>!</w:t></w:r></w:ins></w:p>"#
        ),
        Container::Cell => format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="5000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>Host</w:t></w:r>{boxed}</w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>After</w:t></w:r></w:p>"#
        ),
    };
    common::load(&common::package(&body, &[]))
}

const SHAPES: [Unsurfaced; 2] = [Unsurfaced::Grouped, Unsurfaced::Nested];
const CONTAINERS: [Container; 2] = [Container::Body, Container::Cell];

/// The two copies of the box the editor gives no surface (the innermost
/// `w:txbxContent`s), after checking they hold the same paragraphs and
/// changes.
fn unsurfaced_copies(document: &WordDocument) -> Vec<String> {
    let xml = xml(document);
    let copies: Vec<String> = xml
        .split("<w:txbxContent>")
        .skip(1)
        .filter_map(|rest| {
            rest.find("</w:txbxContent>")
                .map(|end| rest[..end].to_owned())
        })
        .collect();
    assert_eq!(copies.len(), 2, "{xml}");
    assert_eq!(without_ids(&copies[0]), without_ids(&copies[1]), "{xml}");
    copies
}

/// The text (`w:t`, so not deleted text) of each paragraph of `copy`.
fn paragraph_texts(copy: &str) -> Vec<String> {
    copy.replace("<w:p ", "<w:p>")
        .split("<w:p>")
        .skip(1)
        .map(|paragraph| {
            let mut text = String::new();
            let mut rest = paragraph;
            while let Some(at) = rest.find("<w:t") {
                rest = &rest[at + 4..];
                if !(rest.starts_with('>') || rest.starts_with(' ')) {
                    continue;
                }
                rest = &rest[rest.find('>').unwrap() + 1..];
                let end = rest.find("</w:t>").unwrap();
                text.push_str(&rest[..end]);
                rest = &rest[end..];
            }
            text
        })
        .collect()
}

/// The `w:id` of each tracked change of `copy`, in order.
fn change_ids(copy: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut rest = copy;
    while let Some(at) = ["<w:ins ", "<w:del "]
        .iter()
        .filter_map(|tag| rest.find(tag))
        .min()
    {
        rest = &rest[at + 7..];
        let id = &rest[rest.find(r#"w:id=""#).unwrap() + 6..];
        ids.push(id[..id.find('"').unwrap()].to_owned());
    }
    ids
}

/// The text of each paragraph of the box, as [`paragraph_texts`] reads it
/// before any decision.
const REVIEWED: [&str; 3] = ["one+", "two", "three"];

/// What deciding the box's changes leaves: accepted, "one"'s deleted mark
/// joins it with "two"; rejected, "two"'s inserted mark joins it with
/// "three".
fn all_decided(decision: &str) -> Vec<&'static str> {
    if decision == "accept_revisions" {
        vec!["one+two", "three"]
    } else {
        vec!["one", "two-three"]
    }
}

/// #1144: Accept All and Reject All decide every change of a box the
/// editor gives no surface, in both its copies, joining its paragraphs
/// where Word does, and undo puts the file back byte for byte.
#[test]
fn deciding_all_changes_in_boxes_without_surfaces() {
    for shape in SHAPES {
        for container in CONTAINERS {
            let original = unsurfaced_box_document(shape, container);
            for copy in unsurfaced_copies(&original) {
                assert_eq!(paragraph_texts(&copy), REVIEWED);
                assert_eq!(change_ids(&copy).len(), 4);
            }
            assert_revision_ids_distinct(&reload(&original));
            for decision in ["accept_revisions", "reject_revisions"] {
                let case = format!("{shape:?} {container:?} {decision}");
                let decided = decided(&original, decision, json!({}));
                for decided in [&decided, &reload(&decided)] {
                    for copy in unsurfaced_copies(decided) {
                        assert_eq!(paragraph_texts(&copy), all_decided(decision), "{case}");
                    }
                    assert!(!tracks_changes(&xml(decided)), "{case}: {}", xml(decided));
                    if let Container::Body = container {
                        let body = if decision == "accept_revisions" {
                            vec!["HostAfter!"]
                        } else {
                            vec!["Host", "After"]
                        };
                        assert_eq!(body_texts(decided), body, "{case}");
                    }
                }

                let mut document = reload(&original);
                let mut executor = CommandExecutor::new();
                let before = xml(&document);
                apply(&mut document, &mut executor, json!([{ "type": decision }]));
                let after = xml(&document);
                assert!(!tracks_changes(&after), "{case}: {after}");
                undo(&mut document, &mut executor);
                assert_eq!(xml(&document), before, "{case}");
                redo(&mut document, &mut executor);
                assert_eq!(xml(&document), after, "{case}");
            }
        }
    }
}

/// #1144: a change decided by its id, the one of either copy, is decided
/// in both copies and alone, on the file as loaded and as saved again
/// (where the copies carry ids of their own).
#[test]
fn deciding_one_change_in_a_box_without_a_surface_decides_both_copies() {
    for shape in SHAPES {
        for container in CONTAINERS {
            for reloaded in [false, true] {
                let load = || {
                    let document = unsurfaced_box_document(shape, container);
                    if reloaded {
                        reload(&document)
                    } else {
                        document
                    }
                };
                for slot in 0..4 {
                    for copy in 0..2 {
                        for decision in ["accept_revisions", "reject_revisions"] {
                            let case = format!(
                                "{shape:?} {container:?} reloaded {reloaded} change {slot} copy {copy} {decision}"
                            );
                            let mut document = load();
                            let id = change_ids(&unsurfaced_copies(&document)[copy])[slot].clone();
                            let accept = decision == "accept_revisions";
                            let expected: Vec<&str> = match (slot, accept) {
                                (0, true) => vec!["one+two", "three"],
                                (1, false) => vec!["one", "two", "three"],
                                (2, false) => vec!["one+", "twothree"],
                                (3, false) => vec!["one+", "two-", "three"],
                                _ => REVIEWED.to_vec(),
                            };
                            apply(
                                &mut document,
                                &mut CommandExecutor::new(),
                                json!([{ "type": decision, "revision_id": id }]),
                            );
                            for document in [&document, &reload(&document)] {
                                for copy in unsurfaced_copies(document) {
                                    assert_eq!(paragraph_texts(&copy), expected, "{case}");
                                    assert_eq!(change_ids(&copy).len(), 3, "{case}: {copy}");
                                }
                                assert_revision_ids_distinct(document);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The first paragraph whose text starts with `text`.
fn paragraph_with_text(document: &WordDocument, text: &str) -> usize {
    (0..document.paragraph_count())
        .find(|&index| {
            document
                .paragraph(index)
                .unwrap()
                .runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>()
                .starts_with(text)
        })
        .unwrap()
}

/// #1144: a decision over the paragraph holding the box (for a box in a
/// box, the outer box's paragraph) decides the box's changes as deciding
/// everything does; one over another paragraph leaves them.
#[test]
fn deciding_a_range_decides_the_boxes_without_surfaces_in_it() {
    for shape in SHAPES {
        for container in CONTAINERS {
            for decision in ["accept_revisions", "reject_revisions"] {
                let case = format!("{shape:?} {container:?} {decision}");
                let mut document = reload(&unsurfaced_box_document(shape, container));
                let holder = paragraph_with_text(
                    &document,
                    match shape {
                        Unsurfaced::Grouped => "Host",
                        Unsurfaced::Nested => "Outer",
                    },
                );
                let mut elsewhere = reload(&document);
                let after = paragraph_with_text(&elsewhere, "After");
                let mut executor = CommandExecutor::new();
                let before = xml(&document);
                apply(
                    &mut document,
                    &mut executor,
                    json!([{ "type": decision, "start_paragraph": holder, "end_paragraph": holder }]),
                );
                for document in [&document, &reload(&document)] {
                    for copy in unsurfaced_copies(document) {
                        assert_eq!(paragraph_texts(&copy), all_decided(decision), "{case}");
                        assert!(change_ids(&copy).is_empty(), "{case}: {copy}");
                    }
                }
                let decided = xml(&document);
                undo(&mut document, &mut executor);
                assert_eq!(xml(&document), before, "{case}");
                redo(&mut document, &mut executor);
                assert_eq!(xml(&document), decided, "{case}");

                apply(
                    &mut elsewhere,
                    &mut CommandExecutor::new(),
                    json!([{ "type": decision, "start_paragraph": after, "end_paragraph": after }]),
                );
                for copy in unsurfaced_copies(&elsewhere) {
                    assert_eq!(paragraph_texts(&copy), REVIEWED, "{case}");
                    assert_eq!(change_ids(&copy).len(), 4, "{case}");
                }
            }
        }
    }
}

/// #1144: the outer box's paragraph holding the inner box has its mark
/// deleted too. Deciding everything joins it with the outer box's next
/// paragraph, taking the inner box along, decided.
#[test]
fn a_box_in_a_box_moves_with_its_joined_paragraph() {
    let outer = |base: u32| {
        format!(
            r#"<w:p><w:pPr><w:rPr><w:del w:id="{}" w:author="C" w:date="2026-01-01T00:00:00Z"/></w:rPr></w:pPr><w:r><w:t>Outer</w:t></w:r>{}</w:p><w:p><w:r><w:t>Second</w:t></w:r></w:p>"#,
            base + 9,
            text_box_run(&reviewed_paragraphs(base), None)
        )
    };
    let document = common::load(&common::package(
        &format!(
            "<w:p><w:r><w:t>Host</w:t></w:r>{}</w:p><w:p><w:r><w:t>After</w:t></w:r></w:p>",
            text_box_run(&outer(80), Some(&outer(90)))
        ),
        &[],
    ));
    for decision in ["accept_revisions", "reject_revisions"] {
        let decided = decided(&document, decision, json!({}));
        for decided in [&decided, &reload(&decided)] {
            let xml = xml(decided);
            assert!(!tracks_changes(&xml), "{decision}: {xml}");
            for copy in unsurfaced_copies(decided) {
                assert_eq!(paragraph_texts(&copy), all_decided(decision), "{decision}");
            }
            let outer: Vec<String> = (0..decided.paragraph_count())
                .filter(|&index| decided.is_text_box_paragraph_surface(index))
                .map(|index| {
                    decided
                        .paragraph(index)
                        .unwrap()
                        .runs
                        .iter()
                        .map(|run| run.text.as_str())
                        .collect()
                })
                .collect();
            let expected = if decision == "accept_revisions" {
                vec!["OuterSecond"]
            } else {
                vec!["Outer", "Second"]
            };
            assert_eq!(outer, expected, "{decision}: {xml}");
        }
    }
}

/// The text the editor holds for each text box and grouped shape, as it
/// draws them.
fn drawn_box_texts(document: &WordDocument) -> Vec<String> {
    fn group_texts(group: &jade_docx_reader::document::RunShapeGroup, out: &mut Vec<String>) {
        out.extend(group.children.iter().map(|child| child.text.clone()));
        for group in &group.groups {
            group_texts(group, out);
        }
    }
    let mut texts = Vec::new();
    for index in 0..document.paragraph_count() {
        for run in &document.paragraph(index).unwrap().runs {
            texts.extend(run.text_box.as_ref().map(|text_box| text_box.text.clone()));
            if let Some(group) = run
                .image
                .as_ref()
                .and_then(|image| image.shape_group.as_ref())
            {
                group_texts(group, &mut texts);
            }
        }
    }
    texts
}

/// #1144 review: after a decision the editor draws a box with no surface
/// as decided, not as it was loaded, and undo and redo bring back what it
/// drew before and after.
#[test]
fn boxes_without_surfaces_are_drawn_as_decided() {
    for shape in SHAPES {
        for decision in ["accept_revisions", "reject_revisions"] {
            let case = format!("{shape:?} {decision}");
            let mut document = reload(&unsurfaced_box_document(shape, Container::Cell));
            let loaded = "one+\ntwo-\nthree".to_owned();
            assert!(
                drawn_box_texts(&document).contains(&loaded),
                "{case}: {:?}",
                drawn_box_texts(&document)
            );
            let mut executor = CommandExecutor::new();
            let before = xml(&document);
            apply(&mut document, &mut executor, json!([{ "type": decision }]));
            let drawn = all_decided(decision).join("\n");
            let after = xml(&document);
            let texts = drawn_box_texts(&document);
            assert!(
                texts.contains(&drawn) && !texts.contains(&loaded),
                "{case}: {texts:?}"
            );
            undo(&mut document, &mut executor);
            assert_eq!(xml(&document), before, "{case}");
            assert!(drawn_box_texts(&document).contains(&loaded), "{case}");
            redo(&mut document, &mut executor);
            assert_eq!(xml(&document), after, "{case}");
            assert!(drawn_box_texts(&document).contains(&drawn), "{case}");
        }
    }
}

/// #1144 review, #1146: Enter and Backspace in the paragraph of an editable
/// box holding a decided box keep that box as decided, in both copies, not
/// with its changes back, and redo writes it byte for byte.
#[test]
fn editing_around_a_decided_box_inside_a_box_keeps_it_decided() {
    for decision in ["accept_revisions", "reject_revisions"] {
        let mut document = reload(&unsurfaced_box_document(
            Unsurfaced::Nested,
            Container::Body,
        ));
        let mut executor = CommandExecutor::new();
        let mut steps = vec![xml(&document)];
        apply(&mut document, &mut executor, json!([{ "type": decision }]));
        steps.push(xml(&document));
        let outer = paragraph_with_text(&document, "Outer");
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "insert_paragraph_break", "paragraph": outer, "offset": 2 }]),
        );
        steps.push(xml(&document));
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "delete_text", "paragraph": outer + 1, "offset": 0,
                     "direction": "backward", "count": 1 }]),
        );
        steps.push(xml(&document));
        for document in [&document, &reload(&document)] {
            let xml = xml(document);
            assert!(!tracks_changes(&xml), "{decision}: {xml}");
            // Both copies of the inner box stay as the decision left them.
            for copy in unsurfaced_copies(document) {
                assert_eq!(paragraph_texts(&copy), all_decided(decision), "{decision}");
            }
            assert!(
                drawn_box_texts(document).contains(&all_decided(decision).join("\n")),
                "{decision}: {:?}",
                drawn_box_texts(document)
            );
        }
        for step in (0..3).rev() {
            undo(&mut document, &mut executor);
            assert_eq!(xml(&document), steps[step], "{decision}: undo to {step}");
        }
        for (step, expected) in steps.iter().enumerate().skip(1) {
            redo(&mut document, &mut executor);
            assert_eq!(&xml(&document), expected, "{decision}: redo to {step}");
        }
    }
}

/// Rejecting the only run of a hyperlink in a box with no surface takes the
/// hyperlink with it, in both copies.
#[test]
fn rejecting_a_hyperlink_insertion_in_a_box_without_a_surface() {
    let content = |base: u32| {
        format!(
            r#"<w:p><w:r><w:t>see </w:t></w:r><w:hyperlink w:anchor="x"><w:ins w:id="{base}" w:author="B" w:date="2026-01-01T00:00:00Z"><w:r><w:t>link</w:t></w:r></w:ins></w:hyperlink></w:p>"#
        )
    };
    let document = common::load(&common::package(
        &format!(
            "<w:p><w:r><w:t>Host</w:t></w:r>{}</w:p>",
            grouped_box_run(&content(80), &content(90))
        ),
        &[],
    ));
    let rejected = decided(&document, "reject_revisions", json!({}));
    for copy in unsurfaced_copies(&rejected) {
        assert_eq!(paragraph_texts(&copy), ["see "]);
        assert!(!copy.contains("hyperlink"), "{copy}");
    }
}

/// What an editable box's paragraph can hold besides text.
#[derive(Clone, Copy, Debug)]
enum Nested {
    /// A text box with a VML fallback of its own, reviewed in both.
    Box,
    /// A `wpg:wgp` group of one text box, with a `v:group` fallback.
    Group,
    /// An inline picture.
    Picture,
}

const NESTED: [Nested; 3] = [Nested::Box, Nested::Group, Nested::Picture];

/// The run of a `Nested` object.
fn object_run(nested: Nested) -> String {
    match nested {
        Nested::Box => format!(
            r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:inline><wp:extent cx="457200" cy="228600"/><wp:docPr id="5" name="Inner 5"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></mc:Choice><mc:Fallback><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape id="Inner5" style="width:36pt;height:18pt"><v:textbox><w:txbxContent>{}</w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>"#,
            reviewed_paragraphs(80),
            reviewed_paragraphs(90)
        ),
        Nested::Group => grouped_box_run(&reviewed_paragraphs(80), &reviewed_paragraphs(90)),
        Nested::Picture => r#"<w:r><w:drawing><wp:inline><wp:extent cx="190500" cy="95250"/><wp:docPr id="7" name="Picture 7"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="7" name="Picture 7"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId10"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="190500" cy="95250"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#.to_owned(),
    }
}

/// An editable box (with a VML fallback) whose first paragraph is "Outer",
/// a `Nested` object, then "Tail", and whose second is "Second".
fn nested_object_document(nested: Nested) -> WordDocument {
    let paragraphs = ["Outer*Tail", "Second"];
    boxed_object_document(nested, &paragraphs, &paragraphs)
}

/// A `w:p` of `text`, `*` standing for a `Nested` object.
fn object_paragraph(nested: Nested, text: &str) -> String {
    let runs: Vec<String> = text
        .split('*')
        .map(|text| {
            if text.is_empty() {
                String::new()
            } else {
                format!("<w:r><w:t>{text}</w:t></w:r>")
            }
        })
        .collect();
    format!("<w:p>{}</w:p>", runs.join(&object_run(nested)))
}

/// An editable box whose paragraphs are `paragraphs`, with a VML fallback
/// whose paragraphs are `fallback`: `*` stands for a `Nested` object.
fn boxed_object_document(nested: Nested, paragraphs: &[&str], fallback: &[&str]) -> WordDocument {
    let content = |paragraphs: &[&str]| -> String {
        paragraphs
            .iter()
            .map(|text| object_paragraph(nested, text))
            .collect()
    };
    common::load(&common::package(
        &format!(
            "<w:p><w:r><w:t>Host</w:t></w:r>{}</w:p><w:p><w:r><w:t>After</w:t></w:r></w:p>",
            text_box_run(&content(paragraphs), Some(&content(fallback)))
        ),
        &[("image1.png", common::png())],
    ))
}

/// The end of the element of `xml` that starts at `start` with `<{name}`.
fn element_end(xml: &str, start: usize, name: &str) -> usize {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut depth = 0usize;
    let mut at = start;
    loop {
        let next_open = xml[at..]
            .match_indices(&open)
            .map(|(offset, _)| at + offset)
            .find(|&found| matches!(xml.as_bytes()[found + open.len()], b'>' | b' ' | b'/'));
        let next_close = xml[at..].find(&close).map(|offset| at + offset).unwrap();
        match next_open {
            Some(found) if found < next_close => {
                let tag_end = found + xml[found..].find('>').unwrap();
                if xml.as_bytes()[tag_end - 1] != b'/' {
                    depth += 1;
                }
                at = tag_end + 1;
            }
            _ => {
                depth -= 1;
                at = next_close + close.len();
                if depth == 0 {
                    return at;
                }
            }
        }
    }
}

/// The elements named `name` among the elements at the start of `xml`, up
/// to the end tag of the element holding them.
fn children<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}");
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(offset) = xml[at..].find('<') {
        let start = at + offset;
        let rest = &xml[start..];
        if rest.starts_with("</") {
            break;
        }
        let tag_name_end = rest[1..].find(['>', ' ', '/']).unwrap() + 1;
        let tag = &rest[1..tag_name_end];
        let end = if rest[..rest.find('>').unwrap()].ends_with('/') {
            start + rest.find('>').unwrap() + 1
        } else {
            element_end(xml, start, tag)
        };
        if rest.starts_with(&open) && tag == name {
            out.push(&xml[start..end]);
        }
        at = end;
    }
    out
}

/// The content of each copy of the editable box (the outermost
/// `w:txbxContent`s), DrawingML first.
fn outer_copies(xml: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(offset) = xml[at..].find("<w:txbxContent>") {
        let start = at + offset;
        let end = element_end(xml, start, "w:txbxContent");
        out.push(&xml[start + "<w:txbxContent>".len()..end - "</w:txbxContent>".len()]);
        at = end;
    }
    out
}

/// The nested object's run in each copy of the editable box, as saved,
/// and the text of each of the box's paragraphs in each copy.
fn nested_objects(xml: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let mut objects = Vec::new();
    let mut texts = Vec::new();
    for copy in outer_copies(xml) {
        let mut copy_texts = Vec::new();
        for paragraph in children(copy, "w:p") {
            let inner = &paragraph[paragraph.find('>').unwrap() + 1..];
            let mut text = String::new();
            for run in children(inner, "w:r") {
                if run.contains("<w:drawing") || run.contains("<w:pict") {
                    objects.push(run.to_owned());
                    text.push('*');
                } else {
                    text.push_str(&paragraph_texts(&format!("<w:p>{run}")).concat());
                }
            }
            copy_texts.push(text);
        }
        texts.push(copy_texts);
    }
    (objects, texts)
}

/// #1146: Enter, Backspace, Delete and typing in the paragraph of an
/// editable box that holds a box, a group of boxes or a picture move that
/// object between paragraphs, in both copies of the editable box, without
/// writing it again: Word keeps its XML, both of its copies included.
#[test]
fn editing_around_an_object_in_a_box_keeps_its_xml() {
    for nested in NESTED {
        let mut document = reload(&nested_object_document(nested));
        let loaded = xml(&document);
        let (objects, texts) = nested_objects(&loaded);
        assert_eq!(objects.len(), 2, "{nested:?}: {loaded}");
        assert_eq!(
            texts,
            vec![vec!["Outer*Tail".to_owned(), "Second".to_owned()]; 2],
            "{nested:?}"
        );
        let txbx_count = loaded.matches("<w:txbxContent>").count();
        let mut executor = CommandExecutor::new();
        let outer = paragraph_with_text(&document, "Outer");
        // After "T", once "x" is typed, as rendered ("Outer" and "Tail"
        // around the object's placeholder).
        let after_t = document.rendered_paragraph_len(outer) - "ail".len() + "x".len();
        let mut steps = vec![loaded];
        let edits = [
            // Enter before the object, then Backspace joining back.
            (
                json!({ "type": "insert_paragraph_break", "paragraph": outer, "offset": 2 }),
                ["Ou", "ter*Tail", "Second"].as_slice(),
            ),
            (
                json!({ "type": "delete_text", "paragraph": outer + 1, "offset": 0,
                        "direction": "backward", "count": 1 }),
                ["Outer*Tail", "Second"].as_slice(),
            ),
            // Typing beside it.
            (
                json!({ "type": "insert_text", "paragraph": outer, "offset": 1, "text": "x" }),
                ["Oxuter*Tail", "Second"].as_slice(),
            ),
            // Enter after it, then Delete at the end of its paragraph.
            (
                json!({ "type": "insert_paragraph_break", "paragraph": outer, "offset": after_t }),
                ["Oxuter*T", "ail", "Second"].as_slice(),
            ),
            (
                json!({ "type": "delete_text", "paragraph": outer, "offset": after_t,
                        "direction": "forward", "count": 1 }),
                ["Oxuter*Tail", "Second"].as_slice(),
            ),
            // Backspace joining the next paragraph onto it.
            (
                json!({ "type": "delete_text", "paragraph": outer + 1, "offset": 0,
                        "direction": "backward", "count": 1 }),
                ["Oxuter*TailSecond"].as_slice(),
            ),
        ];
        for (command, expected) in &edits {
            let case = format!("{nested:?} {command}");
            apply(&mut document, &mut executor, json!([command]));
            let edited = xml(&document);
            for saved in [edited.clone(), xml(&reload(&document))] {
                let (after, texts) = nested_objects(&saved);
                assert_eq!(after, objects, "{case}: {saved}");
                assert_eq!(texts, vec![expected.to_vec(); 2], "{case}");
                assert_eq!(
                    saved.matches("<w:txbxContent>").count(),
                    txbx_count,
                    "{case}"
                );
            }
            steps.push(edited);
        }
        for step in (0..edits.len()).rev() {
            undo(&mut document, &mut executor);
            assert_eq!(xml(&document), steps[step], "{nested:?}: undo to {step}");
        }
        for (step, expected) in steps.iter().enumerate().skip(1) {
            redo(&mut document, &mut executor);
            assert_eq!(&xml(&document), expected, "{nested:?}: redo to {step}");
        }
    }
}

/// The rendered offset right after `prefix` of a paragraph, `*` standing
/// for an object.
fn rendered(prefix: &str) -> usize {
    prefix.replace('*', "\u{fffc}").len()
}

/// Deletes from `start` to `end` (paragraph, the text before), as rendered,
/// as Delete over a selection does.
fn delete_range(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    start: (usize, &str),
    end: (usize, &str),
) {
    use jade_docx_editor::commands::delete_text::{DeleteDirection, DeleteTextCommand};
    use jade_docx_layout::selection::{SelectionRange, TextPosition};
    let position =
        |(paragraph, prefix): (usize, &str)| TextPosition::new(paragraph, rendered(prefix));
    let range = SelectionRange {
        anchor: position(start),
        focus: position(end),
    };
    let mut selection = Some(range);
    let mut context = jade_docx_editor::commands::CommandContext::new(document, &mut selection);
    executor
        .execute(
            Box::new(DeleteTextCommand::new(range, DeleteDirection::Forward)),
            &mut context,
        )
        .unwrap();
}

/// Replaces from `start` to `end` (paragraph, the text before), as rendered, by
/// `typed`, as typing over a selection does.
fn replace_range(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    start: (usize, &str),
    end: (usize, &str),
    typed: &str,
) {
    apply(
        document,
        executor,
        json!([{ "type": "replace_range", "start_paragraph": start.0,
                 "start_offset": rendered(start.1), "end_paragraph": end.0,
                 "end_offset": rendered(end.1), "text": typed }]),
    );
}

/// Both copies of the editable box with their ids left out, after checking
/// that they hold the same XML.
fn same_outer_copies(xml: &str, case: &str) -> String {
    let copies = outer_copies(xml);
    assert_eq!(copies.len(), 2, "{case}: {xml}");
    assert_eq!(
        without_ids(copies[0]),
        without_ids(copies[1]),
        "{case}: {xml}"
    );
    without_ids(copies[0])
}

/// #1148: Delete or typing over a selection across two or three paragraphs
/// of an editable box, with a box, a group of boxes or a picture before the
/// selection or after it, joins the paragraphs in both copies of the box
/// and keeps the object's XML (both of a box's copies, and the changes
/// reviewed in them), with changes tracked or not.
#[test]
fn editing_a_range_across_paragraphs_around_an_object_in_a_box_keeps_its_xml() {
    // The paragraphs, then where the selection starts and ends.
    type Place = (usize, &'static str);
    let cases: [(&[&str], Place, Place); 4] = [
        (
            &["Outer*Tail", "Middle", "Second"],
            (0, "Outer*T"),
            (1, "Mi"),
        ),
        (
            &["Outer*Tail", "Middle", "Second"],
            (0, "Outer*T"),
            (2, "Se"),
        ),
        (&["First", "Middle", "Sec*ond"], (1, "Mi"), (2, "Se")),
        (&["First", "Middle", "Sec*ond"], (0, "Fi"), (2, "Se")),
    ];
    for nested in NESTED {
        for (paragraphs, start, end) in cases {
            for typed in ["", "xy"] {
                for tracked in [false, true] {
                    let case = format!(
                        "{nested:?} {paragraphs:?} {start:?}-{end:?} {typed:?} tracked {tracked}"
                    );
                    let mut document =
                        reload(&boxed_object_document(nested, paragraphs, paragraphs));
                    let mut executor = CommandExecutor::new();
                    if tracked {
                        start_tracking(&mut document, &mut executor, "A");
                    }
                    let loaded = xml(&document);
                    let (objects, _) = nested_objects(&loaded);
                    assert_eq!(objects.len(), 2, "{case}: {loaded}");
                    let txbx_count = loaded.matches("<w:txbxContent>").count();
                    let first = first_box_paragraph(&document);
                    let start = (first + start.0, start.1);
                    let end = (first + end.0, end.1);
                    if typed.is_empty() {
                        delete_range(&mut document, &mut executor, start, end);
                    } else {
                        replace_range(&mut document, &mut executor, start, end, typed);
                    }
                    let edited = xml(&document);
                    let mut expected: Vec<String> = paragraphs[..start.0 - first]
                        .iter()
                        .map(|text| text.to_string())
                        .collect();
                    expected.push(format!(
                        "{}{typed}{}",
                        start.1,
                        &paragraphs[end.0 - first][end.1.len()..]
                    ));
                    expected.extend(
                        paragraphs[end.0 - first + 1..]
                            .iter()
                            .map(|text| text.to_string()),
                    );
                    for saved in [edited.clone(), xml(&reload(&document))] {
                        let (after, texts) = nested_objects(&saved);
                        assert_eq!(after, objects, "{case}: {saved}");
                        assert_eq!(
                            saved.matches("<w:txbxContent>").count(),
                            txbx_count,
                            "{case}: {saved}"
                        );
                        same_outer_copies(&saved, &case);
                        if !tracked {
                            assert_eq!(texts, vec![expected.clone(); 2], "{case}: {saved}");
                        }
                    }
                    if tracked {
                        let accepted = decided(&document, "accept_revisions", json!({}));
                        let (_, texts) = nested_objects(&xml(&accepted));
                        assert_eq!(texts, vec![expected.clone(); 2], "{case}: accepted");
                    }
                    undo(&mut document, &mut executor);
                    assert_eq!(xml(&document), loaded, "{case}: undo");
                    redo(&mut document, &mut executor);
                    assert_eq!(xml(&document), edited, "{case}: redo");
                }
            }
        }
    }
}

/// #1148: joining paragraphs of an editable box whose VML fallback lacks
/// what its DrawingML copy has (a paragraph, or the object in one) does not
/// write the object into the fallback from the editor's model, which gave
/// it a box with no fallback of its own, nor pair the fallback's runs with
/// the wrong ones: it gets the joined text, without the object.
#[test]
fn a_fallback_without_a_paragraph_or_object_is_not_written_from_the_model() {
    // The DrawingML copy's paragraphs, the fallback's, the edit, and the
    // text of each copy after it.
    type Edit = fn(&mut WordDocument, &mut CommandExecutor, usize);
    let backspace: Edit = |document, executor, first| {
        apply(
            document,
            executor,
            json!([{ "type": "delete_text", "paragraph": first + 1, "offset": 0,
                     "direction": "backward", "count": 1 }]),
        );
    };
    let range: Edit = |document, executor, first| {
        delete_range(document, executor, (first, "Ou"), (first + 1, "Se"));
    };
    let replace: Edit = |document, executor, first| {
        replace_range(document, executor, (first, "Ou"), (first + 1, "Se"), "xy");
    };
    type Paragraphs = &'static [&'static str];
    let cases: [(Paragraphs, Paragraphs, &str, Edit, [Paragraphs; 2]); 6] = [
        (
            &["Outer", "Sec*ond"],
            &["Outer"],
            "backspace",
            backspace,
            [&["OuterSec*ond"], &["OuterSecond"]],
        ),
        (
            &["Outer", "Sec*ond"],
            &["Outer"],
            "range",
            range,
            [&["Ouc*ond"], &["Oucond"]],
        ),
        (
            &["Outer", "Sec*ond"],
            &["Outer"],
            "replace",
            replace,
            [&["Ouxyc*ond"], &["Ouxycond"]],
        ),
        (
            &["Outer", "Sec*ond"],
            &["Outer", "Second"],
            "backspace",
            backspace,
            [&["OuterSec*ond"], &["OuterSecond"]],
        ),
        (
            &["Outer", "Sec*ond"],
            &["Outer", "Second"],
            "range",
            range,
            [&["Ouc*ond"], &["Oucond"]],
        ),
        (
            &["Outer", "Sec*ond"],
            &["Outer", "Second"],
            "replace",
            replace,
            [&["Ouxyc*ond"], &["Ouxycond"]],
        ),
    ];
    for nested in NESTED {
        for (paragraphs, fallback, name, edit, expected) in cases {
            let case = format!("{nested:?} {paragraphs:?} {fallback:?} {name}");
            let mut document = reload(&boxed_object_document(nested, paragraphs, fallback));
            let mut executor = CommandExecutor::new();
            let loaded = xml(&document);
            let (objects, _) = nested_objects(&loaded);
            assert_eq!(objects.len(), 1, "{case}: {loaded}");
            let txbx_count = loaded.matches("<w:txbxContent>").count();
            let first = first_box_paragraph(&document);
            edit(&mut document, &mut executor, first);
            let edited = xml(&document);
            for saved in [edited.clone(), xml(&reload(&document))] {
                let (after, texts) = nested_objects(&saved);
                assert_eq!(after, objects, "{case}: {saved}");
                assert_eq!(
                    saved.matches("<w:txbxContent>").count(),
                    txbx_count,
                    "{case}: {saved}"
                );
                assert_eq!(texts, expected.map(|copy| copy.to_vec()), "{case}: {saved}");
            }
            undo(&mut document, &mut executor);
            assert_eq!(xml(&document), loaded, "{case}: undo");
            redo(&mut document, &mut executor);
            assert_eq!(xml(&document), edited, "{case}: redo");
        }
    }
}

/// The ids of the markers named `name` (`bookmarkStart`, `commentRangeEnd`
/// ...) in each paragraph of `paragraphs`.
fn marker_ids(paragraphs: &[&str], name: &str) -> Vec<Vec<String>> {
    let open = format!("<w:{name} ");
    paragraphs
        .iter()
        .map(|paragraph| {
            let mut ids = Vec::new();
            let mut rest = *paragraph;
            while let Some(at) = rest.find(&open) {
                rest = &rest[at + open.len()..];
                let tag = &rest[..rest.find('>').unwrap()];
                let id = &tag[tag.find(r#"w:id=""#).unwrap() + 6..];
                ids.push(id[..id.find('"').unwrap()].to_owned());
            }
            ids
        })
        .collect()
}

/// #1148: Enter before a text box or after the text that follows it puts
/// the bookmark end and the comment range after the box on the side of the
/// break their place in the text is: the box's own text does not count, as
/// it is not the paragraph's, and a marker after a box moving down moves
/// with it. In a body paragraph and in a box's paragraph.
#[test]
fn enter_after_a_box_puts_the_markers_after_it_on_their_side() {
    // "A", a bookmark start, "B", the box, the bookmark's end, a comment
    // range around "C", then "D".
    let markers = r#"<w:r><w:t>A</w:t></w:r><w:bookmarkStart w:id="1" w:name="mark"/><w:r><w:t>B</w:t></w:r>{box}<w:bookmarkEnd w:id="1"/><w:commentRangeStart w:id="2"/><w:r><w:t>C</w:t></w:r><w:commentRangeEnd w:id="2"/><w:r><w:t>D</w:t></w:r>"#;
    let inner = "<w:p><w:r><w:t>Inner box text</w:t></w:r></w:p>";
    let in_body = format!(
        "<w:p>{}</w:p><w:p><w:r><w:t>After</w:t></w:r></w:p>",
        markers.replace("{box}", &text_box_run(inner, Some(inner)))
    );
    let boxed = format!(
        "<w:p>{}</w:p>",
        markers.replace("{box}", &object_run(Nested::Box))
    );
    let in_box = format!(
        "<w:p><w:r><w:t>Host</w:t></w:r>{}</w:p><w:p><w:r><w:t>After</w:t></w:r></w:p>",
        text_box_run(&boxed, Some(&boxed))
    );
    // Where Enter goes, then the paragraph each marker ends up in:
    // bookmark start and end, comment range start and end.
    let cases: [(&str, [usize; 4]); 4] = [
        ("AB", [0, 1, 1, 1]),
        // #1150: right after the box, its bookmark end stays with it; the
        // comment range starting there goes with "C".
        ("AB*", [0, 0, 1, 1]),
        ("AB*C", [0, 0, 0, 0]),
        ("AB*CD", [0, 0, 0, 0]),
    ];
    for (container, body) in [("body", &in_body), ("box", &in_box)] {
        for (prefix, sides) in cases {
            let case = format!("{container} {prefix}");
            let mut document = reload(&common::load(&common::package(body, &[])));
            let mut executor = CommandExecutor::new();
            let paragraph = if container == "body" {
                0
            } else {
                paragraph_with_text(&document, "AB")
            };
            let loaded = xml(&document);
            apply(
                &mut document,
                &mut executor,
                json!([{ "type": "insert_paragraph_break", "paragraph": paragraph,
                         "offset": rendered(prefix) }]),
            );
            let edited = xml(&document);
            for saved in [edited.clone(), xml(&reload(&document))] {
                let scopes: Vec<&str> = if container == "body" {
                    vec![&saved[saved.find("<w:body>").unwrap()..]]
                } else {
                    outer_copies(&saved)
                };
                for scope in scopes {
                    let paragraphs = children(scope.trim_start_matches("<w:body>"), "w:p");
                    for (name, side, id) in [
                        ("bookmarkStart", sides[0], "1"),
                        ("bookmarkEnd", sides[1], "1"),
                        ("commentRangeStart", sides[2], "2"),
                        ("commentRangeEnd", sides[3], "2"),
                    ] {
                        let ids = marker_ids(&paragraphs, name);
                        let found: Vec<usize> = ids
                            .iter()
                            .enumerate()
                            .filter(|(_, ids)| ids.iter().any(|found| found == id))
                            .map(|(at, _)| at)
                            .collect();
                        assert_eq!(found, [side], "{case} {name}: {saved}");
                    }
                }
            }
            undo(&mut document, &mut executor);
            assert_eq!(xml(&document), loaded, "{case}: undo");
            redo(&mut document, &mut executor);
            assert_eq!(xml(&document), edited, "{case}: redo");
        }
    }
}

/// Where the paragraph an Enter test splits is.
#[derive(Clone, Copy, Debug)]
enum Story {
    Body,
    Cell,
    /// An editable text box's paragraph, in both of its copies.
    Box,
}

/// A document whose paragraph `text` (`*` standing for a `Nested`
/// object) is in `story`, with a body paragraph "After" after it.
fn story_document(story: Story, nested: Nested, text: &str) -> WordDocument {
    let paragraph = object_paragraph(nested, text);
    let story = match story {
        Story::Body => paragraph,
        Story::Cell => format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>{paragraph}</w:tc></w:tr></w:tbl>"#
        ),
        Story::Box => format!(
            "<w:p><w:r><w:t>Host</w:t></w:r>{}</w:p>",
            text_box_run(&paragraph, Some(&paragraph))
        ),
    };
    common::load(&common::package(
        &format!("{story}<w:p><w:r><w:t>After</w:t></w:r></w:p>"),
        &[("image1.png", common::png())],
    ))
}

/// The `w:p`s of `story` in `xml`, for each copy of it (a box has two).
fn story_paragraphs(story: Story, xml: &str) -> Vec<Vec<&str>> {
    match story {
        Story::Body => {
            let body = &xml[xml.find("<w:body>").unwrap() + "<w:body>".len()..];
            vec![children(body, "w:p")]
        }
        Story::Cell => {
            let cell = &xml[xml.find("<w:tc>").unwrap() + "<w:tc>".len()..];
            vec![children(cell, "w:p")]
        }
        Story::Box => outer_copies(xml)
            .into_iter()
            .map(|copy| children(copy, "w:p"))
            .collect(),
    }
}

/// Each paragraph of `paragraphs` as its text with `*` for each object,
/// and the objects' runs.
fn shapes(paragraphs: &[&str]) -> (Vec<String>, Vec<String>) {
    let mut objects = Vec::new();
    let texts = paragraphs
        .iter()
        .map(|paragraph| {
            let inner = &paragraph[paragraph.find('>').unwrap() + 1..];
            let mut text = String::new();
            for run in children(inner, "w:r") {
                if run.contains("<w:drawing") || run.contains("<w:pict") {
                    objects.push(run.to_owned());
                    text.push('*');
                } else {
                    text.push_str(&paragraph_texts(&format!("<w:p>{run}")).concat());
                }
            }
            text
        })
        .collect();
    (texts, objects)
}

/// The `w:pPr` of `paragraph` itself (empty without one).
fn own_mark(paragraph: &str) -> &str {
    let inner = &paragraph[paragraph.find('>').unwrap() + 1..];
    if inner.starts_with("<w:pPr>") || inner.starts_with("<w:pPr ") {
        &inner[..element_end(inner, 0, "w:pPr")]
    } else {
        ""
    }
}

/// #1150: Enter right after an inline object (a picture or a text box)
/// leaves it before the break, as Word does: "AB*|C" gives "AB*" and "C".
/// Enter before one still moves it after the break. The object's XML is
/// kept as it was, in a body paragraph, a table cell and both copies of a
/// text box; with and without tracking changes; and the caret goes to the
/// start of the new paragraph. Undo and redo give the markup back exactly.
#[test]
fn enter_right_after_an_object_keeps_it_before_the_break() {
    // The paragraph, where Enter goes, then the two paragraphs it leaves.
    let cases: [(&str, &str, [&str; 2]); 7] = [
        ("AB*C", "AB*", ["AB*", "C"]),
        ("AB*C", "AB", ["AB", "*C"]),
        ("AB**C", "AB*", ["AB*", "*C"]),
        ("AB**C", "AB**", ["AB**", "C"]),
        ("AB*", "AB*", ["AB*", ""]),
        ("*C", "*", ["*", "C"]),
        ("*C", "", ["", "*C"]),
    ];
    for story in [Story::Body, Story::Cell, Story::Box] {
        for nested in [Nested::Picture, Nested::Box] {
            for tracked in [false, true] {
                for (text, prefix, halves) in cases {
                    let case = format!("{story:?} {nested:?} tracked={tracked} {text} at {prefix}");
                    let mut session =
                        common::Session::new(reload(&story_document(story, nested, text)));
                    if tracked {
                        start_tracking(&mut session.document, &mut session.executor, "A");
                    }
                    let loaded = xml(&session.document);
                    let objects: Vec<Vec<String>> = story_paragraphs(story, &loaded)
                        .iter()
                        .map(|paragraphs| shapes(paragraphs).1)
                        .collect();
                    let paragraph = paragraph_with_text(&session.document, &text.replace('*', ""));
                    let at =
                        SelectionRange::collapsed(TextPosition::new(paragraph, rendered(prefix)));
                    session.selection = Some(at);
                    session.run(Box::new(InsertParagraphBreakCommand::new(at)));

                    let caret = session.selection.unwrap();
                    assert!(caret.is_collapsed(), "{case}");
                    assert_eq!(caret.focus.offset, 0, "{case}");
                    assert_eq!(
                        session
                            .document
                            .rendered_paragraph_text(caret.focus.paragraph)
                            .replace('\u{fffc}', "*"),
                        halves[1],
                        "{case}: the caret is in the new paragraph"
                    );
                    let edited = xml(&session.document);
                    for saved in [edited.clone(), xml(&reload(&session.document))] {
                        let copies = story_paragraphs(story, &saved);
                        assert_eq!(
                            copies.len(),
                            if matches!(story, Story::Box) { 2 } else { 1 },
                            "{case}"
                        );
                        for (paragraphs, objects) in copies.into_iter().zip(&objects) {
                            let split = paragraphs
                                .iter()
                                .position(|paragraph| shapes(&[paragraph]).0[0] == halves[0])
                                .unwrap_or_else(|| panic!("{case}: {saved}"));
                            let (texts, after) = shapes(&paragraphs[split..split + 2]);
                            assert_eq!(texts, halves, "{case}: {saved}");
                            assert_eq!(&after, objects, "{case}: the objects' XML is kept");
                            assert_eq!(
                                own_mark(paragraphs[split]).contains("<w:ins "),
                                tracked,
                                "{case}: the new mark is tracked: {saved}"
                            );
                        }
                    }
                    session.undo();
                    assert_eq!(xml(&session.document), loaded, "{case}: undo");
                    session.redo();
                    assert_eq!(xml(&session.document), edited, "{case}: redo");
                }
            }
        }
    }
}

/// #1150: Enter twice right after an object leaves it in the first
/// paragraph and an empty one between.
#[test]
fn enter_twice_right_after_an_object_keeps_it_in_the_first_paragraph() {
    for story in [Story::Body, Story::Box] {
        let case = format!("{story:?}");
        let mut document = reload(&story_document(story, Nested::Picture, "AB*C"));
        let mut executor = CommandExecutor::new();
        let loaded = xml(&document);
        let paragraph = paragraph_with_text(&document, "ABC");
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "insert_paragraph_break", "paragraph": paragraph,
                     "offset": rendered("AB*"), "count": 2 }]),
        );
        let edited = xml(&document);
        for saved in [edited.clone(), xml(&reload(&document))] {
            for paragraphs in story_paragraphs(story, &saved) {
                let split = paragraphs
                    .iter()
                    .position(|paragraph| shapes(&[paragraph]).0[0] == "AB*")
                    .unwrap_or_else(|| panic!("{case}: {saved}"));
                assert_eq!(
                    shapes(&paragraphs[split..split + 3]).0,
                    ["AB*", "", "C"],
                    "{case}: {saved}"
                );
            }
        }
        undo(&mut document, &mut executor);
        assert_eq!(xml(&document), loaded, "{case}: undo");
        redo(&mut document, &mut executor);
        assert_eq!(xml(&document), edited, "{case}: redo");
    }
}

/// #1151: Backspace (from the start of "three") and Delete (from the end of
/// "one") pressed again and again in a text box, changes tracked. Each press
/// steps over the marks and text already deleted and takes the next thing
/// still there, in both copies of the box, until the box's edge, where it
/// does nothing.
#[test]
fn repeated_tracked_backspace_and_delete_in_a_text_box() {
    for backward in [true, false] {
        let mut executor = CommandExecutor::new();
        let mut document = text_box_document(&WORDS, "");
        start_tracking(&mut document, &mut executor, "A");
        let first = first_box_paragraph(&document);
        let (at, carets, deleted, accepted): (_, &[(usize, usize)], _, _) = if backward {
            (
                (first + 2, 0),
                &[
                    (1, 3),
                    (1, 2),
                    (1, 1),
                    (1, 0),
                    (0, 3),
                    (0, 2),
                    (0, 1),
                    (0, 0),
                    (0, 0),
                ],
                "onetwo",
                "three",
            )
        } else {
            (
                (first, 3),
                // Each press leaves the caret past what it marks deleted.
                &[
                    (1, 0),
                    (1, 1),
                    (1, 2),
                    (1, 3),
                    (2, 0),
                    (2, 1),
                    (2, 2),
                    (2, 3),
                    (2, 4),
                    (2, 5),
                    (2, 5),
                ],
                "twothree",
                "one",
            )
        };
        for (press, &(paragraph, offset)) in carets.iter().enumerate() {
            let caret =
                common::delete_key(&mut document, &mut executor, at, backward, &text_box_xml);
            assert_eq!(caret, (first + paragraph, offset), "{backward}: {press}");
        }
        for document in [&document, &reload(&document)] {
            let xml = text_box_xml(document);
            assert_eq!(box_texts(document), WORDS, "{xml}");
            assert_eq!(tracked_marks(&xml), (2, 0), "{xml}");
            let struck: String = xml
                .split("<w:delText>")
                .skip(1)
                .map(|rest| &rest[..rest.find("</w:delText>").unwrap()])
                .collect();
            assert_eq!(struck, deleted, "{xml}");
            assert_revision_ids_distinct(document);
        }
        let accepted_box = decided(&document, "accept_revisions", json!({}));
        assert_eq!(box_texts(&accepted_box), [accepted]);
        assert!(!tracks_changes(&text_box_xml(&accepted_box)));
        let rejected = decided(&document, "reject_revisions", json!({}));
        assert_eq!(box_texts(&rejected), WORDS);
        assert!(!tracks_changes(&text_box_xml(&rejected)));
    }
}

/// #1155: B's Backspace at the start of a box paragraph A created, or
/// Delete at the end of the one before, stacks B's deletion on A's
/// insertion in both copies of the box. Accepting the deletion or
/// rejecting the insertion joins the paragraphs; rejecting the deletion
/// leaves A's inserted mark, accepting the insertion B's deletion.
#[test]
fn tracked_backspace_and_delete_stack_on_another_authors_inserted_box_mark() {
    let by_a = {
        let mut executor = CommandExecutor::new();
        let mut document = text_box_document(&WORDS[..2], "");
        start_tracking(&mut document, &mut executor, "A");
        let first = first_box_paragraph(&document);
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "insert_paragraph_break", "paragraph": first, "offset": 1 }]),
        );
        reload(&document)
    };
    let first = first_box_paragraph(&by_a);
    // The kind and author of each change on the box's paragraph marks.
    let changes = |xml: &str| -> Vec<(String, String)> {
        xml.split("<w:pPr>")
            .skip(1)
            .map(|rest| &rest[..rest.find("</w:pPr>").unwrap()])
            .flat_map(|p_pr| p_pr.split('<'))
            .filter(|tag| tag.starts_with("w:ins ") || tag.starts_with("w:del "))
            .map(|tag| {
                let author = &tag[tag.find(r#"w:author=""#).unwrap() + 10..];
                (
                    tag[2..5].to_owned(),
                    author[..author.find('"').unwrap()].to_owned(),
                )
            })
            .collect()
    };
    let id_of = |xml: &str, kind: &str| {
        let tag = &xml[xml.find(&format!("<w:{kind} ")).unwrap()..];
        let id = &tag[tag.find(r#"w:id=""#).unwrap() + 6..];
        id[..id.find('"').unwrap()].to_owned()
    };
    let stacked = vec![
        ("ins".to_owned(), "A".to_owned()),
        ("del".to_owned(), "B".to_owned()),
    ];
    for backward in [true, false] {
        let mut document = reload(&by_a);
        let mut executor = CommandExecutor::new();
        start_tracking(&mut document, &mut executor, "B");
        let before = text_box_xml(&document);
        let at = if backward { (first + 1, 0) } else { (first, 1) };
        let caret = common::delete_key(&mut document, &mut executor, at, backward, &xml);
        assert_eq!(caret, if backward { (first, 1) } else { (first + 1, 0) });
        for document in [&document, &reload(&document)] {
            let xml = text_box_xml(document);
            assert_eq!(box_texts(document), ["o", "ne", "two"], "{xml}");
            assert_eq!(changes(&xml), stacked, "{xml}");
            assert_revision_ids_distinct(document);
        }
        let marked = text_box_xml(&document);
        assert_ne!(marked, before);
        let (ins_id, del_id) = (id_of(&marked, "ins"), id_of(&marked, "del"));
        let target = |id: &str| {
            json!({ "revision_targets": [{ "paragraph": first, "start_offset": 1,
                                           "end_offset": 1, "paragraph_mark": true,
                                           "id": id }] })
        };
        for (decision, extra, left) in [
            ("accept_revisions", json!({}), None),
            ("reject_revisions", json!({}), None),
            ("accept_revisions", json!({ "revision_id": del_id }), None),
            ("reject_revisions", json!({ "revision_id": ins_id }), None),
            (
                "reject_revisions",
                json!({ "revision_id": del_id }),
                Some(("ins", "A")),
            ),
            (
                "accept_revisions",
                json!({ "revision_id": ins_id }),
                Some(("del", "B")),
            ),
            ("accept_revisions", target(&del_id), None),
            ("reject_revisions", target(&del_id), Some(("ins", "A"))),
            ("accept_revisions", json!({ "kind": "deleted" }), None),
            (
                "accept_revisions",
                json!({ "kind": "inserted" }),
                Some(("del", "B")),
            ),
            (
                "accept_revisions",
                json!({ "start_paragraph": first, "end_paragraph": first }),
                None,
            ),
        ] {
            let label = format!("{decision} {extra}");
            let mut decided_live = reload(&document);
            let mut live_executor = CommandExecutor::new();
            start_tracking(&mut decided_live, &mut live_executor, "B");
            let mut command = json!({ "type": decision });
            command
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            apply(&mut decided_live, &mut live_executor, json!([command]));
            for result in [decided(&document, decision, extra.clone()), decided_live] {
                for result in [&result, &reload(&result)] {
                    let xml = text_box_xml(result);
                    let expected_texts: &[&str] = if left.is_some() {
                        &["o", "ne", "two"]
                    } else {
                        &["one", "two"]
                    };
                    assert_eq!(box_texts(result), expected_texts, "{label}: {xml}");
                    let expected: Vec<_> = left
                        .iter()
                        .map(|(kind, author)| (kind.to_string(), author.to_string()))
                        .collect();
                    assert_eq!(changes(&xml), expected, "{label}: {xml}");
                }
            }
        }
    }
}
