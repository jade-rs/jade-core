//! 参考資料 in the engine: notes deleted with their reference marks, and
//! the commands the reference dialogs drive.

use std::io::Read;
use std::path::PathBuf;

use jade_docx_editor::commands::CommandExecutor;
use jade_docx_editor::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessEditRequest;
use jade_docx_layout::selection::TextPosition;
use serde_json::{json, Value};

mod common;

fn load_bytes(bytes: &[u8]) -> WordDocument {
    futures::executor::block_on(WordDocument::load(bytes, &Default::default())).expect("load")
}

fn hello() -> WordDocument {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../public/fixtures/hello.docx");
    load_bytes(&std::fs::read(path).unwrap())
}

fn apply(document: &mut WordDocument, executor: &mut CommandExecutor, commands: Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(document, executor, None, &request).unwrap();
}

#[allow(dead_code)]
fn part(document: &WordDocument, name: &str) -> String {
    let exported = document.export_docx().unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(exported)).unwrap();
    let mut xml = String::new();
    archive
        .by_name(name)
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

fn body_paragraph(document: &WordDocument) -> usize {
    (0..document.paragraph_count())
        .find(|&index| document.is_body_paragraph_surface(index))
        .unwrap()
}

/// Where each reference mark of a paragraph is drawn.
fn marks(document: &WordDocument, paragraph: usize) -> Vec<(String, usize)> {
    let mut rendered = 0;
    document
        .reference_marker_spans(paragraph)
        .into_iter()
        .map(|span| {
            let at = span.model_offset + rendered;
            rendered += span.rendered_len;
            (span.note_id, at)
        })
        .collect()
}

#[test]
fn a_selection_over_a_reference_mark_deletes_the_note() {
    let mut document = hello();
    let mut executor = CommandExecutor::new();
    let paragraph = body_paragraph(&document);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_footnote", "paragraph": paragraph, "offset": 2, "text": "kept" }]),
    );
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_footnote", "paragraph": paragraph, "offset": 1, "text": "gone" }]),
    );
    let before = document.footnote_infos().len();
    let (_, at) = marks(&document, paragraph)[0].clone();
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": paragraph, "start_offset": at,
                 "end_paragraph": paragraph, "end_offset": at + 1, "text": "" }]),
    );
    let notes: Vec<String> = document
        .footnote_infos()
        .into_iter()
        .map(|n| n.text)
        .collect();
    assert_eq!(notes.len(), before - 1);
    assert!(notes.iter().all(|text| text != "gone"), "{notes:?}");
    assert!(notes.iter().any(|text| text == "kept"));
    assert_eq!(marks(&document, paragraph).len(), 1);

    let mut selection = None;
    let mut context =
        jade_docx_editor::commands::CommandContext::new(&mut document, &mut selection);
    executor.undo(&mut context).unwrap();
    assert_eq!(document.footnote_infos().len(), before);
}

fn fixture(name: &str) -> WordDocument {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../public/fixtures")
        .join(name);
    load_bytes(&std::fs::read(path).unwrap())
}

fn text(document: &WordDocument, paragraph: usize) -> String {
    document
        .paragraph(paragraph)
        .map(|paragraph| paragraph.runs.iter().map(|run| run.text.as_str()).collect())
        .unwrap_or_default()
}

/// What the pages show of a paragraph: a field read from a file shows its
/// saved result.
fn shown(document: &WordDocument, paragraph: usize) -> String {
    document
        .paragraph(paragraph)
        .map(|paragraph| {
            paragraph
                .runs
                .iter()
                .map(|run| run.cached_display_text())
                .collect()
        })
        .unwrap_or_default()
}

fn reload(document: &WordDocument) -> WordDocument {
    load_bytes(&document.export_docx().unwrap())
}

#[test]
fn footnotes_can_sit_right_under_the_text() {
    let mut document = fixture("footnote.docx");
    assert!(!document.footnote_beneath_text(None));
    assert!(document.set_footnote_beneath_text(true, None).unwrap());
    assert!(document.footnote_beneath_text(None));
    assert!(part(&document, "word/document.xml").contains(r#"<w:pos w:val="beneathText"/>"#));
    assert!(reload(&document).footnote_beneath_text(None));
    assert!(document.set_footnote_beneath_text(false, None).unwrap());
    assert!(part(&document, "word/document.xml").contains(r#"<w:pos w:val="pageBottom"/>"#));
}

#[test]
fn a_bookmark_goes_around_the_selected_text() {
    use jade_docx_layout::selection::{SelectionRange, TextPosition};
    let mut document = hello();
    let paragraph = body_paragraph(&document);
    let before = text(&document, paragraph);
    assert!(before.len() > 4, "{before}");
    document
        .create_bookmark_at_range(
            SelectionRange::new(
                TextPosition::new(paragraph, 1),
                TextPosition::new(paragraph, 3),
            ),
            "Middle",
        )
        .unwrap();
    assert_eq!(text(&document, paragraph), before, "the text stays");
    assert_eq!(
        document.bookmark_position("Middle"),
        Some(TextPosition::new(paragraph, 1))
    );
    assert_eq!(
        document.bookmark_end_position("Middle"),
        Some(TextPosition::new(paragraph, 3))
    );
    let xml = part(&document, "word/document.xml");
    assert!(xml.contains(r#"w:name="Middle""#), "{xml}");
    let reread = reload(&document);
    assert_eq!(
        reread.bookmark_position("Middle"),
        Some(TextPosition::new(paragraph, 1))
    );
    assert_eq!(
        reread.bookmark_end_position("Middle"),
        Some(TextPosition::new(paragraph, 3))
    );
    assert_eq!(text(&reread, paragraph), before);
    // A caret makes a point bookmark; a name is used once.
    document
        .create_bookmark_at_range(
            SelectionRange::collapsed(TextPosition::new(paragraph, 2)),
            "Point",
        )
        .unwrap();
    assert!(document
        .create_bookmark_at_range(
            SelectionRange::collapsed(TextPosition::new(paragraph, 2)),
            "Point",
        )
        .is_err());
    document.delete_bookmark("Point").unwrap();
    assert_eq!(document.bookmark_position("Point"), None);
}

/// A bookmark whose paragraph was deleted is gone: a link does not go to what
/// took its place, and its name can be used again. Undo brings it back.
#[test]
fn a_bookmark_goes_with_its_deleted_text() {
    use jade_docx_editor::commands::bookmark::CreateBookmarkCommand;
    use jade_docx_editor::commands::CommandContext;
    let mut document = load_bytes(&common::package(
        "<w:p><w:r><w:t>one</w:t></w:r></w:p>\
         <w:p><w:bookmarkStart w:id=\"1\" w:name=\"Clause\"/><w:r><w:t>two</w:t></w:r><w:bookmarkEnd w:id=\"1\"/></w:p>\
         <w:p><w:r><w:t>three</w:t></w:r></w:p>",
        &[],
    ));
    let at = |document: &WordDocument| document.bookmark_position("Clause").map(|at| at.paragraph);
    assert_eq!(at(&document), Some(1));
    let mut selection = None;
    let mut executor = CommandExecutor::new();
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": 0, "start_offset": 1, "end_paragraph": 2, "end_offset": 1, "text": "" }]),
    );
    let xml = part(&document, "word/document.xml");
    assert!(!xml.contains("Clause"), "{xml}");
    assert_eq!(at(&document), None);
    assert_eq!(document.bookmark_end_position("Clause"), None);
    assert!(document
        .cross_reference_targets()
        .iter()
        .all(|target| target.label != "Clause"));

    executor
        .execute(
            Box::new(CreateBookmarkCommand::new(0, "Clause".into())),
            &mut CommandContext::new(&mut document, &mut selection),
        )
        .unwrap();
    assert_eq!(at(&document), Some(0));
    for expected in [None, Some(1)] {
        executor
            .undo(&mut CommandContext::new(&mut document, &mut selection))
            .unwrap();
        assert_eq!(at(&document), expected);
    }
}

/// Deleting the row, column or table a bookmark ends in or starts in keeps the
/// bookmark over the text that is left, as Word does.
#[test]
fn a_bookmark_reaching_into_a_deleted_row_keeps_both_ends() {
    let cell = |content: &str| {
        format!("<w:tc><w:tcPr><w:tcW w:w=\"2000\" w:type=\"dxa\"/></w:tcPr><w:p>{content}</w:p></w:tc>")
    };
    let text = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
    let bytes = common::package(
        &format!(
            "<w:p><w:bookmarkStart w:id=\"1\" w:name=\"Before\"/>{}</w:p>\
             <w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"2000\"/></w:tblGrid>\
             <w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>\
             <w:p>{}<w:bookmarkEnd w:id=\"2\"/></w:p>",
            text("top"),
            cell(&format!("<w:bookmarkEnd w:id=\"1\"/><w:bookmarkStart w:id=\"2\" w:name=\"After\"/>{}", text("a"))),
            cell(&text("b")),
            cell(&text("c")),
            cell(&text("d")),
            text("end"),
        ),
        &[],
    );
    for command in [
        json!({ "type": "delete_table_row", "table_order_index": 0, "row_index": 0 }),
        json!({ "type": "delete_table_column", "table_order_index": 0, "column_index": 0 }),
        json!({ "type": "delete_table", "table_order_index": 0 }),
    ] {
        let mut document = load_bytes(&bytes);
        let original = part(&document, "word/document.xml");
        let mut executor = CommandExecutor::new();
        apply(&mut document, &mut executor, json!([command]));
        let edited = part(&document, "word/document.xml");
        for document in [&document, &reload(&document)] {
            assert_eq!(
                document.bookmark_position("Before"),
                Some(TextPosition::new(0, 0)),
                "{edited}"
            );
            assert_eq!(
                document.bookmark_end_position("Before"),
                Some(TextPosition::new(0, 3)),
                "{edited}"
            );
            assert_eq!(
                document.bookmark_position("After"),
                Some(TextPosition::new(1, 0)),
                "{edited}"
            );
        }
        let mut selection = None;
        for _ in 0..2 {
            let mut context =
                jade_docx_editor::commands::CommandContext::new(&mut document, &mut selection);
            executor.undo(&mut context).unwrap();
            assert_eq!(part(&document, "word/document.xml"), original, "{command}");
            let mut context =
                jade_docx_editor::commands::CommandContext::new(&mut document, &mut selection);
            executor.redo(&mut context).unwrap();
            assert_eq!(part(&document, "word/document.xml"), edited, "{command}");
        }
    }
}

/// `createBookmarkAt` runs this command for a paragraph the caret is not
/// in. The command has to leave the selection alone, or text typed after a
/// LAWGUE save lands in another article (jlsi/jade#781).
#[test]
fn a_bookmark_on_another_paragraph_leaves_the_selection_alone() {
    use jade_docx_editor::commands::bookmark::CreateBookmarkCommand;
    use jade_docx_editor::commands::CommandContext;
    use jade_docx_layout::selection::{SelectionRange, TextPosition};
    let mut document = hello();
    let mut body =
        (0..document.paragraph_count()).filter(|&index| document.is_body_paragraph_surface(index));
    let (caret_paragraph, target) = (body.next().unwrap(), body.next().unwrap());
    let caret = SelectionRange::collapsed(TextPosition::new(caret_paragraph, 1));
    let mut selection = Some(caret);
    let mut executor = CommandExecutor::new();
    executor
        .execute(
            Box::new(CreateBookmarkCommand::new(target, "Article".into())),
            &mut CommandContext::new(&mut document, &mut selection),
        )
        .unwrap();
    assert_eq!(selection, Some(caret));
    assert_eq!(
        document.bookmark_position("Article").map(|at| at.paragraph),
        Some(target)
    );

    executor
        .undo(&mut CommandContext::new(&mut document, &mut selection))
        .unwrap();
    assert_eq!(document.bookmark_position("Article"), None);
    assert_eq!(selection, Some(caret));
}

#[test]
fn an_inline_field_is_written_with_its_result() {
    use jade_docx_layout::selection::TextPosition;
    let mut document = hello();
    let paragraph = body_paragraph(&document);
    let before = text(&document, paragraph);
    document
        .insert_inline_field(
            TextPosition::new(paragraph, 0),
            r#"CITATION Smi20 \l 1041"#,
            "(Smith, 2020)",
        )
        .unwrap();
    assert!(text(&document, paragraph).starts_with("(Smith, 2020)"));
    let fields = document.inline_fields("citation");
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].text, "(Smith, 2020)");
    let xml = part(&document, "word/document.xml");
    assert!(xml.contains("CITATION Smi20"), "{xml}");
    document
        .set_inline_field(fields[0].paragraph, fields[0].run, None, "[1]")
        .unwrap();
    assert!(text(&document, paragraph).starts_with("[1]"));
    let reread = reload(&document);
    assert!(shown(&reread, paragraph).starts_with("[1]"));
    assert!(shown(&reread, paragraph).ends_with(&before));
    // A hidden marker shows nothing.
    document
        .insert_inline_field(TextPosition::new(paragraph, 0), r#"TA \l "Case" \c 1"#, "")
        .unwrap();
    assert!(text(&document, paragraph).starts_with("[1]"));
    assert_eq!(document.inline_fields("TA").len(), 1);
    assert!(
        part(&document, "word/document.xml").contains(r#"TA \l &quot;Case&quot; \c 1"#)
            || part(&document, "word/document.xml").contains(r#"TA \l "Case" \c 1"#)
    );
}

#[test]
fn a_field_block_is_inserted_listed_and_replaced() {
    use jade_docx_editor::word_document::FieldBlockLine;
    let mut document = hello();
    let paragraph = body_paragraph(&document);
    let line = |text: &str, page: &str| FieldBlockLine {
        text: text.to_string(),
        page: Some(page.to_string()),
        ..FieldBlockLine::default()
    };
    document
        .insert_field_block(
            paragraph,
            r#"INDEX \c "2" \z "1041""#,
            &[line("あ", "1"), line("い", "2")],
        )
        .unwrap();
    let blocks = document.field_blocks();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].name(), "INDEX");
    assert_eq!(blocks[0].end - blocks[0].start, 1);
    assert_eq!(text(&document, blocks[0].start), "あ\t1");
    let count = document.paragraph_count();
    document
        .replace_field_block(
            &blocks[0],
            r#"INDEX \c "1""#,
            &[line("あ", "1"), line("い", "2"), line("う", "3")],
        )
        .unwrap();
    assert_eq!(document.paragraph_count(), count + 1);
    let blocks = document.field_blocks();
    assert_eq!(blocks[0].instruction, r#"INDEX \c "1""#);
    assert_eq!(text(&document, blocks[0].end), "う\t3");
    let reread = reload(&document);
    assert_eq!(reread.field_blocks().len(), 1);
    assert!(shown(&reread, reread.field_blocks()[0].end).contains('う'));
}

/// The toc fixture's headings, by paragraph.
fn headings(document: &WordDocument) -> Vec<(usize, String)> {
    document
        .navigation_headings()
        .into_iter()
        .map(|heading| (heading.paragraph_index, heading.text))
        .collect()
}

#[test]
fn a_section_moves_with_its_paragraphs() {
    let mut document = fixture("toc.docx");
    let before = headings(&document);
    assert!(before.len() >= 2, "{before:?}");
    let first = before[0].0;
    let second = before[1].0;
    let body = |document: &WordDocument, surface: usize| {
        (0..surface + 1)
            .filter(|&index| document.is_top_level_body_paragraph_surface(index))
            .count()
            - 1
    };
    // The second heading's section, up before the first.
    let start = body(&document, second);
    let end = before
        .get(2)
        .map_or(document.paragraph_count(), |heading| heading.0);
    let end = body(&document, end.saturating_sub(1)).max(start);
    document
        .move_body_elements(start, end, body(&document, first))
        .unwrap();
    let after = headings(&document);
    assert_eq!(after[0].1, before[1].1);
    assert_eq!(after[1].1, before[0].1);
    let reread = reload(&document);
    assert_eq!(headings(&reread)[0].1, before[1].1);
}

#[test]
fn updating_a_table_of_contents_keeps_its_leader() {
    use jade_docx_editor::document::TocOptions;
    let mut document = fixture("toc.docx");
    let existing = document.tables_of_contents().len();
    document
        .insert_table_of_contents_with_leader(
            0,
            &TocOptions {
                outline_min: 1,
                outline_max: 3,
                hyperlinks: true,
                ..TocOptions::default()
            },
            "hyphen",
        )
        .unwrap();
    let contents = document.tables_of_contents();
    assert_eq!(contents.len(), existing + 1);
    assert_eq!(document.toc_leader(&contents[0]), "hyphen");
    document.update_table_of_contents_at(0).unwrap();
    let contents = document.tables_of_contents();
    assert_eq!(contents.len(), existing + 1);
    assert_eq!(document.toc_leader(&contents[0]), "hyphen");
    assert!(part(&document, "word/document.xml").contains(r#"w:leader="hyphen""#));

    // Page numbers only: the entries' text stays, the numbers change.
    let names: Vec<String> = (contents[0].start..=contents[0].end)
        .filter_map(|index| document.paragraph(index))
        .flat_map(|paragraph| paragraph.runs.iter())
        .filter_map(|run| match run.field.as_ref().map(|field| &field.kind) {
            Some(jade_docx_editor::document::RunFieldKind::PageRef { name, .. }) => {
                Some(name.clone())
            }
            _ => None,
        })
        .collect();
    assert!(!names.is_empty());
    let pages = names
        .iter()
        .map(|name| (name.clone(), "7".to_string()))
        .collect();
    let changed = document.refresh_toc_page_numbers(0, &pages).unwrap();
    assert_eq!(changed, names.len());
    let xml = part(&document, "word/document.xml");
    assert!(xml.contains(">7</w:t>"), "{xml}");
}

#[test]
fn a_manual_table_of_contents_is_plain_text() {
    let mut document = hello();
    let paragraph = body_paragraph(&document);
    let before = document.field_blocks().len();
    document
        .insert_manual_table_of_contents(
            paragraph,
            "目次",
            &[
                (
                    1,
                    "章のタイトル (レベル 1) を入力してください".to_string(),
                    "1".to_string(),
                ),
                (
                    2,
                    "章のタイトル (レベル 2) を入力してください".to_string(),
                    "2".to_string(),
                ),
            ],
            "dot",
        )
        .unwrap();
    assert_eq!(document.field_blocks().len(), before, "no field");
    assert_eq!(text(&document, paragraph + 1), "目次");
    assert!(text(&document, paragraph + 2).ends_with("\t1"));
    let xml = part(&document, "word/document.xml");
    assert!(xml.contains(r#"<w:pStyle w:val="TOC2"/>"#), "{xml}");
}

#[test]
fn a_caption_numbers_by_chapter_above_its_item() {
    use jade_docx_editor::document::SeqNumberFormat;
    use jade_docx_editor::word_document::CaptionOptions;
    let mut document = fixture("toc.docx");
    let heading = headings(&document)[0].0;
    let anchor = heading + 1;
    let anchor_text = text(&document, anchor);
    document
        .insert_caption_with(
            anchor,
            &CaptionOptions {
                label: "図".to_string(),
                description: "配置".to_string(),
                above: true,
                exclude_label: false,
                number_format: SeqNumberFormat::Arabic,
                chapter: Some((1, "-".to_string(), "1".to_string())),
            },
        )
        .unwrap();
    assert_eq!(
        text(&document, anchor + 1),
        anchor_text,
        "the item moved down"
    );
    let caption = text(&document, anchor);
    assert!(caption.starts_with("図 1-"), "{caption}");
    assert!(caption.ends_with("配置"), "{caption}");
    let xml = part(&document, "word/document.xml");
    assert!(xml.contains(r#"STYLEREF 1 \s"#), "{xml}");
    assert!(xml.contains(r#"SEQ 図 \s 1 \* ARABIC"#), "{xml}");
}

#[test]
fn the_bibliography_style_is_switched_and_sources_removed() {
    use jade_docx_editor::word_document::CitationSourceInfo;
    let mut document = hello();
    assert_eq!(document.bibliography_style(), None);
    for tag in ["Smi20", "Doe19"] {
        document
            .add_citation_source_entry(CitationSourceInfo {
                tag: tag.to_string(),
                source_type: "Book".to_string(),
                author: "Smith, John".to_string(),
                title: "On Things".to_string(),
                year: "2020".to_string(),
                publisher: None,
                url: None,
            })
            .unwrap();
    }
    assert_eq!(document.bibliography_style().as_deref(), Some("APA"));
    document
        .set_bibliography_style("MLA", "\\MLASeventhEditionOfficeOnline.xsl")
        .unwrap();
    assert_eq!(document.bibliography_style().as_deref(), Some("MLA"));
    document.remove_citation_source("Smi20").unwrap();
    let tags: Vec<String> = document
        .citation_sources()
        .into_iter()
        .map(|source| source.tag)
        .collect();
    assert_eq!(tags, ["Doe19"]);
    let reread = reload(&document);
    assert_eq!(reread.bibliography_style().as_deref(), Some("MLA"));
    assert_eq!(reread.citation_sources().len(), 1);
}

#[test]
fn a_footnote_separator_is_emptied_and_drawn_again() {
    let mut document = fixture("footnote.docx");
    assert!(document.note_separator_shown(true, false));
    assert!(document
        .set_note_separator_shown(true, false, false)
        .unwrap());
    assert!(!document.note_separator_shown(true, false));
    assert!(
        document.note_separator_shown(true, true),
        "the other one stays"
    );
    let xml = part(&document, "word/footnotes.xml");
    assert!(!xml.contains("<w:separator/>"), "{xml}");
    assert!(xml.contains("<w:continuationSeparator/>"));
    assert!(!reload(&document).note_separator_shown(true, false));
    assert!(document
        .set_note_separator_shown(true, false, true)
        .unwrap());
    assert!(part(&document, "word/footnotes.xml").contains("<w:separator/>"));
    assert!(reload(&document).note_separator_shown(true, false));
}

#[test]
fn bookmarks_written_between_paragraphs_cover_exactly_those_paragraphs() {
    use jade_docx_layout::selection::TextPosition;
    // Hosts that mark whole paragraphs (a contract's clauses, say) write the
    // markers as children of w:body. The last end comes after the last
    // paragraph, just before w:sectPr.
    let body = concat!(
        r#"<w:bookmarkStart w:id="1" w:name="First"/>"#,
        r#"<w:p><w:r><w:t>Alpha one</w:t></w:r></w:p>"#,
        r#"<w:bookmarkEnd w:id="1"/><w:bookmarkStart w:id="2" w:name="Second"/>"#,
        r#"<w:p><w:r><w:t>Beta</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Gamma three</w:t></w:r></w:p>"#,
        r#"<w:bookmarkEnd w:id="2"/>"#,
    );
    let document = load_bytes(&common::package(body, &[]));
    let first = body_paragraph(&document);
    assert_eq!(text(&document, first), "Alpha one");
    // Before: First ended at (first + 1, 9), inside "Beta", and Second
    // started there too, carrying the previous paragraph's length.
    assert_eq!(
        document.bookmark_position("First"),
        Some(TextPosition::new(first, 0))
    );
    assert_eq!(
        document.bookmark_end_position("First"),
        Some(TextPosition::new(first, 9))
    );
    assert_eq!(
        document.bookmark_position("Second"),
        Some(TextPosition::new(first + 1, 0))
    );
    assert_eq!(
        document.bookmark_end_position("Second"),
        Some(TextPosition::new(first + 2, 11))
    );
    // Markers inside a paragraph keep their offsets.
    let inline = load_bytes(&common::package(
        r#"<w:p><w:r><w:t>ab</w:t></w:r><w:bookmarkStart w:id="1" w:name="Mid"/><w:r><w:t>cd</w:t></w:r><w:bookmarkEnd w:id="1"/><w:r><w:t>ef</w:t></w:r></w:p>"#,
        &[],
    ));
    let paragraph = body_paragraph(&inline);
    assert_eq!(
        inline.bookmark_position("Mid"),
        Some(TextPosition::new(paragraph, 2))
    );
    assert_eq!(
        inline.bookmark_end_position("Mid"),
        Some(TextPosition::new(paragraph, 4))
    );
}

#[test]
fn bookmarks_stay_with_their_paragraphs_when_a_paragraph_is_added() {
    use jade_docx_layout::selection::TextPosition;
    // Enter at the end of a clause adds a paragraph between two clauses. The
    // stored positions are body indices that the split does not move, so the
    // second clause was reported on the new paragraph and its own text fell
    // outside every clause.
    for body in [
        concat!(
            r#"<w:bookmarkStart w:id="1" w:name="First"/>"#,
            r#"<w:p><w:r><w:t>Alpha</w:t></w:r></w:p>"#,
            r#"<w:bookmarkEnd w:id="1"/><w:bookmarkStart w:id="2" w:name="Second"/>"#,
            r#"<w:p><w:r><w:t>Beta</w:t></w:r></w:p>"#,
            r#"<w:bookmarkEnd w:id="2"/>"#,
        ),
        concat!(
            r#"<w:p><w:bookmarkStart w:id="1" w:name="First"/><w:r><w:t>Alpha</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#,
            r#"<w:p><w:bookmarkStart w:id="2" w:name="Second"/><w:r><w:t>Beta</w:t></w:r><w:bookmarkEnd w:id="2"/></w:p>"#,
        ),
    ] {
        let mut document = load_bytes(&common::package(body, &[]));
        let first = body_paragraph(&document);
        assert!(document.split_paragraph_at(first, 5));
        assert_eq!(text(&document, first + 2), "Beta");
        assert_eq!(
            document.bookmark_position("First"),
            Some(TextPosition::new(first, 0)),
            "{body}"
        );
        assert_eq!(
            document.bookmark_position("Second"),
            Some(TextPosition::new(first + 2, 0)),
            "{body}"
        );
        assert_eq!(
            document.bookmark_end_position("Second"),
            Some(TextPosition::new(first + 2, 4)),
            "{body}"
        );
    }
}

/// The kind of note a tracked replacement runs over.
#[derive(Clone, Copy)]
enum Note {
    Foot,
    End,
}

impl Note {
    fn insert(self) -> &'static str {
        match self {
            Note::Foot => "insert_footnote",
            Note::End => "insert_endnote",
        }
    }

    fn reference(self) -> &'static str {
        match self {
            Note::Foot => "w:footnoteReference",
            Note::End => "w:endnoteReference",
        }
    }

    fn part(self) -> &'static str {
        match self {
            Note::Foot => "word/footnotes.xml",
            Note::End => "word/endnotes.xml",
        }
    }

    fn texts(self, document: &WordDocument) -> Vec<String> {
        let notes = match self {
            Note::Foot => document.footnote_infos(),
            Note::End => document.endnote_infos(),
        };
        notes.into_iter().map(|note| note.text).collect()
    }
}

/// "Hello" with a note "gone" after "He" and a note "later" after "Hell",
/// change tracking on: the note ids and the paragraph.
fn tracked_hello_with_notes(
    kind: Note,
    executor: &mut CommandExecutor,
) -> (WordDocument, usize, String, String) {
    let mut document = hello();
    let paragraph = body_paragraph(&document);
    apply(
        &mut document,
        executor,
        json!([{ "type": kind.insert(), "paragraph": paragraph, "offset": 4, "text": "later" }]),
    );
    apply(
        &mut document,
        executor,
        json!([{ "type": kind.insert(), "paragraph": paragraph, "offset": 2, "text": "gone" }]),
    );
    apply(
        &mut document,
        executor,
        json!([{ "type": "start_change_tracking", "author": "A" }]),
    );
    let marks = marks(&document, paragraph);
    assert_eq!(marks.len(), 2, "{marks:?}");
    (document, paragraph, marks[0].0.clone(), marks[1].0.clone())
}

/// Replaces "e¹l" (the "e", the first note's mark and the "l") with "XY".
fn replace_over_first_mark(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    paragraph: usize,
) {
    let (_, at) = marks(document, paragraph)[0].clone();
    apply(
        document,
        executor,
        json!([{ "type": "replace_range", "start_paragraph": paragraph, "start_offset": at - 1,
                 "end_paragraph": paragraph, "end_offset": at + 2, "text": "XY" }]),
    );
}

/// Whether `needle` is written inside a `w:del` of `xml`.
fn inside_deletion(xml: &str, needle: &str) -> bool {
    let at = xml
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} missing: {xml}"));
    let before = &xml[..at];
    before
        .rfind("<w:del ")
        .is_some_and(|open| !before[open..].contains("</w:del>"))
}

/// `xml` with each plain text run joined onto the plain text run before it
/// when both carry the same run properties.
fn join_text_runs(xml: &str) -> String {
    // A plain text run: `<w:r>`, optional `<w:rPr>…</w:rPr>`, one `<w:t>`.
    fn plain(run: &str) -> Option<(&str, &str)> {
        let inner = run.strip_prefix("<w:r>")?.strip_suffix("</w:r>")?;
        let (properties, rest) = match inner.strip_prefix("<w:rPr>") {
            Some(after) => {
                let end = after.find("</w:rPr>")?;
                (&after[..end], &after[end + "</w:rPr>".len()..])
            }
            None => ("", inner),
        };
        let text = rest.strip_prefix("<w:t>")?.strip_suffix("</w:t>")?;
        (!text.contains('<')).then_some((properties, text))
    }
    let mut out = String::new();
    let mut previous: Option<(String, String)> = None;
    let flush = |out: &mut String, previous: &mut Option<(String, String)>| {
        if let Some((properties, text)) = previous.take() {
            if properties.is_empty() {
                out.push_str(&format!("<w:r><w:t>{text}</w:t></w:r>"));
            } else {
                out.push_str(&format!(
                    "<w:r><w:rPr>{properties}</w:rPr><w:t>{text}</w:t></w:r>"
                ));
            }
        }
    };
    let mut rest = xml;
    while let Some(start) = rest.find("<w:r>") {
        let Some(end) = rest[start..].find("</w:r>").map(|end| start + end + 6) else {
            break;
        };
        if start > 0 {
            flush(&mut out, &mut previous);
            out.push_str(&rest[..start]);
        }
        let run = &rest[start..end];
        match plain(run) {
            Some((properties, text)) => match previous.as_mut() {
                Some((previous_properties, previous_text)) if previous_properties == properties => {
                    previous_text.push_str(text)
                }
                _ => {
                    flush(&mut out, &mut previous);
                    previous = Some((properties.to_owned(), text.to_owned()));
                }
            },
            None => {
                flush(&mut out, &mut previous);
                out.push_str(run);
            }
        }
        rest = &rest[end..];
    }
    flush(&mut out, &mut previous);
    out.push_str(rest);
    out
}

fn body_xml(document: &WordDocument) -> String {
    let xml = part(document, "word/document.xml");
    let start = xml.find("<w:body>").unwrap();
    let end = xml.find("</w:body>").unwrap();
    xml[start..end].to_owned()
}

fn tracked_replace_keeps_the_note_and_deletes_its_mark(kind: Note) {
    let mut executor = CommandExecutor::new();
    let (mut document, paragraph, gone, later) = tracked_hello_with_notes(kind, &mut executor);
    replace_over_first_mark(&mut document, &mut executor, paragraph);

    for document in [&document, &reload(&document)] {
        let xml = body_xml(document);
        let gone_ref = format!(r#"<{} w:id="{gone}"/>"#, kind.reference());
        let later_ref = format!(r#"<{} w:id="{later}"/>"#, kind.reference());
        assert!(inside_deletion(&xml, &gone_ref), "{xml}");
        assert!(!inside_deletion(&xml, &later_ref), "{xml}");
        assert!(inside_deletion(&xml, "<w:delText>e</w:delText>"), "{xml}");
        assert!(inside_deletion(&xml, "<w:delText>l</w:delText>"), "{xml}");
        assert!(xml.contains("<w:ins "), "{xml}");
        assert!(xml.contains("<w:t>XY</w:t>"), "{xml}");
        assert_eq!(kind.texts(document), ["gone", "later"]);
        let notes = part(document, kind.part());
        assert!(notes.contains(&format!(r#"w:id="{gone}""#)), "{notes}");
        assert_eq!(marks(document, paragraph).len(), 2);
    }
}

#[test]
fn a_tracked_replacement_over_a_footnote_mark_keeps_the_note() {
    tracked_replace_keeps_the_note_and_deletes_its_mark(Note::Foot);
}

#[test]
fn a_tracked_replacement_over_an_endnote_mark_keeps_the_note() {
    tracked_replace_keeps_the_note_and_deletes_its_mark(Note::End);
}

fn accepting_a_tracked_replacement_removes_the_note(kind: Note) {
    let mut executor = CommandExecutor::new();
    let (mut document, paragraph, _, later) = tracked_hello_with_notes(kind, &mut executor);
    replace_over_first_mark(&mut document, &mut executor, paragraph);
    let mut document = reload(&document);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "accept_revisions" }]),
    );
    assert_eq!(text(&document, paragraph), "HXYlo\u{c}");
    assert_eq!(kind.texts(&document), ["later"]);
    let marks = marks(&document, paragraph);
    assert_eq!(marks, [(later.clone(), 4)]);
    let reloaded = reload(&document);
    assert_eq!(kind.texts(&reloaded), ["later"]);
    let xml = body_xml(&reloaded);
    assert!(
        !xml.contains("<w:del ") && !xml.contains("<w:ins "),
        "{xml}"
    );
    assert_eq!(xml.matches(kind.reference()).count(), 1, "{xml}");
}

#[test]
fn accepting_a_tracked_replacement_over_a_footnote_mark_removes_the_note() {
    accepting_a_tracked_replacement_removes_the_note(Note::Foot);
}

#[test]
fn accepting_a_tracked_replacement_over_an_endnote_mark_removes_the_note() {
    accepting_a_tracked_replacement_removes_the_note(Note::End);
}

fn rejecting_or_undoing_restores_the_original(kind: Note, reject: bool) {
    let mut executor = CommandExecutor::new();
    let (mut document, paragraph, _, _) = tracked_hello_with_notes(kind, &mut executor);
    let original = body_xml(&document);
    let original_notes = part(&document, kind.part());
    replace_over_first_mark(&mut document, &mut executor, paragraph);
    let mut document = if reject {
        let mut document = reload(&document);
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "reject_revisions" }]),
        );
        document
    } else {
        let mut selection = None;
        let mut context =
            jade_docx_editor::commands::CommandContext::new(&mut document, &mut selection);
        executor.undo(&mut context).unwrap();
        document
    };
    assert_eq!(text(&document, paragraph), "Hello\u{c}");
    assert_eq!(kind.texts(&document), ["gone", "later"]);
    assert_eq!(marks(&document, paragraph).len(), 2);
    // Rejecting leaves the text split into runs where the edit cut it, the
    // same formatting each side.
    assert_eq!(
        join_text_runs(&body_xml(&document)),
        join_text_runs(&original)
    );
    assert_eq!(part(&document, kind.part()), original_notes);
    document = reload(&document);
    assert_eq!(kind.texts(&document), ["gone", "later"]);
}

#[test]
fn rejecting_a_tracked_replacement_over_a_footnote_mark_restores_it() {
    rejecting_or_undoing_restores_the_original(Note::Foot, true);
}

#[test]
fn rejecting_a_tracked_replacement_over_an_endnote_mark_restores_it() {
    rejecting_or_undoing_restores_the_original(Note::End, true);
}

#[test]
fn undoing_a_tracked_replacement_over_a_footnote_mark_restores_it() {
    rejecting_or_undoing_restores_the_original(Note::Foot, false);
}

#[test]
fn undoing_a_tracked_replacement_over_an_endnote_mark_restores_it() {
    rejecting_or_undoing_restores_the_original(Note::End, false);
}

#[test]
fn a_tracked_deletion_of_a_mark_alone_keeps_the_note() {
    let mut executor = CommandExecutor::new();
    let (mut document, paragraph, gone, _) = tracked_hello_with_notes(Note::Foot, &mut executor);
    let (_, at) = marks(&document, paragraph)[0].clone();
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": paragraph, "start_offset": at,
                 "end_paragraph": paragraph, "end_offset": at + 1, "text": "" }]),
    );
    let xml = body_xml(&document);
    assert!(
        inside_deletion(&xml, &format!(r#"<w:footnoteReference w:id="{gone}"/>"#)),
        "{xml}"
    );
    assert!(!xml.contains("<w:delText>"), "{xml}");
    assert_eq!(Note::Foot.texts(&document), ["gone", "later"]);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "accept_revisions" }]),
    );
    assert_eq!(text(&document, paragraph), "Hello\u{c}");
    assert_eq!(Note::Foot.texts(&document), ["later"]);
}

/// `document` saved, with `word/document.xml` rewritten by `edit`, and
/// opened again.
fn with_document_xml(document: &WordDocument, edit: impl Fn(String) -> String) -> WordDocument {
    with_part_xml(document, "word/document.xml", edit)
}

/// `document` saved, with part `name` rewritten by `edit`, and opened again.
fn with_part_xml(
    document: &WordDocument,
    name: &str,
    edit: impl Fn(String) -> String,
) -> WordDocument {
    use std::io::Write;
    let exported = document.export_docx().unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(exported)).unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).unwrap();
        let file_name = file.name().unwrap().to_string();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        if file_name == name {
            bytes = edit(String::from_utf8(bytes).unwrap()).into_bytes();
        }
        out.start_file(file_name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&bytes).unwrap();
    }
    load_bytes(&out.finish().unwrap().into_inner())
}

/// The body paragraph whose text starts with `start`.
fn paragraph_of(document: &WordDocument, start: &str) -> usize {
    (0..document.paragraph_count())
        .find(|&index| {
            document.is_body_paragraph_surface(index) && text(document, index).starts_with(start)
        })
        .unwrap()
}

/// The run `insert_footnote` writes for a mark of note `id`.
fn footnote_mark_run(id: &str) -> String {
    format!(
        r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#
    )
}

fn start_tracking(document: &mut WordDocument, executor: &mut CommandExecutor, author: &str) {
    apply(
        document,
        executor,
        json!([{ "type": "start_change_tracking", "author": author }]),
    );
}

#[test]
fn accepting_a_deleted_mark_of_a_missing_note_succeeds() {
    let mut executor = CommandExecutor::new();
    let (document, _, _, _) = tracked_hello_with_notes(Note::Foot, &mut executor);
    let mut document = with_document_xml(&document, |xml| {
        xml.replace(
            "<w:t>World</w:t></w:r>",
            r#"<w:t>World</w:t></w:r><w:del w:id="90" w:author="B"><w:r><w:footnoteReference w:id="99"/></w:r></w:del>"#,
        )
    });
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "accept_revisions" }]),
    );
    assert!(!body_xml(&document).contains(r#"w:id="99""#));
    assert_eq!(Note::Foot.texts(&document), ["gone", "later"]);
}

#[test]
fn accepting_two_deleted_marks_of_one_note_deletes_it_once() {
    let mut executor = CommandExecutor::new();
    let (document, paragraph, gone, _) = tracked_hello_with_notes(Note::Foot, &mut executor);
    let run = footnote_mark_run(&gone);
    let mut document = with_document_xml(&document, |xml| {
        xml.replace(
            &run,
            &format!(r#"<w:del w:id="91" w:author="B">{run}</w:del>"#),
        )
        .replace(
            "<w:t>World</w:t></w:r>",
            &format!(r#"<w:t>World</w:t></w:r><w:del w:id="92" w:author="B">{run}</w:del>"#),
        )
    });
    let world = paragraph_of(&document, "World");
    assert_eq!(marks(&document, world).len(), 1);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "accept_revisions" }]),
    );
    assert_eq!(Note::Foot.texts(&document), ["later"]);
    assert_eq!(marks(&document, paragraph).len(), 1);
    assert!(marks(&document, paragraph_of(&document, "World")).is_empty());
    assert_eq!(Note::Foot.texts(&reload(&document)), ["later"]);
}

/// A note marked twice (as a tracked move leaves it): deleting the second
/// mark marks that one deleted, whether or not the first is deleted.
fn deleting_the_second_mark_of_a_note_marks_that_one(first_deleted: bool) {
    let mut executor = CommandExecutor::new();
    let (document, _, gone, _) = tracked_hello_with_notes(Note::Foot, &mut executor);
    let run = footnote_mark_run(&gone);
    let mut document = with_document_xml(&document, |xml| {
        let xml = xml.replace(
            "<w:t>World</w:t></w:r>",
            &format!("<w:t>World</w:t></w:r>{run}"),
        );
        if first_deleted {
            xml.replacen(
                &run,
                &format!(r#"<w:del w:id="93" w:author="B">{run}</w:del>"#),
                1,
            )
        } else {
            xml
        }
    });
    start_tracking(&mut document, &mut executor, "A");
    let second = paragraph_of(&document, "World");
    let (_, at) = marks(&document, second)[0].clone();
    assert_eq!(at, 5);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": second, "start_offset": at,
                 "end_paragraph": second, "end_offset": at + 1, "text": "" }]),
    );
    let xml = body_xml(&document);
    let world = xml.find("World").unwrap();
    assert!(inside_deletion(&xml[world..], &run), "{xml}");
    assert_eq!(inside_deletion(&xml[..world], &run), first_deleted, "{xml}");
    assert_eq!(Note::Foot.texts(&document), ["gone", "later"]);
}

#[test]
fn deleting_the_second_mark_of_a_note_leaves_the_first_alone() {
    deleting_the_second_mark_of_a_note_marks_that_one(false);
}

#[test]
fn deleting_the_second_mark_of_a_note_whose_first_is_deleted() {
    deleting_the_second_mark_of_a_note_marks_that_one(true);
}

fn tracked_delete_key_over_a_mark(kind: Note, forward: bool) {
    let mut executor = CommandExecutor::new();
    let (mut document, paragraph, gone, later) = tracked_hello_with_notes(kind, &mut executor);
    let original = body_xml(&document);
    let original_notes = part(&document, kind.part());
    let (_, at) = marks(&document, paragraph)[0].clone();
    let (offset, direction) = if forward {
        (at, "forward")
    } else {
        (at + 1, "backward")
    };
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "delete_text", "paragraph": paragraph, "offset": offset,
                 "direction": direction, "count": 1 }]),
    );
    let xml = body_xml(&document);
    let gone_ref = format!(r#"<{} w:id="{gone}"/>"#, kind.reference());
    assert!(inside_deletion(&xml, &gone_ref), "{xml}");
    assert!(!xml.contains("<w:delText>"), "{xml}");
    assert_eq!(text(&document, paragraph), "Hello\u{c}");
    assert_eq!(kind.texts(&document), ["gone", "later"]);

    let mut rejected = reload(&document);
    apply(
        &mut rejected,
        &mut executor,
        json!([{ "type": "reject_revisions" }]),
    );
    assert_eq!(
        join_text_runs(&body_xml(&rejected)),
        join_text_runs(&original)
    );
    assert_eq!(part(&rejected, kind.part()), original_notes);

    let mut accepted = reload(&document);
    apply(
        &mut accepted,
        &mut executor,
        json!([{ "type": "accept_revisions" }]),
    );
    assert_eq!(kind.texts(&accepted), ["later"]);
    assert_eq!(marks(&accepted, paragraph), [(later, 4)]);
}

#[test]
fn a_tracked_backspace_over_a_footnote_mark_keeps_the_note() {
    tracked_delete_key_over_a_mark(Note::Foot, false);
}

#[test]
fn a_tracked_delete_over_a_footnote_mark_keeps_the_note() {
    tracked_delete_key_over_a_mark(Note::Foot, true);
}

#[test]
fn a_tracked_backspace_over_an_endnote_mark_keeps_the_note() {
    tracked_delete_key_over_a_mark(Note::End, false);
}

#[test]
fn a_tracked_delete_over_an_endnote_mark_keeps_the_note() {
    tracked_delete_key_over_a_mark(Note::End, true);
}

/// The mark of note "gone" as a tracked insertion by `author`, change
/// tracking on for author A.
fn hello_with_inserted_mark(
    executor: &mut CommandExecutor,
    author: &str,
) -> (WordDocument, usize, String) {
    let (document, paragraph, gone, _) = tracked_hello_with_notes(Note::Foot, executor);
    let run = footnote_mark_run(&gone);
    let mut document = with_document_xml(&document, |xml| {
        xml.replace(
            &run,
            &format!(r#"<w:ins w:id="94" w:author="{author}">{run}</w:ins>"#),
        )
    });
    start_tracking(&mut document, executor, "A");
    (document, paragraph, gone)
}

#[test]
fn deleting_an_own_inserted_mark_deletes_the_note_outright() {
    let mut executor = CommandExecutor::new();
    let (mut document, paragraph, gone) = hello_with_inserted_mark(&mut executor, "A");
    let (_, at) = marks(&document, paragraph)[0].clone();
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": paragraph, "start_offset": at,
                 "end_paragraph": paragraph, "end_offset": at + 1, "text": "" }]),
    );
    let xml = body_xml(&document);
    assert!(!xml.contains(&format!(r#"w:id="{gone}""#)), "{xml}");
    assert!(
        !xml.contains("<w:del ") && !xml.contains("<w:ins "),
        "{xml}"
    );
    assert_eq!(Note::Foot.texts(&document), ["later"]);
    assert_eq!(Note::Foot.texts(&reload(&document)), ["later"]);
}

#[test]
fn deleting_another_authors_inserted_mark_marks_it_deleted() {
    let mut executor = CommandExecutor::new();
    let (mut document, paragraph, gone) = hello_with_inserted_mark(&mut executor, "B");
    let (_, at) = marks(&document, paragraph)[0].clone();
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": paragraph, "start_offset": at,
                 "end_paragraph": paragraph, "end_offset": at + 1, "text": "" }]),
    );
    let xml = body_xml(&document);
    assert!(
        inside_deletion(&xml, &format!(r#"w:id="{gone}"/>"#)),
        "{xml}"
    );
    assert_eq!(Note::Foot.texts(&document), ["gone", "later"]);
    // Rejected, the deletion goes and then B's insertion, mark and note.
    let mut rejected = reload(&document);
    apply(
        &mut rejected,
        &mut executor,
        json!([{ "type": "reject_revisions" }]),
    );
    assert_eq!(Note::Foot.texts(&rejected), ["later"]);
}

#[test]
fn accepting_a_mark_deletion_by_id_removes_the_note_and_undo_restores_it() {
    let mut executor = CommandExecutor::new();
    let (mut document, paragraph, gone, _) = tracked_hello_with_notes(Note::Foot, &mut executor);
    replace_over_first_mark(&mut document, &mut executor, paragraph);
    // Opened again, the ids are the ones the file and the revisions list give.
    let mut document = reload(&document);
    let xml = body_xml(&document);
    let gone_ref = format!(r#"<w:footnoteReference w:id="{gone}"/>"#);
    let before = &xml[..xml.find(&gone_ref).unwrap()];
    let del = &before[before.rfind("<w:del w:id=\"").unwrap() + 13..];
    let id = &del[..del.find('"').unwrap()];
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "accept_revisions", "revision_id": id }]),
    );
    assert_eq!(Note::Foot.texts(&document), ["later"]);
    let xml_after = body_xml(&document);
    assert!(!xml_after.contains(&gone_ref), "{xml_after}");
    assert!(xml_after.contains("<w:ins "), "{xml_after}");

    let mut selection = None;
    let mut context =
        jade_docx_editor::commands::CommandContext::new(&mut document, &mut selection);
    executor.undo(&mut context).unwrap();
    assert_eq!(Note::Foot.texts(&document), ["gone", "later"]);
    assert_eq!(body_xml(&document), xml);
}

/// Whether a notes part holds anything a tracked change wrote.
fn tracks_changes(xml: &str) -> bool {
    ["<w:del ", "<w:ins ", "<w:delText"]
        .iter()
        .any(|tag| xml.contains(tag))
}

/// The `w:id` of each `w:ins` and `w:del` in `xml`, in order.
fn revision_ids(xml: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for tag in ["<w:ins ", "<w:del "] {
        let mut rest = xml;
        while let Some(at) = rest.find(tag) {
            rest = &rest[at + tag.len()..];
            let element = &rest[..rest.find('>').unwrap()];
            if let Some(id) = element.find(r#"w:id=""#) {
                let id = &element[id + 6..];
                ids.push(id[..id.find('"').unwrap()].to_owned());
            }
        }
    }
    ids
}

/// Every tracked change in the body and the notes part has an id of its own.
fn assert_revision_ids_distinct(document: &WordDocument, kind: Note) {
    let mut ids = revision_ids(&part(document, "word/document.xml"));
    ids.extend(revision_ids(&part(document, kind.part())));
    let mut distinct = ids.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), ids.len(), "{ids:?}");
}

fn undo(document: &mut WordDocument, executor: &mut CommandExecutor) {
    let mut selection = None;
    let mut context = jade_docx_editor::commands::CommandContext::new(document, &mut selection);
    assert!(executor.undo(&mut context).unwrap());
}

fn redo(document: &mut WordDocument, executor: &mut CommandExecutor) {
    let mut selection = None;
    let mut context = jade_docx_editor::commands::CommandContext::new(document, &mut selection);
    assert!(executor.redo(&mut context).unwrap());
}

/// The id of the `w:ins` that holds `needle` in `xml`.
fn insertion_id_of(xml: &str, needle: &str) -> String {
    let before = &xml[..xml
        .find(needle)
        .unwrap_or_else(|| panic!("{needle}: {xml}"))];
    let open = &before[before.rfind("<w:ins ").unwrap()..];
    assert!(
        !open.contains("</w:ins>"),
        "{needle} is not inserted: {xml}"
    );
    let id = &open[open.find(r#"w:id=""#).unwrap() + 6..];
    id[..id.find('"').unwrap()].to_owned()
}

fn a_tracked_replacement_across_paragraphs_leaves_notes_outside_it(kind: Note) {
    let mut executor = CommandExecutor::new();
    let (mut document, hello, _, _) = tracked_hello_with_notes(kind, &mut executor);
    let original_notes = part(&document, kind.part());
    let world = paragraph_of(&document, "World");
    // From after both marks in "Hello" to inside "World": the footnotes'
    // paragraphs are listed between the two.
    let (_, last) = marks(&document, hello)[1].clone();
    // The second endnote is numbered "ii".
    let behind = last + if matches!(kind, Note::Foot) { 1 } else { 2 };
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": hello, "start_offset": behind,
                 "end_paragraph": world, "end_offset": 2, "text": "X" }]),
    );
    for document in [&document, &reload(&document)] {
        let notes = part(document, kind.part());
        assert!(!tracks_changes(&notes), "{notes}");
        assert_eq!(kind.texts(document), ["gone", "later"]);
        // The runs, after the deleted paragraph mark's properties.
        let xml = body_xml(document);
        let xml = &xml[xml.find("</w:pPr>").unwrap()..];
        for mark in marks(document, hello) {
            let reference = format!(r#"<{} w:id="{}"/>"#, kind.reference(), mark.0);
            assert!(!inside_deletion(xml, &reference), "{xml}");
        }
        assert!(inside_deletion(xml, "<w:delText>o</w:delText>"), "{xml}");
        assert!(inside_deletion(xml, "<w:delText>Wo</w:delText>"), "{xml}");
        assert!(xml.contains("<w:t>X</w:t>"), "{xml}");
    }
    assert_eq!(part(&document, kind.part()), original_notes);

    // Undone, the paragraphs are as they were; redone, the edit is back with
    // the notes still untouched.
    let replaced = body_xml(&document);
    undo(&mut document, &mut executor);
    assert!(!tracks_changes(&body_xml(&document)));
    assert!(text(&document, world).starts_with("World"));
    redo(&mut document, &mut executor);
    assert_eq!(body_xml(&document), replaced);
    assert_eq!(part(&document, kind.part()), original_notes);

    let mut rejected = reload(&document);
    apply(
        &mut rejected,
        &mut executor,
        json!([{ "type": "reject_revisions" }]),
    );
    assert_eq!(kind.texts(&rejected), ["gone", "later"]);
    assert!(text(&rejected, paragraph_of(&rejected, "World")).starts_with("World"));

    let mut accepted = reload(&document);
    apply(
        &mut accepted,
        &mut executor,
        json!([{ "type": "accept_revisions" }]),
    );
    assert_eq!(kind.texts(&accepted), ["gone", "later"]);
    let joined = body_paragraph(&accepted);
    assert!(
        text(&accepted, joined).starts_with("HellXrld"),
        "{}",
        text(&accepted, joined)
    );
    assert_eq!(marks(&accepted, joined).len(), 2);
}

#[test]
fn a_tracked_replacement_across_paragraphs_leaves_footnotes_outside_it() {
    a_tracked_replacement_across_paragraphs_leaves_notes_outside_it(Note::Foot);
}

/// A guard: endnote paragraphs are listed after the body, not between the
/// paragraphs that reference them, so this held before #1116 was fixed.
#[test]
fn a_tracked_replacement_across_paragraphs_leaves_endnotes_outside_it() {
    a_tracked_replacement_across_paragraphs_leaves_notes_outside_it(Note::End);
}

#[test]
fn a_tracked_replacement_across_paragraphs_marks_a_note_inside_it() {
    let mut executor = CommandExecutor::new();
    let (mut document, hello, gone, later) = tracked_hello_with_notes(Note::Foot, &mut executor);
    let world = paragraph_of(&document, "World");
    // From between the marks to inside "World": only "later" is selected.
    let (_, first) = marks(&document, hello)[0].clone();
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": hello, "start_offset": first + 1,
                 "end_paragraph": world, "end_offset": 2, "text": "X" }]),
    );
    let xml = body_xml(&document);
    let xml = &xml[xml.find("</w:pPr>").unwrap()..];
    assert!(
        !inside_deletion(xml, &format!(r#"<w:footnoteReference w:id="{gone}"/>"#)),
        "{xml}"
    );
    assert!(
        inside_deletion(xml, &format!(r#"<w:footnoteReference w:id="{later}"/>"#)),
        "{xml}"
    );
    let notes = part(&document, Note::Foot.part());
    assert!(!tracks_changes(&notes), "{notes}");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "accept_revisions" }]),
    );
    assert_eq!(Note::Foot.texts(&document), ["gone"]);
}

#[test]
fn a_tracked_replacement_across_three_paragraphs_marks_only_the_middle_note() {
    let mut executor = CommandExecutor::new();
    let mut document = hello();
    let hello = body_paragraph(&document);
    let world = paragraph_of(&document, "World");
    // "Hello" with note "before", "Wor" with note "middle", then "ld".
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_paragraph_break", "paragraph": world, "offset": 3 }]),
    );
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_footnote", "paragraph": hello, "offset": 2, "text": "before" }]),
    );
    let middle = paragraph_of(&document, "Wor");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_footnote", "paragraph": middle, "offset": 1, "text": "middle" }]),
    );
    start_tracking(&mut document, &mut executor, "A");
    let middle = paragraph_of(&document, "W");
    let last = paragraph_of(&document, "ld");
    let (before, at) = marks(&document, hello)[0].clone();
    let (inside, _) = marks(&document, middle)[0].clone();
    let original_notes = part(&document, Note::Foot.part());
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": hello, "start_offset": at + 1,
                 "end_paragraph": last, "end_offset": 1, "text": "X" }]),
    );
    for document in [&document, &reload(&document)] {
        let notes = part(document, Note::Foot.part());
        assert!(!tracks_changes(&notes), "{notes}");
        assert_eq!(Note::Foot.texts(document), ["before", "middle"]);
        let xml = body_xml(document);
        let xml = &xml[xml.find("</w:pPr>").unwrap()..];
        let reference = |id: &str| format!(r#"<w:footnoteReference w:id="{id}"/>"#);
        assert!(!inside_deletion(xml, &reference(&before)), "{xml}");
        assert!(inside_deletion(xml, &reference(&inside)), "{xml}");
        assert!(inside_deletion(xml, "<w:delText>W</w:delText>"), "{xml}");
        assert!(inside_deletion(xml, "<w:delText>l</w:delText>"), "{xml}");
    }
    let replaced = body_xml(&document);
    undo(&mut document, &mut executor);
    assert!(!tracks_changes(&body_xml(&document)));
    assert_eq!(part(&document, Note::Foot.part()), original_notes);
    redo(&mut document, &mut executor);
    assert_eq!(body_xml(&document), replaced);

    let mut accepted = reload(&document);
    apply(
        &mut accepted,
        &mut executor,
        json!([{ "type": "accept_revisions" }]),
    );
    assert_eq!(Note::Foot.texts(&accepted), ["before"]);
    assert!(
        text(&accepted, hello).starts_with("HeXd"),
        "{}",
        text(&accepted, hello)
    );
}

fn a_tracked_note_insertion_is_an_insertion(kind: Note) {
    let mut executor = CommandExecutor::new();
    let mut document = hello();
    let paragraph = body_paragraph(&document);
    let original = text(&document, paragraph);
    start_tracking(&mut document, &mut executor, "A");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": kind.insert(), "paragraph": paragraph, "offset": 2, "text": "new" }]),
    );
    let (id, _) = marks(&document, paragraph)[0].clone();
    for document in [&document, &reload(&document)] {
        let xml = body_xml(document);
        let reference = format!(r#"<{} w:id="{id}"/>"#, kind.reference());
        let at = xml.find(&reference).unwrap_or_else(|| panic!("{xml}"));
        let before = &xml[..at];
        let open = before.rfind("<w:ins ").expect("the mark is inserted");
        assert!(!before[open..].contains("</w:ins>"), "{xml}");
        assert!(before[open..].contains(r#"w:author="A""#), "{xml}");
        // The note's number and text are inserted too.
        let notes = part(document, kind.part());
        let note = &notes[notes.find(&format!(r#"w:id="{id}""#)).unwrap()..];
        let note = &note[..note
            .find("</w:footnote>")
            .or(note.find("</w:endnote>"))
            .unwrap()];
        assert!(note.contains("<w:ins "), "{note}");
        let text = note.find("<w:t>new</w:t>").expect("the note's text");
        assert!(
            note[..text].rfind("<w:ins ") > note[..text].rfind("</w:ins>"),
            "{note}"
        );
        assert_eq!(kind.texts(document), ["new"]);
        assert_revision_ids_distinct(document, kind);
    }

    // Undone, no note; redone, the same tracked insertion.
    let inserted = body_xml(&document);
    let inserted_notes = part(&document, kind.part());
    undo(&mut document, &mut executor);
    assert!(kind.texts(&document).is_empty());
    assert!(marks(&document, paragraph).is_empty());
    redo(&mut document, &mut executor);
    assert_eq!(body_xml(&document), inserted);
    assert_eq!(part(&document, kind.part()), inserted_notes);

    // Rejecting the mark's insertion alone takes the note with it.
    let mut mark_rejected = reload(&document);
    let mark_id = insertion_id_of(
        &body_xml(&mark_rejected),
        &format!(r#"<{} w:id="{id}"/>"#, kind.reference()),
    );
    apply(
        &mut mark_rejected,
        &mut executor,
        json!([{ "type": "reject_revisions", "revision_id": mark_id }]),
    );
    assert!(kind.texts(&mark_rejected).is_empty());
    assert!(marks(&mark_rejected, paragraph).is_empty());
    assert!(kind.texts(&reload(&mark_rejected)).is_empty());

    let mut accepted = reload(&document);
    apply(
        &mut accepted,
        &mut executor,
        json!([{ "type": "accept_revisions" }]),
    );
    assert_eq!(kind.texts(&accepted), ["new"]);
    assert_eq!(marks(&accepted, paragraph).len(), 1);
    let accepted = reload(&accepted);
    assert!(!tracks_changes(&body_xml(&accepted)));
    assert!(!tracks_changes(&part(&accepted, kind.part())));
    assert_eq!(kind.texts(&accepted), ["new"]);

    let mut rejected = reload(&document);
    apply(
        &mut rejected,
        &mut executor,
        json!([{ "type": "reject_revisions" }]),
    );
    assert!(kind.texts(&rejected).is_empty());
    assert!(marks(&rejected, paragraph).is_empty());
    let rejected = reload(&rejected);
    assert!(kind.texts(&rejected).is_empty());
    // The text is back as it was, split where the mark went.
    assert_eq!(text(&rejected, paragraph), original);
    let xml = body_xml(&rejected);
    assert!(
        !tracks_changes(&xml) && !xml.contains(kind.reference()),
        "{xml}"
    );
}

#[test]
fn a_tracked_footnote_insertion_is_an_insertion() {
    a_tracked_note_insertion_is_an_insertion(Note::Foot);
}

#[test]
fn a_tracked_endnote_insertion_is_an_insertion() {
    a_tracked_note_insertion_is_an_insertion(Note::End);
}

#[test]
fn deleting_a_footnote_just_inserted_tracked_removes_it_outright() {
    let mut executor = CommandExecutor::new();
    let mut document = hello();
    let paragraph = body_paragraph(&document);
    start_tracking(&mut document, &mut executor, "A");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_footnote", "paragraph": paragraph, "offset": 2, "text": "new" }]),
    );
    let (_, at) = marks(&document, paragraph)[0].clone();
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": paragraph, "start_offset": at,
                 "end_paragraph": paragraph, "end_offset": at + 1, "text": "" }]),
    );
    assert!(Note::Foot.texts(&document).is_empty());
    assert!(marks(&document, paragraph).is_empty());
    assert!(!tracks_changes(&body_xml(&document)));
}

/// The note's insertions and later typing never share an id, so rejecting
/// one typed insertion leaves the note and the other typing alone.
#[test]
fn rejecting_typing_after_a_tracked_footnote_leaves_the_footnote() {
    let mut executor = CommandExecutor::new();
    let mut document = hello();
    let hello = body_paragraph(&document);
    let world = paragraph_of(&document, "World");
    start_tracking(&mut document, &mut executor, "A");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_footnote", "paragraph": hello, "offset": 2, "text": "new" }]),
    );
    let world = paragraph_of(&document, "World").max(world);
    for (paragraph, offset, text) in [(hello, 0, "Z"), (world, 0, "Q"), (world, 6, "R")] {
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "insert_text", "paragraph": paragraph, "offset": offset, "text": text }]),
        );
    }
    assert_revision_ids_distinct(&document, Note::Foot);
    for mut document in [document.clone(), reload(&document)] {
        assert_revision_ids_distinct(&document, Note::Foot);
        let q = insertion_id_of(&body_xml(&document), "<w:t>Q</w:t>");
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "reject_revisions", "revision_id": q }]),
        );
        for document in [&document, &reload(&document)] {
            assert_eq!(Note::Foot.texts(document), ["new"]);
            assert_eq!(marks(document, hello).len(), 1);
            let xml = body_xml(document);
            assert!(!xml.contains("<w:t>Q</w:t>"), "{xml}");
            assert!(xml.contains("<w:t>Z</w:t>"), "{xml}");
            assert!(xml.contains("<w:t>R</w:t>"), "{xml}");
        }
    }
}

/// "Before", a 1x2 table with cells "aaaa" and "bbbb", and "After", with
/// footnote "bodynote" after "B" and footnote "cellnote" after the first "a":
/// the document and the paragraphs of "Before" and the two cells.
fn table_with_footnotes(executor: &mut CommandExecutor) -> (WordDocument, usize, usize, usize) {
    let cell = |text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
        )
    };
    let body = format!(
        r#"<w:body><w:p><w:r><w:t>Before</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblW w:w="8000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl><w:p><w:r><w:t>After</w:t></w:r></w:p><w:sectPr>"#,
        cell("aaaa"),
        cell("bbbb"),
    );
    let mut document = with_document_xml(&hello(), |xml| {
        let start = xml.find("<w:body>").unwrap();
        let end = xml.find("<w:sectPr>").unwrap();
        format!(
            "{}{body}{}",
            &xml[..start],
            &xml[end + "<w:sectPr>".len()..]
        )
    });
    let before = paragraph_of(&document, "Before");
    apply(
        &mut document,
        executor,
        json!([{ "type": "insert_footnote", "paragraph": before, "offset": 1, "text": "bodynote" }]),
    );
    let first = paragraph_of(&document, "aaaa");
    apply(
        &mut document,
        executor,
        json!([{ "type": "insert_footnote", "paragraph": first, "offset": 1, "text": "cellnote" }]),
    );
    let before = paragraph_of(&document, "Before");
    let first = paragraph_of(&document, "aaaa");
    let second = paragraph_of(&document, "bbbb");
    assert!(!document.paragraphs_share_a_container(first, second));
    assert_eq!(marks(&document, first).len(), 1);
    // The note's paragraphs are listed between the two cells.
    assert!(second > first + 1, "{first} {second}");
    assert_eq!(Note::Foot.texts(&document), ["bodynote", "cellnote"]);
    (document, before, first, second)
}

fn replace_range(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    (start_paragraph, start_offset): (usize, usize),
    (end_paragraph, end_offset): (usize, usize),
    text: &str,
) {
    apply(
        document,
        executor,
        json!([{ "type": "replace_range", "start_paragraph": start_paragraph,
                 "start_offset": start_offset, "end_paragraph": end_paragraph,
                 "end_offset": end_offset, "text": text }]),
    );
}

/// The body text of `document` with each paragraph on a line of its own.
fn body_texts(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .filter(|&index| document.is_body_paragraph_surface(index))
        .map(|index| text(document, index))
        .collect()
}

fn footnote_reference(id: &str) -> String {
    format!(r#"<w:footnoteReference w:id="{id}"/>"#)
}

/// A body selection ending in a cell before its footnote mark keeps both
/// notes intact, with or without tracking.
fn a_range_into_a_cell_leaves_notes_outside_it(tracked: bool) {
    let mut executor = CommandExecutor::new();
    let (mut document, before, first, _) = table_with_footnotes(&mut executor);
    if tracked {
        start_tracking(&mut document, &mut executor, "A");
    }
    let original_notes = part(&document, Note::Foot.part());
    let original_body = body_xml(&document);
    let ids: Vec<String> = [before, first]
        .into_iter()
        .map(|paragraph| marks(&document, paragraph)[0].0.clone())
        .collect();
    replace_range(&mut document, &mut executor, (before, 3), (first, 1), "X");
    let expected = ["BeX", "aaa", "bbbb", "After"];

    for document in [&document, &reload(&document)] {
        assert_eq!(part(document, Note::Foot.part()), original_notes);
        assert_eq!(Note::Foot.texts(document), ["bodynote", "cellnote"]);
        let xml = body_xml(document);
        for id in &ids {
            assert!(xml.contains(&footnote_reference(id)), "{xml}");
            assert!(!inside_deletion(&xml, &footnote_reference(id)), "{xml}");
        }
        if tracked {
            assert_revision_ids_distinct(document, Note::Foot);
            assert!(xml.contains("<w:delText>"), "{xml}");
        } else {
            assert!(!tracks_changes(&xml), "{xml}");
            assert_eq!(&body_texts(document)[..4], expected);
        }
    }
    if tracked {
        let mut accepted = reload(&document);
        apply(
            &mut accepted,
            &mut CommandExecutor::new(),
            json!([{ "type": "accept_revisions" }]),
        );
        assert_eq!(Note::Foot.texts(&accepted), ["bodynote", "cellnote"]);
        assert_eq!(&body_texts(&accepted)[..4], expected);
    }

    let replaced = body_xml(&document);
    undo(&mut document, &mut executor);
    assert_eq!(body_xml(&document), original_body);
    assert_eq!(part(&document, Note::Foot.part()), original_notes);
    redo(&mut document, &mut executor);
    assert_eq!(body_xml(&document), replaced);
    assert_eq!(part(&document, Note::Foot.part()), original_notes);
}

#[test]
fn replacing_from_the_body_into_a_cell_leaves_footnotes_outside_the_range() {
    a_range_into_a_cell_leaves_notes_outside_it(false);
}

#[test]
fn a_tracked_replacement_from_the_body_into_a_cell_leaves_footnotes_outside_the_range() {
    a_range_into_a_cell_leaves_notes_outside_it(true);
}

/// A selection between cells takes the whole cells, including their note
/// marks on either side of the first endpoint.
fn a_range_from_cell_to_cell_takes_the_notes_in_the_rectangle(tracked: bool, start_offset: usize) {
    let mut executor = CommandExecutor::new();
    let (mut document, before, first, second) = table_with_footnotes(&mut executor);
    if tracked {
        start_tracking(&mut document, &mut executor, "A");
    }
    let original_notes = part(&document, Note::Foot.part());
    let original_body = body_xml(&document);
    let body_note = marks(&document, before)[0].0.clone();
    let cell_note = marks(&document, first)[0].0.clone();
    replace_range(
        &mut document,
        &mut executor,
        (first, start_offset),
        (second, 2),
        "X",
    );

    for document in [&document, &reload(&document)] {
        let xml = body_xml(document);
        assert!(xml.contains(&footnote_reference(&body_note)), "{xml}");
        assert!(
            !inside_deletion(&xml, &footnote_reference(&body_note)),
            "{xml}"
        );
        let notes = part(document, Note::Foot.part());
        assert!(!tracks_changes(&notes), "{notes}");
        if tracked {
            assert_revision_ids_distinct(document, Note::Foot);
            assert!(
                inside_deletion(&xml, &footnote_reference(&cell_note)),
                "{xml}"
            );
            assert_eq!(Note::Foot.texts(document), ["bodynote", "cellnote"]);
        } else {
            assert!(!xml.contains(&footnote_reference(&cell_note)), "{xml}");
            assert!(!notes.contains("cellnote"), "{notes}");
            assert_eq!(Note::Foot.texts(document), ["bodynote"]);
            assert_eq!(&body_texts(document)[..4], ["Before", "X", "", "After"]);
        }
    }
    if tracked {
        let mut accepted = reload(&document);
        apply(
            &mut accepted,
            &mut CommandExecutor::new(),
            json!([{ "type": "accept_revisions" }]),
        );
        assert_eq!(Note::Foot.texts(&accepted), ["bodynote"]);
        assert_eq!(&body_texts(&accepted)[..4], ["Before", "X", "", "After"]);

        let mut rejected = reload(&document);
        apply(
            &mut rejected,
            &mut CommandExecutor::new(),
            json!([{ "type": "reject_revisions" }]),
        );
        assert_eq!(Note::Foot.texts(&rejected), ["bodynote", "cellnote"]);
        assert_eq!(
            &body_texts(&rejected)[..4],
            ["Before", "aaaa", "bbbb", "After"]
        );
    }

    let replaced = body_xml(&document);
    let replaced_notes = part(&document, Note::Foot.part());
    undo(&mut document, &mut executor);
    assert_eq!(body_xml(&document), original_body);
    assert_eq!(part(&document, Note::Foot.part()), original_notes);
    redo(&mut document, &mut executor);
    assert_eq!(body_xml(&document), replaced);
    assert_eq!(part(&document, Note::Foot.part()), replaced_notes);
}

#[test]
fn replacing_from_cell_to_cell_over_a_footnote_mark_deletes_the_note() {
    a_range_from_cell_to_cell_takes_the_notes_in_the_rectangle(false, 1);
}

#[test]
fn a_tracked_replacement_from_cell_to_cell_over_a_footnote_mark_marks_it_deleted() {
    a_range_from_cell_to_cell_takes_the_notes_in_the_rectangle(true, 1);
}

#[test]
fn replacing_from_cell_to_cell_after_a_mark_still_deletes_the_note_in_the_cell() {
    a_range_from_cell_to_cell_takes_the_notes_in_the_rectangle(false, 3);
}

#[test]
fn a_tracked_replacement_after_a_mark_still_tracks_the_note_deletion_in_the_cell() {
    a_range_from_cell_to_cell_takes_the_notes_in_the_rectangle(true, 3);
}

fn try_apply(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    commands: Value,
) -> Result<(), String> {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(document, executor, None, &request)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Whether `needle` is written inside a `w:ins` of `xml`.
fn inside_insertion(xml: &str, needle: &str) -> bool {
    let at = xml
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} missing: {xml}"));
    let before = &xml[..at];
    before
        .rfind("<w:ins ")
        .is_some_and(|open| !before[open..].contains("</w:ins>"))
}

impl Note {
    /// The note's own number, as its first run writes it.
    fn own_number(self) -> &'static str {
        match self {
            Note::Foot => "<w:footnoteRef/>",
            Note::End => "<w:endnoteRef/>",
        }
    }
}

/// The first paragraph of a note whose text holds `needle`.
fn note_paragraph(document: &WordDocument, needle: &str) -> usize {
    (0..document.paragraph_count())
        .find(|&index| {
            !document.is_body_paragraph_surface(index) && text(document, index).contains(needle)
        })
        .unwrap_or_else(|| panic!("no note paragraph holds {needle}"))
}

/// Typing at the start of a note with change tracking on: the typed text is
/// an insertion of its own, the note's number stays outside it, and
/// rejecting the typing leaves the number (#1132).
fn typing_at_the_start_of_a_note_leaves_its_number_alone(kind: Note) {
    let mut executor = CommandExecutor::new();
    let mut document = hello();
    let paragraph = body_paragraph(&document);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": kind.insert(), "paragraph": paragraph, "offset": 2, "text": "note" }]),
    );
    start_tracking(&mut document, &mut executor, "A");
    let original_notes = part(&document, kind.part());
    let note = note_paragraph(&document, "note");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_text", "paragraph": note, "offset": 0, "text": "Z" }]),
    );
    for document in [&document, &reload(&document)] {
        let notes = part(document, kind.part());
        assert!(!inside_insertion(&notes, kind.own_number()), "{notes}");
        assert!(inside_insertion(&notes, "<w:t>Z</w:t>"), "{notes}");
        // The number comes first, then the typed text.
        assert!(
            notes.find(kind.own_number()) < notes.find("<w:t>Z</w:t>"),
            "{notes}"
        );
        assert_revision_ids_distinct(document, kind);
    }

    let typed = part(&document, kind.part());
    undo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), original_notes);
    redo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), typed);

    let mut rejected = reload(&document);
    apply(
        &mut rejected,
        &mut CommandExecutor::new(),
        json!([{ "type": "reject_revisions" }]),
    );
    for rejected in [&rejected, &reload(&rejected)] {
        let notes = part(rejected, kind.part());
        assert!(notes.contains(kind.own_number()), "{notes}");
        assert!(!tracks_changes(&notes), "{notes}");
        assert!(!notes.contains("<w:t>Z</w:t>"), "{notes}");
        assert_eq!(kind.texts(rejected), kind.texts(&reload(&hello_with(kind))));
    }

    let mut accepted = reload(&document);
    apply(
        &mut accepted,
        &mut CommandExecutor::new(),
        json!([{ "type": "accept_revisions" }]),
    );
    let notes = part(&accepted, kind.part());
    assert!(notes.contains(kind.own_number()), "{notes}");
    assert!(notes.contains("<w:t>Z</w:t>"), "{notes}");
    assert!(!tracks_changes(&notes), "{notes}");
}

/// "Hello" with a note "note" after "He", change tracking off.
fn hello_with(kind: Note) -> WordDocument {
    let mut document = hello();
    let paragraph = body_paragraph(&document);
    apply(
        &mut document,
        &mut CommandExecutor::new(),
        json!([{ "type": kind.insert(), "paragraph": paragraph, "offset": 2, "text": "note" }]),
    );
    document
}

#[test]
fn typing_at_the_start_of_a_footnote_leaves_its_number_alone() {
    typing_at_the_start_of_a_note_leaves_its_number_alone(Note::Foot);
}

#[test]
fn typing_at_the_start_of_an_endnote_leaves_its_number_alone() {
    typing_at_the_start_of_a_note_leaves_its_number_alone(Note::End);
}

/// #1133: author A's typing, saved and reopened; author B types before it,
/// then replaces from inside A's insertion into the plain text after it, and
/// edits the footnote. A's insertion is split around the replaced text; each
/// piece written, and every later change, has an id of its own.
fn a_tracked_replacement_after_reopening(replacement: &str) -> WordDocument {
    let mut executor = CommandExecutor::new();
    let mut document = hello_with(Note::Foot);
    start_tracking(&mut document, &mut executor, "A");
    let world = paragraph_of(&document, "World");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_text", "paragraph": world, "offset": 0, "text": "R1" }]),
    );

    let mut document = reload(&document);
    let mut executor = CommandExecutor::new();
    start_tracking(&mut document, &mut executor, "B");
    let world = paragraph_of(&document, "R1");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_text", "paragraph": world, "offset": 0, "text": "R2" }]),
    );
    // "1W" of "R2R1World".
    replace_range(
        &mut document,
        &mut executor,
        (world, 3),
        (world, 5),
        replacement,
    );
    let note = note_paragraph(&document, "note");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_text", "paragraph": note, "offset": 1, "text": "N" }]),
    );
    for document in [&document, &reload(&document)] {
        assert_revision_ids_distinct(document, Note::Foot);
    }

    // Undone and redone, the ids are still distinct.
    let edited = body_xml(&document);
    undo(&mut document, &mut executor);
    redo(&mut document, &mut executor);
    assert_eq!(body_xml(&document), edited);
    assert_revision_ids_distinct(&document, Note::Foot);
    document
}

#[test]
fn a_tracked_replacement_over_another_authors_insertion_after_reopening() {
    let document = a_tracked_replacement_after_reopening("Q");
    for document in [&document, &reload(&document)] {
        let xml = body_xml(document);
        // The selected "1" of A's insertion and "W" are deleted, and "Q" is
        // B's insertion after them.
        assert!(inside_deletion(&xml, "<w:delText>1</w:delText>"), "{xml}");
        assert!(inside_insertion(&xml, "<w:delText>1</w:delText>"), "{xml}");
        assert!(inside_deletion(&xml, "<w:delText>W</w:delText>"), "{xml}");
        assert!(inside_insertion(&xml, "<w:t>Q</w:t>"), "{xml}");
        let q = &xml[..xml.find("<w:t>Q</w:t>").unwrap()];
        assert!(
            q[q.rfind("<w:ins ").unwrap()..].contains(r#"w:author="B""#),
            "{xml}"
        );
        assert!(
            xml.find("<w:delText>W</w:delText>") < xml.find("<w:t>Q</w:t>"),
            "{xml}"
        );
    }

    let mut accepted = reload(&document);
    apply(
        &mut accepted,
        &mut CommandExecutor::new(),
        json!([{ "type": "accept_revisions" }]),
    );
    assert!(text(&accepted, paragraph_of(&accepted, "R2")).starts_with("R2RQorld"));
    assert_eq!(Note::Foot.texts(&accepted).len(), 1);

    let mut rejected = reload(&document);
    apply(
        &mut rejected,
        &mut CommandExecutor::new(),
        json!([{ "type": "reject_revisions" }]),
    );
    assert!(text(&rejected, paragraph_of(&rejected, "World")).starts_with("World"));
    let notes = part(&rejected, Note::Foot.part());
    assert!(notes.contains(Note::Foot.own_number()), "{notes}");
    assert!(!tracks_changes(&notes), "{notes}");
}

/// The case as #1133 reported it: the replacement ends with the selection's
/// last character, so the headless edit trims it and records only "1"
/// deleted; the ids stay distinct all the same.
#[test]
fn a_trimmed_tracked_replacement_after_reopening_gives_each_change_its_own_id() {
    let document = a_tracked_replacement_after_reopening("W");
    let xml = body_xml(&document);
    assert!(inside_deletion(&xml, "<w:delText>1</w:delText>"), "{xml}");
}

/// A range out of a note — into another note or a table cell of the body —
/// is refused, as Word cannot select it: nothing changes, tracked or not.
fn a_range_across_stories_is_refused(
    tracked: bool,
    kind: Note,
    range: impl Fn(&WordDocument) -> ((usize, usize), (usize, usize)),
) {
    let mut executor = CommandExecutor::new();
    let (mut document, _, _) = notes_and_a_table(kind, &mut executor);
    if tracked {
        start_tracking(&mut document, &mut executor, "A");
    }
    let original_body = body_xml(&document);
    let original_notes = part(&document, kind.part());
    let ((start_paragraph, start_offset), (end_paragraph, end_offset)) = range(&document);
    for text in ["X", ""] {
        let result = try_apply(
            &mut document,
            &mut executor,
            json!([{ "type": "replace_range", "start_paragraph": start_paragraph,
                     "start_offset": start_offset, "end_paragraph": end_paragraph,
                     "end_offset": end_offset, "text": text }]),
        );
        assert!(result.is_err(), "{text:?}: {result:?}");
        assert_eq!(body_xml(&document), original_body);
        assert_eq!(part(&document, kind.part()), original_notes);
    }
}

/// "Hello" with notes "first" after "He" and "second" after "Hell", then
/// "World", then a 1x2 table with cells "aaaa" and "bbbb": the document and
/// the paragraphs of the two cells.
fn notes_and_a_table(kind: Note, executor: &mut CommandExecutor) -> (WordDocument, usize, usize) {
    let cell = |text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
        )
    };
    let table = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="8000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl><w:p/><w:sectPr>"#,
        cell("aaaa"),
        cell("bbbb"),
    );
    let mut document = with_document_xml(&hello(), |xml| xml.replacen("<w:sectPr>", &table, 1));
    let paragraph = body_paragraph(&document);
    for (offset, text) in [(4, "second"), (2, "first")] {
        apply(
            &mut document,
            executor,
            json!([{ "type": kind.insert(), "paragraph": paragraph, "offset": offset, "text": text }]),
        );
    }
    let first = paragraph_of(&document, "aaaa");
    let second = paragraph_of(&document, "bbbb");
    assert_eq!(kind.texts(&document), ["first", "second"]);
    (document, first, second)
}

fn note_to_note(document: &WordDocument) -> ((usize, usize), (usize, usize)) {
    (
        (note_paragraph(document, "first"), 3),
        (note_paragraph(document, "second"), 3),
    )
}

fn note_to_cell(document: &WordDocument) -> ((usize, usize), (usize, usize)) {
    (
        (note_paragraph(document, "second"), 3),
        (paragraph_of(document, "aaaa"), 2),
    )
}

#[test]
fn replacing_from_one_footnote_into_another_is_refused() {
    a_range_across_stories_is_refused(false, Note::Foot, note_to_note);
}

#[test]
fn a_tracked_replacement_from_one_footnote_into_another_is_refused() {
    a_range_across_stories_is_refused(true, Note::Foot, note_to_note);
}

#[test]
fn replacing_from_a_footnote_into_a_cell_is_refused() {
    a_range_across_stories_is_refused(false, Note::Foot, note_to_cell);
}

#[test]
fn a_tracked_replacement_from_a_footnote_into_a_cell_is_refused() {
    a_range_across_stories_is_refused(true, Note::Foot, note_to_cell);
}

#[test]
fn a_tracked_replacement_from_one_endnote_into_another_is_refused() {
    a_range_across_stories_is_refused(true, Note::End, note_to_note);
}

/// "Hello" with a note whose text "note" is followed by a 1x2 table with
/// cells "aaaa" and "bbbb" and a paragraph "tail".
fn note_with_a_table(kind: Note) -> WordDocument {
    let document = hello_with(kind);
    let id = marks(&document, body_paragraph(&document))[0].0.clone();
    let cell = |text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#
        )
    };
    let table = format!(
        r#"</w:p><w:tbl><w:tblPr><w:tblW w:w="4000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl><w:p><w:r><w:t>tail</w:t></w:r></w:p>"#,
        cell("aaaa"),
        cell("bbbb"),
    );
    let tag = match kind {
        Note::Foot => "w:footnote",
        Note::End => "w:endnote",
    };
    with_part_xml(&document, kind.part(), |xml| {
        let note = xml
            .find(&format!(r#"<{tag} w:id="{id}""#))
            .unwrap_or_else(|| panic!("{xml}"));
        let close = note + xml[note..].find("</w:p>").unwrap();
        format!("{}{table}{}", &xml[..close], &xml[close + "</w:p>".len()..])
    })
}

/// From cell to cell of a table inside a note: one story, a range Word can
/// select. Only the selected text of the two cells changes; the note's other
/// paragraphs and the body stay as they are.
fn a_range_from_cell_to_cell_inside_a_note(kind: Note, tracked: bool, reject: bool) {
    let mut executor = CommandExecutor::new();
    let mut document = note_with_a_table(kind);
    if tracked {
        start_tracking(&mut document, &mut executor, "A");
    }
    let first = note_paragraph(&document, "aaaa");
    let second = note_paragraph(&document, "bbbb");
    assert!(!document.paragraphs_share_a_container(first, second));
    assert!(document.paragraphs_share_a_story(first, second));
    let original_body = body_xml(&document);
    let original_notes = part(&document, kind.part());
    replace_range(&mut document, &mut executor, (first, 2), (second, 2), "X");

    let cells = |document: &WordDocument| {
        let notes = part(document, kind.part());
        assert!(notes.contains("<w:t>tail</w:t>"), "{notes}");
        assert!(notes.contains(kind.own_number()), "{notes}");
        (
            text(document, note_paragraph(document, "aa")),
            text(document, note_paragraph(document, "bb")),
        )
    };
    for document in [&document, &reload(&document)] {
        assert_eq!(body_xml(document), original_body);
        let notes = part(document, kind.part());
        if tracked {
            assert_revision_ids_distinct(document, kind);
            assert!(
                inside_deletion(&notes, "<w:delText>aa</w:delText>"),
                "{notes}"
            );
            assert!(
                inside_deletion(&notes, "<w:delText>bb</w:delText>"),
                "{notes}"
            );
            assert!(inside_insertion(&notes, "<w:t>X</w:t>"), "{notes}");
            assert!(!inside_insertion(&notes, kind.own_number()), "{notes}");
        } else {
            assert!(!tracks_changes(&notes), "{notes}");
            assert_eq!(cells(document), ("aaX".to_owned(), "bb".to_owned()));
        }
    }
    if tracked {
        let mut decided = reload(&document);
        let decision = if reject {
            "reject_revisions"
        } else {
            "accept_revisions"
        };
        apply(
            &mut decided,
            &mut CommandExecutor::new(),
            json!([{ "type": decision }]),
        );
        for decided in [&decided, &reload(&decided)] {
            assert!(!tracks_changes(&part(decided, kind.part())));
            let expected = if reject {
                ("aaaa".to_owned(), "bbbb".to_owned())
            } else {
                ("aaX".to_owned(), "bb".to_owned())
            };
            assert_eq!(cells(decided), expected);
        }
    }

    let replaced = part(&document, kind.part());
    undo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), original_notes);
    assert_eq!(body_xml(&document), original_body);
    redo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), replaced);
}

#[test]
fn replacing_from_cell_to_cell_inside_a_footnote() {
    a_range_from_cell_to_cell_inside_a_note(Note::Foot, false, false);
}

#[test]
fn a_tracked_replacement_from_cell_to_cell_inside_a_footnote_accepted() {
    a_range_from_cell_to_cell_inside_a_note(Note::Foot, true, false);
}

#[test]
fn a_tracked_replacement_from_cell_to_cell_inside_a_footnote_rejected() {
    a_range_from_cell_to_cell_inside_a_note(Note::Foot, true, true);
}

#[test]
fn a_tracked_replacement_from_cell_to_cell_inside_an_endnote_rejected() {
    a_range_from_cell_to_cell_inside_a_note(Note::End, true, true);
}

#[test]
fn replacing_from_cell_to_cell_inside_an_endnote() {
    a_range_from_cell_to_cell_inside_a_note(Note::End, false, false);
}

/// #1133 after undo: undoing typing in a note re-writes the note's part,
/// which gives the split pieces of another author's insertion fresh ids;
/// those stay handed out, so later typing in the body takes none of them.
#[test]
fn undoing_typing_in_a_note_keeps_its_ids_handed_out() {
    let mut executor = CommandExecutor::new();
    let mut document = hello_with(Note::Foot);
    start_tracking(&mut document, &mut executor, "A");
    let note = note_paragraph(&document, "note");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_text", "paragraph": note, "offset": 1, "text": "AAAA" }]),
    );

    let mut document = reload(&document);
    let mut executor = CommandExecutor::new();
    start_tracking(&mut document, &mut executor, "B");
    let note = note_paragraph(&document, "AAAA");
    for (offset, text) in [(3, "B"), (6, "C")] {
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "insert_text", "paragraph": note, "offset": offset, "text": text }]),
        );
    }
    undo(&mut document, &mut executor);
    let world = paragraph_of(&document, "World");
    for (offset, text) in [(0, "X"), (2, "Y"), (4, "Z")] {
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "insert_text", "paragraph": world, "offset": offset, "text": text }]),
        );
    }
    for document in [&document, &reload(&document)] {
        assert_revision_ids_distinct(document, Note::Foot);
    }
}

/// Select All as both shells make it: from the start of the body to the end
/// of the last paragraph listed, a note's when the last body paragraph
/// references one. Deleting or typing over it acts on the body, as in Word:
/// untracked, the body is replaced and the notes go with their marks;
/// tracked, the body text and marks are marked deleted and the notes stay
/// until the deletion is accepted.
fn select_all_and_replace(kind: Note, tracked: bool, text_typed: &str) {
    let mut executor = CommandExecutor::new();
    let mut document = hello();
    let world = paragraph_of(&document, "World");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": kind.insert(), "paragraph": world, "offset": 3, "text": "note" }]),
    );
    if tracked {
        start_tracking(&mut document, &mut executor, "A");
    }
    let last = document.paragraph_count() - 1;
    assert!(!document.is_body_paragraph_surface(last));
    let original_body = body_xml(&document);
    let original_notes = part(&document, kind.part());
    let end = text(&document, last).len();
    replace_range(
        &mut document,
        &mut executor,
        (0, 0),
        (last, end),
        text_typed,
    );
    let body = |document: &WordDocument| body_texts(document).concat();
    for document in [&document, &reload(&document)] {
        if tracked {
            assert_revision_ids_distinct(document, kind);
            assert_eq!(kind.texts(document), ["note"]);
            let xml = body_xml(document);
            let notes = part(document, kind.part());
            assert!(!tracks_changes(&notes), "{notes}");
            let id = marks(document, paragraph_of(document, "World"))[0]
                .0
                .clone();
            let reference = format!(r#"<{} w:id="{id}"/>"#, kind.reference());
            assert!(inside_deletion(&xml, &reference), "{xml}");
            assert!(
                inside_deletion(&xml, "<w:delText>Hello</w:delText>"),
                "{xml}"
            );
            if !text_typed.is_empty() {
                assert!(
                    inside_insertion(&xml, &format!("<w:t>{text_typed}</w:t>")),
                    "{xml}"
                );
            }
        } else {
            assert!(kind.texts(document).is_empty());
            assert_eq!(body(document), text_typed);
            assert!(!part(document, kind.part()).contains("<w:t>note</w:t>"));
        }
    }
    if tracked {
        let mut accepted = reload(&document);
        apply(
            &mut accepted,
            &mut CommandExecutor::new(),
            json!([{ "type": "accept_revisions" }]),
        );
        assert!(kind.texts(&accepted).is_empty());
        assert_eq!(body(&accepted), text_typed);
        let mut rejected = reload(&document);
        apply(
            &mut rejected,
            &mut CommandExecutor::new(),
            json!([{ "type": "reject_revisions" }]),
        );
        assert_eq!(kind.texts(&rejected), ["note"]);
        assert!(body(&rejected).starts_with("Hello"), "{}", body(&rejected));
        assert!(body(&rejected).contains("World"), "{}", body(&rejected));
    }

    let replaced = body_xml(&document);
    let replaced_notes = part(&document, kind.part());
    undo(&mut document, &mut executor);
    assert_eq!(body_xml(&document), original_body);
    assert_eq!(part(&document, kind.part()), original_notes);
    redo(&mut document, &mut executor);
    assert_eq!(body_xml(&document), replaced);
    assert_eq!(part(&document, kind.part()), replaced_notes);
}

#[test]
fn select_all_ending_in_a_footnote_deletes_the_body() {
    select_all_and_replace(Note::Foot, false, "");
}

#[test]
fn select_all_ending_in_a_footnote_replaces_the_body() {
    select_all_and_replace(Note::Foot, false, "X");
}

#[test]
fn select_all_ending_in_a_footnote_tracked_deletes_the_body() {
    select_all_and_replace(Note::Foot, true, "");
}

#[test]
fn select_all_ending_in_a_footnote_tracked_replaces_the_body() {
    select_all_and_replace(Note::Foot, true, "X");
}

#[test]
fn select_all_ending_in_an_endnote_deletes_the_body() {
    select_all_and_replace(Note::End, false, "");
}

#[test]
fn select_all_ending_in_an_endnote_replaces_the_body() {
    select_all_and_replace(Note::End, false, "X");
}

#[test]
fn select_all_ending_in_an_endnote_tracked_deletes_the_body() {
    select_all_and_replace(Note::End, true, "");
}

#[test]
fn select_all_ending_in_an_endnote_tracked_replaces_the_body() {
    select_all_and_replace(Note::End, true, "X");
}

/// "Hello" with a note whose paragraphs read "one", "two" and so on up to
/// `count` of them, change tracking off.
fn hello_with_note_paragraphs(kind: Note, count: usize) -> WordDocument {
    let words = ["one", "two", "three"];
    with_part_xml(&hello_with(kind), kind.part(), |xml| {
        let mut paragraphs = String::from("<w:t>one</w:t></w:r></w:p>");
        for word in &words[1..count] {
            paragraphs.push_str(&format!("<w:p><w:r><w:t>{word}</w:t></w:r></w:p>"));
        }
        xml.replacen("<w:t>note</w:t></w:r></w:p>", &paragraphs, 1)
    })
}

/// The text of each note paragraph, in order.
fn note_texts(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .filter(|&index| document.is_note_paragraph_surface(index))
        .map(|index| text(document, index))
        .collect()
}

/// How many paragraph marks of `xml` are tracked deletions.
fn deleted_paragraph_marks(xml: &str) -> usize {
    xml.split("<w:pPr>")
        .skip(1)
        .filter(|rest| rest[..rest.find("</w:pPr>").unwrap()].contains("<w:del "))
        .count()
}

/// #1136: a range from the second letter of a note's first paragraph to the
/// third letter of its last, replaced by `typed`. Tracked, Word marks the
/// selected text and the marks between the paragraphs deleted and the typed
/// text inserted; accepting joins the paragraphs and rejecting restores
/// them. Untracked, the paragraphs are joined at once.
fn replacing_across_note_paragraphs(kind: Note, count: usize, tracked: bool, typed: &str) {
    let mut executor = CommandExecutor::new();
    let mut document = hello_with_note_paragraphs(kind, count);
    if tracked {
        start_tracking(&mut document, &mut executor, "A");
    }
    let original_texts = note_texts(&document);
    assert_eq!(original_texts.len(), count, "{original_texts:?}");
    let original_body = body_xml(&document);
    let original_notes = part(&document, kind.part());
    let first = note_paragraph(&document, "one");
    let last = first + count - 1;
    let prefix = &original_texts[0][..original_texts[0].find("one").unwrap()];
    let joined = vec![format!(
        "{prefix}o{typed}{}",
        &["one", "two", "three"][count - 1][2..]
    )];
    // The note's number before "one" is drawn but not in the paragraph text.
    let start = document
        .model_to_rendered_text_position(TextPosition::new(first, prefix.len() + 1))
        .offset;
    replace_range(
        &mut document,
        &mut executor,
        (first, start),
        (last, 2),
        typed,
    );

    for document in [&document, &reload(&document)] {
        assert_eq!(body_xml(document), original_body);
        let notes = part(document, kind.part());
        if tracked {
            assert_eq!(note_texts(document).len(), count, "{notes}");
            assert_eq!(deleted_paragraph_marks(&notes), count - 1, "{notes}");
            assert!(
                inside_deletion(&notes, "<w:delText>ne</w:delText>"),
                "{notes}"
            );
            if count == 3 {
                assert!(
                    inside_deletion(&notes, "<w:delText>two</w:delText>"),
                    "{notes}"
                );
            }
            if !typed.is_empty() {
                assert!(
                    inside_insertion(&notes, &format!("<w:t>{typed}</w:t>")),
                    "{notes}"
                );
            }
            assert_revision_ids_distinct(document, kind);
        } else {
            assert!(!tracks_changes(&notes), "{notes}");
            assert_eq!(note_texts(document), joined, "{notes}");
        }
    }

    if tracked {
        let mut accepted = reload(&document);
        apply(
            &mut accepted,
            &mut CommandExecutor::new(),
            json!([{ "type": "accept_revisions" }]),
        );
        for accepted in [&accepted, &reload(&accepted)] {
            let notes = part(accepted, kind.part());
            assert!(!tracks_changes(&notes), "{notes}");
            assert_eq!(note_texts(accepted), joined, "{notes}");
        }
        let mut rejected = reload(&document);
        apply(
            &mut rejected,
            &mut CommandExecutor::new(),
            json!([{ "type": "reject_revisions" }]),
        );
        for rejected in [&rejected, &reload(&rejected)] {
            let notes = part(rejected, kind.part());
            assert!(!tracks_changes(&notes), "{notes}");
            assert_eq!(note_texts(rejected), original_texts, "{notes}");
        }
    }

    let replaced = part(&document, kind.part());
    undo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), original_notes);
    assert_eq!(note_texts(&document), original_texts);
    assert_eq!(body_xml(&document), original_body);
    redo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), replaced);

    if tracked {
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "accept_revisions" }]),
        );
        assert_eq!(note_texts(&document), joined);
        assert!(!tracks_changes(&part(&document, kind.part())));
        undo(&mut document, &mut executor);
        assert_eq!(part(&document, kind.part()), replaced);
    }
}

/// Enter in a note with change tracking on records an inserted paragraph
/// mark; Backspace by another author at the start of a note paragraph
/// records a deleted one, which accepting joins.
fn tracked_enter_and_backspace_in_a_note(kind: Note) {
    let mut executor = CommandExecutor::new();
    let mut document = hello_with_note_paragraphs(kind, 2);
    start_tracking(&mut document, &mut executor, "A");
    let original_texts = note_texts(&document);
    let original_notes = part(&document, kind.part());
    let second = note_paragraph(&document, "two");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_paragraph_break", "paragraph": second, "offset": 1 }]),
    );
    for document in [&document, &reload(&document)] {
        let notes = part(document, kind.part());
        assert_eq!(note_texts(document).len(), 3, "{notes}");
        assert_eq!(notes.matches("<w:rPr><w:ins ").count(), 1, "{notes}");
        assert_revision_ids_distinct(document, kind);
    }
    let split = part(&document, kind.part());
    undo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), original_notes);
    assert_eq!(note_texts(&document), original_texts);
    redo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), split);
    let mut rejected = reload(&document);
    apply(
        &mut rejected,
        &mut CommandExecutor::new(),
        json!([{ "type": "reject_revisions" }]),
    );
    assert_eq!(note_texts(&rejected), original_texts);

    // Another author deletes the mark between "one" and "t".
    let mut document = reload(&document);
    let mut executor = CommandExecutor::new();
    start_tracking(&mut document, &mut executor, "B");
    let second = (0..document.paragraph_count())
        .find(|&index| document.is_note_paragraph_surface(index) && text(&document, index) == "t")
        .unwrap();
    let original_notes = part(&document, kind.part());
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "delete_text", "paragraph": second, "offset": 0,
                 "direction": "backward", "count": 1 }]),
    );
    for document in [&document, &reload(&document)] {
        let notes = part(document, kind.part());
        assert_eq!(deleted_paragraph_marks(&notes), 1, "{notes}");
        assert_revision_ids_distinct(document, kind);
    }
    let marked = part(&document, kind.part());
    undo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), original_notes);
    redo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), marked);

    let mut accepted = reload(&document);
    apply(
        &mut accepted,
        &mut CommandExecutor::new(),
        json!([{ "type": "accept_revisions" }]),
    );
    let prefix = &original_texts[0][..original_texts[0].find("one").unwrap()];
    assert_eq!(
        note_texts(&accepted),
        [format!("{prefix}onet"), "wo".to_owned()]
    );
    assert!(!tracks_changes(&part(&accepted, kind.part())));
}

#[test]
fn tracked_enter_and_backspace_in_a_footnote() {
    tracked_enter_and_backspace_in_a_note(Note::Foot);
}

#[test]
fn tracked_enter_and_backspace_in_an_endnote() {
    tracked_enter_and_backspace_in_a_note(Note::End);
}

#[test]
fn tracked_deleting_across_two_paragraphs_of_a_footnote() {
    replacing_across_note_paragraphs(Note::Foot, 2, true, "");
}

#[test]
fn tracked_replacing_across_two_paragraphs_of_a_footnote() {
    replacing_across_note_paragraphs(Note::Foot, 2, true, "X");
}

#[test]
fn deleting_across_two_paragraphs_of_a_footnote() {
    replacing_across_note_paragraphs(Note::Foot, 2, false, "");
}

#[test]
fn replacing_across_two_paragraphs_of_a_footnote() {
    replacing_across_note_paragraphs(Note::Foot, 2, false, "X");
}

#[test]
fn tracked_deleting_across_three_paragraphs_of_a_footnote() {
    replacing_across_note_paragraphs(Note::Foot, 3, true, "");
}

#[test]
fn tracked_replacing_across_three_paragraphs_of_a_footnote() {
    replacing_across_note_paragraphs(Note::Foot, 3, true, "X");
}

#[test]
fn deleting_across_three_paragraphs_of_a_footnote() {
    replacing_across_note_paragraphs(Note::Foot, 3, false, "");
}

#[test]
fn replacing_across_three_paragraphs_of_a_footnote() {
    replacing_across_note_paragraphs(Note::Foot, 3, false, "X");
}

#[test]
fn tracked_deleting_across_two_paragraphs_of_an_endnote() {
    replacing_across_note_paragraphs(Note::End, 2, true, "");
}

#[test]
fn tracked_replacing_across_two_paragraphs_of_an_endnote() {
    replacing_across_note_paragraphs(Note::End, 2, true, "X");
}

#[test]
fn deleting_across_two_paragraphs_of_an_endnote() {
    replacing_across_note_paragraphs(Note::End, 2, false, "");
}

#[test]
fn replacing_across_two_paragraphs_of_an_endnote() {
    replacing_across_note_paragraphs(Note::End, 2, false, "X");
}

#[test]
fn tracked_deleting_across_three_paragraphs_of_an_endnote() {
    replacing_across_note_paragraphs(Note::End, 3, true, "");
}

#[test]
fn tracked_replacing_across_three_paragraphs_of_an_endnote() {
    replacing_across_note_paragraphs(Note::End, 3, true, "X");
}

#[test]
fn deleting_across_three_paragraphs_of_an_endnote() {
    replacing_across_note_paragraphs(Note::End, 3, false, "");
}

#[test]
fn replacing_across_three_paragraphs_of_an_endnote() {
    replacing_across_note_paragraphs(Note::End, 3, false, "X");
}

/// `xml` with every note paragraph mark carrying `marks` (`w:ins`/`w:del`
/// elements), the way Word writes a note inserted or deleted with change
/// tracking on.
fn with_note_paragraph_marks(xml: &str, kind: Note, marks: &str) -> String {
    let tag = kind.reference().strip_suffix("Reference").unwrap();
    let start = xml
        .find(&format!(r#"<{tag} w:id="2">"#))
        .unwrap_or_else(|| panic!("{tag}: {xml}"));
    let close = start + xml[start..].find(&format!("</{tag}>")).unwrap();
    let note = &xml[start..close];
    let mut marked = String::new();
    for (index, paragraph) in note.split("<w:p>").enumerate() {
        if index > 0 {
            marked.push_str("<w:p>");
            if let Some(rest) = paragraph.strip_prefix("<w:pPr>") {
                let at = rest.find("</w:pPr>").unwrap();
                marked.push_str(&format!(
                    "<w:pPr>{}<w:rPr>{marks}</w:rPr>{}",
                    &rest[..at],
                    &rest[at..]
                ));
            } else {
                marked.push_str(&format!("<w:pPr><w:rPr>{marks}</w:rPr></w:pPr>{paragraph}"));
            }
        } else {
            marked.push_str(paragraph);
        }
    }
    format!("{}{marked}{}", &xml[..start], &xml[close..])
}

/// `xml` (the main document) with the run holding the reference mark of
/// note 2 wrapped in the tracked change `tag` ("w:ins" or "w:del").
fn with_tracked_reference(xml: &str, kind: Note, tag: &str) -> String {
    let reference = format!(r#"<{} w:id="2"/>"#, kind.reference());
    let at = xml
        .find(&reference)
        .unwrap_or_else(|| panic!("{reference}: {xml}"));
    let start = xml[..at].rfind("<w:r>").unwrap();
    let end = at + xml[at..].find("</w:r>").unwrap() + "</w:r>".len();
    format!(
        r#"{}<{tag} w:id="91" w:author="A">{}</{tag}>{}"#,
        &xml[..start],
        &xml[start..end],
        &xml[end..]
    )
}

/// A note of `count` paragraphs inserted (`inserted`) or deleted with
/// change tracking on, as Word writes it: its reference and every one of
/// its paragraph marks, the last included, carry the change. Rejecting the
/// insertion or accepting the deletion takes the note out; the other
/// decision keeps it as it is, without the changes. Neither fails on the
/// last mark, which has no paragraph after it to join (#1138 review).
fn deciding_a_tracked_note(kind: Note, count: usize, inserted: bool) {
    let (tag, mark) = if inserted {
        ("w:ins", r#"<w:ins w:id="90" w:author="A"/>"#)
    } else {
        ("w:del", r#"<w:del w:id="90" w:author="A"/>"#)
    };
    let document = hello_with_note_paragraphs(kind, count);
    let document = with_part_xml(&document, kind.part(), |xml| {
        with_note_paragraph_marks(&xml, kind, mark)
    });
    let document = with_document_xml(&document, |xml| with_tracked_reference(&xml, kind, tag));
    let notes = part(&document, kind.part());
    assert_eq!(notes.matches(mark).count(), count, "{notes}");
    let texts = note_texts(&document);
    assert_eq!(texts.len(), count, "{texts:?}");

    for removes in [true, false] {
        let decision = if removes == inserted {
            "reject_revisions"
        } else {
            "accept_revisions"
        };
        let mut decided = reload(&document);
        apply(
            &mut decided,
            &mut CommandExecutor::new(),
            json!([{ "type": decision }]),
        );
        for decided in [&decided, &reload(&decided)] {
            let notes = part(decided, kind.part());
            assert!(!tracks_changes(&notes), "{decision}: {notes}");
            assert!(!tracks_changes(&body_xml(decided)), "{decision}");
            if removes {
                assert!(kind.texts(decided).is_empty(), "{decision}: {notes}");
                assert!(note_texts(decided).is_empty(), "{decision}: {notes}");
            } else {
                assert_eq!(note_texts(decided), texts, "{decision}: {notes}");
            }
        }
    }
}

#[test]
fn rejecting_a_tracked_footnote_insertion_takes_the_note_out() {
    deciding_a_tracked_note(Note::Foot, 1, true);
}

#[test]
fn rejecting_a_tracked_two_paragraph_footnote_insertion_takes_the_note_out() {
    deciding_a_tracked_note(Note::Foot, 2, true);
}

#[test]
fn rejecting_a_tracked_endnote_insertion_takes_the_note_out() {
    deciding_a_tracked_note(Note::End, 1, true);
}

#[test]
fn rejecting_a_tracked_two_paragraph_endnote_insertion_takes_the_note_out() {
    deciding_a_tracked_note(Note::End, 2, true);
}

#[test]
fn accepting_a_tracked_footnote_deletion_takes_the_note_out() {
    deciding_a_tracked_note(Note::Foot, 1, false);
}

#[test]
fn accepting_a_tracked_two_paragraph_footnote_deletion_takes_the_note_out() {
    deciding_a_tracked_note(Note::Foot, 2, false);
}

#[test]
fn accepting_a_tracked_endnote_deletion_takes_the_note_out() {
    deciding_a_tracked_note(Note::End, 1, false);
}

#[test]
fn accepting_a_tracked_two_paragraph_endnote_deletion_takes_the_note_out() {
    deciding_a_tracked_note(Note::End, 2, false);
}

/// Author B deleted the mark between a note's two paragraphs that author A
/// inserted: the mark carries both changes. Each decision takes the change
/// it names; rejecting or accepting them all joins the paragraphs, as the
/// mark goes either way.
fn deciding_a_deletion_stacked_on_an_inserted_note_mark(kind: Note) {
    let document = with_part_xml(&hello_with_note_paragraphs(kind, 2), kind.part(), |xml| {
        let marks =
            r#"<w:rPr><w:ins w:id="90" w:author="A"/><w:del w:id="91" w:author="B"/></w:rPr>"#;
        let at = xml.find("<w:t>one</w:t>").unwrap();
        let p_pr_end = xml[..at].rfind("</w:pPr>").unwrap();
        format!("{}{marks}{}", &xml[..p_pr_end], &xml[p_pr_end..])
    });
    let texts = note_texts(&document);
    let prefix = texts[0][..texts[0].find("one").unwrap()].to_owned();
    let joined = vec![format!("{prefix}onetwo")];
    for (decision, expected) in [("reject_revisions", &joined), ("accept_revisions", &joined)] {
        let mut decided = reload(&document);
        apply(
            &mut decided,
            &mut CommandExecutor::new(),
            json!([{ "type": decision }]),
        );
        for decided in [&decided, &reload(&decided)] {
            let notes = part(decided, kind.part());
            assert!(!tracks_changes(&notes), "{decision}: {notes}");
            assert_eq!(&note_texts(decided), expected, "{decision}: {notes}");
        }
    }
    // Rejecting B's deletion alone leaves A's insertion and both paragraphs.
    let mut decided = reload(&document);
    apply(
        &mut decided,
        &mut CommandExecutor::new(),
        json!([{ "type": "reject_revisions", "revision_id": "91" }]),
    );
    for decided in [&decided, &reload(&decided)] {
        let notes = part(decided, kind.part());
        assert!(
            notes.contains(r#"<w:ins w:id="90" w:author="A"/>"#),
            "{notes}"
        );
        assert!(!notes.contains("<w:del "), "{notes}");
        assert_eq!(note_texts(decided), texts, "{notes}");
    }
    // Rejecting A's insertion alone takes the mark out.
    let mut decided = reload(&document);
    apply(
        &mut decided,
        &mut CommandExecutor::new(),
        json!([{ "type": "reject_revisions", "revision_id": "90" }]),
    );
    assert_eq!(note_texts(&decided), joined);
}

#[test]
fn deciding_a_deletion_stacked_on_an_inserted_footnote_mark() {
    deciding_a_deletion_stacked_on_an_inserted_note_mark(Note::Foot);
}

#[test]
fn deciding_a_deletion_stacked_on_an_inserted_endnote_mark() {
    deciding_a_deletion_stacked_on_an_inserted_note_mark(Note::End);
}

/// Whether `needle` is written inside a `tag` element (`w:ins`/`w:del`) of
/// `xml`, leaving out the empty ones a paragraph mark's `w:rPr` holds.
fn inside_wrapper(xml: &str, tag: &str, needle: &str) -> bool {
    let at = xml
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} missing: {xml}"));
    let open = format!("<{tag} ");
    let close = format!("</{tag}>");
    let mut depth = 0usize;
    let mut rest = &xml[..at];
    while let Some(start) = rest.find('<') {
        let end = rest[start..]
            .find('>')
            .map_or(rest.len(), |end| start + end + 1);
        let element = &rest[start..end];
        if element.starts_with(&open) && !element.ends_with("/>") {
            depth += 1;
        } else if element == close {
            depth = depth.saturating_sub(1);
        }
        rest = &rest[end..];
    }
    depth > 0
}

/// The `w:pStyle` of note 2's first paragraph in `xml`, if any.
fn first_note_paragraph_style(xml: &str, kind: Note) -> Option<String> {
    let tag = kind.reference().strip_suffix("Reference").unwrap();
    let start = xml
        .find(&format!(r#"<{tag} w:id="2">"#))
        .unwrap_or_else(|| panic!("{tag}: {xml}"));
    let paragraph = &xml[start + xml[start..].find("<w:p>").unwrap()..];
    let paragraph = &paragraph[..paragraph.find("</w:p>").unwrap()];
    let style = paragraph.find("<w:pStyle ")?;
    let end = style + paragraph[style..].find("/>").unwrap() + 2;
    Some(paragraph[style..end].to_owned())
}

/// #1140: a range from right after a note's own number (model offset 0 of
/// its first paragraph) into its first or last paragraph, replaced by
/// `typed`. In Word the number is never part of an edit made in the note
/// text: it is not marked deleted, and accepting keeps it and the first
/// paragraph's style; untracked, it stays.
fn replacing_from_a_notes_number(kind: Note, count: usize, tracked: bool, typed: &str) {
    let mut executor = CommandExecutor::new();
    let mut document = hello_with_note_paragraphs(kind, count);
    if tracked {
        start_tracking(&mut document, &mut executor, "A");
    }
    let original_texts = note_texts(&document);
    let original_body = body_xml(&document);
    let original_notes = part(&document, kind.part());
    let style = first_note_paragraph_style(&original_notes, kind);
    assert!(style.is_some(), "{original_notes}");
    let first = note_paragraph(&document, "one");
    let last = first + count - 1;
    let start = document
        .model_to_rendered_text_position(TextPosition::new(first, 0))
        .offset;
    assert_eq!(start, 1);
    let prefix_len = original_texts[0].find("one").unwrap();
    let end = if count == 1 {
        document
            .model_to_rendered_text_position(TextPosition::new(first, prefix_len + 2))
            .offset
    } else {
        2
    };
    let joined = vec![format!(
        "{typed}{}",
        &["one", "two", "three"][count - 1][2..]
    )];
    replace_range(
        &mut document,
        &mut executor,
        (first, start),
        (last, end),
        typed,
    );

    let keeps_number = |document: &WordDocument| {
        let notes = part(document, kind.part());
        assert!(notes.contains(kind.own_number()), "{notes}");
        assert!(
            !inside_wrapper(&notes, "w:del", kind.own_number()),
            "{notes}"
        );
        assert!(
            !inside_wrapper(&notes, "w:ins", kind.own_number()),
            "{notes}"
        );
        assert_eq!(first_note_paragraph_style(&notes, kind), style, "{notes}");
        notes
    };
    for document in [&document, &reload(&document)] {
        assert_eq!(body_xml(document), original_body);
        let notes = keeps_number(document);
        if tracked {
            assert_eq!(note_texts(document).len(), count, "{notes}");
            assert!(tracks_changes(&notes), "{notes}");
            assert_revision_ids_distinct(document, kind);
        } else {
            assert!(!tracks_changes(&notes), "{notes}");
            assert_eq!(note_texts(document), joined, "{notes}");
        }
    }

    if tracked {
        let mut accepted = reload(&document);
        apply(
            &mut accepted,
            &mut CommandExecutor::new(),
            json!([{ "type": "accept_revisions" }]),
        );
        for accepted in [&accepted, &reload(&accepted)] {
            let notes = keeps_number(accepted);
            assert!(!tracks_changes(&notes), "{notes}");
            assert_eq!(note_texts(accepted), joined, "{notes}");
        }
        let mut rejected = reload(&document);
        apply(
            &mut rejected,
            &mut CommandExecutor::new(),
            json!([{ "type": "reject_revisions" }]),
        );
        for rejected in [&rejected, &reload(&rejected)] {
            let notes = keeps_number(rejected);
            assert!(!tracks_changes(&notes), "{notes}");
            assert_eq!(note_texts(rejected), original_texts, "{notes}");
        }
    }

    let replaced = part(&document, kind.part());
    undo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), original_notes);
    assert_eq!(note_texts(&document), original_texts);
    redo(&mut document, &mut executor);
    assert_eq!(part(&document, kind.part()), replaced);
    assert_revision_ids_distinct(&document, kind);
}

#[test]
fn tracked_deleting_from_a_footnotes_number() {
    replacing_from_a_notes_number(Note::Foot, 1, true, "");
}

#[test]
fn tracked_replacing_from_a_footnotes_number() {
    replacing_from_a_notes_number(Note::Foot, 1, true, "X");
}

#[test]
fn deleting_from_a_footnotes_number() {
    replacing_from_a_notes_number(Note::Foot, 1, false, "");
}

#[test]
fn replacing_from_a_footnotes_number() {
    replacing_from_a_notes_number(Note::Foot, 1, false, "X");
}

#[test]
fn tracked_deleting_from_a_footnotes_number_across_paragraphs() {
    replacing_from_a_notes_number(Note::Foot, 2, true, "");
}

#[test]
fn tracked_replacing_from_a_footnotes_number_across_paragraphs() {
    replacing_from_a_notes_number(Note::Foot, 2, true, "X");
}

#[test]
fn deleting_from_a_footnotes_number_across_paragraphs() {
    replacing_from_a_notes_number(Note::Foot, 2, false, "");
}

#[test]
fn replacing_from_a_footnotes_number_across_paragraphs() {
    replacing_from_a_notes_number(Note::Foot, 2, false, "X");
}

#[test]
fn tracked_deleting_from_an_endnotes_number() {
    replacing_from_a_notes_number(Note::End, 1, true, "");
}

#[test]
fn tracked_replacing_from_an_endnotes_number() {
    replacing_from_a_notes_number(Note::End, 1, true, "X");
}

#[test]
fn deleting_from_an_endnotes_number() {
    replacing_from_a_notes_number(Note::End, 1, false, "");
}

#[test]
fn replacing_from_an_endnotes_number() {
    replacing_from_a_notes_number(Note::End, 1, false, "X");
}

#[test]
fn tracked_deleting_from_an_endnotes_number_across_paragraphs() {
    replacing_from_a_notes_number(Note::End, 2, true, "");
}

#[test]
fn tracked_replacing_from_an_endnotes_number_across_paragraphs() {
    replacing_from_a_notes_number(Note::End, 2, true, "X");
}

#[test]
fn deleting_from_an_endnotes_number_across_paragraphs() {
    replacing_from_a_notes_number(Note::End, 2, false, "");
}

#[test]
fn replacing_from_an_endnotes_number_across_paragraphs() {
    replacing_from_a_notes_number(Note::End, 2, false, "X");
}

/// #1140: Backspace right after a note's own number has nothing of the
/// note's text to delete, and Delete there deletes the text after the
/// number: either way the number stays, tracked or not.
fn delete_key_at_the_start_of_a_note(kind: Note, tracked: bool, forward: bool) {
    let mut executor = CommandExecutor::new();
    let mut document = hello_with(kind);
    if tracked {
        start_tracking(&mut document, &mut executor, "A");
    }
    let original_notes = part(&document, kind.part());
    let original_body = body_xml(&document);
    let original_texts = note_texts(&document);
    let note = note_paragraph(&document, "note");
    let direction = if forward { "forward" } else { "backward" };
    let _ = try_apply(
        &mut document,
        &mut executor,
        json!([{ "type": "delete_text", "paragraph": note, "offset": 0,
                 "direction": direction, "count": 1 }]),
    );
    for document in [&document, &reload(&document)] {
        assert_eq!(body_xml(document), original_body);
        let notes = part(document, kind.part());
        assert!(notes.contains(kind.own_number()), "{notes}");
        assert!(
            !inside_wrapper(&notes, "w:del", kind.own_number()),
            "{notes}"
        );
        if !forward {
            assert_eq!(notes, original_notes);
        } else if !tracked {
            let expected = &original_texts[0][1..];
            assert_eq!(note_texts(document), [expected], "{notes}");
        }
    }
    if tracked && forward {
        let mut accepted = reload(&document);
        apply(
            &mut accepted,
            &mut CommandExecutor::new(),
            json!([{ "type": "accept_revisions" }]),
        );
        let notes = part(&accepted, kind.part());
        assert!(notes.contains(kind.own_number()), "{notes}");
        assert!(!tracks_changes(&notes), "{notes}");
        assert_revision_ids_distinct(&document, kind);
    }
}

#[test]
fn backspace_at_the_start_of_a_footnote_keeps_its_number() {
    delete_key_at_the_start_of_a_note(Note::Foot, false, false);
}

#[test]
fn tracked_backspace_at_the_start_of_a_footnote_keeps_its_number() {
    delete_key_at_the_start_of_a_note(Note::Foot, true, false);
}

#[test]
fn delete_at_the_start_of_a_footnote_keeps_its_number() {
    delete_key_at_the_start_of_a_note(Note::Foot, false, true);
}

#[test]
fn tracked_delete_at_the_start_of_a_footnote_keeps_its_number() {
    delete_key_at_the_start_of_a_note(Note::Foot, true, true);
}

#[test]
fn backspace_at_the_start_of_an_endnote_keeps_its_number() {
    delete_key_at_the_start_of_a_note(Note::End, false, false);
}

#[test]
fn tracked_backspace_at_the_start_of_an_endnote_keeps_its_number() {
    delete_key_at_the_start_of_a_note(Note::End, true, false);
}

#[test]
fn delete_at_the_start_of_an_endnote_keeps_its_number() {
    delete_key_at_the_start_of_a_note(Note::End, false, true);
}

#[test]
fn tracked_delete_at_the_start_of_an_endnote_keeps_its_number() {
    delete_key_at_the_start_of_a_note(Note::End, true, true);
}

/// #1150: Enter right after an inline text box in a footnote leaves the box
/// in the first paragraph, as Word does ("AB▭|C" gives "AB▭" and "C"); Enter
/// before it still moves it to the second. Undo and redo give the notes and
/// the body back exactly.
#[test]
fn enter_right_after_an_object_in_a_footnote_keeps_it_before_the_break() {
    let mut document = hello();
    let paragraph = body_paragraph(&document);
    apply(
        &mut document,
        &mut CommandExecutor::new(),
        json!([{ "type": "insert_footnote", "paragraph": paragraph, "offset": 2, "text": "ABC" }]),
    );
    let object = r#"<w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape id="Box1" style="width:72pt;height:36pt"><v:textbox><w:txbxContent><w:p><w:r><w:t>Inner</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r>"#;
    let base = with_part_xml(&document, "word/footnotes.xml", |xml| {
        assert!(xml.contains("ABC</w:t></w:r>"), "{xml}");
        xml.replacen(
            "ABC</w:t></w:r>",
            &format!("AB</w:t></w:r>{object}<w:r><w:t>C</w:t></w:r>"),
            1,
        )
    });
    let note_paragraph = |document: &WordDocument| {
        (0..document.paragraph_count())
            .find(|&index| {
                document.is_note_paragraph_surface(index) && text(document, index).contains("AB")
            })
            .unwrap()
    };
    let shown = |document: &WordDocument, paragraph: usize| {
        document
            .rendered_paragraph_text(paragraph)
            .replace('\u{fffc}', "*")
    };
    for (after, halves) in [(true, ["AB*", "C"]), (false, ["AB", "*C"])] {
        let case = format!("Enter {}", if after { "after" } else { "before" });
        let mut document = reload(&base);
        let mut executor = CommandExecutor::new();
        let note = note_paragraph(&document);
        let loaded = shown(&document, note);
        assert!(loaded.ends_with("AB*C"), "{loaded}");
        let offset = document.rendered_paragraph_text(note).len()
            - if after { "C" } else { "\u{fffc}C" }.len();
        let notes = part(&document, "word/footnotes.xml");
        let body = part(&document, "word/document.xml");
        apply(
            &mut document,
            &mut executor,
            json!([{ "type": "insert_paragraph_break", "paragraph": note, "offset": offset }]),
        );
        for document in [&document, &reload(&document)] {
            let note = note_paragraph(document);
            assert!(shown(document, note).ends_with(halves[0]), "{case}");
            assert_eq!(shown(document, note + 1), halves[1], "{case}");
            let saved = part(document, "word/footnotes.xml");
            // Any edit of a note paragraph writes its objects from the
            // model, as DrawingML.
            let objects: Vec<usize> = ["<w:pict", "<w:drawing"]
                .iter()
                .flat_map(|tag| saved.match_indices(tag).map(|(at, _)| at))
                .collect();
            assert_eq!(objects.len(), 1, "{case}: {saved}");
            let first = saved.find(">AB</w:t>").unwrap();
            let object = objects[0];
            assert_eq!(
                saved[first..object].contains("</w:p>"),
                !after,
                "{case}: {saved}"
            );
        }
        let edited = (
            part(&document, "word/footnotes.xml"),
            part(&document, "word/document.xml"),
        );
        undo(&mut document, &mut executor);
        assert_eq!(part(&document, "word/footnotes.xml"), notes, "{case}: undo");
        assert_eq!(part(&document, "word/document.xml"), body, "{case}: undo");
        redo(&mut document, &mut executor);
        assert_eq!(
            (
                part(&document, "word/footnotes.xml"),
                part(&document, "word/document.xml"),
            ),
            edited,
            "{case}: redo"
        );
    }
}

/// #1151: Backspace (from the start of "three") and Delete (from the end of
/// "one") pressed again and again in a note of three paragraphs, changes
/// tracked. Each press steps over the marks and text already deleted and
/// takes the next thing still there, until the note's edge.
fn repeated_tracked_delete_keys_in_a_note(kind: Note, backward: bool) {
    let mut executor = CommandExecutor::new();
    let mut document = hello_with_note_paragraphs(kind, 3);
    start_tracking(&mut document, &mut executor, "A");
    let original_texts = note_texts(&document);
    let prefix = original_texts[0][..original_texts[0].find("one").unwrap()].to_owned();
    let first = note_paragraph(&document, "one");
    // Offsets are rendered: the note's number counts.
    let number = document
        .model_to_rendered_text_position(TextPosition::new(first, prefix.len()))
        .offset;
    let (at, carets, deleted, accepted) = if backward {
        let carets = vec![
            (1, 3),
            (1, 2),
            (1, 1),
            (1, 0),
            (0, number + 3),
            (0, number + 2),
            (0, number + 1),
            (0, number),
        ];
        ((first + 2, 0), carets, "onetwo", "three")
    } else {
        // Each press leaves the caret past what it marks deleted.
        let mut carets = vec![(1, 0), (1, 1), (1, 2), (1, 3)];
        carets.extend((0..=5).map(|offset| (2, offset)));
        carets.extend([(2, 5), (2, 5)]);
        ((first, number + 3), carets, "twothree", "one")
    };
    // Undoing a deletion of text in a note writes the note's part again,
    // and the pieces of a split revision take fresh ids there (#1133: the
    // ids it reserved stay handed out), so only the ids may differ.
    let xml = |document: &WordDocument| {
        without_ids(&(part(document, "word/document.xml") + &part(document, kind.part())))
    };
    for (press, &(paragraph, offset)) in carets.iter().enumerate() {
        let caret = common::delete_key(&mut document, &mut executor, at, backward, &xml);
        assert_eq!(caret, (first + paragraph, offset), "{backward}: {press}");
    }
    for document in [&document, &reload(&document)] {
        let notes = part(document, kind.part());
        assert_eq!(note_texts(document), original_texts, "{notes}");
        assert_eq!(deleted_paragraph_marks(&notes), 2, "{notes}");
        let struck: String = notes
            .split("<w:delText")
            .skip(1)
            .map(|rest| {
                let rest = &rest[rest.find('>').unwrap() + 1..];
                &rest[..rest.find("</w:delText>").unwrap()]
            })
            .collect();
        assert_eq!(struck, deleted, "{notes}");
        assert!(
            !inside_wrapper(&notes, "w:del", kind.own_number()),
            "{notes}"
        );
        assert_revision_ids_distinct(document, kind);
    }
    let mut accepted_document = reload(&document);
    apply(
        &mut accepted_document,
        &mut CommandExecutor::new(),
        json!([{ "type": "accept_revisions" }]),
    );
    assert_eq!(
        note_texts(&accepted_document),
        [format!("{prefix}{accepted}")]
    );
    assert!(!tracks_changes(&part(&accepted_document, kind.part())));
    let mut rejected = reload(&document);
    apply(
        &mut rejected,
        &mut CommandExecutor::new(),
        json!([{ "type": "reject_revisions" }]),
    );
    assert_eq!(note_texts(&rejected), original_texts);
    assert!(!tracks_changes(&part(&rejected, kind.part())));
}

#[test]
fn repeated_tracked_backspace_in_a_footnote() {
    repeated_tracked_delete_keys_in_a_note(Note::Foot, true);
}

#[test]
fn repeated_tracked_delete_in_a_footnote() {
    repeated_tracked_delete_keys_in_a_note(Note::Foot, false);
}

#[test]
fn repeated_tracked_backspace_in_an_endnote() {
    repeated_tracked_delete_keys_in_a_note(Note::End, true);
}

#[test]
fn repeated_tracked_delete_in_an_endnote() {
    repeated_tracked_delete_keys_in_a_note(Note::End, false);
}

/// `xml` without its `w:id` attributes.
fn without_ids(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(at) = rest.find(r#" w:id=""#) {
        out.push_str(&rest[..at]);
        rest = &rest[at + 7..];
        rest = &rest[rest.find('"').unwrap() + 1..];
    }
    out.push_str(rest);
    out
}

/// A note whose paragraphs read "one", "two", "three", "four" but with
/// "two" moved after "three" with change tracking on, as Word saves a
/// move of a whole paragraph: its text and mark carry `w:moveFrom` at the
/// source and `w:moveTo` at the destination, each between its range
/// markers.
fn note_with_moved_paragraph(kind: Note) -> WordDocument {
    const CHANGE: &str = r#"w:author="A" w:date="2026-01-01T00:00:00Z""#;
    let moved = |change: &str, ids: [u32; 3]| {
        format!(
            r#"<w:p><w:pPr><w:rPr><w:{change} w:id="{}" {CHANGE}/></w:rPr></w:pPr><w:{change}RangeStart w:id="{}" {CHANGE} w:name="move1"/><w:{change} w:id="{}" {CHANGE}><w:r><w:t>two</w:t></w:r></w:{change}><w:{change}RangeEnd w:id="{}"/></w:p>"#,
            ids[0], ids[1], ids[2], ids[1]
        )
    };
    let document = hello_with_note_paragraphs(kind, 3);
    with_part_xml(&document, kind.part(), |xml| {
        let plain = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
        let original = [plain("two"), plain("three")].concat();
        assert!(xml.contains(&original), "{xml}");
        xml.replacen(
            &original,
            &[
                moved("moveFrom", [71, 70, 72]),
                plain("three"),
                moved("moveTo", [74, 73, 75]),
                plain("four"),
            ]
            .concat(),
            1,
        )
    })
}

/// #1165: accepting a move of a note paragraph takes its source out,
/// joining as for a deletion, and keeps its destination; rejecting does
/// the opposite. Neither leaves move markup in the note, and one half's
/// ids decide that half.
fn deciding_a_moved_note_paragraph(kind: Note) {
    let original = note_with_moved_paragraph(kind);
    let texts = note_texts(&original);
    let first = texts[0].clone();
    let expect = |rest: &[&str]| {
        let mut texts = vec![first.clone()];
        texts.extend(rest.iter().map(|text| text.to_string()));
        texts
    };
    assert_eq!(texts, expect(&["two", "three", "two", "four"]));
    let move_markup = |xml: &str| {
        let count = |change: &str| xml.matches(&format!("<w:{change}")).count();
        (count("moveFrom"), count("moveTo"))
    };
    assert_eq!(move_markup(&part(&original, kind.part())), (4, 4));
    for (command, rest, left) in [
        (
            json!({ "type": "accept_revisions" }),
            &["three", "two", "four"][..],
            (0, 0),
        ),
        (
            json!({ "type": "reject_revisions" }),
            &["two", "three", "four"][..],
            (0, 0),
        ),
        (
            json!({ "type": "accept_revisions", "revision_ids": ["71", "72"] }),
            &["three", "two", "four"][..],
            (0, 4),
        ),
        (
            json!({ "type": "reject_revisions", "revision_ids": ["74", "75"] }),
            &["two", "three", "four"][..],
            (4, 0),
        ),
    ] {
        for fresh in [false, true] {
            let mut document = note_with_moved_paragraph(kind);
            if fresh {
                document = reload(&document);
            }
            let mut executor = CommandExecutor::new();
            let before = part(&document, kind.part());
            apply(&mut document, &mut executor, json!([command.clone()]));
            let after = part(&document, kind.part());
            for document in [&document, &reload(&document)] {
                let notes = part(document, kind.part());
                assert_eq!(note_texts(document), expect(rest), "{command}: {notes}");
                assert_eq!(move_markup(&notes), left, "{command}: {notes}");
                assert_revision_ids_distinct(document, kind);
            }
            undo(&mut document, &mut executor);
            assert_eq!(part(&document, kind.part()), before, "undo of {command}");
            redo(&mut document, &mut executor);
            assert_eq!(part(&document, kind.part()), after, "redo of {command}");
        }
    }
}

#[test]
fn deciding_a_moved_footnote_paragraph() {
    deciding_a_moved_note_paragraph(Note::Foot);
}

#[test]
fn deciding_a_moved_endnote_paragraph() {
    deciding_a_moved_note_paragraph(Note::End);
}

#[test]
fn replacing_text_behind_a_reference_mark_does_not_take_the_marks_format() {
    let mut executor = CommandExecutor::new();
    let mut document = hello();
    let hello = body_paragraph(&document);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_footnote", "paragraph": hello, "offset": 2, "text": "note" }]),
    );
    let world = paragraph_of(&document, "World");
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "replace_range", "start_paragraph": hello, "start_offset": 3,
                 "end_paragraph": world, "end_offset": 2, "text": "X" }]),
    );
    let xml = body_xml(&document);
    let typed = &xml[..xml.find("<w:t>X</w:t>").expect("the typed text")];
    let run = &typed[typed.rfind("<w:r>").expect("its run")..];
    assert!(!run.contains("FootnoteReference"), "{xml}");
}
