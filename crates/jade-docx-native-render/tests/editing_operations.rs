//! Deleting and splitting, the operations a keyboard needs beyond typing.

mod common;
use common::{
    open_bytes, open_contract, open_fixture, paragraph_on_first_page,
    yokohama_without_floating_shape,
};

#[test]
fn backspace_removes_the_character_before_the_caret() {
    let mut document = open_contract();
    document.insert_text(6, 0, "日本語", 1).expect("insert");
    let before = document.paragraph_text(6).expect("text");
    assert!(before.starts_with("日本語"));

    // Offset is after the three characters just typed.
    document
        .delete_text(6, "日本語".len(), true, 1, 1)
        .expect("backspace");

    let after = document.paragraph_text(6).expect("text");
    assert!(
        after.starts_with("日本") && !after.starts_with("日本語"),
        "backspace did not remove exactly one character: {after:?}"
    );
}

/// Counted in characters, not bytes. Deleting three bytes off a Japanese
/// character would leave a broken one, and the paragraph would still "change".
#[test]
fn backspace_removes_one_character_not_one_byte() {
    let mut document = open_contract();
    let original = document.paragraph_text(6).expect("text");
    document.insert_text(6, 0, "あ", 1).expect("insert");

    document
        .delete_text(6, "あ".len(), true, 1, 1)
        .expect("backspace");

    assert_eq!(
        document.paragraph_text(6).expect("text"),
        original,
        "one backspace after one character did not restore the paragraph"
    );
}

#[test]
fn forward_delete_removes_the_character_after_the_caret() {
    let mut document = open_contract();
    document.insert_text(6, 0, "日本語", 1).expect("insert");

    document.delete_text(6, 0, false, 1, 1).expect("delete");

    let after = document.paragraph_text(6).expect("text");
    assert!(
        after.starts_with("本語"),
        "forward delete did not remove the leading character: {after:?}"
    );
}

#[test]
fn a_paragraph_break_splits_the_paragraph_in_two() {
    let mut document = open_contract();
    let original = document.paragraph_text(6).expect("text");
    let split_at: usize = original.chars().take(4).map(char::len_utf8).sum();
    let (head, tail) = original.split_at(split_at);

    document.insert_paragraph_break(6, split_at).expect("break");

    assert_eq!(document.paragraph_text(6).as_deref(), Some(head));
    assert_eq!(
        document.paragraph_text(7).as_deref(),
        Some(tail),
        "the remainder did not become the next paragraph"
    );
}

/// A break re-flows everything below it, so the page count can change — which
/// is why it is not bounded to the visible page.
#[test]
fn many_paragraph_breaks_still_render_every_page() {
    let mut document = open_contract();
    let pages_before = document.page_count();

    for _ in 0..30 {
        document.insert_paragraph_break(6, 0).expect("break");
    }

    assert!(
        document.page_count() >= pages_before,
        "pages went backwards: {pages_before} -> {}",
        document.page_count()
    );
    let last = document.page_count() - 1;
    let inked = document
        .page_pixels(last)
        .expect("last page pixels")
        .0
        .chunks_exact(4)
        .filter(|px| px[0] < 200)
        .count();
    assert!(inked > 0, "the last page is blank after re-flowing");
}

/// A repaint bounded to page 1 must not make the document one page long.
///
/// Pages are surfaces on the host, and a bounded render stops paginating at the
/// bound. Counting the surfaces it produced would shrink a three-page document
/// to one the moment someone typed on page 1 — and the page list is what the
/// shell draws its sidebar from.
#[test]
fn typing_on_page_one_does_not_shrink_the_page_count() {
    let mut document = open_contract();
    let before = document.page_count();
    assert!(before > 1, "the fixture needs more than one page");
    let paragraph = paragraph_on_first_page(&mut document);

    document.insert_text(paragraph, 0, "あ", 1).expect("insert");

    assert_eq!(document.page_count(), before, "the page count shrank");
}

#[test]
fn stable_typing_keeps_later_carets_and_matches_a_full_repaint() {
    let mut document = open_contract();
    let paragraph = paragraph_on_first_page(&mut document);
    let pages = document.page_count();
    let (later, later_rect) = (0..document.paragraph_count())
        .rev()
        .find_map(|index| document.position_rect(index, 0).map(|rect| (index, rect)))
        .unwrap();
    assert!(document.page_and_offset(later_rect.document_y).0 > 0);

    for iteration in 0..3 {
        // Force selection registration to start from zero. A stable bounded
        // edit still has to preserve the carets on later pages.
        document.renderer().mark_full_repaint();
        document.insert_text(paragraph, 0, "a", 1).unwrap();
        assert!(document
            .renderer()
            .last_completed_pagination_edit_preserved());
        assert_eq!(document.page_count(), pages);
        assert_eq!(
            document.position_rect(later, 0),
            Some(later_rect),
            "iteration {iteration}, edited paragraph {paragraph}, later paragraph {later}"
        );
    }

    let incremental = document.page_pixels(0).unwrap();
    document.repaint_all().unwrap();
    assert!(
        incremental == document.page_pixels(0).unwrap(),
        "stable typing differs from a full repaint"
    );
    assert_eq!(document.position_rect(later, 0), Some(later_rect));
}

#[test]
fn typing_that_wraps_matches_a_full_repaint() {
    let mut document = open_contract();
    let paragraph = paragraph_on_first_page(&mut document);
    // Change paragraph height so the stable-geometry shortcut must fall back.
    document
        .insert_text(paragraph, 0, &"あ".repeat(300), 1)
        .unwrap();
    assert!(!document
        .renderer()
        .last_completed_pagination_edit_preserved());
    let incremental = document.page_pixels(0).unwrap();
    document.repaint_all().unwrap();
    assert!(
        incremental == document.page_pixels(0).unwrap(),
        "typing that wraps differs from a full repaint"
    );
}

#[test]
fn stable_body_typing_keeps_later_table_editing_metadata() {
    let mut document = open_bytes(&yokohama_without_floating_shape());
    // The node ids in the metadata come with the round-trip tree, which the
    // shell's idle pass builds after open.
    document.ensure_roundtrip_xml().unwrap();
    let before = serde_json::to_value((
        document.renderer().table_resize_metadata(),
        document.renderer().cell_layouts_debug_ref(),
    ))
    .unwrap();
    assert!(!document.renderer().cell_layouts_debug_ref().is_empty());

    document.insert_text(6, 0, "あ", 1).unwrap();
    assert!(document
        .renderer()
        .last_completed_pagination_edit_preserved());
    let after = serde_json::to_value((
        document.renderer().table_resize_metadata(),
        document.renderer().cell_layouts_debug_ref(),
    ))
    .unwrap();
    assert!(before == after, "later table editing metadata was lost");
}

#[test]
fn stable_body_typing_keeps_empty_cell_caret_origin() {
    use std::io::{Cursor, Write};

    // An empty cell uses the full cell for hit testing but starts its caret
    // inside the padding. Saving only paragraph lines loses that distinction.
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, xml) in [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:r><w:t>before</w:t></w:r></w:p>
            <w:tbl><w:tblPr><w:tblW w:w="6000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr>
            <w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:tc>
            <w:tcPr><w:tcW w:w="6000" w:type="dxa"/><w:tcMar><w:left w:w="480" w:type="dxa"/></w:tcMar></w:tcPr><w:p/>
            </w:tc></w:tr></w:tbl><w:p><w:r><w:t>after</w:t></w:r></w:p>
            <w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>
            </w:body></w:document>"#,
        ),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let mut document = common::open_bytes(&bytes);
    assert_eq!(document.paragraph_text(1).as_deref(), Some(""));
    let before = document.position_rect(1, 0).expect("empty cell caret");
    assert!(before.x > document.renderer().cell_layouts_debug_ref()[0].left + 20.0);

    for _ in 0..3 {
        document.insert_text(0, 0, "a", 1).unwrap();
        assert!(document
            .renderer()
            .last_completed_pagination_edit_preserved());
        assert_eq!(document.position_rect(1, 0), Some(before));
    }
}

#[test]
fn stable_typing_matches_reopening_and_survives_undo_redo() {
    for fixture in ["contract", "nda", "yokohama"] {
        let mut document = if fixture == "yokohama" {
            open_bytes(&yokohama_without_floating_shape())
        } else {
            open_fixture(&format!("public/fixtures/{fixture}.docx"))
        };
        let paragraph = (6..document.paragraph_count())
            .chain(0..document.paragraph_count().min(6))
            .find(|&index| {
                document
                    .paragraph_text(index)
                    .is_some_and(|text| !text.is_empty())
                    && document
                        .position_rect(index, 0)
                        .is_some_and(|rect| document.page_and_offset(rect.document_y).0 == 0)
            })
            .expect("nonempty paragraph on page one");
        let before = document.page_pixels(0).unwrap();
        let pages = document.page_count();
        let text = document.paragraph_text(paragraph).unwrap();
        let later = document.paragraph_count() - 1;
        let later_rect = document.position_rect(later, 0);

        document.insert_text(paragraph, 0, "あ", 1).unwrap();
        assert!(
            document
                .renderer()
                .last_completed_pagination_edit_preserved(),
            "{fixture}: stable pagination was not exercised"
        );
        let edited = document.page_pixels(0).unwrap();
        assert!(before != edited, "{fixture}: typing did not change pixels");
        assert_eq!(document.page_count(), pages, "{fixture}");
        assert_eq!(document.position_rect(later, 0), later_rect, "{fixture}");

        // Use a fresh renderer as well as the full-repaint oracle: reusing this
        // renderer's caches could hide stale drawing commands or layout data.
        let mut reopened = common::open_bytes(&document.export_docx().unwrap());
        assert!(
            edited == reopened.page_pixels(0).unwrap(),
            "{fixture}: reopened pixels"
        );
        assert_eq!(
            reopened.page_count(),
            pages,
            "{fixture}: reopened page count"
        );
        assert_eq!(reopened.position_rect(later, 0), later_rect, "{fixture}");

        document.undo().unwrap();
        assert!(
            document.page_pixels(0).unwrap() == before,
            "{fixture}: undo pixels"
        );
        assert_eq!(
            document.paragraph_text(paragraph).unwrap(),
            text,
            "{fixture}"
        );
        assert_eq!(document.page_count(), pages, "{fixture}: undo page count");
        assert_eq!(
            document.position_rect(later, 0),
            later_rect,
            "{fixture}: undo caret"
        );

        document.redo().unwrap();
        assert!(
            document.page_pixels(0).unwrap() == edited,
            "{fixture}: redo pixels"
        );
        assert_eq!(document.page_count(), pages, "{fixture}: redo page count");
        assert_eq!(
            document.position_rect(later, 0),
            later_rect,
            "{fixture}: redo caret"
        );
    }
}
