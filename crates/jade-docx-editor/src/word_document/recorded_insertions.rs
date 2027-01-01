//! Fields and generated paragraphs as tracked insertions.
//!
//! Word records a cross-reference, a caption or a table put in while changes
//! are tracked as it does typed text: every run in a `w:ins`, the field
//! characters and the code among them, and each new paragraph's mark. A
//! `w:ins` cannot hold a `w:fldSimple` or a `w:hyperlink`: a simple field is
//! written as a complex one, and a link has the insertion inside it.

use super::review_tools::child;
use super::{TextPosition, WordDocument, XmlAttribute};
use crate::document::{RevisionKind, RevisionMark, Run};
use crate::docx_xml::{attach_paragraph_xml_ids, DocxXmlDocument, XmlElement, XmlNode, XmlNodeId};

impl WordDocument {
    /// The mark of an insertion made now, while changes are recorded.
    pub(super) fn recorded_insertion(&mut self) -> Option<RevisionMark> {
        let session = self.recording_revision_session()?;
        Some(RevisionMark {
            kind: RevisionKind::Inserted,
            id: Some(self.allocate_revision_id().to_string()),
            author: session.author,
            date: session.date,
            date_utc: session.date_utc,
            insertion: None,
        })
    }

    /// Makes a `w:fldSimple` that the model offset `at` is inside of a
    /// complex field, for a field or a note to be put in there. It can hold
    /// neither: the text after `at` was outside of the field from then on,
    /// and with the change recorded, no decision put the two together again.
    pub(super) fn open_simple_field_at(&mut self, at: TextPosition) -> Option<()> {
        while let Some(field) = self.simple_field_around(at) {
            let raw = self.raw_document.as_mut()?;
            let (parent, position) = raw.parent_with_child_position(field)?;
            let parent = parent.id;
            let XmlNode::Element(field) = raw.element_mut(parent)?.children.remove(position) else {
                return None;
            };
            let runs = complex_field(raw, field);
            raw.element_mut(parent)?
                .children
                .splice(position..position, runs);
            raw.rebuild_index_for_subtree(parent);
            self.name_code_runs(at.paragraph);
        }
        Some(())
    }

    /// The `w:fldSimple` with text of its result on both sides of `at`.
    fn simple_field_around(&self, at: TextPosition) -> Option<XmlNodeId> {
        let raw = self.raw_document.as_ref()?;
        let paragraph = self.paragraph(at.paragraph)?;
        let mut end = 0;
        let (mut before, mut after) = (None, None);
        for run in paragraph.runs.iter().filter(|run| !run.text.is_empty()) {
            let start = end;
            end += run.text.len();
            if start < at.offset {
                before = Some(run);
            }
            if end > at.offset {
                after = Some(run);
                break;
            }
        }
        let fields = |run: Option<&Run>| -> Vec<XmlNodeId> {
            std::iter::successors(run.and_then(|run| run.node_id), |id| raw.parent_id(*id))
                .take_while(|id| Some(*id) != paragraph.node_id)
                .filter(|id| raw.element(*id).is_some_and(|e| e.name == "w:fldSimple"))
                .collect()
        };
        let after = fields(after);
        fields(before).into_iter().find(|id| after.contains(id))
    }

    /// Writes a paragraph a field was put in. A recorded one is a complex
    /// field, whose code the paragraph then has runs for, as when it is read:
    /// the next edit takes the elements no run names out of the file.
    pub(super) fn sync_inserted_field(&mut self, index: usize) {
        self.sync_paragraph_text_preserving_drawings(index);
        self.name_code_runs(index);
    }

    /// Names the elements of a new paragraph in its runs.
    pub(super) fn name_runs(&mut self, index: usize) {
        let Some(mut paragraph) = self.paragraph(index).cloned() else {
            return;
        };
        let Some(raw) = self.raw_document.as_ref() else {
            return;
        };
        let Some(element) = paragraph.node_id.and_then(|id| raw.element(id)) else {
            return;
        };
        attach_paragraph_xml_ids(&mut paragraph, element, raw);
        if let Some(model) = self.paragraph_mut(index) {
            *model = paragraph;
        }
    }

    /// Gives the field characters and codes in a paragraph runs that name them.
    pub(crate) fn name_code_runs(&mut self, index: usize) {
        if self.is_note_paragraph_surface(index) {
            return;
        }
        let Some(mut runs) = self
            .paragraph(index)
            .map(|paragraph| paragraph.runs.clone())
        else {
            return;
        };
        let element = self
            .paragraph(index)
            .and_then(|paragraph| paragraph.node_id)
            .and_then(|id| self.raw_document.as_ref()?.element(id));
        let Some(element) = element else {
            return;
        };
        add_code_runs(&mut runs, element);
        if let Some(paragraph) = self.paragraph_mut(index) {
            paragraph.runs = runs;
        }
    }

    /// Records the `count` body paragraphs from `first` as inserted, while
    /// changes are recorded.
    pub(super) fn record_inserted_blocks(
        &mut self,
        first: usize,
        count: usize,
    ) -> Result<(), String> {
        let Some(mark) = self.recorded_insertion() else {
            return Ok(());
        };
        self.mark_inserted_blocks(first, count, &mark)?;
        // As Enter at the end of a paragraph does it: with none after the
        // last new one to join, the mark before the first is the new one. One
        // that ends a section stays where it is: the section goes with it.
        // The content of a control that takes no new paragraphs stays as it
        // is, its marks too.
        let last = self
            .bookmark_surface_index(first + count - 1)
            .ok_or("the inserted paragraphs are unavailable")?;
        let before = first
            .checked_sub(1)
            .filter(|&element| self.control_refusing_blocks(element).is_none())
            .and_then(|element| self.bookmark_last_surface_index(element))
            .filter(|&before| {
                let ends_a_section = (self.paragraph(before))
                    .and_then(|paragraph| paragraph.properties.as_ref())
                    .is_some_and(|properties| properties.section.is_some());
                !ends_a_section
                    && !self.joins_next_paragraph(last)
                    && self.joins_next_paragraph(before)
            });
        if let Some(before) = before {
            let recorded = self
                .paragraph(before)
                .and_then(|paragraph| paragraph.properties.as_ref())
                .and_then(|properties| properties.mark_revision.clone());
            let takes_the_end =
                !matches!(&recorded, Some(mark) if mark.kind != RevisionKind::Inserted);
            match recorded {
                None => {
                    self.set_paragraph_mark_insertion(last, None)?;
                    self.set_paragraph_mark_insertion(before, Some(&mark))?;
                }
                // The mark that was there is now the last one.
                Some(recorded) if recorded.kind == RevisionKind::Inserted => {
                    self.set_paragraph_mark_insertion(last, Some(&recorded))?;
                    self.set_paragraph_mark_insertion(before, Some(&mark))?;
                }
                Some(_) => self.set_paragraph_mark_insertion(last, None)?,
            }
            if takes_the_end {
                self.record_formats_of(last, before, &mark);
            }
        }
        Ok(())
    }

    /// Runs `insert` and records the paragraphs it puts in the body at
    /// `first`.
    pub(super) fn recording_new_blocks<T>(
        &mut self,
        first: usize,
        insert: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let before = self.body_element_count();
        let result = insert(self)?;
        self.record_inserted_blocks(first, self.body_element_count() - before)?;
        Ok(result)
    }

    pub(super) fn record_inserted_caption(&mut self, caption: usize) -> Result<(), String> {
        let element = self
            .top_level_body_index(caption)
            .ok_or("the caption is unavailable")?;
        self.record_inserted_blocks(element, 1)
    }

    /// Puts everything in the `count` body paragraphs from `first`, and
    /// their marks, into the insertion `mark`.
    pub(super) fn mark_inserted_blocks(
        &mut self,
        first: usize,
        count: usize,
        mark: &RevisionMark,
    ) -> Result<(), String> {
        for element in first..first + count {
            let index = self
                .bookmark_surface_index(element)
                .ok_or("the inserted paragraphs are unavailable")?;
            let mut paragraph = self
                .paragraph(index)
                .cloned()
                .ok_or("the inserted paragraphs are unavailable")?;
            let id = paragraph
                .node_id
                .ok_or("the inserted paragraph has no XML")?;
            let raw = self
                .raw_document
                .as_mut()
                .ok_or("the document XML is unavailable")?;
            let children = raw
                .element_mut(id)
                .map(|element| std::mem::take(&mut element.children))
                .ok_or("the inserted paragraph has no XML")?;
            let children = insert_runs(raw, children, mark);
            if let Some(element) = raw.element_mut(id) {
                element.children = children;
            }
            raw.rebuild_index_for_subtree(id);
            for run in &mut paragraph.runs {
                run.revision = Some(mark.clone());
            }
            if let Some(element) = raw.element(id) {
                add_code_runs(&mut paragraph.runs, element);
                attach_paragraph_xml_ids(&mut paragraph, element, raw);
            }
            if let Some(model) = self.paragraph_mut(index) {
                *model = paragraph;
            }
            self.set_paragraph_mark_insertion(index, Some(mark))?;
        }
        Ok(())
    }

    /// Records on paragraph `index` that it had the format of paragraph
    /// `from`. Without the paragraphs between, the text of `from` ends at the
    /// mark of `index`, and takes the format there.
    fn record_formats_of(&mut self, index: usize, from: usize, mark: &RevisionMark) {
        let formats = |index: usize| {
            let id = self.paragraph(index)?.node_id?;
            let raw = self.raw_document.as_ref()?;
            let properties = child(raw.element(id)?, "pPr").cloned();
            Some((id, properties))
        };
        if let (Some((id, _)), Some((_, format))) = (formats(index), formats(from)) {
            self.track_paragraph_format_changes(
                vec![(id, format)],
                mark.author.as_deref(),
                mark.date.as_deref(),
            );
        }
    }

    fn set_paragraph_mark_insertion(
        &mut self,
        index: usize,
        mark: Option<&RevisionMark>,
    ) -> Result<(), String> {
        self.edit_paragraph_xml(index, |raw, paragraph| {
            if let Some(properties) = mark_properties(raw, paragraph) {
                if let Some(element) = raw.element_mut(properties) {
                    element
                        .children
                        .retain(|node| !matches!(node, XmlNode::Element(e) if e.name == "w:ins"));
                }
                raw.rebuild_index_for_subtree(properties);
            }
            let Some(mark) = mark else {
                return Ok(());
            };
            let mark = Self::revision_element(raw, mark, Vec::new());
            Self::append_paragraph_mark_revisions_xml(raw, paragraph, &[mark])
        })?;
        self.refresh_paragraph_mark_revision(index);
        Ok(())
    }
}

/// Gives `runs` the empty ones that stand for the field characters and code
/// of `paragraph` they do not name yet, as the parser reads them.
pub(super) fn add_code_runs(runs: &mut Vec<Run>, paragraph: &XmlElement) {
    add_code_runs_of(runs, &paragraph.children);
}

pub(super) fn add_code_runs_of(runs: &mut Vec<Run>, content: &[XmlNode]) {
    fn visit(
        content: &[XmlNode],
        insertion: Option<&RevisionMark>,
        runs: &mut Vec<Run>,
        at: &mut usize,
    ) {
        for node in content {
            let XmlNode::Element(child) = node else {
                continue;
            };
            match child.name.as_str() {
                "w:r" => {
                    // A run with ruby is named by the ones of its base text.
                    let own = runs
                        .iter()
                        .rposition(|run| run.node_id.is_some_and(|id| holds(child, id)));
                    if let Some(own) = own {
                        *at = own + 1;
                        // The pieces of a run cut at its breaks follow it.
                        while runs
                            .get(*at)
                            .is_some_and(|run| run.node_id.is_none() && run.field.is_none())
                        {
                            *at += 1;
                        }
                    } else if is_code(child) {
                        let mut run = super::blank_run("");
                        run.node_id = Some(child.id);
                        run.revision = insertion.cloned();
                        runs.insert(*at, run);
                        *at += 1;
                    }
                }
                "w:ins" => visit(&child.children, Some(&insertion_mark(child)), runs, at),
                "w:hyperlink" | "w:sdt" | "w:sdtContent" | "w:smartTag" => {
                    visit(&child.children, insertion, runs, at);
                }
                // A run behind a simple field or a deletion stands behind
                // the runs of that.
                _ => {
                    let last = (runs.iter())
                        .rposition(|run| run.node_id.is_some_and(|id| holds(child, id)));
                    if let Some(last) = last {
                        *at = last + 1;
                    }
                }
            }
        }
    }
    fn holds(element: &XmlElement, id: XmlNodeId) -> bool {
        element.id == id
            || element
                .children
                .iter()
                .any(|node| matches!(node, XmlNode::Element(child) if holds(child, id)))
    }
    fn is_code(run: &XmlElement) -> bool {
        run.children.iter().any(|node| {
            matches!(node, XmlNode::Element(child)
                if matches!(child.name.as_str(), "w:fldChar" | "w:instrText"))
        })
    }
    visit(content, None, runs, &mut 0);
}

/// The tracked insertion the element `id` is in.
pub(super) fn insertion_around(raw: &DocxXmlDocument, id: XmlNodeId) -> Option<RevisionMark> {
    let insertion = std::iter::successors(raw.parent_id(id), |id| raw.parent_id(*id))
        .filter_map(|id| raw.element(id))
        .find(|element| element.name == "w:ins")?;
    Some(insertion_mark(insertion))
}

fn insertion_mark(insertion: &XmlElement) -> RevisionMark {
    let attribute = |name: &str| {
        insertion
            .attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .map(|attribute| attribute.value.clone())
    };
    RevisionMark {
        kind: RevisionKind::Inserted,
        id: attribute("w:id"),
        author: attribute("w:author"),
        date: attribute("w:date"),
        date_utc: attribute("w16du:dateUtc"),
        insertion: None,
    }
}

fn mark_properties(raw: &DocxXmlDocument, paragraph: XmlNodeId) -> Option<XmlNodeId> {
    let child = |element: &XmlElement, name: &str| {
        element.children.iter().find_map(|node| match node {
            XmlNode::Element(child) if child.name == name => Some(child.id),
            _ => None,
        })
    };
    let properties = child(raw.element(paragraph)?, "w:pPr")?;
    child(raw.element(properties)?, "w:rPr")
}

/// `nodes` with their runs in insertions of `mark`.
fn insert_runs(
    raw: &mut DocxXmlDocument,
    nodes: Vec<XmlNode>,
    mark: &RevisionMark,
) -> Vec<XmlNode> {
    fn close(
        raw: &mut DocxXmlDocument,
        runs: &mut Vec<XmlNode>,
        out: &mut Vec<XmlNode>,
        mark: &RevisionMark,
    ) {
        if !runs.is_empty() {
            let insertion = WordDocument::revision_element(raw, mark, std::mem::take(runs));
            out.push(XmlNode::Element(insertion));
        }
    }
    let mut out = Vec::new();
    let mut runs = Vec::new();
    for node in nodes {
        match node {
            XmlNode::Element(element) if element.name == "w:r" => {
                runs.push(XmlNode::Element(element));
            }
            XmlNode::Element(element) if element.name == "w:fldSimple" => {
                runs.extend(complex_field(raw, element));
            }
            XmlNode::Element(mut element)
                if matches!(
                    element.name.as_str(),
                    "w:hyperlink" | "w:sdt" | "w:sdtContent" | "w:smartTag"
                ) =>
            {
                close(raw, &mut runs, &mut out, mark);
                element.children = insert_runs(raw, element.children, mark);
                out.push(XmlNode::Element(element));
            }
            node => {
                close(raw, &mut runs, &mut out, mark);
                out.push(node);
            }
        }
    }
    close(raw, &mut runs, &mut out, mark);
    out
}

/// The runs of the complex field that is the simple one `field`.
pub(super) fn complex_field(raw: &mut DocxXmlDocument, field: XmlElement) -> Vec<XmlNode> {
    let mut code = String::new();
    let mut state = Vec::new();
    for attribute in field.attributes {
        match attribute.name.as_str() {
            "w:instr" => code = attribute.value,
            "w:dirty" | "w:fldLock" => state.push(attribute),
            _ => {}
        }
    }
    let properties = field.children.iter().find_map(|node| match node {
        XmlNode::Element(run) if run.name == "w:r" => run.children.iter().find_map(|node| {
            matches!(node, XmlNode::Element(child) if child.name == "w:rPr").then(|| node.clone())
        }),
        _ => None,
    });
    let attribute = |name: &str, value: &str| XmlAttribute {
        name: name.into(),
        value: value.into(),
    };
    let mut run = |name: &str, attributes: Vec<XmlAttribute>, children: Vec<XmlNode>| {
        let content = raw.create_element(name, attributes, children);
        let mut children: Vec<_> = properties.clone().into_iter().collect();
        children.push(XmlNode::Element(content));
        XmlNode::Element(raw.create_element("w:r", Vec::new(), children))
    };
    let begin = std::iter::once(attribute("w:fldCharType", "begin"))
        .chain(state)
        .collect();
    let mut runs = vec![
        run("w:fldChar", begin, Vec::new()),
        run(
            "w:instrText",
            vec![attribute("xml:space", "preserve")],
            vec![XmlNode::Text(code)],
        ),
        run(
            "w:fldChar",
            vec![attribute("w:fldCharType", "separate")],
            Vec::new(),
        ),
    ];
    runs.extend(field.children);
    runs.push(run(
        "w:fldChar",
        vec![attribute("w:fldCharType", "end")],
        Vec::new(),
    ));
    runs
}
