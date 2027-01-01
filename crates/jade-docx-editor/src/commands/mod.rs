//! Command pattern infrastructure for document editing.
//!
//! The editing pipeline is designed around small command objects that mutate an
//! `EditableDocument` and update the caret/selection state. Capturing mutation
//! in discrete commands keeps the door open for undo/redo stacks, collaborative
//! editing, and plugin extensibility without tightly coupling the renderer to
//! editing semantics.

use std::fmt;

use crate::word_document::{WordDocument, WordDocumentSnapshot};
use jade_docx_layout::selection::SelectionRange;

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
pub mod delete_object;
pub mod delete_table;
pub mod delete_text;
pub mod document_edit;
pub mod edit_drawing;
mod edit_offset;
pub mod format_image;
pub mod format_text_box;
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
pub mod merge_table_cells;
pub mod paragraph_format;
pub(crate) mod paragraph_property_sync;
pub(crate) mod paragraph_undo;
mod paragraphs_exchange;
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

/// Maximum number of undoable commands retained. Each command holds backup
/// state (cloned runs/paragraphs, and for some structural edits whole-table or
/// whole-document snapshots), so an unbounded stack grows memory without limit
/// over a long editing session. Oldest entries past this cap are dropped.
const MAX_UNDO_HISTORY: usize = 200;

/// A paragraph formatting command run with changes tracked, and the
/// `w:pPrChange` records put in after it: undone, the records go first.
struct TrackedParagraphFormats {
    inner: Box<dyn Command>,
    records: Vec<crate::docx_xml::XmlNodeId>,
}

impl Command for TrackedParagraphFormats {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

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

    fn should_record_history(&self) -> bool {
        self.inner.should_record_history()
    }

    fn history_render_footprint(&self) -> HistoryRenderFootprint {
        self.inner.history_render_footprint()
    }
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

/// Lightweight executor that owns the undo/redo stacks and orchestrates command
/// lifecycle.
#[derive(Default)]
pub struct CommandExecutor {
    undo_stack: Vec<Box<dyn Command>>, // newest command at the end
    redo_stack: Vec<Box<dyn Command>>,
    /// Commands applied since [`CommandExecutor::begin_group`], in application
    /// order. While this is `Some`, `execute` collects here instead of pushing
    /// onto the undo stack.
    group: Option<Vec<Box<dyn Command>>>,
    /// Nesting depth of `begin_group`; only the outermost pair records.
    group_depth: usize,
    /// Counts history entries ever recorded. Unlike the stack depth it moves
    /// even once the history is full and the oldest entry falls off.
    recorded: u64,
    /// A synchronous provisional edit must not evict existing undo/redo entries.
    provisional_recording: bool,
    /// See [`CommandExecutor::discard_history`].
    discards_history: bool,
}

impl CommandExecutor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Executes a command and clears the redo stack.
    #[cfg_attr(feature = "otel", tracing::instrument(skip_all, fields(command_name = command.name())))]
    pub fn execute(
        &mut self,
        mut command: Box<dyn Command>,
        ctx: &mut CommandContext<'_>,
    ) -> CommandResult<()> {
        ensure_roundtrip_xml(ctx)?;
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
        // With changes tracked, a paragraph formatting command's changes are
        // recorded as `w:pPrChange`s, which undo takes back out.
        let paragraph_formats = ctx
            .document
            .revision_session()
            .filter(|_| crate::word_document::PARAGRAPH_FORMAT_COMMANDS.contains(&command.name()))
            .map(|_| ctx.document.paragraph_formats());
        apply_tracking_formatting(command.as_mut(), ctx)?;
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
            if let Some(raw) = before.raw_document.as_ref() {
                ctx.document
                    .record_formatting_changes(&paragraphs, &before.document, raw)
                    .map_err(CommandError::Custom)?;
            }
            if let Some(after) = ctx.document.snapshot_including_package() {
                command = Box::new(TrackedFormattingCommand {
                    inner: command,
                    before,
                    after,
                    selection_before,
                    selection_after: *ctx.selection,
                });
            }
        }
        if command.should_record_history() && !self.discards_history {
            if let Some(group) = self.group.as_mut() {
                group.push(command);
            } else {
                self.record(command);
            }
        }
        Ok(())
    }

    fn record(&mut self, command: Box<dyn Command>) {
        self.recorded += 1;
        self.undo_stack.push(command);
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
        }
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
        let Some(mut children) = self.group.take() else {
            return;
        };
        while let Some(mut command) = children.pop() {
            let _ = command.undo(ctx);
        }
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

    /// Joins the newly recorded entry to its predecessor only if exactly one
    /// entry has been recorded since `previous_revision`. The caller must
    /// establish that both edits belong to the same user action (typing).
    pub fn join_latest_undo(&mut self, previous_revision: u64) -> bool {
        if self.recorded != previous_revision.saturating_add(1)
            || self.group.is_some()
            || !self.redo_stack.is_empty()
            || self.provisional_recording
            || self.undo_stack.len() < 2
        {
            return false;
        }
        let newest = self.undo_stack.pop().expect("two history entries");
        let previous = self.undo_stack.last_mut().expect("previous history entry");
        if let Err(newest) = previous.append_history_command(newest) {
            let previous = self.undo_stack.pop().expect("previous history entry");
            self.undo_stack
                .push(Box::new(composite::CompositeCommand::from_applied(vec![
                    previous, newest,
                ])));
        }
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
        if let Some(inner) = self.undo_stack.pop() {
            self.undo_stack.push(Box::new(RenderedFromCommand {
                inner,
                from: Some(index),
                changed: None,
            }));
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
        if let Some(inner) = self.undo_stack.pop() {
            self.undo_stack.push(Box::new(RenderedFromCommand {
                inner,
                from: None,
                changed: Some(changed),
            }));
        }
    }

    /// Paragraphs the next undo changes, if noted.
    pub fn next_undo_changed_paragraphs(&self) -> Option<ChangedParagraphs> {
        self.undo_stack.last()?.changed_paragraphs()
    }

    /// Paragraphs the next redo changes, if noted.
    pub fn next_redo_changed_paragraphs(&self) -> Option<ChangedParagraphs> {
        self.redo_stack.last()?.changed_paragraphs()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn next_undo_name(&self) -> Option<&'static str> {
        self.undo_stack.last().map(|command| command.name())
    }

    /// Render footprint of the newest recorded edit. Callers inspecting an
    /// edit they just applied must also check that [`Self::history_revision`]
    /// advanced, since a no-op can leave an older entry at the top.
    pub fn next_undo_render_footprint(&self) -> Option<HistoryRenderFootprint> {
        self.undo_stack
            .last()
            .map(|command| command.history_render_footprint())
    }

    pub fn next_redo_name(&self) -> Option<&'static str> {
        self.redo_stack.last().map(|command| command.name())
    }

    /// Render footprint of the edit at the top of the redo stack.
    pub fn next_redo_render_footprint(&self) -> Option<HistoryRenderFootprint> {
        self.redo_stack
            .last()
            .map(|command| command.history_render_footprint())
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
        let Some(mut command) = self.undo_stack.pop() else {
            return Ok(false);
        };
        command.undo(ctx)?;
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
        let mut command = match self.undo_stack.pop() {
            Some(cmd) => cmd,
            None => return Ok(None),
        };
        ensure_roundtrip_xml(ctx)?;
        let footprint = command.history_render_footprint();
        command.undo(ctx)?;
        self.redo_stack.push(command);
        Ok(Some(footprint))
    }

    /// Like [`redo`], but also returns the paragraph-level render footprint of
    /// the re-applied command.
    pub fn redo_with_footprint(
        &mut self,
        ctx: &mut CommandContext<'_>,
    ) -> CommandResult<Option<HistoryRenderFootprint>> {
        let mut command = match self.redo_stack.pop() {
            Some(cmd) => cmd,
            None => return Ok(None),
        };
        ensure_roundtrip_xml(ctx)?;
        let footprint = command.history_render_footprint();
        tracking_formatting(ctx, |ctx| command.redo(ctx))?;
        if command.should_record_history() {
            self.undo_stack.push(command);
        }
        Ok(Some(footprint))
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

/// Formatting revisions must undo both the formatting and its OOXML record.
struct TrackedFormattingCommand {
    inner: Box<dyn Command>,
    before: WordDocumentSnapshot,
    after: WordDocumentSnapshot,
    selection_before: Option<SelectionRange>,
    selection_after: Option<SelectionRange>,
}
impl Command for TrackedFormattingCommand {
    fn name(&self) -> &'static str {
        self.inner.name()
    }
    fn should_record_history(&self) -> bool {
        self.inner.should_record_history()
    }
    fn history_render_footprint(&self) -> HistoryRenderFootprint {
        self.inner.history_render_footprint()
    }
    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.redo(ctx)
    }
    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let session = ctx.document.revision_session().cloned();
        ctx.document.restore_snapshot(self.before.clone());
        ctx.document.set_revision_session(session);
        *ctx.selection = self.selection_before;
        Ok(())
    }
    fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let session = ctx.document.revision_session().cloned();
        ctx.document.restore_snapshot(self.after.clone());
        ctx.document.set_revision_session(session);
        *ctx.selection = self.selection_after;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::insert_text::InsertTextCommand;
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
        executor.redo_stack.push(Box::new(InsertTextCommand::new(
            SelectionRange::collapsed(TextPosition {
                paragraph: 0,
                offset: 11,
            }),
            "!".to_string(),
            None,
        )));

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
