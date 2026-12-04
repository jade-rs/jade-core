//! #1165: paragraphs moved with change tracking on carry the move on their
//! marks too (`w:pPr/w:rPr/w:moveFrom` at the source, `w:moveTo` at the
//! destination), between the move's range markers. Word decides those marks
//! as it decides the moved text: accepting a move takes its source out,
//! text and marks, joining as for a deletion, and keeps the destination as
//! plain text; rejecting does the opposite. The range markers go with the
//! half they bracket. #1174: a decision by id, range or targets on either
//! half takes the whole move, both halves linked by the `w:name` of their
//! range markers, as Word's Accept and Reject do on a move; without that
//! link it takes the half it names. One by the kind "inserted" or "deleted"
//! leaves a move alone, as it does the moved text.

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
    decide_in(story, || story.document(), command, expected, left);
}

/// [`decide`] on the document `build` gives, `story`'s move in it.
fn decide_in(
    story: Story,
    build: impl Fn() -> WordDocument,
    command: Value,
    expected: &[&str],
    left: Left,
) {
    let label = format!("{story:?} {command}");
    let original = build();
    assert_eq!(story.texts(&original), BOTH, "{label}");
    for fresh in [false, true] {
        let mut document = if fresh { reload(&original) } else { build() };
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

fn decision(accept: bool) -> &'static str {
    if accept {
        "accept_revisions"
    } else {
        "reject_revisions"
    }
}

/// What a decision on the whole move leaves.
fn whole_move(accept: bool) -> &'static [&'static str] {
    if accept {
        &MOVED
    } else {
        &UNMOVED
    }
}

/// #1174: the ids of one half decide the whole move, as Word's Accept and
/// Reject on either half of a move do.
#[test]
fn a_decision_by_the_ids_of_one_half_decides_the_whole_move() {
    let (source, destination) = halves(BASE);
    for story in Story::ALL {
        for accept in [true, false] {
            for ids in [&source, &destination] {
                decide(
                    story,
                    json!({ "type": decision(accept), "revision_ids": ids }),
                    whole_move(accept),
                    Left::Nothing,
                );
            }
        }
    }
}

/// #1174: one id of either half, a moved text's or a moved mark's, decides
/// the whole move.
#[test]
fn a_decision_by_any_one_id_of_a_move_decides_the_whole_move() {
    let (source, destination) = halves(BASE);
    for story in Story::ALL {
        for accept in [true, false] {
            for id in source.iter().chain(&destination) {
                decide(
                    story,
                    json!({ "type": decision(accept), "revision_id": id }),
                    whole_move(accept),
                    Left::Nothing,
                );
            }
        }
    }
}

/// Without the `w:name` that links the two halves, nothing says which
/// destination a source belongs to: a decision takes the half it names,
/// and one mark's id that mark.
#[test]
fn without_named_ranges_a_decision_decides_the_half_it_names() {
    let (source, destination) = halves(BASE);
    let unnamed = |story: Story| {
        move || {
            let body = moved_paragraphs(BASE, true).replace(r#" w:name="move1""#, "");
            let body = match story {
                Story::Cell => format!(
                    r#"<w:p><w:r><w:t>Before</w:t></w:r></w:p><w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc>{body}</w:tc></w:tr></w:tbl><w:p><w:r><w:t>After</w:t></w:r></w:p>"#
                ),
                _ => body,
            };
            common::load(&common::package(&body, &[]))
        }
    };
    for story in [Story::Body, Story::Cell] {
        for (accept, ids, expected, left) in [
            (true, &source, &MOVED[..], Left::Destination),
            (false, &source, &BOTH[..], Left::Destination),
            (true, &destination, &BOTH[..], Left::Source),
            (false, &destination, &UNMOVED[..], Left::Source),
        ] {
            decide_in(
                story,
                unnamed(story),
                json!({ "type": decision(accept), "revision_ids": ids }),
                expected,
                left,
            );
        }
        for (accept, id, expected) in [
            (
                false,
                &destination[0],
                ["Keep", "One", "Two", "Middle", "OneTwo", "End"],
            ),
            (
                true,
                &source[2],
                ["Keep", "One", "TwoMiddle", "One", "Two", "End"],
            ),
        ] {
            let label = format!("unnamed {story:?} {accept} {id}");
            let mut document = unnamed(story)();
            try_apply(
                &mut document,
                &mut CommandExecutor::new(),
                json!([{ "type": decision(accept), "revision_id": id }]),
            )
            .unwrap_or_else(|error| panic!("{label}: {error}"));
            assert_eq!(story.texts(&document), expected, "{label}");
        }
    }
}

/// A paragraph range over one half decides the whole move.
#[test]
fn a_decision_over_the_paragraphs_of_one_half_decides_the_whole_move() {
    for story in Story::ALL {
        let paragraphs = story.paragraphs(&story.document());
        for accept in [true, false] {
            for (start, end) in [
                (paragraphs[1], paragraphs[2]),
                (paragraphs[4], paragraphs[5]),
                (paragraphs[4], paragraphs[4]),
            ] {
                decide(
                    story,
                    json!({ "type": decision(accept), "start_paragraph": start, "end_paragraph": end }),
                    whole_move(accept),
                    Left::Nothing,
                );
            }
        }
    }
}

/// Targets naming one half's text and marks, as a selection over it
/// gives them, decide the whole move.
#[test]
fn a_decision_by_targets_over_one_half_decides_the_whole_move() {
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
        for accept in [true, false] {
            for (first, ids) in [(1, &source), (4, &destination)] {
                decide(
                    story,
                    json!({ "type": decision(accept), "revision_targets": targets(first, ids) }),
                    whole_move(accept),
                    Left::Nothing,
                );
            }
        }
    }
}

/// #1174: two moves side by side, the first's source in two pieces with
/// the second's between them, each piece between range markers of its
/// own. One id of the first decides the first move, both pieces and its
/// destination, and leaves the second's runs and markers as they were.
#[test]
fn a_decision_by_one_id_leaves_a_neighbouring_move_alone() {
    let range = |change: &str, id: u32, name: &str, text_id: u32, text: &str| {
        format!(
            r#"<w:{change}RangeStart w:id="{id}" {CHANGE} w:name="{name}"/><w:{change} w:id="{text_id}" {CHANGE}><w:r><w:t>{text}</w:t></w:r></w:{change}><w:{change}RangeEnd w:id="{id}"/>"#
        )
    };
    let body = [
        "<w:p><w:r><w:t>Keep</w:t></w:r>".to_owned(),
        range("moveFrom", 10, "move1", 11, "Aa"),
        range("moveFrom", 20, "move2", 21, "Bb"),
        range("moveFrom", 12, "move1", 13, "Ac"),
        "</w:p><w:p><w:r><w:t>Middle</w:t></w:r>".to_owned(),
        range("moveTo", 30, "move1", 31, "AaAc"),
        range("moveTo", 40, "move2", 41, "Bb"),
        "</w:p>".to_owned(),
    ]
    .concat();
    let build = || common::load(&common::package(&body, &[]));
    let second_move = [
        range("moveFrom", 20, "move2", 21, "Bb"),
        range("moveTo", 40, "move2", 41, "Bb"),
    ];
    for (accept, expected) in [
        (true, ["KeepBb", "MiddleAaAcBb"]),
        (false, ["KeepAaBbAc", "MiddleBb"]),
    ] {
        for id in ["11", "13", "31"] {
            for by_set in [false, true] {
                let command = if by_set {
                    json!({ "type": decision(accept), "revision_ids": [id] })
                } else {
                    json!({ "type": decision(accept), "revision_id": id })
                };
                let label = format!("{command}");
                for fresh in [false, true] {
                    let mut document = if fresh { reload(&build()) } else { build() };
                    let mut executor = CommandExecutor::new();
                    let before = common::document_xml(&document);
                    try_apply(&mut document, &mut executor, json!([command.clone()]))
                        .unwrap_or_else(|error| panic!("{label}: {error}"));
                    let after = common::document_xml(&document);
                    for document in [&document, &reload(&document)] {
                        let xml = common::document_xml(document);
                        let texts: Vec<_> = (0..document.paragraph_count())
                            .map(|index| text(document, index))
                            .collect();
                        assert_eq!(texts, expected, "{label}: {xml}");
                        assert_eq!(move_markup(&xml), (3, 3), "{label}: {xml}");
                        for kept in &second_move {
                            assert!(xml.contains(kept.as_str()), "{label}: {xml}");
                        }
                        assert!(!xml.contains("move1"), "{label}: {xml}");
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
/// Accept All and Reject All failed whole on one. #1181: one above a table
/// that the decision left with nothing in it goes, as in Word.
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

/// A text box's source half decided in two steps, one mark then the
/// rest: the join of the first step takes the paragraph the VML copy's
/// range started in, and the second takes the end left without it too.
/// The range markers were not linked by name, so each step decides what
/// it names.
#[test]
fn deciding_a_text_box_move_in_two_steps_takes_both_its_range_markers() {
    let story = Story::TextBox;
    let xml = common::document_xml(&story.document());
    let body = &xml[xml.find("<w:body>").unwrap() + 8..xml.rfind("<w:sectPr>").unwrap()];
    let mut document = common::load(&common::package(
        &body.replace(r#" w:name="move1""#, ""),
        &[],
    ));
    let mut executor = CommandExecutor::new();
    let before = common::document_xml(&document);
    for command in [
        json!({ "type": "accept_revisions", "revision_id": halves(BASE).0[2] }),
        json!({ "type": "accept_revisions" }),
    ] {
        try_apply(&mut document, &mut executor, json!([command])).unwrap();
    }
    let after = common::document_xml(&document);
    for document in [&document, &reload(&document)] {
        assert_eq!(story.texts(document), MOVED);
        assert_left(story, document, Left::Nothing, "two steps");
    }
    let mut selection = None;
    let mut ctx = CommandContext::new(&mut document, &mut selection);
    assert!(executor.undo(&mut ctx).unwrap());
    assert!(executor.undo(&mut ctx).unwrap());
    assert_eq!(common::document_xml(ctx.document), before);
    assert!(executor.redo(&mut ctx).unwrap());
    assert!(executor.redo(&mut ctx).unwrap());
    assert_eq!(common::document_xml(ctx.document), after);
}
