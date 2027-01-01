//! A floating table placed above its own position in the text is measured
//! before the text it overlaps is laid out. Typing that keeps the
//! paragraph's height must not cut that measurement short: the heading then
//! ran under the table until the document opened again.

mod common;
use common::{open_bytes, with_document};

#[test]
fn a_heading_still_wraps_around_the_table_after_it() {
    let fixture = std::fs::read(common::repo_path(
        "public/fixtures/table-floating-overlap.docx",
    ))
    .unwrap();
    // The second table, over the heading.
    let bytes = with_document(&fixture, |xml| {
        let second = xml.rfind("<w:tblpPr").expect("a floating table");
        let end = second + xml[second..].find("/>").unwrap() + 2;
        format!(
            r#"{}<w:tblpPr w:leftFromText="180" w:rightFromText="180" w:vertAnchor="page" w:horzAnchor="text" w:tblpX="760" w:tblpY="800"/>{}"#,
            &xml[..second],
            &xml[end..]
        )
    });
    let mut document = open_bytes(&bytes);
    let pages = document.page_count();
    document.select((0, 2), (0, 2), pages).unwrap();
    document.insert_text(0, 2, "x", pages).unwrap();

    let reopened = open_bytes(&document.export_docx().unwrap());
    // The page as it opens: the heading starts right of the table.
    for page in 0..reopened.page_count() {
        let (typed, ..) = document.page_pixels(page).unwrap();
        let (opened, ..) = reopened.page_pixels(page).unwrap();
        // The caret and the selection are the only other difference.
        let different = typed
            .chunks_exact(4)
            .zip(opened.chunks_exact(4))
            .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 48))
            .count();
        assert!(different < 200, "page {page}: {different} pixels differ");
    }
}
