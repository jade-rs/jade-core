//! Subscript formatting command implementation.
//!
//! Applies the equivalent of `<w:vertAlign w:val="subscript" />` to the selected runs
//! so that canvas rendering and DOCX export interpret them as subscript. The command
//! keeps paragraph-run backups, matching the superscript/bold workflow, to guarantee
//! undo/redo can restore the original structure.

use super::run_backup::{
    capture_paragraph_runs, format_paragraph_runs, restore_paragraph_runs, ParagraphRunsBackup,
};
use super::text_edit::mutate_run_properties;
use super::{Command, CommandContext, CommandError, CommandResult};
use crate::document::{Paragraph, ParagraphProperties};
use jade_docx_layout::selection::SelectionRange;

/// Applies subscript styling to the current selection.
pub struct ApplySubscriptCommand {
    range: SelectionRange,
    enabled: bool,
    previous_runs: Option<Vec<ParagraphRunsBackup>>,
    previous_selection: Option<SelectionRange>,
    previous_mark_properties: Vec<(usize, Option<ParagraphProperties>)>,
}

impl ApplySubscriptCommand {
    pub fn new(range: SelectionRange) -> Self {
        Self::new_with_enabled(range, true)
    }

    pub fn new_with_enabled(range: SelectionRange, enabled: bool) -> Self {
        Self {
            range,
            enabled,
            previous_runs: None,
            previous_selection: None,
            previous_mark_properties: Vec::new(),
        }
    }
}

impl Command for ApplySubscriptCommand {
    fn tracks_formatting(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "apply_subscript"
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        if ctx.document.formats_nothing(self.range) {
            return Err(CommandError::InvalidSelection);
        }

        let (start, end) = self.range.normalized();
        let paragraph_count = ctx.document.paragraph_count();
        if paragraph_count == 0
            || start.paragraph >= paragraph_count
            || end.paragraph >= paragraph_count
        {
            return Err(CommandError::ParagraphUnavailable);
        }
        self.previous_runs = Some(capture_paragraph_runs(ctx, start.paragraph, end.paragraph)?);
        self.previous_selection = *ctx.selection;
        self.previous_mark_properties.clear();

        format_paragraph_runs(
            ctx.document,
            start.paragraph..=end.paragraph,
            |document, paragraph_index, notes| {
                let zero_width = document.begin_run_format(paragraph_index, notes);
                let paragraph = document
                    .paragraph_mut(paragraph_index)
                    .ok_or(CommandError::ParagraphUnavailable)?;
                let paragraph_len = paragraph_len(paragraph);
                let range_start = if paragraph_index == start.paragraph {
                    start.offset.min(paragraph_len)
                } else {
                    0
                };
                let range_end = if paragraph_index == end.paragraph {
                    end.offset.min(paragraph_len)
                } else {
                    paragraph_len
                };

                let selects_mark = paragraph_index < end.paragraph;
                if selects_mark {
                    self.previous_mark_properties
                        .push((paragraph_index, paragraph.properties.clone()));
                    let properties = paragraph
                        .properties
                        .get_or_insert_with(Default::default)
                        .mark_run_properties
                        .get_or_insert_with(Default::default);
                    properties.baseline = Some(if self.enabled {
                        "subscript".into()
                    } else {
                        "baseline".into()
                    });
                }
                if range_start >= range_end && !zero_width.formats_a_unit() {
                    document.flush_note_run_batch(notes.take());
                    if selects_mark {
                        super::paragraph_property_sync::sync_paragraph_mark_run_properties_xml(
                            document,
                            paragraph_index,
                        );
                    }
                    return Ok(());
                }

                // Split runs at the selection boundaries and apply only the baseline override.
                let restyled = mutate_run_properties(
                    &mut paragraph.runs,
                    range_start,
                    range_end,
                    &zero_width,
                    |properties| {
                        properties.baseline = Some(if self.enabled {
                            "subscript".into()
                        } else {
                            // Preserve an explicit baseline override so Word does not
                            // reapply subscript inherited from a character style.
                            "baseline".into()
                        });
                    },
                );
                // Keep OpenXML nodes in sync so subsequent rendering and export use the new property.
                document.sync_batched_run_properties(
                    paragraph_index,
                    selects_mark.then(|| paragraph_index + 1),
                    &restyled,
                    selects_mark,
                    notes,
                );
                Ok(())
            },
        )?;

        *ctx.selection = Some(self.range);
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let backups = self
            .previous_runs
            .take()
            .ok_or_else(|| CommandError::Custom("missing backup for undo".into()))?;
        restore_paragraph_runs(ctx, backups)?;
        ctx.document
            .restore_paragraph_marks(self.previous_mark_properties.drain(..))?;
        *ctx.selection = self.previous_selection;
        Ok(())
    }
}

fn paragraph_len(paragraph: &Paragraph) -> usize {
    paragraph.runs.iter().map(|run| run.text.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{CommandContext, CommandExecutor};
    use crate::document::{Body, BodyElement, Document, Paragraph, Run, RunProperties};
    use crate::word_document::WordDocument;
    use crate::Options;
    use futures::executor;
    use jade_docx_layout::selection::{SelectionRange, TextPosition};
    use std::io::Read;
    use std::path::PathBuf;
    use zip::ZipArchive;

    fn fixture_path(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("public")
            .join("fixtures")
            .join(name)
    }

    fn sample_document() -> WordDocument {
        let paragraph = Paragraph {
            runs: vec![Run {
                text: "H2O".to_string(),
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
    fn applies_subscript_to_selection() {
        let mut document = sample_document();
        let mut selection = Some(SelectionRange::new(
            TextPosition::new(0, 1),
            TextPosition::new(0, 2),
        ));
        let range = selection.unwrap();
        let mut executor = CommandExecutor::new();

        {
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            executor
                .execute(Box::new(ApplySubscriptCommand::new(range)), &mut ctx)
                .unwrap();
        }

        let paragraph = document
            .document
            .as_ref()
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .elements
            .first()
            .and_then(|element| element.as_paragraph())
            .unwrap();

        assert!(
            paragraph.runs.iter().any(|run| run
                .properties
                .as_ref()
                .and_then(|p| p.baseline.as_deref())
                == Some("subscript")),
            "expected subscript property to be applied"
        );
    }

    #[test]
    fn disables_subscript_for_selected_text() {
        let mut document = sample_document();
        document.paragraph_mut(0).unwrap().runs[0].properties = Some(RunProperties {
            baseline: Some("subscript".into()),
            ..Default::default()
        });
        let range = SelectionRange::new(TextPosition::new(0, 0), TextPosition::new(0, 5));
        let mut selection = Some(range);
        let mut executor = CommandExecutor::new();

        let mut ctx = CommandContext::new(&mut document, &mut selection);
        executor
            .execute(
                Box::new(ApplySubscriptCommand::new_with_enabled(range, false)),
                &mut ctx,
            )
            .unwrap();

        let paragraph = document
            .document
            .as_ref()
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .elements[0]
            .as_paragraph()
            .unwrap();
        assert_eq!(
            paragraph.runs[0]
                .properties
                .as_ref()
                .unwrap()
                .baseline
                .as_deref(),
            Some("baseline"),
            "Word needs an explicit baseline override to cancel inherited subscript"
        );
    }

    #[test]
    fn rejects_collapsed_selection() {
        let mut document = sample_document();
        let collapsed = SelectionRange::collapsed(TextPosition::new(0, 0));
        let mut selection = Some(collapsed);
        let mut executor = CommandExecutor::new();

        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let result = executor.execute(Box::new(ApplySubscriptCommand::new(collapsed)), &mut ctx);
        assert!(
            matches!(result, Err(CommandError::InvalidSelection)),
            "collapsed selections should be rejected"
        );
    }

    #[test]
    fn undo_and_redo_restore_subscript_selection() {
        let mut document = sample_document();
        let mut selection = Some(SelectionRange::new(
            TextPosition::new(0, 1),
            TextPosition::new(0, 2),
        ));
        let range = selection.unwrap();
        let mut executor = CommandExecutor::new();

        {
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            executor
                .execute(Box::new(ApplySubscriptCommand::new(range)), &mut ctx)
                .unwrap();
        }
        {
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            assert!(executor.undo(&mut ctx).unwrap());
        }
        let paragraph = document
            .document
            .as_ref()
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .elements
            .first()
            .and_then(|element| element.as_paragraph())
            .unwrap();
        assert!(
            paragraph.runs.iter().all(|run| run
                .properties
                .as_ref()
                .and_then(|p| p.baseline.as_deref())
                != Some("subscript")),
            "undo should remove subscript baseline"
        );

        {
            let mut ctx = CommandContext::new(&mut document, &mut selection);
            assert!(executor.redo(&mut ctx).unwrap());
        }
        let paragraph = document
            .document
            .as_ref()
            .unwrap()
            .body
            .as_ref()
            .unwrap()
            .elements
            .first()
            .and_then(|element| element.as_paragraph())
            .unwrap();
        assert!(
            paragraph.runs.iter().any(|run| run
                .properties
                .as_ref()
                .and_then(|p| p.baseline.as_deref())
                == Some("subscript")),
            "redo should re-apply subscript baseline"
        );
        assert_eq!(selection.unwrap(), range);
    }

    #[test]
    fn subscript_command_updates_exported_document_xml() {
        let data = std::fs::read(fixture_path("hello.docx")).expect("read fixture");
        let mut word_doc =
            executor::block_on(WordDocument::load(&data, &Options::default())).expect("load docx");

        let mut selection = Some(SelectionRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(0, 5),
        ));
        let mut executor = CommandExecutor::new();
        let range = selection.unwrap();

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            executor
                .execute(Box::new(ApplySubscriptCommand::new(range)), &mut ctx)
                .unwrap();
        }

        let exported = word_doc.export_docx().expect("export docx");
        let mut archive =
            ZipArchive::new(std::io::Cursor::new(exported)).expect("zip archive for exported docx");
        let mut document_xml = String::new();
        archive
            .by_name("word/document.xml")
            .expect("document.xml in exported docx")
            .read_to_string(&mut document_xml)
            .expect("read document.xml");

        assert!(
            document_xml.contains("subscript"),
            "expected exported XML to contain subscript run properties: {document_xml}"
        );

        {
            let mut ctx = CommandContext::new(&mut word_doc, &mut selection);
            executor
                .execute(
                    Box::new(ApplySubscriptCommand::new_with_enabled(range, false)),
                    &mut ctx,
                )
                .unwrap();
        }
        let exported = word_doc.export_docx().expect("export disabled subscript");
        let mut archive = ZipArchive::new(std::io::Cursor::new(exported)).expect("zip archive");
        let mut document_xml = String::new();
        archive
            .by_name("word/document.xml")
            .expect("document.xml")
            .read_to_string(&mut document_xml)
            .expect("read document.xml");
        assert!(!document_xml.contains("subscript"));
        assert!(
            document_xml.contains(r#"<w:vertAlign w:val="baseline""#),
            "disabling subscript must survive Word style inheritance: {document_xml}"
        );
    }
}
