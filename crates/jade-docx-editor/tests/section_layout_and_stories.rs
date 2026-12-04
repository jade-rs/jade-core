//! Word's ページ設定 dialog over one section, several or all of them, and
//! headers and footers edited as stories of their own: what the dialog
//! writes is what the pages lay out with and what the saved file says, and
//! a story edited as its own document comes back into its part.

use std::io::Read;
use std::path::PathBuf;

use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::headless_api::{
    apply_headless_commands_with_executor_to_document,
    apply_headless_commands_with_selection_to_document, execute_headless_queries_on_document,
};
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::{
    HeadlessCommand, HeadlessDocGrid, HeadlessEditRequest, HeadlessLineNumbering,
    HeadlessPageNumbering, HeadlessQuery, HeadlessQueryRequest, HeadlessQueryResult,
    HeadlessSectionBreakType, HeadlessSectionColumn, HeadlessSectionColumns, HeadlessSectionLayout,
    HeadlessSectionLayoutPatch, HeadlessSectionScope,
};
use jade_docx_layout::selection::{SelectionRange, TextPosition};

fn load_bytes(bytes: &[u8]) -> WordDocument {
    futures::executor::block_on(WordDocument::load(bytes, &Default::default())).expect("load")
}

fn load(fixture: &str) -> WordDocument {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../public/fixtures")
        .join(fixture);
    load_bytes(&std::fs::read(&path).unwrap_or_else(|error| panic!("{fixture}: {error}")))
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let mut file = archive.by_name(name).ok()?;
    let mut text = String::new();
    file.read_to_string(&mut text).ok()?;
    Some(text)
}

fn caret_in_section(document: &WordDocument, section: usize) -> SelectionRange {
    let paragraph = (0..document.paragraph_count())
        .find(|&index| document.section_index_for_paragraph(index) == Some(section))
        .expect("a paragraph in the section");
    SelectionRange::collapsed(TextPosition::new(paragraph, 0))
}

fn apply(
    document: &mut WordDocument,
    selection: Option<SelectionRange>,
    commands: Vec<HeadlessCommand>,
) {
    apply_headless_commands_with_selection_to_document(
        document,
        selection,
        &HeadlessEditRequest { commands },
    )
    .expect("commands apply");
}

#[test]
fn the_dialog_writes_one_section_and_leaves_the_other() {
    let mut document = load("header-footer-sections.docx");
    assert_eq!(document.section_count(), 2);
    let before_first = document.section_layout(Some(0));
    let patch = HeadlessSectionLayoutPatch {
        margin_left: Some(90.0),
        gutter: Some(18.0),
        vertical_alignment: Some("center".to_string()),
        line_numbering: Some(HeadlessLineNumbering {
            enabled: true,
            start_at: 5,
            count_by: 2,
            distance: Some(12.0),
            restart: "newSection".to_string(),
        }),
        doc_grid: Some(HeadlessDocGrid {
            grid_type: "linesAndChars".to_string(),
            line_pitch: Some(18.0),
            char_pitch: Some(10.5),
        }),
        columns: Some(HeadlessSectionColumns {
            count: 2,
            space: 20.0,
            equal_width: false,
            separator: true,
            columns: vec![
                HeadlessSectionColumn {
                    width: 150.0,
                    space: 20.0,
                },
                HeadlessSectionColumn {
                    width: 245.0,
                    space: 0.0,
                },
            ],
        }),
        text_direction: Some("tbRl".to_string()),
        page_numbering: Some(HeadlessPageNumbering {
            format: "lowerRoman".to_string(),
            start: Some(3),
            chapter_style: Some(1),
            chapter_separator: Some("emDash".to_string()),
        }),
        ..Default::default()
    };
    let caret = caret_in_section(&document, 1);
    apply(
        &mut document,
        Some(caret),
        vec![HeadlessCommand::SetSectionLayout {
            scope: HeadlessSectionScope::Caret,
            patch: Box::new(patch),
        }],
    );

    let second = document.section_layout(Some(1));
    assert_eq!(second.margin_left, 90.0);
    assert_eq!(second.gutter, 18.0);
    assert_eq!(second.vertical_alignment, "center");
    assert_eq!(second.line_numbering.start_at, 5);
    assert_eq!(second.line_numbering.count_by, 2);
    assert_eq!(second.line_numbering.restart, "newSection");
    assert_eq!(second.doc_grid.grid_type, "linesAndChars");
    assert_eq!(second.doc_grid.line_pitch, Some(18.0));
    assert!((second.doc_grid.char_pitch.unwrap() - 10.5).abs() < 0.01);
    assert!(!second.columns.equal_width);
    assert_eq!(second.columns.columns.len(), 2);
    assert!(second.columns.separator);
    assert_eq!(second.text_direction, "tbRl");
    assert_eq!(second.page_numbering.format, "lowerRoman");
    assert_eq!(second.page_numbering.chapter_style, Some(1));
    assert_eq!(
        document.section_layout(Some(0)),
        before_first,
        "the first section is left as it was"
    );

    // What the dialog wrote is what Word reads back.
    let bytes = document.export_docx().expect("export");
    let xml = part(&bytes, "word/document.xml").unwrap();
    for needle in [
        r#"<w:vAlign w:val="center"/>"#,
        r#"<w:lnNumType w:countBy="2" w:start="4" w:distance="240" w:restart="newSection"/>"#,
        r#"<w:docGrid w:type="linesAndChars" w:linePitch="360""#,
        r#"<w:col w:w="3000" w:space="400"/>"#,
        r#"<w:textDirection w:val="tbRl"/>"#,
        r#"w:chapStyle="1" w:chapSep="emDash""#,
    ] {
        assert!(xml.contains(needle), "{needle} missing from {xml}");
    }
    let reopened = load_bytes(&bytes);
    assert_eq!(reopened.section_layout(Some(1)), second);
}

#[test]
fn whole_document_and_document_switches_apply_once() {
    let mut document = load("header.docx");
    apply(
        &mut document,
        None,
        vec![HeadlessCommand::SetSectionLayout {
            scope: HeadlessSectionScope::All,
            patch: Box::new(HeadlessSectionLayoutPatch {
                margin_top: Some(100.0),
                mirror_margins: Some(true),
                gutter_at_top: Some(true),
                print_two_on_one: Some(true),
                different_odd_even: Some(true),
                ..Default::default()
            }),
        }],
    );
    for section in 0..document.section_count() {
        let layout = document.section_layout(Some(section));
        assert_eq!(layout.margin_top, 100.0);
        assert!(layout.mirror_margins && layout.gutter_at_top && layout.print_two_on_one);
        assert!(layout.different_odd_even);
    }
    let bytes = document.export_docx().unwrap();
    let settings = part(&bytes, "word/settings.xml").unwrap();
    for switch in [
        "w:mirrorMargins",
        "w:gutterAtTop",
        "w:printTwoOnOne",
        "w:evenAndOddHeaders",
    ] {
        assert!(
            settings.contains(switch),
            "{switch} missing from {settings}"
        );
    }
    let reopened = load_bytes(&bytes).section_layout(None);
    assert!(reopened.print_two_on_one && reopened.mirror_margins);
}

#[test]
fn the_layout_query_answers_for_a_section() {
    let document = load("header-footer-sections.docx");
    let response = execute_headless_queries_on_document(
        &document,
        &HeadlessQueryRequest {
            queries: vec![HeadlessQuery::SectionLayout { section: Some(0) }],
        },
    )
    .unwrap();
    let HeadlessQueryResult::SectionLayout { layout } = &response.results[0] else {
        panic!("a section layout");
    };
    assert_eq!(layout.section, 0);
    assert_eq!(layout.section_count, 2);
    assert!(layout.different_first_page);
    assert!((layout.header_distance - 35.45).abs() < 0.01);
}

#[test]
fn a_section_unlinks_and_links_its_header() {
    let mut document = load("header-footer-sections.docx");
    // Section 2 has its own default header; its footer follows section 1's.
    assert!(!document
        .header_footer_linked(1, "header", "default")
        .unwrap());
    assert!(document
        .header_footer_linked(1, "footer", "default")
        .unwrap());

    apply(
        &mut document,
        None,
        vec![HeadlessCommand::SetHeaderFooterLink {
            section: 1,
            role: "footer".to_string(),
            variant: "default".to_string(),
            linked: false,
        }],
    );
    assert!(!document
        .header_footer_linked(1, "footer", "default")
        .unwrap());
    let bytes = document.export_docx().unwrap();
    let xml = part(&bytes, "word/document.xml").unwrap();
    assert_eq!(
        xml.matches("<w:footerReference").count(),
        2,
        "section 2 has a footer of its own"
    );

    apply(
        &mut document,
        None,
        vec![HeadlessCommand::SetHeaderFooterLink {
            section: 1,
            role: "header".to_string(),
            variant: "default".to_string(),
            linked: true,
        }],
    );
    assert!(document
        .header_footer_linked(1, "header", "default")
        .unwrap());
    let stories = document.section_header_footers();
    assert_eq!(
        stories[1].header, stories[0].header,
        "section 2 shows section 1's header"
    );
}

#[test]
fn a_story_round_trips_through_a_document_of_its_own() {
    let mut document = load("header.docx");
    let story = document.story_docx(0, "header", "default", 1).unwrap();
    let story_document = load_bytes(&story);
    let text: String = story_document
        .paragraph(0)
        .map(|paragraph| paragraph.runs.iter().map(|run| run.text.as_str()).collect())
        .unwrap_or_default();
    assert!(
        text.contains("Hello"),
        "the header's paragraph is the story's body: {text:?}"
    );
    let layout = story_document.section_layout(None);
    assert!(
        (layout.margin_top - 35.45).abs() < 0.01,
        "the header sits its distance down"
    );

    // Unchanged, it changes nothing.
    assert!(!document
        .replace_story_from_docx(0, "header", "default", &story)
        .unwrap());

    // Edited — a second paragraph — it comes back into the part.
    let mut edited = load_bytes(&story);
    apply(
        &mut edited,
        Some(SelectionRange::collapsed(TextPosition::new(0, 0))),
        vec![HeadlessCommand::InsertParagraphBreak {
            paragraph: 0,
            offset: 0,
            count: 1,
        }],
    );
    let edited = edited.export_docx().unwrap();
    assert!(document
        .replace_story_from_docx(0, "header", "default", &edited)
        .unwrap());
    let bytes = document.export_docx().unwrap();
    let header = part(&bytes, "word/header1.xml").unwrap();
    assert!(header.starts_with("<?xml"));
    assert!(header.contains("<w:hdr"));
    assert_eq!(
        header.matches("<w:p>").count() + header.matches("<w:p ").count(),
        2
    );
    assert!(header.contains("Hello"));
    assert!(!header.contains("w:sectPr"));
}

#[test]
fn a_section_without_a_footer_gets_one_from_its_story() {
    let mut document = load("header.docx");
    // header.docx has a footer; a first-page footer it does not.
    let story = document.story_docx(0, "footer", "first", 1).unwrap();
    let mut edited = load_bytes(&story);
    apply(
        &mut edited,
        Some(SelectionRange::collapsed(TextPosition::new(0, 0))),
        vec![HeadlessCommand::InsertText {
            paragraph: 0,
            offset: 0,
            text: "表紙".to_string(),
        }],
    );
    let edited = edited.export_docx().unwrap();
    assert!(document
        .replace_story_from_docx(0, "footer", "first", &edited)
        .unwrap());
    let bytes = document.export_docx().unwrap();
    let xml = part(&bytes, "word/document.xml").unwrap();
    assert!(xml.contains(r#"w:type="first""#), "{xml}");
}

#[test]
fn paragraphs_leave_and_rejoin_the_grid() {
    let mut document = load("header.docx");
    apply(
        &mut document,
        None,
        vec![HeadlessCommand::SetParagraphSnapToGrid {
            start_paragraph: 0,
            end_paragraph: 0,
            snap: false,
        }],
    );
    assert_eq!(
        document
            .paragraph(0)
            .unwrap()
            .properties
            .as_ref()
            .unwrap()
            .snap_to_grid,
        Some(false)
    );
    let xml = part(&document.export_docx().unwrap(), "word/document.xml").unwrap();
    assert!(xml.contains(r#"<w:snapToGrid w:val="0"/>"#), "{xml}");
    apply(
        &mut document,
        None,
        vec![HeadlessCommand::SetParagraphSnapToGrid {
            start_paragraph: 0,
            end_paragraph: 0,
            snap: true,
        }],
    );
    let bytes = document.export_docx().unwrap();
    let xml = part(&bytes, "word/document.xml").unwrap();
    assert!(xml.contains(r#"<w:snapToGrid w:val="1"/>"#), "{xml}");
    assert_eq!(
        load_bytes(&bytes)
            .paragraph(0)
            .unwrap()
            .properties
            .as_ref()
            .unwrap()
            .snap_to_grid,
        Some(true),
        "enabling the grid survives saving and reopening"
    );
}

#[test]
fn a_story_keeps_out_what_word_keeps_out_of_headers() {
    // Word greys out footnotes, endnotes, comments and section breaks in a
    // header. A story edited as a document of its own can hold them; carried
    // into the header part they pointed at notes and comments the package
    // does not have, and Word found the saved file unreadable.
    let mut document = load("header.docx");
    let story = document.story_docx(0, "header", "default", 1).unwrap();
    let mut edited = load_bytes(&story);
    let at = |offset| Some(SelectionRange::collapsed(TextPosition::new(0, offset)));
    // The footnote goes in tracked: its run sits in a w:ins of its own.
    for (selection, command) in [
        (
            at(0),
            HeadlessCommand::StartChangeTracking {
                author: Some("reviewer".to_string()),
                initials: None,
                date: None,
                date_utc: None,
            },
        ),
        (
            at(0),
            HeadlessCommand::InsertFootnote {
                paragraph: 0,
                offset: 0,
                text: "note".to_string(),
            },
        ),
        (at(0), HeadlessCommand::StopChangeTracking),
        (
            at(0),
            HeadlessCommand::InsertEndnote {
                paragraph: 0,
                offset: 0,
                text: "note".to_string(),
            },
        ),
        (
            at(0),
            HeadlessCommand::AddComment {
                start_paragraph: 0,
                start_offset: Some(0),
                end_paragraph: 0,
                end_offset: Some(2),
                text: "comment".to_string(),
                author: Some("reviewer".to_string()),
                initials: None,
                date: None,
            },
        ),
        (
            at(0),
            HeadlessCommand::InsertSectionBreak {
                paragraph: 0,
                offset: 0,
                break_type: HeadlessSectionBreakType::NextPage,
            },
        ),
    ] {
        apply(&mut edited, selection, vec![command]);
    }
    let edited = edited.export_docx().unwrap();
    assert!(document
        .replace_story_from_docx(0, "header", "default", &edited)
        .unwrap());

    let bytes = document.export_docx().unwrap();
    let header = part(&bytes, "word/header1.xml").unwrap();
    for construct in [
        "w:footnoteReference",
        "w:endnoteReference",
        "w:commentRangeStart",
        "w:commentRangeEnd",
        "w:commentReference",
        "w:sectPr",
    ] {
        assert!(!header.contains(construct), "{construct} in {header}");
    }
    assert!(
        !header.contains("<w:ins ") && !header.contains("<w:ins>"),
        "no revision mark is left holding nothing: {header}"
    );
    // Nor do the parts the story kept its notes and comments in come along:
    // only the main document may relate to them.
    let header_relationships = part(&bytes, "word/_rels/header1.xml.rels").unwrap_or_default();
    let content_types = part(&bytes, "[Content_Types].xml").unwrap();
    for name in [
        "footnotes",
        "endnotes",
        "comments",
        "commentsExtended",
        "commentsIds",
        "commentsExtensible",
        "people",
    ] {
        assert!(
            !header_relationships.contains(&format!("/{name}\"")),
            "{name} related from the header: {header_relationships}"
        );
        assert!(
            part(&bytes, &format!("word/{name}.xml")).is_none(),
            "word/{name}.xml in the package"
        );
        assert!(
            !content_types.contains(&format!("/word/{name}.xml")),
            "{name} override: {content_types}"
        );
    }
    let text: String = header
        .split('<')
        .filter_map(|tag| tag.split_once('>'))
        .filter(|(tag, _)| *tag == "w:t" || tag.starts_with("w:t "))
        .map(|(_, text)| text)
        .collect();
    assert_eq!(text, "Hello", "the header's text stays: {header}");
    assert!(header.contains(" PAGE "), "and its page number: {header}");
    let reopened = load_bytes(&bytes);
    assert_eq!(reopened.section_count(), 1);
    assert_eq!(
        reopened.section_header_footers()[0].header,
        document.section_header_footers()[0].header
    );
}

#[test]
fn a_tracked_section_break_is_an_inserted_paragraph_mark() {
    // Word records a section break typed with Track Changes on as an
    // inserted paragraph mark, the one that carries the new w:sectPr, so
    // rejecting it takes the break back out. The break went in untracked and
    // survived Reject All.
    let bytes = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/fixtures/header-footer-sections.docx"),
    )
    .unwrap();
    let mut document = load_bytes(&bytes);
    let original = document.export_docx().unwrap();
    let mut executor = CommandExecutor::new();
    apply_headless_commands_with_executor_to_document(
        &mut document,
        &mut executor,
        None,
        &HeadlessEditRequest {
            commands: vec![
                HeadlessCommand::StartChangeTracking {
                    author: Some("reviewer".to_string()),
                    initials: None,
                    date: Some("2026-12-04T00:00:00Z".to_string()),
                    date_utc: None,
                },
                HeadlessCommand::InsertSectionBreak {
                    paragraph: 0,
                    offset: 8,
                    break_type: HeadlessSectionBreakType::NextPage,
                },
            ],
        },
    )
    .expect("the break applies");
    assert_eq!(document.section_count(), 3);
    let tracked = document.export_docx().unwrap();
    let xml = part(&tracked, "word/document.xml").unwrap();
    assert!(
        xml.contains(
            r#"<w:p><w:pPr><w:rPr><w:ins w:id="1" w:author="reviewer" w:date="2026-12-04T00:00:00Z"/></w:rPr><w:sectPr>"#
        ),
        "the new section's mark is an insertion: {xml}"
    );
    assert_eq!(load_bytes(&tracked).section_count(), 3);

    let decide = |command| {
        let mut decided = load_bytes(&tracked);
        apply(&mut decided, None, vec![command]);
        decided
    };
    let rejected = decide(HeadlessCommand::RejectRevisions {
        kind: None,
        start_paragraph: None,
        end_paragraph: None,
        revision_id: None,
        revision_ids: None,
        revision_targets: None,
    });
    assert_eq!(
        rejected.section_count(),
        2,
        "Reject All takes the break out"
    );
    assert_eq!(
        rejected
            .paragraph(0)
            .unwrap()
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>(),
        "Section one paragraph 1"
    );
    let accepted = decide(HeadlessCommand::AcceptRevisions {
        kind: None,
        start_paragraph: None,
        end_paragraph: None,
        revision_id: None,
        revision_ids: None,
        revision_targets: None,
    });
    assert_eq!(accepted.section_count(), 3, "Accept All keeps it");
    let accepted_xml = part(&accepted.export_docx().unwrap(), "word/document.xml").unwrap();
    assert!(!accepted_xml.contains("<w:ins "), "{accepted_xml}");

    // One undo step puts the file back as it was; redo brings the tracked
    // break back byte for byte.
    let mut selection = None;
    executor
        .undo(&mut CommandContext::new(&mut document, &mut selection))
        .unwrap();
    assert_eq!(
        part(&document.export_docx().unwrap(), "word/document.xml"),
        part(&original, "word/document.xml")
    );
    executor
        .redo(&mut CommandContext::new(&mut document, &mut selection))
        .unwrap();
    assert_eq!(
        part(&document.export_docx().unwrap(), "word/document.xml"),
        Some(xml)
    );
}

fn all_revisions(accept: bool) -> HeadlessCommand {
    if accept {
        HeadlessCommand::AcceptRevisions {
            kind: None,
            start_paragraph: None,
            end_paragraph: None,
            revision_id: None,
            revision_ids: None,
            revision_targets: None,
        }
    } else {
        HeadlessCommand::RejectRevisions {
            kind: None,
            start_paragraph: None,
            end_paragraph: None,
            revision_id: None,
            revision_ids: None,
            revision_targets: None,
        }
    }
}

fn run(
    document: &mut WordDocument,
    executor: &mut CommandExecutor,
    commands: Vec<HeadlessCommand>,
) {
    apply_headless_commands_with_executor_to_document(
        document,
        executor,
        None,
        &HeadlessEditRequest { commands },
    )
    .expect("commands apply");
}

fn undo(document: &mut WordDocument, executor: &mut CommandExecutor) {
    executor
        .undo(&mut CommandContext::new(document, &mut None))
        .expect("undo");
}

/// The fixture with a 3x2 table after paragraph 0, and that document with a
/// tracked section break typed in the first cell of `row`.
fn table_with_tracked_break(
    row: usize,
    break_type: HeadlessSectionBreakType,
) -> (WordDocument, CommandExecutor, String) {
    let mut document = load("header-footer-sections.docx");
    let mut executor = CommandExecutor::new();
    run(
        &mut document,
        &mut executor,
        vec![HeadlessCommand::InsertTable {
            after_paragraph: 0,
            rows: 3,
            columns: 2,
            column_widths: Vec::new(),
            caret_offset: None,
        }],
    );
    let with_table = document_xml(&document);
    let cell = (0..document.paragraph_count())
        .filter(|&index| document.paragraph_is_in_table(index))
        .nth(row * 2)
        .expect("the row's first cell");
    run(
        &mut document,
        &mut executor,
        vec![
            HeadlessCommand::StartChangeTracking {
                author: Some("reviewer".to_string()),
                initials: None,
                date: Some("2026-12-04T00:00:00Z".to_string()),
                date_utc: None,
            },
            HeadlessCommand::InsertSectionBreak {
                paragraph: cell,
                offset: 0,
                break_type,
            },
        ],
    );
    (document, executor, with_table)
}

/// The id of the one tracked insertion on a paragraph mark.
fn inserted_mark_id(xml: &str) -> String {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    let marks: Vec<_> = parsed
        .descendants()
        .filter(|node| {
            node.tag_name().name() == "ins"
                && node.parent().is_some_and(|parent| {
                    parent.tag_name().name() == "rPr"
                        && parent
                            .parent()
                            .is_some_and(|p_pr| p_pr.tag_name().name() == "pPr")
                })
        })
        .collect();
    assert_eq!(marks.len(), 1, "{xml}");
    marks[0]
        .attributes()
        .find(|attribute| attribute.name() == "id")
        .unwrap()
        .value()
        .to_string()
}

fn reject_by_id(id: &str) -> HeadlessCommand {
    HeadlessCommand::RejectRevisions {
        kind: None,
        start_paragraph: None,
        end_paragraph: None,
        revision_id: Some(id.to_string()),
        revision_ids: None,
        revision_targets: None,
    }
}

#[test]
fn rejecting_a_tracked_section_break_in_a_table_joins_the_table_again() {
    // In a cell the break splits the table and ends its section on an empty
    // paragraph between the halves (in front of the table from the first
    // row). Word tracks that mark as inserted, and rejecting it takes the
    // paragraph and its section out and joins the halves into one table
    // again. The break went in untracked and survived Reject All.
    for row in 0..3 {
        for (break_type, w_type) in [
            (HeadlessSectionBreakType::NextPage, "nextPage"),
            (HeadlessSectionBreakType::Continuous, "continuous"),
        ] {
            let context = format!("row {row}, {w_type}");
            let (mut document, mut executor, with_table) =
                table_with_tracked_break(row, break_type);
            assert_eq!(document.section_count(), 3, "{context}");
            let xml = document_xml(&document);
            let halves = if row == 0 { 1 } else { 2 };
            assert_eq!(xml.matches("<w:tbl>").count(), halves, "{context}: {xml}");
            let mark_id = inserted_mark_id(&xml);
            assert!(
                xml.contains(&format!(
                    r#"<w:p><w:pPr><w:rPr><w:ins w:id="{mark_id}" w:author="reviewer" w:date="2026-12-04T00:00:00Z"/></w:rPr><w:sectPr>"#
                )),
                "{context}: the new section's mark is an insertion: {xml}"
            );
            // The following section took the break's start type: Word keeps
            // what it said before in w:sectPrChange.
            assert_eq!(
                xml.contains("sectPrChange"),
                w_type != "nextPage",
                "{context}: {xml}"
            );
            let tracked = document.export_docx().unwrap();

            let joined = |decided: &WordDocument, label: &str| {
                let decided_xml = document_xml(decided);
                assert_eq!(decided.section_count(), 2, "{label}");
                assert_eq!(
                    decided_xml, with_table,
                    "{label}: one table with all its rows, sections as before"
                );
            };
            // Reject All, in the session and on the reopened file.
            run(&mut document, &mut executor, vec![all_revisions(false)]);
            joined(&document, &format!("{context}, Reject All"));
            let rejected = document_xml(&document);
            joined(
                &load_bytes(&document.export_docx().unwrap()),
                &format!("{context}, Reject All reloaded"),
            );
            // Undo and redo, byte for byte.
            undo(&mut document, &mut executor);
            assert_eq!(document_xml(&document), xml, "{context}: undo");
            executor
                .redo(&mut CommandContext::new(&mut document, &mut None))
                .expect("redo");
            assert_eq!(document_xml(&document), rejected, "{context}: redo");
            undo(&mut document, &mut executor);

            let mut reopened = load_bytes(&tracked);
            apply(&mut reopened, None, vec![all_revisions(false)]);
            joined(&reopened, &format!("{context}, reopened, Reject All"));

            // Rejecting the mark by its id, or over a range holding it.
            if w_type == "nextPage" {
                let mut by_id = load_bytes(&tracked);
                apply(&mut by_id, None, vec![reject_by_id(&mark_id)]);
                joined(&by_id, &format!("{context}, by id"));
                // The section the break ends ends on its paragraph.
                let tracked_document = load_bytes(&tracked);
                let break_paragraph = (0..tracked_document.paragraph_count())
                    .rfind(|&index| tracked_document.section_index_for_paragraph(index) == Some(0))
                    .expect("the break paragraph");
                assert!(!tracked_document.paragraph_is_in_table(break_paragraph));
                let mut by_range = load_bytes(&tracked);
                apply(
                    &mut by_range,
                    None,
                    vec![HeadlessCommand::RejectRevisions {
                        kind: None,
                        start_paragraph: Some(break_paragraph),
                        end_paragraph: Some(break_paragraph),
                        revision_id: None,
                        revision_ids: None,
                        revision_targets: None,
                    }],
                );
                joined(&by_range, &format!("{context}, by range"));
            }

            // Accept All keeps the break and the split, without the record.
            run(&mut document, &mut executor, vec![all_revisions(true)]);
            for (label, accepted) in [
                ("in the session", document_xml(&document)),
                (
                    "reloaded",
                    document_xml(&load_bytes(&document.export_docx().unwrap())),
                ),
            ] {
                assert_eq!(
                    load_bytes(&document.export_docx().unwrap()).section_count(),
                    3,
                    "{context}, Accept All {label}"
                );
                assert_eq!(accepted.matches("<w:tbl>").count(), halves, "{context}");
                assert!(!accepted.contains("<w:ins "), "{context}: {accepted}");
                assert!(!accepted.contains("sectPrChange"), "{context}: {accepted}");
            }
            assert_eq!(document.section_count(), 3, "{context}, Accept All");
            undo(&mut document, &mut executor);
            assert_eq!(document_xml(&document), xml, "{context}: undo accept");

            // The break itself undoes and redoes byte for byte.
            undo(&mut document, &mut executor);
            assert_eq!(document_xml(&document), with_table, "{context}: undo break");
            executor
                .redo(&mut CommandContext::new(&mut document, &mut None))
                .expect("redo the break");
            assert_eq!(document_xml(&document), xml, "{context}: redo break");
        }
    }
}

/// The paragraph a break in a table ends its section on.
fn break_paragraph(document: &WordDocument) -> usize {
    let index = (0..document.paragraph_count())
        .rfind(|&index| document.section_index_for_paragraph(index) == Some(0))
        .expect("the break paragraph");
    assert!(!document.paragraph_is_in_table(index));
    index
}

#[test]
fn text_typed_into_a_tracked_table_break_goes_with_it_on_reject() {
    // Reject All takes the typed text out and then the mark: the paragraph
    // is empty by then, so it goes and the halves join. Judged before the
    // text went, the break and the split stayed with nothing left to reject.
    for row in 1..3 {
        let (mut document, mut executor, with_table) =
            table_with_tracked_break(row, HeadlessSectionBreakType::NextPage);
        let at = break_paragraph(&document);
        run(
            &mut document,
            &mut executor,
            vec![HeadlessCommand::InsertText {
                paragraph: at,
                offset: 0,
                text: "hello".into(),
            }],
        );
        let tracked = document.export_docx().unwrap();
        run(&mut document, &mut executor, vec![all_revisions(false)]);
        assert_eq!(document.section_count(), 2, "row {row}");
        assert_eq!(document_xml(&document), with_table, "row {row}");
        let mut reopened = load_bytes(&tracked);
        apply(&mut reopened, None, vec![all_revisions(false)]);
        assert_eq!(document_xml(&reopened), with_table, "row {row}, reopened");
    }
}

#[test]
fn a_leading_table_break_keeps_its_section_when_rejected_text_empties_it() {
    let (mut document, mut executor, _) =
        table_with_tracked_break(0, HeadlessSectionBreakType::NextPage);
    let at = break_paragraph(&document);
    run(
        &mut document,
        &mut executor,
        vec![HeadlessCommand::InsertText {
            paragraph: at,
            offset: 0,
            text: "hello".into(),
        }],
    );
    let tracked = document.export_docx().unwrap();
    run(&mut document, &mut executor, vec![all_revisions(false)]);
    let xml = document_xml(&document);
    assert_eq!(document.section_count(), 3);
    assert_eq!(xml.matches("<w:tbl>").count(), 1);
    assert!(!xml.contains(">hello</w:t>"), "{xml}");
    assert!(!xml.contains("<w:ins "), "{xml}");
    let (sections, reopened) = rejected_xml(&tracked);
    assert_eq!(sections, 3);
    assert_eq!(reopened, xml);
}

#[test]
fn text_kept_in_a_table_break_keeps_the_break_when_its_mark_is_rejected() {
    // Untracked text has nowhere to go in front of a table: the paragraph
    // stays with its section, and its mark only loses the change.
    let (document, _, _) = table_with_tracked_break(1, HeadlessSectionBreakType::NextPage);
    let tracked = with_document_xml(&document.export_docx().unwrap(), |xml| {
        let at = xml.find("<w:p><w:pPr><w:rPr><w:ins ").unwrap();
        let end = at + xml[at..].find("</w:pPr>").unwrap() + "</w:pPr>".len();
        format!("{}<w:r><w:t>kept</w:t></w:r>{}", &xml[..end], &xml[end..])
    });
    let mut rejected = load_bytes(&tracked);
    apply(&mut rejected, None, vec![all_revisions(false)]);
    let xml = document_xml(&rejected);
    assert_eq!(rejected.section_count(), 3, "{xml}");
    assert_eq!(xml.matches("<w:tbl>").count(), 2, "{xml}");
    assert!(xml.contains(">kept</w:t>"), "{xml}");
    assert!(!xml.contains("<w:ins "), "{xml}");
}

#[test]
fn a_bookmark_in_a_rejected_table_break_moves_into_the_table() {
    // Word moves a bookmark in a deleted empty paragraph (_GoBack, say) on
    // to what follows: here the first cell after the break.
    let (document, _, with_table) = table_with_tracked_break(1, HeadlessSectionBreakType::NextPage);
    let tracked = with_document_xml(&document.export_docx().unwrap(), |xml| {
        let at = xml.find("<w:p><w:pPr><w:rPr><w:ins ").unwrap();
        let end = at + xml[at..].find("</w:pPr>").unwrap() + "</w:pPr>".len();
        format!(
            r#"{}<w:bookmarkStart w:id="99" w:name="_GoBack"/><w:bookmarkEnd w:id="99"/>{}"#,
            &xml[..end],
            &xml[end..]
        )
    });
    let mut rejected = load_bytes(&tracked);
    apply(&mut rejected, None, vec![all_revisions(false)]);
    let bookmark = r#"<w:bookmarkStart w:id="99" w:name="_GoBack"/><w:bookmarkEnd w:id="99"/>"#;
    for (label, decided) in [
        ("in the session", rejected.export_docx().unwrap()),
        (
            "reloaded",
            load_bytes(&rejected.export_docx().unwrap())
                .export_docx()
                .unwrap(),
        ),
    ] {
        let decided = load_bytes(&decided);
        let xml = document_xml(&decided);
        assert_eq!(decided.section_count(), 2, "{label}");
        assert_eq!(xml.matches("<w:tbl>").count(), 1, "{label}: {xml}");
        // Row 1's first cell paragraph opens with it; the rest is as before.
        let row1 = xml.match_indices("<w:tr>").nth(1).unwrap().0;
        let cell_paragraph = row1 + xml[row1..].find("<w:p").unwrap();
        assert!(
            xml[cell_paragraph..].starts_with(&format!("<w:p>{bookmark}")),
            "{label}: {xml}"
        );
        assert_eq!(
            xml.replacen(&format!("<w:p>{bookmark}</w:p>"), "<w:p/>", 1),
            with_table,
            "{label}"
        );
    }
}

const GO_BACK: &str = r#"<w:bookmarkStart w:id="99" w:name="_GoBack"/><w:bookmarkEnd w:id="99"/>"#;

/// A tracked break in row 1 with `content` in its paragraph and the first
/// paragraph of the second half's first cell replaced by `cell`.
fn table_break_holding(content: &str, cell: &str) -> (Vec<u8>, String) {
    let (document, _, with_table) = table_with_tracked_break(1, HeadlessSectionBreakType::NextPage);
    let bytes = with_document_xml(&document.export_docx().unwrap(), |xml| {
        let at = xml.find("<w:p><w:pPr><w:rPr><w:ins ").unwrap();
        let end = at + xml[at..].find("</w:pPr>").unwrap() + "</w:pPr>".len();
        let xml = format!("{}{content}{}", &xml[..end], &xml[end..]);
        let table = xml.match_indices("<w:tbl>").nth(1).unwrap().0;
        let paragraph = table + xml[table..].find("<w:p/>").unwrap();
        format!(
            "{}{cell}{}",
            &xml[..paragraph],
            &xml[paragraph + "<w:p/>".len()..]
        )
    });
    (bytes, with_table)
}

/// Reject All on `bytes`, as saved and reloaded.
fn rejected_xml(bytes: &[u8]) -> (usize, String) {
    let mut rejected = load_bytes(bytes);
    apply(&mut rejected, None, vec![all_revisions(false)]);
    let reloaded = load_bytes(&rejected.export_docx().unwrap());
    let xml = document_xml(&reloaded);
    assert_eq!(xml, document_xml(&rejected), "reload equals the session");
    (reloaded.section_count(), xml)
}

#[test]
fn a_bookmark_in_a_rejected_table_break_finds_the_cell_through_wrappers() {
    // The cell's paragraph in a content control: the bookmark goes into it.
    let sdt = "<w:sdt><w:sdtPr/><w:sdtContent><w:p/></w:sdtContent></w:sdt>";
    let (bytes, _) = table_break_holding(GO_BACK, sdt);
    let (sections, xml) = rejected_xml(&bytes);
    assert_eq!(sections, 2, "{xml}");
    assert_eq!(xml.matches("<w:tbl>").count(), 1, "{xml}");
    assert!(
        xml.contains(&format!(
            "<w:sdtContent><w:p>{GO_BACK}</w:p></w:sdtContent>"
        )),
        "{xml}"
    );

    // A nested table opening the cell: the bookmark goes in front of it.
    let nested = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:type="dxa" w:w="2000"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:p/>"#;
    let (bytes, _) = table_break_holding(GO_BACK, nested);
    let (sections, xml) = rejected_xml(&bytes);
    assert_eq!(sections, 2, "{xml}");
    assert_eq!(
        xml.matches("<w:tbl>").count(),
        2,
        "one joined, one nested: {xml}"
    );
    assert!(xml.contains(&format!("</w:tcPr>{GO_BACK}<w:tbl>")), "{xml}");
}

#[test]
fn a_bookmark_with_nowhere_to_go_keeps_the_table_break() {
    // A first cell with no paragraph or table to take it: the paragraph
    // stays with its section, as one holding text does, and only its mark
    // loses the change. Reject All failed for the whole document.
    let (bytes, _) = table_break_holding(GO_BACK, "");
    let (sections, xml) = rejected_xml(&bytes);
    assert_eq!(sections, 3, "{xml}");
    assert_eq!(xml.matches("<w:tbl>").count(), 2, "{xml}");
    assert!(xml.contains("_GoBack"), "{xml}");
    assert!(!xml.contains("<w:ins "), "{xml}");
}

#[test]
fn a_proofing_mark_goes_with_a_rejected_table_break() {
    let (bytes, with_table) = table_break_holding(r#"<w:proofErr w:type="spellStart"/>"#, "<w:p/>");
    let (sections, xml) = rejected_xml(&bytes);
    assert_eq!(sections, 2);
    assert_eq!(xml, with_table);
}

#[test]
fn accepting_a_tracked_deletion_of_a_table_break_joins_the_table_again() {
    // A deleted mark goes on Accept as an inserted one does on Reject.
    for row in 0..3 {
        let (document, _, with_table) =
            table_with_tracked_break(row, HeadlessSectionBreakType::NextPage);
        let deleted = with_document_xml(&document.export_docx().unwrap(), |xml| {
            xml.replace("<w:ins ", "<w:del ")
        });
        let mut accepted = load_bytes(&deleted);
        apply(&mut accepted, None, vec![all_revisions(true)]);
        assert_eq!(accepted.section_count(), 2, "row {row}");
        assert_eq!(document_xml(&accepted), with_table, "row {row}");
        let mut rejected = load_bytes(&deleted);
        apply(&mut rejected, None, vec![all_revisions(false)]);
        let xml = document_xml(&rejected);
        assert_eq!(rejected.section_count(), 3, "row {row}");
        assert_eq!(
            xml.matches("<w:tbl>").count(),
            if row == 0 { 1 } else { 2 },
            "row {row}"
        );
        assert!(!xml.contains("<w:del "), "row {row}: {xml}");
    }
}

#[test]
fn rejecting_only_the_mark_of_a_continuous_table_break_leaves_its_section_change() {
    // The break's mark and the following section's w:sectPrChange are two
    // changes. Rejecting the mark alone, by id or over its paragraph, joins
    // the table and leaves the section change listed; rejecting that too
    // gives the document back as it was.
    let (document, _, with_table) =
        table_with_tracked_break(1, HeadlessSectionBreakType::Continuous);
    let tracked = document.export_docx().unwrap();
    let id = inserted_mark_id(&document_xml(&document));
    let at = break_paragraph(&document);
    for (label, command) in [
        ("by id", reject_by_id(&id)),
        (
            "by range",
            HeadlessCommand::RejectRevisions {
                kind: None,
                start_paragraph: Some(at),
                end_paragraph: Some(at),
                revision_id: None,
                revision_ids: None,
                revision_targets: None,
            },
        ),
    ] {
        let mut decided = load_bytes(&tracked);
        apply(&mut decided, None, vec![command]);
        let xml = document_xml(&decided);
        assert_eq!(decided.section_count(), 2, "{label}");
        assert_eq!(xml.matches("<w:tbl>").count(), 1, "{label}: {xml}");
        assert!(!xml.contains("<w:ins "), "{label}: {xml}");
        let reloaded = load_bytes(&decided.export_docx().unwrap());
        assert_eq!(
            document_xml(&reloaded).matches("sectPrChange").count(),
            xml.matches("sectPrChange").count(),
            "{label}"
        );
        if xml.contains("sectPrChange") {
            apply(&mut decided, None, vec![all_revisions(false)]);
        }
        assert_eq!(
            document_xml(&decided),
            with_table,
            "{label}, then Reject All"
        );
    }
}

#[test]
fn a_vertical_merge_cut_by_a_tracked_table_break_stays_cut_when_rejected() {
    // The split ends a merge it cuts in the first half and restarts it in
    // the second, and the file can no longer tell that restart from one the
    // table had. With rows 0-2 of column 0 merged and the break in row 1,
    // row 0 is left alone and rows 1-2 stay merged once the halves join.
    let mut document = load("header-footer-sections.docx");
    let mut executor = CommandExecutor::new();
    run(
        &mut document,
        &mut executor,
        vec![HeadlessCommand::InsertTable {
            after_paragraph: 0,
            rows: 3,
            columns: 2,
            column_widths: Vec::new(),
            caret_offset: None,
        }],
    );
    let merged = with_document_xml(&document.export_docx().unwrap(), |xml| {
        let cell = r#"<w:tcW w:type="dxa" w:w="4513"/></w:tcPr>"#;
        let mut out = String::new();
        for (index, piece) in xml.split(cell).enumerate() {
            if index > 0 {
                out.push_str(match index {
                    1 => r#"<w:tcW w:type="dxa" w:w="4513"/><w:vMerge w:val="restart"/></w:tcPr>"#,
                    3 | 5 => r#"<w:tcW w:type="dxa" w:w="4513"/><w:vMerge/></w:tcPr>"#,
                    _ => cell,
                });
            }
            out.push_str(piece);
        }
        out
    });
    let merges = |document: &WordDocument| -> Vec<Option<String>> {
        document
            .table_by_order(0)
            .expect("the table")
            .rows
            .iter()
            .map(|row| row.cells[0].vertical_merge.clone())
            .collect()
    };
    let mut document = load_bytes(&merged);
    assert_eq!(
        merges(&document),
        [
            Some("restart".to_string()),
            Some("continue".to_string()),
            Some("continue".to_string())
        ]
    );
    let cell = (0..document.paragraph_count())
        .filter(|&index| document.paragraph_is_in_table(index))
        .nth(2)
        .unwrap();
    apply(
        &mut document,
        None,
        vec![
            HeadlessCommand::StartChangeTracking {
                author: Some("reviewer".to_string()),
                initials: None,
                date: None,
                date_utc: None,
            },
            HeadlessCommand::InsertSectionBreak {
                paragraph: cell,
                offset: 0,
                break_type: HeadlessSectionBreakType::NextPage,
            },
        ],
    );
    apply(&mut document, None, vec![all_revisions(false)]);
    let expected = [
        None,
        Some("restart".to_string()),
        Some("continue".to_string()),
    ];
    assert_eq!(document.section_count(), 2);
    assert_eq!(document_xml(&document).matches("<w:tbl>").count(), 1);
    assert_eq!(merges(&document), expected);
    assert_eq!(
        merges(&load_bytes(&document.export_docx().unwrap())),
        expected
    );
}

#[test]
fn halves_that_no_longer_share_a_grid_stay_apart_when_the_break_is_rejected() {
    // Joined, rows of another grid would be laid out on the wrong columns:
    // the paragraph between the tables stays, and only its mark loses the
    // change, as for any mark that cannot join what follows it.
    let (document, _, _) = table_with_tracked_break(1, HeadlessSectionBreakType::NextPage);
    let tracked = document.export_docx().unwrap();
    let edited = with_document_xml(&tracked, |xml| {
        let second = xml.rfind("<w:tblGrid>").expect("the second table's grid");
        let at = second + xml[second..].find("w:w=\"").unwrap() + "w:w=\"".len();
        let end = at + xml[at..].find('"').unwrap();
        format!("{}1234{}", &xml[..at], &xml[end..])
    });
    let mut rejected = load_bytes(&edited);
    apply(&mut rejected, None, vec![all_revisions(false)]);
    let xml = document_xml(&rejected);
    assert_eq!(xml.matches("<w:tbl>").count(), 2, "{xml}");
    assert!(!xml.contains("<w:ins "), "{xml}");
    assert_eq!(rejected.section_count(), 3);
    assert_eq!(
        load_bytes(&rejected.export_docx().unwrap()).section_count(),
        3
    );
}

const BREAK_TYPES: [(HeadlessSectionBreakType, &str); 4] = [
    (HeadlessSectionBreakType::NextPage, "nextPage"),
    (HeadlessSectionBreakType::Continuous, "continuous"),
    (HeadlessSectionBreakType::EvenPage, "evenPage"),
    (HeadlessSectionBreakType::OddPage, "oddPage"),
];

/// Paragraph 0 is in the first section (ended by a paragraph's `w:sectPr`),
/// paragraph 5 in the last (ended by the body's).
const BREAK_PARAGRAPHS: [usize; 2] = [0, 5];

fn element_signature(node: roxmltree::Node<'_, '_>) -> String {
    let mut attributes: Vec<String> = node
        .attributes()
        // Revision ids (w:id) aside; relationship ids (r:id) count.
        .filter(|attribute| {
            attribute.name() != "id"
                || attribute.namespace()
                    != Some("http://schemas.openxmlformats.org/wordprocessingml/2006/main")
        })
        .map(|attribute| {
            let prefix = match attribute.namespace() {
                Some(namespace) if namespace.ends_with("/relationships") => "r:",
                _ => "",
            };
            format!("{prefix}{}={}", attribute.name(), attribute.value())
        })
        .collect();
    attributes.sort();
    let children: String = node
        .children()
        .filter(|child| child.is_element())
        .map(element_signature)
        .collect();
    format!(
        "<{}{}>{children}",
        node.tag_name().name(),
        attributes.join(",")
    )
}

/// Every section's `w:sectPr` in document order, each as the list of its
/// children, revision ids aside: what the sections say, not how ids came out.
fn section_properties(xml: &str) -> Vec<Vec<String>> {
    let document = roxmltree::Document::parse(xml).expect("document.xml parses");
    document
        .descendants()
        .filter(|node| node.tag_name().name() == "sectPr")
        .filter(|node| {
            node.parent()
                .is_none_or(|parent| parent.tag_name().name() != "sectPrChange")
        })
        .map(|node| {
            node.children()
                .filter(|child| child.is_element())
                .map(element_signature)
                .collect()
        })
        .collect()
}

fn document_xml(document: &WordDocument) -> String {
    part(&document.export_docx().unwrap(), "word/document.xml").unwrap()
}

fn paragraph_text(document: &WordDocument, index: usize) -> String {
    document
        .paragraph(index)
        .unwrap()
        .runs
        .iter()
        .map(|run| run.text.as_str())
        .collect()
}

/// The headers and footers each paragraph's pages show.
fn stories_per_paragraph(document: &WordDocument) -> Vec<String> {
    let stories = document.section_header_footers();
    (0..document.paragraph_count())
        .map(|index| {
            let section = document.section_index_for_paragraph(index).unwrap();
            let story = &stories[section];
            format!(
                "{:?}",
                (
                    &story.header,
                    &story.footer,
                    &story.header_first,
                    &story.footer_first,
                    &story.header_even,
                    &story.footer_even,
                    story.title_page,
                )
            )
        })
        .collect()
}

fn is_reference(child: &str) -> bool {
    child.starts_with("<headerReference") || child.starts_with("<footerReference")
}

const ROLES: [(&str, &str); 4] = [
    ("header", "default"),
    ("header", "first"),
    ("footer", "default"),
    ("footer", "first"),
];

#[test]
fn a_section_break_leaves_the_new_following_section_linked() {
    // Word gives the section a break starts "Link to Previous": its
    // w:sectPr names no header or footer, and it shows the stories the
    // earlier half keeps. The earlier half (the paragraph's new w:sectPr)
    // keeps the references — later sections that inherit find them there.
    // Both halves wrote every reference, and the following section showed
    // "Link to Previous" off while sharing the earlier half's parts.
    let original = load("header-footer-sections.docx");
    let original_xml = document_xml(&original);
    let original_sections = section_properties(&original_xml);
    let original_stories = stories_per_paragraph(&original);
    for paragraph in BREAK_PARAGRAPHS {
        for (break_type, w_type) in BREAK_TYPES {
            let context = format!("paragraph {paragraph}, {w_type}");
            let mut document = load("header-footer-sections.docx");
            let mut executor = CommandExecutor::new();
            run(
                &mut document,
                &mut executor,
                vec![HeadlessCommand::InsertSectionBreak {
                    paragraph,
                    offset: 8,
                    break_type,
                }],
            );
            assert_eq!(document.section_count(), 3, "{context}");
            let split = original.section_index_for_paragraph(paragraph).unwrap();
            let xml = document_xml(&document);
            let sections = section_properties(&xml);
            assert_eq!(sections.len(), 3, "{context}: {xml}");
            // The earlier half is the section as it was.
            assert_eq!(sections[split], original_sections[split], "{context}");
            // The following half: the same, but linked and starting as asked.
            let expected: Vec<String> = original_sections[split]
                .iter()
                .filter(|child| !is_reference(child))
                .map(|child| {
                    if child.starts_with("<type") {
                        format!("<typeval={w_type}>")
                    } else {
                        child.clone()
                    }
                })
                .collect();
            assert_eq!(sections[split + 1], expected, "{context}: {xml}");
            assert!(!xml.contains("sectPrChange"), "{context}: {xml}");
            // Sections the break did not touch say what they said.
            for (index, section) in original_sections.iter().enumerate() {
                if index != split {
                    let at = if index < split { index } else { index + 1 };
                    assert_eq!(&sections[at], section, "{context}");
                }
            }

            let check = |document: &WordDocument, label: &str| {
                for (role, variant) in ROLES {
                    assert!(
                        document
                            .header_footer_linked(split + 1, role, variant)
                            .unwrap(),
                        "{context} {label}: {role} {variant}"
                    );
                }
                // Every page shows what it showed before the break.
                let stories = stories_per_paragraph(document);
                assert_eq!(stories.len(), original_stories.len() + 1);
                for (index, story) in stories.iter().enumerate() {
                    let before = if index <= paragraph { index } else { index - 1 };
                    assert_eq!(
                        story, &original_stories[before],
                        "{context} {label}: paragraph {index}"
                    );
                }
            };
            check(&document, "in the session");
            let saved = document.export_docx().unwrap();
            let reopened = load_bytes(&saved);
            check(&reopened, "reopened");
            assert_eq!(
                section_properties(&document_xml(&reopened)),
                sections,
                "{context}"
            );

            // One undo step gives the file back; redo the break, byte for byte.
            undo(&mut document, &mut executor);
            assert_eq!(document_xml(&document), original_xml, "{context}");
            executor
                .redo(&mut CommandContext::new(&mut document, &mut None))
                .expect("redo");
            assert_eq!(document_xml(&document), xml, "{context}");
        }
    }
}

#[test]
fn the_new_section_unlinks_from_the_previous_one() {
    // Unlinked, the section a break started gets a copy of the story it
    // showed; the earlier half keeps its own, untouched.
    for paragraph in BREAK_PARAGRAPHS {
        let mut document = load("header-footer-sections.docx");
        let split = document.section_index_for_paragraph(paragraph).unwrap();
        apply(
            &mut document,
            None,
            vec![HeadlessCommand::InsertSectionBreak {
                paragraph,
                offset: 8,
                break_type: HeadlessSectionBreakType::Continuous,
            }],
        );
        let before = document_xml(&document);
        let earlier = section_properties(&before)[split].clone();
        let shown = document.section_header_footers()[split + 1].header.clone();
        assert!(shown.is_some(), "paragraph {paragraph}");
        apply(
            &mut document,
            None,
            vec![HeadlessCommand::SetHeaderFooterLink {
                section: split + 1,
                role: "header".to_string(),
                variant: "default".to_string(),
                linked: false,
            }],
        );
        assert!(!document
            .header_footer_linked(split + 1, "header", "default")
            .unwrap());
        assert!(document
            .header_footer_linked(split + 1, "footer", "default")
            .unwrap());
        let stories = document.section_header_footers();
        assert_eq!(stories[split + 1].header, shown, "paragraph {paragraph}");
        let xml = document_xml(&document);
        let sections = section_properties(&xml);
        assert_eq!(sections[split], earlier, "paragraph {paragraph}");
        let own: Vec<_> = sections[split + 1]
            .iter()
            .filter(|child| is_reference(child))
            .collect();
        assert_eq!(own.len(), 1, "paragraph {paragraph}: {xml}");
        assert!(own[0].starts_with("<headerReference"), "{xml}");
        let inherited = earlier
            .iter()
            .find(|child| child.starts_with("<headerReference") && child.contains("type=default"))
            .unwrap();
        assert_ne!(own[0], inherited, "a part of its own: {xml}");

        let reopened = load_bytes(&document.export_docx().unwrap());
        assert!(!reopened
            .header_footer_linked(split + 1, "header", "default")
            .unwrap());
        assert_eq!(reopened.section_header_footers()[split + 1].header, shown);
    }
}

#[test]
fn rejecting_a_tracked_section_break_gives_back_the_following_section() {
    // The following section takes the break's start type. Word records the
    // section's earlier properties in w:sectPrChange so Reject All brings
    // them back; the type stayed, and a nextPage section went continuous.
    let bytes = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/fixtures/header-footer-sections.docx"),
    )
    .unwrap();
    let original = load_bytes(&bytes);
    let original_xml = document_xml(&original);
    let original_sections = section_properties(&original_xml);
    let original_texts: Vec<_> = (0..original.paragraph_count())
        .map(|index| paragraph_text(&original, index))
        .collect();
    let original_stories = stories_per_paragraph(&original);
    for paragraph in BREAK_PARAGRAPHS {
        for (break_type, w_type) in BREAK_TYPES {
            let context = format!("paragraph {paragraph}, {w_type}");
            let split = original.section_index_for_paragraph(paragraph).unwrap();
            let mut document = load_bytes(&bytes);
            let mut executor = CommandExecutor::new();
            run(
                &mut document,
                &mut executor,
                vec![
                    HeadlessCommand::StartChangeTracking {
                        author: Some("reviewer".to_string()),
                        initials: None,
                        date: Some("2026-12-04T00:00:00Z".to_string()),
                        date_utc: None,
                    },
                    HeadlessCommand::InsertSectionBreak {
                        paragraph,
                        offset: 8,
                        break_type,
                    },
                ],
            );
            let tracked = document.export_docx().unwrap();
            let xml = part(&tracked, "word/document.xml").unwrap();
            let parsed = roxmltree::Document::parse(&xml).unwrap();
            let changes: Vec<_> = parsed
                .descendants()
                .filter(|node| node.tag_name().name() == "sectPrChange")
                .collect();
            // The fixture's sections start on a new page: a next-page break
            // changes nothing Word records about the following section.
            if w_type == "nextPage" {
                assert!(changes.is_empty(), "{context}: {xml}");
            } else {
                assert_eq!(changes.len(), 1, "{context}: {xml}");
                let change = changes[0];
                let attribute = |name| {
                    change
                        .attributes()
                        .find(|attribute| attribute.name() == name)
                        .map(|attribute| attribute.value().to_string())
                };
                assert_eq!(attribute("author").as_deref(), Some("reviewer"));
                assert_eq!(attribute("date").as_deref(), Some("2026-12-04T00:00:00Z"));
                assert!(attribute("id").is_some(), "{context}");
                // On the following section's own w:sectPr, last.
                let owner = change.parent().unwrap();
                assert_eq!(owner.tag_name().name(), "sectPr");
                assert_eq!(owner.children().rfind(|c| c.is_element()), Some(change));
                let owners: Vec<_> = parsed
                    .descendants()
                    .filter(|node| {
                        node.tag_name().name() == "sectPr"
                            && node.parent().unwrap().tag_name().name() != "sectPrChange"
                    })
                    .collect();
                assert_eq!(owners[split + 1], owner, "{context}");
                // It holds the section's properties before the break, which
                // a w:sectPrChange states without story references.
                let previous: Vec<String> = change
                    .children()
                    .find(|child| child.tag_name().name() == "sectPr")
                    .unwrap()
                    .children()
                    .filter(|child| child.is_element())
                    .map(element_signature)
                    .collect();
                let expected: Vec<String> = original_sections[split]
                    .iter()
                    .filter(|child| !is_reference(child))
                    .cloned()
                    .collect();
                assert_eq!(previous, expected, "{context}");
            }

            for accept in [false, true] {
                let label = format!("{context}, accept={accept}");
                let mut decided = load_bytes(&tracked);
                apply(&mut decided, None, vec![all_revisions(accept)]);
                let check = |decided: &WordDocument| {
                    let decided_xml = document_xml(decided);
                    assert!(
                        !decided_xml.contains("sectPrChange"),
                        "{label}: {decided_xml}"
                    );
                    assert!(!decided_xml.contains("<w:ins "), "{label}: {decided_xml}");
                    let sections = section_properties(&decided_xml);
                    if accept {
                        assert_eq!(decided.section_count(), 3, "{label}");
                        assert_eq!(decided.section_layout(Some(split + 1)).start, w_type);
                        assert!(
                            sections[split + 1].contains(&format!("<typeval={w_type}>")),
                            "{label}: {decided_xml}"
                        );
                        assert!(
                            !sections[split + 1].iter().any(|c| is_reference(c)),
                            "{label}: {decided_xml}"
                        );
                    } else {
                        assert_eq!(decided.section_count(), 2, "{label}");
                        assert_eq!(decided.section_layout(Some(split)).start, "nextPage");
                        assert_eq!(sections, original_sections, "{label}: {decided_xml}");
                        let texts: Vec<_> = (0..decided.paragraph_count())
                            .map(|index| paragraph_text(decided, index))
                            .collect();
                        assert_eq!(texts, original_texts, "{label}");
                        assert_eq!(stories_per_paragraph(decided), original_stories, "{label}");
                    }
                };
                check(&decided);
                check(&load_bytes(&decided.export_docx().unwrap()));

                // In the session too, and undoing the decision gives back the
                // tracked break.
                run(&mut document, &mut executor, vec![all_revisions(accept)]);
                check(&document);
                undo(&mut document, &mut executor);
                assert_eq!(document_xml(&document), xml, "{label}");
            }

            // Undo takes the break out, redo gives it back, byte for byte.
            undo(&mut document, &mut executor);
            assert_eq!(document_xml(&document), original_xml, "{context}");
            executor
                .redo(&mut CommandContext::new(&mut document, &mut None))
                .expect("redo");
            assert_eq!(document_xml(&document), xml, "{context}");
        }
    }
}

#[test]
fn a_section_properties_change_is_listed_and_decided_on_its_own() {
    // Word lists the following section's changed start type as a
    // formatting change of its own: rejecting just that gives the section
    // its earlier start and keeps the break.
    let mut tracked = load("header-footer-sections.docx");
    apply(
        &mut tracked,
        None,
        vec![
            HeadlessCommand::StartChangeTracking {
                author: Some("reviewer".to_string()),
                initials: None,
                date: Some("2026-12-04T00:00:00Z".to_string()),
                date_utc: None,
            },
            HeadlessCommand::InsertSectionBreak {
                paragraph: 0,
                offset: 8,
                break_type: HeadlessSectionBreakType::Continuous,
            },
            HeadlessCommand::StopChangeTracking,
        ],
    );
    let bytes = tracked.export_docx().unwrap();
    let response = execute_headless_queries_on_document(
        &tracked,
        &HeadlessQueryRequest {
            queries: vec![HeadlessQuery::Revisions {
                start_revision: 0,
                max_revisions: 100,
                kind: None,
                author: None,
                date_from: None,
                date_to: None,
            }],
        },
    )
    .unwrap();
    let HeadlessQueryResult::Revisions { revisions, .. } = &response.results[0] else {
        panic!("revisions");
    };
    let listed: Vec<_> = revisions
        .iter()
        .filter(|revision| revision.kind == "sectionFormat")
        .collect();
    assert_eq!(listed.len(), 1, "{revisions:?}");
    let change = listed[0];
    assert_eq!(change.author.as_deref(), Some("reviewer"));
    // At the mark of the paragraph that ends the section it changed.
    assert_eq!(
        tracked.section_index_for_paragraph(change.paragraph),
        Some(1)
    );
    assert_eq!(
        change.start_offset,
        paragraph_text(&tracked, change.paragraph).len()
    );

    let by_id = HeadlessCommand::RejectRevisions {
        kind: None,
        start_paragraph: None,
        end_paragraph: None,
        revision_id: change.id.clone(),
        revision_ids: None,
        revision_targets: None,
    };
    let by_target = HeadlessCommand::RejectRevisions {
        kind: None,
        start_paragraph: None,
        end_paragraph: None,
        revision_id: None,
        revision_ids: None,
        revision_targets: Some(jade_docx_editor::headless_api::revision_targets_for(&[
            change,
        ])),
    };
    for command in [by_id, by_target] {
        let mut document = load_bytes(&bytes);
        apply(&mut document, None, vec![command]);
        assert_eq!(document.section_count(), 3, "the break stays");
        let xml = document_xml(&document);
        assert!(!xml.contains("sectPrChange"), "{xml}");
        assert!(xml.contains("<w:ins "), "the break is still tracked: {xml}");
        let sections = section_properties(&xml);
        assert!(
            sections[1].contains(&"<typeval=nextPage>".to_string()),
            "{xml}"
        );
        assert!(
            !sections[1].iter().any(|child| is_reference(child)),
            "{xml}"
        );
        // The pages lay out with it too.
        assert_eq!(document.section_layout(Some(1)).start, "nextPage");
    }
}

fn fixture_bytes(fixture: &str) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/fixtures")
            .join(fixture),
    )
    .unwrap()
}

/// `bytes` with its `word/document.xml` passed through `edit`.
fn with_document_xml(bytes: &[u8], edit: impl Fn(&str) -> String) -> Vec<u8> {
    use std::io::Write;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        for index in 0..archive.len() {
            let mut file = archive.by_index(index).unwrap();
            let name = file.name().unwrap().into_owned();
            let mut contents = Vec::new();
            file.read_to_end(&mut contents).unwrap();
            if name == "word/document.xml" {
                contents = edit(std::str::from_utf8(&contents).unwrap()).into_bytes();
            }
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(&contents).unwrap();
        }
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

/// The body's own `w:sectPr` with `change` added last.
fn with_body_section_change(change: &str) -> Vec<u8> {
    with_document_xml(&fixture_bytes("header-footer-sections.docx"), |xml| {
        let at = xml.rfind("</w:sectPr></w:body>").expect("body sectPr");
        format!("{}{change}{}", &xml[..at], &xml[at..])
    })
}

#[test]
fn two_tracked_breaks_in_the_last_section_reject_back_to_the_original() {
    // The second break used to take the last section's properties from the
    // earlier ones the first break recorded in w:sectPrChange (the last
    // w:sectPr in document order), wrote its own start type and a second
    // change inside that record, and Reject All left section two without
    // its header.
    let bytes = fixture_bytes("header-footer-sections.docx");
    let original = load_bytes(&bytes);
    let original_sections = section_properties(&document_xml(&original));
    let original_texts: Vec<_> = (0..original.paragraph_count())
        .map(|index| paragraph_text(&original, index))
        .collect();
    let original_stories = stories_per_paragraph(&original);
    for second in [
        HeadlessSectionBreakType::EvenPage,
        HeadlessSectionBreakType::Continuous,
    ] {
        let mut document = load_bytes(&bytes);
        let mut executor = CommandExecutor::new();
        run(
            &mut document,
            &mut executor,
            vec![
                HeadlessCommand::StartChangeTracking {
                    author: Some("reviewer".to_string()),
                    initials: None,
                    date: Some("2026-12-04T00:00:00Z".to_string()),
                    date_utc: None,
                },
                HeadlessCommand::InsertSectionBreak {
                    paragraph: 5,
                    offset: 3,
                    break_type: HeadlessSectionBreakType::Continuous,
                },
                HeadlessCommand::InsertSectionBreak {
                    paragraph: 7,
                    offset: 3,
                    break_type: second,
                },
            ],
        );
        assert_eq!(document.section_count(), 4, "{second:?}");
        let xml = document_xml(&document);
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        // One record, on the body's own w:sectPr, of the section as loaded.
        let changes: Vec<_> = parsed
            .descendants()
            .filter(|node| node.tag_name().name() == "sectPrChange")
            .collect();
        assert_eq!(changes.len(), 1, "{second:?}: {xml}");
        assert_eq!(
            changes[0]
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .tag_name()
                .name(),
            "body",
            "{xml}"
        );
        let sections = section_properties(&xml);
        assert!(
            sections[2].contains(&"<typeval=continuous>".to_string()),
            "the middle section starts as the last one did: {xml}"
        );
        assert!(
            sections[3].contains(&format!(
                "<typeval={}>",
                if matches!(second, HeadlessSectionBreakType::EvenPage) {
                    "evenPage"
                } else {
                    "continuous"
                }
            )),
            "{xml}"
        );

        let tracked = document.export_docx().unwrap();
        let mut rejected = load_bytes(&tracked);
        apply(&mut rejected, None, vec![all_revisions(false)]);
        for (label, decided) in [
            ("in the session", rejected.export_docx().unwrap()),
            (
                "reopened",
                load_bytes(&rejected.export_docx().unwrap())
                    .export_docx()
                    .unwrap(),
            ),
        ] {
            let decided = load_bytes(&decided);
            let decided_xml = document_xml(&decided);
            assert_eq!(
                section_properties(&decided_xml),
                original_sections,
                "{second:?} {label}: {decided_xml}"
            );
            let texts: Vec<_> = (0..decided.paragraph_count())
                .map(|index| paragraph_text(&decided, index))
                .collect();
            assert_eq!(texts, original_texts, "{second:?} {label}");
            assert_eq!(stories_per_paragraph(&decided), original_stories);
        }
        assert_eq!(stories_per_paragraph(&rejected), original_stories);
        assert_eq!(rejected.section_layout(Some(1)).start, "nextPage");
    }
}

#[test]
fn page_setup_of_the_last_section_edits_its_own_properties_not_their_record() {
    let recorded = r#"<w:sectPrChange w:id="9" w:author="A"><w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:sectPrChange>"#;
    let mut document = load_bytes(&with_body_section_change(recorded));
    let caret = caret_in_section(&document, 1);
    apply(
        &mut document,
        Some(caret),
        vec![HeadlessCommand::SetSectionLayout {
            scope: HeadlessSectionScope::Caret,
            patch: Box::new(HeadlessSectionLayoutPatch {
                margin_left: Some(90.0),
                ..Default::default()
            }),
        }],
    );
    assert_eq!(document.section_layout(Some(1)).margin_left, 90.0);
    let xml = document_xml(&document);
    assert!(xml.contains(recorded), "the record is untouched: {xml}");
    let sections = section_properties(&xml);
    assert!(
        sections[1]
            .iter()
            .any(|child| child.starts_with("<pgMar") && child.contains("left=1800")),
        "{xml}"
    );
    let reopened = load_bytes(&document.export_docx().unwrap());
    assert_eq!(reopened.section_layout(Some(1)).margin_left, 90.0);
}

#[test]
fn rejecting_a_change_that_records_nothing_only_drops_it() {
    // w:sectPrChange's w:sectPr is optional: with none there is nothing to
    // give back, and Reject used to empty the section down to its
    // references.
    let original_sections = section_properties(&document_xml(&load("header-footer-sections.docx")));
    for accept in [false, true] {
        let mut document = load_bytes(&with_body_section_change(
            r#"<w:sectPrChange w:id="9" w:author="A"/>"#,
        ));
        apply(&mut document, None, vec![all_revisions(accept)]);
        let xml = document_xml(&document);
        assert!(!xml.contains("sectPrChange"), "{xml}");
        assert_eq!(
            section_properties(&xml),
            original_sections,
            "accept={accept}"
        );
        assert_eq!(document.section_layout(Some(1)).start, "nextPage");
    }
}

/// The fixture without the body's own `w:sectPr` (schema-valid): its last
/// section has no properties of its own.
fn without_body_section_properties() -> Vec<u8> {
    with_document_xml(&fixture_bytes("header-footer-sections.docx"), |xml| {
        let start = xml.rfind("<w:sectPr>").expect("body sectPr");
        let end = xml.rfind("</w:body>").unwrap();
        format!("{}{}", &xml[..start], &xml[end..])
    })
}

fn layout_summary(document: &WordDocument, section: usize) -> String {
    let layout = document.section_layout(Some(section));
    format!(
        "{} {} {} {} {} {} {} {}",
        layout.width,
        layout.height,
        layout.margin_top,
        layout.margin_bottom,
        layout.margin_left,
        layout.margin_right,
        layout.header_distance,
        layout.footer_distance
    )
}

#[test]
fn page_setup_of_a_last_section_without_properties_gives_it_its_own() {
    // With no body w:sectPr, the edit went to the last paragraph's, which
    // ends the first section: the file changed section one while the
    // session changed the last.
    let bytes = without_body_section_properties();
    let mut document = load_bytes(&bytes);
    assert_eq!(document.section_count(), 2);
    let first_sect_pr = section_properties(&document_xml(&document))[0].clone();
    let first = layout_summary(&document, 0);
    let last = document.section_layout(Some(1));
    let caret = SelectionRange::collapsed(TextPosition::new(document.paragraph_count() - 1, 0));
    apply(
        &mut document,
        Some(caret),
        vec![HeadlessCommand::SetSectionLayout {
            scope: HeadlessSectionScope::Caret,
            patch: Box::new(HeadlessSectionLayoutPatch {
                margin_top: Some(100.0),
                ..Default::default()
            }),
        }],
    );
    let xml = document_xml(&document);
    let sections = section_properties(&xml);
    assert_eq!(sections.len(), 2, "{xml}");
    assert_eq!(
        sections[0], first_sect_pr,
        "section one is untouched: {xml}"
    );
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let body_sect_pr = parsed
        .descendants()
        .find(|node| node.tag_name().name() == "body")
        .unwrap()
        .children()
        .find(|node| node.tag_name().name() == "sectPr");
    assert!(
        body_sect_pr.is_some(),
        "the last section has its own: {xml}"
    );
    for (label, document) in [
        ("in the session", &document),
        ("reopened", &load_bytes(&document.export_docx().unwrap())),
    ] {
        assert_eq!(layout_summary(document, 0), first, "{label}");
        let edited = document.section_layout(Some(1));
        assert_eq!(edited.margin_top, 100.0, "{label}");
        // The rest of the page is what it laid out with before.
        assert_eq!(edited.width, last.width, "{label}");
        assert_eq!(edited.height, last.height, "{label}");
        assert_eq!(edited.margin_left, last.margin_left, "{label}");
        assert_eq!(edited.margin_bottom, last.margin_bottom, "{label}");
    }
}

#[test]
fn a_break_in_a_last_section_without_properties_leaves_section_one_alone() {
    let bytes = without_body_section_properties();
    let original = load_bytes(&bytes);
    let first_sect_pr = section_properties(&document_xml(&original))[0].clone();
    let layouts: Vec<_> = (0..2).map(|s| layout_summary(&original, s)).collect();
    let mut document = load_bytes(&bytes);
    apply(
        &mut document,
        None,
        vec![HeadlessCommand::InsertSectionBreak {
            paragraph: 5,
            offset: 3,
            break_type: HeadlessSectionBreakType::Continuous,
        }],
    );
    assert_eq!(document.section_count(), 3);
    let xml = document_xml(&document);
    let sections = section_properties(&xml);
    assert_eq!(sections.len(), 3, "{xml}");
    assert_eq!(
        sections[0], first_sect_pr,
        "section one is untouched: {xml}"
    );
    assert!(
        !sections[1].contains(&"<typeval=continuous>".to_string()),
        "the earlier half keeps its start: {xml}"
    );
    assert!(
        sections[2].contains(&"<typeval=continuous>".to_string()),
        "{xml}"
    );
    for (label, document) in [
        ("in the session", &document),
        ("reopened", &load_bytes(&document.export_docx().unwrap())),
    ] {
        assert_eq!(layout_summary(document, 0), layouts[0], "{label}");
        assert_eq!(layout_summary(document, 1), layouts[1], "{label}");
        assert_eq!(layout_summary(document, 2), layouts[1], "{label}");
        assert_eq!(
            document.section_layout(Some(2)).start,
            "continuous",
            "{label}"
        );
    }
}

/// [`without_body_section_properties`] with a first section on a page that
/// is nothing like Word's default: landscape, its own margins, two columns
/// and a line grid.
fn without_body_section_properties_on_an_odd_page() -> Vec<u8> {
    with_document_xml(&without_body_section_properties(), |xml| {
        let page = r#"<w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="709" w:footer="709" w:gutter="0"/>"#;
        assert_eq!(xml.matches(page).count(), 1, "{xml}");
        xml.replacen(
            page,
            r#"<w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/><w:pgMar w:top="500" w:right="600" w:bottom="700" w:left="800" w:header="300" w:footer="400" w:gutter="100"/><w:cols w:num="2" w:space="720"/>"#,
            1,
        )
        .replacen(
            "<w:titlePg/>",
            r#"<w:titlePg/><w:docGrid w:type="lines" w:linePitch="400"/>"#,
            1,
        )
    })
}

/// A section's whole layout, wherever it sits and however it starts.
fn page_of(document: &WordDocument, section: usize) -> HeadlessSectionLayout {
    let mut layout = document.section_layout(Some(section));
    layout.section = 0;
    layout.section_count = 0;
    layout.start = String::new();
    layout
}

#[test]
fn a_last_section_without_properties_keeps_its_page_when_it_gets_them() {
    // The created w:sectPr took Word's default page whenever the edit had
    // already given the model's last section properties: a landscape
    // last section was saved portrait with a line grid.
    let bytes = without_body_section_properties_on_an_odd_page();
    let original = load_bytes(&bytes);
    assert_eq!(original.section_count(), 2);
    let first = page_of(&original, 0);
    let last = page_of(&original, 1);
    assert!(last.landscape, "{last:?}");

    let mut edited = load_bytes(&bytes);
    let caret = SelectionRange::collapsed(TextPosition::new(edited.paragraph_count() - 1, 0));
    apply(
        &mut edited,
        Some(caret),
        vec![HeadlessCommand::SetSectionLayout {
            scope: HeadlessSectionScope::Caret,
            patch: Box::new(HeadlessSectionLayoutPatch {
                margin_top: Some(100.0),
                ..Default::default()
            }),
        }],
    );
    let mut expected = last.clone();
    expected.margin_top = 100.0;
    for (label, document) in [
        ("in the session", &edited),
        ("reopened", &load_bytes(&edited.export_docx().unwrap())),
    ] {
        assert_eq!(page_of(document, 0), first, "page setup, {label}");
        assert_eq!(page_of(document, 1), expected, "page setup, {label}");
    }

    let mut split = load_bytes(&bytes);
    apply(
        &mut split,
        None,
        vec![HeadlessCommand::InsertSectionBreak {
            paragraph: 5,
            offset: 3,
            break_type: HeadlessSectionBreakType::Continuous,
        }],
    );
    for (label, document) in [
        ("in the session", &split),
        ("reopened", &load_bytes(&split.export_docx().unwrap())),
    ] {
        assert_eq!(document.section_count(), 3, "{label}");
        assert_eq!(page_of(document, 0), first, "break, {label}");
        assert_eq!(page_of(document, 1), last, "break, {label}");
        assert_eq!(page_of(document, 2), last, "break, {label}");
    }
}
