//! An inline equation takes room in a selection but holds no text of the
//! model: edits beside one leave it, its change and its neighbours alone.

mod common;

use common::Session;
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::RevisionSession;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

const EQUATION: &str = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>y</m:t></m:r></m:oMath>"#;

/// The body after `command`, a letter for each thing in it.
fn edited(body: &str, recording: bool, command: Value) -> String {
    let mut session = Session::open(body, &[]);
    session
        .document
        .set_revision_session(recording.then(|| RevisionSession {
            author: Some("Reviewer".into()),
            ..RevisionSession::default()
        }));
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": [command] })).unwrap();
    apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        None,
        &request,
    )
    .unwrap();
    let xml = session.xml();
    let start = xml.find("<w:body>").unwrap() + "<w:body>".len();
    let mut shown = String::new();
    for tag in xml[start..xml.find("<w:sectPr").unwrap()]
        .split('<')
        .skip(1)
    {
        let (tag, text) = tag.split_once('>').unwrap();
        let name = tag.split([' ', '/']).next().unwrap_or_default();
        match name {
            "m:oMath" => shown.push('='),
            "w:footnoteReference" => shown.push('*'),
            "w:ins" => shown.push_str("[+"),
            "w:p" if tag.ends_with('/') => shown.push('|'),
            "w:del" => shown.push_str("[-"),
            "w:sdtContent" => shown.push('('),
            "" if tag == "/w:sdtContent" => shown.push(')'),
            "" if tag == "/w:ins" || tag == "/w:del" => shown.push(']'),
            "" if tag == "/w:p" => shown.push('|'),
            "w:t" | "w:delText" => shown.push_str(text),
            _ => {}
        }
    }
    shown.replace("][", "] [")
}

fn paragraph(content: &str) -> String {
    let content = content
        .replace("EQ", EQUATION)
        .replace("NOTE", r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#);
    format!("<w:p>{content}</w:p>")
}

fn text(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn type_at(offset: usize) -> Value {
    json!({ "type": "insert_text", "paragraph": 0, "offset": offset, "text": "X" })
}

fn replace(start: usize, end: usize) -> Value {
    json!({ "type": "replace_range", "start_paragraph": 0, "start_offset": start,
            "end_paragraph": 0, "end_offset": end, "text": "new" })
}

#[test]
fn a_change_to_an_equation_outlives_typing_beside_it() {
    for (name, mark) in [("ins", '+'), ("del", '-')] {
        let change = format!(r#"<w:{name} w:id="7" w:author="Alice">EQ</w:{name}>"#);
        let body = paragraph(&format!("{change}{}", text("fee")));
        for recording in [false, true] {
            let shown = edited(&body, recording, type_at(3 + "fee".len()));
            let typed = if recording { "fee[+X]" } else { "feeX" };
            assert_eq!(shown, format!("[{mark}=]{typed}|"));
        }
    }
}

#[test]
fn typing_right_behind_an_equation_leaves_it_unmarked() {
    let body = paragraph(&format!("EQ{}", text("fee")));
    assert_eq!(edited(&body, true, type_at(3)), "=[+X]fee|");
}

#[test]
fn text_replaced_in_front_of_an_equation_stays_in_front_of_it() {
    let body = paragraph(&format!("{}EQEQ{}", text("alpha"), text("end")));
    assert_eq!(edited(&body, false, replace(0, 5)), "new==end|");
    assert_eq!(edited(&body, true, replace(0, 5)), "[-alpha] [+new]==end|");
}

#[test]
fn text_replaced_behind_an_equation_stays_behind_it() {
    let body = paragraph(&format!("EQ{}NOTE", text("alpha")));
    for command in [
        replace(3, 8),
        json!({ "type": "replace_placeholder", "placeholder": "alpha", "text": "new" }),
    ] {
        assert_eq!(edited(&body, false, command.clone()), "=new*|");
        assert_eq!(edited(&body, true, command), "=[-alpha] [+new]*|");
    }
}

#[test]
fn delete_takes_the_equation_at_the_caret() {
    let body = paragraph(&format!("{}EQ", text("fee"))) + &paragraph(&text("next"));
    let delete = json!({ "type": "delete_text", "paragraph": 0, "offset": 3,
                         "direction": "forward", "count": 1 });
    assert_eq!(edited(&body, false, delete.clone()), "fee|next|");
    assert_eq!(edited(&body, true, delete), "fee[-=]|next|");
}

#[test]
fn deciding_on_an_equation_deleted_from_an_insertion_decides_it() {
    let nested =
        r#"<w:ins w:id="7" w:author="Alice"><w:del w:id="8" w:author="Bob">EQ</w:del></w:ins>"#;
    for (before, after) in [("", ""), ("fee", ""), ("", "fee"), ("a", "b")] {
        let body = paragraph(&format!("{}{nested}{}", text(before), text(after)));
        for decision in ["accept_revisions", "reject_revisions"] {
            assert_eq!(
                edited(&body, false, json!({ "type": decision })),
                format!("{before}{after}|"),
                "{decision}"
            );
        }
    }
}

#[test]
fn an_equation_deleted_beside_its_copy_goes_alone() {
    let nested =
        r#"<w:ins w:id="7" w:author="Alice"><w:del w:id="8" w:author="Bob">EQ</w:del></w:ins>"#;
    let deleted = r#"<w:del w:id="8" w:author="Bob">EQ</w:del>"#;
    let bare = r#"<w:ins w:id="9" w:author="Bob">EQ</w:ins>"#;
    let control = format!(
        "<w:sdt><w:sdtPr/><w:sdtContent>{bare}{}</w:sdtContent></w:sdt>",
        text("b")
    );
    for first in [nested, deleted] {
        for between in ["", "fee"] {
            for copy in [bare, &control] {
                let body = paragraph(&format!("{first}{}{copy}", text(between)));
                let kept = if copy == bare { "=" } else { "(=b)" };
                assert_eq!(
                    edited(&body, false, json!({ "type": "accept_revisions" })),
                    format!("{between}{kept}|"),
                    "{body}"
                );
            }
        }
    }
}

#[test]
fn a_rejected_copy_leaves_the_deleted_equation_in_its_place() {
    let body = paragraph(&format!(
        r#"<w:del w:id="8" w:author="Bob">EQ</w:del>{}<w:ins w:id="9" w:author="Bob">EQ</w:ins>{}"#,
        text("a"),
        text("b")
    ));
    for (decision, left) in [("accept_revisions", "a=b|"), ("reject_revisions", "=ab|")] {
        assert_eq!(edited(&body, false, json!({ "type": decision })), left);
    }
}

fn control(content: &str) -> String {
    format!(
        r#"<w:sdt><w:sdtPr><w:id w:val="5"/></w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt>"#
    )
}

#[test]
fn deciding_on_an_equation_in_a_control_behind_deleted_text_takes_it_out() {
    let deleted = |id: u32, content: &str| {
        format!(r#"<w:del w:id="{id}" w:author="Other">{content}</w:del>"#)
    };
    let gone = text("gone").replace("w:t", "w:delText");
    let body = paragraph(&control(&format!(
        "{}{}EQ{}{}",
        text("ab"),
        deleted(8, &gone),
        deleted(9, "EQ"),
        text("cd")
    )));
    assert_eq!(
        edited(&body, false, json!({ "type": "accept_revisions" })),
        "(ab=cd)|"
    );
    assert_eq!(
        edited(&body, false, json!({ "type": "reject_revisions" })),
        "(abgone==cd)|"
    );
}

#[test]
fn recorded_typing_where_a_control_begins_leaves_the_control() {
    let body = paragraph(&control(&text("abc")));
    assert_eq!(edited(&body, true, type_at(0)), "([+X]abc)|");
}

#[test]
fn an_equation_put_in_a_control_can_be_decided() {
    let body = paragraph(&control(&text("ab")));
    let insert = json!({ "type": "insert_equation", "paragraph": 0, "offset": 1,
                         "omml": EQUATION, "placement": "inline" });
    assert_eq!(edited(&body, false, insert.clone()), "(a=b)|");
    let recorded = edited(&body, true, insert);
    assert_eq!(recorded, "(a[+=]b)|");
    let inserted = paragraph(&control(&format!(
        r#"{}<w:ins w:id="9" w:author="Other">EQ</w:ins>{}"#,
        text("a"),
        text("b")
    )));
    for (decision, left) in [
        ("accept_revisions", "(a=b)|"),
        ("reject_revisions", "(ab)|"),
    ] {
        assert_eq!(edited(&inserted, false, json!({ "type": decision })), left);
    }
}
