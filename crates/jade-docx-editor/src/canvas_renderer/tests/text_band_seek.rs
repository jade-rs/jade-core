use super::*;
use jade_painter::recording::{Op, RecordingPainter};

// Three pages, with a two-by-two table immediately before the last
// paragraph on both visible pages. The heading keeps its next paragraph.
fn document_with_tables() -> Document {
    let mut document = doc_with_paragraph_texts(&[
        "first", "heading", "two", "three", "four", "five", "6th", "seven", "eight", "nine", "ten",
        "last", "end",
    ]);
    let elements = &mut document.body.as_mut().unwrap().elements;
    let BodyElement::Paragraph(heading) = &mut elements[1] else {
        unreachable!()
    };
    heading.properties = Some(ParagraphProperties {
        page_break_before: Some(true),
        keep_next: Some(true),
        ..Default::default()
    });
    let BodyElement::Table(mut table) = band_table_with_cell_paragraphs(1) else {
        unreachable!()
    };
    table.rows[0].cells = vec![table.rows[0].cells[0].clone(); 2];
    table.rows = vec![table.rows[0].clone(); 2];
    elements.insert(12, BodyElement::Table(table));
    elements.extend_from_within(1..);
    document
}

const PAGE_TWO_END: usize = 16;
const LAST: usize = 32;
const BEFORE_TABLE: usize = 27;

fn edit_page_end(
    renderer: &mut CanvasRenderer<RecordingPainter>,
    document: &mut Document,
    page: usize,
    text: &str,
) {
    let (edited, block) = match page {
        2 => (PAGE_TWO_END, 13),
        3 => (LAST, 26),
        _ => unreachable!(),
    };
    let height = renderer.cached_paragraph_height(edited).unwrap();
    let BodyElement::Paragraph(p) = &mut document.body.as_mut().unwrap().elements[block] else {
        unreachable!()
    };
    p.runs[0].text = text.into();
    renderer.clear_dirty_regions();
    renderer.prefer_visible_window_seek_once();
    renderer.set_incremental_dirty_from(edited);
    assert!(renderer.prepare_completed_pagination_edit(edited, height));
    renderer.invalidate_paragraph_wrap_cache_from(edited);
    renderer.mark_dirty_from_paragraph_to_end_bounded(edited, 3);
    renderer
        .render(document, &options_for_seek_tests())
        .unwrap();
}

fn assert_matches_full(renderer: &CanvasRenderer<RecordingPainter>, document: &Document) {
    let (host, _) = PerPageRecordingHost::new(3);
    let mut full = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    full.render(document, &options_for_seek_tests()).unwrap();
    assert_eq!(
        renderer.paragraph_debug_texts(),
        full.paragraph_debug_texts()
    );
    let bounds = |line: &SelectionLineLayout| (line.start_x, line.absolute_top, line.height);
    for index in 0..=LAST {
        let actual = &renderer.selection.paragraphs()[index];
        let expected = &full.selection.paragraphs()[index];
        assert!(
            actual
                .lines
                .iter()
                .map(bounds)
                .eq(expected.lines.iter().map(bounds)),
            "paragraph {index}"
        );
    }
    assert_eq!(
        serde_json::to_value(renderer.selection.cell_layouts()).unwrap(),
        serde_json::to_value(full.selection.cell_layouts()).unwrap()
    );
    assert_eq!(
        serde_json::to_value(renderer.table_resize_metadata()).unwrap(),
        serde_json::to_value(full.table_resize_metadata()).unwrap()
    );
    for (id, cell) in full.selection.cell_layouts().iter().enumerate() {
        let x = (cell.left + cell.right) * 0.5;
        let y = (cell.top + cell.bottom) * 0.5;
        assert_eq!(renderer.selection.cell_at_point(x, y), Some(id));
        for &paragraph in &cell.paragraphs {
            assert_eq!(
                renderer.selection.cell_id_for_paragraph(paragraph),
                Some(id)
            );
        }
    }
}

#[test]
fn repeated_edits_keep_table_hits_and_repaint_the_visible_prefix_on_reflow() {
    let mut document = document_with_tables();
    let (host, pages) = PerPageRecordingHost::new(3);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    renderer.set_band_redraw_enabled(true);
    renderer.set_band_redraw_paints_band_page_only(true);
    renderer
        .render(&document, &options_for_seek_tests())
        .unwrap();
    renderer.set_visible_page_range(Some(2..=3));
    let draws_text = |op: &Op| matches!(op, Op::FillText(..) | Op::FillShapedText(..));
    let cell_text = |op: &Op| matches!(op, Op::FillText(text, ..) | Op::FillShapedText(text, ..) if text == "x");
    assert_eq!(pages[2].count(cell_text), 4);
    for text in ["end!", "end", "en"] {
        for page in &pages {
            page.clear();
        }
        edit_page_end(&mut renderer, &mut document, 3, text);
        assert!(renderer.last_completed_pagination_edit_preserved());
        assert_eq!(renderer.last_render_body_element_count(), 3);
        assert_eq!(renderer.seek_pass_record.borrow().from, BEFORE_TABLE);
        assert_eq!(pages[1].count(draws_text), 0);
        assert!(pages[2].count(draws_text) > 0);
        // The first row's hard cell clips end above the band. Its text must
        // stay on the backing without sending glyphs to the painter again.
        assert!(pages[2].count(cell_text) <= 2);
        assert_matches_full(&renderer, &document);
    }
    assert_eq!(renderer.band_redraw_stats().1, 3);
    for page in &pages {
        page.clear();
    }
    edit_page_end(&mut renderer, &mut document, 3, &"word ".repeat(50));
    assert_eq!(renderer.band_redraw_stats().1, 3);
    assert_eq!(renderer.seek_pass_record.borrow().from, 1);
    for (index, page) in pages.iter().enumerate().skip(1) {
        let painted: String = page
            .ops()
            .iter()
            .filter_map(|op| match op {
                Op::FillText(text, ..) | Op::FillShapedText(text, ..) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(painted.contains("heading"), "page {index}: {painted:?}");
    }
    assert_matches_full(&renderer, &document);
}

#[test]
fn moving_between_edit_pages_keeps_the_other_pages_lines_and_cells() {
    let mut document = document_with_tables();
    let (host, _) = PerPageRecordingHost::new(3);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    renderer.set_band_redraw_enabled(true);
    renderer.set_band_redraw_paints_band_page_only(true);
    renderer
        .render(&document, &options_for_seek_tests())
        .unwrap();
    for (page, text) in [(3, "end!"), (2, "two!"), (3, "en"), (2, "two")] {
        renderer.set_visible_page_range(Some(page - 1..=page));
        edit_page_end(&mut renderer, &mut document, page, text);
        assert!(renderer.last_completed_pagination_edit_preserved());
        assert_matches_full(&renderer, &document);
    }
}

#[test]
fn unsafe_prefixes_keep_the_visible_page_start() {
    use crate::document::RunHyperlink;
    enum Case {
        FullWindow,
        StaleHeight,
        StaleBlock,
        Hyperlink,
    }
    for case in [
        Case::FullWindow,
        Case::StaleHeight,
        Case::StaleBlock,
        Case::Hyperlink,
    ] {
        let mut document = document_with_tables();
        if matches!(case, Case::Hyperlink) {
            let BodyElement::Paragraph(p) = &mut document.body.as_mut().unwrap().elements[3] else {
                unreachable!()
            };
            p.runs[0].hyperlink = Some(RunHyperlink {
                target: Some("https://example.com".into()),
                ..Default::default()
            });
        }
        let (host, _) = PerPageRecordingHost::new(3);
        let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
        renderer.set_band_redraw_enabled(true);
        renderer.set_band_redraw_paints_band_page_only(!matches!(case, Case::FullWindow));
        renderer
            .render(&document, &options_for_seek_tests())
            .unwrap();
        renderer.set_visible_page_range(Some(2..=3));
        {
            let mut cache = renderer.paragraph_seek_cache.borrow_mut();
            let checkpoint = cache.get_mut(&BEFORE_TABLE).unwrap();
            match case {
                Case::StaleHeight => checkpoint.current_y += 80.0,
                Case::StaleBlock => checkpoint.body_element_index -= 1,
                Case::FullWindow | Case::Hyperlink => {}
            }
        }
        edit_page_end(&mut renderer, &mut document, 3, "end!");
        assert_eq!(renderer.seek_pass_record.borrow().from, 1);
        assert_eq!(renderer.band_redraw_stats().1, 1);
        assert_matches_full(&renderer, &document);
    }
}

#[test]
fn table_seek_keeps_only_contiguous_prefixes_in_place() {
    for (indexes, keep, reuse, moved) in [
        (vec![0, 1, 1, 2], 2, true, true),
        (vec![0, 2, 1, 2], 2, true, false),
        (vec![0, 1, 2, 3], 1, true, false),
        (vec![0, 1, 1, 2], 2, false, false),
        (vec![0, 1, 1, 2], 3, true, true),
    ] {
        let mut entries: Vec<_> = indexes.iter().map(|&id| vec![id]).collect();
        let allocation = entries[0].as_ptr();
        let mut registry = TableSeekRegistry::take(&mut entries);
        entries = registry.resume(true, reuse, |entry| entry[0] < keep);
        let expected: Vec<_> = indexes.iter().filter(|&&id| id < keep).copied().collect();
        assert_eq!(
            entries.iter().flatten().copied().collect::<Vec<_>>(),
            expected
        );
        assert_eq!(entries[0].as_ptr() == allocation, moved);
        entries.push(vec![99]);
        registry.restore(&mut entries);
        assert_eq!(entries[0].as_ptr(), allocation);
        assert_eq!(entries.into_iter().flatten().collect::<Vec<_>>(), indexes);
    }
}

#[test]
fn shrinking_the_last_paragraph_only_needs_the_old_band() {
    for (page, block, edited) in [(3, 26, LAST), (2, 13, PAGE_TWO_END)] {
        let mut document = document_with_tables();
        let BodyElement::Paragraph(p) = &mut document.body.as_mut().unwrap().elements[block] else {
            unreachable!()
        };
        p.runs[0].text = "word ".repeat(30);
        let (host, _) = PerPageRecordingHost::new(3);
        let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
        renderer.set_band_redraw_enabled(true);
        renderer.set_band_redraw_paints_band_page_only(true);
        renderer
            .render(&document, &options_for_seek_tests())
            .unwrap();
        renderer.set_visible_page_range(Some(2..=3));
        assert!(renderer.selection.paragraphs()[edited].lines.len() > 1);
        edit_page_end(&mut renderer, &mut document, page, "end");
        assert_eq!(renderer.selection.paragraphs()[edited].lines.len(), 1);
        assert_eq!(
            renderer.band_redraw_stats().1,
            if page == 3 { 1 } else { 0 }
        );
        assert_matches_full(&renderer, &document);
        edit_page_end(&mut renderer, &mut document, page, "end!");
        assert_matches_full(&renderer, &document);
    }
}
