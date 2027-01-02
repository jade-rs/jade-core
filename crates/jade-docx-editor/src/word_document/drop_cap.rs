//! Drop caps the way Word writes them: the first letter of a paragraph moves
//! to a paragraph of its own, in a `w:framePr w:dropCap` frame, and the rest
//! of the text follows in the paragraph it came from, which keeps its `w:p`.
//!
//! The XML is edited here directly rather than rebuilt from the model, so that
//! taking a drop cap off puts back exactly what setting it changed.

use super::drop_cap_size::{BodyText, DropCapSize};
use super::review_tools::element_xml;
use super::*;
use crate::document::{DropCap, DropCapKind, ParagraphFrame};
use unicode_segmentation::UnicodeSegmentation;

const NO_VISIBLE_TEXT: &str = "drop caps require a paragraph with visible text";
const UNSUPPORTED_START: &str =
    "drop caps require a paragraph that starts with ordinary text, not a field, a picture, a line \
     break or a content control";
const TRACKED_START: &str =
    "accept or reject the tracked changes on the first letter before changing its drop cap";
const NO_XML: &str = "the paragraph has no XML to edit";

/// How many characters a paragraph Word would call a drop cap can hold.
/// Word's dialog moves one letter; people type a few more into the frame.
const MAX_DROP_CAP_LETTERS: usize = 10;

/// What a drop cap command finds at a top-level body element. The numbers are
/// indices into the body's elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropCapTarget {
    /// A drop cap's own paragraph and the text it belongs to, if that follows.
    Cap { cap: usize, body: Option<usize> },
    /// A paragraph of running text in a drop cap frame, as jade used to write.
    Framed(usize),
    /// A paragraph without a drop cap.
    Plain(usize),
}

/// One change to the body's elements, for undo.
#[derive(Debug)]
enum BodyStep {
    Inserted(usize),
    Removed(usize, Box<Paragraph>),
    Replaced(usize, Box<Paragraph>),
}

/// What a drop cap command changed in the body model. The round-trip XML has
/// a journal of its own.
#[derive(Debug, Default)]
pub(crate) struct DropCapEdits {
    steps: Vec<BodyStep>,
    bookmarks: Option<Vec<Bookmark>>,
}

impl DropCapEdits {
    /// The first top-level body element they changed.
    fn first_element(&self) -> Option<usize> {
        let elements = self.steps.iter().map(|step| match step {
            BodyStep::Inserted(element)
            | BodyStep::Removed(element, _)
            | BodyStep::Replaced(element, _) => *element,
        });
        elements.min()
    }
}

/// How a caret moves with the text a drop cap edit moved.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CaretShift {
    /// `len` bytes at the start of `surface` became a paragraph before it.
    Split { surface: usize, len: usize },
    /// The paragraph `cap`, `len` bytes long, joined the start of `body`.
    Join { cap: usize, body: usize, len: usize },
}

impl CaretShift {
    /// Where a model position is after the edit.
    pub(crate) fn apply(self, position: TextPosition) -> TextPosition {
        let TextPosition {
            paragraph, offset, ..
        } = position;
        let (paragraph, offset) = match self {
            Self::Split { surface, len } if paragraph == surface && offset >= len => {
                (paragraph + 1, offset - len)
            }
            Self::Split { surface, .. } if paragraph > surface => (paragraph + 1, offset),
            Self::Join { cap, body, len } if paragraph == body => (cap, offset + len),
            Self::Join { body, .. } if paragraph > body => (paragraph - 1, offset),
            _ => (paragraph, offset),
        };
        TextPosition::new(paragraph, offset)
    }

    /// Whether the edit changes the text of this paragraph.
    pub(crate) fn touches(self, paragraph: usize) -> bool {
        match self {
            Self::Split { surface, .. } => paragraph == surface,
            Self::Join { cap, body, .. } => paragraph == cap || paragraph == body,
        }
    }
}

impl WordDocument {
    /// The drop cap of the paragraph at `surface`: its own frame's, or that of
    /// the drop cap paragraph right before it.
    pub fn drop_cap_at(&self, surface: usize) -> Option<DropCap> {
        let element = self
            .is_top_level_body_paragraph_surface(surface)
            .then(|| self.body_element_of(surface))
            .flatten()?;
        let index = match self.drop_cap_target(element)? {
            DropCapTarget::Cap { cap, .. } => cap,
            DropCapTarget::Framed(index) => index,
            DropCapTarget::Plain(_) => return None,
        };
        self.body_paragraph(index)?.properties.as_ref()?.drop_cap
    }

    pub(crate) fn drop_cap_target(&self, element: usize) -> Option<DropCapTarget> {
        let paragraph = self.body_paragraph(element)?;
        if is_drop_cap(paragraph) {
            return Some(self.drop_cap_paragraph(element).map_or(
                DropCapTarget::Framed(element),
                |body| DropCapTarget::Cap { cap: element, body },
            ));
        }
        let before = element
            .checked_sub(1)
            .filter(|&before| self.drop_cap_paragraph(before) == Some(Some(element)));
        Some(
            before.map_or(DropCapTarget::Plain(element), |cap| DropCapTarget::Cap {
                cap,
                body: Some(element),
            }),
        )
    }

    /// `Some` when the body element is a drop cap's own paragraph, with the
    /// element of the text it belongs to.
    ///
    /// `w:framePr w:dropCap` alone does not say so: jade used to put it on
    /// whole paragraphs, and joining one of those to the next would merge two
    /// paragraphs of the document. A drop cap Word writes is a few letters on
    /// a line of exact height, larger than the text after it or moved onto its
    /// baseline.
    fn drop_cap_paragraph(&self, element: usize) -> Option<Option<usize>> {
        let paragraph = self.body_paragraph(element).filter(|p| is_drop_cap(p))?;
        let exact = paragraph
            .properties
            .as_ref()
            .and_then(|props| props.spacing.as_ref())
            .and_then(|spacing| spacing.line_rule.as_deref())
            .is_some_and(|rule| matches!(rule, "exact" | "exactly"));
        let text = paragraph_text(paragraph);
        let letters = text.trim().graphemes(true).take(MAX_DROP_CAP_LETTERS + 1);
        if !exact || !(1..=MAX_DROP_CAP_LETTERS).contains(&letters.count()) {
            return None;
        }
        let body = self.body_paragraph(element + 1).filter(|next| {
            next.properties
                .as_ref()
                .is_none_or(|props| props.drop_cap.is_none() && props.frame.is_none())
        });
        let Some(body) = body else {
            return Some(None);
        };
        // 10pt is what text without a size is set in.
        let size = |paragraph| {
            self.text_run_properties(paragraph)
                .font_size
                .unwrap_or(10.0)
        };
        // One line of tightly spaced text can give a letter no larger than the
        // text, but Word still positions it.
        let positioned = first_visible_run(paragraph)
            .and_then(|run| run.properties.as_ref())
            .is_some_and(|props| props.text_position.is_some());
        (positioned || size(paragraph) > size(body)).then_some(Some(element + 1))
    }

    /// Moves the first letter of body element `element` into a drop cap
    /// paragraph before it.
    pub(crate) fn insert_drop_cap(
        &mut self,
        element: usize,
        cap: DropCap,
        edits: &mut DropCapEdits,
    ) -> Result<CaretShift, String> {
        let surface = self.body_element_surface(element).ok_or(NO_XML)?;
        let paragraph = self.body_paragraph(element).ok_or(NO_XML)?;
        if paragraph
            .properties
            .as_ref()
            .is_some_and(|props| props.frame.is_some())
        {
            return Err("a paragraph in a frame cannot take a drop cap".to_string());
        }
        let raw = self.raw_document.as_ref().ok_or(NO_XML)?;
        let node = paragraph.node_id.ok_or(NO_XML)?;
        let mut body = raw.element(node).ok_or(NO_XML)?.clone();
        let (parent, position) = raw
            .parent_with_child_position(node)
            .map(|(parent, position)| (parent.id, position))
            .ok_or(NO_XML)?;
        remove_frame(&mut body);

        let mut scan = FirstLetter::default();
        let mut content = Vec::new();
        if !scan.take(&mut body.children, &mut content)? {
            return Err(NO_VISIBLE_TEXT.to_string());
        }
        let len = scan.text.len();
        // The offsets below count on the model reading the XML the same way.
        if !paragraph_text(paragraph).starts_with(scan.text.as_str()) {
            return Err(UNSUPPORTED_START.to_string());
        }
        let run = first_visible_run(paragraph).ok_or(NO_VISIBLE_TEXT)?;
        let hyperlink = run.hyperlink.clone();
        let run = self.drop_cap_run_properties(paragraph, run);
        let size = self.drop_cap_size(surface, paragraph, &run, scan.letter(), &run, cap.lines);
        let complex = uses_complex_size(scan.letter());
        for_each_run(&mut content, &mut |run| {
            set_letter_size(run, &size, complex)
        });
        let properties = self.drop_cap_properties(paragraph, &body, cap, &size);
        content.insert(0, XmlNode::Element(properties));
        let cap_xml = new_element("w:p", &[], content);
        let mut cap_paragraph = self.read_drop_cap_paragraph(&cap_xml)?;
        for run in &mut cap_paragraph.runs {
            run.hyperlink = hyperlink.clone();
        }

        let mut text = Box::new(paragraph.clone());
        take_model_prefix(&mut text, len, scan.tabs, &body);
        if let Some(props) = text.properties.as_mut() {
            props.drop_cap = None;
            props.drop_cap_frame = None;
        }

        let raw = self.raw_document.as_mut().ok_or(NO_XML)?;
        *raw.element_mut(node).ok_or(NO_XML)? = body;
        raw.rebuild_index_for_subtree(node);
        let inserted = raw
            .insert_node(parent, position, XmlNode::Element(cap_xml))
            .map_err(|error| error.to_string())?;
        if let Some(xml) = inserted.and_then(|id| raw.element(id)) {
            attach_paragraph_xml_ids(&mut cap_paragraph, xml, raw);
            Self::recapture_run_props(&mut cap_paragraph, raw);
        }
        self.keep_bookmarks(edits);
        self.replace_body_paragraph(element, text, edits);
        let document = self.document_mut().ok_or(NO_XML)?;
        for bookmark in &mut document.bookmarks {
            for (paragraph, offset) in [
                (&mut bookmark.start_paragraph, &mut bookmark.start_offset),
                (&mut bookmark.end_paragraph, &mut bookmark.end_offset),
            ] {
                if *paragraph == element {
                    *offset = offset.saturating_sub(len);
                }
                if *paragraph >= element {
                    *paragraph += 1;
                }
            }
        }
        let body = document.body.as_mut().ok_or(NO_XML)?;
        body.elements
            .insert(element, BodyElement::from_paragraph(cap_paragraph));
        edits.steps.push(BodyStep::Inserted(element));
        self.finish_drop_cap_edit();
        Ok(CaretShift::Split { surface, len })
    }

    /// Gives the drop cap paragraph `cap` another place or height. A height
    /// that stays keeps the size the letter has.
    pub(crate) fn update_drop_cap(
        &mut self,
        cap: usize,
        body: Option<usize>,
        drop_cap: DropCap,
        edits: &mut DropCapEdits,
    ) -> Result<(), String> {
        let mut paragraph = Box::new(self.body_paragraph(cap).ok_or(NO_XML)?.clone());
        let previous = paragraph
            .properties
            .as_ref()
            .and_then(|props| props.drop_cap);
        if previous == Some(drop_cap) {
            return Ok(());
        }
        let node = paragraph.node_id.ok_or(NO_XML)?;
        let mut xml = self
            .raw_document
            .as_ref()
            .and_then(|raw| raw.element(node))
            .ok_or(NO_XML)?
            .clone();
        let size = previous
            .is_none_or(|previous| previous.lines != drop_cap.lines)
            .then(|| self.resized_drop_cap(cap, body, &paragraph, drop_cap.lines))
            .flatten();

        let props = paragraph.properties.get_or_insert_with(Default::default);
        let p_pr = child_mut(&mut xml, "w:pPr").ok_or(NO_XML)?;
        let frame = child_mut(p_pr, "w:framePr").ok_or(NO_XML)?;
        let (kind, anchor) = drop_cap_tokens(drop_cap.kind);
        set_attribute(frame, "w:dropCap", kind);
        set_attribute(frame, "w:lines", &drop_cap.lines.to_string());
        if previous.is_none_or(|previous| previous.kind != drop_cap.kind) {
            set_attribute(frame, "w:hAnchor", anchor);
        }
        props.drop_cap = Some(drop_cap);
        props.drop_cap_frame =
            ParagraphFrame::geometry_from_attributes(|name| attribute(frame, &format!("w:{name}")));
        if let Some(size) = size {
            let line = size.line_twips.to_string();
            if let Some(spacing) = child_mut(p_pr, "w:spacing") {
                set_attribute(spacing, "w:line", &line);
                set_attribute(spacing, "w:lineRule", "exact");
            } else {
                let spacing = [("w:line", line.as_str()), ("w:lineRule", "exact")];
                p_pr.children.push(XmlNode::Element(new_element(
                    "w:spacing",
                    &spacing,
                    Vec::new(),
                )));
            }
            let spacing = props.spacing.get_or_insert_with(Default::default);
            spacing.line = Some(size.line_twips as f32 / 20.0);
            spacing.line_rule = Some("exact".to_string());

            let complex = uses_complex_size(&paragraph_text(&paragraph));
            for_each_run(&mut xml.children, &mut |run| {
                set_letter_size(run, &size, complex)
            });
            for run in &mut paragraph.runs {
                let props = run.properties.get_or_insert_with(Default::default);
                props.font_size = Some(size.half_points as f32 / 2.0);
                props.text_position = Some(size.position_half_points as f32 / 2.0);
                if complex {
                    props.font_size_complex = props.font_size;
                }
            }
        }
        let raw = self.raw_document.as_mut().ok_or(NO_XML)?;
        *raw.element_mut(node).ok_or(NO_XML)? = xml;
        raw.rebuild_index_for_subtree(node);
        Self::recapture_run_props(&mut paragraph, raw);
        self.replace_body_paragraph(cap, paragraph, edits);
        self.finish_drop_cap_edit();
        Ok(())
    }

    /// Puts the letters of the drop cap paragraph `cap` back at the start of
    /// `body` and removes the paragraph.
    pub(crate) fn join_drop_cap(
        &mut self,
        cap: usize,
        body: usize,
        edits: &mut DropCapEdits,
    ) -> Result<CaretShift, String> {
        let cap_surface = self.body_element_surface(cap).ok_or(NO_XML)?;
        let body_surface = self.body_element_surface(body).ok_or(NO_XML)?;
        let cap_paragraph = Box::new(self.body_paragraph(cap).ok_or(NO_XML)?.clone());
        let mut text = Box::new(self.body_paragraph(body).ok_or(NO_XML)?.clone());
        let raw = self.raw_document.as_ref().ok_or(NO_XML)?;
        let cap_node = cap_paragraph.node_id.ok_or(NO_XML)?;
        let body_node = text.node_id.ok_or(NO_XML)?;
        let body_xml = raw.element(body_node).ok_or(NO_XML)?;
        let content: Vec<XmlNode> = raw
            .element(cap_node)
            .ok_or(NO_XML)?
            .children
            .iter()
            .filter(|node| !matches!(node, XmlNode::Element(child) if child.name == "w:pPr"))
            .cloned()
            .collect();
        let cap_path = raw.path(cap_node).ok_or(NO_XML)?;

        let mut joined = body_xml.clone();
        let mut join = LetterJoin::prepend(&mut joined, content.clone(), true);
        // Joining needs one model run for the letters and one for the text.
        let mergeable = |merged: &(XmlNodeId, XmlNodeId)| {
            let letters = cap_paragraph.runs.last();
            letters.is_some_and(|run| run.node_id == Some(merged.0) && is_plain_text(run))
                && text.runs.iter().any(|run| run.node_id == Some(merged.1))
        };
        if join.merged.as_ref().is_some_and(|ids| !mergeable(ids)) {
            joined = body_xml.clone();
            join = LetterJoin::prepend(&mut joined, content, false);
        }

        let len = paragraph_text(&cap_paragraph).len();
        self.join_model_runs(&mut text, &cap_paragraph, &join, &joined);
        shift_comments_back(&mut text, &cap_paragraph, len, join.inside_comment);

        let raw = self.raw_document.as_mut().ok_or(NO_XML)?;
        raw.remove_node(&cap_path)
            .map_err(|error| error.to_string())?;
        *raw.element_mut(body_node).ok_or(NO_XML)? = joined;
        raw.rebuild_index_for_subtree(body_node);
        Self::recapture_run_props(&mut text, raw);
        self.keep_bookmarks(edits);
        self.replace_body_paragraph(body, text, edits);
        let document = self.document_mut().ok_or(NO_XML)?;
        for bookmark in &mut document.bookmarks {
            for (paragraph, offset) in [
                (&mut bookmark.start_paragraph, &mut bookmark.start_offset),
                (&mut bookmark.end_paragraph, &mut bookmark.end_offset),
            ] {
                if *paragraph == body && *offset > 0 {
                    *offset += len;
                }
                if *paragraph > cap {
                    *paragraph -= 1;
                }
            }
        }
        let elements = &mut document.body.as_mut().ok_or(NO_XML)?.elements;
        elements.remove(cap);
        edits.steps.push(BodyStep::Removed(cap, cap_paragraph));
        self.finish_drop_cap_edit();
        Ok(CaretShift::Join {
            cap: cap_surface,
            body: body_surface,
            len,
        })
    }

    /// Makes a drop cap paragraph without text after it an ordinary one.
    pub(crate) fn unframe_drop_cap(
        &mut self,
        cap: usize,
        edits: &mut DropCapEdits,
    ) -> Result<(), String> {
        let paragraph = self.body_paragraph(cap).ok_or(NO_XML)?;
        let node = paragraph.node_id.ok_or(NO_XML)?;
        let raw = self.raw_document.as_ref().ok_or(NO_XML)?;
        let mut xml = raw.element(node).ok_or(NO_XML)?.clone();
        if let Some(p_pr) = child_mut(&mut xml, "w:pPr") {
            if let Some(spacing) = child_mut(p_pr, "w:spacing") {
                spacing
                    .attributes
                    .retain(|attribute| !matches!(&*attribute.name, "w:line" | "w:lineRule"));
            }
            p_pr.children.retain(|node| match node {
                XmlNode::Element(child) => match child.name.as_str() {
                    "w:keepNext" | "w:framePr" | "w:textAlignment" => false,
                    "w:spacing" => !child.attributes.is_empty(),
                    _ => true,
                },
                _ => true,
            });
        }
        for_each_run(&mut xml.children, &mut |run| restore_letter_size(run, None));
        let mut updated = self.read_drop_cap_paragraph(&xml)?;
        updated.comment_ranges = paragraph.comment_ranges.clone();
        updated.comment_markers = paragraph.comment_markers.clone();
        let raw = self.raw_document.as_mut().ok_or(NO_XML)?;
        *raw.element_mut(node).ok_or(NO_XML)? = xml;
        raw.rebuild_index_for_subtree(node);
        if let Some(xml) = raw.element(node) {
            attach_paragraph_xml_ids(&mut updated, xml, raw);
            Self::recapture_run_props(&mut updated, raw);
        }
        self.replace_body_paragraph(cap, Box::new(updated), edits);
        self.finish_drop_cap_edit();
        Ok(())
    }

    /// Takes the drop cap frame off a paragraph of running text.
    pub(crate) fn remove_drop_cap_frame(
        &mut self,
        element: usize,
        edits: &mut DropCapEdits,
    ) -> Result<(), String> {
        let mut paragraph = Box::new(self.body_paragraph(element).ok_or(NO_XML)?.clone());
        let node = paragraph.node_id.ok_or(NO_XML)?;
        if let Some(props) = paragraph.properties.as_mut() {
            props.drop_cap = None;
            props.drop_cap_frame = None;
        }
        let raw = self.raw_document.as_mut().ok_or(NO_XML)?;
        remove_frame(raw.element_mut(node).ok_or(NO_XML)?);
        raw.rebuild_index_for_subtree(node);
        self.replace_body_paragraph(element, paragraph, edits);
        self.finish_drop_cap_edit();
        Ok(())
    }

    /// Tells the step being run, if any, where `edits` start.
    pub(crate) fn note_drop_cap_edits(&mut self, edits: &DropCapEdits) {
        if let Some(element) = edits.first_element() {
            self.note_step_change(element);
        }
    }

    /// Puts the body model back as it was before `edits`.
    pub(crate) fn undo_drop_cap_edits(&mut self, edits: DropCapEdits) {
        self.note_drop_cap_edits(&edits);
        let Some(document) = self.document_mut() else {
            return;
        };
        if let Some(bookmarks) = edits.bookmarks {
            document.bookmarks = bookmarks;
        }
        if let Some(body) = document.body.as_mut() {
            for step in edits.steps.into_iter().rev() {
                match step {
                    BodyStep::Inserted(index) => {
                        body.elements.remove(index);
                    }
                    BodyStep::Removed(index, paragraph) => {
                        body.elements
                            .insert(index, BodyElement::Paragraph(paragraph));
                    }
                    BodyStep::Replaced(index, paragraph) => {
                        body.elements[index] = BodyElement::Paragraph(paragraph);
                    }
                }
            }
        }
        self.finish_drop_cap_edit();
    }

    fn finish_drop_cap_edit(&mut self) {
        if let Some(document) = self.document_mut() {
            Self::rebuild_section_ranges(document);
        }
        self.rebuild_paragraph_surfaces();
    }

    fn keep_bookmarks(&self, edits: &mut DropCapEdits) {
        if edits.bookmarks.is_none() {
            edits.bookmarks = self
                .document
                .as_ref()
                .map(|document| document.bookmarks.clone());
        }
    }

    fn replace_body_paragraph(
        &mut self,
        element: usize,
        paragraph: Box<Paragraph>,
        edits: &mut DropCapEdits,
    ) {
        let slot = self
            .document_mut()
            .and_then(|document| document.body.as_mut())
            .and_then(|body| body.elements.get_mut(element));
        if let Some(BodyElement::Paragraph(slot)) = slot {
            let previous = std::mem::replace(slot, paragraph);
            edits.steps.push(BodyStep::Replaced(element, previous));
        }
    }

    fn body_paragraph(&self, element: usize) -> Option<&Paragraph> {
        match self
            .document
            .as_ref()?
            .body
            .as_ref()?
            .elements
            .get(element)?
        {
            BodyElement::Paragraph(paragraph) => Some(paragraph),
            _ => None,
        }
    }

    /// `xml` as a load reads it, without its bindings.
    fn read_drop_cap_paragraph(&self, xml: &XmlElement) -> Result<Paragraph, String> {
        let root = self.raw_document.as_ref().ok_or(NO_XML)?.root();
        let body = new_element("w:body", &[], vec![XmlNode::Element(xml.clone())]);
        let mut document = new_element("w:document", &[], vec![XmlNode::Element(body)]);
        document.attributes = root
            .attributes
            .iter()
            .filter(|attribute| attribute.name.starts_with("xmlns"))
            .cloned()
            .collect();
        self.read_generated_paragraphs(&element_xml(&document))?
            .pop()
            .ok_or_else(|| "failed to build the drop cap paragraph".to_string())
    }

    /// The run's formatting with its styles' applied.
    fn drop_cap_run_properties(&self, paragraph: &Paragraph, run: &Run) -> RunProperties {
        let style = paragraph
            .properties
            .as_ref()
            .and_then(|props| props.style.as_deref());
        self.styles_part
            .as_ref()
            .and_then(|styles| {
                styles.resolve_effective_run_properties(style, run.properties.as_ref())
            })
            .or_else(|| run.properties.clone())
            .unwrap_or_default()
    }

    /// What the paragraph's text is set in: its first visible run's
    /// formatting, or its mark's where the drop cap took all the text.
    fn text_run_properties(&self, paragraph: &Paragraph) -> RunProperties {
        if let Some(run) = first_visible_run(paragraph) {
            return self.drop_cap_run_properties(paragraph, run);
        }
        let mut mark = blank_run("");
        mark.properties = paragraph
            .properties
            .as_ref()
            .and_then(|props| props.mark_run_properties.clone());
        self.drop_cap_run_properties(paragraph, &mark)
    }

    /// The size of a drop cap beside `body`, whose text is set like `run`.
    fn drop_cap_size(
        &self,
        surface: usize,
        body: &Paragraph,
        run: &RunProperties,
        letter: &str,
        letter_run: &RunProperties,
        lines: u8,
    ) -> DropCapSize {
        let document = self.document.as_deref();
        let grid = self
            .section_index_for_paragraph(surface)
            .and_then(|index| document?.sections.get(index)?.properties.as_ref())
            .or_else(|| document?.default_section.as_ref())
            .and_then(|section| section.doc_grid.as_ref());
        let props = body.properties.as_ref();
        let body = BodyText {
            text: &paragraph_text(body),
            run,
            spacing: props.and_then(|props| props.spacing.as_ref()),
            snap_to_grid: props.and_then(|props| props.snap_to_grid),
            grid,
        };
        DropCapSize::new(&body, letter, letter_run, lines)
    }

    /// The size of an existing drop cap for another number of lines. `None`
    /// when there is no text after it to measure.
    fn resized_drop_cap(
        &self,
        cap: usize,
        body: Option<usize>,
        paragraph: &Paragraph,
        lines: u8,
    ) -> Option<DropCapSize> {
        let surface = self.body_element_surface(cap)?;
        let body = self.body_paragraph(body?)?;
        let letters = first_visible_run(paragraph)?;
        let letter_run = self.drop_cap_run_properties(paragraph, letters);
        let run = self.text_run_properties(body);
        Some(self.drop_cap_size(surface, body, &run, letters.text.trim(), &letter_run, lines))
    }

    /// The `w:pPr` of a drop cap before `paragraph`, whose XML is `xml`: what
    /// Word writes, plus the formatting of the text that places its first
    /// line — style, direction, side indents and the space above.
    fn drop_cap_properties(
        &self,
        paragraph: &Paragraph,
        xml: &XmlElement,
        cap: DropCap,
        size: &DropCapSize,
    ) -> XmlElement {
        let source = child(xml, "w:pPr");
        let copied = |name: &str| source.and_then(|source| child(source, name)).cloned();
        let props = paragraph.properties.as_ref();
        let mut children = Vec::new();
        children.extend(copied("w:pStyle"));
        children.push(new_element("w:keepNext", &[], Vec::new()));
        let (kind, anchor) = drop_cap_tokens(cap.kind);
        children.push(new_element(
            "w:framePr",
            &[
                ("w:dropCap", kind),
                ("w:lines", &cap.lines.to_string()),
                ("w:wrap", "around"),
                ("w:vAnchor", "text"),
                ("w:hAnchor", anchor),
            ],
            Vec::new(),
        ));
        children.extend(copied("w:widowControl"));
        // The item's number stays with its text.
        let style_numbered = self.styles_part.as_ref().is_some_and(|styles| {
            props
                .and_then(|props| props.style.as_deref())
                .or_else(|| styles.default_paragraph_style_id())
                .and_then(|id| styles.resolve_numbering(id))
                .is_some_and(|numbering| numbering.list_id().is_some())
        });
        if style_numbered {
            let off = new_element("w:numId", &[("w:val", "0")], Vec::new());
            children.push(new_element("w:numPr", &[], vec![XmlNode::Element(off)]));
        }
        children.extend(copied("w:bidi"));
        children.extend(copied("w:snapToGrid"));

        let mut spacing =
            copied("w:spacing").unwrap_or_else(|| new_element("w:spacing", &[], Vec::new()));
        spacing
            .attributes
            .retain(|attribute| attribute.name.starts_with("w:before"));
        // The frame ends with the letter's line.
        let after = props.and_then(|props| props.spacing.as_ref());
        for (name, set) in [
            (
                "w:after",
                after.is_some_and(|s| s.after.unwrap_or(0.0) != 0.0),
            ),
            (
                "w:afterLines",
                after.is_some_and(|s| s.after_lines.unwrap_or(0.0) != 0.0),
            ),
            ("w:afterAutospacing", after.is_some_and(|s| s.after_auto)),
        ] {
            if set {
                set_attribute(&mut spacing, name, "0");
            }
        }
        set_attribute(&mut spacing, "w:line", &size.line_twips.to_string());
        set_attribute(&mut spacing, "w:lineRule", "exact");
        children.push(spacing);

        let indent = props.and_then(|props| props.indent.as_ref());
        let first_line = indent.is_some_and(|indent| {
            indent.first_line.unwrap_or(0.0) != 0.0 || indent.hanging.unwrap_or(0.0) != 0.0
        });
        let first_line_chars = indent.is_some_and(|indent| {
            indent.first_line_chars.unwrap_or(0) != 0 || indent.hanging_chars.unwrap_or(0) != 0
        });
        let mut ind = copied("w:ind").unwrap_or_else(|| new_element("w:ind", &[], Vec::new()));
        ind.attributes.retain(|attribute| {
            !attribute.name.starts_with("w:firstLine") && !attribute.name.starts_with("w:hanging")
        });
        if first_line_chars {
            set_attribute(&mut ind, "w:firstLineChars", "0");
        }
        if first_line || first_line_chars {
            set_attribute(&mut ind, "w:firstLine", "0");
        }
        if !ind.attributes.is_empty() {
            children.push(ind);
        }
        children.extend(copied("w:contextualSpacing"));
        children.extend(copied("w:mirrorIndents"));
        children.push(new_element(
            "w:textAlignment",
            &[("w:val", "baseline")],
            Vec::new(),
        ));
        if let Some(mut mark) = copied("w:rPr") {
            mark.children.retain(
                |node| !matches!(node, XmlNode::Element(child) if is_tracked_change(&child.name)),
            );
            if !mark.children.is_empty() {
                children.push(mark);
            }
        }
        new_element(
            "w:pPr",
            &[],
            children.into_iter().map(XmlNode::Element).collect(),
        )
    }

    /// Puts the drop cap's model runs where `join` put their XML in `xml`.
    fn join_model_runs(
        &self,
        text: &mut Paragraph,
        cap: &Paragraph,
        join: &LetterJoin,
        xml: &XmlElement,
    ) {
        let position = |id: XmlNodeId| text.runs.iter().position(|run| run.node_id == Some(id));
        let index = join
            .before
            .and_then(position)
            .or_else(|| text.runs.iter().position(|run| !run.text.is_empty()))
            .unwrap_or(text.runs.len());
        let size_source = text.runs.get(index).and_then(|run| run.properties.clone());
        let mut moved = cap.runs.clone();
        if let Some((_, target)) = join.merged {
            if let (Some(letters), Some(run)) = (moved.pop(), text.runs.get_mut(index)) {
                debug_assert_eq!(run.node_id, Some(target));
                // Through an empty text, so that a drawing before the text
                // stays before the letters.
                let rest = std::mem::take(&mut run.text);
                run.replace_text_range(0..0, &letters.text);
                run.text.push_str(&rest);
                run.text_node_id = find_element(xml, target).and_then(first_text_id);
            }
        }
        for run in &mut moved {
            let props = run.properties.get_or_insert_with(Default::default);
            let source = size_source.as_ref();
            props.font_size = source.and_then(|source| source.font_size);
            props.font_size_complex = source.and_then(|source| source.font_size_complex);
            props.text_position = source.and_then(|source| source.text_position);
        }
        if let Some(tabs) = text
            .properties
            .as_mut()
            .and_then(|props| props.positional_tabs.as_mut())
        {
            let moved = paragraph_text(cap).matches('\t').count();
            for tab in tabs {
                tab.ordinal += moved;
            }
        }
        text.runs.splice(index..index, moved);
        if let Some(styles) = self.styles_part.as_ref() {
            Self::apply_run_font_defaults_to_paragraph(text, styles);
        }
    }
}

fn is_drop_cap(paragraph: &Paragraph) -> bool {
    paragraph
        .properties
        .as_ref()
        .is_some_and(|props| props.drop_cap.is_some())
}

fn paragraph_text(paragraph: &Paragraph) -> String {
    paragraph.runs.iter().map(|run| run.text.as_str()).collect()
}

fn is_visible(character: char) -> bool {
    !character.is_control() && !character.is_whitespace()
}

fn first_visible_run(paragraph: &Paragraph) -> Option<&Run> {
    paragraph
        .runs
        .iter()
        .find(|run| run.text.chars().any(is_visible))
}

fn is_plain_text(run: &Run) -> bool {
    run.image.is_none() && run.text_box.is_none() && run.field.is_none() && run.math.is_none()
}

/// The `w:dropCap` token and the `w:hAnchor` Word writes with it.
fn drop_cap_tokens(kind: DropCapKind) -> (&'static str, &'static str) {
    match kind {
        DropCapKind::Drop => ("drop", "text"),
        DropCapKind::Margin => ("margin", "page"),
    }
}

/// Whether the letter takes its size from `w:szCs`: the scripts Word sets in
/// the complex script slot, Hebrew to Lao and their presentation forms.
fn uses_complex_size(text: &str) -> bool {
    text.chars().any(|character| {
        matches!(character, '\u{590}'..='\u{eff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
    })
}

/// The start of a paragraph taken out of its XML: the first visible character
/// and the white space before it.
#[derive(Default)]
struct FirstLetter {
    /// What was taken, as the model reads it.
    text: String,
    tabs: usize,
    field_depth: usize,
}

impl FirstLetter {
    fn letter(&self) -> &str {
        self.text.trim_start()
    }

    /// Moves the letter out of `children` into `out`, each part in a copy of
    /// its run and link. Whether the letter was found.
    ///
    /// What draws nothing stays where it is: bookmarks, comment markers,
    /// anchored drawings, hidden fields.
    fn take(
        &mut self,
        children: &mut Vec<XmlNode>,
        out: &mut Vec<XmlNode>,
    ) -> Result<bool, String> {
        let mut index = 0;
        while index < children.len() {
            let XmlNode::Element(child) = &mut children[index] else {
                index += 1;
                continue;
            };
            let mut taken = Vec::new();
            let found = match child.name.as_str() {
                "w:r" => self.take_from_run(child, &mut taken)?,
                "w:hyperlink" | "w:smartTag" => self.take(&mut child.children, &mut taken)?,
                "w:ins" | "w:del" | "w:moveFrom" | "w:moveTo" if draws(child) => {
                    return Err(TRACKED_START.to_string());
                }
                "w:pPr" => false,
                _ if draws(child) => return Err(UNSUPPORTED_START.to_string()),
                _ => false,
            };
            let emptied = !taken.is_empty()
                && child
                    .children
                    .iter()
                    .all(|node| matches!(node, XmlNode::Element(left) if left.name == "w:rPr"));
            if !taken.is_empty() {
                out.push(XmlNode::Element(XmlElement {
                    id: XmlNodeId::new(0),
                    name: child.name.clone(),
                    attributes: child.attributes.clone(),
                    children: taken,
                }));
            }
            if emptied {
                children.remove(index);
            } else {
                index += 1;
            }
            if found {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn take_from_run(
        &mut self,
        run: &mut XmlElement,
        taken: &mut Vec<XmlNode>,
    ) -> Result<bool, String> {
        let mut found = false;
        let mut index = 0;
        while index < run.children.len() && !found {
            let XmlNode::Element(child) = &mut run.children[index] else {
                index += 1;
                continue;
            };
            if child.name == "w:fldChar" {
                match attribute(child, "w:fldCharType") {
                    Some("begin") => self.field_depth += 1,
                    Some("end") => self.field_depth = self.field_depth.saturating_sub(1),
                    _ => {}
                }
            }
            if !draws(child) {
                index += 1;
                continue;
            }
            if child.name == "w:delText" {
                return Err(TRACKED_START.to_string());
            }
            if self.field_depth > 0 {
                return Err(UNSUPPORTED_START.to_string());
            }
            match child.name.as_str() {
                "w:tab" => {
                    self.text.push('\t');
                    self.tabs += 1;
                    taken.push(run.children.remove(index));
                }
                "w:t" => {
                    let text = element_text(child);
                    let kept = keeps_space(child);
                    let Some(start) = text.find(is_visible) else {
                        // Without `xml:space` it is not text at all.
                        if kept {
                            self.text.push_str(&text);
                            taken.push(run.children.remove(index));
                        } else {
                            index += 1;
                        }
                        continue;
                    };
                    let letter = text[start..].graphemes(true).next().unwrap_or_default();
                    let (head, tail) = text.split_at(start + letter.len());
                    self.text.push_str(if kept {
                        head
                    } else {
                        head.trim_start_matches(XML_SPACE)
                    });
                    let mut letter = child.clone();
                    letter.id = XmlNodeId::new(0);
                    letter.children = vec![XmlNode::Text(head.to_string())];
                    taken.push(XmlNode::Element(letter));
                    if tail.is_empty() {
                        run.children.remove(index);
                    } else if !kept && tail.starts_with(XML_SPACE) {
                        child.children =
                            vec![XmlNode::Text(tail.trim_end_matches(XML_SPACE).to_string())];
                        set_attribute(child, "xml:space", "preserve");
                    } else {
                        child.children = vec![XmlNode::Text(tail.to_string())];
                    }
                    found = true;
                }
                _ => return Err(UNSUPPORTED_START.to_string()),
            }
        }
        if !taken.is_empty() {
            if let Some(properties) = child(run, "w:rPr") {
                if properties.children.iter().any(
                    |node| matches!(node, XmlNode::Element(child) if is_tracked_change(&child.name)),
                ) {
                    return Err(TRACKED_START.to_string());
                }
                taken.insert(0, XmlNode::Element(properties.clone()));
            }
        }
        Ok(found)
    }
}

/// The white space XML trims from text without `xml:space="preserve"`.
const XML_SPACE: [char; 4] = [' ', '\t', '\r', '\n'];

/// Takes the first `len` bytes of text off the model of the paragraph whose
/// XML is now `xml`.
fn take_model_prefix(paragraph: &mut Paragraph, len: usize, tabs: usize, xml: &XmlElement) {
    let mut left = len;
    for run in &mut paragraph.runs {
        let taken = left.min(run.text.len());
        if taken == 0 {
            continue;
        }
        left -= taken;
        run.replace_text_range(0..taken, "");
        let source = run.node_id.and_then(|id| find_element(xml, id));
        if source.is_none() {
            run.node_id = None;
        }
        run.text_node_id = source.and_then(first_text_id);
        if left == 0 {
            break;
        }
    }
    // A run whose XML went with the letter has nothing left to show.
    paragraph
        .runs
        .retain(|run| run.node_id.is_some() || !run.text.is_empty() || !is_plain_text(run));
    for range in &mut paragraph.comment_ranges {
        range.start = range.start.saturating_sub(len);
        range.end = range.end.saturating_sub(len);
    }
    for marker in &mut paragraph.comment_markers {
        marker.position = marker.position.saturating_sub(len);
    }
    if let Some(positional) = paragraph
        .properties
        .as_mut()
        .and_then(|props| props.positional_tabs.as_mut())
    {
        for tab in positional {
            tab.ordinal = tab.ordinal.saturating_sub(tabs);
        }
    }
}

/// The reverse of the comment offsets [`take_model_prefix`] moved, with the
/// comments on the drop cap itself added. `inside`: the letters went into a
/// comment that had lost all its text.
fn shift_comments_back(text: &mut Paragraph, cap: &Paragraph, len: usize, inside: bool) {
    for range in &mut text.comment_ranges {
        if range.start > 0 {
            range.start += len;
        }
        if range.end > 0 || inside {
            range.end += len;
        }
    }
    for marker in &mut text.comment_markers {
        if marker.position > 0 || inside {
            marker.position += len;
        }
    }
    text.comment_ranges
        .splice(0..0, cap.comment_ranges.iter().cloned());
    text.comment_markers
        .splice(0..0, cap.comment_markers.iter().cloned());
}

/// Where the letters of a drop cap went in the paragraph after it.
#[derive(Debug, Default)]
struct LetterJoin {
    /// The drop cap's last run and the run of the text its content joined.
    merged: Option<(XmlNodeId, XmlNodeId)>,
    /// The first run after the letters that did not join one.
    before: Option<XmlNodeId>,
    /// The letters went inside a comment that had lost all its text.
    inside_comment: bool,
}

impl LetterJoin {
    /// Puts `letters`, a drop cap paragraph's content, before the first text
    /// of `paragraph`, joining runs that differ in nothing but the size.
    fn prepend(paragraph: &mut XmlElement, letters: Vec<XmlNode>, merge: bool) -> Self {
        let mut join = Self::default();
        let first = first_text_index(&paragraph.children);
        let end = first.unwrap_or(paragraph.children.len());
        if let Some(inside) = emptied_comment(&paragraph.children[..end]) {
            join.inside_comment = true;
            join.insert(paragraph, inside, letters);
        } else if let Some(at) = first {
            if merge {
                join.join_at(paragraph, at, letters);
            } else {
                join.insert(paragraph, at, letters);
            }
        } else {
            let markers = paragraph
                .children
                .iter()
                .take_while(|node| {
                    matches!(node, XmlNode::Element(child) if matches!(
                        child.name.as_str(),
                        "w:pPr" | "w:bookmarkStart" | "w:commentRangeStart" | "w:proofErr"
                    ))
                })
                .count();
            join.insert(paragraph, markers, letters);
        }
        join
    }

    fn join_at(&mut self, paragraph: &mut XmlElement, at: usize, mut letters: Vec<XmlNode>) {
        let size = letter_size_source(paragraph);
        let joined = match (letters.last_mut(), &mut paragraph.children[at]) {
            (Some(XmlNode::Element(last)), XmlNode::Element(first)) => {
                join_elements(last, first, size.as_ref())
            }
            _ => None,
        };
        let Some(joined) = joined else {
            self.insert(paragraph, at, letters);
            return;
        };
        letters.pop();
        self.merged = joined.merged;
        self.insert(paragraph, at, letters);
        self.before = joined.before;
    }

    fn insert(&mut self, paragraph: &mut XmlElement, at: usize, mut letters: Vec<XmlNode>) {
        let size = letter_size_source(paragraph);
        for_each_run(&mut letters, &mut |run| {
            restore_letter_size(run, size.as_ref())
        });
        self.before = paragraph.children[at..].iter().find_map(first_run_id);
        paragraph.children.splice(at..at, letters);
    }
}

struct Joined {
    merged: Option<(XmlNodeId, XmlNodeId)>,
    before: Option<XmlNodeId>,
}

/// Moves the content of `letters` to the front of `text` when the two are the
/// same link or runs of the same formatting.
fn join_elements(
    letters: &mut XmlElement,
    text: &mut XmlElement,
    size: Option<&XmlElement>,
) -> Option<Joined> {
    if letters.name != text.name || !same_attributes(letters, text) {
        return None;
    }
    if letters.name != "w:r" {
        if !matches!(letters.name.as_str(), "w:hyperlink" | "w:smartTag") {
            return None;
        }
        let at = first_text_index(&text.children)?;
        let mut moved = std::mem::take(&mut letters.children);
        let joined = match (moved.last_mut(), &mut text.children[at]) {
            (Some(XmlNode::Element(last)), XmlNode::Element(first)) => {
                join_elements(last, first, size)
            }
            _ => None,
        };
        if joined.is_some() {
            moved.pop();
        }
        for_each_run(&mut moved, &mut |run| restore_letter_size(run, size));
        let before = text.children[at..].iter().find_map(first_run_id);
        text.children.splice(at..at, moved);
        return Some(joined.unwrap_or(Joined {
            merged: None,
            before,
        }));
    }
    let is_text = |node: &XmlNode| {
        matches!(node, XmlNode::Element(child)
            if matches!(child.name.as_str(), "w:rPr" | "w:t" | "w:tab"))
    };
    if !letters.children.iter().all(is_text)
        || letter_formatting(letters) != letter_formatting(text)
    {
        return None;
    }
    let at = first_text_index(&text.children)?;
    let mut moved: Vec<XmlNode> = std::mem::take(&mut letters.children)
        .into_iter()
        .filter(|node| !matches!(node, XmlNode::Element(child) if child.name == "w:rPr"))
        .collect();
    if let (Some(XmlNode::Element(last)), XmlNode::Element(first)) =
        (moved.last(), &mut text.children[at])
    {
        if last.name == "w:t" && first.name == "w:t" {
            join_text(last, first);
            moved.pop();
        }
    }
    text.children.splice(at..at, moved);
    Some(Joined {
        merged: Some((letters.id, text.id)),
        before: Some(text.id),
    })
}

/// Puts the text of `letters` before that of `text`. The drop cap's `w:t` has
/// the attributes the whole text had before the letter was taken from it.
fn join_text(letters: &XmlElement, text: &mut XmlElement) {
    let mut head = element_text(letters);
    let mut tail = element_text(text);
    if !keeps_space(text) {
        tail = tail.trim_matches(XML_SPACE).to_string();
    }
    let mut attributes = letters.attributes.clone();
    if !keeps_space(letters) && tail.ends_with(XML_SPACE) {
        head = head.trim_start_matches(XML_SPACE).to_string();
        attributes = text.attributes.clone();
    }
    text.attributes = attributes;
    text.children = vec![XmlNode::Text(head + &tail)];
}

/// The first of `children` that draws something: where a paragraph's text
/// starts. A field that draws starts at its begin mark.
fn first_text_index(children: &[XmlNode]) -> Option<usize> {
    let mut depth = 0_usize;
    let mut field = 0;
    for (index, node) in children.iter().enumerate() {
        let XmlNode::Element(child) = node else {
            continue;
        };
        if child.name == "w:pPr" {
            continue;
        }
        if draws(child) {
            return Some(if depth > 0 { field } else { index });
        }
        for mark in child.children.iter().filter_map(|node| match node {
            XmlNode::Element(mark) if mark.name == "w:fldChar" => Some(mark),
            _ => None,
        }) {
            match attribute(mark, "w:fldCharType") {
                Some("begin") => {
                    if depth == 0 {
                        field = index;
                    }
                    depth += 1;
                }
                Some("end") => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    None
}

/// The place inside a comment that starts and ends in `children`, which hold
/// no text: the comment was on the letter alone.
fn emptied_comment(children: &[XmlNode]) -> Option<usize> {
    let id = |node: &XmlNode, name: &str| match node {
        XmlNode::Element(child) if child.name == name => {
            attribute(child, "w:id").map(str::to_string)
        }
        _ => None,
    };
    children.iter().enumerate().find_map(|(index, node)| {
        let end = id(node, "w:commentRangeEnd")?;
        children[..index]
            .iter()
            .any(|node| id(node, "w:commentRangeStart").as_ref() == Some(&end))
            .then_some(index)
    })
}

/// Whether the element puts something in the line, as opposed to marking a
/// place in it. Text without characters and drawings beside the text do not.
fn draws(element: &XmlElement) -> bool {
    match element.name.as_str() {
        "w:t" | "w:delText" => !element_text(element).is_empty(),
        "w:tab"
        | "w:ptab"
        | "w:br"
        | "w:cr"
        | "w:sym"
        | "w:noBreakHyphen"
        | "w:softHyphen"
        | "w:ruby"
        | "w:object"
        | "w:footnoteReference"
        | "w:endnoteReference"
        | "m:oMath"
        | "m:oMathPara" => true,
        "w:drawing" => child(element, "wp:inline").is_some(),
        "w:rPr" | "w:pict" | "mc:AlternateContent" | "w:sdtPr" | "w:smartTagPr" => false,
        _ => element
            .children
            .iter()
            .any(|node| matches!(node, XmlNode::Element(child) if draws(child))),
    }
}

fn is_tracked_change(name: &str) -> bool {
    matches!(
        name,
        "w:ins" | "w:del" | "w:moveFrom" | "w:moveTo" | "w:rPrChange"
    )
}

fn new_element(name: &str, attributes: &[(&str, &str)], children: Vec<XmlNode>) -> XmlElement {
    XmlElement {
        // Inserting or indexing the tree gives it a real one.
        id: XmlNodeId::new(0),
        name: name.to_string(),
        attributes: attributes
            .iter()
            .map(|(name, value)| XmlAttribute {
                name: name.to_string(),
                value: value.to_string(),
            })
            .collect(),
        children,
    }
}

fn child<'a>(parent: &'a XmlElement, name: &str) -> Option<&'a XmlElement> {
    parent.children.iter().find_map(|node| match node {
        XmlNode::Element(child) if child.name == name => Some(child),
        _ => None,
    })
}

fn child_mut<'a>(parent: &'a mut XmlElement, name: &str) -> Option<&'a mut XmlElement> {
    parent.children.iter_mut().find_map(|node| match node {
        XmlNode::Element(child) if child.name == name => Some(child),
        _ => None,
    })
}

fn attribute<'a>(element: &'a XmlElement, name: &str) -> Option<&'a str> {
    element
        .attributes
        .iter()
        .find(|attribute| attribute.name == name)
        .map(|attribute| attribute.value.as_str())
}

fn set_attribute(element: &mut XmlElement, name: &str, value: &str) {
    match element
        .attributes
        .iter_mut()
        .find(|attribute| attribute.name == name)
    {
        Some(attribute) => attribute.value = value.to_string(),
        None => element.attributes.push(XmlAttribute {
            name: name.to_string(),
            value: value.to_string(),
        }),
    }
}

fn same_attributes(left: &XmlElement, right: &XmlElement) -> bool {
    left.attributes.len() == right.attributes.len()
        && left
            .attributes
            .iter()
            .all(|attribute| self::attribute(right, &attribute.name) == Some(&attribute.value))
}

fn element_text(element: &XmlElement) -> String {
    element
        .children
        .iter()
        .filter_map(|node| match node {
            XmlNode::Text(text) | XmlNode::CData(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn keeps_space(text: &XmlElement) -> bool {
    attribute(text, "xml:space") == Some("preserve")
}

fn find_element(root: &XmlElement, id: XmlNodeId) -> Option<&XmlElement> {
    if root.id == id {
        return Some(root);
    }
    root.children.iter().find_map(|node| match node {
        XmlNode::Element(child) => find_element(child, id),
        _ => None,
    })
}

fn first_text_id(run: &XmlElement) -> Option<XmlNodeId> {
    child(run, "w:t").map(|text| text.id)
}

fn first_run_id(node: &XmlNode) -> Option<XmlNodeId> {
    match node {
        XmlNode::Element(run) if run.name == "w:r" => Some(run.id),
        XmlNode::Element(child) => child.children.iter().find_map(first_run_id),
        _ => None,
    }
}

fn for_each_run(nodes: &mut [XmlNode], edit: &mut impl FnMut(&mut XmlElement)) {
    for node in nodes {
        if let XmlNode::Element(child) = node {
            if child.name == "w:r" {
                edit(child);
            } else {
                for_each_run(&mut child.children, edit);
            }
        }
    }
}

/// Takes `w:framePr` off a paragraph, and a `w:pPr` that held nothing else.
fn remove_frame(paragraph: &mut XmlElement) {
    let Some(p_pr) = child_mut(paragraph, "w:pPr") else {
        return;
    };
    let count = p_pr.children.len();
    p_pr.children
        .retain(|node| !matches!(node, XmlNode::Element(child) if child.name == "w:framePr"));
    if p_pr.children.is_empty() && count > 0 {
        paragraph
            .children
            .retain(|node| !matches!(node, XmlNode::Element(child) if child.name == "w:pPr"));
    }
}

/// The run properties a drop cap sets.
fn is_letter_size(name: &str) -> bool {
    matches!(name, "w:position" | "w:sz" | "w:szCs")
}

/// A run's formatting apart from its size and position.
fn letter_formatting(run: &XmlElement) -> String {
    child(run, "w:rPr")
        .into_iter()
        .flat_map(|properties| &properties.children)
        .filter_map(|node| match node {
            XmlNode::Element(child) if !is_letter_size(&child.name) => Some(element_xml(child)),
            _ => None,
        })
        .collect()
}

/// The `w:rPr` whose size letters put back in `paragraph` take: its first
/// text's, or its mark's.
fn letter_size_source(paragraph: &XmlElement) -> Option<XmlElement> {
    fn first_drawing_run(element: &XmlElement) -> Option<&XmlElement> {
        element.children.iter().find_map(|node| match node {
            XmlNode::Element(run) if run.name == "w:r" => draws(run).then_some(run),
            XmlNode::Element(child) if child.name != "w:pPr" => first_drawing_run(child),
            _ => None,
        })
    }
    first_drawing_run(paragraph)
        .or_else(|| child(paragraph, "w:pPr"))
        .and_then(|parent| child(parent, "w:rPr"))
        .cloned()
}

/// Puts the size properties in `sizes` in place of the run's own.
fn replace_letter_size(run: &mut XmlElement, sizes: Vec<XmlElement>) {
    if child(run, "w:rPr").is_none() {
        if sizes.is_empty() {
            return;
        }
        run.children
            .insert(0, XmlNode::Element(new_element("w:rPr", &[], Vec::new())));
    }
    let Some(properties) = child_mut(run, "w:rPr") else {
        return;
    };
    let replaced: Vec<&str> = if sizes.is_empty() {
        vec!["w:position", "w:sz", "w:szCs"]
    } else {
        sizes.iter().map(|size| size.name.as_str()).collect()
    };
    properties.children.retain(
        |node| !matches!(node, XmlNode::Element(child) if replaced.contains(&&*child.name)),
    );
    // CT_RPr puts these after the size.
    let at = properties
        .children
        .iter()
        .position(|node| {
            matches!(node, XmlNode::Element(child) if matches!(
                child.name.as_str(),
                "w:szCs" | "w:highlight" | "w:u" | "w:effect" | "w:bdr" | "w:shd" | "w:fitText"
                    | "w:vertAlign" | "w:rtl" | "w:cs" | "w:em" | "w:lang" | "w:eastAsianLayout"
                    | "w:specVanish" | "w:oMath" | "w:rPrChange"
            ) || !matches!(node, XmlNode::Element(child) if child.name.starts_with("w:")))
        })
        .unwrap_or(properties.children.len());
    properties
        .children
        .splice(at..at, sizes.into_iter().map(XmlNode::Element));
    if properties.children.is_empty() {
        run.children
            .retain(|node| !matches!(node, XmlNode::Element(child) if child.name == "w:rPr"));
    }
}

fn set_letter_size(run: &mut XmlElement, size: &DropCapSize, complex: bool) {
    let value = |name: &str, value: String| new_element(name, &[("w:val", &value)], Vec::new());
    let mut sizes = vec![
        value("w:position", size.position_half_points.to_string()),
        value("w:sz", size.half_points.to_string()),
    ];
    if complex {
        sizes.push(value("w:szCs", size.half_points.to_string()));
    }
    replace_letter_size(run, sizes);
}

/// Gives a drop cap's run the size of the text it goes back to.
fn restore_letter_size(run: &mut XmlElement, source: Option<&XmlElement>) {
    replace_letter_size(run, Vec::new());
    let sizes: Vec<XmlElement> = source
        .into_iter()
        .flat_map(|properties| &properties.children)
        .filter_map(|node| match node {
            XmlNode::Element(child) if is_letter_size(&child.name) => {
                let mut size = child.clone();
                size.id = XmlNodeId::new(0);
                Some(size)
            }
            _ => None,
        })
        .collect();
    if !sizes.is_empty() {
        replace_letter_size(run, sizes);
    }
}
