//! Word leaves out automatic spacing at the edges of field results and links
//! in some documents. Those an edit puts in are laid out as they reopen.

use jade_docx_editor::commands::hyperlink::{InsertHyperlinkCommand, RemoveHyperlinkCommand};
use jade_docx_editor::commands::insert_field::InsertFieldCommand;
use jade_docx_editor::word_document::WordDocument;
use jade_docx_headless_api::HeadlessFieldKind;
use jade_docx_layout::line_metrics::{set_word_layout_platform, WordLayoutPlatform};
use jade_docx_layout::selection::{SelectionRange, TextPosition};

mod common;
use common::Session;

/// The text of the paragraph that is in a field's result or a link.
fn marked(document: &WordDocument) -> String {
    let runs = &document.paragraph(0).unwrap().runs;
    runs.iter()
        .filter(|run| run.is_in_field_result())
        .map(|run| run.cached_display_text())
        .collect()
}

#[test]
fn a_new_field_or_link_is_spaced_as_it_reopens() {
    let range =
        |start, end| SelectionRange::new(TextPosition::new(0, start), TextPosition::new(0, end));
    for (platform, in_result) in [
        (WordLayoutPlatform::Windows, true),
        // This document keeps the spacing on a Mac.
        (WordLayoutPlatform::Mac, false),
    ] {
        set_word_layout_platform(platform);
        let expect = |text: &'static str| if in_result { text } else { "" };
        let mut session = Session::open("<w:p><w:r><w:t>漢字link字</w:t></w:r></w:p>", &[]);
        session.run(Box::new(InsertHyperlinkCommand::new(
            range(6, 10),
            None,
            "https://example.com/".to_string(),
            None,
        )));
        assert_eq!(marked(&session.document), expect("link"));
        assert_eq!(marked(&session.reopened()), expect("link"));

        session.run(Box::new(RemoveHyperlinkCommand::new(range(6, 10))));
        assert_eq!(marked(&session.document), "");
        assert_eq!(marked(&session.reopened()), "");

        session.run(Box::new(
            InsertFieldCommand::new(range(3, 3), HeadlessFieldKind::Date, "2026/01/01".into())
                .with_format(Some("yyyy/MM/dd".into())),
        ));
        assert_eq!(marked(&session.document), expect("2026/01/01"));
        assert_eq!(marked(&session.reopened()), expect("2026/01/01"));
    }
}
