//! Deleting a part of what a range encloses moves the end it takes to the
//! edge of the deletion, as in Word: a bookmark, an editing permission, a
//! moved range or a comment covers what is left of its text. One end alone
//! is no range, and a reference to the clause then has nothing to show.

use jade_docx_editor::fields::{FieldCommand, FieldEnvironment, FieldScope};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use serde_json::{json, Value};
use std::io::Write;

mod common;

/// The kinds of range, as the names of their start and end.
const RANGES: [(&str, &str); 5] = [
    ("bookmarkStart", "bookmarkEnd"),
    ("permStart", "permEnd"),
    ("moveFromRangeStart", "moveFromRangeEnd"),
    ("moveToRangeStart", "moveToRangeEnd"),
    ("commentRangeStart", "commentRangeEnd"),
];

/// `[` and `]` in `text` are the ends of a range of every kind but comments,
/// and `<` and `>` those of a comment.
fn inline(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        out.push_str(&match ch {
            '[' | ']' => markers(ch == '['),
            '<' => r#"<w:commentRangeStart w:id="5"/>"#.into(),
            '>' => {
                r#"<w:commentRangeEnd w:id="5"/><w:r><w:commentReference w:id="5"/></w:r>"#.into()
            }
            ch => format!("<w:r><w:t>{ch}</w:t></w:r>"),
        });
    }
    out.replace("</w:t></w:r><w:r><w:t>", "")
}

fn markers(start: bool) -> String {
    RANGES[..4]
        .iter()
        .enumerate()
        .map(|(id, (opens, closes))| {
            let id = id + 1;
            match start {
                true => format!(r#"<w:{opens} w:id="{id}" w:name="_Ref{id}" w:edGrp="everyone"/>"#),
                false => format!(r#"<w:{closes} w:id="{id}"/>"#),
            }
        })
        .collect()
}

fn paragraph(text: &str) -> String {
    format!("<w:p>{}</w:p>", inline(text))
}

fn table(cells: &[&str]) -> String {
    let rows: String = cells
        .chunks(2)
        .map(|row| {
            let cells: String = (row.iter())
                .map(|text| {
                    let content: String = text.split('/').map(paragraph).collect();
                    format!(
                        r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{content}</w:tc>"#
                    )
                })
                .collect();
            format!("<w:tr>{cells}</w:tr>")
        })
        .collect();
    format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>{rows}</w:tbl>"#
    )
}

/// Documents in which no two characters are the same, so that what is left of
/// a range can be told from its text.
fn documents() -> Vec<(&'static str, String)> {
    let mut documents = marked_documents();
    let comments: Vec<_> = (documents.iter())
        .filter(|(name, _)| *name != "between paragraphs")
        .map(|(name, body)| (*name, commented(body)))
        .collect();
    documents.extend(comments);
    documents
}

/// `body` with a comment in place of the ranges of the other kinds.
fn commented(body: &str) -> String {
    body.replace(&markers(true), &inline("<"))
        .replace(&markers(false), &inline(">"))
}

fn marked_documents() -> Vec<(&'static str, String)> {
    let lines = |texts: &[&str]| texts.iter().map(|text| paragraph(text)).collect::<String>();
    let section = r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:pPr>"#;
    vec![
        ("paragraphs", lines(&["甲", "乙[丙", "丁戊", "己]庚", "辛"])),
        (
            "whole paragraphs",
            lines(&["甲乙", "[丙丁", "戊己", "庚辛]", "壬癸"]),
        ),
        (
            "between paragraphs",
            format!(
                "{}{}{}{}{}",
                paragraph("甲乙"),
                markers(true),
                lines(&["丙丁", "戊己"]),
                markers(false),
                paragraph("庚辛")
            ),
        ),
        (
            "sections",
            lines(&["甲", "乙[丙", "丁戊", "己]庚", "辛"]).replacen(
                "<w:p><w:r><w:t>丁戊",
                &format!("{section}<w:r><w:t>丁戊"),
                1,
            ),
        ),
        (
            "in a cell",
            format!(
                "{}{}{}",
                paragraph("甲"),
                table(&["乙[丙/丁/戊]己", "庚"]),
                paragraph("辛")
            ),
        ),
        (
            "across cells",
            format!(
                "{}{}{}",
                paragraph("甲乙"),
                table(&["丙[丁", "戊/己", "庚]辛", "壬"]),
                paragraph("癸子")
            ),
        ),
        (
            "into a table",
            format!(
                "{}{}{}",
                paragraph("甲[乙"),
                table(&["丙", "丁", "戊]己", "庚"]),
                paragraph("辛壬")
            ),
        ),
        (
            "out of a table",
            format!(
                "{}{}{}",
                paragraph("甲乙"),
                table(&["丙", "丁", "戊[己", "庚"]),
                lines(&["辛]壬", "癸子"])
            ),
        ),
        (
            "in a link and an insertion",
            lines(&["甲", "乙[丙", "丁戊", "己]庚", "辛"])
                .replacen(
                    "<w:r><w:t>乙",
                    r#"<w:hyperlink w:anchor="a"><w:r><w:t>乙"#,
                    1,
                )
                .replacen(
                    "<w:t>丙</w:t></w:r>",
                    "<w:t>丙</w:t></w:r></w:hyperlink>",
                    1,
                )
                .replacen(
                    "<w:r><w:t>己",
                    r#"<w:ins w:id="70" w:author="乙"><w:r><w:t>己"#,
                    1,
                )
                .replacen("<w:t>庚</w:t></w:r>", "<w:t>庚</w:t></w:r></w:ins>", 1),
        ),
        (
            "in a content control",
            format!(
                "{}<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt>{}",
                paragraph("甲[乙"),
                lines(&["丙丁", "戊]己"]),
                paragraph("庚辛")
            ),
        ),
        (
            "around a table",
            format!(
                "{}{}{}",
                paragraph("甲[乙"),
                table(&["丙", "丁"]),
                paragraph("戊]己")
            ),
        ),
    ]
}

fn open(body: &str) -> common::Session {
    let bytes = common::package(body, &[]);
    let bytes = common::with_part(&bytes, "word/_rels/document.xml.rels", |xml| {
        xml.replace("</Relationships>", r#"<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/></Relationships>"#)
    });
    let bytes = common::with_part(&bytes, "[Content_Types].xml", |xml| {
        xml.replace("</Types>", r#"<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/></Types>"#)
    });
    let mut archive = zip::ZipWriter::new_append(std::io::Cursor::new(bytes)).expect("package");
    archive
        .start_file(
            "word/comments.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .expect("part");
    let comments = r#"<?xml version="1.0" encoding="UTF-8"?><w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="5" w:author="乙"><w:p><w:r><w:t>注</w:t></w:r></w:p></w:comment></w:comments>"#;
    archive.write_all(comments.as_bytes()).expect("part");
    let bytes = archive.finish().expect("package").into_inner();
    common::Session::new(common::load(&bytes))
}

fn send(session: &mut common::Session, command: Value) -> Result<(), String> {
    let request = serde_json::from_value(json!({ "commands": [command] })).expect("command");
    session.selection = apply_headless_commands_with_executor_to_document(
        &mut session.document,
        &mut session.executor,
        session.selection,
        &request,
    )
    .map_err(|error| format!("{error:?}"))?;
    Ok(())
}

/// The text of the document, and what each kind of range covers: `None`
/// without it, and an error for one end alone or an end before its start.
fn covered(xml: &str) -> Result<(String, Vec<Option<String>>), String> {
    let parsed = roxmltree::Document::parse(xml).expect("well-formed");
    let mut text = String::new();
    let mut ranges = vec![(None, None); RANGES.len()];
    for node in parsed.descendants().filter(roxmltree::Node::is_element) {
        match node.tag_name().name() {
            "t" | "delText" => text.push_str(node.text().unwrap_or("")),
            name => {
                for (range, (start, end)) in ranges.iter_mut().zip(RANGES) {
                    let slot = match name {
                        _ if name == start => &mut range.0,
                        _ if name == end => &mut range.1,
                        _ => continue,
                    };
                    if slot.replace(text.len()).is_some() {
                        return Err(format!("two of {name}"));
                    }
                    if name == start && range.1.is_some() {
                        return Err(format!("{name} behind its end"));
                    }
                }
            }
        }
    }
    let ranges = ranges
        .into_iter()
        .zip(RANGES)
        .map(|(range, (name, _))| match range {
            (None, None) => Ok(None),
            (Some(start), Some(end)) if start <= end => Ok(Some(text[start..end].to_string())),
            _ => Err(format!("half of {name}")),
        })
        .collect::<Result<_, _>>()?;
    Ok((text, ranges))
}

/// Whether each range covers what is left of the text it covered, `new` typed
/// at its edge being in it or not.
fn check(before: &str, after: &str, new: &str) -> Result<(), String> {
    let (_, old) = covered(before)?;
    let (left, now) = covered(after)?;
    for ((old, now), (name, _)) in old.iter().zip(&now).zip(RANGES) {
        let Some(old) = old else { continue };
        let wanted: String = old.chars().filter(|&ch| left.contains(ch)).collect();
        let shown = now.clone().map(|text| text.replacen(new, "", 1));
        // Nothing is left to be a range of, or the text a comment ends with
        // went, and with it the mark the comment hangs on.
        let lost_mark = name == "commentRangeStart" && !old.ends_with(|ch| left.contains(ch));
        let gone = shown.is_none() && (wanted.is_empty() || lost_mark);
        if !gone && shown.as_deref() != Some(&wanted) {
            return Err(format!("{name} covers {now:?}, not {wanted:?}"));
        }
    }
    Ok(())
}

/// Every selection of every document, deleted (or cut) and typed (or pasted)
/// over, at once and recorded and then decided, undone and redone.
#[test]
fn a_range_covers_what_is_left_of_its_text() {
    let failures: Vec<String> = std::thread::scope(|scope| {
        let threads: Vec<_> = documents()
            .into_iter()
            .map(|(name, body)| scope.spawn(move || every_selection(name, &body)))
            .collect();
        (threads.into_iter())
            .flat_map(|thread| thread.join().expect("thread"))
            .collect()
    });
    assert!(
        failures.is_empty(),
        "{} failed\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn every_selection(name: &str, body: &str) -> Vec<String> {
    let mut failures = Vec::new();
    let session = open(body);
    let original = session.xml();
    let mut places = Vec::new();
    for index in 0..session.document.paragraph_count() {
        let text = session.document.rendered_paragraph_text(index);
        places.extend(
            (0..=text.len())
                .filter(|&at| text.is_char_boundary(at))
                .map(|at| (index, at)),
        );
    }
    for (first, from) in places.iter().enumerate() {
        for to in &places[first + 1..] {
            for text in ["", "新"] {
                for recording in [false, true] {
                    let case = format!("{name} {from:?}-{to:?} {text:?} recorded={recording}");
                    let mut fail = |step: &str, error: String| {
                        failures.push(format!("{case}: {step}: {error}"));
                    };
                    let mut session = open(body);
                    if recording {
                        send(
                            &mut session,
                            json!({ "type": "start_change_tracking", "author": "甲" }),
                        )
                        .unwrap();
                    }
                    let edit = json!({
                        "type": "replace_range", "text": text,
                        "start_paragraph": from.0, "start_offset": from.1,
                        "end_paragraph": to.0, "end_offset": to.1,
                    });
                    if let Err(error) = send(&mut session, edit) {
                        fail("refused", error);
                        continue;
                    }
                    let edited = session.xml();
                    if let Err(error) = check(&original, &edited, text) {
                        fail("edited", error);
                    }
                    // What the page shows of a comment is what a reopened
                    // document would show. Text typed over all a comment had
                    // in a paragraph is only in it once the file is opened.
                    let live = comments(&session.document);
                    let reopened = comments(&session.reopened());
                    if text.is_empty() && live != reopened {
                        fail("comments", format!("{live:?}, reopened {reopened:?}"));
                    }
                    if recording {
                        for decision in ["reject_revisions", "accept_revisions"] {
                            if let Err(error) = send(&mut session, json!({ "type": decision })) {
                                fail(decision, error);
                                continue;
                            }
                            let decided = session.xml();
                            if let Err(error) = check(&original, &decided, text) {
                                fail(decision, error);
                            }
                            session.undo();
                            if session.xml() != edited {
                                fail(decision, "undo differs".into());
                            }
                            session.redo();
                            if session.xml() != decided {
                                fail(decision, "redo differs".into());
                            }
                            session.undo();
                        }
                    }
                    session.undo();
                    if session.xml() != original {
                        fail("undo", session.xml());
                    }
                    session.redo();
                    if session.xml() != edited {
                        fail("redo", session.xml());
                    }
                }
            }
        }
    }
    failures
}

/// The text of each paragraph a comment is on.
fn comments(document: &WordDocument) -> Vec<(usize, usize, usize)> {
    (0..document.paragraph_count())
        .filter_map(|index| Some((index, document.paragraph(index)?)))
        .flat_map(|(index, paragraph)| {
            (paragraph.comment_ranges.iter()).map(move |range| (index, range.start, range.end))
        })
        .filter(|(_, start, end)| start < end)
        .collect()
}

fn field(code: &str) -> String {
    format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>旧</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
    )
}

/// The result of the field in the last paragraph after F9.
fn updated(session: &mut common::Session) -> String {
    let environment = FieldEnvironment {
        japanese: true,
        ..FieldEnvironment::default()
    };
    session.run(Box::new(FieldCommand::update(
        FieldScope::Document,
        environment,
    )));
    let last = session.document.paragraph_count() - 1;
    session.document.rendered_paragraph_text(last)
}

/// A file with one end of a bookmark: Word has no such bookmark. Read as one
/// to the end of the document, it put the whole contract in the reference.
#[test]
fn one_end_of_a_bookmark_is_no_bookmark() {
    let missing = "エラー! 参照元が見つかりません。";
    let start = r#"<w:bookmarkStart w:id="1" w:name="_Ref1"/>"#;
    let end = r#"<w:bookmarkEnd w:id="1"/>"#;
    for (bookmark, expected) in [
        (format!("{start}<w:r><w:t>甲</w:t></w:r>"), missing),
        (format!("<w:r><w:t>甲</w:t></w:r>{end}"), missing),
        (format!("{end}<w:r><w:t>甲</w:t></w:r>{start}"), missing),
        (format!("{start}<w:r><w:t>甲</w:t></w:r>{end}"), "甲"),
    ] {
        let body = format!(
            "<w:p>{bookmark}</w:p>{}{}",
            paragraph("乙丙"),
            field(r"REF _Ref1 \h")
        );
        assert_eq!(updated(&mut open(&body)), expected, "{bookmark}");
    }
}

/// Of text that repeats, what is left does not say which piece went.
#[test]
fn a_bookmark_keeps_its_place_in_text_that_repeats() {
    let mut failures = Vec::new();
    for marked in [
        "[丈丸]丈",
        "丈[丸丈]",
        "丈[丸丈]丸丈丸",
        "丈|[丸丈]丸",
        "甲丈丸|乙[丙丈丸]丁",
        "甲[丈丸]|乙丙丈丸丁",
        "丈丸[丙|丈丸]丈丸",
    ] {
        let runs: Vec<String> = (marked.split('|').map(paragraph))
            .map(|xml| {
                // A run for each character, as an edited document has.
                ["丈", "丸"].iter().fold(xml, |xml, ch| {
                    xml.replace(ch, &format!("{ch}</w:t></w:r><w:r><w:t>"))
                })
            })
            .collect();
        for body in [
            marked.split('|').map(paragraph).collect::<String>(),
            runs.concat().replace("<w:r><w:t></w:t></w:r>", ""),
        ] {
            let mut places = Vec::new();
            for (index, text) in marked.split('|').enumerate() {
                let len = text.chars().filter(|ch| !"[]".contains(*ch)).count();
                places.extend((0..=len).map(|at| (index, at)));
            }
            for (first, from) in places.iter().enumerate() {
                for to in &places[first + 1..] {
                    let mut wanted = String::new();
                    for (index, text) in marked.split('|').enumerate() {
                        let mut at = 0;
                        for ch in text.chars() {
                            let is_mark = "[]".contains(ch);
                            if is_mark || (index, at) < *from || *to <= (index, at) {
                                wanted.push(ch);
                            }
                            at += usize::from(!is_mark);
                        }
                    }
                    let mut session = open(&format!("{body}{}", paragraph("以上")));
                    let edit = json!({
                        "type": "replace_range", "text": "",
                        "start_paragraph": from.0, "start_offset": from.1 * 3,
                        "end_paragraph": to.0, "end_offset": to.1 * 3,
                    });
                    send(&mut session, edit).unwrap();
                    let mut left = String::new();
                    let xml = session.xml();
                    for node in roxmltree::Document::parse(&xml).unwrap().descendants() {
                        match node.tag_name().name() {
                            "t" => left.push_str(node.text().unwrap_or("")),
                            "bookmarkStart" => left.push('['),
                            "bookmarkEnd" => left.push(']'),
                            _ => {}
                        }
                    }
                    let wanted = format!("{wanted}以上").replace("[]", "");
                    if left != wanted {
                        failures.push(format!("{marked} {from:?}-{to:?}: {left}, not {wanted}"));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{}\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// A run emptied by an edit has no element any more, and paragraphs that were
/// joined or a comment that went renumber the ones after them. Where the
/// bookmark was when the file was opened then names another paragraph:
/// deleting that one took the bookmark of its neighbour.
#[test]
fn a_neighbour_deleted_after_other_edits_takes_no_bookmark() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let clause = [
        "<w:p>".to_string(),
        r#"<w:bookmarkStart w:id="1" w:name="_Ref1"/>"#.into(),
        run("甲は"),
        mark("begin"),
        r#"<w:r><w:instrText xml:space="preserve"> REF _Ref9 \h </w:instrText></w:r>"#.into(),
        mark("separate"),
        run("第"),
        run("二条"),
        mark("end"),
        run("に従う"),
        r#"<w:bookmarkEnd w:id="1"/>"#.into(),
        "</w:p>".into(),
    ]
    .concat();
    let body = [
        paragraph("前文"),
        paragraph("消す段落"),
        clause,
        paragraph("次の段落"),
        paragraph("個別条項<付>"),
        paragraph("丸末"),
        field(r"REF _Ref1 \h"),
    ]
    .concat();
    // Of the paragraphs that start so: from an offset in one to an offset in
    // the next, both in characters, and the text that replaces it.
    type Edit = ((&'static str, usize), (&'static str, usize), &'static str);
    let emptied: Edit = (("甲は", 3), ("甲は", 5), "");
    let joined: Edit = (("前", 1), ("消", 1), "新");
    let comment: Edit = (("個", 1), ("丸", 1), "改");
    let comment_deleted: Edit = (("個", 1), ("丸", 1), "");
    let mut failures = Vec::new();
    for edits in [
        vec![emptied, joined, comment],
        vec![emptied, comment, joined],
        vec![emptied, joined, comment_deleted],
        vec![emptied, joined],
        vec![emptied, comment],
        vec![joined, comment],
    ] {
        let mut session = open(&body);
        let place = |session: &common::Session, (starts, chars): (&str, usize)| {
            let index = (0..session.document.paragraph_count())
                .find(|&index| {
                    session
                        .document
                        .rendered_paragraph_text(index)
                        .starts_with(starts)
                })
                .expect("the paragraph");
            let text = session.document.rendered_paragraph_text(index);
            let offset = text.chars().take(chars).map(char::len_utf8).sum::<usize>();
            (index, offset)
        };
        let replace = |session: &mut common::Session,
                       (from, start): (usize, usize),
                       (to, end): (usize, usize),
                       text: &str| {
            send(
                session,
                json!({ "type": "replace_range", "text": text, "start_paragraph": from, "start_offset": start, "end_paragraph": to, "end_offset": end }),
            )
            .expect("the edit");
        };
        for (from, to, text) in &edits {
            let (from, to) = (place(&session, *from), place(&session, *to));
            replace(&mut session, from, to, text);
        }
        // The whole paragraph after the clause, with the mark before it.
        let clause = place(&session, ("甲は", usize::MAX));
        let next = place(&session, ("次", usize::MAX));
        for text in ["", "換"] {
            replace(&mut session, clause, next, text);
            let bookmarks = session.xml().matches(r#"w:name="_Ref1""#).count();
            if bookmarks != 1 {
                failures.push(format!("{edits:?} {text:?}: the bookmark went"));
            }
            session.undo();
        }
        replace(&mut session, clause, next, "");
        let result = updated(&mut session);
        if !result.contains("に従う") {
            failures.push(format!("{edits:?}: F9 gave {result}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
