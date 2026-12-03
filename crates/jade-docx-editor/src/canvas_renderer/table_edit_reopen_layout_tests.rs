//! A table edited across a page break lays out the same after save and
//! reopen as it did in memory: same pages, same row tops.

use super::recording_host::recording_renderer;
use super::*;
use crate::commands::CommandExecutor;
use crate::headless_api::apply_headless_commands_with_executor_to_document;
use crate::word_document::WordDocument;
use jade_docx_headless_api::{
    HeadlessCommand, HeadlessEditRequest, HeadlessTableCellSelection, HeadlessTableFitMode,
};
use std::io::Write;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// A 70-row, 3-column table: taller than one page of the recording host.
fn package() -> Vec<u8> {
    let rows: String = (0..70)
        .map(|row| {
            let cells: String = (0..3)
                .map(|column| {
                    format!(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>r{row}c{column}</w:t></w:r></w:p></w:tc>"#)
                })
                .collect();
            format!("<w:tr>{cells}</w:tr>")
        })
        .collect();
    let document = format!(
        r#"<w:document xmlns:w="{W}"><w:body><w:p><w:r><w:t>before</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>{rows}</w:tbl><w:p><w:r><w:t>after</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>"#
    );
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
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
        zip.start_file(name, options).expect("start entry");
        zip.write_all(content.as_bytes()).expect("write entry");
    }
    zip.finish().expect("finish package").into_inner()
}

/// Pages and every table row's top edge, per table and row.
fn layout(word_doc: &WordDocument) -> (usize, Vec<(usize, usize, i64)>) {
    let document = word_doc.document.as_ref().expect("document");
    let mut renderer = recording_renderer();
    renderer.sync_word_document(word_doc);
    renderer
        .render(document, &Options::default())
        .expect("render");
    let mut rows: Vec<(usize, usize, i64)> = renderer
        .table_resize_metadata()
        .row_handles
        .iter()
        .map(|handle| {
            (
                handle.table_index,
                handle.row_index,
                (handle.y * 100.0).round() as i64,
            )
        })
        .collect();
    rows.sort_unstable();
    rows.dedup();
    (renderer.resolved_total_page_count(), rows)
}

#[test]
fn an_edited_table_spanning_two_pages_lays_out_the_same_after_reopen() {
    let mut word_doc =
        futures::executor::block_on(WordDocument::load(&package(), &Options::default()))
            .expect("load");
    let header = |row| HeadlessCommand::SetTableRowProperties {
        table_order_index: 0,
        row,
        repeat_header: Some(true),
        cant_split: Some(true),
    };
    let commands = vec![
        header(0),
        header(1),
        HeadlessCommand::InsertTableRow {
            table_order_index: 0,
            row_index: 1,
            template_row: Some(0),
        },
        // New rows inside the repeated header block, from a cell split.
        HeadlessCommand::SplitTableCell {
            table_order_index: 0,
            row: 0,
            column: 2,
            columns: 1,
            rows: 2,
        },
        HeadlessCommand::MergeTableCells {
            table_order_index: 0,
            selected_cells: (30..34)
                .map(|row| HeadlessTableCellSelection {
                    row,
                    column: 0,
                    column_span: 1,
                })
                .collect(),
        },
        HeadlessCommand::InsertTableRow {
            table_order_index: 0,
            row_index: 32,
            template_row: Some(31),
        },
        HeadlessCommand::SplitTableCell {
            table_order_index: 0,
            row: 40,
            column: 1,
            columns: 2,
            rows: 3,
        },
        HeadlessCommand::DeleteTableRow {
            table_order_index: 0,
            row_index: 30,
        },
        HeadlessCommand::CloneTableRow {
            table_order_index: 0,
            source_row: 10,
            target_row: 50,
            clear_text: false,
        },
        HeadlessCommand::SetTableFit {
            table_order_index: 0,
            mode: HeadlessTableFitMode::Fixed,
        },
        HeadlessCommand::SplitTable {
            table_order_index: 0,
            row_index: 60,
        },
    ];
    let mut executor = CommandExecutor::default();
    let mut selection = None;
    for command in commands {
        selection = apply_headless_commands_with_executor_to_document(
            &mut word_doc,
            &mut executor,
            selection,
            &HeadlessEditRequest {
                commands: vec![command.clone()],
            },
        )
        .unwrap_or_else(|error| panic!("{command:?}: {error}"));
    }
    let edited = layout(&word_doc);
    let saved = word_doc.export_docx().expect("export");
    let reopened = futures::executor::block_on(WordDocument::load(&saved, &Options::default()))
        .expect("reopen");
    let reread = layout(&reopened);
    assert!(edited.0 >= 2, "the table spans {} page(s)", edited.0);
    assert!(edited.1.len() > 60, "row tops recorded: {}", edited.1.len());
    assert_eq!(
        reread, edited,
        "reopened layout differs from the edited one"
    );
}
