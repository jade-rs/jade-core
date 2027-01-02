use super::raw_xml_undo::RawXmlUndo;
use super::{Command, CommandContext, CommandError, CommandResult};
use crate::document::{DropCap, DropCapKind};
use crate::word_document::{CaretShift, DropCapEdits, DropCapTarget, WordDocument};
use jade_docx_layout::selection::{SelectionRange, TextPosition};

/// Applies or removes a Word drop cap on a contiguous range of top-level body
/// paragraphs. Coordinates are resolved against the document's current state;
/// the command never clamps a missing paragraph to a surviving neighbour.
///
/// As in Word, the letter becomes a paragraph of its own before the text it
/// was taken from, so setting a drop cap adds a paragraph and removing one
/// takes it away. Both paragraphs stand for the same drop cap: the command
/// changes or removes it from either.
pub struct SetDropCapCommand {
    start_paragraph: usize,
    end_paragraph: usize,
    kind: Option<DropCapKind>,
    lines: u8,
    undo: Option<DropCapUndo>,
}

struct DropCapUndo {
    edits: DropCapEdits,
    raw_xml: RawXmlUndo,
    selection: Option<SelectionRange>,
}

impl SetDropCapCommand {
    pub fn new(
        start_paragraph: usize,
        end_paragraph: usize,
        kind: Option<DropCapKind>,
        lines: u8,
    ) -> Self {
        Self {
            start_paragraph,
            end_paragraph,
            kind,
            lines,
            undo: None,
        }
    }

    fn normalized_range(&self) -> (usize, usize) {
        if self.start_paragraph <= self.end_paragraph {
            (self.start_paragraph, self.end_paragraph)
        } else {
            (self.end_paragraph, self.start_paragraph)
        }
    }

    fn requested_drop_cap(&self) -> Result<Option<DropCap>, CommandError> {
        let Some(kind) = self.kind else {
            return Ok(None);
        };
        if !(1..=10).contains(&self.lines) {
            return Err(CommandError::Custom(
                "drop cap lines must be between 1 and 10".to_string(),
            ));
        }
        Ok(Some(DropCap {
            kind,
            lines: self.lines,
        }))
    }

    /// The drop caps and paragraphs the range covers, each once: a drop cap
    /// and its text are one target.
    fn targets(
        &self,
        document: &WordDocument,
        requested: Option<DropCap>,
    ) -> CommandResult<Vec<DropCapTarget>> {
        let (start, end) = self.normalized_range();
        if end >= document.paragraph_count() {
            return Err(CommandError::ParagraphUnavailable);
        }
        let mut targets = Vec::new();
        for paragraph_index in start..=end {
            if !document.is_top_level_body_paragraph_surface(paragraph_index) {
                return Err(CommandError::Custom(
                    "drop caps can only be authored in top-level body paragraphs".to_string(),
                ));
            }
            let paragraph = document
                .paragraph(paragraph_index)
                .ok_or(CommandError::ParagraphUnavailable)?;
            let target = document
                .body_element_of(paragraph_index)
                .and_then(|element| document.drop_cap_target(element))
                .ok_or(CommandError::ParagraphUnavailable)?;
            if requested.is_some()
                && !matches!(target, DropCapTarget::Cap { .. })
                && !paragraph.runs.iter().any(|run| {
                    run.text
                        .chars()
                        .any(|character| !character.is_control() && !character.is_whitespace())
                })
            {
                return Err(CommandError::Custom(
                    "drop caps require a paragraph with visible text".to_string(),
                ));
            }
            if targets.last() != Some(&target) {
                targets.push(target);
            }
        }
        Ok(targets)
    }
}

/// Makes one change, and returns how it moves carets.
fn edit_target(
    document: &mut WordDocument,
    target: DropCapTarget,
    requested: Option<DropCap>,
    edits: &mut DropCapEdits,
) -> Result<Option<CaretShift>, String> {
    match (target, requested) {
        (DropCapTarget::Cap { cap, body }, Some(drop_cap)) => document
            .update_drop_cap(cap, body, drop_cap, edits)
            .map(|()| None),
        (DropCapTarget::Framed(element) | DropCapTarget::Plain(element), Some(drop_cap)) => {
            document.insert_drop_cap(element, drop_cap, edits).map(Some)
        }
        (
            DropCapTarget::Cap {
                cap,
                body: Some(body),
            },
            None,
        ) => document.join_drop_cap(cap, body, edits).map(Some),
        (DropCapTarget::Cap { cap, body: None }, None) => {
            document.unframe_drop_cap(cap, edits).map(|()| None)
        }
        (DropCapTarget::Framed(element), None) => document
            .remove_drop_cap_frame(element, edits)
            .map(|()| None),
        (DropCapTarget::Plain(_), None) => Ok(None),
    }
}

/// Runs `edit` and moves the carets of `selection` with the text it moves.
fn edit_moving_selection(
    document: &mut WordDocument,
    selection: &mut Option<SelectionRange>,
    edit: impl FnOnce(&mut WordDocument) -> Result<Option<CaretShift>, String>,
) -> Result<(), String> {
    let carets = selection.map(|range| {
        [range.anchor, range.focus]
            .map(|caret| (caret, document.rendered_to_model_text_position(caret)))
    });
    let Some(shift) = edit(document)? else {
        return Ok(());
    };
    *selection = carets.map(|carets| {
        let [anchor, focus] = carets.map(|(rendered, model): (TextPosition, TextPosition)| {
            if shift.touches(rendered.paragraph) {
                document.model_to_rendered_text_position(shift.apply(model))
            } else {
                shift.apply(rendered)
            }
        });
        SelectionRange::new(anchor, focus)
    });
    Ok(())
}

impl Command for SetDropCapCommand {
    fn name(&self) -> &'static str {
        "set_drop_cap"
    }

    fn apply(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let requested = self.requested_drop_cap()?;
        let targets = self.targets(ctx.document, requested)?;
        // Moving a letter to another paragraph is not a formatting change
        // that `w:pPrChange` could record and a rejection take back.
        if ctx.document.revision_session().is_some() {
            return Err(CommandError::Custom(
                "drop caps cannot be changed while changes are being tracked".to_string(),
            ));
        }

        let selection = *ctx.selection;
        let mut edits = DropCapEdits::default();
        let mut raw_xml = RawXmlUndo::default();
        raw_xml.begin(ctx);
        // From the end, so that the earlier targets keep their places.
        for target in targets.into_iter().rev() {
            let edited = edit_moving_selection(ctx.document, ctx.selection, |document| {
                edit_target(document, target, requested, &mut edits)
            });
            if let Err(message) = edited {
                raw_xml.abort(ctx);
                ctx.document.undo_drop_cap_edits(edits);
                *ctx.selection = selection;
                return Err(CommandError::Custom(message));
            }
        }
        raw_xml.finish(ctx, true);
        ctx.document.note_drop_cap_edits(&edits);
        self.undo = Some(DropCapUndo {
            edits,
            raw_xml,
            selection,
        });
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> CommandResult<()> {
        let undo = self
            .undo
            .take()
            .ok_or_else(|| CommandError::Custom("missing state for undo".to_string()))?;
        undo.raw_xml.undo(ctx, |ctx| {
            ctx.document.undo_drop_cap_edits(undo.edits);
            Ok(())
        })?;
        *ctx.selection = undo.selection;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{CommandContext, CommandExecutor};
    use crate::headless_api::apply_headless_commands_to_document;
    use crate::word_document::WordDocument;
    use crate::Options;
    use futures::executor;
    use jade_docx_headless_api::{HeadlessCommand, HeadlessDropCapKind, HeadlessEditRequest};
    use proptest::prelude::*;
    use std::io::{Read, Write};
    use zip::write::SimpleFileOptions;

    fn escape_text(value: &str) -> String {
        value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    fn drop_cap(document: &WordDocument, index: usize) -> Option<DropCap> {
        document.paragraph(index)?.properties.as_ref()?.drop_cap
    }

    fn build_docx(paragraphs: &[String]) -> Vec<u8> {
        let body = paragraphs
            .iter()
            .map(|text| {
                format!(
                    "<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
                    escape_text(text),
                )
            })
            .collect::<String>();
        build_docx_with_body(&body)
    }

    fn build_docx_with_body(body: &str) -> Vec<u8> {
        let document = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>{body}</w:body></w:document>"
        );
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            for (path, value) in [
                (
                    "[Content_Types].xml",
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/></Types>",
                ),
                (
                    "_rels/.rels",
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/></Relationships>",
                ),
                ("word/document.xml", document.as_str()),
            ] {
                zip.start_file(path, options).expect("start entry");
                zip.write_all(value.as_bytes()).expect("write entry");
            }
            zip.finish().expect("finish package");
        }
        cursor.into_inner()
    }

    fn document_xml(bytes: &[u8]) -> String {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("open package");
        let mut part = archive.by_name("word/document.xml").expect("document part");
        let mut value = String::new();
        part.read_to_string(&mut value).expect("read document");
        value
    }

    fn paragraph_text(document: &WordDocument, index: usize) -> String {
        document
            .paragraph(index)
            .expect("paragraph")
            .runs
            .iter()
            .map(|run| run.text.as_str())
            .collect()
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

        #[test]
        fn drop_cap_kinds_and_lines_round_trip_byte_exact_history(
            first in prop::sample::select(vec!['A', '界', '🙂', 'é', 'ש', 'क']),
            tail in proptest::collection::vec(
                prop::sample::select(vec!['a', ' ', '界', '🙂', 'é', '&', '<', '>']), 1..40,
            ),
            lines in 1_u8..=10,
            margin in any::<bool>(),
            from_text in 0_usize..=1,
        ) {
            let text = format!("{first}{}", tail.into_iter().collect::<String>());
            let source = build_docx(std::slice::from_ref(&text));
            let mut document = executor::block_on(WordDocument::load(&source, &Options::default()))
                .expect("load drop-cap document");
            let baseline = document.export_docx().expect("baseline");
            let kind = if margin { DropCapKind::Margin } else { DropCapKind::Drop };
            let mut selection = Some(SelectionRange::collapsed(
                jade_docx_layout::selection::TextPosition::new(0, first.len_utf8()),
            ));
            let original_selection = selection;
            let mut commands = CommandExecutor::new();
            {
                let mut context = CommandContext::new(&mut document, &mut selection);
                commands
                    .execute(
                        Box::new(SetDropCapCommand::new(0, 0, Some(kind), lines)),
                        &mut context,
                    )
                    .expect("set drop cap");
            }

            prop_assert_eq!(paragraph_text(&document, 0), first.to_string());
            prop_assert_eq!(paragraph_text(&document, 1), &text[first.len_utf8()..]);
            // The caret stays before the second letter, now in the text.
            prop_assert_eq!(selection, Some(SelectionRange::collapsed(
                jade_docx_layout::selection::TextPosition::new(1, 0),
            )));
            prop_assert_eq!(
                document.paragraph(0).and_then(|paragraph| paragraph.properties.as_ref()).and_then(|props| props.drop_cap),
                Some(DropCap { kind, lines }),
            );
            let applied = document.export_docx().expect("export drop cap");
            let xml = document_xml(&applied);
            let kind_token = if margin { "margin" } else { "drop" };
            let kind_attribute = format!("w:dropCap=\"{}\"", kind_token);
            let lines_attribute = format!("w:lines=\"{}\"", lines);
            prop_assert!(xml.contains(&kind_attribute));
            prop_assert!(xml.contains(&lines_attribute));
            prop_assert_eq!(xml.matches("<w:framePr").count(), 1);
            let mut reopened = executor::block_on(WordDocument::load(&applied, &Options::default()))
                .expect("reopen drop cap");
            prop_assert_eq!(
                reopened.paragraph(0).and_then(|paragraph| paragraph.properties.as_ref()).and_then(|props| props.drop_cap),
                Some(DropCap { kind, lines }),
            );
            prop_assert_eq!(drop_cap(&reopened, 1), None);
            run_drop_cap(
                &mut reopened,
                &mut None,
                &mut CommandExecutor::new(),
                (from_text, from_text),
                None,
                3,
            )
            .expect("remove the reopened drop cap");
            prop_assert_eq!(
                document_xml(&reopened.export_docx().expect("removed export")),
                document_xml(&baseline)
            );

            {
                let mut context = CommandContext::new(&mut document, &mut selection);
                prop_assert!(commands.undo(&mut context).expect("undo drop cap"));
            }
            prop_assert_eq!(document.export_docx().expect("undo export"), baseline);
            prop_assert_eq!(selection, original_selection);
            {
                let mut context = CommandContext::new(&mut document, &mut selection);
                prop_assert!(commands.redo(&mut context).expect("redo drop cap"));
            }
            prop_assert_eq!(document.export_docx().expect("redo export"), applied);
        }

        #[test]
        fn current_state_batches_target_the_paragraph_after_a_prior_merge(
            left in "[A-Za-z]{1,18}",
            right in "[A-Za-z]{1,18}",
            lines in 1_u8..=10,
            margin in any::<bool>(),
        ) {
            let source = build_docx(&[left.clone(), right.clone()]);
            let mut document = executor::block_on(WordDocument::load(&source, &Options::default()))
                .expect("load current-state document");
            let kind = if margin { HeadlessDropCapKind::Margin } else { HeadlessDropCapKind::Drop };
            apply_headless_commands_to_document(
                &mut document,
                &HeadlessEditRequest {
                    commands: vec![
                        HeadlessCommand::ReplaceRange {
                            start_paragraph: 0,
                            start_offset: left.len(),
                            end_paragraph: 1,
                            end_offset: 0,
                            text: "-".to_string(),
                        },
                        HeadlessCommand::SetDropCap {
                            start_paragraph: 0,
                            end_paragraph: 0,
                            kind: Some(kind),
                            lines,
                        },
                    ],
                },
            )
            .expect("apply current-state drop-cap batch");

            prop_assert_eq!(document.paragraph_count(), 2);
            let text = format!("{left}-{right}");
            prop_assert_eq!(paragraph_text(&document, 0), &text[..1]);
            prop_assert_eq!(paragraph_text(&document, 1), &text[1..]);
            let expected_kind = if margin { DropCapKind::Margin } else { DropCapKind::Drop };
            prop_assert_eq!(
                document.paragraph(0).and_then(|paragraph| paragraph.properties.as_ref()).and_then(|props| props.drop_cap),
                Some(DropCap { kind: expected_kind, lines }),
            );
            let exported = document.export_docx().expect("export batch");
            let reopened = executor::block_on(WordDocument::load(&exported, &Options::default()))
                .expect("reopen batch");
            prop_assert_eq!(paragraph_text(&reopened, 0), paragraph_text(&document, 0));
            prop_assert_eq!(paragraph_text(&reopened, 1), paragraph_text(&document, 1));
            prop_assert_eq!(
                reopened.paragraph(0).and_then(|paragraph| paragraph.properties.as_ref()).and_then(|props| props.drop_cap),
                Some(DropCap { kind: expected_kind, lines }),
            );
        }
    }

    fn run_drop_cap(
        document: &mut WordDocument,
        selection: &mut Option<SelectionRange>,
        commands: &mut CommandExecutor,
        (start, end): (usize, usize),
        kind: Option<DropCapKind>,
        lines: u8,
    ) -> Result<(), CommandError> {
        let mut context = CommandContext::new(document, selection);
        commands.execute(
            Box::new(SetDropCapCommand::new(start, end, kind, lines)),
            &mut context,
        )
    }

    #[test]
    fn the_first_letter_becomes_a_framed_paragraph_of_its_own() {
        let source = build_docx(&["Alpha beta".to_string()]);
        let mut document = executor::block_on(WordDocument::load(&source, &Options::default()))
            .expect("load document");
        run_drop_cap(
            &mut document,
            &mut None,
            &mut CommandExecutor::new(),
            (0, 0),
            Some(DropCapKind::Drop),
            3,
        )
        .expect("set drop cap");
        assert_eq!(document.paragraph_count(), 2);
        assert_eq!(paragraph_text(&document, 0), "A");
        assert_eq!(paragraph_text(&document, 1), "lpha beta");
    }

    #[test]
    fn removal_invalid_lines_and_deleted_targets_are_atomic() {
        let source = build_docx(&["Alpha".to_string()]);
        let mut document = executor::block_on(WordDocument::load(&source, &Options::default()))
            .expect("load removal document");
        let baseline = document.export_docx().expect("baseline");
        let mut selection = Some(SelectionRange::collapsed(
            jade_docx_layout::selection::TextPosition::new(0, 0),
        ));
        let mut commands = CommandExecutor::new();
        {
            let mut context = CommandContext::new(&mut document, &mut selection);
            commands
                .execute(
                    Box::new(SetDropCapCommand::new(0, 0, Some(DropCapKind::Drop), 3)),
                    &mut context,
                )
                .expect("set drop cap");
            commands
                .execute(
                    Box::new(SetDropCapCommand::new(0, 0, None, 0)),
                    &mut context,
                )
                .expect("remove drop cap ignores line count");
        }
        assert_eq!(document.export_docx().expect("removed export"), baseline);
        assert!(!document_xml(&baseline).contains("w:framePr"));

        for lines in [0, 11] {
            let mut document = executor::block_on(WordDocument::load(&source, &Options::default()))
                .expect("load invalid-lines document");
            let baseline = document.export_docx().expect("invalid baseline");
            let mut selection = None;
            let mut commands = CommandExecutor::new();
            let mut context = CommandContext::new(&mut document, &mut selection);
            assert!(commands
                .execute(
                    Box::new(SetDropCapCommand::new(0, 0, Some(DropCapKind::Drop), lines,)),
                    &mut context,
                )
                .is_err());
            assert_eq!(document.export_docx().expect("invalid export"), baseline);
            assert!(!commands.can_undo());
        }

        for text in ["", " \t\n\u{3000}"] {
            let source = build_docx(&[text.to_string()]);
            let mut document = executor::block_on(WordDocument::load(&source, &Options::default()))
                .expect("load invisible-text document");
            let baseline = document.export_docx().expect("invisible baseline");
            let mut selection = None;
            let mut commands = CommandExecutor::new();
            let mut context = CommandContext::new(&mut document, &mut selection);
            let error = commands
                .execute(
                    Box::new(SetDropCapCommand::new(0, 0, Some(DropCapKind::Drop), 3)),
                    &mut context,
                )
                .expect_err("invisible text must reject drop caps");
            assert!(error.to_string().contains("visible text"), "{error}");
            assert_eq!(document.export_docx().expect("invisible export"), baseline);
            assert!(!commands.can_undo());
        }

        let source = build_docx(&["removed".to_string(), "survivor".to_string()]);
        let mut document = executor::block_on(WordDocument::load(&source, &Options::default()))
            .expect("load deleted-target document");
        let error = apply_headless_commands_to_document(
            &mut document,
            &HeadlessEditRequest {
                commands: vec![
                    HeadlessCommand::ReplaceRange {
                        start_paragraph: 0,
                        start_offset: 0,
                        end_paragraph: 1,
                        end_offset: 0,
                        text: String::new(),
                    },
                    HeadlessCommand::SetDropCap {
                        start_paragraph: 1,
                        end_paragraph: 1,
                        kind: Some(HeadlessDropCapKind::Drop),
                        lines: 3,
                    },
                ],
            },
        )
        .expect_err("deleted target must fail");
        assert!(error.to_string().contains("index 1"), "{error}");
        // The deletion before it is taken back.
        assert_eq!(document.paragraph_count(), 2);
        assert!(document
            .paragraph(0)
            .and_then(|paragraph| paragraph.properties.as_ref())
            .and_then(|props| props.drop_cap)
            .is_none());
    }

    const TIMES: &str = r#"<w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="24"/></w:rPr>"#;

    /// A page without a document grid; one without `w:sectPr` gets an 18pt one.
    const SECTION: &str = r#"<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#;

    fn load(body: &str) -> WordDocument {
        let source = build_docx_with_body(body);
        executor::block_on(WordDocument::load(&source, &Options::default())).expect("load body")
    }

    fn reopen(document: &WordDocument) -> WordDocument {
        let bytes = document.export_docx().expect("export");
        executor::block_on(WordDocument::load(&bytes, &Options::default())).expect("reopen")
    }

    /// The exported body, without the document's own tags.
    fn body_xml(document: &WordDocument) -> String {
        let xml = document_xml(&document.export_docx().expect("export"));
        let start = xml.find("<w:body>").expect("body") + "<w:body>".len();
        xml[start..xml.rfind("</w:body>").expect("body end")].to_string()
    }

    fn set(document: &mut WordDocument, range: (usize, usize), cap: Option<(DropCapKind, u8)>) {
        run_drop_cap(
            document,
            &mut None,
            &mut CommandExecutor::new(),
            range,
            cap.map(|(kind, _)| kind),
            cap.map_or(3, |(_, lines)| lines),
        )
        .expect("change the drop cap");
    }

    fn caret(paragraph: usize, offset: usize) -> Option<SelectionRange> {
        Some(SelectionRange::collapsed(TextPosition::new(
            paragraph, offset,
        )))
    }

    /// The model an edit leaves is the one a reload reads.
    fn assert_matches_reload(document: &WordDocument) {
        let reloaded = reopen(document);
        assert_eq!(document.paragraph_count(), reloaded.paragraph_count());
        for index in 0..document.paragraph_count() {
            let runs = |document: &WordDocument| {
                let runs = &document.paragraph(index).expect("paragraph").runs;
                runs.iter()
                    .map(|run| {
                        let props = run.properties.as_ref();
                        (
                            run.cached_display_text().to_string(),
                            props.and_then(|props| props.font_size),
                            props.and_then(|props| props.text_position),
                            props.and_then(|props| props.bold),
                            run.hyperlink.is_some(),
                        )
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(runs(document), runs(&reloaded), "runs of {index}");
            let layout = |document: &WordDocument| {
                let props = document
                    .paragraph(index)
                    .expect("paragraph")
                    .properties
                    .clone();
                props.map(|props| {
                    format!(
                        "{:?} {:?} {:?} {:?} {:?} {:?}",
                        props.drop_cap,
                        props.drop_cap_frame,
                        props.spacing,
                        props.indent,
                        props.keep_next,
                        props.text_alignment
                    )
                })
            };
            assert_eq!(layout(document), layout(&reloaded), "properties of {index}");
        }
    }

    #[test]
    fn a_three_line_cap_is_written_as_word_writes_it() {
        let mut document = load(&format!(
            r#"<w:p w:rsidR="00A1"><w:r>{TIMES}<w:t>Alpha beta</w:t></w:r></w:p>{SECTION}"#
        ));
        set(&mut document, (0, 0), Some((DropCapKind::Drop, 3)));
        assert_eq!(
            body_xml(&document).trim_end_matches(SECTION),
            concat!(
                r#"<w:p><w:pPr><w:keepNext/><w:framePr w:dropCap="drop" w:lines="3" w:wrap="around" w:vAnchor="text" w:hAnchor="text"/>"#,
                r#"<w:spacing w:line="827" w:lineRule="exact"/><w:textAlignment w:val="baseline"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:position w:val="-10"/><w:sz w:val="117"/></w:rPr><w:t>A</w:t></w:r></w:p>"#,
                r#"<w:p w:rsidR="00A1"><w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman"/><w:sz w:val="24"/></w:rPr><w:t>lpha beta</w:t></w:r></w:p>"#,
            )
        );
        assert_matches_reload(&document);
    }

    /// A field put into the run splits it: each part keeps the formatting the
    /// run's XML has now.
    #[test]
    fn a_field_in_the_cap_keeps_its_formatting() {
        let insert_date = |document: &mut WordDocument, offset: usize| {
            let position = TextPosition::new(0, offset);
            let mut selection = None;
            let mut context = CommandContext::new(document, &mut selection);
            crate::commands::insert_field::InsertFieldCommand::new(
                SelectionRange::collapsed(position),
                jade_docx_headless_api::HeadlessFieldKind::Date,
                "2026".to_string(),
            )
            .apply(&mut context)
            .expect("insert the date");
        };
        let body = format!(
            r#"<w:p><w:r><w:rPr><w:position w:val="6"/><w:sz w:val="24"/><w:lang w:val="en-GB"/></w:rPr><w:t>Alpha</w:t></w:r></w:p>{SECTION}"#
        );
        let count = |document: &WordDocument, tag: &str| body_xml(document).matches(tag).count();
        for lines in [None, Some(2)] {
            for offset in [0, 1] {
                let mut document = load(&body);
                set(&mut document, (0, 0), Some((DropCapKind::Margin, 3)));
                if let Some(lines) = lines {
                    set(&mut document, (0, 0), Some((DropCapKind::Margin, lines)));
                }
                insert_date(&mut document, offset);
                // The date, the letter and the text beside them.
                assert_eq!(count(&document, r#"<w:lang w:val="en-GB"/>"#), 3);
                assert_eq!(count(&document, "<w:position "), 3);
                assert_eq!(count(&document, r#"<w:position w:val="6"/>"#), 1);
                assert_matches_reload(&document);
            }
        }
        let mut document = load(&body);
        set(&mut document, (0, 0), Some((DropCapKind::Margin, 3)));
        set(&mut document, (0, 0), None);
        insert_date(&mut document, 1);
        assert_eq!(count(&document, r#"<w:position w:val="6"/>"#), 3);
        assert_matches_reload(&document);
    }

    #[test]
    fn a_second_command_changes_the_cap_it_finds_from_either_paragraph() {
        let mut document = load(&format!(
            r#"<w:p><w:r>{TIMES}<w:t>Alpha beta</w:t></w:r></w:p><w:p><w:r><w:t>Next</w:t></w:r></w:p>{SECTION}"#
        ));
        set(&mut document, (0, 0), Some((DropCapKind::Drop, 3)));
        let three_lines = body_xml(&document);
        for from in [0, 1] {
            set(&mut document, (from, from), Some((DropCapKind::Margin, 2)));
            assert_eq!(document.paragraph_count(), 3);
            let margin = DropCap {
                kind: DropCapKind::Margin,
                lines: 2,
            };
            assert_eq!(drop_cap(&document, 0), Some(margin));
            assert_eq!(document.drop_cap_at(1), Some(margin));
            assert_eq!(document.drop_cap_at(2), None);
            let xml = body_xml(&document);
            assert!(xml.contains(r#"w:dropCap="margin" w:lines="2""#), "{xml}");
            assert!(xml.contains(r#"w:hAnchor="page""#), "{xml}");
            assert!(xml.contains(r#"w:line="551""#), "{xml}");
            assert_matches_reload(&document);
            set(&mut document, (from, from), Some((DropCapKind::Drop, 3)));
            assert_eq!(body_xml(&document), three_lines);
        }
        // Both paragraphs of one drop cap are one target.
        set(&mut document, (0, 1), Some((DropCapKind::Drop, 4)));
        assert_eq!(document.paragraph_count(), 3);
    }

    #[test]
    fn setting_saving_and_removing_gives_the_original_xml_back() {
        let link = r#"<w:hyperlink w:anchor="there">"#;
        for body in [
            // The rest of the text starts with a space.
            r#"<w:p><w:r><w:t>A quick fox</w:t></w:r></w:p>"#.to_string(),
            r#"<w:p><w:r><w:t xml:space="preserve">  Alpha </w:t></w:r></w:p>"#.to_string(),
            r#"<w:p><w:r><w:t>A</w:t></w:r></w:p>"#.to_string(),
            r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>A</w:t></w:r><w:r><w:t>lpha</w:t></w:r></w:p>"#
                .to_string(),
            r#"<w:p><w:r><w:rPr><w:b/><w:sz w:val="30"/><w:u w:val="single"/></w:rPr><w:t>Alpha</w:t></w:r><w:r><w:t>beta</w:t></w:r></w:p>"#
                .to_string(),
            r#"<w:p><w:r><w:tab/><w:t>Alpha</w:t><w:br/><w:t>beta</w:t></w:r></w:p>"#.to_string(),
            r#"<w:p><w:r><w:lastRenderedPageBreak/><w:t>Alpha</w:t></w:r></w:p>"#.to_string(),
            format!(
                r#"<w:p>{link}<w:r><w:t>Alpha</w:t></w:r></w:hyperlink><w:r><w:t>beta</w:t></w:r></w:p>"#
            ),
            r#"<w:p w:rsidR="00B2"><w:pPr><w:spacing w:before="240" w:after="160" w:line="360" w:lineRule="auto"/><w:ind w:left="720" w:firstLine="360"/><w:jc w:val="both"/></w:pPr><w:bookmarkStart w:id="1" w:name="here"/><w:r><w:t>Alpha</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#
                .to_string(),
            r#"<w:p><w:bookmarkStart w:id="0" w:name="_GoBack"/><w:bookmarkEnd w:id="0"/><w:r><w:t>Alpha</w:t></w:r></w:p>"#
                .to_string(),
            r#"<w:p><w:r><w:rPr><w:rtl/><w:szCs w:val="28"/></w:rPr><w:t>שלום</w:t></w:r></w:p>"#
                .to_string(),
        ] {
            let original = load(&body);
            for from in [0, 1] {
                let mut document = load(&body);
                set(&mut document, (0, 0), Some((DropCapKind::Drop, 3)));
                assert_eq!(document.paragraph_count(), 2, "{body}");
                assert_matches_reload(&document);
                let mut document = reopen(&document);
                set(&mut document, (from, from), None);
                assert_eq!(body_xml(&document), body_xml(&original), "from {from}");
                assert_matches_reload(&document);
            }
        }
    }

    #[test]
    fn the_text_keeps_its_paragraph_and_the_cap_takes_what_places_its_first_line() {
        let mut document = load(
            r#"<w:p w:rsidR="00B2"><w:pPr><w:spacing w:before="240" w:after="160" w:line="360" w:lineRule="auto"/><w:ind w:left="720" w:firstLine="360"/><w:jc w:val="both"/></w:pPr><w:bookmarkStart w:id="1" w:name="here"/><w:r><w:t>Alpha</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#,
        );
        set(&mut document, (0, 0), Some((DropCapKind::Drop, 3)));
        let xml = body_xml(&document);
        let (cap, text) = xml.split_once("</w:p>").expect("two paragraphs");
        assert!(
            cap.contains(r#"<w:spacing w:before="240" w:after="0" "#),
            "{cap}"
        );
        assert!(
            cap.contains(r#"<w:ind w:left="720" w:firstLine="0"/>"#),
            "{cap}"
        );
        assert!(
            !cap.contains("w:bookmarkStart") && !cap.contains("w:jc"),
            "{cap}"
        );
        assert_eq!(
            text,
            r#"<w:p w:rsidR="00B2"><w:pPr><w:spacing w:before="240" w:after="160" w:line="360" w:lineRule="auto"/><w:ind w:left="720" w:firstLine="360"/><w:jc w:val="both"/></w:pPr><w:bookmarkStart w:id="1" w:name="here"/><w:r><w:t>lpha</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#
        );
    }

    #[test]
    fn a_comment_on_the_letter_alone_gets_it_back() {
        let body = r#"<w:p><w:commentRangeStart w:id="0"/><w:r><w:rPr><w:b/></w:rPr><w:t>A</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:r><w:t>lpha</w:t></w:r></w:p>"#;
        let mut document = load(body);
        let original = body_xml(&document);
        let ranges = document.paragraph(0).unwrap().comment_ranges.clone();
        set(&mut document, (0, 0), Some((DropCapKind::Drop, 3)));
        set(&mut document, (1, 1), None);
        assert_eq!(body_xml(&document), original);
        assert_eq!(document.paragraph(0).unwrap().comment_ranges, ranges);
    }

    #[test]
    fn a_range_changes_every_paragraph_and_undoes_in_one_step() {
        let mut document = load(
            "<w:p><w:r><w:t>One</w:t></w:r></w:p><w:p><w:r><w:t>Two</w:t></w:r></w:p><w:p><w:r><w:t>Three</w:t></w:r></w:p>",
        );
        let original = document.export_docx().unwrap();
        let before = Some(SelectionRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(2, 3),
        ));
        let mut selection = before;
        let mut commands = CommandExecutor::new();
        let drop = Some(DropCapKind::Drop);
        run_drop_cap(
            &mut document,
            &mut selection,
            &mut commands,
            (0, 2),
            drop,
            2,
        )
        .unwrap();
        let texts = |document: &WordDocument| {
            (0..document.paragraph_count())
                .map(|index| paragraph_text(document, index))
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(&document), ["O", "ne", "T", "wo", "T", "hree"]);
        let after = Some(SelectionRange::new(
            TextPosition::new(0, 0),
            TextPosition::new(5, 2),
        ));
        assert_eq!(selection, after);
        assert_matches_reload(&document);
        let applied = document.export_docx().unwrap();

        // The selection now covers the caps and their text; removing them
        // brings it back.
        run_drop_cap(
            &mut document,
            &mut selection,
            &mut commands,
            (0, 5),
            None,
            3,
        )
        .unwrap();
        assert_eq!(document.export_docx().unwrap(), original);
        assert_eq!(selection, before);

        for _ in 0..2 {
            let mut context = CommandContext::new(&mut document, &mut selection);
            assert!(commands.undo(&mut context).unwrap());
            assert_eq!(selection, after);
            assert_eq!(document.export_docx().unwrap(), applied);
            let mut context = CommandContext::new(&mut document, &mut selection);
            assert!(commands.undo(&mut context).unwrap());
            assert_eq!(selection, before);
            assert_eq!(document.export_docx().unwrap(), original);
            for _ in 0..2 {
                let mut context = CommandContext::new(&mut document, &mut selection);
                assert!(commands.redo(&mut context).unwrap());
            }
            assert_eq!(document.export_docx().unwrap(), original);
        }
    }

    #[test]
    fn the_caret_stays_at_its_text() {
        let body = "<w:p><w:r><w:t>Alpha</w:t></w:r></w:p><w:p><w:r><w:t>Next</w:t></w:r></w:p>";
        for (before, after) in [
            ((0, 0), (0, 0)),
            ((0, 1), (1, 0)),
            ((0, 4), (1, 3)),
            ((1, 2), (2, 2)),
        ] {
            let mut document = load(body);
            let mut selection = caret(before.0, before.1);
            let mut commands = CommandExecutor::new();
            let drop = Some(DropCapKind::Drop);
            run_drop_cap(
                &mut document,
                &mut selection,
                &mut commands,
                (0, 0),
                drop,
                3,
            )
            .unwrap();
            assert_eq!(selection, caret(after.0, after.1));
            run_drop_cap(
                &mut document,
                &mut selection,
                &mut commands,
                (1, 1),
                None,
                3,
            )
            .unwrap();
            assert_eq!(selection, caret(before.0, before.1));
        }
    }

    #[test]
    fn a_whole_paragraph_in_a_drop_cap_frame_only_loses_the_frame() {
        let framed = |spacing: &str, text: &str| {
            format!(
                r#"<w:p><w:pPr><w:framePr w:dropCap="drop" w:lines="3" w:wrap="around" w:vAnchor="text" w:hAnchor="text"/>{spacing}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p><w:p><w:r><w:t>Next</w:t></w:r></w:p>"#
            )
        };
        let exact = r#"<w:spacing w:line="300" w:lineRule="exact"/>"#;
        for (body, spacing, text) in [
            (framed("", "Alpha beta"), "", "Alpha beta"),
            // Its own exact line height does not make it a drop cap.
            (framed(exact, "Alpha beta gamma"), exact, "Alpha beta gamma"),
            (framed(exact, "Alpha"), exact, "Alpha"),
        ] {
            let mut document = load(&body);
            assert_eq!(document.drop_cap_at(1), None);
            set(&mut document, (0, 0), None);
            let p_pr = match spacing {
                "" => String::new(),
                spacing => format!("<w:pPr>{spacing}</w:pPr>"),
            };
            assert_eq!(
                body_xml(&document),
                format!("<w:p>{p_pr}<w:r><w:t>{text}</w:t></w:r></w:p><w:p><w:r><w:t>Next</w:t></w:r></w:p>")
            );

            // Setting one gives it the paragraph Word would.
            let mut document = load(&body);
            set(&mut document, (0, 0), Some((DropCapKind::Drop, 3)));
            assert_eq!(document.paragraph_count(), 3);
            assert_eq!(paragraph_text(&document, 0), "A");
            assert_eq!(body_xml(&document).matches("<w:framePr").count(), 1);
            assert_matches_reload(&document);
        }
    }

    #[test]
    fn a_cap_with_no_text_after_it_becomes_an_ordinary_paragraph() {
        let mut document = load(
            r#"<w:p><w:pPr><w:keepNext/><w:framePr w:dropCap="drop" w:lines="3" w:wrap="around" w:vAnchor="text" w:hAnchor="text"/><w:spacing w:line="827" w:lineRule="exact"/><w:textAlignment w:val="baseline"/></w:pPr><w:r><w:rPr><w:position w:val="-10"/><w:sz w:val="117"/></w:rPr><w:t>A</w:t></w:r></w:p><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>"#,
        );
        set(&mut document, (0, 0), None);
        let xml = body_xml(&document);
        assert!(xml.contains("<w:t>A</w:t>"), "{xml}");
        assert!(!xml.contains("w:framePr") && !xml.contains("w:sz"), "{xml}");
        assert_eq!(drop_cap(&document, 0), None);
        assert_matches_reload(&document);
    }

    #[test]
    fn text_word_cannot_drop_and_tracking_leave_the_document_alone() {
        let ordinary = r#"<w:p><w:r><w:t>One</w:t></w:r></w:p>"#;
        for (start, message) in [
            (
                r#"<w:p><w:r><w:br w:type="page"/><w:t>Two</w:t></w:r></w:p>"#,
                "ordinary text",
            ),
            (
                r#"<w:p><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple><w:r><w:t>Two</w:t></w:r></w:p>"#,
                "ordinary text",
            ),
            (
                r#"<w:p><w:ins w:id="5" w:author="a"><w:r><w:t>Two</w:t></w:r></w:ins></w:p>"#,
                "tracked changes",
            ),
        ] {
            let mut document = load(&format!("{start}{ordinary}"));
            let before = document.export_docx().unwrap();
            let mut selection = caret(1, 2);
            let mut commands = CommandExecutor::new();
            // The second paragraph is changed first and has to come back.
            let error = run_drop_cap(
                &mut document,
                &mut selection,
                &mut commands,
                (0, 1),
                Some(DropCapKind::Drop),
                3,
            )
            .unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
            assert_eq!(document.export_docx().unwrap(), before);
            assert_eq!(document.paragraph_count(), 2);
            assert_eq!(selection, caret(1, 2));
            assert!(!commands.can_undo());
        }

        let mut document = load(ordinary);
        document.set_revision_session(Some(Default::default()));
        let before = document.export_docx().unwrap();
        let mut commands = CommandExecutor::new();
        let drop = Some(DropCapKind::Drop);
        let error =
            run_drop_cap(&mut document, &mut None, &mut commands, (0, 0), drop, 3).unwrap_err();
        assert!(error.to_string().contains("tracked"), "{error}");
        assert_eq!(document.export_docx().unwrap(), before);
    }

    #[test]
    fn a_list_item_keeps_its_number_with_its_text() {
        let mut document = load(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Alpha</w:t></w:r></w:p>"#,
        );
        set(&mut document, (0, 0), Some((DropCapKind::Drop, 3)));
        let xml = body_xml(&document);
        assert_eq!(xml.matches("w:numId").count(), 1);
        assert!(xml.split_once("</w:p>").unwrap().1.contains("w:numId"));
    }
}
