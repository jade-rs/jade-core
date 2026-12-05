//! #1368 follow-up: the drawings that share a run with text, one of them
//! floating, stay exactly once, where they were among the run's children,
//! when an edit splits that run (typing, Enter, a partial deletion,
//! formatting part of the text) or when the run is only written again. That
//! holds with text whose characters take several UTF-8 bytes, with two
//! drawings in one run, and with changes tracked.

use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

mod common;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

fn graphic(id: u32) -> String {
    format!(
        r#"<wp:docPr id="{id}" name="Picture {id}"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="{id}" name="Picture {id}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId10"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="457200" cy="304800"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>"#
    )
}

/// A floating picture whose `wp:docPr` id is `id`.
fn floating(id: u32) -> String {
    format!(
        r#"<w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="{}" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="457200" cy="304800"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/>{}</wp:anchor></w:drawing>"#,
        251659264 + id * 1024,
        graphic(id)
    )
}

/// An inline picture whose `wp:docPr` id is `id`.
fn inline(id: u32) -> String {
    format!(
        r#"<w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="457200" cy="304800"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{}</wp:inline></w:drawing>"#,
        graphic(id)
    )
}

fn vml() -> String {
    r##"<w:pict><v:rect xmlns:v="urn:schemas-microsoft-com:vml" id="vml1" style="position:absolute;margin-left:0;margin-top:0;width:72pt;height:36pt;z-index:251670528" fillcolor="red"/></w:pict>"##.to_string()
}

/// Picture 7 as Word writes a shape: a DrawingML choice, a VML fallback.
fn alternate() -> String {
    format!(
        r#"<mc:AlternateContent><mc:Choice Requires="wps">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        floating(7),
        vml()
    )
}

fn t(text: &str) -> String {
    format!("<w:t>{text}</w:t>")
}

/// One paragraph: a run of `children`, then a run `EF`.
fn body(children: &[String]) -> String {
    format!(
        "<w:p><w:r>{}</w:r><w:r>{}</w:r></w:p>",
        children.concat(),
        t("EF")
    )
}

/// `AB`, picture 1, `CD`, then `EF`.
fn one() -> String {
    body(&[t("AB"), floating(1), t("CD")])
}

/// `AB`, picture 1, `CD`, picture 2, `GH`, then `EF`.
fn two() -> String {
    body(&[t("AB"), floating(1), t("CD"), floating(2), t("GH")])
}

/// As [`two`], with picture 1 inline.
fn inline_then_floating() -> String {
    body(&[t("AB"), inline(1), t("CD"), floating(2), t("GH")])
}

/// `あい`, picture 1, `うえ`, then `EF`: three bytes a character.
fn japanese() -> String {
    body(&[t("あい"), floating(1), t("うえ")])
}

/// `😀😁`, picture 1, `😂`, then `EF`: four bytes, two UTF-16 units, a
/// character.
fn emoji() -> String {
    body(&[t("😀😁"), floating(1), t("😂")])
}

/// `ABCD`, picture 1, then `EF`.
fn at_end() -> String {
    body(&[t("ABCD"), floating(1)])
}

/// Picture 1, `ABCD`, then `EF`.
fn at_start() -> String {
    body(&[floating(1), t("ABCD")])
}

fn seeds() -> Vec<(&'static str, String, &'static str)> {
    vec![
        ("one", one(), "AB|1CDEF"),
        ("two", two(), "AB|1CD|2GHEF"),
        (
            "inline only",
            body(&[t("AB"), inline(1), t("CD")]),
            "AB|1CDEF",
        ),
        (
            "inline then floating",
            inline_then_floating(),
            "AB|1CD|2GHEF",
        ),
        ("VML", body(&[t("AB"), vml(), t("CD")]), "AB{V}CDEF"),
        (
            "alternate content",
            body(&[t("AB"), alternate(), t("CD")]),
            "AB|7<F>{V}CDEF",
        ),
        ("japanese", japanese(), "あい|1うえEF"),
        ("emoji", emoji(), "😀😁|1😂EF"),
        ("at start", at_start(), "|1ABCDEF"),
        ("at end", at_end(), "ABCD|1EF"),
        (
            "tab and break",
            body(&[
                t("A"),
                "<w:tab/>".into(),
                floating(1),
                "<w:br/>".into(),
                t("B"),
            ]),
            "A\\t|1\\nBEF",
        ),
    ]
}

fn load(body: &str) -> WordDocument {
    common::load(&common::package(body, &[("a.png", common::png())]))
}

fn export(document: &WordDocument) -> Vec<u8> {
    document.export_docx().expect("export")
}

/// The body paragraph by paragraph: text, `|N` for the drawing whose
/// `wp:docPr` id is N, `{V}` for a VML shape, `<F>` where a compatibility
/// fallback starts, `+(...)` for a tracked insertion, `[...]` for a tracked
/// deletion, `\t` and `\n` for tabs and breaks.
fn layout(bytes: &[u8]) -> Vec<String> {
    fn walk(node: roxmltree::Node, out: &mut String) {
        let name = node.tag_name();
        let children = |out: &mut String| {
            for child in node.children() {
                walk(child, out);
            }
        };
        match (name.namespace(), name.name()) {
            (Some(W), "t" | "delText") => out.push_str(node.text().unwrap_or("")),
            (Some(W), "tab") => out.push_str("\\t"),
            (Some(W), "br") => out.push_str("\\n"),
            (Some(W), "pict") => out.push_str("{V}"),
            (Some(W), "object") => out.push_str("{O}"),
            (Some(WP), "docPr") => {
                out.push('|');
                out.push_str(node.attribute("id").unwrap_or("?"));
            }
            (Some(W), "ins") => {
                out.push_str("+(");
                children(out);
                out.push(')');
            }
            (Some(W), "del") => {
                out.push('[');
                children(out);
                out.push(']');
            }
            (Some(MC), "Fallback") => {
                out.push_str("<F>");
                children(out);
            }
            _ => children(out),
        }
    }
    let xml = common::part(bytes, "word/document.xml");
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    parsed
        .descendants()
        .filter(|node| node.has_tag_name((W, "p")))
        .map(|paragraph| {
            let mut out = String::new();
            walk(paragraph, &mut out);
            out
        })
        .collect()
}

fn apply(session: &mut common::Session, commands: Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        None,
        &request,
    )
    .unwrap();
}

fn decided(bytes: &[u8], accept: bool) -> Vec<String> {
    let mut document = common::load(bytes);
    if accept {
        document.accept_revisions(None, None, None, None).unwrap();
    } else {
        document.reject_revisions(None, None, None, None).unwrap();
    }
    layout(&export(&document))
}

/// What an edit should give: the body live and reopened, and, with changes
/// tracked, once they are accepted and once they are rejected.
struct Expected<'a> {
    edited: &'a [&'a str],
    decided: Option<(&'a [&'a str], &'a [&'a str])>,
}

/// An untracked edit's result.
fn gives<'a>(edited: &'a [&'a str]) -> Expected<'a> {
    Expected {
        edited,
        decided: None,
    }
}

/// A tracked edit's result, then accepted and rejected.
fn tracked<'a>(
    edited: &'a [&'a str],
    accepted: &'a [&'a str],
    rejected: &'a [&'a str],
) -> Expected<'a> {
    Expected {
        edited,
        decided: Some((accepted, rejected)),
    }
}

/// Applies `commands` to `seed`, with changes tracked when `expected` says
/// what accepting and rejecting give, and checks the drawings live and
/// reopened, accepted and rejected, and that undo and redo give the package
/// back byte for byte.
fn check(context: &str, seed: &str, commands: Value, expected: Expected) {
    let mut session = common::Session::new(load(seed));
    if expected.decided.is_some() {
        apply(
            &mut session,
            json!([{ "type": "start_change_tracking", "author": "Me" }]),
        );
    }
    let before = export(&session.document);
    apply(&mut session, commands);
    let after = export(&session.document);
    assert_eq!(layout(&after), expected.edited, "{context}: live");
    let reopened = export(&common::load(&after));
    assert_eq!(layout(&reopened), expected.edited, "{context}: reopened");
    if let Some((accepted, rejected)) = expected.decided {
        assert_eq!(decided(&after, true), accepted, "{context}: accepted");
        assert_eq!(decided(&after, false), rejected, "{context}: rejected");
    }
    session.undo();
    assert!(export(&session.document) == before, "{context}: undo");
    session.redo();
    assert!(export(&session.document) == after, "{context}: redo");
}

fn typing(offset: usize) -> Value {
    json!([{ "type": "insert_text", "paragraph": 0, "offset": offset, "text": "x" }])
}

fn enter(offset: usize) -> Value {
    json!([{ "type": "insert_paragraph_break", "paragraph": 0, "offset": offset }])
}

fn backspace(offset: usize) -> Value {
    json!([{ "type": "delete_text", "paragraph": 0, "offset": offset, "direction": "backward" }])
}

fn bold(from: usize, to: usize) -> Value {
    json!([{
        "type": "apply_bold", "start_paragraph": 0, "start_offset": from,
        "end_paragraph": 0, "end_offset": to,
    }])
}

fn replace(from: usize, to: usize, text: &str) -> Value {
    json!([{
        "type": "replace_range", "start_paragraph": 0, "start_offset": from,
        "end_paragraph": 0, "end_offset": to, "text": text,
    }])
}

fn upper(from: usize, to: usize) -> Value {
    json!([{
        "type": "change_case", "start_paragraph": 0, "start_offset": from,
        "end_paragraph": 0, "end_offset": to, "mode": "upper",
    }])
}

/// Every seed opens and saves with its drawings where they were, and saves
/// the same again once reopened.
#[test]
fn an_unedited_run_saves_its_drawings_in_place() {
    for (name, seed, expected) in seeds() {
        let saved = export(&load(&seed));
        assert_eq!(layout(&saved), [expected], "{name}");
        let again = export(&common::load(&saved));
        assert!(again == saved, "{name}: saved again");
    }
}

/// Writing the run again for an edit elsewhere in the paragraph (typing at
/// its end) leaves every drawing where it was.
#[test]
fn an_edit_elsewhere_leaves_the_drawings_in_place() {
    for (name, seed, expected) in seeds() {
        let len = load(&seed).rendered_paragraph_len(0);
        let edited = format!("{expected}x");
        check(
            &format!("{name}: typing at the paragraph's end"),
            &seed,
            typing(len),
            gives(&[edited.as_str()]),
        );
    }
}

#[test]
fn typing_in_the_run_keeps_the_drawing_once() {
    for (offset, expected) in [(1, "AxB|1CDEF"), (2, "ABx|1CDEF"), (3, "AB|1CxDEF")] {
        check(
            &format!("typing at {offset}"),
            &one(),
            typing(offset),
            gives(&[expected]),
        );
    }
}

#[test]
fn enter_in_the_run_keeps_the_drawing_once() {
    for (offset, expected) in [
        (1, ["A", "B|1CDEF"]),
        (2, ["AB", "|1CDEF"]),
        (3, ["AB|1C", "DEF"]),
    ] {
        check(
            &format!("Enter at {offset}"),
            &one(),
            enter(offset),
            gives(&expected),
        );
    }
}

#[test]
fn enter_between_float_anchors_keeps_the_second_with_the_following_text() {
    let second = alternate().replace("rId10", "rId11");
    let bytes = common::package(
        &body(&[t("AB"), floating(1), t("CD"), second, t("GH")]),
        &[
            ("a.png", common::png()),
            (
                "b.svg",
                br##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1"><rect width="2" height="1" fill="#080"/></svg>"##.to_vec(),
            ),
        ],
    );
    let mut session = common::Session::new(common::load(&bytes));
    let assert_images = |document: &WordDocument| {
        for (index, id, relationship, mime) in [
            (0, 1, "rId10", "data:image/png;"),
            (1, 7, "rId11", "data:image/svg+xml;"),
        ] {
            let images: Vec<_> = document
                .paragraph(index)
                .unwrap()
                .runs
                .iter()
                .filter_map(|run| run.image.as_ref())
                .collect();
            assert_eq!(images.len(), 1);
            let image = images[0];
            assert_eq!(image.relationship_id.as_deref(), Some(relationship));
            assert_eq!(image.layout.relative_height, Some(251659264 + id * 1024));
            assert!(image.data_uri.as_deref().unwrap().starts_with(mime));
        }
    };
    let before = export(&session.document);
    apply(&mut session, enter(3));
    assert_images(&session.document);
    let after = export(&session.document);
    assert_eq!(layout(&after), ["AB|1C", "D|7<F>{V}GHEF"]);
    assert_images(&common::load(&after));
    session.undo();
    assert_eq!(export(&session.document), before);
    session.redo();
    assert_images(&session.document);
    assert_eq!(export(&session.document), after);
}

#[test]
fn enter_at_a_run_boundary_keeps_its_trailing_anchor() {
    check(
        "Enter after a run ending in a floating anchor",
        &body(&[t("AB"), floating(1), t("CD"), floating(2)]),
        enter(4),
        gives(&["AB|1CD|2", "EF"]),
    );
}

#[test]
fn enter_at_coincident_floating_anchors_keeps_the_authored_side() {
    for (seed, expected) in [
        (
            body(&[t("AB"), floating(1), floating(2), t("CD")]),
            ["AB", "|1|2CDEF"],
        ),
        (body(&[t("AB"), floating(1), floating(2)]), ["AB|1|2", "EF"]),
        (
            body(&[t("AB"), floating(1), vml(), t("CD")]),
            ["AB", "|1{V}CDEF"],
        ),
        (body(&[t("AB"), floating(1), vml()]), ["AB|1{V}", "EF"]),
    ] {
        check(
            "coincident floating anchors",
            &seed,
            enter(2),
            gives(&expected),
        );
        // Reopen before editing, so a saved normalized run must still have
        // the same relationship to the preceding text as its authored run.
        let source = export(&load(&seed));
        let mut session = common::Session::new(common::load(&source));
        apply(&mut session, enter(2));
        assert_eq!(layout(&export(&session.document)), expected);
    }
}

#[test]
fn deleting_part_of_the_run_keeps_the_drawing_once() {
    for (from, to, expected) in [(0, 1, "B|1CDEF"), (3, 4, "AB|1CEF"), (0, 5, "|1F")] {
        check(
            &format!("deleting [{from}, {to})"),
            &one(),
            replace(from, to, ""),
            gives(&[expected]),
        );
    }
    check("Backspace", &one(), backspace(1), gives(&["B|1CDEF"]));
}

#[test]
fn formatting_part_of_the_run_keeps_the_drawing_once() {
    for (from, to) in [(0, 1), (3, 4), (1, 3)] {
        check(
            &format!("bold [{from}, {to})"),
            &one(),
            bold(from, to),
            gives(&["AB|1CDEF"]),
        );
    }
}

/// Typing with changes tracked splits the run around the insertion: the
/// drawing stays once, in place, and accepting or rejecting keeps it there.
#[test]
fn tracked_typing_in_the_run_keeps_the_drawing_once() {
    for (offset, typed, accepted) in [
        (1, "A+(x)B|1CDEF", "AxB|1CDEF"),
        (2, "AB+(x)|1CDEF", "ABx|1CDEF"),
        (3, "AB|1C+(x)DEF", "AB|1CxDEF"),
    ] {
        check(
            &format!("tracked typing at {offset}"),
            &one(),
            typing(offset),
            tracked(&[typed], &[accepted], &["AB|1CDEF"]),
        );
    }
}

/// `object_offsets` are byte offsets, as the run's text is edited by; the
/// run's children are written a character at a time. Text of several bytes
/// a character kept the drawing at its byte offset, which no character
/// boundary of the written text matched, and it went to the end of the run.
#[test]
fn text_of_several_bytes_a_character_keeps_the_drawing_in_place() {
    for (offset, expected) in [
        (0, "xあい|1うえEF"),
        (3, "あxい|1うえEF"),
        (6, "あいx|1うえEF"),
        (9, "あい|1うxえEF"),
        (12, "あい|1うえxEF"),
    ] {
        check(
            &format!("typing at {offset}"),
            &japanese(),
            typing(offset),
            gives(&[expected]),
        );
    }
    for (offset, expected) in [
        (3, ["あ", "い|1うえEF"]),
        (9, ["あい|1う", "えEF"]),
        (12, ["あい|1うえ", "EF"]),
    ] {
        check(
            &format!("Enter at {offset}"),
            &japanese(),
            enter(offset),
            gives(&expected),
        );
    }
    for (offset, expected) in [(3, "い|1うえEF"), (6, "あ|1うえEF"), (9, "あい|1えEF")] {
        check(
            &format!("Backspace at {offset}"),
            &japanese(),
            backspace(offset),
            gives(&[expected]),
        );
    }
    check(
        "bold over all",
        &japanese(),
        bold(0, 14),
        gives(&["あい|1うえEF"]),
    );
    check(
        "upper case over all",
        &japanese(),
        upper(0, 14),
        gives(&["あい|1うえEF"]),
    );
    check(
        "tracked typing at 9",
        &japanese(),
        typing(9),
        tracked(&["あい|1う+(x)えEF"], &["あい|1うxえEF"], &["あい|1うえEF"]),
    );

    // Characters outside the Basic Multilingual Plane: four UTF-8 bytes,
    // two UTF-16 units.
    for (offset, expected) in [(4, "😀x😁|1😂EF"), (12, "😀😁|1😂xEF")] {
        check(
            &format!("typing at {offset}"),
            &emoji(),
            typing(offset),
            gives(&[expected]),
        );
    }
    check(
        "Enter at 12",
        &emoji(),
        enter(12),
        gives(&["😀😁|1😂", "EF"]),
    );
    check(
        "Backspace at 4",
        &emoji(),
        backspace(4),
        gives(&["😁|1😂EF"]),
    );
    check(
        "tracked typing at 4",
        &emoji(),
        typing(4),
        tracked(&["😀+(x)😁|1😂EF"], &["😀x😁|1😂EF"], &["😀😁|1😂EF"]),
    );
}

/// Each drawing of a run has its own offset: written again, the second
/// was put at the first's, and a tracked deletion over both kept one.
#[test]
fn two_drawings_in_one_run_keep_their_places() {
    // An inline picture is a character of its own, after `AB`; a floating
    // one takes no place among the characters.
    for (name, seed, w) in [
        ("two floating", two(), 0),
        (
            "inline then floating",
            inline_then_floating(),
            '\u{fffc}'.len_utf8(),
        ),
    ] {
        // `at(n)` is the offset after the `n`th letter.
        let at = |n: usize| if n > 2 { n + w } else { n };
        for (offset, expected) in [
            (1, "AxB|1CD|2GHEF"),
            (3, "AB|1CxD|2GHEF"),
            (5, "AB|1CD|2GxHEF"),
        ] {
            check(
                &format!("{name}: typing at {offset}"),
                &seed,
                typing(at(offset)),
                gives(&[expected]),
            );
        }
        check(
            &format!("{name}: Backspace at 4"),
            &seed,
            backspace(at(4)),
            gives(&["AB|1C|2GHEF"]),
        );
        // The selection holds the inline picture's character, not the
        // floating anchors.
        check(
            &format!("{name}: deleting [1, 5)"),
            &seed,
            replace(1, at(5), ""),
            gives(&[if w == 0 { "A|1|2HEF" } else { "A|2HEF" }]),
        );
        for (from, to) in [(0, 1), (1, 5), (0, 8)] {
            check(
                &format!("{name}: bold [{from}, {to})"),
                &seed,
                bold(at(from), at(to)),
                gives(&["AB|1CD|2GHEF"]),
            );
        }
        for (offset, expected) in [(1, ["A", "B|1CD|2GHEF"]), (5, ["AB|1CD|2G", "HEF"])] {
            check(
                &format!("{name}: Enter at {offset}"),
                &seed,
                enter(at(offset)),
                gives(&expected),
            );
        }
        for (offset, expected) in [(3, ["AB|1C", "D|2GHEF"]), (4, ["AB|1CD", "|2GHEF"])] {
            check(
                &format!("{name}: Enter at {offset}"),
                &seed,
                enter(at(offset)),
                gives(&expected),
            );
        }
        check(
            &format!("{name}: tracked typing at 5"),
            &seed,
            typing(at(5)),
            tracked(&["AB|1CD|2G+(x)HEF"], &["AB|1CD|2GxHEF"], &["AB|1CD|2GHEF"]),
        );
        check(
            &format!("{name}: tracked deletion over both"),
            &seed,
            replace(1, at(5), ""),
            tracked(&["A[B][|1][CD][|2][G]HEF"], &["AHEF"], &["AB|1CD|2GHEF"]),
        );
        check(
            &format!("{name}: tracked deletion of everything"),
            &seed,
            replace(0, at(8), ""),
            tracked(&["[AB][|1][CD][|2][GH][EF]"], &[""], &["AB|1CD|2GHEF"]),
        );
    }
}

/// Typed with changes tracked next to a drawing at an end of its run, the
/// text is new and the drawing stays the run's: given to the insertion,
/// it was written again with a new id, and rejecting the typing took it.
#[test]
fn tracked_typing_next_to_a_drawing_at_an_end_of_its_run_leaves_it_to_the_run() {
    check(
        "after the drawing at the end",
        &at_end(),
        typing(4),
        tracked(&["ABCD|1+(x)EF"], &["ABCD|1xEF"], &["ABCD|1EF"]),
    );
    check(
        "untracked, after the drawing at the end",
        &at_end(),
        typing(4),
        gives(&["ABCD|1xEF"]),
    );
    check(
        "before the drawing at the start",
        &at_start(),
        typing(0),
        tracked(&["+(x)|1ABCDEF"], &["x|1ABCDEF"], &["|1ABCDEF"]),
    );
    for (offset, expected) in [(2, ["AB", "CD|1EF"]), (4, ["ABCD|1", "EF"])] {
        check(
            &format!("Enter at {offset}"),
            &at_end(),
            enter(offset),
            gives(&expected),
        );
    }
}

#[test]
fn rejecting_tracked_deletion_restores_mixed_drawing_and_vml() {
    let seed = body(&[t("AB"), floating(1), t("CD"), vml(), t("GH")]);
    for (from, to, edited, accepted) in [
        (1, 5, "A[B][|1][CD][{V}G]HEF", "AHEF"),
        (1, 3, "A[B][|1][C]D{V}GHEF", "AD{V}GHEF"),
        (4, 5, "AB|1CD[{V}G]HEF", "AB|1CDHEF"),
    ] {
        check(
            &format!("tracked deletion of DrawingML and standalone VML [{from}, {to})"),
            &seed,
            replace(from, to, ""),
            tracked(&[edited], &[accepted], &["AB|1CD{V}GHEF"]),
        );
    }
}

fn check_tracked_object_source(seed: &str, end: usize, restored: String) {
    let mut session = common::Session::new(load(seed));
    apply(
        &mut session,
        json!([{ "type": "start_change_tracking", "author": "Me" }]),
    );
    apply(&mut session, replace(0, end, ""));
    let saved = export(&session.document);
    assert_eq!(decided(&saved, false), [restored]);
    assert_eq!(decided(&saved, true), ["EF"]);
}

fn object_preview() -> String {
    r#"<w:object w:dxaOrig="1440" w:dyaOrig="720"><v:shape xmlns:v="urn:schemas-microsoft-com:vml" id="_x0000_i1025" style="width:72pt;height:36pt"><v:imagedata r:id="rId10"/></v:shape></w:object>"#.to_string()
}

#[test]
fn tracked_deletion_restores_a_word_object_preview_in_a_mixed_run() {
    let seed = body(&[t("AB"), object_preview(), t("CD")]);
    check_tracked_object_source(
        &seed,
        load(&seed).rendered_paragraph_len(0) - 2,
        "AB{O}CDEF".into(),
    );
}

#[test]
fn tracked_deletion_restores_a_word_object_preview_in_its_own_run() {
    check_tracked_object_source(&body(&[object_preview()]), 3, "{O}EF".into());
}

#[test]
fn tracked_deletion_restores_both_alternate_drawing_branches() {
    let drawing = format!(
        r#"<mc:AlternateContent><mc:Choice Requires="wps">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        floating(1),
        floating(2),
    );
    check_tracked_object_source(
        &body(&[t("AB"), drawing, t("CD")]),
        4,
        "AB|1<F>|2CDEF".into(),
    );
}

#[test]
fn changing_case_keeps_an_inline_picture_at_its_source_offset() {
    let seed = body(&[t("ab"), inline(1), t("cd")]);
    let end = load(&seed).rendered_paragraph_len(0) - 2;
    check(
        "inline picture while changing case",
        &seed,
        upper(0, end),
        gives(&["AB|1CDEF"]),
    );
}

#[test]
fn tracked_typing_keeps_an_inline_picture_at_its_source_offset() {
    let seed = body(&[t("ab"), inline(1), t("cd")]);
    check(
        "inline picture during tracked typing",
        &seed,
        typing(1),
        tracked(&["a+(x)b|1cdEF"], &["axb|1cdEF"], &["ab|1cdEF"]),
    );
}

#[test]
fn deferred_inline_picture_load_keeps_the_text_with_its_xml_runs() {
    let seed = body(&[t("ab"), inline(1), t("cd")]);
    let bytes = common::package(&seed, &[("a.png", common::png())]);
    let mut document = futures::executor::block_on(WordDocument::load_for_initial_render(
        &bytes,
        &Default::default(),
    ))
    .unwrap();
    assert_eq!(document.rendered_paragraph_text(0), "ab\u{fffc}cdEF");
    assert!(document.ensure_roundtrip_xml().unwrap());
    let mut session = common::Session::new(document);
    apply(&mut session, typing(1));
    assert_eq!(layout(&export(&session.document)), ["axb|1cdEF"]);
}

#[test]
fn adjacent_inline_pictures_in_one_run_have_individual_edit_positions() {
    let bytes = common::package(
        &body(&[inline(1), inline(2).replace("rId10", "rId11")]),
        &[
            ("a.png", common::png()),
            (
                "b.svg",
                br##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1"><rect width="2" height="1" fill="#080"/></svg>"##.to_vec(),
            ),
        ],
    );
    let mut document = futures::executor::block_on(WordDocument::load_for_initial_render(
        &bytes,
        &Default::default(),
    ))
    .unwrap();
    let images = |document: &WordDocument, paragraph: usize| {
        document
            .paragraph(paragraph)
            .unwrap()
            .runs
            .iter()
            .filter_map(|run| run.image.as_ref()?.relationship_id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(images(&document, 0), ["rId10", "rId11"]);
    assert_eq!(document.rendered_paragraph_text(0), "\u{fffc}\u{fffc}EF");
    assert!(document.ensure_roundtrip_xml().unwrap());
    let mut session = common::Session::new(document);
    let before = export(&session.document);
    apply(&mut session, enter('\u{fffc}'.len_utf8()));
    let after = export(&session.document);
    assert_eq!(layout(&after), ["|1", "|2EF"]);
    for edited in [&session.document, &common::load(&after)] {
        assert_eq!(images(edited, 0), ["rId10"]);
        assert_eq!(images(edited, 1), ["rId11"]);
    }
    session.undo();
    assert_eq!(export(&session.document), before);
    session.redo();
    assert_eq!(export(&session.document), after);
}

/// The source of each `w:pict`, `w:object` and `mc:AlternateContent` in
/// `xml`, in document order, with whether it sits in a `w:del`.
fn object_sources_marked(xml: &str) -> Vec<(String, bool)> {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    let is_object = |node: &roxmltree::Node| {
        node.has_tag_name((W, "pict"))
            || node.has_tag_name((W, "object"))
            || node.has_tag_name((MC, "AlternateContent"))
    };
    parsed
        .descendants()
        .filter(is_object)
        .filter(|node| !node.ancestors().skip(1).any(|a| is_object(&a)))
        .map(|node| {
            let deleted = node.ancestors().any(|a| a.has_tag_name((W, "del")));
            (xml[node.range()].to_string(), deleted)
        })
        .collect()
}

fn object_sources(xml: &str) -> Vec<String> {
    object_sources_marked(xml)
        .into_iter()
        .map(|(source, _)| source)
        .collect()
}

/// `xml`'s object sources that sit in a `w:del`.
fn deleted_object_sources(xml: &str) -> Vec<String> {
    object_sources_marked(xml)
        .into_iter()
        .filter_map(|(source, deleted)| deleted.then_some(source))
        .collect()
}

/// A tracked deletion over objects the model does not edit wraps their
/// source in `w:del` unchanged: rejecting it gives each back byte for byte,
/// accepting it removes them, and undo and redo give the package back.
#[test]
fn a_tracked_deletion_keeps_unmodelled_object_sources_byte_for_byte() {
    let both_branches = format!(
        r#"<mc:AlternateContent><mc:Choice Requires="wps">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        floating(1),
        floating(2),
    );
    // The range deleted: by default the whole first run.
    type Range = Option<(usize, usize)>;
    let cases: Vec<(&str, String, Range)> = vec![
        ("VML in its own run", body(&[vml()]), Some((0, usize::MAX))),
        ("VML in text", body(&[t("AB"), vml(), t("CD")]), None),
        (
            "VML beside a floating drawing, B..G",
            body(&[t("AB"), floating(1), t("CD"), vml(), t("GH")]),
            Some((1, 5)),
        ),
        (
            "VML beside a floating drawing, whole run",
            body(&[t("AB"), floating(1), t("CD"), vml(), t("GH")]),
            None,
        ),
        ("object in its own run", body(&[object_preview()]), None),
        (
            "object in text",
            body(&[t("AB"), object_preview(), t("CD")]),
            None,
        ),
        (
            "object beside a floating drawing",
            body(&[t("AB"), floating(1), t("CD"), object_preview(), t("GH")]),
            None,
        ),
        (
            "alternate content with a drawing in both branches",
            body(&[t("AB"), both_branches.clone(), t("CD")]),
            None,
        ),
        (
            "alternate content in its own run",
            body(&[both_branches]),
            Some((0, usize::MAX)),
        ),
    ];
    for (name, seed, range) in cases {
        let mut session = common::Session::new(load(&seed));
        apply(
            &mut session,
            json!([{ "type": "start_change_tracking", "author": "Me" }]),
        );
        let before = export(&session.document);
        let sources = object_sources(&common::part(&before, "word/document.xml"));
        assert!(!sources.is_empty(), "{name}: seed has objects");
        // The whole first run: everything before the run `EF`.
        // The whole first run is everything before `EF`; `usize::MAX` is
        // the paragraph's end.
        let len = session.document.rendered_paragraph_len(0);
        let (from, to) = range.unwrap_or((0, len - "EF".len()));
        let to = to.min(len);
        apply(&mut session, replace(from, to, ""));
        let after = export(&session.document);
        let xml = common::part(&after, "word/document.xml");
        assert_eq!(object_sources(&xml), sources, "{name}: live");
        assert_eq!(deleted_object_sources(&xml), sources, "{name}: in w:del");
        let reopened = export(&common::load(&after));
        assert_eq!(
            object_sources(&common::part(&reopened, "word/document.xml")),
            sources,
            "{name}: reopened"
        );
        for accept in [false, true] {
            let mut document = common::load(&after);
            if accept {
                document.accept_revisions(None, None, None, None).unwrap();
            } else {
                document.reject_revisions(None, None, None, None).unwrap();
            }
            let decided = common::part(&export(&document), "word/document.xml");
            let expected = if accept { Vec::new() } else { sources.clone() };
            let label = if accept { "accepted" } else { "rejected" };
            assert_eq!(object_sources(&decided), expected, "{name}: {label}");
            assert!(
                deleted_object_sources(&decided).is_empty(),
                "{name}: {label} leaves no deletion"
            );
        }
        session.undo();
        assert!(export(&session.document) == before, "{name}: undo");
        session.redo();
        assert!(export(&session.document) == after, "{name}: redo");
    }
}

/// A legacy object in a run with text and a floating drawing gets a run of
/// its own; the run's text stays editable around it.
#[test]
fn an_object_beside_a_floating_drawing_leaves_the_text_to_the_run() {
    let seed = body(&[t("AB"), floating(1), t("CD"), object_preview(), t("GH")]);
    assert_eq!(layout(&export(&load(&seed))), ["AB|1CD{O}GHEF"]);
    assert_eq!(load(&seed).rendered_paragraph_text(0), "ABCD\u{fffc}GHEF");
    check(
        "typing before the drawing",
        &seed,
        typing(1),
        gives(&["AxB|1CD{O}GHEF"]),
    );
    check(
        "typing after the object",
        &seed,
        typing(8),
        gives(&["AB|1CD{O}GxHEF"]),
    );
    check(
        "Enter between the drawing and the object",
        &seed,
        enter(3),
        gives(&["AB|1C", "D{O}GHEF"]),
    );
    check(
        "tracked deletion over both",
        &seed,
        replace(1, 8, ""),
        tracked(&["A[B][|1][CD][{O}][G]HEF"], &["AHEF"], &["AB|1CD{O}GHEF"]),
    );
}

/// The source of the `w:drawing` whose `wp:docPr` id is `id`, if any.
fn drawing_source(bytes: &[u8], id: u32) -> Option<String> {
    let xml = common::part(bytes, "word/document.xml");
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let id = id.to_string();
    let found = parsed.descendants().find(|node| {
        node.has_tag_name((W, "drawing"))
            && node
                .descendants()
                .any(|d| d.has_tag_name((WP, "docPr")) && d.attribute("id") == Some(&id))
    });
    found.map(|node| xml[node.range()].to_string())
}

/// Moves and resizes the picture of run `run` of the first paragraph of
/// `seed`, checks the layout after it, live and reopened, and that undo and
/// redo give the package back byte for byte. Returns the session after the
/// move and the package before and after it.
fn check_move(seed: &[u8], run: usize, expected: &[&str]) -> (common::Session, Vec<u8>, Vec<u8>) {
    use jade_docx_editor::commands::transform_object::TransformObjectCommand;
    use jade_docx_editor::word_document::{
        FloatingObjectKind, FloatingObjectTarget, FloatingObjectTransform,
    };

    let mut session = common::Session::new(common::load(seed));
    let before = export(&session.document);
    session.run(Box::new(TransformObjectCommand::new(
        FloatingObjectTarget {
            paragraph_index: 0,
            run_index: run,
            kind: FloatingObjectKind::Image,
        },
        FloatingObjectTransform {
            x: 40.0,
            y: 30.0,
            width: 200.0,
            height: 100.0,
            rotation_deg: 0.0,
        },
    )));
    let after = export(&session.document);
    assert_eq!(layout(&after), expected, "moved");
    assert_eq!(layout(&export(&common::load(&after))), expected, "reopened");
    session.undo();
    assert_eq!(
        common::part(&export(&session.document), "word/document.xml"),
        common::part(&before, "word/document.xml"),
        "undo"
    );
    assert!(export(&session.document) == before, "undo");
    session.redo();
    assert!(export(&session.document) == after, "redo");
    (session, before, after)
}

const MOVED_EXTENT: &str = r#"<wp:extent cx="1905000" cy="952500"/>"#;

/// Moving and resizing a floating picture anchored among its run's text
/// patches its frame where it is; the run's text stays around it.
#[test]
fn moving_a_picture_anchored_in_text_keeps_it_in_place() {
    let seed = common::package(&one(), &[("a.png", common::png())]);
    let (_, _, after) = check_move(&seed, 0, &["AB|1CDEF"]);
    assert!(drawing_source(&after, 1).unwrap().contains(MOVED_EXTENT));
}

/// Moving the second picture from a shared source run patches only that
/// picture. The first keeps its source and its place.
#[test]
fn moving_a_picture_in_a_run_of_two_keeps_the_other() {
    let second = floating(2).replace(
        r#"<wp:wrapSquare wrapText="bothSides"/>"#,
        "<wp:wrapTopAndBottom/>",
    );
    let seed = common::package(
        &body(&[t("AB"), floating(1), t("CD"), second, t("GH")]),
        &[("a.png", common::png())],
    );
    let (mut session, before, after) = check_move(&seed, 1, &["AB|1CD|2GHEF"]);
    assert_eq!(drawing_source(&after, 1), drawing_source(&before, 1));
    let moved = drawing_source(&after, 2).unwrap();
    assert!(moved.contains(MOVED_EXTENT), "{moved}");
    assert!(moved.contains("<wp:wrapTopAndBottom/>"), "{moved}");
    apply(&mut session, typing(1));
    assert_eq!(layout(&export(&session.document)), ["AxB|1CD|2GHEF"]);
}

/// Moving a picture writes its paragraph again; a run of two pictures
/// elsewhere in it keeps both as they were.
#[test]
fn moving_another_picture_leaves_a_run_of_two_as_it_was() {
    let seed = common::package(
        &format!(
            "<w:p><w:r>{}</w:r><w:r>{}</w:r></w:p>",
            [t("AB"), floating(1), t("CD"), floating(2), t("GH")].concat(),
            floating(3)
        ),
        &[("a.png", common::png())],
    );
    let (_, before, after) = check_move(&seed, 2, &["AB|1CD|2GH|3"]);
    for id in [1, 2] {
        assert_eq!(
            drawing_source(&after, id),
            drawing_source(&before, id),
            "{id}"
        );
    }
    assert!(drawing_source(&after, 3).unwrap().contains(MOVED_EXTENT));
}

/// Undoing the move of a picture Word wrote with a VML fallback brings the
/// fallback back.
#[test]
fn undoing_a_move_restores_the_vml_fallback() {
    for (name, children, expected) in [
        (
            "in text",
            vec![t("AB"), alternate(), t("CD")],
            "AB|7<F>{V}CDEF",
        ),
        ("own run", vec![alternate()], "|7<F>{V}EF"),
    ] {
        let seed = common::package(&body(&children), &[("a.png", common::png())]);
        let moved = expected.replace("<F>{V}", "");
        let (_, _, after) = check_move(&seed, 0, &[moved.as_str()]);
        assert!(
            drawing_source(&after, 7).unwrap().contains(MOVED_EXTENT),
            "{name}"
        );
    }
}

/// A picture written again without a change to its frame keeps its source.
#[test]
fn an_unchanged_picture_written_again_keeps_its_source() {
    let seed = body(&[t("AB"), floating(1), inline(2), t("CD")]);
    let mut session = common::Session::new(load(&seed));
    let before = export(&session.document);
    apply(&mut session, replace(1, 6, ""));
    let after = export(&session.document);
    assert_eq!(layout(&after), ["A|1DEF"]);
    assert_eq!(drawing_source(&after, 1), drawing_source(&before, 1));
}

/// Other children Word writes in a run (a rendered page break, a shape with
/// a fallback) do not keep an inline object in a run with text.
#[test]
fn an_inline_picture_among_other_run_children_leaves_the_text_to_the_run() {
    for (name, children) in [
        (
            "rendered page break",
            vec![
                t("AB"),
                floating(1),
                inline(2),
                "<w:lastRenderedPageBreak/>".into(),
                t("CD"),
            ],
        ),
        (
            "alternate content",
            vec![t("AB"), alternate(), inline(2), t("CD")],
        ),
    ] {
        let document = load(&body(&children));
        assert_eq!(
            document.rendered_paragraph_text(0),
            "AB\u{fffc}CDEF",
            "{name}"
        );
        check(
            &format!("{name}: typing"),
            &body(&children),
            typing(1),
            gives(&[layout(&export(&document))[0]
                .replacen('A', "Ax", 1)
                .as_str()]),
        );
    }
}

/// The source of the first `mc:AlternateContent` block, if any.
fn alternate_source(bytes: &[u8]) -> Option<String> {
    let xml = common::part(bytes, "word/document.xml");
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let found = parsed
        .descendants()
        .find(|node| node.has_tag_name((MC, "AlternateContent")));
    found.map(|node| xml[node.range()].to_string())
}

/// Moving one picture writes its paragraph again; a picture Word wrote with
/// a VML fallback elsewhere in it keeps the fallback, which still describes
/// it.
#[test]
fn moving_another_picture_keeps_a_vml_fallback() {
    for (name, children, expected) in [
        (
            "in text",
            vec![t("AB"), alternate(), t("CD")],
            "AB|7<F>{V}CD|3",
        ),
        ("own run", vec![alternate()], "|7<F>{V}|3"),
    ] {
        let seed = common::package(
            &format!(
                "<w:p><w:r>{}</w:r><w:r>{}</w:r></w:p>",
                children.concat(),
                floating(3)
            ),
            &[("a.png", common::png())],
        );
        let (_, before, after) = check_move(&seed, 1, &[expected]);
        assert_eq!(
            alternate_source(&after),
            alternate_source(&before),
            "{name}"
        );
        assert!(
            drawing_source(&after, 3).unwrap().contains(MOVED_EXTENT),
            "{name}"
        );
    }
}

/// A text box and a picture in one run with text: moving the picture
/// patches it where it is and leaves the text box to the run.
#[test]
fn moving_a_picture_beside_a_text_box_keeps_both() {
    use jade_docx_editor::commands::transform_object::TransformObjectCommand;
    use jade_docx_editor::word_document::{
        FloatingObjectKind, FloatingObjectTarget, FloatingObjectTransform,
    };

    let seed = body(&[t("AB"), text_box(&t("in")), t("CD"), floating(1), t("GH")]);
    let mut session = common::Session::new(load(&seed));
    let before = export(&session.document);
    // The reader holds the picture and the text after it as a run of their
    // own.
    let run_index = session
        .document
        .paragraph(0)
        .unwrap()
        .runs
        .iter()
        .position(|run| run.image.is_some())
        .unwrap();
    session.run(Box::new(TransformObjectCommand::new(
        FloatingObjectTarget {
            paragraph_index: 0,
            run_index,
            kind: FloatingObjectKind::Image,
        },
        FloatingObjectTransform {
            x: 40.0,
            y: 30.0,
            width: 200.0,
            height: 100.0,
            rotation_deg: 0.0,
        },
    )));
    let after = export(&session.document);
    for bytes in [after.clone(), export(&common::load(&after))] {
        let body = &layout(&bytes)[0];
        assert!(body.starts_with("AB|9in"), "{body}");
        assert!(body.ends_with("CD|1GHEF"), "{body}");
        assert_eq!(alternate_source(&bytes), alternate_source(&before));
        assert!(drawing_source(&bytes, 1).unwrap().contains(MOVED_EXTENT));
    }
    session.undo();
    assert!(export(&session.document) == before, "undo");
    session.redo();
    assert!(export(&session.document) == after, "redo");
    apply(&mut session, typing(1));
    let typed = &layout(&export(&session.document))[0];
    assert!(typed.starts_with("AxB|9in"), "{typed}");
    assert!(typed.ends_with("CD|1GHEF"), "{typed}");
}

#[test]
fn reanchoring_a_picture_keeps_another_objects_fallback() {
    use jade_docx_editor::commands::transform_object::TransformObjectCommand;
    use jade_docx_editor::word_document::{
        FloatingObjectKind, FloatingObjectTarget, FloatingObjectTransform,
    };

    let picture_paragraph = |bytes: &[u8]| {
        let xml = common::part(bytes, "word/document.xml");
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        parsed
            .root_element()
            .children()
            .find(|node| node.has_tag_name((W, "body")))
            .unwrap()
            .children()
            .filter(|node| node.has_tag_name((W, "p")))
            .position(|paragraph| {
                paragraph.descendants().any(|node| {
                    node.has_tag_name((
                        "http://schemas.openxmlformats.org/drawingml/2006/picture",
                        "pic",
                    ))
                })
            })
    };
    let box_children = format!("<w:r>{}</w:r>", text_box(&t("box")));
    for (source_children, destination_children) in
        [(&box_children[..], ""), ("", &box_children[..])]
    {
        let seed = common::package(
            &format!(
                "<w:p><w:r>{}</w:r>{source_children}</w:p><w:p><w:r>{}</w:r>{destination_children}</w:p>",
                floating(1),
                t("destination"),
            ),
            &[("a.png", common::png())],
        );
        let mut session = common::Session::new(common::load(&seed));
        let destination = (1..session.document.paragraph_count())
            .find(|&index| session.document.is_body_paragraph_surface(index))
            .unwrap();
        let before = export(&session.document);
        let original_box = alternate_source(&before).unwrap();

        session.run(Box::new(
            TransformObjectCommand::new(
                FloatingObjectTarget {
                    paragraph_index: 0,
                    run_index: 0,
                    kind: FloatingObjectKind::Image,
                },
                FloatingObjectTransform {
                    x: 40.0,
                    y: 30.0,
                    width: 200.0,
                    height: 100.0,
                    rotation_deg: 0.0,
                },
            )
            .with_anchor_paragraph(destination),
        ));
        let after = export(&session.document);
        assert_eq!(
            alternate_source(&after).as_deref(),
            Some(original_box.as_str())
        );
        assert_eq!(picture_paragraph(&after), Some(1));

        session.undo();
        let restored = export(&session.document);
        assert_eq!(
            alternate_source(&restored).as_deref(),
            Some(original_box.as_str())
        );
        assert_eq!(picture_paragraph(&restored), Some(0));
        session.redo();
        assert_eq!(
            alternate_source(&export(&session.document)).as_deref(),
            Some(original_box.as_str())
        );
    }
}

/// A picture in both branches of an `mc:AlternateContent` block, the fallback
/// a DrawingML drawing too.
fn alternate_both() -> String {
    format!(
        r#"<mc:AlternateContent><mc:Choice Requires="wps">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        floating(1),
        floating(2)
    )
}

/// A block holding a drawing in both branches is one object at one offset:
/// after a move, typing before it leaves it after the text it followed.
#[test]
fn a_drawing_in_both_alternate_branches_keeps_its_offset() {
    let seed = common::package(
        &body(&[t("AB"), alternate_both(), t("CD")]),
        &[("a.png", common::png())],
    );
    let document = common::load(&seed);
    let run = &document.paragraph(0).unwrap().runs[0];
    assert_eq!(run.object_offsets(), [2]);
    let (mut session, _, _) = check_move(&seed, 0, &["AB|1CDEF"]);
    apply(&mut session, typing(1));
    assert_eq!(layout(&export(&session.document)), ["AxB|1CDEF"]);
}

/// Undoing a deletion before such a block in a run of its own text gives
/// the package back byte for byte.
#[test]
fn undoing_backspace_before_a_drawing_in_both_alternate_branches() {
    let seed = format!(
        "<w:p><w:r>{}</w:r><w:r>{}</w:r><w:r>{}</w:r><w:r>{}</w:r></w:p>",
        [t("AB"), alternate_both()].concat(),
        inline(3),
        t("CD"),
        t("EF")
    );
    check("backspace", &seed, backspace(1), gives(&["B|1<F>|2|3CDEF"]));
}

/// A floating wps text box (docPr 9) whose content is `inner`, with a VML
/// fallback text box.
fn text_box(inner: &str) -> String {
    let choice = format!(
        r#"<w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251670000" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="9" name="Text Box 9"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r>{inner}</w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing>"#
    );
    let fallback = format!(
        r##"<w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" id="tb9" type="#_x0000_t202" style="position:absolute;margin-left:0;margin-top:0;width:72pt;height:36pt;z-index:251670000"><v:textbox><w:txbxContent><w:p><w:r>{inner}</w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict>"##
    );
    format!(
        r#"<mc:AlternateContent><mc:Choice Requires="wps">{choice}</mc:Choice><mc:Fallback>{fallback}</mc:Fallback></mc:AlternateContent>"#
    )
}

#[test]
fn undo_restores_the_ordered_controls_of_a_mixed_drawing_run() {
    let symbol = r#"<w:sym w:font="Symbol" w:char="F041"/>"#;
    let rendered_break = "<w:lastRenderedPageBreak/>";
    for (control, command) in [
        (symbol, typing(1)),
        (symbol, backspace(1)),
        (rendered_break, backspace(1)),
        (rendered_break, bold(1, 3)),
    ] {
        let seed = body(&[t("AB"), control.into(), floating(1), t("CD")]);
        let mut session = common::Session::new(load(&seed));
        let before = export(&session.document);
        apply(&mut session, command.clone());
        let after = export(&session.document);
        session.undo();
        let restored = export(&session.document);
        assert_eq!(
            common::part(&restored, "word/document.xml"),
            common::part(&before, "word/document.xml"),
            "{control} {command}",
        );
        assert!(restored == before, "{control} {command}: original package");
        session.redo();
        assert!(
            export(&session.document) == after,
            "{control} {command}: redo"
        );
    }
}

#[test]
fn live_edits_keep_word_symbols_with_their_authored_font() {
    let symbol = r#"<w:sym w:font="Symbol" w:char="F041"/>"#;
    for (leading_text, command) in [
        ("AB", typing(1)),
        ("AB", backspace(1)),
        ("AB", bold(2, 5)),
        ("AB", enter(1)),
        ("Aı", upper(0, 6)),
    ] {
        let seed = body(&[t(leading_text), symbol.into(), floating(1), t("CD")]);
        let mut session = common::Session::new(load(&seed));
        let before = export(&session.document);
        apply(&mut session, command.clone());
        let after = export(&session.document);
        for bytes in [&after, &export(&common::load(&after))] {
            let xml = common::part(bytes, "word/document.xml");
            assert_eq!(xml.matches("<w:sym ").count(), 1, "{command}: {xml}");
            assert!(xml.contains(symbol), "{command}: {xml}");
        }
        session.undo();
        assert!(export(&session.document) == before, "{command}: undo");
        session.redo();
        assert!(export(&session.document) == after, "{command}: redo");
    }

    let seed = body(&[t("AB"), symbol.into(), floating(1), t("CD")]);
    let mut session = common::Session::new(load(&seed));
    apply(&mut session, replace(2, 5, "X"));
    let xml = common::part(&export(&session.document), "word/document.xml");
    assert!(!xml.contains("<w:sym "), "{xml}");
}
