//! Taking back an undo or a redo that fails part-way.
//!
//! Steps hardly ever fail, and most change a few paragraphs, so a copy of the
//! document before each one would cost more than the step. The XML is recorded
//! as it changes instead, and only a step that fails has its model read back.

use super::kept_state::KeptStory;
use super::{PackageStateSnapshot, WordDocument};
use crate::docx_xml::{DocxXmlDocument, XmlEditJournal};

/// The step being run. A copy of the document is not part of it.
#[derive(Debug, Default)]
pub(super) struct StepSlot(Option<Box<StepStart>>);

impl Clone for StepSlot {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[derive(Debug)]
struct StepStart {
    package: PackageStateSnapshot,
    next_revision_id: u32,
    /// [`WordDocument::hf_edit_section`].
    edit_section: Option<usize>,
    /// The story that the step put another in the place of, and what it had
    /// changed in that one: the journal does not go on past it.
    replaced: Option<(KeptStory, Option<XmlEditJournal>)>,
}

impl WordDocument {
    /// Whether this document was read from a file.
    pub(crate) fn has_package(&self) -> bool {
        self.package.is_some()
    }

    /// Starts a step that [`Self::end_step`] ends.
    pub(crate) fn begin_step(&mut self) {
        self.step = StepSlot(Some(Box::new(StepStart {
            package: self.package_state(),
            next_revision_id: self.next_revision_id,
            edit_section: self.hf_edit_section,
            replaced: None,
        })));
        if let Some(raw) = self.raw_document.as_mut() {
            raw.begin_edit_journal();
        }
    }

    /// Keeps the story, which another is about to replace, for the step.
    pub(super) fn keep_story_for_step(&mut self) {
        let Some(mut step) = self.step.0.take() else {
            return;
        };
        if step.replaced.is_none() {
            let journal = self
                .raw_document
                .as_mut()
                .and_then(DocxXmlDocument::finish_edit_journals);
            step.replaced = Some((self.keep_story(), journal));
        }
        self.step = StepSlot(Some(step));
    }

    /// Ends the step, putting the document back unless it `succeeded`. A
    /// command that puts another document in this one's place has no step to
    /// end: it takes its own changes back.
    pub(crate) fn end_step(&mut self, succeeded: bool) -> Result<(), String> {
        let journal = self
            .raw_document
            .as_mut()
            .and_then(DocxXmlDocument::finish_edit_journals);
        let Some(step) = self.step.0.take().filter(|_| !succeeded) else {
            return Ok(());
        };
        let journal = match step.replaced {
            Some((story, journal)) => {
                self.put_story_back(&story);
                journal
            }
            None => journal,
        };
        if let Some((raw, journal)) = self.raw_document.as_mut().zip(journal) {
            raw.roll_back(journal).map_err(|error| error.to_string())?;
        }
        self.restore_package_state(step.package);
        self.next_revision_id = step.next_revision_id;
        self.hf_edit_section = step.edit_section;
        self.read_model_back()
    }
}
