//! Undo and redo for an edit of text in many body paragraphs at once.
//!
//! Replace All copied the whole document before it ran: the body model and the
//! tree of `document.xml`. On a 149-page document that was about half of the
//! first Replace All, whatever it replaced. Here only the paragraphs it
//! changes are copied, and a journal keeps the XML it changes.

use super::{CommandContext, CommandError, CommandResult};
use crate::document::{Document, Paragraph};
use crate::docx_xml::XmlEditJournal;
use crate::word_document::PackageStateSnapshot;

/// The state on the other side of an edit that changes the text of some body
/// paragraphs and adds and removes none.
pub(super) struct ParagraphsExchange {
    paragraphs: Vec<(usize, Paragraph)>,
    /// The document without its body: small, and copied so that nothing the
    /// edit does next to the paragraphs is missed.
    outside_body: Document,
    package: PackageStateSnapshot,
    next_revision_id: u32,
    /// `None` while the edit runs: the document records it.
    xml: Option<XmlEditJournal>,
}

impl ParagraphsExchange {
    /// Keeps the document as it is before an edit of `paragraphs`. End the
    /// edit with [`Self::finish`], whether it succeeded or not.
    pub(super) fn begin(ctx: &mut CommandContext<'_>, paragraphs: &[usize]) -> CommandResult<Self> {
        let paragraphs = paragraphs
            .iter()
            .map(|&index| {
                let paragraph = ctx
                    .document
                    .paragraph(index)
                    .ok_or(CommandError::ParagraphUnavailable)?;
                Ok((index, paragraph.clone()))
            })
            .collect::<CommandResult<Vec<_>>>()?;
        let document = ctx
            .document
            .document_mut()
            .ok_or(CommandError::DocumentUnavailable)?;
        let body = document.body.take();
        let outside_body = document.clone();
        document.body = body;
        ctx.document
            .raw_document
            .as_mut()
            .ok_or(CommandError::DocumentUnavailable)?
            .begin_batch_journal();
        Ok(Self {
            paragraphs,
            outside_body,
            package: ctx.document.package_state(),
            next_revision_id: ctx.document.revision_id_counter(),
            xml: None,
        })
    }

    /// Ends the edit.
    pub(super) fn finish(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let raw = ctx.document.raw_document.as_mut();
        self.xml = raw.and_then(|raw| raw.finish_batch_journal());
        self.xml.as_ref().map(drop).ok_or_else(xml_replaced)
    }

    /// Puts this state in the document and returns the one it replaces.
    pub(super) fn exchange(mut self, ctx: &mut CommandContext<'_>) -> CommandResult<Self> {
        let journal = self.xml.take().ok_or_else(xml_replaced)?;
        let raw = ctx.document.raw_document.as_mut();
        let xml = raw
            .ok_or_else(xml_replaced)?
            .roll_back(journal)
            .map_err(|error| CommandError::Custom(error.to_string()))?;
        for (index, paragraph) in &mut self.paragraphs {
            let current = ctx
                .document
                .paragraph_mut(*index)
                .ok_or(CommandError::ParagraphUnavailable)?;
            std::mem::swap(current, paragraph);
        }
        let document = ctx
            .document
            .document_mut()
            .ok_or(CommandError::DocumentUnavailable)?;
        std::mem::swap(document, &mut self.outside_body);
        document.body = self.outside_body.body.take();
        let package = ctx.document.take_package_state();
        ctx.document.restore_package_state(self.package);
        let next_revision_id = ctx.document.revision_id_counter();
        ctx.document
            .restore_revision_id_counter(self.next_revision_id);
        ctx.document.rebuild_paragraph_surfaces();
        Ok(Self {
            paragraphs: self.paragraphs,
            outside_body: self.outside_body,
            package,
            next_revision_id,
            xml: Some(xml),
        })
    }
}

fn xml_replaced() -> CommandError {
    CommandError::Custom("round-trip XML changed outside the edit".into())
}
