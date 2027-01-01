//! The browser view as a [`WordSession`], so the Word models in
//! [`crate::word`] — styles, lists, search, outline, compare, AutoCorrect and
//! the rest of jade-office's ribbon — run in the IDE as they run in the
//! native and web apps.
//!
//! A model action runs on a detached session over the document: the view's
//! selection and what the last layout knew (cells, tables, pages, links) go
//! in, the action's commands run on a private executor, and the whole action
//! is one [`RunOnceEditCommand`] — one undo step, as one OK in a Word
//! dialog is — after which the view repaints the document.

use super::*;
use crate::canvas_renderer::HyperlinkRegion;
use crate::commands::snapshot_edit::{RunOnceEditCommand, SnapshotEditCommand};
use crate::word::{CellLayout, WordSession};
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// What the last layout knew, for the models that read it.
#[derive(Clone, Default)]
pub(super) struct LayoutFacts {
    cells: Vec<CellLayout>,
    cell_of_paragraph: HashMap<usize, usize>,
    table_orders: HashMap<usize, usize>,
    hyperlinks: Vec<HyperlinkRegion>,
    page_count: Option<usize>,
    paragraph_pages: HashMap<usize, usize>,
    /// `CanvasRenderer::displayed_page_labels`, page 1 first.
    page_labels: Vec<crate::fields::PageLabel>,
    /// `CanvasRenderer::has_page_labels`.
    has_page_labels: bool,
    /// Whether the layout reached the end of the document.
    layout_complete: bool,
    /// The text the view hides, by paragraph.
    hidden_text: HashMap<usize, Vec<std::ops::Range<usize>>>,
    /// The paragraphs whose mark the view hides, the next drawn on in line.
    hidden_marks: HashSet<usize>,
}

/// Where an action left the selection, and what it returned.
type Outcome<T> = (Option<SelectionRange>, T);

/// The actions that work on the header or footer being edited.
const HEADER_FOOTER_SESSIONS: &[&str] = &[
    "word_equation_edit",
    "word_insert_break",
    "word_insert_freeform",
    "word_insert_picture",
    "word_replace_all",
    "word_replace_synonym",
];

/// A [`WordSession`] over a document taken out of the view for one action.
pub(super) struct DetachedSession<'a> {
    document: &'a mut WordDocument,
    selection: Option<SelectionRange>,
    executor: CommandExecutor,
    facts: Rc<LayoutFacts>,
    /// Cells a model selected (the first and last cell ids): the view's own
    /// cell selection, put in by [`OffscreenDocumentView::select_with_word_session`].
    cells_selected: Option<(usize, usize)>,
}

impl WordSession for DetachedSession<'_> {
    fn word_document(&self) -> &WordDocument {
        self.document
    }

    fn selection_range(&self) -> Option<SelectionRange> {
        self.selection
    }

    fn set_selection_range(&mut self, range: Option<SelectionRange>) {
        self.selection = range;
    }

    fn hidden_text(&self, paragraph: usize) -> Vec<std::ops::Range<usize>> {
        self.facts
            .hidden_text
            .get(&paragraph)
            .cloned()
            .unwrap_or_default()
    }

    fn paragraph_mark_hidden(&self, paragraph: usize) -> bool {
        self.facts.hidden_marks.contains(&paragraph)
    }

    fn apply_command(
        &mut self,
        command: HeadlessCommand,
        keep_selection: bool,
    ) -> Result<(), String> {
        self.apply_commands(vec![command], keep_selection)
    }

    fn apply_commands(
        &mut self,
        commands: Vec<HeadlessCommand>,
        keep_selection: bool,
    ) -> Result<(), String> {
        let kept = self.selection;
        self.executor.begin_group();
        let after = crate::headless_api::apply_headless_commands_with_executor_to_document(
            self.document,
            &mut self.executor,
            self.selection,
            &HeadlessEditRequest { commands },
        );
        match after {
            Ok(after) => {
                self.executor.end_group();
                self.selection = if keep_selection { kept } else { after };
                Ok(())
            }
            Err(error) => {
                self.executor
                    .abort_group(&mut CommandContext::new(self.document, &mut self.selection));
                self.selection = kept;
                Err(error.to_string())
            }
        }
    }

    /// The [`RunOnceEditCommand`] around the action holds the document as it
    /// was, for its undo and for a failure.
    fn apply_final_commands(&mut self, commands: Vec<HeadlessCommand>) -> Result<(), String> {
        self.executor.discard_history(true);
        let result = self.apply_commands(commands, false);
        self.executor.discard_history(false);
        result
    }

    fn execute_command(
        &mut self,
        command: Box<dyn Command>,
        keep_selection: bool,
    ) -> Result<(), String> {
        // Marked, the text that goes stays beside the new: the selection
        // moves on with what it is in.
        let keep_selection = keep_selection
            && !(self.document.revision_session().is_some()
                && command.records_by_comparison(self.document));
        let kept = self.selection;
        let mut selection = self.selection;
        {
            let mut ctx = CommandContext::new(self.document, &mut selection);
            self.executor
                .execute(command, &mut ctx)
                .map_err(|error| error.to_string())?;
        }
        self.selection = if keep_selection { kept } else { selection };
        Ok(())
    }

    fn cell_id_for_paragraph(&self, paragraph: usize) -> Option<usize> {
        self.facts.cell_of_paragraph.get(&paragraph).copied()
    }

    fn cell_layout(&self, cell_id: usize) -> Option<&CellLayout> {
        self.facts.cells.get(cell_id)
    }

    fn cell_layouts(&self) -> &[CellLayout] {
        &self.facts.cells
    }

    fn table_order_for(&self, table_id: usize) -> Option<usize> {
        self.facts.table_orders.get(&table_id).copied()
    }

    fn hyperlink_regions(&self) -> Vec<HyperlinkRegion> {
        self.facts.hyperlinks.clone()
    }

    fn select_cells(&mut self, anchor_cell: usize, focus_cell: usize) -> Result<(), String> {
        // The view takes it after the action (`select_with_word_session`).
        self.cells_selected = Some((anchor_cell, focus_cell));
        Ok(())
    }

    fn page_count(&self) -> Option<usize> {
        self.facts.page_count
    }

    fn paragraph_page(&self, paragraph: usize) -> Option<usize> {
        self.facts.paragraph_pages.get(&paragraph).copied()
    }

    fn page_label(&self, page: usize) -> Option<crate::fields::PageLabel> {
        page.checked_sub(1)
            .and_then(|index| self.facts.page_labels.get(index))
            .cloned()
    }

    fn has_page_labels(&self) -> bool {
        self.facts.has_page_labels
    }

    /// The facts were read before the action ran, and the session cannot
    /// lay the document out itself: a host that runs a page-number command
    /// completes the layout first (`OffscreenDocumentView::complete_layout`).
    fn complete_layout(&mut self) -> bool {
        self.facts.layout_complete
    }
}

/// The most extra paints one host pass makes to settle what it drew, as the
/// renderer counts them: it raises a NUMPAGES or STYLEREF flag on at most
/// `MAX_FLAGGED_PAGE_TOTAL_PASSES` (2) passes in a row, so a total or
/// heading with no right value (one that moves the page it counts) stops
/// all the same. The native host draws its window once more at open and
/// leaves the pages stale after an edit; the browser has no idle paint of
/// its own, so it draws them here.
pub(super) const MAX_SETTLE_PAINTS: usize = 2;

/// What [`settle_drawn_pages`] did.
#[derive(Debug, Default)]
pub(super) struct Settled {
    /// Pages (0-based) drawn with a NUMPAGES total or a STYLEREF the pass
    /// proved wrong. The main thread fetches their bitmaps again; those in
    /// the visible range are drawn again already.
    pub(super) pages: std::collections::BTreeSet<usize>,
    /// The extra paints made, at most [`MAX_SETTLE_PAINTS`].
    pub(super) paints: usize,
}

/// The pages the pass just run drew a NUMPAGES or SECTIONPAGES total or a
/// STYLEREF on other than it ended with — every page for a total, as the
/// native host leaves them stale — and clears both flags. Empty, and
/// allocation-free, after a pass that drew them right, as every keystroke's
/// does.
#[inline]
fn take_wrong_pages<P>(renderer: &mut CanvasRenderer<P>) -> std::collections::BTreeSet<usize>
where
    P: jade_painter::Painter,
    P::Error: jade_canvas_painter::PainterError,
{
    let totals = renderer.take_page_totals_changed();
    if !totals && !renderer.has_style_reference_wrong_pages() {
        return std::collections::BTreeSet::new();
    }
    take_wrong_pages_cold(renderer, totals)
}

#[cold]
#[inline(never)]
fn take_wrong_pages_cold<P>(
    renderer: &mut CanvasRenderer<P>,
    totals: bool,
) -> std::collections::BTreeSet<usize>
where
    P: jade_painter::Painter,
    P::Error: jade_canvas_painter::PainterError,
{
    let count = renderer.page_count();
    let mut pages = if renderer.has_style_reference_wrong_pages() {
        renderer.take_style_reference_wrong_pages()
    } else {
        std::collections::BTreeSet::new()
    };
    if totals {
        pages.extend(0..count);
    }
    pages.retain(|&page| page < count);
    pages
}

/// Whole-page dirty rectangles for `pages` (0-based), as an edit's payload
/// reports a repainted page.
pub(super) fn whole_page_rects<P>(
    renderer: &CanvasRenderer<P>,
    pages: &std::collections::BTreeSet<usize>,
) -> Vec<DirtyRect>
where
    P: jade_painter::Painter,
    P::Error: jade_canvas_painter::PainterError,
{
    pages
        .iter()
        .filter_map(|&page| {
            let (width, height) = renderer.page_dimensions(page)?;
            Some(DirtyRect {
                page,
                x: 0.0,
                y: renderer.page_top_y(page),
                width,
                height,
            })
        })
        .collect()
}

/// Draws again the pages the pass just run drew a NUMPAGES total or a
/// STYLEREF on other than it ended with, as the native host's
/// `redraw_wrong_page_totals` does: the renderer shows the settled values
/// the second time. Only pages in the visible range are drawn; the rest
/// draw the settled values whenever they are drawn next. Each wrong page is
/// left a whole-page dirty rectangle, for the payload, and listed.
///
/// A pass that drew them right — typing that leaves the page count as it
/// was — costs two flag reads and paints nothing.
pub(super) fn settle_drawn_pages<P>(renderer: &mut CanvasRenderer<P>) -> Result<Settled, JsValue>
where
    P: jade_painter::Painter,
    P::Error: jade_canvas_painter::PainterError,
{
    let mut settled = Settled::default();
    loop {
        let wrong = take_wrong_pages(renderer);
        if wrong.is_empty() {
            break;
        }
        for rect in whole_page_rects(renderer, &wrong) {
            renderer.mark_dirty_rect(rect);
        }
        let visible = renderer.visible_page_range();
        let in_window = |page: usize| {
            visible
                .as_ref()
                .is_none_or(|range| range.contains(&(page + 1)))
        };
        // A page outside the window is not drawn here: its pixels are left
        // stale, so the next fetch of its bitmap draws it with the settled
        // values instead of handing out the old ones.
        for &page in wrong.iter().filter(|&&page| !in_window(page)) {
            renderer.forget_page_pixels(page);
        }
        let any_drawn = wrong.iter().any(|&page| in_window(page));
        settled.pages.extend(wrong);
        // Past the cap the pages stay as the last pass drew them: their
        // flags are taken above, so the next pass does not paint for them.
        if !any_drawn || settled.paints == MAX_SETTLE_PAINTS {
            break;
        }
        renderer.skip_change_detection_once();
        renderer.rerender_with_cached_state()?;
        settled.paints += 1;
    }
    Ok(settled)
}

/// Pages (0-based) a pass settled that no payload has reported yet: a
/// caller that drops its dirty regions keeps them here, outside the dirty
/// tracker, so a capture that clears the tracker without reporting it
/// (another unreported one) does not lose them. The next payload that is
/// reported takes them ([`report_kept_pages`]).
pub(super) type KeptPages = std::collections::BTreeSet<usize>;

/// Keeps `pages` (0-based) for the next reported payload, for a caller that
/// settled them but reports no dirty regions itself.
pub(super) fn keep_for_next_payload(
    kept: &mut KeptPages,
    pages: &std::collections::BTreeSet<usize>,
) {
    kept.extend(pages);
}

/// Takes the kept pages a payload can report now: those the renderer has
/// a page box for. A page past the end of a complete layout no longer
/// exists and is dropped; one past where a bounded pass stopped (a lazy
/// edit, an `ensureLayoutThroughPage` chunk) still does, and stays kept
/// for a payload that reaches it.
pub(super) fn take_reportable_kept_pages<P>(
    renderer: &CanvasRenderer<P>,
    kept: &mut KeptPages,
) -> std::collections::BTreeSet<usize>
where
    P: jade_painter::Painter,
    P::Error: jade_canvas_painter::PainterError,
{
    if kept.is_empty() {
        return std::collections::BTreeSet::new();
    }
    let complete = renderer.last_layout_complete();
    let (reportable, unlaid): (std::collections::BTreeSet<usize>, _) = std::mem::take(kept)
        .into_iter()
        .partition(|&page| renderer.page_dimensions(page).is_some());
    if !complete {
        *kept = unlaid;
    }
    reportable
}

/// Hands the kept pages the payload being built can report to it, each a
/// whole-page dirty rectangle ([`take_reportable_kept_pages`]).
pub(super) fn report_kept_pages<P>(renderer: &mut CanvasRenderer<P>, kept: &mut KeptPages)
where
    P: jade_painter::Painter,
    P::Error: jade_canvas_painter::PainterError,
{
    let pages = take_reportable_kept_pages(renderer, kept);
    for rect in whole_page_rects(renderer, &pages) {
        renderer.mark_dirty_rect(rect);
    }
}

/// The dirty regions of a lazy-mode edit's payload, which the main thread
/// fetches bitmaps for on demand: the pass's own, the pages
/// [`settle_drawn_pages`] draws again, and the `kept` pages earlier
/// unreported passes settled. A pass that repaints everything lists no region
/// of its own, so it reports every laid out page whole. Clears them, but for kept pages
/// past where a bounded pass stopped. Should settling fail, `kept` is left as
/// it was.
pub(super) fn take_lazy_payload_dirty_regions<P>(
    renderer: &mut CanvasRenderer<P>,
    kept: &mut KeptPages,
) -> Result<Vec<DirtyRect>, JsValue>
where
    P: jade_painter::Painter,
    P::Error: jade_canvas_painter::PainterError,
{
    let settled = settle_drawn_pages(renderer)?;
    if renderer.needs_full_repaint() {
        let mut pages = take_reportable_kept_pages(renderer, kept);
        pages.extend(settled.pages);
        // Not only the visible range: the edit moved that to its first change,
        // which can be far from the pages on screen. Pages past where a
        // bounded pass stopped are not laid out to report; the host fetches
        // those on screen again as their layout generation is old.
        pages.extend(0..renderer.page_count());
        renderer.clear_dirty_regions();
        return Ok(whole_page_rects(renderer, &pages));
    }
    report_kept_pages(renderer, kept);
    renderer.coalesce_dirty_regions();
    let dirty_regions = renderer.dirty_regions();
    renderer.clear_dirty_regions();
    Ok(dirty_regions)
}

/// [`OffscreenDocumentView::extend_layout`]'s layout: lays the document out,
/// without drawing, through `end_page` (1-based; `None`: to its end),
/// resuming from the last valid page-top snapshot where one qualifies, and
/// then settles what earlier passes drew ([`settle_drawn_pages`]): the pass
/// that reaches the last page is the one that learns the page count. The
/// side tables are read from `word_doc` in place.
pub(super) fn extend_renderer_layout<P>(
    renderer: &mut CanvasRenderer<P>,
    end_page: Option<usize>,
    options: &Options,
    word_doc: &WordDocument,
) -> Result<Settled, JsValue>
where
    P: jade_painter::Painter,
    P::Error: jade_canvas_painter::PainterError,
{
    let previous_visible_range = renderer.visible_page_range();
    let previous_limit = renderer.layout_page_limit();
    renderer.set_layout_page_limit(end_page);
    // An edit may have completed the layout meanwhile. A walk to an earlier
    // page would only drop what the pages after it registered.
    if renderer.last_layout_complete() {
        let settled = settle_drawn_pages(renderer)?;
        renderer.clear_dirty_regions();
        return Ok(settled);
    }
    // Preserve the current viewport window while extending layout in the
    // background. Expanding the visible range to `1..=end_page` makes later
    // edit renders treat the whole laid-out prefix as visible, which causes
    // avoidable tail bitmap churn.
    renderer.set_visible_page_range(previous_visible_range);
    // Resume the layout-only walk from the last valid page-top snapshot
    // instead of re-walking every laid-out page; falls back to the
    // from-start walk when no snapshot qualifies.
    renderer.prepare_layout_extension_seek(previous_limit, end_page.unwrap_or(usize::MAX), options);
    if let Some(document) = word_doc.document.as_ref() {
        renderer
            .render_layout_with_numbering_rc(
                Rc::clone(document),
                options,
                word_doc.numbering_part.as_ref(),
                word_doc.header_lines.as_deref(),
                word_doc.footer_lines.as_deref(),
                Some(&word_doc.comments),
            )
            .map_err(|e| JsValue::from_str(&format!("{e:?}")))?;
    }
    // Layout expansion should not leave dirty regions that can slow
    // subsequent renders; the caller reports the settled pages itself.
    renderer.clear_dirty_regions();
    let settled = settle_drawn_pages(renderer)?;
    renderer.clear_dirty_regions();
    Ok(settled)
}

/// The page to lay out through next, on the way to a paragraph on a page not
/// known yet. A pass may start from the first page (one with footnotes does),
/// so the steps grow, for all of them to cost a few layouts of the document.
pub(super) fn next_layout_limit(limit: Option<usize>) -> usize {
    limit.unwrap_or(0).saturating_mul(2).max(1)
}

/// [`OffscreenDocumentView::complete_layout`]'s layout: lays the document
/// out through its end when the last layout stopped short, keeping the
/// host's lazy-layout limit, and settles what earlier passes drew. Returns
/// whether the layout is complete, and what was settled.
pub(super) fn complete_renderer_layout<P>(
    renderer: &mut CanvasRenderer<P>,
    options: &Options,
    word_doc: &WordDocument,
) -> Result<(bool, Settled), JsValue>
where
    P: jade_painter::Painter,
    P::Error: jade_canvas_painter::PainterError,
{
    if renderer.last_layout_complete() {
        return Ok((true, Settled::default()));
    }
    let previous_limit = renderer.layout_page_limit();
    let settled = extend_renderer_layout(renderer, None, options, word_doc)?;
    let complete = renderer.last_layout_complete();
    // The host's lazy-layout limit stays its own.
    renderer.set_layout_page_limit(previous_limit);
    Ok((complete, settled))
}

impl OffscreenDocumentView {
    /// What the last layout knew, for a detached session.
    pub(super) fn layout_facts(&self) -> LayoutFacts {
        let renderer = self.renderer.borrow();
        let cells = renderer.cell_layouts_debug_ref().to_vec();
        let mut cell_of_paragraph = HashMap::new();
        let mut table_orders = HashMap::new();
        for (id, cell) in cells.iter().enumerate() {
            for paragraph in &cell.paragraphs {
                cell_of_paragraph.entry(*paragraph).or_insert(id);
            }
            if let Some(order) = renderer.table_order_for(cell.table_id) {
                table_orders.insert(cell.table_id, order);
            }
        }
        let state = self.state.borrow();
        let paragraph_count = state
            .word_doc
            .as_ref()
            .map_or(0, WordDocument::paragraph_count);
        let mut hidden_text = HashMap::new();
        let mut hidden_marks = HashSet::new();
        if let Some(document) = state.word_doc.as_ref() {
            // From the document, not the layout: a lazily opened one is laid
            // out only as far as it was scrolled.
            for index in 0..paragraph_count {
                let hidden = renderer.hidden_text(document, index, &state.options);
                if !hidden.is_empty() {
                    hidden_text.insert(index, hidden);
                }
                if renderer.draws_next_paragraph_on(document, index, &state.options) {
                    hidden_marks.insert(index);
                }
            }
        }
        let paragraph_pages = (0..paragraph_count)
            .filter_map(|index| {
                renderer
                    .cached_paragraph_start_page(index)
                    .map(|page| (index, page))
            })
            .collect();
        LayoutFacts {
            cells,
            cell_of_paragraph,
            table_orders,
            hyperlinks: renderer.hyperlink_regions().to_vec(),
            page_count: Some(renderer.page_count()).filter(|count| *count > 0),
            paragraph_pages,
            page_labels: renderer.displayed_page_labels(),
            has_page_labels: renderer.has_page_labels(),
            layout_complete: renderer.last_layout_complete(),
            hidden_text,
            hidden_marks,
        }
    }

    /// Lays the document out through its end, without drawing, when the last
    /// layout stopped short (a lazily opened document lays out only what the
    /// viewport needs): what F9 and a table of contents' page numbers read
    /// first, so every page has its number. Returns whether the layout is
    /// complete afterwards.
    pub(super) fn complete_layout(&self) -> Result<bool, JsValue> {
        if self.renderer.borrow().last_layout_complete() {
            return Ok(true);
        }
        let (complete, metadata, settled) = {
            let state = self.state.borrow();
            let Some(word_doc) = state.word_doc.as_ref() else {
                return Ok(false);
            };
            let mut renderer = self.renderer.borrow_mut();
            // The command that follows repaints, and its render waits for
            // the images this pass started, as `ensureLayoutThroughPage`'s
            // caller waits for them.
            let (complete, settled) =
                complete_renderer_layout(&mut renderer, &state.options, word_doc)?;
            (complete, renderer.table_resize_metadata(), settled)
        };
        let mut state = self.state.borrow_mut();
        state.table_resize = metadata;
        // The pages the pass proved wrong go out with the payload of the
        // command that follows.
        keep_for_next_payload(&mut state.kept_settled_pages, &settled.pages);
        Ok(complete)
    }

    /// Reads from the document as a session: what a dialog opens on.
    pub(super) fn read_word_session<T>(
        &self,
        read: impl FnOnce(&DetachedSession<'_>) -> T,
    ) -> Result<T, JsValue> {
        self.read_word_session_knowing(self.layout_facts(), read)
    }

    /// [`Self::read_word_session`] with `facts` of the layout: the default
    /// for a read that needs none, as they take a walk of the document.
    pub(super) fn read_word_session_knowing<T>(
        &self,
        facts: LayoutFacts,
        read: impl FnOnce(&DetachedSession<'_>) -> T,
    ) -> Result<T, JsValue> {
        let facts = Rc::new(facts);
        let selection = self.current_selection();
        let mut state = self.state.borrow_mut();
        let document = state
            .word_doc
            .as_mut()
            .ok_or_else(|| JsValue::from_str("No document loaded"))?;
        let session = DetachedSession {
            document,
            selection: Some(selection),
            executor: CommandExecutor::new(),
            facts,
            cells_selected: None,
        };
        Ok(read(&session))
    }

    /// Runs a model action that only selects — 選択 ▸ セル/行/列/表, a word,
    /// a sentence — and puts the selection it made, cells included, in the
    /// view. Nothing in the document changes and no undo step is recorded.
    pub(super) fn select_with_word_session(
        &self,
        action: impl FnOnce(&mut DetachedSession<'_>) -> Result<(), String>,
    ) -> Result<(), JsValue> {
        let facts = Rc::new(self.layout_facts());
        let selection = self.current_selection();
        let (selection, cells) = {
            let mut state = self.state.borrow_mut();
            let document = state
                .word_doc
                .as_mut()
                .ok_or_else(|| JsValue::from_str("No document loaded"))?;
            let mut session = DetachedSession {
                document,
                selection: Some(selection),
                executor: CommandExecutor::new(),
                facts,
                cells_selected: None,
            };
            action(&mut session).map_err(|error| JsValue::from_str(&error))?;
            (session.selection, session.cells_selected)
        };
        let range = {
            let mut renderer = self.renderer.borrow_mut();
            match cells.and_then(|(anchor, focus)| {
                Some((anchor, focus, renderer.cell_selection_range(anchor, focus)?))
            }) {
                Some((anchor, focus, range)) => {
                    renderer.set_selection_range(Some(range));
                    renderer.set_cell_selection(anchor, focus);
                    Some(range)
                }
                None => {
                    renderer.clear_cell_selection();
                    renderer.set_selection_range(selection);
                    selection
                }
            }
        };
        if let Some(range) = range {
            self.state.borrow_mut().selection = Some(range);
        }
        Ok(())
    }

    /// Runs one Word model action — a dialog's OK, a ribbon button — as one
    /// undo step and repaints the document. `name` starts with `word_`, which
    /// tells the repaint to read the styles again. `action` returns its own result,
    /// which comes back with the repaint payload as `result`.
    pub(super) fn run_word_session<T: serde::Serialize + 'static>(
        &self,
        name: &'static str,
        action: impl FnOnce(&mut DetachedSession<'_>) -> Result<T, String> + 'static,
    ) -> Result<JsValue, JsValue> {
        self.run_word_session_at(name, None, action)
    }

    pub(super) fn edits_header_footer(&self) -> bool {
        self.state.borrow().editing_mode != EditingMode::Body
    }

    /// Runs a model action on the header or footer being edited, as one undo
    /// step. Its document is the story, and its selection the story's.
    pub(super) fn run_hf_session<T: serde::Serialize>(
        &self,
        name: &str,
        action: impl FnOnce(&mut DetachedSession<'_>) -> Result<T, String>,
    ) -> Result<JsValue, JsValue> {
        let compared = WordDocument::records_session_by_comparison(name);
        let mut outcome = None;
        let payload = self.apply_hf_field_edit(|document, role, variant, range| {
            document.edit_hf_story(role, variant, range, |story, selection| {
                let run = |story: &mut WordDocument| {
                    let mut session = DetachedSession {
                        document: story,
                        selection: *selection,
                        executor: CommandExecutor::new(),
                        facts: Rc::new(LayoutFacts::default()),
                        cells_selected: None,
                    };
                    outcome = Some(action(&mut session)?);
                    *selection = session.selection.or(*selection);
                    Ok(())
                };
                if compared {
                    story.without_recording(run)
                } else {
                    run(story)
                }
            })
        })?;
        if let (true, Some(outcome)) = (payload.is_object(), outcome) {
            let value = outcome
                .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
                .unwrap_or(JsValue::NULL);
            let _ = Reflect::set(&payload, &JsValue::from_str("result"), &value);
        }
        Ok(payload)
    }

    /// [`Self::run_word_session`] whose repaint keeps paragraph `anchor`'s
    /// page in view, as the headless path's does for an edit at the caret.
    pub(super) fn run_word_session_at<T: serde::Serialize + 'static>(
        &self,
        name: &'static str,
        anchor: Option<usize>,
        action: impl FnOnce(&mut DetachedSession<'_>) -> Result<T, String> + 'static,
    ) -> Result<JsValue, JsValue> {
        let mut action = Some(action);
        self.run_word_session_with(name, anchor, None, move |session| match action.take() {
            Some(action) => action(session),
            None => Err(format!("{name} runs once")),
        })
    }

    /// [`Self::run_word_session_at`] for an action that changes the text of no
    /// body paragraph but `changes`; redo runs it again. See
    /// [`SnapshotEditCommand::in_paragraphs`].
    pub(super) fn run_word_session_with<T: serde::Serialize + 'static>(
        &self,
        name: &'static str,
        anchor: Option<usize>,
        changes: Option<Vec<usize>>,
        mut action: impl FnMut(&mut DetachedSession<'_>) -> Result<T, String> + 'static,
    ) -> Result<JsValue, JsValue> {
        if HEADER_FOOTER_SESSIONS.contains(&name) && self.edits_header_footer() {
            return self.run_hf_session(name, action);
        }
        let facts = Rc::new(self.layout_facts());
        let selection = self.current_selection();
        // Models that edit the package (themes, styles, the glossary) need
        // the round-trip XML a lazily opened document builds on its first
        // export.
        if let Some(document) = self.state.borrow_mut().word_doc.as_mut() {
            document
                .ensure_roundtrip_xml()
                .map_err(|error| JsValue::from_str(&error.to_string()))?;
        }
        let outcome: Rc<RefCell<Option<Outcome<T>>>> = Rc::new(RefCell::new(None));
        let sink = Rc::clone(&outcome);
        let payload = self.apply_document_command_at(anchor, move |_| {
            let edit = move |document: &mut WordDocument| {
                let mut selection = Some(selection);
                let mut run = |document: &mut WordDocument, selection: &mut Option<_>| {
                    let mut session = DetachedSession {
                        document,
                        selection: *selection,
                        executor: CommandExecutor::new(),
                        facts: Rc::clone(&facts),
                        cells_selected: None,
                    };
                    let result = action(&mut session)?;
                    *selection = session.selection;
                    Ok::<_, String>(result)
                };
                let recorded = document.revision_session().is_some()
                    && (WordDocument::records_session_by_comparison(name)
                        || WordDocument::records_by_comparison(name));
                let result = if recorded {
                    document.recording_by_comparison(&mut selection, run)?
                } else {
                    run(document, &mut selection)?
                };
                *sink.borrow_mut() = Some((selection, result));
                Ok(())
            };
            match changes {
                Some(changes) => Box::new(SnapshotEditCommand::in_paragraphs(name, changes, edit)),
                None => Box::new(RunOnceEditCommand::new(name, edit)),
            }
        })?;
        let Some((selection, result)) = outcome.borrow_mut().take() else {
            return Ok(payload);
        };
        if let Some(range) = selection {
            self.state.borrow_mut().selection = Some(range);
            self.renderer.borrow_mut().set_selection_range(Some(range));
        }
        if payload.is_object() {
            let value = result
                .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
                .unwrap_or(JsValue::NULL);
            let _ = Reflect::set(&payload, &JsValue::from_str("result"), &value);
        }
        Ok(payload)
    }
}

/// The view shows markup itself ([`OffscreenDocumentView::set_markup_view`]);
/// a detached session only reads what the markup models read.
impl crate::word::markup::WordMarkupDisplay for DetachedSession<'_> {
    fn set_revision_display(
        &mut self,
        _markup: bool,
        _original: bool,
        _view: crate::revision_view::RevisionView,
    ) -> Result<bool, String> {
        Err("markup is the view's own".to_string())
    }
}

/// Runs the reference tool named `kind` on `document`, as the view does, for
/// the tests this crate shares with the document core. All of the document is
/// on its first page. `None` when there is no such tool.
#[cfg(test)]
pub(crate) fn reference_edit(
    kind: &str,
    document: &mut WordDocument,
    selection: SelectionRange,
) -> Option<Result<(), String>> {
    use crate::document::TocOptions;
    use crate::word::references::{captions::*, citations::*, crossref::*, index::*, toc::*};
    use crate::word_document::BuiltInToc;
    let facts = LayoutFacts {
        paragraph_pages: (0..document.paragraph_count())
            .map(|index| (index, 1))
            .collect(),
        page_labels: vec![crate::fields::PageLabel {
            value: 1,
            // What made the numbers there were found it otherwise.
            text: if kind.starts_with("update") { "2" } else { "1" }.into(),
        }],
        has_page_labels: true,
        page_count: Some(1),
        layout_complete: true,
        ..LayoutFacts::default()
    };
    let mut session = DetachedSession {
        document,
        selection: Some(selection),
        executor: CommandExecutor::new(),
        facts: Rc::new(facts),
        cells_selected: None,
    };
    let leader = || "dot".to_string();
    let refer = |session: &mut DetachedSession<'_>, kind, text| {
        let targets = session.reference_targets(&kind);
        let target = targets.first().ok_or("there is nothing to refer to")?;
        let target = target.clone();
        session
            .insert_cross_reference(&target, text, true)
            .map(|_| ())
    };
    Some(match kind {
        "insert_toc" => session
            .build_toc(
                "insert_table_of_contents",
                None,
                TocOptions::headings(1, 3),
                leader(),
            )
            .map(|_| ()),
        "insert_built_in_toc" => session
            .insert_built_in_toc(BuiltInToc::Automatic2)
            .map(|_| ()),
        "insert_manual_toc" => session.insert_manual_toc(),
        "replace_toc" => session
            .build_toc(
                "replace_table_of_contents",
                Some(0),
                TocOptions::headings(1, 1),
                "none".into(),
            )
            .map(|_| ()),
        "update_toc" => session.update_toc_at(0, false).map(|_| ()),
        "update_toc_pages" => session.update_toc_at(0, true).map(|_| ()),
        "remove_toc" => session.remove_toc(Some(0)),
        "insert_figure_caption" => {
            let dialog = session.caption_dialog(&[]);
            let anchor = selection.focus.paragraph;
            session.insert_caption(&dialog, anchor, "words").map(|_| ())
        }
        "refer_to_heading" => refer(&mut session, ReferenceType::Heading, ReferenceText::Text),
        "refer_to_heading_page" => refer(&mut session, ReferenceType::Heading, ReferenceText::Page),
        "refer_to_footnote" => refer(&mut session, ReferenceType::Footnote, ReferenceText::Number),
        "refer_to_caption" => refer(
            &mut session,
            ReferenceType::Caption("図".into()),
            ReferenceText::Number,
        ),
        "mark_entry" => session.mark_index_entry(&MarkEntryDialog::for_text("fee")),
        "mark_all_entries" => session
            .mark_all_index_entries(&MarkEntryDialog::for_text("alpha"))
            .map(|_| ()),
        "make_index" => session.insert_index(&IndexDialog::default()).map(|_| ()),
        "make_plain_index" => session
            .insert_index(&IndexDialog {
                columns: 1,
                ..IndexDialog::default()
            })
            .map(|_| ()),
        "update_indexes" => session.update_indexes().map(|_| ()),
        "mark_authority" => session.mark_citation(&MarkCitationDialog {
            long: "Case A".into(),
            short: "A".into(),
            category: 1,
        }),
        "make_authorities" => session.insert_table_of_authorities(&AuthoritiesDialog::default()),
        "update_authorities" => session.update_tables_of_authorities().map(|_| ()),
        "add_source" => session
            .add_source(Source {
                tag: "S".into(),
                title: "Deeds".into(),
                year: "2020".into(),
                source_type: "Book".into(),
                author: "Doe".into(),
                publisher: None,
                url: None,
            })
            .map(|_| ()),
        "cite_source" => session.insert_citation("S").map(|_| ()),
        "make_bibliography" => session.insert_bibliography(Some("文献")),
        "restyle_bibliography" => session.set_bibliography_style(BibliographyStyle::Mla),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "word_session_settle_tests.rs"]
mod settle_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::PageLabel;

    #[test]
    fn laying_out_to_a_far_page_costs_a_few_layouts_of_it() {
        for page in [1, 2, 3, 40, 316, 5_000] {
            let mut limits = vec![next_layout_limit(None)];
            while *limits.last().unwrap() < page {
                limits.push(next_layout_limit(limits.last().copied()));
            }
            assert!(
                limits.iter().sum::<usize>() <= 4 * page,
                "{page}: {limits:?}"
            );
            assert!(limits[limits.len() - 1] < 2 * page.max(2));
        }
    }

    /// The detached session hands out the last layout's label for each
    /// physical page, and none for a page the layout did not have.
    #[test]
    fn page_label_reads_the_layouts_labels() {
        let mut document = futures::executor::block_on(WordDocument::load(
            &crate::word::new::blank_document(crate::word::new::Blank::Japanese),
            &Options::default(),
        ))
        .expect("a blank document loads");
        let labels = vec![
            PageLabel {
                value: 1,
                text: "1".into(),
            },
            PageLabel {
                value: 1,
                text: "i".into(),
            },
        ];
        let session = DetachedSession {
            document: &mut document,
            selection: None,
            executor: CommandExecutor::new(),
            facts: Rc::new(LayoutFacts {
                page_count: Some(2),
                page_labels: labels.clone(),
                ..LayoutFacts::default()
            }),
            cells_selected: None,
        };
        assert_eq!(session.page_label(1), Some(labels[0].clone()));
        assert_eq!(session.page_label(2), Some(labels[1].clone()));
        assert_eq!(session.page_label(0), None);
        assert_eq!(session.page_label(3), None);
    }

    /// The caret counts the mark of a note, the text does not.
    #[test]
    fn a_synonym_replaces_the_word_at_the_caret_behind_a_note_mark() {
        use crate::commands::insert_footnote::InsertFootnoteCommand;
        use crate::commands::insert_text::InsertTextCommand;
        use crate::word::thesaurus::WordThesaurus;

        let mut document = futures::executor::block_on(WordDocument::load(
            &crate::word::new::blank_document(crate::word::new::Blank::Japanese),
            &Options::default(),
        ))
        .expect("a blank document loads");
        let at =
            |paragraph, offset| SelectionRange::collapsed(TextPosition::new(paragraph, offset));
        let mut session = DetachedSession {
            document: &mut document,
            selection: None,
            executor: CommandExecutor::new(),
            facts: Rc::default(),
            cells_selected: None,
        };
        session
            .execute_command(
                Box::new(InsertTextCommand::new(at(0, 0), "あ glad い".into(), None)),
                false,
            )
            .unwrap();
        session
            .execute_command(
                Box::new(InsertFootnoteCommand::new(
                    at(0, "あ ".len()),
                    "う happy".into(),
                )),
                false,
            )
            .unwrap();
        let note = (0..session.document.paragraph_count())
            .find(|&index| session.document.is_note_paragraph_surface(index))
            .unwrap();
        for (paragraph, word) in [(0, "glad"), (note, "happy")] {
            let shown = session.document.rendered_paragraph_text(paragraph);
            let from = shown.find(word).unwrap();
            for offset in 0..=shown.len() {
                session.selection = Some(at(paragraph, offset));
                let _ = session.word_for_thesaurus();
            }
            session.selection = Some(at(paragraph, from + 1));
            let found = session.word_for_thesaurus().unwrap();
            assert_eq!(found.2, word);
            session.replace_with_synonym(&found, "merry").unwrap();
            assert_eq!(
                session.document.rendered_paragraph_text(paragraph),
                shown.replace(word, "merry")
            );
        }
    }

    /// Replace All keeps no undo per paragraph, because the command around it
    /// holds the whole document: the text it makes, its undo and a failure in
    /// the middle are the same as with them.
    #[test]
    fn final_commands_edit_undo_and_fail_like_recorded_ones() {
        let load = || {
            let mut document = futures::executor::block_on(WordDocument::load(
                &crate::word::new::blank_document(crate::word::new::Blank::Japanese),
                &Options::default(),
            ))
            .expect("a blank document loads");
            document.ensure_roundtrip_xml().unwrap();
            let typed = |paragraph, text: &str| HeadlessCommand::InsertText {
                paragraph,
                offset: 0,
                text: text.into(),
            };
            crate::headless_api::apply_headless_commands_with_executor_to_document(
                &mut document,
                &mut CommandExecutor::new(),
                None,
                &HeadlessEditRequest {
                    commands: vec![
                        HeadlessCommand::InsertParagraphBreak {
                            paragraph: 0,
                            offset: 0,
                            count: 1,
                        },
                        typed(0, "a-b-a"),
                        typed(1, "a-c-a-a"),
                    ],
                },
            )
            .unwrap();
            document
        };
        let replace = |paragraph, at| HeadlessCommand::ReplaceRange {
            start_paragraph: paragraph,
            start_offset: at,
            end_paragraph: paragraph,
            end_offset: at + 1,
            text: "xyz".into(),
        };
        let hits = vec![
            replace(1, 6),
            replace(1, 4),
            replace(1, 0),
            replace(0, 4),
            replace(0, 0),
        ];
        // The document's text and XML after `commands`, then after undo and redo.
        let run = |commands: Vec<HeadlessCommand>, last: bool, listed: bool| {
            let mut document = load();
            let changes = listed.then(|| vec![0, 1]);
            let state = |document: &WordDocument| {
                let text: Vec<String> = (0..document.paragraph_count())
                    .map(|index| {
                        let paragraph = document.paragraph(index).unwrap();
                        paragraph.runs.iter().map(|run| run.text.as_str()).collect()
                    })
                    .collect();
                let xml = document.raw_document.as_ref().unwrap();
                (text, format!("{:?}", xml.root()), xml.to_string().unwrap())
            };
            let before = state(&document);
            let mut selection = None;
            let mut executor = CommandExecutor::new();
            let edit = move |document: &mut WordDocument| {
                let mut session = DetachedSession {
                    document,
                    selection: None,
                    executor: CommandExecutor::new(),
                    facts: Rc::new(LayoutFacts::default()),
                    cells_selected: None,
                };
                if last {
                    session.apply_final_commands(commands.clone())
                } else {
                    session.apply_commands(commands.clone(), false)
                }
            };
            let edit: Box<dyn Command> = match changes {
                Some(changes) => Box::new(SnapshotEditCommand::in_paragraphs(
                    "word_replace_all",
                    changes,
                    edit,
                )),
                None => Box::new(RunOnceEditCommand::new("word_replace_all", edit)),
            };
            let result = executor.execute(
                edit,
                &mut CommandContext::new(&mut document, &mut selection),
            );
            let after = state(&document);
            if result.is_err() {
                assert_eq!(after, before, "a failed edit leaves nothing behind");
                return (after, false);
            }
            executor
                .undo(&mut CommandContext::new(&mut document, &mut selection))
                .unwrap();
            assert_eq!(state(&document), before, "undo");
            executor
                .redo(&mut CommandContext::new(&mut document, &mut selection))
                .unwrap();
            // An edit that runs again makes its nodes anew.
            let redone = state(&document);
            assert_eq!((redone.0, redone.2), (after.0.clone(), after.2.clone()));
            (after, true)
        };

        let edited = run(hits.clone(), true, false);
        assert!(edited.1);
        assert_eq!(edited.0 .0, ["xyz-b-xyz", "xyz-c-xyz-xyz"]);
        assert_eq!(edited, run(hits.clone(), false, false));
        assert_eq!(edited, run(hits.clone(), true, true));

        let mut failing = hits;
        failing.push(replace(7, 0));
        assert!(!run(failing.clone(), true, false).1);
        assert!(!run(failing, true, true).1);
    }
}
