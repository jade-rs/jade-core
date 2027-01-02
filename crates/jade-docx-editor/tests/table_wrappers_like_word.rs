//! Inserting and deleting rows and columns keeps what Word keeps around and
//! between them: a repeating section or other content control around rows
//! (`w:tbl/w:sdt/w:sdtContent/w:tr`), custom XML around a row, a content
//! control around a cell (`w:tr/w:sdt/w:sdtContent/w:tc`), and a row
//! bookmark's markers between rows. The edit used to rebuild the rows flat:
//! it lost the whole table, brought a deleted row back, reordered the rows
//! or dropped the content control. Each case checks the saved XML live and
//! after reopening, that every content control keeps its properties (a
//! repeating section's data binding among them), and that undo and redo give
//! it back byte for byte.

use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

mod common;

fn cell(text: &str) -> String {
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
    )
}

fn row(cells: &[&str]) -> String {
    format!(
        "<w:tr>{}</w:tr>",
        cells.iter().map(|text| cell(text)).collect::<String>()
    )
}

fn sdt(id: u32, content: &str) -> String {
    format!(
        r#"<w:sdt><w:sdtPr><w:alias w:val="Item"/><w:id w:val="{id}"/><w:dataBinding w:xpath="/items[1]/item[{id}]" w:storeItemID="{{A}}"/></w:sdtPr><w:sdtEndPr><w:rPr><w:b/></w:rPr></w:sdtEndPr><w:sdtContent>{content}</w:sdtContent></w:sdt>"#
    )
}

fn table(rows: &str) -> String {
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>{rows}</w:tbl><w:p/>"#
    )
}

fn xml(document: &WordDocument) -> String {
    common::document_xml(document)
}

/// Each content control's properties: what comes before its content.
fn content_control_properties(xml: &str) -> Vec<&str> {
    xml.split("<w:sdt>")
        .skip(1)
        .map(|rest| &rest[..rest.find("<w:sdtContent>").expect("content")])
        .collect()
}

/// The table as a short string: `(…)` a row, `|` between cells, `sdt[…]` a
/// content control, `cx[…]` custom XML, `ins[…]` a tracked insertion, `{name
/// … }` a bookmark, `«…»` an editing permission.
fn shape(xml: &str) -> String {
    let start = xml.find("<w:tbl>").expect("a table");
    let end = xml.rfind("</w:tbl>").expect("a table") + "</w:tbl>".len();
    let mut out = String::new();
    let mut rest = &xml[start..end];
    let mut cell_ended = false;
    while let Some(at) = rest.find('<') {
        let close = rest[at..].find('>').unwrap() + at;
        let tag = &rest[at + 1..close];
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split([' ', '/'])
            .next()
            .unwrap();
        if !closing && cell_ended && matches!(name, "w:tc" | "w:sdt" | "w:customXml" | "w:ins") {
            out.push('|');
            cell_ended = false;
        }
        match (name, closing) {
            ("w:tr", false) => {
                out.push('(');
                cell_ended = false;
            }
            ("w:tr", true) => {
                out.push(')');
                cell_ended = false;
            }
            ("w:tc", true) => cell_ended = true,
            ("w:sdt", false) => out.push_str("sdt["),
            ("w:customXml", false) => out.push_str("cx["),
            ("w:ins", false) => out.push_str("ins["),
            ("w:sdt" | "w:customXml" | "w:ins", true) => out.push(']'),
            ("w:permStart", false) => out.push('«'),
            ("w:permEnd", false) => out.push('»'),
            ("w:bookmarkStart", false) => {
                let name = tag.split("w:name=\"").nth(1).unwrap();
                out.push('{');
                out.push_str(&name[..name.find('"').unwrap()]);
            }
            ("w:bookmarkEnd", false) => out.push('}'),
            ("w:t", false) => {
                let text_end = rest[close..].find('<').unwrap() + close;
                out.push_str(&rest[close + 1..text_end]);
            }
            _ => {}
        }
        rest = &rest[close + 1..];
    }
    out
}

/// Runs `commands` on a document whose body is `body`, checks that the saved
/// XML reads the same after reopening and that undo and redo give back the
/// XML before and after byte for byte, and returns the saved table's shape.
fn edit(body: &str, commands: Value) -> String {
    let mut document = common::load(&common::package(body, &[]));
    let mut executor = CommandExecutor::new();
    let before = xml(&document);
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(&mut document, &mut executor, None, &request)
        .unwrap_or_else(|error| panic!("{commands}: {error:?}"));
    let after = xml(&document);
    assert_eq!(
        xml(&common::load(&document.export_docx().unwrap())),
        after,
        "reopened"
    );
    let properties = content_control_properties(&before);
    for kept in content_control_properties(&after) {
        assert!(
            properties.contains(&kept),
            "content control lost its properties: {kept}"
        );
    }

    let mut selection = None;
    let mut ctx = CommandContext::new(&mut document, &mut selection);
    while executor.can_undo() {
        executor.undo(&mut ctx).unwrap();
    }
    assert_eq!(xml(ctx.document), before, "undo");
    while executor.can_redo() {
        executor.redo(&mut ctx).unwrap();
    }
    assert_eq!(xml(ctx.document), after, "redo");
    shape(&after)
}

fn delete_row(row: usize) -> Value {
    json!([{ "type": "delete_table_row", "table_order_index": 0, "row_index": row }])
}

fn insert_row(row: usize, template: usize) -> Value {
    json!([{ "type": "insert_table_row", "table_order_index": 0, "row_index": row, "template_row": template }])
}

fn insert_column(column: usize) -> Value {
    json!([{ "type": "insert_table_column", "table_order_index": 0, "column_index": column, "width": null, "template_column": 0 }])
}

fn then(first: Value, second: Value) -> Value {
    let mut commands = first.as_array().unwrap().clone();
    commands.extend(second.as_array().unwrap().iter().cloned());
    Value::Array(commands)
}

fn delete_column(column: usize) -> Value {
    json!([{ "type": "delete_table_column", "table_order_index": 0, "column_index": column }])
}

/// a | sdt[b, c] | d: a repeating section of two rows between two plain rows.
fn section() -> String {
    table(&format!(
        "{}{}{}",
        row(&["a1", "a2"]),
        sdt(5, &format!("{}{}", row(&["b1", "b2"]), row(&["c1", "c2"]))),
        row(&["d1", "d2"])
    ))
}

#[test]
fn the_shape_reads_the_table() {
    assert_eq!(
        shape(&common::document_xml(&common::load(&common::package(
            &section(),
            &[]
        )))),
        "(a1|a2)sdt[(b1|b2)(c1|c2)](d1|d2)"
    );
}

#[test]
fn deleting_a_row_keeps_the_others_in_their_content_control() {
    assert_eq!(
        edit(&section(), delete_row(0)),
        "sdt[(b1|b2)(c1|c2)](d1|d2)"
    );
    assert_eq!(
        edit(&section(), delete_row(2)),
        "(a1|a2)sdt[(b1|b2)](d1|d2)"
    );
    assert_eq!(
        edit(&section(), delete_row(3)),
        "(a1|a2)sdt[(b1|b2)(c1|c2)]"
    );
}

#[test]
fn deleting_the_last_row_of_a_content_control_removes_it() {
    let body = table(&format!(
        "{}{}{}",
        row(&["a1", "a2"]),
        sdt(5, &row(&["b1", "b2"])),
        row(&["d1", "d2"])
    ));
    assert_eq!(edit(&body, delete_row(1)), "(a1|a2)(d1|d2)");
}

#[test]
fn inserting_a_column_keeps_the_rows_in_their_content_control() {
    assert_eq!(
        edit(&section(), insert_column(1)),
        "(a1||a2)sdt[(b1||b2)(c1||c2)](d1||d2)"
    );
    assert_eq!(edit(&section(), delete_column(0)), "(a2)sdt[(b2)(c2)](d2)");
}

#[test]
fn an_inserted_row_joins_a_content_control_only_inside_it() {
    // Between its two rows: inside.
    assert_eq!(
        edit(&section(), insert_row(2, 1)),
        "(a1|a2)sdt[(b1|b2)(|)(c1|c2)](d1|d2)"
    );
    // Above its first row or below its last: outside.
    assert_eq!(
        edit(&section(), insert_row(1, 1)),
        "(a1|a2)(|)sdt[(b1|b2)(c1|c2)](d1|d2)"
    );
    assert_eq!(
        edit(&section(), insert_row(3, 2)),
        "(a1|a2)sdt[(b1|b2)(c1|c2)](|)(d1|d2)"
    );
}

#[test]
fn custom_xml_around_a_row_stays() {
    let body = table(&format!(
        r#"{}<w:customXml w:uri="urn:x" w:element="item">{}</w:customXml>{}"#,
        row(&["a1", "a2"]),
        row(&["b1", "b2"]),
        row(&["d1", "d2"])
    ));
    assert_eq!(
        edit(&body, insert_column(1)),
        "(a1||a2)cx[(b1||b2)](d1||d2)"
    );
    assert_eq!(edit(&body, delete_row(0)), "cx[(b1|b2)](d1|d2)");
}

#[test]
fn a_content_control_around_a_cell_stays() {
    let body = table(&format!(
        "{}<w:tr>{}{}</w:tr>",
        row(&["a1", "a2"]),
        cell("b1"),
        sdt(6, &cell("b2"))
    ));
    assert_eq!(edit(&body, insert_row(0, 0)), "(|)(a1|a2)(b1|sdt[b2])");
    assert_eq!(edit(&body, delete_column(0)), "(a2)(sdt[b2])");
    assert_eq!(edit(&body, insert_column(1)), "(a1||a2)(b1||sdt[b2])");
}

#[test]
fn a_row_bookmark_stays_around_its_row() {
    let body = table(&format!(
        r#"{}<w:bookmarkStart w:id="3" w:name="Row" w:colFirst="0" w:colLast="1"/>{}<w:bookmarkEnd w:id="3"/>{}"#,
        row(&["a1", "a2"]),
        row(&["b1", "b2"]),
        row(&["d1", "d2"])
    ));
    assert_eq!(
        edit(&body, insert_column(1)),
        "(a1||a2){Row(b1||b2)}(d1||d2)"
    );
    assert_eq!(edit(&body, delete_row(0)), "{Row(b1|b2)}(d1|d2)");
}

/// A bookmark from a2 to d1, as Word writes one that starts inside a cell.
fn bookmarked() -> String {
    table(&format!(
        r#"{}<w:tr>{}<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:bookmarkStart w:id="7" w:name="Span"/><w:r><w:t>b2</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>d1</w:t></w:r><w:bookmarkEnd w:id="7"/></w:p></w:tc>{}</w:tr>"#,
        row(&["a1", "a2"]),
        cell("b1"),
        cell("d2")
    ))
}

#[test]
fn deleting_the_row_a_bookmark_starts_in_starts_it_where_the_row_was() {
    assert_eq!(edit(&bookmarked(), delete_row(1)), "(a1|a2){Span(d1}|d2)");
}

#[test]
fn deleting_the_column_a_bookmark_starts_in_starts_it_where_the_cell_was() {
    assert_eq!(edit(&bookmarked(), delete_column(1)), "(a1)(b1{Span)(d1})");
}

#[test]
fn deleting_the_row_a_whole_bookmark_is_in_takes_the_bookmark() {
    let body = table(&format!(
        r#"{}<w:tr><w:tc><w:p><w:bookmarkStart w:id="7" w:name="Here"/><w:r><w:t>b1</w:t></w:r><w:bookmarkEnd w:id="7"/></w:p></w:tc>{}</w:tr>"#,
        row(&["a1", "a2"]),
        cell("b2")
    ));
    assert_eq!(edit(&body, delete_row(1)), "(a1|a2)");
}

/// A cell holding `text`, with `before` and `after` its run.
fn marked_cell(text: &str, before: &str, after: &str) -> String {
    format!(
        r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p>{before}<w:r><w:t>{text}</w:t></w:r>{after}</w:p></w:tc>"#
    )
}

const SPAN_START: &str = r#"<w:bookmarkStart w:id="7" w:name="Span"/>"#;
const SPAN_END: &str = r#"<w:bookmarkEnd w:id="7"/>"#;

/// A bookmark from b1 to c1, across two rows.
fn spanning_rows() -> String {
    table(&format!(
        "{}<w:tr>{}{}</w:tr><w:tr>{}{}</w:tr>{}",
        row(&["a1", "a2"]),
        marked_cell("b1", SPAN_START, ""),
        cell("b2"),
        marked_cell("c1", "", SPAN_END),
        cell("c2"),
        row(&["d1", "d2"])
    ))
}

#[test]
fn deleting_both_rows_a_bookmark_spans_takes_the_bookmark() {
    assert_eq!(
        edit(&spanning_rows(), delete_row(1)),
        "(a1|a2){Span(c1}|c2)(d1|d2)"
    );
    assert_eq!(
        edit(&spanning_rows(), then(delete_row(1), delete_row(1))),
        "(a1|a2)(d1|d2)"
    );
    assert_eq!(
        edit(&spanning_rows(), delete_row(2)),
        "(a1|a2)({Spanb1|b2)}(d1|d2)"
    );
    assert_eq!(
        edit(&spanning_rows(), then(delete_row(2), delete_row(1))),
        "(a1|a2)(d1|d2)"
    );
}

#[test]
fn a_bookmark_moved_between_cells_keeps_its_other_end() {
    let body = table(&format!(
        "{}<w:tr>{}{}</w:tr><w:tr>{}{}</w:tr>",
        row(&["a1", "a2"]),
        cell("b1"),
        marked_cell("b2", SPAN_START, ""),
        marked_cell("d1", "", SPAN_END),
        cell("d2")
    ));
    assert_eq!(
        edit(&body, then(delete_column(1), delete_row(2))),
        "(a1)(b1{Span)}"
    );
}

#[test]
fn a_bookmark_starting_between_rows_keeps_its_end_when_the_end_row_goes() {
    let body = table(&format!(
        "{}{SPAN_START}{}<w:tr>{}{}</w:tr>{}",
        row(&["a1", "a2"]),
        row(&["b1", "b2"]),
        marked_cell("c1", "", SPAN_END),
        cell("c2"),
        row(&["d1", "d2"])
    ));
    assert_eq!(edit(&body, delete_row(2)), "(a1|a2){Span(b1|b2)}(d1|d2)");
    assert_eq!(
        edit(&body, then(delete_row(2), delete_row(1))),
        "(a1|a2)(d1|d2)"
    );
}

#[test]
fn deleting_a_bookmarked_row_takes_its_bookmark() {
    let body = table(&format!(
        r#"{}<w:bookmarkStart w:id="3" w:name="Row" w:colFirst="0" w:colLast="1"/>{}<w:bookmarkEnd w:id="3"/>{}"#,
        row(&["a1", "a2"]),
        row(&["b1", "b2"]),
        row(&["d1", "d2"])
    ));
    assert_eq!(edit(&body, delete_row(1)), "(a1|a2)(d1|d2)");
}

#[test]
fn an_empty_bookmark_between_rows_stays() {
    let body = table(&format!(
        r#"{}<w:bookmarkStart w:id="3" w:name="Here"/><w:bookmarkEnd w:id="3"/>{}{}"#,
        row(&["a1", "a2"]),
        row(&["b1", "b2"]),
        row(&["d1", "d2"])
    ));
    assert_eq!(edit(&body, delete_row(0)), "{Here}(b1|b2)(d1|d2)");
}

#[test]
fn deleting_the_row_an_editing_permission_starts_in_starts_it_where_the_row_was() {
    let body = table(&format!(
        "{}<w:tr>{}{}</w:tr><w:tr>{}{}</w:tr>",
        row(&["a1", "a2"]),
        marked_cell("b1", r#"<w:permStart w:id="1" w:edGrp="everyone"/>"#, ""),
        cell("b2"),
        marked_cell("c1", "", r#"<w:permEnd w:id="1"/>"#),
        cell("c2")
    ));
    assert_eq!(edit(&body, delete_row(1)), "(a1|a2)«(c1»|c2)");
}

#[test]
fn a_tracked_insertion_around_a_row_stays() {
    let body = table(&format!(
        r#"{}<w:ins w:id="1" w:author="A" w:date="2026-01-01T00:00:00Z">{}</w:ins>{}"#,
        row(&["a1", "a2"]),
        row(&["b1", "b2"]),
        row(&["d1", "d2"])
    ));
    assert_eq!(edit(&body, delete_row(0)), "ins[(b1|b2)](d1|d2)");
    assert_eq!(
        edit(&body, insert_column(1)),
        "(a1||a2)ins[(b1||b2)](d1||d2)"
    );
    assert_eq!(
        edit(
            &body,
            then(delete_row(0), then(delete_row(0), insert_column(0)))
        ),
        "(|d1|d2)"
    );
}

#[test]
fn a_table_the_edit_cannot_rebuild_stays_as_it_was() {
    // Two `w:sdtContent` in one content control: the rows of the second
    // would be written twice, so the rebuild fails.
    let body = table(&format!(
        r#"{}<w:sdt><w:sdtPr><w:id w:val="5"/></w:sdtPr><w:sdtContent>{}</w:sdtContent><w:sdtContent>{}</w:sdtContent></w:sdt>"#,
        row(&["a1", "a2"]),
        row(&["b1", "b2"]),
        row(&["c1", "c2"])
    ));
    let mut document = common::load(&common::package(&body, &[]));
    let mut executor = CommandExecutor::new();
    let before = xml(&document);
    let mut apply = |document: &mut WordDocument, commands: Value| {
        let request: HeadlessEditRequest =
            serde_json::from_value(json!({ "commands": commands })).unwrap();
        apply_headless_commands_with_executor_to_document(document, &mut executor, None, &request)
    };
    let error = apply(&mut document, delete_row(0)).expect_err("the rebuild fails");
    assert_eq!(xml(&document), before);
    // The table is still the one the model points at: the same edit fails the
    // same way, and an edit that does not rebuild it works.
    let again = apply(&mut document, delete_row(0)).expect_err("the rebuild fails");
    assert_eq!(format!("{again:?}"), format!("{error:?}"));
    assert_eq!(xml(&document), before);
    apply(
        &mut document,
        json!([{ "type": "set_table_alignment", "table_order_index": 0, "alignment": "center" }]),
    )
    .unwrap();
    assert!(xml(&document).contains(r#"<w:jc w:val="center"/>"#));
}

#[test]
fn splitting_at_wrapped_rows_saves_both_tables_with_their_rows() {
    let rows = format!(
        "{}{}{}",
        row(&["a1", "a2"]),
        sdt(42, &[row(&["b1", "b2"]), row(&["c1", "c2"])].concat()),
        row(&["d1", "d2"])
    );
    for (split_at, wrappers) in [(1, 1), (2, 2), (3, 1)] {
        let mut document = common::load(&common::package(&table(&rows), &[]));
        let before = document.export_docx().unwrap();
        let mut executor = CommandExecutor::new();
        let request = serde_json::from_value(json!({
            "commands": [{"type": "split_table", "table_order_index": 0, "row_index": split_at}]
        }))
        .unwrap();
        let mut selection = apply_headless_commands_with_executor_to_document(
            &mut document,
            &mut executor,
            None,
            &request,
        )
        .unwrap();
        let saved = document.export_docx().unwrap();
        let reopened = common::load(&saved);
        assert_eq!(reopened.table_dimensions(0), Some((split_at, 2)));
        assert_eq!(reopened.table_dimensions(1), Some((4 - split_at, 2)));
        let saved_xml = xml(&reopened);
        assert!(saved_xml.contains("<w:sdtContent><w:tr"));
        assert_eq!(saved_xml.matches("<w:sdtContent>").count(), wrappers);
        assert_eq!(saved_xml.matches(r#"<w:id w:val="42""#).count(), 1);
        assert_eq!(
            (0..reopened.paragraph_count())
                .filter_map(|index| reopened.paragraph(index))
                .flat_map(|paragraph| &paragraph.runs)
                .map(|run| run.text.as_str())
                .collect::<Vec<_>>(),
            ["a1", "a2", "b1", "b2", "c1", "c2", "d1", "d2"]
        );
        executor
            .undo(&mut CommandContext::new(&mut document, &mut selection))
            .unwrap();
        assert_eq!(document.export_docx().unwrap(), before);
        executor
            .redo(&mut CommandContext::new(&mut document, &mut selection))
            .unwrap();
        assert_eq!(document.export_docx().unwrap(), saved);
    }
}

#[test]
fn an_inserted_row_copies_the_templates_horizontal_cell_spans() {
    let merged = r#"<w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>merged</w:t></w:r></w:p></w:tc>"#;
    let body = format!(
        "<w:tbl><w:tblGrid>{}</w:tblGrid><w:tr>{merged}{}</w:tr>{}</w:tbl><w:p/>",
        r#"<w:gridCol w:w="2000"/>"#.repeat(3),
        cell("right"),
        row(&["left", "middle", "right"]),
    );
    let mut document = common::load(&common::package(&body, &[]));
    let request = serde_json::from_value(json!({
        "commands": [{
            "type": "insert_table_row", "table_order_index": 0, "row_index": 1, "template_row": 0
        }]
    }))
    .unwrap();
    let mut history = CommandExecutor::new();
    let before = document.export_docx().unwrap();
    let mut selection = apply_headless_commands_with_executor_to_document(
        &mut document,
        &mut history,
        None,
        &request,
    )
    .unwrap();
    let saved = document.export_docx().unwrap();
    let reopened = common::load(&saved);
    let row = &reopened.table_by_order(0).unwrap().rows[1];
    assert_eq!(
        row.cells.iter().map(|cell| cell.span).collect::<Vec<_>>(),
        [Some(2), None]
    );
    assert!(row.cells.iter().all(|cell| cell
        .blocks
        .iter()
        .filter_map(|block| block.as_paragraph())
        .all(|p| p.runs.iter().all(|run| run.text.is_empty()))));
    history
        .undo(&mut CommandContext::new(&mut document, &mut selection))
        .unwrap();
    assert_eq!(document.export_docx().unwrap(), before);
    history
        .redo(&mut CommandContext::new(&mut document, &mut selection))
        .unwrap();
    assert_eq!(document.export_docx().unwrap(), saved);
}

#[test]
fn a_continued_vertical_merge_keeps_its_columns_inside_a_template_span() {
    let horizontal = r#"<w:tc><w:tcPr><w:gridSpan w:val="3"/></w:tcPr><w:p/></w:tc>"#;
    let vertical = |kind: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="{kind}"/></w:tcPr><w:p/></w:tc>"#
        )
    };
    let body = format!(
        "<w:tbl><w:tblGrid>{}</w:tblGrid><w:tr>{horizontal}{}</w:tr><w:tr>{}{}{}</w:tr><w:tr>{}{}{}</w:tr></w:tbl><w:p/>",
        r#"<w:gridCol w:w="2000"/>"#.repeat(4),
        cell("template"),
        cell("left"),
        vertical("restart"),
        cell("right"),
        cell("left"),
        vertical("continue"),
        cell("right"),
    );
    let mut document = common::load(&common::package(&body, &[]));
    let request = serde_json::from_value(json!({
        "commands": [{
            "type": "insert_table_row", "table_order_index": 0, "row_index": 2, "template_row": 0
        }]
    }))
    .unwrap();
    apply_headless_commands_with_executor_to_document(
        &mut document,
        &mut CommandExecutor::new(),
        None,
        &request,
    )
    .unwrap();
    let saved = common::load(&document.export_docx().unwrap());
    let row = &saved.table_by_order(0).unwrap().rows[2];
    assert_eq!(
        row.cells
            .iter()
            .map(|cell| (cell.span, cell.vertical_merge.as_deref()))
            .collect::<Vec<_>>(),
        [(None, None), (Some(2), Some("continue")), (None, None)]
    );
}

/// A block content control is one child of the body and holds several of its
/// blocks: a table goes to its place among the blocks, not among the children.
#[test]
fn a_table_beside_a_block_content_control_stays_in_its_place() {
    let paragraph = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let body = format!(
        r#"{}<w:sdt><w:sdtPr><w:id w:val="7"/></w:sdtPr><w:sdtContent>{}{}</w:sdtContent></w:sdt>{}{}"#,
        paragraph("a"),
        paragraph("b"),
        paragraph("c"),
        paragraph("d"),
        paragraph("e")
    );
    let texts = |document: &jade_docx_editor::word_document::WordDocument| {
        (0..document.paragraph_count())
            .map(|index| document.body_paragraph_text(index).unwrap_or_default())
            .collect::<Vec<_>>()
    };
    for index in 0..4 {
        let mut document = common::load(&common::package(&body, &[]));
        document
            .convert_text_to_table(index, index, "paragraph", None)
            .unwrap();
        let shown = texts(&document);
        assert_eq!(shown, ["a", "b", "c", "d", "e"], "{index}");
        let reopened = common::load(&document.export_docx().unwrap());
        assert_eq!(texts(&reopened), shown, "{index}");
    }
    // The control stays around its blocks.
    let mut document = common::load(&common::package(&body, &[]));
    document.move_body_elements(3, 3, 1).unwrap();
    assert_eq!(texts(&document), ["a", "d", "b", "c", "e"]);
    let reopened = common::load(&document.export_docx().unwrap());
    assert_eq!(texts(&reopened), ["a", "d", "b", "c", "e"]);
    assert!(document.move_body_elements(2, 2, 0).is_err());
}
