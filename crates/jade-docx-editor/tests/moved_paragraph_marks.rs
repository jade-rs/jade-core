//! #1165: paragraphs moved with change tracking on carry the move on their
//! marks too (`w:pPr/w:rPr/w:moveFrom` at the source, `w:moveTo` at the
//! destination), between the move's range markers. Word decides those marks
//! as it decides the moved text: accepting a move takes its source out,
//! text and marks, joining as for a deletion, and keeps the destination as
//! plain text; rejecting does the opposite. The range markers go with the
//! half they bracket. A decision by an unscoped ID takes both halves of a
//! complete named move. Paragraph ranges and positional targets keep their
//! scope, and the kinds "inserted" and "deleted" leave moves alone.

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

fn text(document: &WordDocument, index: usize) -> String {
    document
        .paragraph(index)
        .unwrap()
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect()
}

/// "One" and "Two" moved from after "Keep" to after "Middle", as Word
/// saves a move of whole paragraphs: the text and the marks of both
/// carry the move, the source between `w:moveFromRangeStart`/`End` and
/// the destination between `w:moveToRangeStart`/`End`. The ids run from
/// `base`: the source range, its marks and text, then the destination's.
/// `inside` puts the range ends in the last moved paragraph; otherwise
/// they follow it, between the paragraphs.
fn moved_paragraphs(base: u32, inside: bool) -> String {
    let id = |offset: u32| base + offset;
    let plain = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let half = |change: &str, range: u32, marks: [u32; 2], texts: [u32; 2]| {
        let end = format!(r#"<w:{change}RangeEnd w:id="{range}"/>"#);
        let (end_inside, end_after) = if inside {
            (end.as_str(), "")
        } else {
            ("", end.as_str())
        };
        format!(
            r#"<w:p><w:pPr><w:rPr><w:{change} w:id="{}" {CHANGE}/></w:rPr></w:pPr><w:{change}RangeStart w:id="{range}" {CHANGE} w:name="move1"/><w:{change} w:id="{}" {CHANGE}><w:r><w:t>One</w:t></w:r></w:{change}></w:p><w:p><w:pPr><w:rPr><w:{change} w:id="{}" {CHANGE}/></w:rPr></w:pPr><w:{change} w:id="{}" {CHANGE}><w:r><w:t>Two</w:t></w:r></w:{change}>{end_inside}</w:p>{end_after}"#,
            marks[0], texts[0], marks[1], texts[1]
        )
    };
    [
        plain("Keep"),
        half("moveFrom", id(0), [id(1), id(3)], [id(2), id(4)]),
        plain("Middle"),
        half("moveTo", id(5), [id(6), id(8)], [id(7), id(9)]),
        plain("End"),
    ]
    .concat()
}

/// The ids of the source half's changes, and of the destination's.
fn halves(base: u32) -> ([String; 4], [String; 4]) {
    let ids = |offsets: [u32; 4]| offsets.map(|offset| (base + offset).to_string());
    (ids([1, 2, 3, 4]), ids([6, 7, 8, 9]))
}

const BASE: u32 = 10;
/// The ids of a text box's VML copy, apart from its DrawingML copy's.
const FALLBACK_BASE: u32 = 40;

#[derive(Clone, Copy, Debug)]
enum Story {
    Body,
    /// In the body, the range ends between the paragraphs.
    BodyRangeEndsBetween,
    Cell,
    TextBox,
}

impl Story {
    const ALL: [Story; 4] = [
        Story::Body,
        Story::BodyRangeEndsBetween,
        Story::Cell,
        Story::TextBox,
    ];

    fn document(self) -> WordDocument {
        let body = match self {
            Story::Body => moved_paragraphs(BASE, true),
            Story::BodyRangeEndsBetween => moved_paragraphs(BASE, false),
            Story::Cell => format!(
                r#"<w:p><w:r><w:t>Before</w:t></w:r></w:p><w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl><w:p><w:r><w:t>After</w:t></w:r></w:p>"#,
                moved_paragraphs(BASE, true)
            ),
            Story::TextBox => {
                let drawing = format!(
                    r#"<w:drawing><wp:inline><wp:extent cx="914400" cy="457200"/><wp:docPr id="1" name="Box 1"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing>"#,
                    moved_paragraphs(BASE, true)
                );
                format!(
                    r#"<w:p><w:r><w:t>Host</w:t></w:r><w:r><mc:AlternateContent><mc:Choice Requires="wps">{drawing}</mc:Choice><mc:Fallback><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape id="Box1" style="width:72pt;height:36pt"><v:textbox><w:txbxContent>{}</w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p><w:p><w:r><w:t>After</w:t></w:r></w:p>"#,
                    moved_paragraphs(FALLBACK_BASE, true)
                )
            }
        };
        common::load(&common::package(&body, &[]))
    }

    /// The paragraphs of the story the move is in.
    fn paragraphs(self, document: &WordDocument) -> Vec<usize> {
        let all = 0..document.paragraph_count();
        match self {
            Story::Body | Story::BodyRangeEndsBetween => all.collect(),
            Story::Cell => all
                .filter(|&index| !matches!(text(document, index).as_str(), "Before" | "After"))
                .collect(),
            Story::TextBox => all
                .filter(|&index| document.is_text_box_paragraph_surface(index))
                .collect(),
        }
    }

    fn texts(self, document: &WordDocument) -> Vec<String> {
        self.paragraphs(document)
            .into_iter()
            .map(|index| text(document, index))
            .collect()
    }

    /// The story's XML, each copy of it: a text box's two must agree but
    /// for their ids.
    fn xml(self, document: &WordDocument) -> Vec<String> {
        let xml = common::document_xml(document);
        match self {
            Story::TextBox => {
                let copies: Vec<String> = xml
                    .split("<w:txbxContent>")
                    .skip(1)
                    .map(|rest| rest[..rest.find("</w:txbxContent>").unwrap()].to_owned())
                    .collect();
                assert_eq!(copies.len(), 2, "{xml}");
                assert_eq!(without_ids(&copies[0]), without_ids(&copies[1]), "{xml}");
                copies
            }
            _ => vec![xml],
        }
    }
}

/// `xml` without its `w:id` attributes.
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

/// Every tracked change saved has an id of its own (a move range's start
/// and end share theirs).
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

/// What is left of the move after a decision.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Left {
    Nothing,
    Source,
    Destination,
}

/// How many of the source's changes (marks and text, both 2) and range
/// markers (2) `xml` holds, and the same for the destination.
fn move_markup(xml: &str) -> (usize, usize) {
    let count = |change: &str| {
        xml.matches(&format!("<w:{change} ")).count()
            + xml.matches(&format!("<w:{change}RangeStart ")).count()
            + xml.matches(&format!("<w:{change}RangeEnd ")).count()
    };
    (count("moveFrom"), count("moveTo"))
}

fn assert_left(story: Story, document: &WordDocument, left: Left, label: &str) {
    for xml in story.xml(document) {
        let expected = match left {
            Left::Nothing => (0, 0),
            Left::Source => (6, 0),
            Left::Destination => (0, 6),
        };
        assert_eq!(move_markup(&xml), expected, "{label}: {xml}");
        assert_revision_ids_distinct(&xml);
    }
}

const MOVED: [&str; 5] = ["Keep", "Middle", "One", "Two", "End"];
const UNMOVED: [&str; 5] = ["Keep", "One", "Two", "Middle", "End"];
const BOTH: [&str; 7] = ["Keep", "One", "Two", "Middle", "One", "Two", "End"];

/// Takes `command` on `story`'s move, live and in a fresh session on the
/// saved file, and checks the paragraphs and the move markup left, live
/// and reloaded, and that undo and redo give the XML back byte for byte.
fn decide(story: Story, command: Value, expected: &[&str], left: Left) {
    let label = format!("{story:?} {command}");
    let original = story.document();
    assert_eq!(story.texts(&original), BOTH, "{label}");
    for fresh in [false, true] {
        let mut document = if fresh {
            reload(&original)
        } else {
            story.document()
        };
        let mut executor = CommandExecutor::new();
        let before = common::document_xml(&document);
        try_apply(&mut document, &mut executor, json!([command.clone()]))
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        let after = common::document_xml(&document);
        for document in [&document, &reload(&document)] {
            assert_eq!(story.texts(document), expected, "{label}: {after}");
            assert_left(story, document, left, &label);
        }
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        assert!(executor.undo(&mut ctx).unwrap(), "{label}");
        assert_eq!(
            common::document_xml(ctx.document),
            before,
            "undo of {label}"
        );
        assert_eq!(story.texts(ctx.document), BOTH, "undo of {label}");
        assert!(executor.redo(&mut ctx).unwrap(), "{label}");
        assert_eq!(common::document_xml(ctx.document), after, "redo of {label}");
    }
}

#[test]
fn accepting_every_change_takes_a_moved_paragraphs_source_out() {
    for story in Story::ALL {
        decide(
            story,
            json!({ "type": "accept_revisions" }),
            &MOVED,
            Left::Nothing,
        );
    }
}

#[test]
fn rejecting_every_change_takes_a_moved_paragraphs_destination_out() {
    for story in Story::ALL {
        decide(
            story,
            json!({ "type": "reject_revisions" }),
            &UNMOVED,
            Left::Nothing,
        );
    }
}

#[test]
fn a_decision_by_the_ids_of_one_half_decides_the_complete_move() {
    let (source, destination) = halves(BASE);
    for story in Story::ALL {
        for (decision, expected) in [
            ("accept_revisions", &MOVED[..]),
            ("reject_revisions", &UNMOVED[..]),
        ] {
            for ids in [&source, &destination] {
                decide(
                    story,
                    json!({ "type": decision, "revision_ids": ids }),
                    expected,
                    Left::Nothing,
                );
                decide(
                    story,
                    json!({ "type": decision, "revision_id": ids[0] }),
                    expected,
                    Left::Nothing,
                );
            }
        }
    }
}

/// Both moves share text, reviewer and date. Each spans adjacent runs
/// and each source is linked to its destination by range name.
fn adjacent_moves(beta_name: &str, beta_id: u32) -> String {
    let start = |kind: &str, range: u32, name: &str| {
        format!(r#"<w:{kind}RangeStart w:id="{range}" {CHANGE} w:name="{name}"/>"#)
    };
    let end = |kind: &str, range: u32| format!(r#"<w:{kind}RangeEnd w:id="{range}"/>"#);
    let run = |kind: &str, id: u32| {
        let text = if kind == "moveFrom" { "delText" } else { "t" };
        format!(r#"<w:{kind} w:id="{id}" {CHANGE}><w:r><w:{text}>A</w:{text}></w:r></w:{kind}>"#)
    };
    let from = "moveFrom";
    let to = "moveTo";
    [
        // Adjacent moves in one paragraph, with alpha split across runs.
        "<w:p>".to_string(),
        start(from, 90, "alpha"),
        run(from, 91),
        run(from, 92),
        end(from, 90),
        start(from, 100, beta_name),
        run(from, beta_id),
        end(from, 100),
        "</w:p><w:p>".to_string(),
        start(to, 93, "alpha"),
        run(to, 94),
        run(to, 95),
        end(to, 93),
        start(to, 102, beta_name),
        run(to, 103),
        end(to, 102),
        "</w:p>".to_string(),
    ]
    .concat()
}

#[test]
fn deciding_one_named_move_keeps_an_adjacent_identical_move() {
    for (decision, id, paragraphs) in [
        ("accept_revisions", "91", ["A", "AAA"]),
        ("accept_revisions", "95", ["A", "AAA"]),
        ("reject_revisions", "92", ["AAA", "A"]),
        ("reject_revisions", "94", ["AAA", "A"]),
    ] {
        let original = common::load(&common::package(&adjacent_moves("beta", 101), &[]));
        for mut document in [original.clone(), reload(&original)] {
            let mut executor = CommandExecutor::new();
            let before = common::document_xml(&document);
            try_apply(
                &mut document,
                &mut executor,
                json!([{ "type": decision, "revision_id": id }]),
            )
            .unwrap();
            let after = common::document_xml(&document);
            for document in [&document, &reload(&document)] {
                assert_eq!(
                    [text(document, 0), text(document, 1)],
                    paragraphs,
                    "{decision} {id}"
                );
                let xml = common::document_xml(document);
                assert_eq!(move_markup(&xml), (3, 3), "{xml}");
                assert!(!xml.contains(r#"w:name="alpha""#), "{xml}");
                assert_eq!(xml.matches(r#"w:name="beta""#).count(), 2, "{xml}");
            }
            let mut selection = None;
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            assert!(executor.undo(&mut ctx).unwrap());
            assert_eq!(common::document_xml(ctx.document), before);
            assert!(executor.redo(&mut ctx).unwrap());
            assert_eq!(common::document_xml(ctx.document), after);
        }
    }
}

#[test]
fn ambiguous_move_links_do_not_expand_a_decision() {
    // A reused name and a reused ID each prevent grouping the two halves.
    for (name, id) in [("alpha", 101), ("beta", 91)] {
        let mut document = common::load(&common::package(&adjacent_moves(name, id), &[]));
        try_apply(
            &mut document,
            &mut CommandExecutor::new(),
            json!([{ "type": "accept_revisions", "revision_id": "92" }]),
        )
        .unwrap();
        assert_eq!([text(&document, 0), text(&document, 1)], ["AA", "AAA"]);
        let xml = common::document_xml(&document);
        assert_eq!(move_markup(&xml), (6, 7), "{xml}");
    }
}

/// One moved mark, by its id: rejecting the destination's first mark
/// joins its paragraph with the next, as rejecting an inserted mark does,
/// and leaves the rest of the move.
#[test]
fn a_decision_by_one_moved_marks_id_in_one_paragraph_decides_that_mark() {
    let (source, destination) = halves(BASE);
    for story in [Story::Body, Story::Cell, Story::TextBox] {
        for (decision, id, expected) in [
            (
                "reject_revisions",
                &destination[0],
                ["Keep", "One", "Two", "Middle", "OneTwo", "End"],
            ),
            (
                "accept_revisions",
                &source[2],
                ["Keep", "One", "TwoMiddle", "One", "Two", "End"],
            ),
        ] {
            let label = format!("{story:?} {decision} {id}");
            for fresh in [false, true] {
                let mut document = story.document();
                if fresh {
                    document = reload(&document);
                }
                let mut executor = CommandExecutor::new();
                let before = common::document_xml(&document);
                let paragraph =
                    story.paragraphs(&document)[if id == &destination[0] { 4 } else { 2 }];
                try_apply(
                    &mut document,
                    &mut executor,
                    json!([{
                        "type": decision, "revision_id": id,
                        "start_paragraph": paragraph, "end_paragraph": paragraph,
                    }]),
                )
                .unwrap_or_else(|error| panic!("{label}: {error}"));
                let after = common::document_xml(&document);
                for document in [&document, &reload(&document)] {
                    assert_eq!(story.texts(document), expected, "{label}: {after}");
                    for xml in story.xml(document) {
                        assert!(!xml.contains(&format!(r#"w:id="{id}""#)), "{label}: {xml}");
                        assert_revision_ids_distinct(&xml);
                    }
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

/// A paragraph range over one half decides that half.
#[test]
fn a_decision_over_the_paragraphs_of_one_half_decides_that_half() {
    for story in Story::ALL {
        let paragraphs = story.paragraphs(&story.document());
        let (source, destination) = (
            (paragraphs[1], paragraphs[2]),
            (paragraphs[4], paragraphs[5]),
        );
        for (accept, (start, end), expected, left) in [
            (true, source, &MOVED[..], Left::Destination),
            (false, source, &BOTH[..], Left::Destination),
            (true, destination, &BOTH[..], Left::Source),
            (false, destination, &UNMOVED[..], Left::Source),
        ] {
            let decision = if accept {
                "accept_revisions"
            } else {
                "reject_revisions"
            };
            decide(
                story,
                json!({ "type": decision, "start_paragraph": start, "end_paragraph": end }),
                expected,
                left,
            );
        }
    }
}

/// Targets naming one half's text and marks, as a selection over it
/// gives them, decide that half.
#[test]
fn a_decision_by_targets_over_one_half_decides_that_half() {
    let (source, destination) = halves(BASE);
    for story in [Story::Body, Story::Cell] {
        let paragraphs = story.paragraphs(&story.document());
        let targets = |first: usize, ids: &[String; 4]| {
            json!([
                { "paragraph": paragraphs[first], "start_offset": 0, "end_offset": 3, "id": ids[1] },
                { "paragraph": paragraphs[first], "start_offset": 3, "end_offset": 3,
                  "paragraph_mark": true, "id": ids[0] },
                { "paragraph": paragraphs[first + 1], "start_offset": 0, "end_offset": 3, "id": ids[3] },
                { "paragraph": paragraphs[first + 1], "start_offset": 3, "end_offset": 3,
                  "paragraph_mark": true, "id": ids[2] },
            ])
        };
        for (accept, first, ids, expected, left) in [
            (true, 1, &source, &MOVED[..], Left::Destination),
            (false, 4, &destination, &UNMOVED[..], Left::Source),
        ] {
            let decision = if accept {
                "accept_revisions"
            } else {
                "reject_revisions"
            };
            decide(
                story,
                json!({ "type": decision, "revision_targets": targets(first, ids) }),
                expected,
                left,
            );
        }
    }
}

/// A move is neither an insertion nor a deletion: a decision by either
/// kind leaves its marks as it leaves its text.
#[test]
fn a_decision_by_kind_leaves_a_move_alone() {
    for story in Story::ALL {
        for decision in ["accept_revisions", "reject_revisions"] {
            for kind in ["inserted", "deleted"] {
                let label = format!("{story:?} {decision} {kind}");
                let mut document = story.document();
                let before = common::document_xml(&document);
                try_apply(
                    &mut document,
                    &mut CommandExecutor::new(),
                    json!([{ "type": decision, "kind": kind }]),
                )
                .unwrap_or_else(|error| panic!("{label}: {error}"));
                assert_eq!(common::document_xml(&document), before, "{label}");
                assert_eq!(story.texts(&document), BOTH, "{label}");
            }
        }
    }
}

/// A move of text within paragraphs, as Word saves it (review-kinds.docx):
/// a decision takes its range markers with it, which it left behind.
#[test]
fn deciding_a_moved_texts_takes_its_range_markers() {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/fixtures/review-kinds.docx"),
    )
    .unwrap();
    let original = common::load(&bytes);
    let original_xml = common::document_xml(&original);
    assert_eq!(move_markup(&original_xml), (3, 3), "{original_xml}");
    for (command, left) in [
        (json!({ "type": "accept_revisions" }), (0, 0)),
        (json!({ "type": "reject_revisions" }), (0, 0)),
        (
            json!({ "type": "accept_revisions", "revision_id": "3" }),
            (0, 0),
        ),
        (
            json!({ "type": "reject_revisions", "revision_id": "4" }),
            (0, 0),
        ),
    ] {
        for fresh in [false, true] {
            let mut document = common::load(&bytes);
            if fresh {
                document = reload(&document);
            }
            let mut executor = CommandExecutor::new();
            let before = common::document_xml(&document);
            try_apply(&mut document, &mut executor, json!([command.clone()]))
                .unwrap_or_else(|error| panic!("{command}: {error}"));
            let after = common::document_xml(&document);
            assert_eq!(move_markup(&after), left, "{command}: {after}");
            assert_eq!(
                move_markup(&common::document_xml(&reload(&document))),
                left,
                "{command}"
            );
            let mut selection = None;
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            assert!(executor.undo(&mut ctx).unwrap(), "{command}");
            assert_eq!(
                common::document_xml(ctx.document),
                before,
                "undo of {command}"
            );
            assert!(executor.redo(&mut ctx).unwrap(), "{command}");
            assert_eq!(
                common::document_xml(ctx.document),
                after,
                "redo of {command}"
            );
        }
    }
}

#[test]
fn revision_decisions_preserve_ranges_already_empty_in_the_input() {
    let orphan_source = format!(
        r#"<w:moveFromRangeStart w:id="70" w:name="orphan" {CHANGE}/><w:r><w:t>Source</w:t></w:r><w:moveFromRangeEnd w:id="70"/>"#,
    );
    let orphan_destination = format!(
        r#"<w:moveToRangeStart w:id="71" w:name="orphan" {CHANGE}/><w:r><w:t>Destination</w:t></w:r><w:moveToRangeEnd w:id="71"/>"#,
    );
    let body = format!(
        r#"{}<w:p>{orphan_source}{orphan_destination}<w:ins w:id="72" {CHANGE}><w:r><w:t>Inserted</w:t></w:r></w:ins></w:p>"#,
        moved_paragraphs(BASE, false),
    );
    let mut document = common::load(&common::package(&body, &[]));
    let before = common::document_xml(&document);
    let mut executor = CommandExecutor::new();
    for command in [
        json!({ "type": "accept_revisions", "revision_id": "72" }),
        json!({ "type": "accept_revisions" }),
    ] {
        try_apply(&mut document, &mut executor, json!([command])).unwrap();
        for xml in [
            common::document_xml(&document),
            common::document_xml(&reload(&document)),
        ] {
            assert!(xml.contains(&orphan_source), "{xml}");
            assert!(xml.contains(&orphan_destination), "{xml}");
        }
    }
    let after = common::document_xml(&document);
    assert_eq!(move_markup(&after), (2, 2));
    let mut selection = None;
    let mut context = CommandContext::new(&mut document, &mut selection);
    assert!(executor.undo(&mut context).unwrap());
    assert!(executor.undo(&mut context).unwrap());
    assert_eq!(common::document_xml(context.document), before);
    assert!(executor.redo(&mut context).unwrap());
    assert!(executor.redo(&mut context).unwrap());
    assert_eq!(common::document_xml(context.document), after);
}

/// Fable's review of #1171: a decided mark with no paragraph after it to
/// join (one above a table, the last of a cell or of the body) only loses
/// its change, as in Word, a move's as an insertion's or a deletion's.
/// Accept All and Reject All failed whole on one.
mod marks_with_nothing_to_join {
    use super::*;

    fn plain(text: &str) -> String {
        format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    /// "Src" moved, its mark and text carrying `change` ("moveFrom" or
    /// "moveTo") with ids from `base`, between its range markers.
    fn moved(change: &str, base: u32) -> String {
        format!(
            r#"<w:p><w:pPr><w:rPr><w:{change} w:id="{}" {CHANGE}/></w:rPr></w:pPr><w:{change}RangeStart w:id="{base}" {CHANGE} w:name="move1"/><w:{change} w:id="{}" {CHANGE}><w:r><w:t>Src</w:t></w:r></w:{change}><w:{change}RangeEnd w:id="{base}"/></w:p>"#,
            base + 1,
            base + 2
        )
    }

    /// A paragraph whose mark carries `change` ("ins" or "del").
    fn marked(change: &str, text: &str) -> String {
        format!(
            r#"<w:p><w:pPr><w:rPr><w:{change} w:id="90" {CHANGE}/></w:rPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    }

    fn table(cell: &str) -> String {
        format!(
            r#"<w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc>{cell}</w:tc></w:tr></w:tbl>"#
        )
    }

    fn texts(document: &WordDocument) -> Vec<String> {
        (0..document.paragraph_count())
            .map(|index| text(document, index))
            .collect()
    }

    fn tracks_changes(xml: &str) -> bool {
        ["<w:ins ", "<w:del ", "<w:delText", "moveFrom", "moveTo"]
            .iter()
            .any(|tag| xml.contains(tag))
    }

    /// Accept All (`accept`) or Reject All on `body`, live and in a fresh
    /// session on the saved file: it leaves `expected` and no change, and
    /// undo and redo give the XML back byte for byte.
    fn decide_all(name: &str, body: &str, accept: bool, expected: &[&str]) {
        let decision = if accept {
            "accept_revisions"
        } else {
            "reject_revisions"
        };
        let label = format!("{name} {decision}");
        let original = common::load(&common::package(body, &[]));
        for fresh in [false, true] {
            let mut document = if fresh {
                reload(&original)
            } else {
                common::load(&common::package(body, &[]))
            };
            let mut executor = CommandExecutor::new();
            let before = common::document_xml(&document);
            try_apply(&mut document, &mut executor, json!([{ "type": decision }]))
                .unwrap_or_else(|error| panic!("{label}: {error}"));
            let after = common::document_xml(&document);
            for document in [&document, &reload(&document)] {
                let xml = common::document_xml(document);
                assert_eq!(texts(document), expected, "{label}: {xml}");
                assert!(!tracks_changes(&xml), "{label}: {xml}");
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

    #[test]
    fn a_paragraph_moved_away_from_above_a_table() {
        let body = [
            plain("Keep"),
            moved("moveFrom", 10),
            table(&plain("Cell")),
            plain("Middle"),
            moved("moveTo", 20),
            plain("End"),
        ]
        .concat();
        let name = "moved from above a table";
        decide_all(name, &body, true, &["Keep", "Cell", "Middle", "Src", "End"]);
        decide_all(
            name,
            &body,
            false,
            &["Keep", "Src", "Cell", "Middle", "End"],
        );
    }

    #[test]
    fn a_paragraph_moved_to_above_a_table() {
        let body = [
            plain("Keep"),
            moved("moveFrom", 10),
            plain("Middle"),
            moved("moveTo", 20),
            table(&plain("Cell")),
            plain("End"),
        ]
        .concat();
        let name = "moved to above a table";
        decide_all(name, &body, true, &["Keep", "Middle", "Src", "Cell", "End"]);
        decide_all(
            name,
            &body,
            false,
            &["Keep", "Src", "Middle", "Cell", "End"],
        );
    }

    #[test]
    fn a_paragraph_moved_away_from_the_end_of_a_cell() {
        let body = [
            table(&[plain("A"), moved("moveFrom", 10)].concat()),
            plain("Middle"),
            moved("moveTo", 20),
            plain("End"),
        ]
        .concat();
        let name = "moved from a cell's end";
        decide_all(name, &body, true, &["A", "", "Middle", "Src", "End"]);
        decide_all(name, &body, false, &["A", "Src", "Middle", "End"]);
    }

    #[test]
    fn a_paragraph_moved_to_the_end_of_the_body() {
        let body = [
            plain("Keep"),
            moved("moveFrom", 10),
            plain("Middle"),
            moved("moveTo", 20),
        ]
        .concat();
        let name = "moved to the body's end";
        decide_all(name, &body, true, &["Keep", "Middle", "Src"]);
        decide_all(name, &body, false, &["Keep", "Src", "Middle", ""]);
    }

    #[test]
    fn an_inserted_or_deleted_mark_above_a_table() {
        for change in ["ins", "del"] {
            let body = [marked(change, "Aaa"), table(&plain("Cell")), plain("End")].concat();
            let name = format!("{change} above a table");
            for accept in [true, false] {
                decide_all(&name, &body, accept, &["Aaa", "Cell", "End"]);
            }
        }
    }

    #[test]
    fn an_inserted_or_deleted_mark_at_the_end_of_a_cell() {
        for change in ["ins", "del"] {
            let body = [
                table(&[plain("A"), marked(change, "B")].concat()),
                plain("After"),
            ]
            .concat();
            let name = format!("{change} at a cell's end");
            for accept in [true, false] {
                decide_all(&name, &body, accept, &["A", "B", "After"]);
            }
        }
    }
}

#[test]
fn selective_named_moves_match_fresh_word_captures() {
    const INPUT: &[u8] = include_bytes!("fixtures/word-named-moves/input.docx");
    for (decision, id, capture) in [
        (
            "accept_revisions",
            "11",
            include_str!("fixtures/word-named-moves/accept-from.xml"),
        ),
        (
            "accept_revisions",
            "21",
            include_str!("fixtures/word-named-moves/accept-to.xml"),
        ),
        (
            "reject_revisions",
            "11",
            include_str!("fixtures/word-named-moves/reject-from.xml"),
        ),
        (
            "reject_revisions",
            "21",
            include_str!("fixtures/word-named-moves/reject-to.xml"),
        ),
    ] {
        let expected_body = capture
            .split_once("<w:body>")
            .unwrap()
            .1
            .split_once("<w:sectPr")
            .unwrap()
            .0;
        let expected = common::load(&common::package(expected_body, &[]));
        let mut document = common::load(INPUT);
        let mut executor = CommandExecutor::new();
        try_apply(
            &mut document,
            &mut executor,
            json!([{ "type": decision, "revision_id": id }]),
        )
        .unwrap();
        for actual in [&document, &reload(&document)] {
            assert_eq!(
                [text(actual, 0), text(actual, 1)],
                [text(&expected, 0), text(&expected, 1)],
                "{decision} {id}"
            );
            let xml = common::document_xml(actual);
            assert_eq!(move_markup(&xml), move_markup(capture), "{decision} {id}");
            assert!(!xml.contains(r#"w:name="alpha""#));
            assert_eq!(xml.matches(r#"w:name="beta""#).count(), 2);
        }
    }
}

/// Review of #1318: what a decision on a move must leave alone.
mod linked_moves_left_alone {
    use super::*;

    /// `command` on `body`, live and in a fresh session on the saved
    /// file: `check` holds on the XML saved, live and reloaded, and undo
    /// and redo give the XML back byte for byte.
    fn decide_body(body: &str, command: Value, check: impl Fn(&WordDocument, &str)) {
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
                check(document, &xml);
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

    fn texts(document: &WordDocument) -> Vec<String> {
        (0..document.paragraph_count())
            .map(|index| text(document, index))
            .collect()
    }

    fn decision(accept: bool) -> &'static str {
        if accept {
            "accept_revisions"
        } else {
            "reject_revisions"
        }
    }

    fn plain(text: &str) -> String {
        format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    fn has_id(xml: &str, id: &str) -> bool {
        xml.contains(&format!(r#"w:id="{id}""#))
    }

    /// A tracked deletion inside a move's destination is a change of its
    /// own: accepting it by its id takes the deleted text and leaves the
    /// move pending, as accepting every deletion does.
    #[test]
    fn accepting_a_deletion_inside_a_moves_destination_leaves_the_move() {
        let body = format!(
            r#"<w:p><w:r><w:t>Keep</w:t></w:r><w:moveFromRangeStart w:id="10" {CHANGE} w:name="move1"/><w:moveFrom w:id="11" {CHANGE}><w:r><w:t>AaBb</w:t></w:r></w:moveFrom><w:moveFromRangeEnd w:id="10"/></w:p><w:p><w:r><w:t>Middle</w:t></w:r><w:moveToRangeStart w:id="30" {CHANGE} w:name="move1"/><w:moveTo w:id="31" {CHANGE}><w:r><w:t>Aa</w:t></w:r></w:moveTo><w:moveTo w:id="32" {CHANGE}><w:del w:id="50" {CHANGE}><w:r><w:delText>Bb</w:delText></w:r></w:del></w:moveTo><w:moveToRangeEnd w:id="30"/></w:p>"#
        );
        for command in [
            json!({ "type": "accept_revisions", "revision_id": "50" }),
            json!({ "type": "accept_revisions", "kind": "deleted" }),
        ] {
            decide_body(&body, command, |document, xml| {
                assert_eq!(texts(document), ["KeepAaBb", "MiddleAa"], "{xml}");
                assert!(!has_id(xml, "50"), "{xml}");
                assert!(!has_id(xml, "32"), "{xml}");
                for id in ["10", "11", "30", "31"] {
                    assert!(has_id(xml, id), "{id}: {xml}");
                }
            });
        }
    }

    /// Two moves of whole paragraphs one after the other, as Word saves
    /// them: the first's range ends at the start of the second's first
    /// paragraph, whose mark belongs to the second move only.
    #[test]
    fn deciding_a_move_leaves_the_mark_of_the_move_after_it() {
        let source = format!(
            r#"<w:p><w:pPr><w:rPr><w:moveFrom w:id="11" {CHANGE}/></w:rPr></w:pPr><w:moveFromRangeStart w:id="10" {CHANGE} w:name="move1"/><w:moveFrom w:id="12" {CHANGE}><w:r><w:t>One</w:t></w:r></w:moveFrom></w:p><w:p><w:pPr><w:rPr><w:moveFrom w:id="21" {CHANGE}/></w:rPr></w:pPr><w:moveFromRangeEnd w:id="10"/><w:moveFromRangeStart w:id="20" {CHANGE} w:name="move2"/><w:moveFrom w:id="22" {CHANGE}><w:r><w:t>Two</w:t></w:r></w:moveFrom></w:p><w:p><w:moveFromRangeEnd w:id="20"/><w:r><w:t>Middle</w:t></w:r></w:p>"#
        );
        let first = format!(
            r#"<w:p><w:pPr><w:rPr><w:moveTo w:id="31" {CHANGE}/></w:rPr></w:pPr><w:moveToRangeStart w:id="30" {CHANGE} w:name="move1"/><w:moveTo w:id="32" {CHANGE}><w:r><w:t>One</w:t></w:r></w:moveTo></w:p><w:p><w:moveToRangeEnd w:id="30"/><w:r><w:t>Gap</w:t></w:r></w:p>"#
        );
        let second = format!(
            r#"<w:p><w:pPr><w:rPr><w:moveTo w:id="41" {CHANGE}/></w:rPr></w:pPr><w:moveToRangeStart w:id="40" {CHANGE} w:name="move2"/><w:moveTo w:id="42" {CHANGE}><w:r><w:t>Two</w:t></w:r></w:moveTo></w:p><w:p><w:moveToRangeEnd w:id="40"/><w:r><w:t>End</w:t></w:r></w:p>"#
        );
        let body = [plain("Keep"), source, first, second].concat();
        let [move1, move2] = [
            ["10", "11", "12", "30", "31", "32"],
            ["20", "21", "22", "40", "41", "42"],
        ];
        for (accept, expected) in [
            (true, ["Keep", "Two", "Middle", "One", "Gap", "Two", "End"]),
            (false, ["Keep", "One", "Two", "Middle", "Gap", "Two", "End"]),
        ] {
            for id in ["12", "32"] {
                decide_body(
                    &body,
                    json!({ "type": decision(accept), "revision_id": id }),
                    |document, xml| {
                        assert_eq!(texts(document), expected, "{xml}");
                        for id in move1 {
                            assert!(!has_id(xml, id), "{id}: {xml}");
                        }
                        for id in move2 {
                            assert!(has_id(xml, id), "{id}: {xml}");
                        }
                        assert!(
                            xml.contains(&format!(
                                r#"<w:rPr><w:moveFrom w:id="21" {CHANGE}/></w:rPr>"#
                            )),
                            "{xml}"
                        );
                    },
                );
            }
        }
    }

    /// A change of another kind that a file gave the id of a move's other
    /// half: the id names two changes, so it cannot link the halves. The
    /// decision takes the half it names and leaves the other change, and
    /// the other half, as they were.
    #[test]
    fn a_change_sharing_an_id_with_a_moves_other_half_stays() {
        let body = format!(
            r#"<w:p><w:r><w:t>Keep</w:t></w:r><w:moveFromRangeStart w:id="10" {CHANGE} w:name="move1"/><w:moveFrom w:id="11" {CHANGE}><w:r><w:t>Aa</w:t></w:r></w:moveFrom><w:moveFromRangeEnd w:id="10"/></w:p><w:p><w:r><w:t>Middle</w:t></w:r><w:moveToRangeStart w:id="30" {CHANGE} w:name="move1"/><w:moveTo w:id="31" {CHANGE}><w:r><w:t>Aa</w:t></w:r></w:moveTo><w:moveToRangeEnd w:id="30"/></w:p><w:p><w:r><w:t>Other</w:t></w:r><w:ins w:id="31" {CHANGE}><w:r><w:t>Inserted</w:t></w:r></w:ins></w:p>"#
        );
        for command in [
            json!({ "type": "reject_revisions", "revision_id": "11" }),
            json!({ "type": "reject_revisions", "start_paragraph": 0, "end_paragraph": 0 }),
            json!({ "type": "reject_revisions", "revision_targets": [
                { "paragraph": 0, "start_offset": 4, "end_offset": 6, "id": "11" }
            ] }),
        ] {
            // Live only: a save gives every change an id of its own, so
            // the reopened file links the two halves after all.
            let mut document = common::load(&common::package(&body, &[]));
            let mut executor = CommandExecutor::new();
            let before = common::document_xml(&document);
            try_apply(&mut document, &mut executor, json!([command.clone()]))
                .unwrap_or_else(|error| panic!("{command}: {error}"));
            let xml = common::document_xml(&document);
            assert_eq!(
                texts(&document),
                ["KeepAa", "MiddleAa", "OtherInserted"],
                "{command}: {xml}"
            );
            assert!(xml.contains("Inserted</w:t></w:r></w:ins>"), "{xml}");
            assert_eq!(move_markup(&xml), (0, 3), "{xml}");
            assert_revision_ids_distinct(&xml);
            let mut selection = None;
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            assert!(executor.undo(&mut ctx).unwrap(), "{command}");
            assert_eq!(
                common::document_xml(ctx.document),
                before,
                "undo of {command}"
            );
            assert!(executor.redo(&mut ctx).unwrap(), "{command}");
            assert_eq!(common::document_xml(ctx.document), xml, "redo of {command}");
        }
    }
}
