//! Undo for edits that change, remove or add elements next to one top-level
//! body element.
//!
//! Inserting a table splits the caret paragraph at most and puts the table
//! next to it, and a table's own edits stay in the table. A snapshot for that
//! copied the whole body model and `document.xml`; this keeps the one element,
//! the bookmarks, section ranges and page settings that refer to the body, the
//! package parts and a journal of the round-trip XML.

use super::raw_xml_undo::RawXmlUndo;
use super::{CommandContext, CommandError, CommandResult};
use crate::document::{BodyElement, Bookmark, PageSettings, SectionProperties, SectionRange};
use crate::word_document::PackageStateSnapshot;
use std::collections::BTreeSet;

#[derive(Debug)]
pub(crate) struct BodyElementUndo {
    index: usize,
    element: BodyElement,
    /// A later element the edit also changes in place; see
    /// [`Self::begin_section_break`].
    section_end: Option<(usize, BodyElement)>,
    /// The notes there were, for an edit that adds one; see
    /// [`Self::begin_note`].
    notes: Option<NoteIds>,
    element_count: usize,
    bookmarks: Vec<Bookmark>,
    sections: Vec<SectionRange>,
    default_section: Option<SectionProperties>,
    page_settings: Option<PageSettings>,
    package: PackageStateSnapshot,
    next_revision_id: u32,
    raw_xml: RawXmlUndo,
}

/// Which notes a document has. An edit that only adds a note is undone by
/// dropping what is not listed here.
#[derive(Debug)]
struct NoteIds {
    footnotes: BTreeSet<String>,
    endnotes: BTreeSet<String>,
    custom_mark_footnotes: BTreeSet<String>,
    custom_mark_endnotes: BTreeSet<String>,
}

impl BodyElementUndo {
    /// [`Self::begin`] for a section break in the element `index`. The break
    /// also gives the section after it a start type, which is kept on the
    /// paragraph that ends the section.
    pub(crate) fn begin_section_break(
        ctx: &mut CommandContext<'_>,
        index: usize,
    ) -> CommandResult<Self> {
        let section_end = ctx.document.document.as_ref().and_then(|document| {
            let section = document
                .sections
                .iter()
                .find(|section| section.start <= index && index < section.end)?;
            let end = section.end.checked_sub(1).filter(|end| *end != index)?;
            let element = document.body.as_ref()?.elements.get(end)?;
            // A section that ends in anything else is the last one, whose
            // properties are the document's own.
            matches!(element, BodyElement::Paragraph(_)).then(|| (end, element.clone()))
        });
        let mut undo = Self::begin(ctx, index)?;
        undo.section_end = section_end;
        Ok(undo)
    }

    /// [`Self::begin`] for an edit that puts a new note's reference in the
    /// element `index`.
    pub(crate) fn begin_note(ctx: &mut CommandContext<'_>, index: usize) -> CommandResult<Self> {
        let document = ctx
            .document
            .document
            .as_ref()
            .ok_or(CommandError::DocumentUnavailable)?;
        let notes = NoteIds {
            footnotes: document.footnotes.keys().cloned().collect(),
            endnotes: document.endnotes.keys().cloned().collect(),
            custom_mark_footnotes: document.custom_mark_footnotes.clone(),
            custom_mark_endnotes: document.custom_mark_endnotes.clone(),
        };
        let mut undo = Self::begin(ctx, index)?;
        undo.notes = Some(notes);
        Ok(undo)
    }

    /// Starts an edit that changes or removes the top-level element `index` or
    /// adds elements next to it, but touches no other one.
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
            section_end: None,
            notes: None,
            element_count: elements.len(),
            bookmarks: document.bookmarks.clone(),
            sections: document.sections.clone(),
            default_section: document.default_section.clone(),
            page_settings: document.page_settings.clone(),
            package: ctx.document.package_state(),
            next_revision_id: ctx.document.revision_id_counter(),
            raw_xml: RawXmlUndo::default(),
        };
        undo.raw_xml.begin(ctx);
        ctx.document.note_step_change(index);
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
        ctx.document.note_step_change(self.index);
        let document = ctx
            .document
            .document_mut()
            .ok_or(CommandError::DocumentUnavailable)?;
        let elements = &mut document
            .body
            .as_mut()
            .ok_or(CommandError::DocumentUnavailable)?
            .elements;
        // One past what now stands in the element's place: nothing, if the
        // edit removed it.
        let end = (self.index + 1 + elements.len())
            .checked_sub(self.element_count)
            .filter(|end| *end >= self.index)
            .ok_or_else(|| CommandError::Custom("the edit removed other elements".into()))?;
        elements.splice(self.index..end, [self.element]);
        if let Some((index, element)) = self.section_end {
            *elements
                .get_mut(index)
                .ok_or(CommandError::DocumentUnavailable)? = element;
        }
        if let Some(notes) = self.notes {
            document
                .footnotes
                .retain(|id, _| notes.footnotes.contains(id));
            document
                .endnotes
                .retain(|id, _| notes.endnotes.contains(id));
            document.custom_mark_footnotes = notes.custom_mark_footnotes;
            document.custom_mark_endnotes = notes.custom_mark_endnotes;
        }
        document.bookmarks = self.bookmarks;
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
