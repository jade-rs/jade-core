//! What holds after every recorded edit, whatever the edit and whatever the
//! document has in it already:
//!
//! * rejecting every change gives the document before the edit, its changes
//!   rejected;
//! * accepting every change gives what the edit makes with nothing recorded,
//!   its changes accepted;
//! * the changes of others are the ones that were there;
//! * deciding the changes one after the other, in any order, gives what
//!   deciding all of them at once does;
//! * a comment or bookmark is on the text it was on once the edit is rejected,
//!   and on what the edit makes with nothing recorded once it is accepted;
//! * no id is there twice, and every reference has what it names, in the
//!   saved file too;
//! * every field is whole.

use super::super::content_controls::edit::ContentControlAction;
use super::super::content_controls::forms::FormFieldKind;
use super::super::content_controls::ContentControlKind;
use super::*;
use crate::commands::delete_text::{DeleteDirection, DeleteTextCommand};
use crate::commands::hyperlink::{InsertHyperlinkCommand, RemoveHyperlinkCommand};
use crate::commands::insert_manual_page_break::InsertManualPageBreakCommand;
use crate::commands::snapshot_edit::RunOnceEditCommand;
use crate::commands::{CommandContext, CommandExecutor};
use crate::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % limit.max(1)
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.below(from.len())]
    }
}

/// Makes documents that hold what an edit must leave alone.
struct Contract<'a> {
    random: &'a mut Random,
    next_id: u32,
    notes: usize,
    comments: usize,
    sections: usize,
    pictures: usize,
    links: usize,
    /// Whether it has lists, hidden text and fields that are worked out too.
    mixed: bool,
}

impl Contract<'_> {
    fn text(&mut self) -> String {
        let words = [
            "the fee ",
            "Seller ",
            "shall pay ",
            "alpha",
            " beta",
            "甲は",
            "乙に ",
            "x",
            "on 30 ",
        ];
        let count = 1 + self.random.below(3);
        (0..count).map(|_| *self.random.pick(&words)).collect()
    }

    fn run(&mut self, tag: &str) -> String {
        let format = ["", "", "<w:rPr><w:b/></w:rPr>", "<w:rPr><w:i/></w:rPr>"];
        let format = *self.random.pick(&format);
        let text = self.text();
        format!(r#"<w:r>{format}<w:{tag} xml:space="preserve">{text}</w:{tag}></w:r>"#)
    }

    fn change(&mut self, name: &str, author: &str, content: &str) -> String {
        self.next_id += 1;
        format!(
            r#"<w:{name} w:id="{}" w:author="{author}" w:date="2026-01-02T03:04:05Z">{content}</w:{name}>"#,
            self.next_id
        )
    }

    /// Hidden text, fields that the layout works out and fields with hidden
    /// text or a picture in their results.
    fn mixed_piece(&mut self) -> String {
        const HIDDEN: &str = r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>秘密</w:t></w:r>"#;
        let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
        let field = |code: &str, result: &str| {
            let code =
                format!(r#"<w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r>"#);
            [
                &mark("begin"),
                &code,
                &mark("separate"),
                result,
                &mark("end"),
            ]
            .concat()
        };
        match self.random.below(9) {
            0 | 1 => HIDDEN.into(),
            2 => self.change("ins", "Alice", HIDDEN),
            3 => {
                self.notes += 1;
                format!(
                    r#"<w:r><w:rPr><w:vanish/></w:rPr><w:footnoteReference w:id="{}"/></w:r>"#,
                    self.notes
                )
            }
            4 => field("PAGE", "<w:r><w:t>3</w:t></w:r>"),
            5 => field("SEQ 図", "<w:r><w:t>12</w:t></w:r>"),
            6 => {
                let run = self.run("t");
                field(
                    r"REF place \h",
                    &[&run, HIDDEN, "<w:r><w:t>名</w:t></w:r>"].concat(),
                )
            }
            7 => {
                self.pictures += 1;
                field(
                    "STYLEREF 1",
                    &["<w:r><w:t>図</w:t></w:r>", &picture_run(self.pictures)].concat(),
                )
            }
            _ => {
                r#"<w:fldSimple w:instr=" AUTHOR "><w:r><w:t>山田</w:t></w:r></w:fldSimple>"#.into()
            }
        }
    }

    fn piece(&mut self, in_note: bool) -> String {
        if self.mixed && !in_note && self.random.below(5) < 2 {
            return self.mixed_piece();
        }
        match self.random.below(if in_note { 6 } else { 19 }) {
            0..=2 => self.run("t"),
            3 => {
                let run = self.run("t");
                self.change("ins", "Alice", &run)
            }
            4 => {
                let run = self.run("delText");
                self.change("del", "Bob", &run)
            }
            5 => {
                let gone = self.run("delText");
                let gone = self.change("del", "Bob", &gone);
                let run = self.run("t");
                self.change("ins", "Alice", &format!("{gone}{run}"))
            }
            6 => {
                self.notes += 1;
                format!(r#"<w:r><w:footnoteReference w:id="{}"/></w:r>"#, self.notes)
            }
            7 => r#"<w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="center"/><w:hps w:val="10"/><w:hpsRaise w:val="18"/><w:hpsBaseText w:val="21"/><w:lid w:val="ja-JP"/></w:rubyPr><w:rt><w:r><w:t>こう</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>甲</w:t></w:r></w:rubyBase></w:ruby></w:r>"#.into(),
            8 => {
                let equation = "<m:oMath><m:r><m:t>a+b</m:t></m:r></m:oMath>";
                match self.random.below(4) {
                    0 => self.change("ins", "Alice", equation),
                    1 => self.change("del", "Bob", equation),
                    _ => equation.into(),
                }
            }
            9 => r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> DATE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>2026</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#.into(),
            10 => {
                self.next_id += 1;
                let id = self.next_id;
                let run = self.run("t");
                format!(r#"<w:sdt><w:sdtPr><w:id w:val="{id}"/><w:text/></w:sdtPr><w:sdtContent>{run}</w:sdtContent></w:sdt>"#)
            }
            11 | 12 => {
                let id = self.comments;
                self.comments += 1;
                let run = self.run("t");
                format!(r#"<w:commentRangeStart w:id="{id}"/>{run}<w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r>"#)
            }
            13 => {
                self.next_id += 1;
                let id = self.next_id;
                let run = self.run("t");
                format!(r#"<w:bookmarkStart w:id="{id}" w:name="place{id}"/>{run}<w:bookmarkEnd w:id="{id}"/>"#)
            }
            14 => {
                let run = self.run("t");
                format!(r#"<w:hyperlink w:anchor="place">{run}</w:hyperlink>"#)
            }
            15 | 16 => {
                self.links += 1;
                let id = self.links;
                let run = self.run("t");
                format!(r#"<w:hyperlink r:id="rIdLink{id}">{run}</w:hyperlink>"#)
            }
            _ => {
                self.pictures += 1;
                picture_run(self.pictures)
            }
        }
    }

    fn inline(&mut self, in_note: bool) -> String {
        let count = 1 + self.random.below(5);
        (0..count).map(|_| self.piece(in_note)).collect()
    }

    fn paragraph(&mut self) -> String {
        if self.mixed && self.random.below(2) == 0 {
            let level = self.random.below(2);
            let mark = *self
                .random
                .pick(&["", "", "", "<w:rPr><w:vanish/></w:rPr>"]);
            let inline = self.inline(false);
            return format!(
                r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr>{mark}</w:pPr>{inline}</w:p>"#
            );
        }
        let properties = match self.random.below(6) {
            0 => {
                let before = r#"<w:pPr><w:jc w:val="right"/></w:pPr>"#;
                let change = self.change("pPrChange", "Alice", before);
                format!(r#"<w:pPr><w:jc w:val="center"/>{change}</w:pPr>"#)
            }
            1 => r#"<w:pPr><w:pStyle w:val="Heading1"/><w:ind w:left="720"/></w:pPr>"#.into(),
            2 => {
                let mark = self.change("ins", "Alice", "");
                format!("<w:pPr><w:rPr>{mark}</w:rPr></w:pPr>")
            }
            _ => String::new(),
        };
        let inline = self.inline(false);
        format!("<w:p>{properties}{inline}</w:p>")
    }

    /// A paragraph of the body, now and then the last of its section.
    fn body_paragraph(&mut self) -> String {
        let paragraph = self.paragraph();
        if self.random.below(3) > 0 {
            return paragraph;
        }
        self.sections += 1;
        let section = section_with_header(1000 + self.sections);
        if paragraph.contains("<w:pPr>") {
            // Before the record of a change, which comes last.
            let own = paragraph.find("</w:pPr>").unwrap();
            let at = paragraph[..own].find("<w:pPrChange").unwrap_or(own);
            return format!("{}{section}{}", &paragraph[..at], &paragraph[at..]);
        }
        paragraph.replacen("<w:p>", &format!("<w:p><w:pPr>{section}</w:pPr>"), 1)
    }

    fn cell(&mut self, span: usize, merge: &str) -> String {
        let paragraph = self.paragraph();
        let grid = if span > 1 {
            format!(r#"<w:gridSpan w:val="{span}"/>"#)
        } else {
            String::new()
        };
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="{}" w:type="dxa"/>{grid}{merge}</w:tcPr>{paragraph}</w:tc>"#,
            span * 2000
        )
    }

    fn table(&mut self) -> String {
        let mut rows = String::new();
        let is_merged = self.random.below(2) == 0;
        for row in 0..3 {
            let properties = match self.random.below(6) {
                0 => {
                    let mark = self.change("ins", "Alice", "");
                    format!("<w:trPr>{mark}</w:trPr>")
                }
                _ => String::new(),
            };
            let cells = if row == 0 && is_merged {
                [self.cell(2, ""), self.cell(1, "")].concat()
            } else {
                let merge = match (is_merged, row) {
                    (true, 1) => r#"<w:vMerge w:val="restart"/>"#,
                    (true, _) => "<w:vMerge/>",
                    _ => "",
                };
                [self.cell(1, merge), self.cell(1, ""), self.cell(1, "")].concat()
            };
            write!(rows, "<w:tr>{properties}{cells}</w:tr>").unwrap();
        }
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl>"#
        )
    }

    fn bytes(mut self) -> Vec<u8> {
        let first = [self.body_paragraph(), self.body_paragraph()].concat();
        let table = self.table();
        let last = [
            self.body_paragraph(),
            self.body_paragraph(),
            self.body_paragraph(),
        ]
        .concat();
        let end = "<w:p><w:r><w:t>the end</w:t></w:r></w:p>";
        let page = section(1440);
        let body = format!("<w:body>{first}{table}{last}{end}{page}</w:body>");
        let mut notes = String::from(
            r#"<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>"#,
        );
        for id in 1..=self.notes {
            let inline = self.inline(true);
            write!(notes, r#"<w:footnote w:id="{id}"><w:p><w:r><w:footnoteRef/></w:r>{inline}</w:p></w:footnote>"#).unwrap();
        }
        let comments: String = (0..self.comments)
            .map(|id| format!(r#"<w:comment w:id="{id}" w:author="Alice" w:initials="A"><w:p><w:r><w:t>note {id}</w:t></w:r></w:p></w:comment>"#))
            .collect();
        let mut parts = vec![
            ("document", "document", "document.main", body),
            ("footnotes", "footnotes", "footnotes", notes),
            ("comments", "comments", "comments", comments),
        ];
        if self.mixed {
            let levels: String = (0..2).map(|level| format!(r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="第%{}条"/><w:lvlJc w:val="left"/></w:lvl>"#, level + 1)).collect();
            let numbering = format!(
                r#"<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/>{levels}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#
            );
            parts.push(("numbering", "numbering", "numbering", numbering));
        }
        package(&parts, self.pictures, self.links)
    }
}

/// The properties of a section told from others by the height of its page.
fn section(height: usize) -> String {
    section_with("", height)
}

/// Those of one with a header, which the sections after it have too.
fn section_with_header(height: usize) -> String {
    section_with(
        r#"<w:headerReference w:type="default" r:id="rIdHeader"/>"#,
        height,
    )
}

fn section_with(stories: &str, height: usize) -> String {
    format!(
        r#"<w:sectPr>{stories}<w:pgSz w:w="11906" w:h="{height}"/><w:pgMar w:top="100" w:right="1440" w:bottom="100" w:left="1440" w:header="50" w:footer="50" w:gutter="0"/></w:sectPr>"#
    )
}

/// The picture `id` of a [`package`].
fn picture_run(id: usize) -> String {
    let picture = "http://schemas.openxmlformats.org/drawingml/2006/picture";
    format!(
        r#"<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="190500" cy="190500"/><wp:docPr id="{id}" name="Picture {id}"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="{picture}"><pic:pic xmlns:pic="{picture}"><pic:nvPicPr><pic:cNvPr id="{id}" name="p{id}.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdPicture{id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="190500" cy="190500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

fn package(parts: &[(&str, &str, &str, String)], pictures: usize, links: usize) -> Vec<u8> {
    use std::io::Write;
    let office = "http://schemas.openxmlformats.org/officeDocument/2006";
    let mut types = String::new();
    let mut relationships = String::new();
    for (index, (name, _, kind, _)) in parts.iter().enumerate() {
        types.push_str(&format!(r#"<Override PartName="/word/{name}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#));
        if index > 0 {
            relationships.push_str(&format!(r#"<Relationship Id="rId{index}" Type="{office}/relationships/{name}" Target="{name}.xml"/>"#));
        }
    }
    for id in 1..=pictures {
        relationships.push_str(&format!(r#"<Relationship Id="rIdPicture{id}" Type="{office}/relationships/image" Target="media/p{id}.png"/>"#));
    }
    for id in 1..=links {
        relationships.push_str(&format!(r#"<Relationship Id="rIdLink{id}" Type="{office}/relationships/hyperlink" Target="https://example.com/{id}" TargetMode="External"/>"#));
    }
    types.push_str(r#"<Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/>"#);
    relationships.push_str(&format!(r#"<Relationship Id="rIdHeader" Type="{office}/relationships/header" Target="header1.xml"/>"#));
    let packaged = "http://schemas.openxmlformats.org/package/2006";
    let mut files = vec![
        (
            "[Content_Types].xml".to_string(),
            format!(
                r#"<Types xmlns="{packaged}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/>{types}</Types>"#
            ),
        ),
        (
            "_rels/.rels".to_string(),
            format!(
                r#"<Relationships xmlns="{packaged}/relationships"><Relationship Id="rId1" Type="{office}/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels".to_string(),
            format!(
                r#"<Relationships xmlns="{packaged}/relationships">{relationships}</Relationships>"#
            ),
        ),
    ];
    let header = (
        "header1",
        "hdr",
        "",
        "<w:p><w:r><w:t>Secret</w:t></w:r></w:p>".to_string(),
    );
    for (name, root, _, body) in parts.iter().chain([&header]) {
        files.push((format!("word/{name}.xml"), format!(r#"<w:{root} xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="{office}/relationships" xmlns:m="{office}/math">{body}</w:{root}>"#)));
    }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (path, content) in files {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    for id in 1..=pictures {
        zip.start_file(
            format!("word/media/p{id}.png"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        // The signature and the size are what is read of it.
        let mut picture =
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0".to_vec();
        picture.push(id as u8);
        zip.write_all(&picture).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn open(bytes: &[u8], recording: bool) -> WordDocument {
    let mut document =
        super::super::rewrite::run_ready(WordDocument::load(bytes, &Options::default())).unwrap();
    if recording {
        document.set_revision_session(Some(RevisionSession {
            author: Some("Me".into()),
            date: Some("2026-02-02T00:00:00Z".into()),
            ..Default::default()
        }));
    }
    document
}

fn selection(command: &Value) -> SelectionRange {
    let number = |name: &str| command[name].as_u64().unwrap_or(0) as usize;
    SelectionRange::new(
        TextPosition::new(number("start_paragraph"), number("start_offset")),
        TextPosition::new(number("end_paragraph"), number("end_offset")),
    )
}

/// The edits that no headless command makes.
fn direct_command(command: &Value) -> Option<Box<dyn crate::commands::Command>> {
    let range = selection(command);
    let control = command["control"].as_u64().unwrap_or(0) as usize;
    let kind = command["type"].as_str()?;
    if let Some(command) = crate::field_command(kind, range) {
        return Some(command);
    }
    let action = match kind {
        "delete_selection" => {
            return Some(Box::new(DeleteTextCommand::new(
                range,
                DeleteDirection::Backward,
            )))
        }
        "insert_hyperlink" => {
            return Some(Box::new(InsertHyperlinkCommand::new(
                range,
                command["text"].as_str().map(String::from),
                "https://example.com/".into(),
                None,
            )))
        }
        "remove_hyperlink" => return Some(Box::new(RemoveHyperlinkCommand::new(range))),
        "insert_page_break" => return Some(Box::new(InsertManualPageBreakCommand::new(range))),
        "remove_content_control" => ContentControlAction::Remove { control },
        "set_content_control_text" => ContentControlAction::SetText {
            control,
            text: "Other Co".into(),
        },
        "show_content_control_placeholder" => ContentControlAction::ShowPlaceholder { control },
        "insert_content_control" => ContentControlAction::Insert {
            kind: ContentControlKind::RichText,
            japanese: false,
        },
        "insert_form_field" => ContentControlAction::InsertFormField {
            kind: FormFieldKind::Text,
        },
        _ => return None,
    };
    Some(Box::new(action.command(range)))
}

fn apply(document: &mut WordDocument, command: &Value) -> Result<(), String> {
    apply_with(&mut CommandExecutor::new(), document, command)
}

/// Makes the edit in the history of `executor`.
fn apply_with(
    executor: &mut CommandExecutor,
    document: &mut WordDocument,
    command: &Value,
) -> Result<(), String> {
    let kind = command["type"].as_str().unwrap_or_default();
    let mut range = Some(selection(command));
    if REFERENCES.iter().any(|(tool, _)| *tool == kind) || kind == "add_source" {
        let name = kind.to_string();
        let edit = RunOnceEditCommand::new("reference", move |document| {
            crate::reference_edit(&name, document, range.unwrap())
                .unwrap_or_else(|| Err("no references here".into()))
        });
        return executor
            .execute(
                Box::new(edit),
                &mut CommandContext::new(document, &mut range),
            )
            .map_err(|error| error.to_string());
    }
    if let Some(direct) = direct_command(command) {
        let mut selection = range;
        let command = direct;
        return executor
            .execute(command, &mut CommandContext::new(document, &mut selection))
            .map_err(|error| error.to_string());
    }
    let command = serde_json::from_value(command.clone())
        .unwrap_or_else(|error| panic!("{command}: {error}"));
    apply_headless_commands_with_executor_to_document(
        document,
        executor,
        None,
        &HeadlessEditRequest {
            commands: vec![command],
        },
    )
    .map(|_| ())
    .map_err(|error| error.to_string())
}

/// The stories as saved.
fn stories(document: &WordDocument) -> Vec<(String, DocxXmlDocument)> {
    let raw = document.raw_document.as_ref().unwrap().to_string().unwrap();
    let mut stories = vec![(
        "document".to_string(),
        DocxXmlDocument::parse(&raw).unwrap(),
    )];
    for path in document.compared_part_paths() {
        let xml = document.read_xml_part_content(&path).unwrap();
        stories.push((path, DocxXmlDocument::parse(&xml).unwrap()));
    }
    stories
}

/// What a reader of the stories sees, a line for each paragraph: text with its
/// formatting, objects, and the notes and comments where they are anchored.
///
/// With `containers`, also what is in a link or a content control.
fn read(document: &WordDocument, containers: bool) -> String {
    let stories = stories(document);
    let comments = document
        .read_xml_part_content("word/comments.xml")
        .map(|xml| DocxXmlDocument::parse(&xml).unwrap());
    let reader = Reader {
        containers,
        commented: document.comments_on_content(),
        notes: stories
            .iter()
            .skip(1)
            .flat_map(|(_, story)| elements(&story.root().children))
            .filter_map(|note| Some((format!("{}{}", note.name, attribute(note, "w:id")?), note)))
            .collect(),
        comments: comments
            .iter()
            .flat_map(|part| elements(&part.root().children))
            .filter_map(|comment| Some((attribute(comment, "w:id")?.to_string(), comment)))
            .collect(),
    };
    let mut out = String::new();
    reader.write(stories[0].1.root(), "", &mut out);
    for (path, story) in &stories[1..] {
        if !path.contains("notes") {
            writeln!(out, "== {path}").unwrap();
            reader.write(story.root(), "", &mut out);
        }
    }
    // Two links to one place side by side are as good as one.
    out.replace("><hyperlink:", "")
}

/// A section by the height of its page, and whether it names a header.
fn section_name(section: &XmlElement) -> String {
    let height = child(section, "w:pgSz").and_then(|size| attribute(size, "w:h"));
    let header = child(section, "w:headerReference").map_or("", |_| " with header");
    format!("§{}{header}:", height.unwrap_or_default())
}

struct Reader<'a> {
    containers: bool,
    /// The comments that are on something. One whose text was deleted for
    /// good may stay beside it, and one whose deleted text is accepted goes.
    commented: HashSet<String>,
    notes: BTreeMap<String, &'a XmlElement>,
    comments: BTreeMap<String, &'a XmlElement>,
}

impl Reader<'_> {
    fn properties(element: &XmlElement) -> String {
        let mut out = String::new();
        for property in elements(&element.children) {
            if matches!(
                property.name.as_str(),
                "w:rPr" | "w:sectPr" | "w:tblW" | "w:lang" | "w:cnfStyle"
            ) {
                continue;
            }
            out.push_str(property.name.trim_start_matches("w:"));
            let mut values: Vec<_> = property.attributes.iter().map(|a| &a.value).collect();
            values.sort();
            for value in values.into_iter().filter(|value| *value != "continue") {
                write!(out, "={value}").unwrap();
            }
            out.push(';');
        }
        out
    }

    fn write(&self, element: &XmlElement, format: &str, out: &mut String) {
        let id = attribute(element, "w:id").unwrap_or_default();
        let name = element.name.as_str();
        match name {
            "w:sectPr" => out.push_str(&section_name(element)),
            "w:rPr" | "w:tblGrid" | "w:sdtPr" | "w:tblPr" => {}
            "w:pPr" | "w:tcPr" | "w:trPr" => {
                if let Some(section) = child(element, "w:sectPr") {
                    out.push_str(&section_name(section));
                }
                let properties = Self::properties(element);
                if !properties.is_empty() {
                    write!(out, "({properties})").unwrap();
                }
            }
            "w:p" => {
                self.inside(element, format, out);
                out.push('\n');
            }
            "w:tr" | "w:tc" => {
                out.push_str(if name == "w:tr" { "ROW " } else { "| " });
                self.inside(element, format, out);
            }
            "w:r" => {
                let format = child(element, "w:rPr").map_or(String::new(), Self::properties);
                self.inside(element, &format, out);
            }
            "w:t" | "w:delText" | "m:t" => {
                for character in block_text(element).chars() {
                    out.push(character);
                    if !format.is_empty() {
                        write!(out, "<{format}>").unwrap();
                    }
                }
            }
            "w:instrText" | "w:delInstrText" => {
                for node in &element.children {
                    if let XmlNode::Text(text) = node {
                        out.push_str(text);
                    }
                }
            }
            "w:fldSimple" => {
                write!(out, "{{{}:", attribute(element, "w:instr").unwrap()).unwrap();
                self.inside(element, format, out);
                out.push('}');
            }
            "w:fldChar" => out.push_str(match attribute(element, "w:fldCharType") {
                Some("begin") => "{",
                Some("separate") => ":",
                _ => "}",
            }),
            "w:footnoteReference" | "w:endnoteReference" => {
                let note = format!("{}{id}", name.replace("Reference", ""));
                out.push_str(if name == "w:footnoteReference" {
                    "*["
                } else {
                    "**["
                });
                match self.notes.get(&note) {
                    Some(note) => {
                        let mut text = String::new();
                        self.inside(note, "", &mut text);
                        out.push_str(text.trim_end());
                    }
                    None => out.push_str("NO NOTE"),
                }
                out.push(']');
            }
            "w:commentReference" if !self.commented.contains(id) => {}
            "w:commentReference" => match self.comments.get(id) {
                Some(comment) => write!(out, "@[{}]", block_text(comment)).unwrap(),
                None => out.push_str("@[NO COMMENT]"),
            },
            "w:drawing" => {
                out.push('#');
                if let Some(picture) = named(element, "a:blip") {
                    let id = attribute(picture, "r:embed").unwrap();
                    out.push_str(id.trim_start_matches("rId"));
                }
            }
            "w:hyperlink" | "w:sdt" if !self.containers => self.inside(element, format, out),
            "w:ruby" | "m:oMath" | "w:hyperlink" | "w:sdt" => {
                write!(out, "<{}:", name.split(':').nth(1).unwrap()).unwrap();
                self.inside(element, format, out);
                out.push('>');
            }
            "w:ins" | "w:del" | "w:moveFrom" | "w:moveTo" => {
                write!(out, "[{name} ").unwrap();
                self.inside(element, format, out);
                out.push(']');
            }
            _ => self.inside(element, format, out),
        }
    }

    fn inside(&self, element: &XmlElement, format: &str, out: &mut String) {
        for child in elements(&element.children) {
            self.write(child, format, out);
        }
    }
}

/// What others changed: for each kind and author the text, and the properties
/// recorded. An edit may split a change, so how many there are does not count.
fn changes_of_others(document: &WordDocument) -> Vec<String> {
    fn collect(element: &XmlElement, texts: &mut BTreeMap<String, Vec<char>>) {
        let author = attribute(element, "w:author").unwrap_or_default();
        if !author.is_empty() && author != "Me" {
            let mut kind = format!("{} {author}", element.name);
            let mut text = String::new();
            if element.name.ends_with("Change") {
                let mut record = unbound(element);
                record
                    .attributes
                    .retain(|attribute| attribute.name != "w:id");
                let record = fingerprint(&record, Compared::Everything);
                write!(kind, " {record:x}").unwrap();
            } else {
                direct_text(element, &mut text);
            }
            if is_revision(element) || !element.name.starts_with("w:ins") {
                texts.entry(kind).or_default().extend(text.chars());
            }
        }
        elements(&element.children).for_each(|child| collect(child, texts));
    }
    fn direct_text(element: &XmlElement, out: &mut String) {
        for child in elements(&element.children) {
            let is_mine = attribute(child, "w:author") == Some("Me");
            if is_revision(child) && !(is_mine && takes_out(child)) {
                continue;
            }
            if matches!(child.name.as_str(), "w:t" | "w:delText") {
                out.push_str(&block_text(child));
            } else {
                direct_text(child, out);
            }
        }
    }
    let mut texts = BTreeMap::new();
    for (_, story) in stories(document) {
        collect(story.root(), &mut texts);
    }
    texts
        .into_iter()
        .map(|(kind, mut text)| {
            text.sort_unstable();
            format!("{kind} {:?}", text.into_iter().collect::<String>())
        })
        .collect()
}

fn named<'a>(element: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    elements(&element.children).find_map(|child| {
        (child.name == name)
            .then_some(child)
            .or_else(|| named(child, name))
    })
}

/// What the stories of the saved file name that is not in it.
fn dangling(document: &WordDocument) -> Vec<String> {
    fn collect(element: &XmlElement, named: &mut Vec<(String, String)>) {
        for attribute in &element.attributes {
            if attribute.name.starts_with("r:") {
                named.push((element.name.clone(), attribute.value.clone()));
            }
        }
        elements(&element.children).for_each(|child| collect(child, named));
    }
    use std::io::Read;
    let saved = document.export_docx().unwrap();
    let mut files = zip::ZipArchive::new(std::io::Cursor::new(saved)).unwrap();
    let mut text = |path: &str| {
        let mut text = String::new();
        let mut file = files.by_name(path).ok()?;
        file.read_to_string(&mut text).unwrap();
        Some(text)
    };
    let mut faults = Vec::new();
    let mut parts = Vec::new();
    let mut anchored = Vec::new();
    for path in ["document", "footnotes", "endnotes", "comments"] {
        let Some(story) = text(&format!("word/{path}.xml")) else {
            continue;
        };
        let story = DocxXmlDocument::parse(&story).unwrap();
        let relationships = text(&format!("word/_rels/{path}.xml.rels"))
            .map(|xml| DocxXmlDocument::parse(&xml).unwrap());
        let mut named = Vec::new();
        collect(story.root(), &mut named);
        for (element, id) in named {
            let related = relationships.as_ref().and_then(|part| {
                elements(&part.root().children).find(|one| attribute(one, "Id") == Some(&id))
            });
            match related {
                None => faults.push(format!("{path}: {element} names {id}, which is not there")),
                Some(one) if attribute(one, "TargetMode").is_none() => {
                    parts.push(format!("word/{}", attribute(one, "Target").unwrap()));
                }
                Some(_) => {}
            }
        }
        if path == "document" {
            let mut stack = vec![story.root()];
            while let Some(element) = stack.pop() {
                if element.name == "w:commentReference" {
                    anchored.push(attribute(element, "w:id").unwrap().to_string());
                }
                stack.extend(elements(&element.children));
            }
        } else if path == "comments" {
            for id in &anchored {
                if !elements(&story.root().children)
                    .any(|comment| attribute(comment, "w:id") == Some(id))
                {
                    faults.push(format!("comment {id} is not there"));
                }
            }
        }
    }
    let there: Vec<String> = files
        .file_names()
        .map(|name| name.unwrap().into_owned())
        .collect();
    parts.retain(|part| !there.contains(part));
    faults.extend(parts.iter().map(|part| format!("{part} is not there")));
    faults
}

/// What is wrong with the file itself.
fn faults(document: &WordDocument) -> Vec<String> {
    let mut faults = dangling(document);
    let mut references: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for (path, story) in stories(document) {
        let mut seen: HashSet<(&str, String)> = HashSet::new();
        let mut depth = Vec::new();
        let mut stack = vec![(story.root(), false)];
        while let Some((element, in_deletion)) = stack.pop() {
            let name = element.name.as_str();
            let id = attribute(element, "w:id").unwrap_or_default().to_string();
            let kind = match name {
                "w:ins" | "w:del" | "w:cellIns" | "w:cellDel" | "w:moveFrom" | "w:moveTo" => {
                    Some("revision")
                }
                _ if name.ends_with("PrChange") => Some("revision"),
                "w:commentRangeStart"
                | "w:commentRangeEnd"
                | "w:commentReference"
                | "w:bookmarkStart" => Some(name),
                "w:footnote" | "w:endnote" => {
                    notes.push(format!("{name}Reference{id}"));
                    None
                }
                "w:footnoteReference" | "w:endnoteReference" => {
                    references.push(format!("{name}{id}"));
                    None
                }
                "w:sdtPr" => {
                    let id = child(element, "w:id").and_then(|id| attribute(id, "w:val"));
                    if id.is_some_and(|id| !seen.insert(("sdt", id.into()))) {
                        faults.push(format!("{path}: two content controls {id:?}"));
                    }
                    None
                }
                _ => None,
            };
            if let Some(kind) = kind {
                if !seen.insert((kind, id.clone())) {
                    faults.push(format!("{path}: {name} {id} twice"));
                }
            }
            match name {
                "w:t" | "w:instrText" if in_deletion => {
                    faults.push(format!("{path}: {name} in a deletion"));
                }
                "w:delText" | "w:delInstrText" if !in_deletion => {
                    faults.push(format!("{path}: {name} outside a deletion"));
                }
                "w:fldChar" => match attribute(element, "w:fldCharType") {
                    Some("begin") => depth.push(in_deletion),
                    Some("end") => match depth.pop() {
                        Some(began) if began == in_deletion => {}
                        _ => faults.push(format!("{path}: a field ends that did not begin")),
                    },
                    _ => {}
                },
                _ => {}
            }
            // The text of a text box has marks of its own.
            let in_deletion = name != "w:txbxContent" && (in_deletion || takes_out(element));
            let children: Vec<_> = elements(&element.children).collect();
            stack.extend(children.into_iter().rev().map(|child| (child, in_deletion)));
        }
        if !depth.is_empty() {
            faults.push(format!("{path}: a field does not end"));
        }
    }
    // A comment and the name of a bookmark are in one part of the file only.
    let mut ranges: Vec<String> = Vec::new();
    for (_, story) in stories(document) {
        let mut stack = vec![story.root()];
        while let Some(element) = stack.pop() {
            let key = match element.name.as_str() {
                "w:commentRangeStart" | "w:commentRangeEnd" | "w:commentReference" => "w:id",
                "w:bookmarkStart" => "w:name",
                _ => "",
            };
            ranges.extend(attribute(element, key).map(|id| format!("{} {id}", element.name)));
            stack.extend(elements(&element.children));
        }
    }
    ranges.sort();
    let twice = ranges.windows(2).filter(|pair| pair[0] == pair[1]);
    faults.extend(twice.map(|pair| format!("{} twice in the file", pair[0])));
    for name in &references {
        if references.iter().filter(|other| *other == name).count() > 1 {
            faults.push(format!("{name} is referenced twice"));
        }
        if !notes.contains(name) {
            faults.push(format!("{name} has no note"));
        }
    }
    for name in &notes {
        if notes.iter().filter(|other| *other == name).count() > 1 {
            faults.push(format!("{name}: two notes"));
        }
    }
    faults
}

/// The text that every bookmark and every comment is on, a line for each. One
/// that stands for the old place of another is no bookmark of the document.
fn ranges(document: &WordDocument) -> BTreeMap<String, String> {
    fn collect(
        element: &XmlElement,
        open: &mut Vec<(String, String)>,
        found: &mut BTreeMap<String, String>,
    ) {
        for child in elements(&element.children) {
            let id = attribute(child, "w:id").unwrap_or_default();
            match child.name.as_str() {
                "w:bookmarkStart" => {
                    let name = attribute(child, "w:name").unwrap_or_default();
                    open.push((format!("bookmark {id}"), format!("bookmark {name}")));
                    found.insert(format!("bookmark {name}"), String::new());
                }
                "w:commentRangeStart" => {
                    open.push((format!("comment {id}"), format!("comment {id}")));
                    found.insert(format!("comment {id}"), String::new());
                }
                "w:bookmarkEnd" => open.retain(|(key, _)| *key != format!("bookmark {id}")),
                "w:commentRangeEnd" => open.retain(|(key, _)| *key != format!("comment {id}")),
                "mc:Fallback" | "w:pPr" | "w:rPr" => {}
                "w:t" | "w:delText" => {
                    for (_, name) in open.iter() {
                        found.get_mut(name).unwrap().push_str(&block_text(child));
                    }
                }
                name => {
                    collect(child, open, found);
                    if name == "w:p" {
                        for (_, name) in open.iter() {
                            found.get_mut(name).unwrap().push('¶');
                        }
                    }
                }
            }
        }
    }
    let mut found = BTreeMap::new();
    for (_, story) in stories(document) {
        collect(story.root(), &mut Vec::new(), &mut found);
    }
    found.retain(|name, _| !name.starts_with("bookmark _Was"));
    found
}

/// The ranges in `found` that are not as in `expected`: the ones on nothing
/// are as good as gone.
fn misplaced(
    what: &str,
    expected: &BTreeMap<String, String>,
    found: &BTreeMap<String, String>,
) -> Vec<String> {
    let names: BTreeSet<&String> = expected.keys().chain(found.keys()).collect();
    names
        .into_iter()
        .filter_map(|name| {
            let of = |ranges: &BTreeMap<String, String>| ranges.get(name).cloned();
            let (expected, found) = (of(expected), of(found));
            let is_same = expected.clone().unwrap_or_default() == found.clone().unwrap_or_default();
            (!is_same).then(|| format!("{what}: {name} is on {found:?}, not on {expected:?}"))
        })
        .collect()
}

fn reopened(document: &WordDocument) -> WordDocument {
    open(&document.export_docx().unwrap(), false)
}

fn decided(document: &WordDocument, name: &str) -> Result<WordDocument, String> {
    let mut document = reopened(document);
    match apply(&mut document, &json!({ "type": name })) {
        Err(error) if !error.contains("no ") && !error.contains("not found") => {
            return Err(format!("{name}: {error}"))
        }
        _ => {}
    }
    Ok(document)
}

/// Decides the changes one after the other, each time any of those left.
fn decided_singly(
    document: &WordDocument,
    accept: bool,
    random: &mut Random,
) -> Result<WordDocument, String> {
    let mut document = reopened(document);
    let name = if accept {
        "accept_revisions"
    } else {
        "reject_revisions"
    };
    for _ in 0..400 {
        // One that stands in another shows once that is decided.
        let ids: Vec<String> = revision_ids(&document);
        if ids.is_empty() {
            return Ok(document);
        }
        let id = random.pick(&ids);
        let xml = |document: &WordDocument| {
            stories(document)
                .iter()
                .map(|(_, story)| story.to_string().unwrap())
                .collect::<String>()
        };
        let before = xml(&document);
        apply(&mut document, &json!({ "type": name, "revision_id": id }))
            .map_err(|error| format!("{name}, one by one: {error}"))?;
        if xml(&document) == before {
            let at = before.find(&format!("w:id=\"{id}\"")).unwrap_or(0);
            let change = &before[before[..at].rfind('<').unwrap_or(0)..];
            let change: String = change.chars().take(300).collect();
            return Err(format!("{name}, one by one: {id} stays: {change}"));
        }
    }
    Err(format!("{name}, one by one: there is no end"))
}

/// The changes a review shows, those of the parts included.
fn revision_ids(document: &WordDocument) -> Vec<String> {
    use jade_docx_headless_api::{HeadlessQuery, HeadlessQueryRequest, HeadlessQueryResult};
    let query = HeadlessQuery::Revisions {
        start_revision: 0,
        max_revisions: 1000,
        kind: None,
        author: None,
        date_from: None,
        date_to: None,
    };
    let result = crate::headless_api::execute_headless_queries_on_document(
        document,
        &HeadlessQueryRequest {
            queries: vec![query],
        },
    )
    .unwrap();
    let Some(HeadlessQueryResult::Revisions { revisions, .. }) = result.results.into_iter().next()
    else {
        panic!("no revisions");
    };
    let body = revisions.into_iter().filter_map(|revision| revision.id);
    let parts = document.story_revisions().into_iter();
    let mut ids: Vec<String> = body
        .chain(parts.filter_map(|revision| revision.id))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

fn diff(what: &str, expected: &str, found: &str) -> Option<String> {
    (expected != found).then(|| {
        let lines: Vec<&str> = expected.lines().collect();
        let others: Vec<&str> = found.lines().collect();
        let first = lines
            .iter()
            .zip(&others)
            .position(|(a, b)| a != b)
            .unwrap_or(lines.len().min(others.len()));
        let line = |lines: &[&str]| lines.get(first).copied().unwrap_or("(none)").to_string();
        format!(
            "{what}, line {first}:\n    expected {}\n    found    {}",
            line(&lines),
            line(&others)
        )
    })
}

/// A comment on all of the replaced text stays on what replaces it when that
/// is recorded, and beside it when not. A selected field beside text
/// deleted before stays when the replacement is not recorded.
fn uncommented(text: &str) -> String {
    let text = text.replace("{ DATE :2026}", "");
    let mut parts = text.split("@[");
    let first = parts.next().unwrap_or_default().to_string();
    parts.fold(first, |text, part| {
        text + part.split_once(']').map_or(part, |(_, rest)| rest)
    })
}

/// Whether a paragraph with a change on its mark is all there is between two
/// tables. Decided before the changes of the tables, it stays as an empty
/// paragraph: without it the tables would be one.
fn keeps_tables_apart(document: &WordDocument) -> bool {
    fn blocks(element: &XmlElement) -> Vec<&XmlElement> {
        element
            .children
            .iter()
            .filter_map(|node| match node {
                XmlNode::Element(block) if matches!(block.name.as_str(), "w:p" | "w:tbl") => {
                    Some(block)
                }
                _ => None,
            })
            .collect()
    }
    fn find(element: &XmlElement) -> bool {
        blocks(element).windows(3).any(|blocks| {
            blocks[0].name == "w:tbl"
                && blocks[2].name == "w:tbl"
                && paragraph_mark(blocks[1]).any(is_revision)
        }) || elements(&element.children).any(find)
    }
    find(document.raw_document.as_ref().unwrap().root())
}

/// Whether deciding the `change` takes a paragraph's mark and all of its text.
/// Which format the paragraph it joins has then depends on what is decided
/// first: an empty paragraph gives way to the next one, one with text does not.
fn empties_a_paragraph(document: &WordDocument, change: &str) -> bool {
    fn keeps_a_run(element: &XmlElement, change: &str) -> bool {
        elements(&element.children)
            .any(|child| child.name == "w:r" || child.name != change && keeps_a_run(child, change))
    }
    fn find(element: &XmlElement, change: &str) -> bool {
        element.name == "w:p"
            && paragraph_mark(element).any(|mark| mark.name == change)
            && !keeps_a_run(element, change)
            || elements(&element.children).any(|child| find(child, change))
    }
    find(document.raw_document.as_ref().unwrap().root(), change)
}

fn without_formats_of_paragraphs(text: &str) -> String {
    text.lines()
        .map(|line| match line.strip_prefix('(') {
            Some(line) => line.split_once(')').map_or(line, |(_, text)| text),
            None => line,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Where deciding the changes one by one gives another document than deciding
/// them all at once.
fn decided_otherwise(recorded: &WordDocument, random: &mut Random) -> Vec<String> {
    let mut broken = Vec::new();
    for (accept, name) in [(false, "reject_revisions"), (true, "accept_revisions")] {
        let emptied = empties_a_paragraph(recorded, if accept { "w:del" } else { "w:ins" });
        let read = |document: &WordDocument| {
            let text = read(document, false);
            if emptied {
                without_formats_of_paragraphs(&text)
            } else {
                text
            }
        };
        let at_once = decided(recorded, name).map(|document| (read(&document), ranges(&document)));
        let singly = decided_singly(recorded, accept, random);
        match (at_once, singly) {
            (Ok(at_once), Ok(singly)) => {
                let what = format!("{name}, one by one");
                if !keeps_tables_apart(recorded) {
                    broken.extend(diff(&what, &at_once.0, &read(&singly)));
                    broken.extend(misplaced(&what, &at_once.1, &ranges(&singly)));
                }
                broken.extend(
                    faults(&singly)
                        .iter()
                        .map(|fault| format!("{what}: {fault}")),
                );
            }
            (Ok(_), Err(error)) => broken.push(error),
            (Err(_), _) => {}
        }
    }
    broken
}

/// What does not hold after an edit of each of `kinds`, one after the other,
/// in the document `bytes`. The edits go to `commands`.
fn broken_after(
    bytes: &[u8],
    kinds: &[&str],
    random: &mut Random,
    commands: &mut Vec<Value>,
) -> Vec<String> {
    let before = open(bytes, false);
    let mut recorded = open(bytes, true);
    for kind in kinds {
        let command = command(kind, &recorded, random);
        commands.push(command);
        if apply(&mut recorded, commands.last().unwrap()).is_err() {
            commands.pop();
        }
    }
    let containers = !commands.iter().any(regroups);
    let mut broken = faults(&recorded);
    match (
        decided(&before, "reject_revisions"),
        decided(&recorded, "reject_revisions"),
    ) {
        (Ok(expected), Ok(found)) => {
            let unlinks = commands
                .iter()
                .any(|edit| edit["type"] == "remove_hyperlink");
            let read = |document: &WordDocument| {
                let text = read(document, containers);
                // The look of a link goes with it.
                if unlinks {
                    text.replace("rStyle=Hyperlink;", "").replace("<>", "")
                } else {
                    text
                }
            };
            broken.extend(diff("rejected", &read(&expected), &read(&found)));
            broken.extend(faults(&found));
            broken.extend(misplaced_by(
                "reject_revisions",
                &before,
                &before,
                &recorded,
                commands,
            ));
        }
        (Err(error), _) | (_, Err(error)) => broken.push(error),
    }
    broken.extend(decided_otherwise(&recorded, random));
    if let Ok(folder) = std::env::var("RECORDING_SHOW") {
        for (name, document) in [("before", &before), ("recorded", &recorded)] {
            for (path, story) in stories(document) {
                let path = path.replace('/', "_").replace(".xml", "");
                let xml = story.to_string().unwrap().replace("<w:p>", "\n<w:p>");
                std::fs::write(format!("{folder}/{name}-{path}.xml"), xml).unwrap();
            }
        }
    }
    broken
}

/// Whether what is recorded of `command` leaves links and content controls
/// around the text otherwise: a control put around nothing but deleted text
/// changes nothing to read, Word records no change of a link, and a section
/// break or a table of contents does not go into a control in a line.
fn regroups(command: &Value) -> bool {
    matches!(
        command["type"].as_str(),
        Some(
            "insert_content_control"
                | "insert_hyperlink"
                | "insert_built_in_toc"
                | "insert_manual_toc"
                | "insert_section_break"
                | "insert_toc"
                | "make_index"
                | "remove_hyperlink"
        )
    )
}

/// Whether `command` replaces text of more than one cell.
fn spans_cells(document: &WordDocument, command: &Value) -> bool {
    let place = |name: &str| command[name].as_u64().map(|index| index as usize);
    let (Some(start), Some(end)) = (place("start_paragraph"), place("end_paragraph")) else {
        return false;
    };
    start != end && (start..=end).any(|index| document.paragraph_is_in_table(index))
}

/// Whether the range of `command` holds the end of a section between its first
/// and its last paragraph. Deleted at once, that section takes its header along;
/// where its mark is accepted as deleted, it leaves it to the next one, as where
/// only the mark is deleted.
fn ends_a_section_inside(document: &WordDocument, command: &Value) -> bool {
    let place = |name: &str| command[name].as_u64().map_or(0, |index| index as usize);
    (place("start_paragraph") + 1..place("end_paragraph")).any(|index| {
        (document.paragraph(index))
            .and_then(|paragraph| paragraph.properties.as_ref())
            .is_some_and(|properties| properties.section.is_some())
    })
}

/// What [`read`] gives without the headers of the sections.
fn without_headers(text: &str) -> String {
    let text = text.replace(" with header:", ":");
    let stories: Vec<&str> = text
        .split("== ")
        .filter(|story| !story.starts_with("word/header"))
        .collect();
    stories.join("== ")
}

/// The comments and bookmarks of `before` that the decision `name` on
/// `recorded` does not leave where they are in `expected`.
///
/// Text put in at the end of a range is in it when it is recorded and beside
/// it when not, or the other way round, so that of `commands` is left out, and
/// so is a page break.
fn misplaced_by(
    name: &str,
    before: &WordDocument,
    expected: &WordDocument,
    recorded: &WordDocument,
    commands: &[Value],
) -> Vec<String> {
    let known = ranges(before);
    let ranges = |document: &WordDocument| {
        let mut ranges = ranges(&decided(document, name)?);
        ranges.retain(|name, _| known.contains_key(name));
        for text in commands
            .iter()
            .filter_map(|command| command["text"].as_str())
        {
            for range in ranges.values_mut().filter(|_| !text.is_empty()) {
                *range = range.replace(text, "");
            }
        }
        let breaks = |command: &Value| command["type"] == "insert_page_break";
        if name == "accept_revisions" && commands.iter().any(breaks) {
            for range in ranges.values_mut() {
                range.truncate(range.trim_end_matches('¶').len());
            }
        }
        Ok::<_, String>(ranges)
    };
    match (ranges(expected), ranges(recorded)) {
        (Ok(expected), Ok(mut found)) => {
            if name == "accept_revisions" {
                // Part of the text that took the place of a range's own can be
                // the same as before, and the range is on that.
                found.retain(|name, _| expected.contains_key(name));
            }
            misplaced(name, &expected, &found)
        }
        (Err(error), _) | (_, Err(error)) => vec![error],
    }
}

/// [`misplaced_by`] either decision on edits that make `plain` of `before`
/// when they are not recorded.
fn misplaced_by_decisions(
    before: &WordDocument,
    plain: &WordDocument,
    recorded: &WordDocument,
    commands: &[Value],
) -> Vec<String> {
    let mut broken = misplaced_by("reject_revisions", before, before, recorded, commands);
    broken.extend(misplaced_by(
        "accept_revisions",
        before,
        plain,
        recorded,
        commands,
    ));
    broken
}

/// What does not hold after `command` in the document `bytes`. `None` when
/// the command does nothing there.
fn broken(bytes: &[u8], command: &Value) -> Option<Vec<String>> {
    let before = open(bytes, false);
    let mut plain = open(bytes, false);
    if let Err(error) = apply(&mut plain, command) {
        if std::env::var("RECORDING_KIND").is_ok() {
            eprintln!("## {}: {error}", command["type"]);
        }
        return None;
    }
    let mut recorded = open(bytes, true);
    if let Err(error) = apply(&mut recorded, command) {
        if error.contains("a table inserted into a note cannot be tracked") {
            return None;
        }
        return Some(vec![format!("the edit is refused: {error}")]);
    }
    if read(&plain, true) == read(&before, true) {
        return None;
    }
    if let Ok(folder) = std::env::var("RECORDING_SHOW") {
        let decided_as = |document, name| decided(document, name).unwrap();
        for (name, document) in [
            ("before", &before),
            ("plain", &plain),
            ("recorded", &recorded),
            ("before-rejected", &decided_as(&before, "reject_revisions")),
            ("rejected", &decided_as(&recorded, "reject_revisions")),
            ("plain-accepted", &decided_as(&plain, "accept_revisions")),
            ("accepted", &decided_as(&recorded, "accept_revisions")),
        ] {
            for (path, story) in stories(document) {
                let path = path.replace('/', "_").replace(".xml", "");
                let xml = story.to_string().unwrap().replace("<w:p>", "\n<w:p>");
                std::fs::write(format!("{folder}/{name}-{path}.xml"), xml).unwrap();
            }
        }
    }
    let mut broken = faults(&recorded);
    let section_ends_inside = ends_a_section_inside(&before, command);
    // Text put in where a link or a content control begins is in it when it is
    // recorded and beside it when not.
    let mut check = |name: &str, what: &str, expected: &WordDocument, containers: bool| {
        let decide = || {
            let found = decided(&recorded, name)?;
            let read = |document: &WordDocument| {
                let mut text = read(document, containers);
                if name == "accept_revisions"
                    && [
                        "insert_date_time_field",
                        "insert_enclosed_character",
                        "insert_field",
                        "insert_field_code",
                        "insert_hyperlink",
                        "insert_page_break",
                        "replace_placeholder",
                        "replace_range",
                    ]
                    .contains(&command["type"].as_str().unwrap_or_default())
                {
                    text = uncommented(&text);
                }
                if name == "accept_revisions" && section_ends_inside {
                    text = without_headers(&text);
                }
                text
            };
            let expected = read(&decided(expected, name)?);
            Ok::<_, String>((expected, read(&found), faults(&found)))
        };
        match decide() {
            Ok((expected, found, faults)) => {
                broken.extend(diff(what, &expected, &found));
                broken.extend(faults.iter().map(|fault| format!("{what}: {fault}")));
            }
            Err(error) => broken.push(error),
        }
    };
    let containers = !regroups(command);
    check("reject_revisions", "rejected", &before, containers);
    check("accept_revisions", "accepted", &plain, false);
    // A comment that the edit leaves on something is there once the edit is
    // accepted, but for one in a cell of its own, which the new text is not in.
    let comments = |document: &WordDocument| -> Result<BTreeSet<String>, String> {
        let accepted = decided(document, "accept_revisions")?;
        let on_content = accepted.comments_on_content();
        Ok((accepted.comments.keys())
            .filter(|id| on_content.contains(*id))
            .cloned()
            .collect())
    };
    match (comments(&plain), comments(&recorded)) {
        (Ok(expected), Ok(found)) if !spans_cells(&before, command) => {
            let lost: Vec<_> = expected.difference(&found).collect();
            if !lost.is_empty() {
                broken.push(format!("accepted: comments {lost:?} are lost"));
            }
        }
        (Err(error), _) | (_, Err(error)) => broken.push(error),
        _ => {}
    }
    broken.extend(misplaced_by_decisions(
        &before,
        &plain,
        &recorded,
        std::slice::from_ref(command),
    ));
    let mut random = Random(bytes.len() as u64 | 1);
    broken.extend(decided_otherwise(&recorded, &mut random));
    let (theirs, now) = (changes_of_others(&before), changes_of_others(&recorded));
    if theirs != now {
        let gone: Vec<_> = theirs
            .iter()
            .filter(|change| !now.contains(change))
            .collect();
        let new: Vec<_> = now
            .iter()
            .filter(|change| !theirs.contains(change))
            .collect();
        broken.push(format!("changes of others: gone {gone:?} new {new:?}"));
    }
    Some(broken)
}

/// A place in the text of `document`, as an edit names it. With `top_level`
/// one in the body and outside tables.
fn position(document: &WordDocument, random: &mut Random, top_level: bool) -> (usize, usize) {
    let paragraphs: Vec<usize> = (0..document.paragraph_count())
        .filter(|&index| {
            !top_level
                || document.is_body_paragraph_surface(index)
                    && !document.paragraph_is_in_table(index)
                    // Two tables side by side are one table in Word.
                    && document
                        .story_neighbor(index, true)
                        .is_some_and(|next| !document.paragraph_is_in_table(next))
        })
        .collect();
    let paragraph = *random.pick(&paragraphs);
    let text: String = document
        .paragraph(paragraph)
        .into_iter()
        .flat_map(|paragraph| &paragraph.runs)
        .map(|run| run.text.as_str())
        .collect();
    let places: Vec<usize> = text
        .char_indices()
        .map(|(at, _)| at)
        .chain([text.len()])
        .collect();
    let place = TextPosition::new(paragraph, *random.pick(&places));
    let place = document.model_to_rendered_text_position(place);
    (place.paragraph, place.offset)
}

fn command(kind: &str, document: &WordDocument, random: &mut Random) -> Value {
    let top_level = matches!(
        kind,
        "convert_text_to_table" | "sort_paragraphs" | "insert_blank_page" | "insert_section_break"
    ) || kind.starts_with("make_");
    let mut place = || position(document, random, top_level);
    let (a, b) = (place(), place());
    let (mut start, mut end) = (a.min(b), a.max(b));
    if (random.below(3) > 0 || kind == "insert_content_control") && start.0 != end.0 {
        // More often within one paragraph.
        end = (start.0, document.rendered_paragraph_len(start.0));
    }
    if top_level {
        end = start;
    }
    if REFERENCES.iter().any(|(tool, _)| *tool == kind) || kind == "add_source" {
        let place = json!({
            "type": kind,
            "start_paragraph": start.0, "start_offset": start.1,
            "end_paragraph": start.0, "end_offset": start.1,
        });
        return place;
    }
    if kind == "edit_field_code" {
        // The first field there is.
        start = (0, 0);
        end = (document.paragraph_count() - 1, 0);
    }
    if kind == "remove_hyperlink" {
        start.1 = 0;
        end = (start.0, document.rendered_paragraph_len(start.0));
    }
    let texts = matches!(
        kind,
        "insert_hyperlink" | "insert_enclosed_character" | "set_ruby"
    );
    if texts && start.0 != end.0 {
        end = (start.0, document.rendered_paragraph_len(start.0));
    }
    let row = random.below(3);
    let column = random.below(3);
    let equation = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>y</m:t></m:r></m:oMath>"#;
    let mut command = match kind {
        "change_case" => json!({ "mode": random.pick(&["upper", "lower"]) }),
        "insert_field" => json!({ "kind": "page", "cached_text": "7" }),
        "insert_equation" => json!({ "omml": equation, "placement": "inline" }),
        "insert_shape" => {
            json!({ "shape": "rectangle", "width_px": 40, "height_px": 20, "border_width_px": 1, "text": "boxed" })
        }
        "insert_table" => json!({ "after_paragraph": start.0, "rows": 2, "columns": 2 }),
        "insert_positional_tab" => json!({ "alignment": "center" }),
        "update_footnote" => json!({ "footnote_id": "1", "text": "Seller shall pay beta" }),
        "delete_footnote" | "convert_footnote_to_endnote" => json!({ "footnote_id": "1" }),
        "insert_footnote" => json!({ "text": "new note" }),
        "insert_table_column" | "delete_table_column" => {
            json!({ "table_order_index": 0, "column_index": column })
        }
        "insert_table_row" | "delete_table_row" => {
            json!({ "table_order_index": 0, "row_index": row })
        }
        "delete_table_cell" => {
            json!({ "table_order_index": 0, "row": row, "column": column, "direction": random.pick(&["shift_left", "shift_up"]) })
        }
        "insert_table_cell" => {
            json!({ "table_order_index": 0, "row": row, "column": column, "direction": random.pick(&["shift_right", "shift_down"]) })
        }
        "sort_table" => {
            json!({ "table_order_index": 0, "keys": [{ "column": 0, "kind": "text", "descending": false }], "header_rows": 0 })
        }
        "sort_paragraphs" => {
            json!({ "start_paragraph": b.0, "end_paragraph": b.0 + 3, "kind": "text", "descending": false, "header": false })
        }
        "convert_text_to_table" => json!({ "separator": "comma", "columns": null }),
        "convert_table_to_text" => json!({ "table_order_index": 0, "separator": "tab" }),
        "replace_range" => json!({ "text": random.pick(&["typed", "", "二"]) }),
        "insert_text" => json!({ "text": "typed" }),
        "delete_text" => json!({ "direction": random.pick(&["backward", "forward"]), "count": 1 }),
        "insert_paragraph_break" => json!({ "count": 1 }),
        "insert_blank_page" => json!({}),
        "set_paragraph_alignment" => json!({ "alignment": "right" }),
        "apply_bold" => json!({ "enabled": true }),
        "update_fields"
        | "unlink_fields"
        | "insert_field_code"
        | "edit_field_code"
        | "remove_hyperlink"
        | "insert_page_break"
        | "clear_formatting"
        | "insert_content_control"
        | "insert_form_field" => json!({}),
        "insert_hyperlink" => json!({ "text": random.pick(&[Some("link"), None]) }),
        "insert_date_time_field" => {
            json!({ "time": false, "format": "yyyy", "cached_text": "2026" })
        }
        "insert_enclosed_character" => json!({ "text": "印", "enclosure": "○" }),
        "set_ruby" => json!({ "ruby": random.pick(&[json!({ "text": "ルビ" }), Value::Null]) }),
        "insert_endnote" => json!({ "text": "new note" }),
        "insert_section_break" => json!({ "break_type": "next_page" }),
        "set_font_size" => json!({ "font_size": 20.0 }),
        "set_paragraph_style" => json!({ "style_id": "Heading1" }),
        "set_paragraph_indent" => json!({ "left": 20.0, "clear_special": false }),
        "remove_content_control"
        | "set_content_control_text"
        | "show_content_control_placeholder" => json!({ "control": random.below(3) }),
        "replace_placeholder" => json!({ "placeholder": "alpha", "text": "omega" }),
        _ => unreachable!("{kind}"),
    };
    command["type"] = json!(kind);
    let fields: &[(&str, usize)] = match kind {
        "insert_text"
        | "insert_footnote"
        | "insert_endnote"
        | "insert_section_break"
        | "insert_paragraph_break"
        | "insert_equation"
        | "insert_shape"
        | "insert_positional_tab"
        | "delete_text" => &[("paragraph", start.0), ("offset", start.1)],
        "set_paragraph_alignment"
        | "set_paragraph_style"
        | "set_paragraph_indent"
        | "convert_text_to_table" => &[("start_paragraph", start.0), ("end_paragraph", end.0)],
        "set_ruby" => &[
            ("paragraph", start.0),
            ("start_offset", start.1),
            ("end_offset", end.1),
        ],
        "apply_bold"
        | "set_font_size"
        | "clear_formatting"
        | "insert_hyperlink"
        | "remove_hyperlink"
        | "insert_field_code"
        | "edit_field_code"
        | "insert_date_time_field"
        | "insert_enclosed_character"
        | "insert_page_break"
        | "change_case"
        | "insert_field"
        | "insert_blank_page"
        | "insert_content_control"
        | "insert_form_field"
        | "replace_range" => &[
            ("start_paragraph", start.0),
            ("start_offset", start.1),
            ("end_paragraph", end.0),
            ("end_offset", end.1),
        ],
        _ => &[],
    };
    for (name, value) in fields {
        command[name] = json!(value);
    }
    command
}

const KINDS: &[&str] = &[
    "apply_bold",
    "change_case",
    "clear_formatting",
    "convert_footnote_to_endnote",
    "convert_table_to_text",
    "convert_text_to_table",
    "delete_footnote",
    "delete_table_cell",
    "delete_table_column",
    "delete_table_row",
    "delete_text",
    "edit_field_code",
    "insert_blank_page",
    "insert_content_control",
    "insert_date_time_field",
    "insert_enclosed_character",
    "insert_endnote",
    "insert_equation",
    "insert_field",
    "insert_field_code",
    "insert_footnote",
    "insert_form_field",
    "insert_hyperlink",
    "insert_page_break",
    "insert_paragraph_break",
    "insert_positional_tab",
    "insert_section_break",
    "insert_shape",
    "insert_table",
    "insert_table_cell",
    "insert_table_column",
    "insert_table_row",
    "insert_text",
    "remove_content_control",
    "remove_hyperlink",
    "replace_placeholder",
    "replace_range",
    "set_content_control_text",
    "set_font_size",
    "set_paragraph_alignment",
    "set_paragraph_indent",
    "set_paragraph_style",
    "set_ruby",
    "show_content_control_placeholder",
    "sort_paragraphs",
    "sort_table",
    "unlink_fields",
    "update_fields",
    "update_footnote",
];

/// The tools of the references tab, with the edits that each needs to have
/// been made before it.
const REFERENCES: &[(&str, &[&str])] = &[
    ("insert_toc", &[]),
    ("insert_built_in_toc", &[]),
    ("insert_manual_toc", &[]),
    ("replace_toc", &["insert_toc"]),
    ("update_toc", &["insert_toc", "insert_text"]),
    ("update_toc_pages", &["insert_toc"]),
    ("remove_toc", &["insert_built_in_toc"]),
    ("insert_figure_caption", &[]),
    ("refer_to_heading", &[]),
    ("refer_to_heading_page", &[]),
    ("refer_to_footnote", &["insert_footnote"]),
    ("refer_to_caption", &["insert_figure_caption"]),
    ("mark_entry", &[]),
    ("mark_all_entries", &[]),
    ("make_index", &["mark_entry"]),
    ("make_plain_index", &["mark_entry"]),
    (
        "update_indexes",
        &["mark_entry", "make_plain_index", "mark_all_entries"],
    ),
    ("mark_authority", &[]),
    ("make_authorities", &["mark_authority"]),
    (
        "update_authorities",
        &["mark_authority", "make_authorities", "insert_text"],
    ),
    ("cite_source", &["add_source"]),
    ("make_bibliography", &["add_source"]),
    ("restyle_bibliography", &["add_source", "cite_source"]),
];

/// The document `bytes` after `edits` with nothing recorded, its first
/// paragraph a heading.
fn after_edits(bytes: &[u8], edits: &[&str], random: &mut Random) -> Vec<u8> {
    let mut document = open(bytes, false);
    let heading = json!({
        "type": "set_paragraph_style", "style_id": "Heading1",
        "start_paragraph": 0, "end_paragraph": 0,
    });
    apply(&mut document, &heading).unwrap();
    let level = json!({
        "type": "set_paragraph_outline_level", "level": 0,
        "start_paragraph": 0, "end_paragraph": 0,
    });
    apply(&mut document, &level).unwrap();
    for kind in edits {
        let mut edit = command(kind, &document, random);
        if *kind == "insert_text" {
            // In the heading.
            edit["paragraph"] = json!(heading_place(&document));
            edit["offset"] = json!(0);
        }
        let _ = apply(&mut document, &edit);
    }
    document.export_docx().unwrap()
}

/// The first paragraph that is a heading.
fn heading_place(document: &WordDocument) -> usize {
    let is_heading = |index: &usize| {
        let properties = document
            .paragraph(*index)
            .and_then(|paragraph| paragraph.properties.as_ref());
        properties.is_some_and(|properties| properties.style.as_deref() == Some("Heading1"))
    };
    (0..document.paragraph_count()).find(is_heading).unwrap()
}

/// A document of random contents.
fn contract(random: &mut Random) -> Vec<u8> {
    contract_of(random, false)
}

fn contract_of(random: &mut Random, mixed: bool) -> Vec<u8> {
    random.below(1);
    let contract = Contract {
        random,
        next_id: 100,
        notes: 0,
        comments: 0,
        sections: 0,
        pictures: 0,
        links: 0,
        mixed,
    };
    contract.bytes()
}

/// Runs of edits that once broke: they are made every time.
const RUNS: &[u64] = &[
    211, 332, 507, 538, 845, 988, 1170, 1173, 1319, 1360, 1724, 1982, 2069, 2169, 2301, 2443, 5365,
    5967, 1118, 380,
];

/// `RECORDING_RUNS` makes more runs of edits, `RECORDING_FROM` other ones.
#[test]
fn a_run_of_recorded_edits_can_be_taken_back() {
    let number = |name: &str, usual: u64| {
        std::env::var(name).map_or(usual, |value| value.parse().expect("a number"))
    };
    let (runs, from) = (number("RECORDING_RUNS", 60), number("RECORDING_FROM", 1));
    let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
    let has_fields = crate::field_command("insert_field_code", nowhere).is_some();
    let kinds: Vec<&str> = KINDS
        .iter()
        .copied()
        .filter(|kind| {
            has_fields
                || !matches!(
                    *kind,
                    "edit_field_code" | "insert_field_code" | "unlink_fields" | "update_fields"
                )
        })
        .collect();
    let seeds: Vec<u64> = (from..from + runs).chain(RUNS.iter().copied()).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failures = std::sync::Mutex::new(Vec::new());
    let work = || {
        while let Some(&seed) = seeds.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let run = std::panic::catch_unwind(|| {
                let mut random = Random(seed.wrapping_mul(0xD6E8_FEB8_6659_FD93) | 1);
                let bytes = contract(&mut random);
                let kinds: Vec<&str> = (0..3).map(|_| *random.pick(&kinds)).collect();
                let mut commands = Vec::new();
                let broken = broken_after(&bytes, &kinds, &mut random, &mut commands);
                (commands, broken)
            });
            let (commands, broken) =
                run.unwrap_or_else(|_| (Vec::new(), vec!["an edit panics".into()]));
            if !broken.is_empty() {
                let commands: Vec<String> = commands.iter().map(Value::to_string).collect();
                failures.lock().unwrap().push(format!(
                    "run {seed}: {}\n  {}",
                    commands.join(" "),
                    broken.join("\n  ")
                ));
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(work);
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// `RECORDING_SEEDS` runs more documents for each edit, `RECORDING_KIND` one
/// kind of edit, `RECORDING_FROM` other documents.
#[test]
fn a_recorded_edit_can_be_taken_back_and_taken_over() {
    let setting = |name: &str| std::env::var(name).ok();
    let number = |name: &str, usual: u64| {
        setting(name).map_or(usual, |value| value.parse().expect("a number"))
    };
    let (seeds, from) = (number("RECORDING_SEEDS", 12), number("RECORDING_FROM", 1));
    let only = setting("RECORDING_KIND");
    let kinds: Vec<&str> = KINDS
        .iter()
        .copied()
        .filter(|kind| {
            only.as_ref()
                .is_none_or(|only| only.split(',').any(|k| k == *kind))
        })
        // The document core works no field out.
        .filter(|kind| {
            let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
            !matches!(
                *kind,
                "edit_field_code" | "insert_field_code" | "unlink_fields" | "update_fields"
            ) || crate::field_command(kind, nowhere).is_some()
        })
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failures = std::sync::Mutex::new(Vec::new());
    let applied = std::sync::Mutex::new(HashSet::new());
    let work = || loop {
        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(kind) = kinds.get(at) else {
            break;
        };
        for seed in from..from + seeds {
            let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let bytes = contract(&mut random);
            let command = command(kind, &open(&bytes, false), &mut random);
            let broken = std::panic::catch_unwind(|| broken(&bytes, &command))
                .unwrap_or_else(|_| Some(vec!["the edit panics".into()]));
            if broken.is_some() {
                applied.lock().unwrap().insert(kind);
            }
            if let Some(broken) = broken.filter(|broken| !broken.is_empty()) {
                failures.lock().unwrap().push(format!(
                    "{kind} seed {seed}: {command}\n  {}",
                    broken.join("\n  ")
                ));
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(work);
        }
    });
    let applied = applied.into_inner().unwrap();
    let mut failures = failures.into_inner().unwrap();
    failures.extend(
        kinds
            .iter()
            .filter(|kind| !applied.contains(*kind))
            .map(|kind| format!("{kind} seed none: it changed no document")),
    );
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// The same of the tools of the references tab. `RECORDING_SEEDS`,
/// `RECORDING_FROM` and `RECORDING_KIND` are those of the test above.
#[test]
fn a_recorded_reference_can_be_taken_back_and_taken_over() {
    if !makes_references() {
        return;
    }
    let setting = |name: &str| std::env::var(name).ok();
    let number = |name: &str, usual: u64| {
        setting(name).map_or(usual, |value| value.parse().expect("a number"))
    };
    let (seeds, from) = (number("RECORDING_SEEDS", 8), number("RECORDING_FROM", 1));
    let only = setting("RECORDING_KIND");
    let tools: Vec<_> = (REFERENCES.iter())
        .filter(|(tool, _)| {
            only.as_deref()
                .is_none_or(|only| only.split(',').any(|k| k == *tool))
        })
        .collect();
    let failures = std::sync::Mutex::new(Vec::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        while let Some((tool, before)) =
            tools.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
        {
            let mut applied = false;
            for seed in from..from + seeds {
                let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
                let bytes = after_edits(&contract(&mut random), before, &mut random);
                let command = command(tool, &open(&bytes, false), &mut random);
                let broken = std::panic::catch_unwind(|| broken(&bytes, &command))
                    .unwrap_or_else(|_| Some(vec!["the edit panics".into()]));
                applied |= broken.is_some();
                if let Some(broken) = broken.filter(|broken| !broken.is_empty()) {
                    failures.lock().unwrap().push(format!(
                        "{tool} seed {seed}: {command}\n  {}",
                        broken.join("\n  ")
                    ));
                }
            }
            if !applied {
                (failures.lock().unwrap()).push(format!("{tool} changed no document"));
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(work);
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// Every part of the saved package, an element a line. How a part says that it
/// is XML and that it keeps its spaces, which every reader does, is left out.
fn saved(document: &WordDocument) -> BTreeMap<String, String> {
    use std::io::Read;
    let bytes = document.export_docx().unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..archive.len())
        .map(|index| {
            let mut file = archive.by_index(index).unwrap();
            let name = file.name().unwrap().to_string();
            let mut content = Vec::new();
            file.read_to_end(&mut content).unwrap();
            let content = String::from_utf8_lossy(&content);
            let content = (content.strip_prefix("<?xml"))
                .and_then(|content| content.split_once("?>"))
                .map_or(&*content, |(_, content)| content.trim_start())
                .replace(r#" xml:space="preserve""#, "")
                .replace("><", ">\n<");
            (name, renumbered(&content))
        })
        .collect()
}

/// `xml` with the changes in it numbered in their order: which number a change
/// that is split and put together again has does not matter.
fn renumbered(xml: &str) -> String {
    let mut numbers = BTreeMap::new();
    xml.lines()
        .map(|line| {
            let is_change = ["<w:ins ", "<w:del ", "<w:cellIns ", "<w:cellDel "]
                .iter()
                .any(|tag| line.starts_with(tag))
                || line.contains("PrChange ");
            let id = is_change
                .then(|| line.split_once(" w:id=\""))
                .flatten()
                .and_then(|(_, rest)| rest.split_once('"'))
                .map(|(id, _)| id);
            match id {
                Some(id) => {
                    let next = numbers.len();
                    let number = *numbers.entry(id.to_string()).or_insert(next);
                    line.replacen(
                        &format!(" w:id=\"{id}\""),
                        &format!(" w:id=\"#{number}\""),
                        1,
                    ) + "\n"
                }
                None => format!("{line}\n"),
            }
        })
        .collect()
}

/// Where two saved packages are not the same.
fn unlike(expected: &BTreeMap<String, String>, found: &BTreeMap<String, String>) -> Vec<String> {
    let paths: BTreeSet<_> = expected.keys().chain(found.keys()).collect();
    paths
        .into_iter()
        .filter(|path| expected.get(*path) != found.get(*path))
        .map(|path| {
            let text = |part: Option<&String>| part.cloned().unwrap_or_else(|| "(no part)".into());
            diff(path, &text(expected.get(path)), &text(found.get(path))).unwrap()
        })
        .collect()
}

/// What does not hold after recorded edits of `kinds` in the document
/// `bytes`, each undone and done again. The edits go to `commands`.
fn broken_history(
    bytes: &[u8],
    kinds: &[&str],
    random: &mut Random,
    commands: &mut Vec<Value>,
) -> Vec<String> {
    let mut document = open(bytes, true);
    let mut executor = CommandExecutor::new();
    let mut states = vec![saved(&document)];
    let mut broken = Vec::new();
    for kind in kinds {
        let command = command(kind, &document, random);
        commands.push(command.clone());
        if let Ok(folder) = std::env::var("RECORDING_SHOW") {
            let parts = states.last().unwrap();
            for name in ["document", "footnotes"] {
                if let Some(xml) = parts.get(&format!("word/{name}.xml")) {
                    let xml = xml.replace("\n", "").replace("<w:p>", "\n<w:p>");
                    std::fs::write(format!("{folder}/state{}-{name}.xml", commands.len()), xml)
                        .unwrap();
                }
            }
        }
        let depth = executor.undo_depth();
        executor.begin_group();
        let result = apply_with(&mut executor, &mut document, &command);
        executor.end_group();
        match result {
            Ok(()) if executor.undo_depth() > depth => {
                states.push(saved(&document));
            }
            // Nothing to do there, or not possible: nothing is changed.
            result => {
                let left = unlike(states.last().unwrap(), &saved(&document));
                broken.extend(
                    left.iter()
                        .map(|left| format!("{command} gives {result:?} and changes {left}")),
                );
            }
        }
    }
    let mut go = |undo: bool, expected: &BTreeMap<String, String>| {
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let done = if undo {
            executor.undo(&mut ctx)
        } else {
            executor.redo(&mut ctx)
        };
        let what = if undo { "undone" } else { "done again" };
        match done {
            Ok(true) => unlike(expected, &saved(&document)),
            other => vec![format!("{other:?}")],
        }
        .into_iter()
        .map(|fault| format!("{what}: {fault}"))
        .collect::<Vec<_>>()
    };
    for _ in 0..2 {
        for state in states.iter().rev().skip(1) {
            broken.extend(go(true, state));
        }
        for state in states.iter().skip(1) {
            broken.extend(go(false, state));
        }
    }
    broken
}

/// The document `bytes` with a bookmark over some of its paragraphs, cells
/// among them, and its first comment over others.
fn with_wide_ranges(bytes: &[u8], random: &mut Random) -> Vec<u8> {
    fn paragraphs(element: &XmlElement, found: &mut Vec<XmlNodeId>) {
        for child in elements(&element.children) {
            if child.name == "w:p" {
                found.push(child.id);
            } else {
                paragraphs(child, found);
            }
        }
    }
    fn take_comment(element: &mut XmlElement) {
        element.children.retain_mut(|node| {
            let XmlNode::Element(child) = node else {
                return true;
            };
            let is_marker = |it: &XmlElement| {
                it.name.starts_with("w:comment") && attribute(it, "w:id") == Some("0")
            };
            let is_run = child.name == "w:r";
            let goes = is_marker(child) || is_run && elements(&child.children).any(is_marker);
            if !goes {
                take_comment(child);
            }
            !goes
        });
    }
    let mut document = open(bytes, false);
    let has_comment = document.comments.contains_key("0");
    let mark = r#"<w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>"#;
    let mut wide = vec![(
        r#"<w:bookmarkStart w:id="900" w:name="wide"/>"#,
        r#"<w:bookmarkEnd w:id="900"/>"#,
    )];
    if has_comment {
        wide.push((r#"<w:commentRangeStart w:id="0"/>"#, mark));
    }
    let mut picks: Vec<(usize, usize)> = wide.iter().map(|_| (0, 0)).collect();
    let mut found = Vec::new();
    paragraphs(document.raw_document.as_ref().unwrap().root(), &mut found);
    for pick in &mut picks {
        let (one, other) = (random.below(found.len()), random.below(found.len()));
        *pick = (one.min(other), one.max(other));
    }
    let mut rewrite: rewrite::XmlRewrite = Box::new(move |xml, _| {
        let root = xml.root().id;
        if has_comment {
            take_comment(xml.element_mut(root).unwrap());
        }
        for ((start, end), (first, last)) in wide.iter().zip(&picks) {
            let nodes = |markers: &str| {
                let content = format!("<w:p>{markers}</w:p>");
                let content = DocxXmlDocument::parse(&content).unwrap();
                content.root().children.clone()
            };
            let paragraph = xml.element_mut(found[*first]).unwrap();
            let behind = usize::from(child(paragraph, "w:pPr").is_some());
            paragraph.children.splice(behind..behind, nodes(start));
            let paragraph = xml.element_mut(found[*last]).unwrap();
            paragraph.children.extend(nodes(end));
        }
        Ok(rewrite::CaretAfter::Keep)
    });
    document.rewrite_document_xml(&mut rewrite).unwrap();
    document.export_docx().unwrap()
}

/// A range over paragraphs and cells has only an end in what an edit moves or
/// takes out: whichever way it is decided, it is where it is without a record.
/// `RECORDING_SEEDS`, `RECORDING_FROM` and `RECORDING_KIND` as above.
#[test]
fn a_wide_range_outlives_every_decision() {
    let setting = |name: &str| std::env::var(name).ok();
    let number = |name: &str, usual: u64| {
        setting(name).map_or(usual, |value| value.parse().expect("a number"))
    };
    let (seeds, from) = (number("RECORDING_SEEDS", 6), number("RECORDING_FROM", 1));
    let only = setting("RECORDING_KIND");
    let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
    let kinds: Vec<&str> = (KINDS.iter().copied())
        .filter(|kind| {
            only.as_ref()
                .is_none_or(|only| only.split(',').any(|k| k == *kind))
        })
        .filter(|kind| {
            !matches!(
                *kind,
                "edit_field_code" | "insert_field_code" | "unlink_fields" | "update_fields"
            ) || crate::field_command(kind, nowhere).is_some()
        })
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failures = std::sync::Mutex::new(Vec::new());
    let work = || {
        while let Some(kind) = kinds.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            for seed in from..from + seeds {
                let mut random = Random(seed.wrapping_mul(0xE703_7ED1_A0B4_28DB) | 1);
                let bytes = contract_of(&mut random, seed % 2 == 0);
                let bytes = with_wide_ranges(&bytes, &mut random);
                let edit = command(kind, &open(&bytes, false), &mut random);
                let mut commands = Vec::new();
                let run = [*kind, *random.pick(&kinds)];
                let broken = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut broken = broken(&bytes, &edit).unwrap_or_default();
                    if broken.is_empty() {
                        broken = broken_after(&bytes, &run, &mut random, &mut commands);
                    } else {
                        commands.push(edit.clone());
                    }
                    broken
                }))
                .unwrap_or_else(|_| vec!["an edit panics".into()]);
                if !broken.is_empty() {
                    let commands: Vec<String> = commands.iter().map(Value::to_string).collect();
                    failures.lock().unwrap().push(format!(
                        "{kind} seed {seed}: {}\n  {}",
                        commands.join(" "),
                        broken.join("\n  ")
                    ));
                }
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(work);
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// Fields, notes, pictures, hidden text and lists side by side: a recorded
/// edit can be taken back and taken over, a run of them can be taken back, and
/// undo and redo give every part of the file as it was. `RECORDING_RUNS`,
/// `RECORDING_FROM` and `RECORDING_KIND` as above.
#[test]
fn recorded_edits_over_everything_hold_together() {
    let setting = |name: &str| std::env::var(name).ok();
    let number = |name: &str, usual: u64| {
        setting(name).map_or(usual, |value| value.parse().expect("a number"))
    };
    let (runs, from) = (number("RECORDING_RUNS", 150), number("RECORDING_FROM", 1));
    let only = setting("RECORDING_KIND");
    let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
    let mut kinds: Vec<&str> = KINDS
        .iter()
        .copied()
        .filter(|kind| {
            !matches!(
                *kind,
                "edit_field_code" | "insert_field_code" | "unlink_fields" | "update_fields"
            ) || crate::field_command(kind, nowhere).is_some()
        })
        .collect();
    if makes_references() {
        kinds.extend(REFERENCES.iter().map(|(tool, _)| *tool));
    }
    if let Some(only) = &only {
        kinds.retain(|kind| only.split(',').any(|k| k == *kind));
    }
    let next = std::sync::atomic::AtomicU64::new(from);
    let failures = std::sync::Mutex::new(Vec::new());
    let work = || loop {
        let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if seed >= from + runs {
            break;
        }
        let mut random = Random(seed.wrapping_mul(0xA24B_AED4_963E_E407) | 1);
        let bytes = contract_of(&mut random, true);
        let kind = *random.pick(&kinds);
        let tool = REFERENCES.iter().find(|(tool, _)| *tool == kind);
        let bytes = match tool {
            Some((_, before)) => after_edits(&bytes, before, &mut random),
            None => bytes,
        };
        let edit = command(kind, &open(&bytes, false), &mut random);
        let run: Vec<&str> = [kind]
            .into_iter()
            .chain((0..3).map(|_| *random.pick(&kinds)))
            .collect();
        let part = setting("RECORDING_CHECK");
        let check =
            |what: &str, check: &mut dyn FnMut(&mut Random, &mut Vec<Value>) -> Vec<String>| {
                if part.as_deref().is_some_and(|part| part != what) {
                    return;
                }
                let mut random = Random(random.0);
                let mut commands = Vec::new();
                let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    check(&mut random, &mut commands)
                }));
                let broken = run.unwrap_or_else(|_| vec!["an edit panics".into()]);
                if !broken.is_empty() {
                    let commands: Vec<String> = commands.iter().map(Value::to_string).collect();
                    failures.lock().unwrap().push(format!(
                        "{what} seed {seed}: {}\n  {}",
                        commands.join(" "),
                        broken.join("\n  ")
                    ));
                }
            };
        check("one", &mut |_, commands| {
            commands.push(edit.clone());
            broken(&bytes, &edit).unwrap_or_default()
        });
        check("run", &mut |random, commands| {
            broken_after(&bytes, &run, random, commands)
        });
        check("history", &mut |random, commands| {
            broken_history(&bytes, &run, random, commands)
        });
    };
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(work);
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// Whether this crate has the tools of the references tab.
fn makes_references() -> bool {
    let mut document = open(&contract(&mut Random(1)), false);
    let start = SelectionRange::collapsed(TextPosition::new(0, 0));
    crate::reference_edit("mark_entry", &mut document, start).is_some()
}

/// Enter over a selection splits the paragraph where the text is gone, with or
/// without recording. One that is refused leaves the document as it was.
#[test]
fn enter_over_a_selection_is_done_whole_or_not_at_all() {
    let xml = |document: &WordDocument| -> Vec<String> {
        stories(document)
            .iter()
            .map(|(_, story)| story.to_string().unwrap())
            .collect()
    };
    let mut broken = Vec::new();
    for seed in 1..=40u64 {
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let bytes = contract(&mut random);
        for recording in [false, true] {
            let mut document = open(&bytes, recording);
            let (a, b) = (
                position(&document, &mut random, false),
                position(&document, &mut random, false),
            );
            let at = |(paragraph, offset)| TextPosition::new(paragraph, offset);
            let range = SelectionRange::new(at(a.min(b)), at(a.max(b)));
            let mut history = crate::commands::CommandExecutor::new();
            let before = xml(&document);
            let paragraphs = document.paragraph_count();
            let result = crate::headless_api::break_paragraph_at_selection(
                &mut document,
                &mut history,
                range,
                1,
            );
            let what = format!("seed {seed}, recording {recording}, {range:?}");
            if let Err(error) = result {
                let error = format!("{error:?}");
                // A note's text beside the body's, and a control of one line.
                if !error.contains("from a note into another story")
                    && !error.contains("改行できません")
                {
                    broken.push(format!("{what}: {error}"));
                }
                if xml(&document) != before || document.paragraph_count() != paragraphs {
                    broken.push(format!("{what}: refused, but half done"));
                }
            }
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// A request that fails part of the way changes nothing, and what was undone
/// before it can still be done again.
#[test]
fn a_refused_request_leaves_the_document_and_its_history() {
    let bytes = contract(&mut Random(7));
    let mut document = open(&bytes, true);
    let mut history = crate::commands::CommandExecutor::new();
    let request = |document: &mut WordDocument, history: &mut _, commands: Value| {
        let request: HeadlessEditRequest =
            serde_json::from_value(json!({ "commands": commands })).unwrap();
        crate::headless_api::apply_headless_commands_with_executor_to_document(
            document, history, None, &request,
        )
    };
    let typed = |paragraph: usize| json!({ "type": "insert_text", "paragraph": paragraph, "offset": 0, "text": "typed" });
    request(&mut document, &mut history, json!([typed(0)])).unwrap();
    history
        .undo(&mut CommandContext::new(&mut document, &mut None))
        .unwrap();
    let before = read(&document, true);
    let refused = request(&mut document, &mut history, json!([typed(1), typed(9999)]));
    assert!(refused.is_err());
    assert_eq!(read(&document, true), before);
    assert!(!history.can_undo());
    assert!(history.can_redo());
}

/// Edits that split or join a paragraph whose mark ends a section, or whose
/// words have a comment, a picture or a link.
#[test]
fn an_edit_across_a_paragraph_end_leaves_the_mark_that_was_there() {
    let paragraph = |mark: &str, text: &str| {
        format!(r#"<w:p>{mark}<w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
    };
    let ends_section = format!("<w:pPr>{}</w:pPr>", section_with_header(1001));
    let styled = r#"<w:pPr><w:pStyle w:val="Heading1"/></w:pPr>"#;
    let comment = |id: usize, text: &str| {
        format!(
            r#"<w:commentRangeStart w:id="{id}"/><w:r><w:t>{text}</w:t></w:r><w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r>"#
        )
    };
    let body = [
        paragraph("", "before the section"),
        paragraph(&ends_section, "ends the section"),
        paragraph(styled, "begins another"),
        format!(
            r#"<w:p><w:r><w:t xml:space="preserve">the </w:t></w:r>{}<w:r><w:t xml:space="preserve"> is due</w:t></w:r></w:p>"#,
            comment(0, "agreed fee")
        ),
        paragraph("", "the end"),
    ]
    .concat();
    let comments =
        r#"<w:comment w:id="0" w:author="Alice"><w:p><w:r><w:t>why?</w:t></w:r></w:p></w:comment>"#;
    let bytes = package(
        &[
            (
                "document",
                "document",
                "document.main",
                format!("<w:body>{body}{}</w:body>", section(1440)),
            ),
            ("comments", "comments", "comments", comments.to_string()),
        ],
        0,
        0,
    );
    let over = |kind: &str, start: (usize, usize), end: (usize, usize)| {
        let mut command = json!({ "type": kind, "start_paragraph": start.0, "start_offset": start.1, "end_paragraph": end.0, "end_offset": end.1 });
        let more = match kind {
            "replace_range" => json!({ "text": "Q" }),
            "insert_date_time_field" => {
                json!({ "time": false, "format": "yyyy", "cached_text": "2026" })
            }
            _ => json!({}),
        };
        let more = more.as_object().cloned().unwrap_or_default();
        command.as_object_mut().unwrap().extend(more);
        command
    };
    let commands = [
        over("insert_field_code", (1, 5), (2, 6)),
        over("insert_field_code", (0, 3), (1, 4)),
        over("replace_range", (3, 2), (3, 18)),
        over("replace_range", (3, 0), (3, 21)),
        over("insert_field_code", (3, 2), (3, 18)),
        over("insert_date_time_field", (1, 5), (2, 6)),
        json!({ "type": "insert_table", "after_paragraph": 1, "rows": 1, "columns": 1 }),
        json!({ "type": "insert_section_break", "paragraph": 0, "offset": 0, "break_type": "next_page" }),
        json!({ "type": "insert_section_break", "paragraph": 1, "offset": 0, "break_type": "next_page" }),
        json!({ "type": "insert_section_break", "paragraph": 2, "offset": 0, "break_type": "next_page" }),
    ];
    let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
    let has_fields = crate::field_command("insert_field_code", nowhere).is_some();
    let broken: Vec<String> = commands
        .iter()
        .filter(|command| has_fields || command["type"] != "insert_field_code")
        .filter_map(|command| {
            let broken = broken(&bytes, command).unwrap_or_else(|| panic!("{command}"));
            (!broken.is_empty()).then(|| format!("{command}\n  {}", broken.join("\n  ")))
        })
        .collect();
    assert!(broken.is_empty(), "{}", broken.join("\n\n"));
}

/// A date field has no text of its own to select: it goes with the text
/// around it.
#[test]
fn a_date_field_at_a_paragraph_edge_goes_with_a_recorded_selection() {
    let run = |content: &str| format!("<w:r>{content}</w:r>");
    let date = [
        r#"<w:fldChar w:fldCharType="begin"/>"#,
        "<w:instrText> DATE </w:instrText>",
        r#"<w:fldChar w:fldCharType="separate"/>"#,
        "<w:t>12</w:t>",
        r#"<w:fldChar w:fldCharType="end"/>"#,
    ]
    .map(run)
    .concat();
    let body = [
        "<w:t>first</w:t>",
        "<w:t>second</w:t>",
        "<w:t>the end</w:t>",
    ]
    .map(run);
    let body = format!(
        "<w:body><w:p>{}</w:p><w:p>{date}{}</w:p><w:p>{}</w:p>{}</w:body>",
        body[0],
        body[1],
        body[2],
        section(1440)
    );
    let bytes = package(&[("document", "document", "document.main", body)], 0, 0);
    for text in ["Q", ""] {
        let command = json!({ "type": "replace_range", "start_paragraph": 0, "start_offset": 0, "end_paragraph": 2, "end_offset": 0, "text": text });
        let mut document = open(&bytes, true);
        let before = read(&document, true);
        apply(&mut document, &command).unwrap();
        let accepted = read(&decided(&document, "accept_revisions").unwrap(), true);
        assert!(!accepted.contains("DATE"), "{text}: {accepted}");
        let rejected = read(&decided(&document, "reject_revisions").unwrap(), true);
        assert_eq!(rejected, before, "{text}");
    }
}

/// A paragraph for each of `content`, runs given as they are and other text as
/// one, before the paragraph every body ends with.
fn body_of(content: &[&str]) -> String {
    let paragraphs: String = content
        .iter()
        .map(|content| {
            if content.starts_with('<') {
                return format!("<w:p>{content}</w:p>");
            }
            format!("<w:p><w:r><w:t>{content}</w:t></w:r></w:p>")
        })
        .collect();
    format!(
        "<w:body>{paragraphs}<w:p><w:r><w:t>the end</w:t></w:r></w:p>{}</w:body>",
        section(1440)
    )
}

fn text_box(id: usize, content: &str) -> String {
    let drawing = "http://schemas.openxmlformats.org/drawingml/2006";
    let word = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
    format!(
        r#"<w:r><w:drawing><wp:inline xmlns:wp="{drawing}/wordprocessingDrawing" distT="0" distB="0" distL="0" distR="0"><wp:extent cx="2857500" cy="762000"/><wp:docPr id="{id}" name="Box {id}"/><a:graphic xmlns:a="{drawing}/main"><a:graphicData uri="{word}"><wps:wsp xmlns:wps="{word}"><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="2857500" cy="762000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{content}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
    )
}

/// The paragraphs of a text box are listed after the one it is in, but are not
/// between it and the next. A box in the selection goes with the text.
#[test]
fn an_edit_over_a_text_box_leaves_what_follows_the_selection() {
    let inner = "<w:p><w:r><w:t>in one</w:t></w:r></w:p><w:p><w:r><w:t>in two</w:t></w:r></w:p>";
    let text = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let middle = [text("second"), text_box(1, inner), text("half")].concat();
    let first = [text("first"), text_box(1, inner), text_box(2, inner)].concat();
    let last = [text("th"), text_box(1, inner), text("ird")].concat();
    for (paragraphs, end) in [
        (["first", middle.as_str(), "third", "fourth"], 4),
        ([first.as_str(), "second", "third", "fourth"], 6),
        (["first", "second", last.as_str(), "fourth"], 2),
    ] {
        let body = body_of(&paragraphs);
        let bytes = package(&[("document", "document", "document.main", body)], 0, 0);
        let end_offset = if end == 2 { 5 } else { 2 };
        for (kind, text, expected) in [
            ("replace_range", "Q", "fiQ"),
            ("replace_range", "", "fi"),
            ("insert_field_code", "", "fi{ AUTHOR :}"),
        ] {
            let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
            if kind != "replace_range" && crate::field_command(kind, nowhere).is_none() {
                continue;
            }
            let command = json!({ "type": kind, "start_paragraph": 0, "start_offset": 2, "end_paragraph": end, "end_offset": end_offset, "text": text });
            let mut document = open(&bytes, false);
            apply(&mut document, &command).unwrap();
            let found = read(&document, true);
            let expected = format!("{expected}ird\nfourth\nthe end\n");
            assert!(found.starts_with(&expected), "{command}: {found}");
            assert_eq!(
                broken(&bytes, &command).unwrap(),
                Vec::<String>::new(),
                "{command}"
            );
        }
    }
}

/// A field over the end of a section joins the paragraphs around it. The
/// joined one ends the section of the last, but only once that is accepted.
#[test]
fn a_recorded_field_over_a_section_end_gives_the_sections_back() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let ending =
        |text: &str, section: &str| format!("<w:p><w:pPr>{section}</w:pPr>{}</w:p>", run(text));
    let control = |text: &str| {
        format!(
            "<w:sdt><w:sdtPr/><w:sdtContent><w:p>{}</w:p></w:sdtContent></w:sdt>",
            run(text)
        )
    };
    let story = |blocks: &[String]| {
        let body =
            body_of(&["last"]).replacen("<w:body>", &format!("<w:body>{}", blocks.concat()), 1);
        package(&[("document", "document", "document.main", body)], 0, 0)
    };
    let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
    let mut failed = Vec::new();
    for (name, blocks) in [
        (
            "into a control",
            [control("first"), ending("second", &section(900))],
        ),
        (
            "into a control, with a header",
            [
                control("first"),
                ending("second", &section_with_header(900)),
            ],
        ),
        (
            "out of a control",
            [ending("first", &section(900)), control("second")],
        ),
        (
            "over a header",
            [
                ending("first", &section_with_header(800)),
                ending("second", &section(900)),
            ],
        ),
        (
            "over one of two headers",
            [
                ending("first", &section_with_header(800)),
                ending("second", &section_with_header(900)),
            ],
        ),
    ] {
        let bytes = story(&blocks);
        for (kind, end) in [
            ("insert_field_code", 6),
            ("insert_field_code", 3),
            ("insert_date_time_field", 6),
            ("insert_date_time_field", 3),
        ] {
            if kind == "insert_field_code" && crate::field_command(kind, nowhere).is_none() {
                continue;
            }
            let command = json!({ "type": kind, "start_paragraph": 0, "start_offset": 2, "end_paragraph": 1, "end_offset": end, "time": false, "format": "yyyy", "cached_text": "2026" });
            match broken(&bytes, &command) {
                Some(broken) if broken.is_empty() => {}
                broken => failed.push(format!("{name}: {command}\n{broken:#?}")),
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

/// An edit can leave a content control without a paragraph.
#[test]
fn a_recorded_field_over_all_of_a_control_gives_its_paragraph_back() {
    let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
    if crate::field_command("insert_field_code", nowhere).is_none() {
        return;
    }
    let control = |content: &str| {
        format!("<w:sdt><w:sdtPr/><w:sdtContent><w:p>{content}</w:p></w:sdtContent></w:sdt>")
    };
    let before = [control("<w:r><w:t>first</w:t></w:r>"), control("")].concat();
    let body = body_of(&[]).replacen("<w:body>", &format!("<w:body>{before}"), 1);
    let bytes = package(&[("document", "document", "document.main", body)], 0, 0);
    let command = json!({ "type": "insert_field_code", "start_paragraph": 0, "start_offset": 2, "end_paragraph": 2, "end_offset": 7 });
    let mut document = open(&bytes, true);
    let before = read(&document, true);
    apply(&mut document, &command).unwrap();
    let rejected = decided(&document, "reject_revisions").unwrap();
    assert_eq!(read(&rejected, true), before);
}

fn body_xml(document: &WordDocument) -> String {
    stories(document)[0].1.to_string().unwrap()
}

/// The text of the body with the objects and the ends of comments in it.
fn places(document: &WordDocument) -> String {
    fn collect(element: &XmlElement, out: &mut String) {
        match element.name.as_str() {
            "w:t" => out.push_str(&block_text(element)),
            "w:commentRangeStart" | "w:commentRangeEnd" => {
                write!(out, "<{} {:?}>", element.name, attribute(element, "w:id")).unwrap();
            }
            "w:drawing" => out.push('#'),
            _ => elements(&element.children).for_each(|child| collect(child, out)),
        }
    }
    let mut out = String::new();
    collect(stories(document)[0].1.root(), &mut out);
    out
}

/// `content` with the comment `id` on it.
fn commented(id: usize, content: &str) -> String {
    format!(
        r#"<w:commentRangeStart w:id="{id}"/>{content}<w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r>"#
    )
}

/// A package of `body` with the comments 0 and 1 and the footnote 1.
fn commented_package(body: String) -> Vec<u8> {
    let comments = [0, 1].map(|id| {
        format!(r#"<w:comment w:id="{id}" w:author="Alice"><w:p><w:r><w:t>why?</w:t></w:r></w:p></w:comment>"#)
    });
    let note = r#"<w:footnote w:id="1"><w:p><w:r><w:t>a note</w:t></w:r></w:p></w:footnote>"#;
    package(
        &[
            ("document", "document", "document.main", body),
            ("footnotes", "footnotes", "footnotes", note.into()),
            ("comments", "comments", "comments", comments.concat()),
        ],
        1,
        0,
    )
}

/// An object in the selection goes with the text a field takes the place of.
/// Left where it was, it got a second copy beside its recorded deletion.
#[test]
fn a_recorded_field_over_an_object_takes_it_out_once() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let object = text_box(1, &format!("<w:p>{}</w:p>", run("in")));
    let one = [
        commented(0, &run("first")),
        object.clone(),
        commented(1, &run("second")),
    ]
    .concat();
    let held = [run("se"), object.clone(), run("cond")].concat();
    let table = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p>{}</w:p></w:tc></w:tr></w:tbl>"#,
        run("cell")
    );
    let after_table =
        body_of(&[&held, "third"]).replacen("<w:body>", &format!("<w:body>{table}"), 1);
    let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
    if crate::field_command("insert_field_code", nowhere).is_none() {
        return;
    }
    let next_comment = [commented(0, &run("first")), commented(1, &run("second"))].concat();
    let mut failed = Vec::new();
    for (name, body, start, end, objects) in [
        ("between comments", body_of(&[&one]), 0, (0, 5 + 3 + 2), 1),
        (
            "over paragraphs",
            body_of(&["first", &held, "third"]),
            2,
            (3, 2),
            1,
        ),
        ("from a cell", after_table, 2, (3, 2), 1),
        (
            "in a comment behind another",
            body_of(&[&next_comment, "third"]),
            5 + 2,
            (1, 2),
            0,
        ),
    ] {
        let command = json!({ "type": "insert_field_code", "start_paragraph": 0, "start_offset": start, "end_paragraph": end.0, "end_offset": end.1 });
        let bytes = commented_package(body);
        match broken(&bytes, &command) {
            Some(broken) if broken.is_empty() => {}
            broken => failed.push(format!("{name}: {broken:#?}")),
        }
        let mut document = open(&bytes, true);
        let before = places(&document);
        apply(&mut document, &command).unwrap();
        let rejected = places(&decided(&document, "reject_revisions").unwrap());
        failed.extend(diff(name, &before, &rejected));
        let copies = body_xml(&document).matches("<w:drawing").count();
        if copies != objects {
            failed.push(format!("{name}: {copies} objects for {objects}"));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

/// The only text beside the object is deleted already, so there is no text for
/// the object to go with.
#[test]
fn a_recorded_deletion_takes_an_object_beside_the_deletion_of_another() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let deleted =
        r#"<w:del w:id="9" w:author="Alice"><w:r><w:delText>gone</w:delText></w:r></w:del>"#;
    let object = text_box(1, &format!("<w:p>{}</w:p>", run("in")));
    for (name, held) in [
        ("before", [object.as_str(), deleted].concat()),
        ("after", [deleted, object.as_str()].concat()),
    ] {
        for (first, start) in [("first", 2), ("", 0)] {
            let (body, last) = if first.is_empty() {
                (body_of(&[&held]), 0)
            } else {
                (body_of(&[first, &held]), 1)
            };
            let bytes = commented_package(body);
            let command = json!({ "type": "delete_selection", "start_paragraph": 0, "start_offset": start, "end_paragraph": last, "end_offset": 7 });
            let mut document = open(&bytes, true);
            let before = open(&bytes, false);
            apply(&mut document, &command).unwrap();
            let accepted = decided(&document, "accept_revisions").unwrap();
            let xml = body_xml(&accepted);
            assert!(!xml.contains("<w:drawing"), "{name} {first}: {xml}");
            let [rejected, before] = [&document, &before]
                .map(|document| read(&decided(document, "reject_revisions").unwrap(), true));
            assert_eq!(rejected, before, "{name} {first}");
        }
    }
}

/// An object and a note mark are at the offset of the text before them. A
/// comment that starts or ends in front of one stays there when text is typed
/// behind it.
#[test]
fn typing_behind_an_object_leaves_the_comment_in_front_of_it() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let note = r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#.to_string();
    let object = text_box(1, &format!("<w:p>{}</w:p>", run("in")));
    let mut failed = Vec::new();
    for (name, object, length) in [("note", note, 1), ("object", object, 3)] {
        let ends = [commented(0, &run("ab")), object.clone(), run("cd")].concat();
        let starts = [run("ab"), commented(0, &[object, run("cd")].concat())].concat();
        for (place, content) in [("ends", ends), ("starts", starts)] {
            let bytes = commented_package(body_of(&[&content]));
            let at = 2 + length;
            let command = json!({ "type": "replace_range", "start_paragraph": 0, "start_offset": at, "end_paragraph": 0, "end_offset": at, "text": "X" });
            for recording in [false, true] {
                let mut document = open(&bytes, recording);
                apply(&mut document, &command).unwrap();
                let xml = body_xml(&document);
                let place_of =
                    |text: &str| xml.find(text).unwrap_or_else(|| panic!("{text}: {xml}"));
                let marker = if place == "ends" {
                    "<w:commentRangeEnd"
                } else {
                    "<w:commentRangeStart"
                };
                let held = if name == "note" {
                    "<w:footnoteReference"
                } else {
                    "<w:drawing"
                };
                if !(place_of(marker) < place_of(held) && place_of(held) < place_of(">X<")) {
                    failed.push(format!("{name} {place} recording {recording}: {xml}"));
                }
            }
            match broken(&bytes, &command) {
                Some(broken) if broken.is_empty() => {}
                broken => failed.push(format!("{name} {place}: {broken:#?}")),
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
}

/// A selection that begins behind a picture leaves it, and the comment in
/// front of it, where they are.
#[test]
fn text_over_a_selection_behind_a_picture_goes_behind_it() {
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let first = [commented(0, &run("甲乙")), picture_run(1)].concat();
    let bytes = commented_package(body_of(&[&first, "丙丁"]));
    let command = |kind: &str| json!({ "type": kind, "start_paragraph": 0, "start_offset": 9, "end_paragraph": 1, "end_offset": 3, "text": "X" });
    let mut document = open(&bytes, false);
    apply(&mut document, &command("replace_range")).unwrap();
    assert_eq!(
        places(&document),
        r#"<w:commentRangeStart Some("0")>甲乙<w:commentRangeEnd Some("0")>#X丁the end"#
    );

    let nowhere = SelectionRange::collapsed(TextPosition::new(0, 0));
    if crate::field_command("insert_field_code", nowhere).is_none() {
        return;
    }
    let command = command("insert_field_code");
    let mut document = open(&bytes, true);
    apply(&mut document, &command).unwrap();
    let xml = body_xml(&document);
    assert_eq!(xml.matches("<w:drawing").count(), 1, "{xml}");
    let broken = broken(&bytes, &command);
    assert!(broken.as_ref().is_some_and(Vec::is_empty), "{broken:#?}");
}

/// The body with the paragraphs and tables `blocks`.
fn whole_body(blocks: &[&str]) -> String {
    let end = "<w:p><w:r><w:t>the end</w:t></w:r></w:p>";
    format!("<w:body>{}{end}{}</w:body>", blocks.concat(), section(1440))
}

/// A run with ruby has the runs of its base text in the model: Enter behind
/// one that has a recorded field after it wrote the base text a second time.
#[test]
fn enter_behind_ruby_and_a_recorded_field_leaves_the_ruby_whole() {
    if !makes_references() {
        return;
    }
    let ruby = r#"<w:r><w:ruby><w:rubyPr><w:rubyAlign w:val="center"/><w:hps w:val="10"/></w:rubyPr><w:rt><w:r><w:t>こう</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>甲</w:t></w:r></w:rubyBase></w:ruby></w:r>"#;
    let body = whole_body(&[&format!(
        "<w:p><w:r><w:t>x</w:t></w:r>{ruby}<w:r><w:t>乙</w:t></w:r></w:p>"
    )]);
    let parts = [("document", "document", "document.main", body)];
    let mut document = open(&package(&parts, 0, 0), true);
    let place = "x甲".len();
    for edit in [
        json!({ "type": "mark_entry", "start_paragraph": 0, "start_offset": place, "end_paragraph": 0, "end_offset": place }),
        json!({ "type": "insert_paragraph_break", "paragraph": 0, "offset": place, "count": 1 }),
    ] {
        apply(&mut document, &edit).unwrap();
    }
    let text = read(&document, true);
    assert!(text.starts_with("x<ruby:こう甲>\n[w:ins { XE"), "{text}");
}

/// The mark of a note is a character the caret can be behind.
#[test]
fn a_section_break_behind_a_note_mark_leaves_the_note_in_its_section() {
    let body = whole_body(&[
        r#"<w:p><w:r><w:t>甲</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#,
    ]);
    let notes = "<w:footnote w:id=\"1\"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>註</w:t></w:r></w:p></w:footnote>";
    let bytes = package(
        &[
            ("document", "document", "document.main", body),
            ("footnotes", "footnotes", "footnotes", notes.into()),
        ],
        0,
        0,
    );
    for recording in [false, true] {
        let mut document = open(&bytes, recording);
        let command = json!({
            "type": "insert_section_break", "break_type": "next_page",
            "paragraph": 0, "offset": document.rendered_paragraph_len(0),
        });
        apply(&mut document, &command).unwrap();
        let text = read(&document, true);
        let (first, _) = text.split_once('\n').unwrap();
        assert!(first.contains("甲*[註]"), "recording {recording}: {text}");
    }
}

/// The characters of a field that began in a deleted paragraph are in the
/// next one, where the edit after it cut them out.
#[test]
fn a_field_that_began_in_a_deleted_paragraph_outlives_the_next_edit() {
    let start = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> INDEX </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r></w:p>"#;
    let end = r#"<w:p><w:r><w:t>甲</w:t></w:r></w:p><w:p><w:r><w:t>乙</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    let body = whole_body(&["<w:p><w:r><w:t>前</w:t></w:r></w:p>", start, end]);
    let parts = [("document", "document", "document.main", body)];
    let mut document = open(&package(&parts, 0, 0), false);
    for edit in [
        json!({ "type": "delete_text", "paragraph": 2, "offset": 0, "direction": "backward", "count": 1 }),
        json!({ "type": "insert_text", "paragraph": 1, "offset": "甲".len(), "text": "二" }),
    ] {
        apply(&mut document, &edit).unwrap();
        assert_eq!(faults(&document), [""; 0], "{}", body_xml(&document));
    }
    let text = read(&document, true);
    assert!(text.starts_with("前\n{ INDEX :甲二\n乙}\n"), "{text}");
}

/// A `w:fldSimple` is written as a complex field when it is recorded: only the
/// runs of its result were.
#[test]
fn a_recorded_deletion_keeps_all_that_a_simple_field_holds() {
    let field = r#"<w:fldSimple w:instr=" REF place "><w:r><w:t>甲</w:t></w:r><w:hyperlink w:anchor="place"><w:r><w:t>乙</w:t></w:r></w:hyperlink><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></w:fldSimple>"#;
    let body = whole_body(&[&format!(
        "<w:p>{field}</w:p><w:p><w:r><w:t>丙</w:t></w:r></w:p>"
    )]);
    let parts = [("document", "document", "document.main", body)];
    let bytes = package(&parts, 0, 0);
    let command = json!({
        "type": "replace_range", "text": "",
        "start_paragraph": 0, "start_offset": 0,
        "end_paragraph": 0, "end_offset": open(&bytes, false).rendered_paragraph_len(0),
    });
    assert_eq!(broken(&bytes, &command), Some(Vec::new()));
}

/// With nothing after them to join, new paragraphs take the end of the one
/// before them, also one that someone else put in, but not one that ends a
/// section.
#[test]
fn a_contents_table_in_front_of_a_table_goes_with_its_own_marks() {
    if !makes_references() {
        return;
    }
    let heading = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>甲</w:t></w:r></w:p>"#;
    let table = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>"#;
    let inserted =
        r#"<w:rPr><w:ins w:id="5" w:author="Alice" w:date="2026-01-02T03:04:05Z"/></w:rPr>"#;
    let ends_section = format!(r#"<w:jc w:val="right"/>{}"#, section_with_header(1001));
    for properties in ["", r#"<w:jc w:val="right"/>"#, inserted, &ends_section] {
        let before = format!("<w:p><w:pPr>{properties}</w:pPr><w:r><w:t>乙</w:t></w:r></w:p>");
        let body = whole_body(&[heading, &before, table]);
        let bytes = package(&[("document", "document", "document.main", body)], 0, 0);
        for kind in ["insert_toc", "insert_built_in_toc", "insert_manual_toc"] {
            let command = json!({
                "type": kind,
                "start_paragraph": 1, "start_offset": "乙".len(),
                "end_paragraph": 1, "end_offset": "乙".len(),
            });
            let mut faults = broken(&bytes, &command).unwrap();
            // One mark decided before the others may leave an empty paragraph
            // above the table, or the style of the contents.
            if properties == inserted || properties == ends_section {
                faults.retain(|fault| !fault.starts_with("reject_revisions, one by one"));
            }
            assert_eq!(faults, Vec::<String>::new(), "{kind} {properties}");
        }
    }
}

/// The gallery puts its table where the one there is. One that is recorded as
/// deleted is not there: the new one replaced it, and no decision gave it back.
#[test]
fn a_contents_table_put_in_for_another_leaves_the_other_to_be_restored() {
    if !makes_references() {
        return;
    }
    let heading = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>甲</w:t></w:r></w:p>"#;
    let body = whole_body(&[heading, "<w:p><w:r><w:t>乙</w:t></w:r></w:p>"]);
    let bytes = package(&[("document", "document", "document.main", body)], 0, 0);
    let place = |kind: &str| json!({ "type": kind, "start_paragraph": 0, "start_offset": 0, "end_paragraph": 0, "end_offset": 0 });
    let mut before = open(&bytes, false);
    apply(&mut before, &place("insert_built_in_toc")).unwrap();
    let bytes = before.export_docx().unwrap();
    for edits in [
        &["remove_toc", "insert_built_in_toc"][..],
        &["insert_built_in_toc"],
        &["insert_manual_toc"],
        &["insert_manual_toc", "insert_built_in_toc"],
    ] {
        let mut recorded = open(&bytes, true);
        for edit in edits {
            apply(&mut recorded, &place(edit)).unwrap();
        }
        let struck = |index: &usize| recorded.rendered_paragraph_text(*index).contains("目次");
        let within = (0..recorded.paragraph_count()).find(struck).unwrap();
        assert!(within <= 1, "{edits:?}");
        let rejected = decided(&recorded, "reject_revisions").unwrap();
        let expected = read(&open(&bytes, false), false);
        assert_eq!(
            diff("rejected", &expected, &read(&rejected, false)),
            None,
            "{edits:?}"
        );
        let accepted = read(&decided(&recorded, "accept_revisions").unwrap(), false);
        assert_eq!(accepted.matches("目次").count(), 1, "{edits:?}: {accepted}");
    }
}

/// A `w:fldSimple` can hold no field or note. The text behind one that was put
/// into its result was outside of the field, and a second field with the same
/// code got the text of the first.
#[test]
fn what_is_put_into_a_simple_field_leaves_the_field_whole() {
    let field = r#"<w:fldSimple w:instr=" AUTHOR "><w:r><w:t>山田</w:t></w:r></w:fldSimple>"#;
    let text = "<w:r><w:t>後</w:t></w:r>";
    let mut commands = vec![
        json!({ "type": "insert_footnote", "text": "n" }),
        json!({ "type": "insert_endnote", "text": "n" }),
    ];
    if makes_references() {
        commands.push(json!({ "type": "mark_entry" }));
        commands.push(json!({ "type": "insert_field", "kind": "page", "cached_text": "7" }));
    }
    for (body, offset) in [
        (format!("{field}{text}"), 3),
        (format!("{field}{field}"), 9),
    ] {
        let body = whole_body(&[&format!("<w:p>{body}</w:p>")]);
        let bytes = package(&[("document", "document", "document.main", body)], 0, 0);
        for command in &commands {
            let mut command = command.clone();
            let places: &[&str] = if command["type"].as_str().unwrap().ends_with("note") {
                &["paragraph", "offset"]
            } else {
                &[
                    "start_paragraph",
                    "start_offset",
                    "end_paragraph",
                    "end_offset",
                ]
            };
            for place in places {
                command[*place] = json!(if place.ends_with("offset") { offset } else { 0 });
            }
            assert_eq!(broken(&bytes, &command), Some(Vec::new()), "{command}");
            let mut plain = open(&bytes, false);
            apply(&mut plain, &command).unwrap();
            let shown = read(&plain, false);
            assert!(shown.contains("田}"), "{command}: {shown}");
        }
    }
}

/// The code of a reference put between two pieces of a deletion was named
/// after the piece behind it, and went with the next edit.
#[test]
fn a_reference_in_deleted_text_keeps_its_code() {
    if !makes_references() {
        return;
    }
    let note = r#"<w:p><w:r><w:t>前</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>"#;
    let deleted = r#"<w:p><w:del w:id="9" w:author="Bob" w:date="2026-01-02T03:04:05Z"><w:r><w:delText>甲は乙</w:delText></w:r></w:del></w:p>"#;
    let notes = r#"<w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>note</w:t></w:r></w:p></w:footnote>"#;
    let bytes = package(
        &[
            (
                "document",
                "document",
                "document.main",
                whole_body(&[note, deleted]),
            ),
            ("footnotes", "footnotes", "footnotes", notes.to_string()),
        ],
        0,
        0,
    );
    let mut recorded = open(&bytes, true);
    let at = (0..recorded.paragraph_count())
        .find(|&index| recorded.rendered_paragraph_text(index).contains("乙"))
        .unwrap();
    for command in [
        json!({
            "type": "refer_to_footnote",
            "start_paragraph": at, "start_offset": 3, "end_paragraph": at, "end_offset": 3,
        }),
        json!({ "type": "convert_footnote_to_endnote", "footnote_id": "1" }),
    ] {
        apply(&mut recorded, &command).unwrap();
        assert_eq!(faults(&recorded), Vec::<String>::new(), "{command}");
        assert!(read(&recorded, false).contains("{ NOTEREF"), "{command}");
        let rejected = decided(&recorded, "reject_revisions").unwrap();
        let expected = decided(&open(&bytes, false), "reject_revisions").unwrap();
        assert_eq!(
            diff("rejected", &read(&expected, false), &read(&rejected, false)),
            None
        );
    }
}

/// The first field behind a table that was deleted with it stayed: the model
/// has no text for a page number, and the deletion began behind it.
#[test]
fn a_page_number_behind_a_deleted_table_goes_with_it() {
    let table = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>"#;
    let field = concat!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>3</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
    );
    let text = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let body = whole_body(&[
        &format!("<w:p>{}</w:p>", text("ab")),
        table,
        &format!("<w:p>{field}{}</w:p>", text("x")),
        &format!("<w:p>{}</w:p>", text("cd")),
    ]);
    let bytes = package(&[("document", "document", "document.main", body)], 0, 0);
    let command = json!({
        "type": "replace_range", "text": "",
        "start_paragraph": 0, "start_offset": 1, "end_paragraph": 3, "end_offset": 1,
    });
    assert_eq!(broken(&bytes, &command), Some(Vec::new()));
}

/// An entry of the index in the result of a field was taken for a deleted one
/// when the text before it was cut.
#[test]
fn text_put_before_an_index_entry_in_a_field_leaves_the_entry() {
    let part = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    let entry = r#"<w:fldSimple w:instr=" XE &quot;fee&quot; "><w:r><w:rPr><w:vanish/></w:rPr></w:r></w:fldSimple>"#;
    let body = whole_body(&[&format!(
        "<w:p>{}<w:r><w:instrText> REF place \\h </w:instrText></w:r>{}<w:r><w:t>abcd</w:t></w:r>{entry}<w:r><w:t>efg</w:t></w:r>{}</w:p>",
        part("begin"),
        part("separate"),
        part("end"),
    )]);
    let bytes = package(&[("document", "document", "document.main", body)], 0, 0);
    let command = json!({ "type": "insert_text", "paragraph": 0, "offset": 2, "text": "Z" });
    assert_eq!(broken(&bytes, &command), Some(Vec::new()));
}

/// The section behind a selection that holds the end of the one before it does
/// not take over the header of that, as in Word. Undone, it shows it again.
#[test]
fn a_section_end_deleted_in_a_selection_takes_its_header_along() {
    let end = section_with_header(1001);
    let body = whole_body(&[
        "<w:p><w:r><w:t>甲</w:t></w:r></w:p>",
        &format!("<w:p><w:pPr>{end}</w:pPr><w:r><w:t>乙</w:t></w:r></w:p>"),
        "<w:p><w:r><w:t>丙丁</w:t></w:r></w:p>",
    ]);
    let bytes = package(&[("document", "document", "document.main", body)], 0, 0);
    for text in ["", "二"] {
        let command = json!({
            "type": "replace_range", "text": text,
            "start_paragraph": 0, "start_offset": 0,
            "end_paragraph": 2, "end_offset": "丙".len(),
        });
        assert_eq!(broken(&bytes, &command), Some(Vec::new()));
        for recording in [false, true] {
            let mut document = open(&bytes, recording);
            let before = saved(&document);
            let mut executor = CommandExecutor::new();
            apply_with(&mut executor, &mut document, &command).unwrap();
            if !recording {
                assert!(
                    read(&document, true).contains("§1440:"),
                    "{}",
                    body_xml(&document)
                );
            }
            let mut selection = None;
            executor
                .undo(&mut CommandContext::new(&mut document, &mut selection))
                .unwrap();
            assert_eq!(unlike(&before, &saved(&document)), [""; 0]);
        }
    }
}
#[path = "kept_marks_tests.rs"]
mod kept_marks_tests;
#[path = "recorded_order_tests.rs"]
mod recorded_order_tests;
