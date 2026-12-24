//! Where Word for Mac puts a manual page break that needs no page of its own.

use super::recording_host::recording_renderer;
use super::*;
use jade_docx_layout::line_metrics::{
    set_word_layout_platform, word_layout_platform, WordLayoutPlatform,
};

const PAGE_BREAK: &str = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;

/// The page count on Mac of `body_xml` in 20pt exact lines.
fn mac_pages(body_xml: &str, split_break_and_mark: bool) -> usize {
    let spacing =
        r#"<w:pPr><w:spacing w:before="0" w:after="0" w:line="400" w:lineRule="exact"/></w:pPr>"#;
    let data = super::section_tests::build_docx_with_body(
        &body_xml.replace("<w:p>", &format!("<w:p>{spacing}")),
    );
    let word_doc = futures::executor::block_on(crate::word_document::WordDocument::load(
        &data,
        &Options::default(),
    ))
    .expect("load");
    let mut document = word_doc
        .document
        .as_ref()
        .expect("document")
        .as_ref()
        .clone();
    document
        .compat
        .options
        .push(("splitPgBreakAndParaMark".into(), split_break_and_mark));
    document.east_asian_line_breaking.compatibility_mode = Some(14);
    let previous = word_layout_platform();
    set_word_layout_platform(WordLayoutPlatform::Mac);
    let mut renderer = recording_renderer();
    let result = renderer.render(&document, &Options::default());
    set_word_layout_platform(previous);
    result.expect("render");
    renderer.resolved_total_page_count()
}

fn text(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

#[test]
fn mac_page_break_ending_the_document_adds_no_page() {
    let body = format!("{}{PAGE_BREAK}", text("A"));
    assert_eq!(mac_pages(&body, false), 1);
    assert_eq!(mac_pages(&body, true), 2);
    // Only the last break is absorbed.
    let body = format!("{}{PAGE_BREAK}{PAGE_BREAK}", text("A"));
    assert_eq!(mac_pages(&body, false), 2);
    let body = format!("{}{PAGE_BREAK}{}", text("A"), text("B"));
    assert_eq!(mac_pages(&body, false), 2);
}

#[test]
fn mac_page_break_ending_a_section_shares_the_next_sections_page() {
    let section_break = r#"<w:p><w:pPr><w:sectPr/></w:pPr><w:r><w:br w:type="page"/></w:r></w:p>"#;
    let body = format!("{}{section_break}{}", text("A"), text("B"));
    assert_eq!(mac_pages(&body, false), 2);
    assert_eq!(mac_pages(&body, true), 3);
}

/// 36 lines of 18pt fit on a page of this section.
const GRID: &str = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1985" w:right="1701" w:bottom="1701" w:left="1701" w:header="851" w:footer="992" w:gutter="0"/><w:docGrid w:type="lines" w:linePitch="360"/></w:sectPr>"#;

#[test]
fn mac_page_break_without_room_moves_to_the_next_page_and_breaks_there() {
    let lines_per_page = (1..200)
        .find(|&count| mac_pages(&text("A").repeat(count + 1), false) == 2)
        .expect("a full page");
    for (count, pages) in [(lines_per_page - 1, 2), (lines_per_page, 3)] {
        let body = format!("{}{PAGE_BREAK}{}", text("A").repeat(count), text("B"));
        assert_eq!(mac_pages(&body, false), pages, "{count} lines before");
    }
    for (count, pages) in [(33, 2), (34, 2), (35, 2), (36, 3)] {
        let body = format!("{}{PAGE_BREAK}{}{GRID}", "<w:p/>".repeat(count), text("B"));
        assert_eq!(mac_pages(&body, false), pages, "{count} grid lines before");
    }
}

#[test]
fn mac_page_break_before_text_breaks_once_at_the_page_foot() {
    let broken = r#"<w:p><w:r><w:br w:type="page"/><w:t>B</w:t></w:r></w:p>"#;
    for count in 33..=36 {
        let body = format!("{}{broken}{GRID}", "<w:p/>".repeat(count));
        assert_eq!(mac_pages(&body, false), 2, "{count} lines before");
    }
}

/// Neither the space before nor `w:keepNext` takes the break to another page.
#[test]
fn mac_page_break_before_text_needs_no_room() {
    for properties in [
        r#"<w:spacing w:before="360" w:line="360" w:lineRule="exact"/>"#,
        r#"<w:keepNext/><w:spacing w:before="0" w:line="360" w:lineRule="exact"/>"#,
        r#"<w:keepNext/><w:spacing w:before="360" w:line="360" w:lineRule="exact"/>"#,
    ] {
        let broken = format!(
            r#"<w:p w:rsidR="00000001"><w:pPr>{properties}</w:pPr><w:r><w:br w:type="page"/><w:t>B</w:t></w:r></w:p>"#
        );
        for count in 33..=36 {
            let body = format!("{}{broken}{}{GRID}", "<w:p/>".repeat(count), text("C"));
            assert_eq!(
                mac_pages(&body, false),
                2,
                "{count} lines before {properties}"
            );
        }
    }
}
