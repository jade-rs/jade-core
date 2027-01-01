//! Undo support for edits that reach beyond `word/document.xml`.
//!
//! Accepting a tracked change, adding a comment or resolving one rewrites the
//! body, the raw XML, the comment map and several sibling parts at once.
//! Reversing each of those mutations individually would mean a second
//! implementation of every write path, kept in step by hand. So the command
//! keeps the state before the mutation and puts it back on undo.
//!
//! What it keeps depends on what the mutation can change ([`EditScope`]). A
//! whole-document snapshot — the body model and `document.xml` copied whole —
//! took ~40 ms per accepted change on a 149-page document, twice over, and
//! another round of copying to put back. Most review actions change a known
//! run of paragraphs, so they keep those paragraphs, the package parts (small
//! next to the body) and a journal of the round-trip XML instead.

use super::body_element_undo::BodyElementUndo;
use super::listed_paragraphs_undo::ListedParagraphsUndo;
use super::paragraph_undo::ParagraphRangeUndo;
use super::{Command, CommandContext, CommandError, CommandResult};
use crate::docx_xml::XmlNodeId;
use crate::word_document::{TextPlace, WordDocument, WordDocumentSnapshot};
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use std::collections::HashSet;

/// The mutation a [`SnapshotEditCommand`] wraps.
type DocumentMutation = Box<dyn FnMut(&mut WordDocument) -> Result<bool, String>>;

/// What a [`SnapshotEditCommand`]'s mutation can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditScope {
    /// Anything. Undo restores a snapshot of the whole document.
    Document,
    /// The package parts outside `document.xml`, the round-trip XML, the
    /// revision id counter and the body paragraphs in this inclusive range
    /// (none for `None`) — without adding or removing paragraphs.
    Paragraphs(Option<(usize, usize)>),
    /// The package parts, the round-trip XML and the top-level body element
    /// at this index, which it can remove or add elements next to.
    BodyElement(usize),
    /// A section break in the top-level body element at this index:
    /// [`Self::BodyElement`] and the paragraph that ends its section.
    SectionBreak(usize),
    /// A new note with its reference in the top-level body element at this
    /// index: [`Self::BodyElement`] and the added note.
    Note(usize),
}

/// A document mutation made undoable by keeping the state it can change. The
/// mutation is re-run on redo against the restored document, so it must be a
/// function of document state alone (all the review operations are), and so
/// must its scope.
pub struct SnapshotEditCommand {
    name: &'static str,
    scope: EditScope,
    /// The body paragraphs it changes, when they are listed; see
    /// [`Self::in_paragraphs`]. `scope` then does not count.
    paragraphs: Option<Vec<usize>>,
    mutate: DocumentMutation,
    undo: Option<EditCheckpoint>,
    previous_selection: Option<SelectionRange>,
}

/// The state an edit can change, kept while it runs and for its undo.
pub(crate) enum EditCheckpoint {
    Snapshot(Box<WordDocumentSnapshot>),
    Paragraphs {
        undo: Box<ParagraphRangeUndo>,
        paragraph_count: usize,
    },
    BodyElement(Box<BodyElementUndo>),
    ListedParagraphs(Box<ListedParagraphsUndo>),
}

impl EditCheckpoint {
    /// Keeps what `scope` covers. The journal can only roll back XML that
    /// exists, and only `document.xml`: a document whose round-trip XML is not
    /// prepared yet keeps a snapshot instead, and so do a range with a note
    /// paragraph, whose XML is in its own part, and a range past the last
    /// paragraph, so the edit reports that itself.
    pub(crate) fn begin(ctx: &mut CommandContext<'_>, scope: EditScope) -> CommandResult<Self> {
        let paragraph_count = ctx.document.paragraph_count();
        match scope {
            EditScope::Paragraphs(range)
                if ctx.document.raw_document.is_some()
                    && range.is_none_or(|(start, end)| {
                        end < paragraph_count
                            && !(start..=end)
                                .any(|index| ctx.document.is_note_paragraph_surface(index))
                    }) =>
            {
                Ok(Self::Paragraphs {
                    undo: Box::new(ParagraphRangeUndo::begin_with_package(ctx, range)?),
                    paragraph_count,
                })
            }
            EditScope::BodyElement(index) if ctx.document.raw_document.is_some() => Ok(
                Self::BodyElement(Box::new(BodyElementUndo::begin(ctx, index)?)),
            ),
            EditScope::SectionBreak(index) if ctx.document.raw_document.is_some() => Ok(
                Self::BodyElement(Box::new(BodyElementUndo::begin_section_break(ctx, index)?)),
            ),
            EditScope::Note(index) if ctx.document.raw_document.is_some() => Ok(Self::BodyElement(
                Box::new(BodyElementUndo::begin_note(ctx, index)?),
            )),
            _ => Ok(Self::Snapshot(Box::new(
                ctx.document
                    .snapshot_including_package()
                    .ok_or(CommandError::DocumentUnavailable)?,
            ))),
        }
    }

    /// Ends a successful edit; the checkpoint is then its undo.
    pub(crate) fn finish(mut self, ctx: &mut CommandContext<'_>) -> Self {
        match &mut self {
            Self::Snapshot(_) => {}
            Self::Paragraphs {
                undo,
                paragraph_count,
            } => {
                undo.finish(ctx);
                debug_assert_eq!(
                    ctx.document.paragraph_count(),
                    *paragraph_count,
                    "an edit changed the paragraph count outside its scope"
                );
            }
            Self::BodyElement(undo) => undo.finish(ctx),
            Self::ListedParagraphs(undo) => undo.finish(ctx),
        }
        self
    }

    /// Puts the document back after an edit that failed part-way.
    pub(crate) fn abort(self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        match self {
            Self::Snapshot(snapshot) => ctx.document.restore_snapshot(*snapshot),
            Self::Paragraphs { undo, .. } => undo.abort(ctx),
            Self::BodyElement(undo) => return undo.abort(ctx),
            Self::ListedParagraphs(mut undo) => {
                undo.finish(ctx);
                return undo.restore(ctx);
            }
        }
        Ok(())
    }

    /// Undoes the edit [`Self::finish`] ended.
    pub(crate) fn undo(self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        match self {
            Self::Snapshot(snapshot) => {
                ctx.document.restore_snapshot(*snapshot);
                Ok(())
            }
            Self::Paragraphs { undo, .. } => undo.undo(ctx),
            Self::BodyElement(undo) => undo.undo(ctx),
            Self::ListedParagraphs(undo) => undo.restore(ctx),
        }
    }
}

impl SnapshotEditCommand {
    pub fn new(
        name: &'static str,
        mutate: impl FnMut(&mut WordDocument) -> Result<(), String> + 'static,
    ) -> Self {
        Self::with_scope(name, EditScope::Document, mutate)
    }

    /// A command whose mutation changes no more than `scope`.
    pub fn with_scope(
        name: &'static str,
        scope: EditScope,
        mut mutate: impl FnMut(&mut WordDocument) -> Result<(), String> + 'static,
    ) -> Self {
        Self::with_change_detection(name, scope, move |document| mutate(document).map(|()| true))
    }

    /// A mutation that reports whether it changed the document. A no-op
    /// restores the checkpoint and preserves existing undo and redo history.
    pub fn new_if_changed(
        name: &'static str,
        mutate: impl FnMut(&mut WordDocument) -> Result<bool, String> + 'static,
    ) -> Self {
        Self::with_change_detection(name, EditScope::Document, mutate)
    }

    fn with_change_detection(
        name: &'static str,
        scope: EditScope,
        mutate: impl FnMut(&mut WordDocument) -> Result<bool, String> + 'static,
    ) -> Self {
        Self {
            name,
            scope,
            paragraphs: None,
            mutate: Box::new(mutate),
            undo: None,
            previous_selection: None,
        }
    }

    /// A command whose mutation changes the text of no body paragraph but
    /// `paragraphs` (ascending) and adds and removes none, so that only they
    /// are copied for undo.
    // Called by the browser view, which the headless core does not compile.
    #[allow(dead_code)]
    pub(crate) fn in_paragraphs(
        name: &'static str,
        paragraphs: Vec<usize>,
        mutate: impl FnMut(&mut WordDocument) -> Result<(), String> + 'static,
    ) -> Self {
        Self {
            paragraphs: Some(paragraphs),
            ..Self::new(name, mutate)
        }
    }
}

impl Command for SnapshotEditCommand {
    fn tracks_formatting(&self) -> bool {
        self.name == "set_paragraph_snap_to_grid"
    }
    fn name(&self) -> &'static str {
        self.name
    }

    fn should_record_history(&self) -> bool {
        self.undo.is_some()
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.undo = None;
        let previous_selection = *ctx.selection;
        // The journal can only cover round-trip XML that exists.
        let listed = (self.paragraphs.as_deref()).filter(|_| ctx.document.raw_document.is_some());
        let checkpoint = match listed {
            Some(listed) => {
                if let Some(&first) = listed.first() {
                    ctx.document.note_step_paragraph_change(first);
                }
                EditCheckpoint::ListedParagraphs(Box::new(ListedParagraphsUndo::begin(
                    ctx, listed,
                )?))
            }
            None => EditCheckpoint::begin(ctx, self.scope)?,
        };
        // Keep the undo data only once the mutation succeeded: a failed
        // command must leave neither the document changed nor a history entry
        // behind.
        let undo = match (self.mutate)(ctx.document) {
            Ok(true) => checkpoint.finish(ctx),
            Ok(false) => {
                checkpoint.abort(ctx)?;
                return Ok(());
            }
            Err(error) => {
                checkpoint.abort(ctx)?;
                return Err(CommandError::Custom(error));
            }
        };
        self.undo = Some(undo);
        self.previous_selection = previous_selection;
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.undo
            .take()
            .ok_or_else(|| CommandError::Custom(format!("{} snapshot is missing", self.name)))?
            .undo(ctx)?;
        *ctx.selection = self.previous_selection;
        Ok(())
    }
}

/// A document mutation that must not run twice, because it reads the clock, the
/// layout or the host. Undo and redo exchange the document with the state on
/// the other side of the edit.
pub struct RunOnceEditCommand {
    name: &'static str,
    mutate: Option<RunOnceMutation>,
    /// The document before the edit, or after it once it is undone.
    other: Option<Box<WordDocumentSnapshot>>,
    previous_selection: Option<SelectionRange>,
}

type RunOnceMutation = Box<dyn FnOnce(&mut WordDocument) -> Result<(), String>>;

impl RunOnceEditCommand {
    pub fn new(
        name: &'static str,
        mutate: impl FnOnce(&mut WordDocument) -> Result<(), String> + 'static,
    ) -> Self {
        Self {
            name,
            mutate: Some(Box::new(mutate)),
            other: None,
            previous_selection: None,
        }
    }

    fn exchange(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        super::exchange_snapshot(&mut self.other, ctx)
    }
}

impl Command for RunOnceEditCommand {
    fn name(&self) -> &'static str {
        self.name
    }

    /// Its edit records itself: a caret it hands back past the command is
    /// then the one in the text with its changes marked.
    fn records_by_comparison(&self, _document: &WordDocument) -> bool {
        false
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let Some(mutate) = self.mutate.take() else {
            self.previous_selection = *ctx.selection;
            return self.exchange(ctx);
        };
        let before = ctx
            .document
            .snapshot_including_package()
            .ok_or(CommandError::DocumentUnavailable)?;
        if let Err(error) = mutate(ctx.document) {
            ctx.document.restore_snapshot(before);
            return Err(CommandError::Custom(error));
        }
        self.other = Some(Box::new(before));
        self.previous_selection = *ctx.selection;
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.exchange(ctx)?;
        *ctx.selection = self.previous_selection;
        Ok(())
    }
}

/// Applies a pre-parsed package edit only if its source has not changed.
/// The normal command executor owns undo/redo; browser imports do not reset it.
///
/// `caret` is where the edit wants the caret afterwards — for a paste, right
/// after the pasted content, as in Word. Without one (or when it does not
/// address the replacement) the caret goes to the document start, because a
/// replacement can have fewer paragraphs and shorter runs.
///
/// `expected` is the package `replacement` was made from, as
/// [`WordDocument::export_docx_with_layout`] saves it with `text_box_heights`.
pub fn package_edit_command(
    expected: Vec<u8>,
    text_box_heights: Vec<(XmlNodeId, f64)>,
    replacement: WordDocumentSnapshot,
    caret: Option<PackageEditCaret>,
) -> Box<dyn Command> {
    Box::new(PackageEditCommand {
        expected: Some(SavedPackage {
            bytes: expected,
            text_box_heights,
        }),
        other: Some(replacement),
        caret,
        selection: None,
    })
}

/// Where a [`package_edit_command`] leaves the caret.
#[derive(Clone, Copy, Debug)]
pub enum PackageEditCaret {
    /// An offset of the document replaced, clamped to the replacement.
    Offset(TextPosition),
    /// A place in the replacement. Its offset is final once the replacement is
    /// laid out: the caller reads it again then.
    Place(TextPlace),
}

/// A package as saved with these heights of the text boxes laid out.
struct SavedPackage {
    bytes: Vec<u8>,
    text_box_heights: Vec<(XmlNodeId, f64)>,
}

struct PackageEditCommand {
    /// What the document must be saved as for the first edit. The history
    /// keeps that for a redo, whatever the pages show by then.
    expected: Option<SavedPackage>,
    /// The document on the other side of the edit.
    other: Option<WordDocumentSnapshot>,
    caret: Option<PackageEditCaret>,
    selection: Option<SelectionRange>,
}

impl PackageEditCommand {
    fn exchange(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let other = self
            .other
            .take()
            .ok_or_else(|| CommandError::Custom("replacement snapshot missing".into()))?;
        self.other = Some(
            ctx.document
                .exchange_snapshot(other)
                .ok_or(CommandError::DocumentUnavailable)?,
        );
        Ok(())
    }
}

impl Command for PackageEditCommand {
    fn name(&self) -> &'static str {
        "edit_document_package"
    }
    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        if let Some(expected) = &self.expected {
            let bytes = ctx
                .document
                .export_docx_with_layout(&[], &expected.text_box_heights)
                .map_err(|e| CommandError::Custom(e.to_string()))?;
            if bytes != expected.bytes {
                return Err(CommandError::Custom(
                    "The document changed while preparing the edit; try again".into(),
                ));
            }
        }
        self.exchange(ctx)?;
        self.expected = None;
        self.selection = *ctx.selection;
        let caret = self
            .caret
            .and_then(|caret| match caret {
                PackageEditCaret::Offset(position) => clamp_caret(ctx.document, position),
                PackageEditCaret::Place(place) => Some(ctx.document.position_of(place)),
            })
            .unwrap_or_default();
        *ctx.selection = Some(SelectionRange::collapsed(caret));
        Ok(())
    }
    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.exchange(ctx)?;
        *ctx.selection = self.selection;
        Ok(())
    }
}

/// `caret` inside the document: a paragraph that exists, with the offset
/// clamped to that paragraph's end.
fn clamp_caret(document: &WordDocument, caret: TextPosition) -> Option<TextPosition> {
    let paragraph = document.paragraph(caret.paragraph)?;
    let model_end = paragraph
        .runs
        .iter()
        .map(|run| run.text.len())
        .sum::<usize>();
    let end = document
        .model_to_rendered_text_position(TextPosition::new(caret.paragraph, model_end))
        .offset;
    Some(TextPosition::new(caret.paragraph, caret.offset.min(end)))
}

/// Wraps a command whose own undo cannot put the whole package back, and keeps
/// the comments consistent with what it did.
///
/// Deleting a table takes the comments anchored inside it with it. The command
/// that does the deleting restores `word/document.xml` on undo, but
/// `comments.xml` is a different part: without this wrapper the export ends up
/// declaring a comment nothing points at (a comment Word can neither show nor
/// dismiss), and undo brings the anchor back only halfway.
///
/// The comments removed are exactly those the inner command unanchored —
/// computed as the difference between the ids the body referenced before and
/// after — so a comment living somewhere this editor does not scan (a header,
/// say) is never mistaken for an orphan.
pub struct PackageSnapshotCommand {
    inner: Box<dyn Command>,
    /// What the inner command can change. `None`: its own undo restores that,
    /// so only the comment clean-up needs keeping; see
    /// [`Self::wrapping_exact_undo`].
    scope: Option<EditScope>,
    undo: Option<PackageUndo>,
    previous_selection: Option<SelectionRange>,
}

enum PackageUndo {
    Checkpoint(EditCheckpoint),
    /// What deleting the orphaned comments changed, if there were any; the
    /// inner command undoes the rest.
    Comments(Option<ParagraphRangeUndo>),
}

impl PackageSnapshotCommand {
    pub fn wrapping(inner: Box<dyn Command>) -> Self {
        Self::wrapping_in(EditScope::Document, inner)
    }

    /// Wraps a command that changes no more than `scope`.
    pub fn wrapping_in(scope: EditScope, inner: Box<dyn Command>) -> Self {
        Self {
            inner,
            scope: Some(scope),
            undo: None,
            previous_selection: None,
        }
    }

    /// Wraps a command whose undo puts the body and its XML back exactly — a
    /// text edit across paragraphs. Only the comments it leaves unanchored,
    /// usually none, are kept for undo, instead of the whole document: on a
    /// 149-page document that snapshot was most of the time a delete across
    /// paragraphs took.
    pub fn wrapping_exact_undo(inner: Box<dyn Command>) -> Self {
        Self {
            scope: None,
            ..Self::wrapping(inner)
        }
    }

    fn run(&mut self, ctx: &mut CommandContext<'_>, redo: bool) -> CommandResult<()> {
        let previous_selection = *ctx.selection;
        let checkpoint = self
            .scope
            .map(|scope| EditCheckpoint::begin(ctx, scope))
            .transpose()?;
        let before = (!ctx.document.comments.is_empty()).then(|| ctx.document.comment_anchor_ids());

        let applied = if redo {
            self.inner.redo(ctx)
        } else {
            self.inner.apply(ctx)
        };
        if let Err(error) = applied {
            if let Some(checkpoint) = checkpoint {
                checkpoint.abort(ctx)?;
                *ctx.selection = previous_selection;
            }
            return Err(error);
        }

        let mut orphaned = before.as_ref().map_or_else(Vec::new, |before| {
            before.removed_after(&ctx.document.comment_anchor_ids())
        });
        // The inner command may have deleted a comment itself.
        orphaned.retain(|id| ctx.document.comments.contains_key(*id));
        let undo = match checkpoint {
            Some(checkpoint) => {
                if let Err(error) = delete_orphaned_comments(ctx.document, &orphaned) {
                    checkpoint.abort(ctx)?;
                    *ctx.selection = previous_selection;
                    return Err(CommandError::Custom(error));
                }
                PackageUndo::Checkpoint(checkpoint.finish(ctx))
            }
            None if orphaned.is_empty() => PackageUndo::Comments(None),
            None => {
                // Nothing in the body references these comments any more, so
                // deleting them changes the package and what is left of their
                // markers in the XML. Their replies go with them, and only a
                // reply the edit left anchored changes a paragraph.
                let doomed: HashSet<String> = orphaned
                    .iter()
                    .flat_map(|id| ctx.document.comment_and_replies(id))
                    .collect();
                let span = ctx.document.comment_anchor_paragraph_span(&doomed);
                let mut comments = match ParagraphRangeUndo::begin_with_package(ctx, span) {
                    Ok(comments) => comments,
                    Err(error) => {
                        let _ = self.inner.undo(ctx);
                        return Err(error);
                    }
                };
                if let Err(error) = delete_orphaned_comments(ctx.document, &orphaned) {
                    comments.abort(ctx);
                    let _ = self.inner.undo(ctx);
                    return Err(CommandError::Custom(error));
                }
                comments.finish(ctx);
                PackageUndo::Comments(Some(comments))
            }
        };

        self.undo = Some(undo);
        self.previous_selection = previous_selection;
        Ok(())
    }
}

/// Deletes comments whose text the edit before it took out.
pub(super) struct DeleteOrphanedCommentsCommand {
    comments: Vec<String>,
    undo: Option<ParagraphRangeUndo>,
}

impl DeleteOrphanedCommentsCommand {
    pub(super) fn new(comments: Vec<String>) -> Self {
        Self {
            comments,
            undo: None,
        }
    }
}

impl Command for DeleteOrphanedCommentsCommand {
    fn name(&self) -> &'static str {
        "delete_orphaned_comments"
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let doomed: HashSet<String> = self
            .comments
            .iter()
            .flat_map(|id| ctx.document.comment_and_replies(id))
            .collect();
        let span = ctx.document.comment_anchor_paragraph_span(&doomed);
        let mut undo = ParagraphRangeUndo::begin_with_package(ctx, span)?;
        let comments: Vec<&String> = self.comments.iter().collect();
        if let Err(error) = delete_orphaned_comments(ctx.document, &comments) {
            undo.abort(ctx);
            return Err(CommandError::Custom(error));
        }
        undo.finish(ctx);
        self.undo = Some(undo);
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.undo
            .take()
            .ok_or_else(|| CommandError::Custom("missing comment backup for undo".into()))?
            .undo(ctx)
    }
}

/// Deletes the comments an edit unanchored. Deleting one takes its replies
/// with it, so a reply orphaned together with its parent can be gone by the
/// time its turn comes.
pub(crate) fn delete_orphaned_comments(
    document: &mut WordDocument,
    orphaned: &[&String],
) -> Result<(), String> {
    let mut taken = HashSet::new();
    for &id in orphaned {
        // One a file has anchors for and no text is gone with them.
        if taken.contains(id) || !document.has_comment(id) {
            continue;
        }
        taken.extend(document.comment_and_replies(id));
        document.delete_comment(id)?;
    }
    Ok(())
}

impl Command for PackageSnapshotCommand {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn is_deletion(&self) -> bool {
        self.inner.is_deletion()
    }

    fn records_by_comparison(&self, document: &crate::word_document::WordDocument) -> bool {
        self.inner.records_by_comparison(document)
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.run(ctx, false)
    }

    fn redo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.run(ctx, true)
    }

    fn should_record_history(&self) -> bool {
        self.scope.is_some()
            || self.inner.should_record_history()
            || matches!(self.undo, Some(PackageUndo::Comments(Some(_))))
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        match self
            .undo
            .take()
            .ok_or_else(|| CommandError::Custom("package snapshot is missing".into()))?
        {
            PackageUndo::Checkpoint(checkpoint) => checkpoint.undo(ctx)?,
            PackageUndo::Comments(comments) => {
                if let Some(comments) = comments {
                    comments.undo(ctx)?;
                }
                self.inner.undo(ctx)?;
            }
        }
        *ctx.selection = self.previous_selection;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::replace_in_paragraph::replaced_paragraphs;
    use crate::commands::CommandExecutor;
    use crate::headless_api::apply_headless_commands_with_executor_to_document;
    use crate::word_document::RevisionSession;
    use crate::Options;
    use futures::executor;
    use jade_docx_headless_api::{
        HeadlessCommand, HeadlessEditRequest, HeadlessTableCellSelection,
    };
    use jade_docx_reader::word_platform::{set_word_layout_platform, WordLayoutPlatform};
    use std::path::PathBuf;

    /// Tables and notes over two sections, sections around a table, sections
    /// with endnotes, and headers per section.
    const FIXTURES_FOR_BREAKS: [&str; 5] = [
        "footnote-table-each-page.docx",
        "word-windows-feature-probe-pagination-sm2-sm2-nextpage-after-table-full.docx",
        "word-windows-edge-section-endnotes-enabled-compat15.docx",
        "header-footer-sections.docx",
        "contract.docx",
    ];

    fn load(name: &str) -> WordDocument {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../public/fixtures")
            .join(name);
        let data = std::fs::read(path).expect("read fixture");
        executor::block_on(WordDocument::load(&data, &Options::default())).expect("load")
    }

    #[test]
    fn header_footer_no_op_preserves_redo_and_package_state() {
        let mut doc = load("header-footer-sections.docx");
        let mut history = CommandExecutor::new();
        let command = |linked| HeadlessCommand::SetHeaderFooterLink {
            section: 1,
            role: "header".into(),
            variant: "default".into(),
            linked,
        };
        let before = state(&doc);
        run(&mut doc, &mut history, command(true));
        assert_eq!(history.undo_depth(), 1);
        let after = state(&doc);
        run(&mut doc, &mut history, command(true));
        assert_eq!(history.undo_depth(), 1);
        assert_eq!(state(&doc), after);
        let mut selection = None;
        assert!(history
            .undo(&mut CommandContext::new(&mut doc, &mut selection))
            .unwrap());
        assert_eq!(state(&doc), before);
        // The original story was already independent. Repeating that setting
        // must not destroy the pending redo of linking it to the previous one.
        run(&mut doc, &mut history, command(false));
        assert_eq!(history.undo_depth(), 0);
        assert!(history.can_redo());
        assert_eq!(state(&doc), before);
        assert!(history
            .redo(&mut CommandContext::new(&mut doc, &mut selection))
            .unwrap());
        assert_eq!(state(&doc), after);
    }

    #[test]
    fn header_footer_story_image_edits_restore_package_on_undo_and_redo() {
        for role in ["header", "footer"] {
            for variant in ["default", "first", "even"] {
                let mut doc = load("header-footer-sections.docx");
                let mut story = load("header-footer-sections.docx");
                story
                    .insert_inline_image_at(
                        0,
                        0,
                        &[137, 80, 78, 71, 13, 10, 26, 10, 42],
                        "image/png",
                        24.0,
                        24.0,
                        None,
                        None,
                    )
                    .unwrap();
                let bytes = story.export_docx().unwrap();
                let mut history = CommandExecutor::new();
                let mut selection = None;
                let before = state(&doc);
                history
                    .execute(
                        Box::new(SnapshotEditCommand::new_if_changed(
                            "replace_test_story",
                            move |document| {
                                document.replace_story_from_docx(1, role, variant, &bytes)
                            },
                        )),
                        &mut CommandContext::new(&mut doc, &mut selection),
                    )
                    .unwrap();
                let after = state(&doc);
                assert_ne!(before.0, after.0);
                let linked_after = doc.header_footer_linked(1, role, variant).unwrap();
                for _ in 0..2 {
                    assert!(history
                        .undo(&mut CommandContext::new(&mut doc, &mut selection))
                        .unwrap());
                    assert_eq!(state(&doc), before);
                    assert!(history
                        .redo(&mut CommandContext::new(&mut doc, &mut selection))
                        .unwrap());
                    assert_eq!(state(&doc).0, after.0);
                    assert_eq!(
                        doc.header_footer_linked(1, role, variant).unwrap(),
                        linked_after
                    );
                }
                let unchanged = doc.story_docx(1, role, variant, 1).unwrap();
                history
                    .execute(
                        Box::new(SnapshotEditCommand::new_if_changed(
                            "save_unchanged_story",
                            move |document| {
                                document.replace_story_from_docx(1, role, variant, &unchanged)
                            },
                        )),
                        &mut CommandContext::new(&mut doc, &mut selection),
                    )
                    .unwrap();
                assert_eq!(history.undo_depth(), 1);
                assert_eq!(state(&doc).0, after.0);
            }
        }
    }

    #[test]
    fn package_edits_undo_and_redo_without_keeping_the_document_again() {
        let mut doc = load("contract.docx");
        let replacement = load("header-footer-sections.docx");
        let (before, after) = (state(&doc), state(&replacement));
        assert_ne!(before.0, after.0);
        let mut history = CommandExecutor::new();
        let mut selection = Some(SelectionRange::collapsed(TextPosition::new(1, 0)));
        let command = package_edit_command(
            before.0.clone(),
            Vec::new(),
            replacement.snapshot_to_replace(&doc).unwrap(),
            Some(PackageEditCaret::Offset(TextPosition::new(2, 0))),
        );
        history
            .execute(command, &mut CommandContext::new(&mut doc, &mut selection))
            .unwrap();
        let mut kept = Vec::new();
        for _ in 0..3 {
            kept.push(doc.kept_bytes());
            assert_eq!(state(&doc), after);
            assert_eq!(selection.unwrap().focus, TextPosition::new(2, 0));
            assert!(history
                .undo(&mut CommandContext::new(&mut doc, &mut selection))
                .unwrap());
            assert_eq!(state(&doc), before);
            assert_eq!(selection.unwrap().focus, TextPosition::new(1, 0));
            assert!(history
                .redo(&mut CommandContext::new(&mut doc, &mut selection))
                .unwrap());
        }
        assert_eq!(kept[1], kept[2], "a later undo and redo keep nothing new");
        // Undo past an edit of the replacement still puts the document back,
        // and redo both.
        let texts = |doc: &WordDocument| -> Vec<String> {
            (0..doc.paragraph_count())
                .map(|index| text(doc, index))
                .collect()
        };
        let typed = text_paragraphs(&doc);
        run(
            &mut doc,
            &mut history,
            HeadlessCommand::InsertText {
                paragraph: typed,
                offset: 0,
                text: "typed".into(),
            },
        );
        let edited = texts(&doc);
        for _ in 0..2 {
            assert!(history
                .undo(&mut CommandContext::new(&mut doc, &mut selection))
                .unwrap());
        }
        assert_eq!(state(&doc), before);
        for _ in 0..2 {
            assert!(history
                .redo(&mut CommandContext::new(&mut doc, &mut selection))
                .unwrap());
        }
        assert_eq!(texts(&doc), edited);
    }

    #[test]
    fn a_package_edit_of_a_changed_document_is_refused() {
        let mut doc = load("contract.docx");
        let before = state(&doc);
        let replacement = load("header-footer-sections.docx");
        let mut history = CommandExecutor::new();
        let mut selection = None;
        let command = package_edit_command(
            b"another document".to_vec(),
            Vec::new(),
            replacement.snapshot_to_replace(&doc).unwrap(),
            None,
        );
        assert!(history
            .execute(command, &mut CommandContext::new(&mut doc, &mut selection))
            .is_err());
        assert_eq!(state(&doc), before);
        assert_eq!(history.undo_depth(), 0);
    }

    fn session() -> Option<RevisionSession> {
        Some(RevisionSession {
            author: Some("reviewer".into()),
            date: Some("2026-10-05T00:00:00Z".into()),
            date_utc: None,
        })
    }

    fn text(doc: &WordDocument, index: usize) -> String {
        doc.paragraph(index).map_or(String::new(), |paragraph| {
            paragraph.runs.iter().map(|run| run.text.as_str()).collect()
        })
    }

    /// The byte offset of the `chars`-th character of a paragraph.
    fn at(doc: &WordDocument, paragraph: usize, chars: usize) -> (usize, usize) {
        let text = text(doc, paragraph);
        let offset = text
            .char_indices()
            .nth(chars)
            .map_or(text.len(), |(offset, _)| offset);
        (paragraph, offset)
    }

    /// Three neighbouring body paragraphs with text of their own.
    fn text_paragraphs(doc: &WordDocument) -> usize {
        (0..doc.paragraph_count().saturating_sub(3))
            .find(|&k| {
                (k..k + 3).all(|index| {
                    text(doc, index).chars().count() >= 8
                        && doc.paragraphs_share_a_container(k, index)
                        && !doc.is_note_paragraph_surface(index)
                })
            })
            .expect("three neighbouring body paragraphs with text")
    }

    /// Everything undo has to put back: the bytes the document saves to and
    /// the model the editor lays out and edits from.
    fn state(doc: &WordDocument) -> (Vec<u8>, String) {
        let mut comments: Vec<String> = doc
            .comments
            .iter()
            .map(|(id, comment)| format!("{id}: {comment:?}"))
            .collect();
        comments.sort();
        (
            doc.export_docx().expect("export"),
            format!(
                "{:?}\n{comments:?}\n{}",
                doc.document,
                doc.revision_id_counter()
            ),
        )
    }

    /// The parts of a saved document, without the `w14:paraId`s: a paragraph
    /// that a redo creates takes a fresh one, as after Enter.
    fn without_paragraph_ids(docx: &[u8]) -> Vec<(String, Vec<u8>)> {
        use std::io::Read;
        const NAME: &str = "w14:paraId=\"";
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(docx)).expect("zip");
        (0..archive.len())
            .map(|index| {
                let mut file = archive.by_index(index).expect("part");
                let name = file.name().expect("part name").into_owned();
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).expect("read part");
                if let Ok(xml) = std::str::from_utf8(&bytes) {
                    let mut pieces = xml.split(NAME);
                    let mut out = pieces.next().unwrap_or_default().to_owned();
                    for piece in pieces {
                        out.push_str(NAME);
                        out.push_str(piece.trim_start_matches(|c: char| c.is_ascii_hexdigit()));
                    }
                    bytes = out.into_bytes();
                }
                (name, bytes)
            })
            .collect()
    }

    fn without_node_ids(model: &str) -> String {
        let mut out = String::with_capacity(model.len());
        let mut rest = model;
        while let Some(start) = rest.find("XmlNodeId(") {
            out.push_str(&rest[..start]);
            out.push_str("XmlNodeId(_");
            rest = &rest[start + "XmlNodeId(".len()..];
            rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        }
        out.push_str(rest);
        out
    }

    fn run(doc: &mut WordDocument, executor: &mut CommandExecutor, command: HeadlessCommand) {
        apply_headless_commands_with_executor_to_document(
            doc,
            executor,
            None,
            &HeadlessEditRequest {
                commands: vec![command],
            },
        )
        .expect("apply");
    }

    /// Applies `command`, then undoes and redoes it twice: every undo has to
    /// give back the state before it and every redo the state after it.
    fn assert_undo_round_trips(doc: &mut WordDocument, command: HeadlessCommand) {
        let mut executor = CommandExecutor::new();
        let before = state(doc);
        run(doc, &mut executor, command.clone());
        let after = state(doc);
        assert!(after.0 != before.0, "{command:?} changes the document");
        for round in 0..2 {
            let mut selection = None;
            let mut ctx = CommandContext::new(doc, &mut selection);
            assert!(executor.undo(&mut ctx).expect("undo"));
            let undone = state(ctx.document);
            assert!(
                undone.0 == before.0,
                "{command:?}: undo {round} saves the original bytes"
            );
            assert_eq!(
                undone.1, before.1,
                "{command:?}: undo {round} restores the model"
            );
            assert!(executor.redo(&mut ctx).expect("redo"));
            let redone = state(ctx.document);
            assert!(
                redone.0 == after.0,
                "{command:?}: redo {round} saves the same bytes"
            );
            // Elements a redo creates take fresh node ids.
            assert_eq!(
                without_node_ids(&redone.1),
                without_node_ids(&after.1),
                "{command:?}: redo {round} rebuilds the model"
            );
        }
    }

    /// Notes, section breaks and page breaks keep only what they change. Undo
    /// has to give back every byte and the whole model anyway, wherever the
    /// caret is: in the text, in a table, in an earlier or the last section.
    fn assert_break_and_note_undo(fixture: &str, tracked: bool) {
        use crate::commands::insert_endnote::InsertEndnoteCommand;
        use crate::commands::insert_footnote::InsertFootnoteCommand;
        use crate::commands::insert_manual_page_break::InsertManualPageBreakCommand;
        use crate::commands::insert_section_break::InsertSectionBreakCommand;
        use crate::word_document::SectionBreakType;

        type Make = fn(SelectionRange) -> Box<dyn Command>;
        let commands: [(&str, Make); 6] = [
            ("footnote", |at| {
                Box::new(InsertFootnoteCommand::new(at, "note".into()))
            }),
            ("marked footnote", |at| {
                Box::new(InsertFootnoteCommand::new(at, "note".into()).with_custom_mark("*".into()))
            }),
            ("endnote", |at| {
                Box::new(InsertEndnoteCommand::new(at, "note".into()))
            }),
            ("next page section", |at| {
                Box::new(InsertSectionBreakCommand::new(
                    at,
                    SectionBreakType::NextPage,
                ))
            }),
            ("continuous section", |at| {
                Box::new(InsertSectionBreakCommand::new(
                    at,
                    SectionBreakType::Continuous,
                ))
            }),
            ("page break", |at| {
                Box::new(InsertManualPageBreakCommand::new(at))
            }),
        ];
        let mut doc = load(fixture);
        if tracked {
            doc.set_revision_session(Some(RevisionSession {
                author: Some("editor".into()),
                date: Some("2026-12-31T00:00:00Z".into()),
                ..Default::default()
            }));
        }
        let before = state(&doc);
        let count = doc.paragraph_count();
        let mut applied = [0; 6];
        for paragraph in (0..count).step_by((count / 12).max(1)) {
            let length = text(&doc, paragraph).len();
            let middle = text(&doc, paragraph)
                .char_indices()
                .nth(text(&doc, paragraph).chars().count() / 2)
                .map_or(0, |(offset, _)| offset);
            for (kind, (name, make)) in commands.iter().enumerate() {
                for offset in [0, middle, length] {
                    let at = SelectionRange::collapsed(TextPosition::new(paragraph, offset));
                    let place = format!("{fixture}: {name} at {paragraph}:{offset}");
                    let mut selection = Some(at);
                    let mut ctx = CommandContext::new(&mut doc, &mut selection);
                    let mut executor = CommandExecutor::new();
                    if executor.execute(make(at), &mut ctx).is_err() {
                        // Refused here (in a note, say): nothing may change.
                        let refused = state(ctx.document);
                        assert!(refused.0 == before.0, "{place}: refused edit, bytes");
                        assert!(refused.1 == before.1, "{place}: refused edit, model");
                        continue;
                    }
                    applied[kind] += 1;
                    let after = state(ctx.document);
                    assert!(after.0 != before.0, "{place} changes the document");
                    for _ in 0..2 {
                        assert!(executor.undo(&mut ctx).expect("undo"));
                        assert_eq!(*ctx.selection, Some(at), "{place}: selection");
                        let undone = state(ctx.document);
                        assert!(undone.0 == before.0, "{place}: undo, bytes");
                        assert!(undone.1 == before.1, "{place}: undo, model");
                        assert!(executor.redo(&mut ctx).expect("redo"));
                        let redone = state(ctx.document);
                        assert!(
                            without_paragraph_ids(&redone.0) == without_paragraph_ids(&after.0),
                            "{place}: redo, parts"
                        );
                        assert!(
                            without_node_ids(&redone.1) == without_node_ids(&after.1),
                            "{place}: redo, model"
                        );
                    }
                    assert!(executor.undo(&mut ctx).expect("undo"));
                }
            }
        }
        assert!(
            applied.iter().all(|count| *count > 0),
            "{fixture}: every edit applies somewhere: {applied:?}"
        );
    }

    #[test]
    fn breaks_and_notes_undo_exactly() {
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for fixture in FIXTURES_FOR_BREAKS {
            assert_break_and_note_undo(fixture, false);
        }
    }

    #[test]
    fn tracked_breaks_and_notes_undo_exactly() {
        set_word_layout_platform(WordLayoutPlatform::Windows);
        for fixture in FIXTURES_FOR_BREAKS {
            assert_break_and_note_undo(fixture, true);
        }
    }

    fn decide(accept: bool, paragraph: usize) -> HeadlessCommand {
        let (start_paragraph, end_paragraph) = (Some(paragraph), Some(paragraph));
        if accept {
            HeadlessCommand::AcceptRevisions {
                kind: None,
                start_paragraph,
                end_paragraph,
                revision_id: None,
                revision_ids: None,
                revision_targets: None,
            }
        } else {
            HeadlessCommand::RejectRevisions {
                kind: None,
                start_paragraph,
                end_paragraph,
                revision_id: None,
                revision_ids: None,
                revision_targets: None,
            }
        }
    }

    fn add_comment(start: (usize, usize), end: (usize, usize)) -> HeadlessCommand {
        HeadlessCommand::AddComment {
            start_paragraph: start.0,
            start_offset: Some(start.1),
            end_paragraph: end.0,
            end_offset: Some(end.1),
            text: "check this".into(),
            author: Some("reviewer".into()),
            initials: None,
            date: Some("2026-10-05T00:00:00Z".into()),
        }
    }

    /// A tracked insertion and deletion in paragraph `k`.
    fn track_changes(doc: &mut WordDocument, k: usize) {
        let mut executor = CommandExecutor::new();
        doc.set_revision_session(session());
        let offset = at(doc, k, 1).1;
        run(
            doc,
            &mut executor,
            HeadlessCommand::InsertText {
                paragraph: k,
                offset,
                text: "new ".into(),
            },
        );
        let (start, end) = (at(doc, k, 6).1, at(doc, k, 7).1);
        run(
            doc,
            &mut executor,
            HeadlessCommand::ReplaceRange {
                start_paragraph: k,
                start_offset: start,
                end_paragraph: k,
                end_offset: end,
                text: String::new(),
            },
        );
        doc.set_revision_session(None);
    }

    #[test]
    fn deciding_revisions_undoes_exactly() {
        for accept in [true, false] {
            let mut doc = load("contract.docx");
            let k = text_paragraphs(&doc);
            track_changes(&mut doc, k);
            assert_undo_round_trips(&mut doc, decide(accept, k));
        }
    }

    #[test]
    fn comment_edits_undo_exactly() {
        let mut doc = load("contract.docx");
        let k = text_paragraphs(&doc);
        let comment = add_comment(at(&doc, k, 1), at(&doc, k, 3));
        assert_undo_round_trips(&mut doc, comment);
        let comment = add_comment(at(&doc, k, 1), at(&doc, k + 2, 2));
        assert_undo_round_trips(&mut doc, comment);

        let mut executor = CommandExecutor::new();
        let comment = add_comment(at(&doc, k + 1, 0), at(&doc, k + 1, 2));
        run(&mut doc, &mut executor, comment);
        let comment_id = doc.comments.keys().next().expect("comment").clone();
        assert_undo_round_trips(
            &mut doc,
            HeadlessCommand::ResolveComment {
                comment_id: comment_id.clone(),
                resolved: true,
            },
        );
        assert_undo_round_trips(
            &mut doc,
            HeadlessCommand::UpdateComment {
                comment_id: comment_id.clone(),
                text: "checked".into(),
            },
        );
        assert_undo_round_trips(
            &mut doc,
            HeadlessCommand::ReplyToComment {
                comment_id,
                text: "agreed".into(),
                author: Some("author".into()),
                initials: None,
                date: Some("2026-10-05T00:00:00Z".into()),
            },
        );
    }

    /// Undo and redo exchange the document instead of running the edit again.
    #[test]
    fn an_edit_that_runs_once_undoes_and_redoes_exactly() {
        let mut doc = load("contract.docx");
        let k = text_paragraphs(&doc);
        let insert = HeadlessCommand::InsertText {
            paragraph: k,
            offset: 0,
            text: "once".into(),
        };
        let comment = add_comment(at(&doc, k + 1, 0), at(&doc, k + 1, 2));
        let before = state(&doc);
        let mut executor = CommandExecutor::new();
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut doc, &mut selection);
        let edit = RunOnceEditCommand::new("word_test", move |document| {
            for command in [insert, comment] {
                run(document, &mut CommandExecutor::new(), command);
            }
            Ok(())
        });
        executor.execute(Box::new(edit), &mut ctx).expect("edit");
        let after = state(ctx.document);
        assert!(after.0 != before.0);
        for _ in 0..2 {
            assert!(executor.undo(&mut ctx).expect("undo"));
            assert!(state(ctx.document) == before);
            assert!(executor.redo(&mut ctx).expect("redo"));
            assert!(state(ctx.document) == after);
        }

        let failing = RunOnceEditCommand::new("word_test", |document| {
            document.create_bookmark_at_paragraph(0, "left_behind")?;
            Err("no".into())
        });
        assert!(executor.execute(Box::new(failing), &mut ctx).is_err());
        assert!(state(ctx.document) == after);
    }

    /// Copying only the replaced paragraphs undoes and redoes what a copy of
    /// the whole document does, a failed edit included.
    #[test]
    fn replacements_that_list_their_paragraphs_undo_and_redo_exactly() {
        for (fixture, query) in [
            ("contract.docx", "契約"),
            ("yokohama.docx", "横浜"),
            ("header-footer-sections.docx", "e"),
        ] {
            let loaded = || {
                let mut doc = load(fixture);
                doc.ensure_roundtrip_xml().expect("round-trip XML");
                doc
            };
            let doc = loaded();
            let commands: Vec<_> = (0..doc.paragraph_count())
                .rev()
                .filter(|&index| doc.is_body_paragraph_surface(index))
                .flat_map(|index| {
                    let text = text(&doc, index);
                    let places: Vec<_> = text.match_indices(query).map(|(at, _)| at).collect();
                    places.into_iter().rev().map(move |at| (index, at))
                })
                .map(|(index, at)| HeadlessCommand::ReplaceRange {
                    start_paragraph: index,
                    start_offset: at,
                    end_paragraph: index,
                    end_offset: at + query.len(),
                    text: "置き換え".into(),
                })
                .filter(|command| {
                    replaced_paragraphs(&doc, std::slice::from_ref(command)).is_some()
                })
                .collect();
            let listed = replaced_paragraphs(&doc, &commands);
            assert!(
                listed.as_ref().is_some_and(|list| !list.is_empty()),
                "{fixture}"
            );
            let run = |changes: Option<Vec<usize>>, fails: bool| {
                let mut doc = loaded();
                let before = state(&doc);
                let commands = commands.clone();
                let edit = move |document: &mut WordDocument| {
                    apply_headless_commands_with_executor_to_document(
                        document,
                        &mut CommandExecutor::new(),
                        None,
                        &HeadlessEditRequest {
                            commands: commands.clone(),
                        },
                    )
                    .map_err(|error| error.to_string())?;
                    if fails {
                        return Err("no".into());
                    }
                    Ok(())
                };
                let edit: Box<dyn Command> = match changes {
                    Some(changes) => Box::new(SnapshotEditCommand::in_paragraphs(
                        "word_test",
                        changes,
                        edit,
                    )),
                    None => Box::new(RunOnceEditCommand::new("word_test", edit)),
                };
                let mut executor = CommandExecutor::new();
                let mut selection = None;
                let mut ctx = CommandContext::new(&mut doc, &mut selection);
                let result = executor.execute(edit, &mut ctx);
                assert_eq!(result.is_err(), fails, "{fixture}: {result:?}");
                let after = state(ctx.document);
                assert!((after == before) == fails, "{fixture}: edit");
                if !fails {
                    for _ in 0..2 {
                        assert!(executor.undo(&mut ctx).expect("undo"));
                        assert!(state(ctx.document) == before, "{fixture}: undo");
                        assert!(executor.redo(&mut ctx).expect("redo"));
                        // An edit that runs again makes its nodes anew.
                        assert!(state(ctx.document).0 == after.0, "{fixture}: redo");
                    }
                }
                after
            };
            assert!(run(listed.clone(), false) == run(None, false), "{fixture}");
            run(listed, true);
        }
    }

    /// A table edit keeps its table rather than a copy of the whole document.
    #[test]
    fn table_edits_undo_exactly() {
        let table = 0;
        let edits = [
            HeadlessCommand::SetTableCellShading {
                table_order_index: table,
                row: 0,
                column: 0,
                color: Some("#ffee00".into()),
            },
            HeadlessCommand::SetTableAlignment {
                table_order_index: table,
                alignment: "center".into(),
            },
            HeadlessCommand::SetTableCellVerticalAlignment {
                table_order_index: table,
                row: 0,
                column: 0,
                alignment: "bottom".into(),
            },
            HeadlessCommand::DeleteTableRow {
                table_order_index: table,
                row_index: 0,
            },
            HeadlessCommand::DeleteTableColumn {
                table_order_index: table,
                column_index: 0,
            },
            HeadlessCommand::DeleteTableCell {
                table_order_index: table,
                row: 0,
                column: 0,
                direction: jade_docx_headless_api::HeadlessTableCellDeleteDirection::ShiftLeft,
            },
            HeadlessCommand::InsertTableCell {
                table_order_index: table,
                row: 0,
                column: 0,
                direction: jade_docx_headless_api::HeadlessTableCellInsertDirection::ShiftRight,
            },
            HeadlessCommand::DeleteTable {
                table_order_index: table,
            },
        ];
        // A plain table, merged cells, and one that holds another.
        for name in [
            "table-cell-preferred-widths.docx",
            "table-complex-merged-continuations.docx",
            "table-nested.docx",
        ] {
            for edit in &edits {
                // A comment and a bookmark in the first cell go with it.
                let mut doc = load(name);
                let cell = doc.first_paragraph_of_table_order(table).expect("a table");
                if !text(&doc, cell).is_empty() {
                    let end = text(&doc, cell).len();
                    run(
                        &mut doc,
                        &mut CommandExecutor::new(),
                        add_comment((cell, 0), (cell, end)),
                    );
                }
                doc.create_bookmark_at_paragraph(cell, "in_cell")
                    .expect("bookmark");
                assert_undo_round_trips(&mut doc, edit.clone());
            }
        }
    }

    /// Row, column and merge edits rebuild the table's XML, so undoing one has
    /// to give back the elements the undo of the edit before it refers to.
    #[test]
    fn consecutive_table_edits_undo_exactly() {
        let table_order_index = 0;
        let cells = |columns: std::ops::Range<usize>| {
            columns
                .map(|column| HeadlessTableCellSelection {
                    row: 0,
                    column,
                    column_span: 1,
                })
                .collect::<Vec<_>>()
        };
        let edits = [
            HeadlessCommand::SetTableCellShading {
                table_order_index,
                row: 0,
                column: 0,
                color: Some("#ffee00".into()),
            },
            HeadlessCommand::SetTableAlignment {
                table_order_index,
                alignment: "right".into(),
            },
            HeadlessCommand::SetTableColumnWidths {
                table_order_index,
                widths: vec![60.0, 90.0],
            },
            HeadlessCommand::InsertTableRow {
                table_order_index,
                row_index: 1,
                template_row: Some(0),
            },
            HeadlessCommand::InsertTableColumn {
                table_order_index,
                column_index: 1,
                width: None,
                template_column: Some(0),
            },
            HeadlessCommand::DeleteTableRow {
                table_order_index,
                row_index: 0,
            },
            HeadlessCommand::MergeTableCells {
                table_order_index,
                selected_cells: cells(0..2),
            },
            HeadlessCommand::SplitTableCell {
                table_order_index,
                row: 0,
                column: 0,
                columns: 2,
                rows: 1,
            },
        ];
        for first in &edits {
            for second in &edits {
                let mut doc = load("table2x2.docx");
                let mut executor = CommandExecutor::new();
                let mut states = vec![state(&doc)];
                for edit in [first, second] {
                    let request = HeadlessEditRequest {
                        commands: vec![edit.clone()],
                    };
                    // The first edit can leave nothing for the second to do.
                    let applied = apply_headless_commands_with_executor_to_document(
                        &mut doc,
                        &mut executor,
                        None,
                        &request,
                    );
                    if applied.is_ok() && executor.undo_depth() == states.len() {
                        states.push(state(&doc));
                    }
                }
                assert!(states.len() > 1, "{first:?} applies");
                for before in states.iter().rev().skip(1) {
                    let mut selection = None;
                    let undone = executor
                        .undo(&mut CommandContext::new(&mut doc, &mut selection))
                        .unwrap_or_else(|error| panic!("{first:?}, {second:?}: {error}"));
                    assert!(undone);
                    assert!(
                        state(&doc) == *before,
                        "{first:?}, {second:?}: undo restores the document and its node ids"
                    );
                }
            }
        }
    }

    /// The review commands keep the paragraphs they touch rather than a copy
    /// of the whole document, which on a long document was most of their time.
    #[test]
    fn review_edits_keep_their_paragraphs_instead_of_a_snapshot() {
        let mut doc = load("contract.docx");
        let k = text_paragraphs(&doc);
        track_changes(&mut doc, k);
        for accept in [true, false] {
            let scope = doc.revision_decision_scope(accept, None, Some(k), Some(k), None, None);
            assert_eq!(scope, EditScope::Paragraphs(Some((k, k))));
            let mut command = SnapshotEditCommand::with_scope("decide", scope, move |doc| {
                doc.decide_revisions_unguarded(accept, None, Some(k), Some(k), None, None)
                    .map(|_| ())
            });
            let mut selection = None;
            let mut ctx = CommandContext::new(&mut doc, &mut selection);
            command.apply(&mut ctx).expect("decide");
            assert!(matches!(
                command.undo,
                Some(EditCheckpoint::Paragraphs { .. })
            ));
            command.undo(&mut ctx).expect("undo");
        }
    }

    /// Rejecting an inserted paragraph mark joins two paragraphs, which the
    /// paragraph backups cannot undo; that decision keeps a snapshot.
    #[test]
    fn decisions_that_join_paragraphs_keep_a_snapshot() {
        let mut doc = load("contract.docx");
        let k = text_paragraphs(&doc);
        let mut executor = CommandExecutor::new();
        doc.set_revision_session(session());
        let offset = at(&doc, k, 2).1;
        run(
            &mut doc,
            &mut executor,
            HeadlessCommand::InsertParagraphBreak {
                paragraph: k,
                offset,
                count: 1,
            },
        );
        doc.set_revision_session(None);
        assert_eq!(
            doc.revision_decision_scope(false, None, Some(k), Some(k + 1), None, None),
            EditScope::Document
        );
        assert_undo_round_trips(&mut doc, {
            let mut command = decide(false, k);
            if let HeadlessCommand::RejectRevisions { end_paragraph, .. } = &mut command {
                *end_paragraph = Some(k + 1);
            }
            command
        });
    }

    /// A mutation that fails part-way leaves nothing changed behind it.
    #[test]
    fn a_failed_review_edit_leaves_the_document_unchanged() {
        let mut doc = load("contract.docx");
        let k = text_paragraphs(&doc);
        let ((_, start), (_, end)) = (at(&doc, k, 1), at(&doc, k, 3));
        let before = state(&doc);
        let mut command = SnapshotEditCommand::with_scope(
            "add_comment",
            EditScope::Paragraphs(Some((k, k))),
            move |doc| {
                doc.add_comment(crate::word_document::AddCommentRequest {
                    start_paragraph: k,
                    start_offset: start,
                    end_paragraph: k,
                    end_offset: end,
                    text: "check this".into(),
                    author: None,
                    initials: None,
                    date: None,
                })?;
                Err("failed after anchoring".into())
            },
        );
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut doc, &mut selection);
        command.apply(&mut ctx).expect_err("the mutation fails");
        assert!(command.undo.is_none());
        let after = state(&doc);
        assert!(
            after.0 == before.0,
            "the failed edit saves the original bytes"
        );
        assert_eq!(
            after.1, before.1,
            "the failed edit leaves the model as it was"
        );
    }

    /// A delete across paragraphs keeps no snapshot; when it takes a whole
    /// comment range with it, the comment goes too and undo brings it back.
    #[test]
    fn deleting_across_paragraphs_undoes_the_comments_it_orphans() {
        let mut doc = load("contract.docx");
        let k = text_paragraphs(&doc);
        let delete = HeadlessCommand::ReplaceRange {
            start_paragraph: k,
            start_offset: at(&doc, k, 1).1,
            end_paragraph: k + 2,
            end_offset: at(&doc, k + 2, 1).1,
            text: String::new(),
        };
        assert_undo_round_trips(&mut doc, delete.clone());

        let mut doc = load("contract.docx");
        let mut executor = CommandExecutor::new();
        let comment = add_comment(at(&doc, k + 1, 0), at(&doc, k + 1, 2));
        run(&mut doc, &mut executor, comment);
        let comments = doc.comments.len();
        let before = state(&doc);
        run(&mut doc, &mut executor, delete.clone());
        assert_eq!(
            doc.comments.len(),
            comments - 1,
            "the orphaned comment goes"
        );
        let mut selection = None;
        let mut ctx = CommandContext::new(&mut doc, &mut selection);
        assert!(executor.undo(&mut ctx).expect("undo"));
        let undone = state(&doc);
        assert!(undone.0 == before.0, "undo saves the original bytes");
        assert_eq!(undone.1, before.1, "undo brings the comment back");
        assert_undo_round_trips(&mut doc, delete);
    }

    /// Deleting the first comment of a thread takes its reply with it (Word's
    /// "Delete thread"), and a single undo brings both back.
    #[test]
    fn deleting_a_thread_root_takes_its_replies_in_one_undo_step() {
        let mut doc = load("comment.docx");
        assert_eq!(
            doc.comments
                .get("1")
                .and_then(|comment| comment.thread_parent_id.as_deref()),
            Some("0")
        );
        assert_undo_round_trips(
            &mut doc,
            HeadlessCommand::DeleteComment {
                comment_id: "0".into(),
            },
        );
        // The round trip ends redone.
        assert!(
            doc.comments.is_empty(),
            "the reply goes with its parent: {:?}",
            doc.comments.keys().collect::<Vec<_>>()
        );
        assert!(doc.referenced_comment_ids().is_empty());
    }

    /// Deleting the text a thread is anchored to unanchors the comment and its
    /// reply together. Deleting the comment already takes the reply, which
    /// must not then fail the edit as a comment that cannot be found.
    #[test]
    fn deleting_text_that_orphans_a_thread_takes_it_whole() {
        let mut doc = load("contract.docx");
        let k = text_paragraphs(&doc);
        let mut executor = CommandExecutor::new();
        let comments = doc.comments.len();
        let existing: HashSet<String> = doc.comments.keys().cloned().collect();
        let comment = add_comment(at(&doc, k + 1, 0), at(&doc, k + 1, 2));
        run(&mut doc, &mut executor, comment);
        let root = doc
            .comments
            .keys()
            .find(|id| !existing.contains(*id))
            .expect("the new comment")
            .clone();
        run(
            &mut doc,
            &mut executor,
            HeadlessCommand::ReplyToComment {
                comment_id: root,
                text: "agreed".into(),
                author: Some("author".into()),
                initials: None,
                date: Some("2026-10-05T00:00:00Z".into()),
            },
        );
        assert_eq!(doc.comments.len(), comments + 2);
        let delete = HeadlessCommand::ReplaceRange {
            start_paragraph: k,
            start_offset: at(&doc, k, 1).1,
            end_paragraph: k + 2,
            end_offset: at(&doc, k + 2, 1).1,
            text: String::new(),
        };
        assert_undo_round_trips(&mut doc, delete);
        assert_eq!(doc.comments.len(), comments, "the thread goes whole");
    }

    /// A reply anchored away from its parent outlives an edit that unanchors
    /// only the parent. It goes with the parent all the same, and undo has to
    /// restore its anchors in a paragraph the edit itself never touched.
    #[test]
    fn a_reply_anchored_elsewhere_goes_with_its_orphaned_parent_and_comes_back() {
        use std::io::Read;

        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../public/fixtures/comment.docx");
        let bytes = std::fs::read(path).expect("read fixture");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("open fixture");
        let mut files = std::collections::HashMap::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).expect("package entry");
            let mut contents = Vec::new();
            entry.read_to_end(&mut contents).expect("read part");
            files.insert(entry.name().unwrap().into_owned(), contents);
        }
        let document = String::from_utf8(files["word/document.xml"].clone()).expect("UTF-8");
        let body_start = document.find("<w:body>").expect("body") + "<w:body>".len();
        let body_end = document.find("<w:sectPr").expect("sectPr");
        let plain = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
        let anchored = |id: u32, text: &str| {
            format!(
                r#"<w:p><w:commentRangeStart w:id="{id}"/><w:r><w:t>{text}</w:t></w:r><w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r></w:p>"#
            )
        };
        let document = format!(
            "{}{}{}{}{}{}{}",
            &document[..body_start],
            plain("First paragraph"),
            anchored(0, "Parent anchor"),
            plain("Third paragraph"),
            plain("Fourth paragraph"),
            anchored(1, "Reply anchor"),
            &document[body_end..]
        );
        let input = jade_docx_writer::write_docx(
            &files,
            &std::collections::HashMap::from([(
                "word/document.xml".to_string(),
                document.into_bytes(),
            )]),
        )
        .expect("build package");
        let mut doc =
            executor::block_on(WordDocument::load(&input, &Options::default())).expect("load");
        assert_eq!(
            doc.comments
                .get("1")
                .and_then(|comment| comment.thread_parent_id.as_deref()),
            Some("0")
        );

        // Paragraphs 0..=2 join into one; the reply's paragraph moves up to 2.
        let delete = HeadlessCommand::ReplaceRange {
            start_paragraph: 0,
            start_offset: at(&doc, 0, 1).1,
            end_paragraph: 2,
            end_offset: at(&doc, 2, 1).1,
            text: String::new(),
        };
        assert_undo_round_trips(&mut doc, delete);
        assert!(
            doc.comments.is_empty(),
            "the reply goes with its parent: {:?}",
            doc.comments.keys().collect::<Vec<_>>()
        );
        assert!(doc.referenced_comment_ids().is_empty());
        assert_eq!(text(&doc, 2), "Reply anchor");
    }
}
