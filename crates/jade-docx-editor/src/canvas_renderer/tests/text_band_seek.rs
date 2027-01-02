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
    edit_with_options(renderer, document, page, text, &options_for_seek_tests());
}

fn edit_with_options(
    renderer: &mut CanvasRenderer<RecordingPainter>,
    document: &mut Document,
    page: usize,
    text: &str,
    options: &Options,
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
    renderer.render(document, options).unwrap();
}

fn assert_matches_full(renderer: &CanvasRenderer<RecordingPainter>, document: &Document) {
    let (host, _) = PerPageRecordingHost::new(renderer.page_count());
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
    // XML-backed tables with no authored rules use dashed editing guides.
    let BodyElement::Table(table) = &mut document.body.as_mut().unwrap().elements[25] else {
        unreachable!()
    };
    table.borders = Some(Default::default());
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
    let guides =
        |op: &Op| matches!(op, Op::SetLineDash(pattern) if pattern.as_slice() == [1.2, 1.8]);
    let crops = |op: &Op| matches!(op, Op::SetStrokeStyle(color) if color == CROP_MARK_COLOR);
    let clears = |op: &Op| matches!(op, Op::ClearRect(..));
    // Windows shares the inner vertical edge. Both rows have equal counts.
    let all_guides = pages[2].count(guides);
    assert!(matches!(all_guides, 14 | 16));
    assert!(pages[2].count(crops) > 0);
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
        // The lower row touches the band and must keep its guide strokes.
        assert_eq!(pages[2].count(guides) * 2, all_guides);
        assert_eq!(pages[2].count(crops), 0);
        // The seek arrives with the backing activated. A second band clip
        // would leave the next paint clipped even after restoring this one.
        assert_eq!(pages[2].count(clears), 1);
        assert_eq!(
            pages[2].count(|op| matches!(op, Op::Save)),
            pages[2].count(|op| matches!(op, Op::Restore))
        );
        assert_matches_full(&renderer, &document);
    }
    assert_eq!(renderer.band_redraw_stats().1, 3);
    for page in &pages {
        page.clear();
    }
    edit_page_end(&mut renderer, &mut document, 3, &"word ".repeat(50));
    assert_eq!(renderer.band_redraw_stats().1, 3);
    assert_eq!(renderer.seek_pass_record.borrow().from, 1);
    assert!(pages[2].count(guides) >= all_guides);
    assert!(pages[2].count(crops) > 0);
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
fn shrinking_a_page_tail_requires_a_fixed_boundary() {
    for (page, block, edited, fixed) in [
        (3, 26, LAST, true),
        (2, 13, PAGE_TWO_END, true),
        (2, 13, PAGE_TWO_END, false),
    ] {
        let mut document = document_with_tables();
        if !fixed {
            let BodyElement::Paragraph(next) =
                &mut document.body.as_mut().unwrap().elements[block + 1]
            else {
                unreachable!()
            };
            next.properties = None;
        }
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
        assert_eq!(renderer.band_redraw_stats().1, u64::from(fixed));
        assert_matches_full(&renderer, &document);
        edit_page_end(&mut renderer, &mut document, page, "end!");
        assert_matches_full(&renderer, &document);
    }
}

#[test]
fn a_full_page_repaint_can_still_retain_the_next_explicit_break() {
    let mut document = document_with_tables();
    let (host, pages) = PerPageRecordingHost::new(3);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    renderer.set_band_redraw_enabled(false);
    renderer
        .render(&document, &options_for_seek_tests())
        .unwrap();
    renderer.set_visible_page_range(Some(1..=3));
    for text in ["word ".repeat(30), "end".into()] {
        pages[1].clear();
        pages[2].clear();
        edit_page_end(&mut renderer, &mut document, 2, &text);
        assert_eq!(renderer.band_redraw_stats().1, 0);
        assert!(renderer.last_completed_pagination_edit_preserved());
        assert!(pages[1].count(|op| matches!(op, Op::ClearRect(..))) > 0);
        assert_eq!(pages[2].count(|op| matches!(op, Op::ClearRect(..))), 0);
        assert_matches_full(&renderer, &document);
    }
}

#[test]
fn rewrapping_before_a_page_break_keeps_the_following_registration_and_seek() {
    let mut document = document_with_tables();
    let (host, pages) = PerPageRecordingHost::new(3);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    struct Plugin;
    impl crate::plugins::DecorationPlugin for Plugin {
        fn name(&self) -> &str {
            "page-break-test"
        }

        fn decorate(&self, _: &str) -> Vec<crate::plugins::DecoratedRange> {
            Vec::new()
        }
    }
    renderer.register_plugin(Box::new(Plugin));
    renderer.set_band_redraw_enabled(true);
    renderer.set_band_redraw_paints_band_page_only(true);
    renderer
        .render(&document, &options_for_seek_tests())
        .unwrap();
    renderer.set_visible_page_range(Some(1..=3));
    // Cross the wrap boundary in both directions. A completed layout and
    // its edit checkpoint must survive for the very next keystroke, too.
    for words in 1..=130 {
        pages[2].clear();
        renderer.take_pending_decorations();
        let text = "x ".repeat(words);
        edit_page_end(&mut renderer, &mut document, 2, &text);
        if renderer.selection.paragraphs()[PAGE_TWO_END].lines.len() < 2 {
            continue;
        }
        assert!(renderer.take_pending_decorations().contains(&text));
        assert!(renderer.last_completed_pagination_edit_preserved());
        assert!(
            renderer.last_render_body_element_count() <= 3,
            "walked {} elements",
            renderer.last_render_body_element_count()
        );
        assert_eq!(pages[2].count(|op| matches!(op, Op::ClearRect(..))), 0);
        assert_matches_full(&renderer, &document);
        for text in [format!("{text}q"), "end".into(), "end!".into()] {
            let taken = renderer.band_redraw_stats().1;
            edit_page_end(&mut renderer, &mut document, 2, &text);
            assert!(renderer.last_completed_pagination_edit_preserved());
            assert_eq!(renderer.band_redraw_stats().1, taken + 1);
            assert!(
                renderer.last_render_body_element_count() <= 3,
                "walked {} elements",
                renderer.last_render_body_element_count()
            );
            assert_matches_full(&renderer, &document);
        }
        // A paste can add several lines before a burst of deletions.
        // Growth outside the reserved band must fall back to a full paint.
        let taken = renderer.band_redraw_stats().1;
        edit_page_end(&mut renderer, &mut document, 2, &"x ".repeat(words * 3));
        assert!(renderer.selection.paragraphs()[PAGE_TWO_END].lines.len() >= 3);
        assert_eq!(renderer.band_redraw_stats().1, taken + 1);
        assert!(renderer.last_completed_pagination_edit_preserved());
        assert_matches_full(&renderer, &document);
        edit_page_end(&mut renderer, &mut document, 2, "end");
        assert!(renderer.last_completed_pagination_edit_preserved());
        assert_matches_full(&renderer, &document);
        renderer.set_visible_page_range(Some(2..=3));
        edit_page_end(&mut renderer, &mut document, 3, "later");
        assert_matches_full(&renderer, &document);
        let taken = renderer.band_redraw_stats().1;
        edit_page_end(&mut renderer, &mut document, 2, &"x ".repeat(words * 7));
        assert!(renderer.selection.paragraphs()[PAGE_TWO_END].lines.len() > 5);
        assert_eq!(renderer.band_redraw_stats().1, taken);
        assert_matches_full(&renderer, &document);
        return;
    }
    panic!("fixture never wrapped");
}

#[test]
fn last_paragraph_wraps_in_place_but_large_growth_still_repaints() {
    let mut document = document_with_tables();
    let (host, _) = PerPageRecordingHost::new(3);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    renderer.set_band_redraw_enabled(true);
    renderer.set_band_redraw_paints_band_page_only(true);
    renderer
        .render(&document, &options_for_seek_tests())
        .unwrap();
    renderer.set_visible_page_range(Some(2..=3));

    // Use the host's wrap point instead of hard-coding a font advance.
    for words in 1..=120 {
        let taken = renderer.band_redraw_stats().1;
        edit_page_end(&mut renderer, &mut document, 3, &"x ".repeat(words));
        if renderer.selection.paragraphs()[LAST].lines.len() < 2 {
            continue;
        }
        assert_eq!(renderer.band_redraw_stats().1, taken + 1, "word {words}");
        assert!(!renderer.last_completed_pagination_edit_preserved());
        assert_matches_full(&renderer, &document);

        let taken = renderer.band_redraw_stats().1;
        edit_page_end(&mut renderer, &mut document, 3, &"x ".repeat(words * 4));
        assert!(renderer.selection.paragraphs()[LAST].lines.len() >= 4);
        assert_eq!(renderer.band_redraw_stats().1, taken);
        assert_matches_full(&renderer, &document);
        return;
    }
    panic!("expected a line wrap");
}

#[test]
fn consecutive_edits_repaint_only_the_changed_tail_of_a_plain_paragraph() {
    let mut document = document_with_tables();
    let BodyElement::Paragraph(paragraph) = &mut document.body.as_mut().unwrap().elements[26]
    else {
        unreachable!()
    };
    let body = "word ".repeat(43);
    paragraph.runs[0].text = body.clone();
    let (host, pages) = PerPageRecordingHost::new(3);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    renderer.set_band_redraw_enabled(true);
    renderer.set_band_redraw_paints_band_page_only(true);
    renderer
        .render(&document, &options_for_seek_tests())
        .unwrap();
    renderer.set_visible_page_range(Some(2..=3));
    let text_ops = |op: &Op| matches!(op, Op::FillText(..) | Op::FillShapedText(..));
    pages[2].clear();
    edit_page_end(&mut renderer, &mut document, 3, &format!("{body}a"));
    let (top, _) = renderer.last_edit_band_rows.unwrap();
    let count = pages[2].count(text_ops);
    assert!(renderer.selection.paragraphs()[LAST].lines.len() >= 3);
    for suffix in ["ab", "abc", "ab", "a"] {
        pages[2].clear();
        edit_page_end(&mut renderer, &mut document, 3, &format!("{body}{suffix}"));
        let (next, _) = renderer.last_edit_band_rows.unwrap();
        assert!(
            next > top + 10,
            "expected a narrower paint, {next} vs {top}"
        );
        // No ink from the preceding table can reach this tail. Resume
        // directly at the edited paragraph, keeping its table hit data.
        assert_eq!(renderer.last_render_body_element_count(), 1);
        assert_eq!(renderer.seek_pass_record.borrow().from, LAST);
        assert!(pages[2].count(text_ops) < count);
        assert_matches_full(&renderer, &document);
    }
    // Equal glyph advances do not imply equal pixels.
    let changed = body.replacen("word", "wOrd", 1);
    edit_page_end(&mut renderer, &mut document, 3, &format!("{changed}ab"));
    assert_eq!(renderer.last_edit_band_rows.unwrap().0, top);
    assert_matches_full(&renderer, &document);

    let BodyElement::Paragraph(paragraph) = &mut document.body.as_mut().unwrap().elements[26]
    else {
        unreachable!()
    };
    paragraph.runs[0]
        .properties
        .get_or_insert_with(Default::default)
        .color = Some("ff0000".into());
    edit_page_end(&mut renderer, &mut document, 3, &format!("{changed}abc"));
    assert_eq!(renderer.last_edit_band_rows.unwrap().0, top);
    assert_matches_full(&renderer, &document);
}

#[test]
fn wrapped_tail_with_marks_requires_a_consecutive_edit_in_the_same_environment() {
    let mut document = document_with_tables();
    let BodyElement::Paragraph(paragraph) = &mut document.body.as_mut().unwrap().elements[26]
    else {
        unreachable!()
    };
    let body = "word ".repeat(43);
    paragraph.runs[0].text = body.clone();
    let (host, _) = PerPageRecordingHost::new(3);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    renderer.set_band_redraw_enabled(true);
    renderer.set_band_redraw_paints_band_page_only(true);
    let mut marks = options_for_seek_tests();
    marks.show_formatting_marks = true;
    renderer.render(&document, &marks).unwrap();
    renderer.set_visible_page_range(Some(2..=3));
    edit_with_options(&mut renderer, &mut document, 3, &format!("{body}a"), &marks);
    let (top, _) = renderer.last_edit_band_rows.unwrap();
    edit_with_options(
        &mut renderer,
        &mut document,
        3,
        &format!("{body}ab"),
        &marks,
    );
    assert!(renderer.last_edit_band_rows.unwrap().0 > top + 10);

    renderer.render(&document, &marks).unwrap();
    edit_with_options(
        &mut renderer,
        &mut document,
        3,
        &format!("{body}abc"),
        &marks,
    );
    assert_eq!(renderer.last_edit_band_rows.unwrap().0, top);
    edit_page_end(&mut renderer, &mut document, 3, &format!("{body}abcd"));
    assert!(renderer
        .last_edit_band_rows
        .is_none_or(|(next, _)| next <= top + 5));
}

#[test]
fn deleting_a_single_multibyte_line_keeps_the_paragraph_band() {
    let mut document = document_with_tables();
    let BodyElement::Paragraph(paragraph) = &mut document.body.as_mut().unwrap().elements[26]
    else {
        unreachable!()
    };
    let mut body = "あ".repeat(175);
    paragraph.runs[0].text = body.clone();
    let (host, _) = PerPageRecordingHost::new(3);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    renderer.set_band_redraw_enabled(true);
    renderer.set_band_redraw_paints_band_page_only(true);
    renderer
        .render(&document, &options_for_seek_tests())
        .unwrap();
    renderer.set_visible_page_range(Some(2..=3));

    // The line ranges are byte offsets. One glyph can retire a whole line.
    while body.pop().is_some() {
        edit_page_end(&mut renderer, &mut document, 3, &body);
        let lines = &renderer.selection.paragraphs()[LAST].lines;
        let n = lines.len();
        if n < 3 {
            break;
        }
        let (start, end) = lines.last().unwrap().logical_source_range().unwrap();
        if &body[start.get()..end.get()] != "あ" {
            continue;
        }
        let taken = renderer.band_redraw_stats().1;
        body.pop();
        edit_page_end(&mut renderer, &mut document, 3, &body);
        assert_eq!(renderer.selection.paragraphs()[LAST].lines.len(), n - 1);
        assert_eq!(renderer.band_redraw_stats().1, taken + 1);
        assert!(
            renderer.last_edit_band_rows.is_some(),
            "unexpected full repaint"
        );
        assert_matches_full(&renderer, &document);
        return;
    }
    panic!("expected a final line containing one character");
}

#[test]
fn two_line_tail_keeps_table_geometry_and_restores_the_whole_band_on_a_prefix_edit() {
    let mut document = document_with_tables();
    // XML-backed tables with no authored rules use dashed editing guides.
    let BodyElement::Table(table) = &mut document.body.as_mut().unwrap().elements[25] else {
        unreachable!()
    };
    table.borders = Some(Default::default());
    let BodyElement::Paragraph(paragraph) = &mut document.body.as_mut().unwrap().elements[26]
    else {
        unreachable!()
    };
    let body = "word ".repeat(21);
    paragraph.runs[0].text = body.clone();
    let (host, pages) = PerPageRecordingHost::new(3);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    renderer.set_band_redraw_enabled(true);
    renderer.set_band_redraw_paints_band_page_only(true);
    renderer
        .render(&document, &options_for_seek_tests())
        .unwrap();
    renderer.set_visible_page_range(Some(2..=3));
    let guides =
        |op: &Op| matches!(op, Op::SetLineDash(pattern) if pattern.as_slice() == [1.2, 1.8]);
    edit_page_end(&mut renderer, &mut document, 3, &format!("{body}a"));
    let (top, _) = renderer.last_edit_band_rows.unwrap();
    assert_eq!(renderer.selection.paragraphs()[LAST].lines.len(), 2);
    // Start on the last line's actual glyph clip. Clearing even one
    // extra row can clip the antialiased baseline of the unchanged line.
    let expected_top = {
        let line = &renderer.selection.paragraphs()[LAST].lines[1];
        let cache = renderer.paragraph_layout_cache.borrow();
        let offset = cache.get_entry(LAST).unwrap().start_page_offset_y;
        let dpr = renderer.host.device_pixel_ratio();
        let (y, _) = <CanvasRenderer>::device_aligned_line_vertical_clip_bounds(
            line.absolute_top - offset,
            line.height,
            line.absolute_content_top - offset,
            line.content_height,
            dpr,
        );
        // The band also repaints one device pixel at the side of the page
        // above its clip, which the rows count.
        (y * dpr).floor() as u32 - 1
    };
    pages[2].clear();
    edit_page_end(&mut renderer, &mut document, 3, &format!("{body}ab"));
    assert_eq!(renderer.last_edit_band_rows.unwrap().0, expected_top);
    assert!(renderer.last_edit_band_rows.unwrap().0 > top);
    assert_eq!(renderer.last_render_body_element_count(), 1);
    assert_eq!(pages[2].count(guides), 0);
    assert_matches_full(&renderer, &document);
    edit_page_end(
        &mut renderer,
        &mut document,
        3,
        &body.replacen("word", "lead", 1),
    );
    assert_eq!(renderer.last_edit_band_rows.unwrap().0, top);
    assert!(pages[2].count(guides) > 0);
    assert_matches_full(&renderer, &document);
}

#[test]
fn terminal_edits_reuse_only_unchanged_header_and_footer() {
    let mut document = document_with_tables();
    let (host, pages) = PerPageRecordingHost::new(3);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    renderer.set_band_redraw_enabled(true);
    renderer.set_band_redraw_paints_band_page_only(true);
    let stories = |renderer: &mut CanvasRenderer<_>, header| {
        renderer.set_header_footer_bodies(
            doc_with_paragraph_texts(&[header]).body.map(Rc::new),
            doc_with_paragraph_texts(&["F"]).body.map(Rc::new),
            None,
            None,
            None,
            None,
        );
    };
    stories(&mut renderer, "H");
    renderer
        .render(&document, &options_for_seek_tests())
        .unwrap();
    renderer.set_visible_page_range(Some(2..=3));
    let lines = |renderer: &CanvasRenderer<_>| {
        [true, false].map(|is_header| {
            renderer.hf_story_layouts[&(2, is_header)]
                .borrow()
                .paragraphs()[0]
                .lines
                .clone()
        })
    };
    let painted = |text: &str| {
        pages[2].ops().iter().any(|op| {
        matches!(op, Op::FillText(value, ..) | Op::FillShapedText(value, ..) if value == text)
    })
    };
    assert!(painted("H") && painted("F"));
    let before = lines(&renderer);
    for (i, text) in ["end1", "end12", "end1", "end"].into_iter().enumerate() {
        pages[2].clear();
        renderer.hf_story_layout_count = 0;
        edit_page_end(&mut renderer, &mut document, 3, text);
        assert_eq!(renderer.band_redraw_retained_chrome_pages(), (i + 1) as u64);
        assert_eq!(renderer.hf_story_layout_count, 0);
        assert!(!painted("H") && !painted("F"));
        assert_eq!(lines(&renderer), before);
    }
    stories(&mut renderer, "N");
    pages[2].clear();
    edit_page_end(&mut renderer, &mut document, 3, "end3");
    assert_eq!(renderer.band_redraw_retained_chrome_pages(), 4);
    assert!(renderer.hf_story_layout_count > 0);
    assert!(painted("N") && !painted("H"));
}

// The previous pass ended at a layout limit. A later keystroke may
// reuse its laid-out pages but must not advertise them as the whole file.
#[test]
fn typing_on_a_bounded_page_stays_bounded_until_a_real_layout_extension() {
    let mut document = document_with_tables();
    let body = document.body.as_mut().unwrap();
    body.elements.extend_from_within(14..);
    let (host, pages) = PerPageRecordingHost::new(4);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    let options = options_for_seek_tests();
    renderer.set_band_redraw_enabled(true);
    renderer.set_band_redraw_paints_band_page_only(true);
    renderer.set_layout_page_limit(Some(3));
    renderer.render(&document, &options).unwrap();
    assert!(!renderer.last_layout_complete());
    let count = renderer.page_count();
    let cells = serde_json::to_value(renderer.selection.cell_layouts()).unwrap();
    let edited = 7;
    let height = renderer.cached_paragraph_height(edited).unwrap();
    assert!(!renderer.prepare_completed_pagination_edit(edited, height));
    renderer.set_visible_page_range(Some(2..=3));
    for text in ["abc", "ab", "a"] {
        let BodyElement::Paragraph(p) = &mut document.body.as_mut().unwrap().elements[edited]
        else {
            unreachable!()
        };
        p.runs[0].text = text.into();
        pages[2].clear();
        renderer.clear_dirty_regions();
        renderer.set_layout_page_limit(Some(3));
        renderer.prefer_visible_window_seek_once();
        renderer.set_incremental_dirty_from(edited);
        if !renderer.prepare_visible_pagination_edit(edited, height) {
            renderer.invalidate_layout_from(edited);
        }
        renderer.invalidate_paragraph_wrap_cache_from(edited);
        renderer.mark_dirty_from_paragraph_to_end_bounded(edited, 3);
        renderer.render(&document, &options).unwrap();
        assert!(!renderer.last_layout_complete());
        assert!(!renderer.last_completed_pagination_edit_preserved());
        assert_eq!(renderer.page_count(), count);
        assert_eq!(renderer.paragraph_debug_texts()[edited], text);
        assert!(
            renderer.last_render_body_element_count() <= 5,
            "walked {} blocks",
            renderer.last_render_body_element_count()
        );
        assert_eq!(
            pages[2].count(|op| matches!(
                op,
                Op::ClearRect(..) | Op::FillText(..) | Op::FillShapedText(..)
            )),
            0
        );
        assert_eq!(
            serde_json::to_value(renderer.selection.cell_layouts()).unwrap(),
            cells
        );
    }

    renderer.set_layout_page_limit(None);
    renderer.set_visible_page_range(None);
    renderer.render(&document, &options).unwrap();
    assert!(renderer.last_layout_complete());
    assert_matches_full(&renderer, &document);
}

#[test]
fn visible_reflow_resumes_short_edits_before_the_layout_limit() {
    let mut document = document_with_tables();
    let (host, _) = PerPageRecordingHost::new(3);
    let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
    let options = options_for_seek_tests();
    renderer.set_band_redraw_enabled(true);
    renderer.set_band_redraw_paints_band_page_only(true);
    renderer.render(&document, &options).unwrap();
    renderer.set_visible_page_range(Some(2..=2));
    let edited = 7;
    // The first edit changes the line count. The next edits leave
    // it unchanged while the document is still being paginated.
    let mut text = "x ".repeat(88);
    for pass in 0..4 {
        let height = renderer.cached_paragraph_height(edited).unwrap();
        let BodyElement::Paragraph(p) = &mut document.body.as_mut().unwrap().elements[edited]
        else {
            unreachable!()
        };
        text.push('a');
        p.runs[0].text = text.clone();
        // The WASM view releases the old Rc<Document> for each mutation.
        renderer.drop_document_cache();
        renderer.clear_dirty_regions();
        renderer.set_layout_page_limit(Some(2));
        renderer.prefer_visible_window_seek_once();
        renderer.set_incremental_dirty_from(edited);
        assert!(renderer.prepare_visible_pagination_edit(edited, height));
        renderer.invalidate_paragraph_wrap_cache_from(edited);
        renderer.mark_dirty_from_paragraph_to_end_bounded(edited, 2);
        renderer.render(&document, &options).unwrap();
        if pass == 0 {
            assert!(renderer.selection.paragraphs()[edited].lines.len() > 1);
        } else {
            assert!(renderer.last_render_body_element_count() <= 5);
        }
        assert!(!renderer.last_layout_complete());
        assert!(!renderer.last_completed_pagination_edit_preserved());
        assert_eq!(renderer.paragraph_debug_texts()[edited], text);
    }
    renderer.set_layout_page_limit(None);
    renderer.set_visible_page_range(None);
    renderer.render(&document, &options).unwrap();
    assert!(renderer.last_layout_complete());
    assert_matches_full(&renderer, &document);
}
