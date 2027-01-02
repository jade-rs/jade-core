//! Where a recorded edit puts what is typed beside fields, note marks,
//! bookmarks and comments, step by step as a person edits.
//!
//! A paragraph is written in short: `{..}` a reference field, `~{..}` a page
//! number, `<..>` a link field, `(..)` a simple reference field, `[..]` a
//! link, `1` and `!1` the start and end of a bookmark, `/` and `\` those of a
//! comment with its mark, `^` a note mark, `«..»` a text box and `¶` the end of
//! a paragraph. What is recorded is in `⟨+..⟩` and `⟨-..⟩`, and `+` or `-` in front of a
//! paragraph says so of its end.

use super::*;
use crate::commands::insert_field::InsertFieldCommand;
use crate::commands::insert_manual_page_break::InsertManualPageBreakCommand;
use crate::commands::Command;
use jade_docx_headless_api::HeadlessFieldKind;

fn field_char(kind: &str) -> String {
    format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#)
}

fn field_start(code: &str) -> String {
    format!(
        r#"{}<w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r>{}"#,
        field_char("begin"),
        field_char("separate")
    )
}

/// The paragraphs that `short` says.
fn paragraphs(short: &str) -> String {
    let mut xml = String::from("<w:p>");
    let mut letters = short.chars().peekable();
    while let Some(letter) = letters.next() {
        xml.push_str(&match letter {
            '{' => field_start(r"REF there \h"),
            '~' => {
                assert_eq!(letters.next(), Some('{'));
                field_start("PAGE")
            }
            '<' => field_start(r#"HYPERLINK \l "there""#),
            '}' | '>' => field_char("end"),
            '(' => r#"<w:fldSimple w:instr=" REF there \h ">"#.into(),
            ')' => "</w:fldSimple>".into(),
            '[' => r#"<w:hyperlink w:anchor="there">"#.into(),
            ']' => "</w:hyperlink>".into(),
            '1' | '2' => format!(r#"<w:bookmarkStart w:id="{letter}" w:name="mark{letter}"/>"#),
            '!' => format!(r#"<w:bookmarkEnd w:id="{}"/>"#, letters.next().unwrap()),
            '/' => r#"<w:commentRangeStart w:id="0"/>"#.into(),
            '\\' => {
                r#"<w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>"#.into()
            }
            '^' => r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#.into(),
            '«' => {
                let content: String = letters.by_ref().take_while(|it| *it != '»').collect();
                text_box(9, &paragraphs(content.trim_end_matches('¶')))
            }
            '¶' => "</w:p><w:p>".into(),
            text => format!("<w:r><w:t>{text}</w:t></w:r>"),
        });
    }
    xml + "</w:p>"
}

/// `element` written in short.
fn write_short(element: &XmlElement, fields: &mut Vec<char>, short: &mut String) {
    let id = attribute(element, "w:id").unwrap_or_default();
    let mut end = "";
    match element.name.as_str() {
        "w:pPr" => return,
        "w:t" | "w:delText" => {
            for node in &element.children {
                if let XmlNode::Text(text) = node {
                    short.push_str(text);
                }
            }
            return;
        }
        "w:instrText" | "w:delInstrText" => {
            if let (Some(field), Some(XmlNode::Text(code))) =
                (fields.last_mut(), element.children.first())
            {
                *field = match code.split_whitespace().next() {
                    Some("HYPERLINK") => '<',
                    Some("PAGE") => '~',
                    _ => '{',
                };
            }
        }
        "w:fldChar" => match attribute(element, "w:fldCharType") {
            Some("begin") => fields.push('?'),
            Some("separate") => match fields.last() {
                Some('~') => short.push_str("~{"),
                Some(field) => short.push(*field),
                None => short.push_str("separate without begin"),
            },
            _ => short.push_str(match fields.pop() {
                Some('<') => ">",
                Some(_) => "}",
                None => "end without begin",
            }),
        },
        "w:fldSimple" => {
            let is_page = attribute(element, "w:instr").is_some_and(|code| code.contains("PAGE"));
            short.push_str(if is_page { "~{" } else { "(" });
            end = if is_page { "}" } else { ")" };
        }
        "w:hyperlink" => {
            short.push('[');
            end = "]";
        }
        "w:ins" | "w:del" => {
            let is_out = takes_out(element);
            short.push_str(if is_out { "⟨-" } else { "⟨+" });
            end = if is_out { "-⟩" } else { "+⟩" };
        }
        "w:bookmarkStart" => short.push_str(id),
        "w:bookmarkEnd" => short.push_str(&format!("!{id}")),
        "w:commentRangeStart" => short.push('/'),
        "w:commentRangeEnd" => short.push('\\'),
        "w:footnoteReference" => short.push('^'),
        "w:p" => {
            for mark in paragraph_mark(element).filter(|mark| is_revision(mark)) {
                short.push_str(if takes_out(mark) { "-" } else { "+" });
            }
            end = "¶";
        }
        "w:br" => short.push('⏎'),
        "w:txbxContent" => {
            short.push('«');
            end = "»";
        }
        _ => {}
    }
    elements(&element.children).for_each(|child| write_short(child, fields, short));
    short.push_str(end);
}

/// The document in short, up to the paragraph that [`whole_body`] puts behind
/// it. Text that is recorded in pieces is one here.
fn short(document: &WordDocument) -> String {
    let xml = &stories(document)[0].1;
    let mut short = String::new();
    let mut fields = Vec::new();
    write_short(xml.root(), &mut fields, &mut short);
    assert!(fields.is_empty(), "a field does not end: {short}");
    short
        .replace("+⟩⟨+", "")
        .replace("-⟩⟨-", "")
        .replace("+⟩", "⟩")
        .replace("-⟩", "⟩")
        .strip_suffix("¶the end¶")
        .unwrap()
        .to_string()
}

/// A document that is edited as a person does.
struct Editor {
    document: WordDocument,
    executor: CommandExecutor,
    selection: Option<SelectionRange>,
}

impl Editor {
    fn new(before: &str, recording: bool) -> Self {
        let bytes = commented_package(whole_body(&[&paragraphs(before)]));
        Self {
            document: open(&bytes, recording),
            executor: CommandExecutor::new(),
            selection: None,
        }
    }

    fn select(&mut self, start: (usize, usize), end: (usize, usize)) {
        let position = |(paragraph, offset)| TextPosition::new(paragraph, offset);
        self.selection = Some(SelectionRange::new(position(start), position(end)));
    }

    fn put_caret(&mut self, paragraph: usize, offset: usize) {
        self.select((paragraph, offset), (paragraph, offset));
    }

    /// Types over the selection.
    fn type_text(&mut self, text: &str) {
        let (start, end) = self.selection.unwrap().normalized();
        let replacement = serde_json::from_value(json!({
            "type": "replace_range",
            "start_paragraph": start.paragraph,
            "start_offset": start.offset,
            "end_paragraph": end.paragraph,
            "end_offset": end.offset,
            "text": text,
        }))
        .unwrap();
        self.selection = crate::headless_api::apply_headless_text_replacement(
            &mut self.document,
            &mut self.executor,
            self.selection,
            &replacement,
        )
        .unwrap();
    }

    /// Pastes lines of plain text at the caret.
    fn paste(&mut self, text: &str) {
        let caret = self.selection.unwrap().focus;
        let commands = crate::headless_api::plain_text_paste_commands(caret, text);
        self.selection = crate::headless_api::apply_headless_commands_with_executor_to_document(
            &mut self.document,
            &mut self.executor,
            self.selection,
            &HeadlessEditRequest { commands },
        )
        .unwrap();
    }

    fn press_enter(&mut self) {
        self.selection = crate::headless_api::break_paragraph_at_selection(
            &mut self.document,
            &mut self.executor,
            self.selection.unwrap(),
            1,
        )
        .unwrap();
    }

    fn run(&mut self, command: impl Command + 'static) {
        let mut context = CommandContext::new(&mut self.document, &mut self.selection);
        self.executor
            .execute(Box::new(command), &mut context)
            .unwrap();
    }

    fn insert_field(&mut self, kind: HeadlessFieldKind, shown: &str) {
        self.run(InsertFieldCommand::new(
            self.selection.unwrap(),
            kind,
            shown.into(),
        ));
    }

    fn insert_link(&mut self, text: &str) {
        self.run(InsertHyperlinkCommand::new(
            self.selection.unwrap(),
            Some(text.into()),
            "https://example.com/".into(),
            None,
        ));
    }
}

/// Makes `edit` in `before` recorded, which must give `recorded`; all of it
/// rejected must give `before` and all of it accepted `accepted`.
fn check(before: &str, edit: impl Fn(&mut Editor), recorded: &str, accepted: &str) {
    let mut editor = Editor::new(before, true);
    edit(&mut editor);
    assert_eq!(short(&editor.document), recorded, "recorded in {before}");
    let decided = |name| short(&decided(&editor.document, name).unwrap());
    assert_eq!(decided("reject_revisions"), before, "rejected");
    assert_eq!(decided("accept_revisions"), accepted, "accepted");
}

/// Typing behind a page number or date that was just put in went in front of
/// it: the caret was in front of the field that recording had written.
#[test]
fn typing_goes_on_behind_a_field_that_was_just_recorded() {
    for (before, at, recorded, accepted) in [
        ("甲乙", 6, "甲乙⟨+~{1}丙丁⟩", "甲乙~{1}丙丁"),
        ("甲乙", 3, "甲⟨+~{1}丙丁⟩乙", "甲~{1}丙丁乙"),
        ("甲乙", 0, "⟨+~{1}丙丁⟩甲乙", "~{1}丙丁甲乙"),
        ("甲^乙", 4, "甲^⟨+~{1}丙丁⟩乙", "甲^~{1}丙丁乙"),
    ] {
        let edit = |editor: &mut Editor| {
            editor.put_caret(0, at);
            editor.insert_field(HeadlessFieldKind::Page, "1");
            editor.type_text("丙");
            editor.type_text("丁");
        };
        check(before, edit, recorded, accepted);
    }
    // Two of them, one behind the other.
    let edit = |editor: &mut Editor| {
        editor.put_caret(0, 3);
        editor.insert_field(HeadlessFieldKind::Page, "1");
        editor.insert_field(HeadlessFieldKind::Page, "2");
        editor.type_text("丙");
    };
    check("甲乙", edit, "甲⟨+~{1}~{2}丙⟩乙", "甲~{1}~{2}丙乙");
}

/// A comment around a note mark or a field got the text typed in front of it,
/// or had its start put behind what it is about. The next Enter then left its
/// end in the first paragraph, and rejecting all found nothing in it.
#[test]
fn a_comment_stays_around_what_it_is_about_when_text_goes_in_front() {
    for (before, recorded, accepted) in [
        ("甲乙/^\\", "+甲乙⟨+丙⟩¶/^\\", "甲乙丙¶/^\\"),
        ("甲乙/^\\丁", "+甲乙⟨+丙⟩¶/^\\丁", "甲乙丙¶/^\\丁"),
        ("甲乙/{戊}\\", "+甲乙⟨+丙⟩¶/{戊}\\", "甲乙丙¶/{戊}\\"),
        ("甲乙/~{1}\\", "+甲乙⟨+丙⟩¶/~{1}\\", "甲乙丙¶/~{1}\\"),
    ] {
        let edit = |editor: &mut Editor| {
            editor.put_caret(0, 6);
            editor.type_text("丙");
            editor.press_enter();
        };
        check(before, edit, recorded, accepted);
    }
}

/// Recorded text went behind the start of a bookmark it was typed in front of.
/// Where only a field's edge was in the bookmark, rejecting all then took the
/// bookmark out as one that the edit had emptied.
#[test]
fn a_bookmark_starts_where_it_did_when_text_goes_in_front() {
    for (before, end, recorded, accepted) in [
        ("甲1乙!1丙", 3, "甲⟨+新⟩1乙!1丙", "甲新1乙!1丙"),
        ("甲1^!1丙", 3, "甲⟨+新⟩1^!1丙", "甲新1^!1丙"),
        ("甲1{乙}!1丙", 3, "甲⟨+新⟩1{乙}!1丙", "甲新1{乙}!1丙"),
        (
            "甲12乙!2丁!1丙",
            3,
            "甲⟨+新⟩12乙!2丁!1丙",
            "甲新12乙!2丁!1丙",
        ),
        ("甲1乙!1丙", 0, "⟨-甲⟩⟨+新⟩1乙!1丙", "新1乙!1丙"),
        ("甲1(!1乙丙)丁", 0, "⟨-甲⟩⟨+新⟩1(!1乙丙)丁", "新1(!1乙丙)丁"),
        ("甲1{!1乙丙}丁", 0, "⟨-甲⟩⟨+新⟩1{!1乙丙}丁", "新1{!1乙丙}丁"),
    ] {
        let edit = |editor: &mut Editor| {
            editor.select((0, end), (0, 3));
            editor.type_text("新");
        };
        check(before, edit, recorded, accepted);
    }
    // One around the end of a field only.
    let edit = |editor: &mut Editor| {
        editor.select((0, 0), (0, 6));
        editor.type_text("新");
    };
    let recorded = "⟨-甲⟩⟨+新⟩{⟨-乙⟩丁1}!1己";
    check("甲{乙丁1}!1己", edit, recorded, "新{丁1}!1己");
}

/// A link put in front of a page number wrote the number anew as a field in
/// the field it was in.
#[test]
fn a_link_in_front_of_a_recorded_page_number_leaves_it_one_field() {
    let edit = |editor: &mut Editor| {
        editor.put_caret(0, 6);
        editor.insert_field(HeadlessFieldKind::Page, "1");
        editor.put_caret(0, 3);
        editor.insert_link("丙");
    };
    check("甲乙", edit, "甲[⟨+丙⟩]乙⟨+~{1}⟩", "甲[丙]乙~{1}");
}

/// The code of a field in the result of another counted as text of that
/// result. A recorded deletion that ended in the inner field took its begin
/// or its end alone, and accepting it left a field that is not whole.
#[test]
fn a_recorded_deletion_takes_a_field_in_a_link_whole_or_leaves_it() {
    let link = "甲<乙{丁戊}丙>己";
    for (before, selected, recorded, accepted) in [
        (link, 3..9, "甲<⟨-乙⟩{⟨-丁⟩戊}丙>己", "甲<{戊}丙>己"),
        (link, 6..12, "甲<乙⟨-{丁戊}⟩丙>己", "甲<乙丙>己"),
        (link, 6..15, "甲<乙⟨-{丁戊}丙⟩>己", "甲<乙>己"),
        (link, 0..9, "⟨-甲⟩<⟨-乙⟩{⟨-丁⟩戊}丙>己", "<{戊}丙>己"),
        (link, 9..18, "甲<乙{丁⟨-戊⟩}⟨-丙⟩>⟨-己⟩", "甲<乙{丁}>"),
        ("甲<{丁戊}>己", 3..9, "甲⟨-<{丁戊}>⟩己", "甲己"),
        ("甲<乙{丁戊}>己", 6..12, "甲<乙⟨-{丁戊}⟩>己", "甲<乙>己"),
    ] {
        let edit = |editor: &mut Editor| {
            editor.select((0, selected.start), (0, selected.end));
            editor.type_text("");
        };
        check(before, edit, recorded, accepted);
    }
    let edit = |editor: &mut Editor| {
        editor.select((0, 3), (0, 9));
        editor.type_text("新");
    };
    let recorded = "甲<⟨-乙⟩⟨+新⟩{⟨-丁⟩戊}丙>己";
    check(link, edit, recorded, "甲<新{戊}丙>己");
}

/// The struck text is still in the result, and what was typed behind it went
/// into the result too, where the next update of the field took it away.
#[test]
fn typing_after_a_recorded_deletion_into_a_field_stays_outside_the_field() {
    for (selected, typed, typed_accepted, broken, broken_accepted) in [
        (
            0..6,
            "⟨-甲⟩⟨+新⟩{⟨-乙⟩丙}丁",
            "新{丙}丁",
            "+⟨-甲⟩¶⟨+新⟩{⟨-乙⟩丙}丁",
            "¶新{丙}丁",
        ),
        (
            3..6,
            "甲⟨+新⟩{⟨-乙⟩丙}丁",
            "甲新{丙}丁",
            "+甲¶⟨+新⟩{⟨-乙⟩丙}丁",
            "甲¶新{丙}丁",
        ),
        (
            6..12,
            "甲{乙⟨-丙⟩}⟨-丁⟩⟨+新⟩",
            "甲{乙}新",
            "+甲{乙⟨-丙⟩}⟨-丁⟩¶⟨+新⟩",
            "甲{乙}¶新",
        ),
    ] {
        let select = |editor: &mut Editor| {
            editor.select((0, selected.start), (0, selected.end));
        };
        let edit = |editor: &mut Editor| {
            select(editor);
            editor.type_text("");
            editor.type_text("新");
        };
        check("甲{乙丙}丁", edit, typed, typed_accepted);
        let edit = |editor: &mut Editor| {
            select(editor);
            editor.press_enter();
            editor.type_text("新");
        };
        check("甲{乙丙}丁", edit, broken, broken_accepted);
    }
}

/// The paragraphs of a text box are listed in front of the one that a line
/// break behind it makes, and the lines are not for them.
#[test]
fn the_lines_of_a_paste_stay_out_of_a_text_box_beside_them() {
    for (caret, recorded, accepted) in [
        (3, "+甲⟨+一⟩¶+⟨+二⟩¶⟨+三⟩«枠¶»乙", "甲一¶二¶三«枠¶»乙"),
        (6, "+甲«枠¶»⟨+一⟩¶+⟨+二⟩¶⟨+三⟩乙", "甲«枠¶»一¶二¶三乙"),
        (9, "+甲«枠¶»乙⟨+一⟩¶+⟨+二⟩¶⟨+三⟩", "甲«枠¶»乙一¶二¶三"),
    ] {
        let edit = |editor: &mut Editor| {
            editor.put_caret(0, caret);
            editor.paste("一\n二\n三");
        };
        check("甲«枠¶»乙", edit, recorded, accepted);
        let mut unrecorded = Editor::new("甲«枠¶»乙", false);
        edit(&mut unrecorded);
        assert_eq!(short(&unrecorded.document), accepted);
    }
}

/// The struck box is still in the paragraph when its text is replaced.
#[test]
fn a_paste_over_a_paragraph_with_a_text_box_can_be_reviewed() {
    let edit = |editor: &mut Editor| {
        editor.select((0, 0), (0, 9));
        editor.type_text("");
        editor.paste("一\n二");
    };
    let recorded = "+⟨-甲«枠¶»乙⟩⟨+一⟩¶⟨+二⟩";
    check("甲«枠¶»乙", edit, recorded, "一¶二");
}

/// Deleting a note writes the text boxes beside it anew. The box was not told
/// for the one that was there, and stood in the paragraph twice.
#[test]
fn a_recorded_note_deletion_leaves_the_text_box_beside_it() {
    let edit = |editor: &mut Editor| {
        let command = json!({ "type": "delete_footnote", "footnote_id": "1" });
        apply(&mut editor.document, &command).unwrap();
    };
    check("甲^«枠¶»乙", edit, "甲⟨-^⟩«枠¶»乙", "甲«枠¶»乙");
}

fn drawing_ids<'a>(element: &'a XmlElement, ids: &mut Vec<&'a str>) {
    if element.name == "wp:docPr" {
        ids.extend(attribute(element, "id"));
    }
    elements(&element.children).for_each(|child| drawing_ids(child, ids));
}

/// A drawing that is taken out and put in again is there twice, and no two
/// drawings have one id. The one taken out keeps its own.
#[test]
fn a_drawing_that_is_put_in_again_has_an_id_of_its_own() {
    let drawing = text_box(7, "<w:p/>");
    let story = |rows: &str| {
        DocxXmlDocument::parse(&format!("<w:body>{rows}{}</w:body>", text_box(8, ""))).unwrap()
    };
    let row = |mark: &str| {
        format!(r#"<w:tr><w:trPr>{mark}</w:trPr><w:tc><w:p>{drawing}</w:p></w:tc></w:tr>"#)
    };
    let before = story(&row(""));
    for recorded in [
        [row(r#"<w:ins w:id="1"/>"#), row(r#"<w:del w:id="2"/>"#)].concat(),
        format!("<w:p><w:ins>{drawing}</w:ins><w:del>{drawing}</w:del></w:p>"),
    ] {
        let mut story = story(&recorded).root().clone();
        renumber_copied_drawings(&mut story, before.root());
        let mut ids = Vec::new();
        drawing_ids(&story, &mut ids);
        assert_eq!(ids, ["9", "7", "8"], "{recorded}");
    }
}

/// The plain edit puts what it types into both comments, the start of the
/// second in front of the end of the first. Rejecting left it there, and the
/// second comment was on the object that was between the two.
#[test]
fn comments_that_were_apart_are_apart_after_a_field_over_both_is_rejected() {
    let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
    if crate::field_command("insert_field_code", nowhere).is_none() {
        return;
    }
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let paragraph = [
        commented(0, &run("first")),
        text_box(1, "<w:p/>"),
        commented(1, &run("second")),
    ];
    let bytes = commented_package(whole_body(&[&format!("<w:p>{}</w:p>", paragraph.concat())]));
    let mut document = open(&bytes, true);
    let before = places(&document);
    let end = "firstsecond".len() + 3;
    let command = json!({ "type": "insert_field_code", "start_paragraph": 0, "start_offset": 0, "end_paragraph": 0, "end_offset": end });
    apply(&mut document, &command).unwrap();
    let rejected = decided(&document, "reject_revisions").unwrap();
    assert_eq!(places(&rejected), before);
}

/// A selection from an empty paragraph over all the text of a comment leaves
/// the comment with nothing in it. Its start went behind what was put in, and
/// with that behind its end.
#[test]
fn a_comment_starts_in_front_of_its_end_when_its_text_is_replaced() {
    let commented = commented(0, "<w:r><w:t>first</w:t></w:r>");
    let bytes = commented_package(whole_body(&["<w:p/>", &format!("<w:p>{commented}</w:p>")]));
    for recording in [false, true] {
        for kind in ["insert_field_code", "replace_range"] {
            let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
            if kind != "replace_range" && crate::field_command(kind, nowhere).is_none() {
                continue;
            }
            let command = json!({ "type": kind, "text": "X", "start_paragraph": 0, "start_offset": 0, "end_paragraph": 1, "end_offset": 5 });
            let mut document = open(&bytes, recording);
            apply(&mut document, &command).unwrap();
            let places = places(&document);
            let [opens, closes] = ["RangeStart", "RangeEnd"].map(|name| places.find(name).unwrap());
            assert!(opens < closes, "{kind}, recording {recording}: {places}");
        }
    }
}

/// The ends of the bookmark went behind the comment with what was put in, and
/// the comment was on nothing after a rejection.
#[test]
fn a_comment_behind_a_bookmark_keeps_its_text_when_a_field_over_both_is_rejected() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let bookmark = format!(
        r#"<w:bookmarkStart w:id="7" w:name="Mark"/>{}<w:bookmarkEnd w:id="7"/>"#,
        run("bc")
    );
    let paragraph = [run("a"), bookmark, commented(0, &run("de"))].concat();
    let bytes = commented_package(whole_body(&[&format!("<w:p>{paragraph}</w:p>")]));
    let in_order = |document: &WordDocument, pieces: &[&str]| {
        let xml = stories(document)[0].1.to_string().unwrap();
        let places = pieces.iter().map(|piece| xml.find(piece).expect(piece));
        assert!(places.is_sorted(), "{pieces:?} in {xml}");
    };
    // The part of the bookmark that is taken out is a run of its own.
    for (start, taken) in [(1, ">bc<"), (2, ">c<")] {
        let mut document = open(&bytes, true);
        let command = json!({ "type": "insert_date_time_field", "format": "yyyy", "cached_text": "2026", "time": false, "start_paragraph": 0, "start_offset": start, "end_paragraph": 0, "end_offset": 5 });
        apply(&mut document, &command).unwrap();
        let rejected = decided(&document, "reject_revisions").unwrap();
        in_order(
            &rejected,
            &["<w:bookmarkStart", taken, "<w:bookmarkEnd", ">de<"],
        );
        in_order(
            &rejected,
            &[taken, "<w:commentRangeStart", ">de<", "<w:commentRangeEnd"],
        );
        in_order(
            &decided(&document, "accept_revisions").unwrap(),
            &["<w:commentRangeStart", ">2026<", "<w:commentRangeEnd"],
        );
    }
}

/// A box went with the text around it before the paragraph ends recorded in it
/// were decided, or its run moved: the decision looked for them where the box
/// had been, and was refused.
#[test]
fn a_decision_takes_a_text_box_with_the_paragraph_ends_recorded_in_it() {
    let enter_in_box = |editor: &mut Editor, paragraph| {
        editor.put_caret(paragraph, 3);
        editor.press_enter();
    };
    let delete = |editor: &mut Editor, from, to| {
        editor.select((0, from), (0, to));
        editor.type_text("");
    };
    let whole = |editor: &mut Editor| {
        enter_in_box(editor, 1);
        delete(editor, 0, 9);
    };
    let recorded = "⟨-甲«+枠¶内¶»乙⟩";
    check("甲«枠内¶»乙", whole, recorded, "");
    let in_front = |editor: &mut Editor| {
        enter_in_box(editor, 1);
        delete(editor, 0, 3);
    };
    let recorded = "⟨-甲⟩«+枠¶内¶»乙";
    check("甲«枠内¶»乙", in_front, recorded, "«枠¶内¶»乙");
    let one_of_two = |editor: &mut Editor| {
        enter_in_box(editor, 2);
        enter_in_box(editor, 1);
        delete(editor, 0, 9);
    };
    let recorded = "⟨-甲«+枠¶内¶»乙⟩«+一¶二¶»丙";
    let accepted = "«一¶二¶»丙";
    check("甲«枠内¶»乙«一二¶»丙", one_of_two, recorded, accepted);
}

/// A page break over a selection split the paragraph behind the text that was
/// recorded as deleted, and accepting that left an empty paragraph in front of
/// the break.
#[test]
fn a_recorded_page_break_over_a_selection_accepts_as_one_that_is_not_recorded() {
    for (before, start, end) in [
        ("甲乙¶丙丁", (0, 0), (1, 3)),
        ("甲乙¶丙丁", (0, 0), (0, 3)),
        ("甲乙¶丙丁", (0, 0), (0, 6)),
        ("甲乙¶丙丁", (0, 3), (1, 3)),
        // The text of the note is paragraph 1.
        ("甲^乙¶丙丁", (0, 0), (2, 3)),
        ("甲^乙¶丙丁", (0, 4), (0, 7)),
        ("^甲乙¶丙丁", (0, 1), (2, 3)),
        ("^甲乙¶丙丁", (0, 0), (0, 0)),
    ] {
        let edited = |recording| {
            let mut editor = Editor::new(before, recording);
            editor.document.ensure_roundtrip_xml().unwrap();
            editor.select(start, end);
            let range = editor.selection.unwrap();
            editor.run(InsertManualPageBreakCommand::new(range));
            editor.document
        };
        let recorded = edited(true);
        let decided = |name| short(&decided(&recorded, name).unwrap());
        let place = format!("{before} {start:?}..{end:?}: {}", short(&recorded));
        assert_eq!(
            decided("accept_revisions"),
            short(&edited(false)),
            "{place}"
        );
        assert_eq!(decided("reject_revisions"), before, "{place}");
        if start == end {
            let ends = |short: &str| short.matches('¶').count();
            assert_eq!(
                ends(&decided("accept_revisions")),
                ends(before) + 1,
                "{place}"
            );
        }
    }
}

/// A field without a result has no text to be selected by, and stood beside a
/// note mark when the text around it was replaced: rejecting that left it out.
#[test]
fn a_replacement_beside_a_note_and_an_empty_field_gives_both_back() {
    let mut faults = Vec::new();
    for before in [
        "甲^~{}乙",
        "甲~{}^乙",
        "^~{}乙",
        "~{}^乙",
        "甲^~{}",
        "甲~{}^",
        "^~{}",
        "~{}^",
        "甲~{}乙",
        "~{}乙",
        "甲~{}",
        "甲^{}乙",
        "甲{}^乙",
        "甲^~{}^乙",
        "甲~{}^~{}乙",
    ] {
        let editor = Editor::new(before, true);
        let length = editor.document.rendered_paragraph_len(0);
        let places: Vec<usize> = (0..=length)
            .filter(|at| {
                let mut shown = Vec::new();
                let mut offset = 0;
                shown.push(0);
                for letter in before.chars() {
                    offset += match letter {
                        '甲' | '乙' => 3,
                        '^' => 1,
                        _ => continue,
                    };
                    shown.push(offset);
                }
                shown.contains(at)
            })
            .collect();
        for &start in &places {
            for &end in places.iter().filter(|end| **end >= start) {
                for text in ["字", ""] {
                    if start == end && text.is_empty() {
                        continue;
                    }
                    let result = std::panic::catch_unwind(|| {
                        let mut editor = Editor::new(before, true);
                        editor.select((0, start), (0, end));
                        editor.type_text(text);
                        let recorded = short(&editor.document);
                        let back = decided(&editor.document, "reject_revisions").unwrap();
                        (recorded, short(&back))
                    });
                    if !matches!(&result, Ok((_, back)) if back == before) {
                        faults.push(format!("{before} {start}..{end} {text}: {result:?}"));
                    }
                }
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// Text put in place of a selection that went on behind a comment moved the
/// end of the comment behind that text: rejecting left it there, and what
/// followed the comment was in it.
#[test]
fn a_comment_ends_where_it_did_when_a_replacement_is_rejected() {
    let mut faults = Vec::new();
    for before in [
        "/甲乙\\丙",
        "/甲乙\\^丙",
        "/甲乙\\{丙}丁",
        "/甲乙\\{丙}",
        "/甲乙\\^",
        "丁/甲乙\\{丙}",
        "丁/甲乙\\^戊",
        "/甲\\^乙^",
    ] {
        let mut places = vec![0];
        for letter in before.chars() {
            let width = match letter {
                '一'..='龥' => 3,
                '^' => 1,
                _ => continue,
            };
            places.push(places.last().unwrap() + width);
        }
        for &start in &places {
            for &end in places.iter().filter(|end| **end > start) {
                for text in ["字", ""] {
                    let result = std::panic::catch_unwind(|| {
                        let mut editor = Editor::new(before, true);
                        editor.select((0, start), (0, end));
                        editor.type_text(text);
                        let back = decided(&editor.document, "reject_revisions").unwrap();
                        (short(&editor.document), short(&back))
                    });
                    if !matches!(&result, Ok((_, back)) if back == before) {
                        faults.push(format!("{before} {start}..{end} {text}: {result:?}"));
                    }
                }
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// A field over a selection that began in front of a bookmark and ended in
/// another paragraph left the bookmark without its text when it was rejected.
#[test]
fn a_bookmark_keeps_its_text_when_a_field_over_it_is_rejected() {
    // Where one ends and a comment begins at the same place, either is first.
    let at_places = |short: &str| short.replace("/!1", "!1/");
    let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
    let has_codes = crate::field_command("insert_field_code", nowhere).is_some();
    let mut faults = Vec::new();
    for before in [
        "甲1乙!1丙¶丁戊",
        "1甲乙!1丙¶丁戊",
        "甲乙¶1丙!1丁戊",
        "甲1乙!1¶丙丁",
        "甲1乙!1丙",
        "甲1乙¶丙!1丁",
        "甲1乙!12丙!2¶丁戊",
        "甲1乙!1/丙丁\\¶戊己",
        "甲1乙!1/丙\\丁¶戊己",
        "甲/乙\\1丙!1¶戊己",
        "甲乙¶丙丁戊1己庚!1¶辛",
        "甲乙¶丙1丁!1戊己庚辛¶壬癸子",
    ] {
        let lengths: Vec<usize> = (before.split('¶'))
            .map(|paragraph| paragraph.matches(|it| it > '\u{3000}').count())
            .collect();
        let places: Vec<(usize, usize)> = (lengths.iter().enumerate())
            .flat_map(|(at, length)| (0..=*length).map(move |letters| (at, letters * 3)))
            .collect();
        for (at, &start) in places.iter().enumerate() {
            for &end in &places[at + 1..] {
                for kind in ["field", "code", "text", "link"] {
                    let result = std::panic::catch_unwind(|| {
                        let mut editor = Editor::new(before, true);
                        editor.select(start, end);
                        match kind {
                            "field" => editor.insert_field(HeadlessFieldKind::Page, "1"),
                            "code" if has_codes => {
                                let command = json!({ "type": "insert_field_code", "start_paragraph": start.0, "start_offset": start.1, "end_paragraph": end.0, "end_offset": end.1 });
                                apply(&mut editor.document, &command).unwrap();
                            }
                            "text" => editor.type_text("字"),
                            _ if start.0 == end.0 => editor.insert_link("字"),
                            _ => return (before.to_string(), before.to_string()),
                        }
                        let back = decided(&editor.document, "reject_revisions").unwrap();
                        (short(&editor.document), short(&back))
                    });
                    if !matches!(&result, Ok((_, back)) if at_places(back) == before) {
                        faults.push(format!("{before} {start:?}..{end:?} {kind}: {result:?}"));
                    }
                }
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// The rest of the paragraph shares too little with what it was, and was put in
/// as a new one with the bookmark: the one given back had none.
#[test]
fn a_paragraph_that_keeps_its_bookmark_is_edited_and_not_replaced() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let bookmark = format!(
        r#"<w:bookmarkStart w:id="7" w:name="Mark"/>{}<w:bookmarkEnd w:id="7"/>"#,
        run("three")
    );
    let paragraph = [run("onetwo"), bookmark, run("four")];
    let table = "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol/></w:tblGrid><w:tr><w:tc><w:tcPr/><w:p/></w:tc></w:tr></w:tbl>";
    let paragraph = format!("<w:p>{}</w:p>", paragraph.concat());
    let bytes = commented_package(whole_body(&[table, &paragraph]));
    let mut document = open(&bytes, true);
    let command = json!({ "type": "insert_date_time_field", "format": "yyyy", "cached_text": "2026", "time": false, "start_paragraph": 0, "start_offset": 0, "end_paragraph": 1, "end_offset": "onetwothree".len() });
    apply(&mut document, &command).unwrap();
    let rejected = decided(&document, "reject_revisions").unwrap();
    let xml = stories(&rejected)[0].1.to_string().unwrap();
    let pieces = [
        ">onetwo<",
        "<w:bookmarkStart",
        ">three<",
        "<w:bookmarkEnd",
        ">four<",
    ];
    let places = pieces.map(|piece| {
        xml.find(piece)
            .unwrap_or_else(|| panic!("{piece} in {xml}"))
    });
    assert!(places.is_sorted(), "{xml}");
}
