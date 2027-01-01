//! Edits a note's paragraph on its own XML, as a body paragraph is edited on
//! `document.xml`.
//!
//! A notes part is parsed when an edit starts, not kept as a tree, so the
//! runs of a note name no elements of their own. Written from the runs alone,
//! everything the model leaves out of them went: a field's code, a bookmark,
//! a run's attributes. [`WordDocument::begin_run_edit`] names the elements
//! first, so that the writer changes the ones the edit changed.

use super::recorded_insertions::add_code_runs;
use super::{NoteKind, NoteRunBatch, ParagraphSurface, WordDocument};
use crate::commands::text_edit::ZeroWidthRuns;
use crate::document::{Paragraph, Run};
use crate::docx_xml::{
    attach_paragraph_xml_ids, is_ruby_run, DocxXmlDocument, XmlElement, XmlNode, XmlNodeId,
};

/// The note paragraph being edited: while this is set, its runs name the
/// elements of `raw`, and no other tree's.
#[derive(Clone, Debug)]
pub(super) struct OpenNote {
    pub(super) index: usize,
    pub(super) part: String,
    pub(super) raw: DocxXmlDocument,
    pub(super) paragraph: XmlNodeId,
}

/// What a command has done to the notes so far.
#[derive(Clone, Debug, Default)]
pub(super) struct NoteHistory {
    /// The parts it replaced, as they were.
    replaced: Vec<(String, String)>,
    /// Whether it edited a note at all: undoing an edit that changed nothing
    /// writes the note too.
    edited: bool,
}

/// A notes part as it was before a command wrote it, as the bytes that differ.
#[derive(Debug)]
pub(crate) struct NotePartEdit {
    path: String,
    at: usize,
    old: String,
    new: String,
}

impl NotePartEdit {
    fn between(path: String, old: &str, new: &str) -> Option<Self> {
        if old == new {
            return None;
        }
        let (a, b) = (old.as_bytes(), new.as_bytes());
        let shorter = a.len().min(b.len());
        let mut at = (0..shorter).find(|&i| a[i] != b[i]).unwrap_or(shorter);
        while !old.is_char_boundary(at) || !new.is_char_boundary(at) {
            at -= 1;
        }
        let mut tail = (0..shorter - at)
            .find(|&i| a[a.len() - 1 - i] != b[b.len() - 1 - i])
            .unwrap_or(shorter - at);
        while !old.is_char_boundary(old.len() - tail) || !new.is_char_boundary(new.len() - tail) {
            tail -= 1;
        }
        Some(Self {
            path,
            at,
            old: old[at..old.len() - tail].to_string(),
            new: new[at..new.len() - tail].to_string(),
        })
    }

    /// `content`, which the command left, as it was before.
    fn reverted(&self, content: &str) -> Option<String> {
        let rest = content.get(self.at..)?.strip_prefix(self.new.as_str())?;
        Some([&content[..self.at], &self.old, rest].concat())
    }
}

impl WordDocument {
    /// The runs of paragraph `index` a text edit must not take for empty
    /// ones, before the edit changes them. In a note the runs name their
    /// elements from here until the paragraph is synchronized.
    pub(crate) fn begin_run_edit(&mut self, index: usize) -> ZeroWidthRuns {
        if self
            .open_note
            .as_ref()
            .is_none_or(|open| open.index != index)
        {
            self.close_note_edit();
            if let Some((part, raw, paragraph)) = self.note_paragraph_xml(index) {
                self.note_edited();
                self.open_note_edit(index, part, raw, paragraph);
            }
        }
        self.zero_width_runs(index)
    }

    /// Whether `id` is a `w:fldSimple`, in the note being edited or in the
    /// main document part.
    pub(crate) fn is_simple_field(&self, id: XmlNodeId) -> bool {
        let raw = match &self.open_note {
            Some(open) => Some(&open.raw),
            None => self.raw_document.as_ref(),
        };
        (raw.and_then(|raw| raw.element(id))).is_some_and(|it| it.name == "w:fldSimple")
    }

    /// [`Self::begin_run_edit`] for a command that formats one paragraph
    /// after the other. `pending` is the notes part as its earlier ones left
    /// it. A note of plain text stays with it: it can be written from the
    /// model, and several with one parse.
    pub(crate) fn begin_run_format(
        &mut self,
        index: usize,
        pending: &mut Option<NoteRunBatch>,
    ) -> ZeroWidthRuns {
        self.close_note_edit();
        let Some(ParagraphSurface::Note { kind, .. }) = self.paragraph_surfaces.get(index) else {
            return self.zero_width_runs(index);
        };
        let kind: NoteKind = *kind;
        self.note_edited();
        if pending.as_ref().is_some_and(|batch| batch.kind != kind) {
            self.flush_note_run_batch(pending.take());
        }
        let batch = pending.take().or_else(|| {
            let (part, raw) = self.parse_notes_part(kind)?;
            Some(NoteRunBatch {
                kind,
                part,
                raw,
                changed: false,
            })
        });
        let Some(mut batch) = batch else {
            return self.zero_width_runs(index);
        };
        let Some(paragraph) = self.note_paragraph_xml_id(index, &batch.raw) else {
            *pending = Some(batch);
            return self.zero_width_runs(index);
        };
        let plain = self
            .paragraph(index)
            .is_some_and(|paragraph| paragraph.runs.iter().all(Self::can_defer_note_run_write))
            && batch
                .raw
                .element(paragraph)
                .is_some_and(Self::is_plain_note_paragraph);
        if plain {
            *pending = Some(batch);
            return self.zero_width_runs(index);
        }
        if batch.changed {
            if let Ok(xml) = self.serialize_story_part(&batch.raw) {
                self.upsert_xml_part_content(&batch.part, xml);
            }
            batch.raw.rebuild_index();
        }
        self.open_note_edit(index, batch.part, batch.raw, paragraph);
        self.zero_width_runs(index)
    }

    fn note_edited(&mut self) {
        if let Some(history) = self.note_history.as_mut() {
            history.edited = true;
        }
    }

    /// Whether the model holds all there is to `paragraph`: text runs with
    /// nothing on them but formatting.
    fn is_plain_note_paragraph(paragraph: &XmlElement) -> bool {
        paragraph.children.iter().all(|child| match child {
            XmlNode::Element(element) => {
                element.name == "w:pPr"
                    || element.attributes.is_empty() && Self::is_plain_note_run_element(child)
            }
            // What sets the elements of a hand-written part apart.
            XmlNode::Text(text) => text.trim().is_empty(),
            _ => false,
        })
    }

    /// The runs of paragraph `index` to put back on undo: what a note's runs
    /// name lasts only as long as the edit.
    pub(crate) fn runs_for_undo(&self, index: usize) -> Option<Vec<Run>> {
        let mut runs = self.paragraph(index)?.runs.clone();
        if self
            .open_note
            .as_ref()
            .is_some_and(|open| open.index == index)
        {
            Self::clear_run_bindings(&mut runs);
        }
        Some(runs)
    }

    fn open_note_edit(
        &mut self,
        index: usize,
        part: String,
        raw: DocxXmlDocument,
        paragraph: XmlNodeId,
    ) {
        let (Some(element), Some(model)) = (raw.element(paragraph), self.paragraph(index)) else {
            return;
        };
        let mut bound = Paragraph::clone(model);
        attach_paragraph_xml_ids(&mut bound, element, &raw);
        if !names_its_elements(&bound.runs, element) {
            return;
        }
        if let Some(model) = self.paragraph_mut(index) {
            // The paragraph itself has no id in the main document part.
            model.runs = bound.runs;
        }
        self.open_note = Some(Box::new(OpenNote {
            index,
            part,
            raw,
            paragraph,
        }));
    }

    /// Ends an edit that was not written.
    pub(crate) fn close_note_edit(&mut self) {
        if let Some(open) = self.open_note.take() {
            self.clear_note_run_bindings(open.index);
        }
    }

    /// Writes the open note's paragraph into its part.
    pub(super) fn write_open_note(
        &mut self,
        mut open: Box<OpenNote>,
        drawings: super::DrawingsToUpdate,
        mark: &mut Option<usize>,
    ) -> Result<(), String> {
        let index = open.index;
        self.write_note_runs(&mut open.raw, index, open.paragraph, drawings)?;
        if mark
            .is_some_and(|index| self.try_sync_note_mark_in(&mut open.raw, open.paragraph, index))
        {
            *mark = None;
        }
        let xml = self.serialize_story_part(&open.raw)?;
        self.upsert_xml_part_content(&open.part, xml);
        Ok(())
    }

    /// Writes the runs of surface `index`, which name elements of `raw`, into
    /// `element`, its paragraph there.
    pub(super) fn write_note_runs(
        &mut self,
        raw: &mut DocxXmlDocument,
        index: usize,
        element: XmlNodeId,
        drawings: super::DrawingsToUpdate,
    ) -> Result<(), String> {
        let mut runs = self
            .paragraph_mut(index)
            .map(|paragraph| std::mem::take(&mut paragraph.runs))
            .ok_or("note paragraph is missing")?;
        // The run of a result that is emptied goes: it names no element once
        // the note is written, and the next edit wrote it as a field.
        runs.retain(|run| {
            let is_emptied = run.field.is_some()
                && run.saved_result().is_empty()
                && run.text.is_empty()
                && (run.node_id.and_then(|id| raw.element(id)))
                    .is_some_and(|element| run_length(element) > 0);
            !is_emptied
        });
        let open_at_start = Self::fields_open_for_pieces(raw, element, &runs);
        let old_children = raw
            .element_mut(element)
            .map(|paragraph| std::mem::take(&mut paragraph.children))
            .unwrap_or_default();
        let children =
            Self::build_bound_note_children(raw, old_children, &mut runs, drawings, &open_at_start);
        if let Some(paragraph) = raw.element_mut(element) {
            paragraph.children = children;
        }
        if let Some(paragraph) = raw.element(element) {
            add_code_runs(&mut runs, paragraph);
        }
        // A run written as `<w:r/>` is none to the next edit, which pairs the
        // model with the elements in order.
        let mut elements = Vec::new();
        if let Some(paragraph) = raw.element(element) {
            collect_runs(paragraph, &mut elements);
        }
        let written =
            |id| !(elements.iter()).any(|element| element.id == id && element.children.is_empty());
        let has_content = |run: &Run| {
            run.node_id.is_some_and(written)
                || !run.text.is_empty()
                || run.image.is_some()
                || run.text_box.is_some()
                || run.math.is_some()
                || run.field.is_some() && run.node_id.is_none()
        };
        // The one run of an emptied paragraph gives its line a height.
        if runs.iter().any(has_content) {
            runs.retain(has_content);
        }
        if let Some(paragraph) = self.paragraph_mut(index) {
            paragraph.runs = runs;
        }
        self.clear_note_run_bindings(index);
        Ok(())
    }

    /// Starts keeping what a command replaces in the notes parts.
    pub(crate) fn begin_note_history(&mut self) {
        self.note_history = Some(NoteHistory::default());
    }

    /// Ends the command and gives what it changed there, if it edited any.
    pub(crate) fn take_note_history(&mut self) -> Option<Vec<NotePartEdit>> {
        self.close_note_edit();
        let history = self
            .note_history
            .take()
            .filter(|history| history.edited || !history.replaced.is_empty())?;
        let edits = history
            .replaced
            .into_iter()
            .filter_map(|(path, old)| {
                let new = self.parts.get(&path)?;
                NotePartEdit::between(path, &old, &new.content)
            })
            .collect();
        Some(edits)
    }

    /// The notes parts as they were before the command that made `edits`,
    /// while they are as it left them.
    pub(crate) fn note_parts_before(&self, edits: &[NotePartEdit]) -> Vec<(String, String)> {
        [NoteKind::Footnote, NoteKind::Endnote]
            .iter()
            .filter_map(|&kind| {
                let path = self.resolve_existing_notes_part_path(kind).ok()?;
                let content = &self.parts.get(&path)?.content;
                let content = match edits.iter().find(|edit| edit.path == path) {
                    Some(edit) => edit.reverted(content)?,
                    None => content.to_string(),
                };
                Some((path, content))
            })
            .collect()
    }

    /// Puts notes parts back. Undoing a command writes its paragraphs from
    /// the model, which does not hold all that was in the part.
    pub(crate) fn restore_note_parts(&mut self, parts: Vec<(String, String)>) {
        for (path, content) in parts {
            if self
                .parts
                .get(&path)
                .is_some_and(|part| part.content != content)
            {
                self.upsert_xml_part_content(&path, content);
            }
        }
    }

    /// Notes that `path` is about to be written.
    pub(super) fn keep_note_part(&mut self, path: &str) {
        if self
            .open_note
            .as_ref()
            .is_some_and(|open| open.part == path)
        {
            self.close_note_edit();
        }
        let is_kept = self
            .note_history
            .as_ref()
            .is_none_or(|history| history.replaced.iter().any(|(kept, _)| kept == path));
        let is_notes = [NoteKind::Footnote, NoteKind::Endnote].iter().any(|&kind| {
            self.resolve_existing_notes_part_path(kind)
                .is_ok_and(|part| part == path)
        });
        if is_kept || !is_notes {
            return;
        }
        if let Some(content) = self.read_xml_part_content(path) {
            if let Some(history) = self.note_history.as_mut() {
                history.replaced.push((path.to_string(), content));
            }
        }
    }
}

/// Whether every run of the paragraph is where its element has it. The model
/// pairs with the elements in order, so an edit that left the two with
/// another number of runs moved every later one onto its neighbour.
fn names_its_elements(runs: &[Run], paragraph: &XmlElement) -> bool {
    let mut elements = Vec::new();
    collect_runs(paragraph, &mut elements);
    let mut unnamed = elements.iter().copied();
    let mut index = 0;
    while index < runs.len() {
        let run = &runs[index];
        index += 1;
        let Some(id) = run.node_id else {
            continue;
        };
        let Some(element) = unnamed.by_ref().find(|element| element.id == id) else {
            return false;
        };
        let mut length = run.saved_result().chars().count();
        // The pieces of a run cut at its line breaks follow it unnamed.
        while let Some(piece) = runs
            .get(index)
            .filter(|run| run.node_id.is_none() && run.field.is_none() && run.math.is_none())
        {
            length += piece.text.chars().count();
            index += 1;
        }
        let is_whole = length == run_length(element)
            // Its text is not the model's: a nested field's in an
            // instruction, a guide's.
            || length == 0;
        if !is_whole {
            return false;
        }
    }
    unnamed.all(|element| run_length(element) == 0 || element.children.is_empty())
}

fn collect_runs<'a>(element: &'a XmlElement, out: &mut Vec<&'a XmlElement>) {
    for child in &element.children {
        let XmlNode::Element(child) = child else {
            continue;
        };
        if child.name == "w:r" && !is_ruby_run(child) {
            out.push(child);
        } else if child.name != "w:pPr" {
            collect_runs(child, out);
        }
    }
}

/// The characters of text the model has for a run element.
fn run_length(run: &XmlElement) -> usize {
    run.children
        .iter()
        .filter_map(|child| match child {
            XmlNode::Element(child) => Some(child),
            _ => None,
        })
        .map(|child| match child.name.as_str() {
            "w:t" | "w:delText" => child
                .children
                .iter()
                .map(|node| match node {
                    XmlNode::Text(text) | XmlNode::CData(text) => text.chars().count(),
                    _ => 0,
                })
                .sum(),
            "w:tab" | "w:ptab" | "w:br" | "w:cr" | "w:softHyphen" | "w:noBreakHyphen" | "w:sym" => {
                1
            }
            _ => 0,
        })
        .sum()
}
