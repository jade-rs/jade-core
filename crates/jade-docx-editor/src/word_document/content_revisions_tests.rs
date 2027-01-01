//! Rejecting what a compared edit recorded gives the document before it,
//! accepting it the document the edit makes with nothing recorded.

use super::*;
use crate::commands::hyperlink::InsertHyperlinkCommand;
use crate::commands::{CommandContext, CommandExecutor};
use crate::headless_api::{apply_headless_commands_to_document, apply_headless_text_replacement};
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
use serde_json::{json, Value};

const BODY: &str = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Title one</w:t></w:r></w:p>
<w:p><w:r><w:t xml:space="preserve">The party shall </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>pay</w:t></w:r><w:r><w:t xml:space="preserve"> the fee</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:t xml:space="preserve"> on demand.</w:t></w:r></w:p>
<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>ROWS</w:tbl>
<w:p><w:commentRangeStart w:id="4"/><w:r><w:t>b,two,x</w:t></w:r><w:commentRangeEnd w:id="4"/><w:r><w:commentReference w:id="4"/></w:r></w:p><w:p><w:r><w:t>a,one,y</w:t></w:r></w:p>
<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple><w:r><w:t xml:space="preserve"> of the contract</w:t></w:r></w:p>
<w:p><w:r><w:t>last words</w:t></w:r></w:p>"#;

const NOTE: &str = r#"<w:r><w:t xml:space="preserve"> see the annex</w:t></w:r>"#;

fn contract(body: &str) -> Vec<u8> {
    contract_with_note(body, NOTE)
}

/// [`contract`] with `note` after the footnote's number.
fn contract_with_note(body: &str, note: &str) -> Vec<u8> {
    let rows: String = [["c1", "z", "3"], ["b1", "y", "2"], ["a1", "x", "1"]]
        .iter()
        .map(|row| {
            let cells: String = row
                .iter()
                .map(|text| {
                    format!(
                        r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
                    )
                })
                .collect();
            format!("<w:tr>{cells}</w:tr>")
        })
        .collect();
    let namespace = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let relationships = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let types = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let file = |root: &str, body: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><w:{root} xmlns:w="{namespace}" xmlns:r="{relationships}">{body}</w:{root}>"#
        )
    };
    let body = format!(
        r#"<w:body>{}<w:sectPr><w:footerReference w:type="default" r:id="rId3"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body>"#,
        body.replace("ROWS", &rows)
    );
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{types}.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="{types}.footnotes+xml"/><Override PartName="/word/footer1.xml" ContentType="{types}.footer+xml"/><Override PartName="/word/comments.xml" ContentType="{types}.comments+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{relationships}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId2" Type="{relationships}/footnotes" Target="footnotes.xml"/><Relationship Id="rId3" Type="{relationships}/footer" Target="footer1.xml"/><Relationship Id="rId4" Type="{relationships}/comments" Target="comments.xml"/></Relationships>"#
            ),
        ),
        ("word/document.xml", file("document", &body)),
        (
            "word/footnotes.xml",
            file(
                "footnotes",
                &format!(
                    r#"<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r>{note}</w:p></w:footnote>"#
                ),
            ),
        ),
        (
            "word/comments.xml",
            file(
                "comments",
                r#"<w:comment w:id="4" w:author="Reviewer"><w:p><w:r><w:t>check this</w:t></w:r></w:p></w:comment>"#,
            ),
        ),
        (
            "word/footer1.xml",
            file(
                "ftr",
                r#"<w:p><w:r><w:t xml:space="preserve">Sheet </w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>"#,
            ),
        ),
    ];
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (path, content) in parts {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn open(recording: bool) -> WordDocument {
    open_body(BODY, recording)
}

fn open_body(body: &str, recording: bool) -> WordDocument {
    let mut document =
        super::super::rewrite::run_ready(WordDocument::load(&contract(body), &Options::default()))
            .unwrap();
    if recording {
        document.set_revision_session(Some(RevisionSession {
            author: Some("Reviewer".into()),
            ..Default::default()
        }));
    }
    document
}

/// A link in place of a word leaves the control beside it as it was.
#[test]
fn a_link_in_place_of_a_word_leaves_the_rest_of_its_paragraph() {
    let body = r#"<w:p><w:sdt><w:sdtPr><w:id w:val="7"/></w:sdtPr><w:sdtContent><w:r><w:t>Seller</w:t></w:r></w:sdtContent></w:sdt><w:r><w:t xml:space="preserve"> shall pay it</w:t></w:r></w:p>"#;
    let at = "Seller shall ".len();
    let range = SelectionRange::new(
        TextPosition::new(0, at),
        TextPosition::new(0, at + "pay".len()),
    );
    for recording in [false, true] {
        let mut document = open_body(body, recording);
        let link =
            InsertHyperlinkCommand::new(range, Some("give".into()), "https://a.test/".into(), None);
        CommandExecutor::new()
            .execute(
                Box::new(link),
                &mut CommandContext::new(&mut document, &mut Some(range)),
            )
            .unwrap();
        let xml = document.raw_document.as_ref().unwrap().to_string().unwrap();
        assert!(xml.contains(">Seller</w:t></w:r></w:sdtContent>"), "{xml}");
        assert_eq!(
            xml.matches("<w:del ").count(),
            usize::from(recording),
            "{xml}"
        );
        assert_eq!(
            xml.matches("<w:ins ").count(),
            usize::from(recording),
            "{xml}"
        );
    }
}

/// The caret goes to the section after the break, not into the note before it.
#[test]
fn a_section_break_after_a_footnote_goes_on_in_the_body() {
    let body = r#"<w:p><w:r><w:t>one</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:t>two</w:t></w:r></w:p>"#;
    for recording in [false, true] {
        let mut document = open_body(body, recording);
        let command = json!({ "type": "insert_section_break", "paragraph": 0, "offset": "one".len(), "break_type": "next_page" });
        let selection = crate::headless_api::apply_headless_commands_with_executor_to_document(
            &mut document,
            &mut CommandExecutor::new(),
            None,
            &HeadlessEditRequest {
                commands: vec![serde_json::from_value(command).unwrap()],
            },
        )
        .unwrap();
        let caret = selection.unwrap().focus;
        assert_eq!((caret.paragraph, caret.offset), (1, 0));
        assert!(document.is_body_paragraph_surface(1));
        let mut document = open_body(body, recording);
        let after = document
            .insert_section_break_at(0, "one".len() + 1, SectionBreakType::NextPage)
            .unwrap();
        assert!(document.is_body_paragraph_surface(after), "{after}");
    }
}

/// An edit that writes a paragraph anew can put a bookmark elsewhere in it.
/// The text it took out is still marked.
#[test]
fn text_taken_out_beside_a_moved_bookmark_is_marked() {
    let place = r#"<w:bookmarkStart w:id="1" w:name="place"/><w:bookmarkEnd w:id="1"/>"#;
    let run = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let before = format!("<w:p>{place}{}</w:p>", run("one two three four"));
    let after = format!("<w:p>{}{place}</w:p>", run("one three"));
    let mut document = open_body(&before, true);
    document
        .recording_by_comparison::<_, String>(&mut None, |document, _| {
            let xml = document.raw_document.as_ref().unwrap().to_string().unwrap();
            let start = xml.find("<w:p>").unwrap();
            let end = xml.find("</w:p>").unwrap() + "</w:p>".len();
            let xml = format!("{}{after}{}", &xml[..start], &xml[end..]);
            document.raw_document = Some(DocxXmlDocument::parse(&xml).unwrap());
            Ok(())
        })
        .unwrap();
    let xml = document.raw_document.as_ref().unwrap().to_string().unwrap();
    let deleted: Vec<&str> = xml
        .split("<w:delText")
        .skip(1)
        .map(|rest| &rest[rest.find('>').unwrap() + 1..rest.find('<').unwrap()])
        .collect();
    assert_eq!(deleted.concat().replace(' ', ""), "twofour", "{xml}");
}

/// What a reader sees in every story: the text with its character formatting,
/// the paragraphs, cells, fields and objects.
fn content(document: &WordDocument) -> Vec<(String, String)> {
    fn write(element: &XmlElement, format: &str, out: &mut String) {
        let children = |format: &str, out: &mut String| {
            elements(&element.children).for_each(|child| write(child, format, out));
        };
        match element.name.as_str() {
            "w:pPr" | "w:rPr" | "w:tblPr" | "w:tblGrid" | "w:sectPr" => {}
            "w:tcPr" | "w:trPr" => out.extend(
                elements(&element.children)
                    .filter(|child| {
                        matches!(
                            child.name.as_str(),
                            "w:cellIns" | "w:cellDel" | "w:ins" | "w:del"
                        )
                    })
                    .map(|child| format!("[{}]", child.name)),
            ),
            "w:tr" => {
                out.push_str("\n|");
                children(format, out);
            }
            "w:tc" => {
                children(format, out);
                out.push('|');
            }
            "w:p" | "m:oMathPara" => {
                children(format, out);
                if child(element, "m:oMathPara").is_some() {
                    // It ended the line.
                    return;
                }
                out.push('\n');
            }
            "w:r" => {
                let format = child(element, "w:rPr").map_or(String::new(), |properties| {
                    elements(&properties.children)
                        .map(|property| property.name.trim_start_matches("w:").to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                });
                children(&format, out);
            }
            "w:t" | "m:t" | "w:instrText" => {
                for node in &element.children {
                    if let XmlNode::Text(text) = node {
                        for character in text.chars() {
                            out.push(character);
                            if !format.is_empty() && element.name == "w:t" {
                                out.push_str(&format!("<{format}>"));
                            }
                        }
                    }
                }
            }
            "w:fldSimple" => {
                out.push_str(&format!("{{{}:", attribute(element, "w:instr").unwrap()));
                children(format, out);
                out.push('}');
            }
            "w:fldChar" => out.push_str(match attribute(element, "w:fldCharType") {
                Some("begin") => "{",
                Some("separate") => ":",
                _ => "}",
            }),
            "w:footnoteReference" | "w:endnoteReference" => out.push('*'),
            "w:commentReference" => out.push('@'),
            "w:drawing" => out.push('#'),
            name @ ("w:ins" | "w:del") => {
                out.push_str(&format!("[{name}"));
                children(format, out);
                out.push(']');
            }
            _ => children(format, out),
        }
    }
    let mut stories = vec![("word/document.xml".to_string(), {
        let mut out = String::new();
        write(document.raw_document.as_ref().unwrap().root(), "", &mut out);
        out
    })];
    for path in document.compared_part_paths() {
        let xml = document.read_xml_part_content(&path).unwrap();
        let mut out = String::new();
        write(DocxXmlDocument::parse(&xml).unwrap().root(), "", &mut out);
        stories.push((path, out));
    }
    // The comments the text refers to. One whose text is gone is not shown.
    let xml = document.read_xml_part_content("word/comments.xml").unwrap();
    let comments = DocxXmlDocument::parse(&xml).unwrap();
    let mut out = String::new();
    for id in document.referenced_comment_ids() {
        let comment = elements(&comments.root().children)
            .find(|comment| attribute(comment, "w:id") == Some(&id))
            .unwrap_or_else(|| panic!("comment {id} is missing"));
        write(comment, "", &mut out);
    }
    stories.push(("word/comments.xml".to_string(), out));
    stories
}

fn content_is_unmarked(document: &WordDocument) -> bool {
    content(document)
        .iter()
        .all(|(_, content)| !content.contains("[w:"))
}

fn apply(document: &mut WordDocument, command: &Value) -> Result<(), String> {
    if command["type"] == "insert_hyperlink" {
        let position = |offset: &str| {
            TextPosition::new(
                command["start_paragraph"].as_u64().unwrap() as usize,
                command[offset].as_u64().unwrap() as usize,
            )
        };
        let range = SelectionRange::new(position("start_offset"), position("end_offset"));
        let text = |name: &str| command[name].as_str().unwrap().to_string();
        let link = InsertHyperlinkCommand::new(range, Some(text("text")), text("target"), None);
        let mut selection = Some(range);
        return CommandExecutor::new()
            .execute(
                Box::new(link),
                &mut CommandContext::new(document, &mut selection),
            )
            .map_err(|error| error.to_string());
    }
    apply_headless_commands_to_document(
        document,
        &HeadlessEditRequest {
            commands: vec![serde_json::from_value(command.clone()).map_err(|e| e.to_string())?],
        },
    )
    .map_err(|error| error.to_string())
}

fn paragraph(document: &WordDocument, text: &str) -> usize {
    (0..document.paragraph_count())
        .find(|&index| {
            document
                .paragraph(index)
                .is_some_and(|paragraph| paragraph.runs.iter().any(|run| run.text.contains(text)))
        })
        .unwrap()
}

/// The edits by name, each with whether it is one the test expects a mark of.
fn edits() -> Vec<Value> {
    let document = open(false);
    let title = paragraph(&document, "Title");
    let party = paragraph(&document, "The party");
    let list = paragraph(&document, "b,two");
    let page = paragraph(&document, "of the contract");
    let range = |start: usize, end: usize| {
        json!({ "start_paragraph": party, "end_paragraph": party,
            "start_offset": start, "end_offset": end })
    };
    let at = |offset: usize| json!({ "paragraph": party, "offset": offset });
    let with = |mut base: Value, more: Value| {
        for (key, value) in more.as_object().unwrap() {
            base[key] = value.clone();
        }
        base
    };
    let equation = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath>"#;
    vec![
        with(
            range(4, 19),
            json!({ "type": "change_case", "mode": "upper" }),
        ),
        with(
            range(4, 9),
            json!({ "type": "insert_hyperlink", "text": "party", "target": "https://example.com/" }),
        ),
        with(
            range(4, 9),
            json!({ "type": "insert_hyperlink", "text": "a link", "target": "https://example.com/" }),
        ),
        with(
            range(4, 9),
            json!({ "type": "insert_field", "kind": "date", "cached_text": "2026" }),
        ),
        with(
            range(4, 4),
            json!({ "type": "insert_field", "kind": "page", "cached_text": "7" }),
        ),
        with(
            at(4),
            json!({ "type": "insert_equation", "omml": equation, "placement": "inline" }),
        ),
        with(
            at(4),
            json!({ "type": "insert_equation", "omml": format!("{}{equation}</m:oMathPara>", equation.split_once("><").unwrap().0.replace("oMath ", "oMathPara ") + ">"), "placement": "block" }),
        ),
        with(
            at(4),
            json!({ "type": "insert_shape", "shape": "rectangle", "width_px": 40,
            "height_px": 20, "border_width_px": 1, "text": "boxed" }),
        ),
        json!({ "type": "insert_table", "after_paragraph": party, "caret_offset": 4, "rows": 2, "columns": 2 }),
        json!({ "type": "insert_table", "after_paragraph": party, "rows": 2, "columns": 2 }),
        json!({ "type": "update_footnote", "footnote_id": "1", "text": "see another annex" }),
        json!({ "type": "delete_footnote", "footnote_id": "1" }),
        json!({ "type": "convert_footnote_to_endnote", "footnote_id": "1" }),
        json!({ "type": "insert_table_column", "table_order_index": 0, "column_index": 1 }),
        json!({ "type": "insert_table_column", "table_order_index": 0, "column_index": 3 }),
        json!({ "type": "delete_table_column", "table_order_index": 0, "column_index": 0 }),
        json!({ "type": "delete_table_column", "table_order_index": 0, "column_index": 2 }),
        json!({ "type": "delete_table_cell", "table_order_index": 0, "row": 1, "column": 1, "direction": "shift_left" }),
        json!({ "type": "delete_table_cell", "table_order_index": 0, "row": 1, "column": 1, "direction": "shift_up" }),
        json!({ "type": "insert_table_cell", "table_order_index": 0, "row": 1, "column": 1, "direction": "shift_right" }),
        json!({ "type": "insert_table_cell", "table_order_index": 0, "row": 1, "column": 1, "direction": "shift_down" }),
        json!({ "type": "sort_table", "table_order_index": 0, "keys": [{ "column": 0, "kind": "text", "descending": false }], "header_rows": 0 }),
        json!({ "type": "sort_paragraphs", "start_paragraph": list, "end_paragraph": list + 1, "kind": "text", "descending": false, "header": false }),
        json!({ "type": "convert_text_to_table", "start_paragraph": list, "end_paragraph": list + 1, "separator": "comma", "columns": null }),
        json!({ "type": "convert_table_to_text", "table_order_index": 0, "separator": "comma" }),
        with(
            range(0, 0),
            json!({ "type": "change_case", "mode": "upper", "start_paragraph": title, "end_paragraph": page + 1, "end_offset": 4 }),
        ),
    ]
}

#[test]
fn every_compared_edit_rejects_to_the_text_before_and_accepts_to_the_text_after() {
    let mut failures = Vec::new();
    for edit in edits() {
        let run = || -> Result<(), String> {
            let before = content(&open(false));
            let mut plain = open(false);
            apply(&mut plain, &edit)?;
            let after = content(&plain);
            if before == after {
                return Err("the edit changes nothing".into());
            }
            for accept in [false, true] {
                let mut document = open(true);
                apply(&mut document, &edit)?;
                let mut document = super::super::rewrite::run_ready(WordDocument::load(
                    &document.export_docx().unwrap(),
                    &Options::default(),
                ))
                .unwrap();
                if content_is_unmarked(&document) {
                    return Err("nothing is marked".into());
                }
                let name = if accept {
                    "accept_revisions"
                } else {
                    "reject_revisions"
                };
                apply(&mut document, &json!({ "type": name }))?;
                let expected = if accept { &after } else { &before };
                let found = content(&document);
                for (path, expected) in expected {
                    let found = found
                        .iter()
                        .find(|(found, _)| found == path)
                        .map_or("", |(_, content)| content);
                    if found != expected {
                        return Err(format!("{name}: {path}\n  {expected:?}\n  {found:?}"));
                    }
                }
            }
            Ok(())
        };
        if let Err(error) = run() {
            failures.push(format!("{edit}\n  {error}"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

#[test]
fn a_table_is_not_put_in_a_note_while_recording() {
    let mut document = open(true);
    let note = paragraph(&document, "see the annex");
    let before = document.export_docx().unwrap();
    let table = json!({ "type": "insert_table", "after_paragraph": note, "rows": 2, "columns": 2 });
    assert!(apply(&mut document, &table).is_err());
    assert!(document.export_docx().unwrap() == before);
    let mut plain = open(false);
    apply(&mut plain, &table).unwrap();
}

#[test]
fn replacing_a_whole_story_changes_its_last_paragraph_in_place() {
    let header = |paragraphs: &[&str]| {
        let paragraphs: String = paragraphs
            .iter()
            .map(|text| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"))
            .collect();
        format!(
            r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{paragraphs}</w:hdr>"#
        )
    };
    let marked = open(true)
        .marked_story(Some(&header(&["one", "two"])), &header(&["Page"]))
        .unwrap()
        .unwrap();
    let marked = DocxXmlDocument::parse(&marked).unwrap();
    let paragraphs: Vec<_> = elements(&marked.root().children).collect();
    let marks: Vec<bool> = paragraphs
        .iter()
        .map(|paragraph| {
            child(paragraph, "w:pPr")
                .and_then(|properties| child(properties, "w:rPr"))
                .is_some_and(|mark| child(mark, "w:del").is_some())
        })
        .collect();
    assert_eq!(marks, [true, false]);
    let last: Vec<_> = elements(&paragraphs[1].children)
        .map(|element| (element.name.as_str(), block_text(element)))
        .collect();
    let last: Vec<_> = last
        .iter()
        .map(|(name, text)| (*name, text.as_str()))
        .collect();
    assert_eq!(last, [("w:del", "two"), ("w:ins", "Page")]);
}

#[test]
fn a_deleted_merged_column_beside_an_empty_new_one_keeps_every_cell() {
    let mut document = open(false);
    let run = |document: &mut WordDocument, command: Value| {
        let mut request = json!({ "commands": [command] });
        request["commands"][0]["table_order_index"] = json!(0);
        let request: HeadlessEditRequest = serde_json::from_value(request).unwrap();
        apply_headless_commands_to_document(document, &request).unwrap();
    };
    let cells = [0, 1].map(|row| json!({ "row": row, "column": 0, "column_span": 1 }));
    run(
        &mut document,
        json!({ "type": "merge_table_cells", "selected_cells": cells }),
    );
    document.set_revision_session(open(true).revision_session().cloned());
    run(
        &mut document,
        json!({ "type": "insert_table_column", "column_index": 0 }),
    );
    run(
        &mut document,
        json!({ "type": "delete_table_column", "column_index": 1 }),
    );
    let mut rows: Vec<Vec<&str>> = Vec::new();
    fn read<'a>(element: &'a XmlElement, rows: &mut Vec<Vec<&'a str>>) {
        match element.name.as_str() {
            "w:tr" => rows.push(Vec::new()),
            "w:vMerge" => rows
                .last_mut()
                .unwrap()
                .push(attribute(element, "w:val").unwrap_or("continue")),
            "w:tc" => rows.last_mut().unwrap().push("cell"),
            _ => {}
        }
        elements(&element.children).for_each(|child| read(child, rows));
    }
    read(document.raw_document.as_ref().unwrap().root(), &mut rows);
    assert_eq!(
        rows,
        [
            vec!["cell", "cell", "restart", "cell", "cell"],
            vec!["cell", "cell", "continue", "cell", "cell"],
            vec!["cell"; 4],
        ]
    );
}

#[test]
fn a_rejected_column_beside_empty_cells_leaves_the_grid_it_found() {
    let mut document = open(false);
    let run = |document: &mut WordDocument, command: Value| {
        let request: HeadlessEditRequest =
            serde_json::from_value(json!({ "commands": [command] })).unwrap();
        apply_headless_commands_to_document(document, &request).unwrap();
    };
    for (row, column) in [(0, 0), (1, 1)] {
        run(
            &mut document,
            json!({ "type": "set_table_cell_text", "table_order_index": 0, "row": row, "column": column, "text": "" }),
        );
    }
    let table = |document: &WordDocument| {
        let xml = document.raw_document.as_ref().unwrap().to_string().unwrap();
        (
            content(document),
            ["<w:gridCol ", "<w:tc>"].map(|name| xml.matches(name).count()),
        )
    };
    let before = table(&document);
    document.set_revision_session(open(true).revision_session().cloned());
    for column in 0..3 {
        run(
            &mut document,
            json!({ "type": "insert_table_column", "table_order_index": 0, "column_index": column }),
        );
        document.reject_revisions(None, None, None, None).unwrap();
        assert_eq!(table(&document), before, "column {column}");
    }
}

#[test]
fn a_deleted_column_keeps_the_comments_and_notes_in_it() {
    let mut document = open(true);
    let run = |document: &mut WordDocument, command: Value| {
        let request: HeadlessEditRequest =
            serde_json::from_value(json!({ "commands": [command] })).unwrap();
        apply_headless_commands_to_document(document, &request).unwrap();
    };
    let commented = (0..document.paragraph_count())
        .find(|&index| {
            let paragraph = document.paragraph(index).unwrap();
            paragraph.runs.iter().any(|run| &*run.text == "y")
        })
        .unwrap();
    run(
        &mut document,
        json!({ "type": "add_comment", "start_paragraph": commented, "end_paragraph": commented, "text": "why", "author": "Reviewer" }),
    );
    run(
        &mut document,
        json!({ "type": "insert_footnote", "paragraph": commented, "offset": 1, "text": "noted" }),
    );
    let kept = |document: &WordDocument| {
        let has = |path, text| {
            let part = document.read_xml_part_content(path).unwrap();
            part.contains(text)
        };
        (
            has("word/comments.xml", "why"),
            has("word/footnotes.xml", "noted"),
            document.comments.len(),
        )
    };
    document.accept_revisions(None, None, None, None).unwrap();
    let before = kept(&document);
    assert!(before.0 && before.1);
    run(
        &mut document,
        json!({ "type": "delete_table_column", "table_order_index": 0, "column_index": 1 }),
    );
    assert_eq!(kept(&document), before, "marked as deleted");
    document.reject_revisions(None, None, None, None).unwrap();
    assert_eq!(kept(&document), before, "rejected");
}

#[test]
fn a_table_put_before_one_like_it_is_the_one_marked() {
    let mut document = open(false);
    let run = |document: &mut WordDocument| {
        let command =
            json!({ "type": "insert_table", "after_paragraph": 0, "rows": 1, "columns": 1 });
        let request: HeadlessEditRequest =
            serde_json::from_value(json!({ "commands": [command] })).unwrap();
        apply_headless_commands_to_document(document, &request).unwrap();
    };
    run(&mut document);
    document.set_revision_session(open(true).revision_session().cloned());
    run(&mut document);
    let raw = document.raw_document.as_ref().unwrap();
    let body = child(raw.root(), "w:body").unwrap();
    let marked: Vec<bool> = elements(&body.children)
        .filter(|table| table.name == "w:tbl")
        .map(|table| changed_rows(table) > 0)
        .collect();
    assert_eq!(marked, [true, false, false]);
}

/// An input method shows what is being composed with nothing recorded, takes
/// it back, and commits. The commit replaces a selection that crosses a note
/// or a paragraph's end as typing would.
#[test]
fn text_composed_over_a_note_or_a_paragraph_end_is_recorded() {
    let document = open(true);
    let party = paragraph(&document, "The party");
    let range = |start: (usize, usize), end: (usize, usize)| {
        SelectionRange::new(
            TextPosition::new(start.0, start.1),
            TextPosition::new(end.0, end.1),
        )
    };
    for range in [
        range((party, 20), (party, 32)),
        range((party - 1, 6), (party, 4)),
    ] {
        let composed = |preview: bool| {
            let mut document = open(true);
            let mut selection = Some(range);
            let insert = || {
                Box::new(crate::commands::insert_text::InsertTextCommand::new(
                    range,
                    "新".into(),
                    None,
                ))
            };
            if preview {
                let session = document.revision_session().cloned();
                document.set_revision_session(None);
                let mut commands: Vec<Box<dyn crate::commands::Command>> = vec![insert()];
                commands[0]
                    .apply(&mut CommandContext::new(&mut document, &mut selection))
                    .unwrap();
                document.set_revision_session(session);
                crate::commands::undo_preview(
                    &mut commands,
                    &mut CommandContext::new(&mut document, &mut selection),
                )
                .unwrap();
                assert!(document.revision_session().is_some(), "{range:?}");
            }
            CommandExecutor::new()
                .execute(
                    insert(),
                    &mut CommandContext::new(&mut document, &mut selection),
                )
                .unwrap();
            document
        };
        let committed = composed(true);
        assert!(!content_is_unmarked(&committed), "{range:?}");
        assert_eq!(content(&committed), content(&composed(false)), "{range:?}");
        let mut rejected = committed;
        apply(&mut rejected, &json!({ "type": "reject_revisions" })).unwrap();
        assert_eq!(content(&rejected), content(&open(false)), "{range:?}");
    }
}

const CONTROLS: &str = r#"<w:p><w:r><w:t xml:space="preserve">Agreed: </w:t></w:r><w:sdt><w:sdtPr><w:id w:val="1"/><w14:checkbox xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w14:checked w14:val="0"/><w14:checkedState w14:val="2612"/><w14:uncheckedState w14:val="2610"/></w14:checkbox></w:sdtPr><w:sdtContent><w:r><w:t>☐</w:t></w:r></w:sdtContent></w:sdt><w:r><w:t xml:space="preserve"> yes</w:t></w:r></w:p>
<w:p><w:sdt><w:sdtPr><w:id w:val="2"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>Example Co</w:t></w:r></w:sdtContent></w:sdt></w:p>
<w:sdt><w:sdtPr><w:id w:val="3"/><w:dropDownList><w:listItem w:displayText="Tokyo" w:value="t"/><w:listItem w:displayText="Osaka" w:value="o"/></w:dropDownList></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Tokyo</w:t></w:r></w:p></w:sdtContent></w:sdt>
<w:p><w:r><w:t xml:space="preserve">Due </w:t></w:r><w:sdt><w:sdtPr><w:id w:val="4"/><w:date w:fullDate="2026-01-01T00:00:00Z"><w:dateFormat w:val="yyyy-MM-dd"/><w:lid w:val="en-US"/><w:storeMappedDataAs w:val="dateTime"/><w:calendar w:val="gregorian"/></w:date></w:sdtPr><w:sdtContent><w:r><w:t>2026-01-01</w:t></w:r></w:sdtContent></w:sdt></w:p>
<w:p><w:r><w:fldChar w:fldCharType="begin"><w:ffData><w:name w:val="Name"/><w:enabled/><w:textInput/></w:ffData></w:fldChar></w:r><w:r><w:instrText xml:space="preserve"> FORMTEXT </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>blank</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
<w:p><w:r><w:t xml:space="preserve">By </w:t></w:r><w:fldSimple w:instr=" AUTHOR "><w:r><w:t>Nobody</w:t></w:r></w:fldSimple></w:p>
<w:p><w:r><w:t>last words</w:t></w:r></w:p>"#;

type Edit = Box<dyn Fn() -> Box<dyn crate::commands::Command>>;

/// The edits of content controls, form fields and field results.
fn control_edits() -> Vec<(&'static str, Edit)> {
    use super::super::content_controls::edit::ContentControlAction as Action;
    use super::super::content_controls::{ContentControlKind, FormFieldKind};
    let at = |action: Action| -> Edit {
        let end = TextPosition::new(0, 0);
        let start = SelectionRange::new(end, TextPosition::new(0, 6));
        Box::new(move || Box::new(action.clone().command(start)))
    };
    let mut edits = vec![
        (
            "tick",
            at(Action::SetChecked {
                control: 0,
                checked: true,
            }),
        ),
        (
            "type in a control",
            at(Action::SetText {
                control: 1,
                text: "Another Co".into(),
            }),
        ),
        (
            "empty a control",
            at(Action::ShowPlaceholder { control: 1 }),
        ),
        (
            "choose",
            at(Action::ChooseEntry {
                control: 2,
                entry: 1,
            }),
        ),
        (
            "pick a date",
            at(Action::SetDate {
                control: 3,
                date: "2027-02-03".into(),
            }),
        ),
        ("remove", at(Action::Remove { control: 1 })),
        (
            "remove around a paragraph",
            at(Action::Remove { control: 2 }),
        ),
        (
            "wrap",
            at(Action::Insert {
                kind: ContentControlKind::RichText,
                japanese: false,
            }),
        ),
        (
            "fill in a form",
            at(Action::SetFormText {
                field: 0,
                text: "filled".into(),
            }),
        ),
        (
            "insert a form field",
            at(Action::InsertFormField {
                kind: FormFieldKind::Text,
            }),
        ),
    ];
    let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
    if crate::field_command("update_fields", nowhere).is_some() {
        edits.push((
            "update fields",
            Box::new(move || crate::field_command("update_fields", nowhere).unwrap()),
        ));
    }
    edits
}

#[test]
fn edits_of_controls_and_fields_are_recorded() {
    let run = |document: &mut WordDocument, edit: &Edit| {
        CommandExecutor::new()
            .execute(edit(), &mut CommandContext::new(document, &mut None))
            .map_err(|error| error.to_string())
    };
    let before = content(&open_body(CONTROLS, false));
    let mut failures = Vec::new();
    for (name, edit) in control_edits() {
        let mut plain = open_body(CONTROLS, false);
        run(&mut plain, &edit).unwrap_or_else(|error| panic!("{name}: {error}"));
        for (decision, expected) in [
            ("accept_revisions", content(&plain)),
            ("reject_revisions", before.clone()),
        ] {
            let mut document = open_body(CONTROLS, true);
            run(&mut document, &edit).unwrap_or_else(|error| panic!("{name}: {error}"));
            if content_is_unmarked(&document) {
                failures.push(format!("{name}: nothing is marked"));
                break;
            }
            apply(&mut document, &json!({ "type": decision })).unwrap();
            let found = content(&document);
            if found != expected {
                failures.push(format!("{name}, {decision}:\n  {expected:?}\n  {found:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

#[test]
fn each_change_in_a_note_can_be_decided_alone() {
    let mut document = open(true);
    let note = paragraph(&document, " see the annex");
    let split = json!({ "type": "insert_paragraph_break", "paragraph": note,
                        "offset": 4, "count": 1 });
    apply(&mut document, &split).unwrap();
    let listed = crate::headless_api::revision_snapshots(&document);
    let [mark] = &listed[..] else {
        panic!("{listed:?}");
    };
    assert!(mark.paragraph_mark);
    assert_eq!(mark.paragraph, note);
    apply(
        &mut document,
        &json!({ "type": "reject_revisions", "revision_id": mark.id }),
    )
    .unwrap();
    assert_eq!(content(&document), content(&open(false)));
}

#[test]
fn a_range_with_an_equation_and_a_note_mark_goes_whole() {
    const BODY: &str = r#"<w:p><w:r><w:t>ab</w:t></w:r><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>y</m:t></m:r></m:oMath><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:t>cd</w:t></w:r></w:p>"#;
    let edited = |recording| {
        let mut document = open_body(BODY, recording);
        let range = json!({ "type": "replace_range", "start_paragraph": 0, "start_offset": 1,
                            "end_paragraph": 0, "end_offset": 7, "text": "" });
        apply(&mut document, &range).unwrap();
        document
    };
    for (decision, expected) in [
        ("accept_revisions", edited(false)),
        ("reject_revisions", open_body(BODY, false)),
    ] {
        let mut document = edited(true);
        apply(&mut document, &json!({ "type": decision })).unwrap();
        assert_eq!(content(&document), content(&expected), "{decision}");
    }
}

#[test]
fn a_paragraph_or_page_break_beside_a_ruby_leaves_one_ruby() {
    const RUBY: &str = r#"<w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="center"/><w:hps w:val="10"/><w:hpsRaise w:val="18"/><w:hpsBaseText w:val="21"/><w:lid w:val="ja-JP"/></w:rubyPr><w:rt><w:r><w:t>こう</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>甲</w:t></w:r></w:rubyBase></w:ruby></w:r>"#;
    let run = |text: &str| match text {
        "" => String::new(),
        text => format!("<w:r><w:t>{text}</w:t></w:r>"),
    };
    let base = "甲".len();
    for (before, after) in [("ab", "cd"), ("", ""), ("", "cd"), ("ab", "")] {
        let body = format!(
            "<w:p>{}{RUBY}{}</w:p><w:p><w:r><w:t>Article two</w:t></w:r></w:p>",
            run(before),
            run(after)
        );
        let end = before.len() + base + after.len();
        for (from, to) in [
            ((0, 0), (0, end)),
            ((0, 0), (1, 4)),
            ((0, end), (1, 4)),
            ((0, 0), (1, 0)),
            ((0, 0), (0, 0)),
            ((0, end), (0, end)),
        ] {
            for page in [false, true] {
                let edited = |recording| {
                    let mut document = open_body(&body, recording);
                    let text = if page {
                        jade_docx_reader::PAGE_BREAK_STR
                    } else {
                        ""
                    };
                    if from != to || page {
                        let replace = json!({ "type": "replace_range",
                            "start_paragraph": from.0, "start_offset": from.1,
                            "end_paragraph": to.0, "end_offset": to.1, "text": text });
                        apply(&mut document, &replace).unwrap();
                    }
                    if !page {
                        let split = json!({ "type": "insert_paragraph_break",
                            "paragraph": from.0, "offset": from.1, "count": 1 });
                        apply(&mut document, &split).unwrap();
                    }
                    document
                };
                let case = format!("{before}|{after} {from:?} {to:?} page {page}");
                let plain = edited(false);
                let mut document = edited(true);
                for document in [&plain, &document] {
                    let xml = document.raw_document.as_ref().unwrap().to_string().unwrap();
                    assert!(xml.matches("<w:ruby>").count() <= 1, "{case}: {xml}");
                }
                apply(&mut document, &json!({ "type": "reject_revisions" })).unwrap();
                assert_eq!(
                    content(&document),
                    content(&open_body(&body, false)),
                    "{case}"
                );
            }
        }
    }
}

#[test]
fn a_deleted_ruby_takes_its_guide_with_it() {
    const GUIDE: &str = "こう";
    let ruby = |base: &str| {
        format!(
            r#"<w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="center"/><w:hps w:val="10"/><w:hpsRaise w:val="18"/><w:hpsBaseText w:val="21"/><w:lid w:val="ja-JP"/></w:rubyPr><w:rt><w:r><w:t>{GUIDE}</w:t></w:r></w:rt><w:rubyBase>{base}</w:rubyBase></w:ruby></w:r>"#
        )
    };
    let bases = [
        "<w:r><w:t>甲</w:t></w:r>",
        "<w:r><w:t>甲</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>乙</w:t></w:r>",
    ];
    for base in bases {
        let body = format!(
            "<w:p><w:r><w:t>one</w:t></w:r>{}<w:r><w:t>two</w:t></w:r></w:p>",
            ruby(base)
        );
        let length = if base == bases[0] { 3 } else { 6 };
        let mut document = open_body(&body, true);
        let delete = json!({ "type": "replace_range", "text": "",
            "start_paragraph": 0, "start_offset": 2, "end_paragraph": 0, "end_offset": 4 + length });
        apply(&mut document, &delete).unwrap();
        let xml =
            |document: &WordDocument| document.raw_document.as_ref().unwrap().to_string().unwrap();
        let whole = xml(&document);
        let deletion = whole
            .find("<w:ruby>")
            .map(|at| whole[..at].rfind("<w:del "))
            .unwrap();
        assert!(whole[deletion.unwrap()..].contains("<w:ruby>"), "{whole}");
        assert!(
            whole.contains(&format!("<w:delText>{GUIDE}</w:delText>")),
            "{whole}"
        );
        assert!(!whole.contains("<w:rubyBase><w:del"), "{whole}");
        assert!(whole.contains("</w:ruby></w:r></w:del>"), "{whole}");

        // Written again, it stays as it is.
        let typed = json!({ "type": "replace_range", "text": "x",
            "start_paragraph": 0, "start_offset": 0, "end_paragraph": 0, "end_offset": 0 });
        apply(&mut document, &typed).unwrap();
        assert!(
            xml(&document).contains("</w:ruby></w:r></w:del>"),
            "{}",
            xml(&document)
        );

        let mut accepted = open_body(&body, true);
        apply(&mut accepted, &delete).unwrap();
        apply(&mut accepted, &json!({ "type": "accept_revisions" })).unwrap();
        assert!(!xml(&accepted).contains("ruby"), "{}", xml(&accepted));
        apply(&mut document, &json!({ "type": "reject_revisions" })).unwrap();
        assert_eq!(content(&document), content(&open_body(&body, false)));
    }
}

/// Text that somebody else inserted goes with the ruby on it, and comes back
/// as theirs.
#[test]
fn a_replaced_ruby_over_inserted_text_is_taken_out_whole() {
    let inserted = r#"<w:ins w:id="7" w:author="Alice" w:date="2026-01-02T03:04:05Z"><w:r><w:t>甲</w:t></w:r></w:ins>"#;
    let twice = format!(r#"<w:ins w:id="8" w:author="Bob">{inserted}</w:ins>"#);
    for inserted in [inserted, &twice] {
        replace_the_ruby_over(inserted);
    }
}

fn replace_the_ruby_over(inserted: &str) {
    let body = &format!(
        r#"<w:p><w:r><w:t>one</w:t></w:r><w:r><w:ruby><w:rubyPr/><w:rt><w:r><w:t>こう</w:t></w:r></w:rt><w:rubyBase>{inserted}<w:r><w:t>乙</w:t></w:r></w:rubyBase></w:ruby></w:r><w:r><w:t>two</w:t></w:r></w:p>"#
    );
    let text = |document: &WordDocument| {
        let runs = &document.paragraph(0).unwrap().runs;
        runs.iter().map(|run| run.text.as_str()).collect::<String>()
    };
    for ruby in [json!({ "text": "カナ" }), Value::Null] {
        let edit = json!({ "type": "set_ruby", "paragraph": 0, "start_offset": 3,
            "end_offset": 9, "ruby": ruby });
        for (decision, expected) in [
            ("accept_revisions", "one甲乙two"),
            ("reject_revisions", "one乙two"),
        ] {
            let mut document = open_body(body, true);
            apply(&mut document, &edit).unwrap();
            apply(&mut document, &json!({ "type": decision })).unwrap();
            assert_eq!(text(&document), expected, "{decision}");
            let xml = document.raw_document.as_ref().unwrap().to_string().unwrap();
            let rubies = usize::from(decision == "reject_revisions" || !ruby.is_null());
            assert_eq!(xml.matches("<w:ruby>").count(), rubies, "{xml}");
        }
    }
}

#[test]
fn a_content_control_split_in_two_keeps_its_id_once() {
    let body = r#"<w:p><w:r><w:t>one</w:t></w:r><w:sdt><w:sdtPr><w:id w:val="120"/></w:sdtPr><w:sdtContent><w:r><w:t>held</w:t></w:r></w:sdtContent></w:sdt></w:p>"#;
    // From before the control to inside it, and in the control.
    for (from, to) in [(1, 5), (5, 5), (4, 6)] {
        for recording in [false, true] {
            let mut document = open_body(body, recording);
            let page_break = json!({ "type": "replace_range",
                "text": jade_docx_reader::PAGE_BREAK_STR,
                "start_paragraph": 0, "start_offset": from, "end_paragraph": 0, "end_offset": to });
            apply(&mut document, &page_break).unwrap();
            let split = json!({ "type": "insert_paragraph_break",
                "paragraph": 0, "offset": to, "count": 1 });
            apply(&mut document, &split).unwrap();
            let xml = document.raw_document.as_ref().unwrap().to_string().unwrap();
            let ids = xml.matches(r#"w:val="120""#).count();
            assert_eq!(ids, 1, "{from}..{to} {recording} {xml}");
        }
    }
}

#[test]
fn undoing_a_deletion_in_a_note_brings_its_equation_back() {
    let body = r#"<w:p><w:r><w:t>one</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let equation = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath>"#;
    for text in ["", "X"] {
        let note = format!("<w:r><w:t>see</w:t></w:r>{equation}<w:r><w:t>annex</w:t></w:r>");
        let package = contract_with_note(body, &note);
        let mut document =
            super::super::rewrite::run_ready(WordDocument::load(&package, &Options::default()))
                .unwrap();
        let note = (0..document.paragraph_count())
            .find(|&index| document.is_note_paragraph_surface(index))
            .unwrap();
        let equations = |document: &WordDocument| {
            let notes = document.read_xml_part_content("word/footnotes.xml");
            notes.unwrap().matches("<m:t>x</m:t>").count()
        };
        let mut history = CommandExecutor::new();
        let command = HeadlessCommand::ReplaceRange {
            start_paragraph: note,
            start_offset: 1,
            end_paragraph: note,
            end_offset: 8,
            text: text.into(),
        };
        apply_headless_text_replacement(&mut document, &mut history, None, &command).unwrap();
        assert_eq!(equations(&document), 0, "{text}");
        while history.can_undo() {
            history
                .undo(&mut CommandContext::new(&mut document, &mut None))
                .unwrap();
        }
        assert_eq!(equations(&document), 1, "{text}");
    }
}
