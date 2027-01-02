//! A ruby keeps the tracked changes in its base, and a shape put inside a
//! date does not split the date's field.

use jade_docx_editor::commands::insert_field::InsertFieldCommand;
use jade_docx_editor::commands::set_ruby::SetRubyCommand;
use jade_docx_headless_api::{HeadlessFieldKind, HeadlessRuby};
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use jade_docx_reader::document::Run;

mod common;
use common::Session;

fn revisions(runs: &[Run]) -> Vec<(String, bool)> {
    runs.iter()
        .filter(|run| !run.text.is_empty())
        .map(|run| {
            let deleted = run.revision.as_ref().is_some_and(|mark| mark.is_deletion());
            (run.text.clone(), deleted)
        })
        .collect()
}

#[test]
fn a_ruby_over_a_tracked_deletion_keeps_it() {
    const BODY: &str = r#"<w:p><w:r><w:t>漢</w:t></w:r><w:del w:id="7" w:author="A"><w:r><w:delText>削</w:delText></w:r></w:del><w:ins w:id="8" w:author="B"><w:r><w:t>字</w:t></w:r></w:ins></w:p>"#;
    let mut session = Session::open(BODY, &[]);
    let length = session.document.paragraph_text_len_at(0).unwrap();
    let ruby = HeadlessRuby {
        text: "かんじ".into(),
        align: None,
        size: None,
        raise: None,
        font: None,
    };
    session.run(Box::new(SetRubyCommand::new(0, 0, length, Some(ruby))));

    let xml = session.xml();
    let base = &xml[xml.find("<w:rubyBase>").unwrap()..xml.find("</w:rubyBase>").unwrap()];
    assert!(base.contains(r#"<w:del w:id="7" w:author="A">"#), "{base}");
    assert!(base.contains(r#"<w:ins w:id="8" w:author="B">"#), "{base}");
    let expected = [("漢", false), ("削", true), ("字", false)]
        .map(|(text, deleted)| (text.to_string(), deleted));
    for document in [&session.document, &session.reopened()] {
        assert_eq!(revisions(&document.paragraph(0).unwrap().runs), expected);
    }
}

/// A `w:ruby` holds no note mark: the base ends there, now as in the file.
#[test]
fn a_ruby_ends_at_a_note_mark() {
    const BODY: &str = r#"<w:p><w:r><w:t>Worl</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r><w:r><w:t>d</w:t></w:r></w:p>"#;
    let mut session = Session::open(BODY, &[]);
    let ruby = HeadlessRuby {
        text: "るび".into(),
        ..HeadlessRuby::default()
    };
    session.run(Box::new(SetRubyCommand::new(0, 0, 5, Some(ruby))));
    for document in [&session.document, &session.reopened()] {
        let bases: Vec<(String, bool)> = document
            .paragraph(0)
            .unwrap()
            .runs
            .iter()
            .filter(|run| !run.text.is_empty())
            .map(|run| {
                let properties = run.properties.as_ref();
                let ruby = properties.is_some_and(|props| props.ruby.is_some());
                (run.text.clone(), ruby)
            })
            .collect();
        assert_eq!(bases, [("Worl".into(), true), ("d".into(), false)]);
    }
}

#[test]
fn a_shape_inside_a_new_date_leaves_it_whole() {
    let mut session = Session::open("<w:p><w:r><w:t>ab</w:t></w:r></w:p>", &[]);
    session.run(Box::new(InsertFieldCommand::new(
        SelectionRange::collapsed(TextPosition::new(0, 2)),
        HeadlessFieldKind::Date,
        "2026/01/01".into(),
    )));
    let before = session.document.paragraph_text_len_at(0).unwrap();
    // No text holds the date: every place inside it is the one it is at.
    let inside = (session.document).rendered_to_model_text_position(TextPosition::new(0, 6));
    session
        .document
        .insert_text_box_at(0, inside.offset)
        .unwrap();
    assert_eq!(session.document.paragraph_text_len_at(0).unwrap(), before);
    assert_eq!(session.xml().matches(" DATE ").count(), 1);
    assert_eq!(session.xml().matches("2026/01/01").count(), 1);
    for document in [&session.document, &session.reopened()] {
        let runs = &document.paragraph(0).unwrap().runs;
        assert_eq!(runs.iter().filter(|run| run.field.is_some()).count(), 1);
        assert_eq!(runs.iter().filter(|run| run.text_box.is_some()).count(), 1);
    }
}
