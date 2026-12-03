#![no_main]

use futures::executor::block_on;
use jade_docx_document_core::{word_document::WordDocument, Options};
use jade_docx_headless_api::{
    HeadlessPageNumbering, HeadlessSectionBreakType, HeadlessSectionColumns,
    HeadlessSectionLayoutPatch, HeadlessSectionScope,
};
use jade_docx_headless_editor::{apply_headless_commands, HeadlessCommand, HeadlessEditRequest};
use libfuzzer_sys::fuzz_target;
#[path = "../../crates/jade-docx-headless-editor/tests/support/package_integrity.rs"]
mod package_integrity;

const FIXTURES: &[&[u8]] = &[
    include_bytes!("../../public/fixtures/hello.docx"),
    include_bytes!("../../public/fixtures/table2x2.docx"),
    include_bytes!("../../public/fixtures/comment.docx"),
    include_bytes!("../../public/fixtures/hyperlink.docx"),
    include_bytes!("../../public/fixtures/hyperlink-field-edge-cases.docx"),
    include_bytes!("../../public/fixtures/header-footer-sections.docx"),
    include_bytes!("../../public/fixtures/footnote.docx"),
];

/// Kinds 0–7 are text, comment and note insertion edits; 8 and up reach
/// sections, page setup, header/footer links and existing notes.
const EDIT_KINDS: u8 = 18;

fn check_package(bytes: &[u8]) {
    package_integrity::assert_valid_package(bytes);
    block_on(WordDocument::load(bytes, &Options::default())).expect("export reload");
}

fuzz_target!(|data: &[u8]| {
    let Some((&fixture, operations)) = data.split_first() else {
        return;
    };
    let mut bytes = FIXTURES[fixture as usize % FIXTURES.len()].to_vec();
    for op in operations.chunks(12).take(32) {
        if op.len() < 4 {
            break;
        }
        let doc = block_on(WordDocument::load(&bytes, &Options::default())).unwrap();
        if doc.paragraph_count() == 0 {
            break;
        }
        let p = op[1] as usize % doc.paragraph_count();
        let text: String = doc
            .paragraph(p)
            .unwrap()
            .runs
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        let boundaries: Vec<_> = text
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
            .collect();
        let offset = boundaries[op[2] as usize % boundaries.len()];
        let end = boundaries[op[3] as usize % boundaries.len()];
        let inserted = String::from_utf8_lossy(&op[4..]).into_owned();
        let sections = doc.section_count().max(1);
        let section = op[1] as usize % sections;
        let notes = if op[3] % 2 == 0 {
            doc.footnote_infos()
        } else {
            doc.endnote_infos()
        };
        let note = notes
            .get(op[1] as usize % notes.len().max(1))
            .map(|note| note.id.clone());
        let command = match op[0] % EDIT_KINDS {
            0 => HeadlessCommand::InsertText {
                paragraph: p,
                offset,
                text: inserted,
            },
            1 => HeadlessCommand::InsertParagraphBreak {
                paragraph: p,
                offset,
                count: 1,
            },
            2 => HeadlessCommand::ReplaceRange {
                start_paragraph: p,
                start_offset: offset.min(end),
                end_paragraph: p,
                end_offset: offset.max(end),
                text: inserted,
            },
            3 => HeadlessCommand::AddComment {
                start_paragraph: p,
                start_offset: Some(offset.min(end)),
                end_paragraph: p,
                end_offset: Some(offset.max(end)),
                text: inserted,
                author: None,
                initials: None,
                date: None,
            },
            4 => HeadlessCommand::ApplyBold {
                start_paragraph: p,
                start_offset: offset.min(end),
                end_paragraph: p,
                end_offset: offset.max(end),
                enabled: op[3] % 2 == 0,
            },
            5 => HeadlessCommand::InsertFootnote {
                paragraph: p,
                offset,
                text: inserted,
            },
            6 => HeadlessCommand::InsertEndnote {
                paragraph: p,
                offset,
                text: inserted,
            },
            7 => HeadlessCommand::SetParagraphAlignment {
                start_paragraph: p,
                end_paragraph: p,
                alignment: ["left", "center", "right", "both"][op[3] as usize % 4].into(),
            },
            8 => HeadlessCommand::InsertSectionBreak {
                paragraph: p,
                offset,
                break_type: [
                    HeadlessSectionBreakType::NextPage,
                    HeadlessSectionBreakType::Continuous,
                    HeadlessSectionBreakType::EvenPage,
                    HeadlessSectionBreakType::OddPage,
                ][op[3] as usize % 4],
            },
            9 => HeadlessCommand::SetHeaderFooterLink {
                section,
                role: ["header", "footer"][op[2] as usize % 2].into(),
                variant: ["default", "first", "even"][op[3] as usize % 3].into(),
                linked: op[2] & 2 == 0,
            },
            10 => HeadlessCommand::SetSectionLayout {
                scope: HeadlessSectionScope::Index { index: section },
                patch: Box::new(match op[3] % 5 {
                    0 => HeadlessSectionLayoutPatch {
                        landscape: Some(op[2] % 2 == 0),
                        ..Default::default()
                    },
                    1 => HeadlessSectionLayoutPatch {
                        start: Some(
                            [
                                "nextPage",
                                "continuous",
                                "evenPage",
                                "oddPage",
                                "nextColumn",
                            ][op[2] as usize % 5]
                                .into(),
                        ),
                        ..Default::default()
                    },
                    2 => HeadlessSectionLayoutPatch {
                        columns: Some(HeadlessSectionColumns {
                            count: 1 + u32::from(op[2] % 3),
                            space: 18.0,
                            equal_width: true,
                            separator: op[2] % 2 == 0,
                            columns: Vec::new(),
                        }),
                        ..Default::default()
                    },
                    3 => HeadlessSectionLayoutPatch {
                        page_numbering: Some(HeadlessPageNumbering {
                            format: "lowerRoman".into(),
                            start: Some(u32::from(op[2])),
                            chapter_style: None,
                            chapter_separator: None,
                        }),
                        ..Default::default()
                    },
                    _ => HeadlessSectionLayoutPatch {
                        different_first_page: Some(op[2] % 2 == 0),
                        different_odd_even: Some(op[2] & 2 == 0),
                        ..Default::default()
                    },
                }),
            },
            11 => HeadlessCommand::SetPageOrientation {
                landscape: op[3] % 2 == 0,
            },
            12 => HeadlessCommand::SetPageSize {
                portrait_width: 400.0 + f32::from(op[2]),
                portrait_height: 600.0 + f32::from(op[3]),
            },
            13 => HeadlessCommand::SetPageMargins {
                top: Some(f32::from(op[2])),
                bottom: None,
                left: Some(f32::from(op[3])),
                right: None,
                header: Some(20.0),
                footer: None,
                gutter: None,
            },
            14 => HeadlessCommand::SetPageColumns {
                count: 1 + u32::from(op[3] % 3),
                space: 12.0,
                separator: op[2] % 2 == 0,
            },
            15..=17 => {
                let Some(id) = note else { continue };
                match (op[0] % EDIT_KINDS, op[3] % 2 == 0) {
                    (15, true) => HeadlessCommand::DeleteFootnote { footnote_id: id },
                    (15, false) => HeadlessCommand::DeleteEndnote { endnote_id: id },
                    (16, true) => HeadlessCommand::UpdateFootnote {
                        footnote_id: id,
                        text: inserted,
                    },
                    (16, false) => HeadlessCommand::UpdateEndnote {
                        endnote_id: id,
                        text: inserted,
                    },
                    (_, true) => HeadlessCommand::ConvertFootnoteToEndnote { footnote_id: id },
                    (_, false) => HeadlessCommand::ConvertEndnoteToFootnote { endnote_id: id },
                }
            }
            _ => unreachable!("edit kinds are reduced modulo EDIT_KINDS"),
        };
        // Unsupported edits and illegal XML characters must fail explicitly.
        // Every successful export must be independently parseable and reopen.
        if let Ok(output) = apply_headless_commands(
            &bytes,
            &HeadlessEditRequest {
                commands: vec![command],
            },
        ) {
            check_package(&output);
            bytes = output;
        }
    }
});
