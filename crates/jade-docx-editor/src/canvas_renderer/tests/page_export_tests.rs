//! A page bitmap resumed from a seek snapshot (page export, on-screen page
//! refresh) paints exactly what a walk from the document start paints.

use super::*;
use jade_painter::recording::{Op, RecordingPainter};

struct Pages {
    renderer: CanvasRenderer<RecordingPainter>,
    painters: Vec<RecordingPainter>,
}

/// How the browser worker prepares the repaint of one page.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Repaint {
    /// `getPageBitmaps({ disableSeekReplay })`: page export, dirty pages.
    WindowSeek,
    /// `prepareRerenderForPage`: a page scrolled into view.
    PageSeek,
    /// `getPageBitmap({ fromStart })`: the reference walk.
    FromStart,
}

impl Pages {
    fn laid_out(data: &[u8]) -> Self {
        let word_doc = futures::executor::block_on(WordDocument::load(data, &Options::default()))
            .expect("load the document");
        let (host, painters) = PerPageRecordingHost::new(40);
        let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
        renderer.sync_word_document(&word_doc);
        renderer.mark_full_repaint();
        renderer
            .render_with_numbering_rc(
                Rc::clone(word_doc.document.as_ref().unwrap()),
                // The browser exports pages without the editing marks.
                &Options {
                    show_crop_marks: false,
                    ..options_for_seek_tests()
                },
                word_doc.numbering_part.as_ref(),
                word_doc.header_lines.as_deref(),
                word_doc.footer_lines.as_deref(),
                Some(&word_doc.comments),
            )
            .unwrap();
        renderer.clear_dirty_regions();
        Self { renderer, painters }
    }

    fn page_count(&self) -> usize {
        self.renderer.page_count()
    }

    /// Paints `page` (from 1) alone, as the worker does.
    fn repaint(&mut self, page: usize, how: Repaint) -> Vec<Op> {
        for painter in &self.painters {
            painter.clear();
        }
        let renderer = &mut self.renderer;
        let previous_limit = renderer.layout_page_limit();
        renderer.set_visible_page_range(Some(page..=page));
        renderer.set_layout_page_limit(Some(page));
        match how {
            Repaint::WindowSeek => renderer.prefer_visible_window_seek_once(),
            Repaint::PageSeek => renderer.prepare_rerender_for_page(page - 1),
            Repaint::FromStart => {
                renderer.clear_paragraph_render_cache();
                renderer.disable_seek_replay_once();
            }
        }
        renderer.mark_full_repaint();
        renderer.freeze_selection_for_pixel_rerender();
        renderer.skip_change_detection_once();
        renderer.rerender_with_cached_state().unwrap();
        renderer.clear_dirty_regions();
        renderer.set_visible_page_range(None);
        renderer.set_layout_page_limit(previous_limit);
        self.painted(page)
    }

    fn painted(&self, page: usize) -> Vec<Op> {
        self.painters[page - 1]
            .ops()
            .into_iter()
            .filter(|op| {
                matches!(
                    op,
                    Op::FillText(..)
                        | Op::FillShapedText(..)
                        | Op::FillRect(..)
                        | Op::StrokeRect(..)
                        | Op::MoveTo(..)
                        | Op::LineTo(..)
                        | Op::Translate(..)
                        | Op::Scale(..)
                )
            })
            .collect()
    }
}

/// The pages whose repaint differs from the first full render.
fn mismatches(data: &[u8]) -> Vec<String> {
    let mut pages = Pages::laid_out(data);
    let count = pages.page_count();
    let full: Vec<_> = (1..=count).map(|page| pages.painted(page)).collect();
    let mut wrong = Vec::new();
    for how in [Repaint::WindowSeek, Repaint::PageSeek, Repaint::FromStart] {
        for page in 1..=count {
            let ours = pages.repaint(page, how);
            if ours != full[page - 1] {
                let first = ours
                    .iter()
                    .zip(&full[page - 1])
                    .position(|(ours, full)| ours != full);
                wrong.push(format!(
                    "{how:?} page {page}/{count}: {} ops, {} in the full render, first difference {first:?}: {:?} / {:?}",
                    ours.len(),
                    full[page - 1].len(),
                    first.map(|at| &ours[at]),
                    first.map(|at| &full[page - 1][at]),
                ));
            }
        }
    }
    wrong
}

fn assert_repaints_match(name: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../public/fixtures")
        .join(name);
    let wrong = mismatches(&std::fs::read(path).unwrap());
    assert!(wrong.is_empty(), "{name}:\n{}", wrong.join("\n"));
}

#[test]
fn a_later_page_keeps_the_rows_of_a_floating_table_begun_before_it() {
    for name in [
        "word-windows-edge-floating-table-continuation-header-and-natural-only-compat14.docx",
        "word-windows-edge-floating-table-continuation-header-before-natural-compat15.docx",
        "word-windows-edge-floating-facing-continuation-natural-only-inside-start1-compat15.docx",
        "word-windows-feature-probe-w5-floattables-w5-floattables-long-table-splits.docx",
    ] {
        assert_repaints_match(name);
    }
}

#[test]
fn a_section_after_a_styled_page_break_stays_on_its_page() {
    for name in [
        "word-windows-edge-styled-page-break-continuous-columns-change-compat15.docx",
        "word-windows-edge-styled-page-break-next-column-double-compat12.docx",
    ] {
        assert_repaints_match(name);
    }
}

#[test]
fn a_later_page_continues_the_line_numbers() {
    assert_repaints_match(
        "word-windows-feature-probe-pagination-sm2-sm2-nextpage-linenum-continuous.docx",
    );
}

#[test]
fn horizontally_scaled_text_replays_at_the_same_positions() {
    assert_repaints_match("word-windows-feature-probe-chars-scale-scale-arial-90.docx");
}
