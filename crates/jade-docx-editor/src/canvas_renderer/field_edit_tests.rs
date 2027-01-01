//! Edits beside and inside fields of every shape, in every story: only what
//! the user sees and selects changes in the file. The expected file is worked
//! out from the pieces the document was built of, not from the document's own
//! offsets.

use super::recording_host::recording_renderer;
use super::*;
use crate::commands::{Command, CommandContext, CommandExecutor};
use crate::fields::{FieldCommand, FieldEnvironment, FieldScope};
use crate::word::search::{Scope, SearchOptions, WordSearch};
use crate::word::{CellLayout, WordSession};
use crate::word_document::{HeaderFooterRole, HeaderFooterVariant, RevisionSession};
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
use jade_painter::recording::RecordingPainter;
use proptest::prelude::*;
use serde_json::json;
use std::io::{Read, Write};
use std::time::Duration;

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;
const PICTURE: &str = r#"<w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="190500" cy="190500"/><wp:docPr id="9" name="Picture"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:nvPicPr><pic:cNvPr id="9" name="Picture"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId9"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="190500" cy="190500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing>"#;
/// A text box in the line, one character of it.
const BOX: &str = r#"<w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="190500" cy="190500"/><wp:docPr id="11" name="Small"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="190500" cy="190500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>箱</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing>"#;
const EQUATION: &str = "<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>";
/// The result saved in the reference to the bookmark on 甲.
const REFERENCE: &str = "参";
const STORY_PARTS: [&str; 3] = [
    "word/document.xml",
    "word/footnotes.xml",
    "word/endnotes.xml",
];

/// How long one case may take. An edit that never returns fails here.
const LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Story {
    Body,
    Cell,
    TextBox,
    Footnote,
    Endnote,
}

const STORIES: [Story; 5] = [
    Story::Body,
    Story::Cell,
    Story::TextBox,
    Story::Footnote,
    Story::Endnote,
];

/// A field: its code, whether it is saved as `w:fldSimple`, its saved result
/// (`*` before a bold character, `α` for a `w:sym`, `▣` for a picture; plain
/// text can have `▢` for a text box, `∑` for an equation and `†` for a
/// footnote's mark too), what
/// the page shows for it when that is not the saved result, and whether it was
/// ever updated: without, it has no `separate` and no result.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Field {
    code: &'static str,
    simple: bool,
    result: &'static str,
    worked_out: Option<&'static str>,
    updated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Piece {
    Text(&'static str),
    Field(Field),
}

const fn field(code: &'static str, result: &'static str) -> Field {
    Field {
        code,
        simple: false,
        result,
        worked_out: None,
        updated: true,
    }
}

/// The bookmark `Q` is on 対象, the pages start at 100, and the only heading
/// is 総則: a result that says anything else is stale. The document is one page
/// long, which Word for Windows counts again when it opens the file.
const FIELDS: [Field; 35] = [
    field(r"REF Q \h", "対象"),
    field(r"REF Q \h", "象"),
    field(r"REF Q \h", "古い*対*象の名前"),
    field(r"REF Q \h", "a\tb\nα"),
    field("REF Q", "𠮷野"),
    field(r"REF Q \h", "xx"),
    field(r"REF Q \h", "図▣名"),
    field("STYLEREF 1", "図▣"),
    field(r"REF Q \r \h", "第*9条"),
    field("REF Gone", "消えた"),
    field(r"PAGEREF Q \h", "7"),
    field(r"PAGEREF Q \h", "7*89"),
    field("SEQ 図", "*1\t2"),
    field("STYLEREF 1", "旧*則"),
    field("SEQ 図", "12"),
    field("SEQ 図", "3"),
    field(r#"QUOTE "正""#, "誤り"),
    field("DOCPROPERTY Title", "題名"),
    field(r#"IF 1 = 1 "はい" "いいえ""#, "い*や"),
    field("CITATION S", "(Smith, x)"),
    field("ADDIN X.Y", "[1]"),
    field("AUTHOR", "山田"),
    atom("PAGE", "1", "100"),
    atom("PAGE", "", "100"),
    atom("PAGE", "2345", "100"),
    atom("NUMPAGES", "88", "1"),
    atom("SECTIONPAGES", "88", "1"),
    atom(r"REF Q \h", "", "対象"),
    atom(r"REF Q \h", "▣", "▣"),
    atom(r#"DATE \@ "yyyy""#, "9", "2026"),
    atom(r"NOTEREF N \h", "", "1"),
    atom(r"EQ \f(1,2)", "", "\u{fffc}"),
    atom(r"EQ \f(1,2)", "9", "\u{fffc}"),
    never_updated("PAGE", "100"),
    never_updated(r"REF Q \h", "対象"),
];

const fn atom(code: &'static str, result: &'static str, shown: &'static str) -> Field {
    Field {
        code,
        simple: false,
        result,
        worked_out: Some(shown),
        updated: true,
    }
}

const fn never_updated(code: &'static str, shown: &'static str) -> Field {
    Field {
        updated: false,
        ..atom(code, "", shown)
    }
}

/// One thing the caret steps over: a character, or a whole field whose value
/// the file does not hold.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Unit {
    /// The piece it is in.
    piece: usize,
    /// Which character of the piece's text, or `None` for the whole field.
    at: Option<usize>,
    /// How many bytes the page shows for it.
    len: usize,
}

/// The characters of `text`, each with whether it is bold.
fn characters(text: &str) -> Vec<(char, bool)> {
    let mut bold = false;
    let mut out = Vec::new();
    for ch in text.chars() {
        if ch == '*' {
            bold = true;
        } else {
            out.push((ch, bold));
            bold = false;
        }
    }
    out
}

/// What has no weight of its own: a picture, a text box, an equation, a mark.
fn is_object(ch: char) -> bool {
    matches!(ch, '▣' | '▢' | '∑' | '†')
}

impl Piece {
    fn text(&self) -> &'static str {
        match self {
            Piece::Text(text) => text,
            Piece::Field(field) => field.result,
        }
    }

    fn xml(&self) -> String {
        let plain = |ch: char| !matches!(ch, '\t' | '\n' | 'α') && !is_object(ch);
        let runs: String = characters(self.text())
            .chunk_by(|left, right| left.1 == right.1 && plain(left.0) && plain(right.0))
            .map(|run| {
                let content = match run[0].0 {
                    '\t' => "<w:tab/>".to_string(),
                    '\n' => "<w:br/>".to_string(),
                    'α' => r#"<w:sym w:font="Symbol" w:char="F061"/>"#.to_string(),
                    '▣' => PICTURE.to_string(),
                    '▢' => BOX.to_string(),
                    '∑' => return EQUATION.to_string(),
                    // [`package`] gives it the number of its note.
                    '†' => r#"<w:footnoteReference w:id="†"/>"#.to_string(),
                    _ => {
                        let text: String = run.iter().map(|(ch, _)| ch).collect();
                        format!(r#"<w:t xml:space="preserve">{text}</w:t>"#)
                    }
                };
                let properties = if run[0].1 {
                    "<w:rPr><w:b/></w:rPr>"
                } else {
                    ""
                };
                format!("<w:r>{properties}{content}</w:r>")
            })
            .collect();
        let Piece::Field(field) = self else {
            return runs;
        };
        let code = field.code.replace('"', "&quot;");
        if field.simple {
            return format!(r#"<w:fldSimple w:instr=" {code} ">{runs}</w:fldSimple>"#);
        }
        let separate = if field.updated {
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#
        } else {
            ""
        };
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r>{separate}{runs}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    }
}

/// The text of the note whose mark is the `mark`th of the pieces.
fn note_text(mark: usize) -> String {
    format!("註{mark}")
}

/// The document with `pieces` as a paragraph of `story`.
fn package(story: Story, pieces: &[Piece]) -> Vec<u8> {
    let content: String = (pieces.iter())
        .map(|piece| match piece.text() {
            "甲" => format!(
                r#"<w:bookmarkStart w:id="6" w:name="_Ref6"/>{}<w:bookmarkEnd w:id="6"/>"#,
                piece.xml()
            ),
            _ => piece.xml(),
        })
        .collect();
    let marks = content.matches('†').count();
    let content = (0..marks).fold(content, |content, mark| {
        content.replacen('†', &(mark + 2).to_string(), 1)
    });
    let text = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let own = |wanted: Story, other: &str| {
        let content = if story == wanted {
            content.clone()
        } else {
            text(other)
        };
        format!(
            "<w:p>{}</w:p><w:p>{content}</w:p><w:p>{}</w:p>",
            text("前"),
            text("次")
        )
    };
    let body = [
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="1"/></w:pPr>{}</w:p>"#,
            text("総則")
        ),
        format!(
            r#"<w:p><w:bookmarkStart w:id="8" w:name="Q"/>{}<w:bookmarkEnd w:id="8"/></w:p>"#,
            text("対象")
        ),
        own(Story::Body, "本文"),
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="9000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
            own(Story::Cell, "欄")
        ),
        format!(
            r#"<w:p><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="5400000" cy="2540000"/><wp:docPr id="1" name="Box"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="5400000" cy="2540000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent>{}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
            own(Story::TextBox, "枠")
        ),
        format!(
            r#"<w:p>{}<w:bookmarkStart w:id="7" w:name="N"/><w:r><w:footnoteReference w:id="1"/></w:r><w:bookmarkEnd w:id="7"/><w:r><w:endnoteReference w:id="1"/></w:r></w:p>"#,
            text("注")
        ),
        format!(
            "<w:p>{}</w:p>",
            Piece::Field(field(r"REF _Ref6 \h", REFERENCE)).xml()
        ),
    ]
    .concat();
    let notes = |kind: &str, content: String| {
        let content = content.replacen("<w:p>", &format!("<w:p><w:r><w:{kind}Ref/></w:r>"), 1);
        let more: String = (0..marks)
            .filter(|_| kind == "footnote")
            .map(|mark| {
                format!(
                    r#"<w:footnote w:id="{}"><w:p><w:r><w:footnoteRef/></w:r>{}</w:p></w:footnote>"#,
                    mark + 2,
                    text(&note_text(mark))
                )
            })
            .collect();
        format!(r#"<w:{kind}s {NS}><w:{kind} w:id="1">{content}</w:{kind}>{more}</w:{kind}s>"#)
    };
    let word = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let relation = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let relationships = "http://schemas.openxmlformats.org/package/2006/relationships";
    let image =
        format!(r#"<Relationship Id="rId9" Type="{relation}/image" Target="media/image1.svg"/>"#);
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="svg" ContentType="image/svg+xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="{word}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="{word}.styles+xml"/><Override PartName="/word/footnotes.xml" ContentType="{word}.footnotes+xml"/><Override PartName="/word/endnotes.xml" ContentType="{word}.endnotes+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{relationships}"><Relationship Id="rId1" Type="{relation}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="{relationships}"><Relationship Id="rId1" Type="{relation}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="{relation}/footnotes" Target="footnotes.xml"/><Relationship Id="rId3" Type="{relation}/endnotes" Target="endnotes.xml"/>{image}</Relationships>"#
            ),
        ),
        (
            "word/_rels/footnotes.xml.rels",
            format!(r#"<Relationships xmlns="{relationships}">{image}</Relationships>"#),
        ),
        (
            "word/_rels/endnotes.xml.rels",
            format!(r#"<Relationships xmlns="{relationships}">{image}</Relationships>"#),
        ),
        (
            "word/media/image1.svg",
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"/>"#.to_string(),
        ),
        (
            "word/styles.xml",
            format!(
                r#"<w:styles {NS}><w:style w:type="paragraph" w:default="1" w:styleId="a"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="1"><w:name w:val="heading 1"/><w:basedOn w:val="a"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style></w:styles>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {NS}><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:pgNumType w:start="100"/></w:sectPr></w:body></w:document>"#
            ),
        ),
        (
            "word/footnotes.xml",
            notes("footnote", own(Story::Footnote, "脚注")),
        ),
        (
            "word/endnotes.xml",
            notes("endnote", own(Story::Endnote, "文末")),
        ),
    ];
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (path, content) in parts {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .expect("start entry");
        zip.write_all(content.as_bytes()).expect("write entry");
    }
    zip.finish().expect("finish package").into_inner()
}

/// The document as the user sees it: laid out again after every edit.
struct Session {
    document: WordDocument,
    selection: Option<SelectionRange>,
    executor: CommandExecutor,
    renderer: CanvasRenderer<RecordingPainter>,
}

impl WordSession for Session {
    fn word_document(&self) -> &WordDocument {
        &self.document
    }
    fn selection_range(&self) -> Option<SelectionRange> {
        self.selection
    }
    fn set_selection_range(&mut self, range: Option<SelectionRange>) {
        self.selection = range;
    }
    fn apply_command(&mut self, command: HeadlessCommand, keep: bool) -> Result<(), String> {
        self.apply_commands(vec![command], keep)
    }
    fn apply_commands(&mut self, commands: Vec<HeadlessCommand>, _: bool) -> Result<(), String> {
        let selection = crate::headless_api::apply_headless_commands_with_executor_to_document(
            &mut self.document,
            &mut self.executor,
            self.selection,
            &HeadlessEditRequest { commands },
        )
        .map_err(|error| format!("{error:?}"))?;
        self.selection = selection;
        self.lay_out();
        Ok(())
    }
    fn execute_command(&mut self, command: Box<dyn Command>, _: bool) -> Result<(), String> {
        self.executor
            .execute(
                command,
                &mut CommandContext::new(&mut self.document, &mut self.selection),
            )
            .map_err(|error| format!("{error:?}"))?;
        self.lay_out();
        Ok(())
    }
    fn cell_id_for_paragraph(&self, _: usize) -> Option<usize> {
        None
    }
    fn cell_layout(&self, _: usize) -> Option<&CellLayout> {
        None
    }
    fn cell_layouts(&self) -> &[CellLayout] {
        &[]
    }
    fn table_order_for(&self, _: usize) -> Option<usize> {
        None
    }
    fn hyperlink_regions(&self) -> Vec<HyperlinkRegion> {
        Vec::new()
    }
    fn select_cells(&mut self, _: usize, _: usize) -> Result<(), String> {
        Err("no cells".into())
    }
}

fn story_parts(bytes: Vec<u8>) -> Vec<String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("archive");
    STORY_PARTS
        .iter()
        .map(|name| {
            let mut xml = String::new();
            archive
                .by_name(name)
                .expect("part")
                .read_to_string(&mut xml)
                .expect("text");
            xml.replace(r#" xml:space="preserve""#, "")
        })
        .collect()
}

impl Session {
    fn open(bytes: &[u8]) -> Self {
        let document = futures::executor::block_on(WordDocument::load(bytes, &Options::default()))
            .expect("load");
        let mut session = Self {
            document,
            selection: None,
            executor: CommandExecutor::new(),
            renderer: recording_renderer(),
        };
        session.lay_out();
        session
    }

    /// Paints until the page counts shown are the settled ones, as the shell
    /// does.
    fn lay_out(&mut self) {
        self.paint();
        while self.renderer.take_page_totals_changed() {
            self.paint();
        }
    }

    fn paint(&mut self) {
        let model = &self.document;
        self.renderer.set_current_datetime(Some(FieldDateTime {
            year: 2026,
            month: 8,
            day: 7,
            hour: 9,
            minute: 5,
            second: 3,
            weekday: 5,
        }));
        self.renderer
            .set_document_bookmarks(model, model.bookmark_render_map());
        self.renderer
            .render_with_numbering_rc(
                Rc::clone(model.document.as_ref().expect("document")),
                &Options::default(),
                None,
                None,
                None,
                None,
            )
            .expect("render");
    }

    fn send(&mut self, command: serde_json::Value) -> Result<(), String> {
        let command = serde_json::from_value(command).expect("command");
        self.apply_commands(vec![command], false)
    }

    fn history(&mut self, undo: bool) {
        let mut ctx = CommandContext::new(&mut self.document, &mut self.selection);
        let done = if undo {
            self.executor.undo(&mut ctx)
        } else {
            self.executor.redo(&mut ctx)
        };
        assert!(done.expect("history"), "nothing to take back");
        self.lay_out();
    }

    fn painted(&self) -> Vec<String> {
        (self.renderer.selection.paragraphs().iter())
            .map(|paragraph| paragraph.text.to_string())
            .collect()
    }

    /// The parts with text, as saved.
    fn saved(&self) -> Vec<String> {
        story_parts(self.document.export_docx().expect("export"))
    }
}

/// Which side of the tracked changes a reading of the file takes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Changes {
    Accepted,
    Rejected,
}

/// The whole of the stories as text: `{code|result}` for a field, `*` before
/// a bold character, `¶` after a paragraph. Everything an edit elsewhere
/// must leave alone is in it.
fn read(parts: &[String], changes: Changes) -> String {
    fn walk(node: roxmltree::Node<'_, '_>, changes: Changes, out: &mut String) {
        let skipped = match changes {
            Changes::Accepted => "del",
            Changes::Rejected => "ins",
        };
        for child in node.children().filter(|node| node.is_element()) {
            let attribute = |name: &str| {
                child
                    .attributes()
                    .find(|attribute| attribute.name() == name)
                    .map_or("", |attribute| attribute.value())
            };
            let bold = || {
                child
                    .parent()
                    .into_iter()
                    .flat_map(|run| run.children())
                    .filter(|node| node.tag_name().name() == "rPr")
                    .any(|node| node.children().any(|node| node.tag_name().name() == "b"))
            };
            let mut show = |text: &str| {
                for ch in text.chars() {
                    // A picture has no weight to see.
                    if bold() && ch != '★' && !is_object(ch) {
                        out.push('*');
                    }
                    out.push(ch);
                }
            };
            match child.tag_name().name() {
                name if name == skipped => {}
                "pPr" | "rPr" | "sectPr" | "tblPr" | "tblGrid" | "tcPr" => {}
                "p" => {
                    walk(child, changes, out);
                    let mark = child.children().find(|n| n.tag_name().name() == "pPr");
                    let joined = mark
                        .into_iter()
                        .flat_map(|mark| mark.children())
                        .filter(|node| node.tag_name().name() == "rPr")
                        .any(|node| node.children().any(|n| n.tag_name().name() == skipped));
                    if !joined {
                        out.push('¶');
                    }
                }
                "t" | "delText" => show(child.text().unwrap_or("")),
                "tab" => show("\t"),
                "br" => show("\n"),
                "sym" => show("α"),
                "oMath" => show("∑"),
                "drawing"
                    if child.descendants().any(|node| {
                        node.tag_name().name() == "docPr" && node.attribute("name") == Some("Small")
                    }) =>
                {
                    let text = child.descendants().find_map(|node| node.text());
                    assert_eq!(text, Some("箱"), "the text box's own text");
                    show("▢")
                }
                "drawing"
                    if !child
                        .descendants()
                        .any(|node| node.tag_name().name() == "txbxContent") =>
                {
                    show("▣")
                }
                "instrText" | "delInstrText" => out.push_str(child.text().unwrap_or("")),
                "fldChar" => match attribute("fldCharType") {
                    "begin" => out.push('{'),
                    "separate" => out.push('|'),
                    _ => {
                        // A field never updated has no `separate`.
                        let code = out.rfind('{').map_or(0, |at| at + 1);
                        if !out[code..].contains(['|', '}']) {
                            out.push('|');
                        }
                        out.push('}');
                    }
                },
                "fldSimple" => {
                    out.push('{');
                    out.push_str(attribute("instr"));
                    out.push('|');
                    walk(child, changes, out);
                    out.push('}');
                }
                "footnoteReference" | "endnoteReference" => out.push('†'),
                "footnoteRef" | "endnoteRef" => out.push('‡'),
                _ => walk(child, changes, out),
            }
        }
    }
    parts
        .iter()
        .map(|xml| {
            let parsed = roxmltree::Document::parse(xml).expect("well-formed");
            let mut out = String::new();
            walk(parsed.root(), changes, &mut out);
            out
        })
        .collect::<Vec<_>>()
        .join("\n---\n")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edit {
    /// Typing, or a paste of one character, at a caret.
    Type {
        at: usize,
    },
    Backspace {
        at: usize,
    },
    Delete {
        at: usize,
    },
    Enter {
        at: usize,
    },
    /// Typing or deleting over a selection.
    Replace {
        at: usize,
        len: usize,
        text: &'static str,
    },
    /// 置換 of the character at a place, everywhere.
    ReplaceEvery {
        at: usize,
    },
    Bold {
        at: usize,
        len: usize,
    },
    /// The paragraph before joined on: Backspace at the start of the
    /// paragraph, or Delete at the end of the one before.
    Join {
        backward: bool,
    },
    /// Typing or deleting over a selection into the paragraph after, from
    /// between two pieces.
    Across {
        at: usize,
        text: &'static str,
    },
}

/// The units of `pieces`, as the page shows them.
fn units(pieces: &[Piece]) -> Vec<Unit> {
    let mut units = Vec::new();
    for (piece, content) in pieces.iter().enumerate() {
        if let Piece::Field(Field {
            worked_out: Some(shown),
            ..
        }) = content
        {
            units.push(Unit {
                piece,
                at: None,
                len: shown.len(),
            });
            continue;
        }
        for (at, (ch, _)) in characters(content.text()).into_iter().enumerate() {
            units.push(Unit {
                piece,
                at: Some(at),
                len: shown_len(ch),
            });
        }
    }
    units
}

/// How many bytes the page shows for `ch` of a piece. The model keeps a
/// symbol's private code, U+F061.
fn shown_len(ch: char) -> usize {
    match ch {
        'α' => '\u{f061}'.len_utf8(),
        '†' => 1,
        ch => ch.len_utf8(),
    }
}

/// The character `unit` is.
fn character(pieces: &[Piece], unit: &Unit) -> Option<char> {
    Some(characters(pieces[unit.piece].text())[unit.at?].0)
}

/// The paragraph as [`read`] gives it, with `inserted` at the caret place
/// before unit `at`, without the units in `deleted`, those in `bold` made
/// bold and those in `replaced` shown as ★.
#[derive(Default)]
struct Expected {
    inserted: Option<(usize, &'static str)>,
    deleted: Vec<usize>,
    bold: Vec<usize>,
    replaced: Vec<usize>,
    /// What takes the place of all the text a field shows, and stays in it,
    /// with the piece the field is.
    result: Option<(usize, &'static str)>,
}

impl Expected {
    fn read(&self, pieces: &[Piece]) -> String {
        let units = units(pieces);
        // Between two units of one field text goes into it, else beside.
        let inside = self.inserted.and_then(|(at, _)| {
            let after = units.get(at)?;
            let before = units.get(at.checked_sub(1)?)?;
            (before.piece == after.piece).then_some(at)
        });
        let mut out = String::new();
        let mut index = 0;
        let mut written = false;
        for (piece, content) in pieces.iter().enumerate() {
            if let Some((at, text)) = self.inserted {
                if inside.is_none() && !written && index == at {
                    out.push_str(text);
                    written = true;
                }
            }
            let own: Vec<usize> = (0..units.len())
                .filter(|&unit| units[unit].piece == piece)
                .collect();
            index += own.len();
            let mut result = String::new();
            for &unit in &own {
                if inside == Some(unit) {
                    result.push_str(self.inserted.map_or("", |(_, text)| text));
                }
                let Some(at) = units[unit].at else {
                    for ch in content.text().chars() {
                        if !is_object(ch) && self.bold.contains(&unit) {
                            result.push('*');
                        }
                        result.push(ch);
                    }
                    continue;
                };
                if self.replaced.contains(&unit) {
                    result.push('★');
                } else if !self.deleted.contains(&unit) {
                    let (ch, bold) = characters(content.text())[at];
                    if !is_object(ch) && (bold || self.bold.contains(&unit)) {
                        result.push('*');
                    }
                    result.push(ch);
                }
            }
            match content {
                Piece::Text(_) => out.push_str(&result),
                Piece::Field(field) => {
                    if let Some((_, text)) = self.result.filter(|(own, _)| *own == piece) {
                        out.push_str(&format!("{{ {} |{text}}}", field.code));
                        continue;
                    }
                    let gone =
                        !own.is_empty() && own.iter().all(|unit| self.deleted.contains(unit));
                    if !gone {
                        out.push_str(&format!("{{ {} |{result}}}", field.code));
                    }
                }
            }
        }
        if let (Some((_, text)), false, None) = (self.inserted, written, inside) {
            out.push_str(text);
        }
        out
    }
}

/// The field whose whole result, text the file holds, the `len` units from
/// `at` are.
fn whole_result(pieces: &[Piece], at: usize, len: usize) -> Option<usize> {
    let units = units(pieces);
    let piece = units[at].piece;
    let own = (units.iter()).filter(|unit| unit.piece == piece).count();
    let is_whole = units[at].at == Some(0) && len == own && units[at + len - 1].piece == piece;
    (is_whole && matches!(pieces[piece], Piece::Field(_))).then_some(piece)
}

/// What the file must say after `edit`, or `None` when it changes nothing.
fn expected(pieces: &[Piece], edit: Edit) -> Expected {
    let units = units(pieces);
    let mut expected = Expected::default();
    let mut delete = |unit: usize| expected.deleted.push(unit);
    match edit {
        Edit::Type { at } => expected.inserted = Some((at, "★")),
        Edit::Enter { at } => expected.inserted = Some((at, "¶")),
        Edit::Backspace { at } => delete(at - 1),
        Edit::Delete { at } => delete(at),
        Edit::Replace { at, len, text } => {
            (at..at + len).for_each(delete);
            expected.result = (whole_result(pieces, at, len).filter(|_| !text.is_empty()))
                .map(|field| (field, text));
        }
        Edit::ReplaceEvery { at } => {
            let wanted = character(pieces, &units[at]);
            expected.replaced = (0..units.len())
                .filter(|&unit| character(pieces, &units[unit]) == wanted)
                .collect();
        }
        Edit::Bold { at, len } => expected.bold = (at..at + len).collect(),
        Edit::Join { .. } => {}
        Edit::Across { at, text } => {
            (at..units.len()).for_each(delete);
            expected.inserted = (!text.is_empty()).then_some((at, text));
        }
    }
    expected
}

/// A reference in a note or a text box that has no result shows nothing
/// until it is updated. Only a paragraph of the body or of a note draws an
/// EQ field; a cell and a text box show the result it was saved with.
fn in_story(story: Story, pieces: &[Piece]) -> Vec<Piece> {
    let is_worked_out = matches!(story, Story::Body | Story::Cell);
    pieces
        .iter()
        .map(|&piece| match piece {
            Piece::Field(field)
                if !is_worked_out && field.code.starts_with("REF") && field.result.is_empty() =>
            {
                Piece::Field(Field {
                    worked_out: None,
                    ..field
                })
            }
            Piece::Field(field)
                if matches!(story, Story::Cell | Story::TextBox)
                    && field.code.starts_with("EQ") =>
            {
                Piece::Field(Field {
                    worked_out: (!field.result.is_empty()).then_some(field.result),
                    ..field
                })
            }
            piece => piece,
        })
        .collect()
}

/// Edits the document and says what is wrong with the result.
fn check(story: Story, pieces: &[Piece], edit: Edit, recording: bool) -> Result<(), String> {
    check_inside(story, pieces, edit, recording, 0)
}

/// [`check`] with the edit's places given `inside` bytes into the unit there,
/// if it is one the caret steps over whole.
fn check_inside(
    story: Story,
    pieces: &[Piece],
    edit: Edit,
    recording: bool,
    inside: usize,
) -> Result<(), String> {
    let pieces = &in_story(story, pieces);
    let units = units(pieces);
    let shown: usize = units.iter().map(|unit| unit.len).sum();
    let mut session = Session::open(&package(story, pieces));
    let paragraph = (0..session.document.paragraph_count())
        .find(|&index| {
            let text = session.document.rendered_paragraph_text(index);
            text.contains('甲')
        })
        .expect("paragraph");
    let painted = session.renderer.selection.paragraph_end(paragraph) - LayoutOffset::ZERO;
    if painted != shown {
        let texts = session.renderer.selection.paragraphs();
        let texts: Vec<_> = texts
            .iter()
            .map(|paragraph| paragraph.text.as_str())
            .collect();
        return Err(format!(
            "the page shows {painted} bytes, not {shown}, in {paragraph} of {texts:?}"
        ));
    }
    let original = session.saved();
    if recording {
        session.document.set_revision_session(Some(RevisionSession {
            author: Some("R".into()),
            date: Some("2026-01-02T00:00:00Z".into()),
            date_utc: None,
        }));
    }
    let query = match edit {
        Edit::ReplaceEvery { at } => character(pieces, &units[at]),
        _ => None,
    };
    let offset = |unit: usize| units[..unit].iter().map(|unit| unit.len).sum::<usize>();
    // How far in from its edge a place in a unit is.
    let within = |unit: usize| match units.get(unit) {
        Some(unit)
            if inside < unit.len
                && character(pieces, unit).is_none_or(|ch| ch != '†' && is_object(ch)) =>
        {
            inside
        }
        _ => 0,
    };
    let caret = |at: usize| SelectionRange::collapsed(TextPosition::new(paragraph, offset(at)));
    let range = |at: usize, len: usize| {
        json!({
            "start_paragraph": paragraph, "start_offset": offset(at) + within(at),
            "end_paragraph": paragraph, "end_offset": match len {
                1 => offset(at + 1),
                _ => offset(at + len) - within(at + len - 1),
            },
        })
    };
    // Text goes to the nearer edge of the unit it is put in.
    let edit = match edit {
        Edit::Type { at } if 0 < within(at) && within(at) * 2 >= units[at].len => {
            Edit::Type { at: at + 1 }
        }
        Edit::Enter { at } if 0 < within(at) && within(at) * 2 >= units[at].len => {
            Edit::Enter { at: at + 1 }
        }
        edit => edit,
    };
    let place = |at: usize| match (edit, at.checked_sub(1)) {
        (Edit::Type { .. } | Edit::Enter { .. }, Some(before))
            if 0 < within(before) && within(before) * 2 >= units[before].len =>
        {
            offset(before) + within(before)
        }
        (Edit::Type { .. } | Edit::Enter { .. }, _)
            if 0 < within(at) && within(at) * 2 < units[at].len =>
        {
            offset(at) + within(at)
        }
        _ => offset(at),
    };
    let with = |mut value: serde_json::Value, more: serde_json::Value| {
        for (key, entry) in more.as_object().expect("object") {
            value[key] = entry.clone();
        }
        value
    };
    let key = |session: &mut Session, at: usize, unit: usize, direction: &str| {
        let pressed = if unit < at {
            offset(at) - within(unit)
        } else {
            offset(at) + within(unit)
        };
        session.selection = Some(caret(at));
        session.send(json!({ "type": "delete_text", "paragraph": paragraph, "offset": pressed, "direction": direction, "count": 1 }))?;
        if units[unit].at.is_none() {
            // The first press selects the field.
            let (from, to) = (session.selection.expect("selection")).normalized();
            let selected = (from.offset, to.offset);
            if selected != (offset(unit), offset(unit + 1)) {
                return Err(format!("{direction} selected {selected:?}, not the field"));
            }
            if session.saved() != original {
                return Err("selecting a field changed the file".to_string());
            }
            session.send(with(
                json!({ "type": "replace_range", "text": "" }),
                range(unit, 1),
            ))?;
        }
        Ok(())
    };
    let depth = session.executor.undo_depth();
    let done = match edit {
        Edit::Type { at } => session.send(json!({ "type": "insert_text", "paragraph": paragraph, "offset": place(at), "text": "★" })),
        Edit::Join { backward: true } => session.send(json!({ "type": "delete_text", "paragraph": paragraph, "offset": 0, "direction": "backward", "count": 1 })),
        Edit::Join { backward: false } => {
            let end = session.document.rendered_paragraph_len(paragraph - 1);
            session.send(json!({ "type": "delete_text", "paragraph": paragraph - 1, "offset": end, "direction": "forward", "count": 1 }))
        }
        Edit::Enter { at } => session.send(json!({ "type": "insert_paragraph_break", "paragraph": paragraph, "offset": place(at) })),
        Edit::Backspace { at } => key(&mut session, at, at - 1, "backward"),
        Edit::Delete { at } => key(&mut session, at, at, "forward"),
        Edit::Replace { at, len, text } => session.send(with(json!({ "type": "replace_range", "text": text }), range(at, len))),
        Edit::Across { at, text } => {
            let next = (paragraph + 1..session.document.paragraph_count())
                .find(|&index| session.document.rendered_paragraph_text(index) == "次")
                .expect("the paragraph after");
            session.send(json!({
                "type": "replace_range", "text": text,
                "start_paragraph": paragraph, "start_offset": offset(at),
                "end_paragraph": next, "end_offset": 0,
            }))
        }
        Edit::Bold { at, len } => session.send(with(json!({ "type": "set_run_format", "format": { "bold": true } }), range(at, len))),
        Edit::ReplaceEvery { .. } => {
            session
                .replace_every(&query.expect("a character").to_string(), "★", &SearchOptions {
                    match_case: true,
                    scope: match story {
                        Story::Body | Story::Cell | Story::TextBox => Scope::Main,
                        Story::Footnote | Story::Endnote => Scope::Notes,
                    },
                    ..SearchOptions::default()
                })
                .map(|_| ())
        }
    }
    .map_err(|error| format!("refused: {error}"));
    let edited = expected(pieces, edit);
    done?;

    let after = session.saved();
    let before = read(&original, Changes::Rejected);
    let paragraph_text = Expected::default().read(pieces);
    assert_eq!(
        before.matches(&format!("¶{paragraph_text}¶")).count(),
        1,
        "{before}"
    );
    let whole = |text: &str| {
        let around = before
            .split(&format!("¶{paragraph_text}¶"))
            .collect::<Vec<_>>();
        let joined = matches!(edit, Edit::Join { .. });
        let across = matches!(edit, Edit::Across { .. });
        let paragraph = format!(
            "{}{text}{}",
            if joined { "" } else { "¶" },
            if across { "" } else { "¶" }
        );
        let Some(query) = query else {
            return around.join(&paragraph);
        };
        let text = around.join("\u{e000}");
        // The stories around the paragraph searched, without the fields' codes.
        let replace = |text: &str| {
            let mut in_code = false;
            text.chars()
                .map(|ch| {
                    match ch {
                        '{' => in_code = true,
                        '|' => in_code = false,
                        _ => {}
                    }
                    if ch == query && !in_code {
                        '★'
                    } else {
                        ch
                    }
                })
                .collect::<String>()
        };
        let (main, notes) = text.split_once("\n---\n").expect("notes");
        let text = match story {
            Story::Footnote | Story::Endnote => {
                format!("{main}\n---\n{}", replace(notes))
            }
            _ => format!("{}\n---\n{notes}", replace(main)),
        };
        text.replace('\u{e000}', &paragraph)
    };
    // Whether a field that shows nothing goes with what is around it is open.
    let replaced_whole = |text: String| {
        let mut out = text;
        if matches!(edit, Edit::Replace { len: 2.., .. } | Edit::Across { .. }) {
            for piece in pieces {
                if let Piece::Field(Field {
                    code,
                    result: "",
                    worked_out: None,
                    ..
                }) = piece
                {
                    out = out.replacen(&format!("{{ {code} |}}"), "", 1);
                }
            }
        }
        out
    };
    // A note goes with its mark; recorded, when that is accepted.
    let mut wanted = replaced_whole(whole(&edited.read(pieces)));
    let marks = (0..units.len()).filter(|&unit| character(pieces, &units[unit]) == Some('†'));
    for (mark, unit) in marks.enumerate() {
        if !recording && edited.deleted.contains(&unit) {
            wanted = wanted.replacen(&format!("‡{}¶", note_text(mark)), "", 1);
        }
    }
    let accepted = replaced_whole(read(&after, Changes::Accepted));
    // A replacement's text may stay in the field its first character was in
    // or go beside it.
    let places = |text: &str| {
        let mut in_code = false;
        let mut places = Vec::new();
        let mut at = 0;
        for ch in text.chars() {
            match ch {
                '{' => in_code = true,
                '|' if in_code => in_code = false,
                '}' => {}
                _ if in_code => {}
                '★' => places.push(at),
                _ => at += 1,
            }
        }
        places
    };
    let (accepted, wanted, typed) = match edit {
        Edit::Replace {
            at, text: "★", ..
        } if edited.result.is_none() => {
            let typed = Expected {
                inserted: Some((at, "★")),
                ..expected(pieces, edit)
            };
            let typed = vec![places(&whole(&typed.read(pieces)))];
            (
                accepted.replacen('★', "", 1),
                wanted,
                Some((places(&accepted), typed)),
            )
        }
        Edit::Across { text: "★", .. } => (
            accepted.replacen('★', "", 1),
            wanted.replacen('★', "", 1),
            Some((places(&accepted), vec![places(&wanted)])),
        ),
        Edit::ReplaceEvery { .. } => {
            let typed = Some((places(&accepted), vec![places(&wanted)]));
            (accepted.replace('★', ""), wanted.replace('★', ""), typed)
        }
        _ => (accepted, wanted, None),
    };
    if accepted != wanted {
        return Err(format!(
            "wrong result\n  expected {wanted}\n  actual   {accepted}"
        ));
    }
    if let Some((actual, wanted)) = typed {
        if !wanted.contains(&actual) {
            return Err(format!(
                "typed at {actual:?}, not {wanted:?}: {}",
                read(&after, Changes::Accepted)
            ));
        }
    }
    let rejected = read(&after, Changes::Rejected);
    if recording && !matches!(edit, Edit::Bold { .. }) && rejected != before {
        return Err(format!("rejecting it gives\n  {rejected}\n  not {before}"));
    }
    // Neither a value worked out over what is left of a result nor text
    // behind the field comes up when the file is opened again. How the page
    // shows what is marked deleted is another matter, and a reference to
    // text replaced elsewhere follows it when it is updated.
    let deletes = !matches!(
        edit,
        Edit::Type { .. } | Edit::Enter { .. } | Edit::Bold { .. }
    );
    if !(recording && deletes || matches!(edit, Edit::ReplaceEvery { .. })) {
        let bytes = session.document.export_docx().expect("export");
        let (shown, reopened) = (session.painted(), Session::open(&bytes).painted());
        if shown != reopened {
            return Err(format!("the page shows {shown:?}, reopened {reopened:?}"));
        }
    }
    let steps = session.executor.undo_depth() - depth;
    (0..steps).for_each(|_| session.history(true));
    if session.saved() != original {
        return Err(format!(
            "undo gives\n  {:?}\n  not {:?}",
            session.saved(),
            original
        ));
    }
    (0..steps).for_each(|_| session.history(false));
    if session.saved() != after {
        return Err("redo is not the edit".into());
    }
    if recording || !matches!(story, Story::Body | Story::Cell) {
        return Ok(());
    }
    // The reference to 甲 says what is in its bookmark, or that it is gone.
    let marked = (units.iter())
        .position(|unit| character(pieces, unit) == Some('甲'))
        .expect("甲");
    let field = "{ REF _Ref6 \\h |";
    let environment = FieldEnvironment {
        japanese: true,
        ..FieldEnvironment::default()
    };
    session.execute_command(
        Box::new(FieldCommand::update(FieldScope::Document, environment)),
        false,
    )?;
    let updated = read(&session.saved(), Changes::Accepted);
    let result = updated.split(field).nth(1).expect("the reference");
    let result = result.split('}').next().expect("a result").replace('*', "");
    let error = "エラー! 参照元が見つかりません。";
    let is_right = if edited.deleted.contains(&marked) || edited.replaced.contains(&marked) {
        result == error || result == "★"
    } else {
        ["甲", "★甲", "甲★", "★甲★"].contains(&result.as_str())
    };
    match is_right {
        true => Ok(()),
        false => Err(format!("the reference to 甲 says {result:?}")),
    }
}

/// [`check`] with a bound on its time.
fn check_in_time(
    story: Story,
    pieces: Vec<Piece>,
    edit: Edit,
    recording: bool,
    inside: usize,
) -> Result<(), String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(move || {
            let result =
                std::panic::catch_unwind(|| check_inside(story, &pieces, edit, recording, inside))
                    .unwrap_or_else(|panic| {
                        let text = panic
                            .downcast_ref::<String>()
                            .cloned()
                            .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()));
                        Err(format!("panicked: {}", text.unwrap_or_default()))
                    });
            let _ = sender.send(result);
        })
        .expect("thread");
    receiver
        .recv_timeout(LIMIT)
        .unwrap_or_else(|_| Err("never returned".into()))
}

/// Every edit there is at each place of `pieces`.
fn every_edit(pieces: &[Piece]) -> Vec<Edit> {
    let units = units(pieces);
    let mut edits = vec![
        Edit::Join { backward: true },
        Edit::Join { backward: false },
    ];
    for at in 0..=units.len() {
        edits.push(Edit::Type { at });
        edits.push(Edit::Enter { at });
        if at > 0 {
            edits.push(Edit::Backspace { at });
        }
        if at < units.len() {
            edits.push(Edit::Delete { at });
            if let Some(ch) = character(pieces, &units[at]) {
                if ch.is_alphanumeric() && ch != 'α' {
                    edits.push(Edit::ReplaceEvery { at });
                }
            }
            // A picture alone takes no weight.
            if !character(pieces, &units[at]).is_some_and(is_object) {
                edits.push(Edit::Bold { at, len: 1 });
            }
            for text in ["", "★"] {
                edits.push(Edit::Replace { at, len: 1, text });
                if at + 1 < units.len() {
                    edits.push(Edit::Replace { at, len: 2, text });
                }
                let rest = units.len() - at;
                if let Some(len) = (3..=rest).find(|&len| whole_result(pieces, at, len).is_some()) {
                    edits.push(Edit::Replace { at, len, text });
                }
            }
        }
    }
    edits
}

fn report(failures: Vec<String>, cases: usize) {
    assert!(
        failures.is_empty(),
        "{} of {cases} failed\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Each field between two characters, every edit at every place, in the body
/// and a footnote.
#[test]
fn an_edit_beside_any_field_changes_what_it_selects() {
    let mut failures = Vec::new();
    let mut cases = 0;
    for story in [Story::Body, Story::Footnote] {
        for recording in [false, true] {
            for field in FIELDS {
                let pieces = vec![Piece::Text("甲"), Piece::Field(field), Piece::Text("乙丙")];
                for edit in every_edit(&in_story(story, &pieces)) {
                    cases += 1;
                    if let Err(error) = check_in_time(story, pieces.clone(), edit, recording, 0) {
                        failures.push(format!(
                            "{story:?} recording={recording} {}={:?} {edit:?}: {error}",
                            field.code, field.result
                        ));
                    }
                }
            }
        }
    }
    report(failures, cases);
}

/// Text with an object of each kind in it or behind it, and page numbers and
/// marks side by side: every edit at every place, selections of any length,
/// and places inside what the caret steps over.
#[test]
fn an_edit_among_objects_and_units_changes_what_it_selects() {
    let page = Piece::Field(atom("PAGE", "1", "100"));
    let date = Piece::Field(atom(r#"DATE \@ "yyyy""#, "", "2026"));
    let lines: [&[Piece]; 7] = [
        &[Piece::Text("乙丙▣丁")],
        &[Piece::Text("乙丙▢")],
        &[Piece::Text("乙丙∑丁")],
        &[Piece::Text("乙丙†丁")],
        &[page, Piece::Text("†"), Piece::Text("丁")],
        &[Piece::Text("†"), date, Piece::Text("▣")],
        &[date, Piece::Text("丁")],
    ];
    let mut failures = Vec::new();
    let mut cases = 0;
    for line in lines {
        let pieces: Vec<_> = (std::iter::once(&Piece::Text("甲")).chain(line).copied()).collect();
        for recording in [false, true] {
            for edit in every_edit(&pieces).into_iter().chain(selections(&pieces)) {
                for inside in 0..3 {
                    cases += 1;
                    let result =
                        check_in_time(Story::Body, pieces.clone(), edit, recording, inside);
                    if let Err(error) = result {
                        failures.push(format!(
                            "recording={recording} inside={inside} {pieces:?} {edit:?}: {error}"
                        ));
                    }
                }
            }
        }
    }
    report(failures, cases);
}

/// Selections of more than two units, and into the paragraph after.
fn selections(pieces: &[Piece]) -> Vec<Edit> {
    let units = units(pieces);
    let mut edits = Vec::new();
    for text in ["", "★"] {
        for at in 0..units.len() {
            for len in 3..=units.len() - at {
                edits.push(Edit::Replace { at, len, text });
            }
            let starts_piece = at == 0 || units[at - 1].piece != units[at].piece;
            if starts_piece {
                edits.push(Edit::Across { at, text });
            }
        }
    }
    edits
}

/// Every place the caret can be put, and every step it takes, is at the edge
/// of a unit.
#[test]
fn the_caret_is_never_inside_a_unit() {
    let page = Piece::Field(atom("PAGE", "1", "100"));
    let date = Piece::Field(atom(r#"DATE \@ "yyyy""#, "", "2026"));
    let shown = Piece::Field(atom(r"REF Q \h", "", "対象"));
    let pieces = [Piece::Text("甲"), page, date, Piece::Text("▣乙"), shown];
    let session = Session::open(&package(Story::Body, &pieces));
    let paragraph = 3;
    let mut edges = vec![0];
    // The bytes of a letter hold no place at all.
    let mut places = Vec::new();
    for unit in units(&pieces) {
        let start = edges[edges.len() - 1];
        let is_whole = character(&pieces, &unit).is_none_or(is_object);
        places.extend((start..start + unit.len).take(if is_whole { unit.len } else { 1 }));
        edges.push(start + unit.len);
    }
    let end = edges[edges.len() - 1];
    places.push(end);
    assert_eq!(session.document.rendered_paragraph_len(paragraph), end);
    let at = |offset: usize| TextPosition::new(paragraph, offset);
    for &offset in &places {
        let clicked = (session.document)
            .clamp_rendered_text_position(at(offset))
            .expect("a place");
        assert!(edges.contains(&clicked.offset), "{offset}: {clicked:?}");
        for &other in &places {
            let wide =
                (session.document).range_outside_units(SelectionRange::new(at(offset), at(other)));
            let (start, stop) = wide.normalized();
            assert!(edges.contains(&start.offset) && edges.contains(&stop.offset));
            if offset != other {
                assert!(start.offset <= offset.min(other) && offset.max(other) <= stop.offset);
            }
        }
    }
    // Step by step both ways, and again with the selection held.
    for held in [false, true] {
        for forward in [true, false] {
            let from = at(if forward { 0 } else { end });
            let mut selection = SelectionRange::collapsed(from);
            let mut visited = vec![from.offset];
            while visited.len() < 2 * edges.len() {
                let before = selection;
                let focus = (session.document).navigated_outside_units(
                    SelectionRange::collapsed(step(&session, selection.focus, forward)),
                    Some(before),
                );
                if focus.focus.paragraph != paragraph || focus.focus == selection.focus {
                    break;
                }
                let anchor = if held { selection.anchor } else { focus.focus };
                selection = SelectionRange::new(anchor, focus.focus);
                visited.push(focus.focus.offset);
            }
            let mut wanted = edges.clone();
            if !forward {
                wanted.reverse();
            }
            assert_eq!(visited, wanted, "held={held} forward={forward}");
        }
    }
}

/// One press of an arrow key, as the page's text alone has it.
fn step(session: &Session, from: TextPosition, forward: bool) -> TextPosition {
    let text = session.document.rendered_paragraph_text(from.paragraph);
    let offset = if forward {
        (from.offset + 1..=text.len()).find(|&at| text.is_char_boundary(at))
    } else {
        (0..from.offset).rev().find(|&at| text.is_char_boundary(at))
    };
    TextPosition::new(from.paragraph, offset.unwrap_or(from.offset))
}

fn pieces() -> impl Strategy<Value = Vec<Piece>> {
    let field = (prop::sample::select(FIELDS.to_vec()), any::<bool>())
        .prop_map(|(field, simple)| Piece::Field(Field { simple, ..field }));
    let text = vec!["乙", "x象", "*丁", " ", "乙丙▣", "▢", "丙∑", "†", "丙丁†"];
    let piece = prop_oneof![
        3 => field,
        2 => prop::sample::select(text).prop_map(Piece::Text),
    ];
    (
        prop::collection::vec(piece, 1..5),
        any::<prop::sample::Index>(),
    )
        .prop_map(|(mut pieces, at)| {
            pieces.insert(at.index(pieces.len() + 1), Piece::Text("甲"));
            pieces
        })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    /// Fields, objects and marks side by side, in any story, at any place,
    /// those inside what the caret steps over included.
    #[test]
    fn an_edit_among_fields_changes_what_it_selects(
        story in prop::sample::select(STORIES.to_vec()),
        pieces in pieces(),
        pick in any::<prop::sample::Index>(),
        recording in any::<bool>(),
        inside in 0usize..4,
    ) {
        // Notes have no marks, and only the body lays out boxes in its lines.
        prop_assume!(match story {
            Story::Body => true,
            Story::Cell => !pieces.iter().any(|piece| piece.text().contains('▢')),
            _ => !pieces.iter().any(|piece| piece.text().contains(['†', '▢'])),
        });
        let shown = in_story(story, &pieces);
        let edits = [every_edit(&shown), selections(&shown)].concat();
        let edit = edits[pick.index(edits.len())];
        let result = check_in_time(story, pieces, edit, recording, inside);
        prop_assert!(result.is_ok(), "{:?}: {}", edit, result.unwrap_err());
    }
}

/// A selected note mark in front of a text box is replaced where it is.
#[test]
fn text_over_a_note_mark_stays_in_front_of_the_box_behind_it() {
    let pieces = [Piece::Text("†"), Piece::Text("▢"), Piece::Text("甲")];
    let edit = Edit::Replace {
        at: 0,
        len: 1,
        text: "★",
    };
    for recording in [false, true] {
        check_inside(Story::Body, &pieces, edit, recording, 0).unwrap();
    }
}

/// A recorded replacement of a simple field without a result, with the text
/// before it and a field behind it: the field is there when it is rejected.
#[test]
fn a_replaced_field_without_a_result_is_back_when_the_change_is_rejected() {
    let page = Field {
        simple: true,
        ..atom("PAGE", "", "100")
    };
    let pieces = [
        Piece::Text("甲"),
        Piece::Field(page),
        Piece::Field(field("REF Q", "𠮷野")),
    ];
    let (mut failures, mut cases) = (Vec::new(), 0);
    for story in STORIES {
        let shown = in_story(story, &pieces);
        for edit in [every_edit(&shown), selections(&shown)].concat() {
            for recording in [false, true] {
                cases += 1;
                if let Err(error) = check_inside(story, &pieces, edit, recording, 0) {
                    failures.push(format!("{story:?} {edit:?} recording={recording}: {error}"));
                }
            }
        }
    }
    report(failures, cases);
}

/// The commands that go by a word or a match, beside a reference whose saved
/// result is not its bookmark's text and a page number the layout works out.
mod words {
    use super::*;
    use crate::word::find::WordFind;
    use crate::word::references::navigation::WordNavigation;
    use crate::word::thesaurus::WordThesaurus;

    const STALE: Field = field(r"REF Q \h", "旧い語句");
    const PAGE: Field = atom("PAGE", "7", "100");

    /// 「large」 after both fields, in the body.
    fn open() -> Session {
        let pieces = [
            Piece::Text("前"),
            Piece::Field(STALE),
            Piece::Field(PAGE),
            Piece::Text(" large after"),
        ];
        Session::open(&package(Story::Body, &pieces))
    }

    const PARAGRAPH: usize = 3;

    fn large() -> (usize, usize) {
        let start = "前旧い語句100 ".len();
        (start, start + "large".len())
    }

    fn text(session: &Session) -> String {
        session.document.rendered_paragraph_text(PARAGRAPH)
    }

    #[test]
    fn a_synonym_replaces_its_word() {
        let mut session = open();
        assert_eq!(text(&session), "前旧い語句100 large after");
        session.selection = Some(SelectionRange::collapsed(TextPosition::new(
            PARAGRAPH,
            large().0 + 2,
        )));
        let word = session.word_for_thesaurus().expect("a word");
        assert_eq!(word.2, "large");
        session.replace_with_synonym(&word, "big").unwrap();
        assert_eq!(text(&session), "前旧い語句100 big after");
    }

    #[test]
    fn a_change_of_case_and_a_comment_take_the_selected_word() {
        let mut session = open();
        let (start, end) = large();
        session
            .send(serde_json::json!({
                "type": "change_case", "mode": "upper",
                "start_paragraph": PARAGRAPH, "start_offset": start,
                "end_paragraph": PARAGRAPH, "end_offset": end,
            }))
            .unwrap();
        assert_eq!(text(&session), "前旧い語句100 LARGE after");
        session
            .send(serde_json::json!({
                "type": "add_comment", "text": "注",
                "start_paragraph": PARAGRAPH, "start_offset": start,
                "end_paragraph": PARAGRAPH, "end_offset": end,
            }))
            .unwrap();
        let xml = session.saved().concat();
        let from = xml.find("<w:commentRangeStart").expect("a start");
        let to = xml.find("<w:commentRangeEnd").expect("an end");
        let commented: String = (xml[from..to].split("<w:t>").skip(1))
            .filter_map(|text| text.split("</w:t>").next())
            .collect();
        assert_eq!(commented, "LARGE", "{xml}");
    }

    #[test]
    fn a_match_is_where_it_is_shown() {
        let session = open();
        let found = session.find_all("large", Default::default());
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].start, found[0].end), large());
        let listed = session.search_results("large");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].matched, "large");
        assert_eq!(listed[0].after, " after");
        assert!(listed[0].before.starts_with("前旧い語句"), "{listed:?}");
    }
}

/// A page number is saved as the last layout showed it, in the runs it has.
#[test]
fn a_page_number_is_saved_as_laid_out() {
    let pieces = [Piece::Text("前"), Piece::Field(atom("PAGE", "2345", "100"))];
    let session = Session::open(&package(Story::Body, &pieces));
    let bytes = session.document.export_docx_with_layout(&[], &[]).unwrap();
    let saved = Session::open(&bytes).saved();
    assert!(
        read(&saved, Changes::Accepted).contains("{ PAGE |100}"),
        "{saved:?}"
    );
    assert!(read(&session.saved(), Changes::Accepted).contains("{ PAGE |2345}"));
}

/// Word for Windows shows the pages there are now for a page count, whose
/// saved result only an update of the field replaces.
#[test]
fn a_page_count_shown_anew_is_saved_as_it_was() {
    for code in ["NUMPAGES", "SECTIONPAGES"] {
        let pieces = [Piece::Text("前"), Piece::Field(atom(code, "88", "1"))];
        let session = Session::open(&package(Story::Body, &pieces));
        assert!(session.painted().iter().any(|text| text == "前1"), "{code}");
        let bytes = session.document.export_docx_with_layout(&[], &[]).unwrap();
        assert_eq!(story_parts(bytes), session.saved(), "{code}");
    }
}

/// A symbol is one element of the file and three bytes of the model: counted
/// as one, the field behind it stayed in both paragraphs.
#[test]
fn enter_between_a_symbol_and_a_field_without_a_result_moves_the_field_once() {
    let empty = Field {
        simple: true,
        ..atom(r"REF Q \h", "", "対象")
    };
    for before in ["α", "a\tb\nα"] {
        let pieces = [
            Piece::Text("甲"),
            Piece::Field(field(r"REF Q \h", before)),
            Piece::Field(empty),
            Piece::Text("乙"),
        ];
        let at = 1 + before.chars().count();
        check(Story::Body, &pieces, Edit::Enter { at }, false).unwrap();
    }
}

/// Both the page number and the picture before it are at one offset of the
/// model: text went between the two, or in front of the picture.
#[test]
fn an_edit_behind_a_picture_and_a_page_number_is_behind_both() {
    let pieces = [
        Piece::Text("甲"),
        Piece::Field(field("STYLEREF 1", "図▣")),
        Piece::Field(atom("PAGE", "1", "100")),
        Piece::Text("乙"),
    ];
    let replace = Edit::Replace {
        at: 3,
        len: 1,
        text: "★",
    };
    let before_a_picture = [
        pieces[0],
        pieces[1],
        pieces[2],
        Piece::Field(field(r"REF Q \h", "▣名")),
    ];
    let mut in_a_simple_field = pieces;
    in_a_simple_field[1] = Piece::Field(Field {
        simple: true,
        ..field("STYLEREF 1", "図▣")
    });
    for pieces in [pieces, before_a_picture, in_a_simple_field] {
        for edit in [replace, Edit::Type { at: 4 }, Edit::Enter { at: 4 }] {
            for recording in [false, true] {
                check(Story::Body, &pieces, edit, recording).unwrap();
            }
        }
    }
}

/// What is selected with a result and has no text in the model is no part of
/// that result: the field goes, or its next update takes the new text away.
#[test]
fn text_over_a_result_and_an_object_beside_it_is_plain() {
    let result = Piece::Field(field(r"REF Q \h", "対象"));
    let page = Piece::Field(atom("PAGE", "1", "100"));
    for beside in [page, Piece::Text("▣"), Piece::Text("∑")] {
        for pieces in [[result, beside], [beside, result]] {
            let pieces = [Piece::Text("甲"), pieces[0], pieces[1], Piece::Text("乙")];
            for recording in [false, true] {
                let edit = Edit::Replace {
                    at: 1,
                    len: 3,
                    text: "★",
                };
                check(Story::Body, &pieces, edit, recording).unwrap();
            }
        }
    }
}

#[test]
fn a_recorded_replacement_is_behind_a_picture_it_takes() {
    let page = Piece::Field(atom("PAGE", "1", "100"));
    let picture = Piece::Field(atom(r"REF Q \h", "▣", "▣"));
    let pieces = [Piece::Text("甲"), page, page, picture];
    let edit = Edit::Replace {
        at: 2,
        len: 2,
        text: "★",
    };
    check(Story::Body, &pieces, edit, true).unwrap();
}

/// Every line of a plain-text paste goes on from the line before it, whatever
/// the paragraph opens with and wherever its notes are listed.
#[test]
fn the_lines_of_a_paste_stay_in_order_beside_note_marks() {
    let mark = shown_len('†');
    for (text, at, lines, after) in [
        // Typing at the start of a paragraph goes in front of what opens it.
        ("†▣", 0, "貼\n付", "貼¶付†▣¶"),
        ("†", 0, "貼\n付", "貼¶付†¶"),
        ("†後", 0, "貼\n付\n三", "貼¶付¶三†後¶"),
        ("††後", 0, "貼\n付", "貼¶付††後¶"),
        ("前†後", "前".len() + mark, "貼\n付", "前†貼¶付後¶"),
        ("前†後", "前".len() + mark, "\n付", "前†¶付後¶"),
        ("前†", "前".len() + mark, "貼\n付", "前†貼¶付¶"),
        ("前†後", "前後".len() + mark, "貼\n\n付", "前†後貼¶¶付¶"),
    ] {
        let pieces = [Piece::Text(text)];
        let mut session = Session::open(&package(Story::Body, &pieces));
        let before = read(&session.saved(), Changes::Accepted);
        let expected = before.replacen(&format!("¶{text}¶"), &format!("¶{after}"), 1);
        assert_ne!(expected, before, "{text}");

        let caret = TextPosition::new(3, at);
        session.selection = Some(SelectionRange::collapsed(caret));
        session.executor.begin_group();
        let commands = crate::headless_api::plain_text_paste_commands(caret, lines);
        session.apply_commands(commands, false).unwrap();
        session.executor.end_group();
        assert_eq!(
            read(&session.saved(), Changes::Accepted),
            expected,
            "{text}"
        );

        session.history(true);
        assert_eq!(read(&session.saved(), Changes::Accepted), before, "{text}");
    }
}

/// The saved result of a page number is not text of the paragraph: counted as
/// such, it moved the bookmark of the clause after it to the new paragraph.
#[test]
fn words_behind_an_equation_field_stay_behind_it() {
    let pieces = |result| {
        [
            Piece::Text("甲"),
            Piece::Field(atom(r"EQ \f(1,2)", result, "\u{fffc}")),
            Piece::Text("乙"),
        ]
    };
    for (story, result) in [(Story::Body, ""), (Story::Body, "9"), (Story::Cell, "9")] {
        for at in 0..=3 {
            for edit in [Edit::Type { at }, Edit::Enter { at }] {
                check(story, &pieces(result), edit, false).expect("the edit");
            }
        }
    }
}

#[test]
fn a_paragraph_break_behind_a_page_number_leaves_the_clause_its_bookmark() {
    // Nor is an equation, which the caret is behind like a picture.
    for before in ["乙", "∑"] {
        let pieces = [
            Piece::Text(before),
            Piece::Field(atom("PAGE", "2345", "100")),
            Piece::Text("甲"),
            Piece::Text("丁"),
        ];
        for story in [Story::Body, Story::Cell] {
            for at in 0..=4 {
                check(story, &pieces, Edit::Enter { at }, false).expect("the break");
            }
        }
    }
}

/// A page number that Enter moved to the next paragraph is a whole field
/// there: deleting it left its code behind, with nothing to show.
#[test]
fn a_page_number_moved_by_enter_is_deleted_whole() {
    let pieces = [
        Piece::Text("甲乙"),
        Piece::Field(atom("PAGE", "7", "1")),
        Piece::Text("丁"),
    ];
    for at in ["甲".len(), "甲乙".len()] {
        let mut session = Session::open(&package(Story::Body, &pieces));
        session
            .send(json!({ "type": "insert_paragraph_break", "paragraph": 3, "offset": at }))
            .unwrap();
        session.lay_out();
        let start = "甲乙".len() - at;
        let end = session.document.rendered_paragraph_len(4) - "丁".len();
        assert!(start < end, "the page number is shown");
        session
            .send(json!({ "type": "replace_range", "text": "", "start_paragraph": 4, "start_offset": start, "end_paragraph": 4, "end_offset": end }))
            .unwrap();
        let saved = session.saved().concat();
        assert!(!saved.contains("PAGE"), "{at} {saved}");
    }
}

/// A result that starts with another field, or a comment's mark, was drawn
/// behind the value worked out for the runs with no text in front of it.
#[test]
fn a_result_that_starts_without_text_is_shown_once() {
    let text = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let complex = |code: &str, result: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{result}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    let simple = |code: &str, result: &str| {
        format!(r#"<w:fldSimple w:instr=" {code} ">{result}</w:fldSimple>"#)
    };
    let number = complex("SEQ 図 \\* ARABIC", &text("1"));
    let mark = r#"<w:commentRangeStart w:id="1"/><w:r><w:commentReference w:id="1"/></w:r><w:commentRangeEnd w:id="1"/>"#;
    let results = [
        (format!("{number}{}", text("号様式")), "1号様式"),
        (number.clone(), "1"),
        (format!("{number}{number}{}", text("号")), "11号"),
        (format!("{}{number}{}", text("第"), text("号")), "第1号"),
        (
            format!("{}{}", simple("SEQ 図", &text("1")), text("号")),
            "1号",
        ),
        (format!("{mark}{}", text("古い")), "古い"),
        (format!("{}{mark}{}", text("古"), text("い")), "古い"),
        (format!("{mark}{number}{mark}{}", text("号")), "1号"),
        (
            complex("QUOTE x", &format!("{number}{}", text("号"))),
            "1号",
        ),
    ];
    let mut failures = Vec::new();
    for (result, shown) in &results {
        for code in [
            r"REF Q \h",
            r"REF Q",
            r"PAGEREF Q \h",
            "SEQ 図",
            r"STYLEREF 1",
        ] {
            for outer in [&complex as &dyn Fn(&str, &str) -> String, &simple] {
                for story in STORIES {
                    let bytes = package(story, &[Piece::Text("甲"), Piece::Text("丁")]);
                    let part = match story {
                        Story::Footnote => STORY_PARTS[1],
                        Story::Endnote => STORY_PARTS[2],
                        _ => STORY_PARTS[0],
                    };
                    let field = outer(code, result);
                    let bytes = with_part(&bytes, part, |xml| {
                        let end = r#"<w:bookmarkEnd w:id="6"/>"#;
                        assert!(xml.contains(end));
                        xml.replacen(end, &format!("{end}{field}"), 1)
                    });
                    let mut session = Session::open(&bytes);
                    let saved = session.saved();
                    session.lay_out();
                    let painted = session.painted();
                    let expected = format!("甲{shown}丁");
                    if !painted.iter().any(|line| line.trim().ends_with(&expected)) {
                        let line = painted.iter().find(|line| line.contains('甲'));
                        failures.push(format!("{story:?} {field}\n  {line:?} not {expected}"));
                    }
                    if session.saved() != saved || !saved.concat().contains(&field) {
                        failures.push(format!("{story:?} {field}: the file changed"));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures[..failures.len().min(12)].join("\n")
    );
}

/// A result in several runs, some with nothing to show, is shown as the same
/// text in one run is: once, whether the page shows what is saved or works the
/// value out.
#[test]
fn a_result_in_several_runs_is_shown_as_one_run_is() {
    let text = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let empty = "<w:r><w:rPr><w:noProof/></w:rPr></w:r>";
    let mark = r#"<w:commentRangeStart w:id="1"/><w:r><w:commentReference w:id="1"/></w:r><w:commentRangeEnd w:id="1"/>"#;
    let blanks = [
        empty,
        mark,
        r#"<w:proofErr w:type="spellStart"/>"#,
        "<w:r><w:lastRenderedPageBreak/></w:r>",
        r#"<w:bookmarkStart w:id="70" w:name="Z"/><w:bookmarkEnd w:id="70"/>"#,
        "",
    ];
    let mut results = Vec::new();
    for blank in blanks {
        let (one, two) = (text("1"), text("2"));
        results.extend([
            format!("{blank}{one}{two}"),
            format!("{one}{blank}{two}"),
            format!("{one}{two}{blank}"),
            format!("{blank}{empty}{one}{blank}{mark}{two}{blank}"),
        ]);
    }
    let mut failures = Vec::new();
    for code in [
        "PAGE",
        r"PAGE \* roman",
        "NUMPAGES",
        "SECTIONPAGES",
        "SECTION",
        r#"DATE \@ "yyyy""#,
        r#"TIME \@ "HH""#,
        r"REF Q \h",
        r"REF Q \r \h",
        r"PAGEREF Q \h",
        r"NOTEREF N \h",
        r"SEQ 図 \* ARABIC",
        "STYLEREF 1",
        "TITLE",
        "DOCPROPERTY Client",
        r#"QUOTE "x""#,
        "= 3 + 4",
        "MERGEFIELD Name",
        r#"HYPERLINK "https://example.com/""#,
        "ADDIN x",
    ] {
        for is_simple in [false, true] {
            let field = |result: &str| match is_simple {
                true => format!(
                    r#"<w:fldSimple w:instr=" {} ">{result}</w:fldSimple>"#,
                    code.replace('"', "&quot;")
                ),
                false => format!(
                    r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{result}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
                ),
            };
            for story in PAINTED {
                let shown = |result: &str| story.painted(&field(result));
                let expected = shown(&text("12"));
                for result in &results {
                    let painted = shown(result);
                    if painted != expected {
                        failures.push(format!(
                            "{code} simple={is_simple} {story:?} {result}\n  {painted:?}, not {expected:?}"
                        ));
                    }
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// A place where the page paints a field.
#[derive(Clone, Copy, Debug)]
enum Painted {
    Story(Story),
    Header,
    Footer,
}

const PAINTED: [Painted; 7] = [
    Painted::Story(Story::Body),
    Painted::Story(Story::Cell),
    Painted::Story(Story::TextBox),
    Painted::Story(Story::Footnote),
    Painted::Story(Story::Endnote),
    Painted::Header,
    Painted::Footer,
];

impl Painted {
    /// The line with `field` between 甲 and 丁, as the page paints it.
    fn painted(self, field: &str) -> String {
        let is_own = |line: &String| line.contains('甲') && line.contains('丁');
        let lines = match self {
            Self::Story(story) => {
                let bytes = package(story, &[Piece::Text("甲"), Piece::Text("丁")]);
                let part = match story {
                    Story::Footnote => STORY_PARTS[1],
                    Story::Endnote => STORY_PARTS[2],
                    _ => STORY_PARTS[0],
                };
                let bytes = with_part(&bytes, part, |xml| {
                    let end = r#"<w:bookmarkEnd w:id="6"/>"#;
                    xml.replacen(end, &format!("{end}{field}"), 1)
                });
                Session::open(&bytes).painted()
            }
            Self::Header | Self::Footer => {
                let is_header = matches!(self, Self::Header);
                let (name, root) = if is_header {
                    ("header", "hdr")
                } else {
                    ("footer", "ftr")
                };
                let story = format!(
                    "<w:{root} {NS}><w:p><w:r><w:t>甲</w:t></w:r>{field}<w:r><w:t>丁</w:t></w:r></w:p></w:{root}>"
                );
                let bytes = package(Story::Body, &[Piece::Text("本文")]);
                let bytes = with_part(&bytes, "[Content_Types].xml", |xml| {
                    let part = format!(
                        r#"<Override PartName="/word/{name}1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{name}+xml"/></Types>"#
                    );
                    xml.replace("</Types>", &part)
                });
                let bytes = with_part(&bytes, "word/_rels/document.xml.rels", |xml| {
                    let relation = format!(
                        r#"<Relationship Id="rId8" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{name}" Target="{name}1.xml"/></Relationships>"#
                    );
                    xml.replace("</Relationships>", &relation)
                });
                let bytes = with_part(&bytes, STORY_PARTS[0], |xml| {
                    let reference =
                        format!(r#"<w:sectPr><w:{name}Reference w:type="default" r:id="rId8"/>"#);
                    xml.replacen("<w:sectPr>", &reference, 1)
                });
                let mut archive =
                    zip::ZipWriter::new_append(std::io::Cursor::new(bytes)).expect("package");
                archive
                    .start_file(
                        format!("word/{name}1.xml"),
                        zip::write::SimpleFileOptions::default(),
                    )
                    .expect("part");
                archive.write_all(story.as_bytes()).expect("content");
                let bytes = archive.finish().expect("package").into_inner();
                let mut session = Session::open(&bytes);
                let role = if is_header {
                    HeaderFooterRole::Header
                } else {
                    HeaderFooterRole::Footer
                };
                let body =
                    (session.document).header_footer_body(role, HeaderFooterVariant::Default);
                assert!(body.is_some());
                let (header, footer) = if is_header {
                    (body, None)
                } else {
                    (None, body)
                };
                session.renderer.set_auxiliary_story_capture_enabled(true);
                (session.renderer).set_header_footer_bodies(header, footer, None, None, None, None);
                session.lay_out();
                (session.renderer.auxiliary_story_debug_lines().iter())
                    .map(|entry| entry.line.text.clone())
                    .collect()
            }
        };
        let line = lines.iter().find(|line| is_own(line));
        line.unwrap_or_else(|| panic!("{self:?} {field} is not in {lines:?}"))
            .clone()
    }
}

fn with_part(bytes: &[u8], name: &str, edit: impl Fn(&str) -> String) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("archive");
    let mut written = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut part = archive.by_index(index).expect("part");
        let path = part.name().expect("name").to_string();
        let mut content = Vec::new();
        part.read_to_end(&mut content).expect("content");
        if path == name {
            content = edit(std::str::from_utf8(&content).expect("text")).into_bytes();
        }
        written
            .start_file(path, zip::write::SimpleFileOptions::default())
            .expect("part");
        written.write_all(&content).expect("content");
    }
    written.finish().expect("package").into_inner()
}

/// Recording one of these writes the document anew. Caret offsets still
/// count what the pages show, and an edit still passes what they leave out.
#[test]
fn an_edit_that_writes_the_document_anew_keeps_what_the_pages_show() {
    let pieces = [
        Piece::Text("甲"),
        Piece::Field(atom("PAGE", "12", "100")),
        Piece::Text("丁"),
    ];
    let mut session = Session::open(&package(Story::Body, &pieces));
    // What the renderer says it leaves out.
    let left_out = session.document.left_out_of_layout();
    session
        .send(json!({ "type": "start_change_tracking", "author": "甲" }))
        .unwrap();
    let shown = |document: &WordDocument| {
        (0..document.paragraph_count())
            .find(|&index| document.rendered_paragraph_text(index).ends_with('丁'))
            .map(|index| document.rendered_paragraph_len(index))
            .expect("the paragraph")
    };
    let before = shown(&session.document);
    assert!(before > "甲丁".len(), "the page number counts");
    let insert = json!({ "type": "insert_table", "after_paragraph": 0, "rows": 2, "columns": 2 });
    session.send(insert).unwrap();
    assert_eq!(shown(&session.document), before);
    session.history(true);
    assert_eq!(shown(&session.document), before);
    session.history(false);
    assert_eq!(shown(&session.document), before);
    left_out.set(true, false);
    assert!(session.document.left_out_of_layout().hidden_text());
}

/// A field put in by its code writes the document anew. Undone and saved
/// before the pages are laid out again, a page number is the one they showed.
#[test]
fn an_undone_field_leaves_the_page_numbers_as_shown() {
    let pieces = [
        Piece::Text("甲"),
        Piece::Field(atom("PAGE", "12", "100")),
        Piece::Text("丁"),
    ];
    let saved = |session: &Session| {
        let bytes = session.document.export_docx_with_layout(&[], &[]);
        story_parts(bytes.expect("export"))
    };
    for record in [false, true] {
        let mut session = Session::open(&package(Story::Body, &pieces));
        if record {
            session
                .send(json!({ "type": "start_change_tracking", "author": "甲" }))
                .unwrap();
        }
        session.selection = Some(SelectionRange::collapsed(TextPosition::new(0, 0)));
        let before = saved(&session);
        assert!(before[0].contains("<w:t>100</w:t>"), "{before:?}");
        let insert = FieldCommand::insert("AUTHOR".into(), FieldEnvironment::default());
        session.execute_command(Box::new(insert), false).unwrap();
        let after = saved(&session);
        assert_ne!(after, before);
        let mut ctx = CommandContext::new(&mut session.document, &mut session.selection);
        assert!(session.executor.undo(&mut ctx).unwrap());
        assert_eq!(saved(&session), before, "undone, recorded: {record}");
        let mut ctx = CommandContext::new(&mut session.document, &mut session.selection);
        assert!(session.executor.redo(&mut ctx).unwrap());
        assert_eq!(saved(&session), after, "redone, recorded: {record}");
    }
}
