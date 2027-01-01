//! Table structure edits driven through edit → save → reopen → validate.
//!
//! The oracle reads the saved `word/document.xml` independently of the
//! reader and checks Word's table invariants on every saved state: grid
//! accounting, vertical merge chains, cell-final paragraphs and leading
//! repeat-header blocks. Each edit also carries its own expectation (merge
//! regions, header flags and heights after row inserts/deletes, columns
//! shifted up by cell deletes, split-table halves, merge/unmerge round
//! trips, text conversions).
#[path = "support/package_integrity.rs"]
mod package_integrity;

use futures::executor::block_on;
use jade_docx_document_core::commands::CommandExecutor;
use jade_docx_document_core::document::{BodyElement, Document, Paragraph, TableRowHeightRule};
use jade_docx_document_core::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_document_core::{word_document::WordDocument, Options};
use jade_docx_headless_api::{
    HeadlessCommand, HeadlessEditRequest, HeadlessTableCellDeleteDirection,
    HeadlessTableCellInsertDirection, HeadlessTableCellSelection, HeadlessTableFitMode,
};
use proptest::prelude::*;
use std::io::{Cursor, Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn cell(text: &str, tc_pr: &str) -> String {
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/>{tc_pr}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
    )
}

const SHADED: &str = r#"<w:shd w:val="clear" w:color="auto" w:fill="FFFF00"/>"#;

fn table_properties() -> &'static str {
    r#"<w:tblPr><w:tblW w:w="0" w:type="auto"/><w:jc w:val="center"/><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:right w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders><w:tblLayout w:type="fixed"/><w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="1" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/></w:tblPr>"#
}

/// Table A: 5 x 4 with a header row, a vertical merge in column 0 over rows
/// 1-3, an exact-height row 2, a horizontal span in row 4 and a shaded cell
/// at its start. Table B: 3 x 3 with gridBefore and gridAfter rows, the
/// gridAfter one with an at-least height.
fn seed_body() -> String {
    let grid = |n: usize| {
        format!(
            "<w:tblGrid>{}</w:tblGrid>",
            r#"<w:gridCol w:w="2000"/>"#.repeat(n)
        )
    };
    let mut a = format!("<w:tbl>{}{}", table_properties(), grid(4));
    for row in 0..5 {
        a.push_str("<w:tr>");
        match row {
            0 => a.push_str("<w:trPr><w:tblHeader/></w:trPr>"),
            2 => a.push_str(r#"<w:trPr><w:trHeight w:val="1200" w:hRule="exact"/></w:trPr>"#),
            _ => {}
        }
        for column in 0..4 {
            let text = format!("a{row}{column}");
            match (row, column) {
                (1, 0) => a.push_str(&cell(&text, r#"<w:vMerge w:val="restart"/>"#)),
                (2 | 3, 0) => a.push_str(&cell("", "<w:vMerge/>")),
                (4, 0) => a.push_str(&cell(&text, SHADED)),
                (4, 1) => a.push_str(&cell(&text, r#"<w:gridSpan w:val="2"/>"#)),
                (4, 2) => {}
                _ => a.push_str(&cell(&text, "")),
            }
        }
        a.push_str("</w:tr>");
    }
    a.push_str("</w:tbl>");
    let mut b = format!("<w:tbl>{}{}", table_properties(), grid(3));
    for row in 0..3 {
        b.push_str("<w:tr>");
        match row {
            1 => {
                b.push_str(r#"<w:trPr><w:gridBefore w:val="1"/><w:wBefore w:w="2000" w:type="dxa"/></w:trPr>"#);
                b.push_str(&cell("b11", ""));
                b.push_str(&cell("b12", ""));
            }
            2 => {
                b.push_str(r#"<w:trPr><w:gridAfter w:val="1"/><w:wAfter w:w="2000" w:type="dxa"/><w:trHeight w:val="400"/></w:trPr>"#);
                b.push_str(&cell("b20", ""));
                b.push_str(&cell("b21", ""));
            }
            _ => {
                for column in 0..3 {
                    b.push_str(&cell(&format!("b{row}{column}"), ""));
                }
            }
        }
        b.push_str("</w:tr>");
    }
    b.push_str("</w:tbl>");
    let p = |text: &str| format!("<w:p><w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r></w:p>");
    let tabbed = |fields: &[&str]| {
        let runs: Vec<String> = fields
            .iter()
            .map(|field| format!("<w:r><w:t>{field}</w:t></w:r>"))
            .collect();
        format!("<w:p>{}</w:p>", runs.join("<w:r><w:tab/></w:r>"))
    };
    format!(
        "{}{a}{}{b}{}{}{}{}",
        p("intro"),
        p("mid"),
        tabbed(&["x1", "x2", "x3"]),
        tabbed(&["y1", "y2"]),
        tabbed(&["z1", "z2", "z3"]),
        p("end"),
    )
}

fn package(body: &str) -> Vec<u8> {
    let document = format!(
        r#"<w:document xmlns:w="{W}"><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        ("word/document.xml", document.as_str()),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn seed() -> Vec<u8> {
    package(&seed_body())
}

// ---------------------------------------------------------------------------
// Independent XML oracle

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VMerge {
    Restart,
    Continue,
}

#[derive(Clone, Debug, PartialEq)]
struct XCell {
    start: usize,
    span: usize,
    vmerge: Option<VMerge>,
    paragraphs: Vec<String>,
    ends_with_paragraph: bool,
}

/// A row height in twips and its rule, `atLeast` when `w:hRule` is absent.
type Height = Option<(u32, String)>;

#[derive(Clone, Debug, PartialEq)]
struct XRow {
    before: usize,
    after: usize,
    header: bool,
    cant_split: bool,
    height: Height,
    cells: Vec<XCell>,
}

#[derive(Clone, Debug, PartialEq)]
struct XTable {
    properties: String,
    grid: Vec<String>,
    rows: Vec<XRow>,
}

#[derive(Clone, Debug, PartialEq)]
enum XBlock {
    Paragraph(String),
    Table(XTable),
}

#[derive(Clone, Debug)]
struct XBody {
    blocks: Vec<XBlock>,
    /// Every paragraph's text in document order, as the text model numbers
    /// paragraph surfaces.
    paragraphs: Vec<String>,
    /// Surface index of each top-level paragraph, by its body block index.
    surfaces: Vec<Option<usize>>,
}

impl XBody {
    fn tables(&self) -> Vec<&XTable> {
        self.blocks
            .iter()
            .filter_map(|block| match block {
                XBlock::Table(table) => Some(table),
                XBlock::Paragraph(_) => None,
            })
            .collect()
    }

    fn table_block(&self, order: usize) -> usize {
        self.blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| matches!(block, XBlock::Table(_)))
            .nth(order)
            .unwrap()
            .0
    }
}

fn w<'a, 'i>(node: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
    node.children().find(|child| child.has_tag_name((W, name)))
}

fn number(node: Option<roxmltree::Node>, default: usize) -> usize {
    node.and_then(|node| node.attribute((W, "val")))
        .map_or(default, |value| value.parse().expect("integer w:val"))
}

fn on(node: Option<roxmltree::Node>) -> bool {
    node.is_some_and(|node| !matches!(node.attribute((W, "val")), Some("0" | "false" | "off")))
}

fn paragraph_text(p: roxmltree::Node) -> String {
    p.descendants()
        .filter_map(|n| {
            if n.has_tag_name((W, "t")) {
                Some(n.text().unwrap_or(""))
            } else if n.has_tag_name((W, "tab"))
                && !n.parent().is_some_and(|p| p.has_tag_name((W, "tabs")))
            {
                Some("\t")
            } else {
                None
            }
        })
        .collect()
}

/// A canonical form of an element: name, sorted attributes, children.
fn canonical(node: roxmltree::Node) -> String {
    let mut attributes: Vec<String> = node
        .attributes()
        .map(|a| format!("{}={}", a.name(), a.value()))
        .collect();
    attributes.sort();
    let children: Vec<String> = node
        .children()
        .filter(|n| n.is_element())
        .map(canonical)
        .collect();
    format!(
        "<{} {}>{}</>",
        node.tag_name().name(),
        attributes.join(" "),
        children.concat()
    )
}

fn parse_table(tbl: roxmltree::Node) -> XTable {
    let properties = w(tbl, "tblPr").map(canonical).unwrap_or_default();
    let grid = w(tbl, "tblGrid")
        .map(|grid| {
            grid.children()
                .filter(|n| n.has_tag_name((W, "gridCol")))
                .map(canonical)
                .collect()
        })
        .unwrap_or_default();
    let rows = tbl
        .children()
        .filter(|n| n.has_tag_name((W, "tr")))
        .map(|tr| {
            let tr_pr = w(tr, "trPr");
            let before = number(tr_pr.and_then(|p| w(p, "gridBefore")), 0);
            let after = number(tr_pr.and_then(|p| w(p, "gridAfter")), 0);
            let mut start = before;
            let cells = tr
                .children()
                .filter(|n| n.has_tag_name((W, "tc")))
                .map(|tc| {
                    let tc_pr = w(tc, "tcPr");
                    let span = number(tc_pr.and_then(|p| w(p, "gridSpan")), 1);
                    let vmerge = tc_pr.and_then(|p| w(p, "vMerge")).map(|v| {
                        if v.attribute((W, "val")) == Some("restart") {
                            VMerge::Restart
                        } else {
                            VMerge::Continue
                        }
                    });
                    let cell = XCell {
                        start,
                        span,
                        vmerge,
                        paragraphs: tc
                            .children()
                            .filter(|n| n.has_tag_name((W, "p")))
                            .map(paragraph_text)
                            .collect(),
                        ends_with_paragraph: tc
                            .children()
                            .rfind(|n| n.is_element())
                            .is_some_and(|n| n.has_tag_name((W, "p"))),
                    };
                    start += span;
                    cell
                })
                .collect();
            XRow {
                before,
                after,
                header: on(tr_pr.and_then(|p| w(p, "tblHeader"))),
                cant_split: on(tr_pr.and_then(|p| w(p, "cantSplit"))),
                height: tr_pr.and_then(|p| w(p, "trHeight")).map(|h| {
                    (
                        number(Some(h), 0) as u32,
                        h.attribute((W, "hRule")).unwrap_or("atLeast").to_string(),
                    )
                }),
                cells,
            }
        })
        .collect();
    XTable {
        properties,
        grid,
        rows,
    }
}

fn document_xml(bytes: &[u8]) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).expect("valid ZIP");
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .expect("main part")
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

fn parse_body(bytes: &[u8]) -> XBody {
    let xml = document_xml(bytes);
    let parsed = roxmltree::Document::parse(&xml).expect("document XML");
    let body = parsed
        .descendants()
        .find(|n| n.has_tag_name((W, "body")))
        .expect("w:body");
    let all: Vec<roxmltree::Node> = body
        .descendants()
        .filter(|n| n.has_tag_name((W, "p")))
        .collect();
    let mut blocks = Vec::new();
    let mut surfaces = Vec::new();
    for child in body.children().filter(|n| n.is_element()) {
        if child.has_tag_name((W, "p")) {
            surfaces.push(all.iter().position(|p| *p == child));
            blocks.push(XBlock::Paragraph(paragraph_text(child)));
        } else if child.has_tag_name((W, "tbl")) {
            surfaces.push(None);
            blocks.push(XBlock::Table(parse_table(child)));
        }
    }
    XBody {
        blocks,
        paragraphs: all.into_iter().map(paragraph_text).collect(),
        surfaces,
    }
}

/// Merge regions of two or more rows: (grid start, span, top row, bottom row).
fn merge_regions(table: &XTable) -> Vec<(usize, usize, usize, usize)> {
    let mut regions = Vec::new();
    for (r, row) in table.rows.iter().enumerate() {
        for cell in &row.cells {
            if cell.vmerge != Some(VMerge::Restart) {
                continue;
            }
            let mut bottom = r;
            while let Some(next) = table.rows.get(bottom + 1).and_then(|next| {
                next.cells
                    .iter()
                    .find(|c| c.start == cell.start && c.span == cell.span)
            }) {
                if next.vmerge != Some(VMerge::Continue) {
                    break;
                }
                bottom += 1;
            }
            if bottom > r {
                regions.push((cell.start, cell.span, r, bottom));
            }
        }
    }
    regions.sort();
    regions
}

fn grid_width(table: &XTable) -> usize {
    table.grid.len()
}

fn cell_at(row: &XRow, column: usize) -> Option<&XCell> {
    row.cells
        .iter()
        .find(|cell| cell.start <= column && column < cell.start + cell.span)
}

fn texts(table: &XTable) -> Vec<String> {
    table
        .rows
        .iter()
        .flat_map(|row| &row.cells)
        .flat_map(|cell| &cell.paragraphs)
        .filter(|text| !text.is_empty())
        .cloned()
        .collect()
}

/// Word moves every merged cell's paragraphs, in reading order, into the
/// top-left cell of the merge; unmerging leaves them there.
fn texts_after_merge(table: &XTable, (r, c, h, w): Rect) -> Vec<String> {
    let inside =
        |row: usize, cell: &XCell| (r..r + h).contains(&row) && (c..c + w).contains(&cell.start);
    let mut moved = Vec::new();
    for (row, cells) in table.rows.iter().enumerate() {
        for cell in &cells.cells {
            if inside(row, cell) {
                moved.extend(cell.paragraphs.iter().filter(|t| !t.is_empty()).cloned());
            }
        }
    }
    let mut out = Vec::new();
    for (row, cells) in table.rows.iter().enumerate() {
        for cell in &cells.cells {
            if !inside(row, cell) {
                out.extend(cell.paragraphs.iter().filter(|t| !t.is_empty()).cloned());
            } else if row == r && cell.start == c {
                out.append(&mut moved);
            }
        }
    }
    out
}

fn cell_count(table: &XTable) -> usize {
    table.rows.iter().map(|row| row.cells.len()).sum()
}

/// Word's structural invariants on every table of a saved document.
fn assert_table_invariants(body: &XBody, context: &str) {
    for (t, table) in body.tables().into_iter().enumerate() {
        let grid = grid_width(table);
        assert!(grid > 0, "{context}: table {t} has no grid");
        assert!(!table.rows.is_empty(), "{context}: table {t} has no rows");
        for (r, row) in table.rows.iter().enumerate() {
            assert!(
                !row.cells.is_empty(),
                "{context}: table {t} row {r} has no cells"
            );
            let total: usize =
                row.before + row.cells.iter().map(|c| c.span).sum::<usize>() + row.after;
            assert_eq!(
                total, grid,
                "{context}: table {t} row {r}: gridBefore {} + spans {:?} + gridAfter {} != {grid} gridCol",
                row.before,
                row.cells.iter().map(|c| c.span).collect::<Vec<_>>(),
                row.after
            );
            for cell in &row.cells {
                assert!(
                    cell.ends_with_paragraph,
                    "{context}: table {t} row {r} cell at grid {} does not end with a paragraph",
                    cell.start
                );
                if cell.vmerge == Some(VMerge::Continue) {
                    let above = r.checked_sub(1).and_then(|above| {
                        table.rows[above]
                            .cells
                            .iter()
                            .find(|c| c.start == cell.start)
                    });
                    assert!(
                        above.is_some_and(|above| above.span == cell.span && above.vmerge.is_some()),
                        "{context}: table {t} row {r}: vMerge continuation at grid {} span {} has no restart above (above: {above:?})",
                        cell.start,
                        cell.span
                    );
                }
            }
        }
        let flags: Vec<bool> = table.rows.iter().map(|row| row.header).collect();
        assert!(
            flags.windows(2).all(|pair| pair[0] || !pair[1]),
            "{context}: table {t} repeat-header rows are not a leading block: {flags:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Text model (in memory and reopened)

#[derive(Debug, PartialEq)]
struct MCell {
    span: usize,
    vmerge: Option<VMerge>,
    paragraphs: Vec<String>,
}

#[derive(Debug, PartialEq)]
struct MRow {
    before: usize,
    after: usize,
    header: bool,
    cant_split: bool,
    height: Height,
    cells: Vec<MCell>,
}

#[derive(Debug, PartialEq)]
enum MBlock {
    Paragraph(String),
    Table(Vec<MRow>),
}

fn model_text(paragraph: &Paragraph) -> String {
    paragraph.runs.iter().map(|run| run.text.as_str()).collect()
}

fn model_blocks(document: &Document, context: &str) -> Vec<MBlock> {
    let body = document.body.as_ref().expect("body");
    body.elements
        .iter()
        .filter_map(|element| match element {
            BodyElement::Paragraph(p) => Some(MBlock::Paragraph(model_text(p))),
            BodyElement::Table(table) => Some(MBlock::Table(
                table
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(r, row)| MRow {
                        before: row.grid_before.unwrap_or(0) as usize,
                        after: row.grid_after.unwrap_or(0) as usize,
                        header: row.is_header,
                        cant_split: row.cant_split,
                        height: row.height.map(|height| {
                            (
                                (height * 20.0).round() as u32,
                                match row.height_rule.unwrap_or(TableRowHeightRule::AtLeast) {
                                    TableRowHeightRule::Auto => "auto",
                                    TableRowHeightRule::AtLeast => "atLeast",
                                    TableRowHeightRule::Exact => "exact",
                                }
                                .to_string(),
                            )
                        }),
                        cells: row
                            .cells
                            .iter()
                            .map(|cell| {
                                assert!(
                                    matches!(cell.blocks.last(), Some(BodyElement::Paragraph(_))),
                                    "{context}: model row {r} has a cell that does not end with a paragraph"
                                );
                                MCell {
                                    span: cell.span.unwrap_or(1) as usize,
                                    vmerge: cell.vertical_merge.as_deref().map(|v| {
                                        if v == "restart" {
                                            VMerge::Restart
                                        } else {
                                            VMerge::Continue
                                        }
                                    }),
                                    paragraphs: cell
                                        .blocks
                                        .iter()
                                        .filter_map(|b| match b {
                                            BodyElement::Paragraph(p) => Some(model_text(p)),
                                            _ => None,
                                        })
                                        .collect(),
                                }
                            })
                            .collect(),
                    })
                    .collect(),
            )),
            BodyElement::Math(_) => None,
        })
        .collect()
}

fn xml_blocks(body: &XBody) -> Vec<MBlock> {
    body.blocks
        .iter()
        .map(|block| match block {
            XBlock::Paragraph(text) => MBlock::Paragraph(text.clone()),
            XBlock::Table(table) => MBlock::Table(
                table
                    .rows
                    .iter()
                    .map(|row| MRow {
                        before: row.before,
                        after: row.after,
                        header: row.header,
                        cant_split: row.cant_split,
                        height: row.height.clone(),
                        cells: row
                            .cells
                            .iter()
                            .map(|cell| MCell {
                                span: cell.span,
                                vmerge: cell.vmerge,
                                paragraphs: cell.paragraphs.clone(),
                            })
                            .collect(),
                    })
                    .collect(),
            ),
        })
        .collect()
}

fn surface_texts(doc: &WordDocument) -> Vec<String> {
    (0..doc.paragraph_count())
        .map(|i| doc.paragraph(i).map(model_text).unwrap_or_default())
        .collect()
}

/// Saves `doc`, validates the package and the tables, reopens it and checks
/// that the edited text model, the reopened one and the XML all agree.
fn save_and_check(doc: &WordDocument, context: &str) -> (Vec<u8>, XBody) {
    let saved = doc.export_docx().expect("export");
    package_integrity::assert_valid_package(&saved);
    let body = parse_body(&saved);
    assert_table_invariants(&body, context);
    let reopened = block_on(WordDocument::load(&saved, &Options::default())).expect("reopen");
    let xml = xml_blocks(&body);
    let edited = model_blocks(doc.document.as_ref().expect("document"), context);
    let reread = model_blocks(reopened.document.as_ref().expect("document"), context);
    assert_eq!(
        reread, xml,
        "{context}: reopened model differs from saved XML"
    );
    assert_eq!(
        edited, xml,
        "{context}: edited model differs from saved XML"
    );
    assert_eq!(
        surface_texts(doc),
        body.paragraphs,
        "{context}: edited text model paragraphs differ from saved XML"
    );
    assert_eq!(
        surface_texts(&reopened),
        body.paragraphs,
        "{context}: reopened text model paragraphs differ from saved XML"
    );
    (saved, body)
}

// ---------------------------------------------------------------------------
// Operations

#[derive(Clone, Debug)]
enum Op {
    /// Insert above or below row `r`, from row `r` or any `template`.
    InsertRow {
        t: usize,
        r: usize,
        above: bool,
        template: Option<usize>,
    },
    DeleteRow {
        t: usize,
        r: usize,
    },
    Merge {
        t: usize,
        r: usize,
        c: usize,
        h: usize,
        w: usize,
    },
    MergeUnmerge {
        t: usize,
        r: usize,
        c: usize,
        h: usize,
        w: usize,
    },
    Unmerge {
        t: usize,
        r: usize,
        c: usize,
    },
    SplitTable {
        t: usize,
        r: usize,
    },
    SplitCell {
        t: usize,
        r: usize,
        c: usize,
        columns: usize,
        rows: usize,
    },
    InsertCell {
        t: usize,
        r: usize,
        c: usize,
        down: bool,
    },
    DeleteCell {
        t: usize,
        r: usize,
        c: usize,
        up: bool,
    },
    CloneRow {
        t: usize,
        source: usize,
        target: usize,
        clear: bool,
    },
    HeaderRows {
        t: usize,
        k: usize,
    },
    CantSplit {
        t: usize,
        r: usize,
        on: bool,
    },
    Fit {
        t: usize,
        mode: u8,
    },
    TextToTable {
        p: usize,
        n: usize,
    },
    TableToText {
        t: usize,
    },
    InsertTable {
        p: usize,
        rows: usize,
        columns: usize,
    },
}

fn op() -> impl Strategy<Value = Op> {
    let i = || 0usize..64;
    prop_oneof![
        4 => (i(), i(), any::<bool>(), prop::option::of(i())).prop_map(|(t, r, above, template)| Op::InsertRow { t, r, above, template }),
        3 => (i(), i()).prop_map(|(t, r)| Op::DeleteRow { t, r }),
        3 => (i(), i(), i(), 1usize..4, 1usize..4).prop_map(|(t, r, c, h, w)| Op::Merge { t, r, c, h, w }),
        3 => (i(), i(), i(), 1usize..4, 1usize..4).prop_map(|(t, r, c, h, w)| Op::MergeUnmerge { t, r, c, h, w }),
        2 => (i(), i(), i()).prop_map(|(t, r, c)| Op::Unmerge { t, r, c }),
        2 => (i(), i()).prop_map(|(t, r)| Op::SplitTable { t, r }),
        2 => (i(), i(), i(), 1usize..4, 1usize..4).prop_map(|(t, r, c, columns, rows)| Op::SplitCell { t, r, c, columns, rows }),
        2 => (i(), i(), i(), any::<bool>()).prop_map(|(t, r, c, down)| Op::InsertCell { t, r, c, down }),
        2 => (i(), i(), i(), any::<bool>()).prop_map(|(t, r, c, up)| Op::DeleteCell { t, r, c, up }),
        2 => (i(), i(), i(), any::<bool>()).prop_map(|(t, source, target, clear)| Op::CloneRow { t, source, target, clear }),
        2 => (i(), 0usize..4).prop_map(|(t, k)| Op::HeaderRows { t, k }),
        1 => (i(), i(), any::<bool>()).prop_map(|(t, r, on)| Op::CantSplit { t, r, on }),
        1 => (i(), 0u8..3).prop_map(|(t, mode)| Op::Fit { t, mode }),
        1 => (i(), 1usize..4).prop_map(|(p, n)| Op::TextToTable { p, n }),
        1 => i().prop_map(|t| Op::TableToText { t }),
        1 => (i(), 1usize..4, 1usize..4).prop_map(|(p, rows, columns)| Op::InsertTable { p, rows, columns }),
    ]
}

/// What a step must have done to the saved document, beyond the invariants.
enum Expect {
    Nothing,
    /// Merge regions after a row insert (`index`) or delete.
    RowInserted {
        t: usize,
        index: usize,
        template: usize,
    },
    RowDeleted {
        t: usize,
        index: usize,
    },
    /// Header flags are exactly a leading block of `k` rows.
    HeaderRows {
        t: usize,
        k: usize,
    },
    SplitTable {
        t: usize,
        r: usize,
    },
    TextToTable {
        block: usize,
        rows: Vec<Vec<String>>,
    },
    TableToText {
        t: usize,
    },
    /// The column's cells from row `r` down moved up one row; its last cell
    /// is blank and every other cell is where it was.
    CellsShiftedUp {
        t: usize,
        r: usize,
        column: usize,
    },
}

type Rect = (usize, usize, usize, usize);

/// The cell selection of a rectangle of grid columns, as the UI sends it;
/// `None` unless every row's cells tile the rectangle exactly.
fn rect_selection(table: &XTable, (r, c, h, w): Rect) -> Option<Vec<HeadlessTableCellSelection>> {
    let mut cells = Vec::new();
    for row in r..r + h {
        let row_cells: Vec<&XCell> = table
            .rows
            .get(row)?
            .cells
            .iter()
            .filter(|cell| cell.start < c + w && c < cell.start + cell.span)
            .collect();
        let first = row_cells.first()?;
        let last = row_cells.last()?;
        if first.start != c || last.start + last.span != c + w {
            return None;
        }
        cells.extend(
            row_cells
                .into_iter()
                .map(|cell| HeadlessTableCellSelection {
                    row,
                    column: cell.start,
                    column_span: cell.span,
                }),
        );
    }
    Some(cells)
}

fn plan(body: &XBody, op: &Op) -> Option<(Vec<HeadlessCommand>, Expect)> {
    let tables = body.tables();
    let pick = |t: usize| (!tables.is_empty()).then(|| t % tables.len());
    let table = |t: usize| tables[t];
    let row_of = |t: usize, r: usize| r % table(t).rows.len();
    let column_of = |t: usize, c: usize| c % grid_width(table(t));
    Some(match *op {
        Op::InsertRow {
            t,
            r,
            above,
            template,
        } => {
            let t = pick(t)?;
            let r = row_of(t, r);
            let index = if above { r } else { r + 1 };
            let template = template.map_or(r, |template| row_of(t, template));
            (
                vec![HeadlessCommand::InsertTableRow {
                    table_order_index: t,
                    row_index: index,
                    template_row: Some(template),
                }],
                Expect::RowInserted { t, index, template },
            )
        }
        Op::DeleteRow { t, r } => {
            let t = pick(t)?;
            if table(t).rows.len() < 2 {
                return None;
            }
            let r = row_of(t, r);
            (
                vec![HeadlessCommand::DeleteTableRow {
                    table_order_index: t,
                    row_index: r,
                }],
                Expect::RowDeleted { t, index: r },
            )
        }
        Op::Merge { t, r, c, h, w } | Op::MergeUnmerge { t, r, c, h, w } => {
            let t = pick(t)?;
            let (r, c) = (row_of(t, r), column_of(t, c));
            let h = h.min(table(t).rows.len() - r);
            let w = w.min(grid_width(table(t)) - c);
            let cells = rect_selection(table(t), (r, c, h, w))?;
            if cells.len() < 2 {
                return None;
            }
            if matches!(op, Op::MergeUnmerge { .. }) {
                return None; // handled by `merge_unmerge`
            }
            (
                vec![HeadlessCommand::MergeTableCells {
                    table_order_index: t,
                    selected_cells: cells,
                }],
                Expect::Nothing,
            )
        }
        Op::Unmerge { t, r, c } => {
            let t = pick(t)?;
            let r = row_of(t, r);
            let cell = cell_at(&table(t).rows[r], column_of(t, c))?;
            if cell.span < 2 && cell.vmerge != Some(VMerge::Restart) {
                return None;
            }
            (
                vec![HeadlessCommand::UnmergeTableCells {
                    table_order_index: t,
                    target_cells: vec![HeadlessTableCellSelection {
                        row: r,
                        column: cell.start,
                        column_span: cell.span,
                    }],
                }],
                Expect::Nothing,
            )
        }
        Op::SplitTable { t, r } => {
            let t = pick(t)?;
            let r = row_of(t, r);
            (
                vec![HeadlessCommand::SplitTable {
                    table_order_index: t,
                    row_index: r,
                }],
                Expect::SplitTable { t, r },
            )
        }
        Op::SplitCell {
            t,
            r,
            c,
            columns,
            rows,
        } => {
            let t = pick(t)?;
            let r = row_of(t, r);
            let column = cell_at(&table(t).rows[r], column_of(t, c))?.start;
            (
                vec![HeadlessCommand::SplitTableCell {
                    table_order_index: t,
                    row: r,
                    column,
                    columns,
                    rows,
                }],
                Expect::Nothing,
            )
        }
        Op::InsertCell { t, r, c, down } => {
            let t = pick(t)?;
            let r = row_of(t, r);
            let column = cell_at(&table(t).rows[r], column_of(t, c))?.start;
            (
                vec![HeadlessCommand::InsertTableCell {
                    table_order_index: t,
                    row: r,
                    column,
                    direction: if down {
                        HeadlessTableCellInsertDirection::ShiftDown
                    } else {
                        HeadlessTableCellInsertDirection::ShiftRight
                    },
                }],
                Expect::Nothing,
            )
        }
        Op::DeleteCell { t, r, c, up } => {
            let t = pick(t)?;
            let r = row_of(t, r);
            let column = cell_at(&table(t).rows[r], column_of(t, c))?.start;
            (
                vec![HeadlessCommand::DeleteTableCell {
                    table_order_index: t,
                    row: r,
                    column,
                    direction: if up {
                        HeadlessTableCellDeleteDirection::ShiftUp
                    } else {
                        HeadlessTableCellDeleteDirection::ShiftLeft
                    },
                }],
                if up {
                    Expect::CellsShiftedUp { t, r, column }
                } else {
                    Expect::Nothing
                },
            )
        }
        Op::CloneRow {
            t,
            source,
            target,
            clear,
        } => {
            let t = pick(t)?;
            let source = row_of(t, source);
            let target = target % (table(t).rows.len() + 1);
            // Only clones that keep the header block leading: a header row
            // cloned into the block, or a body row cloned below it.
            let headers = table(t).rows.iter().take_while(|row| row.header).count();
            let ok = if table(t).rows[source].header {
                target <= headers
            } else {
                target >= headers
            };
            if !ok {
                return None;
            }
            (
                vec![HeadlessCommand::CloneTableRow {
                    table_order_index: t,
                    source_row: source,
                    target_row: target,
                    clear_text: clear,
                }],
                Expect::Nothing,
            )
        }
        Op::HeaderRows { t, k } => {
            let t = pick(t)?;
            let k = k.min(table(t).rows.len());
            let commands: Vec<_> = table(t)
                .rows
                .iter()
                .enumerate()
                .filter(|(r, row)| row.header != (*r < k))
                .map(|(r, _)| HeadlessCommand::SetTableRowProperties {
                    table_order_index: t,
                    row: r,
                    repeat_header: Some(r < k),
                    cant_split: None,
                })
                .collect();
            if commands.is_empty() {
                return None;
            }
            // Turning headers off from the top would leave a gap mid-way, so
            // switch rows off from the bottom up and on from the top down.
            let mut commands = commands;
            commands.sort_by_key(|command| match command {
                HeadlessCommand::SetTableRowProperties {
                    row,
                    repeat_header: Some(false),
                    ..
                } => (0, usize::MAX - row),
                HeadlessCommand::SetTableRowProperties { row, .. } => (1, *row),
                _ => unreachable!(),
            });
            (commands, Expect::HeaderRows { t, k })
        }
        Op::CantSplit { t, r, on } => {
            let t = pick(t)?;
            (
                vec![HeadlessCommand::SetTableRowProperties {
                    table_order_index: t,
                    row: row_of(t, r),
                    repeat_header: None,
                    cant_split: Some(on),
                }],
                Expect::Nothing,
            )
        }
        Op::Fit { t, mode } => {
            let t = pick(t)?;
            (
                vec![HeadlessCommand::SetTableFit {
                    table_order_index: t,
                    mode: [
                        HeadlessTableFitMode::Contents,
                        HeadlessTableFitMode::Window,
                        HeadlessTableFitMode::Fixed,
                    ][mode as usize],
                }],
                Expect::Nothing,
            )
        }
        Op::TextToTable { p, n } => {
            // A run of consecutive top-level paragraphs.
            let starts: Vec<usize> = (0..body.blocks.len())
                .filter(|&b| matches!(body.blocks[b], XBlock::Paragraph(_)))
                .collect();
            if starts.is_empty() {
                return None;
            }
            let first = starts[p % starts.len()];
            let mut last = first;
            while last + 1 < body.blocks.len()
                && last + 1 < first + n
                && matches!(body.blocks[last + 1], XBlock::Paragraph(_))
            {
                last += 1;
            }
            let rows: Vec<Vec<String>> = body.blocks[first..=last]
                .iter()
                .map(|block| match block {
                    XBlock::Paragraph(text) => text.split('\t').map(str::to_string).collect(),
                    XBlock::Table(_) => unreachable!(),
                })
                .collect();
            (
                vec![HeadlessCommand::ConvertTextToTable {
                    start_paragraph: body.surfaces[first].unwrap(),
                    end_paragraph: body.surfaces[last].unwrap(),
                    separator: "tab".into(),
                    columns: None,
                }],
                Expect::TextToTable { block: first, rows },
            )
        }
        Op::TableToText { t } => {
            let t = pick(t)?;
            (
                vec![HeadlessCommand::ConvertTableToText {
                    table_order_index: t,
                    separator: "tab".into(),
                }],
                Expect::TableToText { t },
            )
        }
        Op::InsertTable { p, rows, columns } => {
            let paragraphs: Vec<usize> = body.surfaces.iter().flatten().copied().collect();
            // TextToTable can consume the last top-level paragraph.
            if paragraphs.is_empty() {
                return None;
            }
            (
                vec![HeadlessCommand::InsertTable {
                    after_paragraph: paragraphs[p % paragraphs.len()],
                    rows,
                    columns,
                    column_widths: vec![],
                    caret_offset: None,
                }],
                Expect::Nothing,
            )
        }
    })
}

fn check_expectation(before: &XBody, after: &XBody, expect: &Expect, context: &str) {
    match *expect {
        Expect::Nothing => {}
        Expect::RowInserted { t, index, template } => {
            let old = before.tables()[t];
            let new = after.tables()[t];
            assert_eq!(new.rows.len(), old.rows.len() + 1, "{context}: row count");
            assert_eq!(new.grid, old.grid, "{context}: grid changed");
            let regions = merge_regions(new);
            for (start, span, top, bottom) in merge_regions(old) {
                let shift = |row: usize| if row >= index { row + 1 } else { row };
                let (top, bottom) = if top < index && index <= bottom {
                    // Inserted inside the span: the merge must stay unbroken.
                    (top, bottom + 1)
                } else {
                    (shift(top), shift(bottom))
                };
                let extended = (start, span, top, bottom + 1);
                assert!(
                    regions.contains(&(start, span, top, bottom))
                        || (index == bottom + 1 && regions.contains(&extended)),
                    "{context}: merge region at grid {start} rows {top}..={bottom} lost after inserting row {index}: {regions:?}"
                );
            }
            // Header flags: a row inserted inside the header block is a header.
            let headers = old.rows.iter().take_while(|row| row.header).count();
            if index < headers {
                assert!(
                    new.rows[index].header,
                    "{context}: row inserted inside the header block is not a header"
                );
            }
            assert_eq!(
                new.rows[index].height, old.rows[template].height,
                "{context}: the new row's height is not its template's"
            );
        }
        Expect::RowDeleted { t, index } => {
            let old = before.tables()[t];
            let new = after.tables()[t];
            assert_eq!(new.rows.len(), old.rows.len() - 1, "{context}: row count");
            let mut expected: Vec<_> = merge_regions(old)
                .into_iter()
                .filter_map(|(start, span, top, bottom)| {
                    // The deleted row leaves the region; the rows below move up.
                    let top = top - usize::from(top > index);
                    let bottom = bottom - usize::from(bottom >= index);
                    (bottom > top).then_some((start, span, top, bottom))
                })
                .collect();
            expected.sort();
            assert_eq!(
                merge_regions(new),
                expected,
                "{context}: merge regions after deleting row {index}"
            );
            if let Some(promoted) = merge_regions(old)
                .iter()
                .find(|r| r.2 == index && r.3 > index)
            {
                let cell = new.rows[index]
                    .cells
                    .iter()
                    .find(|c| c.start == promoted.0)
                    .expect("promoted cell");
                assert_eq!(
                    cell.vmerge,
                    if promoted.3 > index + 1 {
                        Some(VMerge::Restart)
                    } else {
                        cell.vmerge
                    },
                    "{context}: next row not promoted to restart"
                );
                assert_ne!(
                    cell.vmerge,
                    Some(VMerge::Continue),
                    "{context}: deleted restart left a continuation"
                );
            }
        }
        Expect::HeaderRows { t, k } => {
            let flags: Vec<bool> = after.tables()[t]
                .rows
                .iter()
                .map(|row| row.header)
                .collect();
            let expected: Vec<bool> = (0..flags.len()).map(|r| r < k).collect();
            assert_eq!(flags, expected, "{context}: header flags");
        }
        Expect::SplitTable { t, r } => {
            let old = before.tables()[t];
            let block = before.table_block(t);
            if r == 0 {
                assert_eq!(
                    after.blocks[block],
                    XBlock::Paragraph(String::new()),
                    "{context}: no paragraph before the table"
                );
                assert_eq!(
                    after.blocks[block + 1],
                    XBlock::Table(old.clone()),
                    "{context}: table changed by a split at row 0"
                );
                return;
            }
            let (XBlock::Table(first), XBlock::Paragraph(between), XBlock::Table(second)) = (
                &after.blocks[block],
                &after.blocks[block + 1],
                &after.blocks[block + 2],
            ) else {
                panic!("{context}: split table is not table, paragraph, table");
            };
            assert_eq!(between, "", "{context}: separator paragraph has text");
            for half in [first, second] {
                assert_eq!(
                    half.properties, old.properties,
                    "{context}: split half lost table properties"
                );
                assert_eq!(half.grid, old.grid, "{context}: split half lost the grid");
            }
            assert_eq!(first.rows.len(), r, "{context}: first half rows");
            assert_eq!(
                second.rows.len(),
                old.rows.len() - r,
                "{context}: second half rows"
            );
            let mut joined = texts(first);
            joined.extend(texts(second));
            assert_eq!(joined, texts(old), "{context}: split lost text");
            assert_eq!(
                after.blocks.len(),
                before.blocks.len() + 2,
                "{context}: body block count"
            );
        }
        Expect::TextToTable { block, ref rows } => {
            let XBlock::Table(table) = &after.blocks[block] else {
                panic!("{context}: no table where the paragraphs were");
            };
            assert_eq!(
                table.rows.len(),
                rows.len(),
                "{context}: one row per paragraph"
            );
            let columns = rows.iter().map(Vec::len).max().unwrap();
            assert_eq!(grid_width(table), columns, "{context}: grid columns");
            for (row, fields) in table.rows.iter().zip(rows) {
                let cells: Vec<String> = row.cells.iter().map(|c| c.paragraphs.concat()).collect();
                let mut expected = fields.clone();
                expected.resize(cells.len(), String::new());
                assert_eq!(cells, expected, "{context}: cell texts");
            }
        }
        Expect::CellsShiftedUp { t, r, column } => {
            let old = before.tables()[t];
            let new = after.tables()[t];
            assert_eq!(new.grid, old.grid, "{context}: grid changed");
            assert_eq!(new.rows.len(), old.rows.len(), "{context}: row count");
            let last = old.rows.len() - 1;
            for (row, (old_row, new_row)) in old.rows.iter().zip(&new.rows).enumerate() {
                assert_eq!(
                    (new_row.before, new_row.after),
                    (old_row.before, old_row.after),
                    "{context}: row {row} grid accounting changed"
                );
                let shape = |row: &XRow| -> Vec<(usize, usize)> {
                    row.cells.iter().map(|c| (c.start, c.span)).collect()
                };
                assert_eq!(shape(new_row), shape(old_row), "{context}: row {row} cells");
                for (old_cell, new_cell) in old_row.cells.iter().zip(&new_row.cells) {
                    if row < r || old_cell.start != column {
                        assert_eq!(
                            new_cell.paragraphs, old_cell.paragraphs,
                            "{context}: row {row} cell at {} moved",
                            old_cell.start
                        );
                    } else if row == last {
                        assert_eq!(new_cell.paragraphs, [""], "{context}: last cell not blank");
                        assert_eq!(new_cell.vmerge, None, "{context}: blank cell merged");
                    } else {
                        let below = cell_at(&old.rows[row + 1], column).unwrap();
                        assert_eq!(
                            new_cell.paragraphs, below.paragraphs,
                            "{context}: row {row} did not take the cell below"
                        );
                    }
                }
            }
            // Merges in the column move up with their cells; the others stay.
            let (mut moved, others): (Vec<_>, Vec<_>) = merge_regions(new)
                .into_iter()
                .partition(|&(start, ..)| start == column);
            let (old_moved, old_others): (Vec<_>, Vec<_>) = merge_regions(old)
                .into_iter()
                .partition(|&(start, ..)| start == column);
            assert_eq!(others, old_others, "{context}: other merges changed");
            let mut expected: Vec<_> = old_moved
                .into_iter()
                .map(|(start, span, top, bottom)| {
                    if top > r {
                        (start, span, top - 1, bottom - 1)
                    } else {
                        (start, span, top, bottom)
                    }
                })
                .collect();
            expected.sort();
            moved.sort();
            assert_eq!(
                moved, expected,
                "{context}: merges in the column after shifting it up"
            );
        }
        Expect::TableToText { t } => {
            let old = before.tables()[t];
            let block = before.table_block(t);
            let added = after.blocks.len() + 1 - before.blocks.len();
            let produced: Vec<String> = after.blocks[block..block + added]
                .iter()
                .map(|b| match b {
                    XBlock::Paragraph(text) => text.clone(),
                    XBlock::Table(_) => panic!("{context}: table left after conversion"),
                })
                .collect();
            // Each row's cells joined by tabs, a cell's last paragraph to the
            // next one's first; a cell's other paragraphs stay paragraphs.
            // Merge continuations are cells of their rows in Word's text, so
            // they give (empty) fields too.
            let mut expected = Vec::new();
            for row in &old.rows {
                let mut current: Option<String> = None;
                for cell in &row.cells {
                    for (k, paragraph) in cell.paragraphs.iter().enumerate() {
                        match (k, current.as_mut()) {
                            (0, Some(line)) => {
                                line.push('\t');
                                line.push_str(paragraph);
                            }
                            (0, None) => current = Some(paragraph.clone()),
                            _ => {
                                expected.extend(current.take());
                                current = Some(paragraph.clone());
                            }
                        }
                    }
                }
                expected.extend(current);
            }
            assert_eq!(produced, expected, "{context}: converted text");
        }
    }
}

struct Session {
    doc: WordDocument,
    executor: CommandExecutor,
    selection: Option<jade_docx_document_core::selection::SelectionRange>,
}

impl Session {
    fn new(bytes: &[u8]) -> Self {
        Self {
            doc: block_on(WordDocument::load(bytes, &Options::default())).unwrap(),
            executor: CommandExecutor::default(),
            selection: None,
        }
    }

    fn apply(&mut self, command: &HeadlessCommand) -> Result<(), String> {
        apply_headless_commands_with_executor_to_document(
            &mut self.doc,
            &mut self.executor,
            self.selection,
            &HeadlessEditRequest {
                commands: vec![command.clone()],
            },
        )
        .map(|selection| self.selection = selection)
        .map_err(|error| error.to_string())
    }
}

/// Merges a rectangle of single cells, then unmerges the master: the cell
/// count and the order of the texts come back.
fn merge_unmerge(session: &mut Session, before: &XBody, op: &Op, context: &str) -> Option<XBody> {
    let Op::MergeUnmerge { t, r, c, h, w } = *op else {
        return None;
    };
    let tables = before.tables();
    if tables.is_empty() {
        return None;
    }
    let t = t % tables.len();
    let table = tables[t];
    let (r, c) = (r % table.rows.len(), c % grid_width(table));
    let (h, w) = (h.min(table.rows.len() - r), w.min(grid_width(table) - c));
    let cells = rect_selection(table, (r, c, h, w))?;
    let plain = (r..r + h).all(|row| {
        table.rows[row]
            .cells
            .iter()
            .filter(|cell| c <= cell.start && cell.start < c + w)
            .all(|cell| cell.span == 1 && cell.vmerge.is_none())
    });
    if cells.len() < 2 || !plain {
        return None;
    }
    let merge = HeadlessCommand::MergeTableCells {
        table_order_index: t,
        selected_cells: cells,
    };
    if session.apply(&merge).is_err() {
        return None;
    }
    let (_, merged) = save_and_check(&session.doc, &format!("{context} {merge:?}"));
    let unmerge = HeadlessCommand::UnmergeTableCells {
        table_order_index: t,
        target_cells: vec![HeadlessTableCellSelection {
            row: r,
            column: c,
            column_span: w,
        }],
    };
    session
        .apply(&unmerge)
        .unwrap_or_else(|error| panic!("{context}: unmerge after merge failed: {error}"));
    let context = format!("{context} {unmerge:?}");
    let (_, after) = save_and_check(&session.doc, &context);
    let (old, new) = (tables[t], after.tables()[t]);
    assert_eq!(
        cell_count(new),
        cell_count(old),
        "{context}: cell count after merge+unmerge"
    );
    let expected = texts_after_merge(old, (r, c, h, w));
    assert_eq!(
        texts(new),
        expected,
        "{context}: text order after merge+unmerge"
    );
    assert_eq!(
        texts(merged.tables()[t]),
        expected,
        "{context}: text order after merge"
    );
    Some(after)
}

fn run_ops(ops: &[Op]) {
    let mut session = Session::new(&seed());
    let (_, mut body) = save_and_check(&session.doc, "seed");
    for (step, op) in ops.iter().enumerate() {
        let context = format!("step {step} {op:?}");
        if let Some(after) = merge_unmerge(&mut session, &body, op, &context) {
            body = after;
            continue;
        }
        let Some((commands, expect)) = plan(&body, op) else {
            continue;
        };
        let before = body.clone();
        let mut applied = false;
        for command in &commands {
            let context = format!("{context} {command:?}");
            match session.apply(command) {
                Ok(()) => {
                    applied = true;
                    body = save_and_check(&session.doc, &context).1;
                }
                Err(_) => {
                    // A rejected edit leaves the document as it was.
                    let unchanged = save_and_check(&session.doc, &context).1;
                    assert_eq!(
                        unchanged.blocks, body.blocks,
                        "{context}: rejected edit changed the document"
                    );
                }
            }
        }
        if applied && commands.len() == 1 {
            check_expectation(&before, &body, &expect, &context);
        } else if applied {
            if let Expect::HeaderRows { .. } = expect {
                check_expectation(&before, &body, &expect, &context);
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var("PROPTEST_CASES").ok().and_then(|value| value.parse().ok()).unwrap_or(128),
        failure_persistence: Some(Box::new(proptest::test_runner::FileFailurePersistence::WithSource("proptest-regressions"))),
        .. ProptestConfig::default()
    })]
    #[test]
    fn table_structure_edits_survive_every_save(ops in prop::collection::vec(op(), 1..25)) {
        run_ops(&ops);
    }
}

// ---------------------------------------------------------------------------
// Regressions: each one a bug the property above found.

/// Applies `commands` to the seed, saving and checking after each one.
fn edited(commands: Vec<HeadlessCommand>) -> XBody {
    let mut session = Session::new(&seed());
    let mut body = save_and_check(&session.doc, "seed").1;
    for command in commands {
        let context = format!("{command:?}");
        session
            .apply(&command)
            .unwrap_or_else(|error| panic!("{context}: {error}"));
        body = save_and_check(&session.doc, &context).1;
    }
    body
}

fn header_flags(table: &XTable) -> Vec<bool> {
    table.rows.iter().map(|row| row.header).collect()
}

fn set_header(table_order_index: usize, row: usize) -> HeadlessCommand {
    HeadlessCommand::SetTableRowProperties {
        table_order_index,
        row,
        repeat_header: Some(true),
        cant_split: Some(true),
    }
}

/// The rows a cell split adds are written from the model, which dropped the
/// copied row's `w:tblHeader` and `w:cantSplit`: the header block got a gap.
#[test]
fn split_cell_rows_inside_the_header_block_stay_header_rows() {
    let body = edited(vec![
        set_header(0, 0),
        set_header(0, 1),
        HeadlessCommand::SplitTableCell {
            table_order_index: 0,
            row: 0,
            column: 0,
            columns: 1,
            rows: 2,
        },
    ]);
    let table = body.tables()[0];
    assert_eq!(header_flags(table), [true, true, true, false, false, false]);
    assert!(table.rows[1].cant_split, "the new row copies cantSplit");
}

/// A row inserted inside the header block did not copy the template row's
/// header flag, so the block was no longer leading.
#[test]
fn a_row_inserted_inside_the_header_block_is_a_header_row() {
    let body = edited(vec![
        set_header(0, 1),
        HeadlessCommand::InsertTableRow {
            table_order_index: 0,
            row_index: 1,
            template_row: Some(0),
        },
    ]);
    assert_eq!(
        header_flags(body.tables()[0]),
        [true, true, true, false, false, false]
    );
}

/// The inserted row copied the template's gridBefore and still gave every
/// grid column a cell, overflowing the grid.
#[test]
fn a_row_inserted_from_a_grid_before_row_keeps_the_grid() {
    let body = edited(vec![HeadlessCommand::InsertTableRow {
        table_order_index: 1,
        row_index: 2,
        template_row: Some(1),
    }]);
    let row = &body.tables()[1].rows[2];
    assert_eq!((row.before, row.cells.len(), row.after), (1, 2, 0));
}

/// A cloned row kept its `vMerge` continuations wherever it landed, so a
/// clone above the merge left them with no restart.
#[test]
fn a_cloned_continuation_row_does_not_orphan_its_merge() {
    let body = edited(vec![HeadlessCommand::CloneTableRow {
        table_order_index: 0,
        source_row: 2,
        target_row: 1,
        clear_text: false,
    }]);
    assert_eq!(body.tables()[0].rows[1].cells[0].vmerge, None);
    assert_eq!(merge_regions(body.tables()[0]), [(0, 1, 2, 4)]);
}

/// Splitting a table through a vertical merge left the second table
/// starting with continuations that have no restart.
#[test]
fn splitting_a_table_through_a_merge_restarts_it_in_the_second_table() {
    let body = edited(vec![HeadlessCommand::SplitTable {
        table_order_index: 0,
        row_index: 2,
    }]);
    let (first, second) = (body.tables()[0], body.tables()[1]);
    assert_eq!(
        first.rows[1].cells[0].vmerge, None,
        "a merge of one row is no merge"
    );
    assert_eq!(merge_regions(second), [(0, 1, 0, 1)]);
}

fn unmerge(table_order_index: usize, row: usize, column: usize) -> HeadlessCommand {
    HeadlessCommand::UnmergeTableCells {
        table_order_index,
        target_cells: vec![HeadlessTableCellSelection {
            row,
            column,
            column_span: 1,
        }],
    }
}

fn merge(table_order_index: usize, rows: &[usize], columns: &[usize]) -> HeadlessCommand {
    HeadlessCommand::MergeTableCells {
        table_order_index,
        selected_cells: rows
            .iter()
            .flat_map(|&row| {
                columns
                    .iter()
                    .map(move |&column| HeadlessTableCellSelection {
                        row,
                        column,
                        column_span: 1,
                    })
            })
            .collect(),
    }
}

fn delete_shift_up(table_order_index: usize, row: usize, column: usize) -> HeadlessCommand {
    HeadlessCommand::DeleteTableCell {
        table_order_index,
        row,
        column,
        direction: HeadlessTableCellDeleteDirection::ShiftUp,
    }
}

fn column_texts(table: &XTable, column: usize) -> Vec<String> {
    table
        .rows
        .iter()
        .map(|row| cell_at(row, column).unwrap().paragraphs.concat())
        .collect()
}

/// Whether the saved cell at (`row`, grid `column`) of table 0 is shaded.
fn shaded(saved: &[u8], row: usize, column: usize) -> bool {
    let xml = document_xml(saved);
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let tr = parsed
        .descendants()
        .find(|n| n.has_tag_name((W, "tbl")))
        .unwrap()
        .children()
        .filter(|n| n.has_tag_name((W, "tr")))
        .nth(row)
        .unwrap();
    let tc = tr
        .children()
        .filter(|n| n.has_tag_name((W, "tc")))
        .nth(column)
        .unwrap();
    w(tc, "tcPr").and_then(|p| w(p, "shd")).is_some()
}

/// Shift-up deletion took the column's last cell out of the last row and
/// gave the row a gridAfter, moving its later cells one grid column left
/// (and was refused when that misaligned a merge). Word keeps the grid
/// rectangular: the column moves up and its last cell is left blank, with
/// the formatting it had.
#[test]
fn shift_up_deletion_blanks_the_columns_last_cell_and_keeps_the_grid() {
    let mut session = Session::new(&seed());
    for command in [unmerge(0, 1, 0), merge(0, &[3, 4], &[3])] {
        session.apply(&command).unwrap();
    }
    let before = save_and_check(&session.doc, "merged").1;
    session.apply(&delete_shift_up(0, 0, 0)).unwrap();
    let (saved, body) = save_and_check(&session.doc, "deleted");
    let table = body.tables()[0];
    assert!(table
        .rows
        .iter()
        .all(|row| row.after == 0 && row.before == 0));
    assert_eq!(
        column_texts(table, 0),
        ["a10", "", "", "a40", ""],
        "the column moved up"
    );
    assert_eq!(merge_regions(table), merge_regions(before.tables()[0]));
    assert!(shaded(&saved, 3, 0), "the moved cell keeps its shading");
    assert!(shaded(&saved, 4, 0), "the blank cell keeps the last cell's");
}

/// A vertical merge in the column moves up with its cells.
#[test]
fn shift_up_deletion_moves_a_merge_in_the_column_up() {
    let body = edited(vec![delete_shift_up(0, 0, 0)]);
    let table = body.tables()[0];
    assert_eq!(merge_regions(table), [(0, 1, 0, 2)]);
    assert_eq!(column_texts(table, 0), ["a10", "", "", "a40", ""]);
    // A single-column table works too: every row keeps its one cell.
    let body = edited(vec![
        HeadlessCommand::InsertTable {
            after_paragraph: 0,
            rows: 2,
            columns: 1,
            column_widths: vec![],
            caret_offset: None,
        },
        delete_shift_up(0, 0, 0),
    ]);
    assert!(body.tables()[0].rows.iter().all(|row| row.cells.len() == 1));
}

/// Inserting a row (or cloning one) wrote no `w:trHeight`: the new row was
/// 60pt Exact in memory and had no height after reopening.
#[test]
fn inserted_and_cloned_rows_keep_their_templates_height() {
    let exact = Some((1200, "exact".to_string()));
    let body = edited(vec![
        HeadlessCommand::InsertTableRow {
            table_order_index: 0,
            row_index: 3,
            template_row: Some(2),
        },
        HeadlessCommand::CloneTableRow {
            table_order_index: 0,
            source_row: 2,
            target_row: 6,
            clear_text: true,
        },
        HeadlessCommand::InsertTableRow {
            table_order_index: 1,
            row_index: 3,
            template_row: Some(2),
        },
    ]);
    let heights = |t: usize| -> Vec<Height> {
        body.tables()[t]
            .rows
            .iter()
            .map(|row| row.height.clone())
            .collect()
    };
    assert_eq!(
        heights(0),
        [None, None, exact.clone(), exact.clone(), None, None, exact]
    );
    let at_least = Some((400, "atLeast".to_string()));
    assert_eq!(heights(1), [None, None, at_least.clone(), at_least]);
}

/// A row inserted inside a merge from a template away from the insertion
/// point continued the merge at its full span after the template's
/// gridAfter: [1, 2] + gridAfter 1 = 4 columns in a 3-column grid.
#[test]
fn a_row_continuing_a_merge_fills_the_grid_whatever_its_template() {
    let body = edited(vec![
        merge(1, &[0, 1], &[1, 2]),
        HeadlessCommand::InsertTableRow {
            table_order_index: 1,
            row_index: 1,
            template_row: Some(2),
        },
    ]);
    let table = body.tables()[1];
    let row = &table.rows[1];
    let spans: Vec<usize> = row.cells.iter().map(|cell| cell.span).collect();
    assert_eq!((row.before, spans, row.after), (0, vec![1, 2], 0));
    assert_eq!(merge_regions(table), [(1, 2, 0, 2)]);
}

/// A body row used as the template inside the header block made a gap in
/// it; a header row inserted above the first one stays a header.
#[test]
fn rows_inserted_into_the_header_block_are_header_rows() {
    let body = edited(vec![
        set_header(0, 1),
        HeadlessCommand::InsertTableRow {
            table_order_index: 0,
            row_index: 1,
            template_row: Some(3),
        },
        HeadlessCommand::InsertTableRow {
            table_order_index: 0,
            row_index: 0,
            template_row: Some(0),
        },
        HeadlessCommand::InsertTableRow {
            table_order_index: 0,
            row_index: 6,
            template_row: Some(0),
        },
    ]);
    assert_eq!(
        header_flags(body.tables()[0]),
        [true, true, true, true, false, false, false, false]
    );
}
