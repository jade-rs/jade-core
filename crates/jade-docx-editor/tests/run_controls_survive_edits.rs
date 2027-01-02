//! What a tab or a break says beside being one, where a position tab aligns
//! and which side a break clears, outlives every edit inside its run: in the
//! file, with the edit recorded and then accepted, and in the document open.

use jade_docx_editor::commands::hyperlink::InsertHyperlinkCommand;
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::{RevisionSession, WordDocument};
use jade_docx_headless_api::HeadlessEditRequest;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use serde_json::{json, Value};

mod common;
use common::Session;

const TAB: &str = r#"<w:ptab w:relativeTo="margin" w:alignment="right" w:leader="dot"/>"#;
const CLEAR: &str = r#"<w:br w:type="textWrapping" w:clear="all"/>"#;

/// The run's text, with `→` for the position tab and `↵` for the break.
const TEXT: &str = "one→two↵three";

fn open(recording: bool) -> Session {
    let run = TEXT
        .replace('→', &format!("</w:t>{TAB}<w:t>"))
        .replace('↵', &format!("</w:t>{CLEAR}<w:t>"));
    let mut session = Session::open(&format!("<w:p><w:r><w:t>{run}</w:t></w:r></w:p>"), &[]);
    if recording {
        session.document.set_revision_session(Some(RevisionSession {
            author: Some("Reviewer".into()),
            date: Some("2026-01-01T00:00:00Z".into()),
            date_utc: None,
        }));
    }
    session
}

fn apply(session: &mut Session, command: Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": [command] })).expect("request");
    session.selection = apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection.take(),
        &request,
    )
    .unwrap_or_else(|error| panic!("{command}: {error:?}"));
}

/// The text the file shows in the body's paragraphs, what a recorded deletion
/// takes out left out, and the two controls as [`TEXT`] has them.
fn shown(xml: &str) -> String {
    let body = &xml[xml.find("<w:body>").unwrap()..];
    let mut out = String::new();
    let mut skipped: Option<&str> = None;
    for piece in body.split('<').skip(1) {
        let (tag, text) = piece.split_once('>').unwrap();
        let name = tag.split([' ', '/']).next().unwrap();
        if let Some(end) = skipped {
            if tag.strip_prefix('/') == Some(end) {
                skipped = None;
            }
            continue;
        }
        match name {
            "w:del" | "w:rt" | "w:tabs" if !tag.ends_with('/') => skipped = Some(name),
            "w:t" if !tag.ends_with('/') => out.push_str(text),
            "w:tab" => out.push('\t'),
            "w:ptab" => {
                assert_eq!(format!("<{tag}>"), TAB);
                out.push('→');
            }
            "w:br" if tag.contains("w:clear") => {
                assert_eq!(format!("<{tag}>"), CLEAR);
                out.push('↵');
            }
            "w:br" => out.push('\n'),
            _ if matches!(tag, "/w:p" | "w:p/") => out.push('¶'),
            _ => {}
        }
    }
    out
}

/// What the layout reads of the paragraphs' position tabs and clearing breaks.
fn laid_out(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .filter_map(|index| document.paragraph(index))
        .map(|paragraph| {
            let tabs = (paragraph.properties.as_ref())
                .and_then(|properties| properties.positional_tabs.clone())
                .unwrap_or_default();
            let mut breaks = Vec::new();
            let mut start = 0;
            for run in &paragraph.runs {
                for (offset, _) in run.text.match_indices('\n') {
                    breaks.push((start + offset, run.break_clear_at(offset)));
                }
                // A date's result is text once put in and aside once read.
                start += run.saved_result().len();
            }
            format!("{tabs:?} {breaks:?}")
        })
        .collect()
}

/// Makes the edit in the run, and checks the text shown after it, once it is
/// undone and redone, and when what was recorded is accepted.
fn check(what: &str, expected: &str, edit: impl Fn(&mut Session)) {
    for recording in [false, true] {
        let what = format!("{what}, recording {recording}");
        let mut session = open(recording);
        edit(&mut session);
        let edited = session.xml();
        assert_eq!(shown(&edited), expected, "{what}\n{edited}");
        let reopened = session.reopened();
        assert_eq!(
            laid_out(&session.document),
            laid_out(&reopened),
            "{what}: the open document lays out as the saved one"
        );
        session.undo();
        assert_eq!(shown(&session.xml()), format!("{TEXT}¶"), "{what}, undone");
        session.redo();
        assert_eq!(session.xml(), edited, "{what}, redone");
        apply(&mut session, json!({ "type": "accept_revisions" }));
        let accepted = session.xml();
        assert!(!accepted.contains("<w:ins "), "{what}\n{accepted}");
        assert_eq!(shown(&accepted), expected, "{what}, accepted\n{accepted}");
    }
}

/// [`TEXT`] with `text` instead of the characters from `start` to `end`.
fn with_text(start: usize, end: usize, text: &str) -> String {
    let characters: Vec<char> = TEXT.chars().collect();
    let part = |range: &[char]| range.iter().collect::<String>();
    format!(
        "{}{text}{}¶",
        part(&characters[..start]),
        part(&characters[end..])
    )
}

/// Before, beside, between and after the controls.
const CARETS: [usize; 9] = [0, 2, 3, 4, 5, 7, 8, 10, 13];

#[test]
fn inserting_a_field_keeps_them() {
    for at in CARETS {
        for kind in ["page", "date"] {
            check(
                &format!("{kind} at {at}"),
                &with_text(at, at, "9"),
                |session| {
                    apply(
                        session,
                        json!({ "type": "insert_field", "kind": kind, "cached_text": "9",
                        "start_paragraph": 0, "start_offset": at, "end_paragraph": 0, "end_offset": at }),
                    );
                },
            );
        }
    }
}

#[test]
fn typing_keeps_them_and_takes_none_of_them() {
    for at in CARETS {
        for text in ["x", "t", "\t", "\n"] {
            check(
                &format!("{text:?} at {at}"),
                &with_text(at, at, text),
                |session| {
                    apply(
                        session,
                        json!({ "type": "insert_text", "paragraph": 0, "offset": at, "text": text }),
                    );
                },
            );
        }
    }
}

#[test]
fn a_paragraph_break_keeps_them() {
    for at in CARETS {
        check(
            &format!("Enter at {at}"),
            &with_text(at, at, "¶"),
            |session| {
                apply(
                    session,
                    json!({ "type": "insert_paragraph_break", "paragraph": 0, "offset": at, "count": 1 }),
                );
            },
        );
    }
}

#[test]
fn a_note_keeps_them() {
    for at in CARETS {
        for kind in ["insert_footnote", "insert_endnote"] {
            check(
                &format!("{kind} at {at}"),
                &with_text(at, at, ""),
                |session| {
                    apply(
                        session,
                        json!({ "type": kind, "paragraph": 0, "offset": at, "text": "note" }),
                    );
                },
            );
        }
    }
}

#[test]
fn a_link_a_ruby_and_a_format_keep_them() {
    for (start, end) in [
        (0, 2),
        (1, 3),
        (1, 5),
        (4, 7),
        (5, 6),
        (8, 10),
        (9, 13),
        (0, 13),
    ] {
        let same = with_text(0, 0, "");
        check(&format!("link {start}..{end}"), &same, |session| {
            session.run(Box::new(InsertHyperlinkCommand::new(
                SelectionRange::new(TextPosition::new(0, start), TextPosition::new(0, end)),
                None,
                "https://example.com/".into(),
                None,
            )));
        });
        check(&format!("bold {start}..{end}"), &same, |session| {
            apply(
                session,
                json!({ "type": "apply_bold", "enabled": true,
                    "start_paragraph": 0, "start_offset": start, "end_paragraph": 0, "end_offset": end }),
            );
        });
        check(&format!("ruby {start}..{end}"), &same, |session| {
            apply(
                session,
                json!({ "type": "set_ruby", "paragraph": 0, "start_offset": start, "end_offset": end,
                    "ruby": { "text": "r" } }),
            );
        });
        check(
            &format!("replace {start}..{end}"),
            &with_text(start, end, "x"),
            |session| {
                apply(
                    session,
                    json!({ "type": "replace_range", "text": "x",
                        "start_paragraph": 0, "start_offset": start, "end_paragraph": 0, "end_offset": end }),
                );
            },
        );
    }
}

/// An edit after one: the first has split the run already.
#[test]
fn a_second_edit_keeps_them() {
    for recording in [false, true] {
        let mut session = open(recording);
        apply(
            &mut session,
            json!({ "type": "insert_paragraph_break", "paragraph": 0, "offset": 2, "count": 1 }),
        );
        apply(
            &mut session,
            json!({ "type": "insert_field", "kind": "page", "cached_text": "9",
                "start_paragraph": 1, "start_offset": 1, "end_paragraph": 1, "end_offset": 1 }),
        );
        apply(&mut session, json!({ "type": "accept_revisions" }));
        assert_eq!(shown(&session.xml()), "on¶e9→two↵three¶");
    }
}

/// Word saves where its pages ended inside the run, which is not its text.
#[test]
fn a_saved_page_end_before_them_changes_nothing() {
    let body = format!(
        "<w:p><w:r><w:t>o</w:t><w:lastRenderedPageBreak/><w:t>ne</w:t>{TAB}<w:t>two</w:t>{CLEAR}<w:t>three</w:t></w:r></w:p>"
    );
    for at in CARETS {
        let mut session = Session::open(&body, &[]);
        apply(
            &mut session,
            json!({ "type": "insert_text", "paragraph": 0, "offset": at, "text": "x" }),
        );
        assert_eq!(shown(&session.xml()), with_text(at, at, "x"), "at {at}");
        assert_eq!(laid_out(&session.document), laid_out(&session.reopened()));
    }
}

/// The caret counts an equation or a note's mark, which is not in a run's text.
#[test]
fn a_position_tab_goes_in_at_the_caret_behind_an_equation() {
    let mut session = Session::open(
        r#"<w:p><w:r><w:t>a</w:t></w:r><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath><w:r><w:t>b</w:t><w:tab/><w:t>c</w:t></w:r></w:p>"#,
        &[],
    );
    let caret = "a\u{fffc}b".len();
    apply(
        &mut session,
        json!({ "type": "insert_positional_tab", "paragraph": 0, "offset": caret, "alignment": "right", "leader": "dot" }),
    );
    let xml = session.xml();
    assert_eq!(shown(&xml), "ab→\tc¶", "{xml}");
    assert_eq!(laid_out(&session.document), laid_out(&session.reopened()));
}
