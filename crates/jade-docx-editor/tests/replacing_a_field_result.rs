//! Text that replaces all a field shows is what the field shows from then
//! on, however it goes in; written beside the result, the next update wrote
//! the result in front of it once more.

use jade_docx_editor::fields::{FieldCommand, FieldEnvironment, FieldScope};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_selection::{SelectionRange, TextPosition};
use serde_json::{json, Value};

mod common;

const NEW: [&str; 7] = [
    "秘密保持義務",
    "新秘密保持",
    "新秘密保持義務",
    "秘密",
    "保持",
    "秘匿保持",
    "丙",
];

fn text(text: &str) -> String {
    format!("<w:r><w:t>{text}</w:t></w:r>")
}

fn complex(code: &str, result: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{result}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
    )
}

/// What shows 秘密保持 without being plain text.
fn shown() -> Vec<(&'static str, String)> {
    let result = text("秘密保持");
    let two = format!(
        "<w:r><w:rPr><w:b/></w:rPr><w:t>秘密</w:t></w:r>{}",
        text("保持")
    );
    let simple =
        |result: &str| format!(r#"<w:fldSimple w:instr=" REF _Ref1 \h ">{result}</w:fldSimple>"#);
    vec![
        ("REF", complex(r"REF _Ref1 \h", &result)),
        ("REF in two formats", complex(r"REF _Ref1 \h", &two)),
        ("fldSimple", simple(&result)),
        ("fldSimple in two formats", simple(&two)),
        ("PAGEREF", complex(r"PAGEREF _Ref1 \h", &result)),
        ("AUTHOR", complex("AUTHOR", &result)),
        ("MERGEFIELD", complex("MERGEFIELD 名", &result)),
        ("HYPERLINK", complex(r#"HYPERLINK \l "_Ref1""#, &result)),
        (
            "link",
            format!(r#"<w:hyperlink w:anchor="_Ref1">{result}</w:hyperlink>"#),
        ),
    ]
}

fn paragraph(content: &str) -> String {
    format!("<w:p>{content}</w:p>")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Body,
    Cell,
    Note,
}

/// `content` in a paragraph of its own at `place`, and the clause it refers
/// to.
fn open(place: Place, content: &str) -> common::Session {
    let own = paragraph(content);
    let clause = format!(
        r#"<w:p><w:bookmarkStart w:id="1" w:name="_Ref1"/>{}<w:bookmarkEnd w:id="1"/></w:p>"#,
        text("秘密保持")
    );
    let body = match place {
        Place::Body => own.clone(),
        Place::Cell => format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{own}</w:tc></w:tr></w:tbl>"#
        ),
        Place::Note => {
            paragraph(r#"<w:r><w:t>注</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r>"#)
        }
    };
    let bytes = common::package(&format!("{clause}{body}{}", paragraph(&text("以上"))), &[]);
    let bytes = common::with_part(&bytes, "word/_rels/document.xml.rels", |xml| {
        xml.replace("</Relationships>", r#"<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#)
    });
    let bytes = common::with_part(&bytes, "[Content_Types].xml", |xml| {
        xml.replace("</Types>", r#"<Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#)
    });
    let mut archive = zip::ZipWriter::new_append(std::io::Cursor::new(bytes)).expect("package");
    archive
        .start_file(
            "word/footnotes.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .expect("part");
    let note = match place {
        Place::Note => own,
        _ => paragraph(""),
    };
    let notes = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:type="separator" w:id="0"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="1"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote><w:footnote w:id="2">{note}</w:footnote></w:footnotes>"#
    );
    std::io::Write::write_all(&mut archive, notes.as_bytes()).expect("part");
    let bytes = archive.finish().expect("package").into_inner();
    common::Session::new(common::load(&bytes))
}

fn send(session: &mut common::Session, command: Value) {
    let request = serde_json::from_value(json!({ "commands": [command] })).expect("command");
    session.selection = apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &request,
    )
    .expect("applied");
}

fn record(session: &mut common::Session) {
    send(
        session,
        json!({ "type": "start_change_tracking", "author": "甲" }),
    );
}

/// Types `text` over the selection, or at the caret.
fn type_text(session: &mut common::Session, text: &str) {
    let (start, end) = session.selection.expect("selection").normalized();
    send(
        session,
        json!({
            "type": "replace_range", "text": text,
            "start_paragraph": start.paragraph, "start_offset": start.offset,
            "end_paragraph": end.paragraph, "end_offset": end.offset,
        }),
    );
}

/// Selects `selected` in the paragraph of the field, which begins with 前.
fn select(session: &mut common::Session, selected: &str) {
    let (paragraph, at) = (0..session.document.paragraph_count())
        .find_map(|index| {
            let text = session.document.rendered_paragraph_text(index);
            let at = text.rfind(selected).filter(|_| text.contains('前'))?;
            Some((index, at))
        })
        .expect("selected text");
    session.selection = Some(SelectionRange::new(
        TextPosition::new(paragraph, at),
        TextPosition::new(paragraph, at + selected.len()),
    ));
}

/// The paragraph of the field as it is in the file: what a field or a link
/// shows in braces, and deleted text in brackets.
fn saved(document: &WordDocument, place: Place) -> String {
    let part = match place {
        Place::Note => "word/footnotes.xml",
        _ => "word/document.xml",
    };
    let xml = common::part(&document.export_docx().expect("export"), part);
    let parsed = roxmltree::Document::parse(&xml).expect("well-formed");
    let paragraph = parsed
        .descendants()
        .filter(|node| node.tag_name().name() == "p")
        .find(|node| {
            (node.descendants()).any(|node| node.text().is_some_and(|text| text.contains('前')))
        })
        .expect("paragraph");
    fn read(node: roxmltree::Node, out: &mut String) {
        for child in node.children().filter(roxmltree::Node::is_element) {
            match child.tag_name().name() {
                "t" => out.push_str(child.text().unwrap_or("")),
                "delText" => out.push_str(&format!("[{}]", child.text().unwrap_or(""))),
                "fldSimple" | "hyperlink" => {
                    out.push('{');
                    read(child, out);
                    out.push('}');
                }
                "fldChar" => match child
                    .attributes()
                    .find(|a| a.name() == "fldCharType")
                    .map(|a| a.value())
                {
                    Some("separate") => out.push('{'),
                    Some("end") => out.push('}'),
                    _ => {}
                },
                _ => read(child, out),
            }
        }
    }
    let mut out = String::new();
    read(paragraph, &mut out);
    out.replace("][", "")
}

fn decided(session: &common::Session, accept: bool) -> common::Session {
    let mut session = common::Session::new(session.reopened());
    let kind = if accept {
        "accept_revisions"
    } else {
        "reject_revisions"
    };
    send(&mut session, json!({ "type": kind }));
    session
}

/// Every way of putting `new` in place of the whole result: at once, as a
/// paste, a composition and a replacement do, or a key at a time.
fn ways(new: &str) -> [Vec<String>; 2] {
    [vec![new.into()], new.chars().map(String::from).collect()]
}

#[test]
fn text_over_a_whole_result_is_the_result() {
    let mut failures = Vec::new();
    for (name, field) in shown() {
        for place in [Place::Body, Place::Cell, Place::Note] {
            for new in NEW {
                for keys in ways(new) {
                    for recording in [false, true] {
                        let case = format!("{name} {place:?} {keys:?} recorded={recording}");
                        let mut check = |step: &str, found: String, wanted: String| {
                            if found != wanted {
                                failures.push(format!("{case}: {step}: {found}, not {wanted}"));
                            }
                        };
                        let content = format!("{}{field}{}", text("前"), text("後"));
                        let mut session = open(place, &content);
                        let original = session.document.export_docx().unwrap();
                        let before = saved(&session.document, place);
                        if recording {
                            record(&mut session);
                        }
                        select(&mut session, "秘密保持");
                        for key in &keys {
                            type_text(&mut session, key);
                        }
                        let caret = session.selection.expect("caret");
                        let shown = session
                            .document
                            .rendered_paragraph_text(caret.focus.paragraph);
                        let edited = saved(&session.document, place);
                        let wanted = format!("前{{{new}}}後");
                        if recording {
                            check(
                                "accepted",
                                saved(&decided(&session, true).document, place),
                                wanted,
                            );
                            check(
                                "rejected",
                                saved(&decided(&session, false).document, place),
                                before.clone(),
                            );
                        } else {
                            check("saved", edited.clone(), wanted);
                        }
                        check(
                            "caret",
                            format!("{} {}", caret.is_collapsed(), &shown[caret.focus.offset..]),
                            "true 後".into(),
                        );
                        for _ in &keys {
                            session.undo();
                        }
                        check("undone", saved(&session.document, place), before);
                        if !recording {
                            let part = |bytes: &[u8]| {
                                common::part(bytes, "word/document.xml")
                                    + &common::part(bytes, "word/footnotes.xml")
                            };
                            let undone = session.document.export_docx().unwrap();
                            check("undone file", part(&undone), part(&original));
                        }
                        for _ in &keys {
                            session.redo();
                        }
                        check("redone", saved(&session.document, place), edited);
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failed\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The clause and every reference to it are replaced alike, and then updated.
#[test]
fn an_update_after_a_replacement_writes_no_text_twice() {
    for (name, field) in shown()
        .into_iter()
        .filter(|(name, _)| name.contains("REF") && *name != "PAGEREF" || name.contains("Simple"))
    {
        for new in NEW {
            let mut session = open(Place::Body, &format!("{}{field}{}", text("前"), text("後")));
            select(&mut session, "秘密保持");
            type_text(&mut session, new);
            session.selection = Some(SelectionRange::new(
                TextPosition::new(0, 0),
                TextPosition::new(0, 12),
            ));
            type_text(&mut session, new);
            session.run(Box::new(FieldCommand::update(
                FieldScope::Document,
                FieldEnvironment::default(),
            )));
            let wanted = format!("前{{{new}}}後");
            assert_eq!(
                saved(&session.document, Place::Body),
                wanted,
                "{name} {new}"
            );
        }
    }
}

/// Replaced while recording, the first text is still there, struck, until the
/// update; neither decision may bring it back beside the updated text.
#[test]
fn an_update_after_a_recorded_replacement_writes_no_text_twice() {
    for (name, field) in shown()
        .into_iter()
        .filter(|(name, _)| name.starts_with("REF") || name.starts_with("fldSimple"))
    {
        let mut session = open(Place::Body, &format!("{}{field}{}", text("前"), text("後")));
        record(&mut session);
        select(&mut session, "秘密保持");
        type_text(&mut session, "丙丁");
        session.run(Box::new(FieldCommand::update(
            FieldScope::Document,
            FieldEnvironment::default(),
        )));
        for accept in [true, false] {
            let shown = saved(&decided(&session, accept).document, Place::Body);
            assert_eq!(shown, "前{秘密保持}後", "{name} accept={accept}");
        }
    }
}

/// With only a caret beside it, what is typed is not the field's.
#[test]
fn text_typed_beside_a_result_stays_outside() {
    for (name, field) in shown().into_iter().filter(|(name, _)| name.contains("REF")) {
        for (at, wanted) in [(3, "前新{秘密保持}後"), (15, "前{秘密保持}新後")] {
            let mut session = open(Place::Body, &format!("{}{field}{}", text("前"), text("後")));
            session.selection = Some(SelectionRange::collapsed(TextPosition::new(1, at)));
            type_text(&mut session, "新");
            assert_eq!(saved(&session.document, Place::Body), wanted, "{name}");
        }
    }
}

/// A selection that holds a field and text beside it takes the field, when
/// the new text differs where the field is; elsewhere the field is left.
#[test]
fn text_over_a_field_and_what_is_beside_it() {
    for (name, field) in shown().into_iter().filter(|(name, _)| name.contains("REF")) {
        for recording in [false, true] {
            for (selected, new, wanted) in [
                ("前秘密保持", "前秘密保持義務", "前秘密保持義務後"),
                ("秘密保持後", "新秘密保持後", "前新秘密保持後"),
                ("前秘密保持", "前秘匿保持", "前秘匿保持後"),
                ("前秘密保持", "丙", "丙後"),
                ("前秘密保持", "新前秘密保持", "新前{秘密保持}後"),
                ("秘密保持後", "秘密保持後段", "前{秘密保持}後段"),
            ] {
                let mut session =
                    open(Place::Body, &format!("{}{field}{}", text("前"), text("後")));
                if recording {
                    record(&mut session);
                }
                select(&mut session, selected);
                type_text(&mut session, new);
                let accepted = if recording {
                    decided(&session, true)
                } else {
                    session
                };
                let xml = accepted.xml();
                let kept = xml.contains("fldChar") || xml.contains("fldSimple");
                assert_eq!(
                    kept,
                    wanted.contains('{'),
                    "{name} {selected} {new} recorded={recording}\n{xml}"
                );
                let shown = accepted.document.rendered_paragraph_text(1);
                assert_eq!(
                    shown,
                    wanted.replace(['{', '}'], ""),
                    "{name} {selected} {new} recorded={recording}"
                );
            }
        }
    }
}

/// Typed over again while recording, the result is the last text typed, and
/// rejecting brings the first one back.
#[test]
fn a_recorded_result_is_replaced_again() {
    for (name, field) in shown() {
        for place in [Place::Body, Place::Note] {
            for (first, second) in [
                ("丙丁", "戊"),
                ("秘密保持義務", "新秘密"),
                ("新秘密保持", "丙"),
            ] {
                let mut session = open(place, &format!("{}{field}{}", text("前"), text("後")));
                let before = saved(&session.document, place);
                record(&mut session);
                select(&mut session, "秘密保持");
                type_text(&mut session, first);
                let paragraph = session.selection.unwrap().focus.paragraph;
                let shown = session.document.rendered_paragraph_text(paragraph);
                session.selection = Some(SelectionRange::new(
                    TextPosition::new(paragraph, shown.find('前').unwrap() + 3),
                    TextPosition::new(paragraph, shown.rfind('後').unwrap()),
                ));
                type_text(&mut session, second);
                let case = format!(
                    "{name} {place:?} {first} {second} {}",
                    saved(&session.document, place)
                );
                let accepted = saved(&decided(&session, true).document, place);
                assert_eq!(accepted, format!("前{{{second}}}後"), "{case}");
                assert_eq!(
                    saved(&decided(&session, false).document, place),
                    before,
                    "{case}"
                );
            }
        }
    }
}

/// Text over paragraphs up to the middle of a result, with none left in
/// front, goes in front of the field: it is no part of what is replaced next.
#[test]
fn text_over_paragraphs_up_to_the_middle_of_a_result_is_outside_it() {
    for (name, content) in shown().into_iter().filter(|(name, _)| *name != "link") {
        for (end, written) in [("戊秘密", "前{保持}"), ("戊", "前{秘密保持}")] {
            let front = paragraph(&text("甲乙"));
            let field = paragraph(&format!("{}{content}", text("戊")));
            let mut session = common::Session::new(common::load(&common::package(
                &format!("{front}{field}{}", paragraph(&text("以上"))),
                &[],
            )));
            session.selection = Some(SelectionRange::new(
                TextPosition::new(0, 0),
                TextPosition::new(1, end.len()),
            ));
            type_text(&mut session, "前");
            let context = format!("{name}, up to {end}");
            assert_eq!(saved(&session.document, Place::Body), written, "{context}");
            let shown = written.split(['{', '}']).nth(1).unwrap();
            select(&mut session, shown);
            type_text(&mut session, "丙");
            assert_eq!(
                saved(&session.document, Place::Body),
                written.replace(shown, "丙"),
                "{context}"
            );
        }
    }
}

/// A result a new paragraph cut in two is one result again once the
/// paragraphs are joined, also when the file was opened in between.
#[test]
fn a_result_cut_in_two_and_joined_is_one_result() {
    use jade_docx_editor::commands::insert_paragraph_break::InsertParagraphBreakCommand;
    for (name, field) in shown() {
        for reopened in [false, true] {
            let mut session = open(Place::Body, &format!("{}{field}{}", text("前"), text("後")));
            session.selection = Some(SelectionRange::collapsed(TextPosition::new(1, 9)));
            let at = session.selection.expect("caret");
            session.run(Box::new(InsertParagraphBreakCommand::new(at)));
            if reopened {
                session = common::Session::new(session.reopened());
            }
            session.selection = Some(SelectionRange::new(
                TextPosition::new(1, 9),
                TextPosition::new(2, 0),
            ));
            type_text(&mut session, "");
            select(&mut session, "秘密保持");
            type_text(&mut session, "丙丁");
            let shown = saved(&session.document, Place::Body);
            assert_eq!(
                shown.replace("{}", ""),
                "前{丙丁}後",
                "{name} reopened={reopened}"
            );
        }
    }
}

/// Text over the paragraph mark that cuts a result in two is in the result.
#[test]
fn text_over_the_cut_in_a_result_is_a_part_of_it() {
    use jade_docx_editor::commands::insert_paragraph_break::InsertParagraphBreakCommand;
    for (name, field) in shown().into_iter().filter(|(name, _)| *name != "link") {
        for (from, to, joined) in [
            (9, 0, "秘密新保持"),
            (6, 0, "秘新保持"),
            (9, 3, "秘密新持"),
            (6, 3, "秘新持"),
        ] {
            let mut session = open(Place::Body, &format!("{}{field}{}", text("前"), text("後")));
            session.selection = Some(SelectionRange::collapsed(TextPosition::new(1, 9)));
            let at = session.selection.expect("caret");
            session.run(Box::new(InsertParagraphBreakCommand::new(at)));
            session.selection = Some(SelectionRange::new(
                TextPosition::new(1, from),
                TextPosition::new(2, to),
            ));
            type_text(&mut session, "新");
            let shown = saved(&session.document, Place::Body);
            assert_eq!(shown, format!("前{{{joined}}}後"), "{name}");
            select(&mut session, joined);
            type_text(&mut session, "丙丁");
            assert_eq!(
                saved(&session.document, Place::Body),
                "前{丙丁}後",
                "{name} {joined}"
            );
        }
    }
}
