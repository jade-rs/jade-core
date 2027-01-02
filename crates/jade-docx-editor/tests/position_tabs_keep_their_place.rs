//! An absolute position tab (`w:ptab`) stays the tab it is when the text
//! around it changes, on screen and in the saved file.

use jade_docx_editor::commands::insert_footnote::InsertFootnoteCommand;
use jade_docx_editor::commands::insert_paragraph_break::InsertParagraphBreakCommand;
use jade_docx_editor::commands::insert_positional_tab::InsertPositionalTabCommand;
use jade_docx_editor::commands::insert_text::InsertTextCommand;
use jade_docx_editor::document::{PositionalTab, PositionalTabAlignment};
use jade_docx_editor::word_document::WordDocument;
use jade_docx_layout::selection::{SelectionRange, TextPosition};

mod common;
use common::Session;

/// "a", a centred position tab, "b", a right one, "c".
const BODY: &str = r#"<w:p><w:r><w:t>aa</w:t><w:ptab w:relativeTo="margin" w:alignment="center" w:leader="none"/><w:t>bb</w:t><w:ptab w:relativeTo="margin" w:alignment="right" w:leader="dot"/><w:t>cc</w:t></w:r></w:p>"#;

fn tabs(document: &WordDocument, paragraph: usize) -> Vec<(usize, PositionalTabAlignment)> {
    document
        .paragraph(paragraph)
        .and_then(|paragraph| paragraph.properties.as_ref()?.positional_tabs.as_ref())
        .into_iter()
        .flatten()
        .map(|tab| (tab.ordinal, tab.alignment))
        .collect()
}

#[track_caller]
fn expect(session: &Session, expected: &[&[(usize, PositionalTabAlignment)]]) {
    let reopened = session.reopened();
    for (paragraph, expected) in expected.iter().enumerate() {
        assert_eq!(tabs(&session.document, paragraph), *expected, "live");
        assert_eq!(tabs(&reopened, paragraph), *expected, "{}", session.xml());
    }
}

fn type_over(session: &mut Session, start: usize, end: usize, text: &str) {
    session.run(Box::new(InsertTextCommand::new(
        SelectionRange::new(TextPosition::new(0, start), TextPosition::new(0, end)),
        text.to_string(),
        None,
    )));
}

use PositionalTabAlignment::{Center, Left, Right};

#[test]
fn a_tab_typed_before_moves_the_later_ones_on() {
    let mut session = Session::open(BODY, &[]);
    type_over(&mut session, 1, 1, "\t");
    expect(&session, &[&[(1, Center), (2, Right)]]);
    session.undo();
    expect(&session, &[&[(0, Center), (1, Right)]]);
}

#[test]
fn replacing_a_position_tab_leaves_the_other() {
    let mut session = Session::open(BODY, &[]);
    type_over(&mut session, 1, 4, "x");
    expect(&session, &[&[(0, Right)]]);
    session.undo();
    expect(&session, &[&[(0, Center), (1, Right)]]);
}

#[test]
fn splitting_the_paragraph_gives_each_half_its_own() {
    for (at, first, second) in [
        (1, vec![], vec![(0, Center), (1, Right)]),
        (4, vec![(0, Center)], vec![(0, Right)]),
        (7, vec![(0, Center), (1, Right)], vec![]),
    ] {
        let mut session = Session::open(BODY, &[]);
        session.run(Box::new(InsertParagraphBreakCommand::new(
            SelectionRange::collapsed(TextPosition::new(0, at)),
        )));
        expect(&session, &[&first, &second]);
        session.undo();
        expect(&session, &[&[(0, Center), (1, Right)]]);
    }
}

#[test]
fn a_position_tab_put_right_before_another_keeps_both() {
    let mut session = Session::open(BODY, &[]);
    session.run(Box::new(InsertPositionalTabCommand::new(
        0,
        2,
        PositionalTab {
            alignment: Left,
            ..PositionalTab::default()
        },
    )));
    expect(&session, &[&[(0, Left), (1, Center), (2, Right)]]);
    session.undo();
    expect(&session, &[&[(0, Center), (1, Right)]]);
}

#[test]
fn a_position_tab_in_a_footnote_is_saved_and_undone() {
    let mut session = Session::open(BODY, &[]);
    session.run(Box::new(InsertFootnoteCommand::new(
        SelectionRange::collapsed(TextPosition::new(0, 1)),
        "note".to_string(),
    )));
    let note = session.document.paragraph_count() - 1;
    let saved_tabs = |session: &Session| {
        let file = session.document.export_docx().expect("export");
        common::part(&file, "word/footnotes.xml")
            .matches("<w:ptab ")
            .count()
    };
    let length = |document: &WordDocument| -> usize {
        let runs = &document.paragraph(note).expect("the note").runs;
        runs.iter().map(|run| run.text.len()).sum()
    };
    let before = length(&session.document);
    session.run(Box::new(InsertPositionalTabCommand::new(
        note,
        before,
        PositionalTab {
            alignment: Right,
            ..PositionalTab::default()
        },
    )));
    assert_eq!(saved_tabs(&session), 1);
    assert_eq!(tabs(&session.document, note), [(0, Right)]);
    assert_eq!(tabs(&session.reopened(), note), [(0, Right)]);
    session.undo();
    assert_eq!(saved_tabs(&session), 0);
    assert_eq!(length(&session.document), before);
}
