//! One history over every story: whatever order the body, the headers and
//! footers, the notes, the comments and the text boxes are edited in, each
//! undo and redo gives exactly the package the document had there.

use super::*;
use crate::commands::{CommandContext, CommandExecutor};
use crate::document::BodyElement;
use crate::headless_api::apply_headless_commands_with_executor_to_document;
use crate::word_document::{HfRunFormat, RevisionSession, StoryTextEdit, WordDocumentSnapshot};
use crate::Options;
use jade_docx_headless_api::{HeadlessCommand, HeadlessEditRequest};
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use proptest::prelude::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::io::Read;

type Parts = BTreeMap<String, Vec<u8>>;

fn load(name: &str) -> WordDocument {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../public/fixtures")
        .join(name);
    let bytes = std::fs::read(path).unwrap();
    futures::executor::block_on(WordDocument::load(&bytes, &Options::default())).unwrap()
}

/// The document model as text, without the node ids that tie it to the XML
/// tree: a redone edit makes its elements under new ones.
fn model(document: &WordDocument) -> String {
    fn without_ids(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(fields) => {
                fields.retain(|name, _| !name.contains("node_id") && !name.ends_with("_field_id"));
                fields.values_mut().for_each(without_ids);
            }
            serde_json::Value::Array(values) => values.iter_mut().for_each(without_ids),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(document.document.as_deref()).expect("model");
    without_ids(&mut value);
    serde_json::to_string_pretty(&value).expect("JSON")
}

fn parts(document: &WordDocument) -> Parts {
    let bytes = document.export_docx().expect("export");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("package");
    (0..archive.len())
        .map(|index| {
            let mut entry = archive.by_index(index).expect("entry");
            let mut content = Vec::new();
            entry.read_to_end(&mut content).expect("content");
            let name = entry.name().unwrap().into_owned();
            if name.ends_with(".xml") {
                content = without_idle_space_attributes(&content);
            }
            if name == "word/settings.xml" {
                // The recording switch is no step of the history.
                content = String::from_utf8(content)
                    .expect("UTF-8")
                    .replace("<w:trackRevisions/>", "")
                    .replace("></w:settings>", "/>")
                    .into_bytes();
            }
            if name == "word/document.xml" {
                content = without_attribute(&content, " w14:paraId=\"");
                content = without_attribute(&content, "<wp:docPr id=\"");
                // Properties without a property say nothing.
                content = String::from_utf8(content)
                    .expect("UTF-8")
                    .replace("<w:rPr/>", "")
                    .replace("<w:pPr/>", "")
                    .replace("<w:pPr></w:pPr>", "")
                    .replace("<w:p></w:p>", "<w:p/>")
                    .into_bytes();
            }
            (name, content)
        })
        .collect()
}

/// Redoing a paragraph break or a drawing makes a new one, so its `w14:paraId`
/// or `wp:docPr` id is new too; nothing in the package refers to them.
fn without_attribute(xml: &[u8], start: &str) -> Vec<u8> {
    let xml = std::str::from_utf8(xml).expect("UTF-8");
    let mut pieces = xml.split(start);
    let mut kept = pieces.next().unwrap_or_default().to_string();
    for piece in pieces {
        kept.push_str(piece.split_once('"').expect("closing quote").1);
    }
    kept.into_bytes()
}

/// `xml:space="preserve"` says nothing about a text without outer spaces, and
/// a text edit drops it there.
fn without_idle_space_attributes(xml: &[u8]) -> Vec<u8> {
    const PRESERVE: &str = r#" xml:space="preserve">"#;
    let xml = std::str::from_utf8(xml).expect("UTF-8");
    let mut pieces = xml.split(PRESERVE);
    let mut kept = pieces.next().unwrap_or_default().to_string();
    for piece in pieces {
        let text = piece.split('<').next().unwrap_or_default();
        kept.push_str(if text.trim() == text { ">" } else { PRESERVE });
        kept.push_str(piece);
    }
    kept.into_bytes()
}

/// The parts two packages differ in, each with the text where it starts to.
fn differing(a: &Parts, b: &Parts) -> Vec<String> {
    let names: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    names
        .into_iter()
        .filter(|name| a.get(*name) != b.get(*name))
        .map(|name| {
            let (Some(a), Some(b)) = (a.get(name), b.get(name)) else {
                return format!("{name}: only one has it");
            };
            let at = a.iter().zip(b).take_while(|(a, b)| a == b).count();
            let near = |bytes: &[u8]| {
                let start = at.saturating_sub(120);
                let end = (at + 160).min(bytes.len());
                String::from_utf8_lossy(&bytes[start..end]).into_owned()
            };
            format!("{name}:\n  {}\n  {}", near(a), near(b))
        })
        .collect()
}

struct Editor {
    document: WordDocument,
    selection: Option<SelectionRange>,
    history: CommandExecutor,
}

impl Editor {
    fn open(name: &str) -> Self {
        let mut document = load(name);
        document.ensure_roundtrip_xml().unwrap();
        // The switch is saved in the settings part; have one from the start.
        document
            .set_saved_revision_session(Some(RevisionSession::default()))
            .unwrap();
        document.set_saved_revision_session(None).unwrap();
        Self {
            document,
            selection: Some(SelectionRange::collapsed(TextPosition::new(0, 0))),
            history: CommandExecutor::new(),
        }
    }

    /// Headings, a table, notes, a comment and a page of text.
    fn contract() -> Self {
        let mut editor = Self::open("header.docx");
        let start = editor.body_paragraph(0);
        for text in [
            "Heading",
            "The party shall pay",
            "a fee on demand",
            "beta\tone",
            "last",
        ] {
            let paragraph = editor.body_paragraph(0);
            assert!(editor.body(HeadlessCommand::InsertText {
                paragraph,
                offset: 0,
                text: text.into(),
            }));
            assert!(editor.body(HeadlessCommand::InsertParagraphBreak {
                paragraph,
                offset: 0,
                count: 1,
            }));
        }
        for command in [
            json!({ "type": "set_paragraph_style", "start_paragraph": start + 5, "end_paragraph": start + 5, "style_id": "Heading1" }),
            json!({ "type": "insert_footnote", "paragraph": start + 4, "offset": 3, "text": "note" }),
            json!({ "type": "add_comment", "start_paragraph": start + 3, "end_paragraph": start + 3, "text": "c", "author": "A" }),
            json!({ "type": "insert_table", "after_paragraph": start + 2, "rows": 3, "columns": 3, "column_widths": [100, 100, 100] }),
        ] {
            assert!(editor.body(serde_json::from_value(command).unwrap()));
        }
        editor.history = CommandExecutor::new();
        editor
    }

    fn body(&mut self, command: HeadlessCommand) -> bool {
        let request = HeadlessEditRequest {
            commands: vec![command],
        };
        match apply_headless_commands_with_executor_to_document(
            &mut self.document,
            &mut self.history,
            self.selection,
            &request,
        ) {
            Ok(selection) => {
                self.selection = selection;
                true
            }
            Err(_) => false,
        }
    }

    /// An edit the way the header/footer editor makes one: in place first,
    /// recorded after.
    fn story(
        &mut self,
        role: HeaderFooterRole,
        variant: HeaderFooterVariant,
        reach: EditReach,
        edit: impl FnOnce(&mut WordDocument) -> Result<(), String>,
    ) -> bool {
        let before = self.document.clone();
        if edit(&mut self.document).is_err() {
            self.document = before;
            return false;
        }
        let place = EditPlace::HeaderFooter(HeaderFooterPlace {
            role,
            variant,
            section: self.document.hf_edit_section,
            cursor: None,
            selection_anchor: None,
        });
        let command = HeaderFooterEditCommand::from_applied(
            before,
            &mut self.document,
            reach,
            EditPlace::Body,
            place,
        );
        if let Some(command) = command {
            self.history.record_applied(Box::new(command));
            return true;
        }
        false
    }

    fn undo(&mut self) -> bool {
        let recording = self.recording();
        let name = self.history.next_undo_name();
        let done = self
            .history
            .undo(&mut CommandContext::new(
                &mut self.document,
                &mut self.selection,
            ))
            .unwrap_or_else(|error| panic!("undo {name:?}: {error}"));
        assert_eq!(self.recording(), recording, "undo leaves the switch alone");
        done
    }

    /// The switch, which the session and the file must agree on.
    fn recording(&self) -> bool {
        let recording = self.document.revision_session().is_some();
        assert_eq!(self.document.saved_change_tracking_enabled(), recording);
        recording
    }

    fn redo(&mut self) -> bool {
        let recording = self.recording();
        let name = self.history.next_redo_name();
        let done = self
            .history
            .redo(&mut CommandContext::new(
                &mut self.document,
                &mut self.selection,
            ))
            .unwrap_or_else(|error| panic!("redo {name:?}: {error}"));
        assert_eq!(self.recording(), recording, "redo leaves the switch alone");
        done
    }

    fn body_paragraph(&self, seed: usize) -> usize {
        let paragraphs: Vec<usize> = (0..self.document.paragraph_count())
            .filter(|index| self.document.is_body_paragraph_surface(*index))
            .collect();
        paragraphs[seed % paragraphs.len()]
    }

    fn edit(&mut self, kind: u8, seed: usize, text: &str) {
        let role = if seed.is_multiple_of(2) {
            HeaderFooterRole::Header
        } else {
            HeaderFooterRole::Footer
        };
        let variant = match seed / 2 % 3 {
            0 => HeaderFooterVariant::Default,
            1 => HeaderFooterVariant::First,
            _ => HeaderFooterVariant::Even,
        };
        let sections = self
            .document
            .document
            .as_ref()
            .map_or(1, |document| document.sections.len().max(1));
        self.document.hf_edit_section = Some(seed / 6 % sections);
        match kind {
            0 | 1 => {
                let paragraph = self.body_paragraph(seed);
                self.body(HeadlessCommand::InsertText {
                    paragraph,
                    offset: 0,
                    text: text.into(),
                });
            }
            // Typing, in a story that may not exist yet.
            2..=4 => {
                self.story(role, variant, EditReach::Parts, |document| {
                    document.ensure_hf_part_for_edit(role, variant)?;
                    if document.hf_edit_needs_body_commands(role, variant, 0..=0) {
                        let caret = SelectionRange::collapsed(TextPosition::new(0, 0));
                        return document
                            .edit_hf_story_as_body(
                                role,
                                variant,
                                caret,
                                StoryTextEdit::Replace(text),
                            )
                            .map(|_| ());
                    }
                    document
                        .edit_hf_paragraph_range(role, variant, 0, 0, 0, text)
                        .map(|_| ())
                });
            }
            5 => {
                self.story(role, variant, EditReach::Parts, |document| {
                    document.split_hf_paragraph_at_display_offset(role, variant, 0, 0, 1)
                });
            }
            6 => {
                self.story(role, variant, EditReach::Parts, |document| {
                    let format = HfRunFormat {
                        bold: Some(seed % 4 < 2),
                        ..HfRunFormat::default()
                    };
                    document.apply_hf_paragraph_run_format(role, variant, 0, &format)
                });
            }
            7 => {
                self.story(role, variant, EditReach::Parts, |document| {
                    document.set_hf_page_number(
                        role,
                        variant,
                        crate::word_document::HeaderFooterAlignment::Center,
                    )
                });
            }
            8 => {
                let paragraph = self.body_paragraph(seed);
                self.body(HeadlessCommand::InsertFootnote {
                    paragraph,
                    offset: 0,
                    text: text.into(),
                });
            }
            9 => {
                // Typing in a note. No caret reaches the separators.
                let notes: Vec<_> = self
                    .document
                    .footnote_infos()
                    .into_iter()
                    .chain(self.document.endnote_infos())
                    .collect();
                let note = (0..self.document.paragraph_count()).find(|index| {
                    self.document
                        .story_position_for_surface(*index)
                        .and_then(|position| position.note_id)
                        .is_some_and(|id| notes.iter().any(|note| note.id == id))
                });
                if let Some(paragraph) = note {
                    self.body(HeadlessCommand::InsertText {
                        paragraph,
                        offset: 0,
                        text: text.into(),
                    });
                }
            }
            10 => {
                let paragraph = self.body_paragraph(seed);
                self.body(HeadlessCommand::AddComment {
                    start_paragraph: paragraph,
                    start_offset: None,
                    end_paragraph: paragraph,
                    end_offset: None,
                    text: text.into(),
                    author: Some("Reviewer".into()),
                    initials: None,
                    date: Some("2026-01-01T00:00:00Z".into()),
                });
            }
            11 => {
                // Typing in a text box.
                let boxed = (0..self.document.paragraph_count())
                    .find(|index| self.document.is_text_box_paragraph_surface(*index));
                if let Some(paragraph) = boxed {
                    self.body(HeadlessCommand::InsertText {
                        paragraph,
                        offset: 0,
                        text: text.into(),
                    });
                }
            }
            12 => {
                self.body(HeadlessCommand::SetHeaderFooterVariants {
                    different_first_page: seed.is_multiple_of(2),
                    different_odd_even_pages: seed.is_multiple_of(3),
                    section: Some(seed % sections),
                });
            }
            13 => {
                self.body(HeadlessCommand::SetHeaderFooterLink {
                    section: seed % sections,
                    role: if seed.is_multiple_of(2) {
                        "header"
                    } else {
                        "footer"
                    }
                    .into(),
                    variant: "default".into(),
                    linked: seed % 4 < 2,
                });
            }
            14 => {
                let paragraph = self.body_paragraph(seed);
                self.body(HeadlessCommand::InsertParagraphBreak {
                    paragraph,
                    offset: 0,
                    count: 1,
                });
            }
            // 記録 is a switch, not an edit, and undo leaves it alone.
            15 => {
                let recording = self.document.revision_session().is_some();
                self.document
                    .set_saved_revision_session((!recording).then(|| RevisionSession {
                        author: Some("Reviewer".into()),
                        date: Some("2026-01-01T00:00:00Z".into()),
                        ..RevisionSession::default()
                    }))
                    .unwrap();
            }
            kind => {
                let command = self.ribbon_command(usize::from(kind) - RIBBON, seed, text);
                self.body(command);
            }
        }
    }

    /// An offset into paragraph `index` on a character boundary.
    fn offset(&self, index: usize, seed: usize) -> usize {
        let paragraph = self.document.paragraph(index).expect("paragraph");
        let text: String = paragraph.runs.iter().map(|run| run.text.as_str()).collect();
        let mut offset = seed % (text.len() + 1);
        while !text.is_char_boundary(offset) {
            offset += 1;
        }
        offset
    }

    /// The other commands of the ribbon, numbered from zero.
    fn ribbon_command(&self, number: usize, seed: usize, text: &str) -> HeadlessCommand {
        let first = self.body_paragraph(seed);
        let last = if seed.is_multiple_of(4) && self.document.is_body_paragraph_surface(first + 1) {
            first + 1
        } else {
            first
        };
        let (mut from, mut to) = (self.offset(first, seed / 7), self.offset(last, seed / 11));
        if first == last && from > to {
            std::mem::swap(&mut from, &mut to);
        }
        let tables = self
            .document
            .document
            .as_ref()
            .and_then(|document| document.body.as_ref())
            .map_or(0, |body| {
                body.elements
                    .iter()
                    .filter(|element| element.as_table().is_some())
                    .count()
            });
        let table = seed % tables.max(1);
        let (row, column) = (seed / 3 % 3, seed / 5 % 3);
        let comment = {
            let mut ids: Vec<&String> = self.document.comments.keys().collect();
            ids.sort();
            ids.get(seed % ids.len().max(1))
                .map_or("0", |id| id.as_str())
        };
        let note = (seed % 4 + 1).to_string();
        let on = seed.is_multiple_of(2);
        let mut command = match number {
            0 => json!({ "type": "replace_range", "text": text }),
            1 => json!({ "type": "replace_range", "text": "" }),
            2 => {
                json!({ "type": "delete_text", "direction": if on { "backward" } else { "forward" } })
            }
            3 => json!({ "type": "apply_bold", "enabled": on }),
            4 => json!({ "type": "set_font_size", "font_size": 8 + seed % 20 }),
            5 => json!({ "type": "set_font_color", "color": "FF0000" }),
            6 => json!({ "type": "clear_formatting" }),
            7 => json!({ "type": "change_case", "mode": if on { "upper" } else { "title" } }),
            8 => {
                json!({ "type": "set_paragraph_alignment", "alignment": if on { "center" } else { "right" } })
            }
            9 => {
                json!({ "type": "set_paragraph_style", "style_id": if on { Some("Heading1") } else { None } })
            }
            10 => json!({ "type": "set_paragraph_indent", "left": 20 + seed % 9 }),
            11 => {
                json!({ "type": "apply_multilevel_list", "preset": "decimalHierarchy", "level": 0 })
            }
            12 => json!({ "type": "set_paragraph_shading", "color": "FFFF00" }),
            13 => {
                json!({ "type": "insert_section_break", "break_type": if on { "next_page" } else { "continuous" } })
            }
            14 => json!({ "type": "insert_endnote", "text": text }),
            15 => json!({ "type": "update_footnote", "footnote_id": note, "text": text }),
            16 => json!({ "type": "delete_footnote", "footnote_id": note }),
            17 => json!({ "type": "convert_footnote_to_endnote", "footnote_id": note }),
            18 => json!({ "type": "insert_table", "rows": 2, "columns": 2 }),
            19 => json!({ "type": "insert_table_row", "row_index": row }),
            20 => json!({ "type": "delete_table_row", "row_index": row }),
            21 => json!({ "type": "insert_table_column", "column_index": column }),
            22 => json!({ "type": "delete_table_column", "column_index": column }),
            23 => {
                json!({ "type": "delete_table_cell", "row": row, "column": column, "direction": "shift_left" })
            }
            24 => json!({ "type": "merge_table_cells", "selected_cells": [
                { "row": row, "column": 0, "column_span": 1 }, { "row": row, "column": 1, "column_span": 1 }] }),
            25 => json!({ "type": "delete_table" }),
            26 => json!({ "type": "sort_paragraphs", "kind": "text", "descending": on }),
            27 => json!({ "type": "convert_text_to_table", "separator": "tab" }),
            28 => json!({ "type": "convert_table_to_text", "separator": "tab" }),
            29 => json!({ "type": "insert_table_of_contents", "outline_min": 1, "outline_max": 3 }),
            30 => json!({ "type": "update_table_of_contents" }),
            31 => json!({ "type": "insert_caption", "label": "Figure", "description": text }),
            32 => json!({ "type": "insert_field", "kind": "page", "cached_text": "1" }),
            33 => {
                json!({ "type": "insert_shape", "shape": "rectangle", "width_px": 40, "height_px": 20, "border_width_px": 1, "text": text })
            }
            34 => json!({ "type": "set_page_margins", "top": 60 + seed % 20 }),
            35 => json!({ "type": "set_page_orientation", "landscape": on }),
            36 => json!({ "type": "set_watermark", "clear": !on, "text": on.then_some("DRAFT") }),
            37 => json!({ "type": "set_document_theme", "theme": theme() }),
            38 => json!({ "type": "set_drop_cap", "kind": on.then_some("drop"), "lines": 3 }),
            39 => json!({ "type": "accept_revisions" }),
            40 => json!({ "type": "reject_revisions" }),
            41 => {
                json!({ "type": "accept_revisions", "start_paragraph": first, "end_paragraph": last })
            }
            42 => {
                json!({ "type": "reject_revisions", "start_paragraph": first, "end_paragraph": last })
            }
            43 => json!({ "type": "delete_comment", "comment_id": comment }),
            44 => json!({ "type": "reply_to_comment", "comment_id": comment, "text": text }),
            45 => json!({ "type": "insert_blank_page" }),
            46 => json!({ "type": "mark_index_entry", "term": text }),
            47 => {
                json!({ "type": "insert_date_time_field", "time": false, "format": "yyyy", "cached_text": "2026" })
            }
            48 => {
                json!({ "type": "split_table_cell", "row": row, "column": column, "rows": 2, "columns": 2 })
            }
            49 => {
                json!({ "type": "insert_after_heading", "heading": "Heading", "text": text, "occurrence": 0 })
            }
            _ => unreachable!(),
        };
        for (name, value) in [
            ("paragraph", first),
            ("offset", from),
            ("after_paragraph", first),
            ("start_paragraph", first),
            ("start_offset", from),
            ("end_paragraph", last),
            ("end_offset", to),
            ("table_order_index", table),
        ] {
            let fields = command.as_object_mut().expect("command");
            if !matches!(number, 39 | 40) {
                fields.entry(name).or_insert(json!(value));
            }
        }
        loop {
            let error = match serde_json::from_value(command.clone()) {
                Ok(command) => return command,
                Err(error) => error.to_string(),
            };
            let unknown = error
                .strip_prefix("unknown field `")
                .and_then(|rest| rest.split('`').next())
                .unwrap_or_else(|| panic!("command {number}: {error}"));
            let removed = command.as_object_mut().expect("command").remove(unknown);
            assert!(removed.is_some(), "command {number}: {error}");
        }
    }
}

/// What the file must hold whatever the history did: every reference a part
/// makes has its relationship and the part it leads to, and a reader sees the
/// text the editor shows.
fn check_file(document: &WordDocument) {
    let bytes = document.export_docx().expect("export");
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).expect("package");
    let mut parts = BTreeMap::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).expect("entry");
        let mut content = Vec::new();
        entry.read_to_end(&mut content).expect("content");
        parts.insert(entry.name().unwrap().into_owned(), content);
    }
    for (name, content) in &parts {
        let Some(file) = name
            .strip_prefix("word/")
            .filter(|file| file.ends_with(".xml") && !file.contains('/'))
        else {
            continue;
        };
        let xml = std::str::from_utf8(content).expect("UTF-8");
        let xml = roxmltree::Document::parse(xml).unwrap_or_else(|error| panic!("{name}: {error}"));
        let relationships = parts
            .get(&format!("word/_rels/{file}.rels"))
            .map_or("<none/>", |rels| std::str::from_utf8(rels).expect("UTF-8"));
        let relationships = roxmltree::Document::parse(relationships).expect("relationships");
        for reference in xml
            .descendants()
            .flat_map(|node| node.attributes())
            .filter(|attribute| {
                attribute.namespace()
                    == Some("http://schemas.openxmlformats.org/officeDocument/2006/relationships")
                    && !attribute.value().is_empty()
            })
        {
            let relationship = relationships
                .descendants()
                .find(|node| node.attribute("Id") == Some(reference.value()))
                .unwrap_or_else(|| {
                    panic!(
                        "{name} refers to {}, which has no relationship",
                        reference.value()
                    )
                });
            if relationship.attribute("TargetMode") != Some("External") {
                let target = relationship.attribute("Target").expect("target");
                let target = target
                    .strip_prefix('/')
                    .map_or_else(|| format!("word/{target}"), str::to_string);
                assert!(
                    parts.contains_key(&target),
                    "{name} refers to {target}, which is not there"
                );
            }
        }
    }
    let saved = futures::executor::block_on(WordDocument::load(&bytes, &Options::default()))
        .expect("reload");
    let (screen, file) = (shown(document), shown(&saved));
    let differing: Vec<_> = screen
        .iter()
        .zip(&file)
        .enumerate()
        .filter(|(_, (screen, file))| screen != file)
        .collect();
    assert!(
        screen.len() == file.len() && differing.is_empty(),
        "the screen and the file differ: {} and {} paragraphs, {differing:?}",
        screen.len(),
        file.len(),
    );
}

/// The model names its elements by their ids in `document.xml`: an id that has
/// come to name another element, or none, sends the next edit elsewhere.
fn check_ids(document: &WordDocument, step: &str) {
    use crate::docx_xml::XmlNodeId;
    fn check(document: &WordDocument, id: Option<XmlNodeId>, name: &str, step: &str) {
        let Some(id) = id else { return };
        let found = document
            .raw_document
            .as_ref()
            .and_then(|raw| raw.element(id))
            .map(|element| element.name.as_str());
        assert_eq!(found, Some(name), "{step}: the model's {name} is {id:?}");
    }
    fn visit(document: &WordDocument, blocks: &[BodyElement], step: &str) {
        for block in blocks {
            if let Some(paragraph) = block.as_paragraph() {
                check(document, paragraph.node_id, "w:p", step);
                for id in paragraph.runs.iter().filter_map(|run| run.node_id) {
                    let raw = document.raw_document.as_ref().expect("document.xml");
                    assert!(raw.element(id).is_some(), "{step}: a run's {id:?} is gone");
                }
            } else if let Some(table) = block.as_table() {
                check(document, table.node_id, "w:tbl", step);
                for row in &table.rows {
                    check(document, row.node_id, "w:tr", step);
                    for cell in &row.cells {
                        check(document, cell.node_id, "w:tc", step);
                        visit(document, &cell.blocks, step);
                    }
                }
            }
        }
    }
    let body = document
        .document
        .as_ref()
        .and_then(|model| model.body.as_ref());
    visit(document, body.map_or(&[], |body| &body.elements), step);
}

/// The text of every paragraph with the kind of change recorded on it.
fn shown(document: &WordDocument) -> Vec<String> {
    (0..document.paragraph_count())
        .map(|index| {
            let mut text = String::new();
            let mut kind = None;
            for run in document
                .paragraph(index)
                .iter()
                .flat_map(|paragraph| &paragraph.runs)
            {
                let now = run
                    .revision
                    .as_ref()
                    .map(|revision| format!("{:?}", revision.kind));
                if (!run.text.is_empty() || run.field.is_some()) && now != kind {
                    text.push_str(&format!("[{}]", now.as_deref().unwrap_or_default()));
                    kind = now;
                }
                // A field shows its cached result, which is not in the text of
                // one read from a file. The result can be in several runs.
                if run.field.is_none() {
                    text.push_str(&run.text);
                } else if !text.ends_with("<field>") {
                    text.push_str("<field>");
                }
            }
            text
        })
        .collect()
}

#[test]
fn every_ribbon_command_is_well_formed() {
    let editor = Editor::contract();
    for number in 0..usize::from(KINDS) - RIBBON {
        for seed in 0..4 {
            editor.ribbon_command(number, seed, "x");
        }
    }
}

/// The number of the first [`Editor::ribbon_command`] among the kinds of step.
const RIBBON: usize = 18;
const KINDS: u8 = 18 + 50;

fn theme() -> serde_json::Value {
    json!({
        "name": "Other", "majorFont": "Arial", "minorFont": "Arial",
        "eastAsiaFont": "MS Gothic", "dark2": "111111", "light2": "EEEEEE",
        "accent1": "123456", "accent2": "234567", "accent3": "345678",
        "accent4": "456789", "accent5": "56789A", "accent6": "6789AB",
    })
}

const FIXTURES: [&str; 6] = [
    "hello.docx",
    "header.docx",
    "footnote.docx",
    "header-footer-sections.docx",
    "two-section-inherited-header.docx",
    "textbox-tall-header-overlap.docx",
];

/// The package with the model it was edited through: they are kept apart, and
/// the next edit starts from the model.
fn package_and_model(document: &WordDocument) -> Parts {
    let mut parts = parts(document);
    parts.insert("(model)".into(), model(document).into_bytes());
    parts
}

/// The document after each number of steps in the undo history.
struct States(Vec<Parts>);

impl States {
    fn of(editor: &Editor) -> Self {
        let depth = editor.history.undo_depth();
        Self(vec![parts(&editor.document); depth + 1])
    }

    fn record(&mut self, editor: &Editor) {
        let depth = editor.history.undo_depth();
        self.0.truncate(depth);
        self.0.push(parts(&editor.document));
    }

    fn check(&self, editor: &Editor, step: &str) {
        let depth = editor.history.undo_depth();
        let now = parts(&editor.document);
        let differing = differing(&now, &self.0[depth]);
        assert!(differing.is_empty(), "{step}: {}", differing.join("\n"));
        check_file(&editor.document);
        check_ids(&editor.document, step);
    }

    fn undo(&self, editor: &mut Editor) -> bool {
        let name = editor.history.next_undo_name().unwrap_or_default();
        if !editor.undo() {
            return false;
        }
        self.check(editor, &format!("undo {name}"));
        true
    }

    fn redo(&mut self, editor: &mut Editor) -> bool {
        let name = editor.history.next_redo_name().unwrap_or_default();
        if !editor.redo() {
            return false;
        }
        self.check(editor, &format!("redo {name}"));
        true
    }
}

/// Makes the edits, undoing and redoing in between, then undoes and redoes all
/// of them, and compares the package with the one the document had there.
fn interleave(fixture: usize, steps: &[(u8, u16, String)]) {
    let mut editor = FIXTURES
        .get(fixture)
        .map_or_else(Editor::contract, |name| Editor::open(name));
    check_file(&editor.document);
    let mut states = States::of(&editor);
    for (kind, seed, text) in steps {
        match kind {
            16 => {
                states.undo(&mut editor);
            }
            17 => {
                states.redo(&mut editor);
            }
            kind => {
                let revision = editor.history.history_revision();
                let could_redo = editor.history.can_redo();
                editor.edit(*kind, usize::from(*seed), text);
                if editor.history.history_revision() == revision {
                    states.check(&editor, "an edit that recorded nothing");
                    assert_eq!(editor.history.can_redo(), could_redo);
                } else {
                    let name = editor.history.next_undo_name().unwrap_or_default();
                    assert!(!editor.history.can_redo(), "{name} ends redo");
                    states.record(&editor);
                    states.check(&editor, name);
                }
            }
        }
    }
    while editor.history.can_redo() {
        states.redo(&mut editor);
    }
    let depth = editor.history.undo_depth();
    for _ in 0..depth {
        assert!(states.undo(&mut editor));
    }
    assert!(!editor.undo());
    for _ in 0..depth {
        assert!(states.redo(&mut editor));
    }
    assert!(!editor.redo());
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, ..ProptestConfig::default() })]

    #[test]
    fn header_and_footer_steps_undo_and_redo_to_each_exact_model(
        fixture in 0..FIXTURES.len(),
        steps in proptest::collection::vec((0u8..8, any::<u16>(), "[a-z]{1,3}"), 1..10),
    ) {
        let mut editor = Editor::open(FIXTURES[fixture]);
        let mut states = vec![package_and_model(&editor.document)];
        for (kind, seed, text) in &steps {
            let revision = editor.history.history_revision();
            editor.edit(*kind, usize::from(*seed), text);
            if editor.history.history_revision() != revision {
                states.push(package_and_model(&editor.document));
            }
        }
        for state in states.iter().rev().skip(1) {
            prop_assert!(editor.undo());
            let now = package_and_model(&editor.document);
            prop_assert_eq!(differing(&now, state), Vec::<String>::new());
        }
        for state in states.iter().skip(1) {
            prop_assert!(editor.redo());
            let now = package_and_model(&editor.document);
            prop_assert_eq!(differing(&now, state), Vec::<String>::new());
        }
    }

    #[test]
    fn interleaved_edits_of_every_story_undo_and_redo_to_each_exact_package(
        fixture in 0..=FIXTURES.len(),
        steps in proptest::collection::vec(
            (
                prop_oneof![3 => 0u8..16, 6 => 18u8..KINDS, 2 => Just(16u8), 2 => Just(17u8)],
                any::<u16>(),
                "[a-zあ-ん]{1,5}",
            ),
            1..18,
        ),
    ) {
        interleave(fixture, &steps);
    }
}

#[test]
fn an_empty_paragraph_with_a_section_break_keeps_it_on_enter() {
    interleave(5, &[(31, 6171, "a".into()), (14, 62232, "a".into())]);
}

#[test]
fn deleting_text_around_a_new_shape_takes_the_text_in_the_shape_along() {
    let steps = [(15, 20973, "a"), (51, 3883, "alpha b"), (19, 60005, "a")];
    interleave(
        2,
        &steps.map(|(kind, seed, text)| (kind, seed, text.into())),
    );
    let steps = [(15, 3233), (51, 34787), (32, 15625), (20, 11171)];
    interleave(2, &steps.map(|(kind, seed)| (kind, seed, "a".into())));
    let steps = [
        (1, 27199, "xyz"),
        (0, 10603, "xyz"),
        (64, 53185, "a"),
        (15, 1013, "a"),
        (51, 1973, "日本"),
        (19, 31424, "日本"),
    ];
    interleave(
        0,
        &steps.map(|(kind, seed, text)| (kind, seed, text.into())),
    );
}

#[test]
fn undoing_a_color_brings_the_empty_run_a_deleted_note_left_back() {
    let steps = [(45, 39969), (50, 52971), (19, 25512), (23, 51259)];
    interleave(2, &steps.map(|(kind, seed)| (kind, seed, "a".into())));
    interleave(2, &[(34, 13788, "a".into()), (21, 23484, "a".into())]);
}

#[test]
fn deleting_a_table_with_a_field_in_it_is_undone() {
    interleave(
        6,
        &[
            (65, 50437, "a".into()),
            (15, 0, "a".into()),
            (38, 64606, "a".into()),
        ],
    );
    interleave(
        6,
        &[
            (50, 50347, "a".into()),
            (15, 0, "a".into()),
            (43, 52023, "a".into()),
        ],
    );
}

#[test]
fn deleting_the_end_of_a_field_result_in_two_formats_leaves_its_start() {
    let steps = [(65, 62732), (23, 54656), (18, 23342)];
    interleave(1, &steps.map(|(kind, seed)| (kind, seed, "日本".into())));
}

#[test]
fn undoing_a_format_finds_the_text_box_after_a_field_again() {
    let steps = [(51, 28174), (65, 61592), (21, 940)];
    interleave(2, &steps.map(|(kind, seed)| (kind, seed, "a".into())));
}

#[test]
fn undoing_a_rejection_gives_the_sections_their_properties_back() {
    let steps = [(15, 0), (31, 52402), (49, 2250), (60, 5531)];
    interleave(4, &steps.map(|(kind, seed)| (kind, seed, "a".into())));
}

#[test]
fn deleting_past_an_index_entry_and_a_paragraph_mark_agrees_with_the_file() {
    let steps = [(64, 43280), (31, 111), (19, 56896)];
    interleave(1, &steps.map(|(kind, seed)| (kind, seed, "alpha b".into())));
}

#[test]
fn deleting_new_text_leaves_the_new_field_before_it() {
    let steps = [(15, 28676), (50, 12311), (18, 45519)];
    interleave(0, &steps.map(|(kind, seed)| (kind, seed, "xyz".into())));
}

#[test]
fn redo_gives_the_revision_ids_the_edit_gave() {
    let steps = [
        (15, 4057),
        (26, 14471),
        (60, 15191),
        (40, 56951),
        (14, 29186),
    ];
    interleave(6, &steps.map(|(kind, seed)| (kind, seed, "a".into())));
}

#[test]
fn undo_takes_the_newest_edit_wherever_it_was_made() {
    let mut editor = Editor::open("header.docx");
    let header = (HeaderFooterRole::Header, HeaderFooterVariant::Default);
    let type_header = |editor: &mut Editor, text: &str| {
        editor.story(header.0, header.1, EditReach::Parts, |document| {
            document
                .edit_hf_paragraph_range(header.0, header.1, 0, 0, 0, text)
                .map(|_| ())
        })
    };
    let has = |editor: &Editor, text: &str| {
        parts(&editor.document)
            .into_iter()
            .any(|(_, content)| String::from_utf8_lossy(&content).contains(text))
    };
    assert!(type_header(&mut editor, "HEAD"));
    assert!(editor.history.next_undo_place().is_some());
    assert!(editor.body(HeadlessCommand::InsertText {
        paragraph: 0,
        offset: 0,
        text: "BODY".into(),
    }));
    assert_eq!(editor.history.next_undo_place(), None);
    assert!(editor.undo());
    assert!(has(&editor, "HEAD") && !has(&editor, "BODY"));
    assert!(editor.redo());
    assert!(has(&editor, "HEAD") && has(&editor, "BODY"));
    assert!(editor.undo() && editor.undo());
    assert!(!has(&editor, "HEAD") && !has(&editor, "BODY"));
    assert!(editor.redo());
    assert!(has(&editor, "HEAD") && !has(&editor, "BODY"));
    // A new edit in the other story ends the redo of the first.
    assert!(type_header(&mut editor, "MORE"));
    assert!(!editor.history.can_redo());
}

#[test]
fn undoing_a_header_edit_leaves_the_recording_switch_alone() {
    let mut editor = Editor::open("header.docx");
    editor.edit(2, 0, "HEAD");
    editor.edit(15, 0, "");
    assert!(editor.recording());
    assert!(editor.undo() && editor.recording());
    assert!(editor.redo() && editor.recording());
}

/// Turning recording on can give a file its settings part. Undoing an edit from
/// before keeps that part, its relationship and its content type.
#[test]
fn undo_keeps_the_settings_part_the_recording_switch_made() {
    let mut editor = Editor {
        document: load("word-windows-section-header-first-inherited-enabled.docx"),
        selection: Some(SelectionRange::collapsed(TextPosition::new(0, 0))),
        history: CommandExecutor::new(),
    };
    editor.document.ensure_roundtrip_xml().unwrap();
    assert!(editor.document.settings_xml_content().is_none());
    editor.edit(2, 0, "HEAD");
    editor.edit(0, 0, "BODY");
    editor.edit(15, 0, "");
    let saved = |editor: &Editor| {
        let bytes = editor.document.export_docx().unwrap();
        futures::executor::block_on(WordDocument::load(&bytes, &Options::default()))
            .unwrap()
            .saved_change_tracking_enabled()
    };
    assert!(saved(&editor));
    while editor.undo() {
        assert!(saved(&editor));
    }
    while editor.redo() {
        assert!(saved(&editor));
    }
}

/// Header and body edits fill the same history, so the oldest falls off
/// wherever it was made.
#[test]
fn header_and_body_edits_share_the_history_limit() {
    let mut editor = Editor::open("header.docx");
    for step in 0..210 {
        editor.edit(if step % 2 == 0 { 0 } else { 2 }, 0, "x");
    }
    assert_eq!(editor.history.undo_depth(), 200);
    let mut undone = 0;
    while editor.undo() {
        undone += 1;
    }
    assert_eq!(undone, 200);
    assert!(!editor.history.can_undo() && editor.history.can_redo());
}

/// A pasted package brings a picture into the header; undo takes the picture
/// back out of the file, and the body edits around it stay.
#[test]
fn a_header_edit_that_replaces_the_package_undoes_with_the_picture_it_brought() {
    let mut editor = Editor::open("header.docx");
    editor.edit(0, 0, "BEFORE");
    let before = parts(&editor.document);
    let replacement = load("header-footer-sections.docx")
        .snapshot_for_replacement()
        .unwrap();
    assert!(editor.story(
        HeaderFooterRole::Header,
        HeaderFooterVariant::Default,
        EditReach::Package,
        |document| {
            document.restore_snapshot(replacement);
            Ok(())
        },
    ));
    let after = parts(&editor.document);
    assert!(!differing(&before, &after).is_empty());
    editor.edit(0, 0, "AFTER");
    let last = parts(&editor.document);
    assert!(editor.undo());
    assert_eq!(
        differing(&parts(&editor.document), &after),
        Vec::<String>::new()
    );
    assert!(editor.undo());
    assert_eq!(
        differing(&parts(&editor.document), &before),
        Vec::<String>::new()
    );
    assert!(editor.redo() && editor.redo());
    assert_eq!(
        differing(&parts(&editor.document), &last),
        Vec::<String>::new()
    );
}

#[test]
fn a_document_command_from_a_header_returns_there() {
    let mut editor = Editor::open("header.docx");
    let place = HeaderFooterPlace {
        role: HeaderFooterRole::Footer,
        variant: HeaderFooterVariant::Default,
        section: Some(0),
        cursor: None,
        selection_anchor: None,
    };
    let command = crate::commands::set_page_number_format::SetPageNumberFormatCommand::new(
        "upperRoman".into(),
        Some(3),
        None,
    );
    editor
        .history
        .execute(
            Box::new(FromHeaderFooterCommand::new(Box::new(command), place)),
            &mut CommandContext::new(&mut editor.document, &mut editor.selection),
        )
        .unwrap();
    assert_eq!(
        editor.history.next_undo_place(),
        Some(EditPlace::HeaderFooter(place))
    );
    assert!(editor.undo());
    assert_eq!(
        editor.history.next_redo_place(),
        Some(EditPlace::HeaderFooter(place))
    );
}

/// Runs `commands` one step each, then undoes and redoes all of them twice.
fn there_and_back(mut editor: Editor, commands: &[serde_json::Value]) {
    let before = editor.history.undo_depth();
    let mut states = States::of(&editor);
    for command in commands {
        let command = serde_json::from_value(command.clone()).expect("a command");
        assert!(editor.body(command));
        states.record(&editor);
    }
    for _ in 0..2 {
        for _ in commands {
            assert!(states.undo(&mut editor));
        }
        while states.redo(&mut editor) {}
        assert_eq!(editor.history.undo_depth(), before + commands.len());
    }
}

#[test]
fn redoing_an_edit_of_the_package_brings_back_the_parts_it_refers_to() {
    there_and_back(
        Editor::open("hello.docx"),
        &[
            json!({ "type": "insert_footnote", "paragraph": 0, "offset": 2, "text": "note" }),
            json!({ "type": "set_header_footer_variants", "different_first_page": true, "different_odd_even_pages": true }),
            json!({ "type": "set_document_theme", "theme": theme() }),
        ],
    );
}

#[test]
fn tracked_formatting_undoes_after_an_earlier_step_is_redone() {
    let mut editor = Editor::contract();
    editor.edit(15, 0, "");
    let paragraph = editor.body_paragraph(1);
    there_and_back(
        editor,
        &[
            json!({ "type": "insert_paragraph_break", "paragraph": paragraph, "offset": 3 }),
            json!({ "type": "apply_bold", "enabled": true, "start_paragraph": paragraph + 2,
                "end_paragraph": paragraph + 2, "start_offset": 0, "end_offset": 4 }),
        ],
    );
}

#[test]
fn undoing_a_page_orientation_leaves_the_page_as_it_was_written() {
    there_and_back(
        Editor::open("hello.docx"),
        &[json!({ "type": "set_page_orientation", "landscape": false })],
    );
}

#[test]
fn undoing_a_format_leaves_the_bookmarks_between_the_runs_in_place() {
    let mut editor = Editor::open("footnote.docx");
    let paragraph = editor.body_paragraph(0);
    for (kind, seed, text) in [(65, 42730, "a"), (34, 41244, "xyz"), (47, 14723, "b")] {
        editor.edit(kind, seed, text);
    }
    let length = editor.document.paragraph_text_len_at(paragraph).unwrap();
    there_and_back(
        editor,
        &[
            json!({ "type": "clear_formatting", "start_paragraph": paragraph,
            "end_paragraph": paragraph, "start_offset": 0, "end_offset": length }),
        ],
    );
}

#[test]
fn accepting_a_deletion_takes_the_text_box_in_it() {
    let mut editor = Editor::contract();
    let paragraph = editor.body_paragraph(1);
    let length = editor.document.paragraph_text_len_at(paragraph).unwrap();
    let run = |editor: &mut Editor, command: serde_json::Value| {
        assert!(
            editor.body(serde_json::from_value(command.clone()).unwrap()),
            "{command}"
        );
    };
    run(
        &mut editor,
        json!({ "type": "insert_shape", "paragraph": paragraph, "offset": 2, "shape": "rectangle",
            "width_px": 40, "height_px": 20, "border_width_px": 1, "text": "inside" }),
    );
    editor.edit(15, 0, "");
    run(
        &mut editor,
        json!({ "type": "replace_range", "start_paragraph": paragraph, "start_offset": 0,
            "end_paragraph": paragraph, "end_offset": length, "text": "" }),
    );
    run(&mut editor, json!({ "type": "accept_revisions" }));
    check_file(&editor.document);
    assert!(!shown(&editor.document).iter().any(|text| text == "inside"));
}

/// Its first undo fails after changing the document, and having put `other` in
/// its place midway if there is one.
struct FailsToUndo {
    failed: bool,
    other: Option<WordDocumentSnapshot>,
}

impl super::super::Command for FailsToUndo {
    fn name(&self) -> &'static str {
        "fails_to_undo"
    }

    fn apply(&mut self, _: &mut CommandContext<'_>) -> super::super::CommandResult<()> {
        Ok(())
    }

    fn undo(&mut self, ctx: &mut CommandContext<'_>) -> super::super::CommandResult<()> {
        if std::mem::replace(&mut self.failed, true) {
            return Ok(());
        }
        *ctx.selection = None;
        ctx.document.set_page_orientation(true).unwrap();
        ctx.document.mark_inserted_paragraph_break(0).unwrap();
        if let Some(other) = self.other.clone() {
            ctx.document.restore_snapshot(other);
            ctx.document.mark_inserted_paragraph_break(1).unwrap();
        }
        Err(super::super::CommandError::Custom("no".into()))
    }
}

#[test]
fn a_step_that_fails_leaves_the_document_and_the_history_as_they_were() {
    for replaces_the_document in [false, true] {
        let mut editor = Editor::contract();
        editor.edit(15, 0, "");
        let other = editor.document.snapshot_including_package();
        editor.edit(47, 14723, "b");
        let selection = editor.selection;
        let before = parts(&editor.document);
        let texts = shown(&editor.document);
        let depth = editor.history.undo_depth();
        let mut ctx = CommandContext::new(&mut editor.document, &mut editor.selection);
        let command = FailsToUndo {
            failed: false,
            other: other.filter(|_| replaces_the_document),
        };
        editor.history.execute(Box::new(command), &mut ctx).unwrap();
        assert!(editor.history.undo(&mut ctx).is_err());
        assert_eq!(editor.history.undo_depth(), depth + 1);
        assert!(!editor.history.can_redo());
        assert_eq!(editor.selection, selection);
        assert_eq!(differing(&parts(&editor.document), &before), [""; 0]);
        assert_eq!(shown(&editor.document), texts);
        check_file(&editor.document);
        check_ids(&editor.document, "a failed undo");

        // The steps before it still fit the document.
        while editor.undo() {
            check_file(&editor.document);
        }
    }
}

#[test]
fn redoing_the_first_page_setting_stays_in_the_section_it_was_made_in() {
    let mut editor = Editor::contract();
    let paragraph = editor.body_paragraph(1);
    assert!(editor.body(
        serde_json::from_value(
            json!({ "type": "insert_section_break", "break_type": "next_page",
            "paragraph": paragraph, "offset": 3 })
        )
        .unwrap()
    ));
    let depth = editor.history.undo_depth();
    assert!(editor.body(
        serde_json::from_value(json!({ "type": "set_header_footer_variants",
            "different_first_page": true, "different_odd_even_pages": false }))
        .unwrap()
    ));
    assert_eq!(editor.history.undo_depth(), depth + 1);
    let after = parts(&editor.document);
    assert!(editor.undo());
    // A visit to the first section's header since.
    editor.document.hf_edit_section = Some(0);
    assert!(editor.redo());
    assert_eq!(differing(&parts(&editor.document), &after), [""; 0]);
}

#[test]
fn an_index_entry_in_a_table_of_contents_goes_with_the_text_around_it() {
    let steps = [(47, 24240, "a"), (64, 51394, "あ"), (18, 54444, "a")];
    interleave(
        0,
        &steps.map(|(kind, seed, text)| (kind, seed, text.into())),
    );
}

#[test]
fn the_caret_stays_by_its_text_when_a_header_changes_around_it() {
    let line = |left: &str, right: Option<&str>| HeaderLine {
        left: Some(left.into()),
        right: right.map(Into::into),
        ..HeaderLine::default()
    };
    let at = |line_index, segment, offset| HfEditCursor {
        page_index: 3,
        line_index,
        segment,
        offset,
    };
    use HfSegment::{Left, Right};
    let before = [line("ab変更cd", Some("右端")), line("next", None)];
    // The text goes and its line stays.
    let shorter = [line("abcd", Some("右端")), line("next", None)];
    assert_eq!(at(0, Left, 1).carried(&before, &shorter), at(0, Left, 1));
    assert_eq!(at(0, Left, 5).carried(&before, &shorter), at(0, Left, 2));
    assert_eq!(at(0, Left, 9).carried(&before, &shorter), at(0, Left, 3));
    assert_eq!(at(0, Right, 3).carried(&before, &shorter), at(0, Right, 3));
    assert_eq!(at(1, Left, 2).carried(&before, &shorter), at(1, Left, 2));
    // The paragraph is joined with the one before it.
    let first = [line("ab", None), line("next", None)];
    let joined = [line("abnext", None)];
    assert_eq!(at(1, Left, 2).carried(&first, &joined), at(0, Left, 4));
    assert_eq!(at(1, Left, 2).carried(&first, &[]), at(0, Left, 0));
}
