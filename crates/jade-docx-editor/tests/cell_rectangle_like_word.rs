//! #1337: a selection whose ends lie in different cells of one table selects
//! Word's rectangle of cells. Delete, Backspace, typing over it and Cut work
//! on those cells only: each is emptied down to one paragraph (with changes
//! tracked, its text is marked deleted), and a cell outside the rectangle
//! keeps its text even when it falls between the two ends in text order.
//! Each edit is checked live and after reopening, and undo and redo must
//! give the XML back byte for byte.

use jade_docx_editor::commands::{Command, CommandContext, CommandExecutor};
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word::clipboard::WordClipboard;
use jade_docx_editor::word::{CellLayout, WordSession};
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
use jade_selection::{SelectionRange, TextPosition};
use serde_json::{json, Value};

mod common;

fn cell(paragraphs: &[&str]) -> String {
    let paragraphs: String = paragraphs
        .iter()
        .map(|text| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"))
        .collect();
    format!(r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{paragraphs}</w:tc>"#)
}

fn table(rows: &[&[&str]]) -> String {
    let grid: String = (0..rows[0].len())
        .map(|_| r#"<w:gridCol w:w="2000"/>"#)
        .collect();
    let rows: String = rows
        .iter()
        .map(|row| {
            format!(
                "<w:tr>{}</w:tr>",
                row.iter().map(|text| cell(&[text])).collect::<String>()
            )
        })
        .collect();
    format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid>{rows}</w:tbl>"#
    )
}

/// "before", a 3×3 table a1…c3, "after": paragraphs 0, 1–9 (row by row), 10.
fn body() -> String {
    format!(
        "<w:p><w:r><w:t>before</w:t></w:r></w:p>{}<w:p><w:r><w:t>after</w:t></w:r></w:p>",
        table(&[
            &["a1", "b1", "c1"],
            &["a2", "b2", "c2"],
            &["a3", "b3", "c3"]
        ])
    )
}

fn xml(document: &WordDocument) -> String {
    common::document_xml(document)
}

/// Each cell's text, row by row; a cell's paragraphs joined by `/`, its
/// deleted text in brackets.
fn cells(xml: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let pieces: Vec<&str> = xml.split("</w:tr>").collect();
    for piece in &pieces[..pieces.len() - 1] {
        let start = piece
            .rfind("<w:tr>")
            .into_iter()
            .chain(piece.rfind("<w:tr "))
            .max()
            .unwrap();
        let row = &piece[start..];
        let mut cells = Vec::new();
        for cell in row.split("<w:tc>").skip(1) {
            // Keep a paragraph's properties with it.
            let cell = cell.replace("<w:pPr", "<w:PPr");
            let paragraphs: Vec<String> = cell
                .split("<w:p")
                .skip(1)
                .filter(|paragraph| paragraph.starts_with('>') || paragraph.starts_with(' '))
                .map(|paragraph| {
                    let mut text = String::new();
                    let mut rest = paragraph;
                    while let Some(at) = rest.find('<') {
                        rest = &rest[at..];
                        let open = rest.find('>').unwrap() + 1;
                        let tag = &rest[..open];
                        let deleted = tag.starts_with("<w:delText");
                        if deleted || tag.starts_with("<w:t>") || tag.starts_with("<w:t ") {
                            let close = rest[open..].find('<').unwrap() + open;
                            let found = &rest[open..close];
                            if deleted {
                                text.push_str(&format!("[{found}]"));
                            } else {
                                text.push_str(found);
                            }
                            rest = &rest[close..];
                        } else {
                            rest = &rest[open..];
                        }
                    }
                    text
                })
                .collect();
            cells.push(paragraphs.join("/"));
        }
        rows.push(cells);
    }
    rows
}

fn grid(rows: &[&[&str]]) -> Vec<Vec<String>> {
    rows.iter()
        .map(|row| row.iter().map(|cell| cell.to_string()).collect())
        .collect()
}

fn start_tracking(document: &mut WordDocument) {
    let request: HeadlessEditRequest = serde_json::from_value(
        json!({ "commands": [{ "type": "start_change_tracking", "author": "A" }] }),
    )
    .unwrap();
    apply_headless_commands_with_executor_to_document(
        document,
        &mut CommandExecutor::new(),
        None,
        &request,
    )
    .unwrap();
}

fn replace(from: (usize, usize), to: (usize, usize), text: &str) -> Value {
    json!([{
        "type": "replace_range",
        "start_paragraph": from.0, "start_offset": from.1,
        "end_paragraph": to.0, "end_offset": to.1, "text": text,
    }])
}

/// Runs `commands` on `body`, checks the saved XML after reopening and undo
/// and redo byte for byte, and returns the table's cells.
fn edit(body: &str, tracked: bool, commands: Value) -> Vec<Vec<String>> {
    let after = edit_xml(body, tracked, commands);
    assert!(after.contains("<w:t>before</w:t>") && after.contains("<w:t>after</w:t>"));
    cells(&after)
}

/// [`edit`], returning the saved document XML.
fn edit_xml(body: &str, tracked: bool, commands: Value) -> String {
    let mut document = common::load(&common::package(body, &[]));
    if tracked {
        start_tracking(&mut document);
    }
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
    after
}

#[test]
fn deleting_from_a1_into_b2_empties_the_four_cells_and_keeps_c1() {
    assert_eq!(
        edit(&body(), false, replace((1, 1), (5, 1), "")),
        grid(&[&["", "", "c1"], &["", "", "c2"], &["a3", "b3", "c3"]])
    );
}

#[test]
fn deleting_from_b1_back_to_a2_selects_the_same_rectangle() {
    // In text order b1 comes before a2, with c1 between them; Word's
    // rectangle is a1:b2 and c1 stays.
    assert_eq!(
        edit(&body(), false, replace((2, 1), (4, 1), "")),
        grid(&[&["", "", "c1"], &["", "", "c2"], &["a3", "b3", "c3"]])
    );
}

#[test]
fn deleting_across_one_row_empties_only_the_cells_between() {
    assert_eq!(
        edit(&body(), false, replace((1, 1), (2, 1), "")),
        grid(&[&["", "", "c1"], &["a2", "b2", "c2"], &["a3", "b3", "c3"]])
    );
}

#[test]
fn tracked_deletion_marks_the_rectangle_deleted_and_nothing_else() {
    assert_eq!(
        edit(&body(), true, replace((1, 1), (5, 1), "")),
        grid(&[
            &["[a1]", "[b1]", "c1"],
            &["[a2]", "[b2]", "c2"],
            &["a3", "b3", "c3"]
        ])
    );
}

#[test]
fn typing_over_cells_puts_the_text_in_the_first_one() {
    assert_eq!(
        edit(&body(), false, replace((1, 1), (5, 1), "X")),
        grid(&[&["X", "", "c1"], &["", "", "c2"], &["a3", "b3", "c3"]])
    );
    assert_eq!(
        edit(&body(), true, replace((1, 1), (5, 1), "X")),
        grid(&[
            &["[a1]X", "[b1]", "c1"],
            &["[a2]", "[b2]", "c2"],
            &["a3", "b3", "c3"]
        ])
    );
}

#[test]
fn a_cell_of_several_paragraphs_keeps_one_empty_paragraph() {
    let body = format!(
        r#"<w:p><w:r><w:t>before</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}{}</w:tr></w:tbl><w:p><w:r><w:t>after</w:t></w:r></w:p>"#,
        cell(&["a", "a'"]),
        cell(&["b", "b'"]),
        cell(&["c"])
    );
    // From a's second paragraph to b's first.
    assert_eq!(
        edit(&body, false, replace((2, 0), (3, 1), "")),
        grid(&[&["", "", "c"]])
    );
}

#[test]
fn a_merged_cell_the_rectangle_cuts_through_grows_it() {
    // The canvas highlights the same grown rectangle
    // (`CellRectSelection::between`; see cell_highlight_tests).
    // Row 1: a1 | b1c1 (spanning two columns). Row 2: a2 | b2 | c2.
    let body = format!(
        r#"<w:p><w:r><w:t>before</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>b1c1</w:t></w:r></w:p></w:tc></w:tr><w:tr>{}{}{}</w:tr></w:tbl><w:p><w:r><w:t>after</w:t></w:r></w:p>"#,
        cell(&["a1"]),
        cell(&["a2"]),
        cell(&["b2"]),
        cell(&["c2"])
    );
    // The merged cell to a2: the merged cell covers column c, so c2 goes too.
    assert_eq!(
        edit(&body, false, replace((2, 1), (3, 1), "")),
        grid(&[&["", ""], &["", "", ""]])
    );
    // a1 to b2: the merged cell reaches column c, so the rectangle does.
    assert_eq!(
        edit(&body, false, replace((1, 1), (4, 1), "")),
        grid(&[&["", ""], &["", "", ""]])
    );
    // a2 to b2 leaves the row above alone.
    assert_eq!(
        edit(&body, false, replace((3, 1), (4, 1), "")),
        grid(&[&["a1", "b1c1"], &["", "", "c2"]])
    );
}

#[test]
fn a_selection_inside_one_cell_is_still_text() {
    let body = format!(
        "<w:p><w:r><w:t>before</w:t></w:r></w:p>{}<w:p><w:r><w:t>after</w:t></w:r></w:p>",
        table(&[&["a1"]]).replace(
            "<w:p><w:r><w:t>a1</w:t></w:r></w:p>",
            "<w:p><w:r><w:t>one</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p>"
        )
    );
    assert_eq!(
        edit(&body, false, replace((1, 1), (2, 1), "")),
        grid(&[&["owo"]])
    );
}

struct Session {
    document: WordDocument,
    selection: Option<SelectionRange>,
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
    fn apply_commands(
        &mut self,
        commands: Vec<HeadlessCommand>,
        _keep: bool,
    ) -> Result<(), String> {
        jade_docx_editor::headless_api::apply_headless_commands_to_document(
            &mut self.document,
            &HeadlessEditRequest { commands },
        )
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
    }
    fn execute_command(&mut self, command: Box<dyn Command>, _keep: bool) -> Result<(), String> {
        let mut ctx = CommandContext::new(&mut self.document, &mut self.selection);
        CommandExecutor::new()
            .execute(command, &mut ctx)
            .map_err(|error| format!("{error:?}"))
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
    fn select_cells(&mut self, _anchor_cell: usize, _focus_cell: usize) -> Result<(), String> {
        Err("not used".into())
    }
    fn page_count(&self) -> Option<usize> {
        Some(1)
    }
    fn paragraph_page(&self, _paragraph: usize) -> Option<usize> {
        Some(1)
    }
}

#[test]
fn cut_copies_and_deletes_the_rectangle() {
    let session = Session {
        document: common::load(&common::package(&body(), &[])),
        selection: Some(SelectionRange::new(
            TextPosition::new(1, 1),
            TextPosition::new(5, 1),
        )),
    };
    let clip = session.copy_rich().unwrap();
    assert_eq!(clip.plain_text(), "a1\nb1\na2\nb2");
    let cut = edit(&body(), false, replace((1, 1), (5, 1), ""));
    assert_eq!(
        cut,
        grid(&[&["", "", "c1"], &["", "", "c2"], &["a3", "b3", "c3"]])
    );
}

/// Entering a table copies all the cells Cut will remove.
#[test]
fn cut_entering_a_table_copies_every_cell_it_removes() {
    let session = Session {
        document: common::load(&common::package(&body(), &[])),
        selection: Some(SelectionRange::new(
            TextPosition::new(0, 2),
            TextPosition::new(5, 1),
        )),
    };
    let clip = session.copy_rich().unwrap();
    let after = edit_xml(&body(), false, replace((0, 2), (5, 1), ""));
    assert_eq!(cells(&after), grid(&[&["a3", "b3", "c3"]]));
    assert_eq!(clip.plain_text(), "fore\na1\nb1\nc1\na2\nb2\nc2");
}

#[test]
fn cut_leaving_a_table_copies_every_cell_it_removes() {
    let session = Session {
        document: common::load(&common::package(&body(), &[])),
        selection: Some(SelectionRange::new(
            TextPosition::new(10, 2),
            TextPosition::new(8, 1),
        )),
    };
    let clip = session.copy_rich().unwrap();
    let after = edit_xml(&body(), false, replace((8, 1), (10, 2), ""));
    assert_eq!(
        cells(&after),
        grid(&[&["a1", "b1", "c1"], &["a2", "b2", "c2"]])
    );
    assert_eq!(clip.plain_text(), "a3\nb3\nc3\naf");
}

#[test]
fn cut_ending_at_a_row_start_keeps_that_row_out_of_the_copy() {
    let session = Session {
        document: common::load(&common::package(&body(), &[])),
        selection: Some(SelectionRange::new(
            TextPosition::new(0, 2),
            TextPosition::new(4, 0),
        )),
    };
    let clip = session.copy_rich().unwrap();
    let after = edit_xml(&body(), false, replace((0, 2), (4, 0), ""));
    assert_eq!(
        cells(&after),
        grid(&[&["a2", "b2", "c2"], &["a3", "b3", "c3"]])
    );
    assert_eq!(clip.plain_text(), "fore\na1\nb1\nc1");
}

/// The body paragraphs around the table, with deleted text in brackets.
fn outside(xml: &str) -> (String, String) {
    let body = &xml[xml.find("<w:body>").unwrap()..];
    let (before, rest) = body.split_at(body.find("<w:tbl>").unwrap_or(body.len()));
    let after = &rest[rest.rfind("</w:tbl>").map_or(0, |at| at + 8)..];
    let text = |part: &str| cells(&format!("<w:tr><w:tc>{part}</w:tr>"))[0].join("|");
    (text(before), text(after))
}

/// How many rows are marked deleted.
fn deleted_rows(xml: &str) -> usize {
    xml.matches("<w:trPr><w:del ").count()
}

#[test]
fn deleting_from_body_text_into_a_table_takes_the_rows_it_reaches() {
    let after = edit_xml(&body(), false, replace((0, 2), (5, 1), ""));
    assert_eq!(cells(&after), grid(&[&["a3", "b3", "c3"]]));
    assert_eq!(outside(&after), ("be".to_string(), "after".to_string()));

    let after = edit_xml(&body(), false, replace((8, 1), (10, 2), ""));
    assert_eq!(
        cells(&after),
        grid(&[&["a1", "b1", "c1"], &["a2", "b2", "c2"]])
    );
    assert_eq!(outside(&after), ("before".to_string(), "ter".to_string()));
}

#[test]
fn tracked_deletion_from_body_text_into_a_table_marks_the_rows_deleted() {
    let after = edit_xml(&body(), true, replace((0, 2), (5, 1), ""));
    assert_eq!(deleted_rows(&after), 2, "{after}");
    assert_eq!(
        cells(&after),
        grid(&[
            &["[a1]", "[b1]", "[c1]"],
            &["[a2]", "[b2]", "[c2]"],
            &["a3", "b3", "c3"]
        ])
    );
    assert_eq!(outside(&after).0, "be[fore]");
}

#[test]
fn reaching_the_whole_table_from_outside_takes_the_table() {
    let after = edit_xml(&body(), false, replace((0, 2), (9, 1), ""));
    assert!(!after.contains("<w:tbl>"), "{after}");
}

/// The full 3×3 table of [`body`], untouched.
fn untouched() -> Vec<Vec<String>> {
    grid(&[
        &["a1", "b1", "c1"],
        &["a2", "b2", "c2"],
        &["a3", "b3", "c3"],
    ])
}

#[test]
fn a_range_from_the_end_of_the_last_cell_to_the_paragraph_after_reaches_no_row() {
    // c3| to |after: nothing is selected.
    for tracked in [false, true] {
        let after = edit_xml(&body(), tracked, replace((9, 2), (10, 0), ""));
        assert_eq!(cells(&after), untouched(), "tracked: {tracked}");
        assert_eq!(deleted_rows(&after), 0, "{after}");
        assert_eq!(outside(&after).1, "after", "{after}");
    }
}

#[test]
fn a_range_from_the_end_of_a_table_to_the_text_between_two_tables_reaches_no_row() {
    let two = |rows: [[&str; 2]; 2]| table(&[&rows[0], &rows[1]]);
    // "before", a1 b1 / a2 b2, "mid", c1 d1 / c2 d2, "after".
    let body = format!(
        "<w:p><w:r><w:t>before</w:t></w:r></w:p>{}<w:p><w:r><w:t>mid</w:t></w:r></w:p>{}<w:p><w:r><w:t>after</w:t></w:r></w:p>",
        two([["a1", "b1"], ["a2", "b2"]]),
        two([["c1", "d1"], ["c2", "d2"]]),
    );
    for tracked in [false, true] {
        // b2| to |mid.
        let after = edit_xml(&body, tracked, replace((4, 2), (5, 0), ""));
        assert_eq!(
            cells(&after),
            grid(&[&["a1", "b1"], &["a2", "b2"], &["c1", "d1"], &["c2", "d2"]]),
            "tracked: {tracked}"
        );
        assert_eq!(deleted_rows(&after), 0, "{after}");
        assert!(after.contains("<w:t>mid</w:t>"), "{after}");
    }
}

#[test]
fn a_range_ending_at_the_start_of_a_row_stops_at_the_row_before() {
    // be|fore to |a2: the first row, as far as the range reaches.
    let after = edit_xml(&body(), false, replace((0, 2), (4, 0), ""));
    assert_eq!(
        cells(&after),
        grid(&[&["a2", "b2", "c2"], &["a3", "b3", "c3"]])
    );
    assert_eq!(outside(&after).0, "be");

    let after = edit_xml(&body(), true, replace((0, 2), (4, 0), ""));
    assert_eq!(deleted_rows(&after), 1, "{after}");
    assert_eq!(
        cells(&after),
        grid(&[
            &["[a1]", "[b1]", "[c1]"],
            &["a2", "b2", "c2"],
            &["a3", "b3", "c3"]
        ])
    );

    // be|fore to |a1 reaches no row at all.
    let after = edit_xml(&body(), false, replace((0, 2), (1, 0), ""));
    assert_eq!(cells(&after), untouched());
}

#[test]
fn a_range_starting_at_the_end_of_a_row_starts_at_the_row_after() {
    // c2| to af|ter: the last row only.
    let after = edit_xml(&body(), false, replace((6, 2), (10, 2), ""));
    assert_eq!(
        cells(&after),
        grid(&[&["a1", "b1", "c1"], &["a2", "b2", "c2"]])
    );
    assert_eq!(outside(&after).1, "ter");
    // From inside the row's last cell, the row goes too.
    let after = edit_xml(&body(), false, replace((6, 1), (10, 2), ""));
    assert_eq!(cells(&after), grid(&[&["a1", "b1", "c1"]]));
}

/// A text box as Word 2010+ saves one, with its VML copy, holding "Boxed".
fn text_box() -> &'static str {
    r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="251662336" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="457200"/><wp:effectExtent l="0" t="0" r="0" b="0"/><wp:wrapNone/><wp:docPr id="5" name="Text Box 5"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="914400" cy="457200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:rect xmlns:v="urn:schemas-microsoft-com:vml" id="Text Box 5" style="position:absolute;width:72pt;height:36pt;z-index:251662336"><v:textbox><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></v:textbox></v:rect></w:pict></mc:Fallback></mc:AlternateContent></w:r>"#
}

/// Both copies of the text box keep "Boxed", neither struck through.
fn assert_text_box_kept(xml: &str) {
    assert_eq!(xml.matches("<w:t>Boxed</w:t>").count(), 2, "{xml}");
    assert!(!xml.contains("<w:delText>Boxed"), "{xml}");
}

#[test]
fn rows_taken_after_a_text_box_in_the_kept_row_leave_the_text_box_alone() {
    // "before", a1 b1 c1[box] / a2 b2 c2, "after": paragraphs 0, 1–3, the
    // box's paragraph 4, 5–7, 8.
    let body = format!(
        "<w:p><w:r><w:t>before</w:t></w:r></w:p>{}<w:p><w:r><w:t>after</w:t></w:r></w:p>",
        table(&[&["a1", "b1", "c1"], &["a2", "b2", "c2"]]).replace(
            "<w:t>c1</w:t></w:r></w:p>",
            &format!("<w:t>c1</w:t></w:r>{}</w:p>", text_box())
        )
    );
    for end in [(8, 2), (8, 0)] {
        // c1| to af|ter (or |after): the second row only.
        let after = edit_xml(&body, false, replace((3, 2), end, ""));
        assert_text_box_kept(&after);
        assert_eq!(cells(&after).len(), 1, "{after}");
        assert!(!after.contains("<w:t>a2</w:t>"), "{after}");

        let after = edit_xml(&body, true, replace((3, 2), end, ""));
        assert_text_box_kept(&after);
        assert_eq!(deleted_rows(&after), 1, "{after}");
    }
}

#[test]
fn rows_taken_after_a_text_box_in_the_kept_row_leave_a_table_in_the_box_alone() {
    // "before", a1 b1 c1[box: x1 table, "Boxed"] / a2 b2 c2, "after":
    // paragraphs 0, 1–3, the box's paragraphs 4–5, 6–8, 9.
    let boxed = table(&[&["x1"]]) + "<w:p><w:r><w:t>Boxed</w:t></w:r></w:p>";
    let text_box = text_box().replace(
        "<w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p>",
        &format!("<w:txbxContent>{boxed}"),
    );
    let body = format!(
        "<w:p><w:r><w:t>before</w:t></w:r></w:p>{}<w:p><w:r><w:t>after</w:t></w:r></w:p>",
        table(&[&["a1", "b1", "c1"], &["a2", "b2", "c2"]]).replace(
            "<w:t>c1</w:t></w:r></w:p>",
            &format!("<w:t>c1</w:t></w:r>{text_box}</w:p>")
        )
    );
    for tracked in [false, true] {
        // c1| to af|ter: the second row only.
        let after = edit_xml(&body, tracked, replace((3, 2), (9, 2), ""));
        assert_text_box_kept(&after);
        assert_eq!(after.matches("<w:t>x1</w:t>").count(), 2, "{after}");
        assert!(!after.contains("<w:delText>x1"), "{after}");
        if tracked {
            assert_eq!(deleted_rows(&after), 1, "{after}");
        } else {
            assert!(!after.contains("<w:t>a2</w:t>"), "{after}");
            assert_eq!(after.matches("<w:tbl>").count(), 3, "{after}");
        }
    }
}

#[test]
fn a_whole_table_after_a_text_box_at_a_row_end_leaves_the_text_box_alone() {
    // "before", a1 c1[box], "mid", b1, "after": paragraphs 0, 1, 2, the box's
    // paragraph 3, 4, 5, 6.
    let body = format!(
        "<w:p><w:r><w:t>before</w:t></w:r></w:p>{}<w:p><w:r><w:t>mid</w:t></w:r></w:p>{}<w:p><w:r><w:t>after</w:t></w:r></w:p>",
        table(&[&["a1", "c1"]]).replace(
            "<w:t>c1</w:t></w:r></w:p>",
            &format!("<w:t>c1</w:t></w:r>{}</w:p>", text_box())
        ),
        table(&[&["b1"]]),
    );
    for tracked in [false, true] {
        // c1| through the second table to af|ter.
        let after = edit_xml(&body, tracked, replace((2, 2), (6, 2), ""));
        assert_text_box_kept(&after);
        assert!(after.contains("<w:t>c1</w:t>"), "{after}");
    }
}

#[test]
fn reaching_any_cell_of_the_last_row_from_outside_joins_the_text_around_the_table() {
    for end in [(9, 1), (8, 1), (7, 1)] {
        // be|fore to c3, b3 or a3: every row, so the table goes and "be"
        // joins "after".
        let after = edit_xml(&body(), false, replace((0, 2), end, ""));
        assert!(!after.contains("<w:tbl>"), "{after}");
        assert!(
            after.contains("<w:t>be</w:t></w:r><w:r><w:t>after</w:t>")
                || after.contains("<w:t>beafter</w:t>"),
            "{end:?}: {after}"
        );
    }
}
