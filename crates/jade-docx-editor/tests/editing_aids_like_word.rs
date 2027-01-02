//! Word's 検索と置換 with its オプション, AutoCorrect's edits and the
//! drag-and-drop move, through the shared model on a blank document — as
//! either shell drives them.
mod common;

use std::future::Future;

use jade_docx_editor::commands::{Command, CommandContext, CommandExecutor};
use jade_docx_editor::word::autocorrect::{
    corrections, list_start, on_enter, AutoCorrectOptions, WordAutoCorrect,
};
use jade_docx_editor::word::clipboard::WordClipboard;
use jade_docx_editor::word::new::{blank_document, Blank};
use jade_docx_editor::word::references::navigation::WordNavigation;
use jade_docx_editor::word::search::{
    find_in, scope_paragraphs, Direction, FlatText, FormatFilter, Pattern, Scope, SearchOptions,
    WordSearch,
};
use jade_docx_editor::word::{CellLayout, WordSession};
use jade_docx_editor::word_document::WordDocument;
use jade_docx_editor::Options;
use jade_docx_headless_api::HeadlessCommand;
use jade_selection::{SelectionRange, TextPosition};

struct Session {
    document: WordDocument,
    selection: Option<SelectionRange>,
    executor: CommandExecutor,
    /// The text the view hides in every paragraph.
    hidden: Vec<std::ops::Range<usize>>,
    /// The paragraph whose mark the view hides.
    hidden_mark: Option<usize>,
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
    }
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
    fn hidden_text(&self, _paragraph: usize) -> Vec<std::ops::Range<usize>> {
        self.hidden.clone()
    }
    fn paragraph_mark_hidden(&self, paragraph: usize) -> bool {
        self.hidden_mark == Some(paragraph)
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
            &jade_docx_headless_api::HeadlessEditRequest { commands },
        )
        .map(|_| ())
        .map_err(|error| format!("{error:?}"))
    }
    fn execute_command(&mut self, command: Box<dyn Command>, keep: bool) -> Result<(), String> {
        let before = self.selection;
        let mut ctx = CommandContext::new(&mut self.document, &mut self.selection);
        self.executor
            .execute(command, &mut ctx)
            .map_err(|error| format!("{error:?}"))?;
        if keep {
            self.selection = before;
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
    fn select_cells(&mut self, _anchor_cell: usize, _focus_cell: usize) -> Result<(), String> {
        Err("no tables in this session".into())
    }
    fn page_count(&self) -> Option<usize> {
        Some(2)
    }
    fn paragraph_page(&self, _paragraph: usize) -> Option<usize> {
        Some(1)
    }
}

impl Session {
    fn with(paragraphs: &[&str]) -> Self {
        let document = block_on(WordDocument::load(
            &blank_document(Blank::Japanese),
            &Options::default(),
        ))
        .expect("a blank document loads");
        let mut session = Self {
            document,
            selection: Some(SelectionRange::collapsed(TextPosition::new(0, 0))),
            executor: CommandExecutor::new(),
            hidden: Vec::new(),
            hidden_mark: None,
        };
        for (index, text) in paragraphs.iter().enumerate() {
            if index > 0 {
                let previous = paragraphs[index - 1].len();
                session
                    .apply_command(
                        HeadlessCommand::InsertParagraphBreak {
                            paragraph: index - 1,
                            offset: previous,
                            count: 1,
                        },
                        false,
                    )
                    .unwrap();
            }
            session
                .apply_command(
                    HeadlessCommand::InsertText {
                        paragraph: index,
                        offset: 0,
                        text: text.to_string(),
                    },
                    false,
                )
                .unwrap();
        }
        session
    }

    fn text(&self, index: usize) -> String {
        self.document
            .paragraph(index)
            .map(|paragraph| paragraph.runs.iter().map(|run| run.text.as_str()).collect())
            .unwrap_or_default()
    }
}

fn wildcards() -> SearchOptions {
    SearchOptions {
        wildcards: true,
        ..SearchOptions::default()
    }
}

#[test]
fn outline_movement_is_one_undo_step_and_rejects_document_edges() {
    let mut session = Session::with(&["A", "B", "C", "D", "E"]);
    let original_selection = Some(SelectionRange {
        anchor: TextPosition::new(2, 1),
        focus: TextPosition::new(1, 0),
    });
    session.selection = original_selection;
    let original = common::document_xml(&session.document);
    for (first, last, up) in [(0, 0, true), (4, 4, false), (5, 5, true)] {
        assert!(session.move_outline_paragraphs(first, last, up).is_err());
    }
    assert_eq!(session.executor.undo_depth(), 0);
    let position = session.move_outline_paragraphs(2, 1, false).unwrap();
    assert_eq!(position, (2, 0));
    assert_eq!(
        (0..5).map(|i| session.text(i)).collect::<Vec<_>>(),
        ["A", "D", "B", "C", "E"]
    );
    assert_eq!(session.executor.undo_depth(), 1);
    {
        let mut ctx = CommandContext::new(&mut session.document, &mut session.selection);
        assert!(session.executor.undo(&mut ctx).unwrap());
    }
    assert_eq!(common::document_xml(&session.document), original);
    assert_eq!(session.selection, original_selection);
    {
        let mut ctx = CommandContext::new(&mut session.document, &mut session.selection);
        assert!(session.executor.redo(&mut ctx).unwrap());
    }
    assert_eq!(
        (0..5).map(|i| session.text(i)).collect::<Vec<_>>(),
        ["A", "D", "B", "C", "E"]
    );
    session.move_outline_paragraphs(2, 3, true).unwrap();
    assert_eq!(common::document_xml(&session.document), original);
}

#[test]
fn wildcards_find_and_groups_replace() {
    let mut session = Session::with(&["Smith, John", "Doe, Jane"]);
    let hits = session.search("(<*>), (<*>)", &wildcards()).unwrap();
    assert_eq!(hits.len(), 2);
    let replaced = session
        .replace_every("(<*>), (<*>)", "\\2 \\1", &wildcards())
        .unwrap();
    assert_eq!(replaced, 2);
    assert_eq!(session.text(0), "John Smith");
    assert_eq!(session.text(1), "Jane Doe");
}

#[test]
fn paragraph_marks_are_found_and_put_in() {
    let mut session = Session::with(&["one", "two"]);
    let options = SearchOptions::default();
    let hits = session.search("e^pt", &options).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].start, hits[0].end), ((0, 2), (1, 1)));
    // Joining two paragraphs: their mark replaced with a space.
    session.replace_every("^p", " ", &options).unwrap();
    assert_eq!(session.text(0), "one two");
    // And a mark put in where a comma was.
    let mut session = Session::with(&["a,b"]);
    session.replace_every(",", "^p", &options).unwrap();
    assert_eq!(
        (session.text(0), session.text(1)),
        ("a".to_string(), "b".to_string())
    );
}

#[test]
fn formatting_is_found_and_given() {
    let mut session = Session::with(&["plain bold plain"]);
    session
        .apply_command(
            HeadlessCommand::ApplyBold {
                start_paragraph: 0,
                start_offset: 6,
                end_paragraph: 0,
                end_offset: 10,
                enabled: true,
            },
            false,
        )
        .unwrap();
    let bold = SearchOptions {
        format: FormatFilter {
            bold: Some(true),
            ..FormatFilter::default()
        },
        ..SearchOptions::default()
    };
    // Bold text alone, with no words to find.
    let hits = session.search("", &bold).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].found, "bold");
    // "plain" only where it is bold: nowhere.
    assert!(session.search("plain", &bold).unwrap().is_empty());
    // Replace with formatting: every "plain" italic, its text kept.
    let italic = SearchOptions {
        replace_format: FormatFilter {
            italic: Some(true),
            ..FormatFilter::default()
        },
        ..SearchOptions::default()
    };
    assert_eq!(session.replace_every("plain", "", &italic).unwrap(), 2);
    assert_eq!(session.text(0), "plain bold plain");
    let italic_found = SearchOptions {
        format: FormatFilter {
            italic: Some(true),
            ..FormatFilter::default()
        },
        ..SearchOptions::default()
    };
    assert_eq!(session.search("", &italic_found).unwrap().len(), 2);
}

#[test]
fn direction_and_selection_scope() {
    let mut session = Session::with(&["a x a x a"]);
    let mut options = SearchOptions::default();
    let first = session
        .search_next("a", &options, (0, 1), None)
        .unwrap()
        .unwrap();
    assert_eq!(first.start, (0, 4));
    options.direction = Direction::Up;
    let back = session
        .search_next("a", &options, (0, 4), None)
        .unwrap()
        .unwrap();
    assert_eq!(back.start, (0, 0));
    options.direction = Direction::Down;
    assert!(session
        .search_next("a", &options, (0, 9), None)
        .unwrap()
        .is_none());
    options.direction = Direction::All;
    let wrapped = session
        .search_next("a", &options, (0, 9), None)
        .unwrap()
        .unwrap();
    assert_eq!(wrapped.start, (0, 0));
    // Within the selection only.
    session.selection = Some(SelectionRange::new(
        TextPosition::new(0, 2),
        TextPosition::new(0, 7),
    ));
    let within = SearchOptions {
        scope: Scope::Selection,
        ..SearchOptions::default()
    };
    let hits = session.search("a", &within).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].start, (0, 4));
}

#[test]
fn autocorrect_edits_the_document() {
    let mut session = Session::with(&["1. "]);
    let options = AutoCorrectOptions::default();
    let list = list_start(&session.text(0), 3, &options).unwrap();
    session.start_list(0, &list).unwrap();
    assert_eq!(session.text(0), "");
    let numbered = session
        .document
        .paragraph(0)
        .and_then(|p| p.properties.as_ref())
        .and_then(|props| props.numbering.as_ref())
        .is_some();
    assert!(numbered);

    let mut session = Session::with(&["the 2nd "]);
    let fixes = corrections(&session.text(0), 8, &options);
    session.apply_fixes(0, &fixes, 8).unwrap();
    assert_eq!(session.text(0), "the 2nd ");
    let raised = session
        .document
        .paragraph(0)
        .unwrap()
        .runs
        .iter()
        .any(|run| {
            run.text == "nd"
                && run
                    .properties
                    .as_ref()
                    .and_then(|props| props.baseline.as_deref())
                    == Some("superscript")
        });
    assert!(
        raised,
        "{:?}",
        session
            .document
            .paragraph(0)
            .unwrap()
            .runs
            .iter()
            .map(|r| (
                &r.text,
                r.properties.as_ref().and_then(|p| p.baseline.clone())
            ))
            .collect::<Vec<_>>()
    );

    let mut session = Session::with(&["記", ""]);
    let format = on_enter("記", "", &options).unwrap();
    session.format_on_enter(0, &format).unwrap();
    assert_eq!(session.text(2), "以上");
}

#[test]
fn a_drop_moves_text_in_one_step() {
    let mut session = Session::with(&["abc def ghi"]);
    session.selection = Some(SelectionRange::new(
        TextPosition::new(0, 0),
        TextPosition::new(0, 4),
    ));
    let clip = session.copy_rich().unwrap();
    let end = session
        .drop_rich(&clip, Some(((0, 0), (0, 4))), (0, 8))
        .unwrap();
    assert_eq!(session.text(0), "def abc ghi");
    assert_eq!(end, (0, 8));
}

/// Dragging or copying what No Markup shows does not bring back the deleted
/// text it hides.
#[test]
fn a_copy_leaves_out_the_text_the_view_hides() {
    let mut session = Session::with(&["甲乙消去丙丁", "消去"]);
    session.hidden = vec![6..9, 9..12];
    for (from, to, text) in [
        (0, 18, "甲乙丙丁"),
        (3, 15, "乙丙"),
        (3, 6, "乙"),
        (12, 18, "丙丁"),
    ] {
        session.selection = Some(SelectionRange::new(
            TextPosition::new(0, from),
            TextPosition::new(0, to),
        ));
        assert_eq!(session.copy_rich().unwrap().plain_text(), text);
    }
    session.hidden = vec![0..3, 3..6];
    session.selection = Some(SelectionRange::new(
        TextPosition::new(1, 0),
        TextPosition::new(1, 6),
    ));
    assert_eq!(session.copy_rich().unwrap().plain_text(), "");
}

#[test]
fn a_language_is_set_and_detected() {
    use jade_docx_editor::word::language::{LanguageChoice, WordLanguage};
    let mut session = Session::with(&["日本語 and English"]);
    let length = session.text(0).len();
    session
        .set_language(
            (0, 0),
            (0, length),
            &LanguageChoice {
                language: "en-US".to_string(),
                no_proof: false,
                detect: true,
            },
        )
        .unwrap();
    assert_eq!(session.language_at((0, 0)).as_deref(), Some("ja-JP"));
    assert_eq!(session.language_at((0, 12)).as_deref(), Some("en-US"));
    session
        .set_language(
            (0, 0),
            (0, length),
            &LanguageChoice {
                language: "en-GB".to_string(),
                no_proof: true,
                detect: false,
            },
        )
        .unwrap();
    assert_eq!(session.language_at((0, 12)).as_deref(), Some("en-GB"));
}

/// The search leaves out the paragraphs that cannot hold a match; it finds
/// what a search of the whole text does, but for the marks that end a cell or
/// are in front of one.
#[test]
fn a_search_finds_what_is_in_the_whole_text() {
    let bytes = include_bytes!("../../../public/fixtures/yokohama.docx");
    let session = Session {
        document: block_on(WordDocument::load(bytes, &Options::default())).expect("load"),
        selection: None,
        executor: CommandExecutor::new(),
        hidden: Default::default(),
        hidden_mark: None,
    };
    let document = &session.document;
    let exact = SearchOptions {
        match_case: true,
        match_width: true,
        match_kana: true,
        ..SearchOptions::default()
    };
    let whole = SearchOptions {
        whole_word: true,
        ignore_whitespace: true,
        ..SearchOptions::default()
    };
    for (query, options) in [
        ("横浜", SearchOptions::default()),
        ("（１", SearchOptions::default()),
        ("ヨリ", SearchOptions::default()),
        ("より", exact),
        ("1", whole),
        ("。^p", SearchOptions::default()),
        ("^p第", SearchOptions::default()),
        ("存在しない語", SearchOptions::default()),
    ] {
        let paragraphs = scope_paragraphs(document, options.scope);
        let text_of = |index| {
            let runs = &document.paragraph(index).map(|paragraph| &paragraph.runs);
            let runs = runs.iter().flat_map(|runs| runs.iter());
            runs.map(|run| run.text.as_str()).collect::<String>()
        };
        let flat = FlatText::build(&paragraphs, text_of, &options, None);
        let pattern = Pattern::compile(query, &options).expect("a query");
        let at_a_table = |start: usize, end: usize| {
            let next = (start + 1).min(document.paragraph_count() - 1);
            query.contains("^p")
                && [start, end, next]
                    .into_iter()
                    .any(|index| document.paragraph_is_in_table(index))
        };
        let expected: Vec<_> = find_in(&flat.chars, &pattern, &options)
            .iter()
            .map(|found| (flat.places[found.start], flat.end_place(found.end)))
            .filter(|(start, end)| !at_a_table(start.0, end.0))
            .collect();
        let hits = session.search(query, &options).expect("a query");
        let found: Vec<_> = (hits.iter().map(|hit| (hit.start, hit.end)))
            .filter(|(start, end)| !at_a_table(start.0, end.0))
            .collect();
        assert_eq!(found, expected, "{query}");
        assert_eq!(found.is_empty(), query == "存在しない語", "{query}");
    }
}

/// Paragraphs joined by a hidden mark read as one line: the word goes on from
/// a paragraph that does not hold the query's first letter.
#[test]
fn a_whole_word_begins_in_the_paragraph_before_a_hidden_mark() {
    let mut session = Session::with(&["x", "cat z", "cat"]);
    session.hidden_mark = Some(0);
    let options = SearchOptions {
        whole_word: true,
        ..SearchOptions::default()
    };
    let hits = session.search("cat", &options).unwrap();
    let starts: Vec<_> = hits.iter().map(|hit| hit.start).collect();
    assert_eq!(starts, [(2, 0)]);
}

/// What the search reads as one character (a note mark, a picture) is not text: what replaces a match around it leaves it in place.
#[test]
fn a_replacement_leaves_the_notes_and_objects_of_the_match() {
    let picture = r#"<w:r><w:drawing><wp:inline><wp:extent cx="190500" cy="95250"/><wp:docPr id="7" name="Picture 7"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="7" name="Picture 7"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId10"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="190500" cy="95250"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;
    let body = format!(
        "<w:p><w:r><w:t>第1条の規定</w:t></w:r></w:p>\
         <w:p><w:r><w:t>甲</w:t></w:r>{picture}<w:r><w:t>乙丙</w:t></w:r></w:p><w:sectPr/>"
    );
    let bytes = common::package(&body, &[("image1.png", common::png())]);
    for (query, template, shown, kept) in [
        ("条*の", "【^&】", "第1【条*の】規定/甲#乙丙", true),
        ("(条)(*)の", "\\2\\1", "第1*条規定/甲#乙丙", true),
        ("(条*)(の)", "\\2\\1\\1", "第1の条*条規定/甲#乙丙", true),
        ("条*の", "^5X^2", "第1X規定/甲#乙丙", false),
        ("甲?", "^&！", "第1条*の規定/甲#！乙丙", true),
        ("?乙", "（^&^p", "第1条*の規定/甲（#乙/丙", true),
    ] {
        let mut session = Session::with(&[]);
        session.document = common::load(&bytes);
        session
            .apply_command(
                HeadlessCommand::InsertFootnote {
                    paragraph: 0,
                    offset: "第1条".len(),
                    text: "注記".to_string(),
                },
                false,
            )
            .unwrap();
        let notes = session.shown_text(0).as_str().matches('\u{2}').count();
        assert_eq!(notes, 1);
        assert_eq!(
            session
                .replace_every(query, template, &wildcards())
                .unwrap(),
            1
        );
        let saved = common::load(&session.document.export_docx().expect("saves"));
        for document in [&session.document, &saved] {
            let text: Vec<String> = (0..document.paragraph_count())
                .filter_map(|index| document.paragraph(index))
                .map(|paragraph| {
                    (paragraph.runs.iter())
                        .map(|run| {
                            if !run.footnote_reference_ids.is_empty() {
                                "*"
                            } else if run.image.is_some() {
                                "#"
                            } else {
                                run.text.as_str()
                            }
                        })
                        .collect()
                })
                .filter(|text: &String| !text.contains("注記"))
                .collect();
            assert_eq!(text.join("/"), shown, "{query} -> {template}");
        }
        let xml = common::part(
            &session.document.export_docx().unwrap(),
            "word/document.xml",
        );
        assert_eq!(xml.contains("<w:footnoteReference "), kept, "{query}");
        assert_eq!(xml.matches("<w:drawing>").count(), 1, "{query}");
    }
}

#[test]
fn a_replacement_that_would_move_a_note_changes_nothing() {
    for (body, query, template) in [
        ("甲{}乙{}丙", "(甲*)(乙*)丙", "\\2\\1"),
        ("甲{}乙{}丙", "甲(?)乙(?)", "\\2、\\1"),
    ] {
        let mut session = Session::with(&[&body.replace("{}", "")]);
        for offset in ["甲乙".len(), "甲".len()] {
            let note = HeadlessCommand::InsertFootnote {
                paragraph: 0,
                offset,
                text: "注記".to_string(),
            };
            session.apply_command(note, false).unwrap();
        }
        let before = session.document.export_docx().unwrap();
        let replaced = session.replace_every(query, template, &wildcards());
        assert!(replaced.unwrap_err().contains("another order"), "{query}");
        assert_eq!(session.document.export_docx().unwrap(), before);
        // One that is there twice stays once.
        assert_eq!(
            session
                .replace_every("甲*乙", "^&^&", &wildcards())
                .unwrap(),
            1
        );
    }
}

/// The document's last paragraph mark stays, also when a group holds it.
#[test]
fn a_group_with_the_last_paragraph_mark_is_put_back() {
    for (query, template, last) in [
        ("(末尾^13)", "【\\1】", "【末尾】"),
        ("(尾)(^13)", "\\2\\1", "末尾"),
        ("末(尾^13)", "\\1\\1", "尾尾"),
    ] {
        let mut session = Session::with(&["頭", "末尾"]);
        assert_eq!(
            session
                .replace_every(query, template, &wildcards())
                .unwrap(),
            1
        );
        assert_eq!(session.document.paragraph_count(), 2, "{query}");
        assert_eq!(session.text(1), last, "{query}");
    }
}

#[test]
fn the_caret_is_behind_a_replacement_around_a_note() {
    let mut session = Session::with(&["第甲乙条"]);
    let note = HeadlessCommand::InsertFootnote {
        paragraph: 0,
        offset: "第甲".len(),
        text: "注記".to_string(),
    };
    session.apply_command(note, false).unwrap();
    let hit = session.search("甲*乙", &wildcards()).unwrap().remove(0);
    let end = session.replace_hit(&hit, "<^&>", &wildcards()).unwrap();
    let typed = HeadlessCommand::InsertText {
        paragraph: end.0,
        offset: end.1,
        text: "x".to_string(),
    };
    assert_eq!(
        session.selection.unwrap().focus,
        TextPosition::new(end.0, end.1)
    );
    session.apply_command(typed, false).unwrap();
    assert_eq!(session.text(0), "第<甲乙>x条");
}

/// The text of the body's paragraphs, with deleted text in brackets.
fn body_text(document: &WordDocument) -> String {
    let text: Vec<String> = (0..document.paragraph_count())
        .filter(|&index| document.is_body_paragraph_surface(index))
        .filter_map(|index| document.paragraph(index))
        .map(|paragraph| {
            let runs = paragraph.runs.iter().map(|run| {
                if (run.revision.as_ref()).is_some_and(|mark| mark.is_deletion()) {
                    format!("[{}]", run.text)
                } else {
                    run.text.to_string()
                }
            });
            runs.collect()
        })
        .collect();
    text.join("/")
}

/// Text that the view hides stays in the match, and what replaces the match
/// keeps its order around it.
#[test]
fn a_replacement_with_paragraph_marks_keeps_its_order_around_deleted_text() {
    let body = r#"<w:p><w:r><w:t>第氏名</w:t></w:r><w:del w:id="1" w:author="A"><w:r><w:delText>カナ</w:delText></w:r></w:del><w:r><w:t>住所 以下</w:t></w:r></w:p><w:p><w:r><w:t>末</w:t></w:r></w:p><w:sectPr/>"#;
    let bold = SearchOptions {
        replace_format: FormatFilter {
            bold: Some(true),
            ..Default::default()
        },
        ..SearchOptions::default()
    };
    for (query, template, expected) in [
        ("氏名住所", "氏名^p住所", "第[カナ]氏名/住所 以下/末"),
        ("氏名住所", "氏名住所^p", "第[カナ]氏名住所/ 以下/末"),
        ("氏名住所", "^p^p", "第[カナ]// 以下/末"),
        ("氏名住所", "甲^p乙^p丙", "第[カナ]甲/乙/丙 以下/末"),
        ("以下^p", "以下^p", "第氏名[カナ]住所 以下/末"),
        ("以下^p", "以^p下^p", "第氏名[カナ]住所 以/下/末"),
        ("下^p末", "甲^p乙", "第氏名[カナ]住所 以甲/乙"),
    ] {
        for options in [&SearchOptions::default(), &bold] {
            let mut session = Session::with(&[]);
            session.document = common::load(&common::package(body, &[]));
            session.hidden = std::iter::once("第氏名".len().."第氏名カナ".len()).collect();
            assert_eq!(session.replace_every(query, template, options), Ok(1));
            assert_eq!(body_text(&session.document), expected, "{query} {template}");
        }
    }
}

/// The text of every paragraph, with what it is in when that is no body text.
fn all_text(document: &WordDocument) -> String {
    let text: Vec<String> = (0..document.paragraph_count())
        .map(|index| {
            let kind = if document.is_note_paragraph_surface(index) {
                "N:"
            } else if document.is_text_box_paragraph_surface(index) {
                "B:"
            } else {
                ""
            };
            let runs = &document.paragraph(index).unwrap().runs;
            let text: String = runs.iter().map(|run| run.text.as_str()).collect();
            format!("{kind}{text}")
        })
        .collect();
    text.join("/")
}

/// What a replacement puts behind a paragraph mark is in the same cell, text
/// box or note as the mark.
#[test]
fn a_replacement_behind_a_paragraph_mark_stays_where_the_mark_is() {
    let paragraph = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let cell = |text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{}</w:tc>"#,
            paragraph(text)
        )
    };
    let table = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>"#,
        cell("甲"),
        cell("乙")
    );
    let boxed = r#"<w:p><w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:90pt;height:60pt"><v:textbox><w:txbxContent><w:p><w:r><w:t>箱</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r><w:r><w:t>図</w:t></w:r></w:p>"#;
    let tabled = format!("{}{table}{}", paragraph("表1"), paragraph("末"));
    let boxes = format!("{boxed}{}", paragraph("次"));
    let plain = format!("{}{}", paragraph("表1"), paragraph("次"));
    let bold = SearchOptions {
        replace_format: FormatFilter {
            bold: Some(true),
            ..Default::default()
        },
        ..SearchOptions::default()
    };
    for (body, query, template, expected) in [
        (&plain, "1^p", "1^p注", "表1/注次"),
        (&plain, "1^p", "1^p注^p", "表1/注/次"),
        (&plain, "1^p", "^&注^p^p記", "表1/注//記次"),
        (&tabled, "1^p", "1^p注", "表1/注/甲/乙/末"),
        (&tabled, "1^p", "1^p注^p", "表1/注/甲/乙/末"),
        (&boxes, "箱^p", "箱^p注", "図/B:箱/B:注/次"),
        (&boxes, "図^p", "図^p注", "図/B:箱/注次"),
    ] {
        for options in [&SearchOptions::default(), &bold] {
            let mut session = Session::with(&[]);
            session.document = common::load(&common::package(&format!("{body}<w:sectPr/>"), &[]));
            assert_eq!(session.replace_every(query, template, options), Ok(1));
            assert_eq!(all_text(&session.document), expected, "{query} {template}");
        }
    }
}

/// A paragraph with a note is followed by the paragraph behind it, and not by
/// the note.
#[test]
fn a_replacement_behind_a_paragraph_mark_leaves_the_notes_of_its_paragraph() {
    for bold in [None, Some(true)] {
        let options = SearchOptions {
            replace_format: FormatFilter {
                bold,
                ..Default::default()
            },
            ..SearchOptions::default()
        };
        let mut session = Session::with(&["本文です。", "次の段落。", "末"]);
        session
            .apply_command(
                HeadlessCommand::InsertFootnote {
                    paragraph: 0,
                    offset: "本文".len(),
                    text: "注記。".into(),
                },
                false,
            )
            .unwrap();
        let before = all_text(&session.document);
        assert_eq!(session.replace_every("。^p", "。^p・", &options), Ok(2));
        let expected = (before.replace("次の", "・次の")).replace("/末", "/・末");
        assert_eq!(all_text(&session.document), expected);
        let note = (0..session.document.paragraph_count())
            .filter(|&index| session.document.is_note_paragraph_surface(index))
            .flat_map(|index| session.document.paragraph(index).unwrap().runs.clone());
        for run in note {
            let run = run.properties.and_then(|properties| properties.bold);
            assert_ne!(run, Some(true));
        }
    }
}

/// The end of a table cell is no paragraph mark to a search, and a match does
/// not go on from one cell to the next.
#[test]
fn a_search_does_not_leave_the_cell_it_is_in() {
    let paragraph = |text: &str| match text {
        "" => "<w:p/>".to_string(),
        _ => format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"),
    };
    let cell = |texts: &[&str]| {
        let paragraphs: String = texts.iter().map(|text| paragraph(text)).collect();
        format!(r#"<w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{paragraphs}</w:tc>"#)
    };
    let body = format!(
        r#"{}<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>{}{}<w:sectPr/>"#,
        paragraph("前"),
        cell(&["甲", "", "乙"]),
        cell(&[""]),
        paragraph("後"),
        paragraph("")
    );
    let wildcards = SearchOptions {
        wildcards: true,
        ..SearchOptions::default()
    };
    let plain = SearchOptions::default();
    for (query, template, options, count, expected) in [
        ("^p^p", "^p", &plain, 2, "前/甲/乙//後/"),
        ("^13{2,}", "^p", &wildcards, 2, "前/甲/乙//後/"),
        ("乙^p", "丙", &plain, 0, "前/甲//乙//後/"),
        ("乙^p^p", "丙", &plain, 0, "前/甲//乙//後/"),
        ("前^p甲", "丙", &plain, 0, "前/甲//乙//後/"),
        ("甲^p^p乙", "丙", &plain, 1, "前/丙//後/"),
    ] {
        let mut session = Session::with(&[]);
        session.document = common::load(&common::package(&body, &[]));
        assert_eq!(
            session.replace_every(query, template, options),
            Ok(count),
            "{query}"
        );
        assert_eq!(all_text(&session.document), expected, "{query}");
    }
}

/// A replacement that leaves a paragraph empty can have a format too.
#[test]
fn a_formatted_replacement_can_leave_no_text_in_a_paragraph() {
    let bold = SearchOptions {
        replace_format: FormatFilter {
            bold: Some(true),
            ..Default::default()
        },
        ..SearchOptions::default()
    };
    for (query, template, expected) in [
        ("^p^p", "^p", "本。/次"),
        ("。^p", "^p", "本//次"),
        ("^p", "^p", "本。//次"),
        ("^p", "^&", "本。//次"),
    ] {
        let mut session = Session::with(&["本。", "", "次"]);
        assert!(session.replace_every(query, template, &bold).is_ok());
        assert_eq!(
            all_text(&session.document),
            expected,
            "{query} -> {template}"
        );
    }
}

/// What a match in the body gets stays out of a text box of the same paragraph
/// that has a match of its own.
#[test]
fn replacements_in_a_text_box_and_around_it_keep_apart() {
    let body = r#"<w:p><w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:90pt;height:60pt"><v:textbox><w:txbxContent><w:p><w:r><w:t>箱。</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r><w:r><w:t>図。</w:t></w:r></w:p><w:p><w:r><w:t>次</w:t></w:r></w:p><w:sectPr/>"#;
    for bold in [None, Some(true)] {
        let options = SearchOptions {
            replace_format: FormatFilter {
                bold,
                ..Default::default()
            },
            ..SearchOptions::default()
        };
        let mut session = Session::with(&[]);
        session.document = common::load(&common::package(body, &[]));
        assert_eq!(session.replace_every("。^p", "。^p・", &options), Ok(2));
        assert_eq!(all_text(&session.document), "図。/B:箱。/B:・/・次");
    }
}

/// The caret stays where the replacement ends.
#[test]
fn the_caret_stays_in_front_of_a_mark_that_a_replacement_keeps() {
    let mut session = Session::with(&["本文。", "次"]);
    session
        .apply_command(
            HeadlessCommand::InsertFootnote {
                paragraph: 0,
                offset: "本".len(),
                text: "注記".into(),
            },
            false,
        )
        .unwrap();
    let options = SearchOptions::default();
    let hit = session.search("。^p", &options).unwrap().remove(0);
    let at = session.replace_hit(&hit, "Z", &options).unwrap();
    assert!(!session.document.is_note_paragraph_surface(at.0), "{at:?}");
    session
        .apply_command(
            HeadlessCommand::InsertText {
                paragraph: at.0,
                offset: at.1,
                text: "K".into(),
            },
            false,
        )
        .unwrap();
    assert!(
        all_text(&session.document).contains("ZK"),
        "{}",
        all_text(&session.document)
    );
}

/// A text box with a paragraph, a table and a paragraph, as the run of a body
/// paragraph.
fn box_with_a_table() -> String {
    let paragraph = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let cell = |text: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:tcW w:w="900" w:type="dxa"/></w:tcPr>{}</w:tc>"#,
            paragraph(text)
        )
    };
    format!(
        r#"<w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:90pt;height:60pt"><v:textbox><w:txbxContent>{}<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="900"/><w:gridCol w:w="900"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl><w:p/></w:txbxContent></v:textbox></v:shape></w:pict></w:r>"#,
        paragraph("箱"),
        cell("い"),
        cell("う")
    )
}

/// Removing blank lines leaves a text box with a table as it is: no match goes
/// over the table, and a deletion behind the box does not reach into it.
#[test]
fn a_table_in_a_text_box_stays_when_blank_lines_go() {
    let hosted = |text: &str| {
        format!(
            "<w:p>{}<w:r><w:t>{text}</w:t></w:r></w:p>",
            box_with_a_table()
        )
    };
    let body = format!(
        "{}<w:p/><w:p><w:r><w:t>次</w:t></w:r></w:p><w:sectPr/>",
        hosted("案内")
    );
    let options = SearchOptions::default();
    for (recorded, bold) in [
        (false, None),
        (true, None),
        (false, Some(true)),
        (true, Some(true)),
    ] {
        let options = SearchOptions {
            replace_format: FormatFilter {
                bold,
                ..Default::default()
            },
            ..options.clone()
        };
        let mut session = Session::with(&[]);
        session.document = common::load(&common::package(&body, &[]));
        if recorded {
            let author = jade_docx_editor::word_document::RevisionSession {
                author: Some("M".into()),
                ..Default::default()
            };
            session.document.set_revision_session(Some(author));
        }
        assert_eq!(session.replace_every("^p^p", "^p", &options), Ok(1));
        if recorded {
            (session.document.accept_revisions(None, None, None, None)).unwrap();
        }
        assert_eq!(
            all_text(&session.document),
            "案内/B:箱/B:い/B:う/B:/次",
            "recorded: {recorded}, bold: {bold:?}"
        );
    }
}

/// A recorded deletion takes the text boxes in it whole, one at the end of a
/// paragraph in front of a table too, and accepting it takes the tables it
/// went over and no other.
#[test]
fn a_recorded_deletion_takes_its_text_boxes_and_its_tables_only() {
    let paragraph = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    let table = |text: &str| {
        format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr>{}</w:tc></w:tr></w:tbl>"#,
            paragraph(text)
        )
    };
    let boxed = format!("<w:p>{}</w:p>", box_with_a_table());
    let behind = format!("<w:p><w:r><w:t>前</w:t></w:r>{}</w:p>", box_with_a_table());
    for (body, first, last, expected) in [
        (
            format!(
                "{boxed}{}{}{}{}{}",
                paragraph("後"),
                table("甲"),
                paragraph("中"),
                table("春"),
                paragraph("末")
            ),
            (0, 0),
            "中",
            "中/春/末",
        ),
        (
            format!("{behind}{}{}", table("甲"), paragraph("末")),
            (0, 0),
            "末",
            "末",
        ),
        // The caret is behind the box.
        (
            format!("{behind}{}{}", table("甲"), paragraph("末")),
            (0, usize::MAX),
            "末",
            "前末/B:箱/B:い/B:う/B:",
        ),
    ] {
        let mut session = Session::with(&[]);
        session.document = common::load(&common::package(&format!("{body}<w:sectPr/>"), &[]));
        let author = jade_docx_editor::word_document::RevisionSession {
            author: Some("M".into()),
            ..Default::default()
        };
        session.document.set_revision_session(Some(author));
        let text = |index| -> String {
            let runs = &session.document.paragraph(index).unwrap().runs;
            runs.iter().map(|run| run.text.as_str()).collect()
        };
        let last = (0..session.document.paragraph_count())
            .rfind(|&index| text(index) == last)
            .unwrap();
        let from = (first.1).min(session.document.rendered_paragraph_len(first.0));
        session
            .apply_command(
                HeadlessCommand::ReplaceRange {
                    start_paragraph: first.0,
                    start_offset: from,
                    end_paragraph: last,
                    end_offset: 0,
                    text: String::new(),
                },
                false,
            )
            .unwrap();
        (session.document.accept_revisions(None, None, None, None)).unwrap();
        assert_eq!(all_text(&session.document), expected);
    }
}
