//! Command pattern infrastructure for document editing.
//!
//! The editing pipeline is designed around small command objects that mutate an
//! `EditableDocument` and update the caret/selection state. Capturing mutation
//! in discrete commands keeps the door open for undo/redo stacks, collaborative
//! editing, and plugin extensibility without tightly coupling the renderer to
//! editing semantics.

use std::fmt;

use crate::word_document::{
    AnchoredComments, MovedRanges, RevisionSession, WordDocument, WordDocumentSnapshot,
};
use jade_docx_layout::selection::{SelectionRange, TextPosition};

pub mod adjust_font_size;
pub mod adjust_paragraph_indent;
pub mod apply_bold;
pub mod apply_italic;
pub mod apply_multilevel_list;
pub mod apply_strike;
pub mod apply_subscript;
pub mod apply_superscript;
pub mod apply_underline;
mod body_element_undo;
pub mod bookmark;
pub mod change_case;
pub mod clear_formatting;
pub mod composite;
pub(crate) mod cut_field;
pub mod delete_object;
pub mod delete_table;
pub mod delete_text;
pub mod document_edit;
pub mod edit_drawing;
mod edit_offset;
pub(crate) mod emptied_bookmarks;
pub mod format_image;
pub mod format_text_box;
// Only the interactive views record these; `jade-docx-document-core` has none.
#[allow(dead_code)]
pub(crate) mod header_footer_edit;
pub mod hyperlink;
pub mod inline_objects;
pub mod insert_blank_page;
pub mod insert_caption;
pub mod insert_chart;
pub mod insert_citation;
pub mod insert_cover_page;
pub mod insert_endnote;
pub mod insert_equation;
pub mod insert_field;
pub mod insert_footnote;
pub mod insert_image;
pub mod insert_index;
pub mod insert_manual_page_break;
pub mod insert_ole_object;
pub mod insert_paragraph_break;
pub mod insert_positional_tab;
pub mod insert_section_break;
pub mod insert_shape;
pub mod insert_signature_line;
pub mod insert_table;
pub mod insert_text;
pub mod insert_text_box;
pub mod insert_toc;
mod listed_paragraphs_undo;
pub mod merge_table_cells;
pub mod paragraph_format;
pub(crate) mod paragraph_property_sync;
pub(crate) mod paragraph_undo;
pub mod range_notes;
pub(crate) mod raw_xml_undo;
pub mod replace_equation;
pub mod replace_image;
pub(crate) mod replace_in_paragraph;
pub mod reset_paragraph_formatting;
pub mod resize_table_column;
pub mod resize_table_row;
pub(crate) mod run_backup;
pub mod set_bold;
pub mod set_character_style;
pub mod set_document_protection;
pub mod set_document_setting;
pub mod set_document_theme;
pub mod set_drop_cap;
pub mod set_endnote_position;
pub mod set_font_color;
pub mod set_font_family;
pub mod set_font_size;
pub mod set_header_footer_variants;
pub mod set_highlight_color;
pub mod set_ink_annotations;
pub mod set_ink_drawings;
pub mod set_note_numbering;
pub mod set_numbering;
pub mod set_page_borders;
pub mod set_page_number_format;
pub mod set_page_setup;
pub mod set_paragraph_alignment;
pub mod set_paragraph_direction;
pub mod set_paragraph_frame;
pub mod set_paragraph_indent;
pub mod set_paragraph_line_spacing;
pub mod set_paragraph_metrics;
pub mod set_paragraph_options;
pub mod set_paragraph_outline_level;
pub mod set_paragraph_pagination;
pub mod set_paragraph_style;
pub mod set_paragraph_tabs;
pub mod set_paragraph_visuals;
pub mod set_ruby;
pub mod set_run_format;
pub mod set_typography;
pub mod set_watermark;
pub(crate) mod shown_result;
pub mod snapshot_edit;
pub mod split_table;
pub mod table_format;
pub(crate) mod table_range;
pub mod table_structure;
pub(crate) mod text_edit;
pub mod toggle_paragraph_space_before;
pub mod transform_object;
pub mod unmerge_table_cells;
pub mod update_chart;

/// Result type returned by command execution.
pub type CommandResult<T> = Result<T, CommandError>;

/// Paragraph-level footprint of a history edit. The view uses it to determine
/// which layout checkpoints survive and whether it can repaint a single band.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryRenderFootprint {
    /// Text changed in one existing paragraph without changing the paragraph
    /// count. Its render setup is the same as ordinary typing.
    SingleParagraph { index: usize },
    /// Two adjacent body paragraphs at the end of the document were joined.
    /// The old or restored last paragraph is empty. No surviving paragraph
    /// changes index, so a checkpoint before the pair can still be used.
    TrailingParagraphJoin { index: usize },
    /// Nothing before paragraph `index` changed (Enter split it, a style was
    /// applied from it on), so a layout can resume at a page that starts at or
    /// before it.
    FromParagraph { index: usize },
    /// Only a header or footer story changed. The body moves at most by the
    /// height of the story.
    HeaderFooterStory,
    /// The edit may reflow other content or shift surviving paragraph indices.
    Structural,
}

/// The consecutive body paragraphs an edit changed, every other paragraph and
/// story being only moved. Undo puts `before` of them back at `first`, redo
/// leaves `after`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangedParagraphs {
    pub first: usize,
    pub before: usize,
    pub after: usize,
}

/// Generic error type produced by editing commands.
#[derive(Debug)]
pub enum CommandError {
    DocumentUnavailable,
    ParagraphUnavailable,
    InvalidSelection,
    UnsupportedSelection,
    Custom(String),
}

impl From<String> for CommandError {
    fn from(error: String) -> Self {
        Self::Custom(error)
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommandError::DocumentUnavailable => {
                write!(f, "document is not editable (missing body)")
            }
            CommandError::ParagraphUnavailable => {
                write!(f, "target paragraph is missing or not a text paragraph")
            }
            CommandError::InvalidSelection => {
                write!(f, "selection range is outside of the paragraph bounds")
            }
            CommandError::UnsupportedSelection => {
                write!(
                    f,
                    "operation is not yet implemented for multi-paragraph selections"
                )
            }
            CommandError::Custom(message) => write!(f, "command specific error: {message}"),
        }
    }
}

impl std::error::Error for CommandError {}

/// Runtime context received by every command execution.
///
/// The context intentionally exposes only the mutable pieces a command needs:
/// the parsed `WordDocument` and the logical text selection. Keeping the
/// surface area small prevents accidental cross-cutting dependencies and makes
/// it easier to replay commands in a different environment (e.g. collaborative
/// editing workers).
pub struct CommandContext<'a> {
    pub document: &'a mut WordDocument,
    pub selection: &'a mut Option<SelectionRange>,
}

impl<'a> CommandContext<'a> {
    pub fn new(document: &'a mut WordDocument, selection: &'a mut Option<SelectionRange>) -> Self {
        Self {
            document,
            selection,
        }
    }
}

/// Whether a comment or bookmark that `command` takes out of the document goes
/// with the text it is on. The others are about the range itself, or leave
/// each where it belongs themselves.
fn takes_ranges_with_text(command: &dyn Command) -> bool {
    let name = command.name();
    command.takes_out_content()
        && !name.contains("comment")
        && !name.contains("bookmark")
        && !matches!(name, "accept_revisions" | "reject_revisions")
}

/// Core trait implemented by every editing command.
pub trait Command {
    /// Appends an already-applied edit to a history group, or returns it when
    /// this command is not a group. Used to join consecutive typing events
    /// without building recursively nested composite commands.
    fn append_history_command(
        &mut self,
        command: Box<dyn Command>,
    ) -> Result<(), Box<dyn Command>> {
        Err(command)
    }

    /// Human readable identifier (useful for debugging and telemetry).
    fn name(&self) -> &'static str;

    /// Whether this command changes character or paragraph formatting.
    fn tracks_formatting(&self) -> bool {
        false
    }

    /// Whether it can take text or objects out of the document.
    fn takes_out_content(&self) -> bool {
        true
    }

    /// The selection it takes the text out of, when it takes out nothing else.
    /// A caret stands for the text beside it.
    fn deleted_text(&self) -> Option<SelectionRange> {
        None
    }

    /// Whether it only takes out, and puts nothing in its place.
    fn is_deletion(&self) -> bool {
        false
    }

    /// Whether what this command changes in `document` is recorded by comparing
    /// the document before it with the one after it.
    fn records_by_comparison(&self, _document: &WordDocument) -> bool {
        WordDocument::records_by_comparison(self.name())
    }

    /// Whether applying this command turned 変更履歴の記録 on or off. Undoing
    /// any other command leaves the switch as it is now: a snapshot taken
    /// before the user turned recording on must not stop the recording.
    fn switches_recording(&self) -> bool {
        false
    }

    /// Where undoing this command leaves the user, for one made while a header
    /// or footer was being edited. `None` for a command of the body, whose
    /// `undo` sets the selection.
    #[allow(private_interfaces)]
    fn place_after_undo(&self) -> Option<header_footer_edit::EditPlace> {
        None
    }

    /// [`Self::place_after_undo`] for a redo.
    #[allow(private_interfaces)]
    fn place_after_redo(&self) -> Option<header_footer_edit::EditPlace> {
        None
    }

    /// Applies the command, mutating the document and updating the selection.
    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()>;

    /// Reverts the command. Commands are responsible for restoring both the
    /// document and the selection to their previous state.
    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()>;

    /// Optional hook used when re-applying a previously undone command. In most
    /// cases it is identical to [`Self::apply`] so the default implementation simply
    /// delegates to it.
    fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.apply(ctx)
    }

    /// Whether the command should be recorded in undo/redo history after it
    /// successfully applies. Commands that detect they had no observable effect
    /// should return false so navigation keys like Backspace at document start
    /// do not pollute history or clear redo.
    fn should_record_history(&self) -> bool {
        true
    }

    /// Declares the paragraph-level footprint of undoing/redoing this command so
    /// the renderer can pick the incremental fast path for single-paragraph text
    /// edits and fall back to a full render for structural ones.
    ///
    /// The default is conservative (`Structural`): a command opts into the fast
    /// path only when it can prove that undo *and* redo touch the text of one
    /// existing paragraph without changing the paragraph count. This is queried
    /// *before* the action runs, so implementations must derive the footprint
    /// from their own recorded range/backup data, not from the post-mutation
    /// document.
    fn history_render_footprint(&self) -> HistoryRenderFootprint {
        HistoryRenderFootprint::Structural
    }

    /// The only paragraphs this entry changed, where that was noted; see
    /// [`CommandExecutor::note_latest_changed_paragraphs`].
    fn changed_paragraphs(&self) -> Option<ChangedParagraphs> {
        None
    }
}

/// What a command that wraps another tells of itself: what the other does.
macro_rules! described_by_inner {
    () => {
        fn name(&self) -> &'static str {
            self.inner.name()
        }

        fn tracks_formatting(&self) -> bool {
            self.inner.tracks_formatting()
        }

        fn takes_out_content(&self) -> bool {
            self.inner.takes_out_content()
        }

        fn is_deletion(&self) -> bool {
            self.inner.is_deletion()
        }

        fn records_by_comparison(&self, document: &WordDocument) -> bool {
            self.inner.records_by_comparison(document)
        }

        fn switches_recording(&self) -> bool {
            self.inner.switches_recording()
        }

        #[allow(private_interfaces)]
        fn place_after_undo(&self) -> Option<header_footer_edit::EditPlace> {
            self.inner.place_after_undo()
        }

        #[allow(private_interfaces)]
        fn place_after_redo(&self) -> Option<header_footer_edit::EditPlace> {
            self.inner.place_after_redo()
        }

        fn should_record_history(&self) -> bool {
            self.inner.should_record_history()
        }

        fn history_render_footprint(&self) -> HistoryRenderFootprint {
            self.inner.history_render_footprint()
        }

        fn changed_paragraphs(&self) -> Option<ChangedParagraphs> {
            self.inner.changed_paragraphs()
        }
    };
}

/// Maximum number of undoable commands retained. Each command holds backup
/// state (cloned runs/paragraphs, and for some structural edits whole-table or
/// whole-document snapshots), so an unbounded stack grows memory without limit
/// over a long editing session. Oldest entries past this cap are dropped.
const MAX_UNDO_HISTORY: usize = 200;

/// The bytes the states kept for undo may take, past which the oldest steps
/// go: with large rewrites 200 steps could fill the 4 GB a page has.
const MAX_HISTORY_BYTES: usize = 1 << 30;

/// A paragraph formatting command run with changes tracked, and the
/// `w:pPrChange` records put in after it: undone, the records go first.
struct TrackedParagraphFormats {
    inner: Box<dyn Command>,
    records: Vec<crate::docx_xml::XmlNodeId>,
}

impl Command for TrackedParagraphFormats {
    described_by_inner!();

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.apply(ctx)
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        ctx.document.remove_paragraph_format_records(&self.records);
        self.inner.undo(ctx)
    }

    fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let before = ctx.document.paragraph_formats();
        self.inner.redo(ctx)?;
        let session = ctx
            .document
            .recording_revision_session()
            .unwrap_or_default();
        self.records = ctx.document.track_paragraph_format_changes(
            before,
            session.author.as_deref(),
            session.date.as_deref(),
        );
        Ok(())
    }
}

/// Formats the text that the same step put in. That it is new is what there is
/// to record of it.
struct NewTextFormat {
    inner: Box<dyn Command>,
}

impl Command for NewTextFormat {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn tracks_formatting(&self) -> bool {
        false
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let selection = &mut *ctx.selection;
        ctx.document.without_recording(|document| {
            self.inner
                .apply(&mut CommandContext::new(document, selection))
        })
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.undo(ctx)
    }

    fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let selection = &mut *ctx.selection;
        ctx.document.without_recording(|document| {
            self.inner
                .redo(&mut CommandContext::new(document, selection))
        })
    }
}

/// A command that wrote a notes part, and what it replaced there. The part is
/// written from paragraphs that do not hold all of it, so undoing the command
/// alone left what the model does not know as the edit had it.
struct NotePartsCommand {
    inner: Box<dyn Command>,
    edits: Vec<crate::word_document::NotePartEdit>,
}

impl Command for NotePartsCommand {
    described_by_inner!();

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        ctx.document.begin_note_history();
        let result = self.inner.apply(ctx);
        self.edits = ctx.document.take_note_history().unwrap_or_default();
        result
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let before = ctx.document.note_parts_before(&self.edits);
        self.inner.undo(ctx)?;
        ctx.document.restore_note_parts(before);
        Ok(())
    }

    fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        ctx.document.begin_note_history();
        let result = self.inner.redo(ctx);
        // One that puts back a snapshot of the parts edits none itself.
        if let Some(edits) = ctx.document.take_note_history() {
            self.edits = edits;
        }
        result
    }
}

/// A command that turned 変更履歴の記録 on or off: undoing and redoing it
/// moves the switch with it.
struct RecordingSwitchCommand {
    inner: Box<dyn Command>,
}

impl Command for RecordingSwitchCommand {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn switches_recording(&self) -> bool {
        true
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.apply(ctx)
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.undo(ctx)
    }

    fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.redo(ctx)
    }

    fn should_record_history(&self) -> bool {
        self.inner.should_record_history()
    }

    fn history_render_footprint(&self) -> HistoryRenderFootprint {
        self.inner.history_render_footprint()
    }
}

/// Runs an undo or redo `step` of a command, keeping the document's recording
/// switch, in the session and in the file, and its author as they are now
/// unless the command `switches` them.
fn keeping_recording(
    ctx: &mut CommandContext<'_>,
    switches: bool,
    step: impl FnOnce(&mut CommandContext<'_>) -> CommandResult<()>,
) -> CommandResult<()> {
    if switches {
        return step(ctx);
    }
    let session = ctx.document.revision_session().cloned();
    let saved = ctx.document.saved_change_tracking_enabled();
    let result = step(ctx);
    ctx.document.set_revision_session(session);
    ctx.document
        .keep_saved_change_tracking(saved)
        .map_err(CommandError::Custom)?;
    result
}

/// Takes back `commands`, applied with nothing recorded to show a preview.
/// The snapshot one of them restores is from while recording was off.
pub fn undo_preview(
    commands: &mut [Box<dyn Command>],
    ctx: &mut CommandContext<'_>,
) -> CommandResult<()> {
    keeping_recording(ctx, false, |ctx| {
        commands
            .iter_mut()
            .rev()
            .try_for_each(|command| command.undo(ctx))
    })
}

/// Runs an undo or a redo as a whole: one that fails part-way leaves the
/// document and the selection as they were. Returns the first top-level body
/// element the step says it changed.
fn whole_step(
    ctx: &mut CommandContext<'_>,
    footprint: HistoryRenderFootprint,
    step: impl FnOnce(&mut CommandContext<'_>) -> CommandResult<()>,
) -> CommandResult<Option<usize>> {
    ensure_roundtrip_xml(ctx)?;
    let selection = *ctx.selection;
    // A header or footer edit swaps its parts only once it knows it can.
    let guarded = footprint != HistoryRenderFootprint::HeaderFooterStory;
    // Without a package there is nothing to read the model back from.
    let copy = (guarded && !ctx.document.has_package()).then(|| Box::new(ctx.document.clone()));
    let journaled = guarded && copy.is_none();
    if journaled {
        ctx.document.begin_step();
    }
    let result = step(ctx);
    // Nothing tells what such a step changes.
    let mut changed_from = copy.as_ref().map(|_| 0);
    if journaled {
        changed_from = ctx
            .document
            .end_step(result.is_ok())
            .map_err(CommandError::Custom)?;
    } else if let Some(copy) = copy.filter(|_| result.is_err()) {
        *ctx.document = *copy;
    }
    if result.is_err() {
        *ctx.selection = selection;
    }
    result.map(|()| changed_from)
}

/// Applies `command`, its formatting edits recorded as tracked changes
/// (`w:rPrChange`) while the document has a revision session open.
fn apply_tracking_formatting(
    command: &mut dyn Command,
    ctx: &mut CommandContext<'_>,
) -> CommandResult<()> {
    tracking_formatting(ctx, |ctx| command.apply(ctx))
}

/// Runs `step` with formatting edits recorded as tracked changes while the
/// document has a revision session open.
/// Builds the round-trip tree a deferred load left out before a command
/// touches the document: saving patches the tree, so an edit made without it
/// would reach the model and never the file.
#[inline]
fn ensure_roundtrip_xml(ctx: &mut CommandContext<'_>) -> CommandResult<()> {
    if ctx.document.raw_document.is_some() {
        return Ok(());
    }
    ctx.document
        .ensure_roundtrip_xml()
        .map(|_| ())
        .map_err(|error| CommandError::Custom(error.to_string()))
}

fn tracking_formatting(
    ctx: &mut CommandContext<'_>,
    step: impl FnOnce(&mut CommandContext<'_>) -> CommandResult<()>,
) -> CommandResult<()> {
    let stamp =
        ctx.document
            .recording_revision_session()
            .map(|session| text_edit::FormatRevisionStamp {
                author: session.author,
                date: session.date,
                next_id: ctx.document.revision_id_counter(),
            });
    let tracking = stamp.is_some();
    let (result, next_id) = text_edit::with_format_revision(stamp, || step(ctx));
    if let Some(next_id) = next_id.filter(|_| tracking) {
        if next_id > ctx.document.revision_id_counter() {
            ctx.document.restore_revision_id_counter(next_id);
        }
    }
    result
}

/// One undo step.
struct HistoryEntry {
    command: Box<dyn Command>,
    /// The recording switch and author the edit was made with. Redo gives the
    /// edit back as it was, whatever the switch has been set to since.
    recorded_with: Option<RevisionSession>,
    /// The first revision id the edit had to give. Redo gives the same ids
    /// again, whatever undoing a decision made of the counter since. `None`
    /// for an edit applied elsewhere, which redo does not make anew.
    first_revision_id: Option<u32>,
    /// Set while typing on at the caret goes into this step.
    typing: Option<TypingRun>,
    /// [`WordDocument::kept_bytes`] before the edit.
    kept_before: usize,
}

/// Typing pauses this long, in milliseconds, before the next character is a
/// step of its own.
#[allow(dead_code)]
const TYPING_PAUSE: f64 = 3000.0;

/// Where typing stopped, and when.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TypingRun {
    pub place: header_footer_edit::EditPlace,
    pub selection: Option<SelectionRange>,
    /// In milliseconds.
    pub at: f64,
}

/// Lightweight executor that owns the undo/redo stacks and orchestrates command
/// lifecycle.
#[derive(Default)]
pub struct CommandExecutor {
    undo_stack: Vec<HistoryEntry>, // newest command at the end
    redo_stack: Vec<HistoryEntry>,
    /// [`HistoryEntry::recorded_with`] of the edit being recorded.
    recording: Option<RevisionSession>,
    /// [`HistoryEntry::first_revision_id`] of the edit being recorded.
    first_revision_id: Option<u32>,
    /// Commands applied since [`CommandExecutor::begin_group`], in application
    /// order. While this is `Some`, `execute` collects here instead of pushing
    /// onto the undo stack.
    group: Option<Vec<Box<dyn Command>>>,
    /// Nesting depth of `begin_group`; only the outermost pair records.
    group_depth: usize,
    /// Set while a group puts something in place of what it takes out.
    is_replacing: bool,
    /// See [`CommandExecutor::formatting_new_text`].
    formats_new_text: bool,
    /// Counts history entries ever recorded. Unlike the stack depth it moves
    /// even once the history is full and the oldest entry falls off.
    recorded: u64,
    /// A synchronous provisional edit must not evict existing undo/redo entries.
    provisional_recording: bool,
    /// [`HistoryEntry::kept_before`] of the edit being recorded.
    kept_before: usize,
    /// In place of [`MAX_HISTORY_BYTES`].
    #[cfg(test)]
    byte_limit: Option<usize>,
    /// The caret behind the text the last command wrote at the end of what a
    /// field shows. Typing that goes on there is still in the field, where a
    /// caret put beside the field is not. An edit or a caret elsewhere ends it.
    caret_in_result: Option<TextPosition>,
    /// See [`CommandExecutor::discard_history`].
    discards_history: bool,
    /// The first top-level body element that the last undo or redo says it
    /// changed.
    step_changed_from: Option<usize>,
}

impl CommandExecutor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `edits`, whose formatting commands are for the text that the open
    /// group put in.
    pub fn formatting_new_text<R>(&mut self, edits: impl FnOnce(&mut Self) -> R) -> R {
        let outer = std::mem::replace(&mut self.formats_new_text, true);
        let result = edits(self);
        self.formats_new_text = outer;
        result
    }

    /// Executes a command and clears the redo stack.
    #[cfg_attr(feature = "otel", tracing::instrument(skip_all, fields(command_name = command.name())))]
    pub fn execute(
        &mut self,
        command: Box<dyn Command>,
        ctx: &mut CommandContext<'_>,
    ) -> CommandResult<()> {
        if self.group.is_none() || self.first_revision_id.is_none() {
            self.first_revision_id = Some(ctx.document.revision_id_counter());
            self.kept_before = ctx.document.kept_bytes();
        }
        let may_take_comments = command.takes_out_content()
            && !ctx.document.is_story_part
            && command
                .deleted_text()
                .is_none_or(|range| ctx.document.deletion_may_take_comments(range));
        let comments = may_take_comments
            .then(|| ctx.document.comments_anchored())
            .flatten();
        let moved = takes_ranges_with_text(command.as_ref())
            .then(|| ctx.document.moved_ranges())
            .flatten();
        let is_moved = moved.is_some();
        if is_moved {
            let first_revision_id = self.first_revision_id;
            self.begin_group();
            self.first_revision_id = first_revision_id;
        }
        let mut result = match comments {
            Some(before) => self.execute_with_comments(command, before, ctx),
            None => self.execute_and_record(command, ctx),
        };
        if let Some(before) = moved.filter(|_| result.is_ok()) {
            result = self.bring_back_ranges(before, ctx);
        }
        if is_moved {
            self.end_group();
        }
        if self.group.is_none() {
            self.first_revision_id = None;
        }
        self.drop_steps_past_byte_limit(ctx.document.kept_bytes());
        result
    }

    /// Drops the oldest steps, but not the newest, while the states kept since
    /// the oldest one take more than the limit. `kept` is what the document
    /// has kept so far.
    fn drop_steps_past_byte_limit(&mut self, kept: usize) {
        if self.provisional_recording {
            return;
        }
        #[cfg(test)]
        let limit = self.byte_limit.unwrap_or(MAX_HISTORY_BYTES);
        #[cfg(not(test))]
        let limit = MAX_HISTORY_BYTES;
        let last = self.undo_stack.len().saturating_sub(1);
        let dropped = self.undo_stack[..last]
            .iter()
            .take_while(|entry| kept.saturating_sub(entry.kept_before) > limit)
            .count();
        self.undo_stack.drain(..dropped);
    }

    /// Puts the comments and bookmarks of `before` that went with a recorded
    /// copy of their text back on the text it is a copy of, which the
    /// document still has, marked as deleted. Part of the edit that took the
    /// copy out.
    fn bring_back_ranges(
        &mut self,
        before: MovedRanges,
        ctx: &mut CommandContext<'_>,
    ) -> CommandResult<()> {
        let Some(lost) = ctx.document.lost_ranges(before) else {
            return Ok(());
        };
        let mut command =
            snapshot_edit::SnapshotEditCommand::new_if_changed("delete_text", move |document| {
                document.bring_back_ranges(&lost)
            });
        command.apply(ctx)?;
        if command.should_record_history() {
            self.record_applied(Box::new(command));
        }
        Ok(())
    }

    /// Executes `command` and, in the same step, deletes the comments of
    /// `before` whose text it took out for good, as Word does: what they say
    /// would stay in the file.
    fn execute_with_comments(
        &mut self,
        command: Box<dyn Command>,
        before: AnchoredComments,
        ctx: &mut CommandContext<'_>,
    ) -> CommandResult<()> {
        let first_revision_id = self.first_revision_id;
        self.begin_group();
        self.first_revision_id = first_revision_id;
        let is_deletion = command.is_deletion() && !self.is_replacing;
        let mut result = self.execute_and_record(command, ctx);
        if result.is_ok() {
            let gone = ctx.document.comments_without_text(&before, is_deletion);
            if !gone.is_empty() {
                let mut command = snapshot_edit::DeleteOrphanedCommentsCommand::new(gone);
                result = command.apply(ctx);
                if result.is_ok() {
                    self.record_applied(Box::new(command));
                }
            }
        }
        self.end_group();
        result
    }

    fn execute_and_record(
        &mut self,
        mut command: Box<dyn Command>,
        ctx: &mut CommandContext<'_>,
    ) -> CommandResult<()> {
        self.caret_in_result = None;
        ensure_roundtrip_xml(ctx)?;
        if self.formats_new_text
            && command.tracks_formatting()
            && ctx.document.revision_session().is_some()
        {
            command = Box::new(NewTextFormat { inner: command });
        }
        let before = if command.tracks_formatting() && ctx.document.revision_session().is_some() {
            ctx.document.snapshot_including_package().map(|snapshot| {
                let paragraphs = ctx.document.formatting_before();
                (snapshot, paragraphs, *ctx.selection)
            })
        } else {
            None
        };
        // 編集の制限: a restricted document refuses what its restriction
        // does not allow, outside the ranges everyone may edit.
        let at = ctx.selection.map(|selection| {
            let (start, _) = selection.normalized();
            (start.paragraph, start.offset)
        });
        ctx.document
            .restriction_allows(command.name(), at)
            .map_err(CommandError::Custom)?;
        if ctx.document.revision_session().is_some() && command.records_by_comparison(ctx.document)
        {
            if ctx.document.is_story_part {
                let selection = &mut *ctx.selection;
                ctx.document.without_recording(|document| {
                    command.apply(&mut CommandContext::new(document, selection))
                })?;
                self.record_applied(command);
                return Ok(());
            }
            self.recording = ctx.document.recording_revision_session();
            if let Some(command) = ComparedCommand::run(command, ctx)? {
                self.record_applied(Box::new(command));
            }
            return Ok(());
        }
        // With changes tracked, a paragraph formatting command's changes are
        // recorded as `w:pPrChange`s, which undo takes back out.
        let paragraph_formats = ctx
            .document
            .revision_session()
            .filter(|_| crate::word_document::PARAGRAPH_FORMAT_COMMANDS.contains(&command.name()))
            .map(|_| ctx.document.paragraph_formats());
        let recording = ctx.document.revision_session().is_some();
        let session = ctx.document.recording_revision_session();
        ctx.document.begin_note_history();
        if let Err(error) = apply_tracking_formatting(command.as_mut(), ctx) {
            ctx.document.take_note_history();
            return Err(error);
        }
        if ctx.document.revision_session().is_some() != recording {
            command = Box::new(RecordingSwitchCommand { inner: command });
        }
        if let Some(before) = paragraph_formats {
            let session = ctx
                .document
                .recording_revision_session()
                .unwrap_or_default();
            let records = ctx.document.track_paragraph_format_changes(
                before,
                session.author.as_deref(),
                session.date.as_deref(),
            );
            if !records.is_empty() {
                command = Box::new(TrackedParagraphFormats {
                    inner: command,
                    records,
                });
            }
        }
        if let Some((before, paragraphs, selection_before)) = before {
            if let Some((document, raw)) = before.story() {
                if let Err(error) =
                    ctx.document
                        .record_formatting_changes(&paragraphs, &document, &raw)
                {
                    ctx.document.restore_snapshot(before);
                    *ctx.selection = selection_before;
                    return Err(CommandError::Custom(error));
                }
            }
            if !command.should_record_history() {
                return Ok(());
            }
            command = Box::new(TrackedFormattingCommand {
                name: command.name(),
                footprint: command.history_render_footprint(),
                other: Some(Box::new(before)),
                selection_before,
                selection_after: *ctx.selection,
            });
        }
        if let Some(edits) = ctx.document.take_note_history() {
            command = Box::new(NotePartsCommand {
                inner: command,
                edits,
            });
        }
        if command.should_record_history() && !self.discards_history {
            let command = Box::new(ViewedCommand {
                inner: command,
                left_out: ctx.document.left_out_of_layout().flags(),
            });
            self.recording = session;
            self.record_applied(command);
        }
        Ok(())
    }

    /// Records an edit that is already in the document as the newest step.
    pub(crate) fn record_applied(&mut self, command: Box<dyn Command>) {
        if let Some(group) = self.group.as_mut() {
            group.push(command);
        } else {
            self.record(command);
        }
    }

    pub(crate) fn caret_in_result(&self) -> Option<TextPosition> {
        self.caret_in_result
    }

    pub(crate) fn set_caret_in_result(&mut self, caret: Option<TextPosition>) {
        self.caret_in_result = caret;
    }

    fn record(&mut self, command: Box<dyn Command>) {
        self.recorded += 1;
        self.undo_stack.push(HistoryEntry {
            command,
            recorded_with: self.recording.clone(),
            first_revision_id: self.first_revision_id.take(),
            typing: None,
            kept_before: self.kept_before,
        });
        if !self.provisional_recording {
            if self.undo_stack.len() > MAX_UNDO_HISTORY {
                let overflow = self.undo_stack.len() - MAX_UNDO_HISTORY;
                self.undo_stack.drain(0..overflow);
            }
            self.redo_stack.clear();
        }
    }

    /// Brackets a synchronous edit which will be retracted. Its undo entry may
    /// temporarily exceed the history limit, and existing redo entries survive.
    /// A subsequent ordinary edit commits the usual limit/redo invalidation.
    pub fn set_provisional_recording(&mut self, provisional: bool) {
        self.provisional_recording = provisional;
    }

    /// Records none of the commands executed from here on, and lets them skip
    /// their own backups. For a caller that keeps the document as it was
    /// before them all, and puts it back when one fails.
    // The headless core compiles this file without the visual editor, the only
    // caller.
    #[allow(dead_code)]
    pub(crate) fn discard_history(&mut self, discard: bool) {
        self.discards_history = discard;
    }

    pub(crate) fn discards_history(&self) -> bool {
        self.discards_history
    }

    /// Starts collecting the commands executed from here on into one undo
    /// step. Word's table ribbon acts on the whole selected cell range, which
    /// jade applies as one command per row/cell; without a group each of those
    /// would need its own Ctrl+Z. Calls nest, and only the outermost pair
    /// records.
    pub fn begin_group(&mut self) {
        self.group_depth += 1;
        if self.group.is_none() {
            self.group = Some(Vec::new());
            self.first_revision_id = None;
        }
    }

    /// Opens a group whose later commands put something in place of what its
    /// first ones take out, so the comments there stay.
    #[allow(
        dead_code,
        reason = "document-core compiles without the canvas selection path"
    )]
    pub(crate) fn begin_replacement(&mut self) {
        self.begin_group();
        self.is_replacing = true;
    }

    /// Whether the commands applied now are recorded as one history entry.
    pub(crate) fn is_grouping(&self) -> bool {
        self.group.is_some()
    }

    /// Closes the group opened by [`CommandExecutor::begin_group`] and records
    /// it as a single history entry (a lone command is recorded as itself, and
    /// a group that applied nothing records nothing).
    pub fn end_group(&mut self) {
        self.group_depth = self.group_depth.saturating_sub(1);
        if self.group_depth > 0 {
            return;
        }
        self.is_replacing = false;
        let Some(children) = self.group.take() else {
            return;
        };
        match children.len() {
            0 => {}
            1 => {
                let command = children.into_iter().next().expect("one child");
                self.record(command);
            }
            _ => self.record(Box::new(composite::CompositeCommand::from_applied(
                children,
            ))),
        }
    }

    /// Rolls the open group back and closes it. Used when a command in the
    /// middle of a batch fails: the ones that already ran must come back off
    /// the document, since the caller reports the whole batch as rejected.
    pub fn abort_group(&mut self, ctx: &mut CommandContext<'_>) {
        self.group_depth = 0;
        self.is_replacing = false;
        let Some(mut children) = self.group.take() else {
            return;
        };
        while let Some(mut command) = children.pop() {
            let _ = command.undo(ctx);
        }
    }

    /// Runs `edit`, which may make several steps, and takes back all of them
    /// when it fails: an edit that is refused leaves the document, and what
    /// can be done again, as they were.
    pub(crate) fn all_or_nothing<T, E>(
        &mut self,
        document: &mut WordDocument,
        selection: &mut Option<SelectionRange>,
        edit: impl FnOnce(&mut Self, &mut WordDocument, &mut Option<SelectionRange>) -> Result<T, E>,
    ) -> Result<T, E> {
        let selection_before = *selection;
        let recorded = self.recorded;
        let grouped = self.group.as_ref().map_or(0, Vec::len);
        let redo = if self.group.is_none() && !self.provisional_recording {
            std::mem::take(&mut self.redo_stack)
        } else {
            Vec::new()
        };
        let result = edit(self, document, selection);
        if result.is_err() {
            let ctx = &mut CommandContext::new(document, selection);
            while self
                .group
                .as_ref()
                .is_some_and(|group| group.len() > grouped)
            {
                if let Some(mut command) = self.group.as_mut().and_then(Vec::pop) {
                    let _ = command.undo(ctx);
                }
            }
            for _ in recorded..self.recorded {
                let _ = self.retract_last(ctx);
            }
            *selection = selection_before;
        }
        if self.redo_stack.is_empty() && (result.is_err() || self.recorded == recorded) {
            self.redo_stack = redo;
        }
        result
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Current number of undoable steps. Lets callers detect no-op commands:
    /// a command that succeeds without changing the document records no
    /// history, so the depth stays put.
    pub fn undo_depth(&self) -> usize {
        self.undo_stack.len()
    }

    /// Changes whenever an edit is recorded in the history.
    pub fn history_revision(&self) -> u64 {
        self.recorded
    }

    /// Whether text typed at `from` goes into the newest step: typing made it,
    /// stopped there, and has not paused since.
    #[allow(dead_code)]
    pub(crate) fn continues_typing(&self, from: &TypingRun) -> bool {
        self.group.is_none()
            && self
                .undo_stack
                .last()
                .and_then(|entry| entry.typing.as_ref())
                .is_some_and(|run| {
                    run.place == from.place
                        && run.selection == from.selection
                        && (0.0..TYPING_PAUSE).contains(&(from.at - run.at))
                })
    }

    /// Notes that typing made the one step recorded since
    /// `previous_revision`, and stopped at `end`. With `continues`, the step
    /// joins the one before it.
    #[allow(dead_code)]
    pub(crate) fn record_typing(
        &mut self,
        previous_revision: u64,
        continues: bool,
        end: TypingRun,
    ) {
        if self.recorded != previous_revision.saturating_add(1) || self.group.is_some() {
            return;
        }
        if continues {
            self.join_latest_undo(previous_revision);
        }
        if let Some(entry) = self.undo_stack.last_mut() {
            entry.typing = Some(end);
        }
    }

    /// The caret moved: what is typed next is a step of its own.
    pub(crate) fn end_typing(&mut self) {
        if let Some(entry) = self.undo_stack.last_mut() {
            entry.typing = None;
        }
    }

    /// Joins the newly recorded entry to its predecessor only if exactly one
    /// entry has been recorded since `previous_revision`. The caller must
    /// establish that both edits belong to the same user action (typing).
    pub fn join_latest_undo(&mut self, previous_revision: u64) -> bool {
        if self.recorded != previous_revision.saturating_add(1)
            || self.group.is_some()
            || !self.redo_stack.is_empty()
            || self.provisional_recording
        {
            return false;
        }
        let author = |entry: &HistoryEntry| {
            entry
                .recorded_with
                .as_ref()
                .map(|session| session.author.clone())
        };
        let [.., previous, newest] = self.undo_stack.as_slice() else {
            return false;
        };
        // Typing on either side of the recording switch is two steps.
        if author(previous) != author(newest) {
            return false;
        }
        let newest = self.undo_stack.pop().expect("two history entries");
        let mut previous = self.undo_stack.pop().expect("previous history entry");
        if let Err(newest) = previous.command.append_history_command(newest.command) {
            previous.command = Box::new(composite::CompositeCommand::from_applied(vec![
                previous.command,
                newest,
            ]));
        }
        self.undo_stack.push(previous);
        true
    }

    /// Notes that the entry recorded since `previous_revision` changed nothing
    /// before paragraph `index`, so its undo and redo may lay the document out
    /// from there. An entry that already names a smaller range keeps it.
    pub fn limit_latest_render_footprint(&mut self, previous_revision: u64, index: usize) {
        if self.recorded != previous_revision.saturating_add(1)
            || self.next_undo_render_footprint() != Some(HistoryRenderFootprint::Structural)
        {
            return;
        }
        if let Some(mut entry) = self.undo_stack.pop() {
            entry.command = Box::new(RenderedFromCommand {
                inner: entry.command,
                from: Some(index),
                changed: None,
            });
            self.undo_stack.push(entry);
        }
    }

    /// Notes that the entry recorded since `previous_revision` changed only
    /// the paragraphs in `changed`, so its undo and redo may keep what is
    /// known about the rest of the document.
    pub fn note_latest_changed_paragraphs(
        &mut self,
        previous_revision: u64,
        changed: ChangedParagraphs,
    ) {
        if self.recorded != previous_revision.saturating_add(1) {
            return;
        }
        if let Some(mut entry) = self.undo_stack.pop() {
            entry.command = Box::new(RenderedFromCommand {
                inner: entry.command,
                from: None,
                changed: Some(changed),
            });
            self.undo_stack.push(entry);
        }
    }

    /// Paragraphs the next undo changes, if noted.
    pub fn next_undo_changed_paragraphs(&self) -> Option<ChangedParagraphs> {
        self.undo_stack.last()?.command.changed_paragraphs()
    }

    /// Paragraphs the next redo changes, if noted.
    pub fn next_redo_changed_paragraphs(&self) -> Option<ChangedParagraphs> {
        self.redo_stack.last()?.command.changed_paragraphs()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn next_undo_name(&self) -> Option<&'static str> {
        self.undo_stack.last().map(|entry| entry.command.name())
    }

    /// Where the next undo leaves the user when it takes back an edit made in
    /// a header or footer; see [`Command::place_after_undo`].
    #[allow(dead_code)]
    pub(crate) fn next_undo_place(&self) -> Option<header_footer_edit::EditPlace> {
        self.undo_stack.last()?.command.place_after_undo()
    }

    #[allow(dead_code)]
    pub(crate) fn next_redo_place(&self) -> Option<header_footer_edit::EditPlace> {
        self.redo_stack.last()?.command.place_after_redo()
    }

    /// Render footprint of the newest recorded edit. Callers inspecting an
    /// edit they just applied must also check that [`Self::history_revision`]
    /// advanced, since a no-op can leave an older entry at the top.
    pub fn next_undo_render_footprint(&self) -> Option<HistoryRenderFootprint> {
        self.undo_stack
            .last()
            .map(|entry| entry.command.history_render_footprint())
    }

    pub fn next_redo_name(&self) -> Option<&'static str> {
        self.redo_stack.last().map(|entry| entry.command.name())
    }

    /// Render footprint of the edit at the top of the redo stack.
    pub fn next_redo_render_footprint(&self) -> Option<HistoryRenderFootprint> {
        self.redo_stack
            .last()
            .map(|entry| entry.command.history_render_footprint())
    }

    pub fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<bool> {
        Ok(self.undo_with_footprint(ctx)?.is_some())
    }

    pub fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<bool> {
        Ok(self.redo_with_footprint(ctx)?.is_some())
    }

    /// Forgets the newest redo entry: an undo that only took back a
    /// provisional edit, such as a gallery preview.
    pub fn discard_newest_redo(&mut self) {
        self.redo_stack.pop();
    }

    /// Reverts the newest history entry and forgets it, leaving the redo
    /// history alone. For edits that were only ever provisional, like the
    /// live preview of a table border drag.
    pub fn retract_last(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<bool> {
        self.caret_in_result = None;
        let Some(HistoryEntry { mut command, .. }) = self.undo_stack.pop() else {
            return Ok(false);
        };
        let switches = command.switches_recording();
        keeping_recording(ctx, switches, |ctx| command.undo(ctx))?;
        Ok(true)
    }

    /// Like [`undo`], but also returns the paragraph-level render footprint of
    /// the reverted command so the caller can select the incremental fast path.
    /// The footprint is captured *before* `undo` runs, because undoing consumes
    /// the command's recorded backup state.
    pub fn undo_with_footprint(
        &mut self,
        ctx: &mut CommandContext<'_>,
    ) -> CommandResult<Option<HistoryRenderFootprint>> {
        self.caret_in_result = None;
        let Some(mut entry) = self.undo_stack.pop() else {
            return Ok(None);
        };
        let command = entry.command.as_mut();
        let footprint = command.history_render_footprint();
        let switches = command.switches_recording();
        let undone = whole_step(ctx, footprint, |ctx| {
            keeping_recording(ctx, switches, |ctx| command.undo(ctx))
        });
        match undone {
            Ok(changed_from) => self.step_changed_from = changed_from,
            Err(error) => {
                self.undo_stack.push(entry);
                return Err(error);
            }
        }
        entry.typing = None;
        self.redo_stack.push(entry);
        // What is typed after an undo is a step of its own.
        self.end_typing();
        Ok(Some(footprint))
    }

    /// The first paragraph that the last undo or redo can have laid out anew,
    /// as far as its command says. A [`HistoryRenderFootprint::Structural`]
    /// one can change text anywhere, so the selection does not tell where.
    #[allow(
        dead_code,
        reason = "document-core compiles without the canvas selection path"
    )]
    pub(crate) fn step_changed_paragraph(&self, document: &WordDocument) -> Option<usize> {
        // The element before the changed one can be drawn with it, as a border
        // or a deleted mark asks.
        let element = self.step_changed_from?.saturating_sub(1);
        Some(document.surface_at_or_before_element(element))
    }

    /// Like [`redo`], but also returns the paragraph-level render footprint of
    /// the re-applied command.
    pub fn redo_with_footprint(
        &mut self,
        ctx: &mut CommandContext<'_>,
    ) -> CommandResult<Option<HistoryRenderFootprint>> {
        self.caret_in_result = None;
        let Some(mut entry) = self.redo_stack.pop() else {
            return Ok(None);
        };
        let command = entry.command.as_mut();
        let footprint = command.history_render_footprint();
        let switches = command.switches_recording();
        let recorded_with = entry.recorded_with.clone();
        let first_revision_id = entry.first_revision_id;
        let redone = whole_step(ctx, footprint, |ctx| {
            if let Some(id) = first_revision_id {
                ctx.document.restore_revision_id_counter(id);
            }
            keeping_recording(ctx, switches, |ctx| {
                if !switches {
                    ctx.document.set_revision_session(recorded_with);
                }
                tracking_formatting(ctx, |ctx| command.redo(ctx))
            })
        });
        match redone {
            Ok(changed_from) => self.step_changed_from = changed_from,
            Err(error) => {
                self.redo_stack.push(entry);
                return Err(error);
            }
        }
        if command.should_record_history() {
            self.undo_stack.push(entry);
        }
        Ok(Some(footprint))
    }
}

/// An applied command, and what the view it ran in left out
/// ([`crate::word_document::LeftOutOfLayout`]): many edits keep what the view
/// hides, so running again in another view would change other text.
struct ViewedCommand {
    inner: Box<dyn Command>,
    left_out: u8,
}

impl Command for ViewedCommand {
    fn append_history_command(
        &mut self,
        command: Box<dyn Command>,
    ) -> Result<(), Box<dyn Command>> {
        self.inner.append_history_command(command)
    }

    described_by_inner!();

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.apply(ctx)
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.undo(ctx)
    }

    fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let view = ctx.document.left_out_of_layout();
        view.as_in(self.left_out, || self.inner.redo(ctx))
    }
}

/// An applied command with what is known about its reach; see
/// [`CommandExecutor::limit_latest_render_footprint`] and
/// [`CommandExecutor::note_latest_changed_paragraphs`]. Both are `None` once
/// another edit joined this entry.
struct RenderedFromCommand {
    inner: Box<dyn Command>,
    /// Nothing before this paragraph changed.
    from: Option<usize>,
    /// Nothing but these paragraphs changed.
    changed: Option<ChangedParagraphs>,
}

impl Command for RenderedFromCommand {
    fn append_history_command(
        &mut self,
        command: Box<dyn Command>,
    ) -> Result<(), Box<dyn Command>> {
        self.inner.append_history_command(command)?;
        self.from = None;
        self.changed = None;
        Ok(())
    }

    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn tracks_formatting(&self) -> bool {
        self.inner.tracks_formatting()
    }

    fn is_deletion(&self) -> bool {
        self.inner.is_deletion()
    }

    fn records_by_comparison(&self, document: &WordDocument) -> bool {
        self.inner.records_by_comparison(document)
    }

    fn switches_recording(&self) -> bool {
        self.inner.switches_recording()
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.apply(ctx)
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.undo(ctx)
    }

    fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.redo(ctx)
    }

    fn should_record_history(&self) -> bool {
        self.inner.should_record_history()
    }

    fn history_render_footprint(&self) -> HistoryRenderFootprint {
        self.from.map_or_else(
            || self.inner.history_render_footprint(),
            |index| HistoryRenderFootprint::FromParagraph { index },
        )
    }

    fn changed_paragraphs(&self) -> Option<ChangedParagraphs> {
        self.changed.or_else(|| self.inner.changed_paragraphs())
    }
}

/// `command`, given a range of the model's text, leaving and going back to
/// `selection`, the same range in document offsets.
pub(crate) fn keep_selected(
    selection: SelectionRange,
    command: impl Command + 'static,
) -> Box<dyn Command> {
    Box::new(KeepsSelection {
        inner: Box::new(command),
        selection,
    })
}

struct KeepsSelection {
    inner: Box<dyn Command>,
    selection: SelectionRange,
}

impl Command for KeepsSelection {
    described_by_inner!();

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        ctx.document.set_formatted_range(Some(self.selection));
        let applied = self.inner.apply(ctx);
        ctx.document.set_formatted_range(None);
        applied?;
        *ctx.selection = Some(self.selection);
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.inner.undo(ctx)?;
        *ctx.selection = Some(self.selection);
        Ok(())
    }

    fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        ctx.document.set_formatted_range(Some(self.selection));
        let applied = self.inner.redo(ctx);
        ctx.document.set_formatted_range(None);
        applied?;
        *ctx.selection = Some(self.selection);
        Ok(())
    }
}

/// Swaps the document with the state on the other side of an edit, which then
/// holds the document's. Both sides keep the element ids the steps next to
/// them were recorded with.
pub(crate) fn exchange_snapshot(
    other: &mut Option<Box<WordDocumentSnapshot>>,
    ctx: &mut CommandContext<'_>,
) -> CommandResult<()> {
    let state = other
        .take()
        .ok_or_else(|| CommandError::Custom("the edit's snapshot is missing".into()))?;
    let replaced = ctx
        .document
        .exchange_snapshot(*state)
        .ok_or(CommandError::DocumentUnavailable)?;
    *other = Some(Box::new(replaced));
    Ok(())
}

/// A command whose changes were marked by comparing the stories before and
/// after it. Undo and redo exchange the document: the marks were made by
/// writing the XML anew.
struct ComparedCommand {
    name: &'static str,
    /// The document before the edit, or after it once it is undone. Undo and
    /// redo exchange the two: a copy kept past an undo names the elements of an
    /// earlier step by ids that step's redo has since replaced.
    other: Option<Box<WordDocumentSnapshot>>,
    selection_before: Option<SelectionRange>,
    selection_after: Option<SelectionRange>,
}

impl ComparedCommand {
    /// Applies `inner`; `None` when it has nothing to record.
    fn run(
        mut inner: Box<dyn Command>,
        ctx: &mut CommandContext<'_>,
    ) -> CommandResult<Option<Self>> {
        let before = ctx
            .document
            .snapshot_for_replacement()
            .ok_or(CommandError::DocumentUnavailable)?;
        let selection_before = *ctx.selection;
        let mut selection = selection_before;
        let result = ctx
            .document
            .recording_by_comparison(&mut selection, |document, selection| {
                let applied = inner.apply(&mut CommandContext::new(document, selection));
                document.close_note_edit();
                applied
            });
        if let Err(error) = result {
            ctx.document.restore_snapshot(before);
            *ctx.selection = selection_before;
            return Err(error);
        }
        *ctx.selection = selection;
        Ok(inner.should_record_history().then(|| Self {
            name: inner.name(),
            other: Some(Box::new(before)),
            selection_before,
            selection_after: selection,
        }))
    }
}

impl Command for ComparedCommand {
    fn name(&self) -> &'static str {
        self.name
    }

    /// Only ever reached as a redo.
    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        exchange_snapshot(&mut self.other, ctx)?;
        *ctx.selection = self.selection_after;
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        exchange_snapshot(&mut self.other, ctx)?;
        *ctx.selection = self.selection_before;
        Ok(())
    }
}

/// Formatting revisions must undo both the formatting and its OOXML record.
struct TrackedFormattingCommand {
    name: &'static str,
    footprint: HistoryRenderFootprint,
    /// See [`ComparedCommand::other`].
    other: Option<Box<WordDocumentSnapshot>>,
    selection_before: Option<SelectionRange>,
    selection_after: Option<SelectionRange>,
}

impl Command for TrackedFormattingCommand {
    fn name(&self) -> &'static str {
        self.name
    }
    fn history_render_footprint(&self) -> HistoryRenderFootprint {
        self.footprint
    }
    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        exchange_snapshot(&mut self.other, ctx)?;
        *ctx.selection = self.selection_after;
        Ok(())
    }
    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        exchange_snapshot(&mut self.other, ctx)?;
        *ctx.selection = self.selection_before;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::insert_text::InsertTextCommand;
    use crate::commands::snapshot_edit::PackageSnapshotCommand;
    use crate::document::{Body, BodyElement, Document, Paragraph, Run};
    use jade_docx_layout::selection::{SelectionRange, TextPosition};

    fn sample_document(text: &str) -> WordDocument {
        let paragraph = Paragraph {
            runs: vec![Run {
                text: text.to_string(),
                properties: None,
                image: None,
                text_box: None,
                math: None,
                field: None,
                hyperlink: None,
                node_id: None,
                text_node_id: None,
                text_controls: None,
                revision_node_id: None,
                comment_reference_ids: Vec::new(),
                footnote_reference_ids: Vec::new(),
                endnote_reference_ids: Vec::new(),
                note_separator: None,
                has_footnote_ref: false,
                has_endnote_ref: false,
                revision: None,
            }],
            properties: None,
            node_id: None,
            comment_ranges: Vec::new(),
            comment_markers: Vec::new(),
        };

        WordDocument::from_document(Document {
            body: Some(Body {
                elements: vec![BodyElement::from_paragraph(paragraph)],
            }),
            ..Document::default()
        })
    }

    #[test]
    fn tracked_formatting_undo_redo_restores_revisions_and_keeps_current_session() {
        use crate::commands::set_bold::SetBoldCommand;
        use crate::word_document::RevisionSession;

        let bytes = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../hello.docx"),
        )
        .unwrap();
        let mut document =
            futures::executor::block_on(WordDocument::load(&bytes, &crate::Options::default()))
                .unwrap();
        document.set_revision_session(Some(RevisionSession {
            author: Some("Reviewer".into()),
            ..RevisionSession::default()
        }));
        let range = SelectionRange {
            anchor: TextPosition {
                paragraph: 0,
                offset: 0,
            },
            focus: TextPosition {
                paragraph: 0,
                offset: 5,
            },
        };
        let mut selection = Some(range);
        let mut executor = CommandExecutor::new();
        executor
            .execute(
                Box::new(SetBoldCommand::new(range, true)),
                &mut CommandContext::new(&mut document, &mut selection),
            )
            .unwrap();
        let revisions = document.formatting_revision_snapshots();
        assert_eq!(revisions.len(), 1);
        assert_eq!(revisions[0].kind, "runFormat");
        // Switching tracking off must not be undone along with a format edit.
        document.set_revision_session(None);
        executor
            .undo(&mut CommandContext::new(&mut document, &mut selection))
            .unwrap();
        assert!(document.formatting_revision_snapshots().is_empty());
        assert!(document.revision_session().is_none());
        assert_eq!(selection, Some(range));
        executor
            .redo(&mut CommandContext::new(&mut document, &mut selection))
            .unwrap();
        let redone = document.formatting_revision_snapshots();
        assert_eq!(redone.len(), 1);
        assert_eq!(redone[0].id, revisions[0].id);
        assert!(document.revision_session().is_none());
        assert_eq!(selection, Some(range));
    }

    #[test]
    fn execute_populates_undo_stack_and_clears_redo() {
        let mut document = sample_document("Hello");
        let mut selection = Some(SelectionRange::collapsed(TextPosition {
            paragraph: 0,
            offset: 5,
        }));
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let mut executor = CommandExecutor::new();

        executor
            .execute(
                Box::new(InsertTextCommand::new(
                    SelectionRange::collapsed(TextPosition {
                        paragraph: 0,
                        offset: 5,
                    }),
                    " world".to_string(),
                    None,
                )),
                &mut ctx,
            )
            .expect("execute insert text");

        assert!(executor.can_undo());
        assert!(!executor.can_redo());

        // Pushing another command should clear redo stack.
        executor.redo_stack.push(HistoryEntry {
            command: Box::new(InsertTextCommand::new(
                SelectionRange::collapsed(TextPosition {
                    paragraph: 0,
                    offset: 11,
                }),
                "!".to_string(),
                None,
            )),
            recorded_with: None,
            first_revision_id: None,
            typing: None,
            kept_before: 0,
        });

        executor
            .execute(
                Box::new(InsertTextCommand::new(
                    SelectionRange::collapsed(TextPosition {
                        paragraph: 0,
                        offset: 6,
                    }),
                    "beautiful ".to_string(),
                    None,
                )),
                &mut ctx,
            )
            .expect("execute second insert");

        assert!(executor.can_undo());
        assert!(
            !executor.can_redo(),
            "redo stack should be cleared after execute"
        );
    }

    #[test]
    fn undo_and_redo_restore_document_state() {
        let mut document = sample_document("Hello");
        let mut selection = Some(SelectionRange::collapsed(TextPosition {
            paragraph: 0,
            offset: 5,
        }));
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let mut executor = CommandExecutor::new();

        executor
            .execute(
                Box::new(InsertTextCommand::new(
                    SelectionRange::collapsed(TextPosition {
                        paragraph: 0,
                        offset: 5,
                    }),
                    " world".to_string(),
                    None,
                )),
                &mut ctx,
            )
            .expect("execute insert");

        assert!(executor.can_undo());
        assert!(!executor.can_redo());

        assert!(executor.undo(&mut ctx).expect("undo should succeed"));
        assert!(!executor.can_undo());
        assert!(executor.can_redo());

        let text_after_undo = ctx
            .document
            .paragraph(0)
            .expect("paragraph 0 exists")
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>();
        assert_eq!(text_after_undo, "Hello");

        assert!(executor.redo(&mut ctx).expect("redo should succeed"));
        assert!(executor.can_undo());

        let text_after_redo = ctx
            .document
            .paragraph(0)
            .expect("paragraph 0 exists")
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>();
        assert_eq!(text_after_redo, "Hello world");
    }

    #[test]
    fn the_oldest_steps_go_when_the_states_kept_take_too_much() {
        let mut document = sample_document("Hello");
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let mut executor = CommandExecutor::new();
        let insert = || {
            let caret = SelectionRange::collapsed(TextPosition::new(0, 5));
            Box::new(PackageSnapshotCommand::wrapping(Box::new(
                InsertTextCommand::new(caret, "!".into(), None),
            ))) as Box<dyn Command>
        };
        for _ in 0..3 {
            executor.execute(insert(), &mut ctx).unwrap();
        }
        assert_eq!(executor.undo_depth(), 3);
        executor.byte_limit = Some(0);
        executor.execute(insert(), &mut ctx).unwrap();
        assert_eq!(executor.undo_depth(), 1);
        assert!(executor.undo(&mut ctx).unwrap());
        let text = |ctx: &CommandContext| ctx.document.paragraph(0).unwrap().runs[0].text.clone();
        assert_eq!(text(&ctx), "Hello!!!");
        assert!(executor.redo(&mut ctx).unwrap());
        assert_eq!(text(&ctx), "Hello!!!!");
    }

    #[test]
    fn provisional_history_keeps_redo_and_the_oldest_undo_at_capacity() {
        let mut document = sample_document("Hello");
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let mut executor = CommandExecutor::new();
        let insert = || {
            Box::new(InsertTextCommand::new(
                SelectionRange::collapsed(TextPosition {
                    paragraph: 0,
                    offset: 5,
                }),
                "!".into(),
                None,
            )) as Box<dyn Command>
        };
        for _ in 0..MAX_UNDO_HISTORY {
            executor.execute(insert(), &mut ctx).unwrap();
        }
        executor.undo(&mut ctx).unwrap();
        assert!(executor.can_redo());
        executor.set_provisional_recording(true);
        executor.execute(insert(), &mut ctx).unwrap();
        executor.set_provisional_recording(false);
        executor.undo(&mut ctx).unwrap();
        executor.discard_newest_redo();
        assert!(executor.can_redo());
        executor.redo(&mut ctx).unwrap();
        assert_eq!(executor.undo_depth(), MAX_UNDO_HISTORY);
        // With a full history, even one provisional edit must not drop its oldest entry.
        executor.set_provisional_recording(true);
        executor.execute(insert(), &mut ctx).unwrap();
        executor.set_provisional_recording(false);
        executor.undo(&mut ctx).unwrap();
        executor.discard_newest_redo();
        assert_eq!(executor.undo_depth(), MAX_UNDO_HISTORY);
        assert!(!executor.can_redo());
        for _ in 0..MAX_UNDO_HISTORY {
            assert!(executor.undo(&mut ctx).unwrap());
        }
        assert!(!executor.can_undo());
        let text: String = ctx
            .document
            .paragraph(0)
            .unwrap()
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect();
        assert_eq!(text, "Hello");
    }

    #[test]
    fn ordinary_edit_after_provisional_recording_invalidates_redo_and_bounds_history() {
        let mut document = sample_document("Hello");
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let mut executor = CommandExecutor::new();
        let insert = || {
            Box::new(InsertTextCommand::new(
                SelectionRange::collapsed(TextPosition {
                    paragraph: 0,
                    offset: 5,
                }),
                "!".into(),
                None,
            )) as Box<dyn Command>
        };
        for _ in 0..MAX_UNDO_HISTORY {
            executor.execute(insert(), &mut ctx).unwrap();
        }
        executor.undo(&mut ctx).unwrap();
        executor.set_provisional_recording(true);
        executor.execute(insert(), &mut ctx).unwrap();
        executor.set_provisional_recording(false);
        assert!(executor.can_redo());
        executor.execute(insert(), &mut ctx).unwrap();
        assert!(!executor.can_redo());
        assert_eq!(executor.undo_depth(), MAX_UNDO_HISTORY);
    }

    #[test]
    fn retract_last_reverts_the_newest_entry_without_offering_a_redo() {
        let mut document = sample_document("Hello");
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let mut executor = CommandExecutor::new();
        let insert = |offset: usize, text: &str| {
            Box::new(InsertTextCommand::new(
                SelectionRange::collapsed(TextPosition {
                    paragraph: 0,
                    offset,
                }),
                text.to_string(),
                None,
            ))
        };

        executor
            .execute(insert(5, " world"), &mut ctx)
            .expect("execute first insert");
        executor.undo(&mut ctx).expect("undo first insert");
        let revision = executor.history_revision();
        executor
            .execute(insert(5, "!"), &mut ctx)
            .expect("execute provisional insert");
        assert_ne!(executor.history_revision(), revision);

        assert!(executor.retract_last(&mut ctx).expect("retract"));
        let text = ctx
            .document
            .paragraph(0)
            .expect("paragraph 0 exists")
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect::<String>();
        assert_eq!(text, "Hello");
        assert!(!executor.can_undo());
        // The provisional edit is gone for good; executing it had already
        // replaced the earlier redo entry, as any new edit does.
        assert!(!executor.can_redo());
        assert!(!executor.retract_last(&mut ctx).expect("nothing to retract"));
    }

    /// A command that does not override `history_render_footprint` must default
    /// to `Structural`, keeping unknown/structural edits on the full-render path.
    struct NoopCommand;
    impl Command for NoopCommand {
        fn name(&self) -> &'static str {
            "noop"
        }
        fn apply(&mut self, _ctx: &mut CommandContext<'_>) -> CommandResult<()> {
            Ok(())
        }
        fn undo(&mut self, _ctx: &mut CommandContext<'_>) -> CommandResult<()> {
            Ok(())
        }
    }

    #[test]
    fn default_footprint_is_structural() {
        assert_eq!(
            NoopCommand.history_render_footprint(),
            HistoryRenderFootprint::Structural,
        );
    }

    #[test]
    fn a_limited_footprint_covers_only_the_entry_it_was_recorded_for() {
        let mut document = sample_document("Hello");
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let mut executor = CommandExecutor::new();
        let from = Some(HistoryRenderFootprint::FromParagraph { index: 3 });

        let before = executor.history_revision();
        executor.limit_latest_render_footprint(before, 3);
        assert_eq!(executor.next_undo_render_footprint(), None);
        executor.execute(Box::new(NoopCommand), &mut ctx).unwrap();
        executor.limit_latest_render_footprint(before, 3);
        assert_eq!(executor.undo_with_footprint(&mut ctx).unwrap(), from);
        assert_eq!(executor.redo_with_footprint(&mut ctx).unwrap(), from);

        // An edit that recorded nothing leaves the entry before it alone, and
        // one that joins it can reach further.
        executor.limit_latest_render_footprint(executor.history_revision(), 1);
        assert_eq!(executor.next_undo_render_footprint(), from);
        let before = executor.history_revision();
        executor.execute(Box::new(NoopCommand), &mut ctx).unwrap();
        assert!(executor.join_latest_undo(before));
        assert_eq!(
            executor.next_undo_render_footprint(),
            Some(HistoryRenderFootprint::Structural)
        );
    }

    #[test]
    fn noted_paragraphs_cover_only_the_entry_they_were_noted_for() {
        let mut document = sample_document("Hello");
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let mut executor = CommandExecutor::new();
        let changed = ChangedParagraphs {
            first: 3,
            before: 1,
            after: 2,
        };

        let before = executor.history_revision();
        executor.execute(Box::new(NoopCommand), &mut ctx).unwrap();
        assert_eq!(executor.next_undo_changed_paragraphs(), None);
        executor.limit_latest_render_footprint(before, 3);
        executor.note_latest_changed_paragraphs(before, changed);
        assert_eq!(executor.next_undo_changed_paragraphs(), Some(changed));
        // The render footprint underneath still shows.
        assert_eq!(
            executor.next_undo_render_footprint(),
            Some(HistoryRenderFootprint::FromParagraph { index: 3 })
        );
        executor.undo(&mut ctx).unwrap();
        assert_eq!(executor.next_redo_changed_paragraphs(), Some(changed));
        executor.redo(&mut ctx).unwrap();
        assert_eq!(executor.next_undo_changed_paragraphs(), Some(changed));

        // An edit that recorded nothing leaves the entry before it alone, and
        // one that joins it can reach further.
        let other = ChangedParagraphs {
            first: 0,
            ..changed
        };
        executor.note_latest_changed_paragraphs(executor.history_revision(), other);
        assert_eq!(executor.next_undo_changed_paragraphs(), Some(changed));
        let before = executor.history_revision();
        executor.execute(Box::new(NoopCommand), &mut ctx).unwrap();
        assert!(executor.join_latest_undo(before));
        assert_eq!(executor.next_undo_changed_paragraphs(), None);
    }

    #[test]
    fn executor_returns_none_footprint_when_stacks_empty() {
        let mut document = sample_document("Hello");
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let mut executor = CommandExecutor::new();
        assert_eq!(executor.undo_with_footprint(&mut ctx).unwrap(), None);
        assert_eq!(executor.redo_with_footprint(&mut ctx).unwrap(), None);
    }

    fn paragraph_text(document: &WordDocument) -> String {
        document
            .paragraph(0)
            .expect("paragraph 0 exists")
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect()
    }

    /// Types `keys`, each a time in milliseconds, a text and where it goes.
    fn type_keys(
        executor: &mut CommandExecutor,
        document: &mut WordDocument,
        keys: &[(f64, &str, usize)],
    ) {
        for (at, text, offset) in keys {
            let run = |offset: usize| TypingRun {
                place: header_footer_edit::EditPlace::Body,
                selection: Some(SelectionRange::collapsed(TextPosition::new(0, offset))),
                at: *at,
            };
            let before = executor.history_revision();
            let continues = executor.continues_typing(&run(*offset));
            let mut selection = run(*offset).selection;
            let range = selection.unwrap();
            executor
                .execute(
                    Box::new(InsertTextCommand::new(range, text.to_string(), None)),
                    &mut CommandContext::new(document, &mut selection),
                )
                .unwrap();
            executor.record_typing(before, continues, run(offset + text.len()));
        }
    }

    #[test]
    fn text_typed_in_a_row_is_one_step() {
        for recording in [false, true] {
            let mut document = sample_document("Hello");
            document.set_revision_session(recording.then(|| RevisionSession {
                author: Some("Reviewer".into()),
                date: None,
                date_utc: None,
            }));
            let mut executor = CommandExecutor::new();
            // The last key follows a pause, the one before a caret move.
            type_keys(
                &mut executor,
                &mut document,
                &[
                    (0.0, "a", 5),
                    (400.0, "b", 6),
                    (900.0, "漢字", 7),
                    (1000.0, "X", 0),
                    (9000.0, "Y", 1),
                ],
            );
            assert_eq!(paragraph_text(&document), "XYHelloab漢字");
            let steps = ["XHelloab漢字", "Helloab漢字", "Hello"];
            let mut selection = None;
            let runs = |document: &WordDocument| format!("{:?}", document.paragraph(0));
            let mut written = vec![runs(&document)];
            for text in steps {
                let mut ctx = CommandContext::new(&mut document, &mut selection);
                assert_eq!(
                    executor.undo_with_footprint(&mut ctx).unwrap(),
                    Some(HistoryRenderFootprint::SingleParagraph { index: 0 })
                );
                assert_eq!(paragraph_text(&document), text);
                written.push(runs(&document));
            }
            assert!(!executor.can_undo());
            for expected in written.iter().rev().skip(1) {
                let mut ctx = CommandContext::new(&mut document, &mut selection);
                assert!(executor.redo(&mut ctx).unwrap());
                assert_eq!(runs(&document), *expected);
            }
        }
    }

    #[test]
    fn typing_after_an_undo_or_another_edit_is_a_step_of_its_own() {
        let mut document = sample_document("Hello");
        let mut executor = CommandExecutor::new();
        type_keys(
            &mut executor,
            &mut document,
            &[(0.0, "a", 5), (10.0, "b", 6)],
        );
        let mut selection = None;
        {
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            executor.undo(&mut ctx).unwrap();
            executor.redo(&mut ctx).unwrap();
        }
        type_keys(&mut executor, &mut document, &[(20.0, "c", 7)]);
        assert_eq!(executor.undo_depth(), 2);
        executor
            .execute(
                Box::new(NoopCommand),
                &mut CommandContext::new(&mut document, &mut selection),
            )
            .unwrap();
        type_keys(&mut executor, &mut document, &[(30.0, "d", 8)]);
        assert_eq!(executor.undo_depth(), 4);
    }

    /// A ribbon action that spans a cell range runs as several commands but is
    /// one action to the user: one Ctrl+Z has to take all of it back.
    #[test]
    fn grouped_commands_undo_and_redo_as_one_step() {
        let mut document = sample_document("Hello");
        let mut selection = None;
        let mut executor = CommandExecutor::new();
        {
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            executor.begin_group();
            for text in [" one", " two", " three"] {
                let range = SelectionRange::collapsed(TextPosition::new(
                    0,
                    paragraph_text(ctx.document).len(),
                ));
                executor
                    .execute(
                        Box::new(InsertTextCommand::new(range, text.to_string(), None)),
                        &mut ctx,
                    )
                    .expect("insert should succeed");
            }
            executor.end_group();
        }
        assert_eq!(paragraph_text(&document), "Hello one two three");
        assert_eq!(executor.undo_depth(), 1, "the group is one history entry");
        assert_eq!(executor.next_undo_name(), Some("insert_text"));

        let mut ctx = CommandContext::new(&mut document, &mut selection);
        assert!(executor.undo(&mut ctx).expect("undo should succeed"));
        assert_eq!(paragraph_text(ctx.document), "Hello");
        assert!(!executor.can_undo());

        assert!(executor.redo(&mut ctx).expect("redo should succeed"));
        assert_eq!(paragraph_text(ctx.document), "Hello one two three");
    }

    /// A paste over a selection deletes it first: the comment on that text
    /// stays for what comes in its place, and goes with a plain deletion.
    #[test]
    fn a_replacement_in_two_commands_keeps_the_comment() {
        for is_replacing in [true, false] {
            let mut document = futures::executor::block_on(WordDocument::load(
                include_bytes!("../../../../public/fixtures/comment.docx"),
                &crate::Options::default(),
            ))
            .expect("load docx");
            let mut selection = None;
            let mut history = CommandExecutor::new();
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            if is_replacing {
                history.begin_replacement();
            } else {
                history.begin_group();
            }
            let all = SelectionRange::new(TextPosition::new(0, 0), TextPosition::new(0, 13));
            let caret = SelectionRange::collapsed(TextPosition::new(0, 0));
            for (range, text) in [(all, ""), (caret, "Bye")] {
                history
                    .execute(
                        Box::new(InsertTextCommand::new(range, text.to_string(), None)),
                        &mut ctx,
                    )
                    .expect("edit");
            }
            history.end_group();
            assert_eq!(paragraph_text(ctx.document), "Bye");
            assert_eq!(ctx.document.has_comment("0"), is_replacing);
            assert!(history.undo(&mut ctx).expect("undo"));
            assert!(ctx.document.has_comment("0"));
        }
    }

    /// A group of one is indistinguishable from an ungrouped command, and an
    /// empty group must not leave a history entry behind.
    #[test]
    fn groups_of_zero_or_one_command_record_plainly() {
        let mut document = sample_document("Hello");
        let mut selection = None;
        let mut executor = CommandExecutor::new();
        let mut ctx = CommandContext::new(&mut document, &mut selection);

        executor.begin_group();
        executor.end_group();
        assert_eq!(executor.undo_depth(), 0);

        executor.begin_group();
        executor
            .execute(
                Box::new(InsertTextCommand::new(
                    SelectionRange::collapsed(TextPosition::new(0, 5)),
                    "!".to_string(),
                    None,
                )),
                &mut ctx,
            )
            .expect("insert should succeed");
        executor.end_group();
        assert_eq!(executor.undo_depth(), 1);
        assert_eq!(executor.next_undo_name(), Some("insert_text"));
        assert!(executor.undo(&mut ctx).expect("undo should succeed"));
        assert_eq!(paragraph_text(ctx.document), "Hello");
    }

    /// A command failing part-way through a batch must not leave the earlier
    /// ones applied: the caller reports the whole batch as rejected.
    #[test]
    fn aborting_a_group_rolls_the_applied_commands_back() {
        let mut document = sample_document("Hello");
        let mut selection = None;
        let mut executor = CommandExecutor::new();
        let mut ctx = CommandContext::new(&mut document, &mut selection);

        executor.begin_group();
        executor
            .execute(
                Box::new(InsertTextCommand::new(
                    SelectionRange::collapsed(TextPosition::new(0, 5)),
                    " world".to_string(),
                    None,
                )),
                &mut ctx,
            )
            .expect("insert should succeed");
        assert_eq!(paragraph_text(ctx.document), "Hello world");

        executor.abort_group(&mut ctx);
        assert_eq!(paragraph_text(ctx.document), "Hello");
        assert_eq!(executor.undo_depth(), 0);
        assert!(!executor.can_redo());
    }
}

pub mod paste_object;
