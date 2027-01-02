//! 目次 as Word makes it: the document's own styles found by name and added
//! when missing, tables Word wrote updated without damage, numbered
//! headings, the caret, the gallery's tables and the page numbers.

use std::io::{Read, Write};
use std::path::PathBuf;

use jade_docx_editor::commands::document_edit::DocumentEditCommand;
use jade_docx_editor::commands::insert_text::InsertTextCommand;
use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::document::TocOptions;
use jade_docx_editor::word_document::{BuiltInToc, ReferenceStyle, RevisionSession, WordDocument};
use jade_selection::{SelectionRange, TextPosition};

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const JAPANESE: &str =
    r#"<w:rFonts w:ascii="Century" w:eastAsia="ＭＳ 明朝" w:hAnsi="Century"/><w:sz w:val="21"/>"#;
const WESTERN: &str = r#"<w:rFonts w:ascii="Calibri" w:eastAsia="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/><w:lang w:val="en-US" w:eastAsia="en-US"/>"#;

fn load(bytes: &[u8]) -> WordDocument {
    futures::executor::block_on(WordDocument::load(bytes, &Default::default())).expect("load")
}

fn fixture(name: &str) -> WordDocument {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../public/fixtures")
        .join(name);
    load(&std::fs::read(path).unwrap())
}

fn part(document: &WordDocument, name: &str) -> String {
    let exported = document.export_docx().expect("export");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(exported)).expect("zip");
    let mut xml = String::new();
    archive
        .by_name(name)
        .expect("part")
        .read_to_string(&mut xml)
        .expect("read");
    xml
}

/// A package with `styles` (the children of `w:styles`), `body` and, when
/// given, the children of `w:numbering`.
fn package(styles: &str, body: &str, numbering: Option<&str>) -> Vec<u8> {
    let relationship = |id: u32, kind: &str, target: &str| {
        format!(
            r#"<Relationship Id="rId{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"/>"#
        )
    };
    let relationships = |inner: String| {
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{inner}</Relationships>"#
        )
    };
    let content = |part: &str| {
        format!(
            r#"<Override PartName="/word/{part}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{}+xml"/>"#,
            if part == "document" {
                "document.main"
            } else {
                part
            }
        )
    };
    let mut parts = vec![
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{}{}{}</Types>"#,
                content("document"),
                content("styles"),
                numbering.map_or(String::new(), |_| content("numbering")),
            ),
        ),
        (
            "_rels/.rels",
            relationships(relationship(1, "officeDocument", "word/document.xml")),
        ),
        (
            "word/_rels/document.xml.rels",
            relationships(
                relationship(1, "styles", "styles.xml")
                    + &numbering.map_or(String::new(), |_| {
                        relationship(2, "numbering", "numbering.xml")
                    }),
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {W}><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1985" w:right="1701" w:bottom="1701" w:left="1701" w:header="851" w:footer="992" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            ),
        ),
        (
            "word/styles.xml",
            format!("<w:styles {W}>{styles}</w:styles>"),
        ),
    ];
    if let Some(numbering) = numbering {
        parts.push((
            "word/numbering.xml",
            format!("<w:numbering {W}>{numbering}</w:numbering>"),
        ));
    }
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, xml) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The styles of a document: the run defaults, Normal under `normal`,
/// headings 1 to 3 under `heading`'s ids, then `more`.
fn styles(defaults: &str, normal: &str, heading: &str, properties: &str, more: &str) -> String {
    let headings: String = (1..=3)
        .map(|level| {
            format!(
                r#"<w:style w:type="paragraph" w:styleId="{heading}{level}"><w:name w:val="heading {level}"/><w:basedOn w:val="{normal}"/><w:next w:val="{normal}"/><w:pPr><w:keepNext/>{}<w:outlineLvl w:val="{}"/></w:pPr></w:style>"#,
                properties.replace("LEVEL", &(level - 1).to_string()),
                level - 1
            )
        })
        .collect();
    format!(
        r#"<w:docDefaults><w:rPrDefault><w:rPr>{defaults}</w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="{normal}"><w:name w:val="Normal"/></w:style>{headings}{more}"#
    )
}

/// Everything between `<w:style … w:styleId="id">` and its end tag.
fn definition(styles: &str, id: &str) -> String {
    let at = styles
        .find(&format!(r#"w:styleId="{id}""#))
        .unwrap_or_else(|| panic!("no style {id}: {styles}"));
    let start = at + styles[at..].find('>').unwrap() + 1;
    let end = start + styles[start..].find("</w:style>").unwrap();
    styles[start..end].to_string()
}

#[test]
fn a_reference_style_is_found_by_name_whatever_its_id() {
    // Japanese Word's `toc 1` is `11`; public/fixtures/toc.docx is its file.
    let mut document = fixture("toc.docx");
    let before = part(&document, "word/styles.xml");
    assert_eq!(
        document.ensure_reference_style(ReferenceStyle::Toc(1)),
        Some("11".to_string())
    );
    assert_eq!(
        document.ensure_reference_style(ReferenceStyle::Hyperlink),
        Some("aa".to_string())
    );
    assert_eq!(part(&document, "word/styles.xml"), before, "nothing added");
    // A style whose id reads like the built-in's but is named otherwise is
    // not it.
    let own = r#"<w:style w:type="paragraph" w:styleId="TOC1"><w:name w:val="My list"/></w:style>"#;
    let mut document = load(&package(
        &styles(WESTERN, "Normal", "Heading", "", own),
        "<w:p/>",
        None,
    ));
    let id = document
        .ensure_reference_style(ReferenceStyle::Toc(1))
        .unwrap();
    assert_eq!(id, "TOC11");
    let xml = part(&document, "word/styles.xml");
    assert!(definition(&xml, "TOC1").contains("My list"));
    assert!(definition(&xml, &id).contains(r#"<w:name w:val="toc 1"/>"#));
}

#[test]
fn missing_reference_styles_get_japanese_words_definitions() {
    let mut document = load(&package(&styles(JAPANESE, "a", "", "", ""), "<w:p/>", None));
    let ids: Vec<String> = [
        ReferenceStyle::Toc(1),
        ReferenceStyle::Toc(2),
        ReferenceStyle::Toc(3),
        ReferenceStyle::TocHeading,
        ReferenceStyle::TableOfFigures,
        ReferenceStyle::Caption,
        ReferenceStyle::Index(1),
        ReferenceStyle::Index(2),
        ReferenceStyle::IndexHeading,
        ReferenceStyle::ToaHeading,
        ReferenceStyle::TableOfAuthorities,
        ReferenceStyle::Hyperlink,
    ]
    .into_iter()
    .map(|style| {
        let id = document.ensure_reference_style(style).expect("a style");
        assert_eq!(document.ensure_reference_style(style), Some(id.clone()));
        id
    })
    .collect();
    assert_eq!(ids[..3], ["11", "21", "31"]);
    let distinct: std::collections::BTreeSet<_> = ids.iter().collect();
    assert_eq!(distinct.len(), ids.len(), "{ids:?}");
    let xml = part(&document, "word/styles.xml");
    let toc_1 = definition(&xml, "11");
    assert!(toc_1.contains(r#"<w:basedOn w:val="a"/><w:next w:val="a"/><w:autoRedefine/><w:uiPriority w:val="39"/>"#), "{toc_1}");
    assert!(!toc_1.contains("<w:pPr>"), "{toc_1}");
    assert!(definition(&xml, "21")
        .contains(r#"<w:pPr><w:ind w:leftChars="100" w:left="210"/></w:pPr>"#));
    assert!(definition(&xml, "31")
        .contains(r#"<w:pPr><w:ind w:leftChars="200" w:left="420"/></w:pPr>"#));
    let heading = definition(&xml, &ids[3]);
    assert!(heading.contains(r#"<w:basedOn w:val="1"/>"#), "{heading}");
    assert!(
        heading.contains(r#"<w:outlineLvl w:val="9"/>"#),
        "{heading}"
    );
    assert!(!heading.contains("numPr"), "{heading}");
    assert!(definition(&xml, &ids[8]).contains(&format!(r#"<w:next w:val="{}"/>"#, ids[6])));
    assert!(xml.contains(&format!(
        r#"<w:style w:type="character" w:styleId="{}">"#,
        ids[11]
    )));
    // They are styles of the reread file too.
    let reread = load(&document.export_docx().unwrap());
    assert_eq!(
        reread.reference_style_id(ReferenceStyle::Toc(2)).as_deref(),
        Some("21")
    );
}

#[test]
fn missing_reference_styles_get_western_words_definitions() {
    let mut document = load(&package(
        &styles(WESTERN, "Normal", "Heading", "", ""),
        "<w:p/>",
        None,
    ));
    for (style, id) in [
        (ReferenceStyle::Toc(1), "TOC1"),
        (ReferenceStyle::Toc(3), "TOC3"),
        (ReferenceStyle::TableOfFigures, "TableofFigures"),
        (ReferenceStyle::Index(1), "Index1"),
        (ReferenceStyle::Hyperlink, "Hyperlink"),
    ] {
        assert_eq!(document.ensure_reference_style(style).as_deref(), Some(id));
    }
    let xml = part(&document, "word/styles.xml");
    assert!(definition(&xml, "TOC1").contains(r#"<w:pPr><w:spacing w:after="100"/></w:pPr>"#));
    assert!(definition(&xml, "TOC3")
        .contains(r#"<w:pPr><w:spacing w:after="100"/><w:ind w:left="440"/></w:pPr>"#));
    assert!(definition(&xml, "Index1").contains(r#"<w:ind w:left="220" w:hanging="220"/>"#));
}

fn paragraph(style: Option<&str>, text: &str) -> String {
    let properties = style.map_or(String::new(), |style| {
        format!(r#"<w:pPr><w:pStyle w:val="{style}"/></w:pPr>"#)
    });
    format!(r#"<w:p>{properties}<w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

/// Contract headings over three levels, as Japanese Word names them.
fn contract() -> String {
    [
        (Some("1"), "総則"),
        (Some("2"), "目的"),
        (None, "本契約の目的を定める。"),
        (Some("2"), "定義"),
        (Some("1"), "秘密保持"),
        (Some("3"), "除外"),
        (None, "以上"),
    ]
    .into_iter()
    .map(|(style, text)| paragraph(style, text))
    .collect()
}

/// `toc 1` to `toc 3` under Japanese Word's ids.
fn toc_styles() -> String {
    (1..=3)
        .map(|level| {
            format!(
                r#"<w:style w:type="paragraph" w:styleId="{level}1"><w:name w:val="toc {level}"/><w:basedOn w:val="a"/><w:next w:val="a"/><w:pPr><w:ind w:leftChars="{}" w:left="{}"/></w:pPr></w:style>"#,
                (level - 1) * 100,
                (level - 1) * 210
            )
        })
        .collect()
}

fn japanese(more: &str, body: &str) -> WordDocument {
    load(&package(&styles(JAPANESE, "a", "", "", more), body, None))
}

fn toc_options() -> TocOptions {
    TocOptions::headings(1, 3)
}

fn text(document: &WordDocument, paragraph: usize) -> String {
    document
        .paragraph(paragraph)
        .unwrap()
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect()
}

fn texts(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .map(|index| text(document, index))
        .collect()
}

fn style(document: &WordDocument, paragraph: usize) -> Option<String> {
    document
        .paragraph(paragraph)?
        .properties
        .as_ref()?
        .style
        .as_deref()
        .map(str::to_string)
}

/// The `w:p` elements of a part, by their XML.
fn paragraphs_xml(xml: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = xml;
    while let Some(at) = rest.find("<w:p") {
        let tail = &rest[at..];
        if !matches!(tail.as_bytes()[4], b' ' | b'>' | b'/') {
            rest = &tail[4..];
            continue;
        }
        let open = tail.find('>').unwrap();
        let end = if tail.as_bytes()[open - 1] == b'/' {
            open + 1
        } else {
            tail.find("</w:p>").unwrap() + "</w:p>".len()
        };
        found.push(&tail[..end]);
        rest = &tail[end..];
    }
    found
}

/// Every style a paragraph or a run names is one the package defines, and
/// every field that opens closes.
#[track_caller]
fn assert_sound(document: &WordDocument) {
    let xml = part(document, "word/document.xml");
    let styles = part(document, "word/styles.xml");
    for tag in ["w:pStyle", "w:rStyle"] {
        for named in xml.split(&format!(r#"<{tag} w:val=""#)).skip(1) {
            let id = &named[..named.find('"').unwrap()];
            assert!(
                styles.contains(&format!(r#"w:styleId="{id}""#)),
                "{tag} {id} is undefined"
            );
        }
    }
    let count = |kind: &str| xml.matches(&format!(r#"w:fldCharType="{kind}""#)).count();
    assert_eq!(count("begin"), count("end"), "{xml}");
    let reread = load(&document.export_docx().unwrap());
    assert_eq!(texts(&reread), texts(document));
}

#[test]
fn entries_use_the_documents_own_toc_styles() {
    let mut document = japanese(&toc_styles(), &contract());
    assert_eq!(
        document
            .insert_table_of_contents(0, &toc_options())
            .unwrap(),
        5
    );
    let styles: Vec<_> = (1..=5).map(|index| style(&document, index)).collect();
    assert_eq!(
        styles,
        ["11", "21", "21", "11", "31"].map(|id| Some(id.to_string()))
    );
    assert_sound(&document);
    let xml = part(&document, "word/document.xml");
    // What Word writes for an entry (public/fixtures/toc.docx).
    let id = document
        .reference_style_id(ReferenceStyle::Hyperlink)
        .unwrap();
    let entry = paragraphs_xml(&xml)[2];
    assert_eq!(
        entry,
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="21"/><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="8494"/></w:tabs><w:rPr><w:noProof/></w:rPr></w:pPr><w:hyperlink w:anchor="_Toc2" w:history="1"><w:r><w:rPr><w:rStyle w:val="{id}"/><w:noProof/></w:rPr><w:t xml:space="preserve">目的</w:t></w:r><w:r><w:rPr><w:noProof/><w:webHidden/></w:rPr><w:tab/></w:r><w:r><w:rPr><w:noProof/><w:webHidden/></w:rPr><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:rPr><w:noProof/><w:webHidden/></w:rPr><w:instrText xml:space="preserve"> PAGEREF _Toc2 \h </w:instrText></w:r><w:r><w:rPr><w:noProof/><w:webHidden/></w:rPr><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:rPr><w:noProof/><w:webHidden/></w:rPr><w:t>1</w:t></w:r><w:r><w:rPr><w:noProof/><w:webHidden/></w:rPr><w:fldChar w:fldCharType="end"/></w:r></w:hyperlink></w:p>"#
        )
    );
}

#[test]
fn a_document_without_toc_styles_gets_them() {
    let mut document = japanese("", &contract());
    document
        .insert_table_of_contents(0, &toc_options())
        .unwrap();
    assert_sound(&document);
    let styles = part(&document, "word/styles.xml");
    let id = style(&document, 5).unwrap();
    assert!(definition(&styles, &id).contains(r#"<w:name w:val="toc 3"/>"#));
    assert!(definition(&styles, &id).contains(r#"w:leftChars="200" w:left="420""#));
}

#[test]
fn a_table_of_figures_uses_its_style() {
    let caption = r#"<w:p><w:r><w:t xml:space="preserve">図 </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> SEQ 図 \* ARABIC </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> 構成</w:t></w:r></w:p>"#;
    let own = r#"<w:style w:type="paragraph" w:styleId="af"><w:name w:val="table of figures"/><w:basedOn w:val="a"/></w:style>"#;
    let mut document = japanese(own, &format!("{}{caption}", paragraph(None, "図一覧")));
    let options = TocOptions {
        caption_label: Some("図".to_string()),
        ..TocOptions::headings(1, 9)
    };
    document.insert_table_of_contents(0, &options).unwrap();
    assert_eq!(style(&document, 1).as_deref(), Some("af"));
    // The caption's number is in the entry once.
    assert_eq!(text(&document, 1), "図 1 構成\t1");
    assert_sound(&document);
    document.update_table_of_contents_at(0).unwrap();
    assert_eq!(text(&document, 1), "図 1 構成\t1");
}

/// A field in `w:fldChar` runs showing `result`, which may be several runs.
fn field(code: &str, result: &str) -> String {
    format!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{result}<w:r><w:fldChar w:fldCharType="end"/></w:r>"#
    )
}

fn run(properties: &str, text: &str) -> String {
    format!(r#"<w:r><w:rPr>{properties}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn heading(content: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="1"/></w:pPr>{content}</w:p>"#)
}

/// What the entries of table `index` say, without the page numbers.
fn entries(document: &WordDocument, index: usize) -> Vec<String> {
    let block = document.tables_of_contents()[index].clone();
    (block.start..=block.end)
        .map(|paragraph| text(document, paragraph))
        .filter(|text| text.contains('\t'))
        .map(|text| text[..text.rfind('\t').unwrap()].to_string())
        .collect()
}

/// A heading with fields in it is listed with each result once, whether the
/// field is a number Word counts, a property or a reference, and in one run
/// or several.
#[test]
fn a_heading_with_fields_lists_each_result_once() {
    let plain = |text: &str| run("", text);
    let number = field(r"SEQ 章 \* ARABIC", &plain("1"));
    let split = field(
        r"SEQ 節 \* ARABIC",
        &[plain("1"), run("<w:b/>", "0")].concat(),
    );
    let quoted = field("QUOTE 甲乙", &[plain("甲"), run("<w:b/>", "乙")].concat());
    let marked = format!(
        r#"<w:bookmarkStart w:id="3" w:name="Q"/>{}<w:bookmarkEnd w:id="3"/>"#,
        plain("対象")
    );
    let body = [
        paragraph(None, "目次"),
        heading(&[plain("第"), number, plain("章")].concat()),
        heading(&[quoted, plain("の件")].concat()),
        format!("<w:p>{marked}</w:p>"),
        heading(&[field(r"REF Q \h", &plain("対象")), plain("について")].concat()),
        heading(&[plain("節"), split].concat()),
    ]
    .concat();
    // The last heading shows its saved 10 until the field is updated.
    let expected = ["第1章", "甲乙の件", "対象について", "節10"];
    let mut document = japanese("", &body);
    document
        .insert_table_of_contents(0, &toc_options())
        .unwrap();
    assert_eq!(entries(&document, 0), expected);
    document.update_table_of_contents_at(0).unwrap();
    assert_eq!(entries(&document, 0), expected);
    assert_sound(&document);
    let mut document = japanese("", &body);
    document
        .insert_built_in_table_of_contents(TextPosition::new(0, 0), BuiltInToc::Automatic1)
        .unwrap();
    assert_eq!(entries(&document, 0), expected);
}

/// Captions and headings whose numbers are `SEQ` fields, as Word splits them.
#[test]
fn a_fixtures_numbers_are_listed_once() {
    let figures = TocOptions {
        caption_label: Some("Figure".to_string()),
        ..TocOptions::headings(1, 9)
    };
    for (name, options, expected) in [
        (
            "toc-caption-edge-cases.docx",
            figures.clone(),
            vec![
                "Figure 1 — 設計図：Architecture",
                "Figure 2 — Emoji 🧭 deployment",
                "figure 7 — restarted lowercase label",
            ],
        ),
        (
            "toc-sequence-page-number.docx",
            toc_options(),
            vec!["1 Introduction", "First section", "2 Next chapter"],
        ),
        (
            "word-compat-comprehensive.docx",
            figures,
            vec!["Figure 1: Architecture", "Figure 2: Deployment"],
        ),
    ] {
        let mut document = fixture(name);
        document.insert_table_of_contents(0, &options).unwrap();
        let index = document
            .tables_of_contents()
            .iter()
            .position(|block| block.start <= 1)
            .unwrap();
        assert_eq!(entries(&document, index), expected, "{name}");
        document.update_table_of_contents_at(index).unwrap();
        assert_eq!(entries(&document, index), expected, "{name}, updated");
    }
}

/// Hidden text and text deleted with changes tracked are not in an entry.
#[test]
fn an_entry_leaves_out_hidden_and_deleted_text() {
    let mark = r#"w:id="91" w:author="A" w:date="2026-01-01T00:00:00Z""#;
    let body = [
        paragraph(None, "目次"),
        heading(&[run("", "総則"), run("<w:vanish/>", "控え")].concat()),
        heading(&format!(
            r#"<w:del {mark}><w:r><w:delText>旧</w:delText></w:r></w:del><w:ins {mark}>{}</w:ins>"#,
            run("", "新規定")
        )),
        heading(&run("<w:vanish/>", "全部")),
        heading(&format!(
            r#"<w:del {mark}><w:r><w:delText>消えた章</w:delText></w:r></w:del>"#
        )),
    ]
    .concat();
    let mut document = japanese("", &body);
    document
        .insert_table_of_contents(0, &toc_options())
        .unwrap();
    assert_eq!(entries(&document, 0), ["総則", "新規定"]);
}

/// Headings in the cells of a table are listed in reading order, each with a
/// bookmark in its own cell.
#[test]
fn headings_in_table_cells_are_listed() {
    let cell = |content: &str| {
        format!(r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{content}</w:tc>"#)
    };
    let table = |rows: &[&[String]]| {
        let rows: String = rows
            .iter()
            .map(|cells| format!("<w:tr>{}</w:tr>", cells.concat()))
            .collect();
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl>"#
        )
    };
    let nested = format!("{}<w:p/>", table(&[&[cell(&heading(&run("", "内側")))]]));
    let body = [
        paragraph(None, "目次"),
        heading(&run("", "前")),
        table(&[
            &[
                cell(&heading(&run("", "左上"))),
                cell(&paragraph(None, "本文")),
            ],
            &[cell(&nested), cell(&heading(&run("", "右下")))],
        ]),
        heading(&run("", "後")),
    ]
    .concat();
    let mut document = japanese("", &body);
    document
        .insert_table_of_contents(0, &toc_options())
        .unwrap();
    let expected = ["前", "左上", "内側", "右下", "後"];
    assert_eq!(entries(&document, 0), expected);
    let xml = part(&document, "word/document.xml");
    for title in ["左上", "内側", "右下"] {
        let paragraph = paragraphs_xml(&xml)
            .into_iter()
            .rfind(|paragraph| paragraph.contains(title))
            .unwrap();
        let name = paragraph.split(r#"w:name=""#).nth(1).unwrap();
        let name = &name[..name.find('"').unwrap()];
        assert!(name.starts_with("_Toc"), "{paragraph}");
        assert_eq!(xml.matches(&format!("PAGEREF {name} ")).count(), 1);
    }
    document.update_table_of_contents_at(0).unwrap();
    assert_eq!(entries(&document, 0), expected);
    assert_sound(&document);
}

fn page_references(document: &WordDocument) -> Vec<String> {
    let xml = part(document, "word/document.xml");
    xml.split("PAGEREF ")
        .skip(1)
        .map(|rest| rest[..rest.find(' ').unwrap()].to_string())
        .collect()
}

/// ページ番号だけを更新する on a table older than its headings leaves the
/// entries alone, changes the numbers it has a page for, and undoes.
#[test]
fn updating_the_page_numbers_of_a_stale_table_keeps_its_entries() {
    let mut document = japanese("", &[paragraph(None, "目次"), contract()].concat());
    document
        .insert_table_of_contents(0, &toc_options())
        .unwrap();
    let old = entries(&document, 0);
    let names = page_references(&document);
    let block = document.tables_of_contents()[0].clone();
    // One heading is renamed and another loses its text and its bookmark.
    let renamed = (block.end + 1..document.paragraph_count())
        .find(|&index| text(&document, index) == "目的")
        .unwrap();
    let mut selection = Some(SelectionRange::collapsed(TextPosition::new(renamed, 0)));
    let mut executor = CommandExecutor::new();
    let mut context = CommandContext::new(&mut document, &mut selection);
    executor
        .execute(
            Box::new(InsertTextCommand::new(
                SelectionRange::collapsed(TextPosition::new(renamed, 0)),
                "新しい".to_string(),
                None,
            )),
            &mut context,
        )
        .unwrap();
    let pages: std::collections::HashMap<String, String> = names
        .iter()
        .take(names.len() - 1)
        .enumerate()
        .map(|(index, name)| (name.clone(), (index + 20).to_string()))
        .collect();
    let changed = document.refresh_toc_page_numbers(0, &pages).unwrap();
    assert_eq!(changed, pages.len());
    assert_eq!(entries(&document, 0), old, "the entries stay");
    let numbers: Vec<String> = (block.start..=block.end)
        .map(|index| text(&document, index))
        .filter_map(|text| Some(text.rsplit_once('\t')?.1.to_string()))
        .collect();
    let mut expected: Vec<String> = (0..names.len() - 1).map(|i| (i + 20).to_string()).collect();
    expected.push("1".to_string());
    assert_eq!(numbers, expected);
    assert_sound(&document);
}

/// Each of several tables is updated by itself and with its own options.
#[test]
fn one_of_several_tables_updates_alone() {
    let caption = format!(
        "<w:p>{}{}{}</w:p>",
        run("", "図 "),
        field(r"SEQ 図 \* ARABIC", &run("", "1")),
        run("", " 配置")
    );
    let body = [
        paragraph(None, "目次"),
        paragraph(None, "図一覧"),
        contract(),
        caption,
    ]
    .concat();
    let mut document = japanese("", &body);
    let figures = TocOptions {
        caption_label: Some("図".to_string()),
        ..TocOptions::headings(1, 9)
    };
    document.insert_table_of_contents(1, &figures).unwrap();
    document
        .insert_table_of_contents(0, &TocOptions::headings(1, 1))
        .unwrap();
    assert_eq!(document.tables_of_contents().len(), 2);
    assert_eq!(entries(&document, 0), ["総則", "秘密保持"]);
    assert_eq!(entries(&document, 1), ["図 1 配置"]);
    let blocks = document.tables_of_contents();
    let xml = part(&document, "word/document.xml");
    let before = paragraphs_xml(&xml);
    let second: Vec<String> = before[blocks[1].start..=blocks[1].end]
        .iter()
        .map(|xml| xml.to_string())
        .collect();
    document
        .replace_table_of_contents(0, &toc_options(), "dot")
        .unwrap();
    assert_eq!(
        entries(&document, 0),
        ["総則", "目的", "定義", "秘密保持", "除外"]
    );
    let blocks = document.tables_of_contents();
    assert_eq!(blocks.len(), 2);
    let xml = part(&document, "word/document.xml");
    assert_eq!(
        paragraphs_xml(&xml)[blocks[1].start..=blocks[1].end],
        second,
        "the other table is untouched"
    );
    document.update_table_of_contents_at(1).unwrap();
    assert_eq!(entries(&document, 1), ["図 1 配置"]);
    assert_eq!(entries(&document, 0).len(), 5);
    assert_sound(&document);
}

/// A table in a content control, as the gallery puts it there, is updated and
/// removed in it.
#[test]
fn a_table_in_a_content_control_stays_in_it() {
    let mut document = japanese("", &[paragraph(None, "目次"), contract()].concat());
    document
        .insert_table_of_contents(0, &toc_options())
        .unwrap();
    let xml = part(&document, "word/document.xml");
    let block = document.tables_of_contents()[0].clone();
    let all = paragraphs_xml(&xml);
    let body_start = xml.find("<w:body>").unwrap() + "<w:body>".len();
    let body_end = xml.find("<w:sectPr").unwrap();
    assert_eq!(xml[body_start..body_end], all.concat());
    let wrapped = [
        all[..block.start].concat(),
        r#"<w:sdt><w:sdtPr><w:alias w:val="一覧"/><w:id w:val="77"/><w:docPartObj><w:docPartGallery w:val="Table of Contents"/><w:docPartUnique/></w:docPartObj></w:sdtPr><w:sdtContent>"#.to_string(),
        all[block.start..=block.end].concat(),
        "</w:sdtContent></w:sdt>".to_string(),
        all[block.end + 1..].concat(),
    ]
    .concat();
    let styles_xml = part(&document, "word/styles.xml");
    let inner = &styles_xml
        [styles_xml.find("<w:docDefaults").unwrap()..styles_xml.rfind("</w:styles>").unwrap()];
    let mut document = load(&package(inner, &wrapped, None));
    let renamed = (0..document.paragraph_count())
        .rfind(|&index| text(&document, index) == "定義")
        .unwrap();
    let mut selection = Some(SelectionRange::collapsed(TextPosition::new(renamed, 0)));
    let mut context = CommandContext::new(&mut document, &mut selection);
    CommandExecutor::new()
        .execute(
            Box::new(InsertTextCommand::new(
                SelectionRange::collapsed(TextPosition::new(renamed, 0)),
                "用語の".to_string(),
                None,
            )),
            &mut context,
        )
        .unwrap();
    document.update_table_of_contents_at(0).unwrap();
    assert_eq!(
        entries(&document, 0),
        ["総則", "目的", "用語の定義", "秘密保持", "除外"]
    );
    let xml = part(&document, "word/document.xml");
    let control = &xml[xml.find("<w:sdt>").unwrap()..xml.find("</w:sdt>").unwrap()];
    assert_eq!(xml.matches("<w:sdt>").count(), 1);
    assert_eq!(control.matches("PAGEREF").count(), 5, "{control}");
    assert_eq!(control.matches(r#"w:fldCharType="begin""#).count(), 6);
    assert_eq!(control.matches(r#"w:fldCharType="end""#).count(), 6);
    assert_sound(&document);
    document
        .remove_table_of_contents(Some(0), TextPosition::new(0, 0))
        .unwrap();
    assert!(document.tables_of_contents().is_empty());
    let xml = part(&document, "word/document.xml");
    assert_eq!(xml.matches("PAGEREF").count(), 0);
    assert_eq!(xml.matches("w:fldChar").count(), 0);
}

/// The end of toc.docx's field is at the start of the paragraph after its
/// last entry, where Word puts it.
#[test]
fn updating_a_table_word_made_keeps_the_paragraph_after_it() {
    let mut document = fixture("toc.docx");
    let before = document.tables_of_contents()[0].clone();
    let after_text = text(&document, before.end);
    assert_eq!(after_text, "iまたは、又は");
    let following = part(&document, "word/document.xml");
    let following = paragraphs_xml(&following)[before.end].to_string();
    for _ in 0..2 {
        assert_eq!(document.update_table_of_contents().unwrap(), 3);
        let block = document.tables_of_contents()[0].clone();
        assert_eq!(block, before);
        assert_eq!(text(&document, block.end - 1), "bbb\t1");
        assert_eq!(text(&document, block.end), after_text);
        for index in block.start..block.end {
            assert_eq!(style(&document, index).as_deref(), Some("11"));
        }
        assert_eq!(style(&document, block.end), None);
        let xml = part(&document, "word/document.xml");
        assert_eq!(paragraphs_xml(&xml)[block.end], following);
        assert_sound(&document);
    }
    // The caret in that paragraph is not in the table.
    assert_eq!(document.table_of_contents_at(before.end - 1), Some(0));
    assert_eq!(document.table_of_contents_at(before.end), None);
}

/// Headings numbered 第1条, 1.1 and (1) through their styles.
fn numbered(suffix: &str) -> WordDocument {
    numbered_as(["第%1条", "%1.%2", "(%3)"], suffix, "")
}

/// Headings numbered through their styles, with each level's text, and
/// `more` styles.
fn numbered_as(texts: [&str; 3], suffix: &str, more: &str) -> WordDocument {
    let levels: String = texts
        .iter()
        .zip(["1", "2", "3"])
        .enumerate()
        .map(|(level, (text, style))| {
            format!(
                r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:pStyle w:val="{style}"/>{suffix}<w:lvlText w:val="{text}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="840" w:hanging="840"/></w:pPr></w:lvl>"#
            )
        })
        .collect();
    let numbering = format!(
        r#"<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="multilevel"/>{levels}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#
    );
    load(&package(
        &styles(
            JAPANESE,
            "a",
            "",
            r#"<w:numPr><w:ilvl w:val="LEVEL"/><w:numId w:val="1"/></w:numPr>"#,
            &(toc_styles() + more),
        ),
        &contract(),
        Some(&numbering),
    ))
}

#[test]
fn numbered_headings_keep_their_number() {
    let mut document = numbered("");
    document
        .insert_table_of_contents(6, &toc_options())
        .unwrap();
    let entries: Vec<_> = texts(&document)[7..].to_vec();
    assert_eq!(
        entries,
        [
            "第1条\t総則\t1",
            "1.1\t目的\t1",
            "1.2\t定義\t1",
            "第2条\t秘密保持\t1",
            "(1)\t除外\t1"
        ]
    );
    let xml = part(&document, "word/document.xml");
    let xml = paragraphs_xml(&xml);
    // The stops Word for Windows sets behind 第1条, 1.1 and (1).
    for (entry, stop) in [(7, 1050), (8, 840), (11, 1050)] {
        assert!(
            xml[entry].contains(&format!(
                r#"<w:tabs><w:tab w:val="left" w:pos="{stop}"/><w:tab w:val="right" w:leader="dot" w:pos="8494"/></w:tabs>"#
            )),
            "{}",
            xml[entry]
        );
    }
    assert_sound(&document);
    document.update_table_of_contents().unwrap();
    assert_eq!(texts(&document)[7..], entries);

    let mut document = numbered(r#"<w:suff w:val="space"/>"#);
    document
        .insert_table_of_contents(6, &toc_options())
        .unwrap();
    assert_eq!(text(&document, 7), "第1条 総則\t1");
}

/// The first entry's own tab stops, from the saved file.
fn first_entry_tabs(document: &WordDocument) -> String {
    let xml = part(document, "word/document.xml");
    let entry = paragraphs_xml(&xml)[7];
    let Some(at) = entry.find("<w:tabs>") else {
        return String::new();
    };
    entry[at..entry.find("</w:tabs>").unwrap()].to_string()
}

/// Japanese contracts often number with `w:suff="nothing"` and a full-width
/// space that ends the level's text. That space is part of the number, so
/// the entry has it too; what the suffix adds comes after it.
#[test]
fn a_space_that_ends_the_level_text_stays_in_the_entry() {
    for (suffix, entry) in [
        (r#"<w:suff w:val="nothing"/>"#, "1.\u{3000}総則\t1"),
        (r#"<w:suff w:val="space"/>"#, "1.\u{3000} 総則\t1"),
        (r#"<w:suff w:val="tab"/>"#, "1.\u{3000}\t総則\t1"),
        ("", "1.\u{3000}\t総則\t1"),
    ] {
        let mut document = numbered_as(["%1.\u{3000}", "%1.%2", "(%3)"], suffix, "");
        document
            .insert_table_of_contents(6, &toc_options())
            .unwrap();
        assert_eq!(text(&document, 7), entry, "{suffix}");
        let xml = part(&document, "word/document.xml");
        let saved = paragraphs_xml(&xml)[7].to_string();
        assert!(saved.contains("1.\u{3000}"), "{saved}");
        // The number and its space are two characters wide: 420 twips.
        let left = if entry.starts_with("1.\u{3000}\t") {
            r#"<w:tab w:val="left" w:pos="630"/>"#
        } else {
            ""
        };
        assert_eq!(
            first_entry_tabs(&document),
            format!(r#"<w:tabs>{left}<w:tab w:val="right" w:leader="dot" w:pos="8494"/>"#),
            "{suffix}"
        );
        assert_sound(&document);
        document.update_table_of_contents().unwrap();
        assert_eq!(text(&document, 7), entry, "{suffix}");
    }
}

/// A number and its suffix are the same whatever else the table shows, and
/// updating a table just made changes nothing in the file.
#[test]
fn an_update_writes_the_entries_an_insert_wrote() {
    use jade_docx_reader::word_platform::{set_word_layout_platform, WordLayoutPlatform};
    let base = toc_options();
    let tables: Vec<(&str, TocOptions, &str)> = vec![
        ("default", base.clone(), "dot"),
        ("no leader", base.clone(), "none"),
        ("dashes", base.clone(), "hyphen"),
        ("underline", base.clone(), "underscore"),
        ("one level", TocOptions::headings(1, 1), "dot"),
        (
            "no page numbers",
            TocOptions {
                hide_page_numbers: true,
                ..base.clone()
            },
            "dot",
        ),
        (
            "page numbers of some levels",
            TocOptions {
                hide_page_number_levels: Some((2, 3)),
                ..base.clone()
            },
            "dot",
        ),
        (
            "not right-aligned",
            TocOptions {
                page_number_separator: Some(" ".into()),
                ..base.clone()
            },
            "dot",
        ),
        (
            "no links",
            TocOptions {
                hyperlinks: false,
                ..base.clone()
            },
            "dot",
        ),
        (
            "outline levels",
            TocOptions {
                use_applied_outline_levels: true,
                ..base.clone()
            },
            "dot",
        ),
        (
            "a mapped style",
            TocOptions {
                custom_style_levels: vec![("ab".into(), 2)],
                ..base.clone()
            },
            "dot",
        ),
    ];
    let own = r#"<w:style w:type="paragraph" w:styleId="ab"><w:name w:val="別紙"/><w:basedOn w:val="a"/></w:style>"#;
    for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
        set_word_layout_platform(platform);
        for (suffix, start) in [
            ("", "1.\t総則"),
            (r#"<w:suff w:val="space"/>"#, "1. 総則"),
            (r#"<w:suff w:val="nothing"/>"#, "1.総則"),
        ] {
            for (name, options, leader) in &tables {
                let mut document = numbered_as(["%1.", "%1.%2", "(%3)"], suffix, own);
                document
                    .insert_table_of_contents_with_leader(6, options, leader)
                    .unwrap();
                let entry = text(&document, 7);
                assert!(entry.starts_with(start), "{platform:?} {name}: {entry}");
                let left = first_entry_tabs(&document).contains(r#"w:val="left""#);
                assert_eq!(left, suffix.is_empty(), "{platform:?} {name}");
                assert_sound(&document);
                let inserted = part(&document, "word/document.xml");
                document.update_table_of_contents().unwrap();
                assert_eq!(
                    part(&document, "word/document.xml"),
                    inserted,
                    "{platform:?} {name}"
                );
            }
        }
        // The gallery's table is an insert and an update alike.
        let mut document = numbered_as(["%1.", "%1.%2", "(%3)"], "", "");
        document
            .insert_built_in_table_of_contents(TextPosition::new(0, 0), BuiltInToc::Automatic2)
            .unwrap();
        assert_eq!(text(&document, 1), "1.\t総則\t1");
        let inserted = part(&document, "word/document.xml");
        document.update_table_of_contents().unwrap();
        assert_eq!(part(&document, "word/document.xml"), inserted);
    }
    set_word_layout_platform(WordLayoutPlatform::Windows);
}

/// Only an update writes the entries again: a file is read and saved with the
/// entries it has.
#[test]
fn a_saved_table_keeps_its_entries_until_it_is_updated() {
    let mut document = numbered_as(
        ["%1.\u{3000}", "%1.%2", "(%3)"],
        r#"<w:suff w:val="nothing"/>"#,
        "",
    );
    document
        .insert_table_of_contents(6, &toc_options())
        .unwrap();
    let mut buffer = std::io::Cursor::new(document.export_docx().unwrap());
    let mut archive = zip::ZipArchive::new(&mut buffer).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("word/document.xml").unwrap(), &mut xml)
        .unwrap();
    drop(archive);
    // Entries another program wrote without the space.
    let (before, toc) = xml.split_at(xml.find("TOC \\o").unwrap());
    assert!(toc.contains("1.\u{3000}"));
    let xml = format!("{before}{}", toc.replace("1.\u{3000}", "1."));
    let mut document = load(&with_part(&buffer.into_inner(), "word/document.xml", &xml));
    assert_eq!(text(&document, 7), "1.総則\t1");
    let entry = paragraphs_xml(&xml)[7].to_string();
    let saved = part(&document, "word/document.xml");
    assert_eq!(paragraphs_xml(&saved)[7], entry);
    document.update_table_of_contents().unwrap();
    assert_eq!(text(&document, 7), "1.\u{3000}総則\t1");
}

/// The caption's own number is its text: a table of figures adds none, and
/// updating it changes nothing.
#[test]
fn an_updated_table_of_figures_is_the_inserted_one() {
    let caption = r#"<w:p><w:pPr><w:pStyle w:val="aa"/></w:pPr><w:r><w:t xml:space="preserve">図 </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> SEQ 図 \* ARABIC </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> 構成</w:t></w:r></w:p>"#;
    let own = r#"<w:style w:type="paragraph" w:styleId="aa"><w:name w:val="caption"/><w:basedOn w:val="a"/></w:style>"#;
    for omit in [false, true] {
        let mut document = japanese(own, &format!("{}{caption}", paragraph(None, "本文")));
        let options = TocOptions {
            caption_label: Some("図".into()),
            omit_caption_label_and_number: omit,
            ..TocOptions::default()
        };
        document
            .insert_table_of_contents_with_leader(1, &options, "hyphen")
            .unwrap();
        let entry = if omit { "構成\t1" } else { "図 1 構成\t1" };
        assert_eq!(text(&document, 2).trim_start(), entry);
        let inserted = part(&document, "word/document.xml");
        document.update_table_of_contents().unwrap();
        assert_eq!(part(&document, "word/document.xml"), inserted);
    }
}

/// `\t` names styles by name in Word's files, whatever their ids.
#[test]
fn a_mapped_style_is_found_by_its_name() {
    let own = r#"<w:style w:type="paragraph" w:styleId="ab"><w:name w:val="別紙"/><w:basedOn w:val="a"/></w:style>"#;
    let body = format!(
        "{}{}",
        paragraph(None, "前書き"),
        paragraph(Some("ab"), "別紙1")
    );
    let mut document = japanese(own, &body);
    let options = TocOptions {
        custom_style_levels: vec![("ab".to_string(), 2)],
        ..toc_options()
    };
    assert_eq!(document.insert_table_of_contents(0, &options).unwrap(), 1);
    let block = document.tables_of_contents()[0].clone();
    assert!(
        block.instruction.contains(r#"\t "別紙,2""#),
        "{}",
        block.instruction
    );
    assert_eq!(document.update_table_of_contents().unwrap(), 1);
    assert_eq!(style(&document, 1).as_deref(), Some("21"));
}

/// A right tab without a leader has none; an update does not add dots.
#[test]
fn a_table_without_a_leader_keeps_none() {
    let entry = r#"<w:p><w:pPr><w:pStyle w:val="11"/><w:tabs><w:tab w:val="right" w:pos="8494"/></w:tabs></w:pPr><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>総則</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
    let mut document = japanese(&toc_styles(), &format!("{entry}{}", contract()));
    let block = document.tables_of_contents()[0].clone();
    assert_eq!(document.toc_leader(&block), "none");
    document.update_table_of_contents().unwrap();
    let xml = part(&document, "word/document.xml");
    assert!(!xml.contains(r#"w:leader="dot""#), "{xml}");
}

fn caret(paragraph: usize, offset: usize) -> SelectionRange {
    SelectionRange::collapsed(TextPosition::new(paragraph, offset))
}

/// Runs one edit of the document as the editor does.
struct Editor {
    document: WordDocument,
    selection: Option<SelectionRange>,
    executor: CommandExecutor,
}

impl Editor {
    fn new(document: WordDocument, at: SelectionRange) -> Self {
        Self {
            document,
            selection: Some(at),
            executor: CommandExecutor::new(),
        }
    }

    fn edit(
        &mut self,
        mut edit: impl FnMut(&mut WordDocument, TextPosition) -> Result<SelectionRange, String>
            + 'static,
    ) {
        let command = DocumentEditCommand::new(
            "test",
            Box::new(move |document, selection| {
                let at = selection.unwrap().focus;
                *selection = Some(edit(document, at)?);
                Ok(())
            }),
        );
        let mut context = CommandContext::new(&mut self.document, &mut self.selection);
        self.executor
            .execute(Box::new(command), &mut context)
            .unwrap();
    }

    fn insert(&mut self) {
        self.edit(|document, at| {
            document
                .insert_table_of_contents_at(at, &toc_options(), "dot")
                .map(|(_, caret)| caret)
        });
    }

    fn gallery(&mut self, kind: BuiltInToc) {
        self.edit(move |document, at| document.insert_built_in_table_of_contents(at, kind));
    }

    fn remove(&mut self) {
        self.edit(|document, at| document.remove_table_of_contents(None, at));
    }

    fn undo(&mut self) {
        let mut context = CommandContext::new(&mut self.document, &mut self.selection);
        assert!(self.executor.undo(&mut context).unwrap());
    }

    fn redo(&mut self) {
        let mut context = CommandContext::new(&mut self.document, &mut self.selection);
        assert!(self.executor.redo(&mut context).unwrap());
    }

    fn xml(&self) -> String {
        part(&self.document, "word/document.xml")
    }
}

fn chapters() -> String {
    [
        (Some("1"), "総則"),
        (None, "本文です"),
        (None, ""),
        (Some("1"), "雑則"),
    ]
    .into_iter()
    .map(|(style, text)| match text {
        "" => "<w:p/>".to_string(),
        _ => paragraph(style, text),
    })
    .collect()
}

#[test]
fn a_table_goes_in_at_the_caret() {
    let entries = ["総則\t1", "雑則\t1"];
    for (at, before, after) in [
        // At the start of the document: the table is its first paragraph.
        (caret(0, 0), vec![], vec!["総則", "本文です", "", "雑則"]),
        // In an empty paragraph.
        (caret(2, 0), vec!["総則", "本文です"], vec!["", "雑則"]),
        // Inside a paragraph, which splits.
        (caret(1, 6), vec!["総則", "本文"], vec!["です", "", "雑則"]),
        // At the end of one.
        (caret(1, 12), vec!["総則", "本文です"], vec!["", "雑則"]),
        (caret(3, 6), vec!["総則", "本文です", "", "雑則"], vec![]),
    ] {
        let mut editor = Editor::new(japanese(&toc_styles(), &chapters()), at);
        let original = editor.xml();
        editor.insert();
        let expected: Vec<&str> = before
            .iter()
            .chain(&entries)
            .chain(&after)
            .copied()
            .collect();
        assert_eq!(texts(&editor.document), expected, "{at:?}");
        assert_sound(&editor.document);
        let caret_at = editor.selection.unwrap().focus;
        if after.is_empty() {
            assert_eq!(caret_at.paragraph, expected.len() - 1);
        } else {
            assert_eq!(caret_at, TextPosition::new(before.len() + 2, 0));
        }
        let inserted = editor.xml();
        editor.undo();
        assert_eq!(editor.xml(), original);
        editor.redo();
        assert_eq!(editor.xml(), inserted);
    }
}

/// A second table beside one Word made: outside its field, which toc.docx
/// closes at the start of the caret's paragraph.
#[test]
fn a_table_beside_another_is_its_own() {
    let mut editor = Editor::new(fixture("toc.docx"), caret(5, 0));
    let first = editor.document.tables_of_contents()[0].clone();
    assert_eq!(first.end, 5);
    editor.insert();
    let tables = editor.document.tables_of_contents();
    assert_eq!(tables.len(), 2);
    assert_eq!((tables[0].start, tables[0].end), (2, 4));
    assert_eq!((tables[1].start, tables[1].end), (5, 7));
    assert_eq!(text(&editor.document, 8), "iまたは、又は");
    assert_sound(&editor.document);
    // With the caret in its lines, the new one goes after it too.
    let mut editor = Editor::new(fixture("toc.docx"), caret(3, 1));
    editor.insert();
    let tables = editor.document.tables_of_contents();
    assert_eq!((tables[1].start, tables[1].end), (5, 7));
    assert_sound(&editor.document);
}

#[test]
fn the_gallery_makes_words_content_control() {
    for (kind, heading) in [
        (BuiltInToc::Automatic1, "内容"),
        (BuiltInToc::Automatic2, "目次"),
    ] {
        let mut editor = Editor::new(japanese("", &chapters()), caret(0, 0));
        let original = editor.xml();
        editor.gallery(kind);
        assert_eq!(
            texts(&editor.document),
            [
                heading,
                "総則\t1",
                "雑則\t1",
                "",
                "総則",
                "本文です",
                "",
                "雑則"
            ]
        );
        assert_sound(&editor.document);
        let xml = editor.xml();
        assert!(xml.contains(r#"<w:docPartObj><w:docPartGallery w:val="Table of Contents"/><w:docPartUnique/></w:docPartObj>"#), "{xml}");
        let id = editor
            .document
            .reference_style_id(ReferenceStyle::TocHeading)
            .unwrap();
        assert_eq!(style(&editor.document, 0), Some(id));
        let control = &xml[xml.find("<w:sdtContent>").unwrap()..xml.find("</w:sdt>").unwrap()];
        assert_eq!(paragraphs_xml(control).len(), 4);
        assert!(paragraphs_xml(control)[3].contains(r#"w:fldCharType="end""#));
        let block = editor.document.tables_of_contents()[0].clone();
        assert!(editor.document.is_built_in_table_of_contents(&block));
        // The heading is in it, and what follows the control is not.
        for (paragraph, table) in [(0, Some(0)), (2, Some(0)), (3, Some(0)), (4, None)] {
            assert_eq!(editor.document.table_of_contents_at(paragraph), table);
        }
        // An update keeps the control, the heading and the last paragraph.
        editor.document.update_table_of_contents().unwrap();
        assert_eq!(editor.xml(), xml);
        editor.undo();
        assert_eq!(editor.xml(), original);
        editor.redo();
        assert_eq!(editor.xml(), xml);
    }
}

#[test]
fn a_gallery_table_replaces_the_one_there_is() {
    let mut editor = Editor::new(japanese("", &chapters()), caret(0, 0));
    editor.gallery(BuiltInToc::Automatic1);
    editor.selection = Some(caret(7, 0));
    let first = editor.xml();
    editor.gallery(BuiltInToc::Manual);
    let manual = texts(&editor.document);
    assert_eq!(manual[0], "目次");
    assert_eq!(manual[1], "章のタイトル (レベル 1) を入力してください\t1");
    assert_eq!(manual[6], "章のタイトル (レベル 3) を入力してください\t6");
    assert_eq!(manual[7..], ["総則", "本文です", "", "雑則"]);
    assert_eq!(editor.xml().matches("<w:docPartGallery").count(), 1);
    assert!(editor.document.tables_of_contents().is_empty());
    assert!(editor.document.has_table_of_contents());
    assert_sound(&editor.document);
    editor.undo();
    assert_eq!(editor.xml(), first);
    editor.redo();
    editor.gallery(BuiltInToc::Automatic2);
    assert_eq!(
        texts(&editor.document)[..4],
        ["目次", "総則\t1", "雑則\t1", ""]
    );
    assert_eq!(editor.xml().matches("<w:docPartGallery").count(), 1);
    assert_sound(&editor.document);
}

/// A numbered 見出し 1 does not number the heading of the contents, which
/// is no entry of them either.
#[test]
fn the_contents_heading_is_not_numbered() {
    let mut document = numbered("");
    document
        .insert_built_in_table_of_contents(TextPosition::new(0, 0), BuiltInToc::Automatic2)
        .unwrap();
    document.update_table_of_contents().unwrap();
    let texts = texts(&document);
    assert_eq!(texts[..3], ["目次", "第1条\t総則\t1", "1.1\t目的\t1"]);
    let id = style(&document, 0).unwrap();
    assert!(definition(&part(&document, "word/styles.xml"), &id)
        .contains(r#"<w:numPr><w:numId w:val="0"/></w:numPr>"#));
}

#[test]
fn removing_a_table_leaves_the_rest_as_it_was() {
    let original = japanese(&toc_styles(), &chapters());
    let plain = texts(&original);
    for kind in [None, Some(BuiltInToc::Automatic1), Some(BuiltInToc::Manual)] {
        let mut editor = Editor::new(japanese(&toc_styles(), &chapters()), caret(2, 0));
        match kind {
            Some(kind) => editor.gallery(kind),
            None => editor.insert(),
        }
        let inserted = editor.xml();
        editor.remove();
        assert_eq!(texts(&editor.document), plain);
        assert!(!editor.document.has_table_of_contents());
        assert!(!editor.xml().contains("<w:sdt>"));
        assert_eq!(editor.selection.unwrap(), caret(2, 0));
        assert_sound(&editor.document);
        editor.undo();
        assert_eq!(editor.xml(), inserted);
        editor.redo();
        assert_eq!(texts(&editor.document), plain);
    }
    // Word's own, whose field ends in the paragraph after it.
    let mut editor = Editor::new(fixture("toc.docx"), caret(0, 0));
    editor.remove();
    assert_eq!(
        texts(&editor.document)[..4],
        ["Ttttuuu", "", "iまたは、又は", ""]
    );
    assert_sound(&editor.document);
    assert!(editor
        .document
        .remove_table_of_contents(None, TextPosition::new(0, 0))
        .is_err());
}

/// The table at the caret is the one taken out.
#[test]
fn the_table_at_the_caret_is_removed() {
    let mut editor = Editor::new(japanese(&toc_styles(), &chapters()), caret(0, 0));
    editor.insert();
    editor.selection = Some(caret(3, 3));
    editor.gallery(BuiltInToc::Automatic1);
    assert_eq!(editor.document.tables_of_contents().len(), 2);
    let block = editor.document.tables_of_contents()[1].clone();
    editor.selection = Some(caret(block.start - 1, 0));
    editor.remove();
    let tables = editor.document.tables_of_contents();
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0].start, 0);
}

/// Text typed right after a gallery table, at the start of the paragraph
/// that closes its field, outlives an update and a removal.
#[test]
fn text_beside_the_fields_end_is_kept() {
    let mut editor = Editor::new(japanese(&toc_styles(), &chapters()), caret(0, 0));
    editor.gallery(BuiltInToc::Automatic1);
    let mut context = CommandContext::new(&mut editor.document, &mut editor.selection);
    editor
        .executor
        .execute(
            Box::new(InsertTextCommand::new(
                caret(3, 0),
                "追記".to_string(),
                None,
            )),
            &mut context,
        )
        .unwrap();
    editor.document.update_table_of_contents().unwrap();
    assert_eq!(
        texts(&editor.document)[..5],
        ["内容", "総則\t1", "雑則\t1", "追記", "総則"]
    );
    assert_sound(&editor.document);
    editor.selection = Some(caret(0, 0));
    editor.remove();
    assert_eq!(texts(&editor.document)[..2], ["追記", "総則"]);
    assert_sound(&editor.document);
}

/// A locked table is left alone.
#[test]
fn a_locked_table_is_not_updated() {
    let mut document = japanese(&toc_styles(), &chapters());
    document
        .insert_table_of_contents(0, &toc_options())
        .unwrap();
    let bytes = document.export_docx().unwrap();
    let xml = part(&document, "word/document.xml");
    let locked = xml.replacen(
        r#"<w:fldChar w:fldCharType="begin"/>"#,
        r#"<w:fldChar w:fldCharType="begin" w:fldLock="true"/>"#,
        1,
    );
    let mut document = load(&with_part(&bytes, "word/document.xml", &locked));
    let block = document.tables_of_contents()[0].clone();
    assert!(document.is_field_block_locked(&block));
    assert!(document.update_table_of_contents().is_err());
    assert_eq!(part(&document, "word/document.xml"), locked);
}

/// Updating with 変更履歴の記録 on, over a tracked heading, keeps the field
/// whole and the record of the heading's change.
#[test]
fn updating_while_recording_changes_keeps_the_field_whole() {
    let mut editor = Editor::new(japanese(&toc_styles(), &chapters()), caret(0, 0));
    editor.gallery(BuiltInToc::Automatic2);
    editor.document.set_revision_session(Some(RevisionSession {
        author: Some("Reviewer".to_string()),
        ..RevisionSession::default()
    }));
    let mut context = CommandContext::new(&mut editor.document, &mut editor.selection);
    editor
        .executor
        .execute(
            Box::new(InsertTextCommand::new(caret(4, 0), "新".to_string(), None)),
            &mut context,
        )
        .unwrap();
    assert!(editor.xml().contains("<w:ins "));
    editor.document.update_table_of_contents().unwrap();
    assert_eq!(texts(&editor.document)[1], "新総則\t1");
    assert_eq!(editor.xml().matches("<w:ins ").count(), 1);
    assert_sound(&editor.document);
}

/// `package` with one part's XML replaced.
fn with_part(package: &[u8], name: &str, xml: &str) -> Vec<u8> {
    let mut source = zip::ZipArchive::new(std::io::Cursor::new(package)).unwrap();
    let mut target = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let mut file = source.by_index(index).unwrap();
        let entry = file.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        target
            .start_file(entry.as_str(), zip::write::SimpleFileOptions::default())
            .unwrap();
        target
            .write_all(if entry == name {
                xml.as_bytes()
            } else {
                &bytes
            })
            .unwrap();
    }
    target.finish().unwrap().into_inner()
}

/// A gallery table that ends a section leaves the break where it was, and
/// one whose control may not be deleted stays.
#[test]
fn removing_a_gallery_table_keeps_a_section_break_and_a_lock() {
    for kind in [BuiltInToc::Automatic1, BuiltInToc::Manual] {
        let mut document = japanese(&toc_styles(), &chapters());
        document
            .insert_built_in_table_of_contents(TextPosition::new(0, 0), kind)
            .unwrap();
        let bytes = document.export_docx().unwrap();
        let xml = part(&document, "word/document.xml");
        let control = xml.find("</w:sdtContent></w:sdt><w:p").unwrap();
        let last = xml[..control].rfind("<w:p>").unwrap();
        let break_ = r#"<w:sectPr><w:type w:val="nextPage"/></w:sectPr>"#;
        let ending = if xml[last..].starts_with("<w:p><w:pPr>") {
            let at = last + xml[last..].find("</w:pPr>").unwrap();
            format!("{}{break_}{}", &xml[..at], &xml[at..])
        } else {
            let at = last + "<w:p>".len();
            format!("{}<w:pPr>{break_}</w:pPr>{}", &xml[..at], &xml[at..])
        };
        let mut broken = load(&with_part(&bytes, "word/document.xml", &ending));
        broken
            .remove_table_of_contents(None, TextPosition::new(0, 0))
            .unwrap();
        assert_eq!(texts(&broken)[..2], ["", "総則"], "{kind:?}");
        assert!(part(&broken, "word/document.xml").contains(break_));

        let locked = xml.replacen(
            "<w:docPartObj>",
            r#"<w:lock w:val="sdtLocked"/><w:docPartObj>"#,
            1,
        );
        let mut locked_document = load(&with_part(&bytes, "word/document.xml", &locked));
        assert!(locked_document
            .remove_table_of_contents(None, TextPosition::new(0, 0))
            .is_err());
        assert_eq!(part(&locked_document, "word/document.xml"), locked);
    }
}

/// A 手動作成目次 is a table that can be taken out by its order, after the
/// ones with a field, and has nothing to update.
#[test]
fn a_manual_table_is_listed_and_removed_by_its_order() {
    let mut editor = Editor::new(japanese(&toc_styles(), &chapters()), caret(3, 0));
    editor.insert();
    editor.selection = Some(caret(0, 0));
    editor.gallery(BuiltInToc::Manual);
    let manual = editor.document.manual_tables_of_contents();
    assert_eq!(manual.len(), 1);
    assert_eq!((manual[0].start, manual[0].end), (0, 6));
    assert!(manual[0].instruction.is_empty());
    assert_eq!(editor.document.manual_table_of_contents_at(6), Some(0));
    assert_eq!(editor.document.manual_table_of_contents_at(7), None);
    assert_eq!(editor.document.tables_of_contents().len(), 1);
    assert!(editor.document.update_table_of_contents_at(1).is_err());
    editor.edit(|document, at| document.remove_table_of_contents(Some(1), at));
    assert!(editor.document.manual_tables_of_contents().is_empty());
    assert_eq!(editor.document.tables_of_contents().len(), 1);
    assert_sound(&editor.document);
}

/// Word's オプション can give levels to 見出し 1 and 3 and none to 2: the
/// field names the two and has no `\o`.
#[test]
fn heading_levels_can_have_a_gap() {
    let mut document = japanese(&toc_styles(), &contract());
    let options = TocOptions {
        outline_max: 0,
        use_applied_outline_levels: false,
        custom_style_levels: vec![("1".to_string(), 1), ("3".to_string(), 3)],
        ..toc_options()
    };
    document.insert_table_of_contents(6, &options).unwrap();
    for _ in 0..2 {
        assert_eq!(texts(&document)[7..], ["総則\t1", "秘密保持\t1", "除外\t1"]);
        let block = document.tables_of_contents()[0].clone();
        assert_eq!(
            block.instruction,
            r#"TOC \h \z \t "heading 1,1,heading 3,3""#
        );
        assert_eq!(document.toc_options(&block), {
            TocOptions {
                outline_min: 1,
                ..options.clone()
            }
        });
        document.update_table_of_contents().unwrap();
    }
    // As Japanese Word names them.
    let xml = part(&document, "word/document.xml")
        .replace("heading 1,1,heading 3,3", "見出し 1,1,見出し 3,3");
    let bytes = document.export_docx().unwrap();
    let mut document = load(&with_part(&bytes, "word/document.xml", &xml));
    assert_eq!(document.update_table_of_contents().unwrap(), 3);
}
