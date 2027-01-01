//! No decision on recorded changes loses a comment or bookmark whose text is
//! still there: the edits that only a session records, the stories beside the
//! body, runs of edits over the same range and the moves of other programs.

use super::*;

/// The content of a paragraph: `[` and `]` are the ends of a comment, `{` and
/// `}` those of a bookmark.
fn inline(text: &str) -> String {
    let mut xml = String::new();
    let mut run = String::new();
    for letter in text.chars().chain(['\0']) {
        let marker = match letter {
            '[' => r#"<w:commentRangeStart w:id="0"/>"#,
            ']' => r#"<w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>"#,
            '{' => r#"<w:bookmarkStart w:id="40" w:name="bk1"/>"#,
            '}' => r#"<w:bookmarkEnd w:id="40"/>"#,
            '\0' => "",
            letter => {
                run.push(letter);
                continue;
            }
        };
        if !run.is_empty() {
            let text = std::mem::take(&mut run);
            write!(xml, r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#).unwrap();
        }
        xml.push_str(marker);
    }
    xml
}

fn paragraphs(text: &str) -> String {
    text.lines()
        .map(|line| match line.strip_prefix('#') {
            Some(heading) => format!(
                r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr>{}</w:p>"#,
                inline(heading)
            ),
            None => format!("<w:p>{}</w:p>", inline(line)),
        })
        .collect()
}

fn package_of(text: &str) -> Vec<u8> {
    let body = format!("<w:body>{}{}</w:body>", paragraphs(text), section(1440));
    let mut parts = vec![("document", "document", "document.main", body)];
    if text.contains('[') {
        let comment = r#"<w:comment w:id="0" w:author="Alice"><w:p><w:r><w:t>why?</w:t></w:r></w:p></w:comment>"#;
        parts.push(("comments", "comments", "comments", comment.into()));
    }
    package(&parts, 0, 0)
}

type Edit = dyn Fn(&mut WordDocument);

/// What a session does for an edit that is not a command.
fn record(document: &mut WordDocument, edit: impl FnOnce(&mut WordDocument)) {
    document
        .recording_by_comparison::<_, String>(&mut None, |document, _| {
            edit(document);
            Ok(())
        })
        .unwrap();
}

/// Moves the elements of the body from `start` to `end` before `before`.
fn move_elements(start: usize, end: usize, before: usize) -> Box<Edit> {
    Box::new(move |document| {
        record(document, |document| {
            document.move_body_elements(start, end, before).unwrap();
        });
    })
}

/// Moves the paragraph that says `text` before the one that says `before`,
/// neither of them a copy that is recorded as deleted.
fn move_text(text: &'static str, before: &'static str) -> Box<Edit> {
    Box::new(move |document| {
        let xml = stories(document).swap_remove(0).1;
        let place = |text: &str| {
            let body = named_in(xml.root(), "w:body").unwrap();
            let is_it = |child: &XmlElement| {
                let deleted = named_in(child, "w:del").is_some();
                !deleted && block_text(child) == text
            };
            elements(&body.children).position(is_it).unwrap()
        };
        move_elements(place(text), place(text), place(before))(document);
    })
}

fn run(document: &mut WordDocument, command: Value) {
    apply(document, &command).unwrap();
}

/// What a decision on `edit` of `bytes` does wrong, however it is made.
fn wrong_with(bytes: &[u8], edit: &Edit) -> Vec<String> {
    let before = open(bytes, false);
    let mut plain = open(bytes, false);
    edit(&mut plain);
    let mut recorded = open(bytes, true);
    edit(&mut recorded);
    assert!(!revision_ids(&recorded).is_empty(), "nothing is recorded");
    let mut wrong = faults(&recorded);
    wrong.extend(misplaced_by_decisions(&before, &plain, &recorded, &[]));
    for seed in 1..6 {
        wrong.extend(decided_otherwise(&recorded, &mut Random(seed)));
    }
    wrong
}

fn check(edits: &[(&str, &str, Box<Edit>)]) {
    let mut wrong = String::new();
    for (name, text, edit) in edits {
        for text in [text.to_string(), text.replace('[', "{").replace(']', "}")] {
            for fault in wrong_with(&package_of(&text), &**edit) {
                writeln!(wrong, "{name} in {text:?}: {fault}").unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

const ACROSS: &str = "aa[bb\ncc]dd\nee\nlast";
const INSIDE: &str = "aa\nxx[cc]yy\nee\nlast";
const WHOLE: &str = "aa\n[cc]\nee\nlast";

#[test]
fn a_moved_paragraph_keeps_the_ranges_it_has_an_end_of() {
    let mut edits = Vec::new();
    for text in [ACROSS, INSIDE, WHOLE] {
        edits.extend([
            ("down", text, move_elements(1, 1, 3)),
            ("up", text, move_elements(1, 1, 0)),
            ("the one before down", text, move_elements(0, 0, 2)),
            ("the one behind up", text, move_elements(2, 2, 0)),
            ("two down", text, move_elements(0, 1, 3)),
        ]);
    }
    // The section of a heading, past the one before it.
    for text in [
        "#one\naa[bb\n#two\ncc]dd\nlast",
        "#one\naa\n#two\nxx[cc]yy\nlast",
        "#one\naa\n#t[w]o\ncc\nlast",
    ] {
        edits.push(("a section up", text, move_elements(2, 3, 0)));
    }
    check(&edits);
}

/// Each edit after the first takes a range from a place it was put in by one
/// before it, so there is an old place of an old place.
#[test]
fn a_range_moved_twice_goes_back_all_the_way() {
    let two = |first: (&'static str, &'static str), second: (&'static str, &'static str)| {
        let edits = [move_text(first.0, first.1), move_text(second.0, second.1)];
        Box::new(move |document: &mut WordDocument| edits.iter().for_each(|edit| edit(document)))
            as Box<Edit>
    };
    let mut edits = Vec::new();
    for (text, first, second) in [
        (ACROSS, "aabb", "ccdd"),
        (INSIDE, "aa", "xxccyy"),
        (WHOLE, "aa", "cc"),
    ] {
        edits.extend([
            ("down twice", text, two((second, "last"), (second, "ee"))),
            ("down and up", text, two((second, "last"), (second, first))),
            ("both down", text, two((second, "last"), (first, "last"))),
            ("both up", text, two((second, first), ("ee", second))),
        ]);
    }
    check(&edits);
}

#[test]
fn moves_over_what_is_deleted_go_back() {
    let edits = [ACROSS, INSIDE, WHOLE].map(|text| -> (&str, &str, Box<Edit>) {
        let edits = [move_elements(1, 1, 0), move_elements(1, 1, 3)];
        let edit = Box::new(move |document: &mut WordDocument| {
            edits.iter().for_each(|edit| edit(document));
        });
        ("up, then what follows", text, edit)
    });
    // The second edit is another one without the deleted copy.
    let mut wrong = String::new();
    for (name, text, edit) in edits {
        for text in [text.to_string(), text.replace('[', "{").replace(']', "}")] {
            let bytes = package_of(&text);
            let before = open(&bytes, false);
            let mut recorded = open(&bytes, true);
            edit(&mut recorded);
            let mut faults = misplaced_by("reject_revisions", &before, &before, &recorded, &[]);
            for seed in 1..6 {
                faults.extend(decided_otherwise(&recorded, &mut Random(seed)));
            }
            for fault in faults {
                writeln!(wrong, "{name} in {text:?}: {fault}").unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// Swaps the two paragraphs of `container`.
fn swap_paragraphs(container: &mut XmlElement) {
    let places: Vec<usize> = (container.children.iter().enumerate())
        .filter(|(_, node)| matches!(node, XmlNode::Element(child) if child.name == "w:p"))
        .map(|(at, _)| at)
        .collect();
    container.children.swap(places[0], places[1]);
}

/// The first `name` in `xml`.
fn first<'a>(xml: &'a mut DocxXmlDocument, name: &str) -> &'a mut XmlElement {
    let id = named_in(xml.root(), name).unwrap().id;
    xml.element_mut(id).unwrap()
}

fn named_in<'a>(element: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    if element.name == name {
        return Some(element);
    }
    elements(&element.children).find_map(|child| named_in(child, name))
}

#[test]
fn a_move_in_a_note_or_header_or_text_box_keeps_its_ranges() {
    let mut wrong = String::new();
    // A note and a header have no comments.
    for (part, container, text) in [
        ("word/footnotes.xml", "w:footnote", "aa{bb\ncc}dd"),
        ("word/footnotes.xml", "w:footnote", "xx{cc}yy\nee"),
        ("word/header1.xml", "w:hdr", "aa{bb\ncc}dd"),
        ("word/header1.xml", "w:hdr", "xx{cc}yy\nee"),
        ("word/document.xml", "w:txbxContent", "aa{bb\ncc}dd"),
        ("word/document.xml", "w:txbxContent", "xx{cc}yy\nee"),
        ("word/document.xml", "w:txbxContent", "xx[cc]yy\nee"),
    ] {
        let boxed = text_box(1, &paragraphs(text));
        let note = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
        let content = match part {
            "word/footnotes.xml" => note,
            "word/document.xml" => &boxed,
            _ => "first",
        };
        let body = body_of(&[content]).replacen(
            "<w:sectPr>",
            r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdHeader"/>"#,
            1,
        );
        let story = move |document: &mut WordDocument, edit: &mut dyn FnMut(&mut XmlElement)| {
            let xml = document.read_xml_part_content(part).unwrap();
            let mut xml = DocxXmlDocument::parse(&xml).unwrap();
            edit(first(&mut xml, container));
            document.upsert_xml_part_content(part, xml.to_string().unwrap());
        };
        let bytes = commented_package(body);
        let bytes = if part == "word/document.xml" {
            bytes
        } else {
            let mut document = open(&bytes, false);
            let content = format!("<w:hdr>{}</w:hdr>", paragraphs(text));
            let content = DocxXmlDocument::parse(&content).unwrap();
            story(&mut document, &mut |container| {
                container.children = content.root().children.clone();
            });
            document.export_docx().unwrap()
        };
        let edit: Box<Edit> = Box::new(move |document| {
            record(document, |document| {
                if part == "word/document.xml" {
                    let mut rewrite: rewrite::XmlRewrite = Box::new(|xml, _| {
                        swap_paragraphs(first(xml, container));
                        Ok(rewrite::CaretAfter::Keep)
                    });
                    document.rewrite_document_xml(&mut rewrite).unwrap();
                } else {
                    story(document, &mut swap_paragraphs);
                }
            });
        });
        for fault in wrong_with(&bytes, &*edit) {
            writeln!(wrong, "{part}, {text:?}: {fault}").unwrap();
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// The ranges once `document` is decided.
fn after(document: &WordDocument, name: &str) -> BTreeMap<String, String> {
    let decided = decided(document, name).unwrap();
    assert_eq!(faults(&decided), Vec::<String>::new());
    let mut ranges = ranges(&decided);
    ranges.retain(|_, text| !text.is_empty());
    ranges
}

fn named(found: &[(&str, &str)]) -> BTreeMap<String, String> {
    let owned = |(name, text): &(&str, &str)| (name.to_string(), text.to_string());
    found.iter().map(owned).collect()
}

/// The same words elsewhere, typed or moved there, are not the range's.
#[test]
fn a_range_goes_with_its_own_text() {
    let text = "aa\nx[{cc}]y\ncc\nlast";
    let delete = json!({ "type": "replace_range", "text": "", "start_paragraph": 1, "start_offset": 1,
        "end_paragraph": 1, "end_offset": 3 });
    let type_it = json!({ "type": "insert_text", "paragraph": 3, "offset": 4, "text": "cc" });
    let was = named(&[("bookmark bk1", "cc"), ("comment 0", "cc")]);

    let mut document = open(&package_of(text), true);
    run(&mut document, delete.clone());
    run(&mut document, type_it);
    assert_eq!(after(&document, "accept_revisions"), named(&[]));
    assert_eq!(after(&document, "reject_revisions"), was);

    let mut document = open(&package_of(text), true);
    run(&mut document, delete);
    move_elements(2, 2, 0)(&mut document);
    assert_eq!(after(&document, "accept_revisions"), named(&[]));
    assert_eq!(after(&document, "reject_revisions"), was);
}

/// The recorded link stands beside the same words as they were.
#[test]
fn a_link_over_a_range_keeps_it() {
    let link = |from: usize, to: usize| -> Box<Edit> {
        let command = json!({ "type": "insert_hyperlink", "url": "https://example.com/",
            "start_paragraph": 1, "start_offset": from, "end_paragraph": 1, "end_offset": to });
        Box::new(move |document| run(document, command.clone()))
    };
    check(&[
        ("a link on it", WHOLE, link(0, 2)),
        ("a link on it", INSIDE, link(2, 4)),
        ("a link over it", INSIDE, link(0, 6)),
        ("a link over an end", INSIDE, link(1, 3)),
    ]);
}

/// Text that was moved and then deleted takes its range with it, but not from
/// the copy that is recorded as deleted.
#[test]
fn a_range_whose_text_is_deleted_after_a_move_goes_back() {
    let mut document = open(&package_of("aa\nx[{cc}]y\nee\nlast"), true);
    move_elements(1, 1, 3)(&mut document);
    let place = (0..document.paragraph_count())
        .rfind(|index| document.rendered_paragraph_text(*index).contains("xccy"))
        .unwrap();
    run(
        &mut document,
        json!({ "type": "replace_range", "text": "", "start_paragraph": place, "start_offset": 1,
            "end_paragraph": place, "end_offset": 3 }),
    );
    assert_eq!(after(&document, "accept_revisions"), named(&[]));
    let was = named(&[("bookmark bk1", "cc"), ("comment 0", "cc")]);
    assert_eq!(after(&document, "reject_revisions"), was);
}

/// Another program names the two copies of a move the same. A deletion and an
/// insertion that only have the same words are not one.
#[test]
fn a_move_of_another_program_keeps_its_ranges() {
    let by = r#"w:author="Alice" w:date="2026-01-01T00:00:00Z""#;
    let copy = |kind: &str, id: usize, name: &str, content: &str| {
        format!(
            r#"<w:p><w:pPr><w:rPr><w:{kind} w:id="{id}" {by}/></w:rPr></w:pPr><w:{kind}RangeStart w:id="{}" w:name="{name}" {by}/><w:{kind} w:id="{}" {by}>{content}</w:{kind}></w:p><w:{kind}RangeEnd w:id="{}"/>"#,
            id + 1,
            id + 2,
            id + 1
        )
    };
    let plain = |id: usize, tag: &str, content: &str| {
        let content = if tag == "del" {
            content
                .replace("w:t>", "w:delText>")
                .replace("<w:t ", "<w:delText ")
        } else {
            content.to_string()
        };
        format!(
            r#"<w:p><w:pPr><w:rPr><w:{tag} w:id="{id}" {by}/></w:rPr></w:pPr><w:{tag} w:id="{}" {by}>{content}</w:{tag}></w:p>"#,
            id + 1
        )
    };
    let open_body = |first: String, second: String| {
        let end = paragraphs("last");
        let between = paragraphs("ee");
        let body = format!(
            "<w:body>{first}{between}{second}{end}{}</w:body>",
            section(1440)
        );
        open(&commented_package(body), false)
    };
    let (marked, bare) = (inline("x[{cc}]y"), inline("xccy"));
    let both = named(&[("bookmark bk1", "cc"), ("comment 0", "cc")]);

    for (from, to) in [(&marked, &bare), (&bare, &marked)] {
        let document = open_body(copy("moveFrom", 10, "m", from), copy("moveTo", 20, "m", to));
        assert_eq!(after(&document, "accept_revisions"), both, "{from}");
        assert_eq!(after(&document, "reject_revisions"), both, "{from}");
    }
    // Nothing says that the one is the other's copy.
    for (tags, ids) in [
        (["moveFrom", "moveTo"], ["m", "n"]),
        (["del", "ins"], ["", ""]),
    ] {
        let write = |at: usize, content: &str| match tags[at] {
            tag @ ("del" | "ins") => plain(10 + 10 * at, tag, content),
            tag => copy(tag, 10 + 10 * at, ids[at], content),
        };
        let document = open_body(write(0, &marked), write(1, &bare));
        assert_eq!(after(&document, "accept_revisions"), named(&[]));
        assert_eq!(after(&document, "reject_revisions"), both);
    }
}

/// Text that is put in beside a range can say the same as what the range is
/// on: which of them goes is not told by the text that is left.
#[test]
fn a_range_stays_beside_the_same_words() {
    let by = r#"w:author="Alice" w:date="2026-01-01T00:00:00Z""#;
    let change = |tag: &str, id: usize, text: &str| {
        let content = match tag {
            "del" => inline(text).replace("w:t", "w:delText"),
            _ => inline(text),
        };
        format!(r#"<w:{tag} w:id="{id}" {by}>{content}</w:{tag}>"#)
    };
    let was = named(&[("bookmark bk1", "cc"), ("comment 0", "cc")]);
    for (tag, decision) in [("ins", "reject_revisions"), ("del", "accept_revisions")] {
        for (before, behind) in [
            ("cc", ""),
            ("", "cc"),
            ("cc", "cc"),
            ("xcc", "ccy"),
            ("x", "ycc"),
        ] {
            let content = [
                change(tag, 10, before),
                inline("[{cc}]"),
                change(tag, 11, behind),
            ];
            let body = body_of(&[&content.concat()]);
            let document = open(&commented_package(body), false);
            assert_eq!(after(&document, decision), was, "{tag} {before} {behind}");
        }
    }
}

/// `bytes` with each part of the file as `edit` makes it of its path and text.
fn with_parts(bytes: &[u8], edit: impl Fn(&str, String) -> String) -> Vec<u8> {
    use std::io::{Read, Write};
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).unwrap();
        let path = file.name().unwrap().to_string();
        let mut content = Vec::new();
        file.read_to_end(&mut content).unwrap();
        if path.ends_with(".xml") {
            content = edit(&path, String::from_utf8(content).unwrap()).into_bytes();
        }
        out.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&content).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// `bytes`, the paragraph of each comment with an id by which other parts can
/// name it.
fn with_paragraph_ids(bytes: &[u8]) -> Vec<u8> {
    with_parts(bytes, |path, content| {
        if path != "word/comments.xml" {
            return content;
        }
        let mut pieces = content.split("<w:p>");
        let mut named = pieces.next().unwrap().replacen(
            "<w:comments ",
            r#"<w:comments xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" "#,
            1,
        );
        for (at, piece) in pieces.enumerate() {
            write!(named, r#"<w:p w14:paraId="0000A00{at}">{piece}"#).unwrap();
        }
        named
    })
}

/// The comments: what each says, what it answers, and the text it is on.
fn threads(document: &WordDocument) -> Vec<String> {
    let ranges = ranges(document);
    let mut threads: Vec<String> = (document.comments.values())
        .map(|comment| {
            let on = ranges.get(&format!("comment {}", comment.id));
            let parent = comment.thread_parent_id.as_ref();
            let answers = parent.and_then(|id| document.comments.get(id));
            let answers = answers.map(|parent| &parent.text);
            let resolved = comment.resolved.unwrap_or(false);
            format!("{} answers {answers:?} on {on:?} {resolved}", comment.text)
        })
        .collect();
    threads.sort();
    threads
}

const REPLY: &str = r#"{ "type": "reply_to_comment", "comment_id": "0", "text": "answer" }"#;
const DECISIONS: [&str; 2] = ["reject_revisions", "accept_revisions"];

/// The threads after each way to decide `document`: all at once and one by
/// one, the file saved and opened in between.
fn threads_once_decided(document: &WordDocument) -> Vec<(String, Vec<String>)> {
    let mut found = Vec::new();
    for name in DECISIONS {
        let mut here = document.clone();
        let mut executor = CommandExecutor::new();
        apply_with(&mut executor, &mut here, &json!({ "type": name })).unwrap();
        let mut decided = vec![
            (name.to_string(), here),
            (
                format!("{name}, reopened"),
                decided(document, name).unwrap(),
            ),
        ];
        for seed in 1..4 {
            let accept = name == "accept_revisions";
            let singly = decided_singly(document, accept, &mut Random(seed)).unwrap();
            decided.push((format!("{name}, one by one {seed}"), singly));
        }
        for (how, document) in decided {
            assert_eq!(faults(&document), Vec::<String>::new(), "{how}");
            assert_eq!(threads(&reopened(&document)), threads(&document), "{how}");
            found.push((how, threads(&document)));
        }
    }
    found
}

/// Answering, resolving and changing a comment leaves it the comment that the
/// old place is of.
#[test]
fn a_comment_that_is_worked_on_after_a_move_keeps_its_text() {
    let table =
        "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"2000\"/></w:tblGrid><w:tr><w:tc><w:tcPr/>";
    let cell = |text: &str| format!("{table}<w:p>{}</w:p></w:tc></w:tr></w:tbl>", inline(text));
    let moved = package_of("one\nmo[ved ]mid\ntwo\nlast");
    let in_table = with_parts(&package_of("one\n[]\nlast"), |path, content| {
        if path != "word/document.xml" {
            return content;
        }
        content.replacen(&paragraphs("[]"), &cell("mo[ved ]mid"), 1)
    });
    let move_down = move_elements(1, 1, 3);
    let to_text: Box<Edit> = Box::new(|document| {
        run(
            document,
            json!({ "type": "convert_table_to_text", "table_order_index": 0, "separator": "tab" }),
        );
    });
    let actions = [
        r#"{ "type": "resolve_comment", "comment_id": "0", "resolved": true }"#,
        r#"{ "type": "update_comment", "comment_id": "0", "text": "changed" }"#,
        REPLY,
    ];
    for (edit, bytes) in [(&move_down, &moved), (&to_text, &in_table)] {
        for bytes in [bytes.clone(), with_paragraph_ids(bytes)] {
            for count in 1..=actions.len() {
                let act = |document: &mut WordDocument| {
                    for action in &actions[actions.len() - count..] {
                        run(document, serde_json::from_str(action).unwrap());
                    }
                };
                let mut plain = open(&bytes, false);
                act(&mut plain);
                let expected = threads(&plain);
                for is_reopened in [false, true] {
                    let mut document = open(&bytes, true);
                    edit(&mut document);
                    if is_reopened {
                        document = reopened(&document);
                    }
                    act(&mut document);
                    assert_eq!(faults(&document), Vec::<String>::new());
                    for (how, found) in threads_once_decided(&document) {
                        assert_eq!(found, expected, "{how}, {count} actions");
                    }
                }
            }
        }
    }
}

/// One that this editor made, in a file that had none.
#[test]
fn a_comment_made_here_keeps_its_text_when_it_is_answered() {
    let mut document = open(&package_of("one\nmoved mid\ntwo\nlast"), true);
    run(
        &mut document,
        json!({ "type": "add_comment", "start_paragraph": 1, "start_offset": 2,
            "end_paragraph": 1, "end_offset": 6, "text": "why?" }),
    );
    let id = document.comments.keys().next().unwrap().clone();
    let reply = json!({ "type": "reply_to_comment", "comment_id": id, "text": "answer" });
    let mut plain = document.clone();
    run(&mut plain, reply.clone());
    move_elements(1, 1, 3)(&mut document);
    run(&mut document, reply);
    for (how, found) in threads_once_decided(&document) {
        assert_eq!(found, threads(&plain), "{how}");
    }
}

/// A reply is where its comment is, whatever happens to that in between.
#[test]
fn a_reply_goes_wherever_its_comment_goes() {
    let bytes = package_of("one\nmo[ved ]mid\ntwo\nlast");
    let reply = || -> Box<Edit> {
        Box::new(|document| run(document, serde_json::from_str(REPLY).unwrap()))
    };
    let mut plain = open(&bytes, false);
    reply()(&mut plain);
    let once = || move_text("moved mid", "last");
    let again = || move_text("moved mid", "one");
    let last = || move_text("last", "one");
    for (what, edits) in [
        ("before", vec![reply(), once()]),
        ("before both", vec![reply(), once(), again()]),
        ("between", vec![once(), reply(), again()]),
        ("behind", vec![once(), again(), reply()]),
        ("between others", vec![once(), reply(), last()]),
    ] {
        let mut document = open(&bytes, true);
        edits.iter().for_each(|edit| edit(&mut document));
        for (how, found) in threads_once_decided(&document) {
            assert_eq!(found, threads(&plain), "{what}, {how}");
        }
    }
}

/// The copy goes with the reply, and both go back.
#[test]
fn a_reply_goes_back_with_a_comment_whose_moved_text_is_deleted() {
    let bytes = package_of("one\nx[cc]y\ntwo\nlast");
    let mut plain = open(&bytes, false);
    run(&mut plain, serde_json::from_str(REPLY).unwrap());
    let mut document = open(&bytes, true);
    move_elements(1, 1, 3)(&mut document);
    run(&mut document, serde_json::from_str(REPLY).unwrap());
    let place = (0..document.paragraph_count())
        .rfind(|index| document.rendered_paragraph_text(*index).contains("xccy"))
        .unwrap();
    run(
        &mut document,
        json!({ "type": "replace_range", "text": "", "start_paragraph": place, "start_offset": 1,
            "end_paragraph": place, "end_offset": 3 }),
    );
    assert_eq!(faults(&document), Vec::<String>::new());
    let rejected = decided(&document, "reject_revisions").unwrap();
    assert_eq!(threads(&rejected), threads(&plain));
}

/// The comment, its reply and the hidden places are gone for good.
#[test]
fn a_comment_deleted_after_a_move_does_not_come_back() {
    for bytes in [
        package_of("one\nmo[ved ]mid\ntwo\nlast"),
        with_paragraph_ids(&package_of("one\nmo[ved ]mid\ntwo\nlast")),
    ] {
        let mut document = open(&bytes, true);
        move_elements(1, 1, 3)(&mut document);
        run(&mut document, serde_json::from_str(REPLY).unwrap());
        run(
            &mut document,
            json!({ "type": "delete_comment", "comment_id": "0" }),
        );
        for (how, found) in threads_once_decided(&document) {
            assert_eq!(found, Vec::<String>::new(), "{how}");
        }
        // A new comment is not the one that was there.
        run(
            &mut document,
            json!({ "type": "add_comment", "start_paragraph": 0, "start_offset": 0,
                "end_paragraph": 0, "end_offset": 3, "text": "new" }),
        );
        let id = document.comments.keys().next().unwrap().clone();
        run(
            &mut document,
            json!({ "type": "resolve_comment", "comment_id": id, "resolved": false }),
        );
        for (how, found) in threads_once_decided(&document) {
            assert_eq!(found, threads(&document), "{how}");
            assert!(found[0].contains("\"one\""), "{found:?}");
        }
    }
}

/// Two comments that say the same, whose ids another program gives anew.
#[test]
fn comments_that_say_the_same_are_told_apart() {
    let content = [
        "<w:p><w:r><w:t>one</w:t></w:r></w:p><w:p>".to_string(),
        commented(0, "<w:r><w:t>first</w:t></w:r>"),
        "<w:r><w:t>, </w:t></w:r>".into(),
        commented(1, "<w:r><w:t>second</w:t></w:r>"),
        "</w:p>".into(),
        paragraphs("two\nlast"),
        section(1440),
    ];
    let bytes = commented_package(format!("<w:body>{}</w:body>", content.concat()));
    for bytes in [bytes.clone(), with_paragraph_ids(&bytes)] {
        let before = ranges(&open(&bytes, false));
        let mut document = open(&bytes, true);
        move_elements(1, 1, 3)(&mut document);
        for id in ["1", "0"] {
            let update =
                json!({ "type": "update_comment", "comment_id": id, "text": "now the same" });
            run(&mut document, update);
        }
        let saved = document.export_docx().unwrap();
        let swapped = with_parts(&saved, |path, content| {
            let mut content = content;
            if path == "word/document.xml" || path == "word/comments.xml" {
                for tag in [
                    "commentRangeStart",
                    "commentRangeEnd",
                    "commentReference",
                    "comment",
                ] {
                    let of = |id: &str| format!(r#"<w:{tag} w:id="{id}""#);
                    content = (content.replace(&of("0"), &of("9")))
                        .replace(&of("1"), &of("0"))
                        .replace(&of("9"), &of("1"));
                }
            }
            content
        });
        for name in DECISIONS {
            assert_eq!(after(&open(&saved, false), name), before, "{name}");
            let swapped = after(&open(&swapped, false), name);
            assert_eq!(swapped["comment 1"], before["comment 0"], "{name}");
            assert_eq!(swapped["comment 0"], before["comment 1"], "{name}");
        }
    }
}

/// Undo takes the ids that the move gave the comments back as well.
#[test]
fn a_move_and_a_reply_are_undone() {
    let mut document = open(&package_of("one\nmo[ved ]mid\ntwo\nlast"), true);
    let before = saved(&document);
    let mut executor = CommandExecutor::new();
    let convert = json!({ "type": "convert_text_to_table", "start_paragraph": 1,
        "end_paragraph": 1, "separator": "tab" });
    let commands = [
        convert,
        serde_json::from_str(REPLY).unwrap(),
        json!({ "type": "reject_revisions" }),
    ];
    for command in &commands {
        apply_with(&mut executor, &mut document, command).unwrap();
    }
    let after = saved(&document);
    let mut selection = None;
    while executor
        .undo(&mut CommandContext::new(&mut document, &mut selection))
        .unwrap()
    {}
    assert_eq!(unlike(&before, &saved(&document)), Vec::<String>::new());
    while executor
        .redo(&mut CommandContext::new(&mut document, &mut selection))
        .unwrap()
    {}
    assert_eq!(unlike(&after, &saved(&document)), Vec::<String>::new());
}

/// "one", "mv" with the footnote 1, which says `note`, "two" and "last".
fn package_with_note(note: &str) -> Vec<u8> {
    let reference = r#"<w:r><w:t>mv</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r>"#;
    let [first, rest] = ["one", "two\nlast"].map(paragraphs);
    let body = format!(
        "<w:body>{first}<w:p>{reference}</w:p>{rest}{}</w:body>",
        section(1440)
    );
    let note = format!(r#"<w:footnote w:id="1">{}</w:footnote>"#, paragraphs(note));
    let comment =
        r#"<w:comment w:id="0" w:author="Alice"><w:p><w:r><w:t>why?</w:t></w:r></w:p></w:comment>"#;
    let comment = if note.contains("commentReference") {
        comment
    } else {
        ""
    };
    package(
        &[
            ("document", "document", "document.main", body),
            ("footnotes", "footnotes", "footnotes", note),
            ("comments", "comments", "comments", comment.into()),
        ],
        0,
        0,
    )
}

/// A note whose mark moves is in the file twice, and only one can have the
/// comment or bookmark that is in it.
#[test]
fn a_note_that_moves_keeps_what_marks_its_text() {
    let mut wrong = String::new();
    for (name, edit) in [
        ("down", move_elements(1, 1, 3)),
        ("up", move_elements(1, 1, 0)),
        (
            "to a table",
            Box::new(|document: &mut WordDocument| {
                run(
                    document,
                    json!({ "type": "convert_text_to_table", "start_paragraph": 1,
                        "end_paragraph": 1, "separator": "tab" }),
                );
            }) as Box<Edit>,
        ),
        (
            "to an endnote",
            Box::new(|document: &mut WordDocument| {
                run(
                    document,
                    json!({ "type": "convert_footnote_to_endnote", "footnote_id": "1" }),
                );
            }),
        ),
    ] {
        for note in [
            "a [no]te",
            "[note]",
            "a {no}te",
            "{note}",
            "a [{no}]te",
            "a {no\nmo}re",
        ] {
            let bytes = package_with_note(note);
            for fault in wrong_with(&bytes, &*edit) {
                writeln!(wrong, "{name}, {note:?}: {fault}").unwrap();
            }
            // Undo and redo give the file as it was, decided or not.
            let mut document = open(&bytes, true);
            let before = saved(&document);
            let mut executor = CommandExecutor::new();
            let commands: &[Value] = match name {
                "to a table" => &[
                    json!({ "type": "convert_text_to_table", "start_paragraph": 1,
                    "end_paragraph": 1, "separator": "tab" }),
                ],
                "to an endnote" => {
                    &[json!({ "type": "convert_footnote_to_endnote", "footnote_id": "1" })]
                }
                _ => continue,
            };
            let reject = json!({ "type": "reject_revisions" });
            for command in commands.iter().chain([&reject]) {
                apply_with(&mut executor, &mut document, command).unwrap();
            }
            let after = saved(&document);
            let mut selection = None;
            while executor
                .undo(&mut CommandContext::new(&mut document, &mut selection))
                .unwrap()
            {}
            for fault in unlike(&before, &saved(&document)) {
                writeln!(wrong, "{name}, {note:?}, undone: {fault}").unwrap();
            }
            while executor
                .redo(&mut CommandContext::new(&mut document, &mut selection))
                .unwrap()
            {}
            for fault in unlike(&after, &saved(&document)) {
                writeln!(wrong, "{name}, {note:?}, done again: {fault}").unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// The same when paragraphs with a note each move together.
#[test]
fn notes_that_move_together_keep_what_marks_their_text() {
    let bytes = package_with_note("a {no}te");
    let text = ["a {no}te", "{other}", "no mark"].map(package_with_note);
    let mark = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
    let bytes = with_parts(&bytes, |path, content| match path {
        "word/document.xml" => {
            let more = [2, 3].map(|id| {
                let mark = mark.replace("\"1\"", &format!("\"{id}\""));
                format!("<w:p><w:r><w:t>mv{id}</w:t></w:r>{mark}</w:p>")
            });
            let at = content.find("two").unwrap();
            let at = content[..at].rfind("<w:p>").unwrap();
            format!("{}{}{}", &content[..at], more.concat(), &content[at..])
        }
        "word/footnotes.xml" => {
            let notes = text.iter().enumerate().skip(1).map(|(at, bytes)| {
                let part = String::from_utf8(part_of_file(bytes, path)).unwrap();
                let start = part.find(r#"<w:footnote w:id="1">"#).unwrap();
                let end = part.rfind("</w:footnotes>").unwrap();
                part[start..end]
                    .replace(
                        r#"<w:footnote w:id="1">"#,
                        &format!(r#"<w:footnote w:id="{}">"#, at + 1),
                    )
                    .replace("\"40\"", &format!("\"{}\"", 40 + at))
                    .replace("\"bk1\"", &format!("\"bk{}\"", at + 1))
            });
            content.replace(
                "</w:footnotes>",
                &(notes.collect::<String>() + "</w:footnotes>"),
            )
        }
        _ => content,
    });
    assert_eq!(ranges(&open(&bytes, false)).len(), 2);
    for (start, end, before) in [(1, 3, 0), (1, 3, 5), (2, 3, 1), (0, 1, 4)] {
        let wrong = wrong_with(&bytes, &*move_elements(start, end, before));
        assert!(wrong.is_empty(), "{start}-{end} to {before}: {wrong:#?}");
    }
}

/// The same for a note that is not in the file yet but for a recorded change.
#[test]
fn a_recorded_note_that_is_converted_is_in_the_file_once() {
    let mark = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
    let inserted =
        format!(r#"<w:ins w:id="90" w:author="Me" w:date="2026-01-01T00:00:00Z">{mark}</w:ins>"#);
    for note in ["a [no]te", "a {no}te", "[{note}]"] {
        let bytes = with_parts(&package_with_note(note), |path, content| match path {
            "word/document.xml" => content.replace(mark, &inserted),
            _ => content,
        });
        let text = ranges(&open(&bytes, true));
        let mut document = open(&bytes, true);
        run(
            &mut document,
            json!({ "type": "convert_footnote_to_endnote", "footnote_id": "1" }),
        );
        assert_eq!(faults(&document), Vec::<String>::new(), "{note:?}");
        assert_eq!(ranges(&document), text, "{note:?}");
        for name in DECISIONS {
            let found = after(&document, name);
            if name.starts_with("accept") {
                assert_eq!(found, text, "{note:?} {name}");
            } else {
                assert!(found.is_empty(), "{note:?} {name}: {found:?}");
            }
        }
    }
}

/// Copies the paragraph that says `text` with everything in it, hidden places
/// too, to the end of a saved file, as one that pastes into the file does: a
/// name that is there already gets an end.
fn with_pasted_copy(bytes: &[u8], copied: &str) -> Vec<u8> {
    let taken = String::from_utf8(part_of_file(bytes, "word/document.xml")).unwrap();
    with_parts(bytes, |path, content| {
        if path != "word/document.xml" {
            return content;
        }
        let mut copy = copied.to_string();
        for (at, start) in copied.split("<w:bookmarkStart ").skip(1).enumerate() {
            let value = |name: &str| {
                let rest = start.split_once(&format!("{name}=\"")).unwrap().1;
                rest.split_once('"').unwrap().0
            };
            let (id, name) = (value("w:id"), value("w:name"));
            let new = if taken.contains(&format!("\"{name}\"")) {
                format!("{name}_jade1")
            } else {
                name.to_string()
            };
            copy = copy.replace(&format!("\"{name}\""), &format!("\"{new}\""));
            for tag in ["bookmarkStart", "bookmarkEnd"] {
                copy = copy.replace(
                    &format!(r#"<w:{tag} w:id="{id}""#),
                    &format!(r#"<w:{tag} w:id="{}""#, 900 + at),
                );
            }
        }
        let end = content.rfind("<w:sectPr").unwrap();
        format!("{}{copy}{}", &content[..end], &content[end..])
    })
}

fn part_of_file(bytes: &[u8], path: &str) -> Vec<u8> {
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut content = Vec::new();
    archive
        .by_name(path)
        .unwrap()
        .read_to_end(&mut content)
        .unwrap();
    content
}

/// What a copy over the old place of a moved paragraph has in the file: the
/// deleted copy without its mark, as text.
fn copy_over_an_old_place(document: &WordDocument) -> String {
    let xml = document.raw_document.as_ref().unwrap().to_string().unwrap();
    let start = xml[..xml.find(r#"w:name="_Was"#).unwrap()]
        .rfind("<w:p>")
        .unwrap();
    let end = start + xml[start..].find("</w:p>").unwrap() + "</w:p>".len();
    let paragraph = xml[start..end].replace("w:delText", "w:t");
    // Only what says that it is deleted goes.
    let pieces = paragraph.split_inclusive('>');
    let (mut copy, mut in_properties) = (String::new(), false);
    for piece in pieces {
        in_properties |= piece.ends_with("<w:pPr>");
        let tag = piece.rfind('<').map_or("", |at| &piece[at..]);
        let is_mark = tag.starts_with("<w:del ") || tag == "</w:del>";
        if !in_properties {
            copy += if is_mark {
                &piece[..piece.len() - tag.len()]
            } else {
                piece
            };
        }
        in_properties &= !piece.ends_with("</w:pPr>");
    }
    copy
}

fn hidden_places(document: &WordDocument) -> Vec<String> {
    let xml = document.raw_document.as_ref().unwrap().to_string().unwrap();
    let names = xml.split("w:name=\"_Was").skip(1);
    names
        .map(|name| name.split('"').next().unwrap().to_string())
        .collect()
}

/// A file in which a copy has the name of an old place with an end of its own,
/// with the deleted text or, as when what is shown is copied, without.
#[test]
fn a_copy_of_an_old_place_is_none() {
    let mut wrong = String::new();
    for text in ["one\nmo[ved ]mid\ntwo\nlast", "one\nmo{ved }mid\ntwo\nlast"] {
        let bytes = package_of(text);
        let mut document = open(&bytes, true);
        move_elements(1, 1, 3)(&mut document);
        let copy = copy_over_an_old_place(&document);
        let without_text = ["mo", "ved ", "mid"]
            .iter()
            .fold(copy.clone(), |copy, text| {
                copy.replace(&format!(">{text}<"), "><")
            });
        assert!(copy.contains("_Was") && without_text != copy);
        for copy in [&copy, &without_text] {
            let pasted = with_pasted_copy(&document.export_docx().unwrap(), copy);
            for (name, expected) in [
                ("reject_revisions", open(&bytes, false)),
                (
                    "accept_revisions",
                    decided(&document, "accept_revisions").unwrap(),
                ),
            ] {
                let mut done = decided(&open(&pasted, false), name).unwrap();
                done.set_revision_session(None);
                let count = expected.paragraph_count();
                let places = |document: &WordDocument| -> Vec<Vec<(String, usize, usize)>> {
                    (0..count)
                        .map(|at| {
                            let ranges = &document.paragraph(at).unwrap().comment_ranges;
                            (ranges.iter())
                                .map(|range| (range.id.clone(), range.start, range.end))
                                .collect()
                        })
                        .collect()
                };
                if places(&done) != places(&expected)
                    || ranges_named(&done) != ranges_named(&expected)
                {
                    writeln!(wrong, "{text:?} {name}: {:?}", ranges_named(&done)).unwrap();
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// The ranges but for hidden places that are not decided.
fn ranges_named(document: &WordDocument) -> BTreeMap<String, String> {
    let mut ranges = ranges(document);
    ranges.retain(|name, _| !name.contains("_Was"));
    ranges
}

/// Nor does an edit of the file leave one in it, here or in another document.
#[test]
fn an_edit_of_the_file_brings_no_old_places() {
    for text in ["one\nmo[ved ]mid\ntwo\nlast", "one\nmo{ved }mid\ntwo\nlast"] {
        let mut document = open(&package_of(text), true);
        move_elements(1, 1, 3)(&mut document);
        document.set_revision_session(None);
        let copied = copy_over_an_old_place(&document);
        for mut target in [document.clone(), open(&package_of("else\nwhere"), false)] {
            let own = hidden_places(&target);
            let expected = target.export_docx().unwrap();
            let pasted = open(&with_pasted_copy(&expected, &copied), false);
            let snapshot = pasted.snapshot_to_replace(&target).unwrap();
            let edit = crate::commands::snapshot_edit::package_edit_command(
                expected,
                Vec::new(),
                snapshot,
                None,
            );
            let mut selection = None;
            CommandExecutor::new()
                .execute(edit, &mut CommandContext::new(&mut target, &mut selection))
                .unwrap();
            assert_eq!(hidden_places(&target), own, "{text:?}");
            assert_eq!(faults(&target), Vec::<String>::new());
            assert!(block_text(stories(&target)[0].1.root()).ends_with("moved mid"));
        }
    }
}

/// A copied drawing has none of the places that are in its text.
#[test]
fn a_copied_text_box_brings_no_old_places() {
    use super::super::FloatingObjectKind;
    let boxed = text_box(1, &paragraphs("xx[cc]yy\nee"));
    let mut document = open(&commented_package(body_of(&[&boxed])), true);
    record(&mut document, |document| {
        let mut rewrite: rewrite::XmlRewrite = Box::new(|xml, _| {
            swap_paragraphs(first(xml, "w:txbxContent"));
            Ok(rewrite::CaretAfter::Keep)
        });
        document.rewrite_document_xml(&mut rewrite).unwrap();
    });
    document.set_revision_session(None);
    let own = hidden_places(&document);
    assert!(!own.is_empty());
    let is_box = |paragraph: usize| {
        let paragraph = document.paragraph(paragraph)?;
        paragraph.runs.iter().position(|run| run.text_box.is_some())
    };
    let (paragraph_index, run_index) = (0..document.paragraph_count())
        .find_map(|paragraph| Some((paragraph, is_box(paragraph)?)))
        .unwrap();
    let clip = document
        .copy_object(FloatingObjectTarget {
            paragraph_index,
            run_index,
            kind: FloatingObjectKind::TextBox,
        })
        .unwrap();
    let last = (0..document.paragraph_count())
        .rfind(|index| document.is_body_paragraph_surface(*index))
        .unwrap();
    document.insert_object_clip_at(last, 0, &clip).unwrap();
    assert_eq!(hidden_places(&document), own);
}
