//! The 参考資料 tab's commands on a document Japanese Word wrote: its style
//! ids are `1`, `a3`, …, not the English names.

use std::io::Write;

use jade_docx_editor::commands::Command;
use jade_docx_editor::fields::{FieldCommand, FieldEnvironment, FieldScope, PageLabel};
use jade_docx_editor::word::{CellLayout, WordSession};
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
use jade_selection::{SelectionRange, TextPosition};

mod common;

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

/// Styles as Japanese Word names them: the ones every document has.
const HEADING: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="a"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="1"><w:name w:val="heading 1"/><w:basedOn w:val="a"/><w:next w:val="a"/><w:pPr><w:keepNext/><w:numPr><w:numId w:val="1"/></w:numPr><w:outlineLvl w:val="0"/></w:pPr></w:style>"#;

const NUMBERING: &str = r#"<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:pStyle w:val="1"/><w:lvlText w:val="第%1章"/><w:lvlJc w:val="left"/></w:lvl><w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="(%2)"/><w:lvlJc w:val="left"/></w:lvl><w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="aiueoFullWidth"/><w:lvlText w:val="%3．"/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;

fn package(body: &str, styles: &str) -> Vec<u8> {
    let content = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let relation = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let mut cursor = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut cursor);
    for (name, text) in [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="{content}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="{content}.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="{content}.numbering+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{relation}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{relation}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="{relation}/numbering" Target="numbering.xml"/></Relationships>"#
            ),
        ),
        (
            "word/styles.xml",
            format!("<w:styles {W}>{HEADING}{styles}</w:styles>"),
        ),
        (
            "word/numbering.xml",
            format!("<w:numbering {W}>{NUMBERING}</w:numbering>"),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {W}><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1985" w:right="1701" w:bottom="1701" w:left="1701" w:header="851" w:footer="992" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            ),
        ),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    cursor.into_inner()
}

fn heading(text: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#)
}

fn plain(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn listed(level: u32, content: &str) -> String {
    format!(
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="1"/></w:numPr></w:pPr>{content}</w:p>"#
    )
}

fn field(code: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>?</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
    )
}

const PAGE_BREAK: &str = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;

/// A session whose pages end at the document's page breaks.
struct Editor(common::Session);

impl Editor {
    fn open(body: &str, styles: &str) -> Self {
        Self(common::Session::new(common::load(&package(body, styles))))
    }

    fn select(&mut self, (from, start): (usize, usize), (to, end): (usize, usize)) {
        self.0.selection = Some(SelectionRange {
            anchor: TextPosition::new(from, start),
            focus: TextPosition::new(to, end),
        });
    }

    fn caret(&mut self, paragraph: usize, offset: usize) {
        self.select((paragraph, offset), (paragraph, offset));
    }

    /// F9 with everything selected.
    fn update_fields(&mut self) {
        let environment = FieldEnvironment {
            page_count: self.page_count(),
            paragraph_pages: (0..self.0.document.paragraph_count())
                .filter_map(|paragraph| Some((paragraph, self.paragraph_page(paragraph)?)))
                .collect(),
            japanese: true,
            ..FieldEnvironment::default()
        };
        self.0.run(Box::new(FieldCommand::update(
            FieldScope::Document,
            environment,
        )));
    }

    /// The saved body's paragraphs as style id and text, tabs as `→`.
    fn saved(&self) -> Vec<(String, String)> {
        paragraphs(&self.0.xml())
    }

    fn saved_text(&self, paragraph: usize) -> String {
        self.saved()[paragraph].1.clone()
    }

    fn part(&self, name: &str) -> String {
        common::part(&self.0.document.export_docx().unwrap(), name)
    }

    /// The style ids the saved body names that the saved styles lack.
    fn undefined_styles(&self) -> Vec<String> {
        let styles = self.part("word/styles.xml");
        let xml = self.0.xml();
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        parsed
            .descendants()
            .filter(|node| matches!(node.tag_name().name(), "pStyle" | "rStyle"))
            .filter_map(|node| {
                node.attributes()
                    .find(|attribute| attribute.name() == "val")
                    .map(|attribute| attribute.value().to_string())
            })
            .filter(|id| !styles.contains(&format!(r#"w:styleId="{id}""#)))
            .collect()
    }
}

fn paragraphs(xml: &str) -> Vec<(String, String)> {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    parsed
        .descendants()
        .filter(|node| node.tag_name().name() == "p")
        .map(|paragraph| {
            let style = paragraph
                .descendants()
                .find(|node| node.tag_name().name() == "pStyle")
                .and_then(|node| node.attributes().next())
                .map_or(String::new(), |attribute| attribute.value().to_string());
            let text = paragraph
                .descendants()
                // A run with an instruction in it can hold the instruction's tab.
                .filter(|node| {
                    node.parent().is_some_and(|parent| {
                        parent.tag_name().name() == "r"
                            && !parent
                                .children()
                                .any(|child| child.tag_name().name() == "instrText")
                    })
                })
                .filter_map(|node| match node.tag_name().name() {
                    "t" => node.text(),
                    "tab" => Some("→"),
                    _ => None,
                })
                .collect();
            (style, text)
        })
        .collect()
}

impl WordSession for Editor {
    fn word_document(&self) -> &WordDocument {
        &self.0.document
    }
    fn selection_range(&self) -> Option<SelectionRange> {
        self.0.selection
    }
    fn set_selection_range(&mut self, range: Option<SelectionRange>) {
        self.0.selection = range;
    }
    fn apply_command(&mut self, command: HeadlessCommand, keep: bool) -> Result<(), String> {
        self.apply_commands(vec![command], keep)
    }
    fn apply_commands(
        &mut self,
        commands: Vec<HeadlessCommand>,
        _keep: bool,
    ) -> Result<(), String> {
        jade_docx_editor::headless_api::apply_headless_commands_to_document(
            &mut self.0.document,
            &HeadlessEditRequest { commands },
        )
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
    }
    fn execute_command(&mut self, command: Box<dyn Command>, keep: bool) -> Result<(), String> {
        let before = self.0.selection;
        self.0.try_run(command)?;
        if keep {
            self.0.selection = before;
        }
        Ok(())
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
        Err("no tables in this session".into())
    }
    fn page_count(&self) -> Option<usize> {
        self.paragraph_page(self.0.document.paragraph_count().checked_sub(1)?)
    }
    fn paragraph_page(&self, paragraph: usize) -> Option<usize> {
        let breaks = (0..paragraph)
            .filter_map(|index| self.0.document.paragraph(index))
            .flat_map(|paragraph| paragraph.runs.iter())
            .filter(|run| run.text.contains('\u{c}'))
            .count();
        Some(breaks + 1)
    }
    fn page_label(&self, page: usize) -> Option<PageLabel> {
        Some(PageLabel {
            text: page.to_string(),
            value: page,
        })
    }
    fn has_page_labels(&self) -> bool {
        true
    }
}

#[test]
fn updating_a_chapter_number_gives_the_headings_number() {
    let body = [
        heading("総則"),
        heading("秘密保持"),
        format!(
            "<w:p>{}{}{}</w:p>",
            field(r"STYLEREF 1 \s"),
            r#"<w:r><w:t>-</w:t></w:r>"#,
            field(r"SEQ 図 \s 1 \* ARABIC"),
        ),
        format!("<w:p>{}</w:p>", field(r"STYLEREF 1 \n")),
        format!("<w:p>{}</w:p>", field(r"STYLEREF 1 \n \t")),
        format!("<w:p>{}</w:p>", field("STYLEREF 1")),
    ]
    .concat();
    let mut editor = Editor::open(&body, "");
    editor.update_fields();
    let texts: Vec<String> = editor.saved().into_iter().map(|(_, text)| text).collect();
    assert_eq!(texts[2..], ["2-1", "第2章", "2", "秘密保持"]);
}

#[test]
fn updating_a_reference_to_a_numbered_paragraph_gives_its_number() {
    let marked = r#"<w:bookmarkStart w:id="7" w:name="Item"/><w:r><w:t>対象</w:t></w:r><w:bookmarkEnd w:id="7"/>"#;
    let reference = |switches: &str| field(&format!("REF Item {switches}"));
    let body = [
        heading("総則"),
        listed(1, "<w:r><w:t>甲</w:t></w:r>"),
        listed(1, "<w:r><w:t>乙</w:t></w:r>"),
        listed(2, marked),
        listed(2, &reference(r"\r")),
        listed(1, &reference(r"\r")),
        format!("<w:p>{}</w:p>", reference(r"\r \h")),
        format!("<w:p>{}</w:p>", reference(r"\n \h")),
        format!("<w:p>{}</w:p>", reference(r"\w \h")),
        format!("<w:p>{}</w:p>", reference(r"\w \t")),
        format!("<w:p>{}</w:p>", reference(r"\n \p")),
        plain("後"),
    ]
    .concat();
    let mut editor = Editor::open(&body, "");
    editor.update_fields();
    let texts: Vec<String> = editor.saved().into_iter().map(|(_, text)| text).collect();
    assert_eq!(
        texts[4..11],
        [
            "ア",
            "(2)ア",
            "第1章(2)ア",
            "ア",
            "第1章(2)ア",
            "12ア",
            "ア 上"
        ]
    );
}

#[test]
fn one_update_renumbers_a_caption_and_the_reference_above_it() {
    let caption = format!(
        r#"<w:p><w:bookmarkStart w:id="7" w:name="_Ref1"/><w:r><w:t xml:space="preserve">図 </w:t></w:r>{}<w:bookmarkEnd w:id="7"/></w:p>"#,
        field(r"SEQ 図 \* ARABIC")
    );
    let body = [
        format!("<w:p>{}</w:p>", field(r"REF _Ref1 \h")),
        format!("<w:p>{}</w:p>", field(r"SEQ 図 \* ARABIC")),
        caption,
    ]
    .concat();
    let mut editor = Editor::open(&body, "");
    editor.update_fields();
    let texts: Vec<String> = editor.saved().into_iter().map(|(_, text)| text).collect();
    assert_eq!(texts, ["図 2", "1", "図 2"]);
}

/// What a paragraph shows: its fields' results and its text.
fn shown(document: &WordDocument, paragraph: usize) -> String {
    let paragraph = document.paragraph(paragraph).unwrap();
    paragraph
        .runs
        .iter()
        .map(|run| run.cached_display_text())
        .collect()
}

#[test]
fn a_saved_number_with_its_chapter_is_shown_as_saved() {
    let saved = |switch: &str, result: &str| {
        format!(
            "<w:p>{}</w:p>",
            field(&format!("REF Item {switch}")).replace("<w:t>?", &format!("<w:t>{result}"))
        )
    };
    let body = [
        heading("総則"),
        listed(1, "<w:r><w:t>甲</w:t></w:r>"),
        listed(
            1,
            r#"<w:bookmarkStart w:id="7" w:name="Item"/><w:r><w:t>乙</w:t></w:r><w:bookmarkEnd w:id="7"/>"#,
        ),
        saved(r"\w", "第1章(2)"),
        saved(r"\r", "第1章(2)"),
        saved(r"\n", "(9)"),
    ]
    .concat();
    let editor = Editor::open(&body, "");
    let texts: Vec<String> = (3..6)
        .map(|paragraph| shown(&editor.0.document, paragraph))
        .collect();
    // Wrong as it is, until the fields are updated.
    assert_eq!(texts, ["第1章(2)", "第1章(2)", "(9)"]);
}

const REFERENCE_STYLES: &str = r#"<w:style w:type="paragraph" w:styleId="a3"><w:name w:val="caption"/><w:basedOn w:val="a"/></w:style><w:style w:type="paragraph" w:styleId="10"><w:name w:val="index 1"/><w:basedOn w:val="a"/></w:style><w:style w:type="paragraph" w:styleId="20"><w:name w:val="index 2"/><w:basedOn w:val="a"/></w:style><w:style w:type="paragraph" w:styleId="a5"><w:name w:val="index heading"/><w:basedOn w:val="a"/></w:style><w:style w:type="paragraph" w:styleId="aa"><w:name w:val="table of authorities"/><w:basedOn w:val="a"/></w:style><w:style w:type="paragraph" w:styleId="ab"><w:name w:val="toa heading"/><w:basedOn w:val="a"/></w:style><w:style w:type="paragraph" w:styleId="ac"><w:name w:val="Bibliography"/><w:basedOn w:val="a"/></w:style>"#;

fn source(tag: &str, author: &str) -> jade_docx_editor::word_document::CitationSourceInfo {
    jade_docx_editor::word_document::CitationSourceInfo {
        tag: tag.into(),
        source_type: "Book".into(),
        author: author.into(),
        title: "契約法".into(),
        year: "2020".into(),
        publisher: None,
        url: None,
    }
}

/// The text of the paragraphs a field's result is in, and those before it.
fn result_of<'a>(xml: &'a str, name: &str) -> (&'a str, &'a str) {
    let code = xml.find(&format!("> {name}")).expect("the field");
    let begin = xml[..code].rfind(r#"w:fldCharType="begin""#).unwrap();
    let end = begin + xml[begin..].find(r#"w:fldCharType="end""#).unwrap();
    (&xml[..begin], &xml[begin..end])
}

#[test]
fn a_bibliography_keeps_its_heading_out_of_the_field() {
    use jade_docx_editor::word::references::citations::WordCitations;
    let mut editor = Editor::open(&[plain("本文"), plain("後")].concat(), REFERENCE_STYLES);
    editor
        .0
        .document
        .add_citation_source_entry(source("Yam20", "山田 太郎"))
        .unwrap();
    editor.caret(0, 0);
    editor.insert_bibliography(Some("参考文献")).unwrap();
    let xml = editor.0.xml();
    let (before, result) = result_of(&xml, "BIBLIOGRAPHY");
    assert!(before.contains("参考文献"), "{xml}");
    assert!(!result.contains("参考文献"), "{xml}");
    let saved = editor.saved();
    assert_eq!(saved[1], ("1".to_string(), "参考文献".to_string()));
    assert_eq!(saved[2].0, "ac");
    assert!(saved[2].1.starts_with("山田 太郎"), "{saved:?}");
    assert_eq!(saved[3].1, "後");
    assert_eq!(editor.undefined_styles(), Vec::<String>::new());

    editor.update_fields();
    assert_eq!(editor.saved(), saved);
    editor.0.undo();
    editor.0.undo();
    assert_eq!(editor.saved().len(), 2);
}

fn entry(term: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {term} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
    )
}

fn marked_body() -> String {
    [
        format!(
            "<w:p><w:r><w:t>一</w:t></w:r>{}</w:p>",
            entry(r#"XE "契約:解除" \y "けいやく:かいじょ""#)
        ),
        PAGE_BREAK.to_string(),
        format!(
            "<w:p><w:r><w:t>二</w:t></w:r>{}{}</w:p>",
            entry(r#"XE "契約" \y "けいやく""#),
            entry(r#"XE "秘密" \y "ひみつ" \t "→ 契約""#)
        ),
        format!(
            "<w:p><w:r><w:t>三</w:t></w:r>{}</w:p>",
            entry(r#"TA \l "民法" \s "民法" \c 2"#)
        ),
        plain("末尾"),
    ]
    .concat()
}

fn pair(style: &str, text: &str) -> (String, String) {
    (style.to_string(), text.to_string())
}

#[test]
fn an_index_takes_the_documents_styles_and_an_update_keeps_them() {
    use jade_docx_editor::word::references::index::{IndexDialog, WordIndex};
    let mut editor = Editor::open(&marked_body(), REFERENCE_STYLES);
    editor.caret(4, 6);
    editor
        .insert_index(&IndexDialog {
            columns: 1,
            ..IndexDialog::default()
        })
        .unwrap();
    let index = [
        pair("a5", "か"),
        pair("10", "契約, 2"),
        pair("20", "解除, 1"),
        pair("a5", "は"),
        pair("10", "秘密 → 契約"),
    ];
    assert_eq!(editor.saved()[5..], index);
    assert_eq!(editor.undefined_styles(), Vec::<String>::new());
    editor.update_fields();
    assert_eq!(editor.saved()[5..], index);

    // The styles set the lines; nothing repeats them directly.
    let xml = editor.0.xml();
    let (_, result) = result_of(&xml, "INDEX");
    assert!(!result.contains("<w:ind"), "{result}");
    assert!(!result.contains("<w:b/>"), "{result}");
}

#[test]
fn updating_an_index_word_wrote_follows_its_switches() {
    let index = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="10"/></w:pPr>{}</w:p>"#,
        field(r#"INDEX \e " … " \h " A " \l "・" \z "1041""#)
    );
    let mut editor = Editor::open(
        &[
            marked_body(),
            PAGE_BREAK.to_string(),
            format!("<w:p>{}</w:p>", entry(r#"XE "契約""#)),
            format!("<w:p>{}</w:p>", entry(r#"XE "別" \f "x""#)),
            index,
        ]
        .concat(),
        REFERENCE_STYLES,
    );
    editor.update_fields();
    assert_eq!(
        editor.saved()[8..],
        [
            pair("a5", " か "),
            pair("10", "契約 … 2・3"),
            pair("20", "解除 … 1"),
            pair("a5", " は "),
            pair("10", "秘密 → 契約"),
        ]
    );
}

#[test]
fn updating_a_table_of_authorities_keeps_its_heading() {
    use jade_docx_editor::word::references::index::{AuthoritiesDialog, WordIndex};
    let mut editor = Editor::open(&marked_body(), "");
    editor.caret(4, 6);
    editor
        .insert_table_of_authorities(&AuthoritiesDialog::default())
        .unwrap();
    let inserted = editor.saved();
    assert_eq!(inserted[5].1, "法令");
    assert_eq!(inserted[6].1, "民法→2");
    assert_eq!(editor.undefined_styles(), Vec::<String>::new());
    editor.update_fields();
    assert_eq!(editor.saved(), inserted);
}

const TABLE: &str = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>品名</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;

#[test]
fn captions_use_the_documents_style_and_renumber_the_saved_ones() {
    use jade_docx_editor::word::references::captions::WordCaptions;
    for (styles, own) in [(REFERENCE_STYLES, Some("a3")), ("", None)] {
        let body = [plain("一"), TABLE.to_string(), plain("二")].concat();
        let mut editor = Editor::open(&body, styles);
        let mut dialog = editor.caption_dialog(&[]);
        dialog.label = "図".to_string();
        editor.insert_caption(&dialog, 2, "後").unwrap();
        editor.insert_caption(&dialog, 0, "前").unwrap();
        let saved = editor.saved();
        let style = saved[1].0.clone();
        assert_eq!(saved[1].1, "図 1 前");
        assert_eq!(saved[4], (style.clone(), "図 2 後".to_string()));
        assert!(own.is_none_or(|own| own == style), "{style}");
        assert_eq!(editor.undefined_styles(), Vec::<String>::new());
        let xml = editor.0.xml();
        assert!(!xml.contains("w:color") && !xml.contains("w:jc"), "{xml}");
        editor.0.undo();
        assert_eq!(editor.saved()[3].1, "図 1 後");
    }
}

#[test]
fn a_caption_from_inside_a_table_goes_beside_the_table() {
    use jade_docx_editor::word::references::captions::WordCaptions;
    let body = [plain("一"), TABLE.to_string(), plain("二")].concat();
    let mut editor = Editor::open(&body, REFERENCE_STYLES);
    let mut dialog = editor.caption_dialog(&[]);
    dialog.label = "表".to_string();
    editor.insert_caption(&dialog, 1, "下").unwrap();
    dialog.above = true;
    editor.insert_caption(&dialog, 1, "上").unwrap();
    let texts: Vec<String> = editor.saved().into_iter().map(|(_, text)| text).collect();
    assert_eq!(texts, ["一", "表 1 上", "品名", "表 2 下", "二"]);
    let xml = editor.0.xml();
    assert_eq!(xml.matches("<w:keepNext/>").count(), 1, "{xml}");
    let table = xml.find("<w:tbl>").unwrap();
    assert!(xml.find("<w:keepNext/>").unwrap() < table);
    assert!(xml.find("> 上<").unwrap() < table);
}

#[test]
fn a_caption_takes_its_chapters_number() {
    use jade_docx_editor::word::references::captions::WordCaptions;
    let body = [heading("総則"), heading("秘密保持"), plain("本文")].concat();
    let mut editor = Editor::open(&body, REFERENCE_STYLES);
    let mut dialog = editor.caption_dialog(&[]);
    dialog.label = "図".to_string();
    dialog.chapter = true;
    assert_eq!(editor.caption_preview(&dialog, 2), "図 2-1");
    editor.insert_caption(&dialog, 2, "").unwrap();
    assert_eq!(editor.saved_text(3), "図 2-1");
    editor.update_fields();
    assert_eq!(editor.saved_text(3), "図 2-1");
}

#[test]
fn a_new_caption_renumbers_the_ones_word_wrote() {
    use jade_docx_editor::word::references::captions::WordCaptions;
    let saved = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">図 </w:t></w:r>{}<w:r><w:t xml:space="preserve"> 既存</w:t></w:r></w:p>"#,
        field(r"SEQ 図 \* ARABIC").replace("<w:t>?", "<w:t>1")
    );
    let mut editor = Editor::open(&[plain("一"), saved].concat(), REFERENCE_STYLES);
    let mut dialog = editor.caption_dialog(&[]);
    dialog.label = "図".to_string();
    editor.insert_caption(&dialog, 0, "新規").unwrap();
    assert_eq!(editor.saved_text(1), "図 1 新規");
    assert_eq!(editor.saved_text(2), "図 2 既存");
    let xml = editor.0.xml();
    assert_eq!(xml.matches(r#"w:fldCharType="begin""#).count(), 1, "{xml}");
}

const NOTE_STYLES: &str = r#"<w:style w:type="paragraph" w:styleId="a6"><w:name w:val="footnote text"/><w:basedOn w:val="a"/></w:style><w:style w:type="character" w:styleId="a8"><w:name w:val="footnote reference"/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="a7"><w:name w:val="endnote text"/><w:basedOn w:val="a"/></w:style><w:style w:type="character" w:styleId="a9"><w:name w:val="endnote reference"/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style>"#;

fn note(editor: &mut Editor, footnote: bool, text: &str) {
    use jade_docx_editor::commands::insert_endnote::InsertEndnoteCommand;
    use jade_docx_editor::commands::insert_footnote::InsertFootnoteCommand;
    let range = editor.0.selection.unwrap();
    editor.0.run(if footnote {
        Box::new(InsertFootnoteCommand::new(range, text.to_string()))
    } else {
        Box::new(InsertEndnoteCommand::new(range, text.to_string()))
    });
}

#[test]
fn a_note_goes_after_the_selected_text() {
    for footnote in [true, false] {
        for backwards in [false, true] {
            let mut editor = Editor::open(&plain("本契約の目的"), NOTE_STYLES);
            let (from, to) = ((0, 3), (0, 9));
            if backwards {
                editor.select(to, from);
            } else {
                editor.select(from, to);
            }
            note(&mut editor, footnote, "注");
            let xml = editor.0.xml();
            let mark = xml
                .find(if footnote {
                    "footnoteReference w"
                } else {
                    "endnoteReference w"
                })
                .unwrap();
            assert!(xml.find("本契約").unwrap() < mark, "{xml}");
            assert!(mark < xml.find("の目的").unwrap(), "{xml}");
            editor.0.undo();
            assert_eq!(editor.saved_text(0), "本契約の目的");
        }
    }
}

#[test]
fn a_converted_note_takes_the_other_kinds_styles() {
    use jade_docx_editor::word::references::notes::{NoteConversion, WordNotes};
    let mut editor = Editor::open(&plain("本契約"), NOTE_STYLES);
    editor.caret(0, 9);
    note(&mut editor, true, "注");
    let before = editor.0.xml();
    editor
        .convert_all_notes(NoteConversion::FootnotesToEndnotes)
        .unwrap();
    let notes = editor.part("word/endnotes.xml");
    assert!(notes.contains(r#"<w:pStyle w:val="a7"/>"#), "{notes}");
    assert!(notes.contains(r#"<w:rStyle w:val="a9"/>"#), "{notes}");
    assert!(
        !notes.contains(r#""a6""#) && !notes.contains(r#""a8""#),
        "{notes}"
    );
    let xml = editor.0.xml();
    assert!(xml.contains(r#"<w:rStyle w:val="a9"/>"#), "{xml}");
    assert!(!xml.contains(r#""a8""#), "{xml}");
    editor
        .convert_all_notes(NoteConversion::EndnotesToFootnotes)
        .unwrap();
    assert_eq!(editor.0.xml().replace(r#"w:id="3""#, r#"w:id="2""#), before);
}

#[test]
fn the_separator_of_the_first_note_can_be_emptied_at_once() {
    use jade_docx_editor::word::references::notes::WordNotes;
    use jade_docx_editor::word::NoteKind;
    let mut editor = Editor::open(&plain("本契約"), NOTE_STYLES);
    editor.caret(0, 9);
    note(&mut editor, true, "注");
    let mut dialog = editor.note_dialog(NoteKind::Footnote);
    dialog.separator = false;
    editor.apply_note_dialog(&dialog).unwrap();
    let notes = editor.part("word/footnotes.xml");
    assert!(!notes.contains("<w:separator/>"), "{notes}");
    assert!(notes.contains("<w:continuationSeparator/>"), "{notes}");
    dialog.separator = true;
    editor.apply_note_dialog(&dialog).unwrap();
    assert!(editor.part("word/footnotes.xml").contains("<w:separator/>"));
}

#[test]
fn cross_references_offer_what_words_dialog_does() {
    use jade_docx_editor::word::references::crossref::{ReferenceText, WordCrossReferences};
    use jade_docx_editor::word_document::CrossReferenceTargetType as Type;
    let caption = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="a3"/></w:pPr><w:r><w:t xml:space="preserve">図 </w:t></w:r>{}<w:r><w:t xml:space="preserve"> 配置</w:t></w:r></w:p>"#,
        field(r"SEQ 図 \* ARABIC").replace("<w:t>?", "<w:t>1")
    );
    for (kind, text, shown, code) in [
        (Type::Caption, ReferenceText::Text, "図 1 配置", r" \h "),
        (Type::Caption, ReferenceText::Number, "図 1", r" \h "),
        (Type::Caption, ReferenceText::CaptionText, " 配置", r" \h "),
        (Type::Caption, ReferenceText::Page, "2", r" \h "),
        (Type::Caption, ReferenceText::Position, "下", r" \p \h "),
        (
            Type::Heading,
            ReferenceText::ParagraphNumber,
            "第2章",
            r" \r \h ",
        ),
        (
            Type::Heading,
            ReferenceText::FullParagraphNumber,
            "第2章",
            r" \w \h ",
        ),
        (Type::Heading, ReferenceText::Page, "2", r" \h "),
    ] {
        let body = [
            heading("総則"),
            plain("参照"),
            PAGE_BREAK.to_string(),
            heading("秘密保持"),
            caption.clone(),
        ]
        .concat();
        let mut editor = Editor::open(&body, REFERENCE_STYLES);
        let target = editor
            .0
            .document
            .cross_reference_targets()
            .into_iter()
            .rfind(|target| target.target_type == kind)
            .unwrap();
        // The field goes after the selected text.
        editor.select((1, 0), (1, 6));
        editor.insert_cross_reference(&target, text, true).unwrap();
        let expected = format!("参照{shown}");
        if text != ReferenceText::Position {
            assert_eq!(editor.saved_text(1), expected, "{kind:?} {text:?}");
        }
        assert!(editor.0.xml().contains(code), "{}", editor.0.xml());
        editor.update_fields();
        assert_eq!(editor.saved_text(1), expected, "{kind:?} {text:?}, updated");
        editor.0.undo();
        editor.0.undo();
        assert_eq!(editor.saved_text(1), "参照");
    }
}

#[test]
fn a_reference_to_a_bookmark_that_marks_nothing_keeps_its_result() {
    let emptied = r#"<w:bookmarkStart w:id="7" w:name="_Ref1"/><w:bookmarkEnd w:id="7"/>"#;
    let body = [
        format!("<w:p>{}</w:p>", field(r"REF _Ref1 \h")),
        format!("<w:p>{}</w:p>", field(r"PAGEREF _Ref1 \h")),
        format!("<w:p>{emptied}<w:r><w:t>後</w:t></w:r></w:p>"),
        format!("<w:p>{}</w:p>", field(r"REF _Gone \h")),
        format!("<w:p>{}</w:p>", field(r"PAGEREF _Gone \h")),
        format!(
            r#"<w:p>{}<w:r><w:t>後</w:t></w:r></w:p>"#,
            emptied.replace("_Ref1", "Named").replace('7', "8")
        ),
        format!("<w:p>{}</w:p>", field(r"REF Named \h")),
    ]
    .concat();
    let mut editor = Editor::open(&body, "");
    editor.update_fields();
    assert_eq!(editor.saved_text(6), "?");
    assert_eq!(editor.saved_text(0), "?");
    assert_eq!(editor.saved_text(1), "?");
    // Only a bookmark that is not there is an error.
    assert_eq!(editor.saved_text(3), "エラー! 参照元が見つかりません。");
    assert_eq!(
        editor.saved_text(4),
        "エラー! ブックマークが定義されていません。"
    );
}

/// The commands of the editor, each an undo step of the session.
fn send(editor: &mut Editor, commands: serde_json::Value) {
    let request = serde_json::from_value(serde_json::json!({ "commands": commands })).unwrap();
    let session = &mut editor.0;
    session.selection =
        jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document(
            &mut session.document,
            &mut session.executor,
            session.selection,
            &request,
        )
        .unwrap();
}

/// A clause that a wrong number would name must not be what a reference to a
/// deleted clause shows, whichever way the clause went.
#[test]
fn a_reference_to_a_deleted_clause_is_an_error() {
    let clause = |id: u32, text: &str| {
        listed(
            0,
            &format!(
                r#"<w:bookmarkStart w:id="{id}" w:name="_Ref{id}"/><w:r><w:t>{text}</w:t></w:r><w:bookmarkEnd w:id="{id}"/>"#
            ),
        )
    };
    let body = [
        clause(1, "目的"),
        clause(2, "秘密保持"),
        clause(3, "損害賠償"),
        format!("<w:p>{}</w:p>", field(r"REF _Ref2 \r \h")),
        format!("<w:p>{}</w:p>", field(r"REF _Ref2 \h")),
        format!("<w:p>{}</w:p>", field(r"PAGEREF _Ref2 \h")),
        format!("<w:p>{}</w:p>", field(r"REF _Ref3 \r \h")),
    ]
    .concat();
    let replace = |from: (usize, usize), to: (usize, usize), text: &str| {
        serde_json::json!([{
            "type": "replace_range", "start_paragraph": from.0, "start_offset": from.1,
            "end_paragraph": to.0, "end_offset": to.1, "text": text,
        }])
    };
    let track = serde_json::json!({
        "type": "start_change_tracking", "author": "A", "date": "2026-01-01T00:00:00Z",
    });
    let accept = serde_json::json!({ "type": "accept_revisions" });
    let with = |before: Option<&serde_json::Value>,
                edit: serde_json::Value,
                after: Option<&serde_json::Value>| {
        let commands = (before.into_iter().cloned())
            .chain(edit.as_array().unwrap().clone())
            .chain(after.cloned());
        serde_json::Value::Array(commands.collect())
    };
    let whole = [(1, 0), (2, 0)];
    let backspaces = serde_json::json!([{
        "type": "delete_text", "paragraph": 1, "offset": 12, "direction": "backward", "count": 4,
    }]);
    let one_by_one = serde_json::Value::Array(
        (1..=4)
            .rev()
            .map(|left| {
                serde_json::json!({
                    "type": "delete_text", "paragraph": 1, "offset": left * 3,
                    "direction": "backward", "count": 1,
                })
            })
            .collect(),
    );
    let gone = "エラー! 参照元が見つかりません。";
    for (case, commands, third) in [
        ("whole", replace(whole[0], whole[1], ""), "第2章"),
        ("from behind", replace(whole[1], whole[0], ""), "第2章"),
        ("its text", replace((1, 0), (1, 12), ""), "第3章"),
        ("typed over", replace(whole[0], whole[1], "乙"), "第2章"),
        (
            "from the clause before",
            replace((0, 6), (1, 12), ""),
            "第2章",
        ),
        ("into the next clause", replace((1, 0), (2, 3), ""), "第2章"),
        ("between two clauses", replace((0, 3), (2, 3), "乙"), gone),
        ("backspaces", backspaces, "第3章"),
        ("one by one", one_by_one, "第3章"),
        (
            "recorded, accepted",
            with(Some(&track), replace(whole[0], whole[1], ""), Some(&accept)),
            "第2章",
        ),
        (
            "recorded text, accepted",
            with(Some(&track), replace((1, 0), (1, 12), ""), Some(&accept)),
            "第3章",
        ),
    ] {
        let mut editor = Editor::open(&body, "");
        let before = editor.0.xml();
        send(&mut editor, commands);
        let edited = editor.0.xml();
        let steps = editor.0.executor.undo_depth();
        editor.update_fields();
        let count = editor.saved().len();
        let results: Vec<_> = (count - 4..count).map(|at| editor.saved_text(at)).collect();
        assert_eq!(results[0], gone, "{case}: {edited}");
        assert_eq!(results[1], gone, "{case}");
        assert_eq!(
            results[2], "エラー! ブックマークが定義されていません。",
            "{case}"
        );
        if third != gone {
            assert_eq!(results[3], third, "{case}");
        }
        for _ in 0..=steps {
            editor.0.undo();
        }
        assert_eq!(editor.0.xml(), before, "{case}: undone");
        for _ in 0..steps {
            editor.0.redo();
        }
        assert_eq!(editor.0.xml(), edited, "{case}: redone");
    }

    // While the deletion is only recorded, the clause is still there.
    let mut editor = Editor::open(&body, "");
    send(
        &mut editor,
        with(Some(&track), replace(whole[0], whole[1], ""), None),
    );
    assert!(editor.0.xml().contains(r#"w:name="_Ref2""#));
    // A part of the clause, or other words in it, is still the clause.
    for (range, text) in [([(1, 0), (1, 6)], ""), ([(1, 0), (1, 12)], "守秘")] {
        let mut editor = Editor::open(&body, "");
        send(&mut editor, replace(range[0], range[1], text));
        editor.update_fields();
        assert_eq!(editor.saved_text(3), "第2章", "{}", editor.0.xml());
    }
}

/// Rejecting the insertion of a clause takes its bookmark too.
#[test]
fn a_reference_to_a_clause_whose_insertion_is_rejected_is_an_error() {
    let inserted = r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:rPr><w:ins w:id="90" w:author="A" w:date="2026-01-01T00:00:00Z"/></w:rPr></w:pPr><w:bookmarkStart w:id="2" w:name="_Ref2"/><w:ins w:id="91" w:author="A" w:date="2026-01-01T00:00:00Z"><w:r><w:t>秘密保持</w:t></w:r></w:ins><w:bookmarkEnd w:id="2"/></w:p>"#;
    let body = [
        listed(0, "<w:r><w:t>目的</w:t></w:r>"),
        inserted.to_string(),
        listed(0, "<w:r><w:t>損害賠償</w:t></w:r>"),
        format!("<w:p>{}</w:p>", field(r"REF _Ref2 \r \h")),
    ]
    .concat();
    for (command, expected) in [
        ("reject_revisions", "エラー! 参照元が見つかりません。"),
        ("accept_revisions", "第2章"),
    ] {
        let mut editor = Editor::open(&body, "");
        let before = editor.0.xml();
        send(&mut editor, serde_json::json!([{ "type": command }]));
        editor.update_fields();
        let last = editor.saved().len() - 1;
        assert_eq!(editor.saved_text(last), expected, "{}", editor.0.xml());
        editor.0.undo();
        editor.0.undo();
        assert_eq!(editor.0.xml(), before);
    }
}

#[test]
fn text_typed_behind_a_result_that_ends_without_text_is_behind_the_field() {
    let result = |code: &str, runs: &str| {
        format!(
            r#"<w:p><w:r><w:t>前</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{runs}<w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>後</w:t></w:r></w:p>"#
        )
    };
    let picture = common::floating_picture("図", "", "");
    let from = picture.find("<wp:positionH").unwrap();
    let to = picture.find("<wp:extent").unwrap();
    let mut picture = format!("{}{}", &picture[..from], &picture[to..])
        .replace("wp:anchor", "wp:inline")
        .replace(r#"<wp:simplePos x="0" y="0"/>"#, "")
        .replace(r#"<wp:wrapSquare wrapText="bothSides"/>"#, "");
    let from = picture.find(r#" simplePos="0""#).unwrap();
    let to = from + picture[from..].find('>').unwrap();
    picture.replace_range(from..to, "");
    let text = r#"<w:r><w:t>1</w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>2</w:t></w:r>"#;
    for (code, runs, caret) in [
        (r"REF _Ref1 \h", picture.clone(), 3 + 3),
        ("SEQ Figure", picture.clone(), 3 + 3),
        ("PAGE", format!("{text}{picture}"), 3 + 1 + 3),
        (r#"DATE \@ "yyyy""#, format!("{text}{picture}"), 3 + 2 + 3),
    ] {
        let mut editor = Editor(common::Session::open(
            &result(code, &runs),
            &[("image1.png", common::png())],
        ));
        editor.caret(0, caret);
        let range = editor.0.selection.unwrap();
        editor.0.run(Box::new(
            jade_docx_editor::commands::insert_text::InsertTextCommand::new(
                range,
                "ん".into(),
                None,
            ),
        ));
        let xml = editor.0.xml();
        let end = xml.rfind(r#"w:fldCharType="end""#).unwrap();
        let typed = xml.find('ん').unwrap();
        assert!(
            end < typed && typed < xml.find('後').unwrap(),
            "{code}: {xml}"
        );
    }
}

#[test]
fn numbered_items_are_cross_reference_targets() {
    use jade_docx_editor::word::references::crossref::{
        ReferenceText, ReferenceType, WordCrossReferences,
    };
    let body = [
        heading("総則"),
        listed(1, "<w:r><w:t>甲は</w:t></w:r>"),
        listed(1, "<w:r><w:t>乙は</w:t></w:r>"),
        plain("前条"),
    ]
    .concat();
    let mut editor = Editor::open(&body, "");
    let targets = editor.reference_targets(&ReferenceType::NumberedItem);
    let labels: Vec<&str> = targets.iter().map(|target| target.label.as_str()).collect();
    assert_eq!(labels, ["第1章 総則", "(1) 甲は", "(2) 乙は"]);
    editor.caret(3, 6);
    editor
        .insert_cross_reference(&targets[2], ReferenceText::ParagraphNumber, true)
        .unwrap();
    assert_eq!(editor.saved_text(3), "前条第1章(2)");
    editor.update_fields();
    assert_eq!(editor.saved_text(3), "前条第1章(2)");
}

#[test]
fn a_right_aligned_index_keeps_its_tab_through_an_update() {
    use jade_docx_editor::word::references::index::{IndexDialog, WordIndex};
    let mut editor = Editor::open(&marked_body(), REFERENCE_STYLES);
    editor.caret(4, 6);
    let dialog = IndexDialog {
        columns: 1,
        headings: false,
        right_align: true,
        ..IndexDialog::default()
    };
    editor.insert_index(&dialog).unwrap();
    let index = [
        pair("10", "契約→2"),
        pair("20", "解除→1"),
        pair("10", "秘密 → 契約"),
    ];
    assert_eq!(editor.saved()[5..], index);
    editor.0 = common::Session::new(editor.0.reopened());
    assert_eq!(shown(&editor.0.document, 5), "契約\t2");
    editor.update_fields();
    assert_eq!(editor.saved()[5..], index);
}

#[test]
fn the_section_around_an_index_adds_no_headings() {
    use jade_docx_editor::word::references::index::{IndexDialog, WordIndex};
    let body = [heading("総則"), marked_body(), heading("雑則")].concat();
    let mut editor = Editor::open(&body, REFERENCE_STYLES);
    editor.caret(0, 0);
    editor.insert_index(&IndexDialog::default()).unwrap();
    let headings: Vec<String> = editor
        .saved()
        .into_iter()
        .filter(|(style, _)| style == "1")
        .map(|(_, text)| text)
        .collect();
    assert_eq!(headings, ["総則", "雑則"]);
    assert_eq!(editor.0.xml().matches("<w:sectPr").count(), 3);
    editor.0.undo();
    assert_eq!(editor.0.xml().matches("<w:sectPr").count(), 1);
}

/// An index with the caret in a control that takes no new paragraphs goes
/// after the control with the section it is in, whatever its columns.
#[test]
fn an_index_leaves_a_control_that_refuses_it_alone() {
    use jade_docx_editor::word::references::index::{IndexDialog, WordIndex};
    let sections = |xml: &str| -> Vec<Option<String>> {
        let body = &xml[xml.find("<w:body>").unwrap()..];
        (body.split("<w:sectPr").skip(1))
            .map(|section| {
                let columns = section.split("<w:cols").nth(1)?;
                let count = columns.split('>').next()?.split("w:num=\"").nth(1)?;
                Some(count.split('"').next()?.to_string())
            })
            .collect()
    };
    let properties = [
        r#"<w:lock w:val="contentLocked"/>"#,
        r#"<w:lock w:val="sdtContentLocked"/>"#,
        "<w:text/>",
        "<w:date/>",
        "<w:dropDownList/>",
        "<w:picture/>",
    ];
    let mut failures = Vec::new();
    for properties in properties {
        for (content, caret) in [
            (plain("欄"), 5),
            (
                format!(
                    "<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>{}",
                    plain("欄"),
                    plain("外")
                ),
                5,
            ),
            ([plain("欄"), plain("外")].concat(), 5),
            ([plain("欄"), plain("外")].concat(), 6),
        ] {
            for after in ["", "<w:p><w:r><w:t>後</w:t></w:r></w:p>"] {
                // Without a section of its own, it has no place in a cell.
                let first = if content.contains("<w:tbl>") { 2 } else { 1 };
                for columns in first..=3 {
                    for recording in [false, true] {
                        let control = format!(
                            "<w:sdt><w:sdtPr>{properties}</w:sdtPr><w:sdtContent>{content}</w:sdtContent></w:sdt>"
                        );
                        let body = format!("{}{control}{after}", marked_body());
                        let name = format!("{properties} {caret} {after:?} {columns} {recording}");
                        let mut editor = Editor::open(&body, REFERENCE_STYLES);
                        if recording {
                            let session = jade_docx_editor::word_document::RevisionSession {
                                author: Some("甲".into()),
                                ..Default::default()
                            };
                            (editor.0.document).set_revision_session(Some(session));
                        }
                        let original = editor.0.xml();
                        let control = |xml: &str| {
                            let start = xml.find("<w:sdt>").unwrap();
                            xml[start..xml.find("</w:sdt>").unwrap()].to_string()
                        };
                        editor.caret(caret, 0);
                        let dialog = IndexDialog {
                            columns,
                            ..IndexDialog::default()
                        };
                        editor.insert_index(&dialog).unwrap();
                        let xml = editor.0.xml();
                        // What a recorded change of a section keeps is not one.
                        let mut xml = xml.as_str();
                        let mut now = String::new();
                        while let Some((head, tail)) = xml.split_once("<w:sectPrChange") {
                            now.push_str(head);
                            xml = tail.split_once("</w:sectPrChange>").unwrap().1;
                        }
                        let xml = now + xml;
                        if control(&xml) != control(&original) {
                            failures.push(format!("{name}: the control changed"));
                        }
                        let (before, field) = xml.split_once(" INDEX ").unwrap();
                        if !before.contains("</w:sdt>") {
                            failures.push(format!("{name}: the index is in the control"));
                        }
                        let columns = columns.to_string();
                        let expected: &[Option<&str>] = match columns.as_str() {
                            "1" => &[],
                            _ => &[None, Some(&columns)],
                        };
                        let found: Vec<_> = sections(&xml);
                        let found: Vec<_> = found.iter().map(|it| it.as_deref()).collect();
                        if found[..found.len() - 1] != *expected {
                            failures.push(format!("{name}: sections {found:?}"));
                        }
                        // The first break is before the field, the other after.
                        if before.matches("<w:sectPr").count() != expected.len() / 2
                            || field.matches("<w:sectPr").count() != 1 + expected.len() / 2
                        {
                            failures.push(format!("{name}: not in its section"));
                        }
                        editor.0.undo();
                        if editor.0.xml() != original {
                            failures.push(format!("{name}: undo"));
                        }
                        if recording {
                            editor.0.redo();
                            let mut rejected = common::Session::new(editor.0.reopened());
                            let reject =
                                serde_json::json!({ "commands": [{ "type": "reject_revisions" }] });
                            jade_docx_editor::headless_api::apply_headless_commands_to_document(
                                &mut rejected.document,
                                &serde_json::from_value(reject).unwrap(),
                            )
                            .unwrap();
                            let rejected = rejected.xml();
                            // With nothing after the control to join, the
                            // new last paragraph stays, empty.
                            let added = usize::from(after.is_empty());
                            let paragraphs = |xml: &str| {
                                xml.matches("<w:p>").count() + xml.matches("<w:p ").count()
                            };
                            if control(&rejected) != control(&original)
                                || rejected.contains(" INDEX ")
                                || paragraphs(&rejected) != paragraphs(&original) + added
                            {
                                failures.push(format!("{name}: rejected {rejected}"));
                            }
                        }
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

#[test]
fn an_update_leaves_a_reference_to_a_note_numbered_by_page() {
    use jade_docx_editor::word::references::crossref::{
        ReferenceText, ReferenceType, WordCrossReferences,
    };
    let mut editor = Editor::open(&[plain("一"), plain("二")].concat(), NOTE_STYLES);
    editor.caret(1, 3);
    note(&mut editor, true, "注");
    // The number on its page takes a layout: what was saved stays.
    editor
        .0
        .document
        .set_note_numbering(true, "upperRoman", 3, "eachPage", None)
        .unwrap();
    let target = editor.reference_targets(&ReferenceType::Footnote).remove(0);
    editor.caret(0, 3);
    editor
        .insert_cross_reference(&target, ReferenceText::Number, true)
        .unwrap();
    assert_eq!(editor.saved_text(0), "一III");
    editor.update_fields();
    assert_eq!(editor.saved_text(0), "一III");
}

impl Editor {
    /// Commands in the editor's offsets, through the executor.
    fn send(&mut self, commands: serde_json::Value) -> Result<(), String> {
        let request: HeadlessEditRequest =
            serde_json::from_value(serde_json::json!({ "commands": commands })).unwrap();
        let after =
            jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document(
                &mut self.0.document,
                &mut self.0.executor,
                self.0.selection,
                &request,
            )
            .map_err(|error| format!("{error:?}"))?;
        self.0.selection = after;
        Ok(())
    }

    fn texts(&self) -> Vec<String> {
        self.saved().into_iter().map(|(_, text)| text).collect()
    }
}

fn simple(code: &str, result: &str) -> String {
    let code = code.replace('"', "&quot;");
    format!(r#"<w:fldSimple w:instr=" {code} "><w:r><w:t>{result}</w:t></w:r></w:fldSimple>"#)
}

fn complex(code: &str, result: &str) -> String {
    field(code).replace("<w:t>?", &format!("<w:t>{result}"))
}

/// Fields whose result the document works out, with one it can show.
const COMPUTED: [(&str, &str); 11] = [
    (r"REF Item \r \h", "第2条"),
    (r"REF Item \n", "第2条"),
    (r"REF Item \w", "第2条"),
    (r"SEQ 図 \* ARABIC", "1"),
    (r"STYLEREF 1 \s", "10"),
    (r#"STYLEREF "heading 1""#, "総則"),
    (r#"DOCPROPERTY "Title""#, "題名"),
    ("AUTHOR", "山田"),
    (r"CITATION Y \l 1041", "(山田, 2020)"),
    ("=1+1", "2"),
    (r"REF Plain \h", "定義"),
];

#[test]
fn an_edit_beside_a_computed_field_goes_where_the_caret_is() {
    use jade_docx_editor::fields::fields_at;
    use jade_docx_editor::word::find::{FindOptions, WordFind};
    use serde_json::json;
    for (code, result) in COMPUTED {
        for write in [simple, complex] {
            let field = write(code, result);
            let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
            let body = [
                format!("<w:p>{}{field}{}</w:p>", run("前"), run("後文")),
                format!(
                    r#"<w:p><w:bookmarkStart w:id="8" w:name="Plain"/>{}<w:bookmarkEnd w:id="8"/></w:p>"#,
                    run("定義")
                ),
            ]
            .concat();
            let (before, after) = (3, 3 + result.len());
            let case = |edit: &dyn Fn(&mut Editor), expected: &[&str], name: &str| {
                let mut editor = Editor::open(&body, "");
                assert_eq!(editor.0.document.rendered_paragraph_len(0), after + 6);
                let original = editor.0.xml();
                edit(&mut editor);
                let texts = editor.texts();
                assert_eq!(texts[..expected.len()], *expected, "{code}: {name}");
                // The field still has the whole result and nothing else in it.
                if texts[..expected.len()].concat().contains(result) {
                    let xml = editor.0.xml();
                    let whole = [
                        format!("<w:t>{result}</w:t></w:r></w:fldSimple>"),
                        format!(
                            r#"<w:t>{result}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/>"#
                        ),
                    ];
                    assert!(
                        whole.iter().any(|field| xml.contains(field)),
                        "{code}: {name}: {xml}"
                    );
                }
                editor.0.undo();
                assert_eq!(editor.0.xml(), original, "{code}: undo {name}");
            };
            let insert = |offset: usize| {
                move |editor: &mut Editor| {
                    let command = json!([{ "type": "insert_text", "paragraph": 0, "offset": offset, "text": "★" }]);
                    editor.send(command).unwrap();
                }
            };
            case(
                &insert(before),
                &[&format!("前★{result}後文")],
                "type before",
            );
            case(&insert(after), &[&format!("前{result}★後文")], "type after");
            case(
                &insert(after + 3),
                &[&format!("前{result}後★文")],
                "type later",
            );
            case(
                &insert(after + 6),
                &[&format!("前{result}後文★")],
                "type at the end",
            );

            let replace = |from: usize, to: usize| {
                move |editor: &mut Editor| {
                    let command = json!([{ "type": "replace_range", "start_paragraph": 0, "start_offset": from, "end_paragraph": 0, "end_offset": to, "text": "貼付" }]);
                    editor.send(command).unwrap();
                }
            };
            case(
                &replace(after, after),
                &[&format!("前{result}貼付後文")],
                "paste after",
            );
            case(
                &replace(after, after + 3),
                &[&format!("前{result}貼付文")],
                "replace after",
            );
            case(
                &replace(0, before),
                &[&format!("貼付{result}後文")],
                "replace before",
            );
            case(&replace(0, after + 3), &["貼付文"], "replace across");
            case(
                &replace(before, after),
                &["前貼付後文"],
                "replace the field",
            );

            let split = |offset: usize| {
                move |editor: &mut Editor| {
                    let command = json!([{ "type": "insert_paragraph_break", "paragraph": 0, "offset": offset }]);
                    editor.send(command).unwrap();
                }
            };
            case(
                &split(before),
                &["前", &format!("{result}後文")],
                "Enter before",
            );
            case(
                &split(after),
                &[&format!("前{result}"), "後文"],
                "Enter after",
            );
            case(
                &split(after + 3),
                &[&format!("前{result}後"), "文"],
                "Enter later",
            );

            let delete = |offset: usize, direction: &'static str| {
                move |editor: &mut Editor| {
                    let command = json!([{ "type": "delete_text", "paragraph": 0, "offset": offset, "direction": direction }]);
                    editor.send(command).unwrap();
                }
            };
            case(
                &delete(before, "backward"),
                &[&format!("{result}後文")],
                "Backspace before",
            );
            case(
                &delete(after, "forward"),
                &[&format!("前{result}文")],
                "Delete after",
            );
            case(
                &delete(after + 3, "backward"),
                &[&format!("前{result}文")],
                "Backspace later",
            );

            let mut editor = Editor::open(&body, "");
            let hit = editor.find_all("後文", FindOptions::default())[0];
            assert_eq!((hit.start, hit.end), (after, after + 6), "{code}");
            editor
                .replace_all("後文", "終", FindOptions::default())
                .unwrap();
            let xml = editor.0.xml();
            assert_eq!(editor.texts()[0], format!("前{result}終"), "{code}: {xml}");
            assert!(!editor.0.xml().contains("w:dirty"), "{code}");
            let reread = editor.0.reopened();
            assert_eq!(shown(&reread, 0), format!("前{result}終"), "{code}");
            for offset in [before, after] {
                let caret = SelectionRange::collapsed(TextPosition::new(0, offset));
                assert_eq!(
                    fields_at(&editor.0.document, caret).len(),
                    1,
                    "{code} {offset}"
                );
            }
        }
    }
}

#[test]
fn several_computed_fields_in_a_paragraph_keep_their_offsets() {
    use serde_json::json;
    let body = format!(
        "<w:p>{}<w:r><w:t>及び</w:t></w:r>{}{}<w:r><w:t>による</w:t></w:r></w:p>",
        simple(r"REF Item \r \h", "第2条"),
        complex(r"REF Item \r \h", "第3条第1項"),
        complex(r"SEQ 図 \* ARABIC", "1"),
    );
    let second = "第2条及び".len();
    let third = second + "第3条第1項".len();
    for (offset, expected) in [
        (0, "★第2条及び第3条第1項1による"),
        ("第2条".len(), "第2条★及び第3条第1項1による"),
        (second, "第2条及び★第3条第1項1による"),
        (third, "第2条及び第3条第1項★1による"),
        (third + 1, "第2条及び第3条第1項1★による"),
        (third + 1 + 9, "第2条及び第3条第1項1による★"),
    ] {
        let mut editor = Editor::open(&body, "");
        editor
            .send(json!([{ "type": "insert_text", "paragraph": 0, "offset": offset, "text": "★" }]))
            .unwrap();
        assert_eq!(editor.texts()[0], expected);
        assert_eq!(editor.0.xml().matches("REF Item").count(), 2);
    }
}

/// The text between `w:{tag}Start` and its end in the saved body.
fn text_in_range(xml: &str, tag: &str) -> String {
    let start = xml.find(&format!("<w:{tag}Start")).expect("the start");
    let end = xml.find(&format!("<w:{tag}End")).expect("the end");
    let mut inside = &xml[start..end];
    let mut text = String::new();
    while let Some(at) = ["<w:t>", "<w:t ", "<w:delText"]
        .iter()
        .filter_map(|open| inside.find(open))
        .min()
    {
        let content = &inside[at + inside[at..].find('>').unwrap() + 1..];
        text.push_str(&content[..content.find('<').unwrap()]);
        inside = content;
    }
    text
}

#[test]
fn ranges_stay_around_their_text_when_a_run_in_them_is_split() {
    use jade_docx_editor::commands::hyperlink::InsertHyperlinkCommand;
    use jade_docx_editor::commands::insert_image::InsertImageCommand;
    use jade_docx_editor::word::references::crossref::{ReferenceText, WordCrossReferences};
    use jade_docx_editor::word::references::index::{MarkEntryDialog, WordIndex};
    use jade_docx_editor::word_document::CrossReferenceTargetType;
    use serde_json::json;

    type Edit = Box<dyn Fn(&mut Editor, usize)>;
    let format = |from: usize, to: usize| -> Edit {
        Box::new(move |editor, base| {
            editor.send(json!([{ "type": "set_bold", "start_paragraph": 0, "start_offset": base + from, "end_paragraph": 0, "end_offset": base + to, "value": true }])).unwrap();
        })
    };
    let comment = |from: usize, to: usize| -> Edit {
        Box::new(move |editor, base| {
            editor.send(json!([{ "type": "add_comment", "start_paragraph": 0, "start_offset": base + from, "end_paragraph": 0, "end_offset": base + to, "text": "注", "author": "甲" }])).unwrap();
        })
    };
    let edits: Vec<(&str, &str, Edit)> = vec![
        (
            "index entry",
            "定義",
            Box::new(|editor, base| {
                editor.caret(0, base + 3);
                WordIndex::mark_index_entry(editor, &MarkEntryDialog::for_text("用語")).unwrap();
            }),
        ),
        (
            "footnote",
            "定義",
            Box::new(|editor, base| {
                editor.caret(0, base + 3);
                note(editor, true, "注");
            }),
        ),
        (
            "endnote",
            "定義",
            Box::new(|editor, base| {
                editor.caret(0, base + 3);
                note(editor, false, "注");
            }),
        ),
        (
            "cross-reference",
            "定対象義",
            Box::new(|editor, base| {
                let target = editor
                    .0
                    .document
                    .cross_reference_targets()
                    .into_iter()
                    .find(|target| target.target_type == CrossReferenceTargetType::Heading)
                    .unwrap();
                editor.caret(0, base + 3);
                editor
                    .insert_cross_reference(&target, ReferenceText::Text, true)
                    .unwrap();
            }),
        ),
        (
            "link",
            "定義",
            Box::new(|editor, base| {
                let range = SelectionRange::new(
                    TextPosition::new(0, base + 3),
                    TextPosition::new(0, base + 6),
                );
                editor.0.run(Box::new(InsertHyperlinkCommand::new(
                    range,
                    None,
                    "https://example.com/".into(),
                    None,
                )));
            }),
        ),
        (
            "picture",
            "定義",
            Box::new(|editor, base| {
                let range = SelectionRange::collapsed(TextPosition::new(0, base + 3));
                editor.0.run(Box::new(InsertImageCommand::new(
                    range,
                    common::png(),
                    "image/png".into(),
                    10.0,
                    10.0,
                    None,
                    None,
                )));
            }),
        ),
        (
            "typing",
            "定★義",
            Box::new(|editor, base| {
                editor.send(json!([{ "type": "insert_text", "paragraph": 0, "offset": base + 3, "text": "★" }])).unwrap();
            }),
        ),
        (
            "line break",
            "定義",
            Box::new(|editor, base| {
                editor.send(json!([{ "type": "insert_text", "paragraph": 0, "offset": base + 3, "text": "\n" }])).unwrap();
            }),
        ),
        (
            "tracked insertion",
            "定★義",
            Box::new(|editor, base| {
                editor.send(json!([{ "type": "start_change_tracking", "author": "甲" }, { "type": "insert_text", "paragraph": 0, "offset": base + 3, "text": "★" }])).unwrap();
            }),
        ),
        (
            "tracked deletion",
            "定義",
            Box::new(|editor, base| {
                editor.send(json!([{ "type": "start_change_tracking", "author": "甲" }, { "type": "replace_range", "start_paragraph": 0, "start_offset": base + 3, "end_paragraph": 0, "end_offset": base + 6, "text": "" }])).unwrap();
            }),
        ),
        ("bold end", "定義", format(3, 6)),
        ("bold start", "定義", format(0, 3)),
        ("comment end", "定義", comment(3, 6)),
        ("comment start", "定義", comment(0, 3)),
    ];
    for (tag, marks) in [
        ("bookmark", r#"w:id="7" w:name="_Toc1""#),
        ("commentRange", r#"w:id="7""#),
    ] {
        for (before, later) in [("", ""), ("前", "後")] {
            let run = |text: &str| {
                if text.is_empty() {
                    String::new()
                } else {
                    format!("<w:r><w:t>{text}</w:t></w:r>")
                }
            };
            let end = marks.split(' ').next().unwrap();
            let body = [
                format!(
                    "<w:p>{}<w:{tag}Start {marks}/>{}<w:{tag}End {end}/>{}</w:p>",
                    run(before),
                    run("定義"),
                    run(later)
                ),
                heading("対象"),
            ]
            .concat();
            for (name, expected, edit) in &edits {
                if tag == "commentRange" && name.starts_with("comment") {
                    continue;
                }
                let mut editor = Editor::open(&body, NOTE_STYLES);
                edit(&mut editor, before.len());
                let xml = editor.0.xml();
                assert_eq!(
                    text_in_range(&xml, tag),
                    *expected,
                    "{tag} {before:?} {name}: {xml}"
                );
                // A later edit writes the paragraph again.
                let end = editor.0.document.rendered_paragraph_len(0);
                editor.send(json!([{ "type": "insert_text", "paragraph": 0, "offset": end, "text": "。" }])).unwrap();
                let xml = editor.0.xml();
                let inside = text_in_range(&xml, tag);
                assert_eq!(
                    inside.trim_end_matches('。'),
                    *expected,
                    "{tag} {before:?} {name}, again: {xml}"
                );
            }
        }
    }
}

#[test]
fn a_footnote_place_or_separator_leaves_the_other_sections_alone() {
    use jade_docx_editor::word::references::notes::{FootnotePlace, WordNotes};
    use jade_docx_editor::word::NoteKind;
    let section = r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:pPr><w:r><w:t>一</w:t></w:r></w:p>"#;
    let mut editor = Editor::open(&[section.to_string(), plain("二")].concat(), NOTE_STYLES);
    editor
        .0
        .document
        .set_note_numbering(true, "upperRoman", 5, "continuous", Some(1))
        .unwrap();
    let note_properties = |editor: &Editor| -> Vec<String> {
        let xml = editor.0.xml();
        xml.split("<w:sectPr")
            .skip(1)
            .map(|section| {
                section
                    .split_once("<w:footnotePr>")
                    .map_or("", |(_, rest)| {
                        rest.split_once("</w:footnotePr>").unwrap().0
                    })
                    .to_string()
            })
            .collect()
    };
    let numbering = r#"<w:numFmt w:val="upperRoman"/><w:numStart w:val="5"/><w:numRestart w:val="continuous"/>"#;
    assert_eq!(note_properties(&editor), ["", numbering]);
    editor.caret(0, 0);
    editor
        .set_footnote_place(FootnotePlace::BeneathText, None)
        .unwrap();
    let beneath = r#"<w:pos w:val="beneathText"/>"#;
    assert_eq!(note_properties(&editor), [beneath, numbering]);
    editor
        .set_footnote_place(FootnotePlace::BeneathText, Some(1))
        .unwrap();
    let both = format!("{beneath}{numbering}");
    assert_eq!(note_properties(&editor), [beneath, both.as_str()]);

    editor.caret(0, 3);
    note(&mut editor, true, "注");
    editor.caret(0, 0);
    editor
        .set_note_separators(NoteKind::Footnote, false, true)
        .unwrap();
    assert_eq!(note_properties(&editor), [beneath, both.as_str()]);
    assert!(!editor.part("word/footnotes.xml").contains("<w:separator/>"));
}

#[test]
fn a_caption_target_names_its_label_even_when_the_text_does_not() {
    use jade_docx_editor::word::references::captions::WordCaptions;
    use jade_docx_editor::word::references::crossref::{ReferenceType, WordCrossReferences};
    let mut editor = Editor::open(&plain("一"), REFERENCE_STYLES);
    let mut dialog = editor.caption_dialog(&[]);
    dialog.label = "図".to_string();
    dialog.exclude_label = true;
    editor.insert_caption(&dialog, 0, "配置").unwrap();
    let targets = editor.reference_targets(&ReferenceType::Caption("図".to_string()));
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].label, "1 配置");
    assert_eq!(targets[0].caption_label.as_deref(), Some("図"));
}

#[test]
fn a_reference_can_leave_the_link_out_and_say_where_its_target_is() {
    use jade_docx_editor::commands::bookmark::InsertCrossReferenceCommand;
    use jade_docx_editor::word::references::crossref::{ReferenceType, WordCrossReferences};
    use jade_docx_editor::word_document::CrossReferenceKind as Kind;
    let labels = || {
        (0..4)
            .map(|p| (p, if p < 2 { "1" } else { "2" }.to_string()))
            .collect()
    };
    for (kind, hyperlink, position, code, shown) in [
        (Kind::ParagraphNumber, false, false, r" \r ", "第1章"),
        (
            Kind::ParagraphNumber,
            true,
            true,
            r" \r \p \h ",
            "第1章 above",
        ),
        (Kind::Text, false, false, "REF _Ref1 ", "総則"),
        (Kind::Page, true, true, r" \p \h ", "on page 1"),
        (Kind::Page, false, false, "PAGEREF _Ref1 ", "1"),
    ] {
        let body = [heading("総則"), PAGE_BREAK.to_string(), plain("前条")].concat();
        let mut editor = Editor::open(&body, "");
        let target = editor.reference_targets(&ReferenceType::Heading).remove(0);
        let caret = SelectionRange::collapsed(TextPosition::new(2, 6));
        editor.0.run(Box::new(
            InsertCrossReferenceCommand::for_target(caret, target, kind)
                .with_page_labels(labels())
                .with_options(hyperlink, position),
        ));
        assert_eq!(editor.saved_text(2), format!("前条{shown}"), "{kind:?}");
        let xml = editor.0.xml();
        assert!(xml.contains(code), "{kind:?}: {xml}");
        assert_eq!(xml.contains(r" \h "), hyperlink, "{kind:?}: {xml}");
    }
}

/// A note takes every reference the body does, and says 上 or 下 from where
/// its own mark is. F9 finds what a note refers to.
#[test]
fn a_note_takes_a_cross_reference() {
    use jade_docx_editor::commands::bookmark::InsertCrossReferenceCommand;
    use jade_docx_editor::word::references::crossref::{ReferenceType, WordCrossReferences};
    use jade_docx_editor::word_document::CrossReferenceKind as Kind;
    let body = [
        heading("総則"),
        plain("本文"),
        PAGE_BREAK.to_string(),
        heading("附則"),
    ]
    .concat();
    let cases = [
        (0, Kind::Text, true, false, r"REF NAME \h", "総則"),
        (0, Kind::Text, false, false, r"REF NAME", "総則"),
        (1, Kind::Page, true, false, r"PAGEREF NAME \h", "2"),
        (
            1,
            Kind::Page,
            true,
            true,
            r"PAGEREF NAME \p \h",
            "on page 2",
        ),
        (0, Kind::Page, true, true, r"PAGEREF NAME \p \h", "above"),
        (
            1,
            Kind::ParagraphNumber,
            true,
            false,
            r"REF NAME \r \h",
            "第2章",
        ),
        (
            0,
            Kind::ParagraphNumberAlone,
            false,
            true,
            r"REF NAME \n \p",
            "第1章 above",
        ),
        (
            1,
            Kind::FullParagraphNumber,
            true,
            true,
            r"REF NAME \w \p \h",
            "第2章 below",
        ),
        (0, Kind::Position, true, false, r"REF NAME \p \h", "above"),
        (1, Kind::Position, false, false, r"REF NAME \p", "below"),
    ];
    for footnote in [true, false] {
        for (target, kind, hyperlink, position, code, shown) in cases {
            let context = format!("footnote={footnote} {kind:?} of {target}");
            let mut editor = Editor::open(&body, NOTE_STYLES);
            editor.caret(1, 3);
            note(&mut editor, footnote, "注参照");
            let part = if footnote {
                "word/footnotes.xml"
            } else {
                "word/endnotes.xml"
            };
            let surface = (0..editor.0.document.paragraph_count())
                .find(|&index| editor.0.document.is_note_paragraph_surface(index))
                .unwrap();
            let before = editor.0.document.export_docx().unwrap();
            let labels = (0..5)
                .map(|p| (p, if p < 3 { "1" } else { "2" }.to_string()))
                .collect();
            let target = editor
                .reference_targets(&ReferenceType::Heading)
                .remove(target);
            let read = |document: &WordDocument| -> String {
                let paragraph = document.paragraph(surface).unwrap();
                paragraph.runs.iter().map(|run| run.text.as_str()).collect()
            };
            let text = read(&editor.0.document);
            assert!(text.ends_with("注参照"), "{context}: {text}");
            let at = editor.0.document.rendered_paragraph_len(surface) - "参照".len();
            let depth = editor.0.executor.undo_depth();
            editor.0.run(Box::new(
                InsertCrossReferenceCommand::for_target(
                    SelectionRange::collapsed(TextPosition::new(surface, at)),
                    target,
                    kind,
                )
                .with_page_labels(labels)
                .with_options(hyperlink, position),
            ));
            let expected = format!("注{shown}参照");
            assert!(read(&editor.0.document).ends_with(&expected), "{context}");
            let inserted = editor.part(part);
            let code = code.replace("NAME", "_Ref");
            let plain: String = inserted.chars().filter(|c| !c.is_ascii_digit()).collect();
            assert!(plain.contains(&code), "{context}: {inserted}");
            assert_eq!(inserted.contains(r"\h"), hyperlink, "{context}: {inserted}");

            let reopened = common::load(&editor.0.document.export_docx().unwrap());
            assert!(read(&reopened).ends_with(&expected), "{context}: reopened");

            let environment = FieldEnvironment {
                page_count: Some(2),
                paragraph_pages: (0..4).map(|p| (p, if p < 3 { 1 } else { 2 })).collect(),
                page_labels: (1..3)
                    .map(|page| PageLabel {
                        text: page.to_string(),
                        value: page,
                    })
                    .collect(),
                japanese: false,
                ..FieldEnvironment::default()
            };
            editor.0.run(Box::new(FieldCommand::update(
                FieldScope::Document,
                environment,
            )));
            assert!(
                read(&editor.0.document).ends_with(&expected),
                "{context}: updated to {}",
                read(&editor.0.document)
            );
            // The update is a step only where it changed a result.
            while editor.0.executor.undo_depth() > depth {
                editor.0.undo();
            }
            assert!(
                editor.0.document.export_docx().unwrap() == before,
                "{context}: undo"
            );
        }
    }
}

#[test]
fn a_computed_field_in_a_table_or_a_note_keeps_its_offsets() {
    let mut cell = Editor::open(
        &TABLE.replace(
            "<w:r><w:t>品名</w:t></w:r>",
            &format!("{}<w:r><w:t>品名</w:t></w:r>", complex("SEQ 図", "1")),
        ),
        "",
    );
    cell.send(
        serde_json::json!([{ "type": "insert_text", "paragraph": 0, "offset": 1, "text": "★" }]),
    )
    .unwrap();
    let xml = cell.0.xml();
    assert!(
        xml.contains(r#"<w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>★"#),
        "{xml}"
    );
}

/// A document whose one footnote reads `field` and then 注.
fn footnote_with(field: &str) -> Editor {
    let mut made = Editor::open(&plain("本文"), NOTE_STYLES);
    made.caret(0, 6);
    note(&mut made, true, "注");
    let bytes = made.0.document.export_docx().unwrap();
    let package = common::with_part(&bytes, "word/footnotes.xml", |text| {
        let run = text[..text.find("注").unwrap()].rfind("<w:r>").unwrap();
        [&text[..run], field, &text[run..]].concat()
    });
    Editor(common::Session::new(common::load(&package)))
}

#[test]
fn an_edit_in_a_note_keeps_its_fields() {
    let author = simple("AUTHOR", "山田");
    for field in [
        author.clone(),
        complex("AUTHOR", "山田"),
        [author.clone(), complex("SEQ 図", "1"), author].concat(),
    ] {
        for before in [false, true] {
            let mut editor = footnote_with(&field);
            let document = &editor.0.document;
            let paragraph = (0..document.paragraph_count())
                .find(|&index| {
                    document.is_note_paragraph_surface(index)
                        && shown(document, index).contains("山田")
                })
                .unwrap();
            let end = document.rendered_paragraph_len(paragraph);
            let text = shown(document, paragraph);
            let at = if before {
                end - text.len() + text.find("山田").unwrap()
            } else {
                end - "注".len()
            };
            editor
                .send(serde_json::json!([{ "type": "insert_text", "paragraph": paragraph, "offset": at, "text": "★" }]))
                .unwrap();
            let notes = editor.part("word/footnotes.xml");
            assert!(notes.contains(&field), "{before}: {notes}");
            let (first, second) = if before {
                ("★", field.as_str())
            } else {
                (field.as_str(), "★")
            };
            assert!(notes.find(first) < notes.find(second), "{before}: {notes}");
        }
    }
}

/// A cross-reference to a paragraph with no text of its own: it has a number
/// and a page all the same.
#[test]
fn a_reference_to_a_paragraph_without_text_shows_its_number_and_page() {
    let marked = |id: u32, content: &str| {
        format!(
            r#"<w:bookmarkStart w:id="{id}" w:name="_Ref{id}"/>{content}<w:bookmarkEnd w:id="{id}"/>"#
        )
    };
    let equation = r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath>"#;
    let picture = r#"<w:r><w:pict><v:rect xmlns:v="urn:schemas-microsoft-com:vml" style="width:20pt;height:20pt"/></w:pict></w:r>"#;
    let cell = |content: &str| format!("<w:tc><w:p/></w:tc><w:tc>{content}</w:tc>");
    // An equation on its own line is saved in an `m:oMathPara`.
    let display = equation
        .replacen("<m:oMath ", "<m:oMathPara ", 1)
        .replacen('>', "><m:oMath>", 1)
        + "</m:oMathPara>";
    let mut body = vec![heading("総則")];
    for id in 1..=5 {
        for code in [
            r"REF _Ref{} \r \h",
            r"PAGEREF _Ref{} \h",
            r"REF _Ref{} \p \h",
        ] {
            body.push(format!(
                "<w:p>{}</w:p>",
                field(&code.replace("{}", &id.to_string()))
            ));
        }
    }
    body.push(format!("<w:p>{}</w:p>", field(r"REF _Ref3 \h")));
    body.push(listed(1, &marked(1, equation)));
    body.push(listed(1, &marked(5, &display)));
    body.push(listed(1, &marked(2, picture)));
    body.push(format!(
        "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"900\"/><w:gridCol w:w=\"900\"/></w:tblGrid><w:tr>{}</w:tr></w:tbl>",
        cell(&listed(1, &marked(3, "")))
    ));
    // The equation is all the bookmark holds; the paragraph goes on after it.
    body.push(listed(
        1,
        &format!("{}<w:r><w:t>とする</w:t></w:r>", marked(4, equation)),
    ));
    let mut editor = Editor::open(&body.concat(), "");
    editor.update_fields();
    let texts: Vec<String> = (1..=16).map(|index| editor.saved_text(index)).collect();
    assert_eq!(
        texts,
        [
            "第1章(1)",
            "1",
            "下",
            "第1章(3)",
            "1",
            "下",
            "第1章(4)",
            "1",
            "下",
            "第1章(5)",
            "1",
            "下",
            "第1章(2)",
            "1",
            "下",
            // There is no text to repeat: the last result stays.
            "?",
        ]
    );
}

mod recorded {
    use super::*;
    use jade_docx_editor::commands::document_edit::DocumentEditCommand;
    use jade_docx_editor::word::references::captions::WordCaptions;
    use jade_docx_editor::word::references::citations::WordCitations;
    use jade_docx_editor::word::references::crossref::{
        ReferenceText, ReferenceType, WordCrossReferences,
    };
    use jade_docx_editor::word::references::index::{IndexDialog, MarkEntryDialog, WordIndex};
    use jade_docx_editor::word_document::{BuiltInToc, RevisionSession};

    type Insert = Box<dyn Fn(&mut Editor)>;

    fn edit(
        editor: &mut Editor,
        edit: impl FnMut(&mut WordDocument, &mut Option<SelectionRange>) -> Result<(), String> + 'static,
    ) {
        editor
            .0
            .run(Box::new(DocumentEditCommand::new("insert", Box::new(edit))));
    }

    /// Each insertion of the 参考資料 tab, at `paragraph`.
    fn insertions(paragraph: usize) -> Vec<(&'static str, Insert)> {
        let caret = SelectionRange::collapsed(TextPosition::new(paragraph, 0));
        let figures = || {
            let mut options = jade_docx_editor::document::TocOptions::headings(1, 9);
            options.caption_label = Some("図".into());
            options
        };
        let reference = move |text: ReferenceText| -> Insert {
            Box::new(move |editor: &mut Editor| {
                editor.caret(paragraph, "本".len());
                let target = editor
                    .reference_targets(&ReferenceType::NumberedItem)
                    .remove(0);
                editor.insert_cross_reference(&target, text, true).unwrap();
            })
        };
        vec![
            ("reference to text", reference(ReferenceText::Text)),
            ("reference to a page", reference(ReferenceText::Page)),
            (
                "reference to a number",
                reference(ReferenceText::ParagraphNumber),
            ),
            (
                "caption",
                Box::new(move |editor: &mut Editor| {
                    let mut dialog = editor.caption_dialog(&[]);
                    dialog.label = "図".into();
                    editor.insert_caption(&dialog, paragraph, "新規").unwrap();
                }),
            ),
            (
                "caption above",
                Box::new(move |editor: &mut Editor| {
                    let mut dialog = editor.caption_dialog(&[]);
                    dialog.label = "図".into();
                    dialog.above = true;
                    editor.insert_caption(&dialog, paragraph, "新規").unwrap();
                }),
            ),
            (
                "contents",
                Box::new(move |editor: &mut Editor| {
                    let options = jade_docx_editor::document::TocOptions::headings(1, 3);
                    edit(editor, move |document, _| {
                        document
                            .insert_table_of_contents_at(caret.focus, &options, "dot")
                            .map(|_| ())
                    });
                }),
            ),
            (
                "contents after",
                Box::new(move |editor: &mut Editor| {
                    let options = jade_docx_editor::document::TocOptions::headings(1, 3);
                    edit(editor, move |document, _| {
                        document
                            .insert_table_of_contents(paragraph, &options)
                            .map(|_| ())
                    });
                }),
            ),
            (
                "gallery contents",
                Box::new(move |editor: &mut Editor| {
                    edit(editor, move |document, _| {
                        document
                            .insert_built_in_table_of_contents(caret.focus, BuiltInToc::Automatic2)
                            .map(|_| ())
                    });
                }),
            ),
            (
                "table of figures",
                Box::new(move |editor: &mut Editor| {
                    let options = figures();
                    edit(editor, move |document, _| {
                        document
                            .insert_table_of_contents(paragraph, &options)
                            .map(|_| ())
                    });
                }),
            ),
            (
                "index entry",
                Box::new(move |editor: &mut Editor| {
                    editor.caret(paragraph, "本".len());
                    WordIndex::mark_index_entry(editor, &MarkEntryDialog::for_text("新語"))
                        .unwrap();
                }),
            ),
            (
                "index",
                Box::new(move |editor: &mut Editor| {
                    editor.caret(paragraph, 0);
                    let dialog = IndexDialog {
                        columns: 1,
                        ..IndexDialog::default()
                    };
                    editor.insert_index(&dialog).unwrap();
                }),
            ),
            (
                "index in columns",
                Box::new(move |editor: &mut Editor| {
                    editor.caret(paragraph, 0);
                    let dialog = IndexDialog {
                        columns: 2,
                        ..IndexDialog::default()
                    };
                    editor.insert_index(&dialog).unwrap();
                }),
            ),
            (
                "citation",
                Box::new(move |editor: &mut Editor| {
                    editor.caret(paragraph, "本".len());
                    editor.insert_citation("Yam20").unwrap();
                }),
            ),
            (
                "bibliography",
                Box::new(move |editor: &mut Editor| {
                    editor.caret(paragraph, 0);
                    editor.insert_bibliography(Some("参考文献")).unwrap();
                }),
            ),
        ]
    }

    fn open(body: &str) -> Editor {
        let mut editor = Editor::open(body, REFERENCE_STYLES);
        editor
            .0
            .document
            .add_citation_source_entry(source("Yam20", "山田 太郎"))
            .unwrap();
        editor
    }

    /// The runs and field characters outside a `w:ins`, without properties.
    fn unrecorded(xml: &str) -> Vec<String> {
        let parsed = roxmltree::Document::parse(xml).unwrap();
        parsed
            .descendants()
            .filter(|node| {
                matches!(
                    node.tag_name().name(),
                    "t" | "instrText" | "fldChar" | "tab"
                )
            })
            .filter(|node| !node.ancestors().any(|up| up.tag_name().name() == "tabs"))
            .filter(|node| !node.ancestors().any(|up| up.tag_name().name() == "ins"))
            .map(|node| node.text().unwrap_or(node.tag_name().name()).to_string())
            .collect()
    }

    fn decide(editor: &Editor, accept: bool) -> Editor {
        let mut document = common::load(&editor.0.document.export_docx().unwrap());
        if accept {
            document.accept_revisions(None, None, None, None).unwrap();
        } else {
            document.reject_revisions(None, None, None, None).unwrap();
        }
        // What a review leaves has to open again.
        Editor(common::Session::new(common::load(
            &document.export_docx().unwrap(),
        )))
    }

    #[test]
    fn a_recorded_insertion_can_be_accepted_rejected_and_undone() {
        let entry = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> XE "用語" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
        let caption = format!(
            r#"<w:p><w:pPr><w:pStyle w:val="a3"/></w:pPr><w:r><w:t xml:space="preserve">図 </w:t></w:r>{}<w:r><w:t xml:space="preserve"> 既存</w:t></w:r></w:p>"#,
            field(r"SEQ 図 \* ARABIC").replace('?', "1")
        );
        let start = [
            heading("総則"),
            caption,
            format!("<w:p><w:r><w:t>用語</w:t></w:r>{entry}</w:p>"),
        ]
        .concat();
        let table = "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"5000\"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>表</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
        let bodies = [
            (
                "before a paragraph",
                [start.clone(), plain("本文"), plain("後")].concat(),
            ),
            ("at the end", [start.clone(), plain("本文")].concat()),
            (
                "before a table",
                [start, plain("本文"), table.to_string(), plain("後")].concat(),
            ),
        ];
        let mut failures = Vec::new();
        for (place, body) in &bodies {
            for (name, insert) in insertions(3) {
                let mut plainly = open(body);
                insert(&mut plainly);
                let mut check_model = |editor: &Editor| {
                    let runs = |document: &WordDocument| -> Vec<String> {
                        (0..document.paragraph_count())
                            .filter_map(|index| document.paragraph(index))
                            .flat_map(|paragraph| paragraph.runs.iter().chain([]))
                            .map(|run| {
                                let recorded = run.revision.is_some();
                                format!("{:?} {} {recorded}", run.text, run.field.is_some())
                            })
                            .collect()
                    };
                    let reloaded = common::load(&editor.0.document.export_docx().unwrap());
                    let (own, read) = (runs(&editor.0.document), runs(&reloaded));
                    if own != read {
                        failures.push(format!("{name} {place}: the model\n  {own:?}\n  {read:?}"));
                    }
                };
                check_model(&plainly);
                let mut editor = open(body);
                let original = editor.0.xml();
                let paragraphs = paragraphs(&original);
                let outside = unrecorded(&original);
                editor
                    .0
                    .document
                    .set_revision_session(Some(RevisionSession {
                        author: Some("甲".into()),
                        date: Some("2026-01-02T03:04:05Z".into()),
                        ..RevisionSession::default()
                    }));
                insert(&mut editor);
                check_model(&editor);
                let xml = editor.0.xml();
                let mut check = |what: &str, left: String, right: String| {
                    if left != right {
                        failures.push(format!(
                            "{name} {place}: {what}\n  {left}\n  {right}\n  {xml}"
                        ));
                    }
                };
                check("unrecorded", unrecorded(&xml).concat(), outside.concat());
                check(
                    "author",
                    xml.matches("w:author=\"甲\"").count().to_string(),
                    ["<w:ins ", "<w:sectPrChange ", "<w:pPrChange "]
                        .iter()
                        .map(|change| xml.matches(change).count())
                        .sum::<usize>()
                        .to_string(),
                );
                check(
                    "a simple field in an insertion",
                    format!("{:?}", xml.contains("<w:fldSimple")),
                    "false".into(),
                );
                check(
                    "text",
                    format!("{:?}", editor.saved()),
                    format!("{:?}", plainly.saved()),
                );
                let rejected = decide(&editor, false);
                check(
                    "rejected",
                    format!("{:?}", rejected.saved()),
                    format!("{paragraphs:?}"),
                );
                check(
                    "rejected code",
                    unrecorded(&rejected.0.xml()).concat(),
                    outside.concat(),
                );
                check(
                    "rejected control",
                    rejected.0.xml().contains("<w:sdt>").to_string(),
                    "false".into(),
                );
                let mut accepted = decide(&editor, true);
                check(
                    "accepted",
                    format!("{:?}", accepted.saved()),
                    format!("{:?}", plainly.saved()),
                );
                check(
                    "accepted revisions",
                    accepted.0.xml().contains("<w:ins ").to_string(),
                    "false".into(),
                );
                accepted.update_fields();
                plainly.update_fields();
                check(
                    "updated",
                    format!("{:?}", accepted.saved()),
                    format!("{:?}", plainly.saved()),
                );
                let recorded = editor.0.xml();
                editor.0.undo();
                check("undone", editor.0.xml(), original.clone());
                editor.0.redo();
                check(
                    "redone",
                    editor.0.xml().len().to_string(),
                    recorded.len().to_string(),
                );
            }
        }
        assert!(
            failures.is_empty(),
            "{} failures\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    fn record(editor: &mut Editor) {
        editor
            .0
            .document
            .set_revision_session(Some(RevisionSession {
                author: Some("甲".into()),
                ..RevisionSession::default()
            }));
    }

    /// What is wrong with the field characters of `xml`, over the whole
    /// story: a field may span paragraphs.
    fn broken_fields(xml: &str) -> Option<String> {
        let parsed = roxmltree::Document::parse(xml).unwrap();
        // Whether each open field has had its separator.
        let mut open: Vec<bool> = Vec::new();
        for node in parsed.descendants() {
            if node.tag_name().name() != "fldChar" {
                continue;
            }
            let kind = (node.attributes())
                .find(|attribute| attribute.name() == "fldCharType")
                .map_or("", |attribute| attribute.value());
            match (kind, open.last_mut()) {
                ("begin", _) => open.push(false),
                ("separate", Some(separated)) if !*separated => *separated = true,
                ("end", Some(_)) => {
                    open.pop();
                }
                (kind, _) => return Some(format!("a {kind} without its field")),
            }
        }
        (!open.is_empty()).then(|| "a field without its end".to_string())
    }

    /// Each change of a recorded insertion decided alone, in the document
    /// opened again.
    #[test]
    fn deciding_one_change_of_an_insertion_leaves_whole_fields() {
        let entry = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> XE "用語" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
        let body = [
            heading("総則"),
            heading("定義"),
            format!("<w:p><w:r><w:t>用語</w:t></w:r>{entry}</w:p>"),
            plain("本文"),
            heading("附則"),
        ]
        .concat();
        let mut failures = Vec::new();
        for (name, insert) in insertions(3) {
            let mut editor = open(&body);
            record(&mut editor);
            insert(&mut editor);
            let saved = editor.0.document.export_docx().unwrap();
            let xml = editor.0.xml();
            let mut ids: Vec<&str> = (xml.split("<w:ins ").skip(1))
                .filter_map(|mark| mark.split("w:id=\"").nth(1)?.split('"').next())
                .collect();
            ids.sort_unstable();
            ids.dedup();
            assert!(!ids.is_empty(), "{name}");
            for id in ids {
                for accept in [true, false] {
                    let mut document = common::load(&saved);
                    if accept {
                        document.accept_revisions(None, None, None, Some(id))
                    } else {
                        document.reject_revisions(None, None, None, Some(id))
                    }
                    .unwrap();
                    let left = common::part(&document.export_docx().unwrap(), "word/document.xml");
                    if let Some(broken) = broken_fields(&left) {
                        failures.push(format!("{name} {id} accept={accept}: {broken}"));
                    }
                    common::load(&document.export_docx().unwrap());
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// An update is not recorded, but what it writes into an insertion that
    /// is still to be decided goes with that insertion.
    #[test]
    fn an_updated_insertion_is_still_rejected_whole() {
        for name in [
            "contents",
            "gallery contents",
            "index",
            "bibliography",
            "reference to text",
        ] {
            let entry = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> XE "用語" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
            let body = [
                heading("総則"),
                format!("<w:p><w:r><w:t>用語</w:t></w:r>{entry}</w:p>"),
                heading("附則"),
                plain("本文"),
                plain("後"),
            ]
            .concat();
            let mut editor = open(&body);
            let outside = unrecorded(&editor.0.xml()).concat();
            let before = editor.saved();
            record(&mut editor);
            let insert = insertions(3)
                .into_iter()
                .find(|(own, _)| *own == name)
                .unwrap()
                .1;
            insert(&mut editor);
            editor.update_fields();
            if editor.0.document.has_table_of_contents() {
                editor.0.document.update_table_of_contents().unwrap();
            }
            assert_eq!(
                unrecorded(&editor.0.xml()).concat(),
                outside,
                "{name}: {}",
                editor.0.xml()
            );
            assert_eq!(decide(&editor, false).saved(), before, "{name}");
        }
    }

    /// Marking an entry leaves the ones the paragraph has.
    #[test]
    fn a_marked_entry_leaves_the_others_in_its_paragraph() {
        let complex = r#"<w:r><w:rPr><w:vanish/></w:rPr><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> XE "用語" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
        let simple = r#"<w:fldSimple w:instr=" XE &quot;別&quot; "/>"#;
        for (recorded, at) in [
            (false, 0),
            (false, 3),
            (false, 6),
            (true, 0),
            (true, 3),
            (true, 6),
        ] {
            let mut editor = open(&format!(
                "<w:p><w:r><w:t>前</w:t></w:r>{complex}{simple}<w:r><w:t>後</w:t></w:r></w:p>"
            ));
            if recorded {
                record(&mut editor);
            }
            for term in ["一", "二"] {
                editor.caret(0, at);
                WordIndex::mark_index_entry(&mut editor, &MarkEntryDialog::for_text(term)).unwrap();
            }
            let xml = editor.0.xml();
            for term in ["用語", "別", "一", "二"] {
                let marks = xml.matches(&format!("&quot;{term}")).count()
                    + xml.matches(&format!("\"{term}")).count();
                assert_eq!(marks, 1, "{recorded} {at} {term}: {xml}");
            }
        }
    }

    /// Text beside a recorded reference is edited without touching it.
    #[test]
    fn typing_beside_a_recorded_reference_keeps_it() {
        let mut editor = open(&[heading("総則"), plain("本文")].concat());
        record(&mut editor);
        let insert = insertions(1).into_iter().next().unwrap().1;
        insert(&mut editor);
        let field = |xml: &str| {
            let begin = xml
                .find(r#"<w:fldChar w:fldCharType="begin""#)
                .unwrap_or_else(|| panic!("{xml}"));
            let end = xml.find(r#"w:fldCharType="end""#).unwrap();
            xml[begin..end].to_string()
        };
        let before = field(&editor.0.xml());
        let text = |at: usize| {
            Box::new(
                jade_docx_editor::commands::insert_text::InsertTextCommand::new(
                    SelectionRange::collapsed(TextPosition::new(1, at)),
                    "★".into(),
                    None,
                ),
            )
        };
        editor.0.run(text("本総則文".len()));
        editor.0.run(text("本総則".len()));
        editor.0.run(text(0));
        assert_eq!(editor.saved_text(1), "★本総則★文★");
        assert_eq!(field(&editor.0.xml()), before);
        assert_eq!(decide(&editor, false).saved_text(1), "本文");
    }
}

/// A reference to a note without a result is saved with one, once.
#[test]
fn a_note_reference_without_a_result_does_not_grow() {
    let mut made = Editor::open(&[plain("本文"), plain("参照")].concat(), NOTE_STYLES);
    made.caret(0, 6);
    note(&mut made, true, "注");
    let bytes = made.0.document.export_docx().unwrap();
    for empty in [
        simple(r"NOTEREF 注番号 \h", ""),
        complex(r"NOTEREF 注番号 \h", ""),
        r#"<w:fldSimple w:instr=" NOTEREF 注番号 \h "/>"#.to_string(),
        field(r"NOTEREF 注番号 \h").replace("<w:r><w:t>?</w:t></w:r>", ""),
        r#"<w:fldSimple w:instr=" NOTEREF 注番号 \h "><w:r><w:t>9</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>8</w:t></w:r></w:fldSimple>"#.to_string(),
    ] {
        let bytes = common::with_part(&bytes, "word/document.xml", |xml| {
            let at = xml.find("<w:footnoteReference").unwrap();
            let run = xml[..at].rfind("<w:r").unwrap();
            let end = at + xml[at..].find("</w:r>").unwrap() + "</w:r>".len();
            let own = xml.find("参照</w:t></w:r>").unwrap() + "参照</w:t></w:r>".len();
            [
                &xml[..run],
                r#"<w:bookmarkStart w:id="90" w:name="注番号"/>"#,
                &xml[run..end],
                r#"<w:bookmarkEnd w:id="90"/>"#,
                &xml[end..own],
                &empty,
                &xml[own..],
            ]
            .concat()
        });
        let mut saves = vec![bytes];
        for _ in 0..3 {
            let mut editor = Editor(common::Session::new(common::load(saves.last().unwrap())));
            // The note's own paragraph is listed after the first.
            editor.caret(2, 0);
            editor.0.run(Box::new(
                jade_docx_editor::commands::insert_text::InsertTextCommand::new(
                    editor.0.selection.unwrap(),
                    "字".into(),
                    None,
                ),
            ));
            saves.push(editor.0.document.export_docx().unwrap());
        }
        let texts: Vec<String> = (saves.iter().skip(1))
            .map(|bytes| paragraphs(&common::part(bytes, "word/document.xml"))[1].1.clone())
            .collect();
        // Without a saved number only the page shows it.
        let number = if empty.contains(">9<") { "1" } else { "" };
        let expected = ["字", "字字", "字字字"].map(|typed| format!("{typed}参照{number}"));
        assert_eq!(texts, expected, "{empty}");
        assert_eq!(shown(&common::load(saves.last().unwrap()), 2), "字字字参照1", "{empty}");
        let codes = common::part(saves.last().unwrap(), "word/document.xml");
        assert_eq!(codes.matches("NOTEREF").count(), 1, "{empty}: {codes}");
    }
}

/// A symbol in a heading is in its entry, as Word copies it.
#[test]
fn a_heading_with_a_symbol_keeps_it_in_its_entry() {
    let body = [
        plain("目次"),
        r#"<w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t>総</w:t></w:r><w:r><w:sym w:font="Wingdings" w:char="F04A"/></w:r><w:r><w:t>則</w:t></w:r></w:p>"#.to_string(),
    ]
    .concat();
    let mut editor = Editor::open(&body, "");
    editor
        .0
        .document
        .insert_table_of_contents(0, &jade_docx_editor::document::TocOptions::headings(1, 3))
        .unwrap();
    let xml = editor.0.xml();
    assert_eq!(xml.matches(r#"w:char="F04A""#).count(), 2, "{xml}");
    assert_eq!(xml.matches(r#"w:font="Wingdings""#).count(), 2, "{xml}");
}

/// A result edited by hand is shown as edited when the file is opened again,
/// until the field is updated.
#[test]
fn an_edited_result_is_shown_as_edited() {
    let body = [
        r#"<w:p><w:bookmarkStart w:id="1" w:name="Q"/><w:r><w:t>対象</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#.to_string(),
        format!("<w:p>{}</w:p>", complex(r"REF Q \h", "対象")),
    ]
    .concat();
    let mut editor = Editor::open(&body, "");
    editor.caret(1, "対".len());
    editor.0.run(Box::new(
        jade_docx_editor::commands::insert_text::InsertTextCommand::new(
            editor.0.selection.unwrap(),
            "字".into(),
            None,
        ),
    ));
    assert_eq!(shown(&editor.0.document, 1), "対字象");
    let mut again = Editor(common::Session::new(common::load(
        &editor.0.document.export_docx().unwrap(),
    )));
    assert_eq!(shown(&again.0.document, 1), "対字象");
    again.update_fields();
    assert_eq!(shown(&again.0.document, 1), "対象");
}

/// The paragraph that only ends a contents list goes, and the list keeps its
/// end.
#[test]
fn joining_the_paragraph_that_ends_a_list_keeps_the_field_whole() {
    let list = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>総則</w:t></w:r></w:p><w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    for (name, paragraph, backward) in [("Delete", 1, false), ("Backspace", 2, true)] {
        let common::Session {
            mut document,
            mut executor,
            ..
        } = Editor::open(&[list, &plain("本文")].concat(), "").0;
        common::delete_key(
            &mut document,
            &mut executor,
            (paragraph, 0),
            backward,
            &common::document_xml,
        );
        let xml = common::document_xml(&document);
        assert_eq!(
            xml.matches("w:fldCharType=\"end\"").count(),
            1,
            "{name}: {xml}"
        );
        assert_eq!(xml.matches("</w:p>").count(), 2, "{name}: {xml}");
    }
}

/// Bold on a paragraph that is only a reference to a symbol.
#[test]
fn a_paragraph_of_one_symbol_result_can_be_formatted() {
    let symbol = complex(r"REF Q \h", "?").replace(
        "<w:t>?</w:t>",
        r#"<w:sym w:font="Wingdings" w:char="F04A"/>"#,
    );
    let mut editor = Editor::open(&format!("<w:p>{symbol}</w:p>"), "");
    let end = editor.0.document.rendered_paragraph_len(0);
    editor
        .apply_command(
            jade_docx_headless_api::HeadlessCommand::SetBold {
                start_paragraph: 0,
                start_offset: 0,
                end_paragraph: 0,
                end_offset: end,
                value: true,
            },
            false,
        )
        .unwrap();
    let xml = editor.0.xml();
    assert!(xml.contains(r#"<w:rPr><w:b/></w:rPr><w:sym "#), "{xml}");
    assert_eq!(xml.matches("<w:fldChar ").count(), 3, "{xml}");
}

/// An edit of a result with a picture in it is undone and made again.
#[test]
fn an_edit_beside_a_picture_in_a_result_can_be_redone() {
    let picture = common::floating_picture("図", "", "");
    let body = format!(
        "<w:p><w:r><w:t>前</w:t></w:r>{}</w:p>",
        complex(r"REF Q \h", "結果").replace(
            "<w:r><w:t>結果</w:t></w:r>",
            &format!("<w:r><w:t>結</w:t></w:r>{picture}<w:r><w:t>果</w:t></w:r>"),
        )
    );
    for recording in [false, true] {
        for at in ["前", "前結", "前結果"].map(str::len) {
            for paragraph_break in [false, true] {
                let mut editor = Editor(common::Session::open(
                    &body,
                    &[("image1.png", common::png())],
                ));
                if recording {
                    editor
                        .apply_command(
                            serde_json::from_value(serde_json::json!({
                                "type": "start_change_tracking", "author": "甲"
                            }))
                            .unwrap(),
                            false,
                        )
                        .unwrap();
                }
                let before = editor.0.xml();
                editor.caret(0, at);
                let range = editor.0.selection.unwrap();
                editor.0.run(if paragraph_break {
                    Box::new(jade_docx_editor::commands::insert_paragraph_break::InsertParagraphBreakCommand::new(range))
                } else {
                    Box::new(jade_docx_editor::commands::insert_text::InsertTextCommand::new(
                        range,
                        "字".into(),
                        None,
                    ))
                });
                let after = editor.0.xml();
                assert_eq!(after.matches("<w:drawing>").count(), 1, "{after}");
                editor.0.undo();
                assert_eq!(editor.0.xml(), before);
                editor.0.redo();
                assert_eq!(editor.0.xml(), after);
            }
        }
    }
}

/// A replacement over several paragraphs, the first of which has a note
/// before the range.
#[test]
fn a_replacement_over_paragraphs_goes_where_the_range_is() {
    let mut editor = Editor::open(&["前文と本文", "中間", "末尾の文"].map(plain).concat(), "");
    editor.caret(0, "前".len());
    note(&mut editor, true, "注");
    let start = editor.0.document.rendered_paragraph_len(0) - "文".len();
    // The note's own paragraph is listed after the one it is in.
    let last = 3;
    editor
        .send(serde_json::json!([{
            "type": "replace_range", "start_paragraph": 0, "start_offset": start,
            "end_paragraph": last, "end_offset": "末".len(), "text": "新",
        }]))
        .unwrap();
    assert_eq!(editor.texts()[0], "前文と本新尾の文");
}

/// A contents list saved as one `w:fldSimple`, in a control and a
/// `w:customXml` inside a paragraph with text on both sides: updating it
/// needs paragraphs, which what is inside a paragraph cannot hold.
#[test]
fn a_contents_list_inside_a_paragraph_updates_in_its_containers() {
    let simple = r#"<w:fldSimple w:instr="TOC \o &quot;1-1&quot; \u"><w:r><w:t>旧目次</w:t></w:r></w:fldSimple>"#;
    let complex = field(r#"TOC \o "1-1" \u"#).replace('?', "旧目次");
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let heading = r#"<w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t>総則</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t>定義</w:t></w:r></w:p>"#;
    let control =
        r#"<w:sdtPr><w:alias w:val="欄"/><w:tag w:val="contents"/><w:id w:val="42"/></w:sdtPr>"#;
    let custom = r#"<w:customXmlPr><w:attr w:name="source" w:val="original"/></w:customXmlPr>"#;
    for toc in [simple, &complex] {
        let content = format!(
            r#"<w:customXml w:element="part" w:uri="urn:test">{custom}{}{toc}{}</w:customXml>"#,
            run("内前"),
            run("内後")
        );
        let body = format!(
            r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr>{}<w:bookmarkStart w:id="7" w:name="外"/><w:sdt>{control}<w:sdtContent>{content}</w:sdtContent></w:sdt><w:bookmarkEnd w:id="7"/>{}</w:p>{heading}"#,
            run("外前"),
            run("外後")
        );
        for name in ["F9", "目次の更新"] {
            let update = |editor: &mut Editor| match name {
                "F9" => editor.update_fields(),
                _ => editor.0.run(Box::new(
                    jade_docx_editor::commands::insert_toc::UpdateTableOfContentsCommand::new(),
                )),
            };
            let mut editor = Editor::open(&body, "");
            let before = editor.0.xml();
            update(&mut editor);
            let texts = |editor: &Editor| -> Vec<String> {
                editor.saved().into_iter().map(|(_, text)| text).collect()
            };
            let lines = texts(&editor);
            assert_eq!(lines.len(), 6, "{name}: {lines:?}");
            assert_eq!(lines[0], "外前", "{name}");
            assert!(
                lines[1].starts_with("内前") && lines[1].contains("総則"),
                "{name}: {lines:?}"
            );
            assert!(
                lines[2].contains("定義") && lines[2].ends_with("内後"),
                "{name}: {lines:?}"
            );
            assert_eq!(lines[3..], ["外後", "総則", "定義"], "{name}");
            let xml = editor.0.xml();
            assert!(!xml.contains("旧目次"), "{name}: {xml}");
            for kept in [
                control,
                custom,
                r#"<w:bookmarkStart w:id="7" w:name="外"/>"#,
            ] {
                assert_eq!(xml.matches(kept).count(), 1, "{name}: {kept} in {xml}");
            }
            assert_eq!(
                xml.matches(r#"<w:jc w:val="right"/>"#).count(),
                4,
                "{name}: {xml}"
            );
            let list =
                &xml[xml.find("<w:sdtContent>").unwrap()..xml.find("</w:sdtContent>").unwrap()];
            assert_eq!(
                list.matches(r#""begin""#).count(),
                list.matches(r#""end""#).count(),
                "{name}: {list}"
            );
            editor.0.undo();
            assert_eq!(editor.0.xml(), before, "{name}");
            editor.0.redo();
            assert_eq!(editor.0.xml(), xml, "{name}");
            // Updated once more, it has blocks around it already.
            let mut again = Editor(common::Session::new(editor.0.reopened()));
            update(&mut again);
            assert_eq!(texts(&again), lines, "{name}");
        }
    }
}

/// Only a rich-text control that may be edited can hold the paragraphs of a
/// contents list; around the text of a numbered paragraph they would shift
/// the numbers after it.
#[test]
fn a_contents_list_a_paragraph_cannot_give_way_to_is_refused() {
    let toc = field(r#"TOC \o "1-1" \u"#).replace('?', "旧目次");
    let control = |properties: &str| {
        format!(
            r#"<w:sdt><w:sdtPr><w:id w:val="42"/>{properties}</w:sdtPr><w:sdtContent>{toc}</w:sdtContent></w:sdt>"#
        )
    };
    let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let own = |properties: &str| format!("<w:p>{}</w:p>", control(properties));
    let item = r#"<w:listItem w:displayText="a" w:value="a"/>"#;
    let store = r#"w:storeItemID="{00000000-0000-0000-0000-000000000000}""#;
    let refused = [
        own("<w:text/>"),
        own(r#"<w:text w:multiLine="1"/>"#),
        own(&format!("<w:dropDownList>{item}</w:dropDownList>")),
        own(&format!("<w:comboBox>{item}</w:comboBox>")),
        own(r#"<w:date><w:dateFormat w:val="yyyy"/></w:date>"#),
        own("<w:picture/>"),
        own(r#"<w14:checkbox xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"/>"#),
        own(&format!(r#"<w:dataBinding w:xpath="/a/b" {store}/>"#)),
        own(r#"<w:lock w:val="contentLocked"/>"#),
        own(r#"<w:lock w:val="sdtContentLocked"/>"#),
        // The control around it counts as its own does.
        own("").replace(&toc, &control("<w:text/>")),
        own("<w:text/>").replace(&toc, &control("")),
        listed(0, &format!("{}{}{}", run("前"), control(""), run("後"))),
    ];
    let allowed = [
        own(""),
        own("<w:richText/>"),
        own(r#"<w:lock w:val="sdtLocked"/>"#),
        listed(0, &format!("{}{}", run("前"), control(""))),
        format!("<w:p>{}{}{}</w:p>", run("前"), control(""), run("後")),
    ];
    let update = |editor: &mut Editor| {
        editor.0.try_run(Box::new(
            jade_docx_editor::commands::insert_toc::UpdateTableOfContentsCommand::new(),
        ))
    };
    for (list, updates) in
        (refused.iter().map(|body| (body, false))).chain(allowed.iter().map(|body| (body, true)))
    {
        let body = format!("{list}{}{}", heading("総則"), heading("定義"));
        let mut editor = Editor::open(&body, "");
        let before = editor.0.xml();
        assert_eq!(update(&mut editor).is_ok(), updates, "{list}");
        assert_eq!(editor.0.xml() != before, updates, "{list}");
        assert_eq!(editor.0.executor.undo_depth(), usize::from(updates));

        let mut editor = Editor::open(&body, "");
        editor.update_fields();
        assert_eq!(editor.0.xml() != before, updates, "F9: {list}");
        let steps = editor.0.executor.undo_depth();
        assert_eq!(steps, usize::from(updates), "F9: {list}");
    }
}

/// F9 with nothing to change leaves the document and its undo steps alone.
#[test]
fn an_update_that_changes_nothing_is_no_undo_step() {
    let toc = field(r#"TOC \o "1-1" \u"#).replace('?', "旧目次");
    let cell = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:p>{toc}</w:p></w:tc></w:tr></w:tbl>"#
    );
    let link = format!(
        r#"<w:p><w:hyperlink w:anchor="x"><w:sdt><w:sdtPr><w:id w:val="42"/></w:sdtPr><w:sdtContent>{toc}</w:sdtContent></w:sdt></w:hyperlink></w:p>"#
    );
    let inserted = format!(
        r#"<w:p><w:sdt><w:sdtPr><w:id w:val="42"/></w:sdtPr><w:sdtContent><w:ins w:id="7" w:author="A" w:date="2026-01-01T00:00:00Z">{toc}</w:ins></w:sdtContent></w:sdt></w:p>"#
    );
    for list in [cell, link, inserted, plain("本文")] {
        let mut editor = Editor::open(&format!("{list}{}", heading("総則")), "");
        send(
            &mut editor,
            serde_json::json!([{ "type": "insert_text", "paragraph": 1, "offset": 0, "text": "新" }]),
        );
        let before = editor.0.xml();
        editor.update_fields();
        assert_eq!(editor.0.xml(), before, "{list}");
        assert_eq!(editor.0.executor.undo_depth(), 1, "{list}");
        editor.0.undo();
        assert_ne!(editor.0.xml(), before, "{list}");
    }
    // A second update makes the list, and the number, it has already.
    let body = format!(
        r#"<w:p>{toc}</w:p>{}<w:p><w:bookmarkStart w:id="3" w:name="_Ref3"/><w:r><w:t>後</w:t></w:r><w:bookmarkEnd w:id="3"/></w:p><w:p>{}</w:p>"#,
        heading("総則"),
        field(r"REF _Ref3 \h")
    );
    let mut editor = Editor::open(&body, "");
    editor.update_fields();
    let updated = editor.0.xml();
    editor.update_fields();
    assert_eq!(editor.0.executor.undo_depth(), 1);
    assert_eq!(editor.0.xml(), updated);
}

/// Word reads a run with a whole field and the text around it in it, and a
/// field whose code has another field in it.
#[test]
fn an_edit_beside_fields_that_share_a_run_leaves_them_whole() {
    let char = |kind: &str| format!(r#"<w:fldChar w:fldCharType="{kind}"/>"#);
    let shared = format!(
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>まえがき</w:t>{0}<w:instrText> NUMPAGES </w:instrText>{1}<w:t>42</w:t>{2}<w:t>中</w:t>{0}<w:instrText> SEQ 図 </w:instrText>{1}<w:t>7</w:t>{2}<w:t>後</w:t></w:r></w:p>"#,
        char("begin"),
        char("separate"),
        char("end")
    );
    let nested = format!(
        r#"<w:p>{}<w:r><w:t>末</w:t></w:r></w:p>"#,
        field(r#"IF X = "東" "可" "否""#)
            .replace('?', "否")
            .replace(
                "IF X",
                r#"IF </w:instrText></w:r>MERGE<w:r><w:instrText xml:space="preserve">"#
            )
            .replace("MERGE", &field("MERGEFIELD 状態").replace('?', "東"))
    );
    let mut editor = Editor::open(&format!("{shared}{nested}"), "");
    let kept = |editor: &Editor| {
        let xml = editor.0.xml();
        [
            "NUMPAGES",
            "SEQ 図",
            "IF ",
            "MERGEFIELD 状態",
            r#" = "東" "可" "否""#,
            "42",
            ">7<",
            ">東<",
            ">否<",
        ]
        .map(|text| xml.matches(text).count())
    };
    let before = kept(&editor);
    let original = editor.0.xml();
    let edit = |editor: &mut Editor, paragraph, from, to, text: &str| {
        editor.select((paragraph, from), (paragraph, to));
        let range = editor.0.selection.unwrap();
        editor.0.run(Box::new(
            jade_docx_editor::commands::insert_text::InsertTextCommand::new(
                range,
                text.to_string(),
                None,
            ),
        ));
    };
    edit(&mut editor, 0, 3, 9, "EDIT");
    edit(&mut editor, 1, 0, 0, "頭");
    assert_eq!(editor.saved_text(0), "まEDITき42中7後");
    assert_eq!(editor.saved_text(1), "頭東否末");
    assert_eq!(kept(&editor), before);
    let edited = editor.0.xml();
    editor.0.undo();
    editor.0.undo();
    assert_eq!(kept(&editor), before);
    assert_eq!(paragraphs(&editor.0.xml()), paragraphs(&original));
    editor.0.redo();
    editor.0.redo();
    assert_eq!(editor.0.xml(), edited);
    let reopened = Editor(common::Session::new(editor.0.reopened()));
    assert_eq!(kept(&reopened), before);
    assert_eq!(reopened.saved(), editor.saved());
}

/// Text typed at the start of a paragraph that is one page number without a
/// saved result goes before it, and at its end behind it.
#[test]
fn text_typed_beside_a_page_number_alone_is_on_the_carets_side() {
    let body = format!(
        "<w:p>{}</w:p>",
        field("PAGE").replace("<w:r><w:t>?</w:t></w:r>", "")
    );
    let mut editor = Editor::open(&body, "");
    editor.caret(0, 0);
    editor.0.run(Box::new(
        jade_docx_editor::commands::insert_text::InsertTextCommand::new(
            editor.0.selection.unwrap(),
            "頁".into(),
            None,
        ),
    ));
    let xml = common::document_xml(&editor.0.document);
    assert!(xml.find("頁") < xml.find("fldChar"), "{xml}");
}

/// What is left of a result in several formats is all that the reference
/// shows, also when the file is opened again.
#[test]
fn a_reference_cut_from_its_start_shows_what_is_left() {
    let result = r#"<w:r><w:t>第</w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>三</w:t></w:r><w:r><w:t>条</w:t></w:r>"#;
    for code in ["REF 対象", "PAGEREF 対象", "SEQ 図"] {
        let body = [
            r#"<w:p><w:bookmarkStart w:id="1" w:name="対象"/><w:r><w:t>第四条</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#.to_string(),
            format!("<w:p>{}</w:p>", field(code).replace("<w:r><w:t>?</w:t></w:r>", result)),
        ]
        .concat();
        let mut editor = Editor::open(&body, "");
        editor.select((1, 0), (1, "第三".len()));
        editor.0.run(Box::new(
            jade_docx_editor::commands::insert_text::InsertTextCommand::new(
                editor.0.selection.unwrap(),
                String::new(),
                None,
            ),
        ));
        assert_eq!(shown(&editor.0.document, 1), "条", "{code}");
        let saved = common::load(&editor.0.document.export_docx().unwrap());
        assert_eq!(shown(&saved, 1), "条", "{code} reopened");
    }
}

/// Enter in a simple field whose result starts with a run that holds nothing,
/// or has one between two others, leaves the field whole over both paragraphs.
#[test]
fn enter_in_a_result_with_runs_that_hold_nothing_keeps_the_field_whole() {
    const EMPTY: &str = "<w:r><w:t></w:t></w:r>";
    let text = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    for result in [
        [EMPTY.to_string(), text("第三"), text("条")].concat(),
        [text("第三"), EMPTY.to_string(), text("条")].concat(),
        [text("第三"), text("条"), EMPTY.to_string()].concat(),
    ] {
        let body = format!(
            r#"<w:p><w:r><w:t>前</w:t></w:r><w:fldSimple w:instr=" QUOTE x ">{result}</w:fldSimple><w:r><w:t>後</w:t></w:r></w:p>"#
        );
        for offset in (0..="前第三条後".len()).step_by(3) {
            let mut editor = Editor::open(&body, "");
            let caret = SelectionRange::collapsed(TextPosition::new(0, offset));
            editor
                .0
                .run(Box::new(jade_docx_editor::commands::insert_paragraph_break::InsertParagraphBreakCommand::new(caret)));
            let xml = editor.0.xml();
            let count = |kind: &str| xml.matches(&format!(r#"fldCharType="{kind}""#)).count();
            assert_eq!(count("begin"), count("end"), "{offset}: {xml}");
            assert_eq!(
                count("begin") + xml.matches("<w:fldSimple").count(),
                1,
                "{offset}: {xml}"
            );
            let texts: String = editor.saved().into_iter().map(|(_, text)| text).collect();
            assert_eq!(texts, "前第三条後", "{offset}: {xml}");
            editor.0.undo();
            assert_eq!(editor.saved_text(0), "前第三条後", "{offset}: undo");
        }
    }
}

/// F9 with everything selected updates the tables of contents and every
/// other field together, or, with the entries left, all but those.
#[test]
fn an_update_of_a_selection_takes_its_tables_and_its_other_fields() {
    use jade_docx_editor::fields::{fields_at, FieldUpdate};

    let toc = |code: &str| format!("<w:p>{}</w:p>", field(code).replace('?', "旧目次"));
    let body = [
        toc(r#"TOC \o "1-1" \u"#),
        toc(r#"TOC \o "1-1" \n \u"#),
        heading("総則"),
        heading("定義"),
        r#"<w:p><w:bookmarkStart w:id="3" w:name="_Ref3"/><w:r><w:t>新条</w:t></w:r><w:bookmarkEnd w:id="3"/></w:p>"#.into(),
        plain("本文"),
        format!("<w:p>{}</w:p>", complex(r"REF _Ref3 \h", "旧条")),
    ]
    .concat();
    let open = || {
        let mut made = Editor::open(&body, NOTE_STYLES);
        let at = made.0.document.paragraph_count() - 2;
        made.caret(at, 6);
        note(&mut made, true, "注");
        let bytes = made.0.document.export_docx().unwrap();
        let package = common::with_part(&bytes, "word/footnotes.xml", |text| {
            let run = text[..text.find("注").unwrap()].rfind("<w:r>").unwrap();
            [
                &text[..run],
                &complex(r"REF _Ref3 \h", "旧条"),
                &text[run..],
            ]
            .concat()
        });
        Editor(common::Session::new(common::load(&package)))
    };
    let update = |editor: &mut Editor, update| {
        let selection = editor.0.selection.unwrap();
        let environment = FieldEnvironment {
            update,
            ..FieldEnvironment::default()
        };
        editor.0.run(Box::new(FieldCommand::update(
            FieldScope::Selection(selection),
            environment,
        )));
    };
    let everything = |editor: &Editor| {
        let last = editor.0.document.paragraph_count() - 1;
        (
            (0, 0),
            (last, editor.0.document.rendered_paragraph_len(last)),
        )
    };
    for kind in [FieldUpdate::All, FieldUpdate::TablePageNumbers] {
        let mut editor = open();
        let (from, to) = everything(&editor);
        editor.select(from, to);
        assert_eq!(
            fields_at(&editor.0.document, editor.0.selection.unwrap()).len(),
            4
        );
        let (body, notes) = (editor.0.xml(), editor.part("word/footnotes.xml"));
        update(&mut editor, kind);
        let xml = editor.0.xml();
        assert!(!xml.contains("旧条"), "{kind:?}");
        assert!(
            !editor.part("word/footnotes.xml").contains("旧条"),
            "{kind:?}"
        );
        let left = if kind == FieldUpdate::All { 0 } else { 2 };
        assert_eq!(xml.matches("旧目次").count(), left, "{kind:?}");
        // All of it is still selected, for what is done next.
        let (from, to) = everything(&editor);
        let selection = editor.0.selection.unwrap();
        assert_eq!((selection.anchor.paragraph, selection.anchor.offset), from);
        assert_eq!((selection.focus.paragraph, selection.focus.offset), to);
        update(&mut editor, kind);
        assert_eq!(editor.0.executor.undo_depth(), 1, "{kind:?}");
        editor.0.undo();
        assert_eq!(editor.0.xml(), body, "{kind:?}");
        assert_eq!(editor.part("word/footnotes.xml"), notes, "{kind:?}");
        editor.0.redo();
        assert_eq!(editor.0.xml(), xml, "{kind:?}");
    }

    // A selection that ends in the second table takes both, and nothing after.
    let mut editor = open();
    editor.select((0, 0), (1, 3));
    update(&mut editor, FieldUpdate::All);
    assert!(!editor.0.xml().contains("旧目次"));
    assert!(editor.0.xml().contains("旧条"));

    // A caret in a note updates the field it is at.
    let mut editor = open();
    let note = (0..editor.0.document.paragraph_count())
        .find(|&index| {
            editor
                .0
                .document
                .rendered_paragraph_text(index)
                .contains("注")
        })
        .unwrap();
    let text = editor.0.document.rendered_paragraph_text(note);
    let body = editor.0.xml();
    editor.caret(note, text.find("旧条").unwrap() + 3);
    update(&mut editor, FieldUpdate::All);
    assert!(!editor.part("word/footnotes.xml").contains("旧条"));
    assert_eq!(editor.0.xml(), body);
    // Page numbers alone are no reason to touch a reference to a text.
    let mut editor = open();
    let (from, to) = everything(&editor);
    editor.select(from, to);
    update(&mut editor, FieldUpdate::PageNumbers);
    assert_eq!(editor.0.executor.undo_depth(), 0);
}

/// A bookmark left around a reference to itself, as deleting what was
/// between them does: each update wrote the result into itself again.
#[test]
fn a_reference_inside_its_own_bookmark_does_not_grow() {
    let held = |id: u32, name: &str, text: &str, code: &str| {
        format!(
            r#"<w:p><w:bookmarkStart w:id="{id}" w:name="{name}"/><w:r><w:t>{text}</w:t></w:r>{}<w:bookmarkEnd w:id="{id}"/></w:p>"#,
            complex(code, "旧")
        )
    };
    for body in [
        held(3, "_Ref3", "甲", r"REF _Ref3 \h"),
        // By way of each other.
        held(3, "_Ref3", "甲", r"REF _Ref4 \h") + &held(4, "_Ref4", "乙", r"REF _Ref3 \h"),
    ] {
        let mut editor = Editor::open(&(body + &plain("本文")), "");
        let before = editor.0.xml();
        editor.update_fields();
        assert_eq!(editor.0.xml(), before);
        assert_eq!(editor.0.executor.undo_depth(), 0);
    }
    // One around a reference to another place follows that place.
    let body = held(3, "_Ref3", "甲", r"REF _Ref4 \h")
        + r#"<w:p><w:bookmarkStart w:id="4" w:name="_Ref4"/><w:r><w:t>乙</w:t></w:r><w:bookmarkEnd w:id="4"/></w:p>"#
        + &format!("<w:p>{}</w:p>", complex(r"REF _Ref3 \h", "旧"));
    let mut editor = Editor::open(&body, "");
    editor.update_fields();
    assert_eq!(editor.0.document.rendered_paragraph_text(2), "甲乙");
}
