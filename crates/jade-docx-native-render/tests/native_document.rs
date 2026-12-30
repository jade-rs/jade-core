//! Covers `NativeDocument`, the type the app actually uses.
//!
//! `keystroke_cost.rs` measures the repaint sequence written out by hand; this
//! checks the packaged version behaves the same, so the app is not relying on a
//! sequence only a benchmark ever exercised.

mod common;
#[path = "native_document/embedded_fonts.rs"]
mod embedded_fonts;
#[path = "native_document/face_line_box.rs"]
mod face_line_box;
#[path = "native_document/substitute_line_box.rs"]
mod substitute_line_box;

use jade_docx_native_render::{FaceSpec, NativeDocument};
use std::path::PathBuf;

const PAGE_WIDTH_PX: f64 = 816.0;
const PAGE_HEIGHT_PX: f64 = 1056.0;

fn repo_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

fn open_contract() -> NativeDocument {
    let bytes = std::fs::read(repo_path("public/fixtures/contract.docx")).expect("read fixture");
    open_bytes(&bytes)
}

fn open_bytes(bytes: &[u8]) -> NativeDocument {
    let regular = repo_path("fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf");
    let bold = repo_path("fonts/Noto_Sans_JP/static/NotoSansJP-Bold.ttf");
    let mut faces = Vec::new();
    for family in [
        "Noto Sans JP",
        "Times New Roman",
        "Yu Mincho",
        "MS Mincho",
        "serif",
    ] {
        faces.push(FaceSpec {
            family,
            weight: 400,
            path: &regular,
        });
        faces.push(FaceSpec {
            family,
            weight: 700,
            path: &bold,
        });
    }
    NativeDocument::open(bytes, PAGE_WIDTH_PX, PAGE_HEIGHT_PX, &faces).expect("open the document")
}

#[test]
fn opening_with_system_fonts_keeps_the_archive_based_layout() {
    use jade_docx_native_render::{system_fonts::word_document_faces, FontFace};

    let source = std::fs::read(repo_path("public/fixtures/image-inline.docx")).unwrap();
    let fallback = [FontFace {
        family: "Noto Sans JP".into(),
        weight: 400,
        italic: false,
        path: repo_path("fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf"),
        index: 0,
    }];
    let faces = word_document_faces(&source, &fallback);
    let previous =
        NativeDocument::open_with_font_faces(&source, PAGE_WIDTH_PX, PAGE_HEIGHT_PX, &faces)
            .unwrap();
    let current =
        NativeDocument::open_with_system_fonts(&source, PAGE_WIDTH_PX, PAGE_HEIGHT_PX, &fallback)
            .unwrap();
    assert!(previous.page_count() > 0);
    assert_eq!(current.page_count(), previous.page_count());
    for index in 0..previous.page_count() {
        assert!(current.page_pixels(index).unwrap() == previous.page_pixels(index).unwrap());
    }
}

#[test]
fn opening_paints_every_page() {
    let document = open_contract();

    // The browser paginates this fixture to three pages, and the native path
    // uses the same layout code.
    assert_eq!(document.page_count(), 3);

    let (pixels, width, height) = document.page_pixels(0).expect("page 1 pixels");
    // Against the box the document asked for, not a hardcoded one: this fixture
    // is A4, and a surface sized to anything else draws each page short.
    let (expected_width, expected_height) = document.layout_page_size();
    assert_eq!(
        (width, height),
        (
            expected_width.round() as i32,
            expected_height.round() as i32
        )
    );
    let inked = pixels
        .chunks_exact(4)
        .filter(|px| px[0] < 200 || px[1] < 200 || px[2] < 200)
        .count();
    assert!(inked > 5_000, "page 1 looks blank: {inked} inked pixels");
}

#[test]
fn typing_changes_the_page_it_is_typed_on() {
    let mut document = open_contract();
    let edit_paragraph = common::paragraph_on_first_page(&mut document);
    let before = document.page_pixels(0).expect("page 1 pixels").0;

    document
        .insert_text(edit_paragraph, 0, "ネイティブ", 1)
        .expect("insert and repaint");

    let after = document.page_pixels(0).expect("page 1 pixels").0;
    assert_ne!(
        before, after,
        "the page is unchanged — a bounded repaint that draws nothing would be \
         fast for the wrong reason"
    );
}

/// Typing repeatedly must stay cheap, not just be cheap once: a repaint that
/// quietly fell back to a full render would still pass the tests above.
#[test]
fn repeated_typing_stays_far_cheaper_than_the_open() {
    let mut document = open_contract();
    let edit_paragraph = common::paragraph_on_first_page(&mut document);

    let mut repaints = Vec::new();
    for _ in 0..10 {
        repaints.push(
            document
                .insert_text(edit_paragraph, 0, "あ", 1)
                .expect("insert and repaint"),
        );
    }

    // The minimum, not the median. This asserts a property of the code — that a
    // repaint is not a full render — and the fastest run is the one least
    // contaminated by whatever else the machine was doing. A median here failed
    // once simply because a build was running alongside it.
    let fastest = repaints.iter().min().copied().expect("ten repaints");

    // Loose on purpose: the claim is the order of magnitude. A full render of
    // this fixture is tens of milliseconds.
    assert!(
        fastest.as_millis() < 25,
        "fastest keystroke repaint {fastest:?} looks like a full render"
    );
}

/// Every keystroke changes the page and matches an independent full render.
/// Added text can push existing lines onto the next page, decreasing total ink.
#[test]
fn every_keystroke_matches_a_fresh_render() {
    let mut document = open_contract();
    let edit_paragraph = common::paragraph_on_first_page(&mut document);

    let original_text = document.paragraph_text(edit_paragraph).expect("paragraph");
    let mut previous = document.page_pixels(0).expect("page 1 pixels").0;
    for keystroke in 1..=5 {
        document
            .insert_text(edit_paragraph, 0, "国国国国", 1)
            .expect("insert and repaint");
        assert_eq!(
            document.paragraph_text(edit_paragraph).expect("paragraph"),
            "国国国国".repeat(keystroke) + &original_text
        );
        let current = document.page_pixels(0).expect("page 1 pixels").0;
        assert!(
            current != previous,
            "keystroke {keystroke} did not change the page"
        );
        let reopened = open_bytes(&document.export_docx().expect("export edited document"));
        let expected = reopened.page_pixels(0).expect("fresh page 1 pixels").0;
        assert!(
            current == expected,
            "keystroke {keystroke} repaint differs from a fresh render: stats {:?}, first differing byte {:?}",
            document.renderer().band_redraw_stats(),
            current.iter().zip(&expected).position(|(a, b)| a != b)
        );
        previous = current;
    }
}

/// A correct-looking full redraw must not silently replace the IME fast path.
#[test]
fn ime_updates_reuse_retained_page_pixels() {
    let mut document = open_contract();
    assert!(!document.renderer().needs_full_repaint());
    let taken_before = document.renderer().band_redraw_stats().1;
    let mut previous_len = 0;
    for text in ["に", "にほ", "にほん", "日本語", ""] {
        document.replace_range(3, 0, previous_len, text, 1).unwrap();
        assert!(!document.renderer().needs_full_repaint());
        let incremental = document.page_pixels(0).unwrap().0;
        document.repaint_all().unwrap();
        assert!(
            incremental == document.page_pixels(0).unwrap().0,
            "retained pixels differ after IME candidate {text:?}"
        );
        previous_len = text.len();
    }
    assert!(
        document.renderer().band_redraw_stats().1 > taken_before,
        "stable IME replacements should reuse the retained page outside the paragraph"
    );
}

/// IME readings grow, convert, shrink and disappear. Reusing completed
/// pagination must still repaint wrapping text and preserve undo/redo.
#[test]
fn ime_replacements_match_full_repaint_and_history() {
    let mut document = open_contract();
    let first = common::paragraph_on_first_page(&mut document);
    let later = (0..60)
        .find(|&p| {
            document
                .place_caret(p, 0)
                .is_some_and(|caret| document.page_and_offset(caret.document_y).0 == 1)
        })
        .expect("paragraph on page 2");
    for paragraph in [first, later] {
        let original = document.paragraph_text(paragraph).unwrap();
        let mut previous = String::new();
        for text in [
            "に",
            "にほん",
            "日本語",
            &"長い変換候補".repeat(30),
            "日",
            "",
        ] {
            let caret = document.place_caret(paragraph, 0).unwrap();
            let page = document.page_and_offset(caret.document_y).0;
            document
                .replace_range(paragraph, 0, previous.len(), text, page + 1)
                .unwrap();
            assert_eq!(
                document.paragraph_text(paragraph).unwrap(),
                format!("{text}{original}")
            );
            let incremental = document.page_pixels(page).unwrap().0;
            document.repaint_all().unwrap();
            assert!(
                incremental == document.page_pixels(page).unwrap().0,
                "IME update {text:?} on paragraph {paragraph} differs from full repaint: stats {:?}, first differing byte {:?}",
                document.renderer().band_redraw_stats(),
                incremental.iter().zip(document.page_pixels(page).unwrap().0).position(|(a, b)| *a != b)
            );
            document.undo().unwrap();
            assert_eq!(
                document.paragraph_text(paragraph).unwrap(),
                format!("{previous}{original}")
            );
            document.redo().unwrap();
            assert_eq!(
                document.paragraph_text(paragraph).unwrap(),
                format!("{text}{original}")
            );
            previous = text.to_owned();
        }
    }
}

/// Editing a paragraph on a later page has to draw on that page.
///
/// The repaint is bounded to a page, so the bound must follow the edit. Bounded
/// to page 1 while editing page 2, the repaint runs, reports a plausible time,
/// and redraws an unchanged page 1 — which is indistinguishable from "typing
/// does nothing" and cost a round of debugging once already.
#[test]
fn typing_on_a_later_page_matches_a_fresh_render() {
    let mut document = open_contract();

    // A paragraph on page 2, found by asking rather than assuming.
    let (page, paragraph) = (0..60)
        .find_map(|paragraph| {
            let caret = document.place_caret(paragraph, 0)?;
            let (page, _) = document.page_and_offset(caret.document_y);
            (page == 1).then_some((page, paragraph))
        })
        .expect("a paragraph on page 2");

    let before = document.page_pixels(page).expect("page pixels").0;

    // Bounded to the page being edited, as the shell does.
    document
        .insert_text(paragraph, 0, "国国国国国", page + 1)
        .expect("insert and repaint");

    let after = document.page_pixels(page).expect("edited page pixels").0;
    assert_ne!(
        after,
        before,
        "page {} did not change after editing one of its paragraphs",
        page + 1
    );
    let bytes = document.export_docx().expect("export edited document");
    let fresh = open_bytes(&bytes);
    assert_eq!(
        after,
        fresh.page_pixels(page).expect("fresh page pixels").0,
        "the later-page repaint differs from a fresh render"
    );
}

#[test]
fn a_raster_scale_paints_more_pixels_without_moving_the_layout() {
    let mut document = open_contract();
    let pages = document.page_count();
    let (page_width, page_height) = document.layout_page_size();
    let caret_before = document.place_caret(0, 0);

    assert!(document.set_raster_scale(2.0).expect("scale to 2x"));
    // Setting the same scale again is free.
    assert!(!document.set_raster_scale(2.0).expect("same scale"));

    assert_eq!(document.page_count(), pages);
    assert_eq!(document.layout_page_size(), (page_width, page_height));
    assert_eq!(document.place_caret(0, 0), caret_before);
    for page in 0..pages {
        let (pixels, width, height) = document.page_pixels(page).expect("page pixels");
        assert_eq!(
            (width, height),
            (
                (page_width * 2.0).ceil() as i32,
                (page_height * 2.0).ceil() as i32
            )
        );
        let inked = pixels
            .chunks_exact(4)
            .filter(|px| px[0] < 200 || px[1] < 200 || px[2] < 200)
            .count();
        assert!(inked > 20_000, "page {page} looks blank at 2x: {inked}");
    }
    if let Ok(directory) = std::env::var("JADE_DUMP_PAGE") {
        let (pixels, width, height) = document.page_pixels(0).unwrap();
        common::write_bgra_png(&format!("{directory}/page-2x.png"), &pixels, width, height);
        document.set_raster_scale(1.0).unwrap();
        let (pixels, width, height) = document.page_pixels(0).unwrap();
        common::write_bgra_png(&format!("{directory}/page-1x.png"), &pixels, width, height);
    }

    assert!(document.set_raster_scale(0.0).is_err());
    assert!(document.set_raster_scale(f64::NAN).is_err());
}

#[test]
fn dark_paper_turns_the_page_over_on_screen_but_not_in_the_pdf() {
    let mut document = open_contract();
    let (light, width, _) = document.page_pixels(0).expect("page 1 pixels");
    let printed = document.export_pdf().expect("export on light paper");

    assert!(document.set_dark_paper(true).expect("switch to dark paper"));
    assert!(
        !document.set_dark_paper(true).expect("no-op"),
        "already dark"
    );
    let (dark, _, _) = document.page_pixels(0).expect("page 1 pixels");
    // BGRA, premultiplied and opaque. The margin is paper, so a dark grey.
    let corner = &dark[(4 * width as usize + 4) * 4..][..4];
    assert!(
        corner[..3]
            .iter()
            .all(|&channel| (20..60).contains(&channel)),
        "{corner:?}"
    );
    // The ink went the other way: what was dark text is now light on it.
    let lit = dark
        .chunks_exact(4)
        .filter(|px| px[0] > 150 && px[1] > 150 && px[2] > 150)
        .count();
    assert!(lit > 5_000, "no light ink on the dark page: {lit}");

    assert_eq!(
        document.export_pdf().expect("export on dark paper"),
        printed,
        "print and export keep the document's own colours"
    );

    assert!(document.set_dark_paper(false).expect("back to light paper"));
    let (back, _, _) = document.page_pixels(0).expect("page 1 pixels");
    assert!(back == light, "switching back restores the page exactly");
}

/// A shell's own command goes through the same undo history as the built-in
/// ones, and the caret finds its cell in any table, not only the first.
#[test]
fn a_shell_command_is_undoable_and_finds_cells_in_a_second_table() {
    use jade_docx_headless_api::HeadlessCommand;
    use jade_selection::{SelectionRange, TextPosition};

    let mut document = open_contract();
    let insert = |document: &mut NativeDocument, paragraph: usize| {
        document
            .apply_command(
                HeadlessCommand::InsertTable {
                    after_paragraph: paragraph,
                    rows: 2,
                    columns: 2,
                    column_widths: Vec::new(),
                    caret_offset: None,
                },
                false,
            )
            .unwrap();
    };
    insert(&mut document, 0);
    // A second table after the first one's four cells and the paragraph
    // they followed.
    insert(&mut document, 6);
    let second = (0..document.paragraph_count())
        .filter(|&paragraph| {
            document
                .renderer()
                .cell_id_for_paragraph(paragraph)
                .is_some()
        })
        .nth(4)
        .expect("a cell of the second table");
    document.set_selection_range(Some(SelectionRange::collapsed(TextPosition::new(
        second, 0,
    ))));
    let cell = document
        .caret_table_cell()
        .expect("the caret is in a table");
    assert_eq!(
        (
            cell.table_order_index,
            cell.row,
            cell.column,
            cell.rows,
            cell.columns
        ),
        (1, 0, 0, 2, 2)
    );

    assert!(document.can_undo());
    document.undo().unwrap();
    document.undo().unwrap();
    assert!(
        document.word_document().table_dimensions(0).is_none(),
        "both tables undone"
    );
}

#[test]
fn native_rtl_document_paints_the_arabic_fallback_and_keeps_pdf_text() {
    let donor = std::fs::read(repo_path("contract.docx")).unwrap();
    let mut package = jade_opc::OpcPackage::open(&donor).unwrap();
    package.replace(
        "word/document.xml",
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:body><w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr>
          <w:rFonts w:ascii="Noto Sans JP" w:hAnsi="Noto Sans JP" w:cs="Noto Sans JP"/>
          <w:rtl/><w:sz w:val="60"/><w:szCs w:val="60"/>
        </w:rPr><w:t>سلام</w:t></w:r></w:p><w:sectPr/></w:body>
        </w:document>"#
            .as_bytes()
            .to_vec(),
    );
    let bytes = package.write().unwrap();
    let regular = repo_path("fonts/Noto_Sans_JP/static/NotoSansJP-Regular.ttf");
    let arabic = repo_path("fonts/Noto_Sans_Arabic/NotoSansArabic-Regular.ttf");
    let faces = [
        FaceSpec {
            family: "Noto Sans JP",
            weight: 400,
            path: &regular,
        },
        FaceSpec {
            family: "Noto Sans Arabic",
            weight: 400,
            path: &arabic,
        },
    ];
    let open = |faces| NativeDocument::open(&bytes, PAGE_WIDTH_PX, PAGE_HEIGHT_PX, faces).unwrap();
    let doc = open(&faces);
    assert!(doc.page_pixels(0).unwrap().0 != open(&faces[..1]).page_pixels(0).unwrap().0);
    assert_eq!(doc.paragraph_text(0).as_deref(), Some("سلام"));

    let pdf = doc.export_pdf().unwrap();
    let parsed = lopdf::Document::load_mem(&pdf).unwrap();
    let extracted = parsed.extract_text(&[1]).unwrap();
    assert!(
        extracted
            .split_whitespace()
            .collect::<String>()
            .contains("سلام"),
        "{extracted:?}"
    );
}
