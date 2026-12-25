//! Undo for edits that replace one top-level body element with several.
//!
//! Inserting a table splits the caret paragraph at most and puts the table
//! next to it. A snapshot for that copied the whole body model and
//! `document.xml`; this keeps the one element, the section ranges and page
//! settings derived from the body, the package parts and a journal of the
//! round-trip XML.

use super::raw_xml_undo::RawXmlUndo;
use super::{CommandContext, CommandError, CommandResult};
use crate::document::{BodyElement, PageSettings, SectionProperties, SectionRange};
use crate::word_document::PackageStateSnapshot;

#[derive(Debug)]
pub(crate) struct BodyElementUndo {
    index: usize,
    element: BodyElement,
    element_count: usize,
    sections: Vec<SectionRange>,
    default_section: Option<SectionProperties>,
    page_settings: Option<PageSettings>,
    package: PackageStateSnapshot,
    next_revision_id: u32,
    raw_xml: RawXmlUndo,
}

impl BodyElementUndo {
    /// Starts an edit that changes the top-level element `index` and adds
    /// elements next to it, but touches no other one.
    pub(crate) fn begin(ctx: &mut CommandContext<'_>, index: usize) -> CommandResult<Self> {
        let document = ctx
            .document
            .document
            .as_ref()
            .ok_or(CommandError::DocumentUnavailable)?;
        let elements = document
            .body
            .as_ref()
            .map(|body| body.elements.as_slice())
            .unwrap_or_default();
        let mut undo = Self {
            index,
            element: elements
                .get(index)
                .cloned()
                .ok_or(CommandError::ParagraphUnavailable)?,
            element_count: elements.len(),
            sections: document.sections.clone(),
            default_section: document.default_section.clone(),
            page_settings: document.page_settings.clone(),
            package: ctx.document.package_state(),
            next_revision_id: ctx.document.revision_id_counter(),
            raw_xml: RawXmlUndo::default(),
        };
        undo.raw_xml.begin(ctx);
        Ok(undo)
    }

    /// Ends a successful edit.
    pub(crate) fn finish(&mut self, ctx: &mut CommandContext<'_>) {
        self.raw_xml.finish(ctx, true);
    }

    /// Puts the document back after an edit that failed part-way.
    pub(crate) fn abort(mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        self.raw_xml.abort(ctx);
        self.restore_model(ctx)
    }

    pub(crate) fn undo(mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        std::mem::take(&mut self.raw_xml).undo(ctx, |ctx| self.restore_model(ctx))
    }

    fn restore_model(self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let document = ctx
            .document
            .document_mut()
            .ok_or(CommandError::DocumentUnavailable)?;
        let elements = &mut document
            .body
            .as_mut()
            .ok_or(CommandError::DocumentUnavailable)?
            .elements;
        let added = elements
            .len()
            .checked_sub(self.element_count)
            .ok_or_else(|| CommandError::Custom("the edit removed body elements".into()))?;
        elements.splice(self.index..=self.index + added, [self.element]);
        document.sections = self.sections;
        document.default_section = self.default_section;
        document.page_settings = self.page_settings;
        ctx.document.restore_package_state(self.package);
        ctx.document
            .restore_revision_id_counter(self.next_revision_id);
        ctx.document.rebuild_paragraph_surfaces();
        Ok(())
    }
}
