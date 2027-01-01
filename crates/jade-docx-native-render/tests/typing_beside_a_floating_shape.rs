//! Typing in the paragraph that holds a floating shape, or in one the shape
//! reaches over, leaves the shape on its page.

mod common;
use common::{open_bytes, with_document};

/// Types in `paragraph` and compares every page with the reopened document.
fn type_in(bytes: &[u8], paragraph: usize) {
    let mut document = open_bytes(bytes);
    let pages = document.page_count();
    document
        .select((paragraph, 0), (paragraph, 0), pages)
        .unwrap();
    document.insert_text(paragraph, 0, "x", pages).unwrap();

    let reopened = open_bytes(&document.export_docx().unwrap());
    for page in 0..reopened.page_count() {
        let (typed, ..) = document.page_pixels(page).unwrap();
        let (opened, ..) = reopened.page_pixels(page).unwrap();
        // The caret and the selection are the only other difference.
        let different = typed
            .chunks_exact(4)
            .zip(opened.chunks_exact(4))
            .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 48))
            .count();
        assert!(
            different < 200,
            "typing in {paragraph}, page {page}: {different} pixels differ"
        );
    }
}

fn fixture() -> Vec<u8> {
    std::fs::read(common::repo_path(
        "public/fixtures/floating-inside-outside.docx",
    ))
    .unwrap()
}

/// The paragraph that holds the shape on each of the first three pages. The
/// space after it is as high as the shape.
#[test]
fn the_shape_stays_when_its_paragraph_is_typed_in() {
    for paragraph in [2, 7, 12] {
        type_in(&fixture(), paragraph);
    }
}

/// Without that space the shape reaches over the next paragraph.
#[test]
fn the_shape_stays_when_the_text_below_it_is_typed_in() {
    let close = with_document(&fixture(), |xml| {
        xml.replace(
            r#"<w:spacing w:after="1440"/>"#,
            r#"<w:spacing w:after="0"/>"#,
        )
    });
    for paragraph in [3, 7, 8, 12, 13] {
        type_in(&close, paragraph);
    }
}
