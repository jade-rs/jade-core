use crate::line_geometry::{logical_source_range, LineHorizontalMetrics};
pub use jade_selection::{CellRectSelection, GridCell, SelectionRange, TextPosition};
use serde::Serialize;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;

#[path = "selection/caret_line.rs"]
mod caret_line;
#[path = "selection/hidden_text.rs"]
mod hidden_text;
#[path = "selection/paragraph_registry.rs"]
mod paragraph_registry;
pub use caret_line::CaretPlace;
use caret_line::LayoutPlace;
pub use hidden_text::{
    HiddenEdge, HiddenText, LaidOutParagraph, LayoutOffset, LayoutPosition, LayoutRange, LayoutText,
};
use paragraph_registry::ParagraphRegistry;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GlyphBox {
    pub start: LayoutOffset,
    pub end: LayoutOffset,
    pub x: f64,
    pub width: f64,
}

impl GlyphBox {
    /// Its bytes in the drawn text.
    pub fn text_range(&self) -> Range<usize> {
        self.start.get()..self.end.get()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FragmentLayout {
    pub start: LayoutOffset,
    pub end: LayoutOffset,
    pub x: f64,
    pub width: f64,
    /// Painted baseline relative to the line baseline (super/subscript and w:position).
    pub baseline_shift_px: f64,
    pub glyphs: Rc<[GlyphBox]>,
}

impl FragmentLayout {
    pub fn relative_x_for_start(&self, offset: LayoutOffset) -> f64 {
        if self.glyphs.is_empty() || offset <= self.start {
            return 0.0;
        }

        if offset >= self.end {
            if let Some(last) = self.glyphs.last() {
                return last.x + last.width;
            }
            return 0.0;
        }

        for glyph in self.glyphs.iter() {
            if offset <= glyph.start || (offset >= glyph.start && offset < glyph.end) {
                return glyph.x;
            }
        }

        0.0
    }

    /// Whether `offset` is in or behind a glyph of no width with nothing but
    /// such glyphs after it, as among the combining marks a fragment ends with.
    fn is_among_closing_marks(&self, offset: LayoutOffset) -> bool {
        let at = self
            .glyphs
            .iter()
            .position(|glyph| glyph.start < offset && offset <= glyph.end);
        at.is_some_and(|at| {
            self.glyphs[at..]
                .iter()
                .all(|glyph| glyph.width <= 0.0 && glyph.start < glyph.end)
        })
    }

    pub fn relative_x_for_end(&self, offset: LayoutOffset) -> f64 {
        if self.glyphs.is_empty() {
            return 0.0;
        }

        if offset <= self.start {
            return 0.0;
        }

        if offset >= self.end {
            if let Some(last) = self.glyphs.last() {
                return last.x + last.width;
            }
            return 0.0;
        }

        for (index, glyph) in self.glyphs.iter().enumerate() {
            if offset <= glyph.start {
                return glyph.x;
            }
            if offset <= glyph.end {
                let mut x = glyph.x + glyph.width;
                for following in self.glyphs.iter().skip(index + 1) {
                    if following.start == offset && following.end == offset {
                        x = following.x + following.width;
                        continue;
                    }
                    break;
                }
                return x;
            }
        }

        if let Some(last) = self.glyphs.last() {
            last.x + last.width
        } else {
            0.0
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct TabLeaderLayout {
    pub start_x: f64,
    pub end_x: f64,
    pub leader: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabStopLayout {
    pub start_offset: LayoutOffset,
    pub end_offset: LayoutOffset,
    pub start_x: f64,
    pub end_x: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LineLayout {
    /// Zero-based section column containing this line.
    pub column_index: usize,
    pub top: f64,
    pub absolute_top: f64,
    pub height: f64,
    pub baseline: f64,
    pub start_x: f64,
    pub cursor_end_x: f64,
    /// Maximum visual overhang intentionally retained by the shared wrapper
    /// for the final cluster (a trailing space or eligible punctuation).
    pub allowed_trailing_overflow_width: f64,
    pub content_top: f64,
    pub absolute_content_top: f64,
    pub content_height: f64,
    pub fragments: Rc<[FragmentLayout]>,
    pub break_range: Option<(LayoutOffset, LayoutOffset)>,
    pub tab_leaders: Rc<[TabLeaderLayout]>,
    pub tab_stops: Rc<[TabStopLayout]>,
    /// True when this line is part of vertically-stacked text (OOXML
    /// `w:textDirection` = tbRl/tbRlV inside a table cell). Each such line
    /// holds a single grapheme and the lines are stacked along the Y axis, so
    /// caret/hit-test resolution within the line must walk Y instead of X.
    pub vertical: bool,
    /// Source offsets advance upward when a vertical line is bottom-to-top.
    pub vertical_reversed: bool,
}

#[cfg(target_arch = "wasm32")]
const _: () = assert!(std::mem::size_of::<LineLayout>() == 128);

/// A [`TabStopLayout`] in document offsets, for hosts.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct TabStopDebug {
    pub start_offset: usize,
    pub end_offset: usize,
    pub start_x: f64,
    pub end_x: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct SelectedLineDebug {
    pub paragraph: usize,
    pub top: f64,
    pub absolute_top: f64,
    pub height: f64,
    pub start_x: f64,
    pub end_x: f64,
    pub cursor_end_x: f64,
    pub visual_end_x: f64,
    pub start: usize,
    pub end: usize,
    pub has_fragments: bool,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tab_leaders: Vec<TabLeaderLayout>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tab_stops: Vec<TabStopDebug>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LayoutGlyphDebug {
    pub start: usize,
    pub end: usize,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub text: String,
    pub x: f64,
    pub width: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct LayoutFragmentDebug {
    pub start: usize,
    pub end: usize,
    pub x: f64,
    pub width: f64,
    /// Page-local baseline of the painted fragment, including its vertical shift.
    pub baseline: f64,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub glyphs: Vec<LayoutGlyphDebug>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LayoutLineDebug {
    pub paragraph: usize,
    pub line: usize,
    pub page: usize,
    pub column_index: usize,
    /// True for a vertically stacked table-cell line.
    pub vertical: bool,
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub top: f64,
    pub absolute_top: f64,
    pub height: f64,
    /// Where the line's glyphs are drawn, in the same space as `top` and
    /// `absolute_top`. Lets parity checks compare the painted baseline with
    /// Word's instead of the ink box, which depends on the face drawing it.
    pub baseline: f64,
    pub absolute_baseline: f64,
    /// Report-only shift already added to `start_x`, `end_x`, each fragment's
    /// `x` and each glyph's `x` so Word COM traces compare
    /// (`word_oracle_report_x_offsets`). A glyph is drawn at
    /// `fragment.x + glyph.x - 2 * report_x_offset`.
    pub report_x_offset: f64,
    pub start_x: f64,
    pub end_x: f64,
    pub cursor_end_x: f64,
    pub visual_end_x: f64,
    pub allowed_trailing_overflow_width: f64,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub fragments: Vec<LayoutFragmentDebug>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tab_leaders: Vec<TabLeaderLayout>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub tab_stops: Vec<TabStopDebug>,
}

#[derive(Clone, Debug, Default)]
pub struct ParagraphLayout {
    /// The text as laid out; `lines` holds offsets into it.
    pub text: LayoutText,
    pub lines: Vec<LineLayout>,
    /// Where `text` differs from the document's, by layout offset.
    hidden: Vec<HiddenText>,
    /// The view hides this paragraph's mark: the next one is drawn on from
    /// where it ends.
    joined_to_next: bool,
    /// Cached bounding box for fast hit testing (min_y, max_y, min_x, max_x)
    /// Uses Cell for interior mutability so hit_test can use &self
    bounding_box: Cell<Option<(f64, f64, f64, f64)>>,
    /// The render pass that last registered this paragraph (see
    /// `SelectionManager::render_pass`).
    render_pass: u64,
}

impl LineLayout {
    /// Logical source extent; fragment order describes physical placement.
    #[inline]
    pub fn logical_source_range(&self) -> Option<(LayoutOffset, LayoutOffset)> {
        logical_source_range(self.fragments.iter().map(|f| (f.start, f.end))).or_else(|| {
            self.break_range
                .map(|(start, end)| (start.min(end), start.max(end)))
        })
    }

    /// A floating picture uses the preceding grapheme's start when it is on
    /// the same line as its anchor.
    pub fn floating_character_x(
        &self,
        offset: LayoutOffset,
        preceding_offset: LayoutOffset,
    ) -> f64 {
        let x_offset = match self.logical_source_range() {
            Some((start, _)) if preceding_offset >= start => preceding_offset,
            _ => offset,
        };
        caret_x_for_line(self, x_offset)
    }

    fn horizontal_metrics(&self) -> LineHorizontalMetrics {
        LineHorizontalMetrics {
            start_x: self.start_x,
            cursor_end_x: self.cursor_end_x,
        }
    }

    pub fn cursor_end_x(&self) -> f64 {
        self.horizontal_metrics().cursor_end_x()
    }

    pub fn cursor_width(&self) -> f64 {
        self.horizontal_metrics().cursor_width()
    }

    pub fn visual_end_x(&self) -> f64 {
        // Vertical fragments carry inline advances along Y. The column's
        // recorded X bounds already describe its physical horizontal extent.
        if self.vertical {
            return self.cursor_end_x();
        }
        self.horizontal_metrics().visual_end_x(
            self.tab_stops
                .iter()
                .map(|tab_stop| (tab_stop.start_x, tab_stop.end_x))
                .chain(
                    self.fragments
                        .iter()
                        .map(|fragment| (fragment.x, fragment.x + fragment.width)),
                ),
        )
    }

    fn interactive_max_x(&self) -> f64 {
        if self.fragments.is_empty() {
            self.cursor_end_x()
        } else {
            self.visual_end_x().max(self.start_x)
        }
    }
}

impl ParagraphLayout {
    /// Returns the bounding box (min_y, max_y, min_x, max_x) of this paragraph.
    /// Computes and caches the result on first call.
    /// Uses interior mutability to allow caching with &self.
    pub fn bounding_box(&self) -> Option<(f64, f64, f64, f64)> {
        if let Some(bbox) = self.bounding_box.get() {
            return Some(bbox);
        }

        if self.lines.is_empty() {
            return None;
        }

        let mut min_y = f64::MAX;
        let mut max_y = f64::MIN;
        let mut min_x = f64::MAX;
        let mut max_x = f64::MIN;

        for line in &self.lines {
            let top = line.absolute_top;
            let bottom = top + line.height.max(1.0);
            min_y = min_y.min(top);
            max_y = max_y.max(bottom);
            min_x = min_x.min(line.start_x);
            max_x = max_x.max(line.visual_end_x());
        }

        let bbox = (min_y, max_y, min_x, max_x);
        self.bounding_box.set(Some(bbox));
        Some(bbox)
    }

    /// Invalidates the cached bounding box. Call this when lines are modified.
    pub fn invalidate_bounding_box(&mut self) {
        self.bounding_box.set(None);
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct CellLayout {
    /// Native horizontal text bounds after cell padding, in page-local pixels.
    /// Absent for vertical text or registrations without content geometry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_bounds: Option<(f64, f64)>,
    pub paragraphs: Vec<usize>,
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
    pub table_id: usize,
    pub row: usize,
    pub column: usize,
    pub column_span: usize,
    /// The rows a vertically merged cell (a `w:vMerge` restart) covers from
    /// `row`; 1 for any other cell, a continuation of a merge included.
    pub row_span: usize,
    pub order: usize,
}

impl CellLayout {
    /// The cell's place in its table's grid.
    pub fn grid_cell(&self) -> GridCell {
        GridCell {
            row: self.row,
            row_span: self.row_span,
            column: self.column,
            column_span: self.column_span,
        }
    }
}

const SOFT_BREAK_MIN_HIT_WIDTH: f64 = 8.0;
const CARET_THICKNESS: f64 = 1.5;
const CELL_SELECTION_GUTTER_WIDTH: f64 = 8.0;

#[derive(Clone, Debug, Default)]
struct CellSelectionState {
    anchor_cell: usize,
    focus_cell: usize,
}

/// Which line a caret on a soft wrap is on: the offset that ends one line
/// also starts the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaretAffinity {
    /// At the end of the line above, where End, a click past the line's text
    /// and a step to it from another line put the caret.
    Upstream,
    /// At the start of the line below, as Word has any other caret.
    #[default]
    Downstream,
}

/// Selection registration for an unchanged paragraph tail, including metadata
/// whose lifetime must match the saved line layouts.
pub struct SelectionSuffix {
    paragraphs: Vec<ParagraphLayout>,
    /// Set when the paragraphs were parked in the manager's registry instead
    /// ([`SelectionManager::park_selection_suffix`]); `paragraphs` is then
    /// empty.
    parked: Option<u64>,
    caret_x_overrides: HashMap<(usize, usize), f64>,
    non_selectable_paragraphs: HashSet<usize>,
}

impl SelectionSuffix {
    /// The saved paragraph layouts, the first one at the index the suffix
    /// was taken from. Empty for a parked suffix until it is detached
    /// ([`SelectionManager::detach_selection_suffix`]).
    pub fn paragraphs(&self) -> &[ParagraphLayout] {
        &self.paragraphs
    }
}

/// Saved cell geometry and its authoritative paragraph lookup.
#[derive(Default)]
pub struct CellRegistry {
    cells: Vec<CellLayout>,
    paragraph_to_cell: HashMap<usize, usize>,
}

impl CellRegistry {
    pub fn cells(&self) -> &[CellLayout] {
        &self.cells
    }

    /// Keep the exact registry that replaying the skipped cells would produce.
    /// A failed check leaves the original cells available for filtered replay.
    pub fn try_retain_skipped_prefix(
        &mut self,
        table_limit: usize,
        paragraph_limit: usize,
    ) -> bool {
        let mut prefix_len = 0;
        let mut paragraph_count = 0;
        for (id, cell) in self.cells.iter().enumerate() {
            let (Some(&first), Some(&last)) = (cell.paragraphs.first(), cell.paragraphs.last())
            else {
                return false;
            };
            if cell.table_id < table_limit && last < paragraph_limit {
                if id != prefix_len {
                    // Keeping this cell would change its id.
                    return false;
                }
                prefix_len += 1;
            } else if cell.table_id < table_limit || first < paragraph_limit {
                // A cell straddles the seek. Let fragment replay resolve it.
                return false;
            }
            if !(cell.left <= cell.right && cell.top <= cell.bottom)
                || cell.column_span == 0
                || cell.paragraphs.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return false;
            }
            paragraph_count += cell.paragraphs.len();
        }

        // Together these checks prove there is one lookup per cell paragraph.
        // A continued cell with multiple physical fragments needs fragment
        // replay instead, which may assign its paragraph to a different id.
        if prefix_len == 0
            || paragraph_count != self.paragraph_to_cell.len()
            || self.paragraph_to_cell.iter().any(|(paragraph, &id)| {
                self.cells
                    .get(id)
                    .is_none_or(|cell| cell.paragraphs.binary_search(paragraph).is_err())
            })
        {
            return false;
        }

        for cell in &self.cells[prefix_len..] {
            for paragraph in &cell.paragraphs {
                self.paragraph_to_cell.remove(paragraph);
            }
        }
        self.cells.truncate(prefix_len);
        true
    }
}

#[derive(Clone, Debug, Default)]
pub struct SelectionManager {
    paragraphs: ParagraphRegistry,
    selection: Option<SelectionRange>,
    /// The place at the end of a wrapped line that the selection's focus was
    /// put at (see [`CaretAffinity::Upstream`]). At any other place, and when
    /// the focus came here in another way, it is on the line that starts here.
    line_end_focus: Option<TextPosition>,
    /// Per-line caret origins that differ from the interactive line bounds.
    /// Empty table cells use the full cell for hit testing, while insertion
    /// starts after the resolved cell padding/alignment.
    caret_x_overrides: HashMap<(usize, usize), f64>,
    cells: Vec<CellLayout>,
    paragraph_to_cell: HashMap<usize, usize>,
    cell_selection: Option<CellSelectionState>,
    non_selectable_paragraphs: HashSet<usize>,
    /// When true, all mutation methods (begin_render, ensure_paragraph,
    /// record_line, etc.) are no-ops. This is used during page-bitmap
    /// re-renders to prevent selection data from being cleared/corrupted.
    frozen: bool,
    /// The document changed since the layouts were registered.
    out_of_date: bool,
    paragraph_bounds_index: RefCell<Option<Vec<(usize, f64, f64)>>>,
    /// How many leading paragraphs the current render pass kept from the
    /// previous one (`begin_render_incremental`). Cached replays of those
    /// paragraphs must not register their text and lines a second time.
    preserved_prefix_len: usize,
    /// Counts `begin_render*` calls. A paragraph kept from an earlier pass
    /// and then registered again in the current one (a replayed prefix, a
    /// table whose other cells are re-laid out, a footnote drawn at the page
    /// end) starts from empty on its first touch instead of appending: the
    /// text and lines it carried describe the same paragraph, and appending
    /// grew the registry with every edit and made selected text repeat.
    render_pass: u64,
    #[cfg(test)]
    paragraph_bounds_build_count: Cell<usize>,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct CaretMetrics {
    pub x: f64,
    pub top: f64,
    pub absolute_top: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Direction of caret movement triggered by keyboard navigation.
pub enum CaretMovement {
    Left,
    Right,
    Up,
    Down,
    /// Jump the focus to the very first byte offset of the current paragraph.
    /// Used by Emacs-style `Ctrl+A` (configurable via `Options::set_shortcuts`).
    ParagraphStart,
    /// Jump the focus to the end-of-text byte offset of the current paragraph.
    /// Used by Emacs-style `Ctrl+E` (configurable via `Options::set_shortcuts`).
    ParagraphEnd,
    /// Word's Home: the first offset of the caret's laid-out line.
    LineStart,
    /// Word's End: the offset after the last character of the caret's line
    /// (before a soft wrap, the caret sits at the break).
    LineEnd,
    /// Word's Ctrl+Left: the start of the previous word.
    WordLeft,
    /// Word's Ctrl+Right: the start of the next word.
    WordRight,
    /// Word for Mac's Cmd+Up: the start of the current paragraph, or of the
    /// previous paragraph when the caret is already at a paragraph start.
    ParagraphPrevious,
    /// Word for Mac's Cmd+Down: the start of the next paragraph (the end of
    /// the last one).
    ParagraphNext,
    /// Word's Ctrl+Home: the very start of the document.
    DocumentStart,
    /// Word's Ctrl+End: the very end of the document.
    DocumentEnd,
}

/// Whether the caret, moving by itself, can go to a paragraph.
pub type InStory<'a> = &'a dyn Fn(usize) -> bool;

const ANY_STORY: InStory<'static> = &|_| true;

impl SelectionManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Freeze the selection manager. While frozen, all render-time mutation
    /// methods (begin_render, ensure_paragraph, record_line, etc.) are no-ops.
    /// This is used during page-bitmap re-renders to prevent selection data
    /// from being cleared or corrupted.
    pub fn freeze(&mut self) {
        self.frozen = true;
    }

    /// Unfreeze the selection manager, re-enabling render-time mutations.
    pub fn unfreeze(&mut self) {
        self.frozen = false;
    }

    /// Whether render-time mutations are currently ignored. A nested measuring
    /// pass restores this instead of unconditionally unfreezing, so it cannot
    /// thaw an enclosing frozen re-render.
    pub fn is_frozen(&self) -> bool {
        self.frozen
    }

    pub fn begin_render(&mut self) {
        if self.frozen {
            return;
        }
        let selection = self.selection;
        self.out_of_date = false;
        self.render_pass = self.render_pass.wrapping_add(1);
        self.paragraphs.clear();
        self.caret_x_overrides.clear();
        *self.paragraph_bounds_index.get_mut() = None;
        self.selection = selection;
        *self.paragraph_bounds_index.get_mut() = None;
        self.cells.clear();
        self.paragraph_to_cell.clear();
        self.non_selectable_paragraphs.clear();
        self.preserved_prefix_len = 0;
    }

    /// Moves the registered layout out, leaving this manager empty but with
    /// the same selection, caret affinity and cell selection, as a fresh
    /// `begin_render` would. [`Self::restore_registry`] puts it back. Cheaper
    /// than a clone for a pass whose registrations are to be discarded.
    pub fn take_registry(&mut self) -> SelectionManager {
        let mut kept = SelectionManager {
            selection: self.selection,
            line_end_focus: self.line_end_focus,
            cell_selection: self.cell_selection.clone(),
            frozen: self.frozen,
            render_pass: self.render_pass,
            ..Default::default()
        };
        std::mem::swap(self, &mut kept);
        kept
    }

    /// Puts back what [`Self::take_registry`] took, keeping the selection
    /// state set since.
    pub fn restore_registry(&mut self, mut registry: SelectionManager) {
        registry.selection = self.selection;
        registry.line_end_focus = self.line_end_focus;
        registry.cell_selection = std::mem::take(&mut self.cell_selection);
        registry.frozen = self.frozen;
        // Later than any pass the restored entries were registered in.
        registry.render_pass = self.render_pass;
        *self = registry;
    }

    /// The number of leading paragraphs the current pass preserved from the
    /// previous render (0 after a full `begin_render`).
    pub fn preserved_prefix_len(&self) -> usize {
        self.preserved_prefix_len
    }

    /// Move the untouched tail out before an edit render that may stop after
    /// its changed paragraph. The caller restores it only after proving that
    /// the downstream layout is unchanged.
    pub fn take_paragraph_suffix(&mut self, from: usize) -> Vec<ParagraphLayout> {
        if from >= self.paragraphs.len() {
            return Vec::new();
        }
        *self.paragraph_bounds_index.get_mut() = None;
        self.paragraphs.split_off(from)
    }

    pub fn restore_paragraph_suffix(&mut self, from: usize, suffix: Vec<ParagraphLayout>) {
        if suffix.is_empty() {
            return;
        }
        // Nested stories can re-record layouts beyond the edited body
        // paragraph before the stable-edit exit. The saved suffix is the
        // authoritative unchanged tail, so replace any such overlap.
        self.paragraphs.truncate(from);
        *self.paragraph_bounds_index.get_mut() = None;
        self.paragraphs.extend(suffix);
    }

    /// Save the unchanged tail before an incremental render clears its
    /// registration. Cell layouts are saved separately by the caller.
    pub fn take_selection_suffix(&mut self, from: usize) -> SelectionSuffix {
        let paragraphs = self.take_paragraph_suffix(from);
        self.take_selection_suffix_metadata(from, paragraphs, None)
    }

    /// [`Self::take_selection_suffix`] without moving the paragraphs: they
    /// are parked out of sight in the registry, which reads exactly as if
    /// they had been taken. A stable edit sets the tail after the edited
    /// paragraph aside on every keystroke; moving it out and back copies the
    /// rest of the document each time.
    ///
    /// Hand the suffix back to [`Self::restore_selection_suffix`], or to
    /// [`Self::detach_selection_suffix`] for one that owns its paragraphs, or
    /// to [`Self::discard_selection_suffix`]. While a tail is parked,
    /// parking another takes it instead, as [`Self::take_selection_suffix`]
    /// does. Taking one, or inserting or removing a paragraph, moves a parked
    /// tail out of the registry's vector but keeps it parked for its suffix.
    pub fn park_selection_suffix(&mut self, from: usize) -> SelectionSuffix {
        if self.paragraphs.has_parked() {
            // The registry parks one tail. Another suffix's is still parked;
            // dropping it would lose its paragraphs, so take this one.
            return self.take_selection_suffix(from);
        }
        let parked = self.paragraphs.park(from);
        if parked.is_some() {
            *self.paragraph_bounds_index.get_mut() = None;
        }
        self.take_selection_suffix_metadata(from, Vec::new(), parked)
    }

    fn take_selection_suffix_metadata(
        &mut self,
        from: usize,
        paragraphs: Vec<ParagraphLayout>,
        parked: Option<u64>,
    ) -> SelectionSuffix {
        let mut caret_x_overrides = HashMap::new();
        self.caret_x_overrides.retain(|&(paragraph, line), x| {
            if paragraph < from {
                true
            } else {
                caret_x_overrides.insert((paragraph, line), *x);
                false
            }
        });
        let mut non_selectable_paragraphs = HashSet::new();
        self.non_selectable_paragraphs.retain(|&paragraph| {
            if paragraph < from {
                true
            } else {
                non_selectable_paragraphs.insert(paragraph);
                false
            }
        });
        SelectionSuffix {
            paragraphs,
            parked,
            caret_x_overrides,
            non_selectable_paragraphs,
        }
    }

    /// A suffix that owns its paragraphs: a parked one's are moved out of the
    /// registry, which reads the same as before.
    pub fn detach_selection_suffix(&mut self, mut suffix: SelectionSuffix) -> SelectionSuffix {
        if let Some(paragraphs) = suffix
            .parked
            .and_then(|id| self.paragraphs.detach_parked(id))
        {
            suffix.parked = None;
            suffix.paragraphs = paragraphs;
        }
        suffix
    }

    /// Drops `suffix`, and the paragraphs it parked.
    pub fn discard_selection_suffix(&mut self, suffix: SelectionSuffix) {
        if let Some(id) = suffix.parked {
            self.paragraphs.discard_parked(id);
        }
    }

    /// Whether a tail parked by [`Self::park_selection_suffix`] is still
    /// held, waiting for its suffix to be restored, detached or discarded.
    pub fn has_parked_selection_suffix(&self) -> bool {
        self.paragraphs.has_parked()
    }

    /// Drops a parked tail whose suffix is gone, as after a failed pass.
    pub fn discard_parked_selection_suffix(&mut self) {
        self.paragraphs.drop_parked();
    }

    pub fn restore_selection_suffix(&mut self, from: usize, suffix: SelectionSuffix) {
        match suffix.parked {
            Some(id) => {
                if !self.paragraphs.restore_parked(id, from) {
                    return;
                }
                *self.paragraph_bounds_index.get_mut() = None;
            }
            None => self.restore_paragraph_suffix(from, suffix.paragraphs),
        }
        self.caret_x_overrides
            .retain(|&(paragraph, _), _| paragraph < from);
        self.caret_x_overrides.extend(suffix.caret_x_overrides);
        self.non_selectable_paragraphs
            .retain(|&paragraph| paragraph < from);
        self.non_selectable_paragraphs
            .extend(suffix.non_selectable_paragraphs);
    }

    /// Begins an incremental render pass, preserving paragraphs before `dirty_from`.
    ///
    /// If `dirty_from` is `None`, behaves like `begin_render()` (full clear).
    /// If `dirty_from` is `Some(index)`, paragraphs 0..index are preserved
    /// (for prefix replay optimization), and paragraphs index.. are cleared.
    pub fn begin_render_incremental(&mut self, dirty_from: Option<usize>) {
        if self.frozen {
            return;
        }
        let selection = self.selection;
        self.out_of_date = false;
        self.render_pass = self.render_pass.wrapping_add(1);

        match dirty_from {
            Some(from) if from > 0 && from <= self.paragraphs.len() => {
                // Keep paragraphs 0..from, clear from..
                self.preserved_prefix_len = from;
                self.paragraphs.recycle_and_truncate(from);
                self.caret_x_overrides
                    .retain(|(paragraph_index, _), _| *paragraph_index < from);
                // Clear cells and paragraph_to_cell for affected range
                // For simplicity, we clear all cell data since cells may span paragraphs
                // TODO: smarter cell invalidation if needed
                self.cells.clear();
                self.paragraph_to_cell.clear();
                self.non_selectable_paragraphs
                    .retain(|paragraph_index| *paragraph_index < from);
            }
            _ => {
                // Full clear
                self.preserved_prefix_len = 0;
                self.paragraphs.recycle_and_truncate(0);
                self.caret_x_overrides.clear();
                self.cells.clear();
                self.paragraph_to_cell.clear();
                self.non_selectable_paragraphs.clear();
            }
        }

        self.selection = selection;
    }

    /// Applies a Y-offset to all paragraphs from `from_index` onward.
    ///
    /// This is used when a paragraph break shifts downstream content without
    /// changing its layout. Instead of recalculating selection data, we just
    /// shift the Y coordinates.
    pub fn apply_y_offset_from(&mut self, from_index: usize, y_offset: f64) {
        const EPS: f64 = 0.001;
        if y_offset.abs() < EPS {
            return;
        }
        *self.paragraph_bounds_index.get_mut() = None;

        for paragraph in self.paragraphs.iter_mut().skip(from_index) {
            for line in &mut paragraph.lines {
                line.top += y_offset;
                line.absolute_top += y_offset;
                line.baseline += y_offset;
                line.content_top += y_offset;
                line.absolute_content_top += y_offset;
            }
            // Update bounding box if present (Cell interior mutability)
            if let Some((min_y, max_y, min_x, max_x)) = paragraph.bounding_box.get() {
                paragraph.bounding_box.set(Some((
                    min_y + y_offset,
                    max_y + y_offset,
                    min_x,
                    max_x,
                )));
            }
        }
    }

    /// Inserts a gap at the given index for a new paragraph.
    ///
    /// Used when a paragraph break creates a new paragraph. The new paragraph
    /// slot is initialized empty, and downstream paragraphs are shifted.
    pub fn insert_paragraph_gap(&mut self, index: usize) {
        *self.paragraph_bounds_index.get_mut() = None;
        if index > self.paragraphs.len() {
            self.paragraphs
                .resize_with(index + 1, ParagraphLayout::default);
        } else {
            self.paragraphs.insert(index, ParagraphLayout::default());
        }

        self.caret_x_overrides = std::mem::take(&mut self.caret_x_overrides)
            .into_iter()
            .map(|((paragraph_index, line_index), x)| {
                let shifted = if paragraph_index >= index {
                    paragraph_index + 1
                } else {
                    paragraph_index
                };
                ((shifted, line_index), x)
            })
            .collect();

        // Update paragraph_to_cell mapping for shifted indices
        let shifted: Vec<(usize, usize)> = self
            .paragraph_to_cell
            .iter()
            .filter(|(&p, _)| p >= index)
            .map(|(&p, &c)| (p, c))
            .collect();
        for (old_idx, cell_id) in shifted {
            self.paragraph_to_cell.remove(&old_idx);
            self.paragraph_to_cell.insert(old_idx + 1, cell_id);
        }
    }

    /// Removes a paragraph at the given index (for paragraph merge).
    ///
    /// Downstream paragraphs are shifted down to fill the gap.
    pub fn remove_paragraph(&mut self, index: usize) {
        *self.paragraph_bounds_index.get_mut() = None;
        if index < self.paragraphs.len() {
            self.paragraphs.remove(index);
        }

        self.caret_x_overrides = std::mem::take(&mut self.caret_x_overrides)
            .into_iter()
            .filter_map(|((paragraph_index, line_index), x)| {
                if paragraph_index == index {
                    return None;
                }
                let shifted = if paragraph_index > index {
                    paragraph_index - 1
                } else {
                    paragraph_index
                };
                Some(((shifted, line_index), x))
            })
            .collect();

        // Update paragraph_to_cell mapping for shifted indices
        self.paragraph_to_cell.remove(&index);
        let shifted: Vec<(usize, usize)> = self
            .paragraph_to_cell
            .iter()
            .filter(|(&p, _)| p > index)
            .map(|(&p, &c)| (p, c))
            .collect();
        for (old_idx, cell_id) in shifted {
            self.paragraph_to_cell.remove(&old_idx);
            self.paragraph_to_cell.insert(old_idx - 1, cell_id);
        }
    }

    fn ensure_paragraph_internal(&mut self, index: usize) -> &mut ParagraphLayout {
        *self.paragraph_bounds_index.get_mut() = None;
        let render_pass = self.render_pass;
        let paragraph = self.paragraphs.grow_to(index, || ParagraphLayout {
            render_pass,
            ..ParagraphLayout::default()
        });
        if paragraph.render_pass != render_pass {
            // First touch in this pass of a paragraph kept from an earlier
            // one: it is being registered afresh, so drop the old copy.
            paragraph.text.clear();
            paragraph.lines.clear();
            paragraph.hidden.clear();
            paragraph.joined_to_next = false;
            paragraph.invalidate_bounding_box();
            paragraph.render_pass = render_pass;
        }
        paragraph
    }

    pub fn ensure_paragraph(&mut self, index: usize) {
        if self.frozen {
            return;
        }
        let _ = self.ensure_paragraph_internal(index);
    }

    /// Start a complete logical paragraph registration.
    ///
    /// The renderer can revisit a paragraph within one render pass (for
    /// example while placing page footnotes). Each visit describes the whole
    /// paragraph, so discard the previous visit before recording its text and
    /// page-by-page lines again.
    pub fn reset_paragraph_registration(&mut self, index: usize) {
        if self.frozen {
            return;
        }
        let paragraph = self.ensure_paragraph_internal(index);
        paragraph.text.clear();
        paragraph.lines.clear();
        paragraph.hidden.clear();
        paragraph.joined_to_next = false;
        paragraph.invalidate_bounding_box();
    }

    /// Continue a logical paragraph on another page without dropping its
    /// earlier lines. Re-entering the same tail replaces only that tail.
    pub fn continue_paragraph_registration(
        &mut self,
        index: usize,
        text: &str,
        start: LayoutOffset,
    ) {
        if self.frozen {
            return;
        }
        let paragraph = self.ensure_paragraph_internal(index);
        paragraph.text.clear();
        paragraph.text.push_str(text);
        paragraph.lines.retain(|line| {
            let first = line
                .logical_source_range()
                .map(|range| range.0)
                .unwrap_or_default();
            first < start
        });
        let keep = paragraph.lines.len();
        paragraph.invalidate_bounding_box();
        self.caret_x_overrides
            .retain(|&(paragraph, line), _| paragraph != index || line < keep);
    }

    pub fn set_paragraph_selectable(&mut self, index: usize, selectable: bool) {
        if self.frozen {
            return;
        }
        let _ = self.ensure_paragraph_internal(index);
        if selectable {
            self.non_selectable_paragraphs.remove(&index);
        } else {
            self.non_selectable_paragraphs.insert(index);
        }
    }

    fn is_paragraph_selectable(&self, index: usize) -> bool {
        index < self.paragraphs.len() && !self.non_selectable_paragraphs.contains(&index)
    }

    fn nearest_selectable_paragraph(&self, index: usize) -> Option<usize> {
        if self.paragraphs.is_empty() {
            return None;
        }
        let clamped = index.min(self.paragraphs.len().saturating_sub(1));
        if self.is_paragraph_selectable(clamped) {
            return Some(clamped);
        }
        for candidate in (0..clamped).rev() {
            if self.is_paragraph_selectable(candidate) {
                return Some(candidate);
            }
        }
        (clamped + 1..self.paragraphs.len())
            .find(|&candidate| self.is_paragraph_selectable(candidate))
    }

    pub fn append_paragraph_text(&mut self, index: usize, text: &str) {
        if self.frozen {
            return;
        }
        let paragraph = self.ensure_paragraph_internal(index);
        if !text.is_empty() {
            paragraph.text.push_str(text);
        }
    }

    /// Splits the registration of a paragraph laid out together with the
    /// paragraphs after it into one registration per paragraph, each with its
    /// own text offsets. Word's final view draws a paragraph whose mark is a
    /// tracked deletion on the same lines as the paragraph after it.
    ///
    /// `pieces` lists each later paragraph's index and the offset in
    /// `index`'s text where its text starts, in order. A line both paragraphs
    /// share is registered for each, clipped to its own glyphs. A paragraph
    /// with no visible text gets an empty line at the join and is not
    /// selectable. The caller records each paragraph's hidden text after.
    pub fn split_joined_paragraph(&mut self, index: usize, pieces: &[(usize, LayoutOffset)]) {
        if self.frozen || pieces.is_empty() {
            return;
        }
        let head = self.ensure_paragraph_internal(index);
        let text = std::mem::take(&mut head.text);
        let lines = std::mem::take(&mut head.lines);
        head.hidden.clear();
        head.invalidate_bounding_box();
        let mut bounds = Vec::with_capacity(pieces.len() + 1);
        bounds.push((index, LayoutOffset::ZERO));
        for &(target, start) in pieces {
            let previous = bounds
                .last()
                .map_or(LayoutOffset::ZERO, |&(_, start)| start);
            let mut start = start.clamp(previous, text.end());
            while !text.as_str().is_char_boundary(start.get()) {
                start += 1;
            }
            bounds.push((target, start));
        }
        // Line numbers of the joined paragraph no longer apply.
        self.caret_x_overrides
            .retain(|&(paragraph, _), _| paragraph != index);
        for (piece, &(target, start)) in bounds.iter().enumerate() {
            let last_piece = piece + 1 == bounds.len();
            let end = bounds.get(piece + 1).map_or(text.end(), |&(_, end)| end);
            let mut piece_lines: Vec<LineLayout> = lines
                .iter()
                .filter_map(|line| clip_joined_line(line, start, end, piece == 0, last_piece))
                .collect();
            let hidden = piece_lines.is_empty();
            if hidden {
                piece_lines.extend(joined_placeholder_line(&lines, start));
            }
            let paragraph = self.ensure_paragraph_internal(target);
            paragraph.text.clear();
            paragraph
                .text
                .push_str(text.get(start..end).unwrap_or_default());
            paragraph.lines = piece_lines;
            paragraph.hidden.clear();
            paragraph.joined_to_next = !last_piece;
            paragraph.invalidate_bounding_box();
            if hidden {
                self.non_selectable_paragraphs.insert(target);
            } else {
                self.non_selectable_paragraphs.remove(&target);
            }
        }
    }

    pub fn record_table_cell(&mut self, cell: CellLayout) {
        self.record_table_cell_impl(cell, false);
    }

    /// Move the cell lookup together with its geometry when the render may
    /// converge and keep the authoritative layout.
    /// A copy of the cell registry, for a caller that may put it back.
    pub fn cell_registry_snapshot(&self) -> CellRegistry {
        CellRegistry {
            cells: self.cells.clone(),
            paragraph_to_cell: self.paragraph_to_cell.clone(),
        }
    }

    pub fn take_cell_registry(&mut self) -> CellRegistry {
        if self.frozen {
            return CellRegistry::default();
        }
        CellRegistry {
            cells: std::mem::take(&mut self.cells),
            paragraph_to_cell: std::mem::take(&mut self.paragraph_to_cell),
        }
    }

    pub fn restore_cell_registry(&mut self, registry: CellRegistry) {
        if !self.frozen {
            self.cells = registry.cells;
            self.paragraph_to_cell = registry.paragraph_to_cell;
        }
    }

    /// Restore cells skipped by a page seek. Saved cells already have
    /// normalized bounds and sorted, unique paragraph ids.
    pub fn replay_cell_prefix(
        &mut self,
        registry: &CellRegistry,
        table_limit: usize,
        paragraph_limit: usize,
    ) {
        if self.frozen {
            return;
        }
        self.cells
            .reserve(registry.cells.len().min(paragraph_limit));
        self.paragraph_to_cell
            .reserve(registry.paragraph_to_cell.len().min(paragraph_limit));
        for cell in &registry.cells {
            let Some(&last) = cell.paragraphs.last() else {
                continue;
            };
            if cell.table_id >= table_limit || last >= paragraph_limit {
                continue;
            }
            let id = self.cells.len();
            match self.paragraph_to_cell.entry(cell.paragraphs[0]) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(id);
                    for &paragraph in &cell.paragraphs[1..] {
                        self.paragraph_to_cell.insert(paragraph, id);
                    }
                    self.cells.push(cell.clone());
                }
                std::collections::hash_map::Entry::Occupied(_) => {
                    self.record_table_cell_fragment(cell.clone());
                }
            }
        }
    }

    /// Move the cell registry aside before an incremental render clears it.
    /// Frozen bitmap-only passes keep their authoritative registry in place.
    pub fn take_cell_layouts(&mut self) -> Vec<CellLayout> {
        if self.frozen {
            return Vec::new();
        }
        self.paragraph_to_cell.clear();
        std::mem::take(&mut self.cells)
    }

    /// Restore the complete cell registry after a partial render proves that
    /// all table geometry is unchanged. Keep fragment ids and their paragraph
    /// mappings in the original registration order.
    pub fn restore_cell_layouts(&mut self, cells: Vec<CellLayout>) {
        if self.frozen {
            return;
        }
        self.cells = cells;
        self.paragraph_to_cell.clear();
        for (id, cell) in self.cells.iter().enumerate() {
            for &paragraph in &cell.paragraphs {
                self.paragraph_to_cell.insert(paragraph, id);
            }
        }
    }

    /// Register one physical fragment of a cell that can span pages.
    /// Distinct bounds must survive even when their logical paragraphs match.
    pub fn record_table_cell_fragment(&mut self, cell: CellLayout) {
        self.record_table_cell_impl(cell, true);
    }

    fn record_table_cell_impl(&mut self, mut cell: CellLayout, fragment: bool) {
        if self.frozen {
            return;
        }
        if cell.paragraphs.is_empty() {
            return;
        }

        let (min_x, max_x) = if cell.left <= cell.right {
            (cell.left, cell.right)
        } else {
            (cell.right, cell.left)
        };
        let (min_y, max_y) = if cell.top <= cell.bottom {
            (cell.top, cell.bottom)
        } else {
            (cell.bottom, cell.top)
        };
        cell.left = min_x;
        cell.right = max_x;
        cell.top = min_y;
        cell.bottom = max_y;
        if cell.column_span == 0 {
            cell.column_span = 1;
        }

        cell.paragraphs.sort_unstable();
        cell.paragraphs.dedup();
        // The same cell laid out again in one render pass (a lazy-page
        // re-entry) replaces its earlier record rather than adding a twin.
        let cell_id = self.cells.len();
        let first = cell.paragraphs[0];
        let existing = match self.paragraph_to_cell.entry(first) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(cell_id);
                for &index in &cell.paragraphs[1..] {
                    self.paragraph_to_cell.insert(index, cell_id);
                }
                self.cells.push(cell);
                return;
            }
            std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
        };
        let existing = self.cells.get(existing).and_then(|recorded| {
            (recorded.paragraphs == cell.paragraphs
                && (!fragment
                    || (recorded.table_id == cell.table_id
                        && recorded.row == cell.row
                        && recorded.column == cell.column
                        && recorded.column_span == cell.column_span)))
                .then_some(existing)
        });
        if let Some(existing) = existing {
            let recorded = &self.cells[existing];
            if fragment {
                // Physical paint order advances on every page fragment. Keep
                // the source cell's order so keyboard navigation cannot walk
                // back into another fragment of that same cell.
                cell.order = recorded.order;
            }
            if !fragment
                || (recorded.left == cell.left
                    && recorded.right == cell.right
                    && recorded.top == cell.top
                    && recorded.bottom == cell.bottom)
            {
                self.cells[existing] = cell;
                return;
            }
        }
        for &index in &cell.paragraphs {
            self.paragraph_to_cell.insert(index, cell_id);
        }
        self.cells.push(cell);
    }

    /// Add another physical fragment of the same logical table cell. Its
    /// paragraphs/order stay shared, while hit testing retains both bounds.
    pub fn record_table_cell_continuation(&mut self, mut cell: CellLayout) {
        if self.frozen || cell.paragraphs.is_empty() {
            return;
        }
        // Paragraph ids already identify source cells in document order. The
        // common snapshot replay path must not scan all preceding cells.
        let existing = cell
            .paragraphs
            .first()
            .and_then(|paragraph| self.paragraph_to_cell.get(paragraph).copied())
            .filter(|id| {
                self.cells.get(*id).is_some_and(|recorded| {
                    recorded.table_id == cell.table_id
                        && recorded.row == cell.row
                        && recorded.column == cell.column
                        && recorded.column_span == cell.column_span
                })
            })
            .or_else(|| {
                // Nested-table rows assign paragraph ids while painting. A
                // later segment can therefore start with a new paragraph id.
                self.cells.iter().position(|recorded| {
                    recorded.table_id == cell.table_id
                        && recorded.row == cell.row
                        && recorded.column == cell.column
                        && recorded.column_span == cell.column_span
                })
            });
        let Some(existing) = existing else {
            self.record_table_cell(cell);
            return;
        };
        let (left, right) = (cell.left.min(cell.right), cell.left.max(cell.right));
        let (top, bottom) = (cell.top.min(cell.bottom), cell.top.max(cell.bottom));
        cell.left = left;
        cell.right = right;
        cell.top = top;
        cell.bottom = bottom;
        cell.order = self.cells[existing].order;
        let mut paragraphs = self.cells[existing].paragraphs.clone();
        paragraphs.extend(cell.paragraphs.iter().copied());
        paragraphs.sort_unstable();
        paragraphs.dedup();
        cell.paragraphs = paragraphs.clone();
        for recorded in &mut self.cells {
            if recorded.table_id == cell.table_id
                && recorded.row == cell.row
                && recorded.column == cell.column
                && recorded.column_span == cell.column_span
            {
                recorded.paragraphs = paragraphs.clone();
            }
        }
        for paragraph in paragraphs {
            self.paragraph_to_cell.insert(paragraph, existing);
        }
        if let Some(same_bounds) = self.cells.iter().position(|recorded| {
            recorded.table_id == cell.table_id
                && recorded.row == cell.row
                && recorded.column == cell.column
                && recorded.column_span == cell.column_span
                && recorded.top == cell.top
                && recorded.bottom == cell.bottom
                && recorded.left == cell.left
                && recorded.right == cell.right
        }) {
            self.cells[same_bounds] = cell;
        } else {
            self.cells.push(cell);
        }
    }

    pub fn cell_id_for_paragraph(&self, paragraph_index: usize) -> Option<usize> {
        self.paragraph_to_cell.get(&paragraph_index).copied()
    }

    /// Resolve the actual page fragment without re-measuring table content.
    pub fn cell_text_bounds_for_paragraph(
        &self,
        paragraph: usize,
        absolute_y: f64,
    ) -> Option<(f64, f64)> {
        let cell = self.cells.get(self.cell_id_for_paragraph(paragraph)?)?;
        let contains = |cell: &CellLayout| absolute_y >= cell.top && absolute_y < cell.bottom;
        let fragment = if contains(cell) {
            cell
        } else {
            self.cells.iter().find(|candidate| {
                candidate.table_id == cell.table_id
                    && candidate.row == cell.row
                    && candidate.column == cell.column
                    && candidate.column_span == cell.column_span
                    && contains(candidate)
            })?
        };
        fragment
            .text_bounds
            .filter(|(left, right)| left.is_finite() && right.is_finite() && right > left)
    }

    pub fn cell_layout(&self, cell_id: usize) -> Option<&CellLayout> {
        self.cells.get(cell_id)
    }

    pub fn is_cell_fully_selected(&self, cell_id: usize, range: &SelectionRange) -> bool {
        let Some(cell_start) = self.cell_start_position(cell_id) else {
            return false;
        };
        let Some(cell_end) = self.cell_end_position(cell_id) else {
            return false;
        };
        let (start, end) = self.layout_range(*range).normalized();

        start <= cell_start && end >= cell_end
    }

    fn cell_selection_bounds(&self) -> Option<(usize, usize)> {
        self.cell_selection.as_ref().map(|state| {
            if state.anchor_cell <= state.focus_cell {
                (state.anchor_cell, state.focus_cell)
            } else {
                (state.focus_cell, state.anchor_cell)
            }
        })
    }

    pub fn cell_selection_span(&self) -> Option<(usize, usize)> {
        self.cell_selection_bounds()
    }

    /// The table, rows and columns the active rectangular cell selection
    /// covers, independent of cell ids. A render pass reads it before it
    /// rebuilds the cell registry, so it can paint by cell position.
    pub fn cell_selection_rect_bounds(&self) -> Option<CellRectSelection> {
        let state = self.cell_selection.as_ref()?;
        let anchor = self.cells.get(state.anchor_cell)?;
        let focus = self.cells.get(state.focus_cell)?;
        if anchor.table_id != focus.table_id {
            return None;
        }
        let cells: Vec<GridCell> = self
            .cells
            .iter()
            .filter(|cell| cell.table_id == anchor.table_id)
            .map(CellLayout::grid_cell)
            .collect();
        Some(CellRectSelection::between(
            anchor.table_id,
            &cells,
            anchor.grid_cell(),
            focus.grid_cell(),
        ))
    }

    /// The cells of the active rectangular cell selection (see
    /// [`CellRectSelection::between`]), in document order. Used for
    /// Word-like mouse-drag selections where the user expects only the
    /// middle 2 columns to be highlighted when dragging across the middle of
    /// a multi-column table, rather than every cell that falls between
    /// anchor and focus in `order`.
    pub fn selected_cell_ids_rect(&self) -> Option<Vec<usize>> {
        let rect = self.cell_selection_rect_bounds()?;
        let mut ids: Vec<(usize, usize)> = self
            .cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| {
                rect.contains(cell.table_id, cell.row, cell.column, cell.column_span)
            })
            .map(|(id, cell)| (id, cell.order))
            .collect();
        ids.sort_by_key(|(_, order)| *order);
        if ids.is_empty() {
            None
        } else {
            Some(ids.into_iter().map(|(id, _)| id).collect())
        }
    }

    pub fn selected_cell_ids(&self) -> Option<Vec<usize>> {
        if let Some(ids) = self.selected_cell_ids_rect() {
            return Some(ids);
        }

        let range = self.selection?;
        let cells = self.infer_selected_cells_from_text(&range)?;
        if cells.is_empty() {
            None
        } else {
            Some(cells)
        }
    }

    pub fn selected_cell_layouts(&self) -> Option<Vec<CellLayout>> {
        let ids = self.selected_cell_ids()?;
        let mut layouts = Vec::new();
        for id in ids {
            if let Some(layout) = self.cells.get(id) {
                layouts.push(layout.clone());
            }
        }
        if layouts.is_empty() {
            None
        } else {
            Some(layouts)
        }
    }

    /// One layout per logical source cell for editing commands. Painting uses
    /// `selected_cell_layouts` so every physical page rectangle stays visible.
    pub fn selected_logical_cell_layouts(&self) -> Option<Vec<CellLayout>> {
        let mut cells = self.selected_cell_layouts()?;
        cells.sort_by_key(|cell| {
            (
                cell.table_id,
                cell.order,
                cell.row,
                cell.column,
                cell.column_span,
            )
        });
        cells.dedup_by_key(|cell| (cell.table_id, cell.row, cell.column, cell.column_span));
        Some(cells)
    }

    pub fn cell_layouts_debug(&self) -> Vec<CellLayout> {
        self.cells.clone()
    }

    /// Every recorded cell, indexed by the cell id
    /// [`Self::cell_id_for_paragraph`] returns.
    pub fn cell_layouts(&self) -> &[CellLayout] {
        &self.cells
    }

    fn cell_text(&self, cell: &CellLayout) -> String {
        let mut text = String::new();
        for (idx, paragraph_index) in cell.paragraphs.iter().enumerate() {
            if let Some(paragraph) = self.paragraphs.get(*paragraph_index) {
                if idx > 0 {
                    text.push('\n');
                }
                text.push_str(paragraph.text.as_str());
            }
        }
        text
    }

    fn infer_selected_cells_from_text(&self, range: &SelectionRange) -> Option<Vec<usize>> {
        let (start, end) = range.normalized();
        let anchor_cell = self.cell_id_for_paragraph(start.paragraph)?;
        let anchor_layout = self.cells.get(anchor_cell)?;
        let table_id = anchor_layout.table_id;
        let focus_cell = self.cell_id_for_paragraph(end.paragraph)?;
        if self.cells.get(focus_cell)?.table_id != table_id {
            return None;
        }
        let selection_text = self.selection_text()?.trim_end_matches('\n').to_string();
        if selection_text.is_empty() {
            return None;
        }
        let forward = start <= end;

        let mut candidates: Vec<(usize, &CellLayout)> = self
            .cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.table_id == table_id)
            .collect();
        candidates.sort_by_key(|(_, cell)| cell.order);
        // Continued page rectangles carry the same full logical text. Count
        // each source cell once when inferring a selection from that text.
        candidates.dedup_by_key(|(_, cell)| (cell.row, cell.column, cell.column_span));

        if forward {
            let start_order = anchor_layout.order;
            let mut buffer = String::new();
            let mut selected = Vec::new();
            for (cell_id, cell) in candidates
                .into_iter()
                .filter(|(_, cell)| cell.order >= start_order)
            {
                let cell_text = self.cell_text(cell);
                if cell_text.is_empty() && buffer.is_empty() {
                    continue;
                }
                if !buffer.is_empty() {
                    buffer.push('\n');
                }
                buffer.push_str(&cell_text);
                selected.push(cell_id);
                let normalized = buffer.trim_matches('\n');
                if normalized.len() >= selection_text.len() {
                    return Some(selected);
                }
            }
        } else {
            let start_order = anchor_layout.order;
            let mut buffer = String::new();
            let mut selected = Vec::new();
            for (cell_id, cell) in candidates
                .into_iter()
                .filter(|(_, cell)| cell.order <= start_order)
                .rev()
            {
                let cell_text = self.cell_text(cell);
                if cell_text.is_empty() && buffer.is_empty() {
                    continue;
                }
                if !buffer.is_empty() {
                    buffer.insert(0, '\n');
                }
                buffer.insert_str(0, &cell_text);
                selected.push(cell_id);
                let normalized = buffer.trim_matches('\n');
                if normalized.len() >= selection_text.len() {
                    selected.reverse();
                    return Some(selected);
                }
            }
        }

        None
    }

    pub fn paragraph_in_selected_cell(&self, paragraph_index: usize) -> bool {
        if let Some(ids) = self.selected_cell_ids_rect() {
            let set: HashSet<usize> = ids.into_iter().collect();
            return self
                .paragraph_to_cell
                .get(&paragraph_index)
                .is_some_and(|cell| set.contains(cell));
        }

        let Some(range) = self.selection else {
            return false;
        };

        if let Some(cell_id) = self.paragraph_to_cell.get(&paragraph_index) {
            if self.is_cell_fully_selected(*cell_id, &range) {
                return true;
            }
        }

        let Some(cells) = self.infer_selected_cells_from_text(&range) else {
            return false;
        };

        let mut set = HashSet::new();
        for cell_id in cells {
            set.insert(cell_id);
        }

        self.paragraph_to_cell
            .get(&paragraph_index)
            .is_some_and(|cell| set.contains(cell))
    }

    pub fn clear_cell_selection(&mut self) {
        self.cell_selection = None;
    }

    fn start_cell_selection(&mut self, anchor_cell: usize, focus_cell: usize) {
        self.cell_selection = Some(CellSelectionState {
            anchor_cell,
            focus_cell,
        });
    }

    /// Public entry for starting or restarting a cell-range selection from the
    /// pointer path. `anchor_cell` and `focus_cell` are physical rectangle
    /// indices into `self.cells`; `CellLayout.order` identifies logical order.
    pub fn set_cell_selection(&mut self, anchor_cell: usize, focus_cell: usize) {
        self.start_cell_selection(anchor_cell, focus_cell);
    }

    /// Update the focus end of the active cell selection. No-op if no cell
    /// selection is currently active. The anchor side is preserved.
    pub fn update_cell_selection_focus(&mut self, focus_cell: usize) -> bool {
        if let Some(state) = self.cell_selection.as_mut() {
            state.focus_cell = focus_cell;
            true
        } else {
            false
        }
    }

    /// Resolve the physical cell rectangle whose geometric bounds contain
    /// the given point. Used by pointer drag to map canvas coordinates to the
    /// cell currently under the cursor.
    pub fn cell_at_point(&self, x: f64, y: f64) -> Option<usize> {
        self.cells.iter().enumerate().find_map(|(idx, cell)| {
            if x >= cell.left && x <= cell.right && y >= cell.top && y <= cell.bottom {
                Some(idx)
            } else {
                None
            }
        })
    }

    /// Resolve a Word-like cell-selection hotspot at the leading edge of a
    /// cell. Normal clicks farther inside the cell remain text/caret clicks.
    pub fn cell_selection_target_at_point(&self, x: f64, y: f64) -> Option<usize> {
        self.cells.iter().enumerate().find_map(|(idx, cell)| {
            let gutter_right = (cell.left + CELL_SELECTION_GUTTER_WIDTH).min(cell.right);
            if x >= cell.left && x <= gutter_right && y >= cell.top && y <= cell.bottom {
                Some(idx)
            } else {
                None
            }
        })
    }

    /// Resolve the cell inside `table_id` whose bounding box is closest to
    /// the given point. When the drag cursor leaves the table geometry we
    /// still want the rectangular cell selection to grow — e.g., dragging
    /// down past the bottom row should extend to the last row in the
    /// anchor's column rather than collapsing back to a linear text range
    /// that paints whole rows of body paragraphs beneath.
    ///
    /// The squared distance is computed from the clamped point: if `(x, y)`
    /// lies inside the cell rect the distance is zero, otherwise it is the
    /// distance from `(x, y)` to the nearest point on the rect. Ties are
    /// broken by `CellLayout.order` to give deterministic results.
    pub fn nearest_cell_in_table(&self, table_id: usize, x: f64, y: f64) -> Option<usize> {
        let mut best: Option<(f64, usize, usize)> = None;
        for (idx, cell) in self.cells.iter().enumerate() {
            if cell.table_id != table_id {
                continue;
            }
            let clamped_x = x.clamp(cell.left.min(cell.right), cell.left.max(cell.right));
            let clamped_y = y.clamp(cell.top.min(cell.bottom), cell.top.max(cell.bottom));
            let dx = x - clamped_x;
            let dy = y - clamped_y;
            let dist_sq = dx * dx + dy * dy;
            let replace = match best {
                None => true,
                Some((best_dist, _, best_order)) => {
                    dist_sq < best_dist || (dist_sq == best_dist && cell.order < best_order)
                }
            };
            if replace {
                best = Some((dist_sq, idx, cell.order));
            }
        }
        best.map(|(_, idx, _)| idx)
    }

    /// Return the `table_id` the given cell belongs to, if any.
    pub fn cell_table_id(&self, cell_id: usize) -> Option<usize> {
        self.cells.get(cell_id).map(|cell| cell.table_id)
    }

    /// Expand the current cell-range selection to cover every cell in
    /// `table_id`. Used when a pointer drag leaves the table geometry —
    /// Word's behavior is to convert the in-progress rectangular selection
    /// to "entire table selected" and continue the drag into the body
    /// paragraphs before/after the table.
    ///
    /// Returns `true` if a cell selection was established, `false` if the
    /// table has no cells.
    pub fn select_entire_table(&mut self, table_id: usize) -> bool {
        let mut anchor: Option<(usize, usize, usize)> = None; // (row, col_start, cell_id)
        let mut focus: Option<(usize, usize, usize)> = None; // (row, col_end, cell_id)
        for (idx, cell) in self.cells.iter().enumerate() {
            if cell.table_id != table_id {
                continue;
            }
            let col_start = cell.column;
            let col_end = cell.column + cell.column_span.max(1) - 1;
            let min_key = (cell.row, col_start);
            if anchor.is_none_or(|(r, c, _)| min_key < (r, c)) {
                anchor = Some((cell.row, col_start, idx));
            }
            let max_key = (cell.row, col_end);
            if focus.is_none_or(|(r, c, _)| max_key > (r, c)) {
                focus = Some((cell.row, col_end, idx));
            }
        }
        match (anchor, focus) {
            (Some((_, _, a)), Some((_, _, f))) => {
                self.cell_selection = Some(CellSelectionState {
                    anchor_cell: a,
                    focus_cell: f,
                });
                true
            }
            _ => false,
        }
    }

    /// The start of the cell's text, in layout offsets.
    fn cell_start_position(&self, cell_id: usize) -> Option<LayoutPosition> {
        let cell = self.cells.get(cell_id)?;
        let first = *cell.paragraphs.first()?;
        Some(LayoutPosition::start(first))
    }

    /// The end of the cell's text, in layout offsets.
    fn cell_end_position(&self, cell_id: usize) -> Option<LayoutPosition> {
        let cell = self.cells.get(cell_id)?;
        let last = *cell.paragraphs.last()?;
        Some(LayoutPosition::new(last, self.paragraph_end(last)))
    }

    /// Return a linear text range that fully covers the anchor and focus
    /// cells. Rectangular painting is still driven by `cell_selection`.
    pub fn cell_selection_range(
        &self,
        anchor_cell: usize,
        focus_cell: usize,
    ) -> Option<SelectionRange> {
        let anchor = self.cells.get(anchor_cell)?;
        let focus = self.cells.get(focus_cell)?;
        if anchor.table_id != focus.table_id {
            return None;
        }

        let range = if anchor.order <= focus.order {
            LayoutRange::new(
                self.cell_start_position(anchor_cell)?,
                self.cell_end_position(focus_cell)?,
            )
        } else {
            LayoutRange::new(
                self.cell_end_position(anchor_cell)?,
                self.cell_start_position(focus_cell)?,
            )
        };
        Some(self.document_range(range))
    }

    fn is_at_cell_start(&self, position: LayoutPosition, cell_id: usize) -> bool {
        let Some(cell) = self.cells.get(cell_id) else {
            return false;
        };
        let Some(&first_paragraph) = cell.paragraphs.first() else {
            return true;
        };
        position == LayoutPosition::start(first_paragraph)
    }

    fn is_at_cell_end(&self, position: LayoutPosition, cell_id: usize) -> bool {
        let Some(cell) = self.cells.get(cell_id) else {
            return false;
        };
        let mut target_paragraph = None;
        for &idx in cell.paragraphs.iter().rev() {
            if let Some(paragraph) = self.paragraphs.get(idx) {
                if !paragraph.text.is_empty() {
                    target_paragraph = Some(idx);
                    break;
                }
            }
        }
        let paragraph_index = if let Some(idx) = target_paragraph {
            idx
        } else if let Some(&last) = cell.paragraphs.last() {
            last
        } else {
            return true;
        };
        if position.paragraph != paragraph_index {
            return false;
        }
        position.offset >= self.paragraph_end(paragraph_index)
    }

    fn next_cell_in_same_table(&self, cell_id: usize) -> Option<usize> {
        let current = self.cells.get(cell_id)?;
        self.cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.table_id == current.table_id && cell.order > current.order)
            .min_by_key(|(_, cell)| cell.order)
            .map(|(id, _)| id)
    }

    fn previous_cell_in_same_table(&self, cell_id: usize) -> Option<usize> {
        let current = self.cells.get(cell_id)?;
        self.cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.table_id == current.table_id && cell.order < current.order)
            .max_by_key(|(_, cell)| cell.order)
            .map(|(id, _)| id)
    }

    fn cell_focus_boundary_forward(&self, focus_cell: usize) -> Option<LayoutPosition> {
        self.next_cell_in_same_table(focus_cell)
            .and_then(|after| self.cell_start_position(after))
            .or_else(|| self.cell_end_position(focus_cell))
    }

    fn navigate_cell_selection_forward(
        &mut self,
        anchor: LayoutPosition,
        focus: LayoutPosition,
    ) -> Option<LayoutRange> {
        if let Some((anchor_cell, focus_cell)) = self
            .cell_selection
            .as_ref()
            .map(|state| (state.anchor_cell, state.focus_cell))
        {
            if self.cells.get(focus_cell)?.order < self.cells.get(anchor_cell)?.order {
                return None;
            }
            if let Some(next_cell) = self.next_cell_in_same_table(focus_cell) {
                if let Some(state_mut) = self.cell_selection.as_mut() {
                    state_mut.focus_cell = next_cell;
                }
                let anchor_pos = self.cell_start_position(anchor_cell).unwrap_or(anchor);
                let focus_pos = self.cell_focus_boundary_forward(next_cell).unwrap_or(focus);
                return Some(LayoutRange::new(anchor_pos, focus_pos));
            } else {
                let anchor_pos = self.cell_start_position(anchor_cell).unwrap_or(anchor);
                let focus_pos = self.cell_end_position(focus_cell).unwrap_or(focus);
                return Some(LayoutRange::new(anchor_pos, focus_pos));
            }
        }

        let current_cell = self.cell_id_for_paragraph(focus.paragraph)?;
        if !self.is_at_cell_end(focus, current_cell) {
            return None;
        }
        let anchor_cell = self
            .cell_id_for_paragraph(anchor.paragraph)
            .unwrap_or(current_cell);
        self.start_cell_selection(anchor_cell, current_cell);
        let anchor_pos = self.cell_start_position(anchor_cell).unwrap_or(anchor);
        let focus_pos = self
            .cell_focus_boundary_forward(current_cell)
            .unwrap_or(focus);
        Some(LayoutRange::new(anchor_pos, focus_pos))
    }

    fn navigate_cell_selection_backward(
        &mut self,
        anchor: LayoutPosition,
        focus: LayoutPosition,
    ) -> Option<LayoutRange> {
        if let Some((anchor_cell, focus_cell)) = self
            .cell_selection
            .as_ref()
            .map(|state| (state.anchor_cell, state.focus_cell))
        {
            let focus_order = self.cells.get(focus_cell)?.order;
            let anchor_order = self.cells.get(anchor_cell)?.order;
            if focus_order >= anchor_order {
                // Forward selection shrinking backwards
                if focus_order == anchor_order {
                    self.clear_cell_selection();
                    return Some(LayoutRange::new(
                        self.cell_start_position(anchor_cell).unwrap_or(anchor),
                        self.cell_start_position(anchor_cell).unwrap_or(focus),
                    ));
                }
                let previous = self.previous_cell_in_same_table(focus_cell)?;
                if let Some(state_mut) = self.cell_selection.as_mut() {
                    state_mut.focus_cell = previous;
                }
                let anchor_pos = self.cell_start_position(anchor_cell).unwrap_or(anchor);
                let focus_pos = self.cell_focus_boundary_forward(previous).unwrap_or(focus);
                return Some(LayoutRange::new(anchor_pos, focus_pos));
            } else {
                // Backward selection extending further left
                let previous = self.previous_cell_in_same_table(focus_cell)?;
                if let Some(state_mut) = self.cell_selection.as_mut() {
                    state_mut.focus_cell = previous;
                }
                let anchor_pos = self.cell_end_position(anchor_cell).unwrap_or(anchor);
                let focus_pos = self.cell_start_position(previous).unwrap_or(focus);
                return Some(LayoutRange::new(anchor_pos, focus_pos));
            }
        }

        let current_cell = self.cell_id_for_paragraph(focus.paragraph)?;
        if !self.is_at_cell_start(focus, current_cell) {
            return None;
        }
        let anchor_cell = self
            .cell_id_for_paragraph(anchor.paragraph)
            .unwrap_or(current_cell);
        self.start_cell_selection(anchor_cell, current_cell);
        let anchor_pos = self.cell_end_position(anchor_cell).unwrap_or(anchor);
        let focus_pos = self.cell_start_position(current_cell).unwrap_or(focus);
        Some(LayoutRange::new(anchor_pos, focus_pos))
    }

    pub fn record_line(&mut self, index: usize, line: LineLayout) {
        if self.frozen {
            return;
        }
        let paragraph = self.ensure_paragraph_internal(index);
        // Lines changed: cached paragraph bounds are no longer valid.
        paragraph.invalidate_bounding_box();
        paragraph.lines.push(line);
    }

    pub fn record_line_with_caret_start(
        &mut self,
        index: usize,
        line: LineLayout,
        caret_start_x: f64,
    ) {
        if self.frozen {
            return;
        }
        let line_index = self
            .paragraphs
            .get(index)
            .map(|paragraph| paragraph.lines.len())
            .unwrap_or(0);
        self.caret_x_overrides
            .insert((index, line_index), caret_start_x);
        self.record_line(index, line);
    }

    pub fn append_lines_with_y_offset(&mut self, index: usize, lines: &[LineLayout], offset: f64) {
        if self.frozen || lines.is_empty() {
            return;
        }
        let paragraph = self.ensure_paragraph_internal(index);
        paragraph.invalidate_bounding_box();
        paragraph.lines.reserve(lines.len());

        if offset.abs() < f64::EPSILON {
            paragraph.lines.extend_from_slice(lines);
            return;
        }

        for line in lines {
            // Clone-then-mutate so any non-positional field (e.g. `vertical`)
            // is carried over automatically.
            let mut shifted = line.clone();
            shifted.top += offset;
            shifted.absolute_top += offset;
            shifted.baseline += offset;
            shifted.content_top += offset;
            shifted.absolute_content_top += offset;
            paragraph.lines.push(shifted);
        }
    }

    /// Registers a laid-out paragraph again, its lines moved down by `offset`.
    /// `hidden` is what [`Self::set_hidden_text`] takes.
    pub fn append_paragraph_text_and_lines_with_y_offset(
        &mut self,
        index: usize,
        text: &str,
        hidden: &[HiddenText],
        lines: &[LineLayout],
        offset: f64,
    ) {
        if self.frozen {
            return;
        }

        let paragraph = self.ensure_paragraph_internal(index);
        if !(hidden.is_empty() && paragraph.hidden.is_empty()) {
            paragraph.hidden.clear();
            paragraph.hidden.extend_from_slice(hidden);
        }
        if !text.is_empty() {
            paragraph.text.push_str(text);
        }
        if lines.is_empty() {
            return;
        }

        paragraph.invalidate_bounding_box();

        if offset.abs() < f64::EPSILON {
            paragraph.lines.extend_from_slice(lines);
            return;
        }

        paragraph.lines.extend(lines.iter().map(|line| {
            // Clone-then-mutate so any non-positional field (e.g. `vertical`)
            // is carried over automatically.
            let mut shifted = line.clone();
            shifted.top += offset;
            shifted.absolute_top += offset;
            shifted.baseline += offset;
            shifted.content_top += offset;
            shifted.absolute_content_top += offset;
            shifted
        }));
    }

    pub fn record_empty_line(
        &mut self,
        index: usize,
        top: f64,
        absolute_top: f64,
        height: f64,
        baseline: f64,
        start_x: f64,
    ) {
        let line = LineLayout {
            column_index: 0,
            top,
            absolute_top,
            height,
            baseline,
            start_x,
            cursor_end_x: start_x,
            allowed_trailing_overflow_width: 0.0,
            content_top: top,
            absolute_content_top: absolute_top,
            content_height: height,
            fragments: Rc::from([]),
            break_range: None,
            tab_leaders: Rc::from([]),
            tab_stops: Rc::from([]),
            vertical: false,
            vertical_reversed: false,
        };
        self.record_line(index, line);
    }

    pub fn selection_range(&self) -> Option<SelectionRange> {
        self.selection
    }

    pub fn set_selection(&mut self, range: Option<SelectionRange>) -> bool {
        // Out of date, the layouts would cut a position in new text short and
        // move one past what the text no longer hides.
        let range = if self.out_of_date {
            range
        } else {
            range.map(|range| self.clamp_range(range))
        };
        self.set_selection_for_render(range)
    }

    /// Installs a selection validated against the document about to be rendered.
    /// The registered paragraph layouts may still describe the previous edit,
    /// so clamping against them would truncate positions in newly inserted text.
    pub fn set_selection_for_render(&mut self, range: Option<SelectionRange>) -> bool {
        if self.line_end_focus != range.map(|range| range.focus) {
            self.line_end_focus = None;
        }
        if self.selection == range {
            return false;
        }
        self.selection = range;
        if let Some(range) = self.selection {
            if let Some(state) = self.cell_selection.as_ref() {
                if !self.is_cell_fully_selected(state.anchor_cell, &range)
                    || !self.is_cell_fully_selected(state.focus_cell, &range)
                {
                    self.cell_selection = None;
                }
            }
        } else {
            self.cell_selection = None;
        }
        true
    }

    pub fn clear_selection(&mut self) -> bool {
        if self.selection.is_some() {
            self.selection = None;
            self.cell_selection = None;
            true
        } else {
            false
        }
    }

    pub fn selection_text(&self) -> Option<String> {
        let range = self.layout_selection()?;
        if range.is_collapsed() {
            return None;
        }
        let (start, end) = range.normalized();
        if self.paragraphs.is_empty() {
            return None;
        }

        let mut result = String::new();
        let mut paragraph_index = start.paragraph;
        while paragraph_index <= end.paragraph {
            let paragraph = match self.paragraphs.get(paragraph_index) {
                Some(p) => p,
                None => break,
            };
            let text_len = paragraph.text.end();
            let from = if paragraph_index == start.paragraph {
                start.offset.min(text_len)
            } else {
                LayoutOffset::ZERO
            };
            let mut to = if paragraph_index == end.paragraph {
                end.offset.min(text_len)
            } else {
                text_len
            };
            if to < from {
                to = from;
            }
            if to > from {
                if !result.is_empty() {
                    result.push('\n');
                }
                // Defensive: offsets are expected to be at character boundaries, but
                // some documents/paths can produce others.
                let text = &paragraph.text;
                let mut to = to;
                while to > from && !text.as_str().is_char_boundary(to.get()) {
                    to -= 1;
                }
                let mut from_aligned = from;
                while !text.as_str().is_char_boundary(from_aligned.get()) {
                    from_aligned -= 1;
                }
                if let Some(slice) = text.get(from_aligned..to) {
                    result.push_str(slice);
                }
            } else if paragraph_index > start.paragraph
                && paragraph_index <= end.paragraph
                && !result.is_empty()
            {
                result.push('\n');
            }
            if paragraph_index == end.paragraph {
                break;
            }
            paragraph_index += 1;
        }

        if result.is_empty() {
            None
        } else {
            Some(result)
        }
    }

    pub fn paragraph_debug_texts(&self) -> Vec<String> {
        self.paragraphs
            .iter()
            .map(|paragraph| paragraph.text.to_string())
            .collect()
    }

    /// Finds candidate paragraph indices for a given Y coordinate using bounding boxes.
    ///
    /// Returns a small set of paragraph indices that could potentially contain the Y coordinate.
    /// Uses binary search on paragraph bounding boxes for O(log n) performance instead of O(n).
    fn find_candidate_paragraphs_for_y(&self, y: f64) -> Vec<usize> {
        if self.paragraphs.is_empty() {
            return Vec::new();
        }

        // For small documents, just return all indices (binary search overhead not worth it)
        if self.paragraphs.len() <= 10 {
            return (0..self.paragraphs.len()).collect();
        }

        if self.paragraph_bounds_index.borrow().is_none() {
            #[cfg(test)]
            self.paragraph_bounds_build_count
                .set(self.paragraph_bounds_build_count.get() + 1);

            let mut bounds = Vec::with_capacity(self.paragraphs.len());
            for (idx, paragraph) in self.paragraphs.iter().enumerate() {
                if let Some((min_y, max_y, _, _)) = paragraph.bounding_box() {
                    bounds.push((idx, min_y, max_y));
                }
            }
            if !bounds.is_sorted_by(|a, b| a.1 <= b.1) {
                bounds.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
            }
            *self.paragraph_bounds_index.borrow_mut() = Some(bounds);
        }
        let bounds_index = self.paragraph_bounds_index.borrow();
        let bounds = bounds_index.as_deref().unwrap_or_default();
        if bounds.is_empty() {
            return (0..self.paragraphs.len()).collect();
        }

        // `max_y` is not monotonic when columns or merged table cells overlap.
        // Search the monotonic `min_y` key and inspect all preceding bounds that
        // may still contain the point.
        let start_idx = bounds.partition_point(|&(_, min_y, _)| min_y <= y);

        // Collect candidates: paragraphs that contain y or are closest to it.
        //
        // IMPORTANT: paragraphs whose Y bounds *contain* the click are always
        // included, regardless of how many we've already collected. The
        // MAX_CANDIDATES cap only governs the "near but outside" pool — these
        // are speculative candidates included so a click in a small vertical
        // gap can still snap to the nearest line. Capping `contain` candidates
        // breaks tables where many cells share the same Y range: with 8 cells
        // in a row, only the first ~5 would survive the cap and clicks on the
        // remaining cells would collapse to the closest *included* cell. See
        // CLAUDE.md changelog and `hit_test_resolves_each_cell_in_wide_table_row`.
        let mut candidates = Vec::new();
        let mut near_count: usize = 0;
        const MAX_NEAR_CANDIDATES: usize = 5;
        const Y_TOLERANCE: f64 = 50.0; // Include paragraphs within 50px

        // Look backwards for paragraphs that might contain y
        if start_idx > 0 {
            for &(idx, min_y, max_y) in bounds[..start_idx].iter().rev() {
                let contains = min_y <= y && y <= max_y;
                let near = !contains && (y - max_y).abs() < Y_TOLERANCE;
                if contains {
                    candidates.push(idx);
                } else if near {
                    candidates.push(idx);
                    near_count += 1;
                }
            }
        }

        // Look forwards for paragraphs that contain y or are closest below
        for &(idx, min_y, max_y) in bounds.iter().skip(start_idx) {
            let contains = min_y <= y && y <= max_y;
            let near =
                !contains && ((min_y - y).abs() < Y_TOLERANCE || (y - max_y).abs() < Y_TOLERANCE);

            if contains {
                candidates.push(idx);
            } else if near {
                if near_count >= MAX_NEAR_CANDIDATES {
                    // Stop looking for more *near* candidates, but keep
                    // scanning in case later entries actually contain y
                    // (rare but possible for overlapping lines on the same
                    // page — break only when we're well past the tolerance).
                    if min_y > y + Y_TOLERANCE {
                        break;
                    }
                    continue;
                }
                candidates.push(idx);
                near_count += 1;
            } else if min_y > y + Y_TOLERANCE {
                // Past the tolerance zone, no need to check more
                break;
            }
        }

        // If no candidates found (edge case), fall back to closest paragraph
        if candidates.is_empty() {
            // Find the paragraph with the closest Y range
            let closest = bounds
                .iter()
                .min_by(|a, b| {
                    let dist_a = if y < a.1 {
                        a.1 - y
                    } else if y > a.2 {
                        y - a.2
                    } else {
                        0.0
                    };
                    let dist_b = if y < b.1 {
                        b.1 - y
                    } else if y > b.2 {
                        y - b.2
                    } else {
                        0.0
                    };
                    dist_a
                        .partial_cmp(&dist_b)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|&(idx, _, _)| idx);

            if let Some(idx) = closest {
                candidates.push(idx);
            }
        }

        // Sort candidates by index for predictable iteration order
        candidates.sort_unstable();
        candidates.dedup();
        candidates
    }

    #[cfg(test)]
    fn paragraph_bounds_build_count(&self) -> usize {
        self.paragraph_bounds_build_count.get()
    }

    pub fn hit_test(&self, x: f64, y: f64) -> Option<TextPosition> {
        self.hit_test_matching(x, y, |_| true)
    }

    /// Resolves a text position while restricting candidates to paragraphs
    /// accepted by `include`. The layout manager remains the source of truth
    /// for line geometry; callers only provide document-surface eligibility.
    pub fn hit_test_matching<F>(&self, x: f64, y: f64, include: F) -> Option<TextPosition>
    where
        F: FnMut(usize) -> bool,
    {
        self.caret_at_point(x, y, include)
            .map(|place| place.position)
    }

    /// [`Self::hit_test_matching`], with the line that was hit: past the text
    /// of a wrapped line the caret goes to that line's end.
    pub fn caret_at_point<F>(&self, x: f64, y: f64, include: F) -> Option<CaretPlace>
    where
        F: FnMut(usize) -> bool,
    {
        self.hit_test_in_layout(x, y, include)
            .map(|place| CaretPlace {
                position: self.caret_position(place.at),
                affinity: place.affinity,
            })
    }

    /// The caret at `position`, on the line the focus was put on if it is it.
    fn place(&self, position: TextPosition) -> LayoutPlace {
        LayoutPlace {
            at: self.layout_position(position),
            affinity: if self.line_end_focus == Some(position) {
                CaretAffinity::Upstream
            } else {
                CaretAffinity::Downstream
            },
        }
    }

    fn clamp_place(&self, place: LayoutPlace) -> LayoutPlace {
        let at = self.clamp_in_layout(place.at);
        if at == place.at {
            place
        } else {
            at.into()
        }
    }

    /// The document position a caret at layout `position` is at.
    fn caret_position(&self, position: LayoutPosition) -> TextPosition {
        self.document_position(position, HiddenEdge::After)
    }

    pub fn move_left(&self, position: TextPosition) -> TextPosition {
        self.caret_position(self.move_left_in_layout(self.layout_position(position), ANY_STORY))
    }

    pub fn move_right(&self, position: TextPosition) -> TextPosition {
        self.caret_position(self.move_right_in_layout(self.layout_position(position), ANY_STORY))
    }

    /// Returns a position pointing at byte offset 0 of the paragraph that
    /// `position` resolves to. Empty document collapses to the default
    /// position.
    pub fn move_paragraph_start(&self, position: TextPosition) -> TextPosition {
        self.caret_position(self.move_paragraph_start_in_layout(self.layout_position(position)))
    }

    /// Returns a position pointing at the end-of-text byte offset of the
    /// paragraph that `position` resolves to.
    pub fn move_paragraph_end(&self, position: TextPosition) -> TextPosition {
        self.caret_position(self.move_paragraph_end_in_layout(self.layout_position(position)))
    }

    /// Word for Mac's Cmd+Up target: the current paragraph's start, or the
    /// previous paragraph's start from offset zero.
    pub fn move_previous_paragraph(&self, position: TextPosition) -> TextPosition {
        self.caret_position(
            self.move_previous_paragraph_in_layout(self.layout_position(position), ANY_STORY),
        )
    }

    /// Word for Mac's Cmd+Down target: the next paragraph's start, or the end
    /// of the last paragraph.
    pub fn move_next_paragraph(&self, position: TextPosition) -> TextPosition {
        self.caret_position(
            self.move_next_paragraph_in_layout(self.layout_position(position), ANY_STORY),
        )
    }

    /// Word's Ctrl+Left: the start of the word before `position`, or the end
    /// of the previous paragraph from a paragraph start.
    pub fn move_word_left(&self, position: TextPosition) -> TextPosition {
        self.caret_position(
            self.move_word_left_in_layout(self.layout_position(position), ANY_STORY),
        )
    }

    /// Word's Ctrl+Right: the start of the word after `position` (skipping
    /// the spaces behind the current word), or the next paragraph's start
    /// from a paragraph end.
    pub fn move_word_right(&self, position: TextPosition) -> TextPosition {
        self.caret_position(
            self.move_word_right_in_layout(self.layout_position(position), ANY_STORY),
        )
    }

    /// The word under `position` for a double-click: Word selects the word
    /// plus the spaces that follow it; on whitespace it selects that run of
    /// spaces. Returns the paragraph's byte range.
    pub fn word_range_at(&self, position: TextPosition) -> Option<(usize, usize)> {
        let (start, end) = self.word_range_at_in_layout(self.layout_position(position))?;
        let at = |offset| LayoutPosition::new(position.paragraph, offset);
        let (start, end) = self
            .document_range(LayoutRange::new(at(start), at(end)))
            .normalized();
        Some((start.offset, end.offset))
    }

    /// The first offset of the line `position` sits on. Without layout the
    /// paragraph start is the best answer.
    pub fn move_line_start(&self, position: TextPosition) -> TextPosition {
        self.caret_position(self.move_line_start_in_layout(self.place(position)).at)
    }

    /// The offset after the last character of the line `position` sits on.
    /// On a wrapped line that is the wrap point itself, as in Word; the last
    /// line ends at the paragraph's end of text.
    pub fn move_line_end(&self, position: TextPosition) -> TextPosition {
        self.caret_position(self.move_line_end_in_layout(self.place(position)).at)
    }

    /// The end of the last paragraph.
    pub fn move_document_end(&self) -> TextPosition {
        self.caret_position(self.move_document_end_in_layout(ANY_STORY))
    }

    pub fn move_up(&self, position: TextPosition, preferred_x: Option<f64>) -> (TextPosition, f64) {
        let (moved, x) = self.move_vertical(
            self.place(position),
            preferred_x,
            VerticalDirection::Up,
            ANY_STORY,
        );
        (self.caret_position(moved.at), x)
    }

    pub fn move_down(
        &self,
        position: TextPosition,
        preferred_x: Option<f64>,
    ) -> (TextPosition, f64) {
        let (moved, x) = self.move_vertical(
            self.place(position),
            preferred_x,
            VerticalDirection::Down,
            ANY_STORY,
        );
        (self.caret_position(moved.at), x)
    }

    pub fn caret_x_for_position(&self, position: TextPosition) -> Option<f64> {
        let place = self.clamp_place(self.place(position));
        self.along_line(self.line_of(place)?, place.at.offset)
    }

    fn hit_test_in_layout<F>(&self, x: f64, y: f64, mut include: F) -> Option<LayoutPlace>
    where
        F: FnMut(usize) -> bool,
    {
        if self.paragraphs.is_empty() {
            return None;
        }

        fn horizontal_distance(line: &LineLayout, x: f64) -> f64 {
            let min_x = line.start_x;
            let max_x = line.interactive_max_x();
            if x < min_x {
                min_x - x
            } else if x > max_x {
                x - max_x
            } else {
                0.0
            }
        }

        fn center_distance(line: &LineLayout, x: f64) -> f64 {
            let min_x = line.start_x;
            let max_x = line.interactive_max_x();
            let mid = min_x + (max_x - min_x) / 2.0;
            (x - mid).abs()
        }

        const DIST_EPSILON: f64 = 1e-6;

        // Optimization: Use paragraph bounds to narrow candidates.
        // If candidate bounds appear inconsistent, fall back to scanning all paragraphs
        // to prioritize hit-test correctness.
        let mut candidate_indices = self.find_candidate_paragraphs_for_y(y);
        let has_covering_candidate = candidate_indices.iter().any(|&idx| {
            include(idx)
                && self.is_paragraph_selectable(idx)
                && self
                    .paragraphs
                    .get(idx)
                    .and_then(|p| p.bounding_box())
                    .map(|(min_y, max_y, _, _)| y >= min_y && y <= max_y)
                    .unwrap_or(false)
        });
        if !has_covering_candidate {
            candidate_indices = (0..self.paragraphs.len()).collect();
        }

        let mut best: Option<(usize, usize, f64, f64, f64, f64)> = None;

        for &p_idx in &candidate_indices {
            if !include(p_idx) || !self.is_paragraph_selectable(p_idx) {
                continue;
            }
            let Some(paragraph) = self.paragraphs.get(p_idx) else {
                continue;
            };
            for (line_idx, line) in paragraph.lines.iter().enumerate() {
                let top = line.absolute_top;
                let bottom = top + line.height.max(1.0);
                let distance = if y < top {
                    top - y
                } else if y > bottom {
                    y - bottom
                } else {
                    0.0
                };

                let horizontal = horizontal_distance(line, x);
                let center = center_distance(line, x);
                let line_top = line.absolute_top;
                let update = match best {
                    Some((
                        best_paragraph,
                        _,
                        best_distance,
                        best_horizontal,
                        best_center,
                        best_top,
                    )) => {
                        if distance + DIST_EPSILON < best_distance {
                            true
                        } else if (distance - best_distance).abs() <= DIST_EPSILON {
                            if horizontal + DIST_EPSILON < best_horizontal {
                                true
                            } else if (horizontal - best_horizontal).abs() <= DIST_EPSILON {
                                if center + DIST_EPSILON < best_center {
                                    true
                                } else if (center - best_center).abs() <= DIST_EPSILON {
                                    if line_top > best_top + DIST_EPSILON {
                                        true
                                    } else if (line_top - best_top).abs() <= DIST_EPSILON {
                                        p_idx > best_paragraph
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    }
                    None => true,
                };

                if update {
                    best = Some((p_idx, line_idx, distance, horizontal, center, line_top));
                }
            }
        }

        let (paragraph_index, line_index, _, _, _, _) = best?;
        let at = (paragraph_index, line_index);
        let along = if self.is_vertical(at) { y } else { x };
        Some(self.place_nearest(at, along, |line| line.absolute_top))
    }

    /// Resolves the paragraph that should own a dragged floating-object anchor.
    ///
    /// Word advances the anchor as the object's top edge crosses later visual
    /// lines. This differs subtly from caret hit-testing: when two paragraph
    /// line boxes overlap vertically, the line with the later top edge wins
    /// before horizontal proximity is considered. Horizontal distance still
    /// disambiguates cells or columns whose lines start at the same Y.
    pub fn hit_test_anchor_paragraph_matching<F>(
        &self,
        x: f64,
        y: f64,
        mut include: F,
    ) -> Option<usize>
    where
        F: FnMut(usize) -> bool,
    {
        if self.paragraphs.is_empty() {
            return None;
        }

        fn horizontal_distance(line: &LineLayout, x: f64) -> f64 {
            let min_x = line.start_x;
            let max_x = line.interactive_max_x();
            if x < min_x {
                min_x - x
            } else if x > max_x {
                x - max_x
            } else {
                0.0
            }
        }

        const DIST_EPSILON: f64 = 1e-6;
        let mut best: Option<(usize, f64, f64, f64)> = None;
        // Floating-anchor previews are far less frequent than caret hit-tests,
        // and page-break paragraphs can leave broad/stale bounds in the lookup
        // index while pagination is being previewed. Scan the canonical line
        // layouts so an eligible destination paragraph cannot be dropped by a
        // cached candidate set.
        for paragraph_index in 0..self.paragraphs.len() {
            if !include(paragraph_index) || !self.is_paragraph_selectable(paragraph_index) {
                continue;
            }
            let Some(paragraph) = self.paragraphs.get(paragraph_index) else {
                continue;
            };
            for line in &paragraph.lines {
                let top = line.absolute_top;
                let bottom = top + line.height.max(1.0);
                let vertical = if y < top {
                    top - y
                } else if y > bottom {
                    y - bottom
                } else {
                    0.0
                };
                let horizontal = horizontal_distance(line, x);
                let update = match best {
                    Some((best_paragraph, best_vertical, best_top, best_horizontal)) => {
                        vertical + DIST_EPSILON < best_vertical
                            || ((vertical - best_vertical).abs() <= DIST_EPSILON
                                && (top > best_top + DIST_EPSILON
                                    || ((top - best_top).abs() <= DIST_EPSILON
                                        && (horizontal + DIST_EPSILON < best_horizontal
                                            || ((horizontal - best_horizontal).abs()
                                                <= DIST_EPSILON
                                                && paragraph_index > best_paragraph)))))
                    }
                    None => true,
                };
                if update {
                    best = Some((paragraph_index, vertical, top, horizontal));
                }
            }
        }

        best.map(|(paragraph_index, _, _, _)| paragraph_index)
    }

    fn resolve_position_in_fragment(&self, fragment: &FragmentLayout, x: f64) -> LayoutOffset {
        if fragment.glyphs.is_empty() {
            return fragment.start;
        }

        let relative_x = (x - fragment.x).max(0.0);
        let mut last = fragment.start;

        for glyph in fragment.glyphs.iter() {
            let glyph_start = glyph.x;
            let glyph_end = glyph.x + glyph.width;
            let mid = glyph_start + (glyph.width / 2.0);

            if relative_x < glyph_start {
                return last;
            }

            if relative_x <= glyph_end {
                return if relative_x < mid {
                    glyph.start
                } else {
                    glyph.end
                };
            }

            last = glyph.end;
        }

        last
    }

    fn move_left_in_layout(&self, position: LayoutPosition, in_story: InStory) -> LayoutPosition {
        if self.paragraphs.is_empty() {
            return LayoutPosition::default();
        }

        let position = self.clamp_in_layout(position);
        let mut paragraph_index = position.paragraph;
        if position.offset > LayoutOffset::ZERO {
            let paragraph = &self.paragraphs[paragraph_index];
            let offset = position.offset.min(paragraph.text.end());
            let new_offset = paragraph.text.previous_boundary(offset);
            return LayoutPosition::new(paragraph_index, new_offset);
        }

        // Over a hidden paragraph mark the text goes on: the step is over the
        // character before it.
        if let Some(previous) = self.joined_neighbor(paragraph_index, true) {
            let text = &self.paragraphs[previous].text;
            return LayoutPosition::new(previous, text.previous_boundary(text.end()));
        }
        // Nothing is before it on the line: over the mark before the line.
        let start = paragraph_index;
        while paragraph_index > 0 && self.drawn_together(paragraph_index - 1, paragraph_index) {
            paragraph_index -= 1;
        }
        while paragraph_index > 0 {
            paragraph_index -= 1;
            if !self.is_paragraph_selectable(paragraph_index) || !in_story(paragraph_index) {
                continue;
            }
            let text_len = self.paragraphs[paragraph_index].text.end();
            return LayoutPosition::new(paragraph_index, text_len);
        }

        LayoutPosition::start(start)
    }

    fn move_right_in_layout(&self, position: LayoutPosition, in_story: InStory) -> LayoutPosition {
        if self.paragraphs.is_empty() {
            return LayoutPosition::default();
        }
        let position = self.clamp_in_layout(position);
        let index = position.paragraph;
        let text = &self.paragraphs[index].text;
        if position.offset < text.end() {
            return LayoutPosition::new(index, text.next_boundary(position.offset));
        }
        // Over a hidden paragraph mark the text goes on: the step is over the
        // character after it. A shown mark is a step of its own.
        if let Some(next) = self.joined_neighbor(index, false) {
            let text = &self.paragraphs[next].text;
            return LayoutPosition::new(next, text.next_boundary(LayoutOffset::ZERO));
        }
        let mut last = index;
        while self.drawn_together(last, last + 1) {
            last += 1;
        }
        (last + 1..self.paragraphs.len())
            .find(|&next| self.is_paragraph_selectable(next) && in_story(next))
            .map_or(LayoutPosition::new(index, text.end()), |next| {
                LayoutPosition::start(next)
            })
    }

    fn move_paragraph_start_in_layout(&self, position: LayoutPosition) -> LayoutPosition {
        if self.paragraphs.is_empty() {
            return LayoutPosition::default();
        }
        let mut paragraph = self.clamp_in_layout(position).paragraph;
        while let Some(previous) = self.joined_neighbor(paragraph, true) {
            paragraph = previous;
        }
        LayoutPosition::start(paragraph)
    }

    fn move_paragraph_end_in_layout(&self, position: LayoutPosition) -> LayoutPosition {
        if self.paragraphs.is_empty() {
            return LayoutPosition::default();
        }
        let mut paragraph = self.clamp_in_layout(position).paragraph;
        while let Some(next) = self.joined_neighbor(paragraph, false) {
            paragraph = next;
        }
        LayoutPosition::new(paragraph, self.paragraph_end(paragraph))
    }

    fn move_previous_paragraph_in_layout(
        &self,
        position: LayoutPosition,
        in_story: InStory,
    ) -> LayoutPosition {
        if self.paragraphs.is_empty() {
            return LayoutPosition::default();
        }
        let clamped = self.clamp_in_layout(position);
        if clamped.offset > LayoutOffset::ZERO {
            return self.move_paragraph_start_in_layout(clamped);
        }
        self.move_paragraph_start_in_layout(self.move_left_in_layout(clamped, in_story))
    }

    fn move_next_paragraph_in_layout(
        &self,
        position: LayoutPosition,
        in_story: InStory,
    ) -> LayoutPosition {
        if self.paragraphs.is_empty() {
            return LayoutPosition::default();
        }
        self.move_right_in_layout(self.move_paragraph_end_in_layout(position), in_story)
    }

    /// The text of the paragraphs drawn as one with `paragraph`, and where
    /// each of them starts in it.
    fn joined_text(&self, paragraph: usize) -> (Cow<'_, str>, Vec<(usize, usize)>) {
        let mut first = paragraph;
        while let Some(previous) = self.joined_neighbor(first, true) {
            first = previous;
        }
        let mut text = Cow::Borrowed(self.paragraphs[first].text.as_str());
        let mut starts = vec![(first, 0)];
        let mut last = first;
        while let Some(next) = self.joined_neighbor(last, false) {
            starts.push((next, text.len()));
            text.to_mut().push_str(self.paragraphs[next].text.as_str());
            last = next;
        }
        // One without text, at the end or the start of the others.
        if let Err(at) = starts.binary_search_by_key(&paragraph, |&(index, _)| index) {
            let start = starts.get(at).map_or(text.len(), |&(_, start)| start);
            starts.insert(at, (paragraph, start));
        }
        (text, starts)
    }

    fn move_word_left_in_layout(
        &self,
        position: LayoutPosition,
        in_story: InStory,
    ) -> LayoutPosition {
        if self.paragraphs.is_empty() {
            return LayoutPosition::default();
        }
        let clamped = self.clamp_in_layout(position);
        let (text, starts) = self.joined_text(clamped.paragraph);
        let offset = start_of(&starts, clamped.paragraph) + clamped.offset.get();
        if offset == 0 {
            return self.move_left_in_layout(clamped, in_story);
        }
        let target = previous_word_boundary(&text, offset);
        let (paragraph, start) = starts
            .into_iter()
            .rfind(|&(_, start)| start <= target)
            .unwrap_or((clamped.paragraph, 0));
        LayoutPosition::new(paragraph, LayoutOffset::new(target - start))
    }

    fn move_word_right_in_layout(
        &self,
        position: LayoutPosition,
        in_story: InStory,
    ) -> LayoutPosition {
        if self.paragraphs.is_empty() {
            return LayoutPosition::default();
        }
        let clamped = self.clamp_in_layout(position);
        let (text, starts) = self.joined_text(clamped.paragraph);
        let offset = start_of(&starts, clamped.paragraph) + clamped.offset.get();
        if offset >= text.len() {
            return self.move_right_in_layout(clamped, in_story);
        }
        let target = next_word_boundary(&text, offset);
        let (paragraph, start) = starts
            .into_iter()
            .rfind(|&(_, start)| start < target)
            .unwrap_or((clamped.paragraph, 0));
        LayoutPosition::new(paragraph, LayoutOffset::new(target - start))
    }

    fn word_range_at_in_layout(
        &self,
        position: LayoutPosition,
    ) -> Option<(LayoutOffset, LayoutOffset)> {
        if self.paragraphs.is_empty() {
            return None;
        }
        let clamped = self.clamp_in_layout(position);
        let len = self.paragraph_end(clamped.paragraph);
        if len == LayoutOffset::ZERO {
            return None;
        }
        let (text, starts) = self.joined_text(clamped.paragraph);
        let own_start = start_of(&starts, clamped.paragraph);
        let (start, end) = word_range_in(&text, own_start + clamped.offset.get());
        let own = |offset: usize| LayoutOffset::new(offset.saturating_sub(own_start)).min(len);
        Some((own(start), own(end)))
            .filter(|(start, end)| start < end)
            .or_else(|| {
                let text = self.paragraphs[clamped.paragraph].text.as_str();
                let (start, end) = word_range_in(text, clamped.offset.get());
                Some((LayoutOffset::new(start), LayoutOffset::new(end)))
            })
    }

    fn move_line_start_in_layout(&self, place: LayoutPlace) -> LayoutPlace {
        let place = self.clamp_place(place);
        let Some(line) = self.line_of(place) else {
            return LayoutPosition::start(place.at.paragraph).into();
        };
        if self.text_line(line).start == 0 {
            if let Some(previous) = self
                .joined_neighbor(line.0, true)
                .filter(|&previous| self.shares_line(previous, line.0))
            {
                let end = LayoutPosition::new(previous, self.paragraph_end(previous));
                return self.move_line_start_in_layout(end.into());
            }
        }
        self.text_line_edge(line, true)
    }

    fn move_line_end_in_layout(&self, place: LayoutPlace) -> LayoutPlace {
        let place = self.clamp_place(place);
        let paragraph = place.at.paragraph;
        let end = LayoutPosition::new(paragraph, self.paragraph_end(paragraph));
        let Some(line) = self.line_of(place) else {
            return end.into();
        };
        if self.text_line(line).end < self.paragraphs[paragraph].lines.len() {
            return self.text_line_edge(line, false);
        }
        match self
            .joined_neighbor(paragraph, false)
            .filter(|&next| self.shares_line(paragraph, next))
        {
            Some(next) => self.move_line_end_in_layout(LayoutPosition::start(next).into()),
            None => end.into(),
        }
    }

    fn move_document_end_in_layout(&self, in_story: InStory) -> LayoutPosition {
        let last = (0..self.paragraphs.len())
            .rfind(|&index| in_story(index))
            .unwrap_or_default();
        self.move_paragraph_end_in_layout(LayoutPosition::new(last, self.paragraph_end(last)))
    }

    /// Returns the preceding character's X and the line at the drawing run.
    /// A drawing at the start of a line uses that line's start instead.
    pub fn floating_anchor_at_position(
        &self,
        position: TextPosition,
    ) -> Option<(f64, &LineLayout)> {
        self.floating_anchor_in_layout(self.layout_position(position))
    }

    /// [`Self::floating_anchor_at_position`] for a layout position, as a
    /// paragraph being painted has it.
    pub fn floating_anchor_in_layout(
        &self,
        position: LayoutPosition,
    ) -> Option<(f64, &LineLayout)> {
        let paragraph = self.paragraphs.get(position.paragraph)?;
        // An anchor on a wrap is behind the character before it.
        let index = self.line_at(position.paragraph, position.offset, CaretAffinity::Upstream)?;
        let line = paragraph.lines.get(index)?;
        let preceding = paragraph.text.previous_boundary(position.offset);
        Some((line.floating_character_x(position.offset, preceding), line))
    }

    /// Computes the next selection range for caret navigation.
    ///
    /// 水平方向で `extend = true` の場合は anchor を固定したまま、focus を 1
    /// グラフェム境界分だけ移動させる（`move_left` / `move_right`）ことで、
    /// Shift+矢印操作が 1 文字ずつ拡張されるようにしている。
    pub fn navigate(
        &mut self,
        current_range: Option<SelectionRange>,
        movement: CaretMovement,
        extend: bool,
        preferred_x: Option<f64>,
    ) -> (SelectionRange, Option<f64>) {
        self.navigate_within(current_range, movement, extend, preferred_x, ANY_STORY)
    }

    /// [`Self::navigate`] over the paragraphs `in_story` accepts. The layouts
    /// of a document's stories are registered in one row, a note's behind the
    /// paragraph that references it, and only the document knows which
    /// paragraphs follow one another for the caret.
    pub fn navigate_within(
        &mut self,
        current_range: Option<SelectionRange>,
        movement: CaretMovement,
        extend: bool,
        preferred_x: Option<f64>,
        in_story: InStory,
    ) -> (SelectionRange, Option<f64>) {
        // An end in a paragraph the view hides whole is where that is on the
        // line, so that a selection of nothing shown is a caret.
        let shown = |position: LayoutPosition| {
            if self.is_shown_by_neighbor(position.paragraph) {
                self.clamp_in_layout(position)
            } else {
                position
            }
        };
        let affinity = current_range
            .map(|range| self.place(range.focus).affinity)
            .unwrap_or_default();
        let current_range = current_range.map(|range| {
            let range = self.layout_range(range);
            LayoutRange::new(shown(range.anchor), shown(range.focus))
        });
        let (range, affinity, goal) = self.navigate_in_layout(
            current_range,
            affinity,
            movement,
            extend,
            preferred_x,
            in_story,
        );
        let range = self.document_range(range);
        self.line_end_focus = (affinity == CaretAffinity::Upstream).then_some(range.focus);
        (range, goal)
    }

    /// Moves the caret to the line at (`x`, `y`), a screen away from it, as
    /// Page Up and Page Down do: to the nearest one `in_story` accepts, and by
    /// a line where that is no further on. `preferred_x`, kept from the key
    /// before, goes before `x`.
    pub fn navigate_to_point(
        &mut self,
        current: SelectionRange,
        (x, y): (f64, f64),
        extend: bool,
        preferred_x: Option<f64>,
        in_story: InStory,
    ) -> (SelectionRange, Option<f64>) {
        let from = current.focus;
        let vertical = (self.line_of(self.place(from))).is_some_and(|line| self.is_vertical(line));
        let goal = preferred_x.filter(|_| !vertical).unwrap_or(x);
        let up = (self.caret_metrics_at_position(from)).is_some_and(|caret| y < caret.absolute_top);
        let target = (self.caret_at_point(goal, y, in_story)).filter(|place| {
            if up {
                place.position < from
            } else {
                place.position > from
            }
        });
        let Some(target) = target else {
            let movement = if up {
                CaretMovement::Up
            } else {
                CaretMovement::Down
            };
            let preferred = (!vertical).then_some(goal);
            return self.navigate_within(Some(current), movement, extend, preferred, in_story);
        };
        self.clear_cell_selection();
        let focus = target.position;
        self.line_end_focus = (target.affinity == CaretAffinity::Upstream).then_some(focus);
        let anchor = if extend { current.anchor } else { focus };
        (
            SelectionRange::new(anchor, focus),
            (!vertical).then_some(goal),
        )
    }

    fn navigate_in_layout(
        &mut self,
        current_range: Option<LayoutRange>,
        affinity: CaretAffinity,
        movement: CaretMovement,
        extend: bool,
        preferred_x: Option<f64>,
        in_story: InStory,
    ) -> (LayoutRange, CaretAffinity, Option<f64>) {
        let fallback = self.clamp_in_layout(LayoutPosition::default());
        let current_focus = current_range.map(|range| range.focus).unwrap_or(fallback);
        let current = self.clamp_place(LayoutPlace {
            at: current_focus,
            affinity,
        });
        let step = self.caret_step(current, movement);

        let anchor = if extend {
            current_range
                .map(|range| range.anchor)
                .unwrap_or(current_focus)
        } else {
            current_focus
        };

        if extend {
            match step {
                CaretStep::Next => {
                    if let Some(range) = self.navigate_cell_selection_forward(anchor, current_focus)
                    {
                        return (range, CaretAffinity::Downstream, None);
                    }
                }
                CaretStep::Previous => {
                    if let Some(range) =
                        self.navigate_cell_selection_backward(anchor, current_focus)
                    {
                        return (range, CaretAffinity::Downstream, None);
                    }
                }
                _ => {
                    self.clear_cell_selection();
                }
            }
        } else {
            self.clear_cell_selection();
        }

        if !extend {
            if let Some(range) = current_range.filter(|range| !range.is_collapsed()) {
                let (start, end) = range.normalized();
                let edge = match step {
                    CaretStep::Previous => Some(start),
                    CaretStep::Next => Some(end),
                    _ => None,
                };
                if let Some(edge) = edge {
                    // The end that is the focus is on the line it was on.
                    let affinity = if edge == current.at {
                        current.affinity
                    } else {
                        CaretAffinity::Downstream
                    };
                    return (
                        LayoutRange::collapsed(self.clamp_in_layout(edge)),
                        affinity,
                        None,
                    );
                }
            }
        }

        let (new_focus, next_goal): (LayoutPlace, _) = match step {
            CaretStep::Previous => (
                self.move_left_in_layout(current_focus, in_story).into(),
                None,
            ),
            CaretStep::Next => (
                self.move_right_in_layout(current_focus, in_story).into(),
                None,
            ),
            CaretStep::Line(direction) => {
                let along = |place| {
                    self.line_of(place)
                        .and_then(|line| self.along_line(line, place.at.offset))
                };
                let goal = preferred_x.or_else(|| along(current));
                let (mut place, _) = self.move_vertical(current, goal, direction, in_story);
                // Below the last line there is only its rest left to select.
                if extend
                    && matches!(direction, VerticalDirection::Down)
                    && self.line_of(place) == self.line_of(current)
                {
                    place = self.move_line_end_in_layout(current);
                }
                // What is kept is along the lines: x between horizontal ones,
                // y between vertical ones.
                let vertical = |place| self.line_of(place).is_some_and(|it| self.is_vertical(it));
                let same_axis = vertical(current) == vertical(place);
                (place, goal.or(Some(0.0)).filter(|_| same_axis))
            }
            CaretStep::To(movement) => (
                match movement {
                    CaretMovement::LineStart => self.move_line_start_in_layout(current),
                    CaretMovement::LineEnd => self.move_line_end_in_layout(current),
                    CaretMovement::ParagraphStart => {
                        self.move_paragraph_start_in_layout(current_focus).into()
                    }
                    CaretMovement::ParagraphEnd => {
                        self.move_paragraph_end_in_layout(current_focus).into()
                    }
                    CaretMovement::ParagraphPrevious => self
                        .move_previous_paragraph_in_layout(current_focus, in_story)
                        .into(),
                    CaretMovement::ParagraphNext => self
                        .move_next_paragraph_in_layout(current_focus, in_story)
                        .into(),
                    CaretMovement::WordLeft => self
                        .move_word_left_in_layout(current_focus, in_story)
                        .into(),
                    CaretMovement::WordRight => self
                        .move_word_right_in_layout(current_focus, in_story)
                        .into(),
                    CaretMovement::DocumentStart => {
                        let first = (0..self.paragraphs.len()).find(|&index| in_story(index));
                        LayoutPosition::start(first.unwrap_or_default()).into()
                    }
                    CaretMovement::DocumentEnd => self.move_document_end_in_layout(in_story).into(),
                    CaretMovement::Left
                    | CaretMovement::Right
                    | CaretMovement::Up
                    | CaretMovement::Down => unreachable!("an arrow is a step"),
                },
                None,
            ),
        };

        let selection = if extend {
            LayoutRange::new(anchor, new_focus.at)
        } else {
            LayoutRange::collapsed(new_focus.at)
        };

        (selection, new_focus.affinity, next_goal)
    }

    /// What `movement` does from `place`: the arrows go where they point, so
    /// that in vertical text, whose lines are columns, Up and Down go along
    /// the text and Left and Right from line to line.
    fn caret_step(&self, place: LayoutPlace, movement: CaretMovement) -> CaretStep {
        use VerticalDirection::{Down, Up};
        let vertical = (self.line_of(place))
            .and_then(|(paragraph, line)| self.paragraphs[paragraph].lines.get(line))
            .filter(|line| line.vertical)
            // Bottom-to-top text goes up, its columns from left to right.
            .map(|line| line.vertical_reversed);
        match (movement, vertical) {
            (CaretMovement::Left, None)
            | (CaretMovement::Up, Some(false))
            | (CaretMovement::Down, Some(true)) => CaretStep::Previous,
            (CaretMovement::Right, None)
            | (CaretMovement::Down, Some(false))
            | (CaretMovement::Up, Some(true)) => CaretStep::Next,
            (CaretMovement::Up, None)
            | (CaretMovement::Right, Some(false))
            | (CaretMovement::Left, Some(true)) => CaretStep::Line(Up),
            (CaretMovement::Down, None)
            | (CaretMovement::Left, Some(false))
            | (CaretMovement::Right, Some(true)) => CaretStep::Line(Down),
            _ => CaretStep::To(movement),
        }
    }

    /// The caret one line of text up or down, nearest to `preferred` along it,
    /// and where along it that is.
    fn move_vertical(
        &self,
        from: LayoutPlace,
        preferred: Option<f64>,
        direction: VerticalDirection,
        in_story: InStory,
    ) -> (LayoutPlace, f64) {
        let from = self.clamp_place(from);
        let along = |place: LayoutPlace| {
            self.line_of(place)
                .and_then(|line| self.along_line(line, place.at.offset))
        };
        let goal = preferred.or_else(|| along(from)).unwrap_or(0.0);
        let current = self.line_of(from);
        let vertical = current.is_some_and(|line| self.is_vertical(line));
        let target = self
            .line_beyond(from.at.paragraph, current, goal, direction, in_story)
            .map(|line| {
                if vertical {
                    line
                } else {
                    self.line_part_at_x(line, goal)
                }
            });
        let Some(target) = target else {
            return (from, along(from).unwrap_or(goal));
        };
        let place = if self.is_vertical(target) != vertical {
            // Nothing is kept from a line in the other direction.
            self.text_line_edge(target, matches!(direction, VerticalDirection::Down))
        } else if vertical {
            let lines = &self.paragraphs[target.0].lines;
            let distance = |line: usize| {
                let (top, bottom) = (lines[line].top, lines[line].top + lines[line].height);
                (top - goal).max(goal - bottom).max(0.0)
            };
            let nearest = self
                .text_line(target)
                .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
                .unwrap_or(target.1);
            self.place_nearest((target.0, nearest), goal, |line| line.top)
        } else {
            self.place_nearest(target, goal, |line| line.top)
        };
        (place, along(place).unwrap_or(goal))
    }

    /// The line of text next to `current`, a line of `paragraph`. In a table
    /// that is in the row above or below, in the cell at `x`, and beyond the
    /// first and last rows it is out of the table.
    fn line_beyond(
        &self,
        paragraph: usize,
        current: Option<(usize, usize)>,
        x: f64,
        direction: VerticalDirection,
        in_story: InStory,
    ) -> Option<(usize, usize)> {
        let beyond = |paragraph: usize, line: Option<usize>| match direction {
            VerticalDirection::Up => self.previous_line(paragraph, line, in_story),
            VerticalDirection::Down => self.next_line(paragraph, line, in_story),
        };
        let edge = current.map(|line| {
            let lines = self.text_line(line);
            match direction {
                VerticalDirection::Up => lines.start,
                VerticalDirection::Down => lines.end - 1,
            }
        });
        let mut target = beyond(paragraph, edge);
        let cell_of = |paragraph: usize| {
            let id = self.cell_id_for_paragraph(paragraph)?;
            Some((id, self.cells.get(id)?))
        };
        let own = cell_of(paragraph);
        if let Some((id, cell)) = own {
            let is_own = |line: (usize, usize)| cell_of(line.0).is_some_and(|it| it.0 == id);
            if target.is_some_and(is_own) {
                return target;
            }
            let table = || (self.cells.iter()).filter(|other| other.table_id == cell.table_id);
            let rows = table().map(|other| other.row);
            let row = match direction {
                VerticalDirection::Up => rows.filter(|&row| row < cell.row).max(),
                VerticalDirection::Down => rows.filter(|&row| row > cell.row).min(),
            };
            if let Some(line) =
                row.and_then(|row| self.line_in_row(cell.table_id, row, x, direction, in_story))
            {
                return Some(line);
            }
            let paragraphs = table().flat_map(|cell| cell.paragraphs.iter().copied());
            target = match direction {
                VerticalDirection::Up => paragraphs.min(),
                VerticalDirection::Down => paragraphs.max(),
            }
            .and_then(|edge| beyond(edge, None));
        }
        // Into another table, by its cell at x, not by the one its text ends
        // or begins with.
        let entered = target.and_then(|line| Some((line, cell_of(line.0)?.1)));
        if let Some((line, cell)) = entered {
            let at_edge = match direction {
                VerticalDirection::Up => cell.paragraphs.iter().max(),
                VerticalDirection::Down => cell.paragraphs.iter().min(),
            };
            let is_own = own.is_some_and(|(_, own)| own.table_id == cell.table_id);
            if at_edge == Some(&line.0) && !is_own {
                return self
                    .line_in_row(cell.table_id, cell.row, x, direction, in_story)
                    .or(target);
            }
        }
        target
    }

    /// The first line from above, or the last from below, of the cell at `x`
    /// in a table's row.
    fn line_in_row(
        &self,
        table_id: usize,
        row: usize,
        x: f64,
        direction: VerticalDirection,
        in_story: InStory,
    ) -> Option<(usize, usize)> {
        let cell = self
            .cells
            .iter()
            .filter(|cell| cell.table_id == table_id && cell.row == row)
            .min_by(|left, right| {
                let distance = |cell: &CellLayout| (cell.left - x).max(x - cell.right).max(0.0);
                let from_center = |cell: &CellLayout| (x - (cell.left + cell.right) / 2.0).abs();
                distance(left)
                    .total_cmp(&distance(right))
                    .then_with(|| from_center(left).total_cmp(&from_center(right)))
                    .then_with(|| left.order.cmp(&right.order))
            })?;
        let paragraphs = (cell.paragraphs.iter().copied()).filter(|&paragraph| {
            self.is_paragraph_selectable(paragraph)
                && in_story(paragraph)
                && (self.paragraphs.get(paragraph)).is_some_and(|it| !it.lines.is_empty())
        });
        match direction {
            VerticalDirection::Up => paragraphs
                .max()
                .map(|paragraph| (paragraph, self.paragraphs[paragraph].lines.len() - 1)),
            VerticalDirection::Down => paragraphs.min().map(|paragraph| (paragraph, 0)),
        }
    }

    /// The part of the drawn line `(paragraph, line)` is on that is at `x`:
    /// paragraphs whose mark the view hides share lines.
    fn line_part_at_x(&self, line: (usize, usize), x: f64) -> (usize, usize) {
        let (mut paragraph, mut line) = line;
        while line + 1 == self.paragraphs[paragraph].lines.len() {
            let Some(next) = self
                .joined_neighbor(paragraph, false)
                .filter(|&next| self.shares_line(paragraph, next))
                .filter(|&next| x >= self.paragraphs[next].lines[0].start_x)
            else {
                break;
            };
            (paragraph, line) = (next, 0);
        }
        while line == 0 && x < self.paragraphs[paragraph].lines[0].start_x {
            let Some(previous) = self
                .joined_neighbor(paragraph, true)
                .filter(|&previous| self.shares_line(previous, paragraph))
            else {
                break;
            };
            (paragraph, line) = (previous, self.paragraphs[previous].lines.len() - 1);
        }
        (paragraph, line)
    }

    fn previous_line(
        &self,
        paragraph_index: usize,
        current_line_index: Option<usize>,
        in_story: InStory,
    ) -> Option<(usize, usize)> {
        if let Some(line_index) = current_line_index {
            if line_index > 0 {
                return Some((paragraph_index, line_index - 1));
            }
            if let Some(previous) = self
                .joined_neighbor(paragraph_index, true)
                .filter(|&previous| self.shares_line(previous, paragraph_index))
            {
                let last = self.paragraphs[previous].lines.len() - 1;
                return self.previous_line(previous, Some(last), in_story);
            }
        }

        let mut paragraph_idx = paragraph_index;
        while paragraph_idx > 0 {
            paragraph_idx -= 1;
            let paragraph = &self.paragraphs[paragraph_idx];
            if paragraph.lines.is_empty()
                || self.is_shown_by_neighbor(paragraph_idx)
                || !in_story(paragraph_idx)
            {
                continue;
            }
            return Some((paragraph_idx, paragraph.lines.len() - 1));
        }

        None
    }

    fn next_line(
        &self,
        paragraph_index: usize,
        current_line_index: Option<usize>,
        in_story: InStory,
    ) -> Option<(usize, usize)> {
        if let Some(line_index) = current_line_index {
            if let Some(paragraph) = self.paragraphs.get(paragraph_index) {
                if line_index + 1 < paragraph.lines.len() {
                    return Some((paragraph_index, line_index + 1));
                }
            }
            if let Some(next) = self
                .joined_neighbor(paragraph_index, false)
                .filter(|&next| self.shares_line(paragraph_index, next))
            {
                return self.next_line(next, Some(0), in_story);
            }
        }

        let mut paragraph_idx = paragraph_index + 1;
        while paragraph_idx < self.paragraphs.len() {
            let paragraph = &self.paragraphs[paragraph_idx];
            // A paragraph end alone can be the rest of this line.
            let same_line = self.drawn_together(paragraph_index, paragraph_idx)
                && self.shares_line(paragraph_index, paragraph_idx);
            if paragraph.lines.is_empty()
                || same_line
                || self.is_shown_by_neighbor(paragraph_idx)
                || !in_story(paragraph_idx)
            {
                paragraph_idx += 1;
                continue;
            }
            return Some((paragraph_idx, 0));
        }

        None
    }

    /// Sets which line the selection's focus is on where it is on a soft wrap,
    /// for as long as it stays there; see [`CaretAffinity`].
    pub fn set_caret_affinity(&mut self, affinity: CaretAffinity) {
        self.line_end_focus = self
            .selection
            .map(|range| range.focus)
            .filter(|_| affinity == CaretAffinity::Upstream);
    }

    pub fn caret_affinity(&self) -> CaretAffinity {
        self.selection
            .map(|range| self.place(range.focus).affinity)
            .unwrap_or_default()
    }

    pub fn caret_metrics(&self) -> Option<CaretMetrics> {
        let range = self.selection?;
        if !range.is_collapsed() {
            return None;
        }

        self.caret_metrics_at_position(range.focus)
    }

    /// Reads layout geometry without changing the active selection.
    pub fn caret_metrics_at_position(&self, position: TextPosition) -> Option<CaretMetrics> {
        let place = self.place(position);
        let line = self.line_of(place)?;
        let along = self.along_line(line, place.at.offset)?;
        let line = &self.paragraphs[line.0].lines[line.1];

        if line.vertical {
            return Some(CaretMetrics {
                x: line.start_x,
                top: along,
                absolute_top: line.absolute_content_top + (along - line.content_top),
                width: (line.cursor_end_x - line.start_x).abs().max(1.0),
                height: CARET_THICKNESS,
            });
        }

        Some(CaretMetrics {
            x: along,
            top: line.content_top,
            absolute_top: line.absolute_content_top,
            width: CARET_THICKNESS,
            height: line.content_height.max(1.0),
        })
    }

    pub fn paragraph_end(&self, index: usize) -> LayoutOffset {
        self.paragraphs
            .get(index)
            .map(|p| p.text.end())
            .unwrap_or_default()
    }

    /// `position` inside a paragraph the caret can be in. One inside hidden
    /// text goes after it.
    pub fn clamp_position(&self, position: TextPosition) -> TextPosition {
        let layout = self.clamp_in_layout(self.layout_position(position));
        let after = self.document_position(layout, HiddenEdge::After);
        if position == self.document_position(layout, HiddenEdge::Before) {
            position
        } else {
            after
        }
    }

    fn clamp_in_layout(&self, position: LayoutPosition) -> LayoutPosition {
        if self.paragraphs.is_empty() {
            return LayoutPosition::default();
        }
        if !self.is_paragraph_selectable(position.paragraph) {
            // In a paragraph the view hides whole: where it would be on the
            // line it is part of.
            if let Some(next) = self.joined_neighbor(position.paragraph, false) {
                return LayoutPosition::start(next);
            }
            if let Some(previous) = self.joined_neighbor(position.paragraph, true) {
                return LayoutPosition::new(previous, self.paragraph_end(previous));
            }
        }
        let Some(paragraph_index) = self.nearest_selectable_paragraph(position.paragraph) else {
            return LayoutPosition::default();
        };
        let paragraph = &self.paragraphs[paragraph_index];
        let offset = position.offset.min(paragraph.text.end());
        LayoutPosition::new(paragraph_index, offset)
    }

    pub fn paragraphs(&self) -> &[ParagraphLayout] {
        &self.paragraphs
    }

    /// The lines the selection touches; `start` and `end` are document
    /// offsets.
    pub fn selected_lines(&self) -> Vec<SelectedLineDebug> {
        let Some(range) = self.layout_selection() else {
            return Vec::new();
        };

        if range.is_collapsed() {
            return Vec::new();
        }

        // When a rectangular cell-range selection is active the underlying
        // text range still runs linearly from anchor to focus, which would
        // cause the JS overlay to paint entire intermediate rows. Restrict
        // the emitted lines to paragraphs that belong to the rectangular
        // cell set so the overlay matches the rectangle.
        let cell_rect_filter: Option<HashSet<usize>> = self
            .selected_cell_ids_rect()
            .map(|ids| ids.into_iter().collect());

        let (start, end) = range.normalized();
        let mut lines = Vec::new();

        for (paragraph_index, paragraph) in self.paragraphs.iter().enumerate() {
            if paragraph_index < start.paragraph || paragraph_index > end.paragraph {
                continue;
            }
            if let Some(filter) = cell_rect_filter.as_ref() {
                match self.paragraph_to_cell.get(&paragraph_index) {
                    Some(cell_id) if filter.contains(cell_id) => {}
                    _ => continue,
                }
            }

            // Inside a rectangular cell-range selection the full content of
            // every included paragraph is considered selected, regardless of
            // where the caret was pressed / released within the anchor and
            // focus cells.
            let force_full = cell_rect_filter.is_some();
            let range_start = if !force_full && paragraph_index == start.paragraph {
                start.offset.min(paragraph.text.end())
            } else {
                LayoutOffset::ZERO
            };
            let range_end = if !force_full && paragraph_index == end.paragraph {
                end.offset.min(paragraph.text.end())
            } else {
                paragraph.text.end()
            };

            for line in &paragraph.lines {
                if line.fragments.is_empty() {
                    let paragraph_len = paragraph.text.end();
                    if line.break_range.is_none() && range_end < paragraph_len {
                        continue;
                    }
                    let (start, end) = line.break_range.unwrap_or((paragraph_len, paragraph_len));
                    let overlaps = if start == end {
                        range_start <= start && range_end >= end
                    } else {
                        range_start < end && range_end > start
                    };
                    if !overlaps {
                        continue;
                    }
                    let range = paragraph.document_span(start, end);
                    lines.push(SelectedLineDebug {
                        paragraph: paragraph_index,
                        top: line.content_top,
                        absolute_top: line.absolute_content_top,
                        height: line.content_height,
                        start_x: line.start_x,
                        end_x: line.visual_end_x(),
                        cursor_end_x: line.cursor_end_x,
                        visual_end_x: line.visual_end_x(),
                        start: range.start,
                        end: range.end,
                        has_fragments: false,
                        tab_leaders: line.tab_leaders.to_vec(),
                        tab_stops: LaidOutParagraph(paragraph)
                            .tab_stops_in_document(&line.tab_stops),
                    });
                    continue;
                }

                let mut overlaps = false;
                let bounds = logical_source_range(line.fragments.iter().map(|fragment| {
                    overlaps |= range_start < fragment.end && range_end > fragment.start;
                    (fragment.start, fragment.end)
                }));

                if overlaps {
                    let (start, end) = bounds.unwrap_or_default();
                    let range = paragraph.document_span(start, end);
                    lines.push(SelectedLineDebug {
                        paragraph: paragraph_index,
                        top: line.content_top,
                        absolute_top: line.absolute_content_top,
                        height: line.content_height,
                        start_x: line.start_x,
                        end_x: line.visual_end_x(),
                        cursor_end_x: line.cursor_end_x,
                        visual_end_x: line.visual_end_x(),
                        start: range.start,
                        end: range.end,
                        has_fragments: true,
                        tab_leaders: line.tab_leaders.to_vec(),
                        tab_stops: LaidOutParagraph(paragraph)
                            .tab_stops_in_document(&line.tab_stops),
                    });
                }
            }
        }

        lines
    }
}

fn previous_grapheme_boundary(text: &str, offset: usize) -> usize {
    if text.is_empty() || offset == 0 {
        return 0;
    }

    let mut prev = 0usize;
    for (idx, _) in text.grapheme_indices(true) {
        if idx >= offset {
            break;
        }
        prev = idx;
    }

    prev
}

fn next_grapheme_boundary(text: &str, offset: usize) -> usize {
    if text.is_empty() {
        return 0;
    }

    for (idx, _) in text.grapheme_indices(true) {
        if idx > offset {
            return idx;
        }
    }

    text.len()
}

/// A word for caret purposes: letters, digits and marks of one script run.
/// Contiguous CJK ideographs and kana form runs, while punctuation and
/// whitespace are boundaries.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WordClass {
    Space,
    Punctuation,
    Alphanumeric,
    Ideograph,
    Kana,
}

/// Where `paragraph` starts in the text of [`SelectionManager::joined_text`].
fn start_of(starts: &[(usize, usize)], paragraph: usize) -> usize {
    starts
        .iter()
        .find(|&&(index, _)| index == paragraph)
        .map_or(0, |&(_, start)| start)
}

fn word_class(grapheme: &str) -> WordClass {
    let Some(ch) = grapheme.chars().next() else {
        return WordClass::Space;
    };
    if ch.is_whitespace() {
        WordClass::Space
    } else if matches!(ch as u32, 0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F) {
        WordClass::Kana
    } else if matches!(ch as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3134F)
    {
        WordClass::Ideograph
    } else if ch.is_alphanumeric() || ch == '_' {
        WordClass::Alphanumeric
    } else {
        WordClass::Punctuation
    }
}

/// Splits `text` into runs of the same word class: `(start, end, class)`.
fn word_runs(text: &str) -> Vec<(usize, usize, WordClass)> {
    let mut runs: Vec<(usize, usize, WordClass)> = Vec::new();
    for (idx, grapheme) in text.grapheme_indices(true) {
        let class = word_class(grapheme);
        let end = idx + grapheme.len();
        match runs.last_mut() {
            Some((_, last_end, last_class)) if *last_class == class => {
                *last_end = end;
            }
            _ => runs.push((idx, end, class)),
        }
    }
    runs
}

/// Word's Ctrl+Left target: the start of the word run that contains the
/// character before `offset`, skipping spaces on the way back.
fn previous_word_boundary(text: &str, offset: usize) -> usize {
    let runs = word_runs(text);
    let mut candidate = 0usize;
    for (start, _, class) in runs.iter().rev() {
        if *start >= offset {
            continue;
        }
        if *class == WordClass::Space {
            continue;
        }
        candidate = *start;
        break;
    }
    candidate
}

/// Word's Ctrl+Right target: the start of the next word run, so the spaces
/// after the current word are skipped too.
fn next_word_boundary(text: &str, offset: usize) -> usize {
    let runs = word_runs(text);
    let Some(current) = runs
        .iter()
        .position(|(start, end, _)| offset >= *start && offset < *end)
    else {
        return text.len();
    };
    let mut index = current + 1;
    while let Some((start, _, class)) = runs.get(index) {
        if *class != WordClass::Space {
            return *start;
        }
        index += 1;
    }
    text.len()
}

/// Word's double-click range: the word run at `offset` plus the spaces that
/// follow it. At the paragraph end the last run is used.
fn word_range_in(text: &str, offset: usize) -> (usize, usize) {
    let runs = word_runs(text);
    let index = runs
        .iter()
        .position(|(start, end, _)| offset >= *start && offset < *end)
        .unwrap_or(runs.len().saturating_sub(1));
    let (start, mut end, class) = runs[index];
    if class != WordClass::Space {
        if let Some((_, space_end, WordClass::Space)) = runs.get(index + 1) {
            end = *space_end;
        }
    }
    (start, end)
}

fn caret_x_for_line(line: &LineLayout, offset: LayoutOffset) -> f64 {
    let mut caret_x = line.start_x;
    let min_x = line.start_x;
    let mut max_x = line.interactive_max_x();

    let mut handled_tab = false;
    for tab_stop in line.tab_stops.iter() {
        if offset == tab_stop.start_offset {
            caret_x = tab_stop.start_x;
            handled_tab = true;
            break;
        }
        if offset == tab_stop.end_offset {
            caret_x = tab_stop.end_x;
            handled_tab = true;
            break;
        }
    }

    if !handled_tab && !line.fragments.is_empty() {
        for fragment in line.fragments.iter() {
            if offset == fragment.start && fragment.start == fragment.end {
                caret_x = fragment.x + fragment.width;
                continue;
            }

            if offset <= fragment.start {
                caret_x = fragment.x;
                break;
            }

            if offset < fragment.end {
                caret_x = fragment.x + fragment.relative_x_for_end(offset);
                // Spacing measured before a combining mark of no width can
                // put the mark past the end of its own fragment.
                if fragment.is_among_closing_marks(offset) {
                    caret_x = caret_x.min(fragment.x + fragment.width.max(0.0));
                }
                break;
            }

            caret_x = fragment.x + fragment.width;
        }
    }

    if handled_tab {
        return caret_x.clamp(min_x, max_x);
    }

    if line.fragments.is_empty() {
        if let Some((start, end)) = line.break_range {
            let width = line.cursor_width().max(SOFT_BREAK_MIN_HIT_WIDTH);
            max_x = min_x + width;
            caret_x = min_x;
            if start != end && offset >= end {
                caret_x = max_x;
            }
        }
    } else if let Some((start, end)) = line.break_range {
        if offset >= end {
            if start == end {
                if let Some(last) = line.fragments.last() {
                    caret_x = last.x + last.width;
                    max_x = caret_x.max(min_x);
                } else {
                    caret_x = min_x;
                }
            } else {
                let width = line.cursor_width().max(SOFT_BREAK_MIN_HIT_WIDTH);
                max_x = min_x + width;
                caret_x = max_x;
            }
        }
    }

    caret_x.clamp(min_x, max_x)
}

/// One paragraph's share of a line laid out for joined paragraphs (see
/// [`SelectionManager::split_joined_paragraph`]): the fragments, tab stops
/// and break between `start` and `end`, in that paragraph's own offsets.
fn clip_joined_line(
    line: &LineLayout,
    start: LayoutOffset,
    end: LayoutOffset,
    first_piece: bool,
    last_piece: bool,
) -> Option<LineLayout> {
    let owns =
        |offset: LayoutOffset| offset >= start && (offset < end || (last_piece && offset == end));
    let fragments: Vec<FragmentLayout> = line
        .fragments
        .iter()
        .filter_map(|fragment| clip_joined_fragment(fragment, start, end, owns))
        .collect();
    let tab_stops: Vec<TabStopLayout> = line
        .tab_stops
        .iter()
        .filter(|tab| owns(tab.start_offset.min(tab.end_offset)))
        .map(|tab| TabStopLayout {
            start_offset: tab.start_offset.from_start(start),
            end_offset: tab.end_offset.from_start(start),
            ..tab.clone()
        })
        .collect();
    let break_range = line
        .break_range
        .filter(|&(from, to)| owns(from.min(to)))
        .map(|(from, to)| (from.from_start(start), to.from_start(start)));
    if fragments.is_empty() && tab_stops.is_empty() && break_range.is_none() {
        // A line with no content at all (an empty paragraph's) stays with
        // the first paragraph.
        let empty_line =
            line.fragments.is_empty() && line.tab_stops.is_empty() && line.break_range.is_none();
        return (first_piece && empty_line).then(|| line.clone());
    }
    let line_offsets = line
        .fragments
        .iter()
        .map(|fragment| fragment.start.min(fragment.end))
        .chain(
            line.tab_stops
                .iter()
                .map(|tab| tab.start_offset.min(tab.end_offset)),
        )
        .chain(line.break_range.map(|(from, to)| from.min(to)));
    let shared_before = line_offsets.clone().any(|offset| offset < start);
    let shared_after = line_offsets
        .clone()
        .any(|offset| offset >= start && !owns(offset))
        || line.fragments.iter().any(|fragment| fragment.end > end);
    let left = fragments
        .iter()
        .map(|fragment| fragment.x)
        .chain(tab_stops.iter().map(|tab| tab.start_x.min(tab.end_x)))
        .fold(f64::INFINITY, f64::min);
    let right = fragments
        .iter()
        .map(|fragment| fragment.x + fragment.width)
        .chain(tab_stops.iter().map(|tab| tab.start_x.max(tab.end_x)))
        .fold(f64::NEG_INFINITY, f64::max);
    let mut clipped = line.clone();
    if shared_before {
        // Its part can be the paragraph's end alone, after all the text.
        clipped.start_x = if left.is_finite() {
            left
        } else {
            line.cursor_end_x
        };
    }
    if shared_after && right.is_finite() {
        clipped.cursor_end_x = right;
        clipped.allowed_trailing_overflow_width = 0.0;
    }
    if shared_before || shared_after {
        const EPS: f64 = 0.01;
        let (from, to) = (clipped.start_x, clipped.cursor_end_x);
        clipped.tab_leaders = line
            .tab_leaders
            .iter()
            .filter(|leader| leader.start_x >= from - EPS && leader.end_x <= to + EPS)
            .cloned()
            .collect();
    }
    clipped.fragments = Rc::from(fragments);
    clipped.tab_stops = Rc::from(tab_stops);
    clipped.break_range = break_range;
    Some(clipped)
}

fn clip_joined_fragment(
    fragment: &FragmentLayout,
    start: LayoutOffset,
    end: LayoutOffset,
    owns: impl Fn(LayoutOffset) -> bool,
) -> Option<FragmentLayout> {
    let shift = |glyph: &GlyphBox, origin: f64| GlyphBox {
        start: glyph.start.from_start(start),
        end: glyph.end.min(end.max(glyph.start)).from_start(start),
        x: glyph.x - origin,
        width: glyph.width,
    };
    if fragment.start >= fragment.end {
        if !owns(fragment.start) {
            return None;
        }
    } else if fragment.end <= start || fragment.start >= end {
        return None;
    }
    if fragment.start >= start && fragment.end <= end.max(fragment.start) {
        return Some(FragmentLayout {
            start: fragment.start.from_start(start),
            end: fragment.end.from_start(start),
            glyphs: fragment
                .glyphs
                .iter()
                .map(|glyph| shift(glyph, 0.0))
                .collect(),
            ..fragment.clone()
        });
    }
    // The fragment runs across the join: keep the glyphs that start in it.
    let glyphs: Vec<&GlyphBox> = fragment
        .glyphs
        .iter()
        .filter(|glyph| glyph.start >= start && glyph.start < end)
        .collect();
    let left = glyphs
        .iter()
        .map(|glyph| glyph.x)
        .fold(f64::INFINITY, f64::min);
    let right = glyphs
        .iter()
        .map(|glyph| glyph.x + glyph.width)
        .fold(f64::NEG_INFINITY, f64::max);
    if !left.is_finite() {
        return None;
    }
    Some(FragmentLayout {
        start: fragment.start.from_start(start),
        end: fragment.end.min(end).from_start(start),
        x: fragment.x + left,
        width: right - left,
        baseline_shift_px: fragment.baseline_shift_px,
        glyphs: glyphs.iter().map(|glyph| shift(glyph, left)).collect(),
    })
}

/// The empty line a joined paragraph with no visible text keeps where its
/// text would start.
fn joined_placeholder_line(lines: &[LineLayout], offset: LayoutOffset) -> Option<LineLayout> {
    let line = lines
        .iter()
        .rev()
        .find(|line| {
            line.logical_source_range()
                .is_some_and(|(start, _)| start < offset)
        })
        .or_else(|| lines.first())?;
    let x = line
        .fragments
        .iter()
        .find(|fragment| fragment.start <= offset && offset <= fragment.end)
        .map(|fragment| fragment.x + fragment.relative_x_for_end(offset))
        .or_else(|| {
            line.fragments
                .iter()
                .filter(|fragment| fragment.end <= offset)
                .map(|fragment| fragment.x + fragment.width)
                .reduce(f64::max)
        })
        .unwrap_or(line.start_x);
    let mut placeholder = line.clone();
    placeholder.start_x = x;
    placeholder.cursor_end_x = x;
    placeholder.allowed_trailing_overflow_width = 0.0;
    placeholder.fragments = Rc::from([]);
    placeholder.tab_stops = Rc::from([]);
    placeholder.tab_leaders = Rc::from([]);
    placeholder.break_range = None;
    Some(placeholder)
}

#[derive(Clone, Copy)]
enum VerticalDirection {
    Up,
    Down,
}

/// A [`CaretMovement`] in terms of the text it goes through.
#[derive(Clone, Copy)]
enum CaretStep {
    /// To the character before.
    Previous,
    /// To the character after.
    Next,
    /// To the line of text above or below.
    Line(VerticalDirection),
    /// To where a movement other than an arrow's goes.
    To(CaretMovement),
}

#[cfg(test)]
mod tests {
    use super::*;
    use jade_docx_reader::document::PAGE_BREAK_STR;
    use std::hint::black_box;
    use std::time::Instant;

    fn make_line(text: &str, base_x: f64, top: f64, absolute_top: f64) -> LineLayout {
        let mut glyphs = Vec::new();
        let mut fragment = FragmentLayout {
            baseline_shift_px: 0.0,
            start: LayoutOffset::ZERO,
            end: LayoutOffset::new(text.len()),
            x: base_x,
            width: 0.0,
            glyphs: Rc::from([]),
        };

        let mut cursor = 0.0f64;
        let mut offset = 0usize;
        for grapheme in text.graphemes(true) {
            let width = 10.0;
            glyphs.push(GlyphBox {
                start: LayoutOffset::new(offset),
                end: LayoutOffset::new(offset + grapheme.len()),
                x: cursor,
                width,
            });
            cursor += width;
            offset += grapheme.len();
        }

        fragment.glyphs = glyphs.into();
        fragment.width = cursor;

        LineLayout {
            column_index: 0,
            top,
            absolute_top,
            height: 20.0,
            baseline: 15.0,
            start_x: base_x,
            cursor_end_x: base_x + cursor,
            allowed_trailing_overflow_width: 0.0,
            content_top: top,
            absolute_content_top: absolute_top,
            content_height: 20.0,
            fragments: vec![fragment].into(),
            break_range: None,
            tab_leaders: Rc::from([]),
            tab_stops: Rc::from([]),
            vertical: false,
            vertical_reversed: false,
        }
    }

    #[test]
    fn split_joined_paragraph_gives_each_paragraph_its_share_of_a_line() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "Helloorld more");
        manager.record_line(0, make_line("Helloorld ", 100.0, 0.0, 0.0));
        manager.record_line(0, make_line_with_offset(10, "more", 100.0, 20.0, 20.0));
        manager.split_joined_paragraph(
            0,
            &[
                (1, LayoutOffset::new(5)),
                (2, LayoutOffset::new(5)),
                (3, LayoutOffset::new(5)),
            ],
        );

        let paragraphs = manager.paragraphs();
        let texts: Vec<&str> = paragraphs.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["Hello", "", "", "orld more"]);
        let hello = &paragraphs[0].lines;
        assert_eq!(hello.len(), 1);
        assert_eq!(
            (hello[0].fragments[0].start, hello[0].fragments[0].end),
            (LayoutOffset::ZERO, LayoutOffset::new(5))
        );
        assert_eq!(hello[0].fragments[0].width, 50.0);
        assert_eq!(hello[0].cursor_end_x, 150.0);
        let world = &paragraphs[3].lines;
        assert_eq!(world.len(), 2);
        let first = &world[0].fragments[0];
        assert_eq!((first.start.get(), first.end.get(), first.x), (0, 5, 150.0));
        assert_eq!(first.glyphs[0].x, 0.0);
        assert_eq!(
            (first.glyphs[0].start, first.glyphs[0].end),
            (LayoutOffset::ZERO, LayoutOffset::new(1))
        );
        assert_eq!(world[0].start_x, 150.0);
        assert_eq!(
            (world[1].fragments[0].start, world[1].fragments[0].end),
            (LayoutOffset::new(5), LayoutOffset::new(9))
        );
        // The paragraphs with no text sit at the join and take no clicks.
        for hidden in &paragraphs[1..3] {
            assert_eq!(hidden.lines.len(), 1);
            assert!(hidden.lines[0].fragments.is_empty());
            assert_eq!(hidden.lines[0].start_x, 150.0);
        }
        assert_eq!(manager.hit_test(152.0, 10.0), Some(TextPosition::new(3, 0)));
        assert_eq!(manager.hit_test(148.0, 10.0), Some(TextPosition::new(0, 5)));
    }

    fn make_line_with_offset(
        start: usize,
        text: &str,
        base_x: f64,
        top: f64,
        absolute_top: f64,
    ) -> LineLayout {
        let mut glyphs = Vec::new();
        let mut fragment = FragmentLayout {
            baseline_shift_px: 0.0,
            start: LayoutOffset::new(start),
            end: LayoutOffset::new(start + text.len()),
            x: base_x,
            width: 0.0,
            glyphs: Rc::from([]),
        };

        let mut cursor = 0.0f64;
        let mut offset = start;
        for grapheme in text.graphemes(true) {
            let width = 10.0;
            glyphs.push(GlyphBox {
                start: LayoutOffset::new(offset),
                end: LayoutOffset::new(offset + grapheme.len()),
                x: cursor,
                width,
            });
            cursor += width;
            offset += grapheme.len();
        }

        fragment.glyphs = glyphs.into();
        fragment.width = cursor;

        LineLayout {
            column_index: 0,
            top,
            absolute_top,
            height: 20.0,
            baseline: top + 15.0,
            start_x: base_x,
            cursor_end_x: base_x + cursor,
            allowed_trailing_overflow_width: 0.0,
            content_top: top,
            absolute_content_top: absolute_top,
            content_height: 20.0,
            fragments: vec![fragment].into(),
            break_range: None,
            tab_leaders: Rc::from([]),
            tab_stops: Rc::from([]),
            vertical: false,
            vertical_reversed: false,
        }
    }

    /// Builds one line of a vertically-stacked (tbRl) paragraph: a single
    /// grapheme occupying the Y band [top, top + height) within a column whose
    /// left edge is `column_x` and width is `column_width`.
    fn make_vertical_line(
        start: usize,
        grapheme: &str,
        column_x: f64,
        column_width: f64,
        top: f64,
        height: f64,
    ) -> LineLayout {
        LineLayout {
            column_index: 0,
            top,
            absolute_top: top,
            height,
            baseline: top + height,
            start_x: column_x,
            cursor_end_x: column_x + column_width,
            allowed_trailing_overflow_width: 0.0,
            content_top: top,
            absolute_content_top: top,
            content_height: height,
            fragments: Rc::from([]),
            break_range: Some((
                LayoutOffset::new(start),
                LayoutOffset::new(start + grapheme.len()),
            )),
            tab_leaders: Rc::from([]),
            tab_stops: Rc::from([]),
            vertical: true,
            vertical_reversed: false,
        }
    }

    fn build_vertical_paragraph() -> SelectionManager {
        // "あいう": each grapheme is 3 bytes (offsets 0/3/6, end 9), stacked in
        // a single column 100..120, each line 20px tall at top 0/20/40.
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "あいう");
        manager.record_line(0, make_vertical_line(0, "あ", 100.0, 20.0, 0.0, 20.0));
        manager.record_line(0, make_vertical_line(3, "い", 100.0, 20.0, 20.0, 20.0));
        manager.record_line(0, make_vertical_line(6, "う", 100.0, 20.0, 40.0, 20.0));
        manager
    }

    #[test]
    fn hit_test_vertical_resolves_offset_by_click_y() {
        let manager = build_vertical_paragraph();

        // Upper half of the first grapheme -> caret before it (offset 0).
        assert_eq!(
            manager.hit_test(110.0, 5.0).unwrap(),
            TextPosition::new(0, 0)
        );
        // Lower half of the first grapheme -> caret after it (offset 3).
        assert_eq!(
            manager.hit_test(110.0, 15.0).unwrap(),
            TextPosition::new(0, 3)
        );
        // Upper half of the second grapheme -> offset 3.
        assert_eq!(
            manager.hit_test(110.0, 25.0).unwrap(),
            TextPosition::new(0, 3)
        );
        // Upper half of the third grapheme -> offset 6.
        assert_eq!(
            manager.hit_test(110.0, 45.0).unwrap(),
            TextPosition::new(0, 6)
        );
        // Lower half of the third grapheme -> end of paragraph (offset 9).
        assert_eq!(
            manager.hit_test(110.0, 55.0).unwrap(),
            TextPosition::new(0, 9)
        );
    }

    #[test]
    fn vertical_hit_test_uses_y_with_painted_fragments() {
        for explicit_break_range in [false, true] {
            let mut manager = SelectionManager::new();
            manager.begin_render();
            manager.append_paragraph_text(0, "あ");
            let mut line = make_vertical_line(0, "あ", 100.0, 20.0, 20.0, 20.0);
            line.fragments = Rc::from([FragmentLayout {
                start: LayoutOffset::ZERO,
                end: LayoutOffset::new(3),
                x: 100.0,
                width: 20.0,
                baseline_shift_px: 0.0,
                glyphs: Rc::from([GlyphBox {
                    start: LayoutOffset::ZERO,
                    end: LayoutOffset::new(3),
                    x: 0.0,
                    width: 20.0,
                }]),
            }]);
            if !explicit_break_range {
                line.break_range = None;
            }
            manager.record_line(0, line);
            assert_eq!(manager.hit_test(101.0, 25.0), Some(TextPosition::new(0, 0)));
            assert_eq!(manager.hit_test(101.0, 35.0), Some(TextPosition::new(0, 3)));
            manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 3))));
            assert_eq!(manager.caret_metrics().unwrap().top, 40.0);
        }
    }

    #[test]
    fn bottom_to_top_hit_testing_and_caret_follow_source_order() {
        for painted_fragments in [false, true] {
            let mut manager = SelectionManager::new();
            manager.begin_render();
            manager.append_paragraph_text(0, "あいう");
            for (index, text) in ["あ", "い", "う"].iter().enumerate() {
                let start = index * 3;
                let mut line =
                    make_vertical_line(start, text, 100.0, 20.0, 40.0 - index as f64 * 20.0, 20.0);
                line.vertical_reversed = true;
                if painted_fragments {
                    line.fragments = Rc::from([FragmentLayout {
                        start: LayoutOffset::new(start),
                        end: LayoutOffset::new(start + 3),
                        x: 100.0,
                        width: 20.0,
                        baseline_shift_px: 0.0,
                        glyphs: Rc::from([GlyphBox {
                            start: LayoutOffset::new(start),
                            end: LayoutOffset::new(start + 3),
                            x: 0.0,
                            width: 20.0,
                        }]),
                    }]);
                }
                manager.record_line(0, line);
            }
            assert_eq!(manager.hit_test(101.0, 55.0), Some(TextPosition::new(0, 0)));
            assert_eq!(manager.hit_test(101.0, 50.0), Some(TextPosition::new(0, 0)));
            assert_eq!(manager.hit_test(101.0, 45.0), Some(TextPosition::new(0, 3)));
            assert_eq!(manager.hit_test(101.0, 5.0), Some(TextPosition::new(0, 9)));
            for (offset, top) in [(0, 60.0), (3, 40.0), (6, 20.0), (9, 0.0)] {
                manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(
                    0, offset,
                ))));
                let caret = manager.caret_metrics().unwrap();
                assert_eq!(caret.x, 100.0);
                assert_eq!(caret.top, top);
                assert_eq!(caret.absolute_top, top);
                assert_eq!(caret.width, 20.0);
            }
        }
    }

    #[test]
    fn selection_line_direction_metadata_fits_existing_memory_budget() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<LineLayout>(), 168);
    }

    #[test]
    fn caret_metrics_vertical_advances_down_the_column() {
        let mut manager = build_vertical_paragraph();

        let caret_for = |manager: &mut SelectionManager, offset: usize| {
            manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(
                0, offset,
            ))));
            manager.caret_metrics().expect("caret")
        };

        // Caret x stays pinned to the column's left edge for every offset.
        let c0 = caret_for(&mut manager, 0);
        assert!((c0.x - 100.0).abs() < f64::EPSILON);
        assert!((c0.top - 0.0).abs() < f64::EPSILON);

        let c3 = caret_for(&mut manager, 3);
        assert!((c3.x - 100.0).abs() < f64::EPSILON);
        assert!((c3.top - 20.0).abs() < f64::EPSILON);

        let c6 = caret_for(&mut manager, 6);
        assert!((c6.top - 40.0).abs() < f64::EPSILON);

        // End of paragraph: caret sits just below the final grapheme.
        let c9 = caret_for(&mut manager, 9);
        assert!((c9.x - 100.0).abs() < f64::EPSILON);
        assert!((c9.top - 60.0).abs() < f64::EPSILON);
        assert!((c9.width - 20.0).abs() < f64::EPSILON);
        assert!((c9.height - CARET_THICKNESS).abs() < f64::EPSILON);
    }

    fn build_two_column_vertical_paragraph() -> SelectionManager {
        // "あいうえ" wrapped into two tbRl columns. tbRl flows right-to-left, so
        // the first (earlier-offset) column is on the RIGHT (x 100..120) and the
        // second column is to its LEFT (x 70..90). Both columns share the same
        // Y bands [0,20) and [20,40), so the click X must disambiguate columns.
        //   right column: あ(0..3) top 0..20, い(3..6) top 20..40
        //   left  column: う(6..9) top 0..20, え(9..12) top 20..40, end 12
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "あいうえ");
        manager.record_line(0, make_vertical_line(0, "あ", 100.0, 20.0, 0.0, 20.0));
        manager.record_line(0, make_vertical_line(3, "い", 100.0, 20.0, 20.0, 20.0));
        manager.record_line(0, make_vertical_line(6, "う", 70.0, 20.0, 0.0, 20.0));
        manager.record_line(0, make_vertical_line(9, "え", 70.0, 20.0, 20.0, 20.0));
        manager
    }

    #[test]
    fn hit_test_vertical_disambiguates_columns_by_click_x() {
        let manager = build_two_column_vertical_paragraph();

        // Right column (x ~110): resolves to the early-offset graphemes.
        assert_eq!(
            manager.hit_test(110.0, 5.0).unwrap(),
            TextPosition::new(0, 0)
        );
        assert_eq!(
            manager.hit_test(110.0, 15.0).unwrap(),
            TextPosition::new(0, 3)
        );
        assert_eq!(
            manager.hit_test(110.0, 25.0).unwrap(),
            TextPosition::new(0, 3)
        );
        assert_eq!(
            manager.hit_test(110.0, 35.0).unwrap(),
            TextPosition::new(0, 6)
        );

        // Left column (x ~80) at the SAME Y bands must pick the left column's
        // graphemes (offsets 6/9), not the right column's (0/3).
        assert_eq!(
            manager.hit_test(80.0, 5.0).unwrap(),
            TextPosition::new(0, 6)
        );
        assert_eq!(
            manager.hit_test(80.0, 15.0).unwrap(),
            TextPosition::new(0, 9)
        );
        assert_eq!(
            manager.hit_test(80.0, 25.0).unwrap(),
            TextPosition::new(0, 9)
        );
        assert_eq!(
            manager.hit_test(80.0, 35.0).unwrap(),
            TextPosition::new(0, 12)
        );
    }

    #[test]
    fn caret_metrics_vertical_lands_in_correct_column() {
        let mut manager = build_two_column_vertical_paragraph();

        let caret_for = |manager: &mut SelectionManager, offset: usize| {
            manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(
                0, offset,
            ))));
            manager.caret_metrics().expect("caret")
        };

        // Right column offsets pin x to 100 and walk down its Y bands.
        let c0 = caret_for(&mut manager, 0);
        assert!((c0.x - 100.0).abs() < f64::EPSILON);
        assert!((c0.top - 0.0).abs() < f64::EPSILON);
        let c3 = caret_for(&mut manager, 3);
        assert!((c3.x - 100.0).abs() < f64::EPSILON);
        assert!((c3.top - 20.0).abs() < f64::EPSILON);

        // Left column start (offset 6) must jump to the LEFT column's top
        // (x 70, top 0), not continue below the right column.
        let c6 = caret_for(&mut manager, 6);
        assert!((c6.x - 70.0).abs() < f64::EPSILON);
        assert!((c6.top - 0.0).abs() < f64::EPSILON);
        let c9 = caret_for(&mut manager, 9);
        assert!((c9.x - 70.0).abs() < f64::EPSILON);
        assert!((c9.top - 20.0).abs() < f64::EPSILON);

        // Paragraph end (offset 12) sits just below the final left-column glyph.
        let c12 = caret_for(&mut manager, 12);
        assert!((c12.x - 70.0).abs() < f64::EPSILON);
        assert!((c12.top - 40.0).abs() < f64::EPSILON);
    }

    #[test]
    fn hit_test_returns_expected_offsets() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcde");
        manager.record_line(0, make_line("abcde", 5.0, 0.0, 0.0));

        let pos_start = manager.hit_test(5.0, 10.0).unwrap();
        assert_eq!(pos_start.paragraph, 0);
        assert_eq!(pos_start.offset, 0);

        let pos_middle = manager.hit_test(25.0, 10.0).unwrap();
        assert_eq!(pos_middle.paragraph, 0);
        assert_eq!(pos_middle.offset, "ab".len());

        let pos_end = manager.hit_test(200.0, 10.0).unwrap();
        assert_eq!(pos_end.offset, "abcde".len());
    }

    #[test]
    fn hit_test_matching_skips_ineligible_paragraph_surfaces() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        for (paragraph, top) in [(0, 0.0), (1, 40.0), (2, 80.0)] {
            manager.append_paragraph_text(paragraph, "anchor");
            manager.record_line(paragraph, make_line("anchor", 5.0, top, top));
        }

        assert_eq!(manager.hit_test(10.0, 50.0).unwrap().paragraph, 1);
        let body_hit = manager
            .hit_test_matching(10.0, 50.0, |paragraph| paragraph != 1)
            .expect("nearest eligible paragraph");
        assert_eq!(body_hit.paragraph, 2);
    }

    #[test]
    fn anchor_hit_test_prefers_the_later_line_top_before_horizontal_proximity() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "wide source paragraph");
        manager.record_line(0, make_line("wide source paragraph", 0.0, 150.0, 150.0));
        manager.append_paragraph_text(1, "destination");
        manager.record_line(1, make_line("destination", 200.0, 168.0, 168.0));

        // Both line boxes contain y=168. Caret hit-testing prefers the source
        // because x=5 is closer, while a Word floating anchor follows the line
        // whose top edge was crossed most recently.
        assert_eq!(manager.hit_test(5.0, 168.0).unwrap().paragraph, 0);
        assert_eq!(
            manager.hit_test_anchor_paragraph_matching(5.0, 168.0, |_| true),
            Some(1)
        );

        manager.append_paragraph_text(2, "left cell");
        manager.record_line(2, make_line("left cell", 0.0, 220.0, 220.0));
        manager.append_paragraph_text(3, "right cell");
        manager.record_line(3, make_line("right cell", 200.0, 220.0, 220.0));
        assert_eq!(
            manager.hit_test_anchor_paragraph_matching(210.0, 225.0, |_| true),
            Some(3),
            "same-row table cells remain horizontally disambiguated"
        );
    }

    #[test]
    fn apply_y_offset_from_moves_caret_metrics_fields() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abc");
        manager.record_line(0, make_line("abc", 0.0, 10.0, 110.0));
        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 1))));

        manager.apply_y_offset_from(0, 24.0);

        let metrics = manager.caret_metrics().expect("caret metrics");
        assert_eq!(metrics.top, 34.0);
        assert_eq!(metrics.absolute_top, 134.0);
    }

    #[test]
    fn hit_test_resolves_when_paragraph_bounds_are_not_y_sorted() {
        // More than 10 paragraphs forces the binary-search candidate path, and
        // recording them with non-monotonic `absolute_top` (as happens across
        // columns/pages) exercises the fallback sort branch. The click must
        // still land on the paragraph whose Y band contains it.
        let mut manager = SelectionManager::new();
        manager.begin_render();
        let count = 14usize;
        // Interleave Y positions: even indices low, odd indices high, so the
        // index order is deliberately not ascending in `absolute_top`.
        for i in 0..count {
            let abs_top = if i % 2 == 0 {
                i as f64 * 10.0
            } else {
                500.0 + i as f64 * 10.0
            };
            manager.append_paragraph_text(i, "abcde");
            manager.record_line(i, make_line("abcde", 5.0, abs_top, abs_top));
        }

        // Paragraph 6 sits at absolute_top = 60 (height 20 -> band 60..80).
        let hit = manager
            .hit_test(10.0, 70.0)
            .expect("hit inside paragraph 6");
        assert_eq!(hit.paragraph, 6);

        // Paragraph 7 sits at absolute_top = 570 (band 570..590).
        let hit_high = manager
            .hit_test(10.0, 580.0)
            .expect("hit inside paragraph 7");
        assert_eq!(hit_high.paragraph, 7);
    }

    #[test]
    fn repeated_hit_tests_reuse_paragraph_bounds_index() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        for index in 0..20 {
            let top = index as f64 * 20.0;
            manager.append_paragraph_text(index, "text");
            manager.record_line(index, make_line("text", 0.0, top, top));
        }

        assert_eq!(manager.hit_test(5.0, 45.0).unwrap().paragraph, 2);
        assert_eq!(manager.hit_test(5.0, 65.0).unwrap().paragraph, 3);
        assert_eq!(
            manager.paragraph_bounds_build_count(),
            1,
            "pointer moves over unchanged layout must share one bounds index"
        );
    }

    #[test]
    fn paragraph_bounds_index_rebuilds_after_geometry_shift() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        for index in 0..20 {
            let top = index as f64 * 20.0;
            manager.append_paragraph_text(index, "text");
            manager.record_line(index, make_line("text", 0.0, top, top));
        }
        assert_eq!(manager.hit_test(5.0, 45.0).unwrap().paragraph, 2);

        manager.apply_y_offset_from(2, 100.0);

        assert_eq!(manager.hit_test(5.0, 145.0).unwrap().paragraph, 2);
        assert_eq!(manager.paragraph_bounds_build_count(), 2);
    }

    /// Lays out `count` single-line paragraphs stacked vertically (band
    /// `i*20 .. i*20+20`), as a full layout render would. Used to model the
    /// bitmap "pixel fetch" hazard the cheap-prefix skip exposes.
    fn build_tall_single_column_document(count: usize) -> SelectionManager {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        for i in 0..count {
            let abs_top = i as f64 * 20.0;
            manager.append_paragraph_text(i, "hello");
            manager.record_line(i, make_line("hello", 5.0, abs_top, abs_top));
        }
        manager
    }

    #[test]
    fn unfrozen_narrow_rerender_drops_out_of_window_selection() {
        // Regression contract: a bitmap pixel fetch whose visible window is
        // NARROWER than what is on screen only re-records that window. With the
        // cheap-prefix skip, the from-0 walk no longer re-records the whole
        // prefix, so rebuilding selection from such a narrow render drops the
        // line layouts of on-screen paragraphs outside the window — and clicking
        // them resolves to the wrong paragraph. This pins WHY the fix is needed.
        let mut manager = build_tall_single_column_document(60);
        assert_eq!(manager.hit_test(10.0, 205.0).expect("hit").paragraph, 10);

        // Pixel fetch for a narrow window [48..52] WITHOUT freezing.
        manager.begin_render();
        for i in 48..52 {
            let abs_top = i as f64 * 20.0;
            manager.append_paragraph_text(i, "hello");
            manager.record_line(i, make_line("hello", 5.0, abs_top, abs_top));
        }

        // Paragraph 10's band (200..220) no longer resolves to paragraph 10.
        let resolved = manager.hit_test(10.0, 205.0).map(|p| p.paragraph);
        assert_ne!(
            resolved,
            Some(10),
            "unfrozen narrow re-render must drop paragraph 10's selection (it did not)"
        );
    }

    #[test]
    fn frozen_pixel_rerender_preserves_offscreen_window_selection_for_hit_test() {
        // Fix contract: a bitmap pixel fetch FREEZES selection first, so
        // `begin_render` and the narrow re-record become no-ops and the prior
        // complete selection survives. (The render auto-unfreezes at the end;
        // mirrored here.) Hit-testing stays correct for on-screen paragraphs
        // outside the fetch window.
        let mut manager = build_tall_single_column_document(60);
        assert_eq!(manager.hit_test(10.0, 205.0).expect("hit").paragraph, 10);

        manager.freeze();
        manager.begin_render();
        for i in 48..52 {
            let abs_top = i as f64 * 20.0;
            manager.append_paragraph_text(i, "hello");
            manager.record_line(i, make_line("hello", 5.0, abs_top, abs_top));
        }
        manager.unfreeze();

        // Paragraph 10 (band 200..220) and a deep paragraph 55 (band 1100..1120)
        // both still resolve correctly after the frozen pixel fetch.
        assert_eq!(manager.hit_test(10.0, 205.0).expect("hit").paragraph, 10);
        assert_eq!(manager.hit_test(10.0, 1105.0).expect("hit").paragraph, 55);
    }

    #[test]
    fn hit_test_handles_break_only_line() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "\n");
        manager.record_line(
            0,
            LineLayout {
                column_index: 0,
                top: 0.0,
                absolute_top: 0.0,
                height: 20.0,
                baseline: 15.0,
                start_x: 10.0,
                cursor_end_x: 10.0,
                allowed_trailing_overflow_width: 0.0,
                content_top: 0.0,
                absolute_content_top: 0.0,
                content_height: 20.0,
                fragments: Rc::from([]),
                break_range: Some((LayoutOffset::ZERO, LayoutOffset::new(1))),
                tab_leaders: Rc::from([]),
                tab_stops: Rc::from([]),
                vertical: false,
                vertical_reversed: false,
            },
        );

        let before = manager.hit_test(5.0, 10.0).expect("position");
        assert_eq!(before, TextPosition::new(0, 0));

        let after = manager.hit_test(25.0, 10.0).expect("position");
        assert_eq!(after, TextPosition::new(0, 1));
    }

    #[test]
    fn caret_x_for_paragraph_end_stays_inside_mark() {
        let mut line = make_line("abcd", 10.0, 0.0, 0.0);
        let text_end_x = line
            .fragments
            .last()
            .map(|fragment| fragment.x + fragment.width)
            .unwrap_or(line.start_x);
        line.cursor_end_x = text_end_x + 12.0;
        line.break_range = Some((LayoutOffset::new(4), LayoutOffset::new(4)));

        let caret = caret_x_for_line(&line, LayoutOffset::new(4));
        assert!((caret - text_end_x).abs() < f64::EPSILON);
    }

    #[test]
    fn only_a_caret_among_closing_marks_is_kept_within_the_fragment() {
        let caret = |glyphs: &[(usize, usize, f64)], offset| {
            let mut x = 12.0;
            let boxes = glyphs.iter().map(|&(start, end, width)| {
                x += width;
                GlyphBox {
                    start: LayoutOffset::new(start),
                    end: LayoutOffset::new(end),
                    x: x - width,
                    width,
                }
            });
            let mut line = make_line("abc", 10.0, 0.0, 0.0);
            line.cursor_end_x = 100.0;
            line.fragments = vec![FragmentLayout {
                baseline_shift_px: 0.0,
                start: LayoutOffset::ZERO,
                end: LayoutOffset::new(3),
                x: 10.0,
                width: 20.0,
                glyphs: boxes.collect(),
            }]
            .into();
            caret_x_for_line(&line, LayoutOffset::new(offset))
        };
        // The fragment is from 10 to 30. Two marks on a letter, as two glyphs
        // and as one.
        assert_eq!(caret(&[(0, 1, 9.0), (1, 2, 0.0), (2, 3, 0.0)], 2), 30.0);
        assert_eq!(caret(&[(0, 1, 9.0), (1, 3, 0.0)], 2), 30.0);
        // Letters that begin 12 into it, as behind a right tab.
        let letters = [(0, 1, 9.0), (1, 2, 9.0), (2, 3, 9.0)];
        assert_eq!(caret(&letters, 1), 31.0);
        assert_eq!(caret(&letters, 2), 40.0);
        assert_eq!(caret(&[(0, 1, 9.0), (1, 2, 9.0), (2, 3, 0.0)], 2), 40.0);
    }

    #[test]
    fn caret_x_after_text_following_zero_length_inline_object_uses_document_offsets() {
        let fragment = FragmentLayout {
            baseline_shift_px: 0.0,
            start: LayoutOffset::ZERO,
            end: LayoutOffset::new(10),
            x: 10.0,
            width: 200.0,
            glyphs: vec![
                GlyphBox {
                    start: LayoutOffset::ZERO,
                    end: LayoutOffset::new(5),
                    x: 0.0,
                    width: 50.0,
                },
                GlyphBox {
                    start: LayoutOffset::new(5),
                    end: LayoutOffset::new(6),
                    x: 50.0,
                    width: 10.0,
                },
                GlyphBox {
                    start: LayoutOffset::new(6),
                    end: LayoutOffset::new(6),
                    x: 60.0,
                    width: 100.0,
                },
                GlyphBox {
                    start: LayoutOffset::new(6),
                    end: LayoutOffset::new(10),
                    x: 160.0,
                    width: 40.0,
                },
            ]
            .into(),
        };
        let line = LineLayout {
            column_index: 0,
            top: 0.0,
            absolute_top: 0.0,
            height: 120.0,
            baseline: 100.0,
            start_x: 10.0,
            cursor_end_x: 210.0,
            allowed_trailing_overflow_width: 0.0,
            content_top: 0.0,
            absolute_content_top: 0.0,
            content_height: 120.0,
            fragments: vec![fragment].into(),
            break_range: None,
            tab_leaders: Rc::from([]),
            tab_stops: Rc::from([]),
            vertical: false,
            vertical_reversed: false,
        };

        let before_following_text = caret_x_for_line(&line, LayoutOffset::new(6));
        assert!((before_following_text - 170.0).abs() < f64::EPSILON);

        let after_following_text = caret_x_for_line(&line, LayoutOffset::new(10));
        assert!((after_following_text - 210.0).abs() < f64::EPSILON);
    }

    #[test]
    fn caret_x_at_zero_length_inline_object_fragment_uses_object_trailing_edge() {
        let text_fragment = FragmentLayout {
            baseline_shift_px: 0.0,
            start: LayoutOffset::ZERO,
            end: LayoutOffset::new(6),
            x: 10.0,
            width: 60.0,
            glyphs: vec![GlyphBox {
                start: LayoutOffset::ZERO,
                end: LayoutOffset::new(6),
                x: 0.0,
                width: 60.0,
            }]
            .into(),
        };
        let image_fragment = FragmentLayout {
            baseline_shift_px: 0.0,
            start: LayoutOffset::new(6),
            end: LayoutOffset::new(6),
            x: 70.0,
            width: 100.0,
            glyphs: vec![GlyphBox {
                start: LayoutOffset::new(6),
                end: LayoutOffset::new(6),
                x: 0.0,
                width: 100.0,
            }]
            .into(),
        };
        let line = LineLayout {
            column_index: 0,
            top: 0.0,
            absolute_top: 0.0,
            height: 120.0,
            baseline: 100.0,
            start_x: 10.0,
            cursor_end_x: 170.0,
            allowed_trailing_overflow_width: 0.0,
            content_top: 0.0,
            absolute_content_top: 0.0,
            content_height: 120.0,
            fragments: vec![text_fragment, image_fragment].into(),
            break_range: None,
            tab_leaders: Rc::from([]),
            tab_stops: Rc::from([]),
            vertical: false,
            vertical_reversed: false,
        };

        let caret = caret_x_for_line(&line, LayoutOffset::new(6));
        assert!((caret - 170.0).abs() < f64::EPSILON);
    }

    #[test]
    fn caret_x_for_empty_paragraph_break_prefers_inner_position() {
        let line = LineLayout {
            column_index: 0,
            top: 0.0,
            absolute_top: 0.0,
            height: 20.0,
            baseline: 15.0,
            start_x: 32.0,
            cursor_end_x: 48.0,
            allowed_trailing_overflow_width: 0.0,
            content_top: 0.0,
            absolute_content_top: 0.0,
            content_height: 20.0,
            fragments: Rc::from([]),
            break_range: Some((LayoutOffset::ZERO, LayoutOffset::ZERO)),
            tab_leaders: Rc::from([]),
            tab_stops: Rc::from([]),
            vertical: false,
            vertical_reversed: false,
        };

        let caret = caret_x_for_line(&line, LayoutOffset::ZERO);
        assert!((caret - 32.0).abs() < f64::EPSILON);
    }

    #[test]
    fn empty_table_line_keeps_hit_bounds_but_uses_insertion_origin_for_caret() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.ensure_paragraph(0);
        manager.record_line_with_caret_start(
            0,
            LineLayout {
                column_index: 0,
                top: 10.0,
                absolute_top: 10.0,
                height: 20.0,
                baseline: 25.0,
                start_x: 100.0,
                cursor_end_x: 200.0,
                allowed_trailing_overflow_width: 0.0,
                content_top: 10.0,
                absolute_content_top: 10.0,
                content_height: 20.0,
                fragments: Rc::from([]),
                break_range: Some((LayoutOffset::ZERO, LayoutOffset::ZERO)),
                tab_leaders: Rc::from([]),
                tab_stops: Rc::from([]),
                vertical: false,
                vertical_reversed: false,
            },
            112.0,
        );
        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 0))));

        let caret = manager.caret_metrics().expect("caret metrics");
        assert!((caret.x - 112.0).abs() < f64::EPSILON);
        assert_eq!(manager.hit_test(101.0, 20.0), Some(TextPosition::new(0, 0)));
    }

    #[test]
    fn caret_metrics_for_paragraph_end_uses_inner_position() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "hello");

        let mut line = make_line("hello", 8.0, 0.0, 0.0);
        let text_end = line
            .fragments
            .last()
            .map(|fragment| fragment.x + fragment.width)
            .unwrap_or(8.0);
        line.cursor_end_x = text_end + 10.0;
        line.break_range = Some((
            LayoutOffset::new("hello".len()),
            LayoutOffset::new("hello".len()),
        ));
        manager.record_line(0, line);

        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(
            0,
            "hello".len(),
        ))));

        let metrics = manager.caret_metrics().expect("caret metrics");
        assert!(
            (metrics.x - text_end).abs() < f64::EPSILON,
            "expected caret at {text_end}, got {}",
            metrics.x
        );
    }

    #[test]
    fn a_caret_on_a_soft_wrap_is_drawn_on_the_line_its_affinity_names() {
        // "abc" wraps onto "def": offset 3 ends the first line and starts
        // the second.
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcdef");
        manager.record_line(0, make_line_with_offset(0, "abc", 0.0, 0.0, 0.0));
        manager.record_line(0, make_line_with_offset(3, "def", 0.0, 20.0, 20.0));
        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 3))));

        // Upstream: the end of the first line.
        manager.set_caret_affinity(CaretAffinity::Upstream);
        let upstream = manager.caret_metrics().expect("caret");
        assert_eq!((upstream.x, upstream.absolute_top), (30.0, 0.0));
        // Downstream, the default: the start of the second.
        manager.set_caret_affinity(CaretAffinity::Downstream);
        let downstream = manager.caret_metrics().expect("caret");
        assert_eq!((downstream.x, downstream.absolute_top), (0.0, 20.0));
        // Away from a wrap, affinity changes nothing.
        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 1))));
        assert_eq!(manager.caret_metrics().expect("caret").absolute_top, 0.0);
        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 6))));
        assert_eq!(manager.caret_metrics().expect("caret").absolute_top, 20.0);
    }

    #[test]
    fn a_hard_break_is_not_a_soft_wrap() {
        // "abc", a line break (offset 3..4), then "def" from offset 4.
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abc\ndef");
        let mut first = make_line_with_offset(0, "abc", 0.0, 0.0, 0.0);
        first.break_range = Some((LayoutOffset::new(3), LayoutOffset::new(4)));
        manager.record_line(0, first);
        manager.record_line(0, make_line_with_offset(4, "def", 0.0, 20.0, 20.0));
        manager.set_caret_affinity(CaretAffinity::Downstream);
        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 3))));
        assert_eq!(manager.caret_metrics().expect("caret").absolute_top, 0.0);
    }

    #[test]
    fn visual_end_x_prefers_fragment_extent_over_cursor_end_x() {
        let mut line = make_line("hello", 8.0, 0.0, 0.0);
        let text_end = line
            .fragments
            .last()
            .map(|fragment| fragment.x + fragment.width)
            .unwrap_or(8.0);
        line.cursor_end_x = text_end - 3.0;

        assert!((line.visual_end_x() - text_end).abs() < f64::EPSILON);
    }

    #[test]
    fn vertical_visual_end_x_keeps_column_bounds_without_y_advances() {
        let mut line = make_line("H", 8.0, 0.0, 0.0);
        line.vertical = true;
        line.cursor_end_x = 26.0;
        let fragment = &mut Rc::make_mut(&mut line.fragments)[0];
        fragment.x = 20.0;
        fragment.width = 48.0;
        for reversed in [false, true] {
            line.vertical_reversed = reversed;
            assert_eq!(line.cursor_width(), 18.0);
            assert_eq!(line.visual_end_x(), 26.0);
        }
    }

    #[test]
    fn caret_metrics_prefers_blank_break_line() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abc\n\n");

        manager.record_line(
            0,
            LineLayout {
                column_index: 0,
                top: 0.0,
                absolute_top: 0.0,
                height: 20.0,
                baseline: 20.0,
                start_x: 10.0,
                cursor_end_x: 40.0,
                allowed_trailing_overflow_width: 0.0,
                content_top: 0.0,
                absolute_content_top: 0.0,
                content_height: 20.0,
                fragments: vec![FragmentLayout {
                    baseline_shift_px: 0.0,
                    start: LayoutOffset::ZERO,
                    end: LayoutOffset::new(3),
                    x: 10.0,
                    width: 30.0,
                    glyphs: vec![
                        GlyphBox {
                            start: LayoutOffset::ZERO,
                            end: LayoutOffset::new(1),
                            x: 0.0,
                            width: 10.0,
                        },
                        GlyphBox {
                            start: LayoutOffset::new(1),
                            end: LayoutOffset::new(2),
                            x: 10.0,
                            width: 10.0,
                        },
                        GlyphBox {
                            start: LayoutOffset::new(2),
                            end: LayoutOffset::new(3),
                            x: 20.0,
                            width: 10.0,
                        },
                    ]
                    .into(),
                }]
                .into(),
                break_range: Some((LayoutOffset::new(3), LayoutOffset::new(4))),
                tab_leaders: Rc::from([]),
                tab_stops: Rc::from([]),
                vertical: false,
                vertical_reversed: false,
            },
        );

        manager.record_line(
            0,
            LineLayout {
                column_index: 0,
                top: 20.0,
                absolute_top: 20.0,
                height: 20.0,
                baseline: 40.0,
                start_x: 10.0,
                cursor_end_x: 10.0 + SOFT_BREAK_MIN_HIT_WIDTH,
                allowed_trailing_overflow_width: 0.0,
                content_top: 20.0,
                absolute_content_top: 20.0,
                content_height: 20.0,
                fragments: Rc::from([]),
                break_range: Some((LayoutOffset::new(4), LayoutOffset::new(5))),
                tab_leaders: Rc::from([]),
                tab_stops: Rc::from([]),
                vertical: false,
                vertical_reversed: false,
            },
        );

        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 4))));

        let metrics = manager.caret_metrics().expect("caret metrics");
        assert!(
            (metrics.absolute_top - 20.0).abs() < f64::EPSILON,
            "expected caret on blank line, got absolute_top={} (expected 20.0)",
            metrics.absolute_top
        );
    }

    #[test]
    fn caret_metrics_prefers_deep_blank_break_line() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "hello\n\n\n");

        manager.record_line(
            0,
            LineLayout {
                column_index: 0,
                top: 0.0,
                absolute_top: 0.0,
                height: 16.0,
                baseline: 16.0,
                start_x: 10.0,
                cursor_end_x: 50.0,
                allowed_trailing_overflow_width: 0.0,
                content_top: 0.0,
                absolute_content_top: 0.0,
                content_height: 16.0,
                fragments: vec![FragmentLayout {
                    baseline_shift_px: 0.0,
                    start: LayoutOffset::ZERO,
                    end: LayoutOffset::new(5),
                    x: 10.0,
                    width: 40.0,
                    glyphs: Rc::from([]),
                }]
                .into(),
                break_range: Some((LayoutOffset::new(5), LayoutOffset::new(6))),
                tab_leaders: Rc::from([]),
                tab_stops: Rc::from([]),
                vertical: false,
                vertical_reversed: false,
            },
        );

        manager.record_line(
            0,
            LineLayout {
                column_index: 0,
                top: 16.0,
                absolute_top: 16.0,
                height: 16.0,
                baseline: 32.0,
                start_x: 10.0,
                cursor_end_x: 10.0 + SOFT_BREAK_MIN_HIT_WIDTH,
                allowed_trailing_overflow_width: 0.0,
                content_top: 16.0,
                absolute_content_top: 16.0,
                content_height: 16.0,
                fragments: Rc::from([]),
                break_range: Some((LayoutOffset::new(6), LayoutOffset::new(7))),
                tab_leaders: Rc::from([]),
                tab_stops: Rc::from([]),
                vertical: false,
                vertical_reversed: false,
            },
        );

        manager.record_line(
            0,
            LineLayout {
                column_index: 0,
                top: 32.0,
                absolute_top: 32.0,
                height: 16.0,
                baseline: 48.0,
                start_x: 10.0,
                cursor_end_x: 10.0 + SOFT_BREAK_MIN_HIT_WIDTH,
                allowed_trailing_overflow_width: 0.0,
                content_top: 32.0,
                absolute_content_top: 32.0,
                content_height: 16.0,
                fragments: Rc::from([]),
                break_range: Some((LayoutOffset::new(7), LayoutOffset::new(8))),
                tab_leaders: Rc::from([]),
                tab_stops: Rc::from([]),
                vertical: false,
                vertical_reversed: false,
            },
        );

        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 7))));

        let metrics = manager.caret_metrics().expect("caret metrics");
        assert!(
            (metrics.absolute_top - 32.0).abs() < f64::EPSILON,
            "expected caret on deepest blank line, got absolute_top={} (expected 32.0)",
            metrics.absolute_top
        );
    }

    #[test]
    fn caret_metrics_use_content_box_for_visual_alignment() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abc");

        manager.record_line(
            0,
            LineLayout {
                column_index: 0,
                top: 96.0,
                absolute_top: 4096.0,
                height: 22.0,
                baseline: 112.0,
                start_x: 24.0,
                cursor_end_x: 54.0,
                allowed_trailing_overflow_width: 0.0,
                content_top: 101.0,
                absolute_content_top: 4101.0,
                content_height: 14.0,
                fragments: vec![FragmentLayout {
                    baseline_shift_px: 0.0,
                    start: LayoutOffset::ZERO,
                    end: LayoutOffset::new(3),
                    x: 24.0,
                    width: 30.0,
                    glyphs: Rc::from([]),
                }]
                .into(),
                break_range: None,
                tab_leaders: Rc::from([]),
                tab_stops: Rc::from([]),
                vertical: false,
                vertical_reversed: false,
            },
        );

        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 1))));

        let metrics = manager.caret_metrics().expect("caret metrics");
        assert!(
            (metrics.top - 101.0).abs() < f64::EPSILON,
            "expected caret top to match content_top, got {}",
            metrics.top
        );
        assert!(
            (metrics.absolute_top - 4101.0).abs() < f64::EPSILON,
            "expected caret absolute_top to match absolute_content_top, got {}",
            metrics.absolute_top
        );
        assert!(
            (metrics.height - 14.0).abs() < f64::EPSILON,
            "expected caret height to match content_height, got {}",
            metrics.height
        );
    }

    #[test]
    fn caret_and_hit_test_respect_tab_stop_layout() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "Hello\tWorld");

        let line = LineLayout {
            column_index: 0,
            top: 0.0,
            absolute_top: 0.0,
            height: 20.0,
            baseline: 15.0,
            start_x: 10.0,
            cursor_end_x: 220.0,
            allowed_trailing_overflow_width: 0.0,
            content_top: 0.0,
            absolute_content_top: 0.0,
            content_height: 20.0,
            fragments: vec![
                FragmentLayout {
                    baseline_shift_px: 0.0,
                    start: LayoutOffset::ZERO,
                    end: LayoutOffset::new(5),
                    x: 10.0,
                    width: 50.0,
                    glyphs: Rc::from([]),
                },
                FragmentLayout {
                    baseline_shift_px: 0.0,
                    start: LayoutOffset::new(6),
                    end: LayoutOffset::new(11),
                    x: 160.0,
                    width: 60.0,
                    glyphs: Rc::from([]),
                },
            ]
            .into(),
            break_range: None,
            tab_leaders: Rc::from([]),
            tab_stops: vec![TabStopLayout {
                start_offset: LayoutOffset::new(5),
                end_offset: LayoutOffset::new(6),
                start_x: 60.0,
                end_x: 150.0,
            }]
            .into(),
            vertical: false,
            vertical_reversed: false,
        };
        manager.record_line(0, line.clone());
        assert_eq!(
            manager.paragraphs[0].lines[0].tab_stops.len(),
            1,
            "tab stop should be recorded"
        );

        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 5))));
        let metrics = manager.caret_metrics().expect("caret metrics");
        assert!(
            (metrics.x - 60.0).abs() < f64::EPSILON,
            "caret should align with tab stop"
        );

        let tab_click = manager.hit_test(80.0, 10.0).expect("tab hit");
        assert_eq!(
            tab_click,
            TextPosition::new(0, 5),
            "click within tab gap should map to tab offset"
        );
    }

    #[test]
    fn move_across_paragraph_boundaries() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abc");
        manager.record_line(0, make_line("abc", 0.0, 0.0, 0.0));
        manager.append_paragraph_text(1, "de");
        manager.record_line(1, make_line("de", 0.0, 0.0, 2000.0));

        let right = manager.move_right(TextPosition::new(0, "abc".len()));
        assert_eq!(right, TextPosition::new(1, 0));

        let left = manager.move_left(TextPosition::new(1, 0));
        assert_eq!(left, TextPosition::new(0, "abc".len()));
    }

    #[test]
    fn move_across_empty_paragraphs_one_at_a_time() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        for index in 0..3 {
            manager.append_paragraph_text(index, "");
            manager.record_line(index, make_line("", 0.0, 0.0, index as f64 * 1000.0));
        }

        assert_eq!(
            manager.move_left(TextPosition::new(2, 0)),
            TextPosition::new(1, 0)
        );
        assert_eq!(
            manager.move_left(TextPosition::new(1, 0)),
            TextPosition::new(0, 0)
        );
        assert_eq!(
            manager.move_right(TextPosition::new(0, 0)),
            TextPosition::new(1, 0)
        );
        assert_eq!(
            manager.move_right(TextPosition::new(1, 0)),
            TextPosition::new(2, 0)
        );

        manager.set_paragraph_selectable(1, false);
        assert_eq!(
            manager.move_left(TextPosition::new(2, 0)),
            TextPosition::new(0, 0)
        );
        assert_eq!(
            manager.move_right(TextPosition::new(0, 0)),
            TextPosition::new(2, 0)
        );
    }

    #[test]
    fn selection_text_spans_multiple_paragraphs() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcd");
        manager.record_line(0, make_line("abcd", 0.0, 0.0, 0.0));
        manager.append_paragraph_text(1, "ef");
        manager.record_line(1, make_line("ef", 0.0, 0.0, 1000.0));

        manager.set_selection(Some(SelectionRange::new(
            TextPosition::new(0, "ab".len()),
            TextPosition::new(1, "e".len()),
        )));

        assert_eq!(manager.selection_text().as_deref(), Some("cd\ne"));
    }

    #[test]
    fn vertical_move_preserves_column_within_paragraph() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcdef");
        manager.record_line(0, make_line_with_offset(0, "abc", 0.0, 0.0, 0.0));
        manager.record_line(0, make_line_with_offset(3, "def", 0.0, 20.0, 20.0));

        let (down_pos, _) = manager.move_down(TextPosition::new(0, 1), None);
        assert_eq!(down_pos, TextPosition::new(0, 4));

        let (up_pos, _) = manager.move_up(down_pos, None);
        assert_eq!(up_pos, TextPosition::new(0, 1));
    }

    #[test]
    fn vertical_move_crosses_paragraphs() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abc");
        manager.record_line(0, make_line_with_offset(0, "abc", 0.0, 0.0, 0.0));
        manager.append_paragraph_text(1, "d");
        manager.record_line(1, make_line_with_offset(0, "d", 0.0, 20.0, 200.0));

        let goal_x = manager
            .caret_x_for_position(TextPosition::new(0, "abc".len()))
            .unwrap();

        let (down_pos, _) = manager.move_down(TextPosition::new(0, "abc".len()), Some(goal_x));
        assert_eq!(down_pos, TextPosition::new(1, "d".len()));

        let (up_pos, _) = manager.move_up(down_pos, Some(goal_x));
        assert_eq!(up_pos, TextPosition::new(0, "abc".len()));
    }

    #[test]
    fn vertical_move_clamps_to_line_end_when_goal_exceeds_width() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcdef");
        manager.record_line(0, make_line_with_offset(0, "abc", 0.0, 0.0, 0.0));
        manager.record_line(0, make_line_with_offset(3, "def", 0.0, 20.0, 20.0));

        let goal_x = 120.0;
        let (down_pos, actual_x) = manager.move_down(TextPosition::new(0, 2), Some(goal_x));
        assert_eq!(down_pos, TextPosition::new(0, "abcdef".len()));
        assert!(
            (actual_x - 30.0).abs() < f64::EPSILON,
            "expected caret at line end, got {actual_x}"
        );
    }

    #[test]
    fn word_movement_and_double_click_ranges_follow_word() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "alpha  beta, gamma");
        manager.record_line(0, make_line("alpha  beta, gamma", 0.0, 0.0, 0.0));
        manager.append_paragraph_text(1, "日本語のテキスト");
        manager.record_line(1, make_line("日本語のテキスト", 0.0, 20.0, 20.0));

        let text = "alpha  beta, gamma";
        // Ctrl+Left from inside "gamma" goes to its start, then to "beta".
        let gamma = text.find("gamma").unwrap();
        assert_eq!(
            manager.move_word_left(TextPosition::new(0, gamma + 2)),
            TextPosition::new(0, gamma)
        );
        // Punctuation is a word of its own for the caret, as in Word.
        let comma = text.find(',').unwrap();
        assert_eq!(
            manager.move_word_left(TextPosition::new(0, gamma)),
            TextPosition::new(0, comma)
        );
        assert_eq!(
            manager.move_word_left(TextPosition::new(0, comma)),
            TextPosition::new(0, text.find("beta").unwrap())
        );
        // Ctrl+Right skips the trailing spaces to the next word start.
        assert_eq!(
            manager.move_word_right(TextPosition::new(0, 1)),
            TextPosition::new(0, text.find("beta").unwrap())
        );
        assert_eq!(
            manager.move_word_right(TextPosition::new(0, gamma + 1)),
            TextPosition::new(0, text.len())
        );
        // Across paragraphs the word steps fall back to the character steps.
        assert_eq!(
            manager.move_word_right(TextPosition::new(0, text.len())),
            TextPosition::new(1, 0)
        );
        assert_eq!(
            manager.move_word_left(TextPosition::new(1, 0)),
            TextPosition::new(0, text.len())
        );
        // Double-click on "alpha" takes the spaces after it.
        assert_eq!(
            manager.word_range_at(TextPosition::new(0, 2)),
            Some((0, text.find("beta").unwrap()))
        );
        // A comma is a word of its own; on whitespace the spaces are selected.
        assert_eq!(
            manager.word_range_at(TextPosition::new(0, comma)),
            Some((comma, comma + 2))
        );
        // Word groups contiguous ideographs and kana for caret movement and
        // double-click selection.
        let kanji = "日本語のテキスト";
        assert_eq!(
            manager.move_word_right(TextPosition::new(1, 0)),
            TextPosition::new(1, "日本語".len())
        );
        assert_eq!(
            manager.word_range_at(TextPosition::new(1, "日本".len())),
            Some((0, "日本語".len()))
        );
        assert_eq!(
            manager.word_range_at(TextPosition::new(1, "日本語のテ".len())),
            Some(("日本語".len(), kanji.len()))
        );
    }

    fn visual_source_line(parts: &[(usize, &str)], top: f64) -> LineLayout {
        let mut line = make_line("", 0.0, top, top);
        let mut fragments = Vec::new();
        let mut x = 0.0;
        for &(offset, text) in parts {
            let mut part = make_line_with_offset(offset, text, x, top, top);
            let fragment = Rc::make_mut(&mut part.fragments)[0].clone();
            x += fragment.width;
            fragments.push(fragment);
        }
        line.fragments = fragments.into();
        line.cursor_end_x = x;
        line
    }

    #[test]
    fn visual_rtl_source_bounds_drive_home_end_and_caret_line_affinity() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "אבגדאבגד");
        let first = visual_source_line(&[(6, "ד"), (4, "ג"), (2, "ב"), (0, "א")], 0.0);
        let second = visual_source_line(&[(14, "ד"), (12, "ג"), (10, "ב"), (8, "א")], 20.0);
        manager.record_line(0, first);
        manager.record_line(0, second);
        assert_eq!(
            manager.move_line_start(TextPosition::new(0, 4)),
            TextPosition::new(0, 0)
        );
        assert_eq!(
            manager.move_line_end(TextPosition::new(0, 4)),
            TextPosition::new(0, 8)
        );
        assert_eq!(
            manager.move_line_start(TextPosition::new(0, 12)),
            TextPosition::new(0, 8)
        );
        assert_eq!(
            manager.move_line_end(TextPosition::new(0, 12)),
            TextPosition::new(0, 16)
        );
        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 8))));
        for (affinity, top) in [
            (CaretAffinity::Upstream, 0.0),
            (CaretAffinity::Downstream, 20.0),
        ] {
            manager.set_caret_affinity(affinity);
            assert_eq!(manager.caret_metrics().unwrap().top, top, "{affinity:?}");
        }
        manager.set_selection(Some(SelectionRange {
            anchor: TextPosition::new(0, 0),
            focus: TextPosition::new(0, 8),
        }));
        let selected = manager.selected_lines();
        assert_eq!(selected.len(), 1);
        assert_eq!((selected[0].start, selected[0].end), (0, 8));
        manager.continue_paragraph_registration(0, "אבגדאבגד", LayoutOffset::new(12));
        assert_eq!(
            manager.paragraphs()[0].lines.len(),
            2,
            "registration uses logical starts"
        );
    }

    #[test]
    fn mixed_visual_source_bounds_cover_interior_extrema() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "אבגדabהו");
        let line = visual_source_line(
            &[
                (6, "ד"),
                (4, "ג"),
                (2, "ב"),
                (0, "א"),
                (8, "a"),
                (9, "b"),
                (12, "ו"),
                (10, "ה"),
            ],
            0.0,
        );
        manager.record_line(0, line);
        assert_eq!(
            manager.move_line_start(TextPosition::new(0, 9)),
            TextPosition::new(0, 0)
        );
        manager.set_selection(Some(SelectionRange {
            anchor: TextPosition::new(0, 0),
            focus: TextPosition::new(0, 14),
        }));
        let selected = manager.selected_lines();
        assert_eq!((selected[0].start, selected[0].end), (0, 14));
    }

    #[test]
    fn home_and_end_move_within_the_caret_line_and_ctrl_variants_to_the_document_ends() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcdef");
        manager.record_line(0, make_line_with_offset(0, "abc", 0.0, 0.0, 0.0));
        manager.record_line(0, make_line_with_offset(3, "def", 0.0, 20.0, 20.0));
        manager.append_paragraph_text(1, "gh");
        manager.record_line(1, make_line_with_offset(0, "gh", 0.0, 40.0, 40.0));

        // Home on the second wrapped line goes to that line's first offset.
        let (home, _) = manager.navigate(
            Some(SelectionRange::collapsed(TextPosition::new(0, 5))),
            CaretMovement::LineStart,
            false,
            None,
        );
        assert_eq!(home.focus, TextPosition::new(0, 3));
        // End on the first wrapped line stops at the wrap point.
        let (end, _) = manager.navigate(
            Some(SelectionRange::collapsed(TextPosition::new(0, 1))),
            CaretMovement::LineEnd,
            true,
            None,
        );
        assert_eq!(end.anchor, TextPosition::new(0, 1));
        assert_eq!(end.focus, TextPosition::new(0, 3));
        // End on the last line goes to the paragraph's end of text.
        let (last_end, _) = manager.navigate(
            Some(SelectionRange::collapsed(TextPosition::new(0, 4))),
            CaretMovement::LineEnd,
            false,
            None,
        );
        assert_eq!(last_end.focus, TextPosition::new(0, 6));
        // Ctrl+Home / Ctrl+End reach the document's ends.
        let (doc_start, _) = manager.navigate(
            Some(SelectionRange::collapsed(TextPosition::new(1, 1))),
            CaretMovement::DocumentStart,
            false,
            None,
        );
        assert_eq!(doc_start.focus, TextPosition::new(0, 0));
        let (doc_end, _) = manager.navigate(
            Some(SelectionRange::collapsed(TextPosition::new(0, 0))),
            CaretMovement::DocumentEnd,
            false,
            None,
        );
        assert_eq!(doc_end.focus, TextPosition::new(1, 2));
    }

    #[test]
    fn navigate_paragraph_start_collapses_focus_to_offset_zero() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcd");
        manager.record_line(0, make_line("abcd", 0.0, 0.0, 0.0));

        let collapsed = SelectionRange::collapsed(TextPosition::new(0, 3));
        let (selection, goal) =
            manager.navigate(Some(collapsed), CaretMovement::ParagraphStart, false, None);
        assert_eq!(selection.anchor, TextPosition::new(0, 0));
        assert_eq!(selection.focus, TextPosition::new(0, 0));
        assert!(goal.is_none());
    }

    fn three_paragraph_manager() -> SelectionManager {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        for (index, text) in ["ab", "cde", "fg"].into_iter().enumerate() {
            manager.append_paragraph_text(index, text);
            manager.record_line(index, make_line(text, 0.0, index as f64 * 20.0, 0.0));
        }
        manager
    }

    /// Word for Mac's Cmd+Up: to the start of the current paragraph, or of
    /// the previous one when the caret already sits at a paragraph start.
    #[test]
    fn navigate_previous_paragraph_matches_word_for_mac() {
        let mut manager = three_paragraph_manager();
        let mut step = |from: TextPosition| {
            manager
                .navigate(
                    Some(SelectionRange::collapsed(from)),
                    CaretMovement::ParagraphPrevious,
                    false,
                    None,
                )
                .0
                .focus
        };
        assert_eq!(step(TextPosition::new(1, 2)), TextPosition::new(1, 0));
        assert_eq!(step(TextPosition::new(1, 0)), TextPosition::new(0, 0));
        assert_eq!(step(TextPosition::new(0, 0)), TextPosition::new(0, 0));
    }

    /// Word for Mac's Cmd+Down: to the start of the next paragraph; the last
    /// paragraph goes to its end.
    #[test]
    fn navigate_next_paragraph_matches_word_for_mac() {
        let mut manager = three_paragraph_manager();
        let (selection, _) = manager.navigate(
            Some(SelectionRange::collapsed(TextPosition::new(0, 1))),
            CaretMovement::ParagraphNext,
            true,
            None,
        );
        assert_eq!(selection.anchor, TextPosition::new(0, 1));
        assert_eq!(selection.focus, TextPosition::new(1, 0));
        let (last, _) = manager.navigate(
            Some(SelectionRange::collapsed(TextPosition::new(2, 0))),
            CaretMovement::ParagraphNext,
            false,
            None,
        );
        assert_eq!(last.focus, TextPosition::new(2, 2));
    }

    #[test]
    fn navigate_paragraph_end_extends_selection_to_text_length() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcd");
        manager.record_line(0, make_line("abcd", 0.0, 0.0, 0.0));

        let collapsed = SelectionRange::collapsed(TextPosition::new(0, 1));
        let (selection, _) =
            manager.navigate(Some(collapsed), CaretMovement::ParagraphEnd, true, None);
        assert_eq!(selection.anchor, TextPosition::new(0, 1));
        assert_eq!(selection.focus, TextPosition::new(0, "abcd".len()));
    }

    #[test]
    fn navigate_extends_selection_right() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcd");
        manager.record_line(0, make_line("abcd", 0.0, 0.0, 0.0));

        let collapsed = SelectionRange::collapsed(TextPosition::new(0, 1));
        let (selection, goal) = manager.navigate(Some(collapsed), CaretMovement::Right, true, None);
        assert_eq!(selection.anchor, TextPosition::new(0, 1));
        assert_eq!(selection.focus, TextPosition::new(0, 2));
        assert!(goal.is_none());
    }

    #[test]
    fn navigate_extends_selection_right_multiple_steps() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcd");
        manager.record_line(0, make_line("abcd", 0.0, 0.0, 0.0));

        let mut range = Some(SelectionRange::collapsed(TextPosition::new(0, 0)));

        let (first, _) = manager.navigate(range, CaretMovement::Right, true, None);
        assert_eq!(first.anchor, TextPosition::new(0, 0));
        assert_eq!(first.focus, TextPosition::new(0, 1));

        range = Some(first);
        let (second, _) = manager.navigate(range, CaretMovement::Right, true, None);
        assert_eq!(second.anchor, TextPosition::new(0, 0));
        assert_eq!(second.focus, TextPosition::new(0, 2));
    }

    #[test]
    fn navigate_extends_selection_left_multiple_steps() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcd");
        manager.record_line(0, make_line("abcd", 0.0, 0.0, 0.0));

        let mut range = Some(SelectionRange::collapsed(TextPosition::new(
            0,
            "abcd".len(),
        )));

        let (first, _) = manager.navigate(range, CaretMovement::Left, true, None);
        assert_eq!(first.anchor, TextPosition::new(0, "abcd".len()));
        assert_eq!(first.focus, TextPosition::new(0, "abc".len()));

        range = Some(first);
        let (second, _) = manager.navigate(range, CaretMovement::Left, true, None);
        assert_eq!(second.anchor, TextPosition::new(0, "abcd".len()));
        assert_eq!(second.focus, TextPosition::new(0, "ab".len()));
    }

    #[test]
    fn navigate_extends_selection_respects_grapheme_clusters() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        let text = "a😊b";
        manager.append_paragraph_text(0, text);
        manager.record_line(0, make_line(text, 0.0, 0.0, 0.0));

        let mut range = Some(SelectionRange::collapsed(TextPosition::new(0, 0)));

        let (first, _) = manager.navigate(range, CaretMovement::Right, true, None);
        assert_eq!(first.anchor, TextPosition::new(0, 0));
        assert_eq!(first.focus, TextPosition::new(0, "a".len()));

        range = Some(first);
        let (second, _) = manager.navigate(range, CaretMovement::Right, true, None);
        assert_eq!(second.anchor, TextPosition::new(0, 0));
        assert_eq!(second.focus, TextPosition::new(0, "a😊".len()));
    }

    #[test]
    fn navigate_extends_selection_left_and_shrinks() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcd");
        manager.record_line(0, make_line("abcd", 0.0, 0.0, 0.0));

        let range = SelectionRange::new(TextPosition::new(0, 1), TextPosition::new(0, 3));
        let (selection, goal) = manager.navigate(Some(range), CaretMovement::Left, true, None);
        assert_eq!(selection.anchor, TextPosition::new(0, 1));
        assert_eq!(selection.focus, TextPosition::new(0, 2));
        assert!(goal.is_none());
    }

    #[test]
    fn navigate_horizontal_without_extend_collapses_to_selection_edge() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcd");
        manager.record_line(0, make_line("abcd", 0.0, 0.0, 0.0));

        for range in [
            SelectionRange::new(TextPosition::new(0, 1), TextPosition::new(0, 3)),
            SelectionRange::new(TextPosition::new(0, 3), TextPosition::new(0, 1)),
        ] {
            let (left, left_goal) = manager.navigate(Some(range), CaretMovement::Left, false, None);
            assert_eq!(left, SelectionRange::collapsed(TextPosition::new(0, 1)));
            assert!(left_goal.is_none());

            let (right, right_goal) =
                manager.navigate(Some(range), CaretMovement::Right, false, None);
            assert_eq!(right, SelectionRange::collapsed(TextPosition::new(0, 3)));
            assert!(right_goal.is_none());
        }
    }

    #[test]
    fn navigate_extends_selection_down_across_lines() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcdef");
        manager.record_line(0, make_line_with_offset(0, "abc", 0.0, 0.0, 0.0));
        manager.record_line(0, make_line_with_offset(3, "def", 0.0, 20.0, 20.0));

        let collapsed = SelectionRange::collapsed(TextPosition::new(0, 1));
        let expected_goal = manager
            .caret_x_for_position(TextPosition::new(0, 1))
            .unwrap();
        let (selection, goal) = manager.navigate(Some(collapsed), CaretMovement::Down, true, None);
        assert_eq!(selection.anchor, TextPosition::new(0, 1));
        assert_eq!(selection.focus, TextPosition::new(0, 4));
        match goal {
            Some(value) => assert!(
                (value - expected_goal).abs() < f64::EPSILON,
                "expected goal {expected_goal}, got {value}"
            ),
            None => panic!("expected goal value"),
        }
    }

    #[test]
    fn vertical_navigation_between_table_cells_stays_in_the_same_column() {
        let mut manager = SelectionManager::new();
        manager.begin_render();

        for row in 0..3 {
            for column in 0..3 {
                let paragraph = row * 3 + column;
                let x = column as f64 * 100.0;
                let y = row as f64 * 20.0;
                manager.append_paragraph_text(paragraph, "x");
                manager.record_line(paragraph, make_line("x", x, y, y));
                manager.record_table_cell(CellLayout {
                    text_bounds: None,
                    paragraphs: vec![paragraph],
                    left: x,
                    right: x + 100.0,
                    top: y,
                    bottom: y + 20.0,
                    table_id: 0,
                    row,
                    column,
                    column_span: 1,
                    row_span: 1,
                    order: paragraph,
                });
            }
        }

        let (up, _) = manager.move_up(TextPosition::new(6, 1), None);
        assert_eq!(up, TextPosition::new(3, 1));

        let (down, _) = manager.move_down(TextPosition::new(0, 1), None);
        assert_eq!(down, TextPosition::new(3, 1));
    }

    #[test]
    fn hit_test_prefers_line_with_closest_absolute_top() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "page1");
        manager.record_line(0, make_line("page1", 0.0, 100.0, 100.0));
        manager.append_paragraph_text(1, "page2");
        manager.record_line(1, make_line("page2", 0.0, 100.0, 1500.0));

        let pos = manager.hit_test(10.0, 120.0).unwrap();
        assert_eq!(pos.paragraph, 0);

        let pos_page2 = manager.hit_test(10.0, 1600.0).unwrap();
        assert_eq!(pos_page2.paragraph, 1);
    }

    #[test]
    fn hit_test_prefers_later_paragraph_when_overlap_is_identical() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "same");
        manager.record_line(0, make_line("same", 0.0, 100.0, 100.0));
        manager.append_paragraph_text(1, "same");
        manager.record_line(1, make_line("same", 0.0, 100.0, 100.0));

        let pos = manager.hit_test(10.0, 110.0).unwrap();
        assert_eq!(pos.paragraph, 1);
    }

    #[test]
    fn non_selectable_paragraphs_are_skipped_by_hit_test_and_clamp() {
        let mut manager = SelectionManager::new();
        manager.append_paragraph_text(0, "Body");
        manager.record_line(0, make_line("Body", 0.0, 0.0, 0.0));
        manager.append_paragraph_text(1, "Endnote");
        manager.record_line(1, make_line("Endnote", 0.0, 100.0, 100.0));
        manager.set_paragraph_selectable(1, false);

        let hit = manager.hit_test(5.0, 110.0).expect("hit position");
        assert_eq!(hit.paragraph, 0);

        let clamped = manager.clamp_position(TextPosition::new(1, 4));
        assert_eq!(clamped.paragraph, 0);
    }

    /// Regression: clicking inside any cell of a wide table row (>4 columns
    /// when the document has >10 paragraphs) must focus the paragraph in the
    /// cell that geometrically contains the click — not snap back to one of
    /// the leftmost cells. Previously `find_candidate_paragraphs_for_y` capped
    /// the candidate set at MAX_CANDIDATES=5 *before* checking which
    /// paragraphs actually contained the click Y, so a row of 8 same-Y cells
    /// only ever surfaced the first 4 (after a backward body candidate),
    /// collapsing clicks on cells 5-8 to cell 4. See CLAUDE.md changelog.
    #[test]
    fn hit_test_resolves_each_cell_in_wide_table_row() {
        let mut manager = SelectionManager::new();
        manager.begin_render();

        // Body paragraph just above the table — placed close enough to the
        // first row that the backward-candidate scan picks it up (this is the
        // realistic layout that triggered the regression).
        manager.append_paragraph_text(0, "body");
        manager.record_line(0, make_line("body", 0.0, 0.0, 0.0));

        const ROW_TOP_R0: f64 = 30.0;
        const ROW_TOP_R1: f64 = 60.0;
        const CELL_WIDTH: f64 = 50.0;
        const COLUMNS: usize = 8;

        // Two rows × 8 cells = 16 cell paragraphs (+1 body = 17 total),
        // exceeding the `paragraphs.len() <= 10` shortcut so the bounded-
        // candidate path is exercised.
        for row in 0..2usize {
            let row_top = if row == 0 { ROW_TOP_R0 } else { ROW_TOP_R1 };
            for col in 0..COLUMNS {
                let paragraph_index = 1 + row * COLUMNS + col;
                let cell_x = (col as f64) * CELL_WIDTH;
                manager.ensure_paragraph(paragraph_index);
                manager.record_line(
                    paragraph_index,
                    LineLayout {
                        column_index: 0,
                        top: row_top,
                        absolute_top: row_top,
                        height: 20.0,
                        baseline: row_top + 15.0,
                        start_x: cell_x,
                        cursor_end_x: cell_x + CELL_WIDTH,
                        allowed_trailing_overflow_width: 0.0,
                        content_top: row_top,
                        absolute_content_top: row_top,
                        content_height: 20.0,
                        fragments: Rc::from([]),
                        break_range: Some((LayoutOffset::ZERO, LayoutOffset::ZERO)),
                        tab_leaders: Rc::from([]),
                        tab_stops: Rc::from([]),
                        vertical: false,
                        vertical_reversed: false,
                    },
                );
            }
        }

        for col in 0..COLUMNS {
            let click_x = (col as f64) * CELL_WIDTH + CELL_WIDTH / 2.0;
            let click_y = ROW_TOP_R0 + 10.0;
            let pos = manager
                .hit_test(click_x, click_y)
                .unwrap_or_else(|| panic!("hit_test returned None for col {col}"));
            let expected = 1 + col;
            assert_eq!(
                pos.paragraph, expected,
                "row 0 col {col} click @ x={click_x} expected paragraph {expected}, got {}",
                pos.paragraph
            );
        }

        for col in 0..COLUMNS {
            let click_x = (col as f64) * CELL_WIDTH + CELL_WIDTH / 2.0;
            let click_y = ROW_TOP_R1 + 10.0;
            let pos = manager
                .hit_test(click_x, click_y)
                .unwrap_or_else(|| panic!("hit_test returned None for row 1 col {col}"));
            let expected = 1 + COLUMNS + col;
            assert_eq!(
                pos.paragraph, expected,
                "row 1 col {col} click @ x={click_x} expected paragraph {expected}, got {}",
                pos.paragraph
            );
        }
    }

    /// Tests hit_test on a multi-page document (6 pages) to ensure correct
    /// paragraph detection when clicking on later pages.
    #[test]
    fn hit_test_multipage_document_later_pages() {
        // Simulate a 6-page document with PAGE_HEIGHT = 800.0 and PAGE_GAP = 16.0
        // Each page starts at: 0, 816, 1632, 2448, 3264, 4080
        const PAGE_HEIGHT: f64 = 800.0;
        const PAGE_GAP: f64 = 16.0;

        let mut manager = SelectionManager::new();
        manager.begin_render();

        // Create paragraphs for each page
        for page in 0..6 {
            let paragraph_index = page;
            let text = format!("page{}", page + 1);
            manager.append_paragraph_text(paragraph_index, &text);

            let page_start_y = (page as f64) * (PAGE_HEIGHT + PAGE_GAP);
            // Place line at 100px from top of page
            let absolute_top = page_start_y + 100.0;
            manager.record_line(paragraph_index, make_line(&text, 50.0, 100.0, absolute_top));
        }

        // Click on page 1 (first page)
        let pos_page1 = manager.hit_test(60.0, 110.0).unwrap();
        assert_eq!(pos_page1.paragraph, 0, "Should hit paragraph 0 on page 1");

        // Click on page 4 (index 3), y = 3 * 816 + 110 = 2558
        let page4_y = 3.0 * (PAGE_HEIGHT + PAGE_GAP) + 110.0;
        let pos_page4 = manager.hit_test(60.0, page4_y).unwrap();
        assert_eq!(pos_page4.paragraph, 3, "Should hit paragraph 3 on page 4");

        // Click on page 5 (index 4), y = 4 * 816 + 110 = 3374
        let page5_y = 4.0 * (PAGE_HEIGHT + PAGE_GAP) + 110.0;
        let pos_page5 = manager.hit_test(60.0, page5_y).unwrap();
        assert_eq!(pos_page5.paragraph, 4, "Should hit paragraph 4 on page 5");

        // Click on page 6 (index 5), y = 5 * 816 + 110 = 4190
        let page6_y = 5.0 * (PAGE_HEIGHT + PAGE_GAP) + 110.0;
        let pos_page6 = manager.hit_test(60.0, page6_y).unwrap();
        assert_eq!(pos_page6.paragraph, 5, "Should hit paragraph 5 on page 6");
    }

    /// Tests that hit_test returns correct offset within a line on a later page.
    #[test]
    fn hit_test_returns_correct_offset_on_later_page() {
        const PAGE_HEIGHT: f64 = 800.0;
        const PAGE_GAP: f64 = 16.0;

        let mut manager = SelectionManager::new();
        manager.begin_render();

        // Add paragraph on page 4 (index 3)
        manager.append_paragraph_text(3, "hello");
        let page4_start = 3.0 * (PAGE_HEIGHT + PAGE_GAP);
        let absolute_top = page4_start + 100.0;
        // Line starts at x=50, each glyph is 10px wide
        manager.record_line(3, make_line("hello", 50.0, 100.0, absolute_top));

        // Click at x=50 should give offset 0 (start of 'h')
        let pos_start = manager.hit_test(50.0, absolute_top + 10.0).unwrap();
        assert_eq!(pos_start.paragraph, 3);
        assert_eq!(pos_start.offset, 0);

        // Click at x=75 should give offset 3 (end of 'l' at position 2)
        // With glyph width 10, x=75 is in 3rd glyph (50+20=70 to 50+30=80)
        // Since 75 is at midpoint (25 relative), it returns glyph.end = 3
        let pos_middle = manager.hit_test(75.0, absolute_top + 10.0).unwrap();
        assert_eq!(pos_middle.paragraph, 3);
        assert_eq!(pos_middle.offset, 3); // at midpoint, returns end of glyph

        // Click at x=100 should give offset 5 (end of 'hello')
        let pos_end = manager.hit_test(100.0, absolute_top + 10.0).unwrap();
        assert_eq!(pos_end.paragraph, 3);
        assert_eq!(pos_end.offset, 5);
    }

    #[test]
    fn hit_test_before_page_break_stays_on_clicked_page() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, &format!("Hello{PAGE_BREAK_STR}"));
        let mut line = make_line_with_offset(0, "Hello", 0.0, 0.0, 100.0);
        line.break_range = Some((LayoutOffset::new(5), LayoutOffset::new(6)));
        manager.record_line(0, line);
        let placeholder = LineLayout {
            column_index: 0,
            absolute_top: 1200.0,
            height: 20.0,
            break_range: Some((LayoutOffset::new(6), LayoutOffset::new(6))),
            ..Default::default()
        };
        manager.record_line(0, placeholder);
        assert_eq!(
            manager.hit_test(100.0, 110.0),
            Some(TextPosition::new(0, 5))
        );
        assert_eq!(
            manager.hit_test(100.0, 1210.0),
            Some(TextPosition::new(0, 6))
        );
    }

    /// The paragraph after the break has the next page to itself, so the break
    /// is the last thing on the last line of its paragraph.
    #[test]
    fn a_click_past_a_page_break_that_ends_its_paragraph_is_before_the_break() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, &format!("Hello{PAGE_BREAK_STR}"));
        let mut line = make_line_with_offset(0, "Hello", 0.0, 0.0, 100.0);
        line.break_range = Some((LayoutOffset::new(5), LayoutOffset::new(6)));
        manager.record_line(0, line);
        assert_eq!(
            manager.hit_test(100.0, 110.0),
            Some(TextPosition::new(0, 5))
        );
    }

    #[test]
    fn selected_lines_skip_page_break_placeholder_when_outside_range() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, &format!("Hello{PAGE_BREAK_STR}"));

        let mut line = make_line_with_offset(0, "Hello", 0.0, 0.0, 100.0);
        line.break_range = Some((LayoutOffset::new(5), LayoutOffset::new(6)));
        manager.record_line(0, line);

        let placeholder = LineLayout {
            column_index: 0,
            top: 0.0,
            absolute_top: 1200.0,
            height: 20.0,
            baseline: 20.0,
            start_x: 0.0,
            cursor_end_x: 0.0,
            allowed_trailing_overflow_width: 0.0,
            content_top: 0.0,
            absolute_content_top: 1200.0,
            content_height: 20.0,
            fragments: Rc::from([]),
            break_range: Some((LayoutOffset::new(6), LayoutOffset::new(6))),
            tab_leaders: Rc::from([]),
            tab_stops: Rc::from([]),
            vertical: false,
            vertical_reversed: false,
        };
        manager.record_line(0, placeholder);

        manager.set_selection(Some(SelectionRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(0, 5),
        )));

        let lines = manager.selected_lines();
        assert_eq!(lines.len(), 1);
        assert!((lines[0].absolute_top - 100.0).abs() < f64::EPSILON);
    }

    #[test]
    fn selected_lines_include_page_break_placeholder_when_range_extends_to_end() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, &format!("Hello{PAGE_BREAK_STR}"));

        let mut line = make_line_with_offset(0, "Hello", 0.0, 0.0, 100.0);
        line.break_range = Some((LayoutOffset::new(5), LayoutOffset::new(6)));
        manager.record_line(0, line);

        let placeholder = LineLayout {
            column_index: 0,
            top: 0.0,
            absolute_top: 1200.0,
            height: 20.0,
            baseline: 20.0,
            start_x: 0.0,
            cursor_end_x: 0.0,
            allowed_trailing_overflow_width: 0.0,
            content_top: 0.0,
            absolute_content_top: 1200.0,
            content_height: 20.0,
            fragments: Rc::from([]),
            break_range: Some((LayoutOffset::new(6), LayoutOffset::new(6))),
            tab_leaders: Rc::from([]),
            tab_stops: Rc::from([]),
            vertical: false,
            vertical_reversed: false,
        };
        manager.record_line(0, placeholder);

        manager.set_selection(Some(SelectionRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(0, 6),
        )));

        let lines = manager.selected_lines();
        assert_eq!(lines.len(), 2);
        assert!(
            lines
                .iter()
                .any(|line| (line.absolute_top - 1200.0).abs() < f64::EPSILON),
            "expected placeholder line to be included"
        );
    }

    #[test]
    fn selected_lines_preserve_tab_leader_segments() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "A\tB");

        let mut line = make_line("AB", 0.0, 0.0, 0.0);
        line.start_x = 0.0;
        line.cursor_end_x = 200.0;
        line.tab_leaders = vec![TabLeaderLayout {
            start_x: 40.0,
            end_x: 160.0,
            leader: "dot".to_string(),
        }]
        .into();
        manager.record_line(0, line);

        manager.set_selection(Some(SelectionRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(0, 2),
        )));

        let lines = manager.selected_lines();
        assert_eq!(lines.len(), 1);
        let leaders = &lines[0].tab_leaders;
        assert_eq!(leaders.len(), 1);
        assert!((leaders[0].start_x - 40.0).abs() < f64::EPSILON);
        assert!((leaders[0].end_x - 160.0).abs() < f64::EPSILON);
        assert_eq!(leaders[0].leader, "dot");
    }

    #[test]
    fn selected_lines_report_visual_end_x() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "hello");

        let mut line = make_line("hello", 8.0, 0.0, 0.0);
        let text_end = line
            .fragments
            .last()
            .map(|fragment| fragment.x + fragment.width)
            .unwrap_or(8.0);
        line.cursor_end_x = text_end - 4.0;
        manager.record_line(0, line);

        manager.set_selection(Some(SelectionRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(0, "hello".len()),
        )));

        let lines = manager.selected_lines();
        assert_eq!(lines.len(), 1);
        assert!((lines[0].visual_end_x - text_end).abs() < f64::EPSILON);
        assert!((lines[0].end_x - text_end).abs() < f64::EPSILON);
        assert!((lines[0].cursor_end_x - (text_end - 4.0)).abs() < f64::EPSILON);
    }

    /// A paragraph kept across an incremental pass and then registered again
    /// (cached replay, a re-laid-out table, a footnote drawn at the page end)
    /// is rebuilt rather than appended to.
    #[test]
    fn re_registering_a_preserved_paragraph_replaces_its_text_and_lines() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "Hello");
        manager.record_line(0, make_line("Hello", 8.0, 0.0, 0.0));
        manager.append_paragraph_text(1, "World");
        manager.record_line(1, make_line("World", 8.0, 20.0, 20.0));

        // Edit paragraph 1: paragraph 0 is preserved, then replayed.
        manager.begin_render_incremental(Some(1));
        assert_eq!(manager.preserved_prefix_len(), 1);
        manager.append_paragraph_text_and_lines_with_y_offset(
            0,
            "Hello",
            &[],
            &[make_line("Hello", 8.0, 0.0, 0.0)],
            0.0,
        );
        manager.append_paragraph_text(1, "World!");
        manager.record_line(1, make_line("World!", 8.0, 20.0, 20.0));

        assert_eq!(manager.paragraph_debug_texts(), vec!["Hello", "World!"]);
        assert_eq!(manager.paragraphs[0].lines.len(), 1);
        assert_eq!(manager.paragraphs[1].lines.len(), 1);

        // Within one pass, registration still accumulates (a paragraph split
        // across pages records its lines page by page).
        manager.record_line(0, make_line("Hello", 8.0, 40.0, 40.0));
        assert_eq!(manager.paragraphs[0].lines.len(), 2);

        // A full pass starts every paragraph from scratch.
        manager.begin_render();
        assert_eq!(manager.preserved_prefix_len(), 0);
        manager.append_paragraph_text(0, "Hello");
        assert_eq!(manager.paragraph_debug_texts(), vec!["Hello"]);
    }

    fn manager_with(texts: &[&str]) -> SelectionManager {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        for (index, text) in texts.iter().enumerate() {
            manager.append_paragraph_text(index, text);
        }
        manager
    }

    /// Two suffixes held at once, the second parked while the first's tail
    /// is: whatever order they are restored, detached or discarded in, the
    /// paragraphs end as they do when both are taken, and none is lost.
    #[test]
    fn a_second_park_keeps_the_first_parked_tail() {
        #[derive(Clone, Copy, Debug)]
        enum End {
            Restore,
            Detach,
            Discard,
        }
        let texts = ["a", "b", "c", "d", "e"];
        let ends = [End::Restore, End::Detach, End::Discard];
        for (first_from, second_from) in [(3, 1), (1, 3), (2, 2), (4, 0)] {
            for first in ends {
                for second in ends {
                    for first_ends_first in [false, true] {
                        let run = |park: bool| {
                            let mut manager = manager_with(&texts);
                            let take = |manager: &mut SelectionManager, from| {
                                if park {
                                    manager.park_selection_suffix(from)
                                } else {
                                    manager.take_selection_suffix(from)
                                }
                            };
                            let a = take(&mut manager, first_from);
                            let b = take(&mut manager, second_from);
                            let mut kept = Vec::new();
                            let mut end =
                                |manager: &mut SelectionManager, suffix, from, how| match how {
                                    End::Restore => manager.restore_selection_suffix(from, suffix),
                                    End::Detach => {
                                        let owned = manager.detach_selection_suffix(suffix);
                                        kept.extend(
                                            owned.paragraphs().iter().map(|p| p.text.clone()),
                                        );
                                    }
                                    End::Discard => manager.discard_selection_suffix(suffix),
                                };
                            if first_ends_first {
                                end(&mut manager, a, first_from, first);
                                end(&mut manager, b, second_from, second);
                            } else {
                                end(&mut manager, b, second_from, second);
                                end(&mut manager, a, first_from, first);
                            }
                            (manager.paragraph_debug_texts(), kept)
                        };
                        assert_eq!(
                            run(true),
                            run(false),
                            "{first_from} {second_from} {first:?} {second:?} {first_ends_first}"
                        );
                    }
                }
            }
        }
        // Restored innermost first, both tails come back.
        let mut manager = manager_with(&texts);
        let first = manager.park_selection_suffix(3);
        let second = manager.park_selection_suffix(1);
        manager.restore_selection_suffix(1, second);
        manager.restore_selection_suffix(3, first);
        assert_eq!(manager.paragraph_debug_texts(), texts);
        assert!(!manager.has_parked_selection_suffix());
    }

    #[test]
    fn a_discarded_suffix_cannot_take_a_newly_parked_tail() {
        for detach in [false, true] {
            let mut manager = manager_with(&["first", "discarded"]);
            manager.non_selectable_paragraphs.insert(1);
            let stale = manager.park_selection_suffix(1);
            manager.discard_parked_selection_suffix();
            manager.append_paragraph_text(1, "replacement");
            let current = manager.park_selection_suffix(1);

            let stale = if detach {
                let detached = manager.detach_selection_suffix(stale);
                assert!(detached.paragraphs().is_empty());
                detached
            } else {
                stale
            };
            manager.restore_selection_suffix(1, stale);
            assert!(manager.has_parked_selection_suffix());
            assert!(manager.non_selectable_paragraphs.is_empty());

            manager.restore_selection_suffix(1, current);
            assert_eq!(manager.paragraph_debug_texts(), ["first", "replacement"]);
            assert!(manager.is_paragraph_selectable(1));
        }
    }

    #[test]
    fn stable_edit_suffix_replaces_overlapping_nested_story_layouts() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        for (index, text) in ["before", "unchanged", "tail"].iter().enumerate() {
            manager.append_paragraph_text(index, text);
        }
        manager.record_line_with_caret_start(1, make_line("", 8.0, 20.0, 20.0), 112.0);
        manager.set_paragraph_selectable(2, false);

        let suffix = manager.take_selection_suffix(1);
        manager.begin_render_incremental(Some(0));
        manager.append_paragraph_text(0, "edited");
        manager.record_line_with_caret_start(0, make_line("", 8.0, 10.0, 10.0), 64.0);
        manager.set_paragraph_selectable(0, false);
        // A nested story may register part of the unchanged tail before the
        // body render takes its stable-edit exit.
        manager.append_paragraph_text(1, "partial replay");
        manager.record_line_with_caret_start(1, make_line("", 8.0, 20.0, 20.0), 48.0);
        manager.set_paragraph_selectable(1, false);
        manager.restore_selection_suffix(1, suffix);

        assert_eq!(
            manager.paragraph_debug_texts(),
            vec!["edited", "unchanged", "tail"]
        );
        assert_eq!(manager.along_line((0, 0), LayoutOffset::ZERO), Some(64.0));
        assert_eq!(manager.along_line((1, 0), LayoutOffset::ZERO), Some(112.0));
        assert!(!manager.is_paragraph_selectable(0));
        assert!(manager.is_paragraph_selectable(1));
        assert!(!manager.is_paragraph_selectable(2));
    }

    #[test]
    fn resetting_same_pass_paragraph_registration_replaces_text_and_lines() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "Footnote");
        manager.record_line(0, make_line("Footnote", 8.0, 20.0, 20.0));

        manager.reset_paragraph_registration(0);
        manager.append_paragraph_text(0, "Footnote");
        manager.record_line(0, make_line("Footnote", 8.0, 20.0, 20.0));

        assert_eq!(manager.paragraph_debug_texts(), vec!["Footnote"]);
        assert_eq!(manager.paragraphs[0].lines.len(), 1);
    }

    #[test]
    fn continued_table_paragraph_retains_head_lines_and_replaces_a_revisited_tail() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "abcdef10");
        manager.record_line(0, make_line("abc", 8.0, 0.0, 0.0));
        let mut tail = make_line("def1", 8.0, 100.0, 100.0);
        for fragment in Rc::make_mut(&mut tail.fragments) {
            fragment.start += 3;
            fragment.end += 3;
            for glyph in Rc::make_mut(&mut fragment.glyphs) {
                glyph.start += 3;
                glyph.end += 3;
            }
        }
        for _ in 0..2 {
            manager.continue_paragraph_registration(0, "abcdef1", LayoutOffset::new(3));
            manager.record_line(0, tail.clone());
        }
        assert_eq!(manager.paragraph_debug_texts(), vec!["abcdef1"]);
        assert_eq!(manager.paragraphs[0].lines.len(), 2);
        assert_eq!(manager.hit_test(4.0, 10.0).unwrap().paragraph, 0);
        assert_eq!(manager.hit_test(4.0, 110.0).unwrap().paragraph, 0);
    }

    proptest::proptest! {
        #![proptest_config(proptest::test_runner::Config {
            cases: 96,
            rng_seed: proptest::test_runner::RngSeed::Fixed(20261101),
            ..proptest::test_runner::Config::default()
        })]

        #[test]
        fn moving_cell_registry_preserves_fragments_and_navigation(
            columns in 1usize..7,
            fragments in 1usize..5,
            dirty_from in 0usize..9,
        ) {
            let mut manager = SelectionManager::new();
            manager.begin_render();
            for column in 0..columns {
                manager.append_paragraph_text(column, "cell");
            }
            for fragment in 0..fragments {
                for column in 0..columns {
                    manager.record_table_cell_fragment(CellLayout {
                        paragraphs: vec![column],
                        text_bounds: Some((column as f64 * 100.0 + 7.0, column as f64 * 100.0 + 93.0)),
                        left: column as f64 * 100.0,
                        right: (column + 1) as f64 * 100.0,
                        top: fragment as f64 * 100.0,
                        bottom: fragment as f64 * 100.0 + 80.0,
                        column,
                        column_span: 1,
                        row_span: 1,
                        order: fragment * columns + column,
                        ..CellLayout::default()
                    });
                }
            }
            manager.set_cell_selection(0, columns - 1);
            let reference = manager.clone();
            let allocation = manager.cells.as_ptr();
            let paragraph_allocations: Vec<_> = manager.cells.iter().map(|c| c.paragraphs.as_ptr()).collect();

            let saved = manager.take_cell_registry();
            let map_capacity = saved.paragraph_to_cell.capacity();
            // Guard the allocation cost directly, independently of wall-clock
            // noise: neither the registry nor its paragraph lists are copied.
            proptest::prop_assert_eq!(saved.cells().as_ptr(), allocation);
            proptest::prop_assert_eq!(saved.cells().iter().map(|c| c.paragraphs.as_ptr()).collect::<Vec<_>>(), paragraph_allocations);
            proptest::prop_assert!(manager.cell_layouts().is_empty());
            for paragraph in 0..columns {
                proptest::prop_assert_eq!(manager.cell_id_for_paragraph(paragraph), None);
            }
            manager.begin_render_incremental(Some(dirty_from));
            // The bounded walk can replace a cell before stable convergence.
            manager.record_table_cell(CellLayout {
                paragraphs: vec![0],
                right: 50.0,
                bottom: 20.0,
                column_span: 1,
                row_span: 1,
                ..CellLayout::default()
            });
            manager.restore_cell_registry(saved);
            proptest::prop_assert_eq!(manager.paragraph_to_cell.capacity(), map_capacity);
            proptest::prop_assert_eq!(manager.cells.as_ptr(), allocation);
            proptest::prop_assert_eq!(serde_json::to_value(manager.cell_layouts()).unwrap(), serde_json::to_value(reference.cell_layouts()).unwrap());
            proptest::prop_assert_eq!(manager.selected_cell_ids(), reference.selected_cell_ids());
            for paragraph in 0..columns {
                proptest::prop_assert_eq!(manager.cell_id_for_paragraph(paragraph), reference.cell_id_for_paragraph(paragraph));
                proptest::prop_assert_eq!(manager.next_cell_in_same_table(paragraph), reference.next_cell_in_same_table(paragraph));
                for fragment in 0..fragments {
                    let x = paragraph as f64 * 100.0 + 30.0;
                    let y = fragment as f64 * 100.0 + 30.0;
                    proptest::prop_assert_eq!(manager.cell_at_point(x, y), reference.cell_at_point(x, y));
                    proptest::prop_assert_eq!(manager.cell_text_bounds_for_paragraph(paragraph, y), reference.cell_text_bounds_for_paragraph(paragraph, y));
                }
            }
        }
    }

    #[test]
    fn replayed_cell_prefix_matches_fragment_registration() {
        let mut source = SelectionManager::default();
        for (table_id, paragraphs, top) in [
            (0, vec![0, 1], 10.0),
            (0, vec![0, 1], 30.0),
            (0, vec![2, 7], 50.0),
            (1, vec![3], 70.0),
        ] {
            source.record_table_cell_fragment(CellLayout {
                paragraphs,
                table_id,
                top,
                bottom: top + 15.0,
                right: 10.0,
                ..CellLayout::default()
            });
        }
        let registry = source.take_cell_registry();
        let mut expected = SelectionManager::default();
        for cell in registry.cells() {
            if cell.table_id < 1 && cell.paragraphs.iter().all(|&paragraph| paragraph < 7) {
                expected.record_table_cell_fragment(cell.clone());
            }
        }
        let mut replay = SelectionManager::default();
        replay.replay_cell_prefix(&registry, 1, 7);
        assert_eq!(replay.cells.len(), 2);
        assert_eq!(replay.paragraph_to_cell, expected.paragraph_to_cell);
        for (actual, expected) in replay.cells.iter().zip(&expected.cells) {
            assert_eq!(actual.paragraphs, expected.paragraphs);
            assert_eq!(actual.order, expected.order);
            assert_eq!((actual.top, actual.bottom), (expected.top, expected.bottom));
        }
    }

    #[test]
    fn retained_cell_prefix_matches_replay_with_merged_cells_and_preserves_storage() {
        let mut selection = SelectionManager::default();
        for (table_id, paragraphs, row_span, column_span, top) in
            [(0, vec![0, 1], 2, 3, 10.0), (1, vec![5], 1, 1, 30.0)]
        {
            selection.record_table_cell_fragment(CellLayout {
                paragraphs,
                table_id,
                top,
                bottom: top + 15.0,
                right: 10.0,
                row_span,
                column_span,
                ..CellLayout::default()
            });
        }
        let mut saved = selection.take_cell_registry();
        let allocation = saved.cells().as_ptr();
        let mut replayed = SelectionManager::default();
        replayed.replay_cell_prefix(&saved, 1, 4);

        assert!(saved.try_retain_skipped_prefix(1, 4));
        selection.restore_cell_registry(saved);
        assert_eq!(selection.cell_layouts().as_ptr(), allocation);
        assert_eq!(selection.paragraph_to_cell, replayed.paragraph_to_cell);
        assert_eq!(
            serde_json::to_value(selection.cell_layouts()).unwrap(),
            serde_json::to_value(replayed.cell_layouts()).unwrap()
        );
        assert_eq!(selection.cell_at_point(2.0, 12.0), Some(0));
        assert_eq!(selection.cell_id_for_paragraph(1), Some(0));
        assert_eq!(selection.cell_id_for_paragraph(5), None);
    }

    #[test]
    fn rejected_cell_prefix_keeps_the_original_registry_for_replay() {
        let make_cell = |table_id, paragraphs, top| CellLayout {
            paragraphs,
            table_id,
            top,
            bottom: top + 15.0,
            right: 10.0,
            ..CellLayout::default()
        };
        let kept = make_cell(0, vec![0], 10.0);
        let skipped = make_cell(1, vec![5], 40.0);
        for (name, cells) in [
            (
                "interleaved registration",
                vec![kept.clone(), skipped, make_cell(0, vec![1], 20.0)],
            ),
            (
                "cell crosses the seek",
                vec![kept.clone(), make_cell(0, vec![1, 5], 20.0)],
            ),
            (
                "same cell fragment on another page",
                vec![kept, make_cell(0, vec![0], 1000.0)],
            ),
        ] {
            let mut source = SelectionManager::default();
            for cell in cells {
                source.record_table_cell_fragment(cell);
            }
            let mut saved = source.take_cell_registry();
            let before = serde_json::to_value(saved.cells()).unwrap();
            let lookup = saved.paragraph_to_cell.clone();
            assert!(!saved.try_retain_skipped_prefix(1, 4), "{name}");
            assert_eq!(
                serde_json::to_value(saved.cells()).unwrap(),
                before,
                "{name}"
            );
            assert_eq!(saved.paragraph_to_cell, lookup, "{name}");
        }
    }

    #[test]
    fn taking_frozen_cell_registry_keeps_bitmap_hit_targets() {
        let mut manager = SelectionManager::new();
        manager.record_table_cell(CellLayout {
            paragraphs: vec![0],
            right: 100.0,
            bottom: 80.0,
            column_span: 1,
            row_span: 1,
            ..CellLayout::default()
        });
        let allocation = manager.cells.as_ptr();
        manager.freeze();
        assert!(manager.take_cell_layouts().is_empty());
        manager.begin_render_incremental(Some(0));
        assert_eq!(manager.cells.as_ptr(), allocation);
        assert_eq!(manager.cell_at_point(30.0, 30.0), Some(0));
        assert_eq!(manager.cell_id_for_paragraph(0), Some(0));
        manager.unfreeze();
        let saved = manager.take_cell_layouts();
        manager.restore_cell_layouts(saved);
        assert_eq!(manager.cell_at_point(30.0, 30.0), Some(0));
    }

    #[test]
    fn rendered_cell_fragments_keep_one_order_when_physical_orders_advance() {
        let cell = |column, top, order| CellLayout {
            text_bounds: None,
            paragraphs: vec![column],
            left: column as f64 * 100.0,
            right: column as f64 * 100.0 + 100.0,
            top,
            bottom: top + 20.0,
            table_id: 0,
            row: 0,
            column,
            column_span: 1,
            row_span: 1,
            order,
        };
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "left");
        manager.append_paragraph_text(1, "right");
        manager.append_paragraph_text(2, "following");
        manager.record_table_cell_fragment(cell(0, 0.0, 0));
        manager.record_table_cell_fragment(cell(1, 0.0, 1));
        manager.record_table_cell_fragment(cell(0, 100.0, 2));
        manager.record_table_cell_fragment(cell(1, 100.0, 3));
        assert_eq!(
            manager
                .cells
                .iter()
                .map(|cell| cell.order)
                .collect::<Vec<_>>(),
            vec![0, 1, 0, 1]
        );
        assert_eq!(manager.next_cell_in_same_table(0), Some(1));
        assert_eq!(manager.next_cell_in_same_table(2), Some(1));
        manager.set_selection(manager.cell_selection_range(0, 0));
        manager.set_cell_selection(0, 0);
        let (range, _) =
            manager.navigate(manager.selection_range(), CaretMovement::Right, true, None);
        manager.set_selection(Some(range));
        assert!(!range.is_collapsed());
        assert_eq!(manager.selected_logical_cell_layouts().unwrap().len(), 2);
        assert_eq!(manager.selected_cell_layouts().unwrap().len(), 4);
        manager.record_table_cell_fragment(cell(0, 100.0, 4));
        assert_eq!(manager.cells.len(), 4);
        assert_eq!(manager.cells[2].order, 0);
        let mut unrelated = cell(0, 200.0, 9);
        unrelated.table_id = 1;
        manager.record_table_cell_fragment(unrelated);
        assert_eq!(manager.cells[4].order, 9);
        assert_eq!(manager.next_cell_in_same_table(2), Some(1));
    }

    #[test]
    fn ruler_uses_the_caret_page_fragment_and_preserves_nested_cell_bounds() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        let cell = |paragraph, table_id, top, left| CellLayout {
            paragraphs: vec![paragraph],
            table_id,
            top,
            bottom: top + 80.0,
            left,
            right: left + 100.0,
            text_bounds: Some((left + 7.0, left + 91.0)),
            column_span: 1,
            row_span: 1,
            ..CellLayout::default()
        };
        manager.record_table_cell(cell(0, 0, 0.0, 20.0));
        manager.record_table_cell_continuation(cell(0, 0, 100.0, 40.0));
        manager.record_table_cell(cell(1, 1, 0.0, 35.0));
        assert_eq!(
            manager.cell_text_bounds_for_paragraph(0, 10.0),
            Some((27.0, 111.0))
        );
        assert_eq!(
            manager.cell_text_bounds_for_paragraph(0, 110.0),
            Some((47.0, 131.0))
        );
        assert_eq!(
            manager.cell_text_bounds_for_paragraph(1, 10.0),
            Some((42.0, 126.0))
        );
        assert_eq!(manager.cell_text_bounds_for_paragraph(0, 90.0), None);
        assert_eq!(manager.cell_text_bounds_for_paragraph(2, 10.0), None);
    }

    #[test]
    fn ruler_rejects_missing_vertical_or_invalid_cell_text_bounds() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        for (paragraph, bounds) in [
            None,
            Some((10.0, 10.0)),
            Some((20.0, 10.0)),
            Some((f64::NAN, 100.0)),
            Some((0.0, f64::INFINITY)),
        ]
        .into_iter()
        .enumerate()
        {
            manager.record_table_cell(CellLayout {
                paragraphs: vec![paragraph],
                left: 0.0,
                right: 100.0,
                top: 0.0,
                bottom: 40.0,
                text_bounds: bounds,
                ..CellLayout::default()
            });
            assert_eq!(
                manager.cell_text_bounds_for_paragraph(paragraph, 10.0),
                None
            );
        }
    }

    #[test]
    fn continued_cell_keeps_both_page_rects_and_one_navigation_order() {
        let cell = |column, top| CellLayout {
            text_bounds: None,
            paragraphs: vec![column],
            left: column as f64 * 100.0,
            right: column as f64 * 100.0 + 100.0,
            top,
            bottom: top + 20.0,
            table_id: 0,
            row: 0,
            column,
            column_span: 1,
            row_span: 1,
            order: column,
        };
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "left");
        manager.append_paragraph_text(1, "right");
        manager.record_table_cell(cell(0, 0.0));
        manager.record_table_cell(cell(1, 0.0));
        manager.record_table_cell_continuation(cell(0, 100.0));
        manager.record_table_cell_continuation(cell(0, 100.0));
        assert_eq!(manager.cells.len(), 3);
        assert_eq!(manager.cell_at_point(50.0, 10.0), Some(0));
        assert_eq!(manager.cell_at_point(50.0, 110.0), Some(2));
        assert_eq!(manager.cell_id_for_paragraph(0), Some(0));
        assert_eq!(manager.next_cell_in_same_table(0), Some(1));
        assert_eq!(manager.next_cell_in_same_table(2), Some(1));
        assert_eq!(manager.previous_cell_in_same_table(1), Some(2));
        manager.set_cell_selection(2, 2);
        assert_eq!(manager.selected_cell_layouts().unwrap().len(), 2);
        assert_eq!(manager.selected_logical_cell_layouts().unwrap().len(), 1);
        manager.set_cell_selection(2, 1);
        assert_eq!(manager.selected_cell_layouts().unwrap().len(), 3);
        assert_eq!(manager.selected_logical_cell_layouts().unwrap().len(), 2);
        assert_eq!(manager.cell_selection_span(), Some((1, 2)));
        assert!(manager
            .navigate_cell_selection_forward(
                LayoutPosition::start(0),
                LayoutPosition::new(1, LayoutOffset::new(5))
            )
            .is_some());
        assert!(manager
            .navigate_cell_selection_backward(
                LayoutPosition::start(0),
                LayoutPosition::new(1, LayoutOffset::new(5))
            )
            .is_some());
        assert!(manager
            .navigate_cell_selection_backward(LayoutPosition::start(0), LayoutPosition::start(1))
            .is_some());
        assert!(manager.cell_selection.is_none());
        manager.clear_cell_selection();
        let range = SelectionRange::new(TextPosition::new(0, 0), TextPosition::new(1, 5));
        manager.set_selection(Some(range));
        assert_eq!(manager.selection_text().as_deref(), Some("left\nright"));
        assert_eq!(
            manager.infer_selected_cells_from_text(&range),
            Some(vec![0, 1])
        );
    }

    /// A table row laid out again in the same render pass (lazy-page
    /// re-entry) records its cells again; they replace the earlier records
    /// instead of leaving twins behind for cell selection to walk (#294).
    #[test]
    fn continued_cell_unifies_paragraphs_assigned_lazily_on_different_pages() {
        let cell = |paragraph, top| CellLayout {
            text_bounds: None,
            paragraphs: vec![paragraph],
            left: 0.0,
            right: 100.0,
            top,
            bottom: top + 20.0,
            table_id: 0,
            row: 0,
            column: 0,
            column_span: 1,
            row_span: 1,
            order: paragraph,
        };
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "head");
        manager.append_paragraph_text(1, "tail");
        manager.record_table_cell(cell(0, 0.0));
        manager.record_table_cell_continuation(cell(1, 100.0));
        assert_eq!(manager.cell_id_for_paragraph(1), Some(0));
        assert_eq!(manager.cells[0].paragraphs, vec![0, 1]);
        assert_eq!(manager.cells[1].paragraphs, vec![0, 1]);
        assert_eq!(manager.cells[1].order, 0);
        manager.set_cell_selection(1, 1);
        assert_eq!(manager.selected_cell_layouts().unwrap().len(), 2);
    }

    #[test]
    fn recording_the_same_cell_twice_in_one_pass_replaces_it() {
        let cell = |paragraphs: Vec<usize>, top: f64, column: usize| CellLayout {
            text_bounds: None,
            paragraphs,
            left: column as f64 * 100.0,
            right: column as f64 * 100.0 + 100.0,
            top,
            bottom: top + 20.0,
            table_id: 0,
            row: 0,
            column,
            column_span: 1,
            row_span: 1,
            order: column,
        };
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.record_table_cell(cell(vec![0], 0.0, 0));
        manager.record_table_cell(cell(vec![1], 0.0, 1));
        manager.record_table_cell(cell(vec![0], 40.0, 0));
        manager.record_table_cell(cell(vec![1], 40.0, 1));

        assert_eq!(manager.cells.len(), 2);
        assert_eq!(manager.cell_id_for_paragraph(0), Some(0));
        assert_eq!(manager.cell_id_for_paragraph(1), Some(1));
        assert_eq!(manager.cell_layout(0).map(|cell| cell.top), Some(40.0));

        // A different paragraph set (a split row's tail) is still its own cell.
        manager.record_table_cell(cell(vec![0, 2], 80.0, 0));
        assert_eq!(manager.cells.len(), 3);
    }

    #[test]
    fn cell_fragments_with_identical_paragraphs_keep_each_page_bounds() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        let cell = |top| CellLayout {
            text_bounds: None,
            paragraphs: vec![0],
            left: 0.0,
            right: 100.0,
            top,
            bottom: top + 20.0,
            table_id: 0,
            row: 0,
            column: 0,
            column_span: 1,
            row_span: 1,
            order: 0,
        };
        manager.record_table_cell_fragment(cell(0.0));
        manager.record_table_cell_fragment(cell(1000.0));
        manager.record_table_cell_fragment(cell(1000.0));
        assert_eq!(manager.cells.len(), 2);
        assert_eq!(manager.cells[0].top, 0.0);
        assert_eq!(manager.cells[1].top, 1000.0);
        assert_eq!(manager.cell_id_for_paragraph(0), Some(1));
    }

    #[test]
    fn paragraph_bounding_box_uses_visual_end_x() {
        let mut paragraph = ParagraphLayout {
            text: "hello".to_string().into(),
            lines: vec![make_line("hello", 8.0, 0.0, 0.0)],
            ..ParagraphLayout::default()
        };
        let text_end = paragraph.lines[0]
            .fragments
            .last()
            .map(|fragment| fragment.x + fragment.width)
            .unwrap_or(8.0);
        paragraph.lines[0].cursor_end_x = text_end - 4.0;

        let bbox = paragraph.bounding_box().expect("bounding box");
        assert!((bbox.3 - text_end).abs() < f64::EPSILON);
    }

    #[test]
    fn hit_test_uses_visual_extent_for_fragment_lines() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "hello");

        let mut line = make_line("hello", 8.0, 0.0, 0.0);
        let text_end = line
            .fragments
            .last()
            .map(|fragment| fragment.x + fragment.width)
            .unwrap_or(8.0);
        line.cursor_end_x = text_end - 4.0;
        manager.record_line(0, line);

        let pos = manager
            .hit_test(text_end - 1.0, 10.0)
            .expect("hit position");
        assert_eq!(pos.paragraph, 0);
        assert_eq!(pos.offset, "hello".len());
    }

    #[test]
    fn navigate_extends_selection_across_cells() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "Hello");
        manager.record_line(0, make_line("Hello", 0.0, 0.0, 0.0));
        manager.append_paragraph_text(1, "World");
        manager.record_line(1, make_line("World", 0.0, 0.0, 20.0));

        // Setup cells
        // Cell 1: Para 0
        manager.record_table_cell(CellLayout {
            text_bounds: None,
            paragraphs: vec![0],
            left: 0.0,
            right: 100.0,
            top: 0.0,
            bottom: 20.0,
            table_id: 0,
            row: 0,
            column: 0,
            column_span: 1,
            row_span: 1,
            order: 0,
        });
        // Cell 2: Para 1
        manager.record_table_cell(CellLayout {
            text_bounds: None,
            paragraphs: vec![1],
            left: 100.0,
            right: 200.0,
            top: 0.0,
            bottom: 20.0,
            table_id: 0,
            row: 0,
            column: 1,
            column_span: 1,
            row_span: 1,
            order: 1,
        });

        // Start at end of Cell 1
        let start_pos = TextPosition::new(0, 5); // End of "Hello"
        let mut range = Some(SelectionRange::collapsed(start_pos));

        // 1. Shift+Right -> Select Cell 1
        let (first, _) = manager.navigate(range, CaretMovement::Right, true, None);
        // Expectation: [0:0, 1:0] (Start of Cell 1 to Start of Cell 2)
        assert_eq!(first.anchor, TextPosition::new(0, 0));
        assert_eq!(first.focus, TextPosition::new(1, 0));
        assert!(manager.cell_selection.is_some());

        // 2. Shift+Right -> Select Cell 1 and Cell 2
        range = Some(first);
        let (second, _) = manager.navigate(range, CaretMovement::Right, true, None);

        // Expectation: [0:0, 1:5] (Start of Cell 1 to End of Cell 2)
        assert_eq!(second.anchor, TextPosition::new(0, 0));
        assert_eq!(second.focus, TextPosition::new(1, 5));
        assert!(manager.cell_selection.is_some());
    }

    #[test]
    fn navigate_extends_selection_across_cells_with_rerender() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "Hello");
        manager.record_line(0, make_line("Hello", 0.0, 0.0, 0.0));
        manager.append_paragraph_text(1, "World");
        manager.record_line(1, make_line("World", 0.0, 0.0, 20.0));

        // Setup cells helper
        let setup_cells = |mgr: &mut SelectionManager| {
            mgr.record_table_cell(CellLayout {
                text_bounds: None,
                paragraphs: vec![0],
                left: 0.0,
                right: 100.0,
                top: 0.0,
                bottom: 20.0,
                table_id: 0,
                row: 0,
                column: 0,
                column_span: 1,
                row_span: 1,
                order: 0,
            });
            mgr.record_table_cell(CellLayout {
                text_bounds: None,
                paragraphs: vec![1],
                left: 100.0,
                right: 200.0,
                top: 0.0,
                bottom: 20.0,
                table_id: 0,
                row: 0,
                column: 1,
                column_span: 1,
                row_span: 1,
                order: 1,
            });
        };
        setup_cells(&mut manager);

        // Start at end of Cell 1
        let start_pos = TextPosition::new(0, 5);
        let mut range = Some(SelectionRange::collapsed(start_pos));

        // 1. Shift+Right -> Select Cell 1
        let (first, _) = manager.navigate(range, CaretMovement::Right, true, None);
        manager.set_selection(Some(first));

        // SIMULATE RERENDER
        manager.begin_render();
        manager.append_paragraph_text(0, "Hello");
        manager.record_line(0, make_line("Hello", 0.0, 0.0, 0.0));
        manager.append_paragraph_text(1, "World");
        manager.record_line(1, make_line("World", 0.0, 0.0, 20.0));
        setup_cells(&mut manager);

        // 2. Shift+Right -> Select Cell 1 and Cell 2
        range = Some(first);
        let (second, _) = manager.navigate(range, CaretMovement::Right, true, None);

        assert_eq!(second.anchor, TextPosition::new(0, 0));
        assert_eq!(second.focus, TextPosition::new(1, 5));
        assert!(manager.cell_selection.is_some());
    }

    #[test]
    fn record_table_cell_normalizes_bounds_and_paragraph_indices() {
        let mut manager = SelectionManager::new();
        manager.begin_render();

        manager.record_table_cell(CellLayout {
            text_bounds: None,
            paragraphs: vec![2, 0, 2],
            left: 150.0,
            right: 50.0,
            top: 80.0,
            bottom: 20.0,
            table_id: 3,
            row: 1,
            column: 2,
            column_span: 0,
            row_span: 1,
            order: 5,
        });

        let cell = manager.cell_layout(0).unwrap();
        assert_eq!(cell.left, 50.0);
        assert_eq!(cell.right, 150.0);
        assert_eq!(cell.top, 20.0);
        assert_eq!(cell.bottom, 80.0);
        assert_eq!(cell.column_span, 1);
        assert_eq!(cell.paragraphs, vec![0, 2]);
        assert_eq!(manager.cell_id_for_paragraph(0), Some(0));
        assert_eq!(manager.cell_id_for_paragraph(2), Some(0));
    }

    #[test]
    fn set_cell_selection_produces_rectangular_middle_columns() {
        // 3 rows × 4 columns. Dragging from (row 0, col 1) to (row 2, col 2)
        // should select a 3×2 rectangle (the middle two columns), not the
        // full linear range [r0c1 .. r2c2] that would have dragged along
        // the row order and also included r0c2, r0c3, r1c0..r1c3, r2c0, r2c1,
        // r2c2 (i.e. almost the whole table).
        let mut manager = SelectionManager::new();
        manager.begin_render();

        let mut order = 0;
        let mut paragraph_index = 0;
        let mut cell_ids = [[0usize; 4]; 3];
        #[allow(clippy::needless_range_loop)]
        for row in 0..3 {
            #[allow(clippy::needless_range_loop)]
            for col in 0..4 {
                manager.append_paragraph_text(paragraph_index, "x");
                manager.record_line(
                    paragraph_index,
                    make_line("x", 0.0, 0.0, (paragraph_index * 20) as f64),
                );
                manager.record_table_cell(CellLayout {
                    text_bounds: None,
                    paragraphs: vec![paragraph_index],
                    left: (col * 100) as f64,
                    right: ((col + 1) * 100) as f64,
                    top: (row * 20) as f64,
                    bottom: ((row + 1) * 20) as f64,
                    table_id: 0,
                    row,
                    column: col,
                    column_span: 1,
                    row_span: 1,
                    order,
                });
                cell_ids[row][col] = order;
                order += 1;
                paragraph_index += 1;
            }
        }

        // Anchor = (row 0, col 1), focus = (row 2, col 2).
        manager.set_cell_selection(cell_ids[0][1], cell_ids[2][2]);

        let ids = manager.selected_cell_ids().unwrap();
        let mut expected = vec![
            cell_ids[0][1],
            cell_ids[0][2],
            cell_ids[1][1],
            cell_ids[1][2],
            cell_ids[2][1],
            cell_ids[2][2],
        ];
        expected.sort();
        let mut got = ids.clone();
        got.sort();
        assert_eq!(got, expected);

        // Paragraphs in col 0 / col 3 must NOT be considered selected.
        assert!(!manager.paragraph_in_selected_cell(0)); // r0c0
        assert!(!manager.paragraph_in_selected_cell(3)); // r0c3
        assert!(manager.paragraph_in_selected_cell(1)); // r0c1
        assert!(manager.paragraph_in_selected_cell(2)); // r0c2
        assert!(manager.paragraph_in_selected_cell(9)); // r2c1
        assert!(manager.paragraph_in_selected_cell(10)); // r2c2
        assert!(!manager.paragraph_in_selected_cell(8)); // r2c0
        assert!(!manager.paragraph_in_selected_cell(11)); // r2c3
    }

    #[test]
    fn cell_selection_gutter_only_targets_the_leading_edge() {
        let mut manager = SelectionManager::new();
        manager.begin_render();

        for (column, (left, right)) in [(0, (100.0, 200.0)), (1, (200.0, 300.0))] {
            manager.append_paragraph_text(column, "cell");
            manager.record_line(column, make_line("cell", left + 8.0, 0.0, 20.0));
            manager.record_table_cell(CellLayout {
                text_bounds: None,
                paragraphs: vec![column],
                left,
                right,
                top: 20.0,
                bottom: 60.0,
                table_id: 0,
                row: 0,
                column,
                column_span: 1,
                row_span: 1,
                order: column,
            });
        }

        assert_eq!(manager.cell_selection_target_at_point(105.0, 40.0), Some(0));
        assert_eq!(manager.cell_selection_target_at_point(205.0, 40.0), Some(1));
        assert_eq!(manager.cell_selection_target_at_point(120.0, 40.0), None);
        assert_eq!(manager.cell_selection_target_at_point(105.0, 70.0), None);
    }

    #[test]
    fn nearest_cell_in_table_snaps_to_bottom_row_when_dragging_below_table() {
        // 2 cols × 3 rows. Simulate the user dragging from row 0 col 0
        // straight down *past* the bottom row. `cell_at_point` returns
        // `None` (point is below all cells) so `pointer_move` would
        // previously fall back to a linear text highlight. The nearest-cell
        // fallback should land on row 2 col 0 (same column, closest row).
        let mut manager = SelectionManager::new();
        manager.begin_render();

        let mut order = 0;
        let mut paragraph_index = 0;
        let mut cell_ids = [[0usize; 2]; 3];
        #[allow(clippy::needless_range_loop)]
        for row in 0..3 {
            #[allow(clippy::needless_range_loop)]
            for col in 0..2 {
                manager.append_paragraph_text(paragraph_index, "x");
                manager.record_line(
                    paragraph_index,
                    make_line("x", 0.0, 0.0, (paragraph_index * 20) as f64),
                );
                manager.record_table_cell(CellLayout {
                    text_bounds: None,
                    paragraphs: vec![paragraph_index],
                    left: (col * 100) as f64,
                    right: ((col + 1) * 100) as f64,
                    top: (row * 20) as f64,
                    bottom: ((row + 1) * 20) as f64,
                    table_id: 0,
                    row,
                    column: col,
                    column_span: 1,
                    row_span: 1,
                    order,
                });
                cell_ids[row][col] = order;
                order += 1;
                paragraph_index += 1;
            }
        }

        // Point below the table, aligned with column 0.
        let nearest = manager.nearest_cell_in_table(0, 30.0, 500.0);
        assert_eq!(nearest, Some(cell_ids[2][0]));

        // Point below the table, aligned with column 1.
        let nearest = manager.nearest_cell_in_table(0, 180.0, 500.0);
        assert_eq!(nearest, Some(cell_ids[2][1]));

        // Point above the table, aligned with column 0 — snap to row 0.
        let nearest = manager.nearest_cell_in_table(0, 30.0, -100.0);
        assert_eq!(nearest, Some(cell_ids[0][0]));

        // Point inside a cell — return that cell.
        let nearest = manager.nearest_cell_in_table(0, 30.0, 30.0);
        assert_eq!(nearest, Some(cell_ids[1][0]));

        // Different table id — no cells match.
        assert_eq!(manager.nearest_cell_in_table(99, 30.0, 30.0), None);
    }

    #[test]
    fn nearest_cell_fallback_yields_full_column_selection_when_drag_exits_below() {
        // End-to-end at the SelectionManager level: anchor in row 0 col 0,
        // fallback focus from `nearest_cell_in_table` should produce a
        // rectangular selection spanning the entire column (3 cells), which
        // is what the user expects when dragging a column down past the
        // bottom of the table.
        let mut manager = SelectionManager::new();
        manager.begin_render();

        let mut order = 0;
        let mut paragraph_index = 0;
        let mut cell_ids = [[0usize; 2]; 3];
        #[allow(clippy::needless_range_loop)]
        for row in 0..3 {
            #[allow(clippy::needless_range_loop)]
            for col in 0..2 {
                manager.append_paragraph_text(paragraph_index, "x");
                manager.record_line(
                    paragraph_index,
                    make_line("x", 0.0, 0.0, (paragraph_index * 20) as f64),
                );
                manager.record_table_cell(CellLayout {
                    text_bounds: None,
                    paragraphs: vec![paragraph_index],
                    left: (col * 100) as f64,
                    right: ((col + 1) * 100) as f64,
                    top: (row * 20) as f64,
                    bottom: ((row + 1) * 20) as f64,
                    table_id: 0,
                    row,
                    column: col,
                    column_span: 1,
                    row_span: 1,
                    order,
                });
                cell_ids[row][col] = order;
                order += 1;
                paragraph_index += 1;
            }
        }

        let anchor_cell = cell_ids[0][0];
        let fallback_focus = manager
            .nearest_cell_in_table(
                manager.cell_table_id(anchor_cell).unwrap(),
                30.0,  // still aligned with column 0
                500.0, // far below the table
            )
            .unwrap();
        assert_eq!(fallback_focus, cell_ids[2][0]);

        manager.set_cell_selection(anchor_cell, fallback_focus);
        let ids = manager.selected_cell_ids().unwrap();
        let mut expected = vec![cell_ids[0][0], cell_ids[1][0], cell_ids[2][0]];
        expected.sort();
        let mut got = ids;
        got.sort();
        assert_eq!(got, expected);
    }

    #[test]
    fn select_entire_table_marks_every_cell_as_selected() {
        // 3 rows × 2 columns. When a drag leaves the table the pointer
        // handler converts the rectangular selection to "whole table
        // selected" by calling `select_entire_table`. Every cell in the
        // table must show up in `selected_cell_ids`, and no cell in a
        // different table must be included.
        let mut manager = SelectionManager::new();
        manager.begin_render();

        let mut order = 0;
        let mut paragraph_index = 0;
        let mut table_a_ids = Vec::new();
        let mut table_b_ids = Vec::new();
        for (table_id, bucket) in [(0, &mut table_a_ids), (1, &mut table_b_ids)] {
            #[allow(clippy::needless_range_loop)]
            for row in 0..3 {
                #[allow(clippy::needless_range_loop)]
                for col in 0..2 {
                    manager.append_paragraph_text(paragraph_index, "x");
                    manager.record_line(
                        paragraph_index,
                        make_line("x", 0.0, 0.0, (paragraph_index * 20) as f64),
                    );
                    manager.record_table_cell(CellLayout {
                        text_bounds: None,
                        paragraphs: vec![paragraph_index],
                        left: (col * 100) as f64,
                        right: ((col + 1) * 100) as f64,
                        top: (row * 20) as f64,
                        bottom: ((row + 1) * 20) as f64,
                        table_id,
                        row,
                        column: col,
                        column_span: 1,
                        row_span: 1,
                        order,
                    });
                    bucket.push(order);
                    order += 1;
                    paragraph_index += 1;
                }
            }
        }

        assert!(manager.select_entire_table(0));
        let ids = manager.selected_cell_ids().unwrap();
        let mut got = ids;
        got.sort();
        let mut expected = table_a_ids.clone();
        expected.sort();
        assert_eq!(got, expected);

        // Paragraphs in table B must NOT be considered selected.
        for cell_id in &table_b_ids {
            let cell = manager.cell_layout(*cell_id).unwrap();
            for paragraph in &cell.paragraphs {
                assert!(!manager.paragraph_in_selected_cell(*paragraph));
            }
        }

        // Unknown table id: returns false, leaves selection state
        // belonging to table A alone.
        assert!(!manager.select_entire_table(99));
    }

    #[test]
    fn selected_lines_restricts_to_rectangular_cell_selection() {
        // 2 rows × 3 columns. Drag-select the middle column (anchor = r0c1,
        // focus = r1c1). The underlying text range spans paragraphs 1..=4
        // linearly (r0c1 → r0c2 → r1c0 → r1c1), but `selected_lines` must
        // only emit lines for the middle-column paragraphs (1 and 4).
        let mut manager = SelectionManager::new();
        manager.begin_render();

        let mut order = 0;
        let mut paragraph_index = 0;
        let mut cell_ids = [[0usize; 3]; 2];
        #[allow(clippy::needless_range_loop)]
        for row in 0..2 {
            #[allow(clippy::needless_range_loop)]
            for col in 0..3 {
                manager.append_paragraph_text(paragraph_index, "x");
                manager.record_line(
                    paragraph_index,
                    make_line("x", 0.0, 0.0, (paragraph_index * 20) as f64),
                );
                manager.record_table_cell(CellLayout {
                    text_bounds: None,
                    paragraphs: vec![paragraph_index],
                    left: (col * 100) as f64,
                    right: ((col + 1) * 100) as f64,
                    top: (row * 20) as f64,
                    bottom: ((row + 1) * 20) as f64,
                    table_id: 0,
                    row,
                    column: col,
                    column_span: 1,
                    row_span: 1,
                    order,
                });
                cell_ids[row][col] = order;
                order += 1;
                paragraph_index += 1;
            }
        }

        // Simulate pointer_move_async: set both the text range and the
        // cell selection.
        manager.set_selection(Some(SelectionRange::new(
            TextPosition::new(1, 0),
            TextPosition::new(4, 1),
        )));
        manager.set_cell_selection(cell_ids[0][1], cell_ids[1][1]);

        let lines = manager.selected_lines();
        let mut paragraphs: Vec<usize> = lines.iter().map(|l| l.paragraph).collect();
        paragraphs.sort();
        assert_eq!(paragraphs, vec![1, 4]);
    }

    #[test]
    fn selected_cell_ids_infers_cells_from_selection_text() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "cell-one");
        manager.record_line(0, make_line("cell-one", 0.0, 0.0, 0.0));
        manager.append_paragraph_text(1, "cell-two");
        manager.record_line(1, make_line("cell-two", 0.0, 20.0, 20.0));

        manager.record_table_cell(CellLayout {
            text_bounds: None,
            paragraphs: vec![0],
            left: 0.0,
            right: 50.0,
            top: 0.0,
            bottom: 20.0,
            table_id: 1,
            row: 0,
            column: 0,
            column_span: 1,
            row_span: 1,
            order: 0,
        });
        manager.record_table_cell(CellLayout {
            text_bounds: None,
            paragraphs: vec![1],
            left: 50.0,
            right: 100.0,
            top: 0.0,
            bottom: 20.0,
            table_id: 1,
            row: 0,
            column: 1,
            column_span: 1,
            row_span: 1,
            order: 1,
        });

        let end_offset = "cell-two".len();
        manager.set_selection(Some(SelectionRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(1, end_offset),
        )));

        let ids = manager.selected_cell_ids().unwrap();
        assert_eq!(ids, vec![0, 1]);

        let layouts = manager.selected_cell_layouts().unwrap();
        assert_eq!(layouts.len(), 2);
        assert_eq!(layouts[0].table_id, 1);
        assert_eq!(layouts[1].paragraphs, vec![1]);
    }

    /// Tests that set_selection only updates selection state without requiring re-render.
    /// This is important for performance optimization - selection changes should not
    /// trigger full document re-rendering.
    #[test]
    fn set_selection_returns_true_when_selection_changes() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "Hello World");
        manager.record_line(0, make_line("Hello World", 0.0, 0.0, 0.0));

        // First selection change should return true
        let changed =
            manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 5))));
        assert!(
            changed,
            "set_selection should return true when selection changes"
        );

        // Same selection should return false (no change)
        let changed =
            manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 5))));
        assert!(
            !changed,
            "set_selection should return false when selection is unchanged"
        );

        // Different selection should return true
        let changed = manager.set_selection(Some(SelectionRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(0, 5),
        )));
        assert!(
            changed,
            "set_selection should return true when selection changes"
        );
    }

    #[test]
    fn selection_for_next_render_preserves_positions_beyond_old_layout() {
        let mut manager = SelectionManager::new();
        manager.append_paragraph_text(0, "a");
        let caret = Some(SelectionRange::collapsed(TextPosition::new(0, 7)));

        manager.set_selection(caret);
        assert_eq!(manager.selection_range().unwrap().focus.offset, 1);
        assert!(manager.set_selection_for_render(caret));
        assert!(!manager.set_selection_for_render(caret));
        manager.begin_render_incremental(Some(0));
        manager.append_paragraph_text(0, "a日本");
        assert_eq!(manager.selection_range(), caret);
        assert_eq!(manager.selection_text(), None);

        // A structural edit can also select a paragraph not yet registered.
        let range = Some(SelectionRange::new(
            TextPosition::new(0, 1),
            TextPosition::new(1, 4),
        ));
        manager.set_selection_for_render(range);
        manager.append_paragraph_text(1, "😀");
        assert_eq!(manager.selection_range(), range);
        assert_eq!(manager.selection_text().as_deref(), Some("日本\n😀"));
        assert!(manager.set_selection_for_render(None));
        assert!(!manager.set_selection_for_render(None));
    }

    /// Tests that selection changes don't modify the underlying paragraph layout data.
    /// This verifies that selection is a pure overlay and doesn't affect rendered content.
    #[test]
    fn set_selection_does_not_modify_paragraph_layout() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "Hello");
        let line = make_line("Hello", 10.0, 0.0, 0.0);
        manager.record_line(0, line.clone());

        // Capture layout state before selection
        let line_count_before = manager.paragraphs[0].lines.len();
        let text_before = manager.paragraphs[0].text.clone();

        // Change selection multiple times
        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 0))));
        manager.set_selection(Some(SelectionRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(0, 5),
        )));
        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 3))));

        // Verify layout data is unchanged
        assert_eq!(manager.paragraphs[0].lines.len(), line_count_before);
        assert_eq!(manager.paragraphs[0].text, text_before);
    }

    /// Tests that clear_selection returns correct change indicator.
    #[test]
    fn clear_selection_returns_change_indicator() {
        let mut manager = SelectionManager::new();
        manager.begin_render();
        manager.append_paragraph_text(0, "Hello");
        manager.record_line(0, make_line("Hello", 0.0, 0.0, 0.0));

        // Set a selection first
        manager.set_selection(Some(SelectionRange::collapsed(TextPosition::new(0, 0))));

        // Clear should return true (selection exists)
        let changed = manager.clear_selection();
        assert!(
            changed,
            "clear_selection should return true when selection existed"
        );

        // Clear again should return false (no selection)
        let changed = manager.clear_selection();
        assert!(
            !changed,
            "clear_selection should return false when no selection"
        );
    }

    #[test]
    #[ignore]
    fn benchmark_append_lines_with_y_offset_hot_path() {
        const ITERS: usize = 100_000;
        let lines: Vec<LineLayout> = (0..8)
            .map(|i| {
                make_line(
                    "Hello World",
                    10.0 + i as f64,
                    i as f64 * 20.0,
                    i as f64 * 20.0,
                )
            })
            .collect();

        let legacy_start = Instant::now();
        for _ in 0..ITERS {
            let mut manager = SelectionManager::new();
            manager.begin_render();
            manager.ensure_paragraph(0);
            for line in &lines {
                manager.record_line(
                    0,
                    LineLayout {
                        column_index: 0,
                        top: line.top + 12.0,
                        absolute_top: line.absolute_top + 12.0,
                        height: line.height,
                        baseline: line.baseline + 12.0,
                        start_x: line.start_x,
                        cursor_end_x: line.cursor_end_x,
                        allowed_trailing_overflow_width: line.allowed_trailing_overflow_width,
                        content_top: line.content_top + 12.0,
                        absolute_content_top: line.absolute_content_top + 12.0,
                        content_height: line.content_height,
                        fragments: line.fragments.clone(),
                        break_range: line.break_range,
                        tab_leaders: line.tab_leaders.clone(),
                        tab_stops: line.tab_stops.clone(),
                        vertical: false,
                        vertical_reversed: false,
                    },
                );
            }
            black_box(manager);
        }
        let legacy_elapsed = legacy_start.elapsed();

        let current_start = Instant::now();
        for _ in 0..ITERS {
            let mut manager = SelectionManager::new();
            manager.begin_render();
            manager.ensure_paragraph(0);
            manager.append_lines_with_y_offset(0, &lines, 12.0);
            black_box(manager);
        }
        let current_elapsed = current_start.elapsed();

        println!(
            "selection append lines benchmark: legacy={}us current={}us iterations={} lines={}",
            legacy_elapsed.as_micros(),
            current_elapsed.as_micros(),
            ITERS,
            lines.len(),
        );
    }

    #[test]
    #[ignore]
    fn benchmark_append_cached_paragraph_hot_path() {
        const ITERS: usize = 100_000;
        let text = "Hello World";
        let lines: Vec<LineLayout> = (0..8)
            .map(|i| make_line(text, 10.0 + i as f64, i as f64 * 20.0, i as f64 * 20.0))
            .collect();

        let legacy_start = Instant::now();
        for _ in 0..ITERS {
            let mut manager = SelectionManager::new();
            manager.begin_render();
            manager.ensure_paragraph(0);
            manager.append_paragraph_text(0, text);
            manager.append_lines_with_y_offset(0, &lines, 12.0);
            black_box(manager);
        }
        let legacy_elapsed = legacy_start.elapsed();

        let current_start = Instant::now();
        for _ in 0..ITERS {
            let mut manager = SelectionManager::new();
            manager.begin_render();
            manager.append_paragraph_text_and_lines_with_y_offset(0, text, &[], &lines, 12.0);
            black_box(manager);
        }
        let current_elapsed = current_start.elapsed();

        println!(
            "selection append cached paragraph benchmark: legacy={}us current={}us iterations={} lines={}",
            legacy_elapsed.as_micros(),
            current_elapsed.as_micros(),
            ITERS,
            lines.len(),
        );
    }
}

#[cfg(test)]
#[path = "selection/render_history_tests.rs"]
mod render_history_tests;
