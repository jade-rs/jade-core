mod common;

use common::{open_fixture, Doc};
use jade_docx_native_render::{RasterBuffer, RasterUpdate};

fn assert_matches_full_page(document: &Doc, page: usize, raster: &RasterBuffer) {
    let (pixels, width, height) = document.page_pixels(page).expect("whole page");
    assert_eq!(raster.size(), (width, height));
    assert!(raster.pixels() == pixels, "BGRA page {page} differs");
}

#[test]
fn same_size_pages_from_different_documents_refresh_the_entire_buffer() {
    let light = open_fixture("public/fixtures/nda.docx");
    let mut dark = open_fixture("public/fixtures/nda.docx");
    dark.set_dark_paper(true).unwrap();
    let light_page = light.page_pixels(0).unwrap();
    let dark_page = dark.page_pixels(0).unwrap();
    assert_eq!((light_page.1, light_page.2), (dark_page.1, dark_page.2));
    assert!(light_page.0 != dark_page.0);

    let mut raster = RasterBuffer::default();
    for document in [&light, &dark, &light] {
        assert_eq!(
            document.refresh_page_pixels(0, &mut raster),
            Some(RasterUpdate::Full)
        );
        assert_matches_full_page(document, 0, &raster);
    }
}

#[test]
fn retained_pages_match_full_readback_in_the_timed_fixtures() {
    let paragraph = 6;
    for name in ["yokohama", "nda", "contract"] {
        let mut document = open_fixture(&format!("public/fixtures/{name}.docx"));
        let caret = document.place_caret(paragraph, 0).unwrap();
        let page = document.page_and_offset(caret.document_y).0;
        let mut rasters: [RasterBuffer; 2] = Default::default();
        let mut previous = 0;
        let wrapping = "折り返し".repeat(40);
        for text in [
            "に",
            "にほ",
            "にほん",
            "日本",
            "日本語",
            "にほんご",
            "",
            &wrapping,
            "短",
            "",
        ] {
            document
                .replace_range(paragraph, 0, previous, text, page + 1)
                .unwrap();
            for (index, raster) in (page..document.page_count()).zip(&mut rasters) {
                document.refresh_page_pixels(index, raster).unwrap();
                assert_matches_full_page(&document, index, raster);
            }
            previous = text.len();
        }
    }
}

#[test]
fn band_rows_reconstruct_the_full_page_at_fractional_scales() {
    let paragraph = 6;
    for scale in [0.75, 1.25, 2.0] {
        let mut document = open_fixture("public/fixtures/nda.docx");
        document.set_raster_scale(scale).unwrap();
        let caret = document.place_caret(paragraph, 0).unwrap();
        let page = document.page_and_offset(caret.document_y).0;
        let mut raster = RasterBuffer::default();
        let mut skipped = RasterBuffer::default();
        assert_eq!(
            document.refresh_page_pixels(page, &mut raster),
            Some(RasterUpdate::Full)
        );
        assert_eq!(
            document.refresh_page_pixels(page, &mut skipped),
            Some(RasterUpdate::Full)
        );
        assert_matches_full_page(&document, page, &raster);

        let mut previous = 0;
        let mut band_reads = 0;
        for text in ["に", "にほ", "にほん", "日本", "日本語", "にほんご", ""] {
            document
                .replace_range(paragraph, 0, previous, text, page + 1)
                .unwrap();
            let update = document.refresh_page_pixels(page, &mut raster).unwrap();
            if let RasterUpdate::Rows(rows) = update {
                assert!(!rows.is_empty() && rows.len() < raster.size().1 as usize);
                band_reads += 1;
            }
            assert_matches_full_page(&document, page, &raster);
            previous = text.len();
        }
        assert!(band_reads > 0, "no clipped readback at scale {scale}");
        assert_eq!(
            document.refresh_page_pixels(page, &mut skipped),
            Some(RasterUpdate::Full),
            "the consumer missed earlier generations"
        );
        assert_matches_full_page(&document, page, &skipped);
        assert_eq!(
            document.refresh_page_pixels(page, &mut raster),
            Some(RasterUpdate::Unchanged)
        );

        document.set_dark_paper(true).unwrap();
        assert_eq!(
            document.refresh_page_pixels(page, &mut raster),
            Some(RasterUpdate::Full)
        );
        assert_matches_full_page(&document, page, &raster);
        document.set_raster_scale(scale + 0.25).unwrap();
        assert_eq!(
            document.refresh_page_pixels(page, &mut raster),
            Some(RasterUpdate::Full)
        );
        assert_matches_full_page(&document, page, &raster);
    }
}
