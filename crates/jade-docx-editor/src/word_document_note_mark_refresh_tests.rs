use super::*;
use crate::commands::CommandExecutor;
use crate::headless_api::apply_headless_commands_with_executor_to_document;
use jade_docx_headless_api::HeadlessEditRequest;
use serde_json::{json, Value};

fn apply(document: &mut WordDocument, executor: &mut CommandExecutor, commands: Value) {
    let request: HeadlessEditRequest =
        serde_json::from_value(json!({ "commands": commands })).unwrap();
    apply_headless_commands_with_executor_to_document(document, executor, None, &request).unwrap();
}

/// "Hello" with `notes` footnotes after "He", change tracking on, and the
/// index of its first body paragraph.
fn tracked_hello_with_footnotes(
    notes: usize,
    executor: &mut CommandExecutor,
) -> (WordDocument, usize) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../public/fixtures/hello.docx");
    let mut document = executor::block_on(WordDocument::load(
        &std::fs::read(path).unwrap(),
        &Default::default(),
    ))
    .unwrap();
    let body = (0..document.paragraph_count())
        .find(|&index| document.is_body_paragraph_surface(index))
        .unwrap();
    for _ in 0..notes {
        apply(
            &mut document,
            executor,
            json!([{ "type": "insert_footnote", "paragraph": body, "offset": 2,
                     "text": "one" }]),
        );
    }
    apply(
        &mut document,
        executor,
        json!([{ "type": "start_change_tracking", "author": "A" }]),
    );
    (document, body)
}

/// How many times the notes part is parsed while Backspace cancels a
/// tracked Enter in the body of "Hello" with `notes` footnotes.
fn note_part_parses_for_body_marks(notes: usize) -> usize {
    let mut executor = CommandExecutor::new();
    let (mut document, body) = tracked_hello_with_footnotes(notes, &mut executor);
    let before = NOTE_PART_PARSES.with(|parses| parses.get());
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_paragraph_break", "paragraph": body, "offset": 1 },
               { "type": "delete_text", "paragraph": body + 1, "offset": 0,
                 "direction": "backward", "count": 1 }]),
    );
    NOTE_PART_PARSES.with(|parses| parses.get()) - before
}

/// Cancelling a tracked Enter in the body decides its mark without reading
/// every note paragraph's mark back from the notes part (#1138 review:
/// with 300 footnotes, that Backspace went from 7.5 ms to 2.3 s).
#[test]
fn deciding_a_body_mark_does_not_parse_the_notes_part_per_note() {
    assert_eq!(
        note_part_parses_for_body_marks(2),
        note_part_parses_for_body_marks(12)
    );
}

/// How many times the notes part is parsed while `decision` decides a
/// tracked Enter in the body of "Hello" with `notes` footnotes.
fn note_part_parses_for_all_revisions(notes: usize, decision: &str) -> usize {
    let mut executor = CommandExecutor::new();
    let (mut document, body) = tracked_hello_with_footnotes(notes, &mut executor);
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "insert_paragraph_break", "paragraph": body, "offset": 1 }]),
    );
    let before = NOTE_PART_PARSES.with(|parses| parses.get());
    apply(&mut document, &mut executor, json!([{ "type": decision }]));
    NOTE_PART_PARSES.with(|parses| parses.get()) - before
}

/// Accept All and Reject All read the notes part once, not once per note
/// paragraph (#1141: with 300 footnotes, Accept All took 1.2 s).
#[test]
fn deciding_all_revisions_does_not_parse_the_notes_part_per_note() {
    for decision in ["accept_revisions", "reject_revisions"] {
        assert_eq!(
            note_part_parses_for_all_revisions(2, decision),
            note_part_parses_for_all_revisions(12, decision),
            "{decision}"
        );
    }
}

fn note_part_parses_for_formatting_review(notes: usize, decision: RevisionDecision) -> usize {
    let mut executor = CommandExecutor::new();
    let (mut document, _) = tracked_hello_with_footnotes(notes, &mut executor);
    let end = document.paragraph_count() - 1;
    let note_paragraphs: Vec<_> = (0..=end)
        .filter(|&index| document.is_note_paragraph_surface(index))
        .collect();
    assert_eq!(note_paragraphs.len(), notes);
    for &index in &note_paragraphs {
        let text_end = document
            .paragraph(index)
            .unwrap()
            .runs
            .iter()
            .map(|run| run.text.len())
            .sum();
        let rendered_end = document
            .model_to_rendered_text_position(TextPosition::new(index, text_end))
            .offset;
        apply(
            &mut document,
            &mut executor,
            json!([
                { "type": "set_paragraph_alignment", "start_paragraph": index,
                  "end_paragraph": index, "alignment": "center" },
                { "type": "apply_bold", "start_paragraph": index, "start_offset": 0,
                  "end_paragraph": index, "end_offset": rendered_end },
            ]),
        );
    }
    let stamps = document.formatting_revision_snapshots();
    assert!(stamps.len() >= notes * 2);
    let before = NOTE_PART_PARSES.with(|parses| parses.get());
    assert_eq!(
        document.decide_formatting_revisions(decision, 0, end, None, None),
        Ok(stamps.len())
    );
    let parses = NOTE_PART_PARSES.with(|parses| parses.get()) - before;
    assert!(document.formatting_revision_snapshots().is_empty());
    for index in note_paragraphs {
        let paragraph = document.paragraph(index).unwrap();
        assert_eq!(
            paragraph
                .properties
                .as_ref()
                .and_then(|props| props.alignment.as_deref())
                == Some("center"),
            decision == RevisionDecision::Accept
        );
    }
    parses
}

#[test]
fn deciding_formatting_changes_does_not_reparse_the_notes_part_per_revision() {
    for decision in [RevisionDecision::Accept, RevisionDecision::Reject] {
        assert_eq!(
            note_part_parses_for_formatting_review(2, decision),
            note_part_parses_for_formatting_review(12, decision),
            "{decision:?}"
        );
    }
}

fn note_part_parses_for_recorded_formatting(notes: usize, edit_note: bool) -> usize {
    let mut executor = CommandExecutor::new();
    let (mut document, body) = tracked_hello_with_footnotes(notes, &mut executor);
    let (paragraph, end) = if edit_note {
        let index = (0..document.paragraph_count())
            .find(|&index| document.is_note_paragraph_surface(index))
            .unwrap();
        let end = document
            .model_to_rendered_text_position(TextPosition::new(index, 3))
            .offset;
        (index, end)
    } else {
        (body, 1)
    };
    let before = NOTE_PART_PARSES.with(|parses| parses.get());
    apply(
        &mut document,
        &mut executor,
        json!([{ "type": "apply_bold", "start_paragraph": paragraph, "start_offset": 0,
                 "end_paragraph": paragraph, "end_offset": end }]),
    );
    let parses = NOTE_PART_PARSES.with(|parses| parses.get()) - before;
    let stamps = document.formatting_revision_snapshots();
    assert!(!stamps.is_empty());
    assert!(stamps.iter().all(|stamp| stamp.paragraph == paragraph));
    parses
}

#[test]
fn recording_formatting_changes_does_not_reparse_a_notes_part_per_note() {
    for edit_note in [false, true] {
        assert_eq!(
            note_part_parses_for_recorded_formatting(2, edit_note),
            note_part_parses_for_recorded_formatting(12, edit_note),
            "edit_note={edit_note}"
        );
    }
}
#[test]
fn formatting_undo_opens_note_parts_only_for_bound_run_snapshots() {
    use crate::commands::set_run_format::SetRunFormatCommand;
    use crate::commands::Command;
    use jade_docx_headless_api::HeadlessRunFormat;

    for bound in [false, true] {
        let mut document = executor::block_on(WordDocument::load(
            &build_footnote_docx(),
            &Options {
                render_footnotes: true,
                ..Options::default()
            },
        ))
        .unwrap();
        let index = document.footnote_paragraph_index("2").unwrap();
        if bound {
            let (_, raw, id) = document.note_paragraph_xml(index).unwrap();
            let paragraph = document.paragraph_mut(index).unwrap();
            *paragraph = formatting_revisions::bind_note_paragraph(paragraph, &raw, id);
        }
        let range = SelectionRange::new(TextPosition::new(index, 1), TextPosition::new(index, 4));
        let mut command = SetRunFormatCommand::new(
            range,
            HeadlessRunFormat {
                bold: Some(true),
                ..Default::default()
            },
        );
        let mut selection = Some(range);

        let parses = || NOTE_PART_PARSES.with(std::cell::Cell::get);
        let before = parses();
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        command.apply(&mut ctx).unwrap();
        assert_eq!(parses() - before, 1 + usize::from(bound), "apply");
        assert!(exported_part_xml(ctx.document, "word/footnotes.xml").contains("<w:b/>"));

        let before = parses();
        command.undo(&mut ctx).unwrap();
        assert_eq!(parses() - before, 1 + usize::from(bound), "undo");
        assert!(!exported_part_xml(ctx.document, "word/footnotes.xml").contains("<w:b/>"));
    }
}

#[test]
fn character_style_apply_uses_one_note_tree_for_properties_and_xml() {
    use crate::commands::set_character_style::SetCharacterStyleCommand;
    use crate::commands::Command;

    let options = Options {
        render_footnotes: true,
        ..Options::default()
    };
    let mut document =
        executor::block_on(WordDocument::load(&build_footnote_docx(), &options)).unwrap();
    let part = "word/footnotes.xml";
    let mut xml = exported_part_xml(&document, part);
    xml.insert_str(
        xml.rfind("</w:footnote>").unwrap(),
        r#"<w:p><w:r><w:rPr><w:i w:val="0"/><w:lang w:val="fr-FR"/></w:rPr><w:t>Another paragraph</w:t></w:r></w:p>"#,
    );
    document.upsert_xml_part_content(part, xml);
    let mut document = executor::block_on(WordDocument::load(
        &document.export_docx().unwrap(),
        &options,
    ))
    .unwrap();
    document.styles_part = Some(
        StylesPart::from_xml(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="character" w:styleId="Accent"><w:rPr><w:b/></w:rPr></w:style></w:styles>"#,
        )
        .unwrap(),
    );
    let index = document.footnote_paragraph_index("2").unwrap();
    let range = SelectionRange::new(TextPosition::new(index, 2), TextPosition::new(index + 1, 6));
    let mut command = SetCharacterStyleCommand::new(range, Some("Accent".to_string()));
    let mut selection = Some(range);
    let mut ctx = CommandContext::new(&mut document, &mut selection);

    let before = NOTE_PART_PARSES.with(std::cell::Cell::get);
    command.apply(&mut ctx).unwrap();
    let parses = NOTE_PART_PARSES.with(std::cell::Cell::get) - before;
    let xml = exported_part_xml(ctx.document, part);
    assert_eq!(xml.matches(r#"w:val="Accent""#).count(), 3);
    assert!(xml.contains(r#"w:lang w:val="fr-FR""#));
    assert!(xml.contains(r#"w:i w:val="0""#));
    assert_eq!(
        parses, 1,
        "character style apply should parse the note once"
    );
}

#[test]
fn run_format_writes_a_selected_note_mark_with_its_text() {
    use crate::commands::set_run_format::SetRunFormatCommand;
    use crate::commands::Command;
    use jade_docx_headless_api::HeadlessRunFormat;

    for revised_mark in [false, true] {
        let options = Options {
            render_footnotes: true,
            ..Options::default()
        };
        let mut document =
            executor::block_on(WordDocument::load(&build_footnote_docx(), &options)).unwrap();
        let part = "word/footnotes.xml";
        let mut xml = exported_part_xml(&document, part);
        let note_end = xml.rfind("</w:footnote>").unwrap();
        xml.insert_str(
            note_end,
            "<w:p><w:r><w:t>Earlier second paragraph</w:t></w:r></w:p>",
        );
        if revised_mark {
            let reference = xml.find("<w:footnoteRef/>").unwrap();
            let paragraph = xml[..reference].rfind("<w:p>").unwrap();
            xml.insert_str(
                paragraph + "<w:p>".len(),
                r#"<w:pPr><w:rPr><w:ins w:id="19" w:author="Previous author"/></w:rPr></w:pPr>"#,
            );
        }
        document.upsert_xml_part_content(part, xml);
        let mut document = executor::block_on(WordDocument::load(
            &document.export_docx().unwrap(),
            &options,
        ))
        .unwrap();
        let index = document.footnote_paragraph_index("2").unwrap();
        assert!(document.is_note_paragraph_surface(index + 1));
        let range =
            SelectionRange::new(TextPosition::new(index, 2), TextPosition::new(index + 1, 3));
        let mut command = SetRunFormatCommand::new(
            range,
            HeadlessRunFormat {
                bold: Some(true),
                ..Default::default()
            },
        );
        let mut selection = Some(range);
        let mut ctx = CommandContext::new(&mut document, &mut selection);

        let before = NOTE_PART_PARSES.with(std::cell::Cell::get);
        command.apply(&mut ctx).unwrap();
        let parses = NOTE_PART_PARSES.with(std::cell::Cell::get) - before;
        let xml = exported_part_xml(ctx.document, part);
        assert!(xml.contains("<w:pPr><w:rPr>"));
        assert!(xml.contains("<w:b/>"));
        assert_eq!(xml.contains("Previous author"), revised_mark);
        assert_eq!(
            parses,
            if revised_mark { 3 } else { 1 },
            "ordinary note paragraphs and their selected marks share one parse"
        );

        command.undo(&mut ctx).unwrap();
        let xml = exported_part_xml(ctx.document, part);
        assert!(!xml.contains("<w:b/>"));
        assert_eq!(xml.contains("Previous author"), revised_mark);
    }
}

#[test]
fn undo_batches_note_paragraphs_around_a_revised_mark() {
    use crate::commands::set_run_format::SetRunFormatCommand;
    use crate::commands::Command;
    use jade_docx_headless_api::HeadlessRunFormat;

    for (paragraphs, revised, expected_parses) in [(4, false, 2), (7, true, 6)] {
        let options = Options {
            render_footnotes: true,
            ..Options::default()
        };
        let mut document =
            executor::block_on(WordDocument::load(&build_footnote_docx(), &options)).unwrap();
        let part = "word/footnotes.xml";
        let mut xml = exported_part_xml(&document, part);
        let mut extra = String::new();
        for index in 1..paragraphs {
            extra.push_str("<w:p>");
            if revised && index == 2 {
                extra.push_str(r#"<w:pPr><w:rPr><w:ins w:id="19" w:author="Previous author"/></w:rPr></w:pPr>"#);
            }
            extra.push_str(
                r#"<w:r><w:rPr><w:noProof/><w:lang w:val="fr-FR"/></w:rPr><w:t>Another paragraph</w:t></w:r></w:p>"#,
            );
        }
        xml.insert_str(xml.rfind("</w:footnote>").unwrap(), &extra);
        document.upsert_xml_part_content(part, xml);
        let mut document = executor::block_on(WordDocument::load(
            &document.export_docx().unwrap(),
            &options,
        ))
        .unwrap();
        let first = document.footnote_paragraph_index("2").unwrap();
        let last = first + paragraphs - 1;
        assert!(document.is_note_paragraph_surface(last));
        let range = SelectionRange::new(TextPosition::new(first, 2), TextPosition::new(last, 3));
        let mut command = SetRunFormatCommand::new(
            range,
            HeadlessRunFormat {
                bold: Some(true),
                ..Default::default()
            },
        );
        let mut selection = Some(range);
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        command.apply(&mut ctx).unwrap();
        let applied = exported_part_xml(ctx.document, part);
        assert!(applied.contains("<w:b/>"));

        let before = NOTE_PART_PARSES.with(std::cell::Cell::get);
        command.undo(&mut ctx).unwrap();
        let parses = NOTE_PART_PARSES.with(std::cell::Cell::get) - before;
        let xml = exported_part_xml(ctx.document, part);
        assert!(!xml.contains("<w:b/>"));
        assert_eq!(
            xml.matches(r#"<w:lang w:val="fr-FR"/>"#).count(),
            paragraphs - 1
        );
        assert_eq!(xml.matches("<w:noProof/>").count(), paragraphs - 1);
        assert_eq!(
            xml.contains(r#"w:id="19" w:author="Previous author""#),
            revised
        );
        assert_eq!(
            parses, expected_parses,
            "note undo should batch ordinary paragraphs between revision writes"
        );
        command.apply(&mut ctx).unwrap();
        assert_eq!(exported_part_xml(ctx.document, part), applied);
    }
}

#[test]
fn font_family_batches_note_runs_and_restores_authored_mark_xml() {
    use crate::commands::set_font_family::SetFontFamilyCommand;
    use crate::commands::Command;

    let marks = |xml: &str| {
        DocxXmlDocument::parse(xml)
            .unwrap()
            .to_string()
            .unwrap()
            .split("<w:pPr>")
            .skip(1)
            .map(|tail| tail.split_once("</w:pPr>").unwrap().0.to_string())
            .collect::<Vec<_>>()
    };
    for revised in [false, true] {
        let options = Options {
            render_footnotes: true,
            ..Options::default()
        };
        let mut document =
            executor::block_on(WordDocument::load(&build_footnote_docx(), &options)).unwrap();
        let part = "word/footnotes.xml";
        let ordinary_mark = r#"<w:pPr><w:spacing w:after="40"/><w:rPr><w:rFonts w:ascii="Original" w:asciiTheme="minorHAnsi"/><w:lang w:val="fr-FR"/></w:rPr></w:pPr>"#;
        let revised_mark = r#"<w:pPr><w:spacing w:after="40"/><w:rPr><w:rFonts w:ascii="Original" w:asciiTheme="minorHAnsi"/><w:lang w:val="fr-FR"/><w:ins w:id="19" w:author="Previous author"/></w:rPr></w:pPr>"#;
        let mut xml = exported_part_xml(&document, part);
        let extra = (1..4)
            .map(|index| {
                let mark = if revised && index == 2 {
                    revised_mark
                } else {
                    ordinary_mark
                };
                format!("<w:p>{mark}<w:r><w:t>Another paragraph</w:t></w:r></w:p>")
            })
            .collect::<String>();
        xml.insert_str(xml.rfind("</w:footnote>").unwrap(), &extra);
        let expected_marks = marks(&xml);
        document.upsert_xml_part_content(part, xml);
        let mut document = executor::block_on(WordDocument::load(
            &document.export_docx().unwrap(),
            &options,
        ))
        .unwrap();
        let first = document.footnote_paragraph_index("2").unwrap();
        let range =
            SelectionRange::new(TextPosition::new(first, 2), TextPosition::new(first + 3, 3));
        let mut command = SetFontFamilyCommand::new(range, "Arial");
        let mut selection = Some(range);
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let parses = || NOTE_PART_PARSES.with(std::cell::Cell::get);

        let before_apply = parses();
        command.apply(&mut ctx).unwrap();
        let apply_parses = parses() - before_apply;
        let applied = exported_part_xml(ctx.document, part);
        assert!(applied.contains(r#"w:ascii="Arial""#));

        let before_undo = parses();
        command.undo(&mut ctx).unwrap();
        let undo_parses = parses() - before_undo;
        let undone = exported_part_xml(ctx.document, part);
        assert!(!undone.contains(r#"w:ascii="Arial""#));
        assert_eq!(marks(&undone), expected_marks);
        command.apply(&mut ctx).unwrap();
        assert_eq!(exported_part_xml(ctx.document, part), applied);
        if !revised {
            assert_eq!((apply_parses, undo_parses), (1, 2));
        }
    }
}

#[test]
fn size_steps_batch_note_marks_and_runs() {
    use crate::commands::adjust_font_size::{AdjustFontSizeCommand, FontSizeDirection};
    use crate::commands::Command;

    for revised in [false, true] {
        let options = Options {
            render_footnotes: true,
            ..Options::default()
        };
        let mut document =
            executor::block_on(WordDocument::load(&build_footnote_docx(), &options)).unwrap();
        let part = "word/footnotes.xml";
        let mut xml = exported_part_xml(&document, part);
        let extra = (1..4)
            .map(|index| {
                let revision = if revised && index == 2 {
                    r#"<w:ins w:id="19" w:author="Previous author"/>"#
                } else {
                    ""
                };
                format!(
                    r#"<w:p><w:pPr><w:rPr>{revision}<w:sz w:val="40"/><w:szCs w:val="40"/><w:lang w:val="fr-FR"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="24"/></w:rPr><w:t>Another paragraph</w:t></w:r></w:p>"#
                )
            })
            .collect::<String>();
        xml.insert_str(xml.rfind("</w:footnote>").unwrap(), &extra);
        document.upsert_xml_part_content(part, xml);
        let mut document = executor::block_on(WordDocument::load(
            &document.export_docx().unwrap(),
            &options,
        ))
        .unwrap();
        let first = document.footnote_paragraph_index("2").unwrap();
        let range =
            SelectionRange::new(TextPosition::new(first, 2), TextPosition::new(first + 3, 3));
        let mut command = AdjustFontSizeCommand::new(range, FontSizeDirection::Grow);
        let mut selection = Some(range);
        let mut ctx = CommandContext::new(&mut document, &mut selection);
        let parses = || NOTE_PART_PARSES.with(std::cell::Cell::get);
        let before = parses();
        command.apply(&mut ctx).unwrap();
        let apply_parses = parses() - before;
        let applied = exported_part_xml(ctx.document, part);
        assert_eq!(applied.matches(r#"<w:sz w:val="44"/>"#).count(), 2);
        assert_eq!(applied.matches(r#"<w:szCs w:val="44"/>"#).count(), 2);
        assert_eq!(applied.matches(r#"<w:sz w:val="28"/>"#).count(), 3);
        assert_eq!(applied.matches(r#"<w:lang w:val="fr-FR"/>"#).count(), 3);
        assert_eq!(
            applied.contains(r#"w:id="19" w:author="Previous author""#),
            revised
        );

        command.undo(&mut ctx).unwrap();
        let undone = exported_part_xml(ctx.document, part);
        assert_eq!(undone.matches(r#"<w:sz w:val="40"/>"#).count(), 3);
        assert_eq!(undone.matches(r#"<w:szCs w:val="40"/>"#).count(), 3);
        assert_eq!(
            undone.contains(r#"w:id="19" w:author="Previous author""#),
            revised
        );
        command.apply(&mut ctx).unwrap();
        assert_eq!(exported_part_xml(ctx.document, part), applied);
        assert_eq!(apply_parses, if revised { 4 } else { 1 });
    }
}

#[test]
fn plain_note_write_matches_the_general_writer() {
    let document = executor::block_on(WordDocument::load(
        &build_footnote_docx(),
        &Default::default(),
    ))
    .unwrap();
    let index = document.footnote_paragraph_index("2").unwrap();
    let mut runs = document.paragraph(index).unwrap().runs.clone();
    let run = runs.last_mut().unwrap();
    run.text = " 甲\t乙\n丙 ".into();
    run.properties
        .get_or_insert_with(Default::default)
        .font_size = Some(14.0);
    assert!(runs.iter().all(WordDocument::can_defer_note_run_write));

    let spacing = r#"<w:spacing w:after="40"/>"#;
    for (properties, marker) in [
        (spacing, ""),
        (spacing, r#"<w:bookmarkStart w:id="8" w:name="Anchor"/>"#),
        (
            r#"<ext:opaque><w:r><w:t>Extension</w:t></w:r></ext:opaque>"#,
            "",
        ),
    ] {
        let source = format!(
            concat!(
                r#"<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:ext="urn:test">"#,
                "<w:pPr>{}</w:pPr><w:r><w:footnoteRef/></w:r>",
                "{}<w:r><w:tab/><w:t>Original</w:t></w:r></w:p>"
            ),
            properties, marker
        );
        let mut expected = DocxXmlDocument::parse(&source).unwrap();
        let root = expected.root().id;
        let children = std::mem::take(&mut expected.element_mut(root).unwrap().children);
        let rebuilt = WordDocument::build_paragraph_children_in(
            &mut expected,
            children,
            &mut runs.clone(),
            DrawingsToUpdate::None,
            &[],
        );
        expected.element_mut(root).unwrap().children = rebuilt;

        let mut actual = DocxXmlDocument::parse(&source).unwrap();
        WordDocument::rebuild_note_paragraph_children(
            &mut actual,
            root,
            &runs,
            DrawingsToUpdate::None,
        )
        .unwrap();
        let xml = actual.to_string().unwrap();
        assert_eq!(xml, expected.to_string().unwrap());
        assert_eq!(xml.contains("Anchor"), !marker.is_empty());
    }
}

#[test]
fn note_property_snapshot_gets_fresh_tree_ids() {
    use crate::commands::paragraph_property_sync::{
        paragraph_properties_xml_in, restore_note_paragraph_properties_in,
    };

    let mut raw = DocxXmlDocument::parse(concat!(
        r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:footnote w:id="2"><w:p><w:pPr><w:rPr><w:ins w:id="19" w:author="Original"/>"#,
        r#"</w:rPr></w:pPr></w:p><w:p/></w:footnote></w:footnotes>"#,
    ))
    .unwrap();
    let XmlNode::Element(note) = &raw.root().children[0] else {
        panic!("expected the footnote");
    };
    let [XmlNode::Element(first), XmlNode::Element(second)] = note.children.as_slice() else {
        panic!("expected two paragraphs");
    };
    let (first, second) = (first.id, second.id);
    let snapshot = paragraph_properties_xml_in(&raw, first).unwrap().clone();

    // Restoring the snapshot in a different paragraph must preserve the
    // first mark's identity, even though the recorded revision IDs overlap.
    restore_note_paragraph_properties_in(&mut raw, second, Some(&snapshot));
    let restored = paragraph_properties_xml_in(&raw, second).unwrap();
    assert_ne!(snapshot.id, restored.id);
    let xml = raw.to_string().unwrap();
    assert_eq!(xml.matches(r#"w:id="19" w:author="Original""#).count(), 1);
    assert_eq!(xml.matches(r#"w:author="Original""#).count(), 2);
}
