use super::insert_paragraph_break::InsertParagraphBreakCommand;
use super::insert_text::InsertTextCommand;
use super::snapshot_edit::{EditCheckpoint, EditScope};
use super::text_edit::run_carries_content;
use super::{
    Command, CommandContext, CommandError, CommandExecutor, CommandResult, HistoryRenderFootprint,
};
use crate::document::Run;
use crate::headless_api::apply_headless_text_replacement;
use crate::word_document::WordDocument;
use jade_docx_headless_api::HeadlessCommand;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use jade_docx_reader::word_platform::{word_layout_platform, WordLayoutPlatform};
use jade_docx_reader::PAGE_BREAK_STR;

/// Windows Word inserts a dedicated paragraph for the ribbon/keyboard page break.
pub struct InsertManualPageBreakCommand {
    range: SelectionRange,
    applied: Vec<Step>,
    previous_selection: Option<SelectionRange>,
}

/// One part of the edit, with what undoes it.
enum Step {
    Command(Box<dyn Command>),
    Edit(EditCheckpoint),
}

impl InsertManualPageBreakCommand {
    pub fn new(range: SelectionRange) -> Self {
        Self {
            range,
            applied: Vec::new(),
            previous_selection: None,
        }
    }

    /// Whether Windows Word's page-break command supports this selection.
    pub fn supports(document: &WordDocument, range: SelectionRange) -> bool {
        if word_layout_platform() != WordLayoutPlatform::Windows {
            return false;
        }
        let (start, end) = range.normalized();
        let start = document.manual_page_break_anchor(start.paragraph);
        let end = document.manual_page_break_anchor(end.paragraph);
        matches!((start, end), (Some((_, false, _)), Some((_, false, _))))
            || matches!(start, Some((_, true, _))) && start == end
    }

    fn run(
        &mut self,
        mut command: impl Command + 'static,
        ctx: &mut CommandContext<'_>,
    ) -> CommandResult<()> {
        command.apply(ctx)?;
        self.applied.push(Step::Command(Box::new(command)));
        Ok(())
    }

    /// Runs an edit of the document that changes no more than `scope`.
    fn edit<T>(
        &mut self,
        ctx: &mut CommandContext<'_>,
        scope: EditScope,
        edit: impl FnOnce(&mut WordDocument) -> Result<T, String>,
    ) -> CommandResult<T> {
        let checkpoint = EditCheckpoint::begin(ctx, scope)?;
        match edit(ctx.document) {
            Ok(value) => {
                self.applied.push(Step::Edit(checkpoint.finish(ctx)));
                Ok(value)
            }
            Err(error) => {
                checkpoint.abort(ctx)?;
                Err(CommandError::Custom(error))
            }
        }
    }

    /// Undoes the parts that were applied, last first.
    fn undo_applied(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        while let Some(step) = self.applied.pop() {
            match step {
                Step::Command(mut command) => command.undo(ctx)?,
                Step::Edit(checkpoint) => checkpoint.undo(ctx)?,
            }
        }
        *ctx.selection = self.previous_selection;
        Ok(())
    }

    fn insert(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let (start, _) = self.range.normalized();
        let (_, before_table, _) = ctx
            .document
            .manual_page_break_anchor(start.paragraph)
            .ok_or(CommandError::ParagraphUnavailable)?;

        let anchor = if before_table {
            start.paragraph
        } else {
            *ctx.selection = Some(self.range);
            if !self.range.is_collapsed() {
                // With the notes, equations and pictures it holds.
                let range = self.range;
                let (start, end) = range.normalized();
                *ctx.selection = self.edit(ctx, EditScope::Document, |document| {
                    apply_headless_text_replacement(
                        document,
                        &mut CommandExecutor::new(),
                        Some(range),
                        &HeadlessCommand::ReplaceRange {
                            start_paragraph: start.paragraph,
                            start_offset: start.offset,
                            end_paragraph: end.paragraph,
                            end_offset: end.offset,
                            text: String::new(),
                        },
                    )
                    .map_err(|error| error.to_string())
                })?;
            }
            let caret = ctx.selection.ok_or(CommandError::InvalidSelection)?.focus;
            // Behind only recorded deletions is the start of the paragraph:
            // a split there leaves an empty one when they are accepted.
            if only_deletions_before(ctx.document, caret) {
                caret.paragraph
            } else {
                self.run(
                    InsertParagraphBreakCommand::new(SelectionRange::collapsed(caret)),
                    ctx,
                )?;
                ctx.selection
                    .ok_or(CommandError::InvalidSelection)?
                    .focus
                    .paragraph
            }
        };

        let scope = ctx
            .document
            .containing_body_index(anchor)
            .map_or(EditScope::Document, EditScope::BodyElement);
        let paragraph = self.edit(ctx, scope, |document| {
            document.insert_manual_page_break_paragraph(anchor)
        })?;
        let at_break = SelectionRange::collapsed(TextPosition::new(paragraph, 0));
        self.run(
            InsertTextCommand::new(at_break, PAGE_BREAK_STR.to_owned(), None),
            ctx,
        )?;
        if ctx.document.revision_session().is_some() {
            let scope = EditScope::Paragraphs(Some((paragraph, paragraph)));
            self.edit(ctx, scope, |document| {
                document.mark_inserted_paragraph_break(paragraph)
            })?;
        }
        if !before_table {
            *ctx.selection = Some(SelectionRange::collapsed(TextPosition::new(
                paragraph + 1,
                0,
            )));
        }
        Ok(())
    }
}

/// Whether everything in the paragraph of `caret` in front of it is recorded
/// as deleted, and in those that go into it without their deleted marks. An
/// object at a caret that is not at the start counts as in front of it.
fn only_deletions_before(document: &WordDocument, caret: TextPosition) -> bool {
    let is_at_start = caret.offset == 0;
    let caret = document.rendered_to_model_text_position(caret);
    let is_deleted = |run: &Run| {
        run.revision.as_ref().is_some_and(|mark| mark.is_deletion())
            || (run.text.is_empty() && !run_carries_content(run))
    };
    let mut start = 0;
    let is_first = is_at_start
        || document
            .paragraph(caret.paragraph)
            .is_some_and(|paragraph| {
                paragraph
                    .runs
                    .iter()
                    .take_while(|run| {
                        let is_before =
                            start < caret.offset || (start == caret.offset && run.text.is_empty());
                        start += run.text.len();
                        is_before
                    })
                    .all(is_deleted)
            });
    is_first
        && (0..caret.paragraph)
            .rev()
            .filter(|&index| !document.is_note_paragraph_surface(index))
            .map_while(|index| document.paragraph(index))
            .take_while(|paragraph| {
                (paragraph.properties.as_ref())
                    .and_then(|properties| properties.mark_revision.as_ref())
                    .is_some_and(|mark| mark.is_deletion())
            })
            .all(|paragraph| paragraph.runs.iter().all(is_deleted))
}

impl Command for InsertManualPageBreakCommand {
    fn name(&self) -> &'static str {
        "insert_manual_page_break"
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.applied.clear();
        if !Self::supports(ctx.document, self.range) {
            return Err(CommandError::UnsupportedSelection);
        }
        let (start, end) = self.range.normalized();
        // A text edit with a paragraph boundary has the same protection
        // requirements, including the restrictions inside content controls.
        let structural_edit = HeadlessCommand::ReplaceRange {
            start_paragraph: start.paragraph,
            start_offset: start.offset,
            end_paragraph: end.paragraph,
            end_offset: end.offset,
            text: "\n".to_owned(),
        };
        if let Some(reason) = ctx.document.headless_edit_refusal(&structural_edit) {
            return Err(CommandError::Custom(reason.to_owned()));
        }
        for position in [start, end] {
            ctx.document
                .validate_text_position_boundary(
                    ctx.document.rendered_to_model_text_position(position),
                )
                .map_err(CommandError::Custom)?;
        }
        self.previous_selection = *ctx.selection;
        if let Err(error) = self.insert(ctx) {
            self.undo_applied(ctx)?;
            return Err(error);
        }
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        if self.applied.is_empty() {
            return Err(CommandError::Custom("missing page-break undo state".into()));
        }
        self.undo_applied(ctx)
    }

    fn history_render_footprint(&self) -> HistoryRenderFootprint {
        HistoryRenderFootprint::Structural
    }
}
