//! Taking back an undo or a redo that fails part-way.
//!
//! Steps hardly ever fail, and most change a few paragraphs, so a copy of the
//! document before each one would cost more than the step. The XML is recorded
//! as it changes instead, and only a step that fails has its model read back.

use super::kept_state::KeptStory;
use super::{PackageStateSnapshot, WordDocument};
use crate::document::Document;
use crate::docx_xml::{DocxXmlDocument, XmlEditJournal};
use jade_docx_reader::kept::KeptDocument;
use std::cell::OnceCell;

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
    /// The first top-level body element the step said it changes.
    changed_from: Option<usize>,
    /// The first document that the step kept, before it changed it.
    before: OnceCell<Option<KeptDocument>>,
}

impl StepStart {
    fn keep_before(&self, story: &KeptStory) {
        self.before.get_or_init(|| story.document.clone());
    }

    /// The first top-level body element the step changed in `document`. Most
    /// edits say where they are; one that keeps the document to put it back
    /// can change it anywhere, so what it kept is compared.
    fn first_change(&self, document: Option<&Document>) -> Option<usize> {
        let compared = self.before.get().and_then(|before| {
            let Some((before, document)) = before.as_ref().zip(document) else {
                return Some(0);
            };
            before.first_change(document)
        });
        self.changed_from.into_iter().chain(compared).min()
    }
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
            changed_from: None,
            before: OnceCell::new(),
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
            let story = self.keep_story();
            step.keep_before(&story);
            step.replaced = Some((story, journal));
        }
        self.step = StepSlot(Some(step));
    }

    /// Says that the step being run, if any, changes the top-level body element
    /// `element`. An undo can change text far from the caret, and the layout
    /// has to start before it.
    pub(crate) fn note_step_change(&mut self, element: usize) {
        if let Some(step) = self.step.0.as_mut() {
            step.changed_from = Some(step.changed_from.map_or(element, |from| from.min(element)));
        }
    }

    /// [`Self::note_step_change`] of the element that holds `paragraph`.
    pub(crate) fn note_step_paragraph_change(&mut self, paragraph: usize) {
        if self.step.0.is_none() {
            return;
        }
        if let Some(element) = self.containing_body_index(paragraph) {
            self.note_step_change(element);
        }
    }

    /// [`Self::note_step_change`] of the element that holds the table `order`.
    pub(crate) fn note_step_table_change(&mut self, order: usize) {
        if self.step.0.is_none() {
            return;
        }
        if let Some(element) = self.body_index_holding_table_order(order) {
            self.note_step_change(element);
        }
    }

    /// Keeps the document for the step, if any, to tell what it changes.
    pub(super) fn keep_before_step(&self, story: &KeptStory) {
        if let Some(step) = &self.step.0 {
            step.keep_before(story);
        }
    }

    /// Ends the step, putting the document back unless it `succeeded`. Returns
    /// the first top-level body element the step changed, as far as it says.
    /// A command that puts another document in this one's place has no step to
    /// end: it takes its own changes back, and can have changed anything.
    pub(crate) fn end_step(&mut self, succeeded: bool) -> Result<Option<usize>, String> {
        let journal = self
            .raw_document
            .as_mut()
            .and_then(DocxXmlDocument::finish_edit_journals);
        let Some(step) = self.step.0.take() else {
            return Ok(Some(0));
        };
        if succeeded {
            return Ok(step.first_change(self.document.as_deref()));
        }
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
        self.read_model_back()?;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use crate::commands::{CommandContext, CommandExecutor};
    use crate::headless_api::apply_headless_commands_with_executor_to_document;
    use crate::word_document::review_tools::tests::docx_with_body;
    use crate::word_document::WordDocument;
    use crate::Options;
    use jade_docx_headless_api::HeadlessEditRequest;
    use jade_docx_layout::selection::{SelectionRange, TextPosition};
    use serde_json::json;

    /// The user can click elsewhere between two steps, so a step has to say
    /// itself where it starts.
    #[test]
    fn undo_and_redo_say_where_they_start_wherever_the_caret_is() {
        let paragraph = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
        let row = format!(
            "<w:tr>{}</w:tr>",
            format!("<w:tc>{}</w:tc>", paragraph("cell")).repeat(2)
        );
        let inserted =
            r#"<w:p><w:ins w:id="9" w:author="A"><w:r><w:t>new</w:t></w:r></w:ins></w:p>"#;
        let body = [
            paragraph("zero"),
            paragraph("one"),
            paragraph("two"),
            format!("<w:tbl><w:tblPr/><w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid>{row}{row}</w:tbl>"),
            inserted.to_string(),
            paragraph("last"),
        ]
        .concat();
        let cell = |column: usize| json!({ "row": 0, "column": column, "column_span": 1 });
        let one = json!({ "start_paragraph": 1, "end_paragraph": 1 });
        let text = json!({ "start_offset": 0, "end_offset": 3 });
        let edits = [
            (
                json!({ "type": "set_bold", "value": true }),
                vec![&one, &text],
                1,
            ),
            (
                json!({ "type": "set_font_size", "font_size": 30.0 }),
                vec![&one, &text],
                1,
            ),
            (
                json!({ "type": "set_paragraph_alignment", "alignment": "center" }),
                vec![&one],
                1,
            ),
            (
                json!({ "type": "set_drop_cap", "kind": "drop" }),
                vec![&one],
                1,
            ),
            (
                json!({ "type": "insert_text", "paragraph": 1, "offset": 0, "text": "x" }),
                vec![],
                1,
            ),
            (
                json!({ "type": "merge_table_cells", "table_order_index": 0,
                        "selected_cells": [cell(0), cell(1)] }),
                vec![],
                3,
            ),
            (json!({ "type": "accept_revisions" }), vec![], 7),
        ];
        for (mut command, places, edited) in edits {
            for place in places {
                let fields = place.as_object().expect("fields").clone();
                command.as_object_mut().expect("command").extend(fields);
            }
            let data = docx_with_body(&body);
            let mut document =
                futures::executor::block_on(WordDocument::load(&data, &Options::default()))
                    .expect("load");
            let mut executor = CommandExecutor::new();
            let request: HeadlessEditRequest =
                serde_json::from_value(json!({ "commands": [command] })).expect("command");
            apply_headless_commands_with_executor_to_document(
                &mut document,
                &mut executor,
                None,
                &request,
            )
            .unwrap_or_else(|error| panic!("{command}: {error:?}"));
            for undo in [true, false, true, false, true] {
                let last = TextPosition::new(document.paragraph_count() - 1, 0);
                let mut selection = Some(SelectionRange::collapsed(last));
                let mut ctx = CommandContext::new(&mut document, &mut selection);
                let stepped = if undo {
                    executor.undo(&mut ctx)
                } else {
                    executor.redo(&mut ctx)
                };
                assert!(stepped.expect("history"), "{command}");
                let from = executor.step_changed_paragraph(&document);
                assert!(
                    from.is_some_and(|from| from <= edited),
                    "{command}, undo {undo}: from {from:?}, edited {edited}"
                );
            }
        }
    }
}
