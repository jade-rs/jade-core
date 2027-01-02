//! Host decorations in table cells are on the text hosts read, as in the body.
//!
//! Each case draws a cell that shows something else than its runs' text, and a
//! cell whose runs hold just what the first one shows. A mark on the same word
//! has to be drawn at the same place in both.

use super::*;
use crate::plugins::{DecoratedRange, DecorationPlugin, DecorationStyle};
use crate::word_document::WordDocument;
use jade_painter::recording::{Op, RecordingPainter};
use std::io::Write;

const COLOR: &str = "#ab12cd";
const PAGES: usize = 8;
const WORD: &str = "対象";

struct HostPlugin;

impl DecorationPlugin for HostPlugin {
    fn name(&self) -> &str {
        "host"
    }

    fn decorate(&self, _text: &str) -> Vec<DecoratedRange> {
        Vec::new()
    }
}

fn load(body: &str) -> WordDocument {
    let w = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let package = "http://schemas.openxmlformats.org/package/2006";
    let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let main = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (path, content) in [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="{package}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{main}.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="{main}.footnotes+xml"/></Types>"#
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
                r#"<Relationships xmlns="{package}/relationships"><Relationship Id="rId1" Type="{office}/footnotes" Target="footnotes.xml"/></Relationships>"#
            ),
        ),
        (
            "word/footnotes.xml",
            format!(
                r#"<w:footnotes {w}><w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>note</w:t></w:r></w:p></w:footnote></w:footnotes>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {w}><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
            ),
        ),
    ] {
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .expect("start entry");
        zip.write_all(content.as_bytes()).expect("write entry");
    }
    let data = zip.finish().expect("finish package").into_inner();
    futures::executor::block_on(WordDocument::load(&data, &Options::default())).expect("load")
}

fn run(text: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#)
}

fn paragraph(runs: &str) -> String {
    format!("<w:p>{runs}</w:p>")
}

fn table(rows: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid>{rows}</w:tbl>"#
    )
}

fn row(row_properties: &str, cell_properties: &str, blocks: &str) -> String {
    format!(
        r#"<w:tr><w:trPr>{row_properties}</w:trPr><w:tc><w:tcPr><w:tcW w:w="6000" w:type="dxa"/>{cell_properties}</w:tcPr>{blocks}</w:tc></w:tr>"#
    )
}

/// The texts of `blocks`' paragraphs as hosts read them, in cells too.
fn host_texts(blocks: &[BodyElement], texts: &mut Vec<String>) {
    for block in blocks {
        match block {
            BodyElement::Paragraph(paragraph) => {
                texts.push(paragraph.runs.iter().map(|run| run.text.as_str()).collect());
            }
            BodyElement::Table(table) => {
                for cell in table.rows.iter().flat_map(|row| &row.cells) {
                    host_texts(&cell.blocks, texts);
                }
            }
            _ => {}
        }
    }
}

fn options() -> Options {
    let mut options = Options {
        render_changes: false,
        show_formatting_marks: false,
        ..Options::default()
    };
    options.set_pageless(false);
    options
}

fn mark(text: &str, style: fn(String) -> DecorationStyle) -> Vec<DecoratedRange> {
    let start = text.find(WORD).expect("the marked word");
    vec![DecoratedRange {
        start,
        end: start + WORD.len(),
        style: style(COLOR.into()),
    }]
}

fn underline(color: String) -> DecorationStyle {
    DecorationStyle::Underline {
        color,
        thickness_px: None,
    }
}

/// The lines drawn in the mark's colour on each page.
fn marks(pages: &[RecordingPainter]) -> Vec<Vec<Op>> {
    pages
        .iter()
        .map(|page| {
            let mut own = false;
            page.ops()
                .into_iter()
                .filter(|op| match op {
                    Op::SetStrokeStyle(style) => {
                        own = style == COLOR;
                        false
                    }
                    Op::MoveTo(..) | Op::LineTo(..) => own,
                    _ => false,
                })
                .collect()
        })
        .collect()
}

/// Asks about the marked word's paragraph as a host does, and returns what the
/// answer paints on each page.
fn marked(body: &str, style: fn(String) -> DecorationStyle) -> Vec<Vec<Op>> {
    let model = load(body);
    let document = model.document.as_ref().expect("document");
    let mut texts = Vec::new();
    host_texts(&document.body.as_ref().expect("body").elements, &mut texts);
    let text = texts
        .into_iter()
        .find(|text| text.contains(WORD))
        .expect("the marked paragraph");

    let (host, pages) = PerPageRecordingHost::new(PAGES);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).expect("renderer");
    renderer.sync_word_document(&model);
    renderer.register_plugin(Box::new(HostPlugin));
    renderer.render(document, &options()).expect("render");
    let asked = renderer.take_pending_decorations();
    assert!(asked.contains(&text), "{text:?} is not in {asked:?}");
    renderer.apply_decoration_result(text.clone(), mark(&text, style));
    renderer.prepare_decoration_repaint(&[text]);
    for page in &pages {
        page.clear();
    }
    renderer.render(document, &options()).expect("render");
    marks(&pages)
}

/// Name, runs that show something else than their text, and runs whose text is
/// what those show.
fn runs() -> Vec<(&'static str, String, String)> {
    let hidden = r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>秘密の文</w:t></w:r>"#;
    let deleted = r#"<w:del w:id="1" w:author="A"><w:r><w:delText>消去</w:delText></w:r></w:del>"#;
    let page = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>9999</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let note = r#"<w:r><w:footnoteReference w:id="2"/></w:r>"#;
    let tail = run("前の語 対象 後の語");
    // The note mark moves the text after it, so mark a word on the next line.
    let broken = format!("<w:r><w:br/></w:r>{tail}");
    vec![
        (
            "hidden text",
            format!("{}{hidden}{tail}", run("頭")),
            format!("{}{tail}", run("頭")),
        ),
        (
            "a deletion",
            format!("{}{deleted}{tail}", run("頭")),
            format!("{}{tail}", run("頭")),
        ),
        (
            "a page number",
            format!("{}{page}{tail}", run("頭")),
            format!("{}{}{tail}", run("頭"), run("1")),
        ),
        (
            "a note mark",
            format!("{}{note}{broken}", run("頭")),
            format!("{}{broken}", run("頭")),
        ),
    ]
}

/// Name, the body around the marked runs, and the pages the word is on.
type Place = (&'static str, fn(&str) -> String, &'static [usize]);

const PLACES: [Place; 6] = [
    ("cell", |runs| table(&row("", "", &paragraph(runs))), &[0]),
    (
        "nested table",
        |runs| {
            let nested = table(&row("", "", &paragraph(runs)));
            table(&row("", "", &format!("{nested}{}", paragraph(""))))
        },
        &[0],
    ),
    (
        "cell split over pages",
        |runs| {
            let filler = "<w:r><w:t>行</w:t><w:br/></w:r>".repeat(60);
            table(&row("", "", &paragraph(&format!("{filler}{runs}"))))
        },
        &[1],
    ),
    (
        "repeated header row",
        |runs| {
            let rows = row("", "", &paragraph(&run("行"))).repeat(80);
            table(&format!(
                "{}{rows}",
                row("<w:tblHeader/>", "", &paragraph(runs))
            ))
        },
        &[0, 1],
    ),
    (
        "vertical cell",
        |runs| {
            table(&row(
                r#"<w:trHeight w:val="5000" w:hRule="exact"/>"#,
                r#"<w:textDirection w:val="tbRl"/>"#,
                &paragraph(runs),
            ))
        },
        &[0],
    ),
    (
        "rotated cell",
        |runs| {
            table(&row(
                r#"<w:trHeight w:val="5000" w:hRule="exact"/>"#,
                r#"<w:textDirection w:val="btLr"/>"#,
                &paragraph(runs),
            ))
        },
        &[0],
    ),
];

#[test]
fn a_mark_in_a_cell_is_on_the_text_the_host_named() {
    for (place, body, on) in PLACES {
        for (name, shown_otherwise, plain) in runs() {
            let expected = marked(&body(&plain), underline);
            let painted: Vec<usize> = (0..PAGES)
                .filter(|&page| !expected[page].is_empty())
                .collect();
            assert!(painted.starts_with(on), "{place}, {name}: on {painted:?}");
            assert_eq!(
                marked(&body(&shown_otherwise), underline),
                expected,
                "{place}, {name}"
            );
        }
    }
}

/// Every kind of line, in a cell whose hidden text comes first.
#[test]
fn every_kind_of_line_is_drawn_in_a_cell() {
    let kinds: [fn(String) -> DecorationStyle; 3] = [
        underline,
        |color| DecorationStyle::Squiggly { color },
        |color| DecorationStyle::DoubleUnderline { color },
    ];
    let (_, hidden, plain) = runs().swap_remove(0);
    for kind in kinds {
        let body = |runs: &str| table(&row("", "", &paragraph(runs)));
        let expected = marked(&body(&plain), kind);
        assert!(!expected[0].is_empty(), "{:?}", kind(String::new()));
        assert_eq!(marked(&body(&hidden), kind), expected);
    }
}
