//! A move, a conversion, a sort and a shift of cells are recorded as a deleted
//! and an inserted copy of the text, and a comment or bookmark can be in one
//! of them only. Whichever copy a decision takes out, the comment or bookmark
//! stays on the text that is left: rejecting gives the range that was there,
//! accepting the one that the edit makes with nothing recorded.

mod common;

use std::fmt::Write as _;
use std::io::Write as _;

use common::Session;
use jade_docx_editor::commands::Command;
use jade_docx_editor::docx_xml::{DocxXmlDocument, XmlElement, XmlNode};
use jade_docx_editor::fields::{FieldCommand, FieldEnvironment};
use jade_docx_editor::headless_api::{
    apply_headless_commands_with_executor_to_document, execute_headless_queries_on_document,
};
use jade_docx_editor::word::{CellLayout, WordSession};
use jade_docx_editor::word_document::content_controls::edit::ContentControlAction;
use jade_docx_editor::word_document::content_controls::ContentControlKind;
use jade_docx_editor::word_document::{RevisionSession, WordDocument};
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest, HeadlessQueryResult};
use jade_selection::{SelectionRange, TextPosition};
use serde_json::{json, Value};

struct Word(Session);

impl WordSession for Word {
    fn word_document(&self) -> &WordDocument {
        &self.0.document
    }
    fn selection_range(&self) -> Option<SelectionRange> {
        self.0.selection
    }
    fn set_selection_range(&mut self, range: Option<SelectionRange>) {
        self.0.selection = range;
    }
    fn hidden_text(&self, _paragraph: usize) -> Vec<std::ops::Range<usize>> {
        Vec::new()
    }
    fn cell_id_for_paragraph(&self, _paragraph: usize) -> Option<usize> {
        None
    }
    fn cell_layout(&self, _cell_id: usize) -> Option<&CellLayout> {
        None
    }
    fn cell_layouts(&self) -> &[CellLayout] {
        &[]
    }
    fn table_order_for(&self, _table_id: usize) -> Option<usize> {
        None
    }
    fn hyperlink_regions(&self) -> Vec<jade_docx_editor::canvas_renderer::HyperlinkRegion> {
        Vec::new()
    }
    fn select_cells(&mut self, _anchor: usize, _focus: usize) -> Result<(), String> {
        Err("no table is drawn here".into())
    }
    fn apply_command(&mut self, command: HeadlessCommand, keep: bool) -> Result<(), String> {
        self.apply_commands(vec![command], keep)
    }
    fn apply_commands(
        &mut self,
        commands: Vec<HeadlessCommand>,
        _keep: bool,
    ) -> Result<(), String> {
        let session = &mut self.0;
        apply_headless_commands_with_executor_to_document(
            &mut session.document,
            &mut session.executor,
            session.selection,
            &HeadlessEditRequest { commands },
        )
        .map(|_| ())
        .map_err(|error| error.to_string())
    }
    fn execute_command(&mut self, command: Box<dyn Command>, _keep: bool) -> Result<(), String> {
        self.0.try_run(command)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    Comment,
    Bookmark,
}

/// The content of a paragraph, in which `[` and `]` are the ends of the mark.
fn inline(text: &str, mark: Mark) -> String {
    let run = |text: &str| match text {
        "" => String::new(),
        text => format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#),
    };
    let (start, end) = match mark {
        Mark::Comment => (
            r#"<w:commentRangeStart w:id="0"/>"#,
            r#"<w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>"#,
        ),
        Mark::Bookmark => (
            r#"<w:bookmarkStart w:id="40" w:name="bk1"/>"#,
            r#"<w:bookmarkEnd w:id="40"/>"#,
        ),
    };
    let mut xml = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['[', ']']) {
        xml += &run(&rest[..at]);
        xml += if rest[at..].starts_with('[') {
            start
        } else {
            end
        };
        rest = &rest[at + 1..];
    }
    xml + &run(rest)
}

/// A line is a paragraph, one with `#` in front a heading and one with `|` a
/// row of cells.
fn body(text: &str, mark: Mark) -> String {
    let mut xml = String::new();
    let mut in_table = false;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let is_row = line.contains('|');
        if is_row && !in_table {
            let columns = r#"<w:gridCol w:w="2000"/>"#.repeat(line.split('|').count());
            write!(xml, r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{columns}</w:tblGrid>"#).unwrap();
        }
        if in_table && !is_row {
            xml += "</w:tbl>";
        }
        in_table = is_row;
        if is_row {
            xml += "<w:tr>";
            for cell in line.split('|') {
                let content = inline(cell.trim(), mark);
                write!(xml, r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p>{content}</w:p></w:tc>"#).unwrap();
            }
            xml += "</w:tr>";
        } else if let Some(heading) = line.strip_prefix('#') {
            let content = inline(heading, mark);
            write!(
                xml,
                r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr>{content}</w:p>"#
            )
            .unwrap();
        } else {
            write!(xml, "<w:p>{}</w:p>", inline(line, mark)).unwrap();
        }
    }
    xml
}

const COMMENTS: &str = r#"<w:comment w:id="0" w:author="R" w:date="2026-01-02T03:04:05Z" w:initials="R"><w:p w14:paraId="00000A00"><w:r><w:t>why</w:t></w:r></w:p></w:comment>"#;
const THREADS: &str = r#"<w15:commentEx w15:paraId="00000A00" w15:done="1"/>"#;

fn package(body: &str, notes: &str, comments: &str, threads: &str) -> Vec<u8> {
    let names = format!(
        r#"{} xmlns:w15="http://schemas.microsoft.com/office/word/2012/wordml" mc:Ignorable="w14 w15 wp14""#,
        common::NAMESPACES
    );
    let types = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let package = "http://schemas.openxmlformats.org/package/2006";
    let files = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="{package}/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="{types}.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="{types}.footnotes+xml"/><Override PartName="/word/comments.xml" ContentType="{types}.comments+xml"/><Override PartName="/word/commentsExtended.xml" ContentType="{types}.commentsExtended+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{package}/relationships"><Relationship Id="rId1" Type="{office}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="{package}/relationships"><Relationship Id="rId1" Type="{office}/footnotes" Target="footnotes.xml"/><Relationship Id="rId2" Type="{office}/comments" Target="comments.xml"/><Relationship Id="rId3" Type="http://schemas.microsoft.com/office/2011/relationships/commentsExtended" Target="commentsExtended.xml"/></Relationships>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {names}><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:body></w:document>"#
            ),
        ),
        (
            "word/footnotes.xml",
            format!(
                r#"<w:footnotes {names}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>{notes}</w:footnotes>"#
            ),
        ),
        (
            "word/comments.xml",
            format!("<w:comments {names}>{comments}</w:comments>"),
        ),
        (
            "word/commentsExtended.xml",
            format!("<w15:commentsEx {names}>{threads}</w15:commentsEx>"),
        ),
    ];
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, content) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn commented(body: &str) -> Vec<u8> {
    let has_comment = body.contains("w:commentReference");
    let pick = |part: &'static str| if has_comment { part } else { "" };
    package(body, "", pick(COMMENTS), pick(THREADS))
}

fn open(bytes: &[u8], recording: bool) -> Word {
    let mut document = common::load(bytes);
    if recording {
        document.set_revision_session(Some(RevisionSession {
            author: Some("Me".into()),
            date: Some("2026-02-02T00:00:00Z".into()),
            ..Default::default()
        }));
    }
    Word(Session::new(document))
}

fn reopen(session: &Word) -> Word {
    Word(Session::new(session.0.reopened()))
}

fn attribute<'a>(element: &'a XmlElement, name: &str) -> &'a str {
    (element.attributes.iter())
        .find(|attribute| attribute.name == name)
        .map_or("", |attribute| &attribute.value)
}

/// The text of a part, with the ends of every range where they are.
fn read(xml: &str) -> String {
    fn write(element: &XmlElement, names: &mut Vec<(String, String)>, out: &mut String) {
        let id = attribute(element, "w:id").to_string();
        let mut end = "";
        match element.name.as_str() {
            "w:commentRangeStart" => write!(out, "[{id}:").unwrap(),
            "w:commentRangeEnd" => write!(out, ":{id}]").unwrap(),
            "w:commentReference" => write!(out, "@{id}").unwrap(),
            "w:bookmarkStart" => {
                let name = attribute(element, "w:name");
                write!(out, "[{name}:").unwrap();
                names.push((id, name.to_string()));
            }
            "w:bookmarkEnd" => {
                let name = names.iter().find(|(other, _)| *other == id);
                write!(out, ":{}]", name.map_or("?", |(_, name)| name)).unwrap();
            }
            "w:fldSimple" => out.push_str(attribute(element, "w:instr")),
            "w:ins" | "w:del" | "w:cellIns" | "w:cellDel" => write!(out, "<{id}>").unwrap(),
            "w:p" => end = "¶",
            "w:tc" => end = "|",
            "w:tr" => end = "\n",
            _ => {}
        }
        for child in &element.children {
            match child {
                XmlNode::Element(child) => write(child, names, out),
                XmlNode::Text(text) if matches!(element.name.as_str(), "w:t" | "w:instrText") => {
                    out.push_str(text);
                }
                _ => {}
            }
        }
        out.push_str(end);
    }
    let mut out = String::new();
    write(
        DocxXmlDocument::parse(xml).unwrap().root(),
        &mut Vec::new(),
        &mut out,
    );
    // A bookmark on nothing is as good as none.
    out.replace("[bk1::bk1]", "")
}

/// The text with its ranges, and what the comment parts say.
fn shown(document: &WordDocument) -> String {
    let saved = document.export_docx().unwrap();
    let comments = common::part(&saved, "word/comments.xml");
    let threads = common::part(&saved, "word/commentsExtended.xml");
    let entries = |xml: &str, tag: &str| {
        let mut entries: Vec<String> = xml
            .split(tag)
            .skip(1)
            .map(|entry| entry.split('>').next().unwrap().to_string())
            .collect();
        entries.sort();
        entries.join(";")
    };
    format!(
        "{}\n{}\n{}\n{}",
        read(&common::part(&saved, "word/document.xml")),
        read(&common::part(&saved, "word/footnotes.xml")),
        entries(&comments, "<w:comment "),
        entries(&threads, "<w15:commentEx "),
    )
}

/// What is wrong with the ranges in the file.
fn faults(document: &WordDocument) -> Vec<String> {
    fn collect(element: &XmlElement, found: &mut Vec<(String, String)>) {
        let name = element.name.trim_start_matches("w:");
        if name.starts_with("comment") || name.starts_with("bookmark") {
            found.push((name.to_string(), attribute(element, "w:id").to_string()));
            if name == "bookmarkStart" {
                found.push(("name".into(), attribute(element, "w:name").to_string()));
            }
        }
        for child in &element.children {
            if let XmlNode::Element(child) = child {
                collect(child, found);
            }
        }
    }
    let saved = document.export_docx().unwrap();
    let mut found = Vec::new();
    for part in ["word/document.xml", "word/footnotes.xml"] {
        let xml = DocxXmlDocument::parse(&common::part(&saved, part)).unwrap();
        collect(xml.root(), &mut found);
    }
    let mut entries = Vec::new();
    let comments = common::part(&saved, "word/comments.xml");
    collect(
        DocxXmlDocument::parse(&comments).unwrap().root(),
        &mut entries,
    );
    entries.retain(|(name, _)| name == "comment");
    let count = |name: &str, id: &str| {
        let is_it = |(other, value): &&(String, String)| other == name && value == id;
        (
            found.iter().filter(is_it).count(),
            found.iter().position(|it| is_it(&it)),
        )
    };
    let mut faults = Vec::new();
    for (name, id) in &found {
        if count(name, id).0 != 1 {
            faults.push(format!("{name} {id} twice"));
        }
        let partners: &[&str] = match name.as_str() {
            "bookmarkStart" => &["bookmarkEnd"],
            "bookmarkEnd" => &["bookmarkStart"],
            "commentRangeStart" => &["commentRangeEnd", "commentReference"],
            "commentRangeEnd" => &["commentRangeStart", "commentReference"],
            _ => &[],
        };
        for partner in partners {
            if count(partner, id).0 != 1 {
                faults.push(format!("{name} {id} without {partner}"));
            }
        }
        if let ("bookmarkStart" | "commentRangeStart", Some(end)) =
            (&**name, partners.first().and_then(|end| count(end, id).1))
        {
            if Some(end) < count(name, id).1 {
                faults.push(format!("{name} {id} behind its end"));
            }
        }
        if name == "name" && id.chars().count() > 40 {
            faults.push(format!("the name {id} is too long"));
        }
        if name == "commentReference" && !entries.iter().any(|(_, entry)| entry == id) {
            faults.push(format!("no comment {id}"));
        }
    }
    for (_, id) in &entries {
        if count("commentReference", id).0 == 0 {
            faults.push(format!("comment {id} is nowhere"));
        }
    }
    faults
}

fn decide(session: &mut Word, accept: bool, id: Option<&str>) {
    let kind = if accept {
        "accept_revisions"
    } else {
        "reject_revisions"
    };
    let command = serde_json::from_value(json!({ "type": kind, "revision_id": id })).unwrap();
    session.apply_command(command, false).unwrap();
}

/// The changes in the order of the text, by id.
fn changes(session: &Word) -> Vec<String> {
    let query =
        json!({ "queries": [{ "type": "revisions", "start_revision": 0, "max_revisions": 1000 }] });
    let request = serde_json::from_value(query).unwrap();
    let found = execute_headless_queries_on_document(&session.0.document, &request).unwrap();
    let Some(HeadlessQueryResult::Revisions { revisions, .. }) = found.results.into_iter().next()
    else {
        panic!("no revisions");
    };
    let mut ids: Vec<String> = Vec::new();
    for id in revisions.into_iter().filter_map(|revision| revision.id) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

type Edit = Box<dyn Fn(&mut Word) -> Result<(), String>>;

fn select(session: &mut Word, start: (usize, usize), end: (usize, usize)) -> SelectionRange {
    let range = SelectionRange::new(
        TextPosition::new(start.0, start.1),
        TextPosition::new(end.0, end.1),
    );
    session.0.selection = Some(range);
    range
}

fn command(command: Value) -> Edit {
    Box::new(move |session| {
        session.apply_command(serde_json::from_value(command.clone()).unwrap(), false)
    })
}

fn insert_control(paragraph: usize, length: usize) -> Edit {
    Box::new(move |session| {
        let range = select(session, (paragraph, 0), (paragraph, length));
        let action = ContentControlAction::Insert {
            kind: ContentControlKind::RichText,
            japanese: false,
        };
        session.0.try_run(Box::new(action.command(range)))
    })
}

fn insert_field_code(start: (usize, usize), end: (usize, usize)) -> Edit {
    Box::new(move |session| {
        select(session, start, end);
        let environment = FieldEnvironment::default();
        let command = FieldCommand::insert("= 42".into(), environment);
        session.0.try_run(Box::new(command))
    })
}

fn insert_field(start: (usize, usize), end: (usize, usize)) -> Edit {
    command(
        json!({ "type": "insert_field", "start_paragraph": start.0, "start_offset": start.1,
        "end_paragraph": end.0, "end_offset": end.1, "kind": "page", "cached_text": "1" }),
    )
}

fn to_table(paragraph: usize) -> Edit {
    command(
        json!({ "type": "convert_text_to_table", "start_paragraph": paragraph,
        "end_paragraph": paragraph, "separator": "tab" }),
    )
}

fn table(mut edit: Value) -> Edit {
    edit["table_order_index"] = json!(0);
    command(edit)
}

fn to_text() -> Edit {
    table(json!({ "type": "convert_table_to_text", "separator": "tab" }))
}

fn sort() -> Edit {
    table(
        json!({ "type": "sort_table", "header_rows": 0, "keys": [{ "column": 0, "kind": "text", "descending": true }] }),
    )
}

fn cell_edit(name: &str, direction: &str) -> Edit {
    table(json!({ "type": name, "row": 0, "column": 0, "direction": direction }))
}

fn delete_column() -> Edit {
    table(json!({ "type": "delete_table_column", "column_index": 0 }))
}

const ACROSS: &str = "aa[bb\ncc]dd\nee\nlast";
const INSIDE: &str = "aa\nxx[cc]yy\nee\nlast";
const OVER_TABLE: &str = "aa[bb\ncc]dd\nt1|t2\nee\nlast";
const CELLS: &str = "aa\n[t1|t2]\nu1|u2\nee\nlast";
const CELL: &str = "aa\n[t1]|t2\nu1|u2\nee\nlast";
const IN_CELL: &str = "aa\nx[t]1|t2\nu1|u2\nee\nlast";
const SECOND_CELL: &str = "aa\nt1|[t2]\nu1|u2\nee\nlast";

fn edits() -> Vec<(&'static str, &'static str, Edit)> {
    let mut edits: Vec<(&str, &str, Edit)> = vec![
        ("control on P2", ACROSS, insert_control(1, 4)),
        ("control on P2, inside", INSIDE, insert_control(1, 6)),
        ("P2 to table", ACROSS, to_table(1)),
        ("P2 to table, inside", INSIDE, to_table(1)),
        (
            "field code over table",
            OVER_TABLE,
            insert_field_code((1, 1), (4, 1)),
        ),
        ("field over table", OVER_TABLE, insert_field((1, 1), (4, 1))),
        ("field over P2", INSIDE, insert_field((1, 0), (1, 6))),
    ];
    for text in [CELLS, CELL, IN_CELL, SECOND_CELL] {
        edits.extend([
            (
                "cell down",
                text,
                cell_edit("insert_table_cell", "shift_down"),
            ),
            (
                "cell right",
                text,
                cell_edit("insert_table_cell", "shift_right"),
            ),
            ("sort", text, sort()),
            ("to text", text, to_text()),
            (
                "delete cell left",
                text,
                cell_edit("delete_table_cell", "shift_left"),
            ),
            (
                "delete cell up",
                text,
                cell_edit("delete_table_cell", "shift_up"),
            ),
            ("delete column", text, delete_column()),
        ]);
    }
    edits
}

/// Runs `check` on each edit of each document with each mark: the document,
/// the edit made and recorded, saved and reopened. It gives what is wrong.
fn each_edit(check: impl Fn(&[u8], &Edit, &mut Word) -> Vec<String>) {
    let mut wrong = String::new();
    for (name, text, edit) in edits() {
        for mark in [Mark::Comment, Mark::Bookmark] {
            let before = commented(&body(text, mark));
            let mut recorded = open(&before, true);
            edit(&mut recorded).unwrap_or_else(|error| panic!("{name}: {error}"));
            for fault in check(&before, &edit, &mut reopen(&recorded)) {
                writeln!(wrong, "{name}, {mark:?} in {text:?}: {fault}").unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// The faults that the edit has without a mark too are its own.
fn new_faults(session: &Word, before: &[u8], edit: &Edit) -> Vec<String> {
    let mut plain = open(before, false);
    edit(&mut plain).unwrap();
    let known = faults(&reopen(&plain).0.document);
    let mut faults = faults(&session.0.document);
    faults.retain(|fault| !known.contains(fault));
    faults
}

fn unlike(what: &str, expected: &str, found: &str) -> Option<String> {
    (expected != found).then(|| format!("{what}\n  expected {expected}\n  found    {found}"))
}

fn accepted(before: &[u8], edit: &Edit) -> String {
    let mut plain = open(before, false);
    edit(&mut plain).unwrap();
    shown(&reopen(&plain).0.document)
}

#[test]
fn the_file_is_whole_before_a_decision() {
    each_edit(|before, edit, recorded| new_faults(recorded, before, edit));
}

/// The bookmark that the edit takes out comes back with its id, which the old
/// place of the comment, which moves from one content control to another,
/// cannot have.
#[test]
fn a_bookmark_that_comes_back_keeps_its_id_to_itself() {
    let paragraph = |text, mark| format!("<w:p>{}</w:p>", inline(text, mark));
    let control = |id, text| {
        let content = paragraph(text, Mark::Comment);
        format!(
            r#"<w:sdt><w:sdtPr><w:id w:val="{id}"/></w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt>"#
        )
    };
    let text = control(1, "one")
        + &paragraph("two [three]", Mark::Bookmark).replace("\"40\"", "\"1\"")
        + &control(2, "[four] five");
    let mut session = open(&commented(&text), true);
    insert_field_code((0, 2), (2, 0))(&mut session).unwrap();
    assert_eq!(faults(&session.0.document), Vec::<String>::new());
    assert_eq!(faults(&reopen(&session).0.document), Vec::<String>::new());
}

#[test]
fn rejecting_gives_every_range_back() {
    each_edit(|before, _, recorded| {
        decide(recorded, false, None);
        let expected = shown(&open(before, false).0.document);
        let mut wrong = faults(&recorded.0.document);
        wrong.extend(unlike("rejected", &expected, &shown(&recorded.0.document)));
        wrong
    });
}

#[test]
fn accepting_gives_the_ranges_of_the_edit() {
    each_edit(|before, edit, recorded| {
        decide(recorded, true, None);
        let mut wrong = new_faults(recorded, before, edit);
        wrong.extend(unlike(
            "accepted",
            &accepted(before, edit),
            &shown(&recorded.0.document),
        ));
        wrong
    });
}

/// The same for the changes one after the other, from the first and from the
/// last, the file saved and opened between them.
#[test]
fn deciding_one_change_after_the_other_gives_the_same() {
    each_edit(|before, edit, recorded| {
        let mut wrong = Vec::new();
        for accept in [false, true] {
            for from_end in [false, true] {
                let mut session = reopen(recorded);
                for turn in 0.. {
                    let changes = changes(&session);
                    if turn == 40 {
                        wrong.push(format!("{changes:?} are there for good"));
                        break;
                    }
                    let next = if from_end {
                        changes.last()
                    } else {
                        changes.first()
                    };
                    let Some(id) = next else {
                        break;
                    };
                    decide(&mut session, accept, Some(id));
                    let faults = new_faults(&session, before, edit);
                    wrong.extend(faults.iter().map(|fault| format!("{id} decided: {fault}")));
                    session = reopen(&session);
                }
                let expected = if accept {
                    accepted(before, edit)
                } else {
                    shown(&open(before, false).0.document)
                };
                wrong.extend(unlike(
                    &format!("accept {accept}, from the end {from_end}"),
                    &expected,
                    &shown(&session.0.document),
                ));
            }
        }
        wrong
    });
}

#[test]
fn a_decision_is_undone_and_done_again() {
    each_edit(|_, _, recorded| {
        let mut wrong = Vec::new();
        for accept in [false, true] {
            let mut ids: Vec<Option<String>> = vec![None];
            ids.extend(changes(recorded).into_iter().map(Some));
            for id in ids {
                let mut session = reopen(recorded);
                let before = shown(&session.0.document);
                decide(&mut session, accept, id.as_deref());
                let after = shown(&session.0.document);
                for _ in 0..2 {
                    session.0.undo();
                    let what = format!("accept {accept} {id:?}, undone");
                    wrong.extend(unlike(&what, &before, &shown(&session.0.document)));
                    session.0.redo();
                    let what = format!("accept {accept} {id:?}, done again");
                    wrong.extend(unlike(&what, &after, &shown(&session.0.document)));
                }
            }
        }
        wrong
    });
}

fn type_text(paragraph: usize, offset: usize, text: &str) -> Edit {
    command(
        json!({ "type": "insert_text", "paragraph": paragraph, "offset": offset, "text": text }),
    )
}

fn backspace(paragraph: usize, offset: usize) -> Edit {
    command(
        json!({ "type": "delete_text", "paragraph": paragraph, "offset": offset,
        "direction": "backward", "count": 1 }),
    )
}

fn over(start: (usize, usize), end: (usize, usize), text: &str) -> Edit {
    command(
        json!({ "type": "replace_range", "start_paragraph": start.0, "start_offset": start.1,
        "end_paragraph": end.0, "end_offset": end.1, "text": text }),
    )
}

fn has_comment(session: &Word) -> bool {
    let saved = session.0.document.export_docx().unwrap();
    common::part(&saved, "word/comments.xml").contains("<w:comment ")
}

/// What is [`shown`], without the changes: an insertion stays there empty.
fn without_changes(session: &Word) -> String {
    let shown = shown(&session.0.document);
    let pieces = shown.split('<').enumerate();
    let pieces = pieces.map(|(at, piece)| match piece.split_once('>') {
        Some((_, rest)) if at > 0 => rest,
        _ => piece,
    });
    pieces.collect()
}

/// Documents with a comment that is on no text, and a place to type there.
const ON_NOTHING: [(&str, (usize, usize)); 5] = [
    ("aa\n[]\nlast", (1, 0)),
    ("[]\nlast", (0, 0)),
    ("aa\n[]|t2\nlast", (1, 0)),
    ("one[]two\nlast", (0, 3)),
    ("[]two\nlast", (0, 0)),
];

/// Typing there puts no text in it that could be taken out again.
#[test]
fn a_comment_on_nothing_stays_when_text_there_comes_and_goes() {
    for (text, (paragraph, offset)) in ON_NOTHING {
        let bytes = commented(&body(text, Mark::Comment));
        let before = shown(&open(&bytes, false).0.document);
        for recording in [false, true] {
            for is_reopened in [false, true] {
                let what = format!("{text:?}, recording {recording}, reopened {is_reopened}");
                let mut session = open(&bytes, recording);
                type_text(paragraph, offset, "X")(&mut session).unwrap();
                type_text(paragraph, offset + 1, "Y")(&mut session).unwrap();
                assert_eq!(faults(&session.0.document), Vec::<String>::new(), "{what}");
                if is_reopened {
                    session = reopen(&session);
                    if recording {
                        let own = open(&bytes, true).0.document.revision_session().cloned();
                        session.0.document.set_revision_session(own);
                    }
                }
                if recording {
                    for accept in [false, true] {
                        let mut decided = reopen(&session);
                        decide(&mut decided, accept, None);
                        assert!(has_comment(&decided), "{what}, accept {accept}");
                        assert_eq!(faults(&decided.0.document), Vec::<String>::new(), "{what}");
                        if !accept {
                            assert_eq!(shown(&decided.0.document), before, "{what}");
                        }
                    }
                }
                let typed = shown(&session.0.document);
                backspace(paragraph, offset + 2)(&mut session).unwrap();
                backspace(paragraph, offset + 1)(&mut session).unwrap();
                assert_eq!(without_changes(&session), before, "{what}");
                if recording {
                    let mut decided = reopen(&session);
                    decide(&mut decided, true, None);
                    assert_eq!(shown(&decided.0.document), before, "{what}, accepted");
                }
                session.0.undo();
                session.0.undo();
                assert_eq!(shown(&session.0.document), typed, "{what}, undone");
                session.0.redo();
                session.0.redo();
                assert_eq!(without_changes(&session), before, "{what}, done again");
            }
            // All in one step.
            let mut session = open(&bytes, recording);
            session.0.executor.begin_group();
            type_text(paragraph, offset, "XY")(&mut session).unwrap();
            over((paragraph, offset), (paragraph, offset + 2), "")(&mut session).unwrap();
            session.0.executor.end_group();
            assert_eq!(without_changes(&session), before, "{text:?} {recording}");
        }
    }
}

/// The same for what else can be put there.
#[test]
fn a_comment_on_nothing_stays_when_what_is_put_there_is_rejected() {
    for (text, at) in ON_NOTHING {
        let edits = [
            ("lines", over(at, at, "X\nY")),
            (
                "a break",
                command(
                    json!({ "type": "insert_paragraph_break", "paragraph": at.0, "offset": at.1, "count": 1 }),
                ),
            ),
            ("a field", insert_field(at, at)),
            (
                "a note",
                command(
                    json!({ "type": "insert_footnote", "paragraph": at.0, "offset": at.1, "text": "note" }),
                ),
            ),
        ];
        for (name, edit) in edits {
            let bytes = commented(&body(text, Mark::Comment));
            let mut session = open(&bytes, true);
            if let Err(error) = edit(&mut session) {
                panic!("{name} in {text:?}: {error}");
            }
            let mut session = reopen(&session);
            decide(&mut session, false, None);
            assert!(has_comment(&session), "{name} in {text:?}");
            assert_eq!(faults(&session.0.document), Vec::<String>::new());
        }
    }
}

/// An earlier version put the text typed in an empty paragraph between the
/// mark of a comment there and the end of its range.
#[test]
fn a_comment_whose_mark_is_in_front_of_typed_text_stays() {
    let body = r#"<w:p><w:commentRangeStart w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:ins w:id="1" w:author="Me"><w:r><w:t>XY</w:t></w:r></w:ins><w:commentRangeEnd w:id="0"/></w:p><w:p/>"#;
    let mut session = open(&commented(body), false);
    decide(&mut session, false, None);
    assert!(has_comment(&session));
    assert_eq!(faults(&session.0.document), Vec::<String>::new());
}

#[test]
fn a_comment_goes_with_the_text_it_is_on() {
    for (text, paragraph, end) in [
        ("aa\n[cc]\nlast", 1, 2),
        ("aa\n[cc]|t2\nlast", 1, 2),
        ("[cc]two\nlast", 0, 2),
    ] {
        let bytes = commented(&body(text, Mark::Comment));
        for recording in [false, true] {
            let mut session = open(&bytes, recording);
            over((paragraph, 0), (paragraph, end), "")(&mut session).unwrap();
            if recording {
                decide(&mut session, true, None);
            }
            assert!(!has_comment(&session), "{text:?} {recording}");
            assert_eq!(faults(&session.0.document), Vec::<String>::new());
        }
    }
}

/// Text over a note mark that a range begins with is in the range, and is not
/// where the range begins behind the mark.
#[test]
fn text_over_a_note_mark_is_in_the_range_the_mark_was_in() {
    let note = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
    let mark_run = r#"<w:r><w:t xml:space="preserve">§</w:t></w:r>"#;
    for (before, after) in [
        ("[§甲乙]丙", "[Z甲乙]丙"),
        ("[§]丙", "[Z]丙"),
        ("[§]", "[Z]"),
        ("§[甲]丙", "Z[甲]丙"),
    ] {
        for mark in [Mark::Comment, Mark::Bookmark] {
            // A bookmark on nothing else goes with its text, as in Word.
            if mark == Mark::Bookmark && before.contains("[§]") {
                continue;
            }
            let open_it = |text: &str| {
                let split = r#"§</w:t></w:r><w:r><w:t xml:space="preserve">甲"#;
                let text = body(text, mark).replace("§甲", split);
                let notes =
                    r#"<w:footnote w:id="1"><w:p><w:r><w:t>n</w:t></w:r></w:p></w:footnote>"#;
                open(
                    &package(&text.replace(mark_run, note), notes, COMMENTS, THREADS),
                    false,
                )
            };
            let mut session = open_it(before);
            over((0, 0), (0, 1), "Z")(&mut session).unwrap();
            let ranges = |session: &Word| {
                let file = session.0.document.export_docx().unwrap();
                read(&common::part(&file, "word/document.xml"))
            };
            assert_eq!(
                ranges(&session),
                ranges(&open_it(after)),
                "{mark:?} {before}"
            );
        }
    }
}

/// A range that ends with a field or a note mark gets that end back too.
#[test]
fn rejecting_a_break_over_the_end_of_a_range_gives_it_back() {
    let field = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> DATE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>7</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let note = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#;
    for (last, past_it) in [(field, [11, 13]), (note, [11, 13])] {
        for mark in [Mark::Comment, Mark::Bookmark] {
            let whole = r#"<w:r><w:t xml:space="preserve">aa aa §</w:t></w:r>"#;
            let parts = format!(r#"<w:r><w:t xml:space="preserve">aa aa </w:t></w:r>{last}"#);
            let text = body("pre [aa aa §]tail\nlast", mark);
            assert!(text.contains(whole));
            let bytes = package(
                &text.replace(whole, &parts),
                r#"<w:footnote w:id="1"><w:p><w:r><w:t>n</w:t></w:r></w:p></w:footnote>"#,
                COMMENTS,
                THREADS,
            );
            for end in past_it {
                let mut session = open(&bytes, true);
                let before = shown(&session.0.document);
                over((0, 7), (0, end), "")(&mut session).unwrap();
                command(json!({ "type": "insert_paragraph_break", "paragraph": 0, "offset": 7 }))(
                    &mut session,
                )
                .unwrap();
                let file = session.0.document.export_docx().unwrap();
                let xml = common::part(&file, "word/document.xml");
                let mut decided = reopen(&session);
                decide(&mut decided, false, None);
                let after = shown(&decided.0.document);
                assert_eq!(after, before, "{mark:?} to {end}\n{xml}");
            }
        }
    }
}
