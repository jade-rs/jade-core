//! Enter, a join, their undo and formatting in lazy mode resume at the first visible page. Every
//! visible page must then look as it does when the document is laid out from its start.
use super::*;
use jade_docx_reader::document::{
    BorderEdge, ParagraphBorders, SectionProperties, SectionRange, Spacing,
};
use jade_painter::recording::{Op, RecordingPainter};
use proptest::prelude::*;

const HOST_PAGES: usize = 120;

/// Where Enter lands: a paragraph counted from the first one that starts on
/// the visible window, and how far into its text, in quarters.
#[derive(Clone, Copy, Debug)]
struct Enter {
    paragraph: usize,
    quarter: usize,
    then_undo: bool,
}

fn numbering() -> NumberingPart {
    NumberingPart::from_xml(r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#).unwrap()
}

fn paragraphs(document: &mut Document) -> &mut Vec<BodyElement> {
    &mut document.body.as_mut().unwrap().elements
}

fn paragraph(document: &mut Document, index: usize) -> &mut Paragraph {
    let BodyElement::Paragraph(paragraph) = &mut paragraphs(document)[index] else {
        unreachable!("the test document has only paragraphs")
    };
    paragraph
}

/// Paragraphs of one to about thirty lines, so that pages break both between
/// paragraphs and inside them; every third one is numbered.
fn document() -> Document {
    let texts: Vec<_> = (0..90)
        .map(|index| format!("paragraph {index} ").repeat([1, 40, 3, 120, 8][index % 5]))
        .collect();
    let mut document =
        doc_with_paragraph_texts(&texts.iter().map(String::as_str).collect::<Vec<_>>());
    for index in (0..texts.len()).step_by(3) {
        paragraph(&mut document, index).properties = Some(ParagraphProperties {
            numbering: Some(Numbering {
                id: Some("1".into()),
                level: Some(0),
            }),
            ..Default::default()
        });
    }
    document
}

fn painted(page: &RecordingPainter) -> Vec<Op> {
    page.ops()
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
            )
        })
        .collect()
}

/// [`document`] with some paragraphs kept with the next one, as a heading is,
/// and with boxes: paragraphs that share borders and drop the space between
/// them, so that each depends on the one after it.
fn document_with_groups() -> Document {
    let mut document = document();
    let edge = || {
        Some(BorderEdge {
            val: Some("single".into()),
            size_eighths: Some(8),
            space: Some(4),
            ..Default::default()
        })
    };
    for index in 0..paragraphs(&mut document).len() {
        let properties = paragraph(&mut document, index)
            .properties
            .get_or_insert_default();
        properties.keep_next = (index % 5 == 2).then_some(true);
        if index % 7 < 4 {
            properties.contextual_spacing = Some(true);
            properties.spacing = Some(Spacing {
                before: Some(12.0),
                after: Some(12.0),
                ..Default::default()
            });
            properties.borders = Some(ParagraphBorders {
                top: edge(),
                bottom: edge(),
                left: edge(),
                right: edge(),
                between: edge(),
                ..Default::default()
            });
        }
    }
    document
}

struct Editor {
    document: Document,
    numbering: NumberingPart,
    options: Options,
    renderer: CanvasRenderer<RecordingPainter>,
    pages: Vec<RecordingPainter>,
    /// What each page shows: its last painting, which an edit that leaves the
    /// page as it was does not repeat.
    shown: Vec<Vec<Op>>,
    window: std::ops::RangeInclusive<usize>,
    /// What the edits paint themselves; the rest is fetched page by page.
    paint: Option<Paint>,
}

#[derive(Clone, Copy, Debug)]
enum Paint {
    EditedPage,
    Nothing,
}

/// Every way a lazy edit may split its painting with the host's page fetch.
const PAINTS: [Option<Paint>; 3] = [None, Some(Paint::EditedPage), Some(Paint::Nothing)];

impl Editor {
    fn new(visible: usize, paint: Option<Paint>) -> Self {
        Self::with_document(document(), visible, paint)
    }

    fn with_document(document: Document, visible: usize, paint: Option<Paint>) -> Self {
        let options = Options {
            show_crop_marks: false,
            ..options_for_seek_tests()
        };
        let numbering = numbering();
        let (host, pages) = PerPageRecordingHost::new(HOST_PAGES);
        let mut renderer = CanvasRenderer::with_host(Box::new(host), false).unwrap();
        renderer
            .render_with_numbering(&document, &options, Some(&numbering), None, None, None)
            .unwrap();
        renderer.clear_dirty_regions();
        let shown = pages.iter().map(painted).collect();
        let window = visible..=visible + 2;
        renderer.set_visible_page_range(Some(window.clone()));
        Self {
            document,
            numbering,
            options,
            renderer,
            pages,
            shown,
            window,
            paint,
        }
    }

    fn first_visible_paragraph(&mut self) -> usize {
        (0..paragraphs(&mut self.document).len())
            .find(|&index| {
                self.renderer
                    .cached_paragraph_start_page(index)
                    .is_some_and(|page| page >= *self.window.start())
            })
            .expect("a paragraph starts in the window")
    }

    fn is_numbered(&mut self, index: usize) -> bool {
        paragraph(&mut self.document, index)
            .properties
            .as_ref()
            .is_some_and(|properties| properties.numbering.is_some())
    }

    fn enter(&mut self, edited: usize, quarter: usize) {
        let height = self.renderer.cached_paragraph_height(edited);
        let mut second = paragraph(&mut self.document, edited).clone();
        let text = &mut paragraph(&mut self.document, edited).runs[0].text;
        let offset = text.len() * quarter / 4;
        second.runs[0].text = text.split_off(offset);
        let at_end = second.runs[0].text.is_empty();
        paragraphs(&mut self.document).insert(edited + 1, BodyElement::from_paragraph(second));

        self.renderer.set_incremental_dirty_from(edited);
        if self.is_numbered(edited) {
            self.renderer
                .apply_paragraph_break_cache_shift_batch(edited, 1);
            self.renderer
                .invalidate_layout_from_keep_render_cache(edited);
            let after: Vec<_> = (edited..paragraphs(&mut self.document).len()).collect();
            self.renderer
                .invalidate_paragraph_render_cache_indices(&after);
            self.renderer.invalidate_paragraph_wrap_cache_from(edited);
        } else {
            self.renderer
                .set_paragraph_break_optimizations(edited, at_end, height);
        }
    }

    fn undo_enter(&mut self, edited: usize) {
        let BodyElement::Paragraph(second) = paragraphs(&mut self.document).remove(edited + 1)
        else {
            unreachable!("the test document has only paragraphs")
        };
        paragraph(&mut self.document, edited).runs[0]
            .text
            .push_str(&second.runs[0].text);
        self.renderer.set_incremental_dirty_from(edited);
        self.renderer
            .set_band_redraw_suppressed_for_structural_edit(true);
        self.renderer.mark_paragraph_dirty(edited);
        self.renderer.invalidate_layout_from(edited);
        self.renderer.invalidate_paragraph_wrap_cache_from(edited);
    }

    /// Repaints each visible page not in `current` on its own, as the worker
    /// does for a bitmap fetch after an edit.
    fn fetch_pages(&mut self, current: &[usize]) {
        for page in self.window.clone() {
            if current.contains(&page) {
                continue;
            }
            self.pages[page - 1].clear();
            self.renderer.set_visible_page_range(Some(page..=page));
            self.renderer.set_layout_page_limit(Some(page));
            self.renderer.prefer_visible_window_seek_once();
            self.renderer
                .mark_dirty_rect(jade_docx_layout::layout_cache::DirtyRect::new(
                    0.0,
                    0.0,
                    1.0,
                    1.0,
                    page - 1,
                ));
            self.renderer.freeze_selection_for_pixel_rerender();
            self.renderer.skip_change_detection_once();
            self.renderer.rerender_with_cached_state().unwrap();
            self.renderer.clear_dirty_regions();
        }
        self.renderer
            .set_visible_page_range(Some(self.window.clone()));
        self.renderer
            .set_layout_page_limit(Some(*self.window.end()));
    }

    /// Renders the edit from the first visible page and compares the pages
    /// from the edited one on with a layout from the start.
    fn render_and_compare(&mut self, edited: usize, anchor: usize, label: &str) {
        let resumes = |renderer: &CanvasRenderer<RecordingPainter>| {
            let (exact, earlier, _) = renderer.window_seek_stats();
            exact + earlier + renderer.span_seek_consumed.get()
        };
        for page in &self.pages {
            page.clear();
        }
        let before = resumes(&self.renderer);
        let end = *self.window.end();
        self.renderer.prefer_visible_window_seek_once();
        self.renderer
            .mark_dirty_from_paragraph_to_end_bounded(edited, end);
        self.renderer.set_layout_page_limit(Some(end));
        if let Some(paint) = self.paint {
            self.renderer.paint_lazy_edit_once(match paint {
                Paint::EditedPage => LazyEditPaint::Page(anchor),
                Paint::Nothing => LazyEditPaint::Nothing,
            });
        }
        self.renderer
            .render_with_numbering(
                &self.document,
                &self.options,
                Some(&self.numbering),
                None,
                None,
                None,
            )
            .unwrap();
        self.renderer.clear_dirty_regions();
        assert!(
            resumes(&self.renderer) > before,
            "{label}: walked from the start"
        );
        assert!(
            self.renderer.seek_pass_record.borrow().from > 0,
            "{label}: resumed at the first paragraph"
        );
        if let Some(paint) = self.paint {
            let edited_pages = self
                .pages
                .iter()
                .enumerate()
                .filter(|(_, page)| !painted(page).is_empty())
                .map(|(index, _)| index + 1)
                .collect::<Vec<_>>();
            match paint {
                Paint::Nothing => assert!(edited_pages.is_empty(), "{label}"),
                Paint::EditedPage => assert!(edited_pages.len() <= 1, "{label}"),
            }
            self.fetch_pages(&edited_pages);
        }

        let (host, expected) = PerPageRecordingHost::new(HOST_PAGES);
        let mut fresh = CanvasRenderer::with_host(Box::new(host), false).unwrap();
        fresh.set_visible_page_range(Some(self.window.clone()));
        fresh.set_layout_page_limit(Some(end));
        fresh
            .render_with_numbering(
                &self.document,
                &self.options,
                Some(&self.numbering),
                None,
                None,
                None,
            )
            .unwrap();
        for (page, shown) in self.pages.iter().zip(&mut self.shown) {
            // A page that was cleared may have come out blank. One that was not
            // keeps its pixels: a walk that ends at the top of a page sets the
            // font there and draws nothing.
            if page.ops().iter().any(|op| matches!(op, Op::ClearRect(..))) {
                shown.clear();
            }
            shown.extend(painted(page));
        }
        for page in anchor..=end {
            assert_eq!(
                self.shown[page - 1],
                painted(&expected[page - 1]),
                "{label}: paragraph {edited}, page {page}"
            );
        }
        // Paragraphs past the window keep the page of an earlier layout.
        for index in 0..paragraphs(&mut self.document).len() {
            let Some(page) = fresh.cached_paragraph_start_page(index) else {
                continue;
            };
            assert_eq!(
                self.renderer.cached_paragraph_start_page(index),
                Some(page),
                "{label}: start page of paragraph {index}"
            );
        }
    }
}

/// Formatting of the paragraphs `paragraph..=paragraph + more`, counted from the
/// first one that starts on the visible window.
#[derive(Clone, Copy, Debug)]
struct Formatting {
    paragraph: usize,
    more: usize,
    kind: FormattingKind,
}

#[derive(Clone, Copy, Debug)]
enum FormattingKind {
    Bold,
    Size(f32),
    Centered,
    Indent(f32),
    /// Line spacing, and space before and after.
    Spacing(f32, f32),
    KeepNext,
    /// Adds the list to an unnumbered paragraph and takes it from a numbered
    /// one, so every later item is renumbered.
    ToggleList,
}

impl Editor {
    fn format(&mut self, from: usize, to: usize, kind: FormattingKind) {
        let height = self.renderer.cached_paragraph_height(from);
        let mut inline = false;
        for index in from..=to {
            let paragraph = paragraph(&mut self.document, index);
            match kind {
                FormattingKind::Bold | FormattingKind::Size(_) => {
                    inline = true;
                    for run in &mut paragraph.runs {
                        let properties = run.properties.get_or_insert_with(Default::default);
                        match kind {
                            FormattingKind::Size(size) => properties.font_size = Some(size),
                            _ => properties.bold = Some(properties.bold != Some(true)),
                        }
                    }
                }
                FormattingKind::Centered => {
                    paragraph
                        .properties
                        .get_or_insert_with(Default::default)
                        .alignment = Some("center".into());
                }
                FormattingKind::Indent(left) => {
                    paragraph
                        .properties
                        .get_or_insert_with(Default::default)
                        .indent = Some(crate::document::Indent {
                        left: Some(left),
                        ..Default::default()
                    });
                }
                FormattingKind::Spacing(line, around) => {
                    paragraph
                        .properties
                        .get_or_insert_with(Default::default)
                        .spacing = Some(crate::document::Spacing {
                        line: Some(line),
                        before: Some(around),
                        after: Some(around),
                        ..Default::default()
                    });
                }
                FormattingKind::KeepNext => {
                    paragraph
                        .properties
                        .get_or_insert_with(Default::default)
                        .keep_next = Some(true);
                }
                FormattingKind::ToggleList => {
                    let properties = paragraph.properties.get_or_insert_with(Default::default);
                    properties.numbering = match properties.numbering {
                        Some(_) => None,
                        None => Some(Numbering {
                            id: Some("1".into()),
                            level: Some(0),
                        }),
                    };
                }
            }
        }
        self.renderer
            .invalidate_paragraph_render_cache_range(from, to);
        if !inline {
            self.renderer
                .set_band_redraw_suppressed_for_structural_edit(true);
        }
        let retained = height
            .filter(|_| inline && from == to)
            .map(|height| (from, height));
        let end = *self.window.end();
        self.renderer
            .prepare_lazy_in_place_edit(from..=to, end, retained);
    }
}

fn check_formatting(visible: usize, paint: Option<Paint>, history: &[Formatting]) {
    let mut editor = Editor::new(visible, paint);
    for (step, formatting) in history.iter().enumerate() {
        let from = editor.first_visible_paragraph() + formatting.paragraph;
        let last = paragraphs(&mut editor.document).len() - 1;
        let to = (from + formatting.more).min(last);
        let Some(anchor) = editor
            .renderer
            .cached_paragraph_start_page(from)
            .filter(|page| from <= last && editor.window.contains(page))
        else {
            continue;
        };
        editor.format(from, to, formatting.kind);
        editor.render_and_compare(from, anchor, &format!("step {step} {formatting:?}"));
    }
}

#[test]
fn formatting_one_or_several_paragraphs_matches_a_full_layout() {
    use FormattingKind::*;
    for paragraph in [0, 1, 4] {
        for more in [0, 2] {
            let history = [
                Bold,
                Size(6.0),
                Size(20.0),
                Centered,
                Indent(48.0),
                ToggleList,
                Spacing(24.0, 12.0),
                KeepNext,
                ToggleList,
                Bold,
            ]
            .map(|kind| Formatting {
                paragraph,
                more,
                kind,
            });
            for paint in PAINTS {
                check_formatting(6, paint, &history);
            }
        }
    }
}

/// The last paragraph of page 9, and of page 11, ends where the page does. An
/// edit that keeps the layout walks on to the top of the next page, which it
/// must leave as it was.
#[test]
fn a_walk_that_ends_at_the_top_of_a_page_leaves_the_page_alone() {
    for visible in [9, 11] {
        for paint in PAINTS {
            for paragraph in [0, 1] {
                check_formatting(
                    visible,
                    paint,
                    &[Formatting {
                        paragraph,
                        more: 0,
                        kind: FormattingKind::Bold,
                    }],
                );
            }
        }
    }
}

/// The font size of one paragraph changes in a group that Word keeps on one
/// page.
#[test]
fn resizing_a_paragraph_kept_with_the_next_matches_a_full_layout() {
    for paint in PAINTS {
        for (paragraph, more) in [(2, 3), (3, 3), (1, 2)] {
            for resized in paragraph..=paragraph + more {
                for size in [8.0, 20.0, 30.0] {
                    check_formatting(
                        6,
                        paint,
                        &[
                            Formatting {
                                paragraph,
                                more,
                                kind: FormattingKind::KeepNext,
                            },
                            Formatting {
                                paragraph: resized,
                                more: 0,
                                kind: FormattingKind::Size(size),
                            },
                        ],
                    );
                }
            }
        }
    }
}

/// A band repaints one paragraph, so formatting several must not take it: the
/// others would keep their old look.
#[test]
fn only_formatting_one_paragraph_repaints_a_band() {
    let kind_after = |more: usize| {
        let mut editor = Editor::new(6, None);
        editor.renderer.set_band_redraw_enabled(true);
        // The short paragraph after the first one that starts in the window.
        let from = (editor.first_visible_paragraph()..)
            .find(|index| index % 5 == 2 && index % 3 != 0)
            .unwrap();
        let anchor = editor.renderer.cached_paragraph_start_page(from).unwrap();
        editor.format(from, from + more, FormattingKind::Bold);
        editor
            .renderer
            .set_layout_page_limit(Some(*editor.window.end()));
        editor
            .renderer
            .render_with_numbering(
                &editor.document,
                &editor.options,
                Some(&editor.numbering),
                None,
                None,
                None,
            )
            .unwrap();
        assert!(editor.window.contains(&anchor));
        editor.renderer.band_redraw_taken.get()
    };
    assert_eq!(kind_after(0), 1);
    assert_eq!(kind_after(1), 0);
}

fn check(visible: usize, paint: Option<Paint>, history: &[Enter]) {
    let mut editor = Editor::new(visible, paint);
    for (step, enter) in history.iter().enumerate() {
        let edited = editor.first_visible_paragraph() + enter.paragraph;
        let page_of = |editor: &Editor| {
            editor
                .renderer
                .cached_paragraph_start_page(edited)
                .filter(|page| editor.window.contains(page))
        };
        let Some(anchor) = page_of(&editor) else {
            continue;
        };
        editor.enter(edited, enter.quarter);
        editor.render_and_compare(edited, anchor, &format!("step {step} {enter:?}"));
        if enter.then_undo {
            let anchor = page_of(&editor).expect("the split paragraph stays in the window");
            editor.undo_enter(edited);
            editor.render_and_compare(edited, anchor, &format!("step {step} undo of {enter:?}"));
        }
    }
}

#[test]
fn enter_at_the_start_middle_and_end_matches_a_full_layout() {
    for paragraph in [0, 1, 4] {
        for then_undo in [false, true] {
            let history = [0, 2, 4, 0].map(|quarter| Enter {
                paragraph,
                quarter,
                then_undo,
            });
            for paint in PAINTS {
                check(6, paint, &history);
            }
        }
    }
}

/// A join of a paragraph, counted as in [`Enter`], with the next one.
#[derive(Clone, Copy, Debug)]
struct Join {
    paragraph: usize,
    then: After,
}

#[derive(Clone, Copy, Debug)]
enum After {
    Keep,
    Undo,
    UndoAndRedo,
}

fn check_joins(document: &Document, visible: usize, paint: Option<Paint>, history: &[Join]) {
    let mut editor = Editor::with_document(document.clone(), visible, paint);
    for (step, join) in history.iter().enumerate() {
        let edited = editor.first_visible_paragraph() + join.paragraph;
        let starts_in_window = editor
            .renderer
            .cached_paragraph_start_page(edited)
            .is_some_and(|page| editor.window.contains(&page));
        if !starts_in_window || edited + 1 >= paragraphs(&mut editor.document).len() {
            continue;
        }
        let first = paragraphs(&mut editor.document)[edited].clone();
        let second = paragraphs(&mut editor.document)[edited + 1].clone();
        let joined = |editor: &mut Editor| {
            let BodyElement::Paragraph(second) =
                paragraphs(&mut editor.document).remove(edited + 1)
            else {
                unreachable!("the test document has only paragraphs")
            };
            paragraph(&mut editor.document, edited).runs[0]
                .text
                .push_str(&second.runs[0].text);
        };
        let render = |editor: &mut Editor, what: &str| {
            // The joined lines can move to the page above, if that is visible.
            let start = *editor.window.start();
            let anchor = editor
                .renderer
                .cached_paragraph_start_page(edited)
                .unwrap_or(start);
            let end = *editor.window.end();
            editor.renderer.drop_document_cache();
            editor.renderer.prepare_lazy_structural_edit(edited, end);
            let label = format!("{what} {step} of {history:?}");
            editor.render_and_compare(edited, anchor.saturating_sub(1).max(start), &label);
        };
        joined(&mut editor);
        render(&mut editor, "join");
        if matches!(join.then, After::Keep) {
            continue;
        }
        let elements = paragraphs(&mut editor.document);
        elements[edited] = first;
        elements.insert(edited + 1, second);
        render(&mut editor, "undone join");
        if matches!(join.then, After::UndoAndRedo) {
            joined(&mut editor);
            render(&mut editor, "redone join");
        }
    }
}

#[test]
fn a_join_its_undo_and_redo_match_a_full_layout() {
    for document in [document(), document_with_groups()] {
        for paragraph in 0..9 {
            for paint in PAINTS {
                let join = |then| Join { paragraph, then };
                check_joins(
                    &document,
                    6,
                    paint,
                    &[After::UndoAndRedo, After::Undo, After::Keep, After::Keep].map(join),
                );
            }
        }
    }
}

/// A chain of short paragraphs kept with the next one starts the first visible
/// page because it does not fit on the page above. Joining two of them takes a
/// line away, and then it fits.
#[test]
fn a_join_in_a_chain_that_then_fits_above_matches_a_full_layout() {
    const LENGTH: usize = 6;
    let chains = |before: usize| {
        let texts: Vec<_> = (0..400).map(|index| format!("line {index}")).collect();
        let mut document =
            doc_with_paragraph_texts(&texts.iter().map(String::as_str).collect::<Vec<_>>());
        for index in before..before + LENGTH - 1 {
            paragraph(&mut document, index).properties = Some(ParagraphProperties {
                keep_next: Some(true),
                ..Default::default()
            });
        }
        document
    };
    let page_of = |editor: &Editor, index| editor.renderer.cached_paragraph_start_page(index);
    let plain = Editor::with_document(chains(300), 2, None);
    let page_end = (0..300)
        .find(|&index| page_of(&plain, index) == Some(2))
        .expect("a second page");
    let mut moved = 0;
    for first in page_end - LENGTH..page_end {
        for joined in 0..LENGTH - 1 {
            for paint in PAINTS {
                let document = chains(first);
                let editor = Editor::with_document(document.clone(), 2, paint);
                if page_of(&editor, first) != Some(2) {
                    continue;
                }
                moved += usize::from(first + LENGTH - 1 == page_end);
                let join = Join {
                    paragraph: joined,
                    then: After::UndoAndRedo,
                };
                check_joins(&document, 2, paint, &[join]);
            }
        }
    }
    assert!(moved > 0, "no chain fits once it is a line shorter");
}

/// The layout of a join, its undo and its redo starts on the page above the
/// visible ones at the earliest, and ends where they do.
#[test]
fn a_join_its_undo_and_redo_lay_out_the_pages_in_view_alone() {
    const VISIBLE: usize = 60;
    let texts = vec!["a paragraph of three lines ".repeat(8); 1200];
    let document = doc_with_paragraph_texts(&texts.iter().map(String::as_str).collect::<Vec<_>>());
    for paragraph in [0, 1, 4] {
        let mut editor = Editor::with_document(document.clone(), VISIBLE, None);
        let count_from = |editor: &mut Editor, page: usize| {
            (0..paragraphs(&mut editor.document).len())
                .filter(|&index| editor.renderer.cached_paragraph_start_page(index) == Some(page))
                .count()
        };
        let per_page = count_from(&mut editor, VISIBLE - 1);
        let edited = editor.first_visible_paragraph() + paragraph;
        let second = paragraphs(&mut editor.document)[edited + 1].clone();
        for what in ["join", "undo", "redo"] {
            if what == "undo" {
                paragraphs(&mut editor.document).insert(edited + 1, second.clone());
            } else {
                paragraphs(&mut editor.document).remove(edited + 1);
            }
            let end = *editor.window.end();
            editor.renderer.drop_document_cache();
            editor.renderer.prepare_lazy_structural_edit(edited, end);
            editor.render_and_compare(edited, VISIBLE, what);
            let walked = editor.renderer.last_render_body_element_count() as usize;
            assert!(
                walked <= 5 * (per_page + 1),
                "{what} at {paragraph}: walked {walked} blocks, a page has {per_page}"
            );
        }
    }
}

#[test]
fn paragraphs_kept_with_the_next_after_taller_lines_match_a_full_layout() {
    let history = [
        (6, 0, FormattingKind::Spacing(28.190908, 0.0)),
        (4, 3, FormattingKind::KeepNext),
    ]
    .map(|(paragraph, more, kind)| Formatting {
        paragraph,
        more,
        kind,
    });
    for paint in PAINTS {
        check_formatting(3, paint, &history);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]
    #[test]
    fn formatting_histories_match_a_full_layout(
        visible in 2usize..12,
        paint in proptest::sample::select(&PAINTS[..]),
        history in proptest::collection::vec(
            (0usize..8, 0usize..4, prop_oneof![
                Just(FormattingKind::Bold),
                (6.0f32..24.0).prop_map(FormattingKind::Size),
                Just(FormattingKind::Centered),
                (0.0f32..120.0).prop_map(FormattingKind::Indent),
                (12.0f32..40.0, 0.0f32..24.0)
                    .prop_map(|(line, around)| FormattingKind::Spacing(line, around)),
                Just(FormattingKind::KeepNext),
                Just(FormattingKind::ToggleList),
            ]).prop_map(|(paragraph, more, kind)| Formatting { paragraph, more, kind }),
            1..6,
        ),
    ) {
        check_formatting(visible, paint, &history);
    }

    #[test]
    fn join_histories_match_a_full_layout(
        visible in 2usize..12,
        groups: bool,
        paint in proptest::sample::select(&PAINTS[..]),
        history in proptest::collection::vec(
            (0usize..10, prop_oneof![Just(After::Keep), Just(After::Undo), Just(After::UndoAndRedo)])
                .prop_map(|(paragraph, then)| Join { paragraph, then }),
            1..6,
        ),
    ) {
        let document = if groups { document_with_groups() } else { document() };
        check_joins(&document, visible, paint, &history);
    }

    #[test]
    fn enter_histories_match_a_full_layout(
        visible in 2usize..12,
        paint in proptest::sample::select(&PAINTS[..]),
        history in proptest::collection::vec(
            (0usize..8, 0usize..=4, any::<bool>()).prop_map(|(paragraph, quarter, then_undo)| Enter {
                paragraph,
                quarter,
                then_undo,
            }),
            1..6,
        ),
    ) {
        check(visible, paint, &history);
    }
}

/// A table goes in before a paragraph and moves the ones after it. Its cells
/// need a start page even when the edit left the painting to the host: the next
/// edit in a cell lays out and paints the pages around it.
#[test]
fn an_inserted_table_matches_a_full_layout() {
    for paint in PAINTS {
        for more in [0, 1, 4] {
            let mut editor = Editor::new(6, paint);
            let at = editor.first_visible_paragraph() + more;
            let anchor = editor.renderer.cached_paragraph_start_page(at).unwrap();
            paragraphs(&mut editor.document).insert(at, band_table_with_cell_paragraphs(3));
            editor
                .renderer
                .invalidate_paragraph_render_cache_range(at, at);
            editor
                .renderer
                .set_band_redraw_suppressed_for_structural_edit(true);
            let end = *editor.window.end();
            editor
                .renderer
                .prepare_lazy_in_place_edit(at..=at, end, None);
            editor.render_and_compare(at, anchor, &format!("{paint:?} table at {more}"));
            for cell in at..at + 3 {
                assert!(
                    editor.renderer.cached_paragraph_start_page(cell).is_some(),
                    "{paint:?} table at {more}: cell paragraph {cell}"
                );
            }
        }
    }
}

/// A table that starts before the visible pages gains and loses a row, and one
/// of its cells more text. The render resumes no later than the page the table
/// starts on, and the visible pages of the table and after it must follow.
#[test]
fn an_edited_table_that_starts_before_the_window_matches_a_full_layout() {
    fn rows(editor: &mut Editor, at: usize) -> &mut Vec<jade_docx_reader::document::TableRow> {
        let BodyElement::Table(table) = &mut paragraphs(&mut editor.document)[at] else {
            unreachable!("the table goes in at {at}")
        };
        &mut table.rows
    }
    fn edit(editor: &mut Editor, at: usize, label: &str) {
        let (start, end) = (*editor.window.start(), *editor.window.end());
        editor
            .renderer
            .set_band_redraw_suppressed_for_structural_edit(true);
        editor
            .renderer
            .prepare_lazy_in_place_edit(at..=at, end, None);
        editor.render_and_compare(at, start, label);
    }
    for paint in PAINTS {
        let mut editor = Editor::new(6, paint);
        let at = editor.first_visible_paragraph() - 2;
        let BodyElement::Table(mut table) = band_table_with_cell_paragraphs(2) else {
            unreachable!("a table")
        };
        table.rows = vec![table.rows[0].clone(); 60];
        paragraphs(&mut editor.document).insert(at, BodyElement::Table(table));
        edit(&mut editor, at, &format!("{paint:?} table"));

        let row = rows(&mut editor, at)[40].clone();
        rows(&mut editor, at).insert(40, row);
        edit(&mut editor, at, &format!("{paint:?} row added"));

        let BodyElement::Paragraph(cell) = &mut rows(&mut editor, at)[45].cells[0].blocks[0] else {
            unreachable!("the cells hold paragraphs")
        };
        cell.runs[0].text = "more text in the cell ".repeat(30);
        edit(&mut editor, at, &format!("{paint:?} cell filled"));

        rows(&mut editor, at).remove(10);
        edit(&mut editor, at, &format!("{paint:?} row removed"));

        paragraphs(&mut editor.document).remove(at);
        edit(&mut editor, at, &format!("{paint:?} table removed"));
    }
}

/// A page or section break goes in at a paragraph on the visible pages, and
/// comes out again.
#[test]
fn a_break_and_its_undo_match_a_full_layout() {
    fn edit(editor: &mut Editor, at: usize, label: &str) {
        let (start, end) = (*editor.window.start(), *editor.window.end());
        editor
            .renderer
            .invalidate_paragraph_render_cache_range(at, at);
        editor
            .renderer
            .set_band_redraw_suppressed_for_structural_edit(true);
        editor
            .renderer
            .prepare_lazy_in_place_edit(at..=at, end, None);
        editor.render_and_compare(at, start, label);
    }
    fn section(start: usize, end: usize, kind: &str) -> SectionRange {
        SectionRange {
            start,
            end,
            properties: Some(SectionProperties {
                section_type: Some(kind.into()),
                ..Default::default()
            }),
        }
    }
    let mut whole = document();
    let count = paragraphs(&mut whole).len();
    whole.sections = vec![section(0, count, "nextPage")];
    for paint in PAINTS {
        for more in [0, 1, 3] {
            let mut editor = Editor::with_document(whole.clone(), 6, paint);
            let at = editor.first_visible_paragraph() + more;
            let text = paragraph(&mut editor.document, at).runs[0].text.clone();
            let mut broken = text.clone();
            broken.insert(text.len() / 2, '\u{000C}');
            paragraph(&mut editor.document, at).runs[0].text = broken;
            edit(&mut editor, at, &format!("{paint:?} page break at {more}"));
            paragraph(&mut editor.document, at).runs[0].text = text;
            edit(
                &mut editor,
                at,
                &format!("{paint:?} page break undone at {more}"),
            );

            for kind in ["nextPage", "continuous", "evenPage", "oddPage"] {
                editor.document.sections =
                    vec![section(0, at + 1, "nextPage"), section(at + 1, count, kind)];
                edit(
                    &mut editor,
                    at,
                    &format!("{paint:?} {kind} break at {more}"),
                );
                editor.document.sections = whole.sections.clone();
                edit(
                    &mut editor,
                    at,
                    &format!("{paint:?} {kind} break undone at {more}"),
                );
            }
        }
    }
}
