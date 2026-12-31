use super::insert_paragraph_break::InsertParagraphBreakCommand;
use super::insert_text::InsertTextCommand;
use super::snapshot_edit::{EditCheckpoint, EditScope};
use super::{Command, CommandContext, CommandError, CommandResult, HistoryRenderFootprint};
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
                self.run(InsertTextCommand::new(self.range, String::new(), None), ctx)?;
            }
            let caret = ctx.selection.ok_or(CommandError::InvalidSelection)?.focus;
            if caret.offset == 0 {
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
